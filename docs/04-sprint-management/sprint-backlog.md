# Kế Hoạch Sprint Tổng Thể & Phân Rã Gói Công Việc (`sprint-backlog.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (5 OS)
- **Chặng**: Chặng 2 — Tech Stack, Kiến trúc, Contracts & Kế hoạch Sprint
- **Vai trò sở hữu**: `agile-scrum-master` (Scrum Master & Technical Orchestrator)
- **Cập nhật lần cuối**: 2026-11-21
- **Tài liệu đầu vào bắt buộc**:
  - [agile-state.md](file:///D:/Project/Idea/chat_videocall/docs/04-sprint-management/agile-state.md) (`A1`–`A4`, `G1-D1`..`G1-D4`)
  - [project-charter.md](file:///D:/Project/Idea/chat_videocall/docs/01-discovery/project-charter.md)
  - [product-backlog.md](file:///D:/Project/Idea/chat_videocall/docs/02-product-planning/product-backlog.md) (9 Epics, 45 Stories, 258 SP)
  - [tech-stack-decision.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/tech-stack-decision.md)
  - [architecture-decision-record.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/architecture-decision-record.md) (`ADR-001`..`ADR-008`)
  - [coding-standards.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/coding-standards.md)
  - [system-architecture.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/system-architecture.md)
  - [database-design.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/database-design.md)
  - [api-design.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/api-design.md)

---

## 1. Chiến Lược Điều Phối & Quy Tắc Thực Thi Đa Tác Tử (Swarm Execution Policy)

1. **Phân tầng phần cứng trung thực & Bàn giao tăng dần (`A1`, `G1-D1`)**:
   - **GĐ1 (`GĐ1a` → `GĐ1b`) & GĐ2**: Vận hành hoàn chỉnh trên **1 VPS 2 GB RAM / 2 vCPU** (Peak RSS ≤ 1.400 MB / 68,4%), sử dụng **S3/Cloudflare R2 Presigned URL** qua trait `ObjectStorage` ngay từ `GĐ1b` (`G1-D2`).
   - **GĐ3**: Nâng lên **1 VPS 4 GB RAM / 2–4 vCPU** (Peak RSS ≤ 3.000 MB / 73,2%) khi kích hoạt `mediasoup-rs` SFU.
   - **GĐ4**: Mở rộng ngang thành cụm Stateless Gateway + NATS JetStream + Sharding/Replicas + Multi-Region SFU/TURN (100.000+ người dùng), bật SQLCipher (`encrypted-db`) và E2EE.
2. **Bảo vệ chống quấy rối sớm theo `G1-D3`**:
   - Bảng `user_blocks` cùng bộ API `GET/POST/DELETE /api/v1/users/blocks` và đồng bộ `UserBlockSyncEvent` (phần chặn người dùng của `US-006`) được đưa vào triển khai ngay từ **`GĐ1b`** để an toàn khi bật `ALLOW_PUBLIC_SIGNUP=true`.
   - Phần **Report Abuse (Apple Guideline 1.2)**, **In-App Account Deletion (Apple 5.1.1(v) & Google Play)** và chặn PushKit/FCM cuộc gọi đến từ người bị chặn sẽ hoàn thiện trọn vẹn `US-006` ở **`GĐ2`** *(Story Points của `US-006` = 5 SP chỉ hạch toán 1 lần tại `GĐ2` để tổng Backlog khớp tuyệt đối 45 Stories / 258 SP)*.
3. **Kỷ luật phân tách tệp 0% xung đột (Zero File-Collision Rule trên `workspace: "share"`)**:
   - **Wave 0** chạy tuần tự khóa cứng toàn bộ hợp đồng & file dùng chung gốc (`Cargo.toml`, `Cargo.lock`, `proto/`, `server/common/`, `server/migrations/`, `client/pubspec.yaml`, `scripts/`).
   - **Wave 1 & Wave 2** chạy song song nhiều worker trên `workspace: "share"` với danh sách thư mục/tệp **tách rời 100%** — tuyệt đối không có 2 worker cùng Wave sửa `Cargo.toml`, `client/pubspec.yaml`, `server/gateway/src/main.rs`, `server/gateway/src/routes/mod.rs`, hay `core-sdk/src/api/mod.rs`.
   - **Wave 3** thực hiện đấu nối Entrypoint (`main.rs`, `routes/mod.rs`, `core-sdk/src/api/mod.rs`, `flutter_rust_bridge_codegen`, `.sqlx/`), tách đôi sạch giữa Server (`WP-09`) và Client (`WP-10`).
   - **Wave 4** thực hiện kiểm định độc lập (`agile-qa`) và phản biện Gate 3 (`agile-critic`).
4. **Phân tầng Model thực thi (Cost-Performance Routing & Tách biệt Độc lập QA)**:
   - **`agile-developer` Lõi (`gemini-4-neon-high`)**: Phụ trách các gói hạ tầng lõi, concurrency, bộ nhớ, bảo mật giao thức và FFI/C-FFI (`WP-00`, `WP-01`, `WP-03`, `WP-04`, `WP-06`, `WP-07`, `WP-09`, `WP-10`).
   - **`agile-developer` Chuẩn (`gemini-4-hydrogen-high`)**: Phụ trách các CRUD/REST routes chuẩn, Admin CLI và màn hình Flutter UI/Widget tests (`WP-02`, `WP-08`).
   - **`agile-devops` (`gemini-4-hydrogen-high`)**: Phụ trách Docker Compose, Nginx L4 SNI, Systemd, Backup/Restore scripts & Load-test harness (`WP-05`).
   - **`agile-qa` (`gemini-4-carbon-medium`, dự phòng `gemini-4-argon-high`)**: Tách biệt hoàn toàn họ model khỏi nhánh viết code (`neon`/`hydrogen`) theo chuẩn `agile-orchestrator`; phụ trách kiểm định tích hợp độc lập, stress test `SQLITE_BUSY = 0`, bảo mật, Peak RSS & CI 5 OS (`WP-11`).
   - **`agile-critic` (`gemini-4-carbon-high`)**: Phụ trách phản biện độc lập cuối chặng trước Gate 3 (`WP-12`).

---

## 2. Kế Hoạch Sprint Tổng Thể Cho Cả 4 Giai Đoạn (Master Sprint Plan — 45/45 Stories, 258/258 SP)

### 2.1. Tổng Quan Chuỗi 8 Sprint Tuần Tự (`GĐ1a` → `GĐ1b` → `GĐ2` → `GĐ3` → `GĐ4`)

| Sprint | Giai đoạn / Mốc | Hạ tầng Đích | Mục tiêu Cốt lõi (Sprint Goal) | Danh sách User Stories | Số Stories | Tổng SP | Cổng Kiểm duyệt |
| :---: | :---: | :---: | :--- | :--- | :---: | :---: | :--- |
| **Sprint 1** | **`GĐ1a` (Đợt 1)** | 1 VPS 2 GB | Dựng nền tảng Monorepo, `chat-proto`, `core-sdk` SQLite WAL + FTS5 `vi_norm` (`đ/Đ ↔ d`), Auth Ed25519 + `revoked_sessions`, Argon2id Semaphore, Zero-PII Logs, Chat 1-1 Optimistic UI & Offline Outbox, CI cross-compile 5 OS. | `US-001`(5), `US-002`(3), `US-003`(3), `US-005`(3), `US-007`(5), `US-008`(5), `US-009`(5), `US-015`(5), `US-016`(5), `US-034`(3), `US-036`(5) | **11** | **49** | Demo nội bộ Mốc 1a-1 |
| **Sprint 2** | **`GĐ1a` (Đợt 2)** | 1 VPS 2 GB | Hoàn tất Batched Watermark Delta Sync, `SYNC_GAP_EXPIRED` chống báo động giả, `TIMELINE_EPOCH_RESET`, Rate Limit GCRA, Daily Partition TTL GC (< 50 ms), Slow-Consumer Cap + Circuit Breaker, Graceful Shutdown, `/metrics` ≤ 80 MB, Admin CLI/`SIGHUP` & Backup Restore Drill. | `US-013`(5), `US-014`(5), `US-035`(5), `US-038`(5), `US-039`(5), `US-040`(5), `US-041`(3), `US-042`(5) | **8** | **36** | Chốt Mốc **`GĐ1a`** (19 US / 85 SP) |
| **Sprint 3** | **`GĐ1b`** | 1 VPS 2 GB | Bổ sung Chat nhóm RBAC (`OWNER`/`ADMIN`/`MEMBER`), Fanout nhóm ≤ 50 online & Self-Echo, Edit/Revoke kèm Revocation Tombstone (90–180 ngày) + xóa FTS5, Media ≤ 25 MB qua **S3/R2 Presigned URL** (`G1-D2`) chống Image Bomb, và **nền tảng `user_blocks`** (`G1-D3`, slice của `US-006`). Kiểm định QA + Critic toàn GĐ1. | `US-004`(5), `US-010`(3), `US-011`(5), `US-012`(5) *(+ `user_blocks` foundation của `US-006`)* | **4** | **18** | **Gate 3 — GĐ1** (23 US / 103 SP) |
| **Sprint 4** | **`GĐ2` (Đợt 1)** | 1 VPS 2 GB | Triển khai Báo hiệu cuộc gọi 1-1 P2P (Glare + Multi-device ring suppression), `coturn` STUN/TURN UDP/TCP 3478 & **TURN-TLS 443 L4 SNI**, Opus DTX/FEC/RED, Video 1-1 thích ứng + Audio-first Fallback, ICE Restart; hoàn thiện **Store Safety (`US-006`)**: Report Abuse, In-App Account Deletion & chặn Push cuộc gọi từ `user_blocks`. | `US-006`(5), `US-017`(5), `US-018`(8), `US-019`(8), `US-020`(5), `US-037`(5) | **6** | **36** | Demo nội bộ P2P Call |
| **Sprint 5** | **`GĐ2` (Đợt 2)** | 1 VPS 2 GB | Tích hợp sâu vòng đời 5 OS: iOS Native Swift PushKit (*Unconditional Report-Then-End*) → CallKit, Android 14+ FGS Types + `ConnectionService` + `canUseFullScreenIntent()` + FCM, Desktop Notifications + Linux Wayland `xdg-activation`, Adaptive Heartbeat & đo pin CI/24h. | `US-021`(8), `US-022`(8), `US-023`(5), `US-024`(5) | **4** | **26** | **Gate 3 — GĐ2** (10 US / 62 SP) |
| **Sprint 6** | **`GĐ3`** | **1 VPS 4 GB** | Nâng hạ tầng VPS 4 GB; tích hợp `mediasoup-rs` SFU không giải mã (3–16 người, `CallJoinToken` ≤ 5m), chuyển mạch Make-Before-Break P2P → SFU, VP9/AV1 SVC + Viewport-aware Subscription, Chia sẻ màn hình 5 OS (Windows WGC DPI v2, macOS TCC, Ubuntu Wayland PipeWire/X11, Android 14+ `mediaProjection`). | `US-025`(8), `US-026`(8), `US-027`(8), `US-028`(8), `US-029`(8) | **5** | **40** | **Gate 3 — GĐ3** (5 US / 40 SP) |
| **Sprint 7** | **`GĐ4` (Đợt 1)** | Cụm / 5 OS CI | Đóng gói & ký số bộ cài chuẩn 5 OS (`.msi`/`.exe`, `.dmg` Notarized, `.deb`, `AppImage` ≤ 75 MB không xung đột PipeWire, `.apk`/`.aab` split-ABI, `.ipa`), kích hoạt SQLCipher (`encrypted-db` + encrypt-in-place migration), đồng bộ lịch sử vượt TTL qua LAN/QR, và E2EE Signal/SFrame + iOS NSE encrypted spool files. | `US-030`(8), `US-031`(5), `US-032`(8), `US-033`(8) | **4** | **29** | Release Candidate 5 OS |
| **Sprint 8** | **`GĐ4` (Đợt 2)** | Cluster 100k+ | Tách cụm Stateless Gateway Nodes + NATS JetStream (`MessageBroker` trait) + Request Coalescing + Remote Client Telemetry tách rời, Storage Sharding/Read Replicas (`RPO ≤ 15m`) + Multi-Region SFU/TURN Geo-routing, và QUIC/WebTransport + Smart Heartbeat. | `US-043`(8), `US-044`(8), `US-045`(8) | **3** | **24** | **Gate 3 — GĐ4** (7 US / 53 SP) |

### 2.2. Bảng Đối Soát Toàn Vẹn 45/45 User Stories (`US-001`..`US-045` = 258 SP)

| Epic | Danh sách Stories ánh xạ | Sprint thực thi | Tổng Stories | Tổng SP | Khớp `product-backlog.md` |
| :--- | :--- | :--- | :---: | :---: | :---: |
| **`EP-01`** | `US-001`(5), `US-002`(3), `US-003`(3), `US-004`(5), `US-005`(3), `US-006`(5) | S1 (`001,002,003,005`), S3 (`004` + `user_blocks`), S4 (`006` hoàn thiện) | 6 | 24 | 100% |
| **`EP-02`** | `US-007`(5), `US-008`(5), `US-009`(5), `US-010`(3), `US-011`(5), `US-012`(5), `US-013`(5), `US-014`(5), `US-015`(5), `US-016`(5) | S1 (`007,008,009,015,016`), S2 (`013,014`), S3 (`010,011,012`) | 10 | 48 | 100% |
| **`EP-03`** | `US-017`(5), `US-018`(8), `US-019`(8), `US-020`(5) | S4 (`017..020`) | 4 | 26 | 100% |
| **`EP-04`** | `US-021`(8), `US-022`(8), `US-023`(5), `US-024`(5) | S5 (`021..024`) | 4 | 26 | 100% |
| **`EP-05`** | `US-025`(8), `US-026`(8), `US-027`(8), `US-028`(8), `US-029`(8) | S6 (`025..029`) | 5 | 40 | 100% |
| **`EP-06`** | `US-030`(8), `US-031`(5), `US-032`(8), `US-033`(8) | S7 (`030..033`) | 4 | 29 | 100% |
| **`EP-07`** | `US-034`(3), `US-035`(5), `US-036`(5), `US-037`(5) | S1 (`034,036`), S2 (`035`), S4 (`037`) | 4 | 18 | 100% |
| **`EP-08`** | `US-038`(5), `US-039`(5), `US-040`(5), `US-041`(3), `US-042`(5) | S2 (`038..042`) | 5 | 23 | 100% |
| **`EP-09`** | `US-043`(8), `US-044`(8), `US-045`(8) | S8 (`043..045`) | 3 | 24 | 100% |
| **TỔNG CỘNG** | **`US-001` .. `US-045` (không trùng, không sót)** | **Sprint 1 .. Sprint 8** | **45** | **258** | **KHỚP 100%** |

---

## 3. Sơ Đồ Phụ Thuộc & Phân Đợt Thực Thi Song Song Giai Đoạn 1 (Wave Execution DAG)

Toàn bộ **Giai đoạn 1 (`GĐ1a` + `GĐ1b`: Sprint 1–3, 23 Stories — 103 SP + nền tảng `user_blocks` theo `G1-D3`)** được phân rã thành **5 Đợt (Wave 0 → Wave 4)** gồm **13 Work Packages (`WP-00`..`WP-12`)**:

```mermaid
flowchart TB
    subgraph W0["Wave 0 — Foundation Contract & Scaffold (Tuần tự — Khóa file gốc)"]
        WP00["WP-00: Workspace Cargo.toml, chat-proto, server/common,\nserver/migrations, client/ 5-OS scaffold & CI scripts\n(agile-developer lõi: gemini-4-neon-high)"]
    end

    subgraph W1["Wave 1 — Core Engine & Ops Parallel Build (5 Workers trên workspace: share — 0% Collision)"]
        WP01["WP-01: server/sync-engine\nSeqAlloc, Watermark, TTL GC\n(dev lõi: neon-high)"]
        WP02["WP-02: server/gateway Auth/Devices/\nUsers/Probes + admin-cli\n(dev chuẩn: hydrogen-high)"]
        WP03["WP-03: server/gateway WS Hub,\nBackpressure & CircuitBreaker\n(dev lõi: neon-high)"]
        WP04["WP-04: core-sdk SQLite WAL,\nFTS5 vi_norm & Secrets\n(dev lõi: neon-high)"]
        WP05["WP-05: deploy/ Docker PG18+MinIO,\nNginx L4, Systemd & Backup\n(agile-devops: hydrogen-high)"]
    end

    subgraph W2["Wave 2 — GĐ1b Domain, Core-SDK Sync/Media & Flutter UI (3 Workers trên workspace: share — 0% Collision)"]
        WP06["WP-06: GĐ1b Server Modules\nGroup RBAC, user_blocks, Tombstone,\nS3/R2 Presigned Media\n(dev lõi: neon-high)"]
        WP07["WP-07: core-sdk Transport,\nOutbox, Sync & Media Stream\n(Image Bomb Guard)\n(dev lõi: neon-high)"]
        WP08["WP-08: Flutter UI Features\nAuth, Chat, Group, FTS5, Media,\nBlocks & Widget Tests\n(dev chuẩn: hydrogen-high)"]
    end

    subgraph W3["Wave 3 — Entrypoint Wiring & FRB Codegen (2 Workers tách Server/Client — 0% Collision)"]
        WP09["WP-09: Server Monolith Wiring\nmain.rs, routes/mod.rs, Drain,\n.sqlx offline cache\n(dev lõi: neon-high)"]
        WP10["WP-10: core-sdk FRB v2 Facade,\nCodegen & 5-OS Compile Check\n(dev lõi: neon-high)"]
    end

    subgraph W4["Wave 4 — Independent Verification & Gate 3 Review (Tuần tự)"]
        WP11["WP-11: QA Integration (PG18+MinIO),\nSQLITE_BUSY=0, Security & VPS 2GB Load\n(agile-qa: carbon-medium / argon-high)"]
        WP12["WP-12: Independent Critique & Gate 3 Audit\n(agile-critic: carbon-high)"]
    end

    WP00 --> WP01
    WP00 --> WP02
    WP00 --> WP03
    WP00 --> WP04
    WP00 --> WP05

    WP01 --> WP06
    WP02 --> WP06
    WP04 --> WP07
    WP00 --> WP08

    WP01 --> WP09
    WP02 --> WP09
    WP03 --> WP09
    WP06 --> WP09

    WP04 --> WP10
    WP07 --> WP10
    WP08 --> WP10

    WP05 --> WP11
    WP09 --> WP11
    WP10 --> WP11
    WP11 --> WP12
```

---

## 4. Chi Tiết Các Gói Công Việc Thực Thi Giai Đoạn 1 (`WP-00` .. `WP-12`)

> **Quy tắc chung cho mọi `WP-xx`**:
> - Mọi Rust crate kế thừa `[workspace.lints]` từ root `Cargo.toml` (Zero-Panic: `unwrap_used = "deny"`, `expect_used = "deny"`, `unsafe_code = "deny"` trừ đúng `core-sdk/src/storage/fts_vi.rs`).
> - Không worker nào được thêm dependency ngoài [tech-stack-decision.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/tech-stack-decision.md) §3–§4.
> - Mọi lệnh kiểm chứng dưới đây khớp 100% với [coding-standards.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/coding-standards.md) §8.

---

### Wave 0 — Foundation Contract & Workspace Scaffold *(Chạy tuần tự trước khi phân nhánh)*

#### `WP-00`: Khởi Tạo Rust Workspace (MSRV `1.94.0`), Protobuf Contract (`chat-proto`), `server/common`, PostgreSQL 18 Migrations, Pre-Wired Module Stubs, Khung Flutter 5 OS & CI Guard Scripts
- **Vai trò & Model thực thi**: `agile-developer` (Lõi) — **`gemini-4-neon-high`** | **Workspace**: `inherit`
- **User Stories & SP liên quan**: Nền tảng hợp đồng cho toàn bộ GĐ1 — đóng góp trực tiếp cho `US-007` (khung workspace + CI 5 OS), `US-008` (scaffold `core-sdk`), `US-036` (Zero-PII `Redacted<T>`), `US-038` (PostgreSQL 18 Partitioning DDL) *(SP chính thức hạch toán ở các WP tính năng Wave 1–3; tổng phạm vi GĐ1 = 23 US / 103 SP)*.
- **File / Thư mục độc quyền được tạo / sửa**:
  - `Cargo.toml`, `Cargo.lock` *(khai báo workspace members, **`rust-version = "1.94.0"`** khớp `sqlx 0.9.1` & `clippy.toml`, `[workspace.lints]`, `[workspace.dependencies]` đúng phiên bản pin — **KHÔNG kéo `r2d2`/`r2d2_sqlite`**, `[profile.release]` tinh gọn)*; xác minh `.gitattributes` (`eol=lf` cho `*.sh`, `*.sql`, `Dockerfile*`) có hiệu lực tại gốc repo
  - `proto/**` (`proto/Cargo.toml`, `proto/build.rs`, `proto/src/lib.rs`, `proto/v1/common.proto`, `proto/v1/wire.proto`, `proto/v1/messaging.proto` gồm `last_tombstone_id`, `last_edit_cursor_ms`, `removed_conversation_ids`, `edited_messages`, `MessageItem.system_event`, `EditMessageRequest`/`RevokeMessageRequest` có `timeline_epoch` & `seq_id`, và `proto/v1/signaling.proto`)
  - `server/common/**` (`Cargo.toml`, `src/lib.rs`, `src/error.rs`, `src/config.rs`, `src/security.rs`, `src/storage.rs` — trait `ObjectStorage` + `S3PresignedStorage` qua `rusty-s3` chuẩn SigV4 + `LocalFsStorage`, `src/clock.rs`)
  - `server/migrations/**` (các file migration `YYYYMMDDHHMMSS_*.sql` cho đủ 3 tầng bảng trong `database-design.md` §1.4 bao gồm `user_blocks`, `conversations`, `conversation_members`, `messages` phân vùng theo ngày + `idx_messages_conv_edited`, `message_idempotency`, `message_tombstones` + `idx_message_tombstones_conv_id (conversation_id, id)`, `media_objects`, `user_media_quotas`, `revoked_device_events`, `audit_logs` phân vùng theo tháng)
  - Khóa cứng `Cargo.toml` của các crate con để Wave 1+ **không bao giờ phải sửa chung `Cargo.toml`**: `server/gateway/Cargo.toml`, `server/sync-engine/Cargo.toml`, `server/admin-cli/Cargo.toml`, `core-sdk/Cargo.toml` (kèm feature `encrypted-db` stub cho GĐ4, **0 phụ thuộc `r2d2`/`r2d2_sqlite`**)
  - **Pre-wired Empty Module Stubs (`BLK-G2-02`, `coding-standards.md` §3.1 #6)**: Khởi tạo sẵn `server/gateway/src/lib.rs`, `server/gateway/src/routes/mod.rs`, `server/sync-engine/src/lib.rs`, `core-sdk/src/lib.rs`, `core-sdk/src/{storage,secrets,transport,sync,media,api}/mod.rs` khai báo trước đầy đủ `pub mod ...;` trỏ tới các tệp `.rs` rỗng hợp lệ cho toàn bộ phân vùng của Wave 1 (`WP-01`..`WP-04`) và Wave 2 (`WP-06`..`WP-07`) để mọi worker Wave 1–2 giữ **0% xung đột tệp** mà vẫn chạy được `cargo clippy --all-targets -- -D warnings` và `cargo test --lib` thật 100%
  - Khung Flutter 5 OS & xác minh Toolchain SDK: `client/pubspec.yaml` *(khóa sẵn `flutter_riverpod`, `go_router`, `flutter_rust_bridge`, `flutter_secure_storage`, `flutter_local_notifications`, `connectivity_plus`, `mocktail`, `flutter_lints`)*, `client/lib/main.dart`, `client/lib/core/router.dart`, `client/lib/core/theme.dart`, `client/lib/core/l10n_keys.dart`, cấu hình 5 OS `client/{windows,macos,linux,android,ios}/`, và kiểm tra đường dẫn **Flutter `3.50.0` + `flutter_rust_bridge_codegen 2.13.0`** trên host (hoặc dựng `deploy/ci/Dockerfile.flutter-sdk` nếu host chưa có trong `PATH`, tuân thủ `analysis_options.yaml` mới có `deprecated_member_use: ignore`)
  - `scripts/check-dependency-policy.sh` *(quét `Cargo.toml`, `Cargo.lock`, `client/pubspec.yaml`, `client/lib/` cấm `sqflite`, `drift`, `dio`, `http`, `web_socket_channel`, `get`, `aws-sdk-s3`, `openssl`, `r2d2_sqlite`; kết hợp `clippy.toml` cấm AST-level `tokio::sync::mpsc::unbounded_channel`)*
  - `scripts/ci-cross-compile-5os.sh` *(chạy `cargo check -p core-sdk` cho 5 target OS theo `coding-standards.md` §8.2)*
- **Tài liệu / Contract đầu vào**:
  - `tech-stack-decision.md` §2–§5, `coding-standards.md` §1–§5 & §8, `clippy.toml`, `analysis_options.yaml`, `.gitattributes`, `system-architecture.md` §4, `database-design.md` §1, `api-design.md` §2 & §5.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy --workspace --all-targets --all-features -- -D warnings
  cargo test --workspace --lib
  bash scripts/check-dependency-policy.sh
  cd client && dart format --line-length=100 --output=none --set-exit-if-changed lib && flutter analyze --fatal-infos --fatal-warnings
  ```
  - **DoD**: Toàn bộ Workspace Rust (gồm Pre-wired Module Stubs) + `chat-proto` + `chat-common` + `client/` build & lint xanh 100% trên `rustc 1.94.1`; unit tests cho `AppError` (17 `ErrorCode`), `Redacted<T>` Zero-PII, `Ed25519` JWT (`EdDSA` only) và `S3PresignedStorage`/`LocalFsStorage` xanh; Flutter `3.50.0` & `flutter_rust_bridge_codegen 2.13.0` sẵn sàng thực thi (host hoặc CI container); `scripts/check-dependency-policy.sh` trả exit code `0`.

---

### Wave 1 — Core Engine & Ops Parallel Build *(5 Workers song song trên `workspace: "share"` — 0% File Collision)*

#### `WP-01`: Server Sync Engine (`chat-sync-engine`) — Idempotency, Batched Watermark Sync (Edit/Tombstone/Lateral) & Daily Partition TTL GC
- **Vai trò & Model thực thi**: `agile-developer` (Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-009` *(server half — 3/5 SP)*, `US-013` *(5 SP)*, `US-014` *(5 SP)*, `US-038` *(5 SP)* — **18 SP**
- **File / Thư mục độc quyền được tạo / sửa**:
  - `server/sync-engine/src/broker.rs` *(trait `MessageBroker` + `InProcessBroker` cho GĐ1–GĐ3)*
  - `server/sync-engine/src/seq_allocator.rs` *(Fast-path `message_idempotency` + `SELECT ... FOR UPDATE` + double-check chống trùng xuyên nửa đêm 00:00 UTC; **cấm tuyệt đối gọi HTTP/S3/Push bên trong transaction `FOR UPDATE`** theo `MED-G2-01`)*
  - `server/sync-engine/src/watermark.rs` *(1 truy vấn gộp 200+ phòng, khóa cứng 4 nhánh `UP_TO_DATE`/`DELTA_AVAILABLE`/`SYNC_GAP_EXPIRED`/`TIMELINE_EPOCH_RESET`; đồng bộ `last_tombstone_id` đơn điệu + `removed_conversation_ids` theo `HRK-G2-02`; đồng bộ tin sửa offline qua `last_edit_cursor_ms` với cửa sổ lùi ≥ 5s dùng `idx_messages_conv_edited` theo `BLK-G2-03`; giới hạn `inline_messages` bằng **1 câu `JOIN LATERAL` duy nhất cho tối đa 10 phòng hoạt động gần nhất** theo `MED-G2-03`; `BatchReadAck` **bắt buộc sort `conversation_id ASC`** chống deadlock theo `MED-G2-01`; `FetchDeltaRange`)*
  - `server/sync-engine/src/ttl_gc.rs` *(tạo sẵn phân vùng +3 ngày, cập nhật `min_retained_seq_id` trước `DETACH PARTITION CONCURRENTLY` + `DROP TABLE < 50 ms`, dọn lô `message_idempotency`, `media_objects` mồ côi 24h & Early Eviction > 75% SSD cho `LocalFsStorage`, phát cảnh báo lỗi 2 lần liên tiếp)*
  - `server/sync-engine/tests/**` *(unit + DB integration tests)*
- **Tài liệu / Contract đầu vào**:
  - `database-design.md` §1.3–§1.5, `api-design.md` §2.2 (`messaging.proto`), `system-architecture.md` §3.1–§3.2, `ADR-007`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy -p chat-sync-engine --all-targets -- -D warnings
  cargo test -p chat-sync-engine --lib
  ```
  - **DoD**: Unit tests chứng minh đủ 4 nhánh toán học của `min_retained_seq_id` (0 báo động giả phòng im lặng > 30 ngày), idempotency xuyên ranh giới 00:00 UTC, `last_edit_cursor_ms` + `last_tombstone_id` + `removed_conversation_ids`, `BatchReadAck` sort `conversation_id ASC`, `JOIN LATERAL` cap 10 phòng và `TIMELINE_EPOCH_RESET`.

#### `WP-02`: Server Gateway Auth, Middleware Bảo Mật (`revoked_sessions`, GCRA), Users/Devices/Probes & `admin-cli`
- **Vai trò & Model thực thi**: `agile-developer` (Chuẩn) — **`gemini-4-hydrogen-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-001` *(5 SP)*, `US-002` *(3 SP)*, `US-003` *(3 SP)*, `US-005` *(server half — 1/3 SP)*, `US-034` *(3 SP)*, `US-035` *(5 SP)*, `US-036` *(5 SP)*, `US-041` *(probes/metrics — 3 SP)*, `US-042` *(admin-cli/SIGHUP — 5 SP)* — **33 SP**
- **File / Thư mục độc quyền được tạo / sửa**:
  - `server/gateway/src/middleware/**` (`real_ip.rs`, `rate_limit.rs` dùng `governor` GCRA có dọn nền bounded memory, `auth_jwt.rs` Ed25519 + `moka` `revoked_sessions` TTL 15m nạp lại từ `revoked_device_events` khi restart)
  - `server/gateway/src/routes/auth.rs` *(register + `ALLOW_PUBLIC_SIGNUP`, login với Argon2id `Semaphore(2)` + progressive lockout + timing-safe, refresh rotation + reuse detection, logout, password change/forgot/reset)*
  - `server/gateway/src/routes/devices.rs` *(GET/DELETE devices, đẩy sự kiện revoke + `FORCE_LOGOUT`)*
  - `server/gateway/src/routes/users.rs`, `server/gateway/src/routes/invites.rs` *(profile, username search tôn trọng `user_blocks`, invite create/redeem)*
  - `server/gateway/src/routes/probes.rs` *(`/healthz` < 50 ms, `/readyz` check DB + `!is_draining`, `/metrics` OpenMetrics chỉ gắn loopback `127.0.0.1:9091`)*
  - `server/gateway/src/audit.rs`, `server/gateway/src/admin_socket.rs` *(Unix Socket `/run/chat-server/admin.sock` mode `0660`: `stats`, `kick`, `revoke`, `reset-password-token`, `config/reload`)*
  - `server/admin-cli/src/**` *(CLI `clap` giao tiếp Unix Socket + `SIGHUP`)*
- **Tài liệu / Contract đầu vào**:
  - `api-design.md` §3.1, §3.2 (nhóm A, B, C, G), `database-design.md` §1.4, `coding-standards.md` §4–§5, `ADR-004`, `ADR-008`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy -p chat-gateway -p chat-admin-cli --all-targets -- -D warnings
  cargo test -p chat-gateway --lib middleware:: routes::auth:: routes::devices:: routes::users:: routes::invites:: routes::probes:: audit:: admin_socket::
  cargo test -p chat-admin-cli --lib
  ```
  - **DoD**: Nhờ Pre-wired Module Stubs từ `WP-00`, `cargo clippy` và `cargo test` biên dịch & kiểm chứng thật 100% mã nguồn của `WP-02`; `revoked_sessions` chặn đồng bộ mọi HTTP REST API trong 0ms cửa sổ mù; Argon2id khóa cứng `Semaphore(2)` (64 MB); Zero-PII unit test quét log JSON = 0 token/mật khẩu/email thô; `admin-cli` hỗ trợ đủ 5 lệnh vận hành.

#### `WP-03`: Server Gateway Binary WebSocket Hub, Slow-Consumer Backpressure & Circuit Breaker
- **Vai trò & Model thực thi**: `agile-developer` (Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-007` *(server WSS half — 2/5 SP)*, `US-039` *(5 SP)*, `US-040` *(drain coordinator — 5 SP)* — **12 SP**
- **File / Thư mục độc quyền được tạo / sửa**:
  - `server/gateway/src/ws/mod.rs`, `server/gateway/src/ws/hub.rs`, `server/gateway/src/ws/session.rs` *(WS upgrade, 5s `ClientHello` timeout, `protocol_version` negotiation, `ForceLogout` ≤ 3s, `ServerDraining` jitter 1–15s, theo dõi in-flight tasks)*
  - `server/gateway/src/ws/send_queue.rs` *(Byte-Budgeted Bounded Queue `64–128 KiB/conn` + `GlobalWsSendBufferBytes: AtomicUsize` trần 128 MiB/256 MiB, ưu tiên drop `TypingIndicator` trước khi ngắt Slow Consumer)*
  - `server/gateway/src/ws/codec.rs` *(Protobuf `WireEnvelope` + `zstd` mức 3 cho frame ≥ 1 KiB, chặn cứng input > 256 KiB & giải nén > 1 MiB chống zip-bomb)*
  - `server/gateway/src/circuit_breaker.rs` *(Circuit Breaker + explicit timeouts Connect ≤ 5s / Read ≤ 10s cho S3/SMTP/Push)*
- **Tài liệu / Contract đầu vào**:
  - `api-design.md` §2.1–§2.2 (`wire.proto`), `system-architecture.md` §3.5, `ADR-001`, `ADR-003`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy -p chat-gateway --all-targets -- -D warnings
  cargo test -p chat-gateway --lib ws:: circuit_breaker::
  ```
  - **DoD**: Biên dịch & chạy test thật 100% qua Pre-wired Module Stubs; 0 sử dụng `tokio::sync::mpsc::unbounded_channel` (khóa AST trong `clippy.toml`); test chứng minh vượt `128 KiB/conn` hoặc `GlobalWsSendBufferCap` lập tức ngắt kết nối chậm và giải phóng đúng số byte về `AtomicUsize`; zip-bomb > 1 MiB bị từ chối với `PAYLOAD_TOO_LARGE`.

#### `WP-04`: Client `core-sdk` Storage Engine (`SqliteReadOnlyPool` Nội Bộ, WAL Single-Writer, FTS5 `vi_norm`) & OS Keychain `SecretStore`
- **Vai trò & Model thực thi**: `agile-developer` (Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-005` *(client keychain — 2/3 SP)*, `US-008` *(5 SP)*, `US-015` *(5 SP)* — **12 SP**
- **File / Thư mục độc quyền được tạo / sửa**:
  - `core-sdk/src/storage/mod.rs`, `core-sdk/src/storage/factory.rs` *(`DbConnectionFactory` trên duy nhất `rusqlite 0.43.0`: private sandbox path, PRAGMAs chuẩn `WAL`, `busy_timeout=5000`, `mmap_size=0`, móc `PRAGMA key` sẵn cho feature `encrypted-db` GĐ4)*
  - `core-sdk/src/storage/writer.rs` *(Dedicated Single-Writer OS Thread, bounded `mpsc`, `BEGIN IMMEDIATE`, gom lô 500–1.000 dòng/txn, tự động `wal_checkpoint(PASSIVE/TRUNCATE)` & `incremental_vacuum(200)`)*
  - `core-sdk/src/storage/reader.rs` *(**`SqliteReadOnlyPool` nội bộ** ~50 dòng safe Rust dùng `tokio::sync::Semaphore` + `Mutex<Vec<rusqlite::Connection>>` + `spawn_blocking`, 2–4 kết nối `SQLITE_OPEN_READ_ONLY` + `query_only=ON` mở trực tiếp qua `DbConnectionFactory` — **KHÔNG dùng `r2d2`/`r2d2_sqlite`** theo `BLK-G2-01`; phân trang `idx_messages_timeline_page` + `idx_messages_pending_outbox`, jump-to-context)*
  - `core-sdk/src/storage/fts_vi.rs` *(Module DUY NHẤT có `#[allow(unsafe_code)]` kèm comment `// SAFETY:`: Custom FTS5 tokenizer `vi_norm` dùng `unicode-normalization` NFD + ánh xạ `đ/Đ → d`, giữ đúng byte offset gốc cho `snippet()`, cùng `sanitize_fts5_query(input) -> Option<String>` trả sớm `Ok(vec![])` không gọi SQLite khi 0 token hợp lệ theo `MED-G2-04`)*
  - `core-sdk/src/storage/migrations.rs` *(DDL Client SQLite đầy đủ theo `database-design.md` §2.3 với PK có `timeline_epoch`, `seq_sub_order`, ràng buộc **`chk_messages_marker_seq`** `CHECK ((seq_sub_order = 0) OR (seq_sub_order = 1 AND seq_id IS NOT NULL))` theo `HRK-G2-02`, trigger FTS5 `ai`/`au`/`ad`)*
  - `core-sdk/src/secrets/**` *(trait `SecretStore`, Desktop `keyring` + fallback RAM-only cảnh báo khi thiếu `libsecret`, Mobile callback hook, `Zeroize`)*
- **Tài liệu / Contract đầu vào**:
  - `database-design.md` §2.1–§2.4, `coding-standards.md` §3.1, `ADR-002`, `G1-D4`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy -p core-sdk --all-targets -- -D warnings
  cargo test -p core-sdk --lib storage:: secrets::
  ```
  - **DoD**: Stress test nội bộ ghi lô 5.000 tin song song 4 luồng đọc qua `SqliteReadOnlyPool` đạt **`SQLITE_BUSY = 0`**; test FTS5 `vi_norm` tìm `"dong bo"`, `"dong ho"`, ký tự đặc biệt (`"`, `*`, `OR`, `-`) khớp 100% với *"đồng bộ dữ liệu ĐỒNG HỒ"*, chuỗi toàn ký tự đặc biệt `"*** --- ???"` trả `Ok(vec![])` không lỗi cú pháp, và trả 0 kết quả sau khi cập nhật `revoked_at_ms`; test `chk_messages_marker_seq` từ chối chèn marker có `seq_id = NULL`.

#### `WP-05`: Hạ Tầng Triển Khai VPS 2 GB, Docker Compose Local/CI (PostgreSQL 18.7 `PGDATA` + MinIO), Nginx L4 SNI, Systemd & Backup Drill
- **Vai trò & Model thực thi**: `agile-devops` — **`gemini-4-hydrogen-high`** | **Workspace**: `share`
- **User Stories & SP**: Hạ tầng vận hành & kiểm chứng tải cho `US-040`, `US-041`, `US-042` *(SP đã hạch toán ở `WP-02`/`WP-03`; `WP-05` bàn giao toàn bộ artifact Ops/Infra)*
- **File / Thư mục độc quyền được tạo / sửa**:
  - `deploy/docker-compose.yml` *(PostgreSQL **`18.7`** mount chuẩn `/var/lib/postgresql` với **`PGDATA=/var/lib/postgresql/18/docker`** — **tuyệt đối KHÔNG mount `/var/lib/postgresql/data`** theo `BLK-G2-03`, cấu hình `shared_buffers=256MB`, `max_connections=25`, `wal_compression=zstd`; MinIO S3 local kèm auto-init bucket, Lifecycle 14 ngày cho prefix `msg/` và Response Header Rule `X-Content-Type-Options: nosniff` theo `HRK-G2-01`; Nginx `1.30.7+`)*
  - `deploy/nginx/nginx.conf` *(L4 `stream ssl_preread` cổng `TCP 443` sẵn sàng tách `chat.<domain>` & `turn.<domain>`, PROXY protocol bảo toàn IP thật, `limit_conn` ≤ 20 WS/IP, chặn cứng `/metrics` trả `403`/`404` từ Internet)*
  - `deploy/systemd/chat-gateway.service`, `deploy/systemd/sysctl-vps-2gb.conf` *(`LimitNOFILE=65535`, TCP BBR, `ExecReload=/bin/kill -HUP $MAINPID`, `TimeoutStopSec=35`, xoay `journald` ≤ 500 MB)*
  - `deploy/backup/backup-persistent.sh`, `deploy/backup/restore-with-epoch-bump.sh` *(LF line endings theo `.gitattributes`; chỉ backup Tầng 1 & Tầng 2 mã hóa; script restore bắt buộc tăng `global_timeline_epoch` & `conversations.timeline_epoch + 1` và kiểm chứng checksum)*
  - `scripts/synthetic-probe.sh` *(canary `/healthz`, `/readyz`, login check mỗi 5 phút + webhook alert Sev-1/Sev-2)*
  - `scripts/load-test/**` *(kịch bản mô phỏng 2.000 WS online, 100–150 msg/s, đo Peak RSS toàn VPS 2 GB)*
- **Tài liệu / Contract đầu vào**:
  - `system-architecture.md` §2.2 & §5, `database-design.md` §1.5–§1.6, `tech-stack-decision.md` §2 & §3.2, `ADR-005`, `ADR-008`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  docker compose -f deploy/docker-compose.yml config -q
  bash -n deploy/backup/backup-persistent.sh deploy/backup/restore-with-epoch-bump.sh scripts/synthetic-probe.sh
  ```
  - **DoD**: `docker compose config` hợp lệ 100%, container `postgres:18.7` khởi động sạch với volume `/var/lib/postgresql` (`PGDATA=/var/lib/postgresql/18/docker`); Nginx config kiểm chứng `nginx -t` sạch trong container; `restore-with-epoch-bump.sh` thực thi SQL tăng `timeline_epoch` đúng chuẩn `database-design.md` §1.5 và 0 ký tự `CRLF`.

---

### Wave 2 — `GĐ1b` Domain Modules, `core-sdk` Sync/Media & Flutter UI *(3 Workers song song trên `workspace: "share"` — 0% File Collision)*

#### `WP-06`: Server `GĐ1b` — Group RBAC, `user_blocks` (`G1-D3`), Edit/Revoke Tombstone & S3/R2 Presigned Media (Atomic Quota + Thumbnail Guard)
- **Vai trò & Model thực thi**: `agile-developer` (Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-004` *(5 SP)*, `US-010` *(3 SP)*, `US-011` *(5 SP)*, `US-012` *(server half — 3/5 SP)* + nền tảng `user_blocks` của `US-006` (`G1-D3`) — **16 SP**
- **File / Thư mục độc quyền được tạo / sửa**:
  - `server/gateway/src/routes/conversations.rs` *(CRUD hội thoại 1-1/nhóm, RBAC `OWNER`/`ADMIN`/`MEMBER`, chống IDOR `403`, chuyển quyền `OWNER` khi rời nhóm `?successor_user_id`, ghi `ConversationEvent` vào `MessageItem.system_event`)*
  - `server/gateway/src/routes/blocks.rs` *(`GET/POST/DELETE /api/v1/users/blocks`, chặn gửi tin 1-1 & phát `UserBlockSyncEvent` + Audit Log theo `G1-D3`)*
  - `server/gateway/src/routes/media.rs` *(`POST /media/presign-upload` thực thi **Atomic Quota Reservation** `ON CONFLICT DO UPDATE ... WHERE used_bytes + EXCLUDED.used_bytes <= 104857600` kèm rollback hoàn quota nếu hủy/timeout theo `HRK-G2-01`; `POST /media/{id}/complete` gọi `HEAD` + `Range 0-8191` kiểm tra Magic Bytes bằng `infer` cho **cả tệp chính lẫn `thumbnail_object_key` (≤ 512 KiB)** + `DeleteObject` cả 2 nếu giả mạo; `GET /media/{id}/download-url` chỉ ký SigV4 `response-content-disposition` & `response-content-type` — không nhét `X-Content-Type-Options` vào chuỗi ký SigV4, `410 MEDIA_EXPIRED`; và 2 route `LocalFsStorage` stream ≤ 64 KiB kèm `X-Content-Type-Options: nosniff`)*
  - `server/sync-engine/src/tombstone.rs` *(Edit trong cửa sổ 24h & Revoke đánh trúng `PRIMARY KEY (conversation_id, timeline_epoch, seq_id, created_at)` kèm Partition Pruning biên ngày `[-1d, +2d]` theo `BLK-G2-03`; xóa cả tệp chính lẫn `thumbnail_object_key` qua `ObjectStorage` + ghi `message_tombstones` 90–180 ngày có `id BIGINT IDENTITY`)*
  - `server/sync-engine/src/group_fanout.rs` *(phân phối tin nhóm ≤ 50 online & Self Multi-Device Echo không tăng `unread_count`)*
- **Tài liệu / Contract đầu vào**:
  - `api-design.md` §2.2 (`messaging.proto`) & §3.2 (nhóm C, D, E), `database-design.md` §1.4, `system-architecture.md` §3.3, `ADR-003`, `G1-D2`, `G1-D3`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy -p chat-gateway -p chat-sync-engine --all-targets -- -D warnings
  cargo test -p chat-sync-engine --lib tombstone:: group_fanout::
  cargo test -p chat-gateway --lib routes::conversations:: routes::blocks:: routes::media::
  ```
  - **DoD**: Biên dịch & test thật 100% qua Pre-wired Module Stubs; chống IDOR 100%; `user_blocks` chặn triệt để nhắn tin 1-1; Atomic Quota Reservation chặn race condition 50 req song song; Magic Bytes chặn giả mạo cả tệp chính lẫn `thumbnail_object_key`; SigV4 Presigned GET hợp chuẩn S3/R2 không lỗi `403 SignatureDoesNotMatch`; Edit/Revoke đánh trúng PK phân vùng.

#### `WP-07`: Client `core-sdk` Transport (WSS `rustls` + `zstd`), Offline Outbox, Batched Watermark Sync & Media Streaming (2-Way Image Bomb Guard)
- **Vai trò & Model thực thi**: `agile-developer` (Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-007` *(client WSS — 3/5 SP)*, `US-009` *(client Optimistic/Outbox — 2/5 SP)*, `US-012` *(client Image Bomb 2 chiều & HTTP/2 stream — 2/5 SP)*, `US-016` *(5 SP)* — **12 SP** *(kèm tích hợp client cho `US-010`, `US-011`, `US-013`, `US-014`)*
- **File / Thư mục độc quyền được tạo / sửa**:
  - `core-sdk/src/transport/**` (`ws_client.rs` dùng `tokio-tungstenite` + `rustls-tls-webpki-roots`, `http_client.rs` dùng `reqwest` HTTP/2 `rustls-tls` hỗ trợ đủ 9 nhóm REST gồm `auth/config`, `users/me`, `blocks`, `invites`, `conversations` details/update/members, `backoff.rs` Truncated Exponential Backoff 500 ms → 30s + Full Jitter ±30%, `ack_batcher.rs` gom `BatchReadAck` cửa sổ 50–150 ms)
  - `core-sdk/src/sync/**` (`outbox.rs` UUIDv7 + Per-room FIFO + Permanent Error Isolation cho `403`, `watermark_sync.rs` 1 khung `SyncWatermarksRequest` nén `zstd` gửi `last_tombstone_id` + `last_edit_cursor_ms`, xử lý `removed_conversation_ids` → phát `CoreEvent::ConversationRemoved`, `edited_messages` → cập nhật SQLite & FTS5, `MessageItem.system_event` → cập nhật `conversation_members_cache`, Gap-Fill `[103..104]`, idempotent `SYNC_GAP_EXPIRED` với `seq_id = min_retained - 1`, `TIMELINE_EPOCH_RESET` với `seq_id = server_head_seq`, và tự đọc `(timeline_epoch, seq_id, created_at_ms)` từ SQLite khi gửi `EditMessageRequest`/`RevokeMessageRequest`)
  - `core-sdk/src/media/**` (`image_guard.rs` bắt buộc kiểm tra `image::image_dimensions()` **cả 2 chiều gửi đi & tải từ mạng về**: từ chối ảnh `> 8192 × 8192 px` và thumbnail `> 1024 × 1024 px` trước khi cấp phát bitmap theo `HRK-G2-01` + nén ảnh/thumbnail, `transfer.rs` stream trực tiếp từ/ra đĩa ≤ 64 KiB lên Presigned PUT/GET URL & LRU cache eviction)
- **Tài liệu / Contract đầu vào**:
  - `api-design.md` §2 & §4, `system-architecture.md` §2.5 & §3.1–§3.3, `ADR-003`, `ADR-006`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy -p core-sdk --all-targets -- -D warnings
  cargo test -p core-sdk --lib transport:: sync:: media::
  ```
  - **DoD**: Unit test chứng minh ảnh `8193 × 100 px` (cả gửi đi lẫn tải về) và thumbnail `1025 × 100 px` bị từ chối trước khi decode; đồng bộ `edited_messages` & `removed_conversation_ids` cập nhật đúng SQLite + FTS5; Outbox cô lập lỗi `403`; Backoff có jitter ±30% và reset tức thì khi `on_network_changed`.

#### `WP-08`: Flutter 5-OS UI Features (Riverpod + `go_router`) & Widget Tests cho Toàn Bộ GĐ1 (Đủ 9 Hàm FRB v2 Mới)
- **Vai trò & Model thực thi**: `agile-developer` (Chuẩn) — **`gemini-4-hydrogen-high`** | **Workspace**: `share`
- **User Stories & SP**: Tầng giao diện Reactive View + Widget Tests cho toàn bộ 23 Stories GĐ1 (`US-001`..`US-005`, `US-008`..`US-016` + UI Chặn người dùng `G1-D3`) *(SP chức năng đã hạch toán theo từng US ở các WP trên; `WP-08` khóa giao diện & UX DoD)*
- **File / Thư mục độc quyền được tạo / sửa**:
  - `client/lib/features/auth/**` *(Login, Register gọi `get_auth_config` tôn trọng `allow_public_signup`, Forgot/Reset/Change Password, Device Management + cảnh báo self-revoke)*
  - `client/lib/features/chat/**` *(Conversation List Cold-Start 0ms + xử lý `ConversationRemoved`, Chat Room với Optimistic status `SENDING`/`FAILED`, dấu mốc `SYNC_GAP_EXPIRED`/`TIMELINE_EPOCH_RESET`, Group Details/Update/Add Members + hiển thị `MessageItem.system_event`, Edit/Revoke menu, FTS5 Search highlight + Jump-to-Context, Media picker truyền `file_path` + Media viewer hiện `MEDIA_EXPIRED` sạch)*
  - `client/lib/features/contacts/**` *(Profile `get_my_profile`/`update_my_profile` kèm avatar, Username Search, Invite `create_invite`/`redeem_invite`, Block/Unblock UI + `list_blocked_users` theo `G1-D3`)*
  - `client/lib/features/settings/**` *(Diagnostics export, Storage maintenance trigger, Linux keyring warning banner)*
  - `client/lib/core/sdk_interface.dart` *(Interface Dart thuần ánh xạ **100% đầy đủ** contract `api-design.md` §4.2 gồm đủ 9 hàm mới `HRK-G2-03` và `CoreEvent::{ConversationRemoved, ConversationMembersChanged}` để test bằng `mocktail` trước Wave 3)*
  - `client/test/**` *(Riverpod `ProviderContainer` + Widget tests bằng `mocktail`)*
- **Tài liệu / Contract đầu vào**:
  - `api-design.md` §4–§5 (17 `ErrorCode`, 9 hàm mới `HRK-G2-03` & `user_hint_key`), `coding-standards.md` §1–§3.2 & §6, `ADR-006`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  bash scripts/check-dependency-policy.sh
  cd client && dart format --line-length=100 --output=none --set-exit-if-changed lib test
  cd client && flutter analyze --fatal-infos --fatal-warnings
  cd client && flutter test --reporter expanded
  ```
  - **DoD**: Duy nhất `flutter_riverpod`, 0 import cấm (`sqflite`/`drift`/`dio`/`http`), 100% `StreamProvider.autoDispose` + `ref.select()`, 0 `print()`, 100% Widget & Provider tests xanh dưới `analysis_options.yaml` Flutter 3.50.

---

### Wave 3 — Entrypoint Wiring, FRB v2 Codegen & 5-OS Compile Check *(2 Workers song song tách Server vs Client — 0% File Collision)*

#### `WP-09`: Đấu Nối Rust Server Modular Monolith (`main.rs`, `routes/mod.rs`, `SIGHUP`/`SIGTERM` Drain & `.sqlx` Offline Cache)
- **Vai trò & Model thực thi**: `agile-developer` (Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories & SP**: Tích hợp hoàn chỉnh phía Server cho toàn bộ 23 Stories GĐ1 (`US-001`..`US-005`, `US-009`..`US-014`, `US-034`..`US-036`, `US-038`..`US-042` + `user_blocks`)
- **File / Thư mục độc quyền được tạo / sửa**:
  - `server/gateway/src/main.rs`, `server/gateway/src/lib.rs`, `server/gateway/src/state.rs`, `server/gateway/src/routes/mod.rs` *(ghép toàn bộ router + Tower middleware chain + WS `/v1/ws` + loopback `/metrics` `127.0.0.1:9091` + Unix Socket `admin.sock` + `SIGHUP` `ArcSwap` reload + `SIGTERM` Graceful Shutdown 30s)*
  - `server/sync-engine/src/lib.rs` *(export đầy đủ `broker`, `seq_allocator`, `watermark`, `tombstone`, `group_fanout`, `ttl_gc`)*
  - `server/gateway/tests/**` *(bộ integration tests khung cho Auth/Revoke/Sync/Media/RBAC/Drain)*
  - `.sqlx/**` *(tạo bởi `cargo sqlx prepare --workspace` cho `SQLX_OFFLINE=true`)*
- **Tài liệu / Contract đầu vào**:
  - `system-architecture.md` §2.4 & §3.5, `api-design.md` §3, `coding-standards.md` §8.1.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy --workspace --all-targets --all-features -- -D warnings
  SQLX_OFFLINE=true cargo check --workspace --all-targets
  cargo test --workspace --lib --bins --doc
  ```
  - **DoD**: Toàn bộ Rust Server biên dịch không 1 warning với `SQLX_OFFLINE=true`; khởi chạy sạch với `deploy/docker-compose.yml` (Postgres 18.7 + MinIO), chạy migration tự động và pass smoke test `/healthz`, `/readyz`, `SIGTERM` drain.

#### `WP-10`: Đấu Nối `core-sdk` FRB v2 Facade (Đủ 9 Hàm Mới), Chạy `flutter_rust_bridge_codegen` & Kiểm Chứng Cross-Compile 5 OS
- **Vai trò & Model thực thi**: `agile-developer` (Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories & SP**: Tích hợp hoàn chỉnh Client `core-sdk` ↔ Flutter (`US-007`, `US-008`, `US-012`, `US-015`, `US-016` + toàn bộ FRB v2 API GĐ1)
- **File / Thư mục độc quyền được tạo / sửa**:
  - `core-sdk/src/lib.rs`, `core-sdk/src/api/mod.rs`, `core-sdk/src/api/dto.rs` *(triển khai đủ signature `#[frb]` theo `api-design.md` §4.2 gồm đủ 9 hàm `get_auth_config`, `get_my_profile`, `update_my_profile`, `list_blocked_users`, `create_invite`, `redeem_invite`, `get_conversation_details`, `update_conversation`, `add_conversation_members` cùng DTO & `CoreEvent::{ConversationRemoved, ConversationMembersChanged}`; chỉ truyền DTO nhẹ & `file_path`)*
  - `client/lib/src/rust/**` *(mã tự sinh bởi `flutter_rust_bridge_codegen generate`)*
  - `client/lib/core/sdk_bridge_provider.dart` *(nối `CoreSdkInterface` tới implementation thật của FRB v2)*
- **Tài liệu / Contract đầu vào**:
  - `api-design.md` §4–§5, `coding-standards.md` §3.2 & §8.2–§8.4, `G1-D4`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy -p core-sdk --all-targets -- -D warnings
  cargo test -p core-sdk --lib
  flutter_rust_bridge_codegen generate && git diff --exit-code client/lib/src/rust/
  bash scripts/ci-cross-compile-5os.sh
  bash scripts/check-dependency-policy.sh
  cd client && dart format --line-length=100 --output=none --set-exit-if-changed lib test && flutter analyze --fatal-infos --fatal-warnings && flutter test --reporter expanded
  ```
  - **DoD**: 0 drift sau `flutter_rust_bridge_codegen generate`; `scripts/ci-cross-compile-5os.sh` xác nhận biên dịch chéo xanh trên đủ 5 target OS (`x86_64-pc-windows-msvc`, `x86_64-unknown-linux-gnu`, `aarch64-apple-darwin`, `aarch64-linux-android`, `aarch64-apple-ios`) theo `G1-D4`.

---

### Wave 4 — Kiểm Định Độc Lập & Phản Biện Gate 3 *(Chạy tuần tự: `WP-11` → `WP-12`)*

#### `WP-11`: Kiểm Định Độc Lập Toàn Diện GĐ1 (Integration Docker PG18+MinIO, `SQLITE_BUSY = 0`, Security, Load Test VPS 2 GB)
- **Vai trò & Model thực thi**: `agile-qa` — **`gemini-4-carbon-medium`** *(dự phòng: `gemini-4-argon-high`, tách biệt hoàn toàn với nhánh viết code `neon`/`hydrogen`)* | **Workspace**: `inherit`
- **User Stories & SP**: Kiểm định độc lập toàn bộ **23 Stories GĐ1 (`GĐ1a` + `GĐ1b`, 103 SP)** + `user_blocks` (`G1-D3`)
- **File / Thư mục độc quyền được tạo / sửa**:
  - `docs/05-quality-assurance/test-reports/phase-1-qa-report.md`
  - `docs/05-quality-assurance/test-plans/phase-1-test-plan.md` *(nếu bổ sung kịch bản kiểm thử chi tiết)*
- **Tài liệu / Contract đầu vào**:
  - `product-backlog.md` (AC của 23 Stories GĐ1), `project-charter.md` §3.1 (Exit Criteria GĐ1), `coding-standards.md` §6 & §8, `database-design.md`, `api-design.md`.
- **Hạng mục & Bộ lệnh kiểm chứng bắt buộc**:
  ```bash
  # 1. Tĩnh & Bảo mật phụ thuộc
  cargo fmt --all -- --check
  cargo clippy --workspace --all-targets --all-features -- -D warnings
  SQLX_OFFLINE=true cargo check --workspace --all-targets
  cargo audit
  bash scripts/check-dependency-policy.sh
  bash scripts/ci-cross-compile-5os.sh

  # 2. Tích hợp Docker PostgreSQL 18.7 (PGDATA chuẩn) + MinIO (S3/R2 local)
  docker compose -f deploy/docker-compose.yml up -d
  cargo test --workspace --tests

  # 3. Flutter UI & FFI drift
  flutter_rust_bridge_codegen generate && git diff --exit-code client/lib/src/rust/
  cd client && dart format --line-length=100 --output=none --set-exit-if-changed lib test && flutter analyze --fatal-infos --fatal-warnings && flutter test --reporter expanded
  ```
  - **Ma trận Kiểm chứng Bắt buộc phải ghi nhận số liệu thực trong báo cáo QA**:
    1. **SQLite Concurrency & FTS5**: Ghi lô 5.000 tin song song 4 luồng đọc qua `SqliteReadOnlyPool` → **`SQLITE_BUSY = 0`**; FTS5 `vi_norm` trên 100.000 tin (gồm `đ/Đ ↔ d`) P95 ≤ 30 ms Desktop / ≤ 60 ms Mobile; truy vấn toàn ký tự đặc biệt `"*** --- ???"` trả `Ok(vec![])` không lỗi cú pháp; Cold-start ≤ 800 ms / ≤ 1.000 ms.
    2. **Sync & Data Integrity**: Idempotency `client_msg_id` xuyên 00:00 UTC = 0 tin trùng; phòng im lặng > 30 ngày sau `DROP PARTITION` (< 50 ms) trả `UP_TO_DATE` (0 báo động giả); thiết bị offline nhận đủ **`edited_messages`** (`last_edit_cursor_ms`), **`removed_conversation_ids`**, và **`RevocationTombstone`** (`last_tombstone_id`) xóa sạch FTS5 sau TTL; chạy `restore-with-epoch-bump.sh` xác nhận `TIMELINE_EPOCH_RESET` tự phục hồi và dấu mốc UI không trùng (`chk_messages_marker_seq`).
    3. **Security & Zero-PII**: Thu hồi thiết bị chặn ngay **cả WS (≤ 3s) lẫn mọi HTTP API (401 `SESSION_REVOKED`)**; Login flood 100 req đồng thời giữ RAM Argon2id ≤ 64 MB; Slow-Consumer 20% kết nối nghẽn giữ Global WS Buffer ≤ 128 MB; bắn song song 50 req `POST /presign-upload` xác minh **Atomic Quota Reservation** không vượt 100 MiB/ngày; Image Bomb `> 8192×8192` & Thumbnail `> 1024×1024` (cả gửi & nhận) + Magic Bytes giả mạo bị chặn; quét log JSON = **0% PII**; `/metrics` bị Nginx chặn `403`/`404` từ ngoài.
    4. **Tải VPS 2 GB & Nghiệm thu 5 OS (`G1-D4`)**: Load test 2.000 WS, 100–150 msg/s đạt Peak RSS ≤ 1.400 MB, 1-1 P95 ≤ 150 ms, Graceful Shutdown 0% mất tin đã ACK; nghiệm thu máy thật ưu tiên **Windows + Ubuntu Desktop + Android** (Idle RAM đo bằng `Private WS`/`Pss` ≤ 120 MB Desktop / ≤ 90 MB Mobile).

#### `WP-12`: Phản Biện Độc Lập & Rà Soát Gate 3 Giai Đoạn 1
- **Vai trò & Model thực thi**: `agile-critic` — **`gemini-4-carbon-high`** | **Workspace**: `inherit`
- **User Stories & SP**: Phản biện độc lập toàn bộ sản phẩm bàn giao GĐ1 trước khi trình người dùng duyệt **Gate 3 (GĐ1)**.
- **File / Thư mục độc quyền được tạo / sửa**:
  - `docs/05-quality-assurance/critique-reviews/gate-3-phase-1-critique.md`
- **Tài liệu / Contract đầu vào**:
  - Toàn bộ mã nguồn GĐ1, `phase-1-qa-report.md`, `agile-state.md`, `coding-standards.md`, `database-design.md`, `api-design.md`.
- **Tiêu chí hoàn thành (DoD)**:
  - Xác nhận không còn lỗi `BLOCKER` / `HIGH` (bảo mật, rò rỉ bộ nhớ, lệch contract, vi phạm `A1`–`A4` / `G1-D1`..`G1-D4`), đóng dấu `[APPROVED FOR GATE]` để Scrum Master cập nhật `agile-state.md` và trình người dùng duyệt **Gate 3 (GĐ1)**.

---

## 5. Ma Trận Kiểm Toán Không Xung Đột Tệp Theo Từng Wave (Zero File-Collision Audit)

Bảng dưới đây xác nhận **0% xung đột sửa chung tệp** giữa bất kỳ cặp worker nào chạy song song trong cùng một Wave ở Giai đoạn 1:

| Wave | Các WP chạy song song | Kiểm chứng các tệp nhạy cảm dùng chung (`Cargo.toml`, `pubspec.yaml`, `main.rs`, `routes/mod.rs`, `api/mod.rs`, `src/rust/**`) | Trạng thái xung đột |
| :---: | :--- | :--- | :---: |
| **Wave 0** | `WP-00` *(đơn luồng)* | Độc quyền khóa cứng `Cargo.toml` (MSRV `1.94.0`, không `r2d2_sqlite`), `Cargo.lock`, sub-crate `Cargo.toml`, **Pre-wired Empty Module Stubs** (`lib.rs`, `routes/mod.rs`, `core-sdk/src/*/mod.rs`), `proto/**`, `server/common/**`, `server/migrations/**`, `client/pubspec.yaml`, `scripts/check-dependency-policy.sh`, `scripts/ci-cross-compile-5os.sh`. | **0% (Tuần tự)** |
| **Wave 1** | `WP-01`, `WP-02`, `WP-03`, `WP-04`, `WP-05` | Không WP nào sửa `Cargo.toml`, `pubspec.yaml`, `main.rs`, `routes/mod.rs`, `api/mod.rs`. Phân vùng cứng: `sync-engine/src/*` (`WP-01`) vs `gateway/src/{middleware,routes/{auth,devices,users,invites,probes},audit,admin_socket}` + `admin-cli` (`WP-02`) vs `gateway/src/{ws,circuit_breaker}` (`WP-03`) vs `core-sdk/src/{storage,secrets}` (`WP-04`) vs `deploy/**` + `scripts/{synthetic-probe,load-test}` (`WP-05`). | **0% Xung đột** |
| **Wave 2** | `WP-06`, `WP-07`, `WP-08` | Không WP nào sửa `Cargo.toml`, `pubspec.yaml`, `main.rs`, `routes/mod.rs`, `api/mod.rs`, `client/lib/src/rust/**`. Phân vùng cứng: `gateway/src/routes/{conversations,blocks,media}.rs` + `sync-engine/src/{tombstone,group_fanout}.rs` (`WP-06`) vs `core-sdk/src/{transport,sync,media}/**` (`WP-07`) vs `client/lib/features/**` + `client/test/**` (`WP-08`). | **0% Xung đột** |
| **Wave 3** | `WP-09`, `WP-10` | `WP-09` độc quyền đấu nối Server (`server/gateway/src/{main,lib,state,routes/mod}.rs`, `server/sync-engine/src/lib.rs`, `.sqlx/**`); `WP-10` độc quyền đấu nối Client (`core-sdk/src/{lib.rs,api/**}`, `client/lib/src/rust/**`, `client/lib/core/sdk_bridge_provider.dart`). Hai phía tách biệt hoàn toàn. | **0% Xung đột** |
| **Wave 4** | `WP-11` → `WP-12` *(tuần tự)* | `WP-11` ghi `docs/05-quality-assurance/test-reports/phase-1-qa-report.md`; `WP-12` ghi `docs/05-quality-assurance/critique-reviews/gate-3-phase-1-critique.md`. | **0% (Tuần tự)** |

---

## 6. Tiêu Chí Hoàn Thành Chung (Global Definition of Done — Áp Dụng Mọi Sprint)

Một Work Package hoặc Sprint chỉ được coi là **DONE** khi thỏa mãn đồng thời 6 điều kiện:
1. **Đủ Acceptance Criteria**: 100% kịch bản *Happy Path*, *Edge Cases* và *Offline/Failure Handling* của các `US-xxx` liên quan đều có test tự động bao phủ theo chuẩn AAA (`Arrange – Act – Assert`).
2. **Xanh Bộ Lệnh Kiểm Định (`coding-standards.md` §8)**: `cargo fmt`, `cargo clippy -D warnings`, `SQLX_OFFLINE=true cargo check`, `cargo test`, `dart format`, `flutter analyze --fatal-infos --fatal-warnings`, `flutter test`, `flutter_rust_bridge_codegen` drift check, `scripts/check-dependency-policy.sh` và `scripts/ci-cross-compile-5os.sh` đều exit code `0`.
3. **Không Lệch Hợp Đồng**: Schema SQL, Protobuf `.proto`, HTTP REST routes, 17 `ErrorCode` và FRB v2 signatures khớp 100% với `database-design.md` và `api-design.md`.
4. **Đạt Ngân Sách Tài Nguyên & Bảo Mật**: Không phá vỡ trần RAM/CPU/Disk theo phân tầng VPS 2 GB / 4 GB và Client 5 OS; 0% PII trong log JSON; 0 lỗi `SQLITE_BUSY`.
5. **Tuân Thủ Git & Truy Vết**: Commit theo Conventional Commits (`<type>(<scope>): ...`), dẫn chiếu `US-xxx` và `WP-xx`.
6. **Xác Thực Độc Lập**: `agile-scrum-master` mở file và chạy lại lệnh kiểm chứng sau mỗi bàn giao; vượt qua kiểm định `agile-qa` và phản biện `agile-critic` trước khi trình người dùng duyệt **Gate 3**.
