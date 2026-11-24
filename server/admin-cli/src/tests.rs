use clap::Parser as _;
use tempfile::tempdir;
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use uuid::Uuid;

use chat_common::backup_aead::BackupKdfParams;

use super::backup_cmd::{
    BackupCryptoArgs, DEFAULT_BACKUP_PASSPHRASE_ENV, run_backup_open, run_backup_seal_with_kdf,
};
use super::{Cli, Command, parse_http_response, send_http_over_stream};

#[test]
fn cli_parses_all_admin_and_backup_subcommands() {
    // Arrange
    let uid = Uuid::now_v7();
    let did = Uuid::now_v7();

    // Act
    let stats = Cli::try_parse_from(["chat-admin-cli", "stats"]).unwrap();
    let cluster = Cli::try_parse_from(["chat-admin-cli", "cluster-status"]).unwrap();
    let kick = Cli::try_parse_from(["chat-admin-cli", "kick", &uid.to_string()]).unwrap();
    let revoke = Cli::try_parse_from(["chat-admin-cli", "revoke", &did.to_string()]).unwrap();
    let reset =
        Cli::try_parse_from(["chat-admin-cli", "reset-password-token", &uid.to_string()]).unwrap();
    let reload = Cli::try_parse_from(["chat-admin-cli", "config-reload"]).unwrap();
    let seal = Cli::try_parse_from([
        "chat-admin-cli",
        "backup-seal",
        "--input",
        "dump.sql",
        "--output",
        "dump.sql.cbkp",
    ])
    .unwrap();
    let open = Cli::try_parse_from([
        "chat-admin-cli",
        "backup-open",
        "-i",
        "dump.sql.cbkp",
        "-o",
        "restored.sql",
        "--passphrase-file",
        "pass.txt",
    ])
    .unwrap();

    // Assert
    assert_eq!(stats.command, Command::Stats);
    assert_eq!(cluster.command, Command::ClusterStatus);
    assert_eq!(kick.command, Command::Kick { user_id: uid });
    assert_eq!(revoke.command, Command::Revoke { device_id: did });
    assert_eq!(reset.command, Command::ResetPasswordToken { user_id: uid });
    assert_eq!(reload.command, Command::ConfigReload { pid: None });
    assert_eq!(
        cluster.command.to_http_request().unwrap().path,
        "/admin/v1/cluster/status"
    );
    assert!(seal.command.to_http_request().is_none());
    assert!(open.command.to_http_request().is_none());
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

#[tokio::test]
async fn backup_seal_and_open_roundtrip_and_reject_one_byte_tamper() {
    // Arrange
    let dir = tempdir().unwrap();
    let pass_file = dir.path().join("backup.key");
    let plain_path = dir.path().join("persistent.sql");
    let sealed_path = dir.path().join("persistent.sql.cbkp");
    let opened_path = dir.path().join("restored.sql");
    let tampered_out = dir.path().join("tampered.sql");
    let payload = b"CREATE TABLE conversations (id UUID PRIMARY KEY);\n".repeat(120);
    std::fs::write(&pass_file, "cli-strong-backup-passphrase\n").unwrap();
    std::fs::write(&plain_path, &payload).unwrap();

    // Act
    let seal_json = run_backup_seal_with_kdf(
        BackupCryptoArgs {
            input: plain_path,
            output: sealed_path.clone(),
            passphrase_env: DEFAULT_BACKUP_PASSPHRASE_ENV.to_owned(),
            passphrase_file: Some(pass_file.clone()),
        },
        BackupKdfParams::fast_for_tests(),
    )
    .await
    .unwrap();
    let open_json = run_backup_open(BackupCryptoArgs {
        input: sealed_path.clone(),
        output: opened_path.clone(),
        passphrase_env: DEFAULT_BACKUP_PASSPHRASE_ENV.to_owned(),
        passphrase_file: Some(pass_file.clone()),
    })
    .await
    .unwrap();

    // Flip 1 byte in sealed file
    let mut sealed_bytes = std::fs::read(&sealed_path).unwrap();
    let mid = sealed_bytes.len() / 2;
    sealed_bytes[mid] ^= 0x01;
    std::fs::write(&sealed_path, &sealed_bytes).unwrap();
    let tamper_err = run_backup_open(BackupCryptoArgs {
        input: sealed_path,
        output: tampered_out.clone(),
        passphrase_env: DEFAULT_BACKUP_PASSPHRASE_ENV.to_owned(),
        passphrase_file: Some(pass_file),
    })
    .await;

    // Assert
    assert!(seal_json.contains(r#""action":"backup-seal""#));
    assert!(open_json.contains(r#""action":"backup-open""#));
    assert_eq!(std::fs::read(&opened_path).unwrap(), payload);
    assert!(tamper_err.is_err());
    assert!(!tampered_out.exists());
}

#[test]
fn parse_http_response_rejects_malformed_payload() {
    // Arrange & Act & Assert
    assert!(parse_http_response(b"GARBAGE").is_err());
}
