//! Auth, signup (`ALLOW_PUBLIC_SIGNUP`), login lockout, refresh rotation/reuse & password module (`WP-02`).

mod crypto;
mod domain;
mod handlers;
mod repo;
mod types;

pub use domain::{constant_time_eq, progressive_lockout_secs};
pub use handlers::{
    AuthState, change_password, forgot_password, get_auth_config, login, logout, refresh, register,
    reset_password, router,
};
pub use repo::{
    AuthRepository, NoopPasswordResetNotifier, PasswordResetNotifier, PgAuthRepository,
};
pub use types::{
    ARGON2_M_COST_KIB, ARGON2_P_COST, ARGON2_T_COST, AuthConfigResponse, AuthSessionResponse,
    AuthUserDto, ChangePasswordRequest, ForgotPasswordRequest, ForgotPasswordResponse,
    LOCKOUT_THRESHOLD, LoginRequest, LoginSessionOutcome, LoginSessionParams, LoginUserRecord,
    MAX_PASSWORD_LEN, MIN_PASSWORD_LEN, REFRESH_TOKEN_TTL_DAYS, RESET_TOKEN_TTL_MINUTES,
    RefreshRequest, RefreshResponse, RefreshTokenOutcome, RegisterParams, RegisterRequest,
    ResetPasswordRequest, RevokedDeviceVersion,
};

#[cfg(test)]
mod tests;
