use std::io;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};

use chrono::{TimeZone, Utc};
use serde_json::json;
use tracing::info;
use tracing_subscriber::fmt::MakeWriter;
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::security::Redacted;

use super::{AuditAction, AuditEventInput, AuditLogger, InMemoryAuditSink, sanitize_metadata};

#[derive(Clone, Default)]
struct SharedBuf(Arc<Mutex<Vec<u8>>>);

struct BufWriter(Arc<Mutex<Vec<u8>>>);

impl io::Write for BufWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for SharedBuf {
    type Writer = BufWriter;

    fn make_writer(&'a self) -> Self::Writer {
        BufWriter(Arc::clone(&self.0))
    }
}

fn build_test_logger() -> (AuditLogger, Arc<InMemoryAuditSink>) {
    let sink = Arc::new(InMemoryAuditSink::default());
    let fixed_time = Utc.with_ymd_and_hms(2026, 11, 22, 10, 0, 0).unwrap();
    let clock = Arc::new(FixedClock::new(fixed_time));
    let logger = AuditLogger::new(Arc::clone(&sink) as Arc<_>, clock, [42_u8; 32]);
    (logger, sink)
}

#[test]
fn sanitize_metadata_redacts_nested_pii_and_tokens() {
    // Arrange
    let raw = json!({
        "email": "alice@example.com",
        "password": "my-secret-password-123",
        "nested": {
            "refresh_token": "rt_raw_secret",
            "access_token": "eyJ_raw_jwt",
            "device_platform": "LINUX"
        },
        "attempts": 3
    });

    // Act
    let clean = sanitize_metadata(raw);

    // Assert
    let serialized = clean.to_string();
    assert!(!serialized.contains("alice@example.com"));
    assert!(!serialized.contains("my-secret-password-123"));
    assert!(!serialized.contains("rt_raw_secret"));
    assert!(!serialized.contains("eyJ_raw_jwt"));
    assert_eq!(clean["nested"]["device_platform"], "LINUX");
    assert_eq!(clean["attempts"], 3);
}

#[tokio::test]
async fn zero_pii_json_log_scanner_confirms_zero_raw_secrets_in_tracing_output() {
    // Arrange
    let buffer = SharedBuf::default();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_writer(buffer.clone())
        .finish();
    let (logger, sink) = build_test_logger();
    let raw_email = Redacted::new("sensitive.user@example.org".to_owned());
    let raw_password = Redacted::new("CorrectHorseBatteryStaple!".to_owned());
    let raw_refresh = Redacted::new("refresh_secret_987654321".to_owned());
    let raw_access = Redacted::new("jwt_access_secret_abcdef".to_owned());
    let (user_id, device_id) = (Uuid::now_v7(), Uuid::now_v7());

    // Act
    let dispatch = tracing::Dispatch::new(subscriber);
    let guard = tracing::dispatcher::set_default(&dispatch);
    info!(
        service = "gateway",
        email = %raw_email,
        password = ?raw_password,
        refresh_token = %raw_refresh,
        access_token = ?raw_access,
        "auth attempt"
    );
    logger
        .log_event(AuditEventInput {
            actor_user_id: Some(user_id),
            actor_device_id: Some(device_id),
            actor_ip: Some(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 10))),
            action: AuditAction::UserLoggedIn,
            target_type: Some("user_devices"),
            target_id: Some(device_id),
            metadata: json!({
                "email": raw_email.expose(),
                "refresh_token": raw_refresh.expose(),
                "platform": "WINDOWS"
            }),
        })
        .await;
    drop(guard);

    // Assert
    let log_text = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
    for secret in [
        "sensitive.user@example.org",
        "CorrectHorseBatteryStaple!",
        "refresh_secret_987654321",
        "jwt_access_secret_abcdef",
    ] {
        assert!(!log_text.contains(secret));
    }
    assert!(log_text.contains("[REDACTED]"));
    let recorded = sink.snapshot();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].action, AuditAction::UserLoggedIn);
    assert_eq!(recorded[0].metadata["email"], "[REDACTED]");
    assert_eq!(recorded[0].metadata["refresh_token"], "[REDACTED]");
    assert_eq!(recorded[0].metadata["platform"], "WINDOWS");
}
