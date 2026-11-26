//! Unit tests for the 3-condition gateway media stream Bearer JWT guard (`ATT-04`, `HRK-W51-03`).

use url::Url;

use super::is_gateway_media_stream_url;

#[test]
fn gateway_media_stream_guard_requires_all_three_conditions() {
    let base = Url::parse("https://chat.example.com:8443").expect("base");

    // Matches all 3: same origin + /api/v1/media/ path + no SigV4 params
    let ok = Url::parse("https://CHAT.EXAMPLE.COM:8443/api/v1/media/m-1/stream?dl=1").expect("ok");
    assert!(is_gateway_media_stream_url(&base, &ok));

    // Default port equivalence (https :443 == implicit 443)
    let base_443 = Url::parse("https://chat.example.com").expect("base 443");
    let explicit_443 =
        Url::parse("https://chat.example.com:443/api/v1/media/m-1/upload").expect("443");
    assert!(is_gateway_media_stream_url(&base_443, &explicit_443));

    // Condition 1 fails: different host / scheme / port
    let s3_host =
        Url::parse("https://bucket.r2.cloudflarestorage.com/api/v1/media/m-1").expect("s3");
    let diff_scheme = Url::parse("http://chat.example.com:8443/api/v1/media/m-1").expect("scheme");
    let diff_port = Url::parse("https://chat.example.com:9000/api/v1/media/m-1").expect("port");
    assert!(!is_gateway_media_stream_url(&base, &s3_host));
    assert!(!is_gateway_media_stream_url(&base, &diff_scheme));
    assert!(!is_gateway_media_stream_url(&base, &diff_port));

    // Condition 2 fails: non-media path on same origin
    let other_path = Url::parse("https://chat.example.com:8443/s3/bucket/object").expect("path");
    assert!(!is_gateway_media_stream_url(&base, &other_path));

    // Condition 3 fails: AWS SigV4 query parameters present even on identical origin + media path
    let sigv4_sig = Url::parse(
        "https://chat.example.com:8443/api/v1/media/m-1?X-Amz-Signature=deadbeef&X-Amz-Expires=60",
    )
    .expect("sigv4 sig");
    let sigv4_cred = Url::parse(
        "https://chat.example.com:8443/api/v1/media/m-1?x-amz-credential=AKIA%2F20261126",
    )
    .expect("sigv4 cred");
    assert!(!is_gateway_media_stream_url(&base, &sigv4_sig));
    assert!(!is_gateway_media_stream_url(&base, &sigv4_cred));
}

#[test]
fn gateway_media_stream_guard_rejects_traversal_and_encoded_path_tricks() {
    let base = Url::parse("https://chat.example.com:8443").expect("base");
    let attacks = [
        "https://chat.example.com:8443/api/v1/media/%2e%2e/admin/secret",
        "https://chat.example.com:8443/api/v1/media/%2E%2E/admin/secret",
        "https://chat.example.com:8443/api/v1/media/m-1%2f..%2fadmin",
        "https://chat.example.com:8443/api/v1/media/m-1%2Fsub",
        "https://chat.example.com:8443/api/v1/media/m-1%5csub",
        "https://chat.example.com:8443/api/v1/media/m-1%5Csub",
        "https://chat.example.com:8443/api/v1/media/m-1%00.png",
        "https://chat.example.com:8443/api/v1/media/foo..bar/stream",
    ];
    for raw in attacks {
        let target = Url::parse(raw).expect("parse attack url");
        assert!(
            !is_gateway_media_stream_url(&base, &target),
            "must reject unsafe media stream URL: {raw}"
        );
    }
}
