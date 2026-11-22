use std::time::Duration;

use tempfile::tempdir;

use super::{
    LocalPathDiskUsageProbe, parse_df_pk_output, parse_fsutil_diskfree_output,
    resolve_existing_ancestor,
};
use crate::ttl_gc::DiskUsageProbe as _;

#[test]
fn parse_df_pk_output_computes_exact_percentage_and_handles_edge_cases() {
    // Arrange
    let linux_df = "\
Filesystem     1024-blocks      Used Available Capacity Mounted on
/dev/vda1         41152812  20576406  18460000      53% /
";

    // Act
    let pct = parse_df_pk_output(linux_df).expect("parse df -Pk");

    // Assert
    assert!((pct - 50.0).abs() < 0.01);
    assert!(parse_df_pk_output("Filesystem\n").is_err());
    assert!(parse_df_pk_output("").is_err());
}

#[test]
fn parse_fsutil_diskfree_output_handles_localized_commas_and_dots() {
    // Arrange
    let en_output = "\
Total free bytes                :  75,000,000,000 ( 69.8 GB)
Total bytes                     : 250,000,000,000 (232.8 GB)
Total quota free bytes          :  75,000,000,000 ( 69.8 GB)
";
    let dot_sep_output = "\
Freie Bytes insgesamt : 100.000.000 (95,4 MB)
Bytes insgesamt       : 400.000.000 (381,5 MB)
";

    // Act
    let pct_en = parse_fsutil_diskfree_output(en_output).expect("parse English fsutil");
    let pct_dot = parse_fsutil_diskfree_output(dot_sep_output).expect("parse localized fsutil");

    // Assert
    assert!((pct_en - 70.0).abs() < 0.01);
    assert!((pct_dot - 75.0).abs() < 0.01);
    assert!(
        parse_fsutil_diskfree_output("Total free bytes : 0 (0 B)\nTotal bytes : 0 (0 B)").is_err()
    );
    assert!(parse_fsutil_diskfree_output("only one line").is_err());
}

#[test]
fn local_path_disk_usage_probe_resolves_nonexistent_child_and_caches_reading() {
    // Arrange
    let dir = tempdir().unwrap();
    let nested_missing = dir.path().join("does-not-exist").join("media");
    let resolved = resolve_existing_ancestor(&nested_missing);
    let probe = LocalPathDiskUsageProbe::with_cache_ttl(&nested_missing, Duration::from_secs(15));

    // Act
    let first = probe.media_disk_usage_pct().expect("live disk usage");
    let second = probe.media_disk_usage_pct().expect("cached disk usage");

    // Assert
    assert_eq!(resolved, dir.path());
    assert!((0.0..=100.0).contains(&first));
    assert!((first - second).abs() < f64::EPSILON);
}
