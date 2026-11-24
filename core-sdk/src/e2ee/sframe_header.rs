//! Cleartext `SFrame` header codec & 128-frame sliding anti-replay window (`US-033` AC#1).

use super::crypto::{AEAD_NONCE_LEN, AEAD_TAG_LEN};
use super::error::E2eeError;

/// Sliding anti-replay window width in frames (128-bit bitmap, RFC 6479 style).
pub const SFRAME_REPLAY_WINDOW_SIZE: u64 = 128;

const SFRAME_HEADER_MARKER_BIT: u8 = 0x08;

/// Cleartext `SFrame` header inspected by `chat-sfu-node` with `0%` payload decryption.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SframeHeader {
    pub key_id: u32,
    pub counter: u64,
    pub header_len: usize,
}

/// Parses the cleartext [`SframeHeader`] from a wire frame without needing any secret key.
///
/// Used by `chat-sfu-node` or diagnostics to inspect routing metadata (`key_id`, `counter`).
pub fn parse_sframe_header(packet: &[u8]) -> Result<SframeHeader, E2eeError> {
    let &config = packet
        .first()
        .ok_or(E2eeError::SframeInvalidFrame("empty sframe packet"))?;
    if (config & 0x80) != 0 || (config & SFRAME_HEADER_MARKER_BIT) == 0 {
        return Err(E2eeError::SframeInvalidFrame("invalid header config byte"));
    }
    let kid_len = usize::from((config >> 4) & 0x07) + 1;
    let ctr_len = usize::from(config & 0x07) + 1;
    if kid_len > 4 || ctr_len > 8 {
        return Err(E2eeError::SframeInvalidFrame(
            "header field length out of range",
        ));
    }
    let header_len = 1 + kid_len + ctr_len;
    if packet.len() < header_len.saturating_add(AEAD_TAG_LEN) {
        return Err(E2eeError::SframeInvalidFrame(
            "packet shorter than header + tag",
        ));
    }
    let kid_slice = packet
        .get(1..1 + kid_len)
        .ok_or(E2eeError::SframeInvalidFrame("truncated key_id"))?;
    let ctr_slice = packet
        .get(1 + kid_len..header_len)
        .ok_or(E2eeError::SframeInvalidFrame("truncated counter"))?;

    Ok(SframeHeader {
        key_id: decode_be_u32(kid_slice),
        counter: decode_be_u64(ctr_slice),
        header_len,
    })
}

pub(super) fn encode_sframe_header(key_id: u32, counter: u64) -> Vec<u8> {
    let kid_bytes = encode_compact_be_u32(key_id);
    let ctr_bytes = encode_compact_be_u64(counter);
    let kid_len_bits = u8::try_from(kid_bytes.len().saturating_sub(1)).unwrap_or(0) & 0x07;
    let ctr_len_bits = u8::try_from(ctr_bytes.len().saturating_sub(1)).unwrap_or(0) & 0x07;
    let config = (kid_len_bits << 4) | SFRAME_HEADER_MARKER_BIT | ctr_len_bits;

    let mut out = Vec::with_capacity(1 + kid_bytes.len() + ctr_bytes.len());
    out.push(config);
    out.extend_from_slice(&kid_bytes);
    out.extend_from_slice(&ctr_bytes);
    out
}

pub(super) fn compute_sframe_nonce(
    salt: &[u8; AEAD_NONCE_LEN],
    counter: u64,
) -> [u8; AEAD_NONCE_LEN] {
    let mut nonce = *salt;
    let ctr_be = counter.to_be_bytes();
    for (slot, &b) in nonce.iter_mut().skip(4).zip(ctr_be.iter()) {
        *slot ^= b;
    }
    nonce
}

#[derive(Debug, Default, Clone)]
pub(super) struct ReplayWindow {
    initialized: bool,
    highest: u64,
    bitmap: u128,
}

impl ReplayWindow {
    pub(super) const fn check(&self, counter: u64) -> bool {
        if !self.initialized || counter > self.highest {
            return true;
        }
        let diff = self.highest - counter;
        if diff >= SFRAME_REPLAY_WINDOW_SIZE {
            return false;
        }
        (self.bitmap & (1_u128 << diff)) == 0
    }

    pub(super) const fn record(&mut self, counter: u64) {
        if !self.initialized {
            self.initialized = true;
            self.highest = counter;
            self.bitmap = 1;
            return;
        }
        if counter > self.highest {
            let shift = counter - self.highest;
            self.bitmap = if shift >= SFRAME_REPLAY_WINDOW_SIZE {
                1
            } else {
                (self.bitmap << shift) | 1
            };
            self.highest = counter;
        } else {
            let diff = self.highest - counter;
            if diff < SFRAME_REPLAY_WINDOW_SIZE {
                self.bitmap |= 1_u128 << diff;
            }
        }
    }
}

fn encode_compact_be_u32(value: u32) -> Vec<u8> {
    let bytes = value.to_be_bytes();
    let start = bytes.iter().position(|&b| b != 0).unwrap_or(3);
    bytes.get(start..).unwrap_or(&bytes[3..]).to_vec()
}

fn encode_compact_be_u64(value: u64) -> Vec<u8> {
    let bytes = value.to_be_bytes();
    let start = bytes.iter().position(|&b| b != 0).unwrap_or(7);
    bytes.get(start..).unwrap_or(&bytes[7..]).to_vec()
}

fn decode_be_u32(slice: &[u8]) -> u32 {
    let mut acc = 0_u32;
    for &b in slice {
        acc = (acc << 8) | u32::from(b);
    }
    acc
}

fn decode_be_u64(slice: &[u8]) -> u64 {
    let mut acc = 0_u64;
    for &b in slice {
        acc = (acc << 8) | u64::from(b);
    }
    acc
}
