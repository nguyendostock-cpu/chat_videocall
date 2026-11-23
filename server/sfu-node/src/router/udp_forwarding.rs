//! Internal forwarding table and zero-decryption UDP datagram receive loop (`WP-23`).

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use metrics::counter;
use tokio::net::UdpSocket;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use uuid::Uuid;

use chat_common::clock::Clock;

use crate::backend::SfuLayerSelection;
use crate::metrics::{METRIC_SFU_DROPPED_PACKETS_TOTAL, METRIC_SFU_FORWARDED_PACKETS_TOTAL};
use crate::svc::ActiveSpeakerTracker;

use super::{RtpExtensionMapping, RtpMetadataView, SvcHeaderDescriptor, parse_rtp_packet_metadata};

const MAX_UDP_PACKET_BYTES: usize = 2_048;

#[derive(Debug)]
pub(super) struct TransportEntry {
    pub(super) room_id: String,
    pub(super) user_id: Uuid,
    pub(super) socket: Arc<UdpSocket>,
    pub(super) remote_addr: Option<SocketAddr>,
}

#[derive(Debug)]
pub(super) struct ProducerRoute {
    pub(super) room_id: String,
    pub(super) user_id: Uuid,
    pub(super) consumer_ids: Vec<Uuid>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct ConsumerRoute {
    pub(super) producer_key: (Uuid, u32),
    pub(super) transport_id: Uuid,
    pub(super) allowed_layer: SfuLayerSelection,
    pub(super) paused: bool,
}

#[derive(Debug, Default)]
pub(super) struct ForwardingTable {
    pub(super) transports: HashMap<Uuid, TransportEntry>,
    pub(super) producers: HashMap<(Uuid, u32), ProducerRoute>,
    pub(super) producer_keys: HashMap<Uuid, (Uuid, u32)>,
    pub(super) consumers: HashMap<Uuid, ConsumerRoute>,
}

#[derive(Debug)]
pub(super) struct TransportTaskHandle {
    pub(super) shutdown_tx: watch::Sender<bool>,
    pub(super) join_handle: JoinHandle<()>,
}

impl TransportTaskHandle {
    pub(super) fn stop(self) {
        // Watch receiver may already be dropped if the UDP loop exited earlier.
        let _ = self.shutdown_tx.send(true);
        self.join_handle.abort();
    }
}

pub(super) struct RecvLoopContext {
    pub(super) transport_id: Uuid,
    pub(super) socket: Arc<UdpSocket>,
    pub(super) ext_map: RtpExtensionMapping,
    pub(super) speaker_hold_window_ms: i64,
    pub(super) clock: Arc<dyn Clock>,
    pub(super) table: Arc<RwLock<ForwardingTable>>,
    pub(super) speakers: Arc<RwLock<HashMap<String, ActiveSpeakerTracker>>>,
    pub(super) forwarded_packets: Arc<AtomicU64>,
    pub(super) dropped_packets: Arc<AtomicU64>,
}

pub(super) async fn run_transport_recv_loop(
    ctx: RecvLoopContext,
    shutdown_rx: &mut watch::Receiver<bool>,
) {
    let mut buf = [0_u8; MAX_UDP_PACKET_BYTES];
    loop {
        tokio::select! {
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    break;
                }
            }
            recv_res = ctx.socket.recv_from(&mut buf) => {
                match recv_res {
                    Ok((len, src)) => {
                        if let Some(packet) = buf.get(..len) {
                            forward_single_packet(&ctx, packet, src).await;
                        }
                    }
                    Err(_) => break,
                }
            }
        }
    }
}

pub(super) fn remove_transport_routes(guard: &mut ForwardingTable, transport_id: Uuid) {
    guard.transports.remove(&transport_id);

    let dead_producer_keys: Vec<(Uuid, u32)> = guard
        .producers
        .keys()
        .copied()
        .filter(|(tid, _)| *tid == transport_id)
        .collect();
    for key in &dead_producer_keys {
        guard.producers.remove(key);
    }
    guard
        .producer_keys
        .retain(|_, key| !dead_producer_keys.contains(key));

    let dead_consumers: Vec<Uuid> = guard
        .consumers
        .iter()
        .filter(|(_, c)| {
            c.transport_id == transport_id || dead_producer_keys.contains(&c.producer_key)
        })
        .map(|(cid, _)| *cid)
        .collect();
    for cid in &dead_consumers {
        guard.consumers.remove(cid);
    }
    for producer in guard.producers.values_mut() {
        producer
            .consumer_ids
            .retain(|cid| !dead_consumers.contains(cid));
    }
}

type ForwardTarget = (Arc<UdpSocket>, SocketAddr);

struct ForwardingBatch {
    room_id: String,
    user_id: Uuid,
    targets: Vec<ForwardTarget>,
}

async fn forward_single_packet(ctx: &RecvLoopContext, packet: &[u8], src: SocketAddr) {
    let Ok(meta) = parse_rtp_packet_metadata(packet, ctx.ext_map) else {
        record_drops(&ctx.dropped_packets, 1);
        return;
    };
    let Some(batch) = resolve_forwarding_targets(ctx, &meta, src) else {
        return;
    };

    if let Some(audio) = meta.audio_level
        && let Ok(mut spk) = ctx.speakers.write()
    {
        let tracker = spk
            .entry(batch.room_id)
            .or_insert_with(|| ActiveSpeakerTracker::new(ctx.speaker_hold_window_ms));
        tracker.observe_audio_level(
            batch.user_id,
            audio.audio_level_dbov,
            audio.voice_activity,
            ctx.clock.now_unix_millis(),
        );
    }

    for (target_socket, remote_addr) in batch.targets {
        if target_socket.send_to(packet, remote_addr).await.is_ok() {
            ctx.forwarded_packets.fetch_add(1, Ordering::Relaxed);
            counter!(METRIC_SFU_FORWARDED_PACKETS_TOTAL).increment(1);
        } else {
            record_drops(&ctx.dropped_packets, 1);
        }
    }
}

fn resolve_forwarding_targets(
    ctx: &RecvLoopContext,
    meta: &RtpMetadataView,
    src: SocketAddr,
) -> Option<ForwardingBatch> {
    let Ok(guard) = ctx.table.read() else {
        record_drops(&ctx.dropped_packets, 1);
        return None;
    };
    let Some(transport) = guard.transports.get(&ctx.transport_id) else {
        record_drops(&ctx.dropped_packets, 1);
        return None;
    };
    if let Some(expected) = transport.remote_addr
        && src != expected
    {
        record_drops(&ctx.dropped_packets, 1);
        return None;
    }
    let Some(producer) = guard.producers.get(&(ctx.transport_id, meta.fixed.ssrc)) else {
        record_drops(&ctx.dropped_packets, 1);
        return None;
    };
    if producer.consumer_ids.is_empty() {
        record_drops(&ctx.dropped_packets, 1);
        return Some(ForwardingBatch {
            room_id: producer.room_id.clone(),
            user_id: producer.user_id,
            targets: Vec::new(),
        });
    }

    let mut targets = Vec::with_capacity(producer.consumer_ids.len());
    let mut dropped = 0_u64;
    for cid in &producer.consumer_ids {
        match resolve_consumer_target(&guard, *cid, meta.svc_descriptor) {
            Some(target) => targets.push(target),
            None => dropped += 1,
        }
    }
    if dropped > 0 {
        record_drops(&ctx.dropped_packets, dropped);
    }
    Some(ForwardingBatch {
        room_id: producer.room_id.clone(),
        user_id: producer.user_id,
        targets,
    })
}

fn resolve_consumer_target(
    guard: &ForwardingTable,
    consumer_id: Uuid,
    svc: Option<SvcHeaderDescriptor>,
) -> Option<(Arc<UdpSocket>, SocketAddr)> {
    let consumer = guard.consumers.get(&consumer_id)?;
    if consumer.paused || !svc_layer_permitted(svc, consumer.allowed_layer) {
        return None;
    }
    let entry = guard.transports.get(&consumer.transport_id)?;
    let addr = entry.remote_addr?;
    Some((Arc::clone(&entry.socket), addr))
}

const fn svc_layer_permitted(svc: Option<SvcHeaderDescriptor>, allowed: SfuLayerSelection) -> bool {
    let Some(desc) = svc else {
        return true;
    };
    desc.layers.spatial <= allowed.spatial && desc.layers.temporal <= allowed.temporal
}

fn record_drops(counter_ref: &AtomicU64, amount: u64) {
    counter_ref.fetch_add(amount, Ordering::Relaxed);
    counter!(METRIC_SFU_DROPPED_PACKETS_TOTAL).increment(amount);
}
