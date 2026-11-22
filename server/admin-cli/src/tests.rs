use clap::Parser as _;
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use uuid::Uuid;

use super::{Cli, Command, parse_http_response, send_http_over_stream};

#[test]
fn cli_parses_all_5_admin_subcommands() {
    // Arrange
    let uid = Uuid::now_v7();
    let did = Uuid::now_v7();

    // Act
    let stats = Cli::try_parse_from(["chat-admin-cli", "stats"]).unwrap();
    let kick = Cli::try_parse_from(["chat-admin-cli", "kick", &uid.to_string()]).unwrap();
    let revoke = Cli::try_parse_from(["chat-admin-cli", "revoke", &did.to_string()]).unwrap();
    let reset =
        Cli::try_parse_from(["chat-admin-cli", "reset-password-token", &uid.to_string()]).unwrap();
    let reload = Cli::try_parse_from(["chat-admin-cli", "config-reload"]).unwrap();

    // Assert
    assert_eq!(stats.command, Command::Stats);
    assert_eq!(kick.command, Command::Kick { user_id: uid });
    assert_eq!(revoke.command, Command::Revoke { device_id: did });
    assert_eq!(reset.command, Command::ResetPasswordToken { user_id: uid });
    assert_eq!(reload.command, Command::ConfigReload { pid: None });
    assert_eq!(
        kick.command.to_http_request().unwrap().path,
        format!("/admin/v1/users/{uid}/kick")
    );
}

#[tokio::test]
async fn send_http_over_stream_roundtrips_json_response() {
    // Arrange
    let (client, server) = tokio::io::duplex(4096);
    let req = Command::Stats.to_http_request().unwrap();

    let server_task = tokio::spawn(async move {
        let (reader_half, mut writer_half) = tokio::io::split(server);
        let mut reader = BufReader::new(reader_half);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        assert!(line.starts_with("GET /admin/v1/stats HTTP/1.1"));

        let payload = r#"{"active_ws_connections":42}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            payload.len(),
            payload
        );
        writer_half.write_all(resp.as_bytes()).await.unwrap();
        writer_half.shutdown().await.unwrap();
    });

    // Act
    let (status, body) = send_http_over_stream(client, &req).await.unwrap();
    server_task.await.unwrap();

    // Assert
    assert_eq!(status, 200);
    assert_eq!(body, r#"{"active_ws_connections":42}"#);
}

#[test]
fn parse_http_response_rejects_malformed_payload() {
    // Arrange & Act & Assert
    assert!(parse_http_response(b"GARBAGE").is_err());
}
