//! Authentication, password recovery, device revocation, push token, and account deletion FRB v2 APIs.

use chrono::Utc;

use crate::secrets::{KEY_REFRESH_TOKEN, SecretString};
use crate::storage::UserCacheRecord;
use crate::transport::{
    AuthSessionResponse, ChangePasswordRequest, DeleteAccountRequest, ForgotPasswordRequest,
    LoginRequest, RegisterRequest, ResetPasswordRequest, UpdatePushTokensRequest,
};

use super::dto::{ConnectionStateDto, CoreEvent};
use super::dto_auth::{
    AuthConfigDto, AuthSessionDto, DeviceDto, LoginInput, RegisterInput, UserProfileDto,
};
use super::error::{CoreError, CoreErrorCode};
use super::mappers::{map_auth_config, map_auth_session, map_device};
use super::phase4_e2ee_pipeline::{ensure_persisted_e2ee_keys, spawn_sync_e2ee_prekey_bundle};
use super::runtime::{
    META_CURRENT_USER_ID, META_DB_OWNER_USER_ID, META_DEVICE_ID, get_runtime, publish_event,
};
use super::runtime_wipe::{clear_all_user_secrets, wipe_and_reopen_local_storage};

/// Fetches server signup mode (`allow_public_signup`) and attachment/text byte limits (`HRK-G2-03`).
pub async fn get_auth_config() -> Result<AuthConfigDto, CoreError> {
    let rt = get_runtime()?;
    let resp = rt.http().get_auth_config().await?;
    Ok(map_auth_config(&resp))
}

/// Registers a new user account, wipes prior owner's local storage if switching accounts,
/// persists credentials in `SecretStore`, and connects WebSocket.
pub async fn auth_register(req: RegisterInput) -> Result<AuthSessionDto, CoreError> {
    if req.username.trim().is_empty()
        || req.email.trim().is_empty()
        || req.password.is_empty()
        || req.display_name.trim().is_empty()
    {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let resp = {
        let rt = get_runtime()?;
        let http_req = RegisterRequest {
            username: req.username,
            email: req.email,
            password: req.password,
            display_name: req.display_name,
            device_name: rt.config().device_name.clone(),
            platform: rt.config().platform.as_wire_str().to_owned(),
            app_version: rt.config().app_version.clone(),
            invite_code: req.invite_code,
        };
        rt.http().auth_register(&http_req).await?
    };
    complete_authenticated_session(resp).await
}

/// Authenticates an existing user, wipes prior owner's local storage if switching accounts while
/// preserving the new user's session tokens, and connects WebSocket (`STO-07`, `HRK-W51-06`).
pub async fn auth_login(req: LoginInput) -> Result<AuthSessionDto, CoreError> {
    if req.identifier.trim().is_empty() || req.password.is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let resp = {
        let rt = get_runtime()?;
        let http_req = LoginRequest {
            identifier: req.identifier,
            password: req.password,
            device_id: rt.http().current_device_id(),
            device_name: rt.config().device_name.clone(),
            platform: rt.config().platform.as_wire_str().to_owned(),
            app_version: rt.config().app_version.clone(),
        };
        rt.http().auth_login(&http_req).await?
    };
    complete_authenticated_session(resp).await
}

async fn complete_authenticated_session(
    resp: AuthSessionResponse,
) -> Result<AuthSessionDto, CoreError> {
    let (prev_owner, prev_device_id) = {
        let rt = get_runtime()?;
        let owner = match rt.read_non_empty_meta(META_DB_OWNER_USER_ID).await? {
            Some(uid) => Some(uid),
            None => rt.read_non_empty_meta(META_CURRENT_USER_ID).await?,
        };
        let dev = rt.read_non_empty_meta(META_DEVICE_ID).await?;
        (owner, dev)
    };

    if prev_owner.as_deref().is_some_and(|old| old != resp.user.id) {
        wipe_previous_owner_preserving_new_session(
            prev_owner.as_deref(),
            prev_device_id.as_deref(),
            &resp,
        )
        .await?;
    }

    let rt = get_runtime()?;
    rt.persist_session_identity(&resp.user.id, &resp.device_id)
        .await?;
    let _ = rt
        .storage()
        .writer()
        .upsert_user_cache(UserCacheRecord {
            id: resp.user.id.clone(),
            username: resp.user.username.clone(),
            display_name: resp.user.display_name.clone(),
            avatar_media_id: resp.user.avatar_media_id.clone(),
            is_blocked: false,
            updated_at_ms: Utc::now().timestamp_millis(),
        })
        .await;
    let _ = ensure_persisted_e2ee_keys(
        rt.phase4(),
        rt.secret_store(),
        &resp.user.id,
        &resp.device_id,
    );
    spawn_sync_e2ee_prekey_bundle(&rt);
    rt.spawn_connect_ws_if_ready();
    Ok(map_auth_session(resp))
}

async fn wipe_previous_owner_preserving_new_session(
    prev_owner: Option<&str>,
    prev_device_id: Option<&str>,
    resp: &AuthSessionResponse,
) -> Result<(), CoreError> {
    // Capture User B's fresh session credentials in local RAM before wiping User A's secrets & DB.
    let new_access = resp.access_token.clone();
    let new_access_ttl = resp.access_expires_in_secs;
    let new_refresh = resp.refresh_token.clone();
    let new_device_id = resp.device_id.clone();

    {
        let old_rt = get_runtime()?;
        clear_all_user_secrets(&old_rt, prev_owner, prev_device_id);
        old_rt.http().clear_device_id();
    }

    wipe_and_reopen_local_storage(None).await?;

    let fresh_rt = get_runtime()?;
    fresh_rt
        .secret_store()
        .set_secret(KEY_REFRESH_TOKEN, &SecretString::new(new_refresh))
        .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
    fresh_rt
        .http()
        .set_session_credentials(None, Some(new_device_id));
    fresh_rt
        .http()
        .set_access_token_with_ttl(SecretString::new(new_access), new_access_ttl);
    Ok(())
}

/// Restores a previously authenticated session from local `SQLite` + `SecretStore` (`<= 50 ms`,
/// 100% offline-capable) and kicks off background token refresh + WebSocket sync (`BLK-G3-02`).
pub async fn auth_restore_session() -> Result<Option<AuthSessionDto>, CoreError> {
    let rt = get_runtime()?;
    let Some(user_id) = rt.read_non_empty_meta(META_CURRENT_USER_ID).await? else {
        rt.set_current_user_id(None);
        return Ok(None);
    };
    let Some(device_id) = rt.read_non_empty_meta(META_DEVICE_ID).await? else {
        return Ok(None);
    };

    if !rt.has_refresh_token()? {
        if rt.config().platform.is_mobile() {
            rt.set_current_user_id(None);
        } else {
            rt.clear_session_identity().await;
        }
        return Ok(None);
    }

    rt.set_current_user_id(Some(user_id.clone()));
    if rt.http().current_device_id().is_none() {
        rt.http()
            .set_session_credentials(rt.http().current_access_token(), Some(device_id.clone()));
    }

    let user = load_restored_user_profile(&rt, &user_id).await?;
    let _ = ensure_persisted_e2ee_keys(rt.phase4(), rt.secret_store(), &user_id, &device_id);
    spawn_sync_e2ee_prekey_bundle(&rt);
    rt.spawn_connect_ws_if_ready();
    Ok(Some(AuthSessionDto { user, device_id }))
}

async fn load_restored_user_profile(
    rt: &super::runtime::CoreRuntime,
    user_id: &str,
) -> Result<UserProfileDto, CoreError> {
    let profile = match rt.storage().reader().get_user_cache(user_id).await? {
        Some(cached) => UserProfileDto {
            id: cached.id,
            username: cached.username,
            display_name: cached.display_name,
            email: None,
            avatar_media_id: cached.avatar_media_id,
        },
        None => UserProfileDto {
            id: user_id.to_owned(),
            username: user_id.to_owned(),
            display_name: user_id.to_owned(),
            email: None,
            avatar_media_id: None,
        },
    };
    Ok(profile)
}

/// Logs out the current device, revoking its session on server and clearing local credentials
/// including `META_DEVICE_ID` and `HttpClient::clear_device_id` (`HRK-W51-06`).
pub async fn auth_logout() -> Result<(), CoreError> {
    let rt = get_runtime()?;
    let res = rt.http().auth_logout().await;
    rt.clear_session_identity().await;
    let _ = rt
        .storage()
        .writer()
        .delete_local_meta(META_DEVICE_ID)
        .await;
    rt.http().clear_device_id();
    rt.clear_ws().await;
    rt.wake_ws_supervisor();
    publish_event(CoreEvent::ConnectionStateChanged {
        state: ConnectionStateDto::Offline,
    });
    res.map_err(CoreError::from)
}

/// Changes the current user's password (revoking all other active devices on the server).
pub async fn auth_change_password(current_pw: String, new_pw: String) -> Result<(), CoreError> {
    if current_pw.is_empty() || new_pw.is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let req = ChangePasswordRequest {
        current_password: current_pw,
        new_password: new_pw,
    };
    rt.http().auth_change_password(&req).await?;
    Ok(())
}

/// Requests a neutral anti-enumeration password reset email (`US-003`).
pub async fn auth_forgot_password(email: String) -> Result<(), CoreError> {
    if email.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let req = ForgotPasswordRequest { email };
    rt.http().auth_forgot_password(&req).await?;
    Ok(())
}

/// Completes a password reset using a one-time reset token from Email or `admin-cli`.
pub async fn auth_reset_password(reset_token: String, new_pw: String) -> Result<(), CoreError> {
    if reset_token.trim().is_empty() || new_pw.is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let req = ResetPasswordRequest {
        reset_token,
        new_password: new_pw,
    };
    rt.http().auth_reset_password(&req).await?;
    Ok(())
}

/// Lists all active devices for the authenticated user (`US-002`).
pub async fn list_devices() -> Result<Vec<DeviceDto>, CoreError> {
    let rt = get_runtime()?;
    let resp = rt.http().list_devices().await?;
    Ok(resp.devices.into_iter().map(map_device).collect())
}

/// Revokes a target device session immediately across both HTTP & WebSocket (`US-002`).
pub async fn revoke_device(device_id: String) -> Result<(), CoreError> {
    if device_id.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    rt.http().revoke_device(&device_id).await?;
    Ok(())
}

/// Updates APNs / `PushKit` `VoIP` / FCM push notification tokens for the current device.
pub async fn update_push_tokens(
    push_token: Option<String>,
    voip_push_token: Option<String>,
) -> Result<(), CoreError> {
    let rt = get_runtime()?;
    let req = UpdatePushTokensRequest {
        push_token,
        voip_push_token,
    };
    rt.http().update_push_tokens(&req).await?;
    Ok(())
}

/// Permanently deletes the authenticated user's account (`DELETE /api/v1/users/me`, `US-006`).
///
/// Once the server confirms `204 No Content`, clears all `SecretStore` secrets, drops the active
/// runtime cleanly, wipes local `SQLite` + `media_cache` + `ios_nse_spool`, and reopens a clean
/// local database (`STO-07`, `HRK-W51-06`).
pub async fn delete_account(current_password: String) -> Result<(), CoreError> {
    if current_password.is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    {
        let rt = get_runtime()?;
        let req = DeleteAccountRequest { current_password };
        rt.http().delete_account(&req).await?;
        let owner_user_id = rt.current_user_id();
        let owner_device_id = rt.http().current_device_id();
        rt.clear_session_identity().await;
        let _ = rt
            .storage()
            .writer()
            .delete_local_meta(META_DEVICE_ID)
            .await;
        let _ = rt
            .storage()
            .writer()
            .delete_local_meta(META_DB_OWNER_USER_ID)
            .await;
        clear_all_user_secrets(&rt, owner_user_id.as_deref(), owner_device_id.as_deref());
        rt.http().clear_device_id();
    }
    wipe_and_reopen_local_storage(None).await?;
    publish_event(CoreEvent::ConnectionStateChanged {
        state: ConnectionStateDto::Offline,
    });
    Ok(())
}
