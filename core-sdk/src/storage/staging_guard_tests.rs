//! Unit tests for `staging_guard` (`HRK-W51B-03`): leaf name validation, `db_dir` overlap
//! rejection, symlink/NTFS reparse-point detection.

use std::fs;
use std::path::Path;

use tempfile::tempdir;

use crate::api::error::CoreErrorCode;

use super::{
    FILE_ATTRIBUTE_REPARSE_POINT, has_reparse_point_flag, is_symlink_or_reparse,
    validate_optional_staging_dir, validate_staging_dir,
};

#[test]
fn validate_staging_dir_accepts_sibling_media_staging_and_optional_none() {
    // Arrange
    let dir = tempdir().expect("tempdir");
    let db_dir = dir.path().join("db");
    let staging_dir = dir.path().join("media_staging");
    fs::create_dir_all(&db_dir).expect("mkdir db");

    // Act: non-existing and existing valid staging directory
    let non_existing = validate_staging_dir(&staging_dir, &db_dir).expect("non-existing ok");
    fs::create_dir_all(&staging_dir).expect("mkdir staging");
    let existing = validate_staging_dir(&staging_dir, &db_dir).expect("existing ok");
    let opt_none = validate_optional_staging_dir(None, &db_dir).expect("none ok");

    // Assert
    assert_eq!(non_existing, staging_dir);
    assert_eq!(existing, staging_dir);
    assert!(opt_none.is_none());
}

#[test]
fn validate_staging_dir_rejects_empty_wrong_leaf_traversal_file_and_db_overlap() {
    // Arrange
    let dir = tempdir().expect("tempdir");
    let db_dir = dir.path().join("db");
    fs::create_dir_all(&db_dir).expect("mkdir db");
    let file_named_staging = dir.path().join("media_staging");
    fs::write(&file_named_staging, b"not-a-dir").expect("write file");

    let parent_staging = dir.path().join("parent_case").join("media_staging");
    let db_inside_staging = parent_staging.join("db");
    fs::create_dir_all(&db_inside_staging).expect("mkdir nested db");

    let bad_cases = [
        (Path::new("").to_path_buf(), db_dir.clone()),
        (Path::new("   ").to_path_buf(), db_dir.clone()),
        (dir.path().join("staging"), db_dir.clone()),
        (dir.path().join("media_cache"), db_dir.clone()),
        (dir.path().join("..").join("media_staging"), db_dir.clone()),
        (db_dir.clone(), db_dir.clone()),
        (db_dir.join("media_staging"), db_dir.clone()),
        (file_named_staging, db_dir.clone()),
        (parent_staging, db_inside_staging),
    ];

    // Act & Assert
    for (cand, db) in bad_cases {
        let err = validate_staging_dir(&cand, &db)
            .expect_err(&format!("must reject candidate {}", cand.display()));
        assert_eq!(err.code, CoreErrorCode::InvalidInput);
    }
}

#[test]
fn reparse_point_flag_bitmask_detects_ntfs_junction_attribute() {
    assert!(has_reparse_point_flag(FILE_ATTRIBUTE_REPARSE_POINT));
    assert!(has_reparse_point_flag(
        0x0010 | FILE_ATTRIBUTE_REPARSE_POINT
    ));
    assert!(!has_reparse_point_flag(0x0010));
    assert!(!has_reparse_point_flag(0x0020));
}

#[cfg(windows)]
#[test]
fn windows_ntfs_junction_is_detected_and_rejected_as_staging_dir() {
    // Arrange
    let dir = tempdir().expect("tempdir");
    let db_dir = dir.path().join("db");
    let target_dir = dir.path().join("victim_target");
    let junction_path = dir.path().join("media_staging");
    fs::create_dir_all(&db_dir).expect("mkdir db");
    fs::create_dir_all(&target_dir).expect("mkdir target");

    let regular_meta = fs::symlink_metadata(&target_dir).expect("regular metadata");
    assert!(!is_symlink_or_reparse(&regular_meta));

    let created = std::process::Command::new("cmd")
        .args([
            "/C",
            "mklink",
            "/J",
            &junction_path.to_string_lossy(),
            &target_dir.to_string_lossy(),
        ])
        .output()
        .is_ok_and(|o| o.status.success());

    // Act & Assert (runs whenever the host/sandbox permits creating NTFS junctions)
    if created {
        let meta = fs::symlink_metadata(&junction_path).expect("junction metadata");
        let res = validate_staging_dir(&junction_path, &db_dir);
        assert!(is_symlink_or_reparse(&meta));
        assert_eq!(
            res.expect_err("junction rejected").code,
            CoreErrorCode::InvalidInput
        );
        let _ = fs::remove_dir(&junction_path);
    }
}

#[cfg(unix)]
#[test]
fn unix_symlink_is_detected_and_rejected_as_staging_dir() {
    // Arrange
    let dir = tempdir().expect("tempdir");
    let db_dir = dir.path().join("db");
    let target_dir = dir.path().join("victim_target");
    let link_path = dir.path().join("media_staging");
    fs::create_dir_all(&db_dir).expect("mkdir db");
    fs::create_dir_all(&target_dir).expect("mkdir target");
    std::os::unix::fs::symlink(&target_dir, &link_path).expect("create symlink");

    // Act
    let meta = fs::symlink_metadata(&link_path).expect("symlink metadata");
    let res = validate_staging_dir(&link_path, &db_dir);

    // Assert
    assert!(is_symlink_or_reparse(&meta));
    assert_eq!(
        res.expect_err("symlink rejected").code,
        CoreErrorCode::InvalidInput
    );
}
