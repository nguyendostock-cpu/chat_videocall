# Kiến Trúc Tổng Thể Hệ Thống & Thiết Kế Chịu Lỗi Production (`system-architecture.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (5 OS)
- **Chặng**: Chặng 2 — Tech Stack, Kiến trúc, Contracts & Kế hoạch Sprint
- **Vai trò sở hữu**: `agile-architect` (Principal Solution Architect)
- **Cập nhật lần cuối**: 2026-11-21
- **Tài liệu liên kết**:
  - [agile-state.md](file:///D:/Project/Idea/chat_videocall/docs/04-sprint-management/agile-state.md) (`A1`–`A4`, `G1-D1`..`G1-D4`)
  - [tech-stack-decision.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/tech-stack-decision.md)
  - [architecture-decision-record.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/architecture-decision-record.md) (`ADR-001`..`ADR-008`)
  - [coding-standards.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/coding-standards.md)
  - [database-design.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/database-design.md)
  - [api-design.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/api-design.md)

---

## 1. Tổng Quan Kiến Trúc & Nguyên Tắc Thiết Kế Bắt Buộc

Kiến trúc hệ thống chuyển hóa trực tiếp 4 quyết định nền tảng (`A1`–`A4`), 4 quyết định chốt tại Gate 1 (`G1-D1`..`G1-D4`), 8 quyết định công nghệ (`ADR-001`..`ADR-008`) và 3 Guardrails chuyển tiếp từ `gate-1-critique.md` §5 thành bản thiết kế sẵn sàng triển khai song song:

1. **Phân tầng phần cứng trung thực & Sẵn sàng Scale ngang (`A1`, `ADR-001`)**:
   - **GĐ1–GĐ2 (1 VPS 2 GB RAM / 2 vCPU)**: Chạy Modular Monolith Rust + PostgreSQL 18.7 + Nginx `1.30.7+` L4 SNI + `coturn` (từ GĐ2), **không chạy SFU**, mục tiêu ≤ 2.000 WS online, 100–150 msg/s, **Peak RSS ≤ 1.400 MB (68,4%)**.
   - **GĐ3 (1 VPS 4 GB RAM / 2–4 vCPU)**: Bật `mediasoup-rs` SFU (1–2 C++ workers, bỏ Node.js) cho 5–10 phòng nhóm (3–16 người + Screen Share) + ≤ 5.000 WS online, **Peak RSS ≤ 3.000 MB (73,2%)**.
   - **GĐ4 (Scale 100.000+ người dùng)**: Tách ngang thành cụm Stateless Gateway Nodes nối qua **NATS JetStream** (sau trait `MessageBroker`), sharding/read-replicas PostgreSQL hoặc ScyllaDB, và cụm SFU/TURN đa vùng địa lý mà **không thay đổi hợp đồng Client**.
2. **Local-First Single Owner & Tách biệt 3 Tầng Dữ liệu Server (`A2`, `G1-D2`, `G1-D4`, `ADR-002`, `ADR-007`)**:
   - Client `core-sdk` (Rust) sở hữu độc quyền SQLite (`WAL` + `FTS5` custom Vietnamese tokenizer `vi_norm` chuẩn hóa dấu & `đ/Đ → d`) trong **private sandbox của Main App** (nghiêm cấm iOS NSE mở ghi chung WAL), bọc qua `DbConnectionFactory` sẵn sàng bật SQLCipher ở GĐ4.
   - Server tách **Bảng Trạng thái Bền vững** (`conversations`, `conversation_members`, `user_blocks`...) khỏi **Bảng Tin nhắn Phân vùng theo Ngày** (TTL mặc định **14 ngày**, chỉnh động 7–30 ngày qua `SIGHUP`, `DETACH CONCURRENTLY` + `DROP TABLE < 50 ms`) và **Bảng Bảo lưu Trung hạn** (`message_tombstones` & `audit_logs` 90–180 ngày).
   - Ảnh/Tệp đính kèm (≤ 25 MB/tệp, ≤ 100 MB/ngày/user) tải trực tiếp lên **Object Storage S3/Cloudflare R2 qua Presigned URL ngay từ `GĐ1b`** (sau trait `ObjectStorage` kèm fallback `LocalFsStorage`), tách hoàn toàn khỏi WebSocket Chat Plane và giải phóng ổ SSD/I/O cho VPS 2 GB.
3. **Hybrid Media P2P + Zero-Transcoding SFU & Kỷ luật 5 OS (`A3`, `A4`, `ADR-005`, `ADR-006`)**:
   - **Gọi 1-1 P2P** qua STUN (~80–85% 0 qua server), fallback `coturn` UDP/TCP 3478 & TURN-TLS 443 qua **L4 TLS SNI Multiplexing** trên 1 IPv4.
   - **Gọi nhóm 3–16 người + Screen Share** chuyển Make-Before-Break sang `mediasoup-rs` với Opus (DTX + FEC/RED), VP9 SVC, Viewport-aware Subscription và Audio-first Fallback.
   - Ranh giới cứng Client: `core-sdk` Rust xử lý Control Plane & Storage → `flutter_rust_bridge` v2 (`StreamSink` + đường dẫn tệp) → Flutter (`flutter_riverpod` duy nhất) + `flutter-webrtc` (Native Texture Media Plane) + Native Bridges (iOS Swift PushKit/CallKit, Android Kotlin 14+ FGS/`ConnectionService`, Linux Wayland PipeWire/`xdg-activation`, macOS TCC, Windows WGC DPI v2).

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

### 2.3. C4 Level 2B — Lộ Trình Mở Rộng Ngang 100.000+ Người Dùng (GĐ4)

```mermaid
flowchart TB
    Clients["100k+ Clients (20k-30k WS đồng thời)\nWSS TLS 1.3 & QUIC/WebTransport (US-045)"]

    subgraph EdgeGlobal["Tầng Biên Toàn Cầu"]
        GLB["Anycast DNS + L4/L7 Load Balancer\n(Zero-Downtime Rolling Deploy >= 99.9%)"]
        EdgeS3["Multi-Region S3 / Cloudflare R2\n(Media Lifecycle TTL tự động)"]
    end

    subgraph StatelessTier["Cụm Stateless Rust Gateways (10k-25k WS / Node 2vCPU-2GB)"]
        GW1["Gateway Node 1\n(moka revoked_sessions +\nRequest Coalescing)"]
        GW2["Gateway Node 2\n(moka revoked_sessions +\nRequest Coalescing)"]
        GWn["Gateway Node N"]
    end

    subgraph Backbone["Xương Sống Định Tuyến & Đồng Bộ Sự Kiện"]
        NATS["NATS JetStream Cluster\n(MessageBroker Trait:\nChat Fanout, Call Signaling, Revocation Bus)"]
    end

    subgraph StorageScale["Tầng Lưu Trữ Phân Mảnh (RPO <= 15 phút)"]
        DBPrimary["PostgreSQL Citus Shards / ScyllaDB\n(Shard theo conversation_id +\nWAL Archiving -> S3/R2)"]
        DBReplicas["Read Replicas\n(Batched Watermark & Snapshot Reads)"]
    end

    subgraph MediaRegions["Cụm Media Đa Vùng (Geo-Routing, Failover <= 30s)"]
        SFU_A["Region A: mediasoup-rs Cluster\n(PipeTransport, CPU <= 70%/core)"]
        SFU_B["Region B: mediasoup-rs Cluster\n(PipeTransport, CPU <= 70%/core)"]
        TURN_Any["Anycast coturn Cluster"]
    end

    subgraph TelemetryPlane["Tầng Giám Sát & Telemetry Tách Rời (US-043)"]
        TelIngest["Remote Client Telemetry Collector\n(Opt-in, Sampled, Zero-PII)"]
        ObsStack["VictoriaMetrics Cluster + Alertmanager"]
    end

    Clients --> GLB
    Clients --> EdgeS3
    Clients --> SFU_A
    Clients --> SFU_B
    Clients --> TURN_Any
    Clients -.->|"Telemetry ẩn danh tách rời"| TelIngest

    GLB --> GW1
    GLB --> GW2
    GLB --> GWn

    GW1 <--> NATS
    GW2 <--> NATS
    GWn <--> NATS

    GW1 --> DBPrimary
    GW2 --> DBPrimary
    GWn --> DBReplicas
    DBPrimary --> DBReplicas

    SFU_A <-->|"PipeTransport"| SFU_B
    NATS <--> SFU_A
    NATS <--> SFU_B

    GW1 --> ObsStack
    TelIngest --> ObsStack
```

### 2.4. C4 Level 3A — Component View: Rust Backend Modular Monolith (`server/`)

```mermaid
flowchart LR
    subgraph Inbound["Cổng Vào"]
        HTTP_IN["HTTP/2 REST\n/api/v1/*"]
        WS_IN["Binary WSS\n/v1/ws"]
        ADMIN_IN["Unix Socket\nadmin.sock"]
        SIG_IN["OS Signals\nSIGHUP / SIGTERM"]
    end

    subgraph GatewayCrate["server/gateway (chat-gateway)"]
        MW["Tower Middleware Chain\n1. PROXY Real-IP\n2. governor GCRA RateLimit\n3. Ed25519 JWT (EdDSA only)\n4. moka revoked_sessions Guard"]
        AuthSvc["Auth & Device Service\nArgon2id Semaphore(2 / 3-4)\nRefresh Rotation + Reuse Detect"]
        ConvSvc["Conversation & RBAC Service\nuser_blocks + Invites + Reports"]
        MediaSvc["Media Presign & Verify Service\nQuota 100MB/d + HEAD/Range 8KB\ninfer Magic Bytes"]
        WsHub["WebSocket Connection Hub\nByte-Budget Queue 64-128KB/conn\nGlobalWsSendBufferBytes Atomic"]
        SigRouter["Call Signaling Router\nGlare Resolver + TURN HMAC\n+ SFU Join Token Signer"]
        PushDisp["Push Dispatcher\nAPNs/PushKit + FCM\nCircuit Breaker"]
        OpsCtrl["Ops & Lifecycle Controller\n/healthz /readyz /metrics\nArcSwap RuntimeConfig + Drain"]
    end

    subgraph SyncCrate["server/sync-engine (chat-sync-engine)"]
        SeqAlloc["Idempotent Seq Allocator\nmessage_idempotency +\nconversations FOR UPDATE"]
        WmEval["Batched Watermark Evaluator\nUP_TO_DATE / DELTA /\nSYNC_GAP_EXPIRED / EPOCH_RESET"]
        TombSvc["Tombstone & Edit Service\n90-180d Revocation Ledger"]
        TtlGc["TTL Partition GC & Media Cleaner\nDETACH CONCURRENTLY + DROP < 50ms\nOrphan Grace 24h + Early Evict > 75%"]
        Broker["MessageBroker Trait\nGĐ1-3: InProcessBroker\nGĐ4: NatsJetStreamBroker"]
    end

    subgraph SfuCrate["server/sfu-node (GĐ3)"]
        SfuMgr["Mediasoup Worker Controller\n1-2 C++ Workers, Cap 16/room\nCallJoinToken Verifier\nVP9 SVC + AudioLevelObserver"]
    end

    subgraph CommonCrate["server/common (chat-common)"]
        Shared["AppError / ErrorCode\nRedacted Zero-PII\nObjectStorage Trait\nClock Trait"]
    end

    HTTP_IN --> MW
    WS_IN --> MW
    ADMIN_IN --> OpsCtrl
    SIG_IN --> OpsCtrl

    MW --> AuthSvc
    MW --> ConvSvc
    MW --> MediaSvc
    MW --> WsHub
    MW --> SigRouter

    WsHub --> SeqAlloc
    WsHub --> WmEval
    WsHub --> TombSvc
    WsHub --> SigRouter
    WsHub <--> Broker
    SeqAlloc --> Broker
    TombSvc --> Broker
    Broker --> PushDisp
    SigRouter --> SfuMgr
    SigRouter --> PushDisp
    OpsCtrl --> TtlGc
    OpsCtrl --> WsHub

    GatewayCrate --> CommonCrate
    SyncCrate --> CommonCrate
    SfuCrate --> CommonCrate
```

### 2.5. C4 Level 3B — Component View: Client 5-OS (`core-sdk` + Flutter + Native Bridges)

```mermaid
flowchart TB
    subgraph FlutterUI["Flutter UI Layer (client/lib/) — Reactive View Thuần Túy"]
        Screens["UI Screens & Widgets\n(ChatRoom, Search, CallView, Settings)"]
        Riverpod["flutter_riverpod 3.x (Duy nhất)\nNotifier + StreamProvider.autoDispose\n+ ref.select() chống rebuild thừa"]
        Router["go_router 18.x\n(Deep-link từ Push / CallKit / Wayland)"]
        WebRTC["flutter_webrtc 1.6.x (Media Plane)\nNative Texture RTCVideoRenderer\nOpus DTX/FEC/RED + VP9 SVC + ScreenShare"]
    end

    FRB["flutter_rust_bridge v2 (2.13.0) — Control Plane ONLY\nAsync Commands + StreamSink CoreEvent\n(Chỉ truyền DTO gọn & file_path — CẤM buffer 25MB / video frame)"]

    subgraph CoreSDK["core-sdk (Shared Rust Library — Single Owner)"]
        ApiFacet["FRB API Facade\n(core-sdk/src/api/)"]
        subgraph StorageMod["storage/ (Private Sandbox Độc Quyền)"]
            DbFac["DbConnectionFactory\nWAL + busy_timeout=5s\nSẵn PRAGMA key SQLCipher GĐ4"]
            Writer["Single-Writer OS Thread\nBounded mpsc + BEGIN IMMEDIATE\nLô 500-1000 dòng + wal_checkpoint"]
            ReaderPool["SqliteReadOnlyPool Nội Bộ\n(Semaphore + Mutex Vec Connection\n+ spawn_blocking, 2-4 conns, query_only=ON)"]
            FtsVi["Custom FTS5 Tokenizer vi_norm\n(fts_vi.rs — NFD + đ/Đ -> d)"]
        end
        subgraph SyncMod["sync/ & transport/"]
            Outbox["Offline Outbox Dispatcher\nUUIDv7 + Per-room FIFO\nPermanent Error Isolation"]
            SyncClient["Batched Watermark Sync Engine\nGap-Fill + SYNC_GAP_EXPIRED\nTIMELINE_EPOCH_RESET + Edit & Tombstone"]
            WsClient["WSS Client (tokio-tungstenite + rustls)\nprost + zstd + Adaptive Heartbeat\nBackoff + Full Jitter +-30%\nACK Batcher 50-150ms"]
        end
        MediaMod["media/\nImage Bomb Guard (Upload & Download:\nẢnh <= 8192x8192, Thumb <= 1024x1024)\nreqwest HTTP/2 Stream <= 64KB"]
        CallFsm["call_fsm/\n1-1 P2P Glare + Trickle ICE\nAudio-First Fallback Policy\nMake-Before-Break P2P -> SFU"]
        Secrets["secrets/ (SecretStore Trait)\nDesktop: keyring + Zeroize\nMobile: SecureStorage Callback"]
    end

    subgraph NativeOS["Native OS Bridges (5 Hệ Điều Hành)"]
        IOS["iOS Swift\nPushKit Unconditional Report-Then-End\nCallKit + AVAudioSession\n(GĐ4: NSE Encrypted Spool Files)"]
        Android["Android Kotlin\nAndroid 14+ FGS Types + ConnectionService\ncanUseFullScreenIntent() + FCM"]
        DesktopOS["Desktop Native Helpers\nLinux Wayland xdg-activation + D-Bus\nmacOS TCC Preflight | Windows WGC DPI v2"]
    end

    SQLiteFile[("SQLite Private Sandbox\nchat_core.db + -wal + -shm\n(CẤM iOS NSE mở ghi chung)")]

    Screens <--> Riverpod
    Screens <--> Router
    Screens --> WebRTC
    Riverpod <--> FRB
    WebRTC <-->|"SDP / ICE / Policy (JSON gọn)"| Riverpod

    FRB <--> ApiFacet
    ApiFacet --> Writer
    ApiFacet --> ReaderPool
    ApiFacet --> Outbox
    ApiFacet --> SyncClient
    ApiFacet --> MediaMod
    ApiFacet --> CallFsm
    ApiFacet --> Secrets

    Outbox --> Writer
    Outbox --> WsClient
    SyncClient --> Writer
    SyncClient --> WsClient
    CallFsm --> WsClient

    Writer --> DbFac
    ReaderPool --> DbFac
    DbFac --> FtsVi
    DbFac --> SQLiteFile

    IOS <-->|"MethodChannel / EventChannel"| Riverpod
    Android <-->|"MethodChannel / EventChannel"| Riverpod
    DesktopOS <-->|"MethodChannel / Platform"| Riverpod
```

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

---

## 4. Cấu Trúc Monorepo Chuẩn & Quy Tắc Phụ Thuộc Một Chiều

### 4.1. Cấu Trúc Thư Mục Mã Nguồn (Directory Layout)

Khớp chặt với [tech-stack-decision.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/tech-stack-decision.md) §5 và bổ sung `server/common/` cùng `scripts/` để tách ranh giới sở hữu sạch tuyệt đối cho nhiều Developer Subagents lập trình song song ở Chặng 3:

```text
chat_videocall/
├── .editorconfig                         # Chuẩn định dạng đa ngôn ngữ
├── rustfmt.toml                          # Rust Edition 2024 formatting (100% stable)
├── clippy.toml                           # Clippy thresholds & disallowed-methods
├── analysis_options.yaml                 # Dart/Flutter strict analyzer rules
├── Cargo.toml                            # Rust Workspace Root ([workspace.lints], [workspace.dependencies], [profile.release])
├── Cargo.lock
│
├── proto/                                # Crate `chat-proto`: Single Source of Truth cho Wire Contract
│   ├── Cargo.toml
│   ├── build.rs                          # prost-build biên dịch .proto -> Rust structs
│   └── v1/
│       ├── common.proto                  # ErrorCode (17 mã), enums, MediaMetadata
│       ├── wire.proto                    # WireEnvelope (zstd), ClientHello/ServerHello, Draining, ForceLogout
│       ├── messaging.proto               # Batched SyncWatermarks, Send/Edit/Revoke, Tombstones, BatchReadAck
│       └── signaling.proto               # 1-1 P2P Call Signaling + GĐ3 SFU Control
│
├── server/
│   ├── migrations/                       # SQLx PostgreSQL 18 migrations (YYYYMMDDHHMMSS_desc.sql)
│   ├── common/                           # Crate `chat-common`: Primitives dùng chung backend (không phụ thuộc Axum/DB logic)
│   │   └── src/
│   │       ├── error.rs                  # AppError + ErrorCode (khớp coding-standards.md §4)
│   │       ├── config.rs                 # StaticConfig & RuntimeConfig (ArcSwap reload qua SIGHUP)
│   │       ├── security.rs               # Redacted<T> (Zeroize + Zero-PII Debug), Ed25519 JWT validator
│   │       ├── storage.rs                # Trait ObjectStorage + S3PresignedStorage (rusty-s3) + LocalFsStorage
│   │       └── clock.rs                  # Trait Clock (tiêm được cho unit test TTL/backoff tức thì)
│   ├── sync-engine/                      # Crate `chat-sync-engine`: Miền Đồng Bộ & Lưu Trữ Tin Nhắn
│   │   └── src/
│   │       ├── broker.rs                 # Trait MessageBroker (InProcessBroker GĐ1-3 | NatsBroker GĐ4)
│   │       ├── seq_allocator.rs          # Idempotency (message_idempotency) + FOR UPDATE seq_id
│   │       ├── watermark.rs              # Batched Watermark Sync + SYNC_GAP_EXPIRED + TIMELINE_EPOCH_RESET
│   │       ├── tombstone.rs              # Edit/Revoke + message_tombstones (90-180d)
│   │       └── ttl_gc.rs                 # Daily Partition Pre-create / DETACH CONCURRENTLY / DROP + Orphan Media GC
│   ├── gateway/                          # Crate `chat-gateway`: Binary máy chủ chính (Modular Monolith)
│   │   └── src/
│   │       ├── main.rs                   # Bootstrap, SIGHUP, SIGTERM Graceful Shutdown
│   │       ├── middleware/               # PROXY Real-IP, governor GCRA, Ed25519 JWT + moka revoked_sessions
│   │       ├── routes/                   # REST handlers: auth, devices, users, blocks, reports, invites, conversations, media, calls, probes
│   │       ├── ws/                       # WS Hub, Byte-Budgeted Queue (64-128KB), GlobalCap, Frame codec (zstd)
│   │       ├── signaling/                # 1-1 Call Glare FSM, TURN HMAC generator, SFU Join Token signer
│   │       ├── push/                     # APNs/PushKit + FCM HTTP/2 Client bọc Circuit Breaker
│   │       └── admin_socket.rs           # Unix Socket /run/chat-server/admin.sock (mode 0660)
│   ├── sfu-node/                         # Crate `chat-sfu-node` (GĐ3, VPS 4 GB): mediasoup-rs controller
│   │   └── src/
│   │       ├── worker_pool.rs            # 1-2 C++ workers pinned cores, CPU <= 70% guard
│   │       ├── room_manager.rs           # Room lifecycle (max 16 peers), empty cleanup 60s
│   │       └── media_router.rs           # VP9 SVC, Viewport pause/resume, AudioLevelObserver, CallJoinToken verify
│   └── admin-cli/                        # Crate `chat-admin-cli`: Công cụ CLI vận hành cục bộ (clap)
│       └── src/main.rs                   # stats, kick-user, revoke-device, reset-password-token, reload-config
│
├── core-sdk/                             # Crate `core-sdk`: Shared Rust Client Library (5 OS)
│   ├── Cargo.toml                        # Features: default (bundled SQLite) | encrypted-db (GĐ4 SQLCipher)
│   └── src/
│       ├── api/                          # Điểm vào FRB v2 duy nhất (#[frb] functions & CoreEvent DTOs)
│       ├── storage/
│       │   ├── factory.rs                # DbConnectionFactory (WAL, PRAGMAs, sẵn PRAGMA key GĐ4)
│       │   ├── writer.rs                 # Dedicated Single-Writer OS Thread + bounded mpsc + wal_checkpoint
│       │   ├── reader.rs                 # SqliteReadOnlyPool nội bộ (Semaphore + Mutex<Vec<Connection>> + spawn_blocking)
│       │   ├── fts_vi.rs                 # Module duy nhất được #[allow(unsafe_code)]: FTS5 tokenizer vi_norm
│       │   └── migrations.rs             # SQLite PRAGMA user_version migrations
│       ├── transport/                    # tokio-tungstenite rustls, zstd framer, Adaptive Heartbeat, Backoff+Jitter
│       ├── sync/                         # Outbox dispatcher, Batched Watermark Sync, Gap-fill, Edit & Tombstone purger
│       ├── media/                        # Image Bomb Guard 2 đầu (Upload/Download: <=8192px ảnh, <=1024px thumb), reqwest HTTP/2 stream
│       ├── call_fsm/                     # 1-1 P2P Glare, Trickle ICE, Audio-First Fallback, P2P->SFU Make-Before-Break
│       └── secrets/                      # SecretStore trait (Desktop keyring + Mobile bridge + Zeroize)
│
├── client/                               # Flutter 3.50 Application (5 Hệ Điều Hành)
│   ├── pubspec.yaml
│   ├── lib/
│   │   ├── main.dart
│   │   ├── core/                         # Router (go_router), Theme, Localization (user_hint_key), Platform Bridges
│   │   ├── src/rust/                     # MÃ TỰ SINH bởi flutter_rust_bridge_codegen (Cấm sửa tay!)
│   │   └── features/
│   │       ├── auth/                     # Login, Register, Change/Reset Password, Devices
│   │       ├── chat/                     # Conversation List, Chat Room, Outbox Status, FTS5 Search, Media Viewer
│   │       ├── call/                     # 1-1 & Group Call UI, flutter_webrtc Native Texture, Audio-First Banner
│   │       ├── contacts/                 # Profile, Username Search, Invites, Block/Report, Delete Account
│   │       └── settings/                 # Notification Health Wizard (Android 14+), Diagnostics Export
│   ├── ios/                              # Native Swift PushKit/CallKit ("Unconditional Report-Then-End") + GĐ4 NSE Spool
│   ├── android/                          # Native Kotlin Android 14+ FGS Types, ConnectionService, FSI check, FCM
│   ├── linux/                            # Wayland xdg-activation, org.freedesktop.Notifications, .deb & AppImage recipes
│   ├── macos/                            # TCC CGPreflightScreenCaptureAccess, Hardened Runtime entitlements
│   ├── windows/                          # Per-Monitor DPI v2 manifest, WGC config, InnoSetup/MSI Firewall rules
│   └── test/                             # Riverpod ProviderContainer & Widget tests (mocktail)
│
├── deploy/
│   ├── docker-compose.yml                # Local Dev/CI: PostgreSQL 18.7 + MinIO (S3/R2 local) + coturn + Nginx
│   ├── nginx/                            # nginx.conf (L4 stream ssl_preread :443 + L7 HTTP/2 WSS + chặn /metrics)
│   ├── coturn/                           # turnserver.conf (HMAC secret, max-bps, denied-peer-ip RFC1918)
│   ├── systemd/                          # chat-gateway.service (LimitNOFILE=65535, Restart, SIGHUP reload)
│   └── backup/                           # backup-persistent.sh & restore-with-epoch-bump.sh (test hàng tuần)
│
└── scripts/                              # Công cụ kiểm định tự động CI & Ops
    ├── check-dependency-policy.sh        # Cấm sqflite/drift/dio/http/get/aws-sdk-s3/unbounded_channel
    ├── ci-cross-compile-5os.sh           # Kiểm tra cargo check core-sdk trên đủ 5 target OS từ GĐ1a
    ├── synthetic-probe.sh                # Canary login + STUN/TURN 3478 & TLS SNI 443 mỗi 5 phút
    └── load-test/                        # Kịch bản benchmark VPS 2GB (2k WS) & 4GB (5k WS + SFU)
```

### 4.2. Quy Tắc Phụ Thuộc Một Chiều (Acyclic Dependency Graph)

```mermaid
flowchart LR
    Proto["proto\n(chat-proto)"]
    Common["server/common\n(chat-common)"]
    Sync["server/sync-engine\n(chat-sync-engine)"]
    SFU["server/sfu-node\n(chat-sfu-node)"]
    Gateway["server/gateway\n(chat-gateway)"]
    AdminCLI["server/admin-cli\n(chat-admin-cli)"]
    CoreSDK["core-sdk\n(Shared Rust Core)"]
    Flutter["client/lib\n(Flutter UI)"]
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
    Flutter -->|"FRB v2 Control Plane"| CoreSDK
    Flutter <-->|"MethodChannel / Platform"| Native
```

**5 Bất biến Kiến trúc Cấm Vi phạm (Enforced bởi CI & Cargo Workspace)**:
1. **Không phụ thuộc vòng (Zero Cycles)**: `chat-sync-engine` và `chat-sfu-node` tuyệt đối không phụ thuộc vào `chat-gateway`; `chat-common` chỉ phụ thuộc `chat-proto`.
2. **Tách biệt Server ↔ Client**: `core-sdk` **chỉ** dùng chung crate `chat-proto` với backend, tuyệt đối không phụ thuộc bất kỳ crate nào trong `server/`.
3. **Ranh giới Dart ↔ Rust (`A2`, `A4`)**: `client/lib/` **cấm tuyệt đối** import thư viện DB (`sqflite`, `drift`, `hive`, `isar`) hoặc HTTP/WS (`dio`, `http`, `web_socket_channel`); 100% lưu trữ & mạng đi qua `core-sdk`.
4. **Ranh giới Control Plane ↔ Media Plane**: `flutter_rust_bridge` v2 chỉ truyền lệnh điều khiển, DTO nhẹ và `file_path`; toàn bộ luồng camera/mic/screen video chạy trực tiếp qua `flutter_webrtc` Native Texture.
5. **Cô lập Tiến trình iOS NSE (`BLK-02`)**: Mã Swift trong `ios/NotificationService` (GĐ4) bị cấm tuyệt đối liên kết hoặc mở file SQLite WAL trong private sandbox của Main App; chỉ được ghi *append-only encrypted spool files* trong App Group.

---

## 5. Tổng Hợp Cơ Chế Đảm Bảo Production-Readiness

| Chiều Độ Tin Cậy | Cơ Chế Kiến Trúc Khóa Cứng | Thông Số / Ngưỡng Bắt Buộc | Truy Vết |
| :--- | :--- | :--- | :--- |
| **Idempotency & Concurrency** | Client Outbox `UUIDv7` + Server `message_idempotency` (chống trùng xuyên ranh giới nửa đêm partition) + `conversations FOR UPDATE` tuần tự hóa `seq_id` theo từng phòng. | 0% mất tin sau ACK; 0 trùng tin; 0 hổng `seq_id`. | `US-009`, `US-016` |
| **Backpressure & OOM Defense** | Byte-Budgeted WS Queue mỗi kết nối + `GlobalWsSendBufferBytes` nguyên tử + Argon2id `Semaphore` + `reqwest`/`axum` streaming ≤ 64 KB/stream + giới hạn giải nén `zstd` ≤ 1 MiB/frame. | `64–128 KB/conn`; Global Cap `≤ 128 MB` (2 GB) / `≤ 256 MB` (4 GB); Argon2id `32 MB × 2` (2 GB) / `3–4` (4 GB). | `US-034`, `US-039`, `US-040` |
| **Security & Zero Blind-Window** | TLS 1.3 + Ed25519 JWT (15m, khóa `EdDSA`) + Rotating Refresh Token (Reuse Detection) + `moka` `revoked_sessions` (TTL 15m, reload từ `revoked_device_events` khi restart) trên **MỌI HTTP REST & WSS**. | Chặn thu hồi tức thì cả HTTP & WS (0 phút cửa sổ mù); `FORCE_LOGOUT` ≤ 3s; `ALLOW_PUBLIC_SIGNUP` + `user_blocks` từ `GĐ1b`. | `US-001`..`US-003`, `US-006`, `ADR-004` |
| **Media Security & Disk Budget** | Presigned URL S3/R2 trực tiếp (`G1-D2`) + **Atomic Quota Reservation** tại `/presign-upload`; Client kiểm tra `image_dimensions()` ở cả Upload & Download (`≤ 8192×8192` ảnh, `≤ 1024×1024` thumb); Server kiểm tra `HEAD` + `Range 8 KB` Magic Bytes (`infer`) cho cả main & thumbnail; `nosniff` tại R2/MinIO Bucket Rule & `LocalFsStorage` stream. | ≤ 25 MB/tệp; ≤ 100 MB/ngày/user; `LocalFsStorage` fallback trần ≤ 40–50% SSD & Early Eviction > 75%. | `US-012`, `US-035`, `US-038` |
| **Fault Isolation & Graceful Degradation** | Circuit Breaker riêng cho APNs/FCM & S3/R2; Timeout cứng (Connect ≤ 5s, Read ≤ 10s); Audio-first Fallback khi gọi video mạng yếu; `SERVER_DRAINING` có jitter khi shutdown. | Video → Audio khi `< 150 kbps` hoặc `loss > 8%` trong 5s; Graceful Shutdown grace period 15–30s. | `US-019`, `US-039`, `US-040` |
| **Observability & Lean Ops** | `tracing` JSON Zero-PII (`Redacted<T>`, xoay vòng ≤ 500 MB) + `/metrics` OpenMetrics chỉ nội bộ (`127.0.0.1:9091`) + `/healthz` + `/readyz` + `SIGHUP` `ArcSwap` + `admin-cli` Unix Socket + Synthetic Probe 5m. | Observability ≤ 80 MB RAM (2 GB) / ≤ 150 MB (4 GB); Audit Log bất biến 90–180 ngày; Backup + Weekly Restore Drill tăng `timeline_epoch`. | `US-036`, `US-041`, `US-042` |
