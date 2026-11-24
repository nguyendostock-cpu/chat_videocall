//! Pure Functional Core for invite code generation, pair keys and redemption rules (`US-005`).

use chrono::{DateTime, Utc};
use ring::rand::{SecureRandom as _, SystemRandom};
use uuid::Uuid;

use chat_common::error::AppError;
use chat_proto::v1 as proto;

/// Deterministic `direct_pair_key` (`min_uuid:max_uuid`, max 73 chars) matching `conversations`.
#[must_use]
pub fn canonical_direct_pair_key(a: Uuid, b: Uuid) -> String {
    if a <= b {
        format!("{a}:{b}")
    } else {
        format!("{b}:{a}")
    }
}

/// Validates that an invite row is neither revoked, expired, nor exhausted at `now`.
pub(crate) fn ensure_invite_redeemable(
    revoked_at: Option<DateTime<Utc>>,
    expires_at: DateTime<Utc>,
    max_uses: Option<i32>,
    used_count: i32,
    now: DateTime<Utc>,
) -> Result<(), AppError> {
    if revoked_at.is_some() || expires_at <= now || max_uses.is_some_and(|max| used_count >= max) {
        return Err(AppError::Conflict {
            message: "Invite code is expired, revoked, or exhausted".to_owned(),
        });
    }
    Ok(())
}

/// Generates a 16-character unambiguous Crockford-style invite code using OS CSPRNG (`SEC-G2-L02`).
#[must_use]
pub(crate) fn generate_invite_code() -> String {
    const ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut raw = [0_u8; 16];
    if SystemRandom::new().fill(&mut raw).is_err() {
        raw.copy_from_slice(Uuid::new_v4().as_bytes());
    }
    let mut out = String::with_capacity(16);
    for byte in raw {
        let idx = usize::from(byte & 0x1F);
        if let Some(&ch) = ALPHABET.get(idx) {
            out.push(char::from(ch));
        }
    }
    out
}

/// Builds a `MEMBER_ADDED` conversation event emitted when a user joins a group via invite.
#[must_use]
pub(crate) fn build_member_added_event(
    conversation_id: Uuid,
    user_id: Uuid,
) -> proto::ConversationEvent {
    proto::ConversationEvent {
        conversation_id: conversation_id.to_string(),
        event_kind: "MEMBER_ADDED".to_owned(),
        actor_user_id: user_id.to_string(),
        target_user_id: user_id.to_string(),
        new_role: proto::MemberRole::Member as i32,
        new_title: String::new(),
        timeline_epoch: 0,
        seq_id: 0,
    }
}
