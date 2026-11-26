//! Cross-platform symlink / Windows NTFS reparse-point detection and `media_staging/` path guard
//! (`HRK-W51B-03`).

use std::fs::{self, Metadata};
use std::path::{Component, Path, PathBuf};

use crate::api::error::CoreError;
use crate::storage::sandbox_fs::normalize_verbatim_path;

/// Required final directory name for client picker/compressor staging directories.
pub const REQUIRED_STAGING_DIR_NAME: &str = "media_staging";

/// Windows `FILE_ATTRIBUTE_REPARSE_POINT` bitmask (`0x0400`).
#[cfg(any(windows, test))]
pub(crate) const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;

/// Returns `true` when `meta` describes a symlink or a Windows NTFS reparse point / junction
/// (`FILE_ATTRIBUTE_REPARSE_POINT = 0x0400`).
#[must_use]
pub fn is_symlink_or_reparse(meta: &Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        if has_reparse_point_flag(meta.file_attributes()) {
            return true;
        }
    }
    false
}

#[cfg(any(windows, test))]
pub(crate) const fn has_reparse_point_flag(file_attributes: u32) -> bool {
    (file_attributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0
}

/// Validates an optional raw `staging_dir_path` string against `db_dir`.
pub fn validate_optional_staging_dir(
    raw: Option<&str>,
    db_dir: &Path,
) -> Result<Option<PathBuf>, CoreError> {
    let Some(value) = raw else {
        return Ok(None);
    };
    let validated = validate_staging_dir(Path::new(value.trim()), db_dir)?;
    Ok(Some(validated))
}

/// Validates a client `media_staging/` directory path before inspection, cleanup, or account wipe.
///
/// Rejects paths that:
/// 1. Are empty or contain `..` parent traversal;
/// 2. Do not end with `"media_staging"` (case-insensitive on Windows);
/// 3. Equal, contain, or reside inside `db_dir`;
/// 4. Traverse or target any existing symlink or Windows NTFS reparse point / junction.
pub fn validate_staging_dir(candidate: &Path, db_dir: &Path) -> Result<PathBuf, CoreError> {
    let raw_str = candidate.to_string_lossy();
    if raw_str.trim().is_empty() {
        return Err(invalid_staging_error());
    }
    let cand_norm = normalize_verbatim_path(candidate);
    if has_parent_traversal(&cand_norm) || !has_required_leaf_name(&cand_norm) {
        return Err(invalid_staging_error());
    }

    verify_existing_segments_not_reparse(&cand_norm)?;

    let db_norm = normalize_verbatim_path(db_dir);
    if paths_overlap(&cand_norm, &db_norm) {
        return Err(invalid_staging_error());
    }

    let cand_resolved = resolve_comparable_path(&cand_norm);
    let db_resolved = resolve_comparable_path(&db_norm);
    if paths_overlap(&cand_resolved, &db_resolved) {
        return Err(invalid_staging_error());
    }

    Ok(cand_norm)
}

fn invalid_staging_error() -> CoreError {
    CoreError::invalid_input("error.common.invalid_input")
}

fn has_parent_traversal(path: &Path) -> bool {
    path.components().any(|c| matches!(c, Component::ParentDir))
}

fn has_required_leaf_name(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    #[cfg(windows)]
    {
        name.eq_ignore_ascii_case(REQUIRED_STAGING_DIR_NAME)
    }
    #[cfg(not(windows))]
    {
        name == REQUIRED_STAGING_DIR_NAME
    }
}

fn verify_existing_segments_not_reparse(path: &Path) -> Result<(), CoreError> {
    let mut cur = PathBuf::new();
    let total_normal = path
        .components()
        .filter(|c| matches!(c, Component::Normal(_)))
        .count();
    let mut seen_normal = 0_usize;

    for comp in path.components() {
        match comp {
            Component::Prefix(p) => cur.push(p.as_os_str()),
            Component::RootDir => cur.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => return Err(invalid_staging_error()),
            Component::Normal(seg) => {
                seen_normal += 1;
                cur.push(seg);
                let Ok(meta) = fs::symlink_metadata(&cur) else {
                    continue;
                };
                let is_macos_root_alias = is_macos_system_symlink(&cur, seen_normal);
                if !is_macos_root_alias && is_symlink_or_reparse(&meta) {
                    return Err(invalid_staging_error());
                }
                if seen_normal == total_normal && !meta.is_dir() {
                    return Err(invalid_staging_error());
                }
            }
        }
    }
    Ok(())
}

fn is_macos_system_symlink(path: &Path, normal_depth: usize) -> bool {
    #[cfg(target_os = "macos")]
    {
        normal_depth == 1 && matches!(path.to_str(), Some("/var" | "/tmp" | "/etc"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (path, normal_depth);
        false
    }
}

fn resolve_comparable_path(path: &Path) -> PathBuf {
    let mut existing = path.to_path_buf();
    let mut tail = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name().map(std::ffi::OsStr::to_os_string) else {
            return normalize_verbatim_path(path);
        };
        tail.push(name);
        if !existing.pop() {
            return normalize_verbatim_path(path);
        }
    }
    let mut resolved = fs::canonicalize(&existing).map_or_else(
        |_| normalize_verbatim_path(&existing),
        |p| normalize_verbatim_path(&p),
    );
    for seg in tail.into_iter().rev() {
        resolved.push(seg);
    }
    resolved
}

fn paths_overlap(a: &Path, b: &Path) -> bool {
    has_component_prefix(a, b) || has_component_prefix(b, a)
}

fn has_component_prefix(target: &Path, prefix: &Path) -> bool {
    let pref: Vec<Component<'_>> = prefix
        .components()
        .filter(|c| !matches!(c, Component::CurDir))
        .collect();
    let targ: Vec<Component<'_>> = target
        .components()
        .filter(|c| !matches!(c, Component::CurDir))
        .collect();
    if pref.is_empty() || targ.len() < pref.len() {
        return false;
    }
    pref.iter()
        .zip(targ.iter())
        .all(|(p, t)| components_equal(*p, *t))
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

#[cfg(test)]
#[path = "staging_guard_tests.rs"]
mod tests;
