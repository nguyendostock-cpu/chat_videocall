//! Pure-Rust RFC 3174 SHA-1 and RFC 2104 HMAC-SHA1 for ephemeral `coturn` TURN credentials
//! (`US-037`, `WP-14`). Zero external SHA-1/HMAC crates.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use zeroize::Zeroize;

const SHA1_BLOCK_BYTES: usize = 64;
const SHA1_DIGEST_BYTES: usize = 20;
const SHA1_INIT_STATE: [u32; 5] = [
    0x6745_2301,
    0xEFCD_AB89,
    0x98BA_DCFE,
    0x1032_5476,
    0xC3D2_E1F0,
];

/// Computes the 20-byte RFC 3174 SHA-1 digest of `data`.
#[must_use]
pub fn sha1_digest(data: &[u8]) -> [u8; SHA1_DIGEST_BYTES] {
    let padded = pad_sha1_message(data);
    let mut state = SHA1_INIT_STATE;

    for block in padded.chunks_exact(SHA1_BLOCK_BYTES) {
        compress_sha1_block(&mut state, block);
    }

    let mut out = [0_u8; SHA1_DIGEST_BYTES];
    for (dst, word) in out.chunks_exact_mut(4).zip(state.iter()) {
        dst.copy_from_slice(&word.to_be_bytes());
    }
    out
}

/// Computes the 20-byte RFC 2104 HMAC-SHA1 tag for `(key, message)`.
#[must_use]
pub fn hmac_sha1(key: &[u8], message: &[u8]) -> [u8; SHA1_DIGEST_BYTES] {
    let mut key_block = [0_u8; SHA1_BLOCK_BYTES];
    if key.len() > SHA1_BLOCK_BYTES {
        let mut hashed_key = sha1_digest(key);
        copy_into_zero_padded(&mut key_block, &hashed_key);
        hashed_key.zeroize();
    } else {
        copy_into_zero_padded(&mut key_block, key);
    }

    let mut inner_buf = Vec::with_capacity(SHA1_BLOCK_BYTES.saturating_add(message.len()));
    inner_buf.extend(key_block.iter().map(|b| b ^ 0x36));
    inner_buf.extend_from_slice(message);
    let mut inner_hash = sha1_digest(&inner_buf);
    inner_buf.zeroize();

    let mut outer_buf = Vec::with_capacity(SHA1_BLOCK_BYTES + SHA1_DIGEST_BYTES);
    outer_buf.extend(key_block.iter().map(|b| b ^ 0x5c));
    outer_buf.extend_from_slice(&inner_hash);
    key_block.zeroize();
    inner_hash.zeroize();

    let mac = sha1_digest(&outer_buf);
    outer_buf.zeroize();
    mac
}

/// Mints a standard-Base64 `coturn` `use-auth-secret` credential from `secret` and `username`.
#[must_use]
pub fn turn_hmac_sha1_base64(secret: &str, username: &str) -> String {
    let mut mac = hmac_sha1(secret.as_bytes(), username.as_bytes());
    let encoded = STANDARD.encode(mac);
    mac.zeroize();
    encoded
}

fn pad_sha1_message(data: &[u8]) -> Vec<u8> {
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let rem = data.len() % SHA1_BLOCK_BYTES;
    let zero_pad_len = if rem < 56 { 55 - rem } else { 119 - rem };

    let mut padded = Vec::with_capacity(data.len() + 1 + zero_pad_len + 8);
    padded.extend_from_slice(data);
    padded.push(0x80);
    padded.resize(padded.len() + zero_pad_len, 0x00);
    padded.extend_from_slice(&bit_len.to_be_bytes());
    padded
}

fn compress_sha1_block(state: &mut [u32; 5], block: &[u8]) {
    let mut schedule = [0_u32; 80];
    for (slot, chunk) in schedule.iter_mut().take(16).zip(block.chunks_exact(4)) {
        if let Ok(bytes) = <[u8; 4]>::try_from(chunk) {
            *slot = u32::from_be_bytes(bytes);
        }
    }
    for idx in 16_usize..80_usize {
        let w3 = schedule.get(idx.saturating_sub(3)).copied().unwrap_or(0);
        let w8 = schedule.get(idx.saturating_sub(8)).copied().unwrap_or(0);
        let w14 = schedule.get(idx.saturating_sub(14)).copied().unwrap_or(0);
        let w16 = schedule.get(idx.saturating_sub(16)).copied().unwrap_or(0);
        if let Some(slot) = schedule.get_mut(idx) {
            *slot = (w3 ^ w8 ^ w14 ^ w16).rotate_left(1);
        }
    }

    let [mut reg_a, mut reg_b, mut reg_c, mut reg_d, mut reg_e] = *state;
    for (round_idx, &word_t) in schedule.iter().enumerate() {
        let (round_f, round_k) = sha1_round_fn(round_idx, reg_b, reg_c, reg_d);
        let temp = reg_a
            .rotate_left(5)
            .wrapping_add(round_f)
            .wrapping_add(reg_e)
            .wrapping_add(round_k)
            .wrapping_add(word_t);
        reg_e = reg_d;
        reg_d = reg_c;
        reg_c = reg_b.rotate_left(30);
        reg_b = reg_a;
        reg_a = temp;
    }

    state[0] = state[0].wrapping_add(reg_a);
    state[1] = state[1].wrapping_add(reg_b);
    state[2] = state[2].wrapping_add(reg_c);
    state[3] = state[3].wrapping_add(reg_d);
    state[4] = state[4].wrapping_add(reg_e);
    schedule.zeroize();
}

const fn sha1_round_fn(t: usize, b: u32, c: u32, d: u32) -> (u32, u32) {
    match t {
        0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999),
        20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
        40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
        _ => (b ^ c ^ d, 0xCA62_C1D6),
    }
}

fn copy_into_zero_padded(dst: &mut [u8; SHA1_BLOCK_BYTES], src: &[u8]) {
    for (slot, &byte) in dst.iter_mut().zip(src.iter()) {
        *slot = byte;
    }
}
