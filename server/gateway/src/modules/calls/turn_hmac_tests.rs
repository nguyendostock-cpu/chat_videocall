use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use super::turn_hmac::{hmac_sha1, sha1_digest, turn_hmac_sha1_base64};

fn to_hex(bytes: &[u8]) -> String {
    hex::encode(bytes)
}

#[test]
fn sha1_matches_rfc3174_standard_vectors() {
    // Arrange & Act & Assert: Empty string (FIPS 180-4 / RFC 3174)
    assert_eq!(
        to_hex(&sha1_digest(b"")),
        "da39a3ee5e6b4b0d3255bfef95601890afd80709"
    );

    // RFC 3174 Test 1: "abc"
    assert_eq!(
        to_hex(&sha1_digest(b"abc")),
        "a9993e364706816aba3e25717850c26c9cd0d89d"
    );

    // RFC 3174 Test 2: 448-bit multi-block message
    assert_eq!(
        to_hex(&sha1_digest(
            b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
        )),
        "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
    );

    // RFC 3174 Test 3: 1,000,000 repetitions of 'a'
    let million_a = vec![b'a'; 1_000_000];
    assert_eq!(
        to_hex(&sha1_digest(&million_a)),
        "34aa973cd4c4daa4f61eeb2bdbad27316534016f"
    );
}

#[test]
fn hmac_sha1_matches_all_rfc2202_test_vectors() {
    // Case 1: key = 0x0b * 20, data = "Hi There"
    let c1 = hmac_sha1(&[0x0b_u8; 20], b"Hi There");
    assert_eq!(to_hex(&c1), "b617318655057264e28bc0b6fb378c8ef146be00");

    // Case 2: key = "Jefe", data = "what do ya want for nothing?"
    let c2 = hmac_sha1(b"Jefe", b"what do ya want for nothing?");
    assert_eq!(to_hex(&c2), "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79");

    // Case 3: key = 0xaa * 20, data = 0xdd * 50
    let c3 = hmac_sha1(&[0xaa_u8; 20], &[0xdd_u8; 50]);
    assert_eq!(to_hex(&c3), "125d7342b9ac11cd91a39af48aa17b4f63f175d3");

    // Case 4: key = 0x01..=0x19 (25 bytes), data = 0xcd * 50
    let k4: Vec<u8> = (0x01_u8..=0x19_u8).collect();
    let c4 = hmac_sha1(&k4, &[0xcd_u8; 50]);
    assert_eq!(to_hex(&c4), "4c9007f4026250c6bc8414f9bf50c86c2d7235da");

    // Case 5: key = 0x0c * 20, data = "Test With Truncation"
    let c5 = hmac_sha1(&[0x0c_u8; 20], b"Test With Truncation");
    assert_eq!(to_hex(&c5), "4c1a03424b55e07fe7f27be1d58bb9324a9a5a04");

    // Case 6: key = 0xaa * 80 (> 64-byte block size -> hashed first), data = "Test Using Larger Than Block-Size Key - Hash Key First"
    let c6 = hmac_sha1(
        &[0xaa_u8; 80],
        b"Test Using Larger Than Block-Size Key - Hash Key First",
    );
    assert_eq!(to_hex(&c6), "aa4ae5e15272d00e95705637ce8a3b55ed402112");

    // Case 7: key = 0xaa * 80, data = "Test Using Larger Than Block-Size Key and Larger Than One Block-Size Data"
    let c7 = hmac_sha1(
        &[0xaa_u8; 80],
        b"Test Using Larger Than Block-Size Key and Larger Than One Block-Size Data",
    );
    assert_eq!(to_hex(&c7), "e8e99d0f45237d786d6bbaa7965c7808bbff1a91");
}

#[test]
fn turn_hmac_sha1_base64_matches_raw_mac_encoding() {
    // Arrange
    let secret = "super-secret-coturn-key";
    let username = "1795435200:01936a40-1111-7000-8000-000000000001";

    // Act
    let encoded = turn_hmac_sha1_base64(secret, username);
    let raw = hmac_sha1(secret.as_bytes(), username.as_bytes());

    // Assert
    assert_eq!(encoded, STANDARD.encode(raw));
    assert_eq!(STANDARD.decode(&encoded).unwrap(), raw);
}
