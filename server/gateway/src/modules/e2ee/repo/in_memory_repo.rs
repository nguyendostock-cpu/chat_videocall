//! Deterministic in-memory [`super::E2eeRepository`] for unit tests (`US-033`, `WP-37`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use tokio::sync::Mutex;
use uuid::Uuid;

use chat_common::error::AppError;

use super::super::domain::encode_b64;
use super::super::types::{
    AllocateE2eeMessageInput, AllocateE2eeMessageResult, ConversationE2eeState,
    DevicePrekeyBundleDto, MAX_UNCLAIMED_OPKS_PER_DEVICE, OneTimePrekeyDto,
    PendingSenderKeysResponse, ReceivedSenderKeyDistribution, SENDER_KEY_TTL_DAYS, SignedPrekeyDto,
    UploadPrekeyBundleOutcome, ValidatedPrekeyBundle, ValidatedSenderKeyBatch,
};
use super::E2eeRepository;

#[derive(Debug, Clone)]
struct StoredDeviceBundle {
    registration_id: i32,
    identity_sign_pub: [u8; 32],
    identity_dh_pub: [u8; 32],
    key_version: i32,
    spk_key_id: i32,
    spk_public_key: [u8; 32],
    spk_signature: [u8; 64],
    opks: BTreeMap<i32, ([u8; 32], bool)>,
}

#[derive(Debug, Clone)]
struct StoredSenderKey {
    id: u64,
    conversation_id: Uuid,
    sender_user_id: Uuid,
    sender_device_id: Uuid,
    recipient_user_id: Uuid,
    recipient_device_id: Uuid,
    key_generation: u32,
    sframe_epoch: u32,
    encrypted_payload: Vec<u8>,
    created_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
}

#[derive(Debug, Default)]
struct StoreInner {
    users: HashSet<Uuid>,
    active_devices: HashMap<Uuid, Uuid>,
    blocks: HashSet<(Uuid, Uuid)>,
    members: HashSet<(Uuid, Uuid)>,
    bundles: HashMap<(Uuid, Uuid), StoredDeviceBundle>,
    conv_states: HashMap<Uuid, ConversationE2eeState>,
    sender_keys: Vec<StoredSenderKey>,
    next_sk_id: u64,
    conv_seq: HashMap<Uuid, i64>,
    idempotency: HashMap<(Uuid, Uuid), AllocateE2eeMessageResult>,
    stored_ciphertexts: Vec<(Uuid, i64, Vec<u8>)>,
}

/// Thread-safe in-memory [`E2eeRepository`] for isolated gateway tests.
#[derive(Debug, Default, Clone)]
pub struct InMemoryE2eeRepository {
    inner: Arc<Mutex<StoreInner>>,
}

impl InMemoryE2eeRepository {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn register_device(&self, user_id: Uuid, device_id: Uuid) {
        let mut g = self.inner.lock().await;
        g.users.insert(user_id);
        g.active_devices.insert(device_id, user_id);
    }

    pub async fn revoke_device(&self, device_id: Uuid) {
        self.inner.lock().await.active_devices.remove(&device_id);
    }

    pub async fn block_user(&self, blocker_id: Uuid, target_user_id: Uuid) {
        self.inner
            .lock()
            .await
            .blocks
            .insert((blocker_id, target_user_id));
    }

    pub async fn add_member(&self, conversation_id: Uuid, user_id: Uuid) {
        self.inner
            .lock()
            .await
            .members
            .insert((conversation_id, user_id));
    }

    pub async fn set_conversation_e2ee(&self, conversation_id: Uuid, state: ConversationE2eeState) {
        self.inner
            .lock()
            .await
            .conv_states
            .insert(conversation_id, state);
    }

    pub async fn stored_ciphertexts(&self) -> Vec<(Uuid, i64, Vec<u8>)> {
        self.inner.lock().await.stored_ciphertexts.clone()
    }
}

#[async_trait]
impl E2eeRepository for InMemoryE2eeRepository {
    async fn upsert_prekey_bundle(
        &self,
        user_id: Uuid,
        device_id: Uuid,
        bundle: &ValidatedPrekeyBundle,
        now: DateTime<Utc>,
    ) -> Result<UploadPrekeyBundleOutcome, AppError> {
        let mut g = self.inner.lock().await;
        if g.active_devices.get(&device_id) != Some(&user_id) {
            return Err(AppError::Forbidden);
        }
        let mut next_opks = g
            .bundles
            .get(&(user_id, device_id))
            .map(|b| b.opks.clone())
            .unwrap_or_default();
        for &(key_id, pub_key) in &bundle.one_time_prekeys {
            next_opks.entry(key_id).or_insert((pub_key, false));
        }
        let unclaimed = next_opks.values().filter(|(_, claimed)| !claimed).count();
        if unclaimed > MAX_UNCLAIMED_OPKS_PER_DEVICE {
            return Err(AppError::QuotaExceeded);
        }

        let (key_version, changed) = match g.bundles.get(&(user_id, device_id)) {
            Some(old)
                if old.identity_sign_pub != bundle.identity_sign_pub
                    || old.identity_dh_pub != bundle.identity_dh_pub =>
            {
                (old.key_version.saturating_add(1), true)
            }
            Some(old) => (old.key_version, false),
            None => (1, false),
        };

        g.bundles.insert(
            (user_id, device_id),
            StoredDeviceBundle {
                registration_id: bundle.registration_id,
                identity_sign_pub: bundle.identity_sign_pub,
                identity_dh_pub: bundle.identity_dh_pub,
                key_version,
                spk_key_id: bundle.spk_key_id,
                spk_public_key: bundle.spk_public_key,
                spk_signature: bundle.spk_signature,
                opks: next_opks,
            },
        );
        Ok(UploadPrekeyBundleOutcome {
            identity_key_version: u32::try_from(key_version).unwrap_or(1),
            identity_key_changed: changed,
            signed_prekey_id: u32::try_from(bundle.spk_key_id).unwrap_or(0),
            available_one_time_prekeys: u32::try_from(unclaimed).unwrap_or(0),
            updated_at: now,
        })
    }

    async fn fetch_user_prekey_bundles(
        &self,
        requester_user_id: Uuid,
        target_user_id: Uuid,
        filter_device_id: Option<Uuid>,
        _now: DateTime<Utc>,
    ) -> Result<Vec<DevicePrekeyBundleDto>, AppError> {
        let mut g = self.inner.lock().await;
        if requester_user_id != target_user_id
            && (g.blocks.contains(&(requester_user_id, target_user_id))
                || g.blocks.contains(&(target_user_id, requester_user_id)))
        {
            return Err(AppError::Forbidden);
        }
        if !g.users.contains(&target_user_id) {
            return Err(AppError::NotFound);
        }
        let mut matching_keys: Vec<(Uuid, Uuid)> = g
            .bundles
            .keys()
            .copied()
            .filter(|&(uid, did)| {
                uid == target_user_id
                    && filter_device_id.is_none_or(|want| want == did)
                    && g.active_devices.get(&did) == Some(&target_user_id)
            })
            .collect();
        matching_keys.sort_by_key(|(_, did)| *did);

        let mut out = Vec::with_capacity(matching_keys.len());
        for key in matching_keys {
            if let Some(entry) = g.bundles.get_mut(&key) {
                let claimed_opk = claim_first_opk(&mut entry.opks);
                out.push(DevicePrekeyBundleDto {
                    device_id: key.1,
                    registration_id: u32::try_from(entry.registration_id).unwrap_or(1),
                    identity_key_pub_b64: encode_b64(&entry.identity_sign_pub),
                    identity_dh_pub_b64: encode_b64(&entry.identity_dh_pub),
                    identity_key_version: u32::try_from(entry.key_version).unwrap_or(1),
                    signed_prekey: SignedPrekeyDto {
                        key_id: u32::try_from(entry.spk_key_id).unwrap_or(0),
                        public_key_b64: encode_b64(&entry.spk_public_key),
                        signature_b64: encode_b64(&entry.spk_signature),
                    },
                    one_time_prekey: claimed_opk,
                });
            }
        }
        Ok(out)
    }

    async fn store_sender_key_distributions(
        &self,
        conversation_id: Uuid,
        sender_user_id: Uuid,
        sender_device_id: Uuid,
        batch: &ValidatedSenderKeyBatch,
        now: DateTime<Utc>,
    ) -> Result<u32, AppError> {
        let mut g = self.inner.lock().await;
        if !g.members.contains(&(conversation_id, sender_user_id))
            || g.active_devices.get(&sender_device_id) != Some(&sender_user_id)
        {
            return Err(AppError::Forbidden);
        }
        for item in &batch.distributions {
            if !g
                .members
                .contains(&(conversation_id, item.recipient_user_id))
                || g.active_devices.get(&item.recipient_device_id) != Some(&item.recipient_user_id)
            {
                return Err(AppError::Forbidden);
            }
        }
        let state = g.conv_states.entry(conversation_id).or_default();
        state.e2ee_enabled |= batch.enable_e2ee;
        state.sframe_enabled |= batch.enable_sframe;
        let epoch_u32 = u32::try_from(batch.sframe_epoch).unwrap_or(1);
        state.current_sframe_epoch = state.current_sframe_epoch.max(epoch_u32);

        let key_gen = u32::try_from(batch.key_generation).unwrap_or(1);
        let expires_at = now + Duration::days(SENDER_KEY_TTL_DAYS);
        for item in &batch.distributions {
            g.sender_keys.retain(|row| {
                !(row.conversation_id == conversation_id
                    && row.sender_device_id == sender_device_id
                    && row.recipient_device_id == item.recipient_device_id
                    && row.key_generation == key_gen)
            });
            g.next_sk_id = g.next_sk_id.saturating_add(1);
            let id = g.next_sk_id;
            g.sender_keys.push(StoredSenderKey {
                id,
                conversation_id,
                sender_user_id,
                sender_device_id,
                recipient_user_id: item.recipient_user_id,
                recipient_device_id: item.recipient_device_id,
                key_generation: key_gen,
                sframe_epoch: epoch_u32,
                encrypted_payload: item.encrypted_payload.clone(),
                created_at: now,
                expires_at,
            });
        }
        Ok(u32::try_from(batch.distributions.len()).unwrap_or(u32::MAX))
    }

    async fn fetch_pending_sender_keys(
        &self,
        conversation_id: Uuid,
        recipient_user_id: Uuid,
        recipient_device_id: Uuid,
        since_id: i64,
        limit: i64,
        now: DateTime<Utc>,
    ) -> Result<PendingSenderKeysResponse, AppError> {
        let g = self.inner.lock().await;
        if !g.members.contains(&(conversation_id, recipient_user_id)) {
            return Err(AppError::Forbidden);
        }
        let state = g
            .conv_states
            .get(&conversation_id)
            .copied()
            .unwrap_or_default();
        let since_u64 = u64::try_from(since_id.max(0)).unwrap_or(0);
        let limit_usize = usize::try_from(limit.clamp(1, 200)).unwrap_or(100);
        let distributions: Vec<ReceivedSenderKeyDistribution> = g
            .sender_keys
            .iter()
            .filter(|row| {
                row.conversation_id == conversation_id
                    && row.recipient_user_id == recipient_user_id
                    && row.recipient_device_id == recipient_device_id
                    && row.id > since_u64
                    && row.expires_at > now
            })
            .take(limit_usize)
            .map(|row| ReceivedSenderKeyDistribution {
                id: row.id,
                sender_user_id: row.sender_user_id,
                sender_device_id: row.sender_device_id,
                key_generation: row.key_generation,
                sframe_epoch: row.sframe_epoch,
                encrypted_sender_key_b64: encode_b64(&row.encrypted_payload),
                created_at: row.created_at,
            })
            .collect();
        let next_since_id = distributions.last().map(|d| d.id);
        Ok(PendingSenderKeysResponse {
            conversation_id,
            e2ee_enabled: state.e2ee_enabled,
            sframe_enabled: state.sframe_enabled,
            current_sframe_epoch: state.current_sframe_epoch,
            distributions,
            next_since_id,
        })
    }

    async fn get_conversation_e2ee_state(
        &self,
        conversation_id: Uuid,
    ) -> Result<ConversationE2eeState, AppError> {
        Ok(self
            .inner
            .lock()
            .await
            .conv_states
            .get(&conversation_id)
            .copied()
            .unwrap_or_default())
    }

    async fn allocate_e2ee_message(
        &self,
        input: &AllocateE2eeMessageInput,
    ) -> Result<AllocateE2eeMessageResult, AppError> {
        let mut g = self.inner.lock().await;
        if let Some(existing) = g
            .idempotency
            .get(&(input.conversation_id, input.client_msg_id))
            .cloned()
        {
            return Ok(AllocateE2eeMessageResult {
                deduplicated: true,
                ..existing
            });
        }
        let seq = g.conv_seq.entry(input.conversation_id).or_insert(0);
        *seq = seq.saturating_add(1);
        let assigned = *seq;
        let result = AllocateE2eeMessageResult {
            server_msg_id: Uuid::now_v7(),
            seq_id: assigned,
            timeline_epoch: 1,
            created_at: input.now,
            deduplicated: false,
        };
        g.idempotency
            .insert((input.conversation_id, input.client_msg_id), result.clone());
        g.stored_ciphertexts.push((
            input.conversation_id,
            assigned,
            input.e2ee_ciphertext.clone(),
        ));
        Ok(result)
    }
}

fn claim_first_opk(opks: &mut BTreeMap<i32, ([u8; 32], bool)>) -> Option<OneTimePrekeyDto> {
    let key_id = opks
        .iter()
        .find_map(|(&id, &(_, claimed))| (!claimed).then_some(id))?;
    let (pub_key, claimed) = opks.get_mut(&key_id)?;
    *claimed = true;
    Some(OneTimePrekeyDto {
        key_id: u32::try_from(key_id).unwrap_or(0),
        public_key_b64: encode_b64(pub_key),
    })
}
