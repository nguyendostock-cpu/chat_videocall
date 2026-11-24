//! Unit tests for Phase 4 REST endpoints: E2EE PreKeys/SenderKeys, Telemetry, and Region discovery.

use std::sync::Arc;

use tokio::net::TcpListener;

use crate::secrets::{KeyringSecretStore, SecretString};
use crate::telemetry::{
    TELEMETRY_SCHEMA_VERSION, TelemetryBatchRequest, TelemetryEvent, TelemetryPlatform,
    TelemetryTransportMode,
};
use crate::transport::CoreErrorCode;

use super::super::{
    DistributeSenderKeysRequest, HttpClient, HttpClientConfig, IssueSfuTokenRequest,
    OneTimePrekeyDto, SenderKeyDistributionItem, SignedPrekeyDto, UploadPrekeyBundleRequest,
    validate_region_code,
};
use super::fixtures::{read_http_request, write_json_response};

#[tokio::test]
async fn http_client_supports_phase4_e2ee_prekeys_and_sender_keys_with_redaction() {
    // Arrange
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let srv = tokio::spawn(serve_e2ee_mock(listener));

    let secrets = Arc::new(KeyringSecretStore::new_volatile_fallback("http-p4-e2ee"));
    let client =
        HttpClient::new(&HttpClientConfig::new(format!("http://{addr}")), secrets).expect("http");
    client.set_session_credentials(
        Some(SecretString::new("jwt-p4-e2ee")),
        Some("dev-e2ee-1".to_owned()),
    );

    let (upload_req, sk_req) = sample_e2ee_requests();

    // Act
    let uploaded = client
        .upload_prekey_bundle(&upload_req)
        .await
        .expect("upload");
    let bundle = client
        .fetch_user_prekey_bundle("u-bob", Some("dev-bob-1"))
        .await
        .expect("fetch bundle");
    let dist = client
        .distribute_sender_keys("conv-e2ee-1", &sk_req, "idem-sk-1")
        .await
        .expect("distribute");
    let pending = client
        .fetch_sender_keys("conv-e2ee-1", Some(10), Some(500))
        .await
        .expect("fetch pending");
    let traversal_err = client
        .fetch_user_prekey_bundle("../evil", None)
        .await
        .expect_err("path traversal rejected");
    srv.await.expect("srv join");

    // Assert
    assert_eq!(uploaded.available_one_time_prekeys, 1);
    assert_eq!(bundle.devices.len(), 1);
    assert_eq!(dist.stored_count, 1);
    assert_eq!(pending.distributions.len(), 1);
    assert_eq!(traversal_err.code(), CoreErrorCode::InvalidInput);
    assert!(!format!("{sk_req:?}").contains("secret-sender-key-ciphertext-xyz"));
    assert!(!format!("{pending:?}").contains("secret-inbound-sk-blob"));
}

fn sample_e2ee_requests() -> (UploadPrekeyBundleRequest, DistributeSenderKeysRequest) {
    let upload = UploadPrekeyBundleRequest {
        identity_key_pub_b64: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".to_owned(),
        identity_dh_pub_b64: "BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB=".to_owned(),
        registration_id: 77,
        signed_prekey: SignedPrekeyDto {
            key_id: 1,
            public_key_b64: "CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC=".to_owned(),
            signature_b64: "DDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDD==".to_owned(),
        },
        one_time_prekeys: vec![OneTimePrekeyDto {
            key_id: 10,
            public_key_b64: "EEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEE=".to_owned(),
        }],
    };
    let distribute = DistributeSenderKeysRequest {
        key_generation: 1,
        sframe_epoch: 1,
        enable_e2ee: true,
        enable_sframe: true,
        distributions: vec![SenderKeyDistributionItem {
            recipient_user_id: "u-bob".to_owned(),
            recipient_device_id: "dev-bob-1".to_owned(),
            encrypted_sender_key_b64: "secret-sender-key-ciphertext-xyz".to_owned(),
        }],
    };
    (upload, distribute)
}

#[tokio::test]
async fn http_client_supports_phase4_region_discovery_and_telemetry_upload() {
    // Arrange
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let srv = tokio::spawn(serve_region_and_telemetry_mock(listener));

    let secrets = Arc::new(KeyringSecretStore::new_volatile_fallback("http-p4-reg"));
    let client =
        HttpClient::new(&HttpClientConfig::new(format!("http://{addr}")), secrets).expect("http");
    client.set_session_credentials(
        Some(SecretString::new("jwt-p4-reg")),
        Some("dev-reg-1".to_owned()),
    );

    let batch = TelemetryBatchRequest {
        schema_version: TELEMETRY_SCHEMA_VERSION,
        sample_rate_bps: 1_000,
        platform: TelemetryPlatform::Linux,
        app_version: "0.4.0".to_owned(),
        region_hint: "ap-southeast".to_owned(),
        transport_mode: TelemetryTransportMode::Quic,
        events: vec![TelemetryEvent::cold_start(1_700_000_000, 390)],
    };

    // Act
    let ice = client
        .get_ice_servers_for_region(Some("ap-southeast"))
        .await
        .expect("ice regional");
    let sfu = client
        .issue_sfu_token_for_region(
            "call-geo-1",
            &IssueSfuTokenRequest {
                conversation_id: Some("conv-geo-1".to_owned()),
                room_id: None,
                invite_user_ids: Vec::new(),
            },
            Some("ap-southeast"),
        )
        .await
        .expect("sfu regional");
    let regions = client.list_media_regions().await.expect("list regions");
    let telemetry = client
        .submit_telemetry_batch(&batch)
        .await
        .expect("telemetry");
    let bad_region = validate_region_code("BAD_REGION!").expect_err("invalid region");
    srv.await.expect("srv join");

    // Assert
    assert_eq!(ice.selected_region.as_deref(), Some("eu-west"));
    assert!(ice.failover_applied);
    assert!(ice.turn_client_ip_bound);
    assert_eq!(sfu.region.as_deref(), Some("eu-west"));
    assert!(sfu.failover_applied);
    assert!(sfu.sframe_required);
    assert_eq!(sfu.fallback_sfu_endpoints.len(), 1);
    assert_eq!(regions.regions.len(), 2);
    assert_eq!(telemetry.accepted_count, 1);
    assert_eq!(bad_region.code(), CoreErrorCode::InvalidInput);
    assert_eq!(bad_region.user_hint_key(), "error.call.invalid_region");
}

async fn serve_e2ee_mock(listener: TcpListener) {
    let cases = [
        (
            "PUT /api/v1/e2ee/keys/prekey-bundle ",
            "200 OK",
            r#"{"device_id":"dev-e2ee-1","identity_key_version":1,"signed_prekey_id":1,"available_one_time_prekeys":1,"updated_at":"2026-11-24T00:00:00Z"}"#,
        ),
        (
            "GET /api/v1/e2ee/users/u-bob/prekey-bundle?device_id=dev-bob-1 ",
            "200 OK",
            r#"{"user_id":"u-bob","devices":[{"device_id":"dev-bob-1","registration_id":99,"identity_key_pub_b64":"AAA=","identity_dh_pub_b64":"BBB=","identity_key_version":1,"signed_prekey":{"key_id":1,"public_key_b64":"CCC=","signature_b64":"DDD="},"one_time_prekey":{"key_id":10,"public_key_b64":"EEE="}}]}"#,
        ),
        (
            "POST /api/v1/e2ee/conversations/conv-e2ee-1/sender-keys ",
            "201 Created",
            r#"{"conversation_id":"conv-e2ee-1","sender_device_id":"dev-e2ee-1","key_generation":1,"sframe_epoch":1,"stored_count":1,"created_at":"2026-11-24T00:00:00Z"}"#,
        ),
        (
            "GET /api/v1/e2ee/conversations/conv-e2ee-1/sender-keys?since_id=10&limit=200 ",
            "200 OK",
            r#"{"conversation_id":"conv-e2ee-1","e2ee_enabled":true,"sframe_enabled":true,"current_sframe_epoch":1,"distributions":[{"id":11,"sender_user_id":"u-bob","sender_device_id":"dev-bob-1","key_generation":1,"sframe_epoch":1,"encrypted_sender_key_b64":"secret-inbound-sk-blob","created_at":"2026-11-24T00:00:00Z"}],"next_since_id":11}"#,
        ),
    ];

    for (prefix, status, body) in cases {
        let (mut sock, _) = listener.accept().await.expect("accept");
        let req = read_http_request(&mut sock).await;
        assert!(req.starts_with(prefix), "unexpected E2EE request: {req}");
        write_json_response(&mut sock, status, body).await;
    }
}

async fn serve_region_and_telemetry_mock(listener: TcpListener) {
    let cases = [
        (
            "GET /api/v1/calls/ice-servers?region=ap-southeast ",
            "200 OK",
            r#"{"ttl_secs":43200,"ice_servers":[{"urls":["stun:turn.eu-west.example:3478"]}],"selected_region":"eu-west","failover_applied":true,"fallback_regions":["us-east"],"turn_client_ip_bound":true}"#,
        ),
        (
            "POST /api/v1/calls/call-geo-1/sfu-token?region=ap-southeast ",
            "200 OK",
            r#"{"room_id":"room-geo-1","sfu_endpoint":"wss://sfu-eu.example/v1/ws","call_join_token":"eddsa-geo-jwt","expires_in_secs":300,"region":"eu-west","failover_applied":true,"fallback_sfu_endpoints":[{"region":"us-east","sfu_endpoint":"wss://sfu-us.example/v1/ws"}],"sframe_required":true}"#,
        ),
        (
            "GET /api/v1/calls/regions ",
            "200 OK",
            r#"{"regions":[{"region_code":"ap-southeast","display_name":"Singapore","sfu_signaling_endpoint":"wss://sfu-sg.example/v1/ws","health_status":"HEALTHY","cpu_core_pct":25,"priority_weight":10},{"region_code":"eu-west","display_name":"Frankfurt","sfu_signaling_endpoint":"wss://sfu-eu.example/v1/ws","health_status":"HEALTHY","cpu_core_pct":20,"priority_weight":20}],"default_region":"ap-southeast"}"#,
        ),
        (
            "POST /api/v1/telemetry/client-events ",
            "202 Accepted",
            r#"{"accepted_count":1,"dropped_count":0}"#,
        ),
    ];

    for (prefix, status, body) in cases {
        let (mut sock, _) = listener.accept().await.expect("accept");
        let req = read_http_request(&mut sock).await;
        assert!(req.starts_with(prefix), "unexpected Phase 4 request: {req}");
        write_json_response(&mut sock, status, body).await;
    }
}
