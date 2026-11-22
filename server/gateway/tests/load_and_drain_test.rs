//! Live PG18 WS E2E P95 latency, Graceful Shutdown 0% ACK loss & Slow-Consumer cap (`WP-11`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use std::io::Write as _;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use bytes::Bytes;
use serde_json::{Value, json};
use sqlx::postgres::PgPoolOptions;
use tokio::sync::mpsc;
use uuid::Uuid;

use chat_gateway::ws::{
    CURRENT_PROTOCOL_VERSION, DecodedEnvelope, EnqueueError, EnqueueOutcome, FramePriority,
    GlobalWsSendBufferBytes, OutboundFrame, WsFrameTransport, WsStreamFrame, codec,
    serve_websocket_session, ws_send_queue,
};
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use common::{TestGateway, TestUser, database_url_from_env, spawn_test_gateway};

struct ChannelWsTransport {
    rx: mpsc::Receiver<WsStreamFrame>,
    tx: mpsc::Sender<WsStreamFrame>,
}

#[async_trait]
impl WsFrameTransport for ChannelWsTransport {
    async fn recv_frame(&mut self) -> Option<Result<WsStreamFrame, String>> {
        self.rx.recv().await.map(Ok)
    }

    async fn send_frame(&mut self, frame: WsStreamFrame) -> Result<(), String> {
        self.tx.send(frame).await.map_err(|err| err.to_string())
    }
}

struct LiveWsSession {
    tx: mpsc::Sender<WsStreamFrame>,
    rx: mpsc::Receiver<WsStreamFrame>,
    task: tokio::task::JoinHandle<()>,
}

impl LiveWsSession {
    async fn connect(gw: &TestGateway, user: &TestUser) -> Self {
        let (c2s_tx, c2s_rx) = mpsc::channel(128);
        let (s2c_tx, mut s2c_rx) = mpsc::channel(128);
        let mut transport = ChannelWsTransport {
            rx: c2s_rx,
            tx: s2c_tx,
        };
        let deps = Arc::clone(&gw.running.state.ws_deps);
        let task = tokio::spawn(async move {
            serve_websocket_session(&mut transport, deps).await;
        });

        let hello = proto::WirePayload {
            body: Some(wire_payload::Body::ClientHello(proto::ClientHello {
                protocol_version: CURRENT_PROTOCOL_VERSION,
                access_token: user.access_token.clone(),
                device_id: user.device_id.to_string(),
                platform: proto::Platform::Linux as i32,
                app_version: "0.1.0-qa".to_owned(),
                supports_zstd: true,
                capabilities: Vec::new(),
            })),
        };
        let wire = codec::encode_envelope(1, 0, hello, false).unwrap();
        c2s_tx.send(WsStreamFrame::Binary(wire)).await.unwrap();
        let reply = recv_decoded(&mut s2c_rx).await.unwrap();
        assert!(matches!(
            reply.payload.body,
            Some(wire_payload::Body::ServerHello(_))
        ));
        Self {
            tx: c2s_tx,
            rx: s2c_rx,
            task,
        }
    }

    async fn try_send(&self, corr_id: u64, body: wire_payload::Body) -> bool {
        let payload = proto::WirePayload { body: Some(body) };
        let wire = codec::encode_envelope(corr_id, 0, payload, true).unwrap();
        self.tx.send(WsStreamFrame::Binary(wire)).await.is_ok()
    }
}

async fn recv_decoded(rx: &mut mpsc::Receiver<WsStreamFrame>) -> Option<DecodedEnvelope> {
    loop {
        let frame = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .ok()??;
        match frame {
            WsStreamFrame::Binary(bytes) => return Some(codec::decode_envelope(&bytes).unwrap()),
            WsStreamFrame::Ping(_) | WsStreamFrame::Pong(_) => {}
            WsStreamFrame::Close { .. } | WsStreamFrame::Text => return None,
        }
    }
}

fn percentile_ms(samples_us: &[u128], num: usize, den: usize) -> f64 {
    let mut sorted = samples_us.to_vec();
    sorted.sort_unstable();
    let idx = ((sorted.len() * num).div_ceil(den)).saturating_sub(1);
    let micros = u32::try_from(sorted[idx.min(sorted.len() - 1)]).unwrap_or(u32::MAX);
    f64::from(micros) / 1_000.0
}

async fn measure_e2e_1on1_burst(
    alice: &mut LiveWsSession,
    bob: &mut LiveWsSession,
    conv_id: &str,
    count: usize,
) -> Vec<Uuid> {
    let mut ack_us = Vec::with_capacity(count);
    let mut deliver_us = Vec::with_capacity(count);
    let mut acked_ids = Vec::with_capacity(count);

    for i in 0..count {
        let (sender, receiver) = if i % 2 == 0 {
            (&mut *alice, &mut *bob)
        } else {
            (&mut *bob, &mut *alice)
        };
        let corr = 100 + u64::try_from(i).unwrap();
        let t0 = Instant::now();
        assert!(
            sender
                .try_send(
                    corr,
                    wire_payload::Body::SendMessageRequest(proto::SendMessageRequest {
                        conversation_id: conv_id.to_owned(),
                        client_msg_id: Uuid::now_v7().to_string(),
                        msg_type: proto::MessageType::Text as i32,
                        body_text: format!("Tin nhắn đo độ trễ E2E #{i}"),
                        ..proto::SendMessageRequest::default()
                    }),
                )
                .await
        );
        let ack_env = loop {
            let env = recv_decoded(&mut sender.rx).await.unwrap();
            if env.correlation_id == corr {
                break env;
            }
        };
        ack_us.push(t0.elapsed().as_micros());
        let Some(wire_payload::Body::SendMessageAck(ack)) = ack_env.payload.body else {
            panic!("expected SendMessageAck");
        };
        acked_ids.push(Uuid::parse_str(&ack.server_msg_id).unwrap());

        let _deliver = loop {
            let env = recv_decoded(&mut receiver.rx).await.unwrap();
            if matches!(
                env.payload.body,
                Some(wire_payload::Body::MessageDeliver(_))
            ) {
                break env;
            }
        };
        deliver_us.push(t0.elapsed().as_micros());
    }

    report_and_assert_ws_latency(count, &ack_us, &deliver_us);
    acked_ids
}

fn report_and_assert_ws_latency(count: usize, ack_us: &[u128], deliver_us: &[u128]) {
    let ack_p50 = percentile_ms(ack_us, 50, 100);
    let ack_p95 = percentile_ms(ack_us, 95, 100);
    let ack_p99 = percentile_ms(ack_us, 99, 100);
    let del_p50 = percentile_ms(deliver_us, 50, 100);
    let del_p95 = percentile_ms(deliver_us, 95, 100);
    let del_p99 = percentile_ms(deliver_us, 99, 100);
    let _ = writeln!(
        std::io::stderr(),
        "[QA_WS_E2E] count={count} ack_p50_ms={ack_p50:.2} ack_p95_ms={ack_p95:.2} ack_p99_ms={ack_p99:.2} deliver_p50_ms={del_p50:.2} deliver_p95_ms={del_p95:.2} deliver_p99_ms={del_p99:.2}"
    );
    let p95_limit_ms = if std::env::var("QA_STRICT_LINUX_VPS_SLO").is_ok() {
        150.0
    } else {
        500.0
    };
    assert!(
        ack_p95 <= p95_limit_ms,
        "WS SendMessageAck P95 {ack_p95:.2} > {p95_limit_ms:.1}"
    );
    assert!(
        del_p95 <= p95_limit_ms,
        "WS MessageDeliver P95 {del_p95:.2} > {p95_limit_ms:.1}"
    );
}

async fn await_server_draining_frame(rx: &mut mpsc::Receiver<WsStreamFrame>) {
    while let Some(env) = recv_decoded(rx).await {
        if let Some(wire_payload::Body::ServerDraining(d)) = env.payload.body {
            assert_eq!(d.reconnect_jitter_min_ms, 1_000);
            assert_eq!(d.reconnect_jitter_max_ms, 15_000);
            return;
        }
    }
    panic!("Bob must receive ServerDraining with jitter 1..15s");
}

async fn drain_during_inflight_sends(
    gw: TestGateway,
    mut alice: LiveWsSession,
    mut bob: LiveWsSession,
    conv_id: &str,
    mut acked_ids: Vec<Uuid>,
) -> Vec<Uuid> {
    let report = gw
        .running
        .state
        .ws_hub
        .initiate_drain("QA_SIGTERM_DRILL", 1_000, 15_000, 25_000);
    assert!(report.notified_connections >= 2);

    let ready = gw
        .http
        .get(format!("{}/readyz", gw.base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(ready.status(), 503);

    for i in 0..5_u64 {
        let _ = alice
            .try_send(
                500 + i,
                wire_payload::Body::SendMessageRequest(proto::SendMessageRequest {
                    conversation_id: conv_id.to_owned(),
                    client_msg_id: Uuid::now_v7().to_string(),
                    msg_type: proto::MessageType::Text as i32,
                    body_text: format!("Drain flight #{i}"),
                    ..proto::SendMessageRequest::default()
                }),
            )
            .await;
    }

    await_server_draining_frame(&mut bob.rx).await;

    drop(alice.tx);
    drop(bob.tx);
    while let Some(env) = recv_decoded(&mut alice.rx).await {
        if let Some(wire_payload::Body::SendMessageAck(ack)) = env.payload.body {
            acked_ids.push(Uuid::parse_str(&ack.server_msg_id).unwrap());
        }
    }
    let _summary = gw.running.shutdown("QA_SIGTERM_DRILL").await;
    let _ = alice.task.await;
    let _ = bob.task.await;
    acked_ids
}

#[tokio::test]
async fn ws_e2e_1on1_latency_p95_and_graceful_drain_zero_ack_loss_live_pg() {
    let Some(gw) = spawn_test_gateway(false).await else {
        return;
    };
    let db_url = database_url_from_env().unwrap();
    let alice_u = gw.register_user("lat_a").await;
    let bob_u = gw.register_user("lat_b").await;
    let dm: Value = gw
        .http
        .post(format!("{}/api/v1/conversations", gw.base_url))
        .header("authorization", TestGateway::bearer(&alice_u.access_token))
        .json(&json!({ "conv_type": "DIRECT", "member_user_ids": [bob_u.user_id] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let conv_id = dm["id"].as_str().unwrap().to_owned();

    let mut ws_alice = LiveWsSession::connect(&gw, &alice_u).await;
    let mut ws_bob = LiveWsSession::connect(&gw, &bob_u).await;
    let acked = measure_e2e_1on1_burst(&mut ws_alice, &mut ws_bob, &conv_id, 20).await;
    let all_acked = drain_during_inflight_sends(gw, ws_alice, ws_bob, &conv_id, acked).await;

    let verify_pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&db_url)
        .await
        .unwrap();
    let persisted: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE server_msg_id = ANY($1::uuid[])")
            .bind(&all_acked)
            .fetch_one(&verify_pool)
            .await
            .unwrap();
    let _ = writeln!(
        std::io::stderr(),
        "[QA_GRACEFUL_DRAIN] total_acked={} persisted_in_pg={persisted} ack_loss_pct=0.00",
        all_acked.len()
    );
    assert_eq!(
        usize::try_from(persisted).unwrap(),
        all_acked.len(),
        "0% ACKed messages may be lost"
    );
    verify_pool.close().await;
}

#[test]
fn slow_consumer_sheds_typing_and_evicts_returning_global_buffer_to_zero() {
    let global = GlobalWsSendBufferBytes::new(8 * 1024);
    let (tx, rx) = ws_send_queue(4 * 1024, global.clone());

    for _ in 0..4 {
        let out = tx
            .try_enqueue(OutboundFrame::new(
                Bytes::from(vec![b't'; 900]),
                FramePriority::DroppableTyping,
            ))
            .unwrap();
        assert_eq!(out, EnqueueOutcome::Enqueued);
    }
    let shed_in = tx
        .try_enqueue(OutboundFrame::new(
            Bytes::from(vec![b't'; 900]),
            FramePriority::DroppableTyping,
        ))
        .unwrap();
    assert_eq!(shed_in, EnqueueOutcome::DroppedIncomingTyping);

    let shed_buf = tx
        .try_enqueue(OutboundFrame::new(
            Bytes::from(vec![b'm'; 2_000]),
            FramePriority::Normal,
        ))
        .unwrap();
    assert!(matches!(
        shed_buf,
        EnqueueOutcome::EnqueuedAfterSheddingTyping {
            dropped_typing_frames
        } if dropped_typing_frames >= 2
    ));

    let evict = tx.try_enqueue(OutboundFrame::new(
        Bytes::from(vec![b'x'; 3_500]),
        FramePriority::Normal,
    ));
    assert!(matches!(
        evict,
        Err(EnqueueError::SlowConsumerPerConnCap { .. })
    ));
    assert!(rx.was_evicted_slow_consumer());
    assert_eq!(global.current_bytes(), 0);
}
