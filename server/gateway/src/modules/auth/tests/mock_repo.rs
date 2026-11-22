use std::collections::HashMap;
use std::sync::Mutex;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use uuid::Uuid;

use chat_common::error::AppError;

use super::super::{
    AuthRepository, AuthUserDto, LoginSessionOutcome, LoginSessionParams, LoginUserRecord,
    RefreshTokenOutcome, RegisterParams, RevokedDeviceVersion, constant_time_eq,
    progressive_lockout_secs,
};

#[derive(Debug)]
pub(super) struct MockUser {
    pub(super) id: Uuid,
    pub(super) username: String,
    pub(super) email: String,
    pub(super) display_name: String,
    pub(super) password_hash: String,
    pub(super) failed_login_count: i16,
    pub(super) locked_until: Option<DateTime<Utc>>,
    pub(super) created_at: DateTime<Utc>,
}

#[derive(Debug)]
pub(super) struct MockDevice {
    pub(super) id: Uuid,
    pub(super) user_id: Uuid,
    pub(super) session_ver: u32,
    pub(super) refresh_token_hash: Option<Vec<u8>>,
    pub(super) refresh_expires_at: Option<DateTime<Utc>>,
    pub(super) revoked_at: Option<DateTime<Utc>>,
}

#[derive(Debug)]
pub(super) struct ResetTokenEntry {
    pub(super) user_id: Uuid,
    pub(super) expires_at: DateTime<Utc>,
    pub(super) used: bool,
}

#[derive(Debug, Default)]
pub(super) struct InMemoryAuthRepo {
    pub(super) users: Mutex<HashMap<Uuid, MockUser>>,
    pub(super) devices: Mutex<HashMap<Uuid, MockDevice>>,
    pub(super) reset_tokens: Mutex<HashMap<Vec<u8>, ResetTokenEntry>>,
    pub(super) valid_invites: Mutex<Vec<String>>,
}

#[async_trait]
impl AuthRepository for InMemoryAuthRepo {
    async fn register_user(&self, params: RegisterParams) -> Result<AuthUserDto, AppError> {
        if params.require_valid_invite {
            let Some(code) = params.invite_code.as_ref() else {
                return Err(AppError::Forbidden);
            };
            let mut invites = self.valid_invites.lock().unwrap();
            let Some(pos) = invites.iter().position(|c| c == code) else {
                return Err(AppError::Forbidden);
            };
            invites.remove(pos);
        }

        let mut users = self.users.lock().unwrap();
        if users.values().any(|u| {
            u.username.eq_ignore_ascii_case(&params.username)
                || u.email.eq_ignore_ascii_case(&params.email)
        }) {
            return Err(AppError::Conflict {
                message: "already exists".to_owned(),
            });
        }

        users.insert(
            params.user_id,
            MockUser {
                id: params.user_id,
                username: params.username.clone(),
                email: params.email.clone(),
                display_name: params.display_name.clone(),
                password_hash: params.password_hash,
                failed_login_count: 0,
                locked_until: None,
                created_at: params.now,
            },
        );
        drop(users);

        self.devices.lock().unwrap().insert(
            params.device_id,
            MockDevice {
                id: params.device_id,
                user_id: params.user_id,
                session_ver: 1,
                refresh_token_hash: Some(params.refresh_token_hash),
                refresh_expires_at: Some(params.refresh_expires_at),
                revoked_at: None,
            },
        );

        Ok(AuthUserDto {
            id: params.user_id,
            username: params.username,
            email: params.email,
            display_name: params.display_name,
            avatar_media_id: None,
            created_at: params.now,
        })
    }

    async fn find_user_for_login(
        &self,
        identifier: &str,
    ) -> Result<Option<LoginUserRecord>, AppError> {
        let users = self.users.lock().unwrap();
        Ok(users
            .values()
            .find(|u| {
                u.username.eq_ignore_ascii_case(identifier)
                    || u.email.eq_ignore_ascii_case(identifier)
            })
            .map(|u| LoginUserRecord {
                id: u.id,
                username: u.username.clone(),
                email: u.email.clone(),
                display_name: u.display_name.clone(),
                avatar_media_id: None,
                password_hash: u.password_hash.clone(),
                status: "ACTIVE".to_owned(),
                failed_login_count: u.failed_login_count,
                locked_until: u.locked_until,
                created_at: u.created_at,
            }))
    }

    async fn record_failed_login(
        &self,
        user_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<(i16, Option<DateTime<Utc>>), AppError> {
        let mut users = self.users.lock().unwrap();
        let user = users.get_mut(&user_id).unwrap();
        user.failed_login_count += 1;
        let locked = progressive_lockout_secs(user.failed_login_count)
            .map(|s| now + chrono::Duration::seconds(s));
        user.locked_until = locked;
        Ok((user.failed_login_count, locked))
    }

    async fn complete_login_session(
        &self,
        params: LoginSessionParams,
    ) -> Result<LoginSessionOutcome, AppError> {
        if let Some(u) = self.users.lock().unwrap().get_mut(&params.user_id) {
            u.failed_login_count = 0;
            u.locked_until = None;
        }
        let device_id = params.requested_device_id.unwrap_or_else(Uuid::now_v7);
        self.devices.lock().unwrap().insert(
            device_id,
            MockDevice {
                id: device_id,
                user_id: params.user_id,
                session_ver: 1,
                refresh_token_hash: Some(params.refresh_token_hash),
                refresh_expires_at: Some(params.refresh_expires_at),
                revoked_at: None,
            },
        );
        Ok(LoginSessionOutcome {
            device_id,
            session_ver: 1,
            superseded_session_ver: None,
        })
    }

    async fn rotate_refresh_token(
        &self,
        device_id: Uuid,
        incoming_hash: &[u8],
        new_hash: &[u8],
        new_expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<RefreshTokenOutcome, AppError> {
        let mut devices = self.devices.lock().unwrap();
        let Some(dev) = devices.get_mut(&device_id) else {
            return Ok(RefreshTokenOutcome::ExpiredOrMissing);
        };
        if dev.revoked_at.is_some() {
            return Ok(RefreshTokenOutcome::AlreadyRevoked);
        }
        let Some(stored) = dev.refresh_token_hash.as_ref() else {
            return Ok(RefreshTokenOutcome::ExpiredOrMissing);
        };
        if dev.refresh_expires_at.is_none_or(|e| e <= now) {
            return Ok(RefreshTokenOutcome::ExpiredOrMissing);
        }
        if !constant_time_eq(stored, incoming_hash) {
            let revoked_sver = dev.session_ver;
            dev.revoked_at = Some(now);
            dev.refresh_token_hash = None;
            dev.session_ver += 1;
            return Ok(RefreshTokenOutcome::ReusedCompromised {
                user_id: dev.user_id,
                revoked_session_ver: revoked_sver,
            });
        }
        dev.refresh_token_hash = Some(new_hash.to_vec());
        dev.refresh_expires_at = Some(new_expires_at);
        Ok(RefreshTokenOutcome::Rotated {
            user_id: dev.user_id,
            session_ver: dev.session_ver,
        })
    }

    async fn logout_device(
        &self,
        user_id: Uuid,
        device_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<Option<u32>, AppError> {
        let mut devices = self.devices.lock().unwrap();
        let Some(dev) = devices.get_mut(&device_id) else {
            return Ok(None);
        };
        if dev.user_id != user_id || dev.revoked_at.is_some() {
            return Ok(None);
        }
        let old = dev.session_ver;
        dev.revoked_at = Some(now);
        dev.refresh_token_hash = None;
        dev.session_ver += 1;
        Ok(Some(old))
    }

    async fn get_password_hash(&self, user_id: Uuid) -> Result<Option<String>, AppError> {
        Ok(self
            .users
            .lock()
            .unwrap()
            .get(&user_id)
            .map(|u| u.password_hash.clone()))
    }

    async fn change_password_and_revoke_others(
        &self,
        user_id: Uuid,
        current_device_id: Uuid,
        new_password_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Vec<RevokedDeviceVersion>, AppError> {
        if let Some(u) = self.users.lock().unwrap().get_mut(&user_id) {
            u.password_hash = new_password_hash.to_owned();
        }
        let mut revoked = Vec::new();
        for dev in self.devices.lock().unwrap().values_mut() {
            if dev.user_id == user_id && dev.id != current_device_id && dev.revoked_at.is_none() {
                let old = dev.session_ver;
                dev.revoked_at = Some(now);
                dev.refresh_token_hash = None;
                dev.session_ver += 1;
                revoked.push(RevokedDeviceVersion {
                    device_id: dev.id,
                    session_ver: old,
                });
            }
        }
        Ok(revoked)
    }

    async fn create_email_reset_token(
        &self,
        email: &str,
        token_hash: &[u8],
        expires_at: DateTime<Utc>,
    ) -> Result<Option<Uuid>, AppError> {
        let uid = self
            .users
            .lock()
            .unwrap()
            .values()
            .find(|u| u.email.eq_ignore_ascii_case(email))
            .map(|u| u.id);
        if let Some(id) = uid {
            self.reset_tokens.lock().unwrap().insert(
                token_hash.to_vec(),
                ResetTokenEntry {
                    user_id: id,
                    expires_at,
                    used: false,
                },
            );
        }
        Ok(uid)
    }

    async fn reset_password_with_token(
        &self,
        token_hash: &[u8],
        new_password_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<(Uuid, Vec<RevokedDeviceVersion>)>, AppError> {
        let user_id = {
            let mut tokens = self.reset_tokens.lock().unwrap();
            let Some(entry) = tokens.get_mut(token_hash) else {
                return Ok(None);
            };
            if entry.used || entry.expires_at <= now {
                return Ok(None);
            }
            entry.used = true;
            entry.user_id
        };
        if let Some(u) = self.users.lock().unwrap().get_mut(&user_id) {
            u.password_hash = new_password_hash.to_owned();
            u.failed_login_count = 0;
            u.locked_until = None;
        }
        let mut revoked = Vec::new();
        for dev in self.devices.lock().unwrap().values_mut() {
            if dev.user_id == user_id && dev.revoked_at.is_none() {
                let old = dev.session_ver;
                dev.revoked_at = Some(now);
                dev.refresh_token_hash = None;
                dev.session_ver += 1;
                revoked.push(RevokedDeviceVersion {
                    device_id: dev.id,
                    session_ver: old,
                });
            }
        }
        Ok(Some((user_id, revoked)))
    }
}
