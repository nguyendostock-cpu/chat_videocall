//! Real `tokio::net::UdpSocket` socket binder and pool lifecycle (`ADR-009`, `WP-23`).

use std::collections::HashMap;
use std::io::ErrorKind;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU16, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use serde::{Deserialize, Serialize};
use tokio::net::UdpSocket;
use tokio::sync::watch;
use tracing::debug;
use uuid::Uuid;

use chat_common::clock::Clock;

use crate::backend::SfuError;
use crate::room::validate_remote_udp_addr;
use crate::svc::ActiveSpeakerTracker;

use super::udp_forwarding::{
    ForwardingTable, RecvLoopContext, TransportEntry, TransportTaskHandle, run_transport_recv_loop,
};
use super::{RtpExtensionMapping, UdpPortRange};

const MAX_PORT_SCAN_ATTEMPTS: usize = 512;

/// Direction of an allocated UDP SFU transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportDirection {
    Send,
    Recv,
    Bidirectional,
}

/// Bound UDP socket endpoint returned by `CREATE_TRANSPORT`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllocatedTransport {
    pub transport_id: Uuid,
    pub local_addr: SocketAddr,
    pub direction: TransportDirection,
    pub worker_id: usize,
}

/// Atomic forwarding/drop/pause counters exposed to metrics and tests.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ForwardingPoolCounters {
    pub forwarded_packets: u64,
    pub dropped_packets: u64,
    pub paused_consumers: usize,
}

/// Real `tokio::net::UdpSocket` forwarding pool routing encrypted SRTP datagrams verbatim.
#[derive(Debug)]
pub struct UdpForwardingPool {
    bind_ip: IpAddr,
    port_range: UdpPortRange,
    next_port_cursor: AtomicU16,
    ext_map: RtpExtensionMapping,
    pub(super) speaker_hold_window_ms: i64,
    pub(super) clock: Arc<dyn Clock>,
    pub(super) table: Arc<RwLock<ForwardingTable>>,
    pub(super) speakers: Arc<RwLock<HashMap<String, ActiveSpeakerTracker>>>,
    tasks: Mutex<HashMap<Uuid, TransportTaskHandle>>,
    forwarded_packets: Arc<AtomicU64>,
    dropped_packets: Arc<AtomicU64>,
    paused_consumers: AtomicUsize,
}

impl Drop for UdpForwardingPool {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.tasks.lock() {
            for (_, task) in guard.drain() {
                task.stop();
            }
        }
    }
}

impl UdpForwardingPool {
    /// Creates a UDP forwarding pool bound to `bind_ip` across `port_range`.
    #[must_use]
    pub fn new(
        bind_ip: IpAddr,
        port_range: UdpPortRange,
        ext_map: RtpExtensionMapping,
        speaker_hold_window_ms: i64,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            bind_ip,
            port_range,
            next_port_cursor: AtomicU16::new(0),
            ext_map,
            speaker_hold_window_ms,
            clock,
            table: Arc::new(RwLock::new(ForwardingTable::default())),
            speakers: Arc::new(RwLock::new(HashMap::new())),
            tasks: Mutex::new(HashMap::new()),
            forwarded_packets: Arc::new(AtomicU64::new(0)),
            dropped_packets: Arc::new(AtomicU64::new(0)),
            paused_consumers: AtomicUsize::new(0),
        }
    }

    /// Binds a real `tokio::net::UdpSocket` and starts its zero-decryption receive loop.
    pub async fn allocate_transport(
        &self,
        room_id: &str,
        user_id: Uuid,
        transport_id: Uuid,
        direction: TransportDirection,
        worker_id: usize,
    ) -> Result<AllocatedTransport, SfuError> {
        let (socket, local_addr) = self.bind_udp_socket().await?;
        let socket = Arc::new(socket);
        {
            let mut guard = self
                .table
                .write()
                .map_err(|_| lock_err("forwarding table"))?;
            guard.transports.insert(
                transport_id,
                TransportEntry {
                    room_id: room_id.to_owned(),
                    user_id,
                    socket: Arc::clone(&socket),
                    remote_addr: None,
                },
            );
        }
        let task = self.spawn_recv_loop(transport_id, socket);
        if let Ok(mut task_guard) = self.tasks.lock() {
            task_guard.insert(transport_id, task);
        }
        debug!(
            target: "chat_sfu_node::router",
            worker_id,
            local_port = local_addr.port(),
            "allocated SFU UDP transport socket"
        );
        Ok(AllocatedTransport {
            transport_id,
            local_addr,
            direction,
            worker_id,
        })
    }

    /// Sets the peer's remote UDP endpoint for outbound consumer forwarding.
    pub fn connect_transport(
        &self,
        transport_id: Uuid,
        remote_addr: Option<SocketAddr>,
    ) -> Result<(), SfuError> {
        if let Some(addr) = remote_addr {
            validate_remote_udp_addr(addr, self.bind_ip.is_loopback())?;
        }
        let mut guard = self
            .table
            .write()
            .map_err(|_| lock_err("forwarding table"))?;
        let Some(entry) = guard.transports.get_mut(&transport_id) else {
            return Err(SfuError::InvalidInput {
                message: format!("unknown SFU transport {transport_id}"),
            });
        };
        entry.remote_addr = remote_addr;
        Ok(())
    }

    /// Snapshots forwarded/dropped/paused counters for metrics & integration assertions.
    #[must_use]
    pub fn counters(&self) -> ForwardingPoolCounters {
        ForwardingPoolCounters {
            forwarded_packets: self.forwarded_packets.load(Ordering::Relaxed),
            dropped_packets: self.dropped_packets.load(Ordering::Relaxed),
            paused_consumers: self.paused_consumers.load(Ordering::Relaxed),
        }
    }

    pub(super) fn recompute_paused_count(&self, guard: &ForwardingTable) {
        let count = guard.consumers.values().filter(|c| c.paused).count();
        self.paused_consumers.store(count, Ordering::Relaxed);
    }

    pub(super) fn stop_transport_tasks(&self, transport_ids: &[Uuid]) {
        if let Ok(mut guard) = self.tasks.lock() {
            for tid in transport_ids {
                if let Some(task) = guard.remove(tid) {
                    task.stop();
                }
            }
        }
    }

    async fn bind_udp_socket(&self) -> Result<(UdpSocket, SocketAddr), SfuError> {
        if self.port_range.min_port == 0 && self.port_range.max_port == 0 {
            let sock = UdpSocket::bind(SocketAddr::new(self.bind_ip, 0))
                .await
                .map_err(|err| bind_err(&err))?;
            let addr = sock.local_addr().map_err(|err| bind_err(&err))?;
            return Ok((sock, addr));
        }

        let span = self.port_range.len();
        let attempts = span.min(MAX_PORT_SCAN_ATTEMPTS);
        let start = usize::from(self.next_port_cursor.fetch_add(1, Ordering::Relaxed));
        for step in 0..attempts {
            let offset = u16::try_from((start + step) % span).unwrap_or(0);
            let port = self.port_range.min_port.saturating_add(offset);
            match UdpSocket::bind(SocketAddr::new(self.bind_ip, port)).await {
                Ok(sock) => {
                    let addr = sock.local_addr().map_err(|err| bind_err(&err))?;
                    return Ok((sock, addr));
                }
                Err(err) if err.kind() == ErrorKind::AddrInUse => {}
                Err(err) => return Err(bind_err(&err)),
            }
        }
        Err(SfuError::BackendUnavailable {
            reason: "exhausted configured SFU UDP port range".to_owned(),
        })
    }

    fn spawn_recv_loop(&self, transport_id: Uuid, socket: Arc<UdpSocket>) -> TransportTaskHandle {
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
        let ctx = RecvLoopContext {
            transport_id,
            socket,
            ext_map: self.ext_map,
            speaker_hold_window_ms: self.speaker_hold_window_ms,
            clock: Arc::clone(&self.clock),
            table: Arc::clone(&self.table),
            speakers: Arc::clone(&self.speakers),
            forwarded_packets: Arc::clone(&self.forwarded_packets),
            dropped_packets: Arc::clone(&self.dropped_packets),
        };
        let join_handle = tokio::spawn(async move {
            run_transport_recv_loop(ctx, &mut shutdown_rx).await;
        });
        TransportTaskHandle {
            shutdown_tx,
            join_handle,
        }
    }
}

pub(super) fn lock_err(resource: &str) -> SfuError {
    SfuError::Internal {
        message: format!("poisoned lock on {resource}"),
    }
}

fn bind_err(err: &std::io::Error) -> SfuError {
    SfuError::BackendUnavailable {
        reason: format!("failed to bind SFU UDP socket: {err}"),
    }
}
