//! 60-Digit symmetric Safety Number & Identity Key-Change trust store (`US-033` AC#1, AC#3).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::error::E2eeError;

const SAFETY_NUMBER_VERSION: u16 = 1;
const SAFETY_NUMBER_ITERATIONS: usize = 5_200;
const HALF_DIGITS_GROUPS: usize = 6;
const GROUP_MODULUS: u64 = 100_000;

/// Peer identity verification status matching `database-design.md` `e2ee_peer_identities`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PeerIdentityTrustStatus {
    /// Trust On First Use (initial key recorded, not yet manually verified).
    Tofu,
    /// User verified the 60-digit Safety Number / QR fingerprint.
    Verified,
    /// Peer identity key changed; user must acknowledge warning before trusting new key.
    KeyChangedUnacked,
}

/// Deterministic symmetric 60-digit Safety Number (12 groups of 5 digits) & QR fingerprint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SafetyNumber {
    /// 12 space-separated groups of 5 digits (60 digits total, e.g. `"12345 67890 ..."`).
    pub numeric_60_digits: String,
    /// Canonical 64-character lowercase SHA-256 hex fingerprint for QR verification.
    pub fingerprint_hex: String,
}

impl SafetyNumber {
    /// Returns the raw 60 digits with whitespace stripped.
    #[must_use]
    pub fn compact_digits(&self) -> String {
        self.numeric_60_digits
            .chars()
            .filter(char::is_ascii_digit)
            .collect()
    }
}

/// Public identity descriptor of a single party used for Safety Number & Key Change tracking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityDescriptor<'a> {
    pub user_id: &'a str,
    pub identity_sign_pub: &'a [u8; 32],
    pub identity_dh_pub: &'a [u8; 32],
}

/// Event emitted when a peer device's Identity Key changes (`US-033` AC#3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyChangeEvent {
    pub peer_user_id: String,
    pub peer_device_id: String,
    pub previous_key_version: u32,
    pub new_key_version: u32,
    pub previous_fingerprint_hex: String,
    pub new_fingerprint_hex: String,
    pub new_safety_number: SafetyNumber,
    pub detected_at_ms: i64,
}

/// Persisted trust record for a peer `(peer_user_id, peer_device_id)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerIdentityRecord {
    pub peer_user_id: String,
    pub peer_device_id: String,
    pub identity_sign_pub: [u8; 32],
    pub identity_dh_pub: [u8; 32],
    pub identity_key_version: u32,
    pub safety_number: SafetyNumber,
    pub trust_status: PeerIdentityTrustStatus,
    pub first_seen_at_ms: i64,
    pub verified_at_ms: Option<i64>,
    pub key_changed_at_ms: Option<i64>,
}

/// In-memory trust store tracking peer identities, Safety Numbers & unacknowledged key changes.
#[derive(Debug, Clone)]
pub struct IdentityTrustStore {
    local_user_id: String,
    local_sign_pub: [u8; 32],
    local_dh_pub: [u8; 32],
    peers: BTreeMap<(String, String), PeerIdentityRecord>,
}

impl IdentityTrustStore {
    /// Creates a trust store anchored to the local user's long-term identity keys.
    #[must_use]
    pub fn new(
        local_user_id: impl Into<String>,
        local_sign_pub: [u8; 32],
        local_dh_pub: [u8; 32],
    ) -> Self {
        Self {
            local_user_id: local_user_id.into(),
            local_sign_pub,
            local_dh_pub,
            peers: BTreeMap::new(),
        }
    }

    /// Registers a peer's identity key (TOFU) or detects an identity key change (`US-033` AC#3).
    ///
    /// Returns `Ok(Some(KeyChangeEvent))` when an existing peer device presents a different key.
    pub fn observe_peer_identity(
        &mut self,
        peer_user_id: &str,
        peer_device_id: &str,
        identity_sign_pub: [u8; 32],
        identity_dh_pub: [u8; 32],
        now_ms: i64,
    ) -> Option<KeyChangeEvent> {
        let local_desc = IdentityDescriptor {
            user_id: &self.local_user_id,
            identity_sign_pub: &self.local_sign_pub,
            identity_dh_pub: &self.local_dh_pub,
        };
        let peer_desc = IdentityDescriptor {
            user_id: peer_user_id,
            identity_sign_pub: &identity_sign_pub,
            identity_dh_pub: &identity_dh_pub,
        };
        let safety_number = compute_safety_number(&local_desc, &peer_desc);
        let key = (peer_user_id.to_owned(), peer_device_id.to_owned());

        if let Some(existing) = self.peers.get_mut(&key) {
            if existing.identity_sign_pub == identity_sign_pub
                && existing.identity_dh_pub == identity_dh_pub
            {
                return None;
            }
            let prev_version = existing.identity_key_version;
            let prev_fp = existing.safety_number.fingerprint_hex.clone();
            existing.identity_sign_pub = identity_sign_pub;
            existing.identity_dh_pub = identity_dh_pub;
            existing.identity_key_version = prev_version.saturating_add(1);
            existing.safety_number = safety_number.clone();
            existing.trust_status = PeerIdentityTrustStatus::KeyChangedUnacked;
            existing.verified_at_ms = None;
            existing.key_changed_at_ms = Some(now_ms);
            return Some(KeyChangeEvent {
                peer_user_id: peer_user_id.to_owned(),
                peer_device_id: peer_device_id.to_owned(),
                previous_key_version: prev_version,
                new_key_version: existing.identity_key_version,
                previous_fingerprint_hex: prev_fp,
                new_fingerprint_hex: safety_number.fingerprint_hex.clone(),
                new_safety_number: safety_number,
                detected_at_ms: now_ms,
            });
        }

        self.peers.insert(
            key,
            PeerIdentityRecord {
                peer_user_id: peer_user_id.to_owned(),
                peer_device_id: peer_device_id.to_owned(),
                identity_sign_pub,
                identity_dh_pub,
                identity_key_version: 1,
                safety_number,
                trust_status: PeerIdentityTrustStatus::Tofu,
                first_seen_at_ms: now_ms,
                verified_at_ms: None,
                key_changed_at_ms: None,
            },
        );
        None
    }

    /// Blocks sending/trusting a peer device if it has an unacknowledged identity key change.
    pub fn ensure_trusted(
        &self,
        peer_user_id: &str,
        peer_device_id: &str,
    ) -> Result<(), E2eeError> {
        let key = (peer_user_id.to_owned(), peer_device_id.to_owned());
        if let Some(record) = self.peers.get(&key)
            && record.trust_status == PeerIdentityTrustStatus::KeyChangedUnacked
        {
            return Err(E2eeError::KeyChangeUnacknowledged {
                peer_user_id: peer_user_id.to_owned(),
                peer_device_id: peer_device_id.to_owned(),
            });
        }
        Ok(())
    }

    /// Acknowledges a peer key change so communication may resume under TOFU status.
    pub fn acknowledge_key_change(
        &mut self,
        peer_user_id: &str,
        peer_device_id: &str,
    ) -> Result<(), E2eeError> {
        let record = self.peer_mut(peer_user_id, peer_device_id)?;
        if record.trust_status == PeerIdentityTrustStatus::KeyChangedUnacked {
            record.trust_status = PeerIdentityTrustStatus::Tofu;
        }
        Ok(())
    }

    /// Marks a peer device as `VERIFIED` after comparing the expected QR/Safety Number fingerprint.
    pub fn mark_verified(
        &mut self,
        peer_user_id: &str,
        peer_device_id: &str,
        expected_fingerprint_hex: &str,
        now_ms: i64,
    ) -> Result<(), E2eeError> {
        let record = self.peer_mut(peer_user_id, peer_device_id)?;
        if !record
            .safety_number
            .fingerprint_hex
            .eq_ignore_ascii_case(expected_fingerprint_hex.trim())
        {
            return Err(E2eeError::FingerprintMismatch);
        }
        record.trust_status = PeerIdentityTrustStatus::Verified;
        record.verified_at_ms = Some(now_ms);
        Ok(())
    }

    /// Looks up the current trust record for a peer device.
    #[must_use]
    pub fn get_peer(
        &self,
        peer_user_id: &str,
        peer_device_id: &str,
    ) -> Option<&PeerIdentityRecord> {
        self.peers
            .get(&(peer_user_id.to_owned(), peer_device_id.to_owned()))
    }

    /// Looks up the first recorded device identity for `peer_user_id`, if any.
    #[must_use]
    pub fn get_first_peer_for_user(&self, peer_user_id: &str) -> Option<&PeerIdentityRecord> {
        self.peers
            .values()
            .find(|record| record.peer_user_id == peer_user_id)
    }

    /// Returns `true` if any known device for `peer_user_id` has an unacknowledged key change.
    #[must_use]
    pub fn has_unacked_key_change(&self, peer_user_id: &str) -> bool {
        self.peers.values().any(|record| {
            record.peer_user_id == peer_user_id
                && record.trust_status == PeerIdentityTrustStatus::KeyChangedUnacked
        })
    }

    fn peer_mut(
        &mut self,
        peer_user_id: &str,
        peer_device_id: &str,
    ) -> Result<&mut PeerIdentityRecord, E2eeError> {
        self.peers
            .get_mut(&(peer_user_id.to_owned(), peer_device_id.to_owned()))
            .ok_or(E2eeError::InvalidPublicKey)
    }
}

/// Computes a deterministic, order-independent 60-digit Safety Number (`12` groups of `5` digits)
/// and canonical SHA-256 hex QR fingerprint between two parties (`US-033` AC#1).
#[must_use]
pub fn compute_safety_number(
    party_a: &IdentityDescriptor<'_>,
    party_b: &IdentityDescriptor<'_>,
) -> SafetyNumber {
    let hash_a = compute_party_digest(party_a);
    let hash_b = compute_party_digest(party_b);
    let (first_hash, second_hash) = if hash_a <= hash_b {
        (hash_a, hash_b)
    } else {
        (hash_b, hash_a)
    };

    let mut groups = Vec::with_capacity(HALF_DIGITS_GROUPS * 2);
    append_digest_groups(&first_hash, &mut groups);
    append_digest_groups(&second_hash, &mut groups);

    let mut fp_hasher = Sha256::new();
    fp_hasher.update(b"chat-e2ee-v1-safety-fp");
    fp_hasher.update(first_hash);
    fp_hasher.update(second_hash);
    let fingerprint_hex = hex::encode(fp_hasher.finalize());

    SafetyNumber {
        numeric_60_digits: groups.join(" "),
        fingerprint_hex,
    }
}

fn compute_party_digest(party: &IdentityDescriptor<'_>) -> [u8; 32] {
    let mut seed = Vec::with_capacity(2 + 64 + party.user_id.len());
    seed.extend_from_slice(&SAFETY_NUMBER_VERSION.to_be_bytes());
    seed.extend_from_slice(party.identity_sign_pub);
    seed.extend_from_slice(party.identity_dh_pub);
    seed.extend_from_slice(party.user_id.as_bytes());

    let mut digest = [0_u8; 32];
    let initial = Sha256::digest(&seed);
    digest.copy_from_slice(&initial);

    for _ in 1..SAFETY_NUMBER_ITERATIONS {
        let mut hasher = Sha256::new();
        hasher.update(digest);
        hasher.update(party.identity_sign_pub);
        hasher.update(party.identity_dh_pub);
        let next = hasher.finalize();
        digest.copy_from_slice(&next);
    }
    digest
}

fn append_digest_groups(digest: &[u8; 32], out: &mut Vec<String>) {
    for chunk in digest.chunks_exact(5).take(HALF_DIGITS_GROUPS) {
        let mut padded = [0_u8; 8];
        if let Some(tail) = padded.get_mut(3..8) {
            tail.copy_from_slice(chunk);
        }
        let value = u64::from_be_bytes(padded) % GROUP_MODULUS;
        out.push(format!("{value:05}"));
    }
}

#[cfg(test)]
#[path = "identity_tests.rs"]
mod tests;
