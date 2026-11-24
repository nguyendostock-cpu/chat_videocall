# Kiến Trúc Tổng Thể Hệ Thống & Thiết Kế Chịu Lỗi Production (`system-architecture.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (5 OS)
- **Chặng**: Chặng 2–3 — Thiết Kế Kiến Trúc Toàn Diện GĐ1–GĐ4 *(Cập nhật Wave 0A — Giai đoạn 4)*
- **Vai trò sở hữu**: `agile-architect` (Principal Solution Architect)
- **Cập nhật lần cuối**: 2026-11-24
- **Tài liệu liên kết**:
  - [agile-state.md](file:///D:/Project/Idea/chat_videocall/docs/04-sprint-management/agile-state.md) (`A1`–`A4`, `G1-D1`..`G1-D4`, `G3-P3-D2`)
  - [tech-stack-decision.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/tech-stack-decision.md)
  - [architecture-decision-record.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/architecture-decision-record.md) (`ADR-001`..`ADR-010`)
  - [coding-standards.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/coding-standards.md)
  - [database-design.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/database-design.md)
  - [api-design.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/api-design.md)

---

## 1. Tổng Quan Kiến Trúc & Nguyên Tắc Thiết Kế Bắt Buộc

Kiến trúc hệ thống chuyển hóa trực tiếp 4 quyết định nền tảng (`A1`–`A4`), 4 quyết định chốt tại Gate 1 (`G1-D1`..`G1-D4`), 10 quyết định công nghệ (`ADR-001`..`ADR-010`), quyết định GĐ4 **`G3-P3-D2`** (`0` OpenSSL, `100%` crate sẵn trong `Cargo.lock`, trần `<= 400` dòng toàn kho) và 3 Guardrails chuyển tiếp từ `gate-1-critique.md` §5 thành bản thiết kế sẵn sàng triển khai song song:

1. **Phân tầng phần cứng trung thực & Sẵn sàng Scale ngang (`A1`, `ADR-001`, `ADR-009`, `ADR-010`)**:
   - **GĐ1–GĐ2 (1 VPS 2 GB RAM / 2 vCPU)**: Chạy Modular Monolith Rust + PostgreSQL 18.7 + Nginx `1.30.7+` L4 SNI + `coturn` (từ GĐ2), **không chạy SFU**, mục tiêu ≤ 2.000 WS online, 100–150 msg/s, **Peak RSS ≤ 1.400 MB (68,4%)**.
   - **GĐ3 (1 VPS 4 GB RAM / 2–4 vCPU)**: Bật **`chat-sfu-node`** Pure-Rust Zero-Decryption UDP RTP/SRTP Router (`#![forbid(unsafe_code)]`, `0` OpenSSL, ẩn sau trait `SfuMediaBackend`, `ADR-009`) cho 5–10 phòng nhóm (3–16 người + Screen Share 5 OS) + ≤ 5.000 WS online, **Peak RSS ≤ 3.000 MB (73,2%)** *(thực đo Gate 3 GĐ3 đạt `1.121,98 MiB`)*.
   - **GĐ4 (Scale 100.000+ người dùng)**: Tách ngang thành cụm Stateless Gateway Nodes (`10k–25k WS/node`) nối qua **`ClusterBroker` TCP Pub/Sub** (sau trait `MessageBroker`), chống bão đọc phòng nóng bằng **`SingleflightCoalescer`** (`500` yêu cầu → `1` DB query), phân mảnh/tách đọc bằng **`ShardRouter` + `ReadReplicaSelector`**, sao lưu AEAD (`chat-admin-cli backup-seal`) + **`wal-archive-s3.sh` (`RPO <= 15m`)**, cụm Geo-SFU/TURN **`RegionMediaDirectory` (failover `<= 30s`)**, truyền tải **`quinn` QUIC + fallback WSS `<= 2s`** + **Smart Heartbeat Mars (`45s..300s`)**, và tách cụm Remote Client Telemetry Zero-PII mà **không phá vỡ hợp đồng Client GĐ1–GĐ3**.
2. **Local-First Single Owner, Pure-Rust Encrypting VFS & E2EE/iOS NSE Spool (`A2`, `G1-D2`, `G1-D4`, `ADR-002`, `ADR-007`, `ADR-010`)**:
   - Client `core-sdk` (Rust) sở hữu độc quyền SQLite (`WAL` + `FTS5` custom Vietnamese tokenizer `vi_norm` chuẩn hóa dấu & `đ/Đ → d`, Schema `v2` ở GĐ4) trong **private sandbox của Main App**, mã hóa toàn tệp `.db`/`-wal` ở GĐ4 bằng **Pure-Rust Encrypting VFS (`encrypted_vfs.rs` `ChaCha20 + HKDF + .keymeta`, `0` OpenSSL)** kèm Encrypt-in-Place migration, AEAD Backup Export/Import và LAN QR Resumable Transfer (`64 KiB` chunks).
   - E2EE (`US-033`): Safe Rust `X3DH` + `Double Ratchet` + `Sender Keys` + 60-digit Safety Number + SFrame trên `chat-sfu-node` zero-decryption; tiến trình **iOS `NotificationServiceExtension` (`< 24 MB` RAM)** tuyệt đối không mở SQLite WAL (`0` `0xdead10cc`), chỉ ghi **append-only AEAD `.spool.enc` files** trong App Group để `core-sdk` Single-Writer nhập idempotent qua `ingest_ios_nse_spool`.
   - Server tách **Bảng Trạng thái Bền vững** khỏi **Bảng Tin nhắn Phân vùng theo Ngày** (TTL 14 ngày mặc định, `DETACH CONCURRENTLY` + `DROP TABLE < 50 ms`) và **Bảng Bảo lưu Trung hạn** (`message_tombstones`, `audit_logs`, và `telemetry_client_events` Zero-PII phân vùng tháng); Media `<= 25 MB` đi trực tiếp qua S3/R2 Presigned URL.
3. **Hybrid Media P2P + Zero-Decryption SFU/SFrame & Đóng gói Chuẩn 5 OS (`A3`, `A4`, `ADR-005`, `ADR-006`, `ADR-009`, `ADR-010`)**:
   - **Gọi 1-1 P2P** qua STUN (~80–85% 0 qua server), fallback `coturn` UDP/TCP 3478 & TURN-TLS 443 qua L4 TLS SNI (kèm IP-binding `SEC-G2-L01`).
   - **Gọi nhóm 3–16 người + Screen Share** chuyển Make-Before-Break sang `chat-sfu-node` (10 lệnh gồm `CLOSE_PRODUCER`) với Opus (DTX + FEC/RED), VP9/AV1 SVC, Viewport-aware Subscription, Audio-first Fallback và **SFrame E2EE** zero-decryption qua SFU.
   - **Đóng gói phát hành 5 OS (`US-030`, `US-031`)**: Mobile per-ABI `<= 35 MB`, Desktop `.msi`/`.dmg`/`.deb` `<= 45 MB`, Linux `AppImage` `<= 75 MB` (`RPATH=$ORIGIN/lib`, **cấm tuyệt đối bundle `libpipewire`/`libspa`/`libdbus`** xung đột ABI với host PipeWire!), kèm dọn LRU cache tự động khi đĩa trống `< 50 MB`.

> **Lưu ý về Thành phần AI/SLM**: Dự án không có thành phần AI/SLM (không huấn luyện, không suy luận RAG/LLM), do đó không áp dụng mục Kiến trúc AI.

---

## 2. Sơ Đồ Kiến Trúc C4 (Context, Container & Component Views)

### 2.1. C4 Level 1 — System Context Diagram

```mermaid
flowchart TB
    subgraph Users["Người Dùng Cuối (5 Hệ Điều Hành)"]
        U_Desktop["Desktop Client\nWindows / macOS / Ubuntu-Debian\n(Flutter + core-sdk Rust)"]
        U_Mobile["Mobile Client\nAndroid / iOS\n(Flutter + core-sdk + Native Bridges)"]
    end

    Admin["Quản Trị Viên Hệ Thống\n(Ops / Self-Host Admin)"]

    subgraph System["Hệ Thống Chat & Video Call Đa Nền Tảng"]
        CorePlatform["Nền Tảng Backend Rust + Media\n(Chat WSS, REST API, Sync Engine,\ncoturn STUN/TURN, mediasoup-rs SFU)"]
    end

    subgraph External["Hệ Thống & Dịch Vụ Bên Ngoài"]
        S3["Object Storage S3 / Cloudflare R2\n(Media Blob <= 25 MB, Lifecycle 14 ngày)"]
        APNs["Apple APNs & PushKit\n(iOS Alert + VoIP Push)"]
        FCM["Google FCM\n(Android High-Priority Data Push)"]
        SMTP["SMTP / Email Service\n(Password Reset & Verify Email)"]
        Monitor["External Monitoring & Alerting\n(OpenMetrics Scraper + Telegram/Webhook)"]
    end

    U_Desktop -->|"WSS TLS 1.3 (Protobuf) & HTTP/2 REST"| CorePlatform
    U_Mobile -->|"WSS TLS 1.3 (Protobuf) & HTTP/2 REST"| CorePlatform
    U_Desktop <-->|"WebRTC P2P DTLS-SRTP (~80-85% trực tiếp)"| U_Mobile
    U_Desktop -->|"Presigned PUT/GET (HTTP/2 <= 25 MB)"| S3
    U_Mobile -->|"Presigned PUT/GET (HTTP/2 <= 25 MB)"| S3

    Admin -->|"SSH + Unix Socket admin-cli & SIGHUP"| CorePlatform

    CorePlatform -->|"SigV4 Presign, HEAD/Range 8KB, Delete"| S3
    CorePlatform -->|"HTTP/2 Push (Circuit Breaker)"| APNs
    CorePlatform -->|"HTTP/2 Push (Circuit Breaker)"| FCM
    CorePlatform -->|"TLS SMTP (Token đặt lại mật khẩu)"| SMTP
    APNs -->|"Đánh thức nền & CallKit"| U_Mobile
    FCM -->|"Đánh thức Doze & FGS"| U_Mobile
    Monitor -->|"Scrape /metrics nội bộ (WireGuard/mTLS)"| CorePlatform
```

### 2.2. C4 Level 2A — Container View: 1 VPS 2 GB (GĐ1–GĐ2) & Nâng Cấp 1 VPS 4 GB (GĐ3)

Sơ đồ dưới đây thể hiện chính xác kiến trúc 1 địa chỉ IPv4 công cộng với L4 TLS SNI cổng `TCP 443`, cô lập tuyệt đối `/metrics` và `admin.sock` trên loopback nội bộ, và ranh giới phân tầng VPS 2 GB vs 4 GB (`A1`, `ADR-005`).

```mermaid
flowchart TB
    Client["5-OS Clients\n(core-sdk + flutter-webrtc)"]
    S3Ext["Cloudflare R2 / S3-Compatible\n(Presigned PUT/GET + Lifecycle 14d)"]
    ExtOps["External Monitoring / WireGuard"]

    subgraph VPS["1 VPS Ubuntu 24.04 LTS — 1 Public IPv4 (2 GB RAM GĐ1-2 | 4 GB RAM GĐ3)"]
        subgraph Edge["Tầng Biên Mạng (~300 MB OS+Proxy trên 2GB / ~400 MB trên 4GB)"]
            NginxL4["Nginx 1.30.7+ L4 Stream\nTCP :443 ssl_preread SNI"]
            NginxL7["Nginx L7 HTTP/2 + WSS\n127.0.0.1:8443 (PROXY Protocol)\nlimit_conn <= 20 WS/IP, chặn /metrics"]
        end

        subgraph App["Tiến Trình Rust Modular Monolith (<= 420 MB trên 2GB | <= 700 MB trên 4GB)"]
            Gateway["chat-gateway (Axum 0.8 + Tokio)\nHTTP/2 REST + Binary WSS :8080\n/metrics nội bộ 127.0.0.1:9091\nadmin.sock (mode 0660)"]
            SyncEng["chat-sync-engine\nSeq Allocator, Watermark Sync,\nDaily Partition TTL GC, Tombstone"]
        end

        subgraph MediaTier["Tầng Media Realtime"]
            Coturn["coturn 4.19.2+ (Bật từ GĐ2)\nUDP/TCP :3478 & TLS 127.0.0.1:5349\n(<= 150 MB trên 2GB | <= 250 MB trên 4GB)"]
            SFU["chat-sfu-node: mediasoup-rs (Chỉ bật GĐ3 trên VPS 4GB)\n1-2 C++ Workers, UDP :40000-49999\n(<= 650 MB Peak RSS, không Node.js)"]
        end

        subgraph DataTier["Tầng Dữ Liệu & Vận Hành Nội Bộ"]
            PG["PostgreSQL 18.7\n127.0.0.1:5432\n(<= 450 MB, max_conn=20 trên 2GB |\n<= 850 MB, max_conn=25 trên 4GB)"]
            AdminCLI["chat-admin-cli\n(SSH cục bộ, SIGHUP)"]
            LocalMedia["LocalFsStorage Fallback\n(Chỉ Dev/Test/Self-host không S3\n<= 40-50% SSD, Early Evict > 75%)"]
        end
    end

    Client -->|"TCP 443 SNI: chat.domain"| NginxL4
    Client -->|"TCP 443 SNI: turn.domain"| NginxL4
    Client -->|"UDP/TCP 3478 (STUN/TURN)"| Coturn
    Client -.->|"GĐ3: UDP 40000-49999 DTLS-SRTP"| SFU
    Client -->|"GĐ1b+: Presigned PUT/GET trực tiếp"| S3Ext

    NginxL4 -->|"chat.domain (PROXY protocol)"| NginxL7
    NginxL4 -->|"turn.domain (L4 passthrough)"| Coturn
    NginxL7 -->|"HTTP/2 + WSS"| Gateway

    Gateway --> SyncEng
    Gateway -.->|"GĐ3: In-process / IPC Room Control"| SFU
    Gateway -->|"sqlx pool <= 20-25"| PG
    SyncEng -->|"sqlx pool + Partition DDL"| PG
    Gateway -->|"SigV4 Presign + HEAD/Range 8KB"| S3Ext
    Gateway -.->|"Fallback trait ObjectStorage"| LocalMedia
    AdminCLI -->|"Unix Socket /run/chat-server/admin.sock"| Gateway
    ExtOps -->|"WireGuard/mTLS -> 127.0.0.1:9091/metrics"| Gateway
```

### 2.3. C4 Level 2B — Kiến Trúc Mở Rộng Ngang 100.000+ Người Dùng & Đa Vùng (GĐ4 — `US-043`, `US-044`, `US-045`)

Sơ đồ dưới đây chốt kiến trúc thực thi GĐ4 với **`0` OpenSSL**, sử dụng **`ClusterBroker` TCP Pub/Sub** (sau trait `MessageBroker`), **`SingleflightCoalescer`** gộp `500` yêu cầu phòng nóng thành `1` truy vấn DB, **`ShardRouter` + `ReadReplicaSelector`**, **`RegionMediaDirectory`** Geo-SFU/TURN failover `<= 30s`, **`quinn` QUIC + fallback WSS `<= 2s`**, **`SFrame` zero-decryption** trên `chat-sfu-node`, và **AEAD Backup + WAL Archiving (`RPO <= 15m`)**:

```mermaid
flowchart TB
    Clients["100k+ Clients 5 OS (20k-30k WS/QUIC đồng thời)\nquinn QUIC 0-RTT (UDP 443) + Fallback WSS <= 2s\nSmart Heartbeat Mars 45s..300s | E2EE + SFrame"]

    subgraph EdgeGlobal["Tầng Biên Toàn Cầu (Availability >= 99.9%)"]
        GLB["Anycast DNS + L4/L7 Load Balancer\nTCP 443 (WSS/HTTP2) + UDP 443 (QUIC)\nZero-Downtime Rolling Deploy + Drain"]
        EdgeS3["Multi-Region S3 / Cloudflare R2\nMedia TTL 14d + AEAD Backup + WAL Archive (RPO <= 15m)"]
    end

    subgraph StatelessTier["Cụm Stateless Rust Gateways (10k-25k WS/QUIC mỗi Node 2vCPU-2GB)"]
        GW1["Gateway Node 1 (chat-gateway)\nQUIC + WSS | moka revoked_sessions\nSingleflightCoalescer (500 -> 1 DB)\nShardRouter + ReadReplicaSelector"]
        GW2["Gateway Node 2 (chat-gateway)\nQUIC + WSS | moka revoked_sessions\nSingleflightCoalescer (500 -> 1 DB)\nShardRouter + ReadReplicaSelector"]
        GWn["Gateway Node N"]
    end

    subgraph Backbone["Xương Sống Liên Cụm (MessageBroker Trait)"]
        CBroker["ClusterBroker TCP Pub/Sub\nLength-Prefixed Framed TCP Bus\nChat Fanout P95 <= 200ms, E2EE SenderKeys,\nCall Signaling & SessionRevocations Bus\n(Sẵn sàng adapter NATS JetStream khi cần)"]
    end

    subgraph StorageScale["Tầng Lưu Trữ Phân Mảnh & Phục Hồi (RPO <= 15 phút)"]
        PGShard0["PG18 Shard 0..K Primary\ncluster_shard_map (conversation_id hash)\nwal-archive-s3.sh + admin-cli backup-seal AEAD"]
        PGReplicas["PG18 Read Replicas (hot_standby)\nWatermark Sync, Snapshot & PreKey Reads\nqua ReadReplicaSelector"]
    end

    subgraph MediaRegions["Cụm Media Đa Vùng (RegionMediaDirectory — Failover <= 30s)"]
        RegDir["RegionMediaDirectory\nHealthcheck <= 30s & CPU <= 70% Guard\n?region= -> /ice-servers & /sfu-token"]
        SFU_A["Region A: chat-sfu-node (Safe Rust)\nZero-Decryption SRTP + SFrame Pass-Through\n10 lệnh (gồm CLOSE_PRODUCER), Cap 16/phòng"]
        SFU_B["Region B: chat-sfu-node (Safe Rust)\nZero-Decryption SRTP + SFrame Pass-Through\nFailover Target <= 30s"]
        TURN_Geo["Multi-Region coturn Cluster\nHMAC + IP-Binding (SEC-G2-L01) + SSRF Guard"]
    end

    subgraph TelemetryPlane["Tầng Giám Sát & Telemetry Tách Rời (US-043)"]
        TelIngest["Remote Client Telemetry Collector\nPOST /api/v1/telemetry/client-events\nOpt-in, Sampled, Zero-PII (0 ID thô)"]
        TelDB[("telemetry_client_events_YYYY_MM\nPhân vùng tháng — 0 cột PII")]
        ObsStack["VictoriaMetrics + Alertmanager\nScrape /metrics nội bộ"]
    end

    Clients -->|"QUIC UDP 443 / Fallback WSS <= 2s"| GLB
    Clients -->|"Presigned PUT/GET"| EdgeS3
    Clients <-->|"DTLS-SRTP + SFrame (0% SFU decrypt)"| SFU_A
    Clients <-->|"Failover <= 30s"| SFU_B
    Clients <-->|"TURN UDP/TCP/TLS 443"| TURN_Geo
    Clients -.->|"Opt-in Zero-PII Batch"| TelIngest

    GLB --> GW1
    GLB --> GW2
    GLB --> GWn

    GW1 <--> CBroker
    GW2 <--> CBroker
    GWn <--> CBroker

    GW1 -->|"Writes theo ShardRouter"| PGShard0
    GW2 -->|"Writes theo ShardRouter"| PGShard0
    GW1 -->|"Reads theo ReadReplicaSelector"| PGReplicas
    GWn -->|"Reads theo ReadReplicaSelector"| PGReplicas
    PGShard0 -->|"Streaming Replication"| PGReplicas
    PGShard0 -->|"wal-archive-s3.sh + backup-seal AEAD"| EdgeS3

    GW1 --> RegDir
    GW2 --> RegDir
    RegDir --> SFU_A
    RegDir --> SFU_B
    RegDir --> TURN_Geo

    TelIngest --> TelDB
    TelIngest --> ObsStack
    GW1 --> ObsStack
```

### 2.4. C4 Level 3A — Component View & Kiến Trúc Meso Backend (`server/` — GĐ1–GĐ4)

```mermaid
flowchart LR
    subgraph Inbound["Cổng Vào"]
        HTTP_IN["HTTP/2 REST\n/api/v1/* (64 KiB / 26 MiB)"]
        WS_IN["Binary WSS /v1/ws\n& quinn QUIC UDP (GĐ4)"]
        ADMIN_IN["Unix Socket admin.sock\n& admin-cli backup-seal"]
        SIG_IN["OS Signals\nSIGHUP / SIGTERM"]
    end

    subgraph GatewayCrate["server/gateway (chat-gateway) — VSA modules/ + Hạ Tầng Cắt Ngang"]
        MW["middleware/\n1. real_ip (PROXY)\n2. rate_limit (GCRA)\n3. auth_jwt (EdDSA)\n4. moka revoked_sessions\n5. body_limit (64KiB/26MiB)"]
        AuthSvc["modules/{auth,devices,users,invites}/\nArgon2id Semaphore + Reuse Detect"]
        ConvSvc["modules/{conversations,blocks,reports}/\nGroup RBAC + user_blocks + Report Guard"]
        MediaSvc["modules/media/\nAtomic Quota 100MB/d + Magic Bytes"]
        E2eeTelSvc["modules/{e2ee,telemetry}/ (GĐ4)\nPreKey Bundle + SenderKeys (0% decrypt)\nZero-PII Telemetry Ingest (Bounded)"]
        WsHub["ws/{hub,session,send_queue,codec}/ + quic/\nByte-Budget 64-128KB/conn + Global Cap\nquinn QUIC Listener (ALPN chat-v1-quic)"]
        SigRouter["signaling/ + modules/calls/\nGlare + TURN IP-Bound (SEC-G2-L01)\nMBB + RegionMediaDirectory (?region=)"]
        PushDisp["push/\nAPNs/PushKit + FCM via circuit_breaker/"]
        OpsCtrl["modules/probes/, audit/, admin_socket/\n/healthz /readyz /metrics + Cluster Status"]
    end

    subgraph SyncCrate["server/sync-engine (chat-sync-engine) — VSA + GĐ4 Scale"]
        SeqAlloc["seq_allocator/\n4-Shard Atomic CTE + Idempotency"]
        WmEval["watermark/ + coalescer/ (GĐ4)\nSingleflightCoalescer (500 -> 1 DB)\n4 Nhánh Tất Định + JOIN LATERAL"]
        ShardMod["sharding/ (GĐ4)\nShardRouter (conversation_id hash)\nReadReplicaSelector (Healthy/Lag)"]
        TombSvc["tombstone/ & group_fanout/\n90-180d Ledger + Bounded Semaphore(8)"]
        TtlGc["ttl_gc/\nDETACH CONCURRENTLY + DROP < 50ms\nOPK/SenderKey/Telemetry Partition GC"]
        Broker["broker/\nInProcessBroker (1-Node)\nClusterBroker TCP Pub/Sub (GĐ4)"]
    end

    subgraph SfuCrate["server/sfu-node (chat-sfu-node) — Safe Rust, 0 OpenSSL"]
        SfuMgr["SfuRouterBackend (trait SfuMediaBackend)\nZero-Decryption UDP SRTP + SFrame Pass-Through\n10 Actions (gồm CLOSE_PRODUCER) + Cap 16/room\nRegionMediaDirectory (Failover <= 30s)"]
    end

    subgraph CommonCrate["server/common & server/admin-cli"]
        Shared["chat-common: error, config (ArcSwap),\nsecurity (Redacted/OsRng), storage (S3/LocalFs),\nclock | chat-admin-cli: backup-seal/open AEAD"]
    end

    HTTP_IN --> MW
    WS_IN --> MW
    ADMIN_IN --> OpsCtrl
    SIG_IN --> OpsCtrl

    MW --> AuthSvc
    MW --> ConvSvc
    MW --> MediaSvc
    MW --> E2eeTelSvc
    MW --> WsHub
    MW --> SigRouter

    WsHub --> SeqAlloc
    WsHub --> WmEval
    WsHub --> TombSvc
    WsHub --> SigRouter
    WsHub <--> Broker
    SeqAlloc --> ShardMod
    WmEval --> ShardMod
    SeqAlloc --> Broker
    TombSvc --> Broker
    E2eeTelSvc --> Broker
    Broker --> PushDisp
    SigRouter --> SfuMgr
    SigRouter --> PushDisp
    OpsCtrl --> TtlGc
    OpsCtrl --> WsHub

    GatewayCrate --> CommonCrate
    SyncCrate --> CommonCrate
    SfuCrate --> CommonCrate
```

#### Mô Hình Kiến Trúc Tổ Chức Code 3 Cấp — Cấp Macro & Cấp Meso Backend (`server/`)

Toàn bộ mã nguồn hệ thống được tổ chức theo mô hình **3 Cấp (Macro → Meso Backend/SDK → Meso Flutter FSD)** bảo đảm ranh giới rõ ràng, khả năng song song hóa đa tác tử không xung đột và giữ nguyên **100%** Contract/Schema/Luồng nghiệp vụ từ Gate 2 sang GĐ4:

1. **Cấp 1 — Macro (Modular Monolith Workspace)**:
   - Hệ thống gồm 7 crate có trách nhiệm duy nhất và đồ thị phụ thuộc không vòng: `chat-proto` (Wire Contract), `chat-common` (Primitives & Hexagonal Traits), `chat-sync-engine` (Động cơ đồng bộ, `ClusterBroker`, `SingleflightCoalescer`, `ShardRouter`, `ReadReplicaSelector`, TTL GC), `chat-gateway` (HTTP/2 REST + WSS + `quinn` QUIC Gateway), `chat-sfu-node` (Pure-Rust Zero-Decryption UDP RTP/SRTP/SFrame Router + `RegionMediaDirectory`), `chat-admin-cli` (CLI vận hành cục bộ + `backup-seal`/`backup-open` AEAD) và `core-sdk` (Client Rust Core dùng chung 5 OS).
   - Ở GĐ4, nhiều node `chat-gateway` mở rộng ngang qua **`ClusterBroker`** (TCP Pub/Sub sau trait `MessageBroker`) và định tuyến DB qua `ShardRouter` + `ReadReplicaSelector` mà không thay đổi hợp đồng Client hay cấu trúc miền.
2. **Cấp 2 — Meso Backend (`server/`) — Vertical Slice Architecture (VSA) + Functional Core / Imperative Shell**:
   - **`server/gateway/src/`**:
     - Tổ chức các miền nghiệp vụ độc lập tại `modules/{auth,devices,users,blocks,invites,conversations,media,probes,reports,calls,e2ee,telemetry}/`, cùng các phân hệ hạ tầng cắt ngang `audit/`, `admin_socket/`, `ws/{hub,session,send_queue,codec}/`, `quic/` (GĐ4 `quinn` listener), `middleware/`, `circuit_breaker/`, `signaling/`, `push/`.
     - **Cửa ngõ công khai duy nhất (`mod.rs`)**: Mỗi thư mục miền chỉ phơi bày duy nhất 1 cổng giao tiếp công khai qua `mod.rs` (router, public types/services). **Nghiêm cấm** miền này import trực tiếp nội bộ `repo` hoặc `handlers` của miền khác (`use crate::modules::<mod_b>::(repo|handlers)` khi `<mod_b> != <mod_a>`).
     - **Phân tách trách nhiệm nội miền (5 tệp chuẩn)**:
       - `types.rs`: Áp dụng kỷ luật **Parse, Don't Validate** — kiểu miền đã kiểm chứng bất biến ngay tại lớp biên request/response.
       - `domain.rs` *(hoặc `domain/*.rs`)*: **Functional Core** thuần túy (**0% `sqlx::query`, 0% HTTP, 0% I/O, 0% đồng hồ hệ thống**; thời gian tiêm qua trait `Clock`).
       - `repo.rs` *(hoặc `repo/*.rs`)*: Cô lập 100% truy vấn PostgreSQL/SQLx, gom các câu SQL dài thành hằng số `const SQL_...: &str` ở đầu tệp để giữ thân hàm gọn sạch.
       - `handlers.rs` *(hoặc `handlers/*.rs`)*: **Imperative Shell** mỏng tiếp nhận Axum extractors, điều phối `types → domain → repo`, **cấm tuyệt đối** chứa `sqlx::query`.
       - `tests.rs` *(hoặc `*_tests.rs`)*: Bắt buộc tách riêng Unit Tests khỏi file production (trong file production chỉ khai báo `#[cfg(test)] mod tests;` hoặc `#[cfg(test)] #[path = "..._tests.rs"] mod tests;`, cấm khối `mod tests { ... }` nội tuyến).
   - **`server/sync-engine/src/`**:
     - Tổ chức thành các sub-module dạng thư mục độc lập: `seq_allocator/`, `watermark/`, `tombstone/`, `ttl_gc/`, `group_fanout/`, `broker/` (`InProcessBroker` & GĐ4 `ClusterBroker` TCP Pub/Sub), và bổ sung GĐ4 **`coalescer/`** (`SingleflightCoalescer` gộp 500 yêu cầu snapshot/watermark trùng khóa thành 1 truy vấn DB duy nhất) + **`sharding/`** (`ShardRouter` consistent-hash `conversation_id` + `ReadReplicaSelector` health/lag-aware).
     - Mỗi sub-module phơi bày cửa ngõ `mod.rs` và tách rõ **`domain.rs`** (0% SQL/I/O) + **`repo.rs`** (SQLx với hằng số `SQL_*`) + **`tests.rs`** tách riêng.
   - **`server/sfu-node/src/`**:
     - Bật `#![forbid(unsafe_code)]`, `0` OpenSSL; gồm `backend/` (`SfuMediaBackend`, `SfuRouterBackend`, 10 `SfuControlAction` gồm `CloseProducer`), `room/` (quota `4/4/64`, `CLOSE_PRODUCER`, `330s` revocation), `router/` (Zero-Decryption UDP RTP/SRTP/SFrame forwarding), `svc/`, `token/` (`EdDSA`), và bổ sung GĐ4 **`region/`** (`RegionMediaDirectory` theo dõi health/CPU `<= 70%` và failover vùng `<= 30s`).
   - **`server/common/src/` & `server/admin-cli/src/`**:
     - `server/common` giữ các Hexagonal trait (`ObjectStorage`, `Clock`) và bổ sung `ClusterConfig`, `QuicConfig`, `TelemetryConfig`, `TurnIpBinding` (`SEC-G2-L01`), chuẩn hóa CSPRNG `OsRng` (`SEC-G2-L02`).
     - `server/admin-cli` bổ sung lệnh **`backup-seal`** / **`backup-open`** mã hóa luồng AEAD (`Argon2id` + `ring::aead::CHACHA20_POLY1305` chunk `64 KiB`, `0` OpenSSL — đóng `SEC-G2-L03`).
   - **Ngân sách kích thước & Độ phức tạp (Context-Budget Sizing)**: Mọi file code **toàn kho** (kể cả production, unit/integration test và script Python) giữ **trần cứng `<= 400` dòng**; hàm **`<= 60` dòng**; **`Cognitive Complexity <= 15`**; độ sâu lồng nhau `<= 3`; cấm tuyệt đối tệp rác `utils.*`/`helpers.*`/`util.*`/`helper.*` (*Anti-Junk-Drawer*).

### 2.5. C4 Level 3B — Component View & Kiến Trúc Meso Client 5-OS (`core-sdk` + Flutter FSD + Native Bridges — GĐ1–GĐ4)

```mermaid
flowchart TB
    subgraph FlutterUI["Flutter UI Layer (client/lib/) — Feature-Sliced Design (FSD) 6 Tầng 1 Chiều"]
        FsdApp["6. app/\nBootstrap, go_router, Adaptive Theme"]
        FsdPages["5. pages/\nAuth, Chat, Contacts, Settings, Call,\nE2EE Verify, Backup/LAN QR (GĐ4)"]
        FsdWidgets["4. widgets/\nAdaptive Master-Detail, Sync/Low-Disk Banner,\nE2EE Key-Change & Desync Dialogs"]
        FsdFeatures["3. features/{auth,chat,contacts,settings,call}/\nRiverpod Notifier + Feature UI\n(CẤM 2 slice ngang hàng import nhau)"]
        FsdEntities["2. entities/{user,conversation,message,device,media,call}/\nDomain UI Models & Read State"]
        FsdShared["1. shared/{sdk,l10n,ui,platform}/\nshared/sdk/ là CỬA NGÕ DUY NHẤT import src/rust/"]
        WebRTC["Native Media Plane (5-OS GpuTexturePool)\nOpus DTX/FEC/RED + VP9 SVC + ScreenShare\n+ SFrame E2EE Frame Transform (GĐ4)"]
    end

    FRB["flutter_rust_bridge v2 (2.13.0) — Control Plane ONLY\nclient/lib/src/rust/** (Mã tự sinh, FRB_DRIFT = 0)\n(Chỉ truyền DTO gọn & file_path — CẤM buffer 25MB / video frame)"]

    subgraph CoreSDK["core-sdk (Shared Rust Library — Single Owner, <= 400 dòng/file, 0 OpenSSL)"]
        ApiFacet["api/{mod,dto*,auth,conversations,messages,media,\ncontacts,calls,system,storage_security,\nbackup_transfer,e2ee,telemetry}.rs"]
        subgraph StorageMod["storage/ (Private Sandbox Độc Quyền — Schema v2)"]
            DbFac["factory.rs & migrations.rs (v1 -> v2)\nEncrypt-in-Place Backup API + WAL PRAGMAs"]
            EncVfs["encrypted_vfs.rs (<= 320 dòng, unsafe #2)\nPure-Rust VFS: ChaCha20 + HKDF + .keymeta AEAD\nMã hóa trang 4096B MAIN_DB + -wal + journal"]
            Writer["writer/ (Single-Writer OS Thread)\nBounded mpsc + BEGIN IMMEDIATE + wal_checkpoint"]
            ReaderPool["reader/ (SqliteReadOnlyPool Nội Bộ)\n2-4 conns qua cùng VFS, query_only=ON"]
            FtsVi["fts_vi.rs (unsafe #1)\nCustom FTS5 vi_norm (NFD + đ/Đ -> d)\nP95 <= 30 ms (100k tin trên Encrypted VFS)"]
        end
        subgraph SecurityMod["e2ee/ & backup_transfer/ (Safe Rust, GĐ4)"]
            E2eeMod["e2ee/\nX3DH + Double Ratchet + Sender Keys\n60-digit Safety Number, Key-Change, Desync\nSFrame Key Derive + ingest_ios_nse_spool"]
            BackupMod["backup_transfer/\nAEAD Backup Export/Import (64 KiB)\nLAN QR TCP Server/Client + Resume từ 60%"]
        end
        subgraph SyncMod["sync/, transport/ & telemetry/"]
            Outbox["sync/outbox/ & sync/watermark_sync/\nUUIDv7 + Gap-Fill + Epoch + Tombstone"]
            Transport["transport/{quic_client/,smart_heartbeat/,\nws_client/,http_client/,backoff.rs}\nquinn QUIC + Fallback WSS <= 2s\nSmart Heartbeat Mars 45s..300s"]
            TelMod["telemetry/ (GĐ4)\nOpt-in Zero-PII Sampled Buffer"]
        end
        MediaCall["media/ & call_fsm/ & sfu/ & secrets/\nImage Bomb 2 đầu + Low-Disk < 50MB LRU\nMBB + CLOSE_PRODUCER + OS Vault Zeroize"]
    end

    subgraph NativeOS["Native OS Bridges (5 Hệ Điều Hành — GĐ2–GĐ4)"]
        IOS["iOS Swift\nPushKit Unconditional Report-Then-End + CallKit\nNSE (< 24 MB): Chỉ ghi App Group *.spool.enc AEAD\n(0 mở SQLite WAL -> 0 crash 0xdead10cc)"]
        Android["Android Kotlin\nAndroid 14+ FGS/MediaProjection + ConnectionService\ncanUseFullScreenIntent() + Split-ABI <= 35 MB"]
        DesktopOS["Desktop Native Helpers & Packaging\nWin WGC DPI v2 (.msi <= 45 MB) | macOS TCC (.dmg <= 45 MB)\nLinux Wayland Portal (.deb <= 45 MB / AppImage <= 75 MB)"]
    end

    SQLiteFile[("SQLite Private Sandbox (Encrypted VFS)\nchat_core.db + .keymeta + -wal + -shm\n(CẤM iOS NSE mở ghi chung)")]
    IosSpool[("iOS App Group Spool Dir\nAppend-Only *.spool.enc (AEAD)\nMain App đọc -> ingest -> xóa")]

    FsdApp --> FsdPages
    FsdPages --> FsdWidgets
    FsdPages --> FsdFeatures
    FsdWidgets --> FsdFeatures
    FsdWidgets --> FsdEntities
    FsdFeatures --> FsdEntities
    FsdEntities --> FsdShared
    FsdPages --> WebRTC
    FsdFeatures --> WebRTC
    FsdShared <-->|"Chỉ shared/sdk/"| FRB

    FRB <--> ApiFacet
    ApiFacet --> Writer
    ApiFacet --> ReaderPool
    ApiFacet --> E2eeMod
    ApiFacet --> BackupMod
    ApiFacet --> Outbox
    ApiFacet --> Transport
    ApiFacet --> TelMod
    ApiFacet --> MediaCall

    E2eeMod --> Writer
    E2eeMod --> IosSpool
    BackupMod --> Writer
    BackupMod --> ReaderPool
    Outbox --> Writer
    Outbox --> Transport
    TelMod --> Transport
    MediaCall --> Transport

    Writer --> DbFac
    ReaderPool --> DbFac
    DbFac --> EncVfs
    DbFac --> FtsVi
    EncVfs --> SQLiteFile

    IOS <-->|"MethodChannel / EventChannel"| FsdShared
    IOS -->|"Chỉ append *.spool.enc (< 24 MB)"| IosSpool
    Android <-->|"MethodChannel / EventChannel"| FsdShared
    DesktopOS <-->|"MethodChannel / Platform"| FsdShared
```

#### Mô Hình Kiến Trúc Meso Client — `core-sdk` (Rust) & Flutter FSD 6 Tầng (`client/lib/`)

1. **Cấp 2 — Meso `core-sdk` (`core-sdk/src/`)**:
   - Mọi phân hệ trong `core-sdk` giữ trần cứng **`<= 400` dòng/file**, hàm **`<= 60` dòng**, **`Cognitive Complexity <= 15`**, kèm tệp `tests.rs` / `*_tests.rs` tách riêng (0 inline `mod tests { ... }`):
     - **`storage/`**: Tách `factory.rs`, `writer/`, `reader/` (`SqliteReadOnlyPool` nội bộ không dùng `r2d2`), `migrations.rs` (Schema `v1` → `v2`), **`fts_vi.rs`** (ngoại lệ `unsafe_code` C-FFI #1 cho FTS5 `vi_norm`), và bổ sung GĐ4 **`encrypted_vfs.rs`** (`<= 320` dòng, ngoại lệ `unsafe_code` C-FFI #2 cho Pure-Rust Encrypting VFS `ChaCha20 + HKDF + .keymeta`, `0` OpenSSL).
     - **`e2ee/` *(GĐ4 — Safe Rust, 0 `unsafe`)*:** `x3dh.rs`, `ratchet.rs` (Double Ratchet), `sender_keys.rs`, `safety_number.rs` (60 chữ số), `sframe.rs`, `nse_spool.rs` (`ingest_ios_nse_spool` đọc/xác thực AEAD/xóa spool).
     - **`backup_transfer/` *(GĐ4 — Safe Rust, 0 `unsafe`)*:** `archive.rs` (`Argon2id` + `ring::aead::CHACHA20_POLY1305` chunk `64 KiB` export/import + dedup + tombstone + FTS5 reindex), `lan_protocol.rs` (QR payload, `X25519` + SAS 6 số), `lan_server.rs` & `lan_client.rs` (TCP resumable chunking từ `60%`).
     - **`transport/`**: `ws_client/`, `http_client/` (mở rộng E2EE, Telemetry, `?region=`), `backoff.rs`, `ack_batcher.rs`, cộng GĐ4 **`quic_client/`** (`quinn` 0-RTT QUIC + Race/Fallback sang WSS trong `<= 2.000 ms`) & **`smart_heartbeat/`** (thuật toán Mars `45s..300s`, step-down tức thì về `30s` khi đổi hồ sơ NAT).
     - **`telemetry/` *(GĐ4)*:** Hàng đợi bounded opt-in Zero-PII (mặc định `disabled`), lấy mẫu theo phiên và đẩy lô sang `POST /api/v1/telemetry/client-events`.
     - **`sync/`**, **`media/`** (mở rộng kiểm soát low-disk `< 50 MB` tự động `evict_media_cache_lru` giữ nguyên 100% tin text), **`call_fsm/`**, **`sfu/`** (bổ sung `CLOSE_PRODUCER`), **`secrets/`** (`OsRng` + `Zeroize`).
     - **`api/`**: Cửa ngõ FRB v2 tách theo miền (`mod.rs`, `dto*.rs`, `auth.rs`, `conversations.rs`, `messages.rs`, `media.rs`, `contacts.rs`, `calls.rs`, `system.rs`, và GĐ4 `storage_security.rs`, `backup_transfer.rs`, `e2ee.rs`, `telemetry.rs`) — giữ `FRB_DRIFT = 0`.
2. **Cấp 3 — Meso Flutter UI (`client/lib/`) — Feature-Sliced Design (FSD) 6 Tầng**:
   - Mọi tệp nguồn Dart dưới `client/lib/` (ngoài `main.dart` và mã tự sinh `src/rust/**`) bắt buộc nằm trong đúng **1 trong 6 tầng FSD** với thứ bậc phụ thuộc **1 chiều nghiêm ngặt từ trên xuống**:
     `app/` (6) → `pages/` (5) → `widgets/` (4) → `features/` (3) → `entities/` (2) → `shared/` (1)
   - Các luồng GĐ4 (Safety Number 60 số, Key Change warning, Desync banner, Encrypted DB / Backup / LAN QR Transfer, Low Storage `< 50 MB` banner, Opt-in Telemetry & Geo-Region / QUIC status) được đặt đúng tầng FSD (`entities/`, `features/{chat,settings,call}/`, `widgets/`, `pages/`), **0 package Flutter mới** trong `client/pubspec.yaml`, tiếp tục khóa cứng bởi `scripts/check-dependency-policy.{ps1,sh}`.

---

## 3. Năm Luồng Nghiệp Vụ & Tương Tác Trọng Tâm (`sequenceDiagram`)

### 3.1. Luồng 1 — Gửi Tin Optimistic UI + Outbox Idempotency + Group Fanout (`US-009`, `US-010`, `US-016`)

Đảm bảo cảm nhận 0ms trên UI, không mất tin khi rớt ACK, chống trùng lặp xuyên ranh giới nửa đêm PostgreSQL và cô lập Slow Consumer khi fanout nhóm.

```mermaid
sequenceDiagram
    autonumber
    participant UI as Flutter UI (Riverpod)
    participant Core as core-sdk (Rust)
    participant SQLite as SQLite Single-Writer
    participant GW as Rust Gateway (WSS)
    participant PG as PostgreSQL 18
    participant Peer as Recipient / Self Device 2
    participant Push as APNs / FCM (Circuit Breaker)

    UI->>Core: sendTextMessage(conv_id, body <= 16KB)
    Core->>Core: Sinh client_msg_id (UUIDv7) + Validate <= 16KB
    Core->>SQLite: BEGIN IMMEDIATE: INSERT messages(SENDING) + outbox_queue(PENDING)
    SQLite-->>Core: COMMIT OK (local_rowid)
    Core-->>UI: StreamSink: MessageAppended(status=SENDING) [0ms cảm nhận]

    Core->>GW: WSS Frame: SendMessageRequest(conv_id, client_msg_id, body)
    GW->>GW: Check GCRA RateLimit (30 msg/10s) & active session

    GW->>PG: Check conversation_members RBAC & user_blocks (nếu 1-1)
    alt Không phải thành viên hoặc bị chặn
        PG-->>GW: Denied
        GW-->>Core: ErrorFrame(FORBIDDEN, correlation_id)
        Core->>SQLite: UPDATE messages(FAILED_NO_PERMISSION), outbox(FAILED_PERMANENT)
        Note over Core: Cô lập lỗi vĩnh viễn — không chặn tin phòng khác trong Outbox
        Core-->>UI: StreamSink: MessageStatusUpdated(FAILED_NO_PERMISSION)
    else Hợp lệ
        GW->>PG: BEGIN: Fast check message_idempotency(conv_id, sender_id, client_msg_id)
        alt Đã tồn tại (Retry sau rớt ACK hoặc xuyên qua 00:00 UTC)
            PG-->>GW: Trả (server_msg_id, timeline_epoch, seq_id, created_at) cũ
            GW-->>Core: SendMessageAck(is_duplicate=true, server_msg_id, seq_id)
        else Tin mới
            GW->>PG: SELECT head_seq_id, timeline_epoch FROM conversations WHERE id=$1 FOR UPDATE
            GW->>PG: Re-check message_idempotency (chống race 2 retry song song)
            GW->>PG: UPDATE conversations SET head_seq_id = head_seq_id + 1
            GW->>PG: INSERT message_idempotency + INSERT messages_YYYY_MM_DD -> COMMIT
            PG-->>GW: Committed (server_msg_id, epoch, seq_id)
            GW-->>Core: SendMessageAck(server_msg_id, epoch, seq_id, is_duplicate=false)

            par Group Fanout & Self Multi-Device Echo
                GW->>Peer: MessageDeliver(server_msg_id, epoch, seq_id, body)
                Note over GW,Peer: Kiểm tra Byte-Budget Queue 64-128KB/conn & Global Cap;\nNếu Slow Consumer vượt ngưỡng -> Drop WS (Client tự sync seq_id sau)
            and Offline Push Fallback
                GW->>Push: Dispatch APNs Alert / FCM (chỉ gửi thiết bị offline, qua Circuit Breaker)
            end
        end
        Core->>SQLite: BEGIN IMMEDIATE: UPDATE messages(SENT, server_msg_id, epoch, seq_id) + DELETE outbox
        Core-->>UI: StreamSink: MessageAcked(SENT, seq_id)
    end
```

### 3.2. Luồng 2 — Kết Nối Lại Đồng Bộ Bằng 1 Khung Watermark Gộp Nhiều Phòng, `SYNC_GAP_EXPIRED`, `TIMELINE_EPOCH_RESET`, `Edit Sync` & `Revocation Tombstone` (`US-011`, `US-013`, `US-014`)

Tuân thủ tuyệt đối **Guardrail #1** (`gate-1-critique.md` §5): dù người dùng tham gia 200 phòng, Client **chỉ gửi duy nhất 1 khung tóm tắt Watermark nén `zstd`** (~2 KB) thay vì 200 yêu cầu lẻ, kèm đồng bộ đầy đủ tin chỉnh sửa (`last_edit_cursor_ms`), sự kiện rời/bị xóa khỏi nhóm (`removed_conversation_ids`) và `last_tombstone_id` chống bỏ sót do thứ tự commit — đồng thời giới hạn `inline_messages` bằng **1 câu `JOIN LATERAL` tối đa 10 phòng hoạt động gần nhất** để tránh N+1 query, giúp dễ dàng đạt SLO `Delta Sync ≤ 400 ms` (P95).

```mermaid
sequenceDiagram
    autonumber
    participant Core as core-sdk (Rust)
    participant SQLite as SQLite (Writer + FTS5)
    participant GW as Rust Gateway + SyncEngine
    participant PG as PostgreSQL 18

    Core->>GW: WSS Connect (TLS 1.3) + ClientHello(protocol_version=1, jwt, device_id)
    GW->>GW: Verify protocol_version + Ed25519 JWT + moka revoked_sessions
    alt Token thu hồi hoặc sai protocol_version
        GW-->>Core: ErrorFrame(SESSION_REVOKED / UPGRADE_REQUIRED) + Close WS
    else Bắt tay hợp lệ
        GW-->>Core: ServerHello(negotiated_version=1, heartbeat_secs=45)

        Core->>SQLite: Đọc toàn bộ sync_state (vd 200 phòng) + last_tombstone_id + last_edit_cursor_ms
        Core->>GW: 1 KHUNG DUY NHẤT (zstd): SyncWatermarksRequest(rooms[200], last_tombstone_id, last_edit_cursor_ms)

        GW->>PG: 1 truy vấn gộp: SELECT c.id, c.head_seq_id, c.min_retained_seq_id, c.timeline_epoch, m.last_read_seq_id FROM conversation_members m JOIN conversations c ON ... WHERE m.user_id=$1
        GW->>PG: 1 câu JOIN LATERAL duy nhất lấy inline_messages cho tối đa 10 phòng hoạt động gần nhất (phòng khác trả has_more_delta=true)
        GW->>PG: SELECT tombstones WHERE conv_id = ANY(user_convs) AND id > last_tombstone_id ORDER BY id ASC
        GW->>PG: SELECT edited_messages WHERE conv_id = ANY(user_convs) AND edited_at >= (last_edit_cursor_ms - 5000ms)
        PG-->>GW: Trạng thái bền vững + Inline(<=10 phòng) + Tombstones (90-180d) + Edited Messages

        GW->>GW: Tính discovered_conversation_ids & removed_conversation_ids + phân loại 4 nhánh tất định
        GW-->>Core: SyncWatermarksResponse(statuses[200], tombstones[], server_tombstone_id, discovered[], removed[], edited_messages[], server_edit_cursor_ms)

        opt Có removed_conversation_ids (máy phụ offline vừa bị xóa khỏi nhóm)
            Core->>SQLite: Đánh dấu rời/xóa quyền phòng cục bộ + phát CoreEvent::ConversationRemoved
        end

        opt Có Revocation Tombstones (kể cả tin đã hết TTL > 30 ngày trên server)
            Core->>SQLite: BEGIN IMMEDIATE: UPDATE messages SET body_text=NULL, media_id=NULL, revoked_at_ms=... (Trigger tự xóa khỏi FTS5!) + lưu server_tombstone_id
        end

        opt Có edited_messages (kể cả trên các phòng UP_TO_DATE!)
            Core->>SQLite: BEGIN IMMEDIATE: UPDATE messages SET body_text=..., edited_at_ms=... WHERE server_msg_id=? AND (edited_at_ms IS NULL OR edited_at_ms < ?) (Trigger tự re-index FTS5!) + lưu server_edit_cursor_ms
        end

        loop Xử lý các phòng cần đồng bộ (chỉ phòng có thay đổi, gom lô <= 500 dòng/txn)
            alt Nhánh A: server_epoch == client_epoch && local_last_seq == head_seq_id
                Note over Core: UP_TO_DATE (Kể cả phòng im lặng > 30 ngày đã DROP PARTITION -> 0 báo động giả!)
                Core->>SQLite: Chỉ đồng bộ last_read_seq_id nếu thay đổi
            else Nhánh B: server_epoch == client_epoch && local_last_seq < head_seq_id && local_last_seq + 1 >= min_retained_seq_id
                Note over Core: DELTA_AVAILABLE -> Áp dụng inline_messages (nếu có) hoặc kéo FetchDeltaRange
                Core->>GW: FetchDeltaRangeRequest(conv_id, from_seq=local_last_seq+1, limit=200)
                GW->>PG: SELECT từ messages (Partition Pruning theo ngày còn hạn)
                GW-->>Core: DeltaBatch (zstd nén; gồm system_event nếu SYSTEM_GROUP)
                Core->>SQLite: BEGIN IMMEDIATE: INSERT OR IGNORE messages + cập nhật conversation_members_cache (nếu system_event) + UPDATE sync_state
            else Nhánh C: server_epoch == client_epoch && local_last_seq < head_seq_id && local_last_seq + 1 < min_retained_seq_id
                Note over Core: SYNC_GAP_EXPIRED (Thực sự có tin mới đã quá TTL)
                Core->>SQLite: Giữ lịch sử cũ + INSERT OR IGNORE marker SYSTEM_SYNC_GAP(seq_id=min_retained_seq-1, seq_sub_order=1)
                Core->>GW: FetchDeltaRangeRequest(conv_id, from_seq=min_retained_seq_id, limit=200)
                GW-->>Core: DeltaBatch (Snapshot cửa sổ TTL còn lại)
                Core->>SQLite: Ghi Snapshot + cập nhật sync_state -> hiện dấu mốc UI rõ ràng
            else Nhánh D: server_epoch > client_epoch || local_last_seq > head_seq_id
                Note over Core: TIMELINE_EPOCH_RESET (Sau khôi phục Backup RPO > 0)
                Core->>SQLite: Đóng nhánh old_epoch an toàn (PK có timeline_epoch chống đụng khóa!)\nINSERT OR IGNORE marker SYSTEM_EPOCH_RESET(timeline_epoch=new_epoch, seq_id=0, seq_sub_order=1)
                Core->>SQLite: Đặt lại sync_state(new_epoch, local_last_seq=min_retained_seq-1)
                Core->>GW: Kéo Delta mới (nếu min_retained_seq <= server_head_seq ở new_epoch)
            end
        end
    end
```

### 3.3. Luồng 3 — Tải Ảnh/Tệp ≤ 25 MB qua Presigned URL S3/R2 (`G1-D2`), Atomic Quota Reservation, Chống Image Bomb Hai Đầu & Fallback `LocalFsStorage` (`US-012`)

Tách tuyệt đối Media Plane khỏi WebSocket Chat Plane; giữ chỗ quota **nguyên tử ngay tại `POST /presign-upload`** chống race condition bắn 50 presign song song; kiểm tra kích thước chống Image Bomb (`≤ 8192×8192` ảnh, `≤ 1024×1024` thumbnail) **ở cả hai đầu Upload & Download**; Server xác nhận `HEAD` + `Range 8 KB` Magic Bytes (`infer`) cho **cả tệp chính lẫn `thumbnail_object_key`**.

```mermaid
sequenceDiagram
    autonumber
    participant UI as Flutter UI
    participant Core as core-sdk (Rust)
    participant GW as Rust Gateway (HTTP/2)
    participant PG as PostgreSQL 18
    participant S3 as Cloudflare R2 / S3 (ObjectStorage)

    UI->>Core: sendMediaAttachment(conv_id, local_file_path)
    Note over UI,Core: Chỉ truyền đường dẫn file qua FRB v2 (CẤM truyền Uint8List 25MB!)

    alt Là tệp Ảnh (JPEG/PNG/WebP)
        Core->>Core: image::image_dimensions(path) [Đọc header trước khi decode]
        alt width > 8192 || height > 8192 (Image Decompression Bomb)
            Core-->>UI: CoreError(INVALID_INPUT, "error.media.image_dimensions_exceeded")
        else Hợp lệ
            Core->>Core: Nén ảnh thích ứng + sinh thumbnail (<= 1024x1024, <= 512 KiB) vào cache cục bộ
        end
    end

    Core->>Core: Tính kích thước (<= 25 MiB) & SHA-256 streaming (buffer <= 64 KB)
    Core->>GW: POST /api/v1/media/presign-upload (JWT + metadata + thumbnail_size_bytes)
    GW->>GW: Middleware: Ed25519 JWT + moka revoked_sessions + Rate Limit
    GW->>PG: Kiểm tra RBAC phòng + ATOMIC QUOTA RESERVATION\nINSERT INTO user_media_quotas ... ON CONFLICT DO UPDATE\nWHERE used_bytes + (main + thumb) <= 104857600 (100 MiB/ngày)
    alt Quá 25 MiB hoặc Atomic Quota Reservation trả 0 rows
        GW-->>Core: 413 PAYLOAD_TOO_LARGE hoặc 429 QUOTA_EXCEEDED
    else Giữ chỗ Quota thành công
        GW->>PG: INSERT media_objects(status='UPLOADING', expires_at=NOW()+TTL)
        alt Backend cấu hình S3PresignedStorage (Mặc định Production G1-D2)
            GW->>GW: rusty-s3 sinh Presigned PUT URL cho main & thumbnail (TTL 5m, khóa Content-Length & SHA-256)
            GW-->>Core: 201 Created (media_id, upload_url, thumbnail_upload_url?, required_headers)
            Core->>S3: HTTP/2 PUT streaming trực tiếp main (+ thumbnail nếu có, <= 64 KB buffer, 0 băng thông VPS!)
            S3-->>Core: 200 OK (ETag)
        else Fallback LocalFsStorage (Dev / Test / Self-host không S3)
            GW-->>Core: 201 Created (media_id, upload_url=/api/v1/media/{id}/upload-stream)
            Core->>GW: HTTP/2 PUT stream (<= 64 KB buffer; kiểm tra trần <= 40-50% SSD)
            GW-->>Core: 200 OK
        end

        Core->>GW: POST /api/v1/media/{media_id}/complete (Idempotent)
        GW->>S3: HEAD + GET Range: bytes=0-8191 cho object_key (<= 25 MiB)
        opt has_thumbnail == true
            GW->>S3: HEAD (<= 512 KiB) + GET Range: bytes=0-8191 cho thumbnail_object_key
        end
        GW->>GW: infer::get(first_8kb) xác thực Magic Bytes thật cho CẢ main & thumbnail (thumb chỉ nhận jpeg/png/webp)
        alt Magic Bytes nguy hiểm hoặc lệch kích thước
            GW->>S3: DeleteObject CẢ object_key & thumbnail_object_key
            GW->>PG: UPDATE media_objects SET status='REVOKED'
            GW-->>Core: 400 INVALID_INPUT
        else Xác thực thành công
            GW->>PG: UPDATE media_objects SET status='READY', detected_mime=..., actual_size_bytes=..., completed_at=NOW()
            GW-->>Core: 200 OK (media_id, status='READY')
            Core->>GW: WSS SendMessageRequest(msg_type=MEDIA, media_id)
            Note over Core,GW: Người nhận tải qua GET /api/v1/media/{id}/download-url\n(Presigned GET chỉ dùng response-content-disposition & response-content-type hợp chuẩn SigV4;\nnosniff cấu hình ở R2/MinIO Bucket Rule & LocalFsStorage stream;\nClient BẮT BUỘC gọi image_dimensions() <= 8192x8192 ảnh / <= 1024x1024 thumb trước khi decode!)
        end
    end
```

### 3.4. Luồng 4 — Gọi 1-1 P2P (Glare, iOS PushKit *"Unconditional Report-Then-End"*, L4 SNI 443 TURN) & Nâng Cấp Make-Before-Break P2P → SFU (`US-017`..`US-021`, `US-025`, `US-026`, `US-037`)

```mermaid
sequenceDiagram
    autonumber
    participant A as User A (core-sdk + WebRTC)
    participant GW as Rust Gateway + Signaling
    participant Nginx as Nginx L4 SNI :443 + coturn
    participant PushKit as Apple PushKit (VoIP)
    participant B_iOS as User B iPhone (Native Swift)
    participant B_Lap as User B Laptop (WSS Online)
    participant SFU as mediasoup-rs SFU (GĐ3 VPS 4GB)

    rect rgb(240, 248, 255)
        Note over A,B_Lap: Pha 1 — Khởi Tạo 1-1 P2P, Chống Glare & iOS PushKit Unconditional Report-Then-End
        A->>GW: WSS CallInvite(conv_id, call_id, sdp_offer, media=VIDEO)
        GW->>GW: Kiểm tra RBAC, user_blocks, RateLimit <= 5 call/min
        opt Glare: B cũng gửi CallInvite tới A trong < 500ms
            GW->>GW: So sánh tất định UUID(A) < UUID(B) -> Thắng giữ call_id, bên kia tự hợp nhất!
        end
        par Đổ chuông đa thiết bị của B
            GW->>B_Lap: WSS CallInvite(call_id, sdp_offer)
        and Đánh thức iPhone đang tắt app/nền
            GW->>PushKit: HTTP/2 VoIP Push (call_id, caller_name, ttl=30s)
            PushKit->>B_iOS: didReceiveIncomingPushWith(payload)
            Note over B_iOS: BẮT BUỘC 100% Native Swift trong cùng run-loop:\nGọi CXProvider.reportNewIncomingCall NGAY LẬP TỨC\ntrước khi khởi động Flutter/Rust!
        end

        B_Lap->>GW: WSS CallAnswer(call_id, sdp_answer) [B nghe trên Laptop sau 300ms]
        GW->>B_iOS: WSS / Push Signal: CallAnsweredElsewhere(call_id)
        B_iOS->>B_iOS: Gọi ngay CXProvider.reportCall(endedAt:reason: .answeredElsewhere)
        Note over B_iOS: Tuyệt đối 0 vi phạm quy tắc iOS 13+ PushKit!
        GW->>A: WSS CallAnswer(call_id, sdp_answer)

        A->>Nginx: STUN / Trickle ICE (nếu Symmetric NAT -> TLS SNI turn.domain:443 -> coturn:5349)
        B_Lap->>Nginx: STUN / Trickle ICE (ephemeral HMAC TTL 12-24h)
        A->>B_Lap: Thiết lập DTLS-SRTP P2P trực tiếp (P95 <= 1.5s P2P | <= 2.0s TURN)
        B_Lap->>A: Media Audio/Video 2 chiều DTLS-SRTP đã thông luồng
        Note over A,B_Lap: Opus DTX+FEC/RED; nếu < 150kbps hoặc loss > 8% trong 5s -> Audio-First Fallback
    end

    rect rgb(245, 255, 245)
        Note over A,SFU: Pha 2 (GĐ3) — Nâng Cấp Make-Before-Break P2P -> mediasoup-rs SFU Khi Mời User C
        A->>GW: WSS CallInviteThirdParty(call_id, invite_user_ids=[C])
        GW->>GW: C chấp nhận -> Xác minh RBAC + sức chứa <= 16 người
        GW->>SFU: Allocate Room(room_id) trên C++ Worker (CPU <= 70%)
        SFU-->>GW: Router RTP Capabilities + Endpoint
        GW->>GW: Ký Ed25519 CallJoinToken (TTL <= 5m) cho A, B, C
        GW->>A: CallUpgradeToSfu(room_id, call_join_token)
        GW->>B_Lap: CallUpgradeToSfu(room_id, call_join_token)
        Note over A,B_Lap: Kênh P2P A <-> B VẪN ĐANG CHẠY (Make-Before-Break)!
        A->>SFU: SfuControlRequest(JOIN, CREATE_TRANSPORT, PRODUCE Opus/VP9 SVC)
        B_Lap->>SFU: SfuControlRequest(JOIN, CREATE_TRANSPORT, PRODUCE Opus/VP9 SVC)
        SFU-->>A: SfuEvent(event_type=MEDIA_READY)
        SFU-->>B_Lap: SfuEvent(event_type=MEDIA_READY)
        A->>A: Đóng PeerConnection P2P cũ (gián đoạn chuyển mạch <= 1.5s)
        B_Lap->>B_Lap: Đóng PeerConnection P2P cũ
        Note over A,SFU: Nếu User C từ chối/timeout 45s hoặc SFU lỗi -> Giữ nguyên 1-1 P2P không gián đoạn!
    end
```

### 3.5. Luồng 5 — Quy Trình Tắt Máy Mượt (`Graceful Shutdown` — `SERVER_DRAINING` Có Jitter) (`US-040`)

```mermaid
sequenceDiagram
    autonumber
    participant Ops as systemd / Deploy Script
    participant GW as Rust Gateway
    participant Nginx as Nginx L7 Upstream
    participant Clients as 2.000-5.000 WS Clients
    participant PG as PostgreSQL 18
    participant SFU as mediasoup-rs (GĐ3)

    Ops->>GW: Gửi tín hiệu SIGTERM / SIGINT
    GW->>GW: Đặt nguyên tử is_draining = true (ArcSwap / AtomicBool)
    Nginx->>GW: GET /readyz
    GW-->>Nginx: 503 Service Unavailable (Ngừng nhận kết nối & HTTP mới)

    par Báo động giãn cách toàn bộ Clients
        GW->>Clients: WSS ServerDraining(jitter_min_ms=1000, jitter_max_ms=15000, deadline_ms=25000)
        Note over Clients: Mỗi client tự chờ random jitter để reconnect,\ntriệt tiêu bão Thundering Herd!
    and Chuyển mạch Media SFU (GĐ3+)
        GW->>SFU: Phát ReconnectMedia tới các phòng SFU đang hoạt động
    end

    GW->>GW: Từ chối SendMessage mới (SERVICE_UNAVAILABLE retryable)\nNHƯNG đợi hoàn tất 100% giao dịch in-flight
    GW->>PG: Hoàn tất COMMIT các tin nhắn in-flight đang xử lý
    PG-->>GW: COMMIT OK
    GW-->>Clients: Flush 100% SendMessageAck cho tin đã COMMIT (0% mất tin đã ACK)

    alt Tất cả in-flight & socket đóng sạch trước 30s
        GW->>GW: Flush JSON logs + OpenMetrics snapshot
        GW->>PG: Đóng sqlx connection pool sạch sẽ
        GW->>SFU: Đóng C++ workers sạch sẽ
        GW-->>Ops: Exit Code 0
    else Còn kết nối kẹt sau Grace Period 30s
        GW->>Clients: Cưỡng bức đóng socket còn sót
        GW->>PG: Đóng pool & flush logs
        GW-->>Ops: Exit Code 0 (Sẵn sàng systemd khởi bản mới)
    end
```

### 3.6. Luồng 6 (GĐ4) — E2EE (X3DH / Double Ratchet / Sender Keys), SFrame Zero-Decryption qua `chat-sfu-node` & iOS NSE AEAD Spool (`US-033`)

```mermaid
sequenceDiagram
    autonumber
    participant A as User A (core-sdk E2EE)
    participant GW as Gateway (0% Decrypt)
    participant SFU as chat-sfu-node (Zero-Decryption)
    participant APNs as Apple APNs
    participant NSE as iOS NSE (< 24 MB, 0 SQLite WAL)
    participant Spool as App Group *.spool.enc (AEAD)
    participant B_App as User B Main App (core-sdk)

    rect rgb(245, 245, 255)
        Note over A,B_App: Pha 1 — Gửi Tin E2EE & iOS NSE Spool Files (0 crash 0xdead10cc)
        A->>GW: GET /api/v1/e2ee/users/{B}/prekey-bundle (claim 1 OPK nguyên tử)
        GW-->>A: Identity + SignedPreKey (Ed25519 verified) + OPK
        A->>A: X3DH -> Double Ratchet -> ChaCha20-Poly1305 (body_text="", e2ee_ciphertext <= 32 KiB)
        A->>GW: SendMessageRequest(e2ee_ciphertext)
        GW->>GW: Lưu nguyên trạng e2ee_ciphertext (0% giải mã) + gửi APNs chứa ciphertext
        GW->>APNs: Push E2EE Payload (Zero-PII)
        APNs->>NSE: didReceive(request) [Trần Jetsam < 24 MB RAM]
        NSE->>NSE: Đọc khóa phiên tối giản từ Keychain Group -> Giải mã hiển thị thông báo
        NSE->>Spool: Ghi tệp phẳng độc lập append-only `<ts>_<uuid>.spool.enc` (AEAD, 0 mở SQLite WAL!)
        Note over B_App,Spool: Khi người dùng mở Main App:
        B_App->>Spool: ingest_ios_nse_spool(spool_dir) [Single-Writer Rust]
        B_App->>B_App: Xác thực AEAD -> INSERT OR IGNORE SQLite Encrypted VFS + FTS5 -> Xóa *.spool.enc
    end

    rect rgb(245, 255, 245)
        Note over A,B_App: Pha 2 — Gọi Nhóm SFrame E2EE qua chat-sfu-node & Lệnh 10 CLOSE_PRODUCER
        A->>GW: POST /api/v1/e2ee/conversations/{id}/sender-keys (sframe_epoch=N)
        A->>A: e2ee_derive_sframe_key(room_id, epoch=N) -> Gắn SFrame Transform trước SRTP
        A->>SFU: UDP SRTP mang payload SFrame (header RFC 3550/8285 rõ, media mã hóa đầu cuối)
        SFU->>B_App: Chuyển tiếp nguyên vẹn gói SFrame (0% giải mã trên SFU)
        A->>SFU: SfuControlRequest(action="CLOSE_PRODUCER", producer_id) [Tắt Screen Share giữa phiên]
        SFU-->>B_App: SfuEvent(event_type="PRODUCER_CLOSED", kind="video", source_kind="screen_share")
    end
```

### 3.7. Luồng 7 (GĐ4) — `ClusterBroker` TCP Pub/Sub, `SingleflightCoalescer` (500 → 1 DB), `ShardRouter` & Geo-SFU Failover `<= 30s` (`US-043`, `US-044`)

```mermaid
sequenceDiagram
    autonumber
    participant C500 as 500 Clients (Mở Phòng Nóng)
    participant GW1 as Gateway Node 1
    participant Coal as SingleflightCoalescer
    participant Rep as ReadReplicaSelector + ShardRouter
    participant CBroker as ClusterBroker TCP Pub/Sub
    participant GW2 as Gateway Node 2 (Peer B)
    participant RegDir as RegionMediaDirectory

    C500->>GW1: 500 yêu cầu FetchDeltaRange / Snapshot cùng phòng (conv_id, epoch, seq)
    GW1->>Coal: coalesce(key = "snap:<conv_id>:<epoch>:<from_seq>")
    Note over Coal: Leader duy nhất giữ slot; 499 follower chờ broadcast::Receiver kết quả
    Coal->>Rep: 1 truy vấn duy nhất -> ShardRouter(conv_id) -> ReadReplicaSelector(healthy)
    Rep-->>Coal: Snapshot DeltaBatch (1 DB query duy nhất cho 500 client!)
    Coal-->>GW1: Nhân bản Arc<DeltaBatch> cho cả 500 clients

    GW1->>CBroker: Publish(BrokerTopic::Conversation(conv_id), MessageDelivered)
    CBroker->>GW2: Framed TCP Pub/Sub Push (< 5 ms nội bộ)
    GW2-->>C500: MessageDeliver tới Peer B (P95 E2E <= 200 ms)

    Note over GW1,RegDir: Geo-SFU / TURN Failover <= 30s khi Region A lỗi healthcheck
    GW1->>RegDir: resolve_region(preferred="ap-southeast")
    RegDir->>RegDir: Phát hiện ap-southeast UNHEALTHY / CPU > 70% (< 30s) -> chọn eu-west
    RegDir-->>GW1: region="eu-west", failover_applied=true, fallback_sfu_endpoints
```

### 3.8. Luồng 8 (GĐ4) — `quinn` QUIC 0-RTT + Fallback WSS `<= 2s` & Smart Heartbeat Mars (`45s..300s`) (`US-045`)

```mermaid
sequenceDiagram
    autonumber
    participant Core as core-sdk (quic_client + smart_heartbeat)
    participant SQLite as network_heartbeat_profiles
    participant QUIC as Gateway quinn QUIC (UDP 443/8444)
    participant WSS as Gateway WSS TLS 1.3 (TCP 443)

    Core->>SQLite: Đọc hồ sơ NAT theo network_fingerprint_hash (vd interval=180s, pref=QUIC)
    Core->>QUIC: QUIC Handshake / 0-RTT (ALPN chat-v1-quic, timeout cứng <= 2.000 ms)
    alt UDP/QUIC thông suốt
        QUIC-->>Core: QUIC Connected -> ClientHello(capabilities=["E2EE_V1","QUIC_WEBTRANSPORT","SMART_HEARTBEAT"])
        Core->>Core: Mars Smart Heartbeat: giữ kết nối ở chu kỳ học được (tối đa 300s) + piggybacking
    else Tường lửa chặn UDP (> 2.000 ms hoặc UDP unreachable)
        Core->>WSS: Tự động Fallback WSS TLS 1.3 trong <= 2.000 ms (ghi transport_mode=WSS_FALLBACK)
        WSS-->>Core: ServerHello -> Tiếp tục đồng bộ Watermark mượt mà
    end
    opt Đổi sang Wi-Fi công cộng NAT ngắn (45s) khiến Ping timeout
        Core->>Core: Lùi tức thì chu kỳ về 30s an toàn, học lại từng nấc (45s -> 90s -> ...)
        Core->>SQLite: Cập nhật network_heartbeat_profiles(current_interval_secs=30)
    end
```

---

## 3.9. Kiến Trúc Đóng Gói 5 OS, Sao Lưu AEAD (`RPO <= 15m`) & Chuỗi Cung Ứng CI (`US-030`, `US-031`, `US-044`, `SEC-G2-L01..L03`)

1. **Ngân sách & Chuẩn Đóng Gói Phát Hành 5 Hệ Điều Hành (`scripts/packaging/**`, `client/{windows..ios}/**`)**:
   - **Windows (`.msi`/`.exe`, `<= 45 MB`)**: `opt-level = "z"`, `lto = "thin"`, `strip = "symbols"`, Per-Monitor DPI v2 manifest (`PerMonitorV2`), khai báo ngoại lệ Windows Firewall hợp lệ, ký số Authenticode và gỡ cài đặt sạch.
   - **macOS (Single-arch `.dmg`, `<= 45 MB`)**: Hardened Runtime, Apple Notarization, Entitlements tối thiểu (`com.apple.security.device.audio-input`, `camera`, `network.client`), tiền kiểm `CGPreflightScreenCaptureAccess`.
   - **Linux Ubuntu 22.04/24.04 & Debian 12 (`.deb <= 45 MB` & `AppImage <= 75 MB`)**:
     - `.deb` khai báo đầy đủ `Depends:` hệ thống (`libgtk-3-0`, `libsecret-1-0`, `xdg-desktop-portal`, `pipewire` tùy chọn runtime).
     - `AppImage` build trên nền `glibc` thấp, thiết lập **`RPATH=$ORIGIN/lib`** cho `libcore_sdk.so`, và **cấm tuyệt đối đóng gói cứng `libpipewire*`, `libspa*`, `libdbus*`, `xdg-desktop-portal`** bên trong AppImage (kiểm định tự động bằng `ldd`/manifest check trong CI) để triệt tiêu 100% xung đột ABI với host PipeWire khi chia sẻ màn hình Wayland (`US-030` AC#2).
   - **Android (`.apk`/`.aab` split-ABI `arm64-v8a` & `armeabi-v7a`, `<= 35 MB` per-ABI)**: Đầy đủ `foregroundServiceType` (`phoneCall`, `microphone`, `camera`, `mediaProjection`), `canUseFullScreenIntent()`, `android:allowBackup="false"`, và tự động gọi `check_storage_pressure` → `evict_media_cache_lru` khi dung lượng trống `< 50 MB` (`US-031` AC#3, giữ nguyên 100% tin text).
   - **iOS (`.ipa`, `<= 35 MB`)**: Tuân thủ App Store Guideline 1.2 & 5.1.1(v) (Block/Report/Delete Account), PushKit *Unconditional Report-Then-End*, và `NotificationServiceExtension` (`< 24 MB` Jetsam RAM) chỉ ghi tệp phẳng `*.spool.enc` AEAD (`0` mở SQLite WAL → `0` `0xdead10cc`).
2. **Sao Lưu Mã Hóa AEAD & WAL Archiving (`RPO <= 15 phút`, đóng `SEC-G2-L03`)**:
   - Thay thế hoàn toàn `openssl enc -aes-256-cbc` không xác thực trong `deploy/backup/backup-persistent.sh` bằng **`chat-admin-cli backup-seal`** / **`backup-open`** (Pure-Rust `Argon2id` + `ring::aead::CHACHA20_POLY1305` streaming từng khối `64 KiB`, `0` OpenSSL, phát hiện sai lệch 1 bit tức thì trước khi khôi phục).
   - Bổ sung **`deploy/backup/wal-archive-s3.sh`**: nén `zstd` + bọc AEAD qua `backup-seal` và tải liên tục PG18 WAL segments lên S3/R2 (`archive_timeout = 900s` → **`RPO <= 15 phút`**), giữ `restore-with-epoch-bump.sh` tăng `timeline_epoch = timeline_epoch + 1` cho bài diễn tập khôi phục hàng tuần.
3. **Hardening Chuỗi Cung Ứng CI/Container (`SEC-G2-L01..L02`)**:
   - Toàn bộ GitHub Actions trong `.github/workflows/**` ghim theo **40-ký tự commit SHA** (không dùng tag trôi `@v4`), khai báo rõ `permissions: contents: read`, chạy `cargo audit` tự động, ghim container image phát hành theo `@sha256:...` digest, chuẩn hóa CSPRNG `OsRng` tại mọi điểm sinh khóa E2EE/VFS/backup (`SEC-G2-L02`), và bật TURN IP-binding (`SEC-G2-L01`).

---

## 4. Cấu Trúc Monorepo Chuẩn 3 Cấp & Quy Tắc Phụ Thuộc Một Chiều

### 4.1. Cấu Trúc Thư Mục Mã Nguồn (Directory Layout — Macro → Meso Backend/SDK → Meso Flutter FSD)

Khớp chặt với [tech-stack-decision.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/tech-stack-decision.md) §5, [coding-standards.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/coding-standards.md) và [sprint-backlog.md](file:///D:/Project/Idea/chat_videocall/docs/04-sprint-management/sprint-backlog.md), bảo đảm mọi file code production giữ trần cứng **`<= 400` dòng**, tách riêng unit tests (`tests.rs` / `*_tests.rs` / `*_test.dart`) và mở quyền sở hữu theo thư mục lát cắt (`Directory-Scoped Slice`: `/**`) cho đa tác tử song song 0% xung đột:

```text
chat_videocall/
├── .editorconfig                         # Chuẩn định dạng đa ngôn ngữ
├── .gitattributes                        # Khóa cứng eol=lf cho mã nguồn, *.sql, Dockerfile*, *.sh
├── rustfmt.toml                          # Rust Edition 2024 formatting (100% stable)
├── clippy.toml                           # cognitive-complexity <= 15, too-many-lines <= 60, disallowed-methods
├── analysis_options.yaml                 # Dart/Flutter 3.50 strict analyzer rules
├── flutter_rust_bridge.yaml              # Cấu hình codegen FRB v2 -> client/lib/src/rust/
├── Cargo.toml                            # Rust Workspace Root ([workspace.lints], [workspace.dependencies], [profile.release])
├── Cargo.lock
│
├── proto/                                # Crate `chat-proto`: Single Source of Truth cho Wire Contract
│   ├── Cargo.toml
│   ├── build.rs                          # prost-build biên dịch .proto -> Rust structs
│   ├── src/
│   │   ├── lib.rs                        # Re-export kiểu sinh từ generated/
│   │   └── generated/                    # MÃ TỰ SINH prost (miễn trừ trần 400 dòng)
│   └── v1/
│       ├── common.proto                  # ErrorCode (17 mã), enums, MediaMetadata
│       ├── wire.proto                    # WireEnvelope (zstd), ClientHello/ServerHello, Draining, ForceLogout
│       ├── messaging.proto               # Batched SyncWatermarks, Send/Edit/Revoke, Tombstones, BatchReadAck
│       └── signaling.proto               # 1-1 P2P Call Signaling + GĐ3 SFU Control
│
├── server/
│   ├── migrations/                       # SQLx PostgreSQL 18 migrations (YYYYMMDDHHMMSS_desc.sql)
│   ├── common/                           # Crate `chat-common`: Hexagonal Primitives (không phụ thuộc Axum/DB logic)
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── error.rs                  # AppError + ErrorCode (17 mã, khớp coding-standards.md §4)
│   │       ├── error_tests.rs            # Unit tests tách riêng cho AppError/ErrorCode
│   │       ├── config.rs                 # StaticConfig & RuntimeConfig (ArcSwap reload qua SIGHUP)
│   │       ├── config_tests.rs           # Unit tests tách riêng cho config
│   │       ├── security.rs               # Redacted<T> (Zeroize + Zero-PII Debug), Ed25519 JWT validator (EdDSA only)
│   │       ├── security_tests.rs         # Unit tests tách riêng cho Zero-PII & JWT
│   │       ├── clock.rs                  # Trait Clock (tiêm được cho unit test TTL/backoff tức thì)
│   │       ├── clock_tests.rs            # Unit tests tách riêng cho Clock
│   │       └── storage/                  # Trait ObjectStorage tách gọn theo backend (<= 400 dòng/file prod)
│   │           ├── mod.rs                # Cửa ngõ ObjectStorage trait + kiểu dùng chung
│   │           ├── s3.rs                 # S3PresignedStorage (rusty-s3 SigV4 cho R2/S3/MinIO)
│   │           ├── local_fs.rs           # LocalFsStorage fallback (Dev/Test/Self-host không S3)
│   │           └── tests.rs              # Unit tests tách riêng cho storage
│   │
│   ├── sync-engine/                      # Crate `chat-sync-engine`: VSA + GĐ4 Cluster Scale (<= 400 dòng/file)
│   │   ├── src/
│   │   │   ├── lib.rs                    # Export: broker, seq_allocator, watermark, tombstone, group_fanout, ttl_gc, coalescer, sharding
│   │   │   ├── broker/                   # mod.rs + domain.rs + in_process.rs + cluster_broker.rs (GĐ4 TCP Pub/Sub) + tests.rs
│   │   │   ├── coalescer/                # (GĐ4) SingleflightCoalescer (500 -> 1 DB query) + tests.rs
│   │   │   ├── sharding/                 # (GĐ4) ShardRouter (conversation_id hash) + ReadReplicaSelector + tests.rs
│   │   │   ├── seq_allocator/            # mod.rs + domain.rs (0% SQL) + repo.rs (4-shard atomic CTE) + tests.rs
│   │   │   ├── watermark/                # mod.rs + domain.rs (4 nhánh tất định) + repo.rs (JOIN LATERAL <= 10 phòng) + tests.rs
│   │   │   ├── tombstone/                # mod.rs + domain.rs (Edit 24h / Revoke) + repo.rs (PK phân vùng) + tests.rs
│   │   │   ├── group_fanout/             # mod.rs + domain.rs (Self-Echo / Fanout <= 50) + repo.rs + tests.rs
│   │   │   └── ttl_gc/                   # mod.rs + domain.rs + repo.rs (DETACH CONCURRENTLY / DROP + OPK/Telemetry GC) + tests.rs
│   │   └── tests/                        # Integration tests tách theo slice (<= 400 dòng/file)
│   │
│   ├── gateway/                          # Crate `chat-gateway`: Binary máy chủ chính (Modular Monolith + VSA + GĐ4 Cluster)
│   │   ├── src/
│   │   │   ├── main.rs                   # Bootstrap, SIGHUP ArcSwap reload, SIGTERM Graceful Shutdown
│   │   │   ├── lib.rs                    # App builder & module exports
│   │   │   ├── state/                    # AppState dùng chung (PG/Shard/Replica, ObjectStorage, moka, WsHub, RuntimeConfig)
│   │   │   ├── middleware/               # real_ip.rs, rate_limit.rs (GCRA), auth_jwt.rs (EdDSA + moka), body_limit (64KiB/26MiB)
│   │   │   ├── modules/                  # Miền VSA: mỗi miền chỉ phơi bày 1 cửa ngõ mod.rs duy nhất!
│   │   │   │   ├── mod.rs                # Cửa ngõ ghép router toàn bộ các miền
│   │   │   │   ├── auth/                 # mod.rs, types.rs, domain.rs, repo.rs, handlers.rs, tests.rs
│   │   │   │   ├── devices/              # mod.rs, types.rs, domain.rs, repo.rs, handlers.rs, tests.rs
│   │   │   │   ├── users/                # mod.rs, types.rs, domain.rs, repo.rs, handlers.rs, tests.rs
│   │   │   │   ├── blocks/               # mod.rs, types.rs, domain.rs, repo.rs, handlers.rs, tests.rs (GĐ1b G1-D3)
│   │   │   │   ├── invites/              # mod.rs, types.rs, domain.rs, repo.rs, handlers.rs, tests.rs
│   │   │   │   ├── conversations/        # mod.rs, types.rs, domain.rs, repo.rs, handlers.rs, tests.rs
│   │   │   │   ├── media/                # mod.rs, types.rs, domain.rs, repo.rs, handlers.rs, tests.rs
│   │   │   │   ├── probes/               # /healthz, /readyz, /metrics
│   │   │   │   ├── reports/              # Store Safety Report Abuse & In-App Account Deletion (US-006, SEC-G2-M02)
│   │   │   │   ├── calls/                # TURN IP-Bound (SEC-G2-L01), Geo-Region ?region= & SFU Token (US-018, US-025, US-044)
│   │   │   │   ├── e2ee/                 # (GĐ4) PreKey Bundle & Sender Key Distribution (US-033, 0% decrypt)
│   │   │   │   └── telemetry/            # (GĐ4) Zero-PII Remote Client Telemetry Collector (US-043)
│   │   │   ├── audit/                    # audit_logs bất biến 90-180d
│   │   │   ├── admin_socket/             # /run/chat-server/admin.sock (0660) + /admin/v1/cluster/status
│   │   │   ├── ws/                       # Binary WSS Plane (hub/, session/, send_queue/, codec/)
│   │   │   ├── quic/                     # (GĐ4) quinn QUIC UDP Listener (ALPN chat-v1-quic, US-045)
│   │   │   ├── circuit_breaker/          # Timeout Connect <= 5s / Read <= 10s
│   │   │   ├── signaling/                # 1-1 Call Glare FSM, MBB P2P->SFU, 10 lệnh SFU (gồm CLOSE_PRODUCER)
│   │   │   └── push/                     # APNs/PushKit + FCM HTTP/2 Client bọc Circuit Breaker
│   │   └── tests/                        # Integration tests tách theo miền (<= 400 dòng/file, gồm phase4_*)
│   │
│   ├── sfu-node/                         # Crate `chat-sfu-node` (#![forbid(unsafe_code)], 0 OpenSSL, ADR-009/010)
│   │   └── src/
│   │       ├── backend/                  # SfuMediaBackend trait, SfuRouterBackend, 10 SfuControlAction (gồm CloseProducer)
│   │       ├── room/                     # Room lifecycle (max 16 peers), quota 4/4/64, CLOSE_PRODUCER, 330s revocation
│   │       ├── router/                   # Zero-Decryption UDP RTP/SRTP/SFrame forwarding (RFC 3550/8285)
│   │       ├── svc/                      # VP9/AV1 SVC layers (0..=2) & Active Speakers
│   │       ├── token/                    # Ed25519 CallJoinToken Verifier
│   │       └── region/                   # (GĐ4) RegionMediaDirectory (Geo-SFU/TURN health & failover <= 30s)
│   │
│   └── admin-cli/                        # Crate `chat-admin-cli`: CLI vận hành cục bộ + GĐ4 backup-seal/open AEAD (SEC-G2-L03)
│       └── src/                          # main.rs + sub-modules (stats, kick, revoke, reset-password-token, reload, backup_seal)
│
├── core-sdk/                             # Crate `core-sdk`: Shared Rust Client Library (5 OS, <= 400 dòng/file, 0 OpenSSL)
│   ├── Cargo.toml                        # 100% crate sẵn trong Cargo.lock (ring, chacha20, hkdf, curve25519-dalek, quinn...)
│   └── src/
│       ├── lib.rs
│       ├── api/                          # Điểm vào FRB v2 tách theo miền (<= 400 dòng/file, FRB_DRIFT = 0)
│       │   ├── mod.rs                    # Re-export cửa ngõ FRB v2
│       │   ├── dto*.rs                   # Flat zero-freezed DTO & CoreEventEnvelope (chỉ file_path, cấm Uint8List 25MB)
│       │   ├── auth.rs, conversations.rs, messages.rs, media.rs, contacts.rs, calls.rs, system.rs
│       │   ├── storage_security.rs       # (GĐ4) Encrypted VFS enable/migrate/status
│       │   ├── backup_transfer.rs        # (GĐ4) Export/Import AEAD Backup & LAN QR Server/Client/Resume
│       │   ├── e2ee.rs                   # (GĐ4) PreKeys, Safety Number, Key-Change, Desync, SFrame, ingest_ios_nse_spool
│       │   └── telemetry.rs              # (GĐ4) Opt-in Telemetry, Geo-Region & QUIC/Smart Heartbeat diagnostics
│       ├── storage/
│       │   ├── mod.rs
│       │   ├── factory.rs                # DbConnectionFactory (WAL, Encrypt-in-Place Backup API, mở qua chat_chacha20_vfs)
│       │   ├── encrypted_vfs.rs          # (GĐ4 — <= 320 dòng, ngoại lệ unsafe_code #2): Pure-Rust ChaCha20 + HKDF + .keymeta AEAD
│       │   ├── writer/                   # Dedicated Single-Writer OS Thread + bounded mpsc + wal_checkpoint
│       │   ├── reader/                   # SqliteReadOnlyPool nội bộ (2-4 conns cùng VFS, query_only=ON)
│       │   ├── fts_vi.rs                 # (Ngoại lệ unsafe_code #1): Custom FTS5 tokenizer vi_norm (NFD + đ/Đ -> d)
│       │   └── migrations.rs             # SQLite PRAGMA user_version v1 -> v2 (5 bảng GĐ4)
│       ├── e2ee/                         # (GĐ4, Safe Rust): X3DH, Double Ratchet, Sender Keys, Safety Number, SFrame, NSE Spool
│       ├── backup_transfer/              # (GĐ4, Safe Rust): AEAD 64 KiB Backup & Resumable LAN QR Transfer (từ 60%)
│       ├── telemetry/                    # (GĐ4, Safe Rust): Opt-in Zero-PII sampled event collector
│       ├── secrets/                      # SecretStore trait (Desktop keyring + Mobile bridge + OsRng + Zeroize)
│       ├── transport/
│       │   ├── mod.rs
│       │   ├── quic_client/              # (GĐ4) quinn QUIC 0-RTT + Fallback WSS <= 2s
│       │   ├── smart_heartbeat/          # (GĐ4) Mars Smart Heartbeat 45s..300s + step-down 30s
│       │   ├── ws_client/                # tokio-tungstenite rustls, zstd framer, Adaptive Heartbeat
│       │   ├── http_client/              # reqwest HTTP/2 rustls-tls (gồm E2EE, Telemetry, ?region=)
│       │   ├── backoff.rs & ack_batcher.rs
│       ├── sync/                         # watermark_sync/ & outbox/
│       ├── media/                        # transfer/ (<= 64 KiB + Low-Disk < 50 MB LRU evict) & image_guard.rs
│       ├── call_fsm/                     # 1-1 P2P Glare, Trickle ICE, Audio-First Fallback
│       └── sfu/                          # SFU Room FSM, MBB <= 1.5s, CLOSE_PRODUCER, Viewport 250ms, Screen Share FSM
│
├── client/                               # Flutter 3.50 Application (5 OS — FSD 6 Tầng, <= 400 dòng/file, 0 package mới)
│   ├── pubspec.yaml
│   ├── lib/
│   │   ├── main.dart
│   │   ├── src/rust/                     # MÃ TỰ SINH FRB v2 (Chỉ shared/sdk/ import!)
│   │   ├── app/                          # Tầng 6: bootstrap, router (go_router), adaptive theme
│   │   ├── pages/                        # Tầng 5: auth/, chat/, contacts/, settings/, call/ (+ E2EE/Backup/LAN QR)
│   │   ├── widgets/                      # Tầng 4: Adaptive shell, sync/low-storage banner, E2EE/LAN dialogs
│   │   ├── features/                     # Tầng 3: auth/, chat/, call/, contacts/, settings/ (0 cross-slice import)
│   │   ├── entities/                     # Tầng 2: user/, conversation/, message/, device/, media/, call/
│   │   └── shared/                       # Tầng 1: sdk/, l10n/, ui/, platform/
│   ├── ios/                              # Swift PushKit/CallKit + ReplayKit + NotificationService (< 24 MB AEAD Spool, 0 WAL)
│   ├── android/                          # Kotlin Android 14+ FGS/MediaProjection, ConnectionService, split-ABI <= 35 MB
│   ├── linux/                            # Wayland Portal/PipeWire, xdg-activation, .deb (<= 45 MB) & AppImage (<= 75 MB, no PipeWire bundle)
│   ├── macos/                            # TCC ScreenCaptureKit, Hardened Runtime + Notarization (.dmg <= 45 MB)
│   ├── windows/                          # Per-Monitor DPI v2, WGC, MSI/EXE Firewall + Code-Sign (<= 45 MB)
│   └── test/                             # Riverpod, Widget & E2E tests (<= 400 dòng/file)
│
├── deploy/
│   ├── docker-compose.yml                # PG18.7 + Silo/MinIO + coturn + Nginx (digest-pinned @sha256)
│   ├── ci/Dockerfile.flutter-sdk         # Flutter 3.50 + FRB v2
│   ├── nginx/                            # L4 stream ssl_preread :443 + L7 HTTP/2 WSS (64k/26m) + chặn /metrics
│   ├── coturn/                           # turnserver.conf (HMAC + IP-binding SEC-G2-L01 + SSRF denied-peer-ip)
│   ├── systemd/                          # chat-gateway.service (LimitNOFILE=65535, SIGHUP reload)
│   └── backup/                           # backup-persistent.sh (backup-seal AEAD), wal-archive-s3.sh (RPO <= 15m), restore-with-epoch-bump.sh
│
└── scripts/                              # Công cụ kiểm định tự động CI, Packaging & Load
    ├── check-dependency-policy.{ps1,sh}  # Guard: 0 OpenSSL, <= 400 dòng toàn kho, VSA/FSD, đúng 2 ngoại lệ unsafe (fts_vi + encrypted_vfs)
    ├── ci-cross-compile-5os.{ps1,sh}     # Cross-compile check core-sdk 5 OS
    ├── packaging/                        # (GĐ4) Script build & kiểm tra kích thước/RPATH/no-PipeWire-bundle cho 5 OS
    ├── synthetic-probe.sh                # Canary login + STUN/TURN 3478 & TLS SNI 443 mỗi 5 phút
    └── load-test/                        # Harness VPS 2GB, VPS 4GB SFU & GĐ4 Multi-Node Cluster (phase4_cluster_load_harness.py)
```

### 4.2. Quy Tắc Phụ Thuộc Một Chiều (Macro Crate Graph & Meso VSA / FSD Graph)

#### Đồ thị Phụ thuộc Cấp 1 — Macro (Crates & Ranh Giới Server / Client)

```mermaid
flowchart LR
    Proto["proto\n(chat-proto)"]
    Common["server/common\n(chat-common)"]
    Sync["server/sync-engine\n(chat-sync-engine)"]
    SFU["server/sfu-node\n(chat-sfu-node)"]
    Gateway["server/gateway\n(chat-gateway)"]
    AdminCLI["server/admin-cli\n(chat-admin-cli)"]
    CoreSDK["core-sdk\n(Shared Rust Core)"]
    Flutter["client/lib\n(Flutter FSD UI)"]
    Native["client/{ios,android,\nlinux,macos,windows}"]

    Common --> Proto
    Sync --> Common
    Sync --> Proto
    SFU --> Common
    SFU --> Proto
    Gateway --> Sync
    Gateway --> SFU
    Gateway --> Common
    Gateway --> Proto
    AdminCLI --> Common

    CoreSDK --> Proto
    Flutter -->|"Chỉ shared/sdk/ -> src/rust/"| CoreSDK
    Flutter <-->|"MethodChannel / Platform"| Native
```

#### Đồ thị Phụ thuộc Cấp 2 & 3 — Meso Backend VSA & Meso Flutter FSD 6 Tầng

```mermaid
flowchart TB
    subgraph BackendVSA["Meso Backend VSA (server/gateway/src/modules/<domain>/ & sync-engine)"]
        VsaMod["mod.rs\n(Cửa Ngõ Công Khai Duy Nhất)"]
        VsaHandlers["handlers.rs\n(Imperative Shell mỏng — 0% sqlx::query)"]
        VsaTypes["types.rs\n(Parse, Don't Validate)"]
        VsaDomain["domain.rs\n(Functional Core — 0% SQL/HTTP/I/O)"]
        VsaRepo["repo.rs\n(Cô lập SQLx + hằng số SQL_*)"]
        OtherMod["Miền Khác (modules/<other>/mod.rs)"]

        OtherMod -->|"Chỉ gọi qua mod.rs"| VsaMod
        VsaMod --> VsaHandlers
        VsaHandlers --> VsaTypes
        VsaHandlers --> VsaDomain
        VsaHandlers --> VsaRepo
        VsaRepo --> VsaTypes
        VsaDomain --> VsaTypes
    end

    subgraph FlutterFSD["Meso Flutter FSD 6 Tầng — Phụ Thuộc 1 Chiều Nghiêm Ngặt"]
        L6["6. app/ (Bootstrap, router, theme)"]
        L5["5. pages/ (Route-level Screens)"]
        L4["4. widgets/ (Composite Reusable UI)"]
        L3["3. features/{auth,chat,contacts,settings,call}/\n(CẤM 2 slice ngang hàng import nhau)"]
        L2["2. entities/{user,conversation,message,device,media}/"]
        L1["1. shared/{sdk,l10n,ui,platform}/"]
        RustGen["src/rust/** (FRB v2 Auto-Generated)"]

        L6 --> L5
        L5 --> L4
        L4 --> L3
        L3 --> L2
        L2 --> L1
        L1 -->|"Chỉ shared/sdk/**"| RustGen
    end
```

**8 Bất biến Kiến trúc Cấm Vi phạm (Enforced tự động bởi Cargo Workspace, `clippy.toml` & `scripts/check-dependency-policy.{ps1,sh}`)**:
1. **Không phụ thuộc vòng cấp Macro (Zero Cycles)**: `chat-sync-engine` và `chat-sfu-node` tuyệt đối không phụ thuộc vào `chat-gateway`; `chat-common` chỉ phụ thuộc `chat-proto`.
2. **Tách biệt Server ↔ Client**: `core-sdk` **chỉ** dùng chung crate `chat-proto` với backend, tuyệt đối không phụ thuộc bất kỳ crate nào trong `server/`.
3. **Ranh giới Dart ↔ Rust (`A2`, `A4`)**: `client/lib/` **cấm tuyệt đối** import thư viện DB (`sqflite`, `drift`, `hive`, `isar`) hoặc HTTP/WS (`dio`, `http`, `web_socket_channel`); 100% lưu trữ & mạng đi qua `core-sdk`.
4. **Ranh giới Control Plane ↔ Media Plane**: `flutter_rust_bridge` v2 chỉ truyền lệnh điều khiển, DTO nhẹ và `file_path`; toàn bộ luồng camera/mic/screen video chạy trực tiếp qua `flutter_webrtc` Native Texture.
5. **Cô lập Tiến trình iOS NSE (`BLK-02`)**: Mã Swift trong `ios/NotificationService` (GĐ4) bị cấm tuyệt đối liên kết hoặc mở file SQLite WAL trong private sandbox của Main App; chỉ được ghi *append-only encrypted spool files* trong App Group.
6. **Cửa ngõ VSA & Cô lập SQL Backend (Meso Backend)**: Trong `server/gateway/src/modules/<mod_a>/**`, nghiêm cấm `use crate::modules::<mod_b>::(repo|handlers)` khi `<mod_b> != <mod_a>` (mọi giao tiếp liên miền bắt buộc đi qua cửa ngõ `mod.rs`); nghiêm cấm xuất hiện `sqlx::query` trong `handlers.rs`/`handlers/*.rs` hoặc `domain.rs`/`domain/*.rs` dưới `server/` (100% truy vấn cô lập tại `repo.rs`/`repo/*.rs` kèm hằng số `const SQL_*`).
7. **Chiều phụ thuộc 1 chiều FSD 6 Tầng (Meso Flutter)**: Mọi tệp trong `client/lib/` (trừ `main.dart` và `src/rust/**`) phải nằm trong đúng 1 trong 6 tầng `shared` (1) < `entities` (2) < `features` (3) < `widgets` (4) < `pages` (5) < `app` (6); nghiêm cấm import ngược tầng; nghiêm cấm 2 slice ngang hàng trong `client/lib/features/` import trực tiếp nhau; nghiêm cấm mọi tệp ngoài `client/lib/shared/sdk/**` import `package:chat_client/src/rust/**`.
8. **Ngân sách Kích thước, Tách Test & An toàn Bộ nhớ (`Context-Budget Sizing`, `Anti-Junk-Drawer`, `0` OpenSSL)**: Trần cứng **`<= 400` dòng toàn kho** (cả tệp production, unit/integration test và script load-test; chỉ loại trừ mã sinh tự động `proto/src/generated/**`, `core-sdk/src/frb_generated*.rs`, `client/lib/src/rust/**`), hàm **`<= 60` dòng**, **`Cognitive Complexity <= 15`**, độ sâu lồng nhau `<= 3`; cấm tuyệt đối khối `#[cfg(test)] mod tests { ... }` nội tuyến trong file `.rs` production; cấm tuyệt đối file rác `utils.*`, `helpers.*`, `util.*`, `helper.*`; giữ `0` `openssl`/`openssl-sys` và khóa cứng đúng **2 ngoại lệ `unsafe_code` C-FFI SQLite**: **`core-sdk/src/storage/fts_vi.rs`** (FTS5 `vi_norm`) và **`core-sdk/src/storage/encrypted_vfs.rs`** (Pure-Rust Encrypting VFS `<= 320` dòng, `ADR-010`) cộng wrapper `mod frb_generated;` trong `core-sdk/src/lib.rs`.

---

## 5. Tổng Hợp Cơ Chế Đảm Bảo Production-Readiness

| Chiều Độ Tin Cậy | Cơ Chế Kiến Trúc Khóa Cứng | Thông Số / Ngưỡng Bắt Buộc | Truy Vết |
| :--- | :--- | :--- | :--- |
| **Idempotency & Concurrency** | Client Outbox `UUIDv7` + Server `message_idempotency` (chống trùng xuyên ranh giới nửa đêm partition) + `conversations FOR UPDATE` tuần tự hóa `seq_id` theo từng phòng. | 0% mất tin sau ACK; 0 trùng tin; 0 hổng `seq_id`. | `US-009`, `US-016` |
| **Backpressure & OOM Defense** | Byte-Budgeted WS Queue mỗi kết nối + `GlobalWsSendBufferBytes` nguyên tử + Argon2id `Semaphore` + `reqwest`/`axum` streaming ≤ 64 KB/stream + giới hạn giải nén `zstd` ≤ 1 MiB/frame + body limit `64 KiB / 26 MiB`. | `64–128 KB/conn`; Global Cap `≤ 128 MB` (2 GB) / `≤ 256 MB` (4 GB); Argon2id `32 MB × 2` (2 GB) / `3–4` (4 GB). | `US-034`, `US-039`, `US-040`, `SEC-G2-M01` |
| **Security & Zero Blind-Window** | TLS 1.3 + Ed25519 JWT (15m, khóa `EdDSA`) + Rotating Refresh Token (Reuse Detection) + `moka` `revoked_sessions` (TTL 15m, reload từ `revoked_device_events` & đẩy qua `ClusterBroker`) trên **MỌI HTTP REST & WSS/QUIC** + TURN IP-binding (`SEC-G2-L01`) + `OsRng` (`SEC-G2-L02`). | Chặn thu hồi tức thì cả HTTP, WS/QUIC & UDP SFU (`0ms` cửa sổ mù); `FORCE_LOGOUT` ≤ 3s; `ALLOW_PUBLIC_SIGNUP` + `user_blocks`. | `US-001`..`US-003`, `US-006`, `ADR-004`, `SEC-G2-L01..L02` |
| **Encrypted Storage, LAN Transfer & E2EE/SFrame (GĐ4)** | Pure-Rust Encrypting VFS `encrypted_vfs.rs` (`ChaCha20` + `HKDF` + `.keymeta` AEAD, `0` OpenSSL) + Encrypt-in-Place Backup API; AEAD Backup & LAN QR Resumable Transfer (`64 KiB` chunk, resume từ `60%`); Safe Rust X3DH + Double Ratchet + Sender Keys + SFrame zero-decryption trên `chat-sfu-node` + iOS NSE `< 24 MB` AEAD spool (`0` WAL). | 0 byte `"SQLite format 3\0"` trên đĩa; FTS5 `vi_norm` P95 `<= 30/60 ms`; 0% giải mã trên Server/SFU; `0` crash `0xdead10cc`. | `US-032`, `US-033`, `ADR-010` |
| **Horizontal Scale, Geo-SFU & QUIC (GĐ4)** | `ClusterBroker` TCP Pub/Sub (`MessageBroker` trait) + `SingleflightCoalescer` (500 → 1 DB) + `ShardRouter` & `ReadReplicaSelector` + `RegionMediaDirectory` Geo-SFU/TURN + `quinn` QUIC 0-RTT & Smart Heartbeat Mars + Telemetry Collector Zero-PII tách cụm. | Cross-node P95 `<= 200 ms`, `10k–25k WS/node`, Availability `>= 99.9%`; Region failover `<= 30s`; QUIC→WSS fallback `<= 2s`; Smart Heartbeat `45s..300s` (lùi `30s`). | `US-043`, `US-044`, `US-045` |
| **Media Security & Disk Budget** | Presigned URL S3/R2 trực tiếp (`G1-D2`) + **Atomic Quota Reservation** tại `/presign-upload`; Client kiểm tra `image_dimensions()` ở cả Upload & Download (`≤ 8192×8192` ảnh, `≤ 1024×1024` thumb) & Low-Disk `< 50 MB` auto LRU evict (giữ 100% tin text); Server kiểm tra `HEAD` + `Range 8 KB` Magic Bytes (`infer`). | ≤ 25 MB/tệp; ≤ 100 MB/ngày/user; `LocalFsStorage` fallback trần ≤ 40–50% SSD & Early Eviction > 75%. | `US-012`, `US-031`, `US-035`, `US-038` |
| **Fault Isolation & Graceful Degradation** | Circuit Breaker riêng cho APNs/FCM & S3/R2; Timeout cứng (Connect ≤ 5s, Read ≤ 10s); Audio-first Fallback khi gọi video mạng yếu; `SERVER_DRAINING` có jitter khi shutdown; `CLOSE_PRODUCER` dừng track giữa phiên. | Video → Audio khi `< 150 kbps` hoặc `loss > 8%` trong 5s; Graceful Shutdown grace period 15–30s. | `US-019`, `US-025`, `US-039`, `US-040` |
| **Observability, 5-OS Packaging & AEAD DR** | `tracing` JSON Zero-PII (`Redacted<T>`, `<= 500 MB`) + `/metrics` OpenMetrics chỉ nội bộ (`127.0.0.1:9091`) + `SIGHUP` `ArcSwap` + `admin-cli backup-seal/open` AEAD (`SEC-G2-L03`) + `wal-archive-s3.sh` (`RPO <= 15m`) + 5-OS Packaging (AppImage `RPATH=$ORIGIN/lib`, cấm bundle PipeWire). | Observability ≤ 80 MB RAM (2 GB) / ≤ 150 MB (4 GB); Mobile `<= 35 MB`, Desktop `<= 45 MB`, AppImage `<= 75 MB`; DR `RPO <= 15m` / `RTO <= 30m`. | `US-030`, `US-031`, `US-036`, `US-041`, `US-042`, `US-044`, `SEC-G2-L03` |
