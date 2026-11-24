//! Live PG18 integration tests for Phase 4 multi-node `ClusterBroker` fanout,
//! `SingleflightCoalescer` (`500 -> 1` hot-room reads + anti-IDOR), `ShardRouter`,
//! `ReadReplicaSelector`, `/readyz`, `/metrics`, and `/admin/v1/cluster/status` (`US-043`, `US-044`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

mod common;

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload::Body;
use futures_util::future::join_all;
use reqwest::Client;
use serde_json::{Value, json};
use sqlx::postgres::PgPoolOptions;
use tempfile::TempDir;
use tokio::net::TcpListener;
use uuid::Uuid;

use chat_common::security::Redacted;
use chat_gateway::admin_socket::dispatch_admin_command;
use chat_gateway::app::{RunningGateway, run_migrations};
use chat_gateway::state::{AppState, GatewayConfig};

use common::ws_client::WsConn;
use common::{TestGateway, database_url_from_env, require_live_services};

struct ClusterNode {
    running: RunningGateway,
    http: Client,
    base_url: String,
    metrics_url: String,
    _media_dir: TempDir,
}

async fn pick_free_loopback_addr() -> SocketAddr {
    let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("bind probe socket");
    listener.local_addr().expect("local addr")
}

async fn spawn_cluster_node(
    db_url: &str,
    node_id: &str,
    broker_listen: SocketAddr,
    peer_addr: SocketAddr,
    shared_secret: &str,
) -> ClusterNode {
    let pool = PgPoolOptions::new()
        .max_connections(12)
        .acquire_timeout(Duration::from_secs(10))
        .connect(db_url)
        .await
        .expect("connect PG18");
    run_migrations(&pool).await.expect("run migrations");

    let media_dir = TempDir::new().expect("temp media dir");
    let http_l = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("bind http");
    let metrics_l = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("bind metrics");
    let http_addr = http_l.local_addr().expect("http addr");
    let metrics_addr = metrics_l.local_addr().expect("metrics addr");

    let mut cfg = GatewayConfig::for_testing(db_url, media_dir.path().to_path_buf());
    cfg.public_base_url = format!("http://{http_addr}");
    cfg.graceful_shutdown_timeout = Duration::from_secs(2);
    cfg.cluster.enabled = true;
    cfg.cluster.node_id = node_id.to_owned();
    cfg.cluster.broker_listen_addr = Some(broker_listen.to_string());
    cfg.cluster.broker_peers = vec![peer_addr.to_string()];
    cfg.cluster.shared_secret = Some(Redacted::new(shared_secret.to_owned()));

    let state = AppState::build(pool, &cfg).await.expect("build AppState");
    let _ = state.ttl_gc.run_cycle().await;
    let running = RunningGateway::start(state, &cfg, http_l, metrics_l, false, false)
        .await
        .expect("start RunningGateway");
    let http = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(15))
        .build()
        .expect("reqwest client");
    ClusterNode {
        running,
        http,
        base_url: format!("http://{http_addr}"),
        metrics_url: format!("http://{metrics_addr}"),
        _media_dir: media_dir,
    }
}

async fn register_on(node: &ClusterNode, prefix: &str) -> (Uuid, Uuid, String) {
    let suffix = &Uuid::now_v7().simple().to_string()[20..];
    let username = format!("{prefix}_{suffix}");
    let resp = node
        .http
        .post(format!("{}/api/v1/auth/register", node.base_url))
        .json(&json!({
            "username": username,
            "email": format!("{username}@phase4.test"),
            "password": format!("Str0ng!Pass_{suffix}"),
            "display_name": format!("User {prefix}"),
            "device_name": "Cluster Harness",
            "platform": "LINUX",
            "app_version": "0.4.0-test",
            "invite_code": null
        }))
        .send()
        .await
        .expect("register");
    assert_eq!(resp.status(), 201);
    let body: Value = resp.json().await.expect("register json");
    (
        Uuid::parse_str(body["user"]["id"].as_str().unwrap()).unwrap(),
        Uuid::parse_str(body["device_id"].as_str().unwrap()).unwrap(),
        body["access_token"].as_str().unwrap().to_owned(),
    )
}

async fn wait_for_peer_connected(node: &ClusterNode) {
    let broker = node.running.state.cluster_broker.as_ref().unwrap();
    for _ in 0..50 {
        if broker.status().connected_peers >= 1 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    assert!(
        broker.status().connected_peers >= 1,
        "cluster broker peer failed to connect within 2s"
    );
}

async fn verify_readyz_and_admin_status(node_a: &ClusterNode, node_b: &ClusterNode) {
    for node in [node_a, node_b] {
        let ready = node
            .http
            .get(format!("{}/readyz", node.base_url))
            .send()
            .await
            .expect("GET /readyz");
        assert_eq!(ready.status(), 200);
    }
    let (status, _, raw) = dispatch_admin_command(
        "GET",
        "/admin/v1/cluster/status",
        &node_a.running.state.admin_socket,
    )
    .await;
    assert_eq!(status, 200);
    let j: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(j["cluster_enabled"], true);
    assert_eq!(j["node_id"], "node-a");
    assert!(j["broker"]["connected_peers"].as_u64().unwrap() >= 1);
    assert!(j["shard_count"].as_u64().unwrap() >= 1);
}

async fn verify_cross_node_fanout(
    node_a: &ClusterNode,
    node_b: &ClusterNode,
    conv_id: Uuid,
    alice: &(Uuid, Uuid, String),
    bob: &(Uuid, Uuid, String),
) {
    let mut ws_a = WsConn::connect(
        Arc::clone(&node_a.running.state.ws_deps),
        &alice.2,
        alice.1,
        proto::Platform::Linux,
    )
    .await;
    let mut ws_b = WsConn::connect(
        Arc::clone(&node_b.running.state.ws_deps),
        &bob.2,
        bob.1,
        proto::Platform::Linux,
    )
    .await;
    tokio::time::sleep(Duration::from_millis(80)).await;

    ws_a.send(
        10,
        Body::SendMessageRequest(proto::SendMessageRequest {
            conversation_id: conv_id.to_string(),
            client_msg_id: Uuid::now_v7().to_string(),
            msg_type: proto::MessageType::Text as i32,
            body_text: "hello across cluster broker".to_owned(),
            ..Default::default()
        }),
    )
    .await;
    ws_a.wait(|_, b| matches!(b, Body::SendMessageAck(a) if a.seq_id >= 1))
        .await;
    ws_b.wait(|_, b| {
        matches!(
            b,
            Body::MessageDeliver(ev)
                if ev.message.as_ref().is_some_and(|m| {
                    m.conversation_id == conv_id.to_string()
                        && m.body_text == "hello across cluster broker"
                })
        )
    })
    .await;

    ws_a.close().await;
    ws_b.close().await;
}

async fn verify_singleflight_and_anti_idor(
    node_a: &ClusterNode,
    conv_id: Uuid,
    members: &[(Uuid, Uuid, String)],
    outsider_tok: &str,
) {
    let before = node_a.running.state.detail_coalescer.stats();
    let url = format!("{}/api/v1/conversations/{conv_id}", node_a.base_url);
    let sem = Arc::new(tokio::sync::Semaphore::new(64));
    let mut tasks = Vec::with_capacity(500);
    for (_, _, tok) in members {
        for _ in 0..100 {
            let (http, u, auth, sem) = (
                node_a.http.clone(),
                url.clone(),
                TestGateway::bearer(tok),
                Arc::clone(&sem),
            );
            tasks.push(async move {
                let permit = sem.acquire_owned().await.expect("semaphore permit");
                let status = http
                    .get(&u)
                    .header("authorization", auth)
                    .send()
                    .await
                    .expect("GET detail")
                    .status()
                    .as_u16();
                drop(permit);
                status
            });
        }
    }
    let statuses = join_all(tasks).await;
    assert!(statuses.iter().all(|&s| s == 200));

    let after = node_a.running.state.detail_coalescer.stats();
    let delta_total = after.total_requests - before.total_requests;
    let delta_leaders = after.leader_executions - before.leader_executions;
    let delta_coalesced = after.coalesced_requests - before.coalesced_requests;
    assert_eq!(delta_total, 500);
    assert!(delta_coalesced > 0, "expected singleflight coalescing");
    assert!(delta_leaders < delta_total);

    let out_status = node_a
        .http
        .get(&url)
        .header("authorization", TestGateway::bearer(outsider_tok))
        .send()
        .await
        .expect("outsider GET")
        .status();
    assert_eq!(out_status, 403);
}

async fn verify_phase4_metrics(node_a: &ClusterNode) {
    let text = node_a
        .http
        .get(format!("{}/metrics", node_a.metrics_url))
        .send()
        .await
        .expect("GET /metrics")
        .text()
        .await
        .unwrap();
    for metric in [
        "singleflight_coalesced_requests_total",
        "quic_active_connections",
        "quic_wss_fallback_total",
        "region_failover_total",
    ] {
        assert!(text.contains(metric), "missing metric '{metric}'");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cluster_broker_fanout_singleflight_500_coalescing_and_admin_status() {
    let Some(db_url) = database_url_from_env() else {
        assert!(
            !require_live_services(),
            "TEST_REQUIRE_LIVE_DB=1 requires DATABASE_URL"
        );
        return;
    };
    let (addr_a, addr_b) = (
        pick_free_loopback_addr().await,
        pick_free_loopback_addr().await,
    );
    let secret = "phase4-cluster-test-secret-01-valid-32b";
    let node_a = spawn_cluster_node(&db_url, "node-a", addr_a, addr_b, secret).await;
    let node_b = spawn_cluster_node(&db_url, "node-b", addr_b, addr_a, secret).await;
    wait_for_peer_connected(&node_a).await;
    wait_for_peer_connected(&node_b).await;

    verify_readyz_and_admin_status(&node_a, &node_b).await;

    let mut members = Vec::with_capacity(5);
    for idx in 0..5 {
        let target = if idx < 3 { &node_a } else { &node_b };
        members.push(register_on(target, &format!("sf_m{idx}")).await);
    }
    let outsider = register_on(&node_b, "sf_out").await;

    let other_ids: Vec<Uuid> = members[1..].iter().map(|(u, _, _)| *u).collect();
    let conv_resp = node_a
        .http
        .post(format!("{}/api/v1/conversations", node_a.base_url))
        .header("authorization", TestGateway::bearer(&members[0].2))
        .json(&json!({
            "conv_type": "GROUP",
            "title": "Phase4 Cluster Hot Room",
            "member_user_ids": other_ids,
        }))
        .send()
        .await
        .expect("create group");
    assert_eq!(conv_resp.status(), 201);
    let conv_json: Value = conv_resp.json().await.unwrap();
    let conv_id = Uuid::parse_str(conv_json["id"].as_str().unwrap()).unwrap();
    assert_eq!(
        node_a.running.state.shard_router.shard_id_for(conv_id),
        node_b.running.state.shard_router.shard_id_for(conv_id)
    );

    verify_cross_node_fanout(&node_a, &node_b, conv_id, &members[0], &members[1]).await;
    verify_singleflight_and_anti_idor(&node_a, conv_id, &members, &outsider.2).await;
    verify_phase4_metrics(&node_a).await;

    let _ = node_a.running.shutdown("TEST_DONE").await;
    let _ = node_b.running.shutdown("TEST_DONE").await;
}
