//! Load-test helper seeding/cleaning 2,000 real authenticated users, devices & rooms (`HRK-G3-04`).
//! Usage: `ws_auth_tokens seed --count 2000 --out /tmp/load_tokens.jsonl` | `ws_auth_tokens cleanup`

use std::env;
use std::fs::{self, File};
use std::io::{BufWriter, Write as _};
use std::path::{Path, PathBuf};

use chrono::Utc;
use serde_json::json;
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_common::security::Ed25519JwtCodec;
use chat_gateway::state::{DEFAULT_JWT_AUDIENCE, DEFAULT_JWT_ISSUER};
use chat_sync_engine::map_sqlx_error;
use chat_sync_engine::ttl_gc::{PgTtlGcStore, TtlGcStore as _};

const DEFAULT_USER_COUNT: usize = 2_000;
const DEFAULT_ROOM_COUNT: usize = 20;
const DEFAULT_PREFIX: &str = "loadtest_u_";
const DEFAULT_OUT_PATH: &str = "/tmp/load_tokens.jsonl";
const DEFAULT_TOKEN_TTL_SECS: u64 = 3_600;
const DUMMY_PHC_HASH: &str =
    "$argon2id$v=19$m=19456,t=2,p=1$bG9hZHRlc3RzYWx0$bG9hZHRlc3RoYXNobG9hZHRlc3RoYXNo";

const SQL_BULK_USERS: &str = "INSERT INTO users (id, username, email, password_hash, display_name, status) \
    SELECT u.id, u.username, u.email, $4, u.display_name, 'ACTIVE' \
    FROM UNNEST($1::UUID[], $2::TEXT[], $3::TEXT[], $5::TEXT[]) AS u(id, username, email, display_name) \
    ON CONFLICT DO NOTHING";
const SQL_BULK_DEVICES: &str = "INSERT INTO user_devices (id, user_id, device_name, platform, app_version, session_ver, refresh_token_family_id) \
    SELECT d.id, d.user_id, 'load-harness', 'LINUX', '0.1.0', 1, d.family_id \
    FROM UNNEST($1::UUID[], $2::UUID[], $3::UUID[]) AS d(id, user_id, family_id) ON CONFLICT DO NOTHING";
const SQL_BULK_ROOMS: &str = "INSERT INTO conversations (id, conv_type, title, created_by) \
    SELECT r.id, 'GROUP', r.title, r.creator_id \
    FROM UNNEST($1::UUID[], $2::TEXT[], $3::UUID[]) AS r(id, title, creator_id) ON CONFLICT DO NOTHING";
const SQL_BULK_MEMBERS: &str = "INSERT INTO conversation_members (conversation_id, user_id, role) \
    SELECT m.conv_id, m.user_id, m.role \
    FROM UNNEST($1::UUID[], $2::UUID[], $3::TEXT[]) AS m(conv_id, user_id, role) ON CONFLICT DO NOTHING";
const SQL_DEL_MESSAGES: &str = "DELETE FROM messages WHERE conversation_id IN (SELECT id FROM conversations WHERE title LIKE $1)";
const SQL_DEL_ROOMS: &str = "DELETE FROM conversations WHERE title LIKE $1";
const SQL_DEL_USERS: &str = "DELETE FROM users WHERE username LIKE $1";

struct CliOptions {
    command: String,
    count: usize,
    rooms: usize,
    out_path: PathBuf,
    prefix: String,
    ttl_secs: u64,
    database_url: String,
    jwt_seed_hex: Option<String>,
    jwt_issuer: String,
    jwt_audience: String,
}

struct SeedBatch {
    user_ids: Vec<Uuid>,
    device_ids: Vec<Uuid>,
    room_ids: Vec<Uuid>,
    member_room_ids: Vec<Uuid>,
    member_roles: Vec<String>,
}

#[tokio::main]
async fn main() -> Result<(), AppError> {
    let opts = parse_cli_args()?;
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&opts.database_url)
        .await
        .map_err(map_sqlx_error)?;
    match opts.command.as_str() {
        "seed" => run_seed(&pool, &opts).await,
        "cleanup" => run_cleanup(&pool, &opts).await,
        other => Err(bad_input(format!("unknown subcommand '{other}'"))),
    }
}

async fn run_seed(pool: &PgPool, opts: &CliOptions) -> Result<(), AppError> {
    let codec = build_jwt_codec(opts)?;
    let today = Utc::now().date_naive();
    let gc_store = PgTtlGcStore::new(pool.clone());
    let _ = gc_store.ensure_daily_message_partition(today).await?;
    if let Some(tomorrow) = today.succ_opt() {
        let _ = gc_store.ensure_daily_message_partition(tomorrow).await?;
    }
    let batch = build_seed_batch(opts.count, opts.rooms);
    persist_seed_batch(pool, opts, &batch).await?;
    write_tokens_jsonl(&opts.out_path, &codec, opts.ttl_secs, &batch)?;
    let out = opts.out_path.display().to_string();
    write_stdout_line(
        &json!({ "action": "seed", "users": batch.user_ids.len(), "rooms": batch.room_ids.len(), "out": out })
            .to_string(),
    )
}

async fn run_cleanup(pool: &PgPool, opts: &CliOptions) -> Result<(), AppError> {
    let (room_pat, user_pat) = (
        format!("{}room_%", opts.prefix),
        format!("{}%", opts.prefix),
    );
    let mut tx = pool.begin().await.map_err(map_sqlx_error)?;
    let del_msgs = exec_delete(&mut tx, SQL_DEL_MESSAGES, &room_pat).await?;
    let del_rooms = exec_delete(&mut tx, SQL_DEL_ROOMS, &room_pat).await?;
    let del_users = exec_delete(&mut tx, SQL_DEL_USERS, &user_pat).await?;
    tx.commit().await.map_err(map_sqlx_error)?;
    write_stdout_line(
        &json!({ "action": "cleanup", "deleted_messages": del_msgs, "deleted_conversations": del_rooms, "deleted_users": del_users })
            .to_string(),
    )
}

async fn exec_delete(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    sql: &'static str,
    pattern: &str,
) -> Result<u64, AppError> {
    sqlx::query(sql)
        .bind(pattern)
        .execute(&mut **tx)
        .await
        .map_err(map_sqlx_error)
        .map(|res| res.rows_affected())
}

fn build_seed_batch(count: usize, rooms: usize) -> SeedBatch {
    let room_count = rooms.max(1).min(count.max(1));
    let room_ids: Vec<Uuid> = (0..room_count).map(|_| Uuid::now_v7()).collect();
    let (mut user_ids, mut device_ids) = (Vec::with_capacity(count), Vec::with_capacity(count));
    let (mut member_room_ids, mut member_roles) =
        (Vec::with_capacity(count), Vec::with_capacity(count));
    for idx in 0..count {
        user_ids.push(Uuid::now_v7());
        device_ids.push(Uuid::now_v7());
        if let Some(&rid) = room_ids.get(idx % room_count) {
            member_room_ids.push(rid);
        }
        member_roles.push((if idx < room_count { "OWNER" } else { "MEMBER" }).to_owned());
    }
    SeedBatch {
        user_ids,
        device_ids,
        room_ids,
        member_room_ids,
        member_roles,
    }
}

async fn persist_seed_batch(
    pool: &PgPool,
    opts: &CliOptions,
    b: &SeedBatch,
) -> Result<(), AppError> {
    let n = b.user_ids.len();
    let usernames: Vec<String> = (0..n).map(|i| format!("{}{i:05}", opts.prefix)).collect();
    let emails: Vec<String> = usernames
        .iter()
        .map(|u| format!("{u}@loadtest.invalid"))
        .collect();
    let names: Vec<String> = (0..n).map(|i| format!("Load User {i}")).collect();
    let families: Vec<Uuid> = (0..b.device_ids.len()).map(|_| Uuid::now_v7()).collect();
    let titles: Vec<String> = (0..b.room_ids.len())
        .map(|i| format!("{}room_{i:04}", opts.prefix))
        .collect();
    let creators: Vec<Uuid> = b.user_ids.iter().take(b.room_ids.len()).copied().collect();

    let mut tx = pool.begin().await.map_err(map_sqlx_error)?;
    sqlx::query(SQL_BULK_USERS)
        .bind(&b.user_ids)
        .bind(&usernames)
        .bind(&emails)
        .bind(DUMMY_PHC_HASH)
        .bind(&names)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx_error)?;
    sqlx::query(SQL_BULK_DEVICES)
        .bind(&b.device_ids)
        .bind(&b.user_ids)
        .bind(&families)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx_error)?;
    sqlx::query(SQL_BULK_ROOMS)
        .bind(&b.room_ids)
        .bind(&titles)
        .bind(&creators)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx_error)?;
    sqlx::query(SQL_BULK_MEMBERS)
        .bind(&b.member_room_ids)
        .bind(&b.user_ids)
        .bind(&b.member_roles)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx_error)?;
    tx.commit().await.map_err(map_sqlx_error)
}

fn write_tokens_jsonl(
    out_path: &Path,
    codec: &Ed25519JwtCodec,
    ttl_secs: u64,
    batch: &SeedBatch,
) -> Result<(), AppError> {
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(io_err)?;
    }
    let mut writer = BufWriter::new(File::create(out_path).map_err(io_err)?);
    let now_secs = Utc::now().timestamp();
    for ((&uid, &did), &cid) in batch
        .user_ids
        .iter()
        .zip(&batch.device_ids)
        .zip(&batch.member_room_ids)
    {
        let token = codec.issue_access_token(uid, did, 1, now_secs, ttl_secs)?;
        let line = json!({ "user_id": uid, "device_id": did, "conversation_id": cid, "access_token": token.expose() });
        writeln!(writer, "{line}").map_err(io_err)?;
    }
    writer.flush().map_err(io_err)
}

fn build_jwt_codec(opts: &CliOptions) -> Result<Ed25519JwtCodec, AppError> {
    let hex_str = opts
        .jwt_seed_hex
        .as_deref()
        .ok_or_else(|| bad_input("JWT_ED25519_SEED_HEX (or --jwt-seed-hex) is required"))?;
    let bytes = hex::decode(hex_str).map_err(|_| bad_input("JWT_ED25519_SEED_HEX invalid hex"))?;
    let seed: [u8; 32] = bytes
        .try_into()
        .map_err(|_| bad_input("JWT_ED25519_SEED_HEX must be 32 bytes"))?;
    Ok(Ed25519JwtCodec::from_seed(
        seed,
        opts.jwt_issuer.clone(),
        opts.jwt_audience.clone(),
    ))
}

fn parse_cli_args() -> Result<CliOptions, AppError> {
    let mut args = env::args().skip(1);
    let command = args
        .next()
        .ok_or_else(|| bad_input("missing subcommand: expected 'seed' or 'cleanup'"))?;
    let mut opts = CliOptions {
        command,
        count: DEFAULT_USER_COUNT,
        rooms: DEFAULT_ROOM_COUNT,
        out_path: PathBuf::from(DEFAULT_OUT_PATH),
        prefix: DEFAULT_PREFIX.to_owned(),
        ttl_secs: DEFAULT_TOKEN_TTL_SECS,
        database_url: env::var("DATABASE_URL").unwrap_or_default(),
        jwt_seed_hex: env::var("JWT_ED25519_SEED_HEX").ok(),
        jwt_issuer: env::var("JWT_ISSUER").unwrap_or_else(|_| DEFAULT_JWT_ISSUER.to_owned()),
        jwt_audience: env::var("JWT_AUDIENCE").unwrap_or_else(|_| DEFAULT_JWT_AUDIENCE.to_owned()),
    };
    while let Some(flag) = args.next() {
        let val = args
            .next()
            .ok_or_else(|| bad_input(format!("missing value for {flag}")))?;
        match flag.as_str() {
            "--count" => opts.count = val.parse().map_err(|_| bad_input("invalid --count"))?,
            "--rooms" => opts.rooms = val.parse().map_err(|_| bad_input("invalid --rooms"))?,
            "--out" => opts.out_path = PathBuf::from(val),
            "--prefix" => opts.prefix = val,
            "--ttl-secs" => {
                opts.ttl_secs = val.parse().map_err(|_| bad_input("invalid --ttl-secs"))?;
            }
            "--database-url" => opts.database_url = val,
            "--jwt-seed-hex" => opts.jwt_seed_hex = Some(val),
            "--jwt-issuer" => opts.jwt_issuer = val,
            "--jwt-audience" => opts.jwt_audience = val,
            other => return Err(bad_input(format!("unknown flag: {other}"))),
        }
    }
    Ok(opts)
}

fn bad_input(msg: impl Into<String>) -> AppError {
    AppError::InvalidInput {
        message: msg.into(),
    }
}

fn io_err(err: std::io::Error) -> AppError {
    AppError::Storage(Box::new(err))
}

fn write_stdout_line(line: &str) -> Result<(), AppError> {
    writeln!(std::io::stdout().lock(), "{line}").map_err(io_err)
}
