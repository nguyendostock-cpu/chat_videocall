//! Comprehensive unit tests for `CME1` chunked streaming AEAD (`e2ee_stream.rs`) and
//! post-decryption content/bomb guard (`decrypted_guard.rs`, Wave 5.3 `M3`).

use std::fs;
use std::path::Path;

use sha2::{Digest as _, Sha256};
use tempfile::tempdir;

use crate::media::decrypted_guard::validate_decrypted_file_async;
use crate::media::image_guard::MAX_MEDIA_FILE_BYTES;
use crate::media::image_guard::tests::{write_synthetic_gif, write_synthetic_png_header};
use crate::transport::CoreErrorCode;

use super::{
    AEAD_MAX_OVERHEAD_BYTES, CME1_CHUNK_FRAMING_LEN, CME1_CHUNK_PLAIN_CAP_USIZE, CME1_HEADER_LEN,
    CME1_MAGIC, CME1_TAG_LEN, decrypt_file_streaming, encrypt_file_streaming,
    generate_e2ee_media_key_and_nonce,
};

fn assert_cme1_round_trip(dir: &Path, key: &[u8; 32], nonce: [u8; 8], plain: &[u8], tag: &str) {
    let src = dir.join(format!("plain_{tag}.bin"));
    let enc = dir.join(format!("enc_{tag}.cme1"));
    let dec = dir.join(format!("dec_{tag}.bin"));
    fs::write(&src, plain).expect("write plain");

    let enc_res =
        encrypt_file_streaming(&src, &enc, key, &nonce, MAX_MEDIA_FILE_BYTES).expect("encrypt");
    assert_eq!(
        enc_res.plaintext_bytes,
        u64::try_from(plain.len()).expect("u64")
    );
    assert_eq!(enc_res.plaintext_sha256, hex::encode(Sha256::digest(plain)));
    let enc_disk = fs::read(&enc).expect("read enc");
    assert_eq!(&enc_disk[..4], CME1_MAGIC);
    assert_eq!(
        enc_res.ciphertext_sha256,
        hex::encode(Sha256::digest(&enc_disk))
    );

    let dec_res = decrypt_file_streaming(
        &enc,
        &dec,
        key,
        &nonce,
        Some(&enc_res.plaintext_sha256),
        MAX_MEDIA_FILE_BYTES,
    )
    .expect("decrypt");
    assert_eq!(dec_res.plaintext_bytes, enc_res.plaintext_bytes);
    assert_eq!(dec_res.plaintext_sha256, enc_res.plaintext_sha256);
    assert_eq!(fs::read(&dec).expect("read dec"), plain);
}

#[test]
fn cme1_round_trip_boundary_sizes_1_65536_65537_131072() {
    let dir = tempdir().expect("tempdir");
    let (key, nonce) = generate_e2ee_media_key_and_nonce().expect("keygen");
    for size in [1_usize, 65_536, 65_537, 131_072] {
        let plain: Vec<u8> = (0..size)
            .map(|i| u8::try_from((i * 31 + 7) % 256).expect("u8"))
            .collect();
        assert_cme1_round_trip(dir.path(), &key, nonce, &plain, &size.to_string());
    }
}

#[test]
fn cme1_round_trip_25mib_stays_within_aead_overhead_bound() {
    let dir = tempdir().expect("tempdir");
    let (key, nonce) = generate_e2ee_media_key_and_nonce().expect("keygen");
    let big_size = usize::try_from(MAX_MEDIA_FILE_BYTES).expect("25 MiB");
    let mut big_plain = vec![0_u8; big_size];
    for (idx, chunk) in big_plain.chunks_mut(4096).enumerate() {
        chunk.fill(u8::try_from(idx % 251).expect("u8"));
    }
    let big_src = dir.path().join("big_25mib.bin");
    let big_enc = dir.path().join("big_25mib.cme1");
    let big_dec = dir.path().join("big_25mib.dec");
    fs::write(&big_src, &big_plain).expect("write 25 MiB");

    let enc_res = encrypt_file_streaming(&big_src, &big_enc, &key, &nonce, MAX_MEDIA_FILE_BYTES)
        .expect("encrypt 25 MiB");
    let overhead = enc_res.ciphertext_bytes - enc_res.plaintext_bytes;
    assert!(overhead <= AEAD_MAX_OVERHEAD_BYTES);

    let dec_res = decrypt_file_streaming(
        &big_enc,
        &big_dec,
        &key,
        &nonce,
        Some(&enc_res.plaintext_sha256),
        MAX_MEDIA_FILE_BYTES,
    )
    .expect("decrypt 25 MiB");
    assert_eq!(dec_res.plaintext_bytes, MAX_MEDIA_FILE_BYTES);
    assert_eq!(dec_res.plaintext_sha256, enc_res.plaintext_sha256);
}

#[test]
fn cme1_rejects_empty_and_oversized_plaintext_and_cleans_output() {
    let dir = tempdir().expect("tempdir");
    let (key, nonce) = generate_e2ee_media_key_and_nonce().expect("keygen");

    let empty = dir.path().join("empty.bin");
    let enc_empty = dir.path().join("empty.cme1");
    fs::write(&empty, b"").expect("write empty");
    let err = encrypt_file_streaming(&empty, &enc_empty, &key, &nonce, 1024)
        .expect_err("empty must fail");
    assert_eq!(err.code(), CoreErrorCode::InvalidInput);
    assert!(!enc_empty.exists());

    let over = dir.path().join("over.bin");
    let enc_over = dir.path().join("over.cme1");
    fs::write(&over, vec![1_u8; 2048]).expect("write over");
    let err = encrypt_file_streaming(&over, &enc_over, &key, &nonce, 1024)
        .expect_err("oversized must fail");
    assert_eq!(err.code(), CoreErrorCode::PayloadTooLarge);
    assert!(!enc_over.exists());
}

fn assert_decrypt_fails_and_deletes(
    dir: &Path,
    name: &str,
    ct_bytes: &[u8],
    key: &[u8; 32],
    nonce: [u8; 8],
    expected_sha: Option<&str>,
) {
    let src = dir.join(format!("{name}.cme1"));
    let dst = dir.join(format!("{name}.out"));
    fs::write(&src, ct_bytes).expect("write tampered");
    let err = decrypt_file_streaming(&src, &dst, key, &nonce, expected_sha, MAX_MEDIA_FILE_BYTES)
        .expect_err("tampered cme1 must fail");
    assert_eq!(err.code(), CoreErrorCode::InvalidInput);
    assert!(!dst.exists(), "failed decrypt must delete {name}.out");
}

#[test]
fn cme1_rejects_truncation_reorder_bitflip_trailing_bytes_and_sha_mismatch() {
    let dir = tempdir().expect("tempdir");
    let (key, nonce) = generate_e2ee_media_key_and_nonce().expect("keygen");
    let src = dir.path().join("two_chunks.bin");
    let enc = dir.path().join("two_chunks.cme1");
    let plain: Vec<u8> = (0..(CME1_CHUNK_PLAIN_CAP_USIZE * 2))
        .map(|i| u8::try_from(i % 239).expect("u8"))
        .collect();
    fs::write(&src, &plain).expect("write");
    let enc_res =
        encrypt_file_streaming(&src, &enc, &key, &nonce, MAX_MEDIA_FILE_BYTES).expect("enc");
    let ct = fs::read(&enc).expect("read ct");
    let wire_chunk = CME1_CHUNK_FRAMING_LEN + CME1_CHUNK_PLAIN_CAP_USIZE + CME1_TAG_LEN;
    assert_eq!(ct.len(), CME1_HEADER_LEN + wire_chunk * 2);

    assert_decrypt_fails_and_deletes(dir.path(), "trunc", &ct[..ct.len() - 5], &key, nonce, None);
    assert_decrypt_fails_and_deletes(
        dir.path(),
        "no_final",
        &ct[..CME1_HEADER_LEN + wire_chunk],
        &key,
        nonce,
        None,
    );

    let mut swapped = Vec::with_capacity(ct.len());
    swapped.extend_from_slice(&ct[..CME1_HEADER_LEN]);
    swapped.extend_from_slice(&ct[CME1_HEADER_LEN + wire_chunk..]);
    swapped.extend_from_slice(&ct[CME1_HEADER_LEN..CME1_HEADER_LEN + wire_chunk]);
    assert_decrypt_fails_and_deletes(dir.path(), "swap", &swapped, &key, nonce, None);

    let mut flipped = ct.clone();
    flipped[CME1_HEADER_LEN + 20] ^= 0x01;
    assert_decrypt_fails_and_deletes(dir.path(), "flip", &flipped, &key, nonce, None);

    let mut trailing = ct.clone();
    trailing.push(0xAA);
    assert_decrypt_fails_and_deletes(dir.path(), "trail", &trailing, &key, nonce, None);

    let wrong_sha = "0".repeat(64);
    assert_ne!(wrong_sha, enc_res.plaintext_sha256);
    assert_decrypt_fails_and_deletes(dir.path(), "sha", &ct, &key, nonce, Some(&wrong_sha));
}

#[tokio::test]
async fn post_decrypt_guard_rejects_svg_mz_and_html_payloads() {
    let dir = tempdir().expect("tempdir");
    let samples = [
        (
            "evil.svg",
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>".as_slice(),
            "IMAGE",
        ),
        ("evil2.svg", b"<svg></svg>".as_slice(), "FILE"),
        (
            "payload.bin",
            b"MZ\x90\x00\x03\x00\x00\x00".as_slice(),
            "FILE",
        ),
        (
            "note.txt",
            b"  <!DOCTYPE html><html><body>x</body></html>".as_slice(),
            "FILE",
        ),
    ];
    for (name, bytes, kind) in samples {
        let p = dir.path().join(name);
        fs::write(&p, bytes).expect("write");
        let err = validate_decrypted_file_async(p, kind.to_owned(), false)
            .await
            .expect_err("unsafe content rejected");
        assert_eq!(err.code(), CoreErrorCode::InvalidInput);
    }
}

#[tokio::test]
async fn post_decrypt_guard_rejects_image_bomb_and_gif_thumb_but_allows_valid_images() {
    let dir = tempdir().expect("tempdir");

    let bomb = dir.path().join("bomb.png");
    write_synthetic_png_header(&bomb, 8_193, 100);
    let bomb_err = validate_decrypted_file_async(bomb, "IMAGE".to_owned(), false)
        .await
        .expect_err("bomb rejected");
    assert_eq!(bomb_err.code(), CoreErrorCode::InvalidInput);
    assert_eq!(
        bomb_err.user_hint_key(),
        "error.media.image_dimensions_exceeded"
    );

    let gif = dir.path().join("anim.gif");
    write_synthetic_gif(&gif, true, 128, 128);
    assert!(
        validate_decrypted_file_async(gif.clone(), "IMAGE".to_owned(), false)
            .await
            .is_ok()
    );
    assert_eq!(
        validate_decrypted_file_async(gif, "IMAGE".to_owned(), true)
            .await
            .expect_err("gif thumb rejected")
            .code(),
        CoreErrorCode::InvalidInput
    );

    let ok_png = dir.path().join("ok.png");
    write_synthetic_png_header(&ok_png, 320, 240);
    let dims = validate_decrypted_file_async(ok_png, "IMAGE".to_owned(), true)
        .await
        .expect("ok thumb")
        .expect("dims");
    assert_eq!((dims.width, dims.height), (320, 240));
}
