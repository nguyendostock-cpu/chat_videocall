//! 5-layer zero-`unsafe` filesystem sandbox containment guard for cache & staging deletion
//! (`STO-02`, `HRK-W51-06`, ADR-S1).
//!
//! Enforces:
//! 1. Safe Windows verbatim prefix normalization (`\\?\UNC\` -> `\\` before `\\?\`).
//! 2. Per-component `fs::symlink_metadata` walk from `cache_dir` down to `candidate`, rejecting
//!    symlinks and Windows reparse points (`FILE_ATTRIBUTE_REPARSE_POINT = 0x0400`).
//! 3. Canonicalize both `cache_dir` & `candidate`, normalize verbatim prefixes, compare
//!    `Component` prefixes case-insensitively on Windows, and assert `candidate != cache_dir`.
//! 4. Reject directories and non-regular files (`!meta.is_file()`).
//! 5. Measure `meta.len()`, invoke `fs::remove_file`, and return reclaimed bytes.

use std::fs::{self, Metadata};
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use crate::storage::StorageError;

/// Normalizes Windows verbatim prefixes safely: converts `\\?\UNC\` to `\\` **before**
/// stripping `\\?\` (`HRK-W51-06`).
#[must_use]
pub fn normalize_verbatim_path(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(unc_tail) = strip_prefix_ignore_ascii_case(&raw, r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{unc_tail}"));
    }
    if let Some(local_tail) = raw.strip_prefix(r"\\?\") {
        return PathBuf::from(local_tail);
    }
    path.to_path_buf()
}

/// Returns `true` iff `candidate` is an existing regular file strictly contained inside
/// `cache_dir`, passing all 5 zero-`unsafe` containment & symlink/reparse checks.
#[must_use]
pub fn is_path_inside_sandbox(cache_dir: &Path, candidate: &Path) -> bool {
    validate_sandboxed_file(cache_dir, candidate).is_ok()
}

/// Safely removes a single regular file strictly inside `cache_dir`, returning reclaimed bytes.
///
/// - Rejects any path outside `cache_dir`, parent traversal (`..`), symlinks, Windows junctions /
///   reparse points, `cache_dir` itself, and directories without deleting anything.
/// - Returns `Ok(0)` only if `candidate` is lexically inside `cache_dir` and already absent.
pub fn safe_remove_sandboxed_file(cache_dir: &Path, candidate: &Path) -> Result<u64, StorageError> {
    match fs::symlink_metadata(candidate) {
        Err(err) if err.kind() == ErrorKind::NotFound => {
            ensure_lexical_prefix_inside(cache_dir, candidate)?;
            Ok(0)
        }
        Err(err) => Err(StorageError::Io(err)),
        Ok(_) => {
            let (canon_target, size_bytes) = validate_sandboxed_file(cache_dir, candidate)?;
            fs::remove_file(&canon_target)?;
            Ok(size_bytes)
        }
    }
}

fn validate_sandboxed_file(
    cache_dir: &Path,
    candidate: &Path,
) -> Result<(PathBuf, u64), StorageError> {
    let canon_cache = normalize_verbatim_path(&fs::canonicalize(cache_dir)?);
    let cand_norm = normalize_verbatim_path(candidate);
    let cache_norm = normalize_verbatim_path(cache_dir);

    let (walk_base, rel_suffix) = resolve_walk_base(&cache_norm, &canon_cache, &cand_norm)
        .ok_or_else(|| {
            StorageError::InvalidInput("candidate path is outside sandbox directory".to_owned())
        })?;

    verify_no_symlinks_in_suffix(&walk_base, &rel_suffix)?;

    let canon_candidate = normalize_verbatim_path(&fs::canonicalize(candidate)?);
    if !is_strict_component_descendant(&canon_cache, &canon_candidate) {
        return Err(StorageError::InvalidInput(
            "canonical candidate escapes sandbox directory".to_owned(),
        ));
    }

    let meta = fs::symlink_metadata(&canon_candidate)?;
    if is_symlink_or_reparse(&meta) || !meta.is_file() {
        return Err(StorageError::InvalidInput(
            "sandbox target must be a regular non-reparse file".to_owned(),
        ));
    }
    Ok((canon_candidate, meta.len()))
}

fn ensure_lexical_prefix_inside(cache_dir: &Path, candidate: &Path) -> Result<(), StorageError> {
    let canon_cache = normalize_verbatim_path(&fs::canonicalize(cache_dir)?);
    let cache_norm = normalize_verbatim_path(cache_dir);
    let cand_norm = normalize_verbatim_path(candidate);
    let Some((_, rel_suffix)) = resolve_walk_base(&cache_norm, &canon_cache, &cand_norm) else {
        return Err(StorageError::InvalidInput(
            "missing path is outside sandbox directory".to_owned(),
        ));
    };
    if rel_suffix.iter().any(|c| matches!(c, Component::ParentDir)) {
        return Err(StorageError::InvalidInput(
            "sandbox path must not contain parent traversal".to_owned(),
        ));
    }
    Ok(())
}

fn resolve_walk_base<'a>(
    cache_norm: &Path,
    canon_cache: &Path,
    cand_norm: &'a Path,
) -> Option<(PathBuf, Vec<Component<'a>>)> {
    if let Some(rel) = strip_component_prefix(cand_norm, cache_norm) {
        return Some((cache_norm.to_path_buf(), rel));
    }
    if let Some(rel) = strip_component_prefix(cand_norm, canon_cache) {
        return Some((canon_cache.to_path_buf(), rel));
    }
    None
}

fn verify_no_symlinks_in_suffix(base: &Path, suffix: &[Component<'_>]) -> Result<(), StorageError> {
    if suffix.is_empty() {
        return Err(StorageError::InvalidInput(
            "cannot target sandbox root directory itself".to_owned(),
        ));
    }
    let mut cur = base.to_path_buf();
    for comp in suffix {
        match comp {
            Component::Normal(part) => {
                cur.push(part);
                let meta = fs::symlink_metadata(&cur)?;
                if is_symlink_or_reparse(&meta) {
                    return Err(StorageError::InvalidInput(
                        "symlink or reparse point rejected inside sandbox".to_owned(),
                    ));
                }
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(StorageError::InvalidInput(
                    "invalid path component inside sandbox suffix".to_owned(),
                ));
            }
        }
    }
    Ok(())
}

fn is_strict_component_descendant(base: &Path, target: &Path) -> bool {
    strip_component_prefix(target, base).is_some_and(|rest| !rest.is_empty())
}

fn strip_component_prefix<'a>(target: &'a Path, base: &Path) -> Option<Vec<Component<'a>>> {
    let base_comps: Vec<Component<'_>> = base
        .components()
        .filter(|c| !matches!(c, Component::CurDir))
        .collect();
    let target_comps: Vec<Component<'a>> = target
        .components()
        .filter(|c| !matches!(c, Component::CurDir))
        .collect();
    if target_comps.len() < base_comps.len() {
        return None;
    }
    for (b, t) in base_comps.iter().zip(target_comps.iter()) {
        if !components_equal(*b, *t) {
            return None;
        }
    }
    Some(target_comps.into_iter().skip(base_comps.len()).collect())
}

fn components_equal(a: Component<'_>, b: Component<'_>) -> bool {
    #[cfg(windows)]
    {
        match (a, b) {
            (Component::Prefix(pa), Component::Prefix(pb)) => pa
                .as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(&pb.as_os_str().to_string_lossy()),
            (Component::Normal(na), Component::Normal(nb)) => na
                .to_string_lossy()
                .eq_ignore_ascii_case(&nb.to_string_lossy()),
            _ => a == b,
        }
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

fn is_symlink_or_reparse(meta: &Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

fn strip_prefix_ignore_ascii_case<'a>(input: &'a str, prefix: &str) -> Option<&'a str> {
    let head = input.get(..prefix.len())?;
    if head.eq_ignore_ascii_case(prefix) {
        input.get(prefix.len()..)
    } else {
        None
    }
}

/// Recursively collects regular, non-symlink files strictly inside `root`.
#[must_use]
pub(crate) fn collect_sandboxed_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if is_symlink_or_reparse(&meta) {
                continue;
            }
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() && is_path_inside_sandbox(root, &path) {
                out.push(path);
            }
        }
    }
    out
}

/// Returns `true` iff `path`'s modification time is strictly older than `age_secs` relative to `now_ms`.
#[must_use]
pub(crate) fn is_file_older_than_secs(path: &Path, now_ms: i64, age_secs: u64) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    let Ok(modified) = meta.modified() else {
        return false;
    };
    let Ok(since_epoch) = modified.duration_since(UNIX_EPOCH) else {
        return false;
    };
    let now_dur = Duration::from_millis(u64::try_from(now_ms.max(0)).unwrap_or(0));
    now_dur
        .checked_sub(since_epoch)
        .is_some_and(|elapsed| elapsed.as_secs() > age_secs)
}

/// Normalizes a path into a platform-appropriate comparison key (case-folded on Windows).
#[must_use]
pub(crate) fn canonical_path_key(path: &Path) -> String {
    let normalized = normalize_verbatim_path(path);
    let raw = normalized.to_string_lossy();
    #[cfg(windows)]
    {
        raw.to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        raw.into_owned()
    }
}

#[cfg(test)]
#[path = "sandbox_fs_tests.rs"]
mod tests;
