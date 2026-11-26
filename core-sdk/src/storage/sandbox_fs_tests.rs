//! Unit tests for the 5-layer zero-`unsafe` sandbox containment guard (`STO-02`, `HRK-W51-06`).

use std::fs;
use std::path::{Path, PathBuf};

use tempfile::tempdir;

use super::{is_path_inside_sandbox, normalize_verbatim_path, safe_remove_sandboxed_file};

#[test]
fn normalize_verbatim_path_handles_unc_before_local_prefix() {
    assert_eq!(
        normalize_verbatim_path(Path::new(r"\\?\UNC\server\share\dir\file.bin")),
        PathBuf::from(r"\\server\share\dir\file.bin")
    );
    assert_eq!(
        normalize_verbatim_path(Path::new(r"\\?\unc\filesrv\media\a.jpg")),
        PathBuf::from(r"\\filesrv\media\a.jpg")
    );
    assert_eq!(
        normalize_verbatim_path(Path::new(r"\\?\C:\Users\demo\cache\a.jpg")),
        PathBuf::from(r"C:\Users\demo\cache\a.jpg")
    );
    assert_eq!(
        normalize_verbatim_path(Path::new("/tmp/media/a.jpg")),
        PathBuf::from("/tmp/media/a.jpg")
    );
}

#[test]
fn safe_remove_removes_regular_sandboxed_file_and_blocks_outside_or_dir_or_traversal() {
    let root = tempdir().expect("tempdir");
    let cache_dir = root.path().join("media_cache");
    let sub_dir = cache_dir.join("nested");
    let outside_dir = root.path().join("outside");
    fs::create_dir_all(&sub_dir).expect("mkdir sub");
    fs::create_dir_all(&outside_dir).expect("mkdir outside");

    let valid_file = sub_dir.join("ok.bin");
    let outside_file = outside_dir.join("secret.txt");
    fs::write(&valid_file, vec![0xAB_u8; 1_234]).expect("write valid");
    fs::write(&outside_file, b"keep-me-forever").expect("write outside");

    // Traversal attempting to escape cache_dir must be rejected without touching outside_file.
    let traversal = cache_dir.join("..").join("outside").join("secret.txt");
    assert!(!is_path_inside_sandbox(&cache_dir, &outside_file));
    assert!(!is_path_inside_sandbox(&cache_dir, &traversal));
    assert!(!is_path_inside_sandbox(&cache_dir, &cache_dir));
    assert!(!is_path_inside_sandbox(&cache_dir, &sub_dir));

    assert!(safe_remove_sandboxed_file(&cache_dir, &outside_file).is_err());
    assert!(safe_remove_sandboxed_file(&cache_dir, &traversal).is_err());
    assert!(safe_remove_sandboxed_file(&cache_dir, &cache_dir).is_err());
    assert!(safe_remove_sandboxed_file(&cache_dir, &sub_dir).is_err());
    assert!(outside_file.exists(), "outside file must never be deleted");

    // Valid nested file inside sandbox is verified and removed returning exact byte count.
    assert!(is_path_inside_sandbox(&cache_dir, &valid_file));
    let removed_bytes = safe_remove_sandboxed_file(&cache_dir, &valid_file).expect("safe remove");
    assert_eq!(removed_bytes, 1_234);
    assert!(!valid_file.exists());

    // Already-removed file lexically inside sandbox returns Ok(0).
    assert_eq!(
        safe_remove_sandboxed_file(&cache_dir, &valid_file).expect("idempotent missing"),
        0
    );
}

#[cfg(windows)]
#[test]
fn windows_drive_letter_case_difference_is_handled_case_insensitively() {
    let root = tempdir().expect("tempdir");
    let cache_dir = root.path().join("cache_case");
    fs::create_dir_all(&cache_dir).expect("mkdir");
    let target = cache_dir.join("photo.jpg");
    fs::write(&target, vec![1_u8; 512]).expect("write");

    let target_raw = target.to_string_lossy().into_owned();
    let flipped = if let Some(first) = target_raw.chars().next() {
        let swapped = if first.is_ascii_uppercase() {
            first.to_ascii_lowercase()
        } else {
            first.to_ascii_uppercase()
        };
        format!("{swapped}{}", &target_raw[1..])
    } else {
        target_raw
    };
    let flipped_path = PathBuf::from(flipped);

    assert!(is_path_inside_sandbox(&cache_dir, &flipped_path));
    let freed = safe_remove_sandboxed_file(&cache_dir, &flipped_path).expect("remove flipped case");
    assert_eq!(freed, 512);
    assert!(!target.exists());
}

#[test]
fn safe_remove_rejects_symlinks_and_intermediate_reparse_points() {
    let root = tempdir().expect("tempdir");
    let cache_dir = root.path().join("cache_sym");
    let outside_dir = root.path().join("external");
    fs::create_dir_all(&cache_dir).expect("mkdir cache");
    fs::create_dir_all(&outside_dir).expect("mkdir external");

    let victim = outside_dir.join("victim.dat");
    fs::write(&victim, b"do-not-delete").expect("write victim");

    let link_dir = cache_dir.join("linked_dir");
    let link_file = cache_dir.join("linked_file.dat");

    #[cfg(unix)]
    let (dir_ok, file_ok) = (
        std::os::unix::fs::symlink(&outside_dir, &link_dir).is_ok(),
        std::os::unix::fs::symlink(&victim, &link_file).is_ok(),
    );

    #[cfg(windows)]
    let (dir_ok, file_ok) = {
        // Junctions (`mklink /J`) work on Windows without elevated Developer Mode privileges.
        let dir_res = std::process::Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &link_dir.to_string_lossy(),
                &outside_dir.to_string_lossy(),
            ])
            .output()
            .is_ok_and(|o| o.status.success());
        let file_res = std::os::windows::fs::symlink_file(&victim, &link_file).is_ok();
        (dir_res, file_res)
    };

    if dir_ok {
        let via_junction = link_dir.join("victim.dat");
        assert!(
            !is_path_inside_sandbox(&cache_dir, &via_junction),
            "file accessed through symlink/junction directory must be rejected"
        );
        assert!(safe_remove_sandboxed_file(&cache_dir, &via_junction).is_err());
        assert!(victim.exists(), "victim behind junction must remain intact");
    }
    if file_ok {
        assert!(!is_path_inside_sandbox(&cache_dir, &link_file));
        assert!(safe_remove_sandboxed_file(&cache_dir, &link_file).is_err());
        assert!(victim.exists(), "victim behind symlink must remain intact");
    }
}
