# Kế Hoạch Sprint Tổng Thể & Phân Rã Gói Công Việc (`sprint-backlog.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (5 OS)
- **Chặng**: Chặng 2 — Tech Stack, Kiến trúc, Contracts & Kế hoạch Sprint
- **Vai trò sở hữu**: `agile-scrum-master` (Scrum Master & Technical Orchestrator)
- **Cập nhật lần cuối**: 2026-11-22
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
3. **Phân rã Gói việc theo Directory-Scoped Slice (`/**`), Context-Budget Sizing & Kỷ luật 0% Xung đột (Zero File-Collision Rule trên `workspace: "share"`)**:
   - **Sở hữu theo Thư mục Lát cắt (`/**`)**: Thay vì khóa mỗi gói việc vào 1 tệp đơn lẻ dễ phình to, mọi Work Package được cấp quyền sở hữu theo **thư mục lát cắt độc lập** (vd: `server/gateway/src/modules/<domain>/**`, `server/sync-engine/src/<submodule>/**`, `core-sdk/src/<area>/**`, `client/lib/{app,pages,widgets,features/<slice>,entities,shared}/**`). Nhờ đó mỗi Developer Subagent tự do chia nhỏ file theo kiến trúc 3 cấp VSA/FSD mà vẫn bảo đảm **0% xung đột** khi chạy song song trên `workspace: "share"`.
   - **Trần Kích thước & Độ phức tạp Cứng (Context-Budget Sizing — Enforced tự động bởi `clippy.toml` & `scripts/check-dependency-policy.{ps1,sh}`)**:
     - Mọi tệp code production mục tiêu `150–300` dòng, **trần cứng `<= 400` dòng** (miễn trừ mã tự sinh `proto/src/generated/**`, `client/lib/src/rust/**` và tệp test tách riêng).
     - Hàm mục tiêu `<= 40–50` dòng (**trần cứng `<= 60` dòng**); **`Cognitive Complexity <= 15`**; độ sâu lồng nhau `<= 3` (Guard Clauses / Early Return).
     - **Bắt buộc tách riêng Unit Tests**: Rust dùng `tests.rs` / `*_tests.rs` / `tests/**` (chỉ khai báo `#[cfg(test)] mod tests;` hoặc `#[cfg(test)] #[path = "..._tests.rs"] mod tests;`, cấm tuyệt đối khối `mod tests { ... }` nội tuyến trong file production); Flutter dùng `*_test.dart` trong `client/test/`.
     - **Anti-Junk-Drawer & Ranh giới 3 Cấp**: Cấm tuyệt đối tệp rác `utils.*`/`helpers.*`/`util.*`/`helper.*`. Backend VSA chỉ phơi bày 1 cửa ngõ `mod.rs` mỗi miền (`types.rs` + `domain.rs` 0% SQL/I/O + `repo.rs` cô lập SQL với hằng số `SQL_*` + `handlers.rs` 0% `sqlx::query` + `tests.rs`). Flutter tuân thủ FSD 6 tầng 1 chiều `app/ -> pages/ -> widgets/ -> features/ -> entities/ -> shared/` (cấm import ngược tầng; cấm 2 slice ngang hàng trong `features/` import nhau; chỉ `shared/sdk/` được import `src/rust/`).
   - **Phân đợt Wave 0 → Wave 4**:
     - **Wave 0** chạy tuần tự khóa cứng toàn bộ hợp đồng, thư mục gốc & Pre-wired Stubs (`Cargo.toml`, `Cargo.lock`, `proto/`, `server/common/`, `server/migrations/`, `client/pubspec.yaml`, `scripts/`).
     - **Wave 1 & Wave 2** chạy song song nhiều worker trên `workspace: "share"` với các thư mục lát cắt `/**` **tách rời 100%** — tuyệt đối không có 2 worker cùng Wave sửa `Cargo.toml`, `client/pubspec.yaml`, `server/gateway/src/main.rs`, `server/gateway/src/modules/mod.rs`, hay `core-sdk/src/api/**`.
     - **Wave 3** thực hiện đấu nối Entrypoint (`server/gateway/src/{main,lib,state}.rs`, `modules/mod.rs`, `server/sync-engine/src/lib.rs`, `server/gateway/tests/**`, `.sqlx/**` cho `WP-09`; và `core-sdk/src/{lib.rs,api/**}`, `flutter_rust_bridge.yaml`, `client/lib/src/rust/**`, `client/lib/shared/sdk/sdk_bridge_provider.dart` cho `WP-10`), tách đôi sạch giữa Server và Client.
     - **Wave 4** thực hiện kiểm định độc lập kèm đủ bộ tài liệu QA chuẩn (`WP-11` — `agile-qa`) và phản biện Gate 3 (`WP-12` — `agile-critic`).
4. **Phân tầng Model thực thi (Cost-Performance Routing & Tách biệt Độc lập QA)**:
   - **`agile-developer` Lõi (`gemini-4-neon-high`)**: Phụ trách các gói hạ tầng lõi, concurrency, bộ nhớ, bảo mật giao thức và FFI/C-FFI (`WP-00`, `WP-01`, `WP-03`, `WP-04`, `WP-06`, `WP-07`, `WP-09`, `WP-10`).
   - **`agile-developer` Chuẩn (`gemini-4-hydrogen-high`)**: Phụ trách các miền VSA REST chuẩn, Admin CLI và Flutter FSD UI/Widget tests (`WP-02`, `WP-08`).
   - **`agile-devops` (`gemini-4-hydrogen-high`)**: Phụ trách Docker Compose, Nginx L4 SNI, Systemd, Backup/Restore scripts & Load-test harness (`WP-05`).
   - **`agile-qa` (`gemini-4-carbon-medium`, dự phòng `gemini-4-argon-high`)**: Tách biệt hoàn toàn họ model khỏi nhánh viết code (`neon`/`hydrogen`) theo chuẩn `agile-orchestrator`; phụ trách xuất bản bộ tài liệu QA chuẩn, kiểm định tích hợp/E2E/Security tách theo slice, stress test `SQLITE_BUSY = 0`, Peak RSS & CI 5 OS (`WP-11`).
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

Toàn bộ **Giai đoạn 1 (`GĐ1a` + `GĐ1b`: Sprint 1–3, 23 Stories — 103 SP + nền tảng `user_blocks` theo `G1-D3`)** được phân rã thành **5 Đợt (Wave 0 → Wave 4)** gồm **13 Work Packages (`WP-00`..`WP-12`)**, áp dụng sở hữu theo **Directory-Scoped Slice (`/**`)** và kiến trúc 3 cấp (VSA Backend/SDK + Flutter FSD 6 tầng):

```mermaid
flowchart TB
    subgraph W0["Wave 0 — Foundation Contract & Scaffold (Tuần tự — Khóa file gốc)"]
        WP00["WP-00: Workspace Cargo.toml, chat-proto, server/common,\nserver/migrations, VSA/FSD stubs & CI Guard Scripts\n(agile-developer lõi: gemini-4-neon-high)"]
    end

    subgraph W1["Wave 1 — Core Engine & Ops Parallel Build (5 Workers trên workspace: share — 0% Collision)"]
        WP01["WP-01: server/sync-engine\nseq_allocator/, watermark/, ttl_gc/, broker/\n(dev lõi: neon-high)"]
        WP02["WP-02: server/gateway modules/{auth,devices,\nusers,invites,probes}/ + audit/ + admin_socket/ + admin-cli\n(dev chuẩn: hydrogen-high)"]
        WP03["WP-03: server/gateway ws/{hub,session,\nsend_queue,codec}/ + circuit_breaker/\n(dev lõi: neon-high)"]
        WP04["WP-04: core-sdk storage/{factory,writer/,reader/,\nfts_vi.rs,migrations} + secrets/\n(dev lõi: neon-high)"]
        WP05["WP-05: deploy/ Docker PG18+MinIO,\nNginx L4, Systemd & Backup\n(agile-devops: hydrogen-high)"]
    end

    subgraph W2["Wave 2 — GĐ1b VSA Modules, Core-SDK Sync/Media & Flutter FSD UI (3 Workers — 0% Collision)"]
        WP06["WP-06: GĐ1b Server VSA Slices\nmodules/{conversations,blocks,media}/\nsync-engine/{tombstone/,group_fanout/}\n(dev lõi: neon-high)"]
        WP07["WP-07: core-sdk transport/**,\nsync/** & media/** (Image Bomb Guard)\n(dev lõi: neon-high)"]
        WP08["WP-08: Flutter FSD 6 Tầng\napp/, pages/, widgets/, features/,\nentities/, shared/ & Widget Tests\n(dev chuẩn: hydrogen-high)"]
    end

    subgraph W3["Wave 3 — Entrypoint Wiring & FRB Codegen (2 Workers tách Server/Client — 0% Collision)"]
        WP09["WP-09: Server Monolith Wiring\nmain.rs, modules/mod.rs, Drain,\ntests/ theo miền & .sqlx cache\n(dev lõi: neon-high)"]
        WP10["WP-10: core-sdk api/** theo miền,\nflutter_rust_bridge.yaml, Codegen &\nshared/sdk/sdk_bridge_provider.dart\n(dev lõi: neon-high)"]
    end

    subgraph W4["Wave 4 — Independent Verification & Gate 3 Review (Tuần tự)"]
        WP11["WP-11: Bộ Tài Liệu QA Chuẩn (05-qa/) +\nIntegration/E2E/Security Tests Theo Slice &\nLoad Test VPS 2GB (agile-qa: carbon-medium)"]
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

> **Quy tắc chung bắt buộc cho mọi `WP-xx`**:
> - **Directory-Scoped Slice (`/**`) & Context-Budget Sizing**: Mọi WP được cấp quyền sở hữu theo thư mục lát cắt (`/**`) để tự do tách nhỏ mã nguồn giữ **trần cứng `<= 400` dòng/file production** (mục tiêu `150–300` dòng; miễn trừ `proto/src/generated/**`, `client/lib/src/rust/**` và tệp test tách riêng), hàm **`<= 60` dòng** (mục tiêu `<= 40–50` dòng), **`Cognitive Complexity <= 15`**, độ sâu lồng nhau `<= 3`.
> - **Tách Riêng Unit Tests & Anti-Junk-Drawer**: Bắt buộc tách unit test ra `tests.rs` / `*_tests.rs` / `tests/**` (Rust — chỉ đặt `#[cfg(test)] mod tests;` hoặc `#[cfg(test)] #[path = "..._tests.rs"] mod tests;`, cấm tuyệt đối `mod tests { ... }` nội tuyến) và `*_test.dart` (Flutter); cấm tuyệt đối tệp rác `utils.*`, `helpers.*`, `util.*`, `helper.*`.
> - **Ranh giới 3 Cấp VSA/FSD & Zero-Panic**: Mọi Rust crate kế thừa `[workspace.lints]` (`unwrap_used = "deny"`, `expect_used = "deny"`, `unsafe_code = "deny"` trừ đúng **`core-sdk/src/storage/fts_vi.rs`** kèm `fts_vi_tests.rs`); Backend VSA chỉ phơi bày 1 cửa ngõ `mod.rs` mỗi miền (`types.rs` + `domain.rs` 0% SQL + `repo.rs` dùng `SQL_*` + `handlers.rs` 0% `sqlx::query` + `tests.rs`); Flutter tuân thủ FSD 6 tầng 1 chiều `app/ -> pages/ -> widgets/ -> features/ -> entities/ -> shared/` (cấm 2 slice ngang hàng `features/` import nhau; chỉ `shared/sdk/` import `src/rust/`).
> - Không worker nào được thêm dependency ngoài [tech-stack-decision.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/tech-stack-decision.md) §3–§4; mọi lệnh kiểm chứng dưới đây khớp 100% với [coding-standards.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/coding-standards.md) §8.

---

### Wave 0 — Foundation Contract & Workspace Scaffold *(Chạy tuần tự trước khi phân nhánh)*

#### `WP-00`: Khởi Tạo Rust Workspace (MSRV `1.94.0`), Protobuf Contract (`chat-proto`), `server/common`, PostgreSQL 18 Migrations, Pre-Wired VSA/FSD Stubs, Khung Flutter 5 OS & CI Guard Scripts
- **Vai trò & Model thực thi**: `agile-developer` (Lõi) — **`gemini-4-neon-high`** | **Workspace**: `inherit`
- **User Stories & SP liên quan**: Nền tảng hợp đồng cho toàn bộ GĐ1 — đóng góp trực tiếp cho `US-007` (khung workspace + CI 5 OS), `US-008` (scaffold `core-sdk`), `US-036` (Zero-PII `Redacted<T>`), `US-038` (PostgreSQL 18 Partitioning DDL) *(SP chính thức hạch toán ở các WP tính năng Wave 1–3; tổng phạm vi GĐ1 = 23 US / 103 SP)*.
- **File / Thư mục độc quyền được tạo / sửa**:
  - `Cargo.toml`, `Cargo.lock` *(khai báo workspace members, **`rust-version = "1.94.0"`** khớp `sqlx 0.9.1` & `clippy.toml`, `[workspace.lints]`, `[workspace.dependencies]` đúng phiên bản pin — **KHÔNG kéo `r2d2`/`r2d2_sqlite`**, `[profile.release]` tinh gọn)*; xác minh `.gitattributes` (`eol=lf` cho `*.sh`, `*.sql`, `Dockerfile*`) có hiệu lực tại gốc repo
  - `proto/**` (`proto/Cargo.toml`, `proto/build.rs`, `proto/src/lib.rs`, `proto/src/generated/**`, `proto/v1/common.proto`, `proto/v1/wire.proto`, `proto/v1/messaging.proto` gồm `last_tombstone_id`, `last_edit_cursor_ms`, `removed_conversation_ids`, `edited_messages`, `MessageItem.system_event`, `EditMessageRequest`/`RevokeMessageRequest` có `timeline_epoch` & `seq_id`, và `proto/v1/signaling.proto`)
  - `server/common/**` (`Cargo.toml`, `src/lib.rs`, `src/{error,config,security,clock}.rs` kèm `src/{error,config,security,clock}_tests.rs` tách riêng, và `src/storage/{mod,s3,local_fs,tests}.rs` — trait `ObjectStorage` + `S3PresignedStorage` qua `rusty-s3` chuẩn SigV4 + `LocalFsStorage`, mỗi file production `<= 400` dòng)
  - `server/migrations/**` (các file migration `YYYYMMDDHHMMSS_*.sql` cho đủ 3 tầng bảng trong `database-design.md` §1.4 bao gồm `user_blocks`, `conversations`, `conversation_members`, `messages` phân vùng theo ngày + `idx_messages_conv_edited`, `message_idempotency`, `message_tombstones` + `idx_message_tombstones_conv_id (conversation_id, id)`, `media_objects`, `user_media_quotas`, `revoked_device_events`, `audit_logs` phân vùng theo tháng)
  - Khóa cứng `Cargo.toml` của các crate con để Wave 1+ **không bao giờ phải sửa chung `Cargo.toml`**: `server/gateway/Cargo.toml`, `server/sync-engine/Cargo.toml`, `server/admin-cli/Cargo.toml`, `core-sdk/Cargo.toml` (kèm feature `encrypted-db` stub cho GĐ4, **0 phụ thuộc `r2d2`/`r2d2_sqlite`**)
  - **Pre-wired VSA/FSD Directory Stubs (`BLK-G2-02`, `coding-standards.md` §3.1 #6)**: Khởi tạo sẵn `server/gateway/src/lib.rs`, `server/gateway/src/modules/mod.rs`, `server/sync-engine/src/lib.rs`, `core-sdk/src/lib.rs`, `core-sdk/src/{storage,secrets,transport,sync,media,api}/mod.rs` khai báo trước đầy đủ `pub mod ...;` trỏ tới các thư mục lát cắt (`modules/{auth,devices,users,blocks,invites,conversations,media,probes}/`, `audit/`, `admin_socket/`, `ws/{hub,session,send_queue,codec}/`, `circuit_breaker/`, `sync-engine/src/{broker,seq_allocator,watermark,tombstone,group_fanout,ttl_gc}/`) cho Wave 1 (`WP-01`..`WP-04`) và Wave 2 (`WP-06`..`WP-07`) để mọi worker Wave 1–2 giữ **0% xung đột tệp** mà vẫn chạy được `cargo clippy --all-targets -- -D warnings` và `cargo test --lib` thật 100%
  - Khung Flutter FSD 6 tầng & xác minh Toolchain SDK: `client/pubspec.yaml` *(khóa sẵn `flutter_riverpod`, `go_router`, `flutter_rust_bridge`, `flutter_secure_storage`, `flutter_local_notifications`, `connectivity_plus`, `mocktail`, `flutter_lints`)*, `client/lib/main.dart`, `client/lib/app/{app.dart,router.dart,theme.dart}`, `client/lib/shared/l10n/l10n_keys.dart`, khung thư mục `client/lib/{pages,widgets,features,entities,shared}/`, cấu hình 5 OS `client/{windows,macos,linux,android,ios}/`, và kiểm tra đường dẫn **Flutter `3.50.0` + `flutter_rust_bridge_codegen 2.13.0`** trên host (hoặc dựng `deploy/ci/Dockerfile.flutter-sdk`, tuân thủ `analysis_options.yaml` có `deprecated_member_use: ignore`)
  - `scripts/check-dependency-policy.{ps1,sh}` *(quét phụ thuộc cấm + trần `<= 400` dòng/file production + cấm inline `mod tests {` + cấm junk-drawer `utils/helpers` + kiểm tra ranh giới VSA `server/` & FSD 6 tầng `client/lib/` + `unsafe_code` ngoài `core-sdk/src/storage/fts_vi.rs`)*
  - `scripts/ci-cross-compile-5os.{ps1,sh}` *(chạy `cargo check -p core-sdk` cho 5 target OS theo `coding-standards.md` §8.2)*
- **Tài liệu / Contract đầu vào**:
  - `tech-stack-decision.md` §2–§5, `coding-standards.md` §1–§5 & §8, `clippy.toml`, `analysis_options.yaml`, `.gitattributes`, `system-architecture.md` §2.4–§2.5 & §4, `database-design.md` §1, `api-design.md` §2 & §5.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy --workspace --all-targets --all-features -- -D warnings
  cargo test --workspace --lib
  bash scripts/check-dependency-policy.sh
  cd client && dart format --line-length=100 --output=none --set-exit-if-changed lib && flutter analyze --fatal-infos --fatal-warnings
  ```
  - **DoD**: Toàn bộ Workspace Rust (gồm Pre-wired VSA Directory Stubs) + `chat-proto` + `chat-common` + `client/` FSD 6 tầng build & lint xanh 100% trên `rustc 1.94.1`; unit tests tách riêng (`*_tests.rs` / `tests.rs`) cho `AppError` (17 `ErrorCode`), `Redacted<T>` Zero-PII, `Ed25519` JWT (`EdDSA` only) và `storage/{s3,local_fs}` xanh; Flutter `3.50.0` & `flutter_rust_bridge_codegen 2.13.0` sẵn sàng thực thi (host hoặc CI container); `scripts/check-dependency-policy.{ps1,sh}` trả exit code `0`.

---

### Wave 1 — Core Engine & Ops Parallel Build *(5 Workers song song trên `workspace: "share"` — 0% File Collision)*

#### `WP-01`: Server Sync Engine (`chat-sync-engine`) — Idempotency, Batched Watermark Sync (Edit/Tombstone/Lateral) & Daily Partition TTL GC
- **Vai trò & Model thực thi**: `agile-developer` (Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-009` *(server half — 3/5 SP)*, `US-013` *(5 SP)*, `US-014` *(5 SP)*, `US-038` *(5 SP)* — **18 SP**
- **Thư mục lát cắt độc quyền (`Directory-Scoped Slice` — mỗi file production `<= 400` dòng, hàm `<= 60` dòng, tách riêng `tests.rs`)**:
  - `server/sync-engine/src/broker/**` *(tách `mod.rs`, `domain.rs`, `repo.rs`/adapter `InProcessBroker` cho GĐ1–GĐ3, `tests.rs`)*
  - `server/sync-engine/src/seq_allocator/**` *(tách `mod.rs`, `domain.rs` 0% SQL, `repo.rs` hằng số `SQL_*` — Fast-path `message_idempotency` + `SELECT ... FOR UPDATE` + double-check chống trùng xuyên nửa đêm 00:00 UTC; **cấm tuyệt đối gọi HTTP/S3/Push bên trong transaction `FOR UPDATE`** theo `MED-G2-01`, `tests.rs`)*
  - `server/sync-engine/src/watermark/**` *(tách `mod.rs`, `domain.rs` khóa cứng 4 nhánh `UP_TO_DATE`/`DELTA_AVAILABLE`/`SYNC_GAP_EXPIRED`/`TIMELINE_EPOCH_RESET` & sort `conversation_id ASC`, `repo.rs` hằng số `SQL_*` — 1 truy vấn gộp 200+ phòng, `last_tombstone_id` đơn điệu + `removed_conversation_ids` theo `HRK-G2-02`, `last_edit_cursor_ms` cửa sổ lùi ≥ 5s dùng `idx_messages_conv_edited` theo `BLK-G2-03`, **1 câu `JOIN LATERAL` duy nhất cho tối đa 10 phòng hoạt động gần nhất** theo `MED-G2-03`, `BatchReadAck` chống deadlock theo `MED-G2-01`, `FetchDeltaRange`, `tests.rs`)*
  - `server/sync-engine/src/ttl_gc/**` *(tách `mod.rs`, `domain.rs` chính sách tạo phân vùng +3 ngày & Early Eviction > 75% SSD, `repo.rs` hằng số `SQL_*` cập nhật `min_retained_seq_id` trước `DETACH PARTITION CONCURRENTLY` + `DROP TABLE < 50 ms`, dọn lô `message_idempotency` & `media_objects` mồ côi 24h, phát cảnh báo lỗi 2 lần liên tiếp, `tests.rs`)*
  - `server/sync-engine/tests/**` *(DB integration tests tách theo slice, mỗi file `<= 400` dòng)*
- **Tài liệu / Contract đầu vào**:
  - `database-design.md` §1.3–§1.5, `api-design.md` §2.2 (`messaging.proto`), `system-architecture.md` §2.4, §3.1–§3.2 & §4, `ADR-007`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy -p chat-sync-engine --all-targets -- -D warnings
  cargo test -p chat-sync-engine --lib
  bash scripts/check-dependency-policy.sh
  ```
  - **DoD**: Đạt 0 vi phạm trần `<= 400` dòng/file, `<= 60` dòng/hàm, `Cognitive Complexity <= 15`, 0 `sqlx::query` trong `domain.rs`, 0 inline `mod tests {`; unit tests chứng minh đủ 4 nhánh toán học của `min_retained_seq_id` (0 báo động giả phòng im lặng > 30 ngày), idempotency xuyên ranh giới 00:00 UTC, `last_edit_cursor_ms` + `last_tombstone_id` + `removed_conversation_ids`, `BatchReadAck` sort `conversation_id ASC`, `JOIN LATERAL` cap 10 phòng và `TIMELINE_EPOCH_RESET`.

#### `WP-02`: Server Gateway Auth, Middleware Bảo Mật (`revoked_sessions`, GCRA), VSA Modules (`auth`, `devices`, `users`, `invites`, `probes`), `audit/`, `admin_socket/` & `admin-cli`
- **Vai trò & Model thực thi**: `agile-developer` (Chuẩn) — **`gemini-4-hydrogen-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-001` *(5 SP)*, `US-002` *(3 SP)*, `US-003` *(3 SP)*, `US-005` *(server half — 1/3 SP)*, `US-034` *(3 SP)*, `US-035` *(5 SP)*, `US-036` *(5 SP)*, `US-041` *(probes/metrics — 3 SP)*, `US-042` *(admin-cli/SIGHUP — 5 SP)* — **33 SP**
- **Thư mục lát cắt độc quyền (`Directory-Scoped Slice` — mỗi miền VSA phơi bày duy nhất `mod.rs` và tách `types.rs`, `domain.rs`, `repo.rs` (`SQL_*`), `handlers.rs` (0% SQL), `tests.rs`; `<= 400` dòng/file prod)**:
  - `server/gateway/src/middleware/**` (`mod.rs`, `real_ip.rs`, `rate_limit.rs` dùng `governor` GCRA có dọn nền bounded memory, `auth_jwt.rs` Ed25519 + `moka` `revoked_sessions` TTL 15m nạp lại từ `revoked_device_events` khi restart, `tests.rs`)
  - `server/gateway/src/modules/auth/**` *(register + `ALLOW_PUBLIC_SIGNUP`, login với Argon2id `Semaphore(2)` + progressive lockout + timing-safe, refresh rotation + reuse detection, logout, password change/forgot/reset)*
  - `server/gateway/src/modules/devices/**` *(GET/DELETE devices, đẩy sự kiện revoke + `FORCE_LOGOUT`)*
  - `server/gateway/src/modules/users/**`, `server/gateway/src/modules/invites/**` *(profile, username search tôn trọng `user_blocks`, invite create/redeem)*
  - `server/gateway/src/modules/probes/**` *(`/healthz` < 50 ms, `/readyz` check DB + `!is_draining`, `/metrics` OpenMetrics chỉ gắn loopback `127.0.0.1:9091`)*
  - `server/gateway/src/audit/**` (`mod.rs`, `repo.rs`, `tests.rs`), `server/gateway/src/admin_socket/**` *(Unix Socket `/run/chat-server/admin.sock` mode `0660`: `stats`, `kick`, `revoke`, `reset-password-token`, `config/reload`)*
  - `server/admin-cli/src/**` *(CLI `clap` giao tiếp Unix Socket + `SIGHUP`, tách file `<= 400` dòng + `tests.rs`)*
- **Tài liệu / Contract đầu vào**:
  - `api-design.md` §3.1, §3.2 (nhóm A, B, C, G), `database-design.md` §1.4, `coding-standards.md` §4–§5, `system-architecture.md` §2.4 & §4, `ADR-004`, `ADR-008`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy -p chat-gateway -p chat-admin-cli --all-targets -- -D warnings
  cargo test -p chat-gateway --lib middleware:: modules::auth:: modules::devices:: modules::users:: modules::invites:: modules::probes:: audit:: admin_socket::
  cargo test -p chat-admin-cli --lib
  bash scripts/check-dependency-policy.sh
  ```
  - **DoD**: Nhờ Pre-wired VSA Stubs từ `WP-00`, `cargo clippy` và `cargo test` biên dịch & kiểm chứng thật 100% mã nguồn của `WP-02`; 0 vi phạm ranh giới VSA (`handlers.rs`/`domain.rs` 0% `sqlx::query`, giao tiếp liên miền chỉ qua `mod.rs`) và trần `<= 400` dòng; `revoked_sessions` chặn đồng bộ mọi HTTP REST API trong 0ms cửa sổ mù; Argon2id khóa cứng `Semaphore(2)` (64 MB); Zero-PII unit test quét log JSON = 0 token/mật khẩu/email thô; `admin-cli` hỗ trợ đủ 5 lệnh vận hành.

#### `WP-03`: Server Gateway Binary WebSocket Hub, Slow-Consumer Backpressure & Circuit Breaker
- **Vai trò & Model thực thi**: `agile-developer` (Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-007` *(server WSS half — 2/5 SP)*, `US-039` *(5 SP)*, `US-040` *(drain coordinator — 5 SP)* — **12 SP**
- **Thư mục lát cắt độc quyền (`Directory-Scoped Slice` — mỗi file production `<= 400` dòng + `tests.rs` tách riêng)**:
  - `server/gateway/src/ws/mod.rs`, `server/gateway/src/ws/hub/**`, `server/gateway/src/ws/session/**` *(WS upgrade, 5s `ClientHello` timeout, `protocol_version` negotiation, `ForceLogout` ≤ 3s, `ServerDraining` jitter 1–15s, theo dõi in-flight tasks)*
  - `server/gateway/src/ws/send_queue/**` *(Byte-Budgeted Bounded Queue `64–128 KiB/conn` + `GlobalWsSendBufferBytes: AtomicUsize` trần 128 MiB/256 MiB, ưu tiên drop `TypingIndicator` trước khi ngắt Slow Consumer)*
  - `server/gateway/src/ws/codec/**` *(Protobuf `WireEnvelope` + `zstd` mức 3 cho frame ≥ 1 KiB, chặn cứng input > 256 KiB & giải nén > 1 MiB chống zip-bomb)*
  - `server/gateway/src/circuit_breaker/**` *(`mod.rs`, `domain.rs`, `tests.rs` — Circuit Breaker + explicit timeouts Connect ≤ 5s / Read ≤ 10s cho S3/SMTP/Push)*
- **Tài liệu / Contract đầu vào**:
  - `api-design.md` §2.1–§2.2 (`wire.proto`), `system-architecture.md` §2.4, §3.5 & §4, `ADR-001`, `ADR-003`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy -p chat-gateway --all-targets -- -D warnings
  cargo test -p chat-gateway --lib ws:: circuit_breaker::
  bash scripts/check-dependency-policy.sh
  ```
  - **DoD**: Biên dịch & chạy test thật 100% qua Pre-wired Stubs; 0 sử dụng `tokio::sync::mpsc::unbounded_channel` (khóa AST trong `clippy.toml`); 0 vi phạm trần `<= 400` dòng & 0 inline `mod tests {`; test chứng minh vượt `128 KiB/conn` hoặc `GlobalWsSendBufferCap` lập tức ngắt kết nối chậm và giải phóng đúng số byte về `AtomicUsize`; zip-bomb > 1 MiB bị từ chối với `PAYLOAD_TOO_LARGE`.

#### `WP-04`: Client `core-sdk` Storage Engine (`SqliteReadOnlyPool` Nội Bộ, WAL Single-Writer, FTS5 `vi_norm`) & OS Keychain `SecretStore`
- **Vai trò & Model thực thi**: `agile-developer` (Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-005` *(client keychain — 2/3 SP)*, `US-008` *(5 SP)*, `US-015` *(5 SP)* — **12 SP**
- **Thư mục lát cắt độc quyền (`Directory-Scoped Slice` — mỗi file production `<= 400` dòng + `tests.rs`/`*_tests.rs` tách riêng)**:
  - `core-sdk/src/storage/mod.rs`, `core-sdk/src/storage/factory.rs` (+ `factory_tests.rs`) *(`DbConnectionFactory` trên duy nhất `rusqlite 0.43.0`: private sandbox path, PRAGMAs chuẩn `WAL`, `busy_timeout=5000`, `mmap_size=0`, móc `PRAGMA key` sẵn cho feature `encrypted-db` GĐ4)*
  - `core-sdk/src/storage/writer/**` *(Dedicated Single-Writer OS Thread, bounded `mpsc`, `BEGIN IMMEDIATE`, gom lô 500–1.000 dòng/txn, tự động `wal_checkpoint(PASSIVE/TRUNCATE)` & `incremental_vacuum(200)`, tách sub-files `<= 400` dòng + `tests.rs`)*
  - `core-sdk/src/storage/reader/**` *(**`SqliteReadOnlyPool` nội bộ** safe Rust dùng `tokio::sync::Semaphore` + `Mutex<Vec<rusqlite::Connection>>` + `spawn_blocking`, 2–4 kết nối `SQLITE_OPEN_READ_ONLY` + `query_only=ON` mở trực tiếp qua `DbConnectionFactory` — **KHÔNG dùng `r2d2`/`r2d2_sqlite`** theo `BLK-G2-01`; phân trang `idx_messages_timeline_page` + `idx_messages_pending_outbox`, jump-to-context, tách sub-files `<= 400` dòng + `tests.rs`)*
  - **`core-sdk/src/storage/fts_vi.rs`** *(BẮT BUỘC giữ nguyên đúng đường dẫn — Module DUY NHẤT có `#[allow(unsafe_code)]` kèm comment `// SAFETY:`: Custom FTS5 tokenizer `vi_norm` dùng `unicode-normalization` NFD + ánh xạ `đ/Đ → d`, giữ đúng byte offset gốc cho `snippet()`, cùng `sanitize_fts5_query(input) -> Option<String>` trả sớm `Ok(vec![])` không gọi SQLite khi 0 token hợp lệ theo `MED-G2-04`)* + **`core-sdk/src/storage/fts_vi_tests.rs`** tách riêng
  - `core-sdk/src/storage/migrations.rs` (+ `migrations_tests.rs`) *(DDL Client SQLite đầy đủ theo `database-design.md` §2.3 với PK có `timeline_epoch`, `seq_sub_order`, ràng buộc **`chk_messages_marker_seq`** `CHECK ((seq_sub_order = 0) OR (seq_sub_order = 1 AND seq_id IS NOT NULL))` theo `HRK-G2-02`, trigger FTS5 `ai`/`au`/`ad`)*
  - `core-sdk/src/secrets/**` *(trait `SecretStore`, Desktop `keyring` + fallback RAM-only cảnh báo khi thiếu `libsecret`, Mobile callback hook, `Zeroize`, tách `tests.rs`)*
- **Tài liệu / Contract đầu vào**:
  - `database-design.md` §2.1–§2.4, `coding-standards.md` §3.1, `system-architecture.md` §2.5 & §4, `ADR-002`, `G1-D4`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy -p core-sdk --all-targets -- -D warnings
  cargo test -p core-sdk --lib storage:: secrets::
  bash scripts/check-dependency-policy.sh
  ```
  - **DoD**: Giữ đúng đường dẫn `core-sdk/src/storage/fts_vi.rs` (+ `fts_vi_tests.rs`), 0 vi phạm trần `<= 400` dòng & 0 inline `mod tests {`; stress test nội bộ ghi lô 5.000 tin song song 4 luồng đọc qua `SqliteReadOnlyPool` đạt **`SQLITE_BUSY = 0`**; test FTS5 `vi_norm` tìm `"dong bo"`, `"dong ho"`, ký tự đặc biệt (`"`, `*`, `OR`, `-`) khớp 100% với *"đồng bộ dữ liệu ĐỒNG HỒ"*, chuỗi toàn ký tự đặc biệt `"*** --- ???"` trả `Ok(vec![])` không lỗi cú pháp, và trả 0 kết quả sau khi cập nhật `revoked_at_ms`; test `chk_messages_marker_seq` từ chối chèn marker có `seq_id = NULL`.

#### `WP-05`: Hạ Tầng Triển Khai VPS 2 GB, Docker Compose Local/CI (PostgreSQL 18.7 `PGDATA` + MinIO), Nginx L4 SNI, Systemd & Backup Drill
- **Vai trò & Model thực thi**: `agile-devops` — **`gemini-4-hydrogen-high`** | **Workspace**: `share`
- **User Stories & SP**: Hạ tầng vận hành & kiểm chứng tải cho `US-040`, `US-041`, `US-042` *(SP đã hạch toán ở `WP-02`/`WP-03`; `WP-05` bàn giao toàn bộ artifact Ops/Infra)*
- **File / Thư mục độc quyền được tạo / sửa**:
  - `deploy/docker-compose.yml` *(PostgreSQL **`18.7`** mount chuẩn `/var/lib/postgresql` với **`PGDATA=/var/lib/postgresql/18/docker`** — **tuyệt đối KHÔNG mount `/var/lib/postgresql/data`** theo `BLK-G2-03`, cấu hình `shared_buffers=256MB`, `max_connections=25`, `wal_compression=zstd`; MinIO/Silo S3 local kèm auto-init bucket, Lifecycle 14 ngày cho prefix `msg/` và Response Header Rule `X-Content-Type-Options: nosniff` theo `HRK-G2-01`; Nginx `1.30.7+`)*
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

### Wave 2 — `GĐ1b` VSA Domain Modules, `core-sdk` Sync/Media & Flutter FSD UI *(3 Workers song song trên `workspace: "share"` — 0% File Collision)*

#### `WP-06`: Server `GĐ1b` — Group RBAC, `user_blocks` (`G1-D3`), Edit/Revoke Tombstone & S3/R2 Presigned Media (Atomic Quota + Thumbnail Guard)
- **Vai trò & Model thực thi**: `agile-developer` (Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-004` *(5 SP)*, `US-010` *(3 SP)*, `US-011` *(5 SP)*, `US-012` *(server half — 3/5 SP)* + nền tảng `user_blocks` của `US-006` (`G1-D3`) — **16 SP**
- **Thư mục lát cắt độc quyền (`Directory-Scoped Slice` — mỗi miền VSA tách `mod.rs`, `types.rs`, `domain.rs`, `repo.rs` (`SQL_*`), `handlers.rs` (0% SQL), `tests.rs`; `<= 400` dòng/file prod)**:
  - `server/gateway/src/modules/conversations/**` *(CRUD hội thoại 1-1/nhóm, RBAC `OWNER`/`ADMIN`/`MEMBER`, chống IDOR `403`, chuyển quyền `OWNER` khi rời nhóm `?successor_user_id`, ghi `ConversationEvent` vào `MessageItem.system_event`)*
  - `server/gateway/src/modules/blocks/**` *(`GET/POST/DELETE /api/v1/users/blocks`, chặn gửi tin 1-1 & phát `UserBlockSyncEvent` + Audit Log theo `G1-D3`)*
  - `server/gateway/src/modules/media/**` *(`POST /media/presign-upload` thực thi **Atomic Quota Reservation** `ON CONFLICT DO UPDATE ... WHERE used_bytes + EXCLUDED.used_bytes <= 104857600` kèm rollback hoàn quota nếu hủy/timeout theo `HRK-G2-01`; `POST /media/{id}/complete` gọi `HEAD` + `Range 0-8191` kiểm tra Magic Bytes bằng `infer` cho **cả tệp chính lẫn `thumbnail_object_key` (≤ 512 KiB)** + `DeleteObject` cả 2 nếu giả mạo; `GET /media/{id}/download-url` chỉ ký SigV4 `response-content-disposition` & `response-content-type` — không nhét `X-Content-Type-Options` vào chuỗi ký SigV4, `410 MEDIA_EXPIRED`; và 2 route `LocalFsStorage` stream ≤ 64 KiB kèm `X-Content-Type-Options: nosniff`)*
  - `server/sync-engine/src/tombstone/**` *(tách `mod.rs`, `domain.rs` 0% SQL, `repo.rs` hằng số `SQL_*` — Edit trong cửa sổ 24h & Revoke đánh trúng `PRIMARY KEY (conversation_id, timeline_epoch, seq_id, created_at)` kèm Partition Pruning biên ngày `[-1d, +2d]` theo `BLK-G2-03`; xóa cả tệp chính lẫn `thumbnail_object_key` qua `ObjectStorage` + ghi `message_tombstones` 90–180 ngày có `id BIGINT IDENTITY`, `tests.rs`)*
  - `server/sync-engine/src/group_fanout/**` *(tách `mod.rs`, `domain.rs`, `repo.rs`, `tests.rs` — phân phối tin nhóm ≤ 50 online & Self Multi-Device Echo không tăng `unread_count`)*
- **Tài liệu / Contract đầu vào**:
  - `api-design.md` §2.2 (`messaging.proto`) & §3.2 (nhóm C, D, E), `database-design.md` §1.4, `system-architecture.md` §2.4, §3.3 & §4, `ADR-003`, `G1-D2`, `G1-D3`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy -p chat-gateway -p chat-sync-engine --all-targets -- -D warnings
  cargo test -p chat-sync-engine --lib tombstone:: group_fanout::
  cargo test -p chat-gateway --lib modules::conversations:: modules::blocks:: modules::media::
  bash scripts/check-dependency-policy.sh
  ```
  - **DoD**: Biên dịch & test thật 100% qua Pre-wired VSA Stubs; 0 vi phạm ranh giới VSA & trần `<= 400` dòng; chống IDOR 100%; `user_blocks` chặn triệt để nhắn tin 1-1; Atomic Quota Reservation chặn race condition 50 req song song; Magic Bytes chặn giả mạo cả tệp chính lẫn `thumbnail_object_key`; SigV4 Presigned GET hợp chuẩn S3/R2 không lỗi `403 SignatureDoesNotMatch`; Edit/Revoke đánh trúng PK phân vùng.

#### `WP-07`: Client `core-sdk` Transport (WSS `rustls` + `zstd`), Offline Outbox, Batched Watermark Sync & Media Streaming (2-Way Image Bomb Guard)
- **Vai trò & Model thực thi**: `agile-developer` (Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-007` *(client WSS — 3/5 SP)*, `US-009` *(client Optimistic/Outbox — 2/5 SP)*, `US-012` *(client Image Bomb 2 chiều & HTTP/2 stream — 2/5 SP)*, `US-016` *(5 SP)* — **12 SP** *(kèm tích hợp client cho `US-010`, `US-011`, `US-013`, `US-014`)*
- **Thư mục lát cắt độc quyền (`Directory-Scoped Slice` — mỗi file production `<= 400` dòng + `tests.rs`/`*_tests.rs` tách riêng)**:
  - `core-sdk/src/transport/**` (`mod.rs`, `ws_client/**` dùng `tokio-tungstenite` + `rustls-tls-webpki-roots` + `tests.rs`, `http_client/**` dùng `reqwest` HTTP/2 `rustls-tls` hỗ trợ đủ 9 nhóm REST gồm `auth/config`, `users/me`, `blocks`, `invites`, `conversations` details/update/members + `tests.rs`, `backoff.rs` + `backoff_tests.rs` Truncated Exponential Backoff 500 ms → 30s + Full Jitter ±30%, `ack_batcher.rs` + `ack_batcher_tests.rs` gom `BatchReadAck` cửa sổ 50–150 ms)
  - `core-sdk/src/sync/**` (`mod.rs`, `outbox/**` UUIDv7 + Per-room FIFO + Permanent Error Isolation cho `403` + `tests.rs`, `watermark_sync/**` 1 khung `SyncWatermarksRequest` nén `zstd` gửi `last_tombstone_id` + `last_edit_cursor_ms`, xử lý `removed_conversation_ids` → phát `CoreEvent::ConversationRemoved`, `edited_messages` → cập nhật SQLite & FTS5, `MessageItem.system_event` → cập nhật `conversation_members_cache`, Gap-Fill `[103..104]`, idempotent `SYNC_GAP_EXPIRED` với `seq_id = min_retained - 1`, `TIMELINE_EPOCH_RESET` với `seq_id = server_head_seq`, tự đọc `(timeline_epoch, seq_id, created_at_ms)` từ SQLite khi gửi `EditMessageRequest`/`RevokeMessageRequest` + `tests.rs`)
  - `core-sdk/src/media/**` (`mod.rs`, `image_guard.rs` + `image_guard_tests.rs` bắt buộc kiểm tra `image::image_dimensions()` **cả 2 chiều gửi đi & tải từ mạng về**: từ chối ảnh `> 8192 × 8192 px` và thumbnail `> 1024 × 1024 px` trước khi cấp phát bitmap theo `HRK-G2-01` + nén ảnh/thumbnail, `transfer/**` stream trực tiếp từ/ra đĩa ≤ 64 KiB lên Presigned PUT/GET URL & LRU cache eviction + `tests.rs`)
- **Tài liệu / Contract đầu vào**:
  - `api-design.md` §2 & §4, `system-architecture.md` §2.5, §3.1–§3.3 & §4, `ADR-003`, `ADR-006`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy -p core-sdk --all-targets -- -D warnings
  cargo test -p core-sdk --lib transport:: sync:: media::
  bash scripts/check-dependency-policy.sh
  ```
  - **DoD**: 0 vi phạm trần `<= 400` dòng & 0 inline `mod tests {`; unit test chứng minh ảnh `8193 × 100 px` (cả gửi đi lẫn tải về) và thumbnail `1025 × 100 px` bị từ chối trước khi decode; đồng bộ `edited_messages` & `removed_conversation_ids` cập nhật đúng SQLite + FTS5; Outbox cô lập lỗi `403`; Backoff có jitter ±30% và reset tức thì khi `on_network_changed`.

#### `WP-08`: Flutter 5-OS UI Theo Chuẩn FSD 6 Tầng (Riverpod + `go_router`) & Widget Tests cho Toàn Bộ GĐ1 (Đủ 9 Hàm FRB v2 Mới)
- **Vai trò & Model thực thi**: `agile-developer` (Chuẩn) — **`gemini-4-hydrogen-high`** | **Workspace**: `share`
- **User Stories & SP**: Tầng giao diện Reactive View FSD 6 tầng + Widget Tests cho toàn bộ 23 Stories GĐ1 (`US-001`..`US-005`, `US-008`..`US-016` + UI Chặn người dùng `G1-D3`) *(SP chức năng đã hạch toán theo từng US ở các WP trên; `WP-08` khóa giao diện & UX DoD)*
- **Thư mục lát cắt độc quyền (`Directory-Scoped Slice` — tuân thủ nghiêm FSD 6 tầng 1 chiều `app -> pages -> widgets -> features -> entities -> shared`, mỗi file production `<= 400` dòng, hàm `<= 60` dòng)**:
  - `client/lib/app/**` *(Tầng 6: `app.dart`, `router.dart`, `theme.dart`, `ProviderScope`)*
  - `client/lib/pages/**` *(Tầng 5: Route-level screens cho `auth/`, `chat/`, `contacts/`, `settings/` ghép từ `widgets/` và `features/`)*
  - `client/lib/widgets/**` *(Tầng 4: Composite UI tái sử dụng xuyên trang — sync status banner, dialogs, conversation header)*
  - `client/lib/features/auth/**` *(Tầng 3: Login, Register gọi `get_auth_config` tôn trọng `allow_public_signup`, Forgot/Reset/Change Password, Device Management + cảnh báo self-revoke — cấm import `features/{chat,contacts,settings}`)*
  - `client/lib/features/chat/**` *(Tầng 3: Conversation List Cold-Start 0ms + xử lý `ConversationRemoved`, Chat Room với Optimistic status `SENDING`/`FAILED`, dấu mốc `SYNC_GAP_EXPIRED`/`TIMELINE_EPOCH_RESET`, Group Details/Update/Add Members + hiển thị `MessageItem.system_event`, Edit/Revoke menu, FTS5 Search highlight + Jump-to-Context, Media picker truyền `file_path` + Media viewer hiện `MEDIA_EXPIRED` sạch)*
  - `client/lib/features/contacts/**` *(Tầng 3: Profile `get_my_profile`/`update_my_profile` kèm avatar, Username Search, Invite `create_invite`/`redeem_invite`, Block/Unblock UI + `list_blocked_users` theo `G1-D3`)*
  - `client/lib/features/settings/**` *(Tầng 3: Diagnostics export, Storage maintenance trigger, Linux keyring warning banner)*
  - `client/lib/entities/**` *(Tầng 2: Domain UI models & read state cho `user/`, `conversation/`, `message/`, `device/`, `media/`)*
  - `client/lib/shared/{sdk/sdk_interface.dart,l10n/**,ui/**,platform/**}` *(Tầng 1: `sdk_interface.dart` ánh xạ **100% đầy đủ** contract `api-design.md` §4.2 gồm đủ 9 hàm mới `HRK-G2-03` và `CoreEvent::{ConversationRemoved, ConversationMembersChanged}` để test bằng `mocktail` trước Wave 3; KHÔNG sửa `client/lib/shared/sdk/sdk_bridge_provider.dart` thuộc `WP-10`)*
  - `client/test/**` *(Riverpod `ProviderContainer` + Widget tests `*_test.dart` tách theo từng slice/tầng FSD bằng `mocktail`)*
- **Tài liệu / Contract đầu vào**:
  - `api-design.md` §4–§5 (17 `ErrorCode`, 9 hàm mới `HRK-G2-03` & `user_hint_key`), `coding-standards.md` §1–§3.3 & §6, `system-architecture.md` §2.5 & §4, `ADR-006`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  bash scripts/check-dependency-policy.sh
  cd client && dart format --line-length=100 --output=none --set-exit-if-changed lib test
  cd client && flutter analyze --fatal-infos --fatal-warnings
  cd client && flutter test --reporter expanded
  ```
  - **DoD**: Duy nhất `flutter_riverpod`, 0 import cấm (`sqflite`/`drift`/`dio`/`http`), 0 vi phạm chiều phụ thuộc FSD 6 tầng & cấm cross-slice `features/`, 0 tệp ngoài `shared/sdk/` import `src/rust/`, 0 file production `> 400` dòng, 100% `StreamProvider.autoDispose` + `ref.select()`, 0 `print()`, 100% Widget & Provider tests xanh dưới `analysis_options.yaml` Flutter 3.50.

---

### Wave 3 — Entrypoint Wiring, FRB v2 Codegen & 5-OS Compile Check *(2 Workers song song tách Server vs Client — 0% File Collision)*

#### `WP-09`: Đấu Nối Rust Server Modular Monolith (`main.rs`, `modules/mod.rs`, `SIGHUP`/`SIGTERM` Drain, Integration Tests Theo Miền & `.sqlx` Offline Cache)
- **Vai trò & Model thực thi**: `agile-developer` (Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories & SP**: Tích hợp hoàn chỉnh phía Server cho toàn bộ 23 Stories GĐ1 (`US-001`..`US-005`, `US-009`..`US-014`, `US-034`..`US-036`, `US-038`..`US-042` + `user_blocks`)
- **File / Thư mục độc quyền được tạo / sửa**:
  - `server/gateway/src/{main.rs,lib.rs,state.rs}` *(ghép toàn bộ router + Tower middleware chain + WS `/v1/ws` + loopback `/metrics` `127.0.0.1:9091` + Unix Socket `admin.sock` + `SIGHUP` `ArcSwap` reload + `SIGTERM` Graceful Shutdown 30s; mỗi file production `<= 400` dòng, hàm `<= 60` dòng)*
  - `server/gateway/src/modules/mod.rs` *(cửa ngõ tổng hợp router của đủ 8 miền VSA `{auth,devices,users,blocks,invites,conversations,media,probes}`)*
  - `server/sync-engine/src/lib.rs` *(export đầy đủ 6 sub-modules `broker`, `seq_allocator`, `watermark`, `tombstone`, `group_fanout`, `ttl_gc`)*
  - `server/gateway/tests/{common/**,auth_test.rs,conversations_test.rs,sync_test.rs,media_test.rs,ops_test.rs}` *(tách theo miền nghiệp vụ, **mỗi file `<= 400` dòng**: `common/` test harness, `auth_test.rs` Auth/Revoke/Devices, `conversations_test.rs` Conversations/Blocks/Invites/RBAC, `sync_test.rs` Watermark/Tombstone/Idempotency, `media_test.rs` Presign/Atomic Quota/Magic Bytes/LocalFs, `ops_test.rs` Probes/Metrics/AdminSocket/Drain)*
  - `.sqlx/**` *(tạo bởi `cargo sqlx prepare --workspace` cho `SQLX_OFFLINE=true`)*
- **Tài liệu / Contract đầu vào**:
  - `system-architecture.md` §2.4, §3.5 & §4, `api-design.md` §3, `coding-standards.md` §8.1.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy --workspace --all-targets --all-features -- -D warnings
  SQLX_OFFLINE=true cargo check --workspace --all-targets
  cargo test --workspace --lib --bins
cargo test --workspace --doc
  bash scripts/check-dependency-policy.sh
  ```
  - **DoD**: Toàn bộ Rust Server biên dịch không 1 warning với `SQLX_OFFLINE=true`; 0 vi phạm chính sách kiến trúc VSA & trần `<= 400` dòng (`check-dependency-policy` exit `0`); khởi chạy sạch với `deploy/docker-compose.yml` (Postgres 18.7 + MinIO/Silo), chạy migration tự động và pass toàn bộ 5 miền integration tests (`auth_test`, `conversations_test`, `sync_test`, `media_test`, `ops_test`) cùng smoke test `/healthz`, `/readyz`, `SIGTERM` drain.

#### `WP-10`: Đấu Nối `core-sdk` FRB v2 Facade Theo Miền (`api/**`), Chạy `flutter_rust_bridge_codegen` & Kiểm Chứng Cross-Compile 5 OS
- **Vai trò & Model thực thi**: `agile-developer` (Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories & SP**: Tích hợp hoàn chỉnh Client `core-sdk` ↔ Flutter (`US-007`, `US-008`, `US-012`, `US-015`, `US-016` + toàn bộ FRB v2 API GĐ1)
- **File / Thư mục độc quyền được tạo / sửa**:
  - `core-sdk/src/lib.rs`
  - `core-sdk/src/api/**` — **bắt buộc tách theo miền nghiệp vụ**: `mod.rs`, `dto.rs`, `auth.rs`, `conversations.rs`, `messages.rs`, `media.rs`, `contacts.rs`, `system.rs`, `tests.rs` *(**cấm dồn vào 1 file > 400 dòng!**; mọi file production `<= 400` dòng, hàm `<= 60` dòng; triển khai đủ signature `#[frb]` theo `api-design.md` §4.2 gồm đủ 9 hàm `get_auth_config`, `get_my_profile`, `update_my_profile`, `list_blocked_users`, `create_invite`, `redeem_invite`, `get_conversation_details`, `update_conversation`, `add_conversation_members` cùng DTO & `CoreEvent::{ConversationRemoved, ConversationMembersChanged}`; chỉ truyền DTO nhẹ & `file_path`)*
  - `flutter_rust_bridge.yaml`
  - `client/lib/src/rust/**` *(mã tự sinh bởi `flutter_rust_bridge_codegen generate` — miễn trừ trần 400 dòng)*
  - `client/lib/shared/sdk/sdk_bridge_provider.dart` *(nối `CoreSdkInterface` tới implementation thật của FRB v2 — nằm trong `shared/sdk/`, cửa ngõ DUY NHẤT được phép import `package:chat_client/src/rust/**`)*
- **Tài liệu / Contract đầu vào**:
  - `api-design.md` §4–§5, `coding-standards.md` §3.1–§3.3 & §8.2–§8.4, `system-architecture.md` §2.5 & §4, `G1-D4`.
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
  - **DoD**: Mọi file production trong `core-sdk/src/api/**` đạt `<= 400` dòng và tách riêng `tests.rs`; 0 drift sau `flutter_rust_bridge_codegen generate`; 0 vi phạm ranh giới FSD (chỉ `client/lib/shared/sdk/**` import `src/rust/**`); `scripts/ci-cross-compile-5os.{ps1,sh}` xác nhận biên dịch chéo xanh trên đủ 5 target OS (`x86_64-pc-windows-msvc`, `x86_64-unknown-linux-gnu`, `aarch64-apple-darwin`, `aarch64-linux-android`, `aarch64-apple-ios`) theo `G1-D4`.

---

### Wave 4 — Kiểm Định Độc Lập & Phản Biện Gate 3 *(Chạy tuần tự: `WP-11` → `WP-12`)*

#### `WP-11`: Kiểm Định Độc Lập Toàn Diện GĐ1 (Bộ Tài Liệu QA Chuẩn, Integration/E2E/Security Tests Theo Slice, `SQLITE_BUSY = 0` & Load Test VPS 2 GB)
- **Vai trò & Model thực thi**: `agile-qa` — **`gemini-4-carbon-medium`** *(dự phòng: `gemini-4-argon-high`, tách biệt hoàn toàn với nhánh viết code `neon`/`hydrogen`)* | **Workspace**: `inherit`
- **User Stories & SP**: Kiểm định độc lập toàn bộ **23 Stories GĐ1 (`GĐ1a` + `GĐ1b`, 103 SP)** + `user_blocks` (`G1-D3`)
- **File / Thư mục độc quyền được tạo / sửa**:
  - **Bộ tài liệu chuẩn `docs/05-quality-assurance/` (bắt buộc xuất bản đầy đủ cả 5 tệp)**:
    - `docs/05-quality-assurance/test-plan.md` *(Chiến lược kiểm thử, phạm vi 23 Stories GĐ1, môi trường PG18+MinIO/Silo, tiêu chí Entry/Exit)*
    - `docs/05-quality-assurance/test-cases.md` *(Ma trận Test Cases AAA truy vết 1-1 tới `US-001`..`US-042` & `G1-D2`/`G1-D3`/`G1-D4`)*
    - `docs/05-quality-assurance/bug-reports.md` *(Nhật ký lỗi, mức độ Sev-1..Sev-4, trạng thái đóng/mở và kiểm chứng tái lập)*
    - `docs/05-quality-assurance/dod-verification.md` *(Bảng đối soát Global DoD 6 tiêu chí + kiểm toán kiến trúc 3 cấp & trần 400 dòng)*
    - `docs/05-quality-assurance/test-reports/phase-1-qa-report.md` *(Báo cáo kết quả thực thi, số liệu benchmark RAM/Latency/`SQLITE_BUSY = 0` và khuyến nghị Gate 3)*
  - **Bộ kiểm thử Integration / E2E / Security bổ sung tách theo từng slice** (`server/gateway/tests/**`, `server/sync-engine/tests/**`, `core-sdk/tests/**`, `client/test/integration/**` — mỗi file `<= 400` dòng, không gộp monolithic test file)
- **Tài liệu / Contract đầu vào**:
  - `product-backlog.md` (AC của 23 Stories GĐ1), `project-charter.md` §3.1 (Exit Criteria GĐ1), `coding-standards.md` §6 & §8, `system-architecture.md` §2.4–§2.5 & §4–§5, `database-design.md`, `api-design.md`.
- **Hạng mục & Bộ lệnh kiểm chứng bắt buộc**:
  ```bash
  # 1. Tĩnh, Kiến trúc VSA/FSD & Bảo mật phụ thuộc
  cargo fmt --all -- --check
  cargo clippy --workspace --all-targets --all-features -- -D warnings
  SQLX_OFFLINE=true cargo check --workspace --all-targets
  cargo audit
  bash scripts/check-dependency-policy.sh
  bash scripts/ci-cross-compile-5os.sh

  # 2. Tích hợp Docker PostgreSQL 18.7 (PGDATA chuẩn) + MinIO/Silo (S3/R2 local)
  docker compose -f deploy/docker-compose.yml up -d
  cargo test --workspace --tests

  # 3. Flutter UI FSD & FFI drift
  flutter_rust_bridge_codegen generate && git diff --exit-code client/lib/src/rust/
  cd client && dart format --line-length=100 --output=none --set-exit-if-changed lib test && flutter analyze --fatal-infos --fatal-warnings && flutter test --reporter expanded
  ```
  - **Ma trận Kiểm chứng Bắt buộc phải ghi nhận số liệu thực trong bộ tài liệu QA**:
    1. **Kiến trúc 3 Cấp & Policy Gate**: `check-dependency-policy.{ps1,sh}` exit `0` — 0 file production `> 400` dòng, 0 inline `mod tests {`, 0 file rác `utils/helpers`, 0 vi phạm VSA Backend (`mod.rs` duy nhất, `handlers`/`domain` 0% `sqlx::query`), 0 vi phạm FSD 6 tầng Flutter (`shared/sdk/` là cổng duy nhất vào `src/rust/`), `unsafe_code` chỉ tồn tại tại `core-sdk/src/storage/fts_vi.rs`.
    2. **SQLite Concurrency & FTS5**: Ghi lô 5.000 tin song song 4 luồng đọc qua `SqliteReadOnlyPool` → **`SQLITE_BUSY = 0`**; FTS5 `vi_norm` trên 100.000 tin (gồm `đ/Đ ↔ d`) P95 ≤ 30 ms Desktop / ≤ 60 ms Mobile; truy vấn toàn ký tự đặc biệt `"*** --- ???"` trả `Ok(vec![])` không lỗi cú pháp; Cold-start ≤ 800 ms / ≤ 1.000 ms.
    3. **Sync & Data Integrity**: Idempotency `client_msg_id` xuyên 00:00 UTC = 0 tin trùng; phòng im lặng > 30 ngày sau `DROP PARTITION` (< 50 ms) trả `UP_TO_DATE` (0 báo động giả); thiết bị offline nhận đủ **`edited_messages`** (`last_edit_cursor_ms`), **`removed_conversation_ids`**, và **`RevocationTombstone`** (`last_tombstone_id`) xóa sạch FTS5 sau TTL; chạy `restore-with-epoch-bump.sh` xác nhận `TIMELINE_EPOCH_RESET` tự phục hồi và dấu mốc UI không trùng (`chk_messages_marker_seq`).
    4. **Security & Zero-PII**: Thu hồi thiết bị chặn ngay **cả WS (≤ 3s) lẫn mọi HTTP API (401 `SESSION_REVOKED`)**; Login flood 100 req đồng thời giữ RAM Argon2id ≤ 64 MB; Slow-Consumer 20% kết nối nghẽn giữ Global WS Buffer ≤ 128 MB; bắn song song 50 req `POST /presign-upload` xác minh **Atomic Quota Reservation** không vượt 100 MiB/ngày; Image Bomb `> 8192×8192` & Thumbnail `> 1024×1024` (cả gửi & nhận) + Magic Bytes giả mạo bị chặn; quét log JSON = **0% PII**; `/metrics` bị Nginx chặn `403`/`404` từ ngoài.
    5. **Tải VPS 2 GB & Nghiệm thu 5 OS (`G1-D4`)**: Load test 2.000 WS, 100–150 msg/s đạt Peak RSS ≤ 1.400 MB, 1-1 P95 ≤ 150 ms, Graceful Shutdown 0% mất tin đã ACK; nghiệm thu máy thật ưu tiên **Windows + Ubuntu Desktop + Android** (Idle RAM đo bằng `Private WS`/`Pss` ≤ 120 MB Desktop / ≤ 90 MB Mobile).

#### `WP-12`: Phản Biện Độc Lập & Rà Soát Gate 3 Giai Đoạn 1
- **Vai trò & Model thực thi**: `agile-critic` — **`gemini-4-carbon-high`** | **Workspace**: `inherit`
- **User Stories & SP**: Phản biện độc lập toàn bộ sản phẩm bàn giao GĐ1 trước khi trình người dùng duyệt **Gate 3 (GĐ1)**.
- **File / Thư mục độc quyền được tạo / sửa**:
  - `docs/05-quality-assurance/critique-reviews/gate-3-phase-1-critique.md`
- **Tài liệu / Contract đầu vào**:
  - Toàn bộ mã nguồn GĐ1, đủ 5 tài liệu QA từ `WP-11` (`test-plan.md`, `test-cases.md`, `bug-reports.md`, `dod-verification.md`, `phase-1-qa-report.md`), `agile-state.md`, `coding-standards.md`, `system-architecture.md`, `database-design.md`, `api-design.md`.
- **Tiêu chí hoàn thành (DoD)**:
  - Xác nhận không còn lỗi `BLOCKER` / `HIGH` (bảo mật, rò rỉ bộ nhớ, lệch contract, vi phạm `A1`–`A4` / `G1-D1`..`G1-D4`, vi phạm kiến trúc 3 cấp VSA/FSD & trần 400 dòng), đóng dấu `[APPROVED FOR GATE]` để Scrum Master cập nhật `agile-state.md` và trình người dùng duyệt **Gate 3 (GĐ1)**.

---

## 5. Ma Trận Kiểm Toán Không Xung Đột Tệp Theo Từng Wave (Zero File-Collision Audit)

Bảng dưới đây xác nhận **0% xung đột sửa chung tệp** giữa bất kỳ cặp worker nào chạy song song trong cùng một Wave ở Giai đoạn 1 nhờ phân rã **Directory-Scoped Slice (`/**`)**:

| Wave | Các WP chạy song song | Kiểm chứng các tệp nhạy cảm dùng chung (`Cargo.toml`, `pubspec.yaml`, `main.rs`, `modules/mod.rs`, `api/**`, `src/rust/**`, `flutter_rust_bridge.yaml`) | Trạng thái xung đột |
| :---: | :--- | :--- | :---: |
| **Wave 0** | `WP-00` *(đơn luồng)* | Độc quyền khóa cứng `Cargo.toml` (MSRV `1.94.0`, không `r2d2_sqlite`), `Cargo.lock`, sub-crate `Cargo.toml`, **Pre-wired VSA/FSD Stubs** (`lib.rs`, `modules/mod.rs`, `core-sdk/src/*/mod.rs`), `proto/**`, `server/common/**` (`storage/{mod,s3,local_fs,tests}.rs` + `*_tests.rs`), `server/migrations/**`, `client/pubspec.yaml`, khung FSD `client/lib/{app,pages,widgets,features,entities,shared}/`, `scripts/check-dependency-policy.{ps1,sh}`, `scripts/ci-cross-compile-5os.{ps1,sh}`. | **0% (Tuần tự)** |
| **Wave 1** | `WP-01`, `WP-02`, `WP-03`, `WP-04`, `WP-05` | Không WP nào sửa `Cargo.toml`, `pubspec.yaml`, `main.rs`, `modules/mod.rs`, `api/**`. Phân vùng lát cắt `/**` cứng: `sync-engine/src/{broker,seq_allocator,watermark,ttl_gc}/**` (`WP-01`) vs `gateway/src/{middleware,modules/{auth,devices,users,invites,probes},audit,admin_socket}/**` + `admin-cli/src/**` (`WP-02`) vs `gateway/src/{ws/{mod.rs,hub,session,send_queue,codec},circuit_breaker}/**` (`WP-03`) vs `core-sdk/src/{storage/{mod.rs,factory*,writer,reader,fts_vi*,migrations*},secrets}/**` (`WP-04`) vs `deploy/**` + `scripts/{synthetic-probe,load-test}` (`WP-05`). | **0% Xung đột** |
| **Wave 2** | `WP-06`, `WP-07`, `WP-08` | Không WP nào sửa `Cargo.toml`, `pubspec.yaml`, `main.rs`, `modules/mod.rs`, `api/**`, `client/lib/src/rust/**`, `client/lib/shared/sdk/sdk_bridge_provider.dart`. Phân vùng lát cắt `/**` cứng: `gateway/src/modules/{conversations,blocks,media}/**` + `sync-engine/src/{tombstone,group_fanout}/**` (`WP-06`) vs `core-sdk/src/{transport,sync,media}/**` (`WP-07`) vs `client/lib/{app,pages,widgets,features,entities,shared/{sdk/sdk_interface.dart,l10n,ui,platform}}/**` + `client/test/**` (`WP-08`). | **0% Xung đột** |
| **Wave 3** | `WP-09`, `WP-10` | `WP-09` độc quyền đấu nối Server (`server/gateway/src/{main.rs,lib.rs,state.rs}`, `server/gateway/src/modules/mod.rs`, `server/sync-engine/src/lib.rs`, `server/gateway/tests/{common,auth_test.rs,conversations_test.rs,sync_test.rs,media_test.rs,ops_test.rs}`, `.sqlx/**`); `WP-10` độc quyền đấu nối Client (`core-sdk/src/lib.rs`, `core-sdk/src/api/{mod,dto,auth,conversations,messages,media,contacts,system,tests}.rs`, `flutter_rust_bridge.yaml`, `client/lib/src/rust/**`, `client/lib/shared/sdk/sdk_bridge_provider.dart`). Hai phía tách biệt hoàn toàn. | **0% Xung đột** |
| **Wave 4** | `WP-11` → `WP-12` *(tuần tự)* | `WP-11` xuất bản bộ 5 tài liệu `docs/05-quality-assurance/{test-plan,test-cases,bug-reports,dod-verification}.md` + `test-reports/phase-1-qa-report.md` và tests tích hợp/E2E/Security tách theo slice; `WP-12` ghi `docs/05-quality-assurance/critique-reviews/gate-3-phase-1-critique.md`. | **0% (Tuần tự)** |

---

## 6. Tiêu Chí Hoàn Thành Chung (Global Definition of Done — Áp Dụng Mọi Sprint)

Một Work Package hoặc Sprint chỉ được coi là **DONE** khi thỏa mãn đồng thời 6 điều kiện:
1. **Đủ Acceptance Criteria**: 100% kịch bản *Happy Path*, *Edge Cases* và *Offline/Failure Handling* của các `US-xxx` liên quan đều có test tự động bao phủ theo chuẩn AAA (`Arrange – Act – Assert`), đặt trong tệp test tách riêng (`tests.rs` / `*_tests.rs` / `tests/**` / `*_test.dart`).
2. **Xanh Bộ Lệnh Kiểm Định & Kỷ Luật Kiến Trúc 3 Cấp (`coding-standards.md` §8)**: `cargo fmt`, `cargo clippy -D warnings` (kèm ngưỡng `Cognitive Complexity <= 15`, hàm `<= 60` dòng), `SQLX_OFFLINE=true cargo check`, `cargo test`, `dart format`, `flutter analyze --fatal-infos --fatal-warnings`, `flutter test`, `flutter_rust_bridge_codegen` drift check, `scripts/check-dependency-policy.{ps1,sh}` (0 file production `> 400` dòng, 0 inline `mod tests {`, 0 junk-drawer, 0 vi phạm VSA Backend / FSD 6 tầng Flutter) và `scripts/ci-cross-compile-5os.{ps1,sh}` đều exit code `0`.
3. **Không Lệch Hợp Đồng**: Schema SQL, Protobuf `.proto`, HTTP REST routes, 17 `ErrorCode`, FRB v2 signatures và đường dẫn ngoại lệ `unsafe_code` duy nhất `core-sdk/src/storage/fts_vi.rs` khớp 100% với `database-design.md`, `api-design.md` và `system-architecture.md`.
4. **Đạt Ngân Sách Tài Nguyên & Bảo Mật**: Không phá vỡ trần RAM/CPU/Disk theo phân tầng VPS 2 GB / 4 GB và Client 5 OS; 0% PII trong log JSON; 0 lỗi `SQLITE_BUSY`.
5. **Tuân Thủ Git & Truy Vết**: Commit theo Conventional Commits (`<type>(<scope>): ...`), dẫn chiếu `US-xxx` và `WP-xx`.
6. **Xác Thực Độc Lập**: `agile-scrum-master` mở file và chạy lại lệnh kiểm chứng sau mỗi bàn giao; vượt qua kiểm định đầy đủ 5 tài liệu chuẩn của `agile-qa` (`WP-11`) và phản biện `agile-critic` (`WP-12`) trước khi trình người dùng duyệt **Gate 3**.

---

## 7. Kế Hoạch Thực Thi Chi Tiết Giai Đoạn 2 (`WP-13` .. `WP-21`, Sprint 4–5 — 10 US / 62 SP)

Mục này phân rã chi tiết **Giai đoạn 2 (`GĐ2`: Voice & Video 1-1 P2P, `coturn` TURN-TLS 443 L4 SNI, Store Safety & 5-OS Call/Battery Lifecycle)** được mở khóa theo quyết định **`G3-P1-D2`** (`agile-state.md` §2) trên nền tảng GĐ1 đã nghiệm thu tại `main @ 805c590`.

### 7.1. Ràng Buộc Cứng Giai Đoạn 2 (Phase 2 Hard Guardrails)

1. **Khóa Cứng Hợp Đồng & Dependencies (0% Thay Đổi Tệp Gốc)**:
   - **NGHIÊM CẤM sửa** 5 tệp/nhóm tệp đã khóa từ GĐ1: `proto/v1/*.proto`, `server/migrations/*.sql`, `Cargo.toml`, `Cargo.lock`, `client/pubspec.yaml`.
   - Toàn bộ hợp đồng Protobuf (`signaling.proto`, `wire.proto`, `messaging.proto`), DDL bảng PostgreSQL (`abuse_reports`, `user_blocks`, `user_devices.{push_token,voip_push_token}`, `revoked_device_events` lý do `ACCOUNT_DELETED`, `audit_logs`) và bộ crate/package đã đủ sẵn cho GĐ2.
   - Sinh chứng chỉ TURN HMAC-SHA1 bắt buộc viết bằng **pure Rust chuẩn RFC 2104 / RFC 3174** trong `server/gateway/src/modules/calls/turn_hmac.rs` (không kéo thêm crate ngoài vào `Cargo.toml`).
2. **Kỷ Luật Kiến Trúc 3 Cấp, Trần Kích Thước & Chuẩn Tệp**:
   - Mọi tệp code production giữ mục tiêu `150–300` dòng, **trần cứng `<= 400` dòng**; hàm **`<= 60` dòng**; **`Cognitive Complexity <= 15`**; độ sâu lồng nhau `<= 3`; cấm tệp rác `utils.*`/`helpers.*`.
   - **Tách riêng 100% Unit Tests** (`tests.rs` / `*_tests.rs` / `tests/**` / `*_test.dart`, **0 khối inline `mod tests {`**).
   - **Backend VSA**: Cửa ngõ `mod.rs` duy nhất mỗi miền; **`0` `sqlx::query` ngoài `repo.rs`/`repo/*.rs`** (`domain.rs` 0% SQL/HTTP/System Clock; `handlers.rs` 0% SQL).
   - **Flutter FSD 6 Tầng**: Phụ thuộc 1 chiều `app -> pages -> widgets -> features -> entities -> shared`; cấm 2 slice ngang hàng trong `features/` import nhau; chỉ `client/lib/shared/sdk/**` được import `src/rust/**`.
   - **Ngoại lệ `unsafe_code` duy nhất**: Giữ nguyên tại `core-sdk/src/storage/fts_vi.rs` (+ `#[allow(unsafe_code)]` bọc `mod frb_generated;` trong `core-sdk/src/lib.rs`).
   - **Định dạng xuống dòng**: 100% tệp mã nguồn, cấu hình, script shell và tài liệu dùng chuẩn **`LF` (`CR = 0`)**.
3. **Ngân Sách Tài Nguyên VPS 2 GB (`A1`)**:
   - Tải GĐ2 trên **1 VPS 2 GB RAM / 2 vCPU**: `2.000 WS online + 30 cuộc gọi 1-1 P2P + coturn` giữ tổng **Peak RSS `<= 1.400 MB`**, `0` lỗi, `0%` PII trong log JSON (tuyệt đối không log SDP thô, IP candidate, `turn_hmac` credential, `push_token`/`voip_push_token`).

### 7.2. Bảng Đối Soát Toàn Vẹn 10/10 User Stories Giai Đoạn 2 (`62 SP`)

| Mã US | Sprint | Tên User Story | SP | Truy vết NFR | Gói Công Việc Phụ Trách (`WP-13`..`WP-21`) |
| :---: | :---: | :--- | :---: | :--- | :--- |
| **`US-006`** | S4 | Chặn/Bỏ chặn Người dùng, Báo cáo Vi phạm (Apple 1.2) & Xóa Tài khoản Trong Ứng dụng (Apple 5.1.1(v) / Google Play) + Chặn Push cuộc gọi từ `user_blocks` | `5` | `NFR-03`, `NFR-05` | `WP-13` (GCRA), `WP-14` (`reports`, `DELETE /users/me`), `WP-15` (chặn push khi `user_blocks`), `WP-16` (`http_client`), `WP-18b` (`ReportAbuseDialog`, `DeleteAccountDialog`), `WP-19a`/`WP-19b` |
| **`US-017`** | S4 | Báo hiệu Cuộc gọi 1-1 (`Call Signaling`) trên Kênh Nhị phân, Chống Glare (`UUID(a) < UUID(b)`) & Đồng bộ Đổ chuông Đa thiết bị (`CallAnsweredElsewhere`, `Busy`, `45s` timeout/cancel ghi `MESSAGE_TYPE_CALL_EVENT`) | `5` | `NFR-03` | `WP-13` (GCRA + stubs), `WP-15` (`signaling/**`), `WP-16` (`call_fsm/**`), `WP-18b` (Call UI), `WP-19a`/`WP-19b` |
| **`US-018`** | S4 | Gọi Thoại 1-1 WebRTC P2P qua STUN & Fallback `coturn` (UDP/TCP 3478 & TURN-TLS 443 L4 SNI) với Opus DTX/FEC/RED (`16–32 kbps` nói / `< 2 kbps` im lặng) | `8` | `NFR-04` | `WP-14` (`calls/ice-servers`), `WP-16` (`call_fsm` Opus DTX/FEC/RED), `WP-17` (`coturn` + Nginx L4 SNI), `WP-18b` (`flutter_webrtc` audio), `WP-19a`/`WP-19b` |
| **`US-019`** | S4 | Gọi Video 1-1 P2P Thích ứng Băng thông (Native Texture) & Tự động Audio-First Fallback (`< 150 kbps` / `loss > 8%` trong `5s`; khôi phục `>= 300 kbps` / `loss < 3%` trong `10s`) | `8` | `NFR-04` | `WP-16` (`call_fsm` BWE Audio-First Fallback), `WP-18b` (`Texture(textureId)` + Audio-First banner), `WP-19b` |
| **`US-020`** | S4 | Điều khiển Trong Cuộc gọi (Mic/Cam/Loa/Bluetooth) & Phục hồi ICE Restart Khi Chuyển Mạng Wi-Fi ↔ 4G/5G (`<= 5s`; mất mạng `> 20s` đóng sạch) | `5` | `NFR-04` | `WP-16` (`call_fsm` ICE Restart + `20s` disconnect), `WP-18a` (audio route/CallKit/Telecom), `WP-18b` (In-call controls), `WP-19b` |
| **`US-021`** | S5 | Vòng đời Cuộc gọi & Thông báo Nền trên iOS: Native Swift PushKit (*Unconditional Report-Then-End*) → CallKit, `10s` network-lost cleanup & Cấm NSE chạm SQLite WAL | `8` | `NFR-01`, `NFR-03` | `WP-15` (APNs/PushKit dispatcher), `WP-18a` (`client/ios/**` Swift PushKit/CallKit), `WP-18b` (MethodChannel bridge), `WP-19b` |
| **`US-022`** | S5 | Vòng đời Cuộc gọi & Chạy Nền trên Android 14+: `CallForegroundService` (check runtime permissions `0 SecurityException`), `ChatConnectionService`, `canUseFullScreenIntent()`, FCM TTL `35s`/`45s` stale check & `PermissionHealthWizardCard` | `8` | `NFR-03` | `WP-15` (FCM dispatcher TTL `35s`), `WP-16` (`45s` stale push filter), `WP-18a` (`client/android/**` Kotlin + `filesDir` đóng `LOW-G3-R2-01`), `WP-18b` (`PermissionHealthWizardCard`), `WP-19b` |
| **`US-023`** | S5 | Thông báo Tin nhắn & Cuộc gọi Đến Native trên Desktop: Windows Toast + DPI v2, macOS Notification Center + Entitlements, Linux Wayland `org.freedesktop.Notifications` (`Accept`/`Decline` + `xdg-activation` + fallback daemon missing) | `5` | `NFR-03` | `WP-18a` (`client/{linux,macos,windows}/**`), `WP-18b` (Desktop notification bridge & DND/active room guard), `WP-19b` |
| **`US-024`** | S5 | Tối ưu Pin Di động: Adaptive Heartbeat (`Ping` piggybacking + `5s` early NAT cut adaptive step-down), ngắt WS nền sau `15–30s`, CI Proxy Test (`0` khung mạng & `0` timer sau `30s` nền) & Release Gate 24h | `5` | `NFR-04` | `WP-16` (`transport/ws_client` Adaptive Heartbeat), `WP-19b` (`core-sdk/tests/mobile_battery_proxy_test.rs`), `WP-20` (xác minh CI Proxy & hướng dẫn đo 24h) |
| **`US-037`** | S4 | Cấp phát Chứng chỉ TURN Tạm thời (Ephemeral HMAC-SHA1 pure Rust RFC 2104/3174, TTL 12–24h, `max-bps`), L4 TLS SNI cổng `443` (`turn.<domain>` → `coturn:5349`), `denied-peer-ip` chống SSRF & ICE cache auto-refresh | `5` | `NFR-04`, `NFR-05` | `WP-13` (`TURN_*` config + GCRA), `WP-14` (`calls/turn_hmac.rs` + SSRF check), `WP-16` (ICE cache auto-refresh), `WP-17` (`coturn` + Nginx L4 SNI + Certbot reload kép), `WP-19a` |
| **TỔNG** | **S4–S5** | **10 User Stories Giai đoạn 2 (Khớp 100% `product-backlog.md` & `agile-state.md`)** | **62** | `NFR-01,03,04,05` | **`WP-13` .. `WP-21` (Wave 0 → Wave 4)** |

### 7.3. Sơ Đồ Phụ Thuộc & Phân Đợt Thực Thi Song Song Giai Đoạn 2 (Wave 0 → Wave 4 DAG)

```mermaid
flowchart TB
    subgraph W0["Wave 0 — Phase 2 Config, GCRA Buckets & Pre-Wired Stubs (Tuần tự)"]
        WP13["WP-13: Config TURN/APNS/FCM, 3 GCRA Buckets & Pre-wired Stubs\n(dev-wp13: gemini-4-neon-high, share)"]
    end

    subgraph W1["Wave 1 — Backend, Core-SDK & coturn Infra (4 Workers song song — 0% Collision)"]
        WP14["WP-14: Store Safety reports/users & calls/ice-servers\nPure Rust RFC 2104/3174 HMAC-SHA1\n(dev-wp14: gemini-4-hydrogen-high, share)"]
        WP15["WP-15: 1-1 Call Signaling (Glare, Busy, 45s) &\nZero-PII PushKit/FCM Dispatcher + CircuitBreakers\n(dev-wp15: gemini-4-neon-high, share)"]
        WP16["WP-16: core-sdk call_fsm (Opus, BWE Fallback, ICE)\n& transport (HTTP calls/reports + Adaptive Heartbeat)\n(dev-wp16: gemini-4-neon-high, share)"]
        WP17["WP-17: deploy/coturn L4 SNI 5349, docker-compose,\nnginx, .env.example & Certbot reload kép\n(devops-wp17: gemini-4-hydrogen-high, share)"]
    end

    subgraph W2["Wave 2 — Native 5-OS Bridges & Flutter FSD Call/Safety UI (2 Workers song song — 0% Collision)"]
        WP18a["WP-18a: Native 5-OS Bridges client/{ios,android,linux,macos,windows}/\nPushKit Report-Then-End, Android 14+ FGS/FSI, Wayland xdg-activation\n(dev-wp18a: gemini-4-neon-high, share)"]
        WP18b["WP-18b: Flutter FSD 6 Tầng Call UI, Store Safety Dialogs,\nPermissionHealthWizardCard & Widget Tests\n(dev-wp18b: gemini-4-hydrogen-high, share)"]
    end

    subgraph W3["Wave 3 — Server & Client Entrypoint Wiring, FRB v2 Codegen & E2E (2 Workers song song — 0% Collision)"]
        WP19a["WP-19a: Server Wiring (state, modules/mod.rs, ws_dispatch),\n3 Live PG18 Integration Tests & .sqlx Cache\n(dev-wp19a: gemini-4-neon-high, share)"]
        WP19b["WP-19b: core-sdk/api Wiring, mobile_battery_proxy_test,\nFRB v2 Codegen, Phase 2 E2E & 5-OS Cross-Compile\n(dev-wp19b: gemini-4-neon-high, share)"]
    end

    subgraph W4["Wave 4 — Independent QA & Gate 3 Phase 2 Critique (Tuần tự)"]
        WP20["WP-20: Independent QA + Load VPS 2GB\n(2k WS + 30 P2P Calls + coturn <= 1,400 MB)\n(qa-wp20: gemini-4-carbon-medium, inherit)"]
        WP21["WP-21: Independent Critique & Gate 3 Phase 2 Audit\n(critic-wp21: gemini-4-carbon-high, inherit)"]
    end

    WP13 --> WP14
    WP13 --> WP15
    WP13 --> WP16
    WP13 --> WP17

    WP15 --> WP18a
    WP16 --> WP18a
    WP16 --> WP18b

    WP14 --> WP19a
    WP15 --> WP19a
    WP17 --> WP19a

    WP16 --> WP19b
    WP18a --> WP19b
    WP18b --> WP19b

    WP17 --> WP20
    WP19a --> WP20
    WP19b --> WP20
    WP20 --> WP21
```

### 7.4. Chi Tiết Các Gói Công Việc Giai Đoạn 2 (`WP-13` .. `WP-21`)

---

#### Wave 0 — Phase 2 Config, GCRA Buckets & Pre-Wired Stubs *(Chạy tuần tự trước khi phân nhánh)*

##### `WP-13`: Cấu Hình Phase 2 (`TURN_*`, `APNS_*`, `FCM_*`), 3 Bucket GCRA & Pre-Wired VSA/SDK Stubs
- **Worker, Vai trò & Model**: `dev-wp13` (`agile-developer` Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories liên quan**: Nền tảng hợp đồng & cấu hình cho toàn bộ 10 US GĐ2 (`US-006`, `US-017`..`US-024`, `US-037`).
- **File / Thư mục độc quyền được tạo / sửa**:
  - `server/common/src/config/**` (hoặc `server/common/src/config.rs` + `config_tests.rs`): Bổ sung cấu hình Phase 2 bọc `Redacted<T>` (Zero-PII): `TURN_SHARED_SECRET`, `TURN_REALM`, `TURN_HOST`, `TURN_CREDENTIAL_TTL_SECS` (mặc định `43200`, khoảng `43200..86400`), `TURN_MAX_BPS`, `APNS_KEY_ID`, `APNS_TEAM_ID`, `APNS_BUNDLE_ID`, `APNS_PRIVATE_KEY_PEM`, `APNS_USE_SANDBOX`, `FCM_PROJECT_ID`, `FCM_SERVICE_ACCOUNT_JSON` (tất cả optional ở dev/test với fallback an toàn, không lộ secret ra `Debug`/log).
  - `server/gateway/src/middleware/rate_limit/**` (hoặc `rate_limit.rs` + `tests.rs`): Bổ sung 3 bucket GCRA có bounded memory:
    1. `AbuseReportUser` (`<= 10` yêu cầu / giờ / `user_id`)
    2. `IceServersUser` (`<= 10` yêu cầu / phút / `user_id`)
    3. `CallInitiateUser` (`<= 5` cuộc gọi mới / phút / `user_id`)
  - **Pre-wired VSA/SDK Stubs (khóa khung để Wave 1 chạy 4 workers song song 0% xung đột)**:
    - `server/gateway/src/lib.rs`, `server/gateway/src/modules/mod.rs`
    - `server/gateway/src/signaling/mod.rs`, `server/gateway/src/push/mod.rs`
    - `server/gateway/src/modules/calls/mod.rs`, `server/gateway/src/modules/reports/mod.rs`
    - `core-sdk/src/lib.rs`, `core-sdk/src/call_fsm/mod.rs`
- **Ràng buộc cấm sửa**: KHÔNG sửa `proto/v1/*.proto`, `server/migrations/*.sql`, `Cargo.toml`, `Cargo.lock`, `client/pubspec.yaml`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy --workspace --all-targets --all-features -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings
  SQLX_OFFLINE=true cargo check --workspace --all-targets
  cargo test --workspace --lib --bins
  bash scripts/check-dependency-policy.sh
  ```
  - **DoD**: Toàn bộ config Phase 2 bọc Zero-PII (`Redacted<T>`), unit tests xác minh 3 bucket GCRA đạt đúng ngưỡng (`10/h`, `10/m`, `5/m`), toàn workspace build/clippy/test/policy xanh `100%`, `CR = 0`.

---

#### Wave 1 — Backend Domains, Signaling/Push, `core-sdk` Call FSM & `coturn` Infra *(4 Workers song song trên `workspace: "share"` — 0% File Collision)*

##### `WP-14`: Server Store Safety (`reports`, `DELETE /users/me`) & `calls/ice-servers` (Pure Rust RFC 2104/3174 HMAC-SHA1)
- **Worker, Vai trò & Model**: `dev-wp14` (`agile-developer` Chuẩn) — **`gemini-4-hydrogen-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-006` *(Store Safety server — 3/5 SP)*, `US-037` *(ICE/TURN HMAC server — 3/5 SP)* — **6 SP**
- **Thư mục lát cắt độc quyền (`Directory-Scoped Slice` — mỗi miền VSA tách `mod.rs`, `types.rs`, `domain.rs`, `repo.rs`, `handlers.rs`, `tests.rs`; `<= 400` dòng/file prod)**:
  - `server/gateway/src/modules/reports/**`: `POST /api/v1/reports` (GCRA `AbuseReportUser <= 10/h`, kiểm tra hợp lệ `target_user_id`/`conversation_id`/`message_id`/`reason_code`, chống tự báo cáo chính mình, ghi bảng `abuse_reports` trạng thái `OPEN`, ghi Audit Log bất biến `ABUSE_REPORT_CREATED`).
  - `server/gateway/src/modules/users/**`: Mở rộng `DELETE /api/v1/users/me` (`US-006` AC#3 — Apple 5.1.1(v) & Google Play): xác thực `current_password` qua Argon2id `Semaphore`, chuyển quyền `OWNER` cho `ADMIN`/thành viên lâu năm nhất ở mọi phòng nhóm còn người (hoặc rời sạch), ghi `revoked_device_events` lý do `ACCOUNT_DELETED` + đẩy vào `moka` `revoked_sessions` + phát `ForceLogout` tới toàn bộ thiết bị, ẩn danh hóa PII tài khoản (`status = 'DELETED'`, `deleted_at = NOW()`, username/email ẩn danh giải phóng unique index, giữ tối thiểu Audit Log `ACCOUNT_DELETED`).
  - `server/gateway/src/modules/calls/**`: `GET /api/v1/calls/ice-servers` (GCRA `IceServersUser <= 10/m`), triển khai **pure Rust RFC 2104 HMAC-SHA1 + RFC 3174 SHA-1** trong `turn_hmac.rs` (kèm test vector chuẩn RFC 2202/3174 & `turn_hmac_tests.rs`), sinh `username = "<unix_exp>:<user_id>"` (TTL `12–24h`) và `credential = base64(hmac_sha1(secret, username))`, trả đủ bộ STUN `3478`, TURN UDP/TCP `3478`, TURN-TLS `turns:turn.<domain>:443?transport=tcp`; kèm hàm kiểm tra SSRF chặn dải loopback/RFC1918/link-local/IPv6 nội bộ.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy -p chat-gateway --all-targets -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings
  cargo test -p chat-gateway --lib modules::reports:: modules::users:: modules::calls::
  bash scripts/check-dependency-policy.sh
  ```
  - **DoD**: 0 `sqlx::query` trong `domain.rs`/`handlers.rs`; 0 crate ngoài mới; RFC 2202 HMAC-SHA1 test vectors pass 100%; SSRF check chặn `127.0.0.0/8`, `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `169.254.0.0/16`, `::1`, `fc00::/7`; `DELETE /users/me` thu hồi 0ms mọi thiết bị & chuyển `OWNER` an toàn; `<= 400` dòng/file prod, `CR = 0`.

##### `WP-15`: Server 1-1 Call Signaling Engine (`Glare`, `Busy`, `45s` Timeout) & Zero-PII PushKit/FCM Dispatcher
- **Worker, Vai trò & Model**: `dev-wp15` (`agile-developer` Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-017` *(server signaling — 3/5 SP)*, `US-006` *(block call push — 1/5 SP)*, `US-021`/`US-022` *(APNs/PushKit & FCM server dispatch — 4 SP)* — **8 SP**
- **Thư mục lát cắt độc quyền (`Directory-Scoped Slice` — mỗi file prod `<= 400` dòng + `tests.rs` tách riêng)**:
  - `server/gateway/src/signaling/**`:
    - Quản lý phiên gọi 1-1 in-memory (`domain.rs` 0% I/O + `manager.rs`/`repo.rs`): kiểm tra RBAC phòng `DIRECT`, `user_blocks` 2 chiều, GCRA `CallInitiateUser <= 5/m`.
    - **Glare Resolver tất định**: khi User A & User B cùng gửi `CallInvite` trong `< 500 ms`, so sánh `UUID(a) < UUID(b)` để chọn 1 `call_id` thắng duy nhất và hợp nhất sạch không tạo 2 cuộc gọi song song.
    - **`Busy` & Multi-device ring suppression**: nếu callee đang có cuộc gọi active → trả `CallBusy`; khi một thiết bị callee gửi `CallAnswer` → chuyển tiếp `CallAnswer` về caller và phát `CallAnsweredElsewhere(winning_device_id)` tới toàn bộ thiết bị còn lại của callee trong `<= 1s`.
    - **`45s` Ring Timeout & Cancel**: khi quá `45s` không bắt máy hoặc caller gửi `CallCancel`/`CallReject` → phát `CallTimeout`/`CallCancel`, đồng thời gọi `chat-sync-engine` ghi 1 bản ghi **`MESSAGE_TYPE_CALL_EVENT`** có `seq_id` vào lịch sử hội thoại (missed/canceled/completed).
    - Định tuyến `CallRinging`, `CallIceCandidate`, `CallIceRestart`, `CallMediaStateUpdate`, `CallHangup` với Zero-PII (không log SDP/candidate).
  - `server/gateway/src/push/**`:
    - Zero-PII Push Dispatcher gửi **APNs VoIP PushKit** (iOS: `apns-push-type: voip`, `apns-priority: 10`, `apns-expiration: now + 35s`, chỉ gửi `call_id`, `conversation_id`, `caller_display_name`, `media_kind`, `created_at_ms` — không gửi nội dung chat/SDP) & **APNs Alert** & **FCM High-Priority Data Message** (Android: `priority: high`, `ttl: "35s"`).
    - **Kiểm tra `user_blocks` trước mọi push**: tuyệt đối từ chối đẩy PushKit/FCM nếu người gọi bị người nhận chặn (`US-006` AC#1).
    - Bọc 100% lời gọi mạng ngoài qua `ExternalCircuitBreakers` (`circuit_breaker/`) với timeout cứng Connect `<= 5s` / Read `<= 10s`, lỗi push không làm ảnh hưởng luồng chat/signaling trực tuyến.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy -p chat-gateway --all-targets -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings
  cargo test -p chat-gateway --lib signaling:: push::
  bash scripts/check-dependency-policy.sh
  ```
  - **DoD**: Unit tests (dùng `Clock` tiêm được) chứng minh đủ: Glare `UUID(a) < UUID(b)` tất định, `CallBusy`, `CallAnsweredElsewhere`, `45s` timeout ghi `MESSAGE_TYPE_CALL_EVENT`, chặn push khi `user_blocks` tồn tại, Circuit Breaker cô lập lỗi APNs/FCM và Zero-PII log test = `0` SDP/token thô.

##### `WP-16`: Client `core-sdk` Call FSM (Opus DTX/FEC/RED, BWE Audio-First Fallback, ICE) & Transport (Calls/Reports HTTP + Adaptive Heartbeat)
- **Worker, Vai trò & Model**: `dev-wp16` (`agile-developer` Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-017` *(client FSM — 2/5 SP)*, `US-018` *(Opus/ICE client — 4/8 SP)*, `US-019` *(BWE Audio-First Fallback — 4/8 SP)*, `US-020` *(ICE Restart/20s — 3/5 SP)*, `US-024` *(Adaptive Heartbeat — 4/5 SP)* — **17 SP**
- **Thư mục lát cắt độc quyền (`Directory-Scoped Slice` — mỗi file prod `<= 400` dòng + `tests.rs` tách riêng)**:
  - `core-sdk/src/call_fsm/**`:
    - Máy trạng thái cuộc gọi 1-1 thuần túy (`Idle -> OutgoingRinging / IncomingRinging -> Connecting -> Active -> Reconnecting -> Ended`) kèm Glare tie-breaker `UUID(a) < UUID(b)` khớp Server.
    - Cấu hình Media Profile chuẩn: **Opus Mono 20ms** (`DTX=on`, `FEC=on`, tự bật `RED` khi `packet_loss > 3%`, target `16–32 kbps` nói / `< 2 kbps` im lặng); VP9/H.264 HW fallback (`360p–720p @ 24–30fps`, `250–900 kbps`).
    - **BWE Audio-First Fallback (`US-019`)**: hạ sang audio-only (Opus `12–16 kbps` + FEC/RED) khi `bandwidth_kbps < 150` hoặc `packet_loss_pct > 8.0` kéo dài liên tục **`>= 5s`**; tự khôi phục video khi `bandwidth_kbps >= 300` và `packet_loss_pct < 3.0` liên tục **`>= 10s`** (trừ khi user chủ động tắt camera).
    - **ICE Cache Auto-Refresh & Recovery (`US-020`, `US-037`)**: cache chứng chỉ TURN trả từ `GET /api/v1/calls/ice-servers`, tự làm mới trước khi hết hạn (`<= 80%` TTL); kích hoạt `CallIceRestart` khi đổi mạng Wi-Fi ↔ 4G/5G; tự đóng sạch cuộc gọi (`NETWORK_LOST`) nếu mất kết nối media liên tục **`> 20s`**.
    - **Stale Push Filter (`US-022` AC#3)**: bỏ qua gói call push có `now - created_at_ms > 45_000 ms` để không đổ chuông ma.
  - `core-sdk/src/transport/**`:
    - `http_client/**`: bổ sung 4 REST calls mới: `GET /api/v1/calls/ice-servers`, `PUT /api/v1/devices/current/push-token`, `POST /api/v1/reports`, `DELETE /api/v1/users/me`.
    - `ws_client/**`: bổ sung **Adaptive Heartbeat (`US-024`)**: chu kỳ Foreground `30–60s` kèm **Ping piggybacking** (reset đồng hồ ping mỗi khi gửi/nhận khung dữ liệu thật); phát hiện **early NAT cut** trong **`<= 5s`** khi ping timeout → kết nối lại ngay và tự hạ tạm chu kỳ heartbeat (*adaptive step-down*) cho phiên mạng hiện tại; hỗ trợ đóng gọn WS + hủy toàn bộ timer nền sau `15–30s` khi `AppLifecycleState::Background` (không có cuộc gọi active).
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy -p core-sdk --all-targets -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings
  cargo test -p core-sdk --lib call_fsm:: transport::
  bash scripts/check-dependency-policy.sh
  ```
  - **DoD**: Unit tests (dùng `Clock` tiêm được) chứng minh đủ: chuyển trạng thái `Idle..Ended`, Glare, Opus RED threshold `> 3%`, Audio-First Fallback `5s` & khôi phục `10s` (tôn trọng user camera-off), ICE cache refresh, `20s` disconnect timeout, `45s` stale push drop, Ping piggybacking, `5s` early NAT cut adaptive step-down, và tắt sạch WS/timer khi xuống nền.

##### `WP-17`: Hạ Tầng `coturn` L4 SNI `5349`, Docker Compose, Nginx, `.env.example` & Runbook Certbot Reload Kép
- **Worker, Vai trò & Model**: `devops-wp17` (`agile-devops`) — **`gemini-4-hydrogen-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-018` *(TURN infra — 2/8 SP)*, `US-037` *(L4 SNI 443 + `denied-peer-ip` SSRF — 2/5 SP)* — **4 SP**
- **File / Thư mục độc quyền được tạo / sửa**:
  - `deploy/coturn/turnserver.conf`: Cấu hình `use-auth-secret`, `static-auth-secret`, `realm`, nghe UDP/TCP `3478` và TLS nội bộ `127.0.0.1:5349` (nhận luồng L4 passthrough SNI `turn.<domain>` từ Nginx `:443`), `max-bps=3000000`, `user-quota=12`, `total-quota=120`, danh sách đầy đủ **`denied-peer-ip`** (`0.0.0.0-0.255.255.255`, `10.0.0.0-10.255.255.255`, `100.64.0.0-100.127.255.255`, `127.0.0.0-127.255.255.255`, `169.254.0.0-169.254.255.255`, `172.16.0.0-172.31.255.255`, `192.168.0.0-192.168.255.255`, `::1`, `fc00::-fdff:ffff:ffff:ffff:ffff:ffff:ffff:ffff`, `fe80::-febf:ffff:ffff:ffff:ffff:ffff:ffff:ffff`), `no-cli`, `no-multicast-peers`, giới hạn RAM phù hợp VPS 2 GB (`<= 150 MB`).
  - `deploy/docker-compose.yml`: Bổ sung service `coturn` (`coturn/coturn`) với giới hạn bộ nhớ, volume config/certs và healthcheck; giữ nguyên chuẩn `postgres:18.7` `PGDATA=/var/lib/postgresql/18/docker` + MinIO/Silo + Nginx.
  - `deploy/nginx/**`: Hoàn thiện L4 `stream { ssl_preread on; }` định tuyến SNI `chat.<domain>` → `127.0.0.1:8443` (PROXY protocol) và `turn.<domain>` → `coturn:5349` (L4 passthrough không giải mã 2 lần) trên cùng 1 cổng `TCP 443`; giữ nguyên chặn `/metrics` `403`/`404`.
  - `.env.example`: Bổ sung các biến mẫu `TURN_*`, `APNS_*`, `FCM_*` (giá trị placeholder không chứa secret thật).
  - `docs/06-release-deployment/**`: Cập nhật `release-plan.md`, `deployment-checklist.md`, `rollback-plan.md` bổ sung quy trình **Certbot deploy-hook reload kép (`systemctl reload nginx && systemctl reload coturn`)**, kiểm tra `turnutils_uclient` / STUN-TURN 3478 & TURN-TLS 443, và ngân sách RAM VPS 2 GB gồm `coturn`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  docker compose -f deploy/docker-compose.yml config -q
  docker exec chat-videocall-nginx-1 nginx -t
  ```
  - **DoD**: `docker compose config` hợp lệ 100%, `nginx -t` xanh, `turnserver.conf` có đủ `denied-peer-ip` chống SSRF + `max-bps` + `5349` L4 SNI, tài liệu `docs/06-release-deployment/**` có Certbot reload kép `nginx + coturn`, `CR = 0`.

---

#### Wave 2 — Native 5-OS Bridges & Flutter FSD Call/Safety UI *(2 Workers song song trên `workspace: "share"` — 0% File Collision; KHÔNG sửa `client/pubspec.yaml`)*

##### `WP-18a`: Native 5-OS Bridges (`client/{ios,android,linux,macos,windows}/**`)
- **Worker, Vai trò & Model**: `dev-wp18a` (`agile-developer` Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-021` *(iOS Native Swift — 6/8 SP)*, `US-022` *(Android 14+ Native Kotlin — 5/8 SP)*, `US-023` *(Desktop Native Linux/macOS/Windows — 3/5 SP)* — **14 SP**
- **Thư mục lát cắt độc quyền (`Directory-Scoped Slice` — mỗi file prod `<= 400` dòng)**:
  - `client/ios/**` *(Swift)*:
    - `PushKitCallBridge.swift`: Đăng ký `PKPushRegistry` (`.voIP`); trong `pushRegistry(_:didReceiveIncomingPushWith:completion:)` **bắt buộc 100% gọi `CXProvider.reportNewIncomingCall` ngay trong cùng run-loop** trước khi đánh thức Flutter/Rust (*Unconditional Report-Then-End*: nếu payload đã stale/canceled/answeredElsewhere → gọi ngay `reportCall(with:endedAt:reason:)`).
    - `CallKitAudioController.swift`: Quản lý `AVAudioSession`, **timer `10s` network-lost cleanup** (nếu bấm Accept trên CallKit nhưng WebRTC không thông trong 10s → đóng phiên CallKit sạch + giải phóng `AVAudioSession`).
    - Giữ **0** truy cập SQLite WAL từ bất kỳ iOS Extension/NSE nào (Main App độc quyền private sandbox).
  - `client/android/**` *(Kotlin + `AndroidManifest.xml`)*:
    - `AndroidManifest.xml`: Khai báo đầy đủ `FOREGROUND_SERVICE_PHONE_CALL`, `FOREGROUND_SERVICE_MICROPHONE`, `FOREGROUND_SERVICE_CAMERA`, `USE_FULL_SCREEN_INTENT`, `POST_NOTIFICATIONS`, `MANAGE_OWN_CALLS`.
    - `CallForegroundService.kt`: Kiểm tra runtime permissions (`RECORD_AUDIO`, `CAMERA`, `POST_NOTIFICATIONS`) **trước mọi `startForeground(...)`** theo đúng bitmask `foregroundServiceType` để đạt **`0 SecurityException`**.
    - `ChatConnectionService.kt`: Tích hợp Android Telecom `ConnectionService` (nhường âm thanh khi có cuộc gọi SIM thường).
    - `IncomingCallPushService.kt`: Xử lý FCM High-Priority Data Message (`TTL 35s`), kiểm tra **`45s` stale check**, kiểm tra `NotificationManager.canUseFullScreenIntent()` (nếu `true` → full-screen incoming UI; nếu `false` → heads-up notification kèm Accept/Decline) và phơi bày `MethodChannel` mở thẳng `ACTION_MANAGE_APP_USE_FULL_SCREEN_INTENT` & cài đặt pin không hạn chế.
    - `PlatformStorageChannel.kt`: Cung cấp `MethodChannel` trả đường dẫn **`context.filesDir`** thực của Android để **đóng triệt để tồn đọng `LOW-G3-R2-01`** từ Gate 3 GĐ1.
  - `client/linux/**` *(C++/GTK/GIO D-Bus)*: Tích hợp `org.freedesktop.Notifications` đính kèm nút **`Accept` / `Decline`**, hỗ trợ **`xdg-activation` token** đưa cửa sổ lên tiền cảnh trên Wayland, và **fallback** phát âm chuông + đặt cờ `gtk_window_set_urgency_hint` (`demands attention`) khi môi trường thiếu notification daemon (không crash).
  - `client/macos/**`: Cập nhật `Release.entitlements` / `DebugProfile.entitlements` (`com.apple.security.device.audio-input`, `com.apple.security.device.camera`, `com.apple.security.network.client`) & `Info.plist` usage descriptions (`NSMicrophoneUsageDescription`, `NSCameraUsageDescription`) + `UNUserNotificationCenter` bridge.
  - `client/windows/**`: Bật Per-Monitor DPI Awareness v2 trong `runner.exe.manifest` + Windows Toast / flash taskbar bridge cho cuộc gọi đến.
- **Ràng buộc cấm sửa**: KHÔNG sửa `client/pubspec.yaml`, `client/lib/**`, `client/test/**`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  bash scripts/check-dependency-policy.sh
  ```
  - **DoD**: Đủ mã nguồn bản địa 5 OS sạch sẽ, `<= 400` dòng/file, `CR = 0`, 0 `SecurityException` pattern trên Android 14+, 100% Unconditional Report-Then-End trên iOS Swift, 0 NSE chạm WAL, đóng `LOW-G3-R2-01` (`filesDir` MethodChannel).

##### `WP-18b`: Flutter FSD 6 Tầng — Call UI, Store Safety Dialogs, Android Permission Health Wizard & Widget Tests
- **Worker, Vai trò & Model**: `dev-wp18b` (`agile-developer` Chuẩn) — **`gemini-4-hydrogen-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-006` *(UI Report/Delete — 1/5 SP)*, `US-018` *(Audio Call UI — 2/8 SP)*, `US-019` *(Video Texture + Audio-First Banner — 4/8 SP)*, `US-020` *(In-call controls UI — 2/5 SP)*, `US-022` *(PermissionHealthWizardCard — 1/8 SP)*, `US-023` *(Desktop notification UI/DND — 2/5 SP)* — **12 SP**
- **Thư mục lát cắt độc quyền (`Directory-Scoped Slice` — tuân thủ nghiêm FSD 6 tầng, `<= 400` dòng/file prod)**:
  - `client/lib/app/**`, `client/lib/pages/**`, `client/lib/widgets/**`, `client/lib/features/**`, `client/lib/entities/**`, `client/lib/shared/**` **TRỪ 5 đường dẫn khóa cho `WP-19b`**:
    - *KHÔNG sửa*: `client/lib/src/rust/**`, `client/lib/shared/sdk/sdk_bridge_provider.dart`, `client/lib/shared/sdk/sdk_bridge_calls_mixin.dart`, `client/lib/shared/sdk/sdk_bridge_mappers.dart`, `client/lib/shared/sdk/sdk_bridge_events.dart`.
  - **Hạng mục triển khai chính**:
    - `client/lib/entities/call/**` & `client/lib/shared/sdk/sdk_interface.dart`: Định nghĩa UI models & mở rộng `CoreSdkInterface` cho đầy đủ call/report/delete/push-token APIs (cho phép mock bằng `mocktail` trước Wave 3).
    - `client/lib/shared/platform/**`: `MethodChannel` bridges cho iOS CallKit / Android FGS+FSI+`filesDir` (đóng `LOW-G3-R2-01`) / Desktop Notifications (kèm kiểm tra active room & DND) và **`Texture(textureId: ...)`** media renderer bridge (tuyệt đối không copy frame video qua Dart heap).
    - `client/lib/features/call/**` & `client/lib/pages/call/**`: Màn hình gọi đến (Accept/Decline), gọi đi, gọi 1-1 Audio/Video (`Texture(textureId)`), thanh điều khiển mic/cam/flip-camera/audio-route, biểu ngữ **Audio-First Fallback** (*"Mạng yếu — Đã tạm tắt video để giữ rõ tiếng"*), biểu ngữ **ICE Reconnecting** (*"Đang kết nối lại..."*), và hiển thị `MESSAGE_TYPE_CALL_EVENT` trong timeline chat.
    - `client/lib/features/contacts/**` & `client/lib/features/settings/**` & `client/lib/widgets/**`:
      - **`ReportAbuseDialog`** (`US-006` AC#2 — chọn lý do báo cáo + gợi ý ngay nút "Chặn người dùng này").
      - **`DeleteAccountDialog`** (`US-006` AC#3 — yêu cầu nhập lại `current_password`, cảnh báo mất dữ liệu, chỉ hoàn tất khi server xác nhận).
      - **`PermissionHealthWizardCard`** (`US-022` AC#4 — kiểm tra `POST_NOTIFICATIONS`, `canUseFullScreenIntent()`, hạn chế pin OEM trên Android 14+ và mở thẳng trang cài đặt hệ thống).
    - `client/lib/shared/l10n/**`: Bổ sung đầy đủ keys bản địa hóa cho Call, Store Safety và Permission Health Wizard.
    - `client/test/**`: Unit & Widget tests tách theo từng slice (`call_*_test.dart`, `store_safety_test.dart`, `permission_health_wizard_test.dart`, `platform_bridge_test.dart`) dùng `mocktail`.
- **Ràng buộc cấm sửa**: KHÔNG sửa `client/pubspec.yaml`, `client/{ios,android,linux,macos,windows}/**`, và 5 tệp FRB/SDK bridge thuộc `WP-19b`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  bash scripts/check-dependency-policy.sh
  cd client && dart format --line-length=100 --output=none --set-exit-if-changed lib test && flutter analyze --fatal-infos --fatal-warnings && flutter test --reporter expanded
  ```
  - **DoD**: 0 vi phạm FSD 6 tầng & trần `<= 400` dòng; 0 import cấm (`sqflite`/`dio`/`http`); `StreamProvider.autoDispose` + `ref.select()`; 0 `print()`; `dart format`, `flutter analyze --fatal-infos --fatal-warnings` và 100% `flutter test` xanh trong Docker `chat-flutter-sdk:local`.

---

#### Wave 3 — Entrypoint Wiring, FRB v2 Codegen & Live Integration *(2 Workers song song tách Server vs Client — 0% File Collision)*

##### `WP-19a`: Đấu Nối Server (`state/**`, `modules/mod.rs`, `ws_dispatch/**`), 3 Bộ Live PG18 Integration Tests & `.sqlx` Cache
- **Worker, Vai trò & Model**: `dev-wp19a` (`agile-developer` Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories & SP**: Tích hợp hoàn chỉnh phía Server cho toàn bộ GĐ2 (`US-006`, `US-017`, `US-018`, `US-021`, `US-022`, `US-037`).
- **File / Thư mục độc quyền được tạo / sửa**:
  - `server/gateway/src/state/**`: Gắn `SignalingManager`, `PushDispatcher`, `ExternalCircuitBreakers` và 3 bucket GCRA mới vào `AppState`.
  - `server/gateway/src/modules/mod.rs`: Mount router đầy đủ cho `modules::reports`, `modules::calls` và route `DELETE /api/v1/users/me`.
  - `server/gateway/src/ws_dispatch/**`: Đấu nối toàn bộ 12 khung `Call*` từ `WirePayload` (`CallInvite`..`CallMediaStateUpdate`) vào `SignalingManager` + `PushDispatcher` + ghi `MESSAGE_TYPE_CALL_EVENT` qua `chat-sync-engine`.
  - **3 bộ Live PostgreSQL 18 Integration Tests** (`server/gateway/tests/`, mỗi file `<= 400` dòng):
    1. `server/gateway/tests/calls_and_turn_test.rs` *(kiểm chứng `GET /api/v1/calls/ice-servers` HMAC-SHA1 chuẩn, GCRA `10/m`, `revoked_sessions` chặn `401`, SSRF block check)*
    2. `server/gateway/tests/store_safety_test.rs` *(kiểm chứng `POST /api/v1/reports` GCRA `10/h` + Audit Log, `DELETE /api/v1/users/me` thu hồi 0ms `ACCOUNT_DELETED` + chuyển `OWNER` + ẩn danh hóa PII)*
    3. `server/gateway/tests/push_and_signaling_test.rs` *(kiểm chứng WS 1-1 Call Signaling: Glare `UUID(a) < UUID(b)`, `CallBusy`, `CallAnsweredElsewhere`, `45s` timeout ghi `MESSAGE_TYPE_CALL_EVENT`, chặn push khi `user_blocks` tồn tại)*
  - `.sqlx/**`: Chạy `cargo sqlx prepare --workspace` cập nhật cache biên dịch offline cho toàn bộ truy vấn mới.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy --workspace --all-targets --all-features -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings
  SQLX_OFFLINE=true cargo check --workspace --all-targets
  cargo test --workspace --lib --bins
  TEST_REQUIRE_LIVE_DB=1 cargo test -p chat-gateway --test calls_and_turn_test --test store_safety_test --test push_and_signaling_test
  bash scripts/check-dependency-policy.sh
  ```
  - **DoD**: `SQLX_OFFLINE=true` biên dịch `0` warning; 3/3 bộ live PG18 integration tests xanh 100%; 0 vi phạm VSA/400-line policy; `CR = 0`.

##### `WP-19b`: Đấu Nối `core-sdk/src/api/**`, `mobile_battery_proxy_test.rs`, FRB v2 Codegen, Phase 2 E2E & 5-OS Cross-Compile
- **Worker, Vai trò & Model**: `dev-wp19b` (`agile-developer` Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories & SP**: Tích hợp hoàn chỉnh phía Client cho toàn bộ GĐ2 (`US-006`, `US-017`..`US-024`, `US-037`; hoàn thiện `US-024` CI Battery Proxy Test — **1/5 SP**).
- **File / Thư mục độc quyền được tạo / sửa**:
  - `core-sdk/src/api/**`: Tách gọn theo miền (bổ sung `calls.rs` + mở rộng `contacts.rs`/`dto.rs`/`event_bridge.rs`/`system.rs`, mỗi file prod `<= 400` dòng): phơi bày đầy đủ hàm `#[frb]` theo `api-design.md` §4.2 (`get_ice_servers`, `call_start_1to1`, `call_answer`, `call_reject`, `call_hangup`, `call_send_ice_candidate`, `call_send_ice_restart`, `call_update_media_state`, `update_push_tokens`, `report_abuse`, `delete_account`, `handle_incoming_call_push`).
  - `core-sdk/tests/mobile_battery_proxy_test.rs`: **CI Battery Proxy Test (`US-024` AC#2a)** — chuyển `core-sdk` sang `AppLifecycleState::Background`, giả lập/tiến đồng hồ qua mốc `30s` nền và khẳng định **0 khung mạng WS/HTTP phát sinh và 0 timer đánh thức** sau 30 giây nền; đồng thời kiểm chứng `5s` early NAT cut adaptive step-down khi quay lại Foreground.
  - FRB v2 Codegen & SDK Bridge (cửa ngõ DUY NHẤT import `src/rust/**`):
    - `client/lib/src/rust/**` *(mã tự sinh bởi `flutter_rust_bridge_codegen generate`)*
    - `client/lib/shared/sdk/sdk_bridge_provider.dart`
    - `client/lib/shared/sdk/sdk_bridge_calls_mixin.dart`
    - `client/lib/shared/sdk/sdk_bridge_mappers.dart`
    - `client/lib/shared/sdk/sdk_bridge_events.dart`
  - `client/test/integration/phase2_call_and_lifecycle_e2e_test.dart`: Kiểm thử E2E luồng gọi 1-1 P2P (Invite → Answer → Audio-First Fallback → ICE Restart → Hangup), Store Safety (Report + Delete Account), Android `PermissionHealthWizardCard` và iOS/Desktop lifecycle events.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy -p core-sdk --all-targets -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings
  cargo test -p core-sdk --lib
  cargo test -p core-sdk --test mobile_battery_proxy_test
  flutter_rust_bridge_codegen generate && git diff --exit-code client/lib/src/rust/
  bash scripts/ci-cross-compile-5os.sh
  bash scripts/check-dependency-policy.sh
  cd client && dart format --line-length=100 --output=none --set-exit-if-changed lib test && flutter analyze --fatal-infos --fatal-warnings && flutter test --reporter expanded
  ```
  - **DoD**: 0 drift sau `flutter_rust_bridge_codegen generate`; `mobile_battery_proxy_test.rs` xác nhận **0 khung mạng & 0 timer sau 30s nền**; `phase2_call_and_lifecycle_e2e_test.dart` & toàn bộ `flutter test` xanh; `scripts/ci-cross-compile-5os.{ps1,sh}` PASS; 0 vi phạm FSD/400-line policy; `CR = 0`.

---

#### Wave 4 — Kiểm Định Độc Lập & Phản Biện Gate 3 Giai Đoạn 2 *(Chạy tuần tự: `WP-20` → `WP-21`)*

##### `WP-20`: Kiểm Định Độc Lập Giai Đoạn 2 & Load Test VPS 2 GB (`2.000 WS + 30 Cuộc Gọi 1-1 P2P + coturn <= 1.400 MB`)
- **Worker, Vai trò & Model**: `qa-wp20` (`agile-qa`) — **`gemini-4-carbon-medium`** *(dự phòng: `gemini-4-argon-high`, tách biệt hoàn toàn với nhánh viết code)* | **Workspace**: `inherit`
- **User Stories & SP**: Kiểm định độc lập toàn bộ **10 User Stories GĐ2 (`US-006`, `US-017`..`US-024`, `US-037` = 62 SP)** và không gây hồi quy cho 23 US GĐ1.
- **File / Thư mục độc quyền được tạo / sửa**:
  - `docs/05-quality-assurance/test-reports/phase-2-qa-report.md` *(Báo cáo kiểm định GĐ2 đầy đủ số liệu đo thực tế, bảng đối chiếu SLO và khuyến nghị Gate 3 GĐ2)*
  - Cập nhật bổ sung phần GĐ2 vào bộ tài liệu QA chuẩn: `docs/05-quality-assurance/{test-plan.md,test-cases.md,bug-reports.md,dod-verification.md}`
  - Các bài test bổ sung (nếu cần) trong `server/gateway/tests/**`, `core-sdk/tests/**`, `client/test/integration/**` (`<= 400` dòng/file).
- **Ma trận Kiểm chứng Bắt buộc phải ghi nhận số liệu thực**:
  1. **Tĩnh, Kiến trúc & Khóa tệp gốc**: Xác nhận 0 thay đổi trái phép trên `proto/v1/*.proto`, `server/migrations/*.sql`, `Cargo.toml`, `Cargo.lock`, `client/pubspec.yaml`; `cargo fmt`, `cargo clippy -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings`, `SQLX_OFFLINE=true cargo check`, `check-dependency-policy.{ps1,sh}` (`0` vi phạm), `ci-cross-compile-5os.{ps1,sh}`, `dart format`, `flutter analyze --fatal-infos --fatal-warnings`, `flutter_rust_bridge_codegen` (`0` drift), `CR = 0`.
  2. **Toàn bộ Unit & Live Integration Tests**: 100% Rust unit + live PG18 integration tests (gồm 3 bộ GĐ2 + 5 bộ GĐ1 không hồi quy), `mobile_battery_proxy_test.rs` (`0` khung mạng & `0` timer sau 30s nền), và 100% Flutter unit/widget/E2E tests xanh.
  3. **Load Test VPS 2 GB Giai Đoạn 2**: Chạy kịch bản tải **`2.000 WS online + 30 cuộc gọi 1-1 P2P đồng thời + coturn`** trên cụm Docker local (PG18 + MinIO + Nginx L4 SNI + `coturn` + `chat-gateway`) → xác minh tổng **Peak RSS `<= 1.400 MB`**, `0` lỗi, STUN/TURN 3478 & TURN-TLS 443 L4 SNI thông suốt, `denied-peer-ip` chặn SSRF `127.0.0.1`/RFC1918, `0%` PII trong log JSON.
  4. **Đối soát Native 5-OS & Store Compliance**: Kiểm tra tĩnh & kiểm chứng mã iOS Swift PushKit *Unconditional Report-Then-End* (`0` NSE chạm WAL, `10s` network-lost cleanup), Android 14+ FGS permission checks (`0 SecurityException`, `canUseFullScreenIntent()`, `filesDir` đóng `LOW-G3-R2-01`), Linux Wayland `Accept`/`Decline` + `xdg-activation` + fallback daemon missing, macOS Entitlements, Windows DPI v2, `POST /reports` và `DELETE /users/me`.

##### `WP-21`: Phản Biện Độc Lập & Rà Soát Gate 3 Giai Đoạn 2
- **Worker, Vai trò & Model**: `critic-wp21` (`agile-critic`) — **`gemini-4-carbon-high`** | **Workspace**: `inherit`
- **User Stories & SP**: Phản biện độc lập toàn bộ sản phẩm bàn giao GĐ2 trước khi trình người dùng duyệt **Gate 3 (GĐ2)**.
- **File / Thư mục độc quyền được tạo / sửa**:
  - `docs/05-quality-assurance/critique-reviews/gate-3-phase-2-critique.md`
- **Tiêu chí hoàn thành (DoD)**:
  - Đánh giá độc lập mã nguồn GĐ2, báo cáo `phase-2-qa-report.md`, bộ tài liệu QA chuẩn và các ràng buộc cứng GĐ2; xác nhận `0` `BLOCKER` / `HIGH` mở, đóng dấu **`[APPROVED FOR GATE]`** để Scrum Master cập nhật `agile-state.md` và trình người dùng duyệt **Gate 3 (GĐ2)**.

### 7.5. Ma Trận Kiểm Toán 0% Xung Đột Tệp Giai Đoạn 2 (Wave 0 → Wave 4)

| Wave | Các WP chạy song song | Phạm vi sở hữu độc quyền (`Directory-Scoped Slice`) & Kiểm chứng tệp dùng chung | Trạng thái xung đột |
| :---: | :--- | :--- | :---: |
| **Wave 0** | `WP-13` *(đơn luồng)* | Độc quyền `server/common/src/config*`, `server/gateway/src/middleware/rate_limit*`, và Pre-wired Stubs (`server/gateway/src/{lib.rs,modules/mod.rs,signaling/mod.rs,push/mod.rs,modules/{calls,reports}/mod.rs}`, `core-sdk/src/{lib.rs,call_fsm/mod.rs}`). **KHÔNG sửa** `proto/v1/*.proto`, `server/migrations/*.sql`, `Cargo.toml`, `Cargo.lock`, `client/pubspec.yaml`. | **0% (Tuần tự)** |
| **Wave 1** | `WP-14`, `WP-15`, `WP-16`, `WP-17` | Không WP nào sửa `lib.rs`, `modules/mod.rs`, `state/**`, `ws_dispatch/**`, `api/**`, `Cargo.toml`, `pubspec.yaml`. Tách cứng 4 vùng: `server/gateway/src/modules/{reports,users,calls}/**` (`WP-14`) vs `server/gateway/src/{signaling,push}/**` (`WP-15`) vs `core-sdk/src/{call_fsm,transport}/**` (`WP-16`) vs `deploy/coturn/**`, `deploy/docker-compose.yml`, `deploy/nginx/**`, `.env.example`, `docs/06-release-deployment/**` (`WP-17`). | **0% Xung đột** |
| **Wave 2** | `WP-18a`, `WP-18b` | Không WP nào sửa `client/pubspec.yaml`, `client/lib/src/rust/**`, `client/lib/shared/sdk/{sdk_bridge_provider,sdk_bridge_calls_mixin,sdk_bridge_mappers,sdk_bridge_events}.dart`. Tách cứng 2 vùng: Native 5 OS `client/{ios,android,linux,macos,windows}/**` (`WP-18a`) vs Flutter FSD Dart `client/lib/**` (trừ 5 tệp FRB/SDK bridge) + `client/test/**` (`WP-18b`). | **0% Xung đột** |
| **Wave 3** | `WP-19a`, `WP-19b` | Tách cứng Server vs Client: `WP-19a` độc quyền `server/gateway/src/{state/**,modules/mod.rs,ws_dispatch/**}`, `server/gateway/tests/{calls_and_turn_test,store_safety_test,push_and_signaling_test}.rs`, `.sqlx/**`; `WP-19b` độc quyền `core-sdk/src/api/**`, `core-sdk/tests/mobile_battery_proxy_test.rs`, `client/lib/src/rust/**`, `client/lib/shared/sdk/{sdk_bridge_provider,sdk_bridge_calls_mixin,sdk_bridge_mappers,sdk_bridge_events}.dart`, `client/test/integration/phase2_call_and_lifecycle_e2e_test.dart`. | **0% Xung đột** |
| **Wave 4** | `WP-20` → `WP-21` *(tuần tự)* | `WP-20` ghi `docs/05-quality-assurance/test-reports/phase-2-qa-report.md` + cập nhật bộ tài liệu QA chuẩn; `WP-21` ghi `docs/05-quality-assurance/critique-reviews/gate-3-phase-2-critique.md`. | **0% (Tuần tự)** |

---

## 8. Kế Hoạch Thực Thi Chi Tiết Giai Đoạn 3 (`WP-22` .. `WP-31`, Sprint 6 — 5 US / 40 SP + `UI-D1` + `SEC-G2-M01..M02`)

Mục này phân rã chi tiết **Giai đoạn 3 (`GĐ3`: Group Call 3–16 SFU, Screen Share 5 OS, Platform-Adaptive UI `UI-D1` & AppSec `SEC-G2-M01..M02`)** được mở khóa theo quyết định **`G3-P2-D2`** (`agile-state.md` §2) trên nền tảng GĐ2 đã nghiệm thu tại `main @ 856111e`.

### 8.1. Ràng Buộc Cứng Giai Đoạn 3 (Phase 3 Hard Guardrails)

1. **Mở Khóa Có Kiểm Soát Crate `server/sfu-node` (`ADR-009`) & Khóa Cứng 3 Nhóm Tệp Hợp Đồng**:
   - Cho phép tạo duy nhất 01 workspace crate mới **`server/sfu-node` (`chat-sfu-node`)** theo **`ADR-009`**: **100% Safe Rust** (`#[forbid(unsafe_code)]`) đằng sau trait **`SfuMediaBackend`** (Zero-Decryption RTP/SRTP Router), **`0` OpenSSL (`openssl`/`openssl-sys`)**, **`0` crate ngoài mới** (chỉ tái sử dụng workspace dependencies đã ghim trong `Cargo.toml`/`Cargo.lock`).
   - **NGHIÊM CẤM sửa** 3 nhóm tệp hợp đồng/phụ thuộc: **`proto/v1/*.proto`**, **`server/migrations/*.sql`**, **`client/pubspec.yaml`**.
   - Ngoại lệ `unsafe_code` duy nhất toàn dự án giữ nguyên tại `core-sdk/src/storage/fts_vi.rs` (+ `#[allow(unsafe_code)]` bọc `mod frb_generated;` trong `core-sdk/src/lib.rs`).
2. **Kỷ Luật Kiến Trúc 3 Cấp, Trần Kích Thước & Chuẩn Tệp**:
   - Mọi tệp code production giữ mục tiêu `150–300` dòng, **trần cứng `<= 400` dòng**; hàm **`<= 60` dòng**; **`Cognitive Complexity <= 15`**; độ sâu lồng nhau `<= 3`; cấm tuyệt đối tệp rác `utils.*`/`helpers.*`.
   - **Tách riêng 100% Unit Tests** (`tests.rs` / `*_tests.rs` / `tests/**` / `*_test.dart`, **0 khối inline `mod tests {`**).
   - **Backend VSA**: Cửa ngõ `mod.rs` duy nhất mỗi miền; `0` `sqlx::query` ngoài `repo.rs`/`repo/*.rs` (`domain.rs` 0% SQL/HTTP/System Clock; `handlers.rs` 0% SQL).
   - **Flutter FSD 6 Tầng (`A4` + `UI-D1`)**: Phụ thuộc 1 chiều `app -> pages -> widgets -> features -> entities -> shared`; cấm 2 slice ngang hàng trong `features/` import nhau; chỉ `client/lib/shared/sdk/**` được import `src/rust/**`; media đi 100% qua Native `Texture(textureId)` (`1..=4096`).
   - **Định dạng xuống dòng**: 100% tệp mã nguồn, cấu hình, script và tài liệu dùng chuẩn **`LF` (`CR = 0`)**.
3. **Ngân Sách Tài Nguyên VPS 4 GB (`A1`, `G3-P2-D2`)**:
   - Tải GĐ3 trên **1 VPS 4 GB RAM / 2–4 vCPU**: **`5.000 WS online + 150–300 msg/s + 30–50 P2P + 5–10 phòng SFU (3–16 người)`** giữ tổng **Peak RSS `<= 3.000 MB` (`73,2% < 80%`)**, thời gian vào phòng SFU **P95 `<= 2,0 s`**, CPU/core SFU **`<= 70%`**, Client Group Call **Upload `<= 1,2 Mbps` / Download `<= 1,5 Mbps`**, RAM Client **`<= 320 MB` (Desktop) / `<= 220 MB` (Mobile)**, **`0%` PII** trong log JSON.

### 8.2. Ma Trận Truy Vết 100% Phạm Vi Giai Đoạn 3 (`US-025`..`US-029`, `UI-D1`, `SEC-G2-M01..M02`)

| Mã Phạm Vi | Phân Loại / Sprint | Nội Dung Cốt Lõi & Ngưỡng Nghiệm Thu | SP | Truy Vết NFR / Audit | Gói Công Việc Phụ Trách (`WP-22`..`WP-31`) |
| :---: | :---: | :--- | :---: | :--- | :--- |
| **`US-025`** | Functional (S6) | Gọi nhóm **3–16 người qua SFU Không Giải Mã** (`chat-sfu-node` Safe Rust sau `SfuMediaBackend`), `CallJoinToken` ký ngắn hạn `<= 5m` (`room_id`, `user_id`, `device_id`, `can_publish`, `can_screen_share`), join P95 `<= 2,0 s`, CPU/core SFU `<= 70%`, cap 16 (`ROOM_CAPACITY_REACHED`), kick mid-call ngắt transport `<= 3s` + chặn reconnect, worker crash phát `RECONNECT_MEDIA` `<= 5s`. | `8` | `NFR-04`, `NFR-05`, `ADR-009` | `WP-22` (scaffold + `SfuConfig` + GCRA `SfuTokenUser`), `WP-23` (`server/sfu-node`), `WP-24` (`modules/calls`, `signaling`), `WP-25` (`core-sdk/sfu`), `WP-27b` (Group Call UI), `WP-28a` (wiring + kick hook + `/readyz` + `phase3_sfu_and_upgrade_test`), `WP-28b` (FRB + E2E), `WP-29`..`WP-31` |
| **`US-026`** | Functional (S6) | Nâng cấp liền mạch **Make-Before-Break 1-1 P2P → Phòng nhóm SFU** khi mời người thứ 3: gián đoạn âm thanh `<= 1,5 s`; người được mời từ chối/timeout `45s` giữ nguyên 1-1 P2P (0 tốn SFU); phòng SFU còn `<= 1` người quá `60s` tự đóng giải phóng RAM; lỗi khởi tạo SFU giữ nguyên 1-1 P2P. | `8` | `NFR-04` | `WP-23` (empty room `60s` + upgrade room alloc), `WP-24` (P2P→SFU signaling + `45s` timeout/fallback), `WP-25` (`call_fsm` + `sfu` Make-Before-Break), `WP-27b` (Add-member & upgrade UI), `WP-28a` (`phase3_sfu_and_upgrade_test`), `WP-28b` (E2E), `WP-30`..`WP-31` |
| **`US-027`** | Functional (S6) | Tối ưu băng thông & RAM gọi nhóm bằng **VP9/AV1 SVC & Viewport-Aware Subscription**: Upload `<= 1,2 Mbps`, Download `<= 1,5 Mbps`, RAM `<= 320 MB` (Desktop) / `<= 220 MB` (Mobile); ô nhỏ nhận lớp `180p`, ưu tiên `2–4` Active Speakers, `pause` luồng ngoài khung nhìn & khi thu nhỏ app, independent BWE (`transport-cc`/GCC) chỉ hạ riêng thành viên mạng yếu, vuốt lưới nhanh debounce `200–300 ms`. | `8` | `NFR-04` | `WP-23` (Active Speaker + SVC layer routing + per-subscriber BWE), `WP-25` (Viewport-aware controller + `200–300 ms` debounce + background pause), `WP-26` (multi-texture `<= 16` pool), `WP-27b` (Paginated grid + Active Speaker highlight), `WP-28b` (FRB + E2E), `WP-30`..`WP-31` |
| **`US-028`** | Functional (S6) | **Chia sẻ màn hình Windows (WGC + Per-Monitor DPI v2) & macOS (TCC Preflight)**: `contentHint="detail"`, `5–15 fps`, `200–800 kbps` tĩnh; Windows mixed DPI `150%`/`100%` không cắt góc/lệch chuột; macOS kiểm tra `CGPreflightScreenCaptureAccess` trước (không phát desktop trống, mở System Settings + nút khởi động lại); đóng cửa sổ đang chia sẻ kết thúc sạch không rớt cuộc gọi. | `8` | `NFR-03`, `NFR-04` | `WP-25` (Screen Share FSM `detail` / `5–15 fps` / `200–800 kbps`), `WP-26` (`client/{windows,macos}/**`), `WP-27b` (`ScreenShareBridge` + macOS TCC prompt & stage UI), `WP-28b` (FRB + E2E), `WP-29`..`WP-31` |
| **`US-029`** | Functional (S6) | **Chia sẻ màn hình Ubuntu/Debian (Wayland PipeWire + X11) & Android 14+ (`mediaProjection` FGS)** *(kèm cầu nối iOS ReplayKit)*: Wayland gọi bất đồng bộ `xdg-desktop-portal` + PipeWire (không treo UI, Cancel sạch, báo rõ gói thiếu nếu không có portal/PipeWire) + X11 fallback; Android 14+ khởi chạy đúng FGS `mediaProjection` (`0 SecurityException`). | `8` | `NFR-03`, `NFR-04` | `WP-25` (Screen Share FSM), `WP-26` (`client/{linux,android,ios}/**`), `WP-27b` (`ScreenShareBridge` + Linux portal error dialog), `WP-28b` (FRB + E2E), `WP-29`..`WP-31` |
| **`UI-D1`** | Architecture / UX (`agile-state.md` §2) | **Platform-Adaptive UI trên Hybrid `A4`**: Giữ 1 codebase Flutter FSD 6 tầng + 100% Native 5-OS Bridges; Desktop `>= 720px` dùng bố cục **2–3 cột Master-Detail** + phím tắt + hover + menu chuột phải; Mobile `< 720px` giữ 1 cột gọn + điều khiển `.adaptive` (iOS Cupertino / Android Material 3). | `—` *(Tech/UX)* | `A4`, `UI-D1` | `WP-27a` (`shared/ui/**`, `widgets/chat/**`, `pages/{chat,contacts,settings}/**`), `WP-27b` (`shared/l10n/**`, adaptive call layout), `WP-28b` (`app/router.dart` + E2E), `WP-30`..`WP-31` |
| **`SEC-G2-M01`** | AppSec Medium (`CWE-770`) | **Tách Body Limit `64 KiB` vs `26 MiB`**: Áp `DefaultBodyLimit::max(64 * 1024)` (`64 KiB`) cho toàn bộ REST JSON routes và chỉ mở `26 MiB` riêng cho `PUT /api/v1/media/{media_id}/upload-stream` trên cả Axum Router (`app/router.rs`) lẫn `location` Nginx (`deploy/nginx/**`). | `—` *(AppSec)* | `SEC-G2-M01`, `NFR-05` | `WP-22` (`deploy/nginx/**`), `WP-24` (`server/gateway/src/app/router.rs`), `WP-28a` (`phase3_security_body_and_reports_test.rs`), `WP-29` (AppSec re-audit), `WP-30`..`WP-31` |
| **`SEC-G2-M02`** | AppSec Medium (`CWE-863`) | **Kiểm tra thành viên trên `POST /api/v1/reports`**: Khi `conversation_id` khác `None`, xác minh `reporter_id` thuộc `conversation_members` (trả lỗi đồng nhất `403 FORBIDDEN` hoặc `404 NOT_FOUND` nếu không thuộc phòng) trước khi ghi `abuse_reports`. | `—` *(AppSec)* | `SEC-G2-M02`, `NFR-05` | `WP-24` (`server/gateway/src/modules/reports/**`), `WP-28a` (`phase3_security_body_and_reports_test.rs`), `WP-29` (AppSec re-audit), `WP-30`..`WP-31` |
| **TỔNG** | **Sprint 6 (`GĐ3`)** | **5 User Stories (`US-025`..`US-029`) + `UI-D1` + `SEC-G2-M01..M02` (Khớp 100% Backlog & Audit)** | **40** | `NFR-03,04,05` | **`WP-22` .. `WP-31` (Wave 0B → Wave 4)** |

### 8.3. Sơ Đồ Phụ Thuộc & Phân Đợt Thực Thi Song Song Giai Đoạn 3 (Wave 0B → Wave 4 DAG)

> *Ghi chú tiền đề*: **Wave 0A** (`tech-lead-p3` soạn `ADR-009` + `tech-stack-decision.md`, `ui-ux-p3` xuất bản `ui-ux-design-system.md` & `screen-specs.md`, `scrum-master-p3` hoàn thiện Mục 8 `sprint-backlog.md`) hoàn tất trước khi mở khóa **Wave 0B (`WP-22`)**.

```mermaid
flowchart LR
    subgraph W0B["Wave 0B - Scaffold & Config (Tuan tu)"]
        WP22["WP-22: server/sfu-node Scaffold, Cargo.toml,\nSfuConfig, GCRA SfuTokenUser, core-sdk/sfu stub,\nNginx 64KiB/26MiB & VPS 4GB Runbook\n(dev-wp22: neon-high, share)"]
    end

    subgraph W1["Wave 1 - SFU Core, Gateway & SDK (3 Workers song song)"]
        WP23["WP-23: server/sfu-node Safe Rust\nZero-Decryption SRTP Router, SVC, BWE,\nCap 16 & Empty Room 60s\n(dev-wp23: neon-high, share)"]
        WP24["WP-24: Gateway calls/reports/signaling\nCallJoinToken <= 5m, P2P->SFU,\nSEC-G2-M01 router & SEC-G2-M02 reports\n(dev-wp24: neon-high, share)"]
        WP25["WP-25: core-sdk sfu/call_fsm/http_client\nMake-Before-Break <= 1.5s, Viewport SVC,\nDebounce 200-300ms & Screen Share FSM\n(dev-wp25: neon-high, share)"]
    end

    subgraph W2["Wave 2 - Native 5-OS & Adaptive Flutter UI (3 Workers song song)"]
        WP26["WP-26: Native 5-OS Screen Share\nWGC DPI v2, macOS TCC, Wayland PipeWire/X11,\nAndroid 14+ mediaProjection, iOS & Multi-Texture\n(dev-wp26: neon-high, share)"]
        WP27a["WP-27a: UI-D1 Adaptive Shell >= 720px\nMaster-Detail 2-3 Cot, Phim Tat, Hover,\nContext Menu & .adaptive Controls\n(dev-wp27a: hydrogen-high, share)"]
        WP27b["WP-27b: ScreenShareBridge, L10n &\nGroup Call 3-16 Controller/Grid UI\n(dev-wp27b: hydrogen-high, share)"]
    end

    subgraph W3["Wave 3 - Wiring, FRB Codegen & Live Tests (2 Workers song song)"]
        WP28a["WP-28a: Gateway Wiring (state, modules/mod,\nconversations kick, probes, admin_socket, ws),\n2 Live PG18 Suites, Load Harness & .sqlx\n(dev-wp28a: neon-high, share)"]
        WP28b["WP-28b: core-sdk/api, FRB v2 Codegen,\nshared/sdk, router/coordinator &\nPhase 3 Adaptive + ScreenShare E2E\n(dev-wp28b: neon-high, share)"]
    end

    subgraph W4["Wave 4 - AppSec, QA VPS 4GB & Critic Gate 3 (Tuan tu)"]
        WP29["WP-29: Independent AppSec Audit\nSEC-G2-M01/M02, SFU Safe Rust & Token/BOLA\n(sec-audit-p3: carbon-high, inherit)"]
        WP30["WP-30: Independent QA & Load VPS 4GB\n5k WS + 5-10 SFU <= 3,000 MB + 5-OS Parity\n(qa-wp30: carbon-medium / argon-high, inherit)"]
        WP31["WP-31: Independent Critique & Gate 3 GD3\n(critic-wp31: carbon-high, inherit)"]
    end

    WP22 --> WP23
    WP22 --> WP24
    WP22 --> WP25

    WP25 --> WP26
    WP22 --> WP27a
    WP25 --> WP27b

    WP23 --> WP28a
    WP24 --> WP28a

    WP25 --> WP28b
    WP26 --> WP28b
    WP27a --> WP28b
    WP27b --> WP28b

    WP28a --> WP29
    WP28b --> WP29
    WP29 --> WP30
    WP30 --> WP31
```

### 8.4. Chi Tiết Các Gói Công Việc Giai Đoạn 3 (`WP-22` .. `WP-31`)

---

#### Wave 0B — Scaffold `server/sfu-node`, `SfuConfig`, GCRA `SfuTokenUser` & Hạ Tầng VPS 4 GB *(Chạy tuần tự sau Wave 0A)*

##### `WP-22`: Scaffold Crate `server/sfu-node` (`chat-sfu-node`), Workspace `Cargo.toml`, `SfuConfig`, GCRA `SfuTokenUser`, `core-sdk/src/sfu/mod.rs` & Runbook VPS 4 GB
- **Worker, Vai trò & Model**: `dev-wp22` (`agile-developer` Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **Phạm vi đóng góp**: Khóa toàn bộ nền móng cấu hình, workspace crate `chat-sfu-node` theo `ADR-009`, giới hạn Nginx `SEC-G2-M01` và cấu hình VPS 4 GB cho toàn bộ Wave 1–3.
- **File / Thư mục độc quyền được tạo / sửa**:
  - `Cargo.toml` *(thêm duy nhất member `"server/sfu-node"` & khai báo nội bộ `chat-sfu-node = { path = "server/sfu-node" }` — **KHÔNG** thêm crate ngoài mới, giữ nguyên `Cargo.lock` không kéo `openssl`/`openssl-sys`)* & `server/gateway/Cargo.toml` *(thêm phụ thuộc nội bộ `chat-sfu-node = { workspace = true }`)*.
  - `server/sfu-node/**` *(tạo mới khung crate `chat-sfu-node`: `Cargo.toml` kế thừa `[workspace.lints]` với `unsafe_code = "forbid"`, `src/lib.rs`, `src/backend/mod.rs` định nghĩa trait `SfuMediaBackend`, `src/{room,router,svc,token,metrics}/mod.rs` pre-wired stubs để `WP-23` triển khai 100% Safe Rust mà không sửa `Cargo.toml`)*.
  - `server/common/src/config*` *(bổ sung `SfuConfig` bọc Zero-PII `Redacted<T>`: `SFU_ENABLED`, `SFU_MAX_ROOMS` mặc định `10`, `SFU_MAX_PARTICIPANTS_PER_ROOM` mặc định `16`, `SFU_JOIN_TOKEN_TTL_SECS` kẹp cứng `<= 300`, `SFU_EMPTY_ROOM_TIMEOUT_SECS` mặc định `60`, `SFU_WORKER_COUNT` mặc định `2`, `SFU_UDP_MIN_PORT`/`SFU_UDP_MAX_PORT`, `SFU_SIGNING_SECRET`)* + unit tests tách riêng.
  - `server/gateway/src/middleware/rate_limit*` *(bổ sung bucket GCRA **`SfuTokenUser`** bounded memory giới hạn cấp `CallJoinToken` theo `user_id`)* + unit tests tách riêng.
  - `core-sdk/src/lib.rs` & `core-sdk/src/sfu/mod.rs` *(pre-wired stub cho `WP-25`, giữ `#[allow(unsafe_code)]` duy nhất cho `frb_generated`)*.
  - `.env.example`, `deploy/docker-compose.yml`, `deploy/nginx/**` *(cấu hình tài nguyên VPS 4 GB `<= 3.000 MB`, dải cổng UDP SFU, và đóng phần Nginx của **`SEC-G2-M01`**: mặc định `client_max_body_size 64k;` trên `/api/` và mở `client_max_body_size 26m;` duy nhất cho `location ~ ^/api/v1/media/[^/]+/upload-stream$`)* & `docs/06-release-deployment/**` *(cập nhật runbook triển khai, checklist & rollback cho cấu hình VPS 4 GB RAM + SFU)*.
- **Ràng buộc cấm sửa**: KHÔNG sửa `proto/v1/*.proto`, `server/migrations/*.sql`, `client/pubspec.yaml`; 0 crate ngoài mới; 0 OpenSSL.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy --workspace --all-targets --all-features -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings
  SQLX_OFFLINE=true cargo check --workspace --all-targets
  cargo test --workspace --lib --bins
  docker compose -f deploy/docker-compose.yml config -q
  bash scripts/check-dependency-policy.sh
  ```
  - **DoD**: `chat-sfu-node` biên dịch sạch với `#[forbid(unsafe_code)]` và `0` crate ngoài mới; `SfuConfig` Zero-PII & GCRA `SfuTokenUser` pass unit test; Nginx cấu hình `64k` vs `26m` hợp lệ `nginx -t`; `check-dependency-policy` `0` vi phạm; `CR = 0`.

---

#### Wave 1 — SFU Core Engine, Gateway Calls/Reports/Signaling & `core-sdk` SFU/FSM *(3 Workers song song trên `workspace: "share"` — 0% File Collision)*

##### `WP-23`: Lõi SFU Không Giải Mã 100% Safe Rust (`server/sfu-node/**`)
- **Worker, Vai trò & Model**: `dev-wp23` (`agile-developer` Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-025` *(SFU core — 5/8 SP)*, `US-026` *(room alloc & empty cleanup — 2/8 SP)*, `US-027` *(SVC + Active Speaker + per-subscriber BWE — 4/8 SP)* — **11 SP**
- **Thư mục lát cắt độc quyền (`Directory-Scoped Slice` — mỗi file prod `<= 400` dòng, tách riêng `tests.rs`)**:
  - `server/sfu-node/src/**` & `server/sfu-node/tests/**` *(KHÔNG sửa `server/sfu-node/Cargo.toml`)*:
    - `backend/**`: Hiện thực 100% Safe Rust cho trait **`SfuMediaBackend`** — Zero-Decryption RTP/SRTP Packet Router (chỉ định tuyến tiêu đề RTP/SSRC/layer metadata, tuyệt đối không giải mã payload media, hỗ trợ đa worker `1–2` workers).
    - `token/**`: Xác thực chữ ký `CallJoinToken` (`<= 5 phút`, kiểm tra `room_id`, `user_id`, `device_id`, `can_publish`, `can_screen_share`, chống replay/expired).
    - `room/**`: Quản lý vòng đời 5–10 phòng đồng thời, **trần cứng 16 thành viên/phòng** (người thứ 17 trả `ROOM_CAPACITY_REACHED`), hỗ trợ `kick_participant` ngắt transport trong **`<= 3s`** + chặn reconnect, tự động đóng phòng khi còn **`<= 1` người quá `60s`**, và cơ chế phát tín hiệu phục hồi **`RECONNECT_MEDIA`** khi worker restart (`<= 5s`).
    - `svc/**`: Bộ chọn lớp **VP9/AV1 SVC** & **Viewport-Aware Subscription** (cấp lớp `180p` cho ô nhỏ, ưu tiên `2–4` Active Speakers, hỗ trợ `pause`/`resume` theo khung nhìn và thu nhỏ app) cùng **Independent BWE (`transport-cc`/GCC)** chỉ hạ lớp cho riêng thành viên mạng yếu mà không ảnh hưởng người còn lại.
    - `metrics/**`: Phơi bày bộ đếm số phòng active, số participant, số luồng paused, gói SRTP chuyển tiếp và ước lượng CPU/RAM worker.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy -p chat-sfu-node --all-targets -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings
  cargo test -p chat-sfu-node --lib
  cargo test -p chat-sfu-node --tests
  bash scripts/check-dependency-policy.sh
  ```
  - **DoD**: `0` dòng `unsafe`, `0` OpenSSL, `0` crate ngoài mới; unit & integration tests (với `Clock` tiêm được) chứng minh cap 16 `ROOM_CAPACITY_REACHED`, kick `<= 3s`, empty room `60s`, worker crash `RECONNECT_MEDIA`, independent BWE không làm giảm chất lượng 7 người còn lại, và `<= 400` dòng/file prod, `CR = 0`.

##### `WP-24`: Server Gateway — `CallJoinToken`, Make-Before-Break P2P→SFU Signaling & Đóng `SEC-G2-M01` / `SEC-G2-M02`
- **Worker, Vai trò & Model**: `dev-wp24` (`agile-developer` Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-025` *(token & RBAC — 2/8 SP)*, `US-026` *(server upgrade signaling — 3/8 SP)* + đóng **`SEC-G2-M01`** & **`SEC-G2-M02`** — **5 SP**
- **Thư mục lát cắt độc quyền (`Directory-Scoped Slice` — mỗi miền VSA tách `mod.rs`/`types`/`domain`/`repo`/`handlers`/`tests.rs`, `<= 400` dòng/file prod)**:
  - `server/gateway/src/modules/calls/**`: Bổ sung endpoint cấp **`CallJoinToken`** (`<= 5 phút`, kiểm tra RBAC `conversation_members` & GCRA `SfuTokenUser`, gắn cờ `can_publish`/`can_screen_share`, Zero-PII log) và kiểm tra điều kiện nâng cấp P2P → SFU.
  - `server/gateway/src/modules/reports/**`: **Đóng `SEC-G2-M02` (`CWE-863`)** — khi `conversation_id` là `Some(cid)` trong `POST /api/v1/reports`, truy vấn `conversation_members` xác minh `reporter_id` là thành viên hợp lệ trước khi chèn `abuse_reports`; trả lỗi đồng nhất `403 FORBIDDEN` (hoặc `404 NOT_FOUND` không rò rỉ sự tồn tại phòng) nếu không thuộc phòng.
  - `server/gateway/src/signaling/**`: Mở rộng điều phối Group Call 3–16 & **Make-Before-Break 1-1 P2P → SFU (`US-026`)**: khi A đang gọi 1-1 với B và mời C, giữ nguyên phiên P2P cho tới khi C đồng ý và A/B thiết lập xong transport SFU; nếu C từ chối / timeout `45s` hoặc SFU trả lỗi/đầy → **giữ nguyên 1-1 P2P không tốn tài nguyên SFU**; hỗ trợ chuyển tiếp lệnh `kick_participant` và `RECONNECT_MEDIA`.
  - `server/gateway/src/app/router.rs`: **Đóng `SEC-G2-M01` (`CWE-770`)** — tách lớp giới hạn thân gói tin trên Axum Router: mặc định **`DefaultBodyLimit::max(64 * 1024)` (`64 KiB`)** cho toàn bộ REST JSON routes và gắn riêng **`DefaultBodyLimit::max(26 * 1024 * 1024)` (`26 MiB`)** duy nhất cho route `PUT /api/v1/media/{media_id}/upload-stream`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy -p chat-gateway --all-targets -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings
  cargo test -p chat-gateway --lib modules::calls:: modules::reports:: signaling:: app::
  bash scripts/check-dependency-policy.sh
  ```
  - **DoD**: Unit tests chứng minh: payload JSON `> 64 KiB` trên `/auth/login`, `/reports`, `/conversations` bị từ chối `413 Payload Too Large` trong khi `/media/{id}/upload-stream` vẫn nhận tới `26 MiB` (`SEC-G2-M01`); người ngoài phòng gửi `POST /reports` kèm `conversation_id` bị chặn (`SEC-G2-M02`); Make-Before-Break P2P→SFU rollback sạch khi C từ chối/`45s` timeout/SFU lỗi; `0` `sqlx::query` trong `domain.rs`/`handlers.rs`; `<= 400` dòng/file, `CR = 0`.

##### `WP-25`: Client `core-sdk` — SFU Session, Make-Before-Break P2P→SFU, Viewport-Aware SVC & Screen Share FSM
- **Worker, Vai trò & Model**: `dev-wp25` (`agile-developer` Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-025` *(client SFU — 1/8 SP)*, `US-026` *(client Make-Before-Break — 3/8 SP)*, `US-027` *(Viewport SVC + debounce — 3/8 SP)*, `US-028`/`US-029` *(Screen Share FSM — 2 SP)* — **9 SP**
- **Thư mục lát cắt độc quyền (`Directory-Scoped Slice` — mỗi file prod `<= 400` dòng + `tests.rs` tách riêng)**:
  - `core-sdk/src/sfu/**`:
    - Quản lý phiên gọi nhóm 3–16 với `CallJoinToken` (`<= 5m`), xử lý `ROOM_CAPACITY_REACHED`, tự động thương lượng lại trong **`<= 5s`** khi nhận `RECONNECT_MEDIA` (không đóng cửa sổ họp).
    - **Make-Before-Break P2P → SFU (`US-026`)**: mở song song transport SFU, đồng bộ xác nhận sẵn sàng rồi mới đóng PeerConnection P2P cũ với độ gián đoạn âm thanh **`<= 1,5 s`**; tự hủy nhánh SFU và giữ nguyên P2P nếu nâng cấp lỗi/bị hủy.
    - **Viewport-Aware SVC & Active Speaker (`US-027`)**: tính tập đăng ký lớp `180p` cho ô nhỏ, ưu tiên `2–4` Active Speakers, gửi lệnh `pause` cho luồng ngoài khung nhìn hoặc khi ứng dụng thu nhỏ, áp **debounce `200–300 ms`** khi người dùng vuốt lưới nhanh, thực thi trần băng thông **Upload `<= 1,2 Mbps` / Download `<= 1,5 Mbps`**.
    - **Screen Share State Machine (`US-028`, `US-029`)**: áp cấu hình `contentHint="detail"`, **`5–15 fps`**, **`200–800 kbps`**, tự kết thúc chia sẻ sạch và báo cả phòng khi cửa sổ/nguồn bị đóng mà không làm rớt cuộc gọi.
  - `core-sdk/src/call_fsm/**`: Mở rộng chuyển pha `Active1to1 -> UpgradingToSfu -> ActiveSfu` và nhánh rollback sạch về `Active1to1`.
  - `core-sdk/src/transport/http_client/**`: Bổ sung REST client gọi endpoint cấp `CallJoinToken` SFU & nâng cấp phòng gọi.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy -p core-sdk --all-targets -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings
  cargo test -p core-sdk --lib sfu:: call_fsm:: transport::http_client::
  bash scripts/check-dependency-policy.sh
  ```
  - **DoD**: Unit tests (dùng `Clock` tiêm được) chứng minh đủ: Make-Before-Break `<= 1,5 s` & rollback P2P, `RECONNECT_MEDIA` `<= 5s`, Viewport debounce `200–300 ms` + background pause + trần `1,2/1,5 Mbps`, Screen Share `detail`/`5–15 fps`/`200–800 kbps` & đóng cửa sổ an toàn; `<= 400` dòng/file, `CR = 0`.

---

#### Wave 2 — Native 5-OS Screen Share & Flutter Platform-Adaptive / Group Call UI *(3 Workers song song trên `workspace: "share"` — 0% File Collision; KHÔNG sửa `client/pubspec.yaml`)*

##### `WP-26`: Native 5-OS Screen Share & Multi-Texture Pool (`client/{windows,macos,linux,android,ios}/**`)
- **Worker, Vai trò & Model**: `dev-wp26` (`agile-developer` Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-027` *(multi-texture pool — 1/8 SP)*, `US-028` *(Windows WGC DPI v2 + macOS TCC — 5/8 SP)*, `US-029` *(Linux Wayland PipeWire/X11 + Android 14+ `mediaProjection` + iOS ReplayKit — 5/8 SP)* — **11 SP**
- **Thư mục lát cắt độc quyền (`Directory-Scoped Slice` — mỗi file prod `<= 400` dòng)**:
  - `client/windows/**` *(C++)*: Triển khai **Windows Graphics Capture (WGC)** kèm Per-Monitor DPI Awareness v2 xử lý chuẩn nhiều màn hình mixed DPI (`150%` / `100%`, không cắt góc hay lệch tọa độ chuột), phát sự kiện `onCaptureSourceClosed` khi cửa sổ chia sẻ bị đóng; mở rộng pool `Texture` hỗ trợ đồng thời tới 16 video + 1 screen share (kẹp cứng kích thước `1..=4096`).
  - `client/macos/**` *(Swift)*: Kiểm tra quyền trước bằng **`CGPreflightScreenCaptureAccess()`** (tuyệt đối không phát desktop trống khi chưa cấp quyền), mở thẳng `x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture` + trả cờ yêu cầu khởi động lại ứng dụng; triển khai capture cửa sổ/màn hình kèm multi-texture pool (`1..=4096`).
  - `client/linux/**` *(C++/GIO/PipeWire)*: Triển khai luồng bất đồng bộ **`xdg-desktop-portal` (`org.freedesktop.portal.ScreenCast`) + PipeWire** cho Ubuntu 22.04/24.04 & Debian 12 Wayland (không treo UI khi mở hộp thoại hệ thống, xử lý Cancel quay về bình thường ngay, bắt lỗi thiếu `xdg-desktop-portal`/PipeWire trả rõ tên gói hệ thống cần cài) + **X11 capture fallback**; mở rộng multi-texture pool (`1..=4096`).
  - `client/android/**` *(Kotlin + `AndroidManifest.xml`)*: Khai báo quyền `FOREGROUND_SERVICE_MEDIA_PROJECTION`, triển khai `MediaProjectionForegroundService` đúng trình tự Android 14+ (xin `MediaProjectionManager.createScreenCaptureIntent()` → `startForeground(..., FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION)` → `getMediaProjection`, đảm bảo **`0 SecurityException`**); hỗ trợ multi-texture pool (`1..=4096`).
  - `client/ios/**` *(Swift)*: Triển khai `ScreenShareBridge.swift` (`ReplayKit` / `RPSystemBroadcastPickerView` bridge) + multi-texture pool (`1..=4096`), giữ nguyên **`0`** NSE chạm SQLite WAL.
- **Ràng buộc cấm sửa**: KHÔNG sửa `client/pubspec.yaml`, `client/lib/**`, `client/test/**`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  bash scripts/check-dependency-policy.sh
  ```
  - **DoD**: Đầy đủ mã native 5 OS sạch sẽ, `<= 400` dòng/file, `CR = 0`, kẹp cứng `1..=4096` mọi texture, 0 `SecurityException` pattern trên Android 14+, 0 phát desktop trống trên macOS TCC, 0 treo UI Wayland Portal, 0 NSE chạm SQLite WAL.

##### `WP-27a`: Flutter `UI-D1` Platform-Adaptive Shell & Desktop Affordances (`shared/ui/**`, `widgets/chat/**`, `pages/{chat,contacts,settings}/**`)
- **Worker, Vai trò & Model**: `dev-wp27a` (`agile-developer` Chuẩn) — **`gemini-4-hydrogen-high`** | **Workspace**: `share`
- **Phạm vi đóng góp**: Triển khai trọn vẹn **`UI-D1` Platform-Adaptive UI** theo đặc tả `ui-ux-design-system.md` & `screen-specs.md` (Wave 0A).
- **Thư mục lát cắt độc quyền (`Directory-Scoped Slice` — tuân thủ FSD 6 tầng, `<= 400` dòng/file prod)**:
  - `client/lib/shared/ui/**`: Hệ thống breakpoints thích ứng (`< 720px` Mobile 1 cột, `>= 720px` Desktop **2–3 cột Master-Detail**), `AdaptiveScaffold` / Navigation Rail, bộ điều khiển `.adaptive` (iOS Cupertino vs Android Material 3 / Desktop), Keyboard Shortcuts registry (`Ctrl/Cmd+K`, `Esc`, `Ctrl/Cmd+Enter`), hover states & context menu (menu chuột phải).
  - `client/lib/widgets/chat/**`: Nâng cấp bong bóng tin nhắn, thanh nhập liệu, hàng hội thoại hỗ trợ hover actions, menu chuột phải (Trả lời / Sửa / Thu hồi / Sao chép / Báo cáo) và hiển thị tối ưu cho màn hình rộng.
  - `client/lib/pages/chat/**`, `client/lib/pages/contacts/**`, `client/lib/pages/settings/**`: Tích hợp bố cục Master-Detail 2–3 cột trên Desktop (`>= 720px`) và giữ điều hướng 1 cột mượt mà trên Mobile (`< 720px`).
  - `client/test/ui/**`: Bộ Widget tests kiểm chứng đầy đủ breakpoint `< 720px` vs `>= 720px`, `.adaptive` iOS/Android, phím tắt & menu chuột phải.
- **Ràng buộc cấm sửa**: KHÔNG sửa `client/pubspec.yaml`, `client/{windows,macos,linux,android,ios}/**`, `client/lib/shared/{platform,l10n,sdk}/**`, `client/lib/{entities,features,widgets,pages}/call/**`, `client/lib/app/{router,app_call_coordinator}.dart`, `client/lib/src/rust/**`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  bash scripts/check-dependency-policy.sh
  cd client && dart format --line-length=100 --output=none --set-exit-if-changed lib test && flutter analyze --fatal-infos --fatal-warnings && flutter test test/ui/ --reporter expanded
  ```
  - **DoD**: 0 vi phạm FSD 6 tầng & trần `<= 400` dòng; `dart format`, `flutter analyze --fatal-infos --fatal-warnings` & 100% widget tests xanh trong Docker `chat-flutter-sdk:local`; `CR = 0`.

##### `WP-27b`: Flutter `ScreenShareBridge`, Localization & Group Call 3–16 Controller/UI (`shared/{platform,l10n}/**`, `{entities,features,widgets,pages}/call/**`)
- **Worker, Vai trò & Model**: `dev-wp27b` (`agile-developer` Chuẩn) — **`gemini-4-hydrogen-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-028` *(Flutter Screen Share UI/TCC — 2/8 SP)*, `US-029` *(Flutter Linux/Android Screen Share UI — 2/8 SP)* — **4 SP** *(kèm UI gọi nhóm cho `US-025`, `US-026`, `US-027`)*
- **Thư mục lát cắt độc quyền (`Directory-Scoped Slice` — tuân thủ FSD 6 tầng, `<= 400` dòng/file prod)**:
  - `client/lib/shared/platform/**`: Triển khai `ScreenShareBridge` giao tiếp `MethodChannel` 5 OS (Windows WGC, macOS TCC preflight + System Settings + nút restart, Linux Wayland PipeWire/X11 cancel & missing-package guide, Android 14+ `mediaProjection`, iOS ReplayKit) và quản lý Multi-Texture IDs (`Texture(textureId: ...)`).
  - `client/lib/shared/l10n/**`: Bổ sung đầy đủ keys bản địa hóa (VI/EN) cho Group Call 3–16, P2P→SFU upgrade, `ROOM_CAPACITY_REACHED`, `RECONNECT_MEDIA`, Screen Share 5 OS (macOS TCC, Linux PipeWire, Android `mediaProjection`) và Adaptive UI.
  - `client/lib/entities/call/**`: Mở rộng UI models cho Group Call participants (`<= 16`), Active Speakers, SVC viewport page, Screen Share state.
  - `client/lib/features/call/**`, `client/lib/widgets/call/**`, `client/lib/pages/call/**`: Controller & giao diện Group Call 3–16 (lưới phân trang Viewport-Aware kèm debounce `200–300 ms`, viền nổi bật Active Speaker, sân khấu Screen Share sắc nét chữ, nút "Thêm người" kích hoạt Make-Before-Break P2P → SFU, biểu ngữ `RECONNECT_MEDIA` / `ROOM_CAPACITY_REACHED`, hộp thoại hướng dẫn quyền macOS TCC & Linux PipeWire).
  - `client/test/features/call/**` & `client/test/platform/**`: Unit & Widget tests dùng `mocktail` kiểm chứng Group Call grid, viewport debounce, P2P→SFU UI transitions, và `ScreenShareBridge` 5 OS.
- **Ràng buộc cấm sửa**: KHÔNG sửa `client/pubspec.yaml`, `client/{windows,macos,linux,android,ios}/**`, `client/lib/shared/{ui,sdk}/**`, `client/lib/widgets/chat/**`, `client/lib/pages/{chat,contacts,settings}/**`, `client/lib/app/{router,app_call_coordinator}.dart`, `client/lib/src/rust/**`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  bash scripts/check-dependency-policy.sh
  cd client && dart format --line-length=100 --output=none --set-exit-if-changed lib test && flutter analyze --fatal-infos --fatal-warnings && flutter test test/features/call/ test/platform/ --reporter expanded
  ```
  - **DoD**: 0 vi phạm FSD 6 tầng & trần `<= 400` dòng; `StreamProvider.autoDispose` + `ref.select()`; `dart format`, `flutter analyze --fatal-infos --fatal-warnings` & 100% unit/widget tests xanh trong Docker `chat-flutter-sdk:local`; `CR = 0`.

---

#### Wave 3 — Đấu Nối Entrypoint Server/Client, FRB v2 Codegen, Live PG18 & Load Harness *(2 Workers song song — 0% File Collision)*

##### `WP-28a`: Đấu Nối Server Gateway (`state`, `modules/mod.rs`, `conversations`, `probes`, `admin_socket`, `ws_dispatch`), 2 Bộ Live PG18 Tests, Load Harness VPS 4 GB & `.sqlx` Cache
- **Worker, Vai trò & Model**: `dev-wp28a` (`agile-developer` Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **Phạm vi đóng góp**: Tích hợp đầu-cuối phía Server cho `US-025`, `US-026`, `US-027`, `SEC-G2-M01`, `SEC-G2-M02` và chuẩn bị công cụ kiểm tải VPS 4 GB.
- **File / Thư mục độc quyền được tạo / sửa**:
  - `server/gateway/src/state/**`: Gắn `SfuManager`/`SfuMediaBackend`, `SfuConfig` và bucket GCRA `SfuTokenUser` vào `AppState`.
  - `server/gateway/src/modules/mod.rs`: Mount đầy đủ routes SFU (`CallJoinToken`, nâng cấp P2P→SFU) đi qua phân tầng body limit `SEC-G2-M01`.
  - `server/gateway/src/modules/conversations/**`: Gắn hook khi `OWNER`/`ADMIN` xóa thành viên khỏi phòng nhóm → tự động gọi `SfuManager::kick_participant` ngắt transport SFU trong **`<= 3s`** & chặn reconnect (`US-025` AC#3).
  - `server/gateway/src/modules/probes/**`: Mở rộng `/readyz` kiểm tra sức khỏe SFU worker (`US-041` AC#1) và `/metrics` xuất OpenMetrics cho số phòng SFU, số người tham gia, trạng thái worker.
  - `server/gateway/src/admin_socket/**`: Bổ sung thống kê phòng SFU đang chạy vào lệnh `stats` (`US-042` AC#1).
  - `server/gateway/src/ws_dispatch/**`: Đấu nối khung báo hiệu Group Call SFU, Make-Before-Break P2P→SFU, viewport pause/resume và `RECONNECT_MEDIA`.
  - **2 bộ Live PostgreSQL 18 Integration Tests** (`server/gateway/tests/`, mỗi file `<= 400` dòng):
    1. `server/gateway/tests/phase3_sfu_and_upgrade_test.rs` *(kiểm chứng `CallJoinToken <= 5m`, cap 16 `ROOM_CAPACITY_REACHED`, kick mid-call `<= 3s`, Make-Before-Break P2P→SFU & decline/timeout `45s` giữ nguyên P2P, empty room `60s`, worker crash `RECONNECT_MEDIA`)*.
    2. `server/gateway/tests/phase3_security_body_and_reports_test.rs` *(kiểm chứng đóng triệt để **`SEC-G2-M01`**: payload `> 64 KiB` bị chặn `413` trên JSON routes còn `/media/{id}/upload-stream` cho phép tới `26 MiB`; và **`SEC-G2-M02`**: `POST /reports` có `conversation_id` chặn người không phải thành viên `conversation_members`)*.
  - `scripts/load-test/phase3_sfu_load_harness.py` *(`<= 400` dòng — kịch bản tải VPS 4 GB: **`5.000 WS + 150–300 msg/s + 30–50 P2P + 5–10 phòng SFU`**, đo Peak RSS `<= 3.000 MB`, join P95 `<= 2,0 s`, CPU/core SFU `<= 70%`, `0%` PII)*.
  - `.sqlx/**`: Chạy `cargo sqlx prepare --workspace` cập nhật cache biên dịch offline.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy --workspace --all-targets --all-features -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings
  SQLX_OFFLINE=true cargo check --workspace --all-targets
  cargo test --workspace --lib --bins
  TEST_REQUIRE_LIVE_DB=1 cargo test -p chat-gateway --test phase3_sfu_and_upgrade_test --test phase3_security_body_and_reports_test
  python -m py_compile scripts/load-test/phase3_sfu_load_harness.py
  bash scripts/check-dependency-policy.sh
  ```
  - **DoD**: `SQLX_OFFLINE=true` biên dịch `0` warning; 2/2 bộ Live PG18 integration tests xanh 100%; `phase3_sfu_load_harness.py` biên dịch cú pháp sạch; `0` vi phạm VSA/400-line policy; `CR = 0`.

##### `WP-28b`: Đấu Nối `core-sdk/src/api/**`, FRB v2 Codegen, `shared/sdk/**`, `app/{router,app_call_coordinator}.dart` & Phase 3 E2E
- **Worker, Vai trò & Model**: `dev-wp28b` (`agile-developer` Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **Phạm vi đóng góp**: Tích hợp đầu-cuối phía Client cho toàn bộ `US-025`..`US-029` và `UI-D1`, đảm bảo `0` drift FRB v2 và 5-OS cross-compile xanh.
- **File / Thư mục độc quyền được tạo / sửa**:
  - `core-sdk/src/api/**` *(mỗi file prod `<= 400` dòng: phơi bày đầy đủ hàm `#[frb]` cho Group Call SFU join/leave/upgrade, Make-Before-Break P2P→SFU, Viewport-aware subscription/debounce/pause và Screen Share state events)*.
  - `client/lib/src/rust/**` *(mã tự sinh bởi `flutter_rust_bridge_codegen generate` — yêu cầu `0` drift)*.
  - `client/lib/shared/sdk/**` *(`sdk_interface.dart`, `sdk_bridge_provider.dart`, `sdk_bridge_calls_mixin.dart`, `sdk_bridge_mappers.dart`, `sdk_bridge_events.dart` — cửa ngõ duy nhất import `src/rust/**`)*.
  - `client/lib/app/router.dart` & `client/lib/app/app_call_coordinator.dart` *(đấu nối tuyến Adaptive Shell `UI-D1` `>= 720px` / `< 720px`, luồng chuyển mạch P2P → SFU và sự kiện `ScreenShareBridge` 5 OS)*.
  - `client/test/integration/phase3_sfu_adaptive_and_screenshare_e2e_test.dart` *(E2E xác minh Group Call 3–16, Make-Before-Break P2P→SFU, Viewport debounce `200–300 ms`, Screen Share 5-OS bridges gồm macOS TCC/Linux PipeWire/Android `mediaProjection`, và `UI-D1` Master-Detail Desktop vs Mobile)*.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy -p core-sdk --all-targets -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings
  cargo test -p core-sdk --lib
  flutter_rust_bridge_codegen generate && git diff --exit-code client/lib/src/rust/
  bash scripts/ci-cross-compile-5os.sh
  bash scripts/check-dependency-policy.sh
  cd client && dart format --line-length=100 --output=none --set-exit-if-changed lib test && flutter analyze --fatal-infos --fatal-warnings && flutter test --reporter expanded
  ```
  - **DoD**: `0` drift FRB v2; `phase3_sfu_adaptive_and_screenshare_e2e_test.dart` & toàn bộ `flutter test` xanh; `scripts/ci-cross-compile-5os.{ps1,sh}` PASS; `0` vi phạm FSD/400-line policy; `CR = 0`.

---

#### Wave 3.5 — Rà Soát & Tái Cấu Trúc Clean Code Toàn Dự Án (`WP-28c`..`WP-28f` — Chạy song song 4 nhánh `share` 0% xung đột)

> **Mục tiêu toàn cục Wave 3.5**: Đưa **100%** tệp mã nguồn production VÀ tệp test/script toàn dự án (`.rs`, `.dart`, `.swift`, `.kt`, `.cc`, `.cpp`, `.h`, `.py`, trừ `proto/src/generated/` và `frb_generated*`) xuống **`<= 400` dòng/tệp**, ưu tiên co gọn các tệp production sát trần `370..399` dòng về `150–320` dòng, tách **30 tệp test `> 400` dòng** theo mô-đun nghiệp vụ (`// Arrange / Act / Assert`, `<= 360` dòng/tệp), chuẩn hóa Clean Code (`Stepdown`, Guard Clauses `nesting <= 3`, `<= 60` LOC/hàm, `cognitive_complexity <= 15`, thứ tự `use` 3 nhóm / Dart `directives_ordering`, `const SQL_*`, `AppSemanticColors` + `L10nKeys`, `Zeroize`/Zero-PII, xử lý tường minh `let _ =`), **cấm đặt tên file/thư mục chứa `utils`/`util`/`helpers`/`helper`**, giữ **`0` FRB drift**, **`passed_after >= passed_before`**, **`CR = 0`**, và `0` thay đổi trên `proto/v1/**`, `server/migrations/**`, `Cargo.*`, `client/pubspec.*`.

##### `WP-28c`: Clean Code & Tách Test `> 400` Dòng — Server Workspace (`server/**`)
- **Worker, Vai trò & Model**: `clean-server` (`agile-developer` Lõi) — **`gemini-4-neon-high`** *(dự phòng: `gemini-4-hydrogen-xhigh`)* | **Workspace**: `share`
- **Phạm vi sở hữu độc quyền**: `server/{common,sync-engine,sfu-node,admin-cli,gateway}/**` *(cấm sửa `Cargo.toml`, `Cargo.lock`, `server/*/Cargo.toml`, `proto/**`, `server/migrations/**`, `.sqlx/**`)*.
- **Hạng mục bắt buộc**:
  - Tách gọn **13 file test `> 400` dòng** (`ws_dispatch/tests.rs` `1275`, `signaling/tests.rs` `904`, `sfu_router_integration_test.rs` `770`, `modules/users/tests.rs` `641`, `modules/media/tests/mod.rs` `622`, `watermark/tests.rs` `588`, `push_and_signaling_test.rs` `517`, `modules/auth/tests/mod.rs` `516`, `modules/calls/tests.rs` `496`, `ws/session/tests.rs` `491`, `conversations/tests/mod.rs` `476`, `ttl_gc/tests.rs` `450`, `signaling/sfu_upgrade_tests.rs` `408`) và gọt gọn `phase3_sfu_and_upgrade_test.rs` (`399`), `push/tests.rs` (`395`) về `<= 360` dòng/tệp với tên miền tường minh (`support/`, `fixtures.rs`, ...).
  - Tách gọn các file production sát trần `380..395` dòng (`signaling/domain.rs`, `common/config.rs`, `ws/session/dispatch.rs`, `push/dispatcher.rs`, `signaling/sfu_relay.rs`, `ttl_gc/runner.rs`, `ws_dispatch/handlers.rs`, `ws/session/handshake.rs`, `ttl_gc/repo.rs`, `modules/auth/types.rs`) về vùng `150–320` dòng; rà soát `let _ =`, thứ tự `use`, Stepdown, `const SQL_*`, Zero-PII & `Zeroize`.
- **DoD**: `cargo fmt --check`, `SQLX_OFFLINE=true cargo clippy -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings`, toàn bộ unit + SFU + Live PG18 tests (`>=` baseline Wave 3), `check-dependency-policy.ps1` (`0` violations), `0` file `> 400` dòng trong `server/**`, `CR = 0`.

##### `WP-28d`: Clean Code & Tách Test `> 400` Dòng — `core-sdk` (`0` FRB Drift)
- **Worker, Vai trò & Model**: `clean-coresdk` (`agile-developer` Lõi) — **`gemini-4-neon-high`** *(dự phòng: `gemini-4-hydrogen-xhigh`)* | **Workspace**: `share`
- **Phạm vi sở hữu độc quyền**: `core-sdk/{src,tests}/**` *(ngoại trừ `core-sdk/src/frb_generated.rs` và `core-sdk/src/storage/fts_vi.rs`; cấm chạm `client/**`, `Cargo.*`)*.
- **Hạng mục bắt buộc**:
  - **Bảo toàn tuyệt đối AST công khai FRB** trong `core-sdk/src/api/*.rs` (không đổi chữ ký `pub`, `#[frb]`, `pub struct`/`pub enum` hay di chuyển biểu tượng `pub` giữa các file; chỉ tách test hoặc tách helper private nội bộ).
  - Tách gọn **11 file test `> 400` dòng** (`watermark_sync/tests.rs` `765`, `api/phase3_sfu_tests.rs` `761`, `api/resilience_tests.rs` `751`, `api/tests.rs` `669`, `call_fsm/tests.rs` `589`, `http_client/tests.rs` `539`, `api/phase2_tests.rs` `531`, `ws_client/tests.rs` `525`, `mobile_battery_proxy_test.rs` `500`, `storage/reader/tests.rs` `461`, `sfu/session_tests.rs` `438`) về `<= 360` dòng/tệp; tinh giản các file prod sát trần (`ws_client/io_loop.rs`, `storage/reader/queries.rs`, private helpers trong `api/`).
- **DoD**: `flutter_rust_bridge_codegen generate` trong Docker **`0` git diff** trên `frb_generated.rs` & `client/lib/src/rust/**`, `cargo fmt`, `clippy -D warnings`, `core-sdk` tests (`>= 115` lib + integration), `ci-cross-compile-5os.ps1`, `0` file `> 400` dòng (trừ `frb_generated.rs`), `CR = 0`.

##### `WP-28e`: Clean Code & Tách Test `> 400` Dòng — Flutter Client (`client/{lib,test}/**`)
- **Worker, Vai trò & Model**: `clean-flutter` (`agile-developer` Lõi) — **`gemini-4-neon-high`** *(dự phòng: `gemini-4-hydrogen-xhigh`)* | **Workspace**: `share`
- **Phạm vi sở hữu độc quyền**: `client/{lib,test}/**` *(ngoại trừ `client/lib/src/rust/**`; cấm chạm `client/pubspec.*`, `client/analysis_options.yaml`, `client/{windows,macos,linux,android,ios}/**`)*.
- **Hạng mục bắt buộc**:
  - Tách gọn **6 file test `> 400` dòng** (`sdk_bridge_test.dart` `1158`, `phase2_call_and_lifecycle_e2e_test.dart` `944`, `call_controller_test.dart` `829`, `platform_bridges_test.dart` `498`, `chat_test.dart` `428`, `bootstrap_test.dart` `406`) và gọt gọn `phase3_sfu_adaptive_and_screenshare_e2e_test.dart` (`397`), `group_call_and_screen_share_controller_test.dart` (`385`) về `<= 350` dòng/tệp.
  - Tách gọn 8 file prod `370..390` dòng (`group_inspector_panel.dart`, `sdk_bridge_mappers.dart`, `group_call_event_handler.dart`, `chat_room_page.dart`, `call_controller.dart`, `sdk_bridge_provider.dart`, `adaptive_workspace_shell.dart`, `android_call_bridge.dart`) về `150–320` dòng; siết `directives_ordering`, `AppSemanticColors`, `L10nKeys`, dọn `dispose()`, `0` `dynamic`/`print()`, bảo toàn FSD 6 tầng & 17 `CoreErrorCode`.
- **DoD**: Docker `chat-flutter-sdk:local` (`dart format --set-exit-if-changed`, `flutter analyze --fatal-infos --fatal-warnings`, `flutter test` `>= 103` passed), `check-dependency-policy.ps1` (`0` violations), `0` file `> 400` dòng (trừ `src/rust/**`), `CR = 0`.

##### `WP-28f`: Clean Code 5-OS Native & Khử Trùng Lặp Load Harness (`client/{windows..ios}/**`, `scripts/load-test/**`)
- **Worker, Vai trò & Model**: `clean-native-scripts` (`agile-developer` Chuẩn) — **`gemini-4-hydrogen-high`** | **Workspace**: `share`
- **Phạm vi sở hữu độc quyền**: `client/{windows,macos,linux,android,ios}/**` và `scripts/load-test/**` *(cấm sửa `client/{lib,test}/**`, `client/pubspec.*`, `scripts/check-dependency-policy.*`, `scripts/ci-cross-compile-5os.*`)*.
- **Hạng mục bắt buộc**:
  - Khử trùng lặp 3 script tải (`phase2_call_load_harness.py` `400`, `ws_load_harness.py` `399`, `phase3_sfu_load_harness.py` `398`) qua mô-đun chung `scripts/load-test/harness_common.py` (`<= 300` dòng, giữ 100% CLI flags & JSON schema cho QA Wave 4).
  - Tách gọn native `340..385` dòng (`AndroidScreenShareChannel.kt`, `linux/screen_share_channel.cc`, `wayland_portal_screencast.cc`, `wgc_capture_session.cpp`, `linux/desktop_call_bridge.cc`) xuống `<= 320` dòng kèm cập nhật `CMakeLists.txt`; làm gọn `ios/Runner/PushKitCallBridge.swift` (`382` → `<= 340` dòng) ngay trong file hiện có để không lệch Xcode `project.pbxproj`; rà RAII/`g_autoptr`/`[weak self]`/`@Synchronized`/`1..=4096`/Zero-PII.
- **DoD**: `python -B` (`ast.parse` + `--help` 4/4 tệp Python, `0` `__pycache__`), kiểm tra build C++ Windows nếu có MSVC `cl.exe`, `check-dependency-policy.ps1` (`0` violations), `0` file `> 400` dòng, `CR = 0`.

---

#### Wave 4 — Kiểm Toán AppSec, Kiểm Định QA VPS 4 GB & Phản Biện Gate 3 GĐ3 *(Chạy tuần tự: `WP-29` → `WP-30` → `WP-31`)*

##### `WP-29`: Kiểm Toán Bảo Mật Ứng Dụng Độc Lập Giai Đoạn 3 (AppSec & STRIDE Audit)
- **Worker, Vai trò & Model**: `sec-audit-p3` (`agile-security`) — **`gemini-4-carbon-high`** | **Workspace**: `inherit`
- **Phạm vi kiểm toán**: Xác minh đóng triệt để **`SEC-G2-M01`** (`64 KiB` JSON vs `26 MiB` upload-stream trên cả Axum & Nginx) & **`SEC-G2-M02`** (`POST /reports` membership check), kiểm toán `server/sfu-node` (`#[forbid(unsafe_code)]`, `0` OpenSSL, `0` crate ngoài mới, SRTP zero-decryption, `CallJoinToken <= 5m` chống giả mạo/replay, BOLA/IDOR phòng SFU & kick mid-call `<= 3s`, Zero-PII log) và kiểm toán quyền riêng tư 5-OS Screen Share (macOS TCC, Wayland Portal, Android 14+ `mediaProjection`).
- **File / Thư mục độc quyền được tạo / sửa**:
  - `docs/03-system-design/security-design.md` *(cập nhật Threat Model STRIDE cho SFU 3–16 & Screen Share 5 OS)*
  - `docs/05-quality-assurance/security-audit-report.md` *(bổ sung kết quả kiểm toán GĐ3 & xác nhận đóng `SEC-G2-M01..M02`)*
  - `server/gateway/tests/phase3_appsec_abuse_test.rs` *(`<= 400` dòng — Live PG18 abuse-case tests cho SFU token forgery/expiry, BOLA phòng SFU, kick-reconnect bypass, `SEC-G2-M01` `> 64 KiB` JSON DoS & `SEC-G2-M02` non-member report)*
- **Tiêu chí hoàn thành (DoD)**: `0` Critical, `0` High mở; `SEC-G2-M01` & `SEC-G2-M02` được xác nhận `CLOSED`; `phase3_appsec_abuse_test.rs` PASS 100% trên Live PG18; đóng dấu **`[SECURITY PASS]`**.

##### `WP-30`: Kiểm Định QA Độc Lập Giai Đoạn 3 & Load Test VPS 4 GB (`5.000 WS + 5–10 SFU <= 3.000 MB`)
- **Worker, Vai trò & Model**: `qa-wp30` (`agile-qa`) — **`gemini-4-carbon-medium`** *(dự phòng: **`gemini-4-argon-high`**, tách biệt hoàn toàn với nhánh viết code)* | **Workspace**: `inherit`
- **Phạm vi kiểm định**: Nghiệm thu độc lập toàn bộ **5 User Stories GĐ3 (`US-025`..`US-029` = 40 SP)** + **`UI-D1`** + **`SEC-G2-M01..M02`**, đồng thời xác nhận `0` hồi quy trên 33 US GĐ1–GĐ2.
- **File / Thư mục độc quyền được tạo / sửa**:
  - `docs/05-quality-assurance/test-reports/phase-3-qa-report.md` *(Báo cáo kiểm định GĐ3 đầy đủ số liệu đo thực tế, bảng đối chiếu SLO và khuyến nghị Gate 3 GĐ3)*
  - Cập nhật bổ sung phần GĐ3 vào bộ tài liệu QA chuẩn: `docs/05-quality-assurance/{test-plan.md,test-cases.md,bug-reports.md,dod-verification.md}`
  - Các bài test hồi quy bổ sung (nếu cần) trong `server/gateway/tests/**`, `server/sfu-node/tests/**`, `core-sdk/tests/**`, `client/test/integration/**` (`<= 400` dòng/file).
- **Ma trận Kiểm chứng Bắt buộc phải ghi nhận số liệu thực**:
  1. **Tĩnh, Kiến trúc & Khóa Hợp Đồng**: Xác nhận `0` thay đổi trên `proto/v1/*.proto`, `server/migrations/*.sql`, `client/pubspec.yaml`; `0` OpenSSL & `0` crate ngoài mới; `cargo fmt`, `cargo clippy -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings`, `SQLX_OFFLINE=true cargo check`, `check-dependency-policy.{ps1,sh}` (`0` vi phạm), `ci-cross-compile-5os.{ps1,sh}`, `dart format`, `flutter analyze --fatal-infos --fatal-warnings`, `flutter_rust_bridge_codegen` (`0` drift), `CR = 0`.
  2. **Toàn bộ Unit, Live PG18 & E2E Tests**: 100% Rust unit (`chat-sfu-node` + workspace), Live PG18 integration tests (GĐ1 + GĐ2 + `phase3_sfu_and_upgrade_test` + `phase3_security_body_and_reports_test` + `phase3_appsec_abuse_test`), `mobile_battery_proxy_test.rs`, và 100% Flutter unit/widget/E2E (`phase3_sfu_adaptive_and_screenshare_e2e_test.dart`) xanh.
  3. **Load Test VPS 4 GB Giai Đoạn 3**: Chạy `scripts/load-test/phase3_sfu_load_harness.py` với tải **`5.000 WS online + 150–300 msg/s + 30–50 P2P + 5–10 phòng SFU (3–16 người)`** → xác minh tổng **Peak RSS `<= 3.000 MB`**, thời gian vào phòng SFU **P95 `<= 2,0 s`**, CPU/core SFU **`<= 70%`**, `0` lỗi rò rỉ bộ nhớ và **`0%` PII** trong log JSON.
  4. **Đối soát 5-OS Screen Share & `UI-D1` Adaptive UI**: Xác minh mã nguồn & test cho Windows WGC/DPI v2, macOS `CGPreflightScreenCaptureAccess`, Linux Wayland `xdg-desktop-portal`+PipeWire/X11, Android 14+ `mediaProjection` FGS (`0 SecurityException`), iOS ReplayKit, và bố cục Desktop `>= 720px` Master-Detail vs Mobile `< 720px`.
- **Tiêu chí hoàn thành (DoD)**: Đóng dấu **`[PASS - ĐẠT DoD]`** với `0` bug Blocker/High mở.

##### `WP-31`: Phản Biện Độc Lập & Rà Soát Gate 3 Giai Đoạn 3
- **Worker, Vai trò & Model**: `critic-wp31` (`agile-critic`) — **`gemini-4-carbon-high`** | **Workspace**: `inherit`
- **Phạm vi phản biện**: Đánh giá độc lập toàn bộ sản phẩm bàn giao GĐ3 (mã nguồn, `ADR-009`, `security-audit-report.md` từ `WP-29`, `phase-3-qa-report.md` & bộ tài liệu QA từ `WP-30`) trước khi trình Người dùng duyệt **Gate 3 (GĐ3)**.
- **File / Thư mục độc quyền được tạo / sửa**:
  - `docs/05-quality-assurance/critique-reviews/gate-3-phase-3-critique.md`
- **Tiêu chí hoàn thành (DoD)**: Xác nhận `0` `BLOCKER` / `HIGH` mở, `0` vi phạm ràng buộc cứng GĐ3 (`ADR-009`, `0` OpenSSL, `0` thay đổi `.proto`/`migrations`/`pubspec.yaml`, `<= 400` dòng/file, `CR = 0`), đóng dấu **`[APPROVED FOR GATE]`** để Scrum Master cập nhật `agile-state.md` và trình Người dùng duyệt **Gate 3 (GĐ3)**.

### 8.5. Ma Trận Kiểm Toán 0% Xung Đột Tệp Giai Đoạn 3 (Wave 0B → Wave 4)

| Wave | Các WP chạy song song | Phạm vi sở hữu độc quyền (`Directory-Scoped Slice`) & Kiểm chứng tệp dùng chung | Trạng thái xung đột |
| :---: | :--- | :--- | :---: |
| **Wave 0A** | `tech-lead-p3`, `ui-ux-p3`, `scrum-master-p3` | Tách cứng 3 tài liệu thiết kế/quản trị: `ADR-009` + `tech-stack-decision.md` (`tech-lead-p3`) vs `ui-ux-design-system.md` + `screen-specs.md` (`ui-ux-p3`) vs `sprint-backlog.md` Mục 8 (`scrum-master-p3`). | **0% Xung đột** |
| **Wave 0B** | `WP-22` *(đơn luồng)* | Độc quyền `Cargo.toml`, `server/gateway/Cargo.toml`, scaffold `server/sfu-node/**`, `server/common/src/config*`, `server/gateway/src/middleware/rate_limit*`, `core-sdk/src/{lib.rs,sfu/mod.rs}`, `.env.example`, `deploy/docker-compose.yml`, `deploy/nginx/**`, `docs/06-release-deployment/**`. **KHÔNG sửa** `proto/v1/*.proto`, `server/migrations/*.sql`, `client/pubspec.yaml`. | **0% (Tuần tự)** |
| **Wave 1** | `WP-23`, `WP-24`, `WP-25` | Không WP nào sửa `Cargo.toml`, `lib.rs`, `modules/mod.rs`, `state/**`, `ws_dispatch/**`, `api/**`, `client/**`. Tách cứng 3 vùng: `server/sfu-node/{src,tests}/**` (`WP-23`) vs `server/gateway/src/{modules/{calls,reports}/**,signaling/**,app/router.rs}` (`WP-24`) vs `core-sdk/src/{sfu,call_fsm,transport/http_client}/**` (`WP-25`). | **0% Xung đột** |
| **Wave 2** | `WP-26`, `WP-27a`, `WP-27b` | Không WP nào sửa `client/pubspec.yaml`, `client/lib/src/rust/**`, `client/lib/shared/sdk/**`, `client/lib/app/{router,app_call_coordinator}.dart`. Tách cứng 3 vùng: Native 5 OS `client/{windows,macos,linux,android,ios}/**` (`WP-26`) vs `UI-D1` `client/lib/{shared/ui,widgets/chat,pages/{chat,contacts,settings}}/**` + `client/test/ui/**` (`WP-27a`) vs Group Call & ScreenShare `client/lib/{shared/{platform,l10n},entities/call,features/call,widgets/call,pages/call}/**` + `client/test/{features/call,platform}/**` (`WP-27b`). | **0% Xung đột** |
| **Wave 3** | `WP-28a`, `WP-28b` | Tách cứng Server vs Client: `WP-28a` độc quyền `server/gateway/src/{state/**,modules/mod.rs,modules/conversations/**,modules/probes/**,admin_socket/**,ws_dispatch/**}`, `server/gateway/tests/{phase3_sfu_and_upgrade_test,phase3_security_body_and_reports_test}.rs`, `scripts/load-test/phase3_sfu_load_harness.py`, `.sqlx/**`; `WP-28b` độc quyền `core-sdk/src/api/**`, `client/lib/src/rust/**`, `client/lib/shared/sdk/**`, `client/lib/app/{router,app_call_coordinator}.dart`, `client/test/integration/phase3_sfu_adaptive_and_screenshare_e2e_test.dart`. | **0% Xung đột** |
| **Wave 3.5** | `WP-28c`, `WP-28d`, `WP-28e`, `WP-28f` | Tách cứng 4 miền độc lập: `server/{common,sync-engine,sfu-node,admin-cli,gateway}/**` (`WP-28c`, trừ `Cargo.*`/`proto`/`migrations`) vs `core-sdk/{src,tests}/**` (`WP-28d`, trừ `frb_generated.rs` & `fts_vi.rs`) vs `client/{lib,test}/**` (`WP-28e`, trừ `src/rust/**`/`pubspec.*`) vs `client/{windows,macos,linux,android,ios}/**` + `scripts/load-test/**` (`WP-28f`). | **0% Xung đột** |
| **Wave 4** | `WP-29` → `WP-30` → `WP-31` *(tuần tự)* | `WP-29` ghi `security-design.md`, `security-audit-report.md`, `phase3_appsec_abuse_test.rs`; `WP-30` ghi `test-reports/phase-3-qa-report.md` + cập nhật bộ tài liệu QA chuẩn; `WP-31` ghi `critique-reviews/gate-3-phase-3-critique.md`. | **0% (Tuần tự)** |

---

## 9. Kế Hoạch Thực Thi Chi Tiết Giai Đoạn 4 (`WP-32` .. `WP-43`, Sprint 7–8 — 7 US / 53 SP + Đóng `SEC-G2-L01..L03` + `CLOSE_PRODUCER`)

Mục này phân rã chi tiết **Giai đoạn 4 (`GĐ4`: Đóng gói 5 OS, Mã hóa SQLite VFS / LAN QR Transfer, E2EE / SFrame / iOS NSE Spool, Mở rộng Cụm 100k+ / Geo-SFU, QUIC / Smart Heartbeat & Đóng triệt để `SEC-G2-L01..L03` + `CLOSE_PRODUCER`)** được mở khóa theo quyết định **`G3-P3-D2`** (`agile-state.md` §1) trên nền tảng GĐ3 đã nghiệm thu tại `main @ 9f6ab6a`.

### 9.1. Ràng Buộc Cứng Giai Đoạn 4 (Phase 4 Hard Guardrails)

1. **Mở Khóa Có Kiểm Soát Tại Wave 0B (`WP-32`) & Đóng Băng Hợp Đồng Cho Wave 1..4**:
   - Duy nhất **`WP-32` (Wave 0B)** được phép sửa `proto/v1/*.proto` (bổ sung `CLOSE_PRODUCER` vào `SfuControlAction` và khung E2EE PreKeys/SenderKeys/SFrame/Telemetry nếu cần), tạo PG18 migration `server/migrations/20261124000004_phase4_e2ee_telemetry_and_sharding.sql`, nối `[workspace.dependencies]` trong `Cargo.toml` / sub-crate `Cargo.toml` và cập nhật `scripts/check-dependency-policy.{ps1,sh}` cho `core-sdk/src/storage/encrypted_vfs.rs`.
   - **0 OpenSSL & 100% Crate Sẵn Trong `Cargo.lock`**: `WP-32` chỉ được nối các crate đã khóa sẵn trong `Cargo.lock` (**`ring`**, **`chacha20`**, **`hkdf`**, **`curve25519-dalek`**, **`ed25519-dalek`**, **`quinn`**) — tuyệt đối **`0` `openssl`/`openssl-sys`**, không kéo crate ngoài mới chưa có trong `Cargo.lock`.
   - **Khóa Cứng Sau `WP-32`**: Từ **Wave 1 đến hết Wave 4**, **NGHIÊM CẤM sửa** `proto/v1/*.proto`, `server/migrations/*.sql`, `Cargo.toml`, `Cargo.lock`, `server/*/Cargo.toml`, `core-sdk/Cargo.toml`, `client/pubspec.yaml`, `client/pubspec.lock`.
2. **Kỷ Luật Kiến Trúc 3 Cấp, Trần `<= 400` Dòng Toàn Kho & Ngoại Lệ `unsafe_code`**:
   - **Trần cứng `<= 400` dòng toàn kho** áp dụng cho **100%** tệp mã nguồn production, tệp unit test, integration test và script mới ở GĐ4 (mục tiêu prod `150–300` dòng, test `<= 360` dòng; hàm `<= 60` dòng; **`Cognitive Complexity <= 15`**; độ sâu lồng nhau `<= 3`; miễn trừ duy nhất mã tự sinh `proto/src/generated/**`, `core-sdk/src/frb_generated.rs`, `client/lib/src/rust/**`).
   - **Anti-Junk-Drawer & Tách Unit Tests**: **`0`** tệp/thư mục chứa `utils`/`util`/`helpers`/`helper`; **`0`** khối `mod tests {` nội tuyến trong tệp production Rust; **`0`** `unwrap_used`/`expect_used`; **`FRB_DRIFT = 0`**; **`CR = 0`** (`100% LF`).
   - **Ngoại lệ `unsafe_code` duy nhất có kiểm soát**: Chỉ cho phép tại `core-sdk/src/storage/fts_vi.rs` và `core-sdk/src/storage/encrypted_vfs.rs` (bắt buộc comment `// SAFETY:` + tách `*_tests.rs`, kiểm soát bởi `scripts/check-dependency-policy.{ps1,sh}`), cùng `#[allow(unsafe_code)]` bọc `mod frb_generated;` trong `core-sdk/src/lib.rs`. Toàn bộ `server/**` giữ `#![forbid(unsafe_code)]` / `unsafe_code = "deny"`.
   - **Backend VSA & Flutter FSD 6 Tầng**: Cửa ngõ `mod.rs` duy nhất mỗi miền (`0` `sqlx::query` ngoài `repo.rs`/`repo/*.rs`); Flutter 1 chiều `app -> pages -> widgets -> features -> entities -> shared` (chỉ `shared/sdk/**` import `src/rust/**`); **0** truy cập SQLite WAL từ iOS NSE (chỉ ghi append-only encrypted spool files trong App Group).
3. **Ngân Sách Hiệu Năng, Đóng Gói 5 OS & Quy Mô Cụm 100k+ (`A1`, `NFR-01`..`NFR-05`)**:
   - **Đóng gói 5 OS**: Windows `.msi`/`.exe` **`<= 45 MB`**, macOS single-arch `.dmg` (Hardened Runtime + Notarization) **`<= 45 MB`**, Ubuntu/Debian `.deb` **`<= 45 MB`**, Linux `AppImage` **`<= 75 MB`** (`RPATH=$ORIGIN/lib`, không bundle thư viện daemon xung đột ABI với host PipeWire / XDG Portal), Android `.apk`/`.aab` per-ABI **`<= 35 MB`**, iOS `.ipa` **`<= 35 MB`**.
   - **Encrypted VFS & E2EE**: Giữ nguyên SLO `NFR-01` (Cold-start `<= 800 ms` Desktop / `<= 1.000 ms` Mobile; FTS5 100k `<= 30 ms` / `<= 60 ms`; `SQLITE_BUSY = 0`); iOS NSE `< 24 MB RAM`; LAN QR Transfer nối tiếp an toàn sau ngắt ở `60%`.
   - **Cụm 100k+, Geo-SFU & QUIC**: Định tuyến liên node qua `ClusterBroker` **`P95 <= 200 ms`** (`10k–25k WS/node`); `SingleflightCoalescer` gộp **`500 -> 1`** truy vấn DB; WAL archiving đạt **`RPO <= 15 phút`**; Geo-SFU/TURN setup **`P95 <= 2,0 s`**, CPU/core SFU **`<= 70%`**, Region Failover **`<= 30s`**; QUIC 0-RTT fallback WSS **`<= 2s`**; Smart Heartbeat **`45s..300s`** (hạ về `30s` khi đổi mạng); **`0%` PII** trong log JSON & Telemetry.

### 9.2. Ma Trận Truy Vết 100% Phạm Vi Giai Đoạn 4 (`US-030`..`US-033`, `US-043`..`US-045`, `SEC-G2-L01..L03`, `CLOSE_PRODUCER`)

| Mã Phạm Vi | Phân Loại / Sprint | Nội Dung Cốt Lõi & Ngưỡng Nghiệm Thu | SP | Truy Vết NFR / Audit | Gói Công Việc Phụ Trách (`WP-32`..`WP-43`) |
| :---: | :---: | :--- | :---: | :--- | :--- |
| **`US-030`** | Functional (S7) | **Đóng gói & Ký số Bộ cài Chuẩn Desktop**: Windows `.msi`/`.exe` `<= 45 MB`, macOS single-arch `.dmg` Notarized + Hardened Runtime `<= 45 MB`, Ubuntu/Debian `.deb` `<= 45 MB`, Linux `AppImage` `<= 75 MB` (`RPATH=$ORIGIN/lib`, không xung đột ABI PipeWire / XDG Portal), bảo toàn DB khi cài đè nâng cấp. | `8` | `NFR-03`, `NFR-04` | `WP-33` (SQLite `v2` migration an toàn), `WP-38` (`scripts/packaging/**`, `.github/workflows/**`, `client/{windows,macos,linux}/**`, `docs/06-release-deployment/**`), `WP-42`..`WP-43` |
| **`US-031`** | Functional (S7) | **Đóng gói & Tối ưu Bộ cài Mobile + Low Storage**: Android `.apk`/`.aab` split-ABI `<= 35 MB`, iOS `.ipa` `<= 35 MB`, Store Policy Checklist (Apple/Play), và xử lý **Low Device Storage `< 50 MB`** tự dọn LRU thumbnail/media tạm (giữ nguyên tin nhắn text) + cảnh báo không crash. | `5` | `NFR-03`, `NFR-04` | `WP-33` (Low-disk `< 50 MB` LRU evict), `WP-38` (`scripts/packaging/**`, `client/{android,ios}/**`, `docs/06-release-deployment/**`), `WP-39` (Low Storage banner UI), `WP-40` (FRB + E2E), `WP-42`..`WP-43` |
| **`US-032`** | Functional (S7) | **Mã hóa Toàn bộ SQLite Cục bộ & Đồng bộ Lịch sử Vượt TTL**: Pure-Rust Encrypting VFS (`ChaCha20` + `HKDF` + `.keymeta`), Encrypt-in-Place migration từ DB GĐ1–GĐ3, SQLite `v2` (giữ SLO Cold-start/FTS5), Backup cục bộ AEAD bằng mật khẩu khôi phục, LAN QR Transfer resumable chunking (khôi phục sạch sau ngắt ở `60%`), dedup `server_msg_id`/`seq_id`, áp Revocation Tombstone & re-index FTS5. | `8` | `NFR-01`, `NFR-02`, `G1-D4` | `WP-32` (`Cargo.*`, policy whitelist `encrypted_vfs.rs`, `backup_transfer/mod.rs`), `WP-33` (`storage/**`, `backup_transfer/**`, `encrypted_db_and_transfer_test.rs`), `WP-39` (Backup & LAN QR UI), `WP-40` (FRB + E2E), `WP-41`..`WP-43` |
| **`US-033`** | Functional (S7) | **E2EE Chat + iOS NSE Spool Files & SFrame cho SFU**: X3DH + Double Ratchet + Sender Keys + **Safety Number 60 chữ số** + Key Change Notification + Decryption Desync auto-recovery + SFrame cho SFU; iOS NSE (`< 24 MB` RAM, Keychain Group) ghi độc quyền **append-only encrypted spool files** trong App Group (`0` mở SQLite WAL) → `core-sdk` Single-Writer gọi `ingest_ios_nse_spool` hợp nhất và xóa spool. | `8` | `NFR-01`, `NFR-05`, `G1-D4` | `WP-32` (`.proto`, migration `000004`, `e2ee/mod.rs`), `WP-34` (`core-sdk/src/e2ee/**`), `WP-35` (HTTP E2EE PreKeys), `WP-37` (Gateway E2EE PreKeys endpoints + PG18 tests), `WP-38` (iOS NSE Swift `< 24 MB` spool), `WP-39` (E2EE/Safety Number/Key Change/Desync UI), `WP-40` (FRB + E2E), `WP-41`..`WP-43` |
| **`US-043`** | Prod-Readiness (S8) | **Cụm Stateless Gateway Nodes, Request Coalescing & Remote Client Telemetry**: `ClusterBroker` TCP Pub/Sub liên thông 2+ Gateway Nodes (`P95 <= 200 ms`, `10k–25k WS/node`), `SingleflightCoalescer` gộp `500 -> 1` truy vấn DB mở phòng nóng, Remote Client Telemetry tách rời (opt-in/sampled, Zero-PII: Crash-free %, Cold-start P95, `SQLITE_BUSY`, `-wal` size), Rolling Deploy Availability `>= 99.9%`. | `8` | `A1`, `NFR-04` | `WP-32` (migration `000004`, `telemetry/mod.rs`), `WP-35` (`core-sdk/src/telemetry/**` + HTTP), `WP-36` (`ClusterBroker`, `SingleflightCoalescer`), `WP-37` (Gateway wiring + Telemetry Ingestion + `phase4_cluster_load_harness.py`), `WP-38` (multi-node Compose/deploy), `WP-39` (Telemetry Opt-in UI), `WP-40` (FRB + E2E), `WP-41`..`WP-43` |
| **`US-044`** | Prod-Readiness (S8) | **Storage Sharding/Read Replicas (`RPO <= 15m`) & Multi-Region SFU/TURN Geo-Routing**: `ShardRouter` theo `conversation_id` + `ReadReplicaSelector`, `wal-archive-s3.sh` (`RPO <= 15m`, chi phí `< 10%`), `RegionMediaDirectory` Geo-Routing chọn Edge độ trễ thấp nhất (CPU/core SFU `<= 70%`, setup `P95 <= 2,0 s`), tự động failover sang vùng khác trong **`<= 30s`**. | `8` | `A1`, `A3`, `NFR-04` | `WP-32` (migration `000004` + config), `WP-35` (HTTP Region discovery), `WP-36` (`ShardRouter`, `ReadReplicaSelector`, `RegionMediaDirectory`), `WP-37` (Gateway wiring + PG18 tests + Cluster Load Harness), `WP-38` (`wal-archive-s3.sh` + multi-region runbook), `WP-41`..`WP-43` |
| **`US-045`** | Prod-Readiness (S8) | **QUIC (`quinn`) + WSS Fallback `<= 2s` & Mars Smart Heartbeat**: Kết nối QUIC 0-RTT (không TCP Head-of-Line Blocking), fallback mượt sang WSS/TLS 1.3 trong **`<= 2s`** khi mạng chặn UDP; thuật toán **Mars Smart Heartbeat** (`45s..300s`) tự học chu kỳ NAT tối đa và hạ tức thì về **`30s`** khi chuyển hồ sơ mạng. | `8` | `A2`, `NFR-04` | `WP-32` (`quinn` sẵn trong `Cargo.lock`), `WP-35` (`core-sdk/src/transport/**`), `WP-37` (Gateway QUIC listener + PG18 tests), `WP-38` (Nginx/Docker UDP QUIC port), `WP-40` (FRB + E2E), `WP-41`..`WP-43` |
| **`CLOSE_PRODUCER`** | Protocol (`LOW-G3-P3-01`) | **Đóng Producer Giữa Phiên Trong SFU**: Bổ sung lệnh `CLOSE_PRODUCER` vào `SfuControlAction` (`.proto`), giải phóng tức thì track/producer (vd: tắt Screen Share/Camera giữa phiên) và phát `PRODUCER_CLOSED` kèm `kind`/`source_kind` tới cả phòng. | `—` *(Tech)* | `ADR-009`, `gate-3-p3` §5 | `WP-32` (`.proto`), `WP-36` (`server/sfu-node`), `WP-37` (Gateway WS/SFU relay + PG18 test), `WP-39` (Group Call UI), `WP-40` (FRB + E2E), `WP-42`..`WP-43` |
| **`SEC-G2-L01..L03`** | AppSec Low (Đóng nợ GĐ2) | **`SEC-G2-L01`**: TURN IP/ASN-binding + ghim SHA256 digest ảnh container.<br/>**`SEC-G2-L02`**: Chuẩn hóa CSPRNG `OsRng` sinh khóa E2EE/nhạy cảm + `permissions: contents: read`, ghim commit SHA GitHub Actions & job `cargo-audit` trên CI.<br/>**`SEC-G2-L03`**: Mã hóa sao lưu AEAD (`admin-cli backup-seal/open` + `backup-persistent.sh`) + kiểm thử fuzzing/property parser SDP/RTP. | `—` *(AppSec)* | `NFR-05`, `security-audit-report.md` §1 | `WP-34` (`OsRng`), `WP-36` (TURN IP-binding, `admin-cli backup-seal/open`, SDP/RTP fuzz), `WP-37` (Gateway TURN IP-binding + `OsRng`), `WP-38` (CI SHA-pinning + `cargo-audit` + container SHA256 digest + AEAD `backup-persistent.sh`), `WP-41` (AppSec verify `CLOSED`) |
| **TỔNG** | **Sprint 7–8 (`GĐ4`)** | **7 User Stories (`US-030`..`US-033`, `US-043`..`US-045`) + `CLOSE_PRODUCER` + `SEC-G2-L01..L03`** | **53** | `NFR-01`..`05` | **`WP-32` .. `WP-43` (Wave 0B → Wave 4)** |

### 9.3. Sơ Đồ Phụ Thuộc & Phân Đợt Thực Thi Song Song Giai Đoạn 4 (Wave 0B → Wave 4 DAG)

> *Ghi chú tiền đề*: **Wave 0A** (`tech-lead-p4` soạn `ADR-010` + `tech-stack-decision.md`, `architect-p4` cập nhật `api-design.md`/`database-design.md`/`system-architecture.md`, `ui-ux-p4` cập nhật `ui-ux-design-system.md`/`screen-specs.md`, `scrum-master-p4` hoàn thiện Mục 9 `sprint-backlog.md`) hoàn tất trước khi mở khóa **Wave 0B (`WP-32`)**.

```mermaid
flowchart LR
    subgraph W0B["Wave 0B - Contract, Migration & Deps Lock (Tuan tu)"]
        WP32["WP-32: .proto (CLOSE_PRODUCER/E2EE),\nPG18 000004 migration, Cargo.toml (Cargo.lock only),\ncore-sdk stubs & policy whitelist encrypted_vfs.rs\n(dev-wp32: neon-high, share)"]
    end

    subgraph W1["Wave 1 - Core Storage, E2EE, QUIC & Cluster Engine (4 Workers song song)"]
        WP33["WP-33: core-sdk storage/ + backup_transfer/\nEncrypted VFS ChaCha20+HKDF, SQLite v2,\nAEAD Backup, LAN QR 60% & Low-Disk <50MB\n(dev-wp33: neon-high, share)"]
        WP34["WP-34: core-sdk e2ee/\nX3DH, Double Ratchet, Sender Keys, 60-digit Safety,\nKey Change, Desync, SFrame & ingest_ios_nse_spool\n(dev-wp34: neon-high, share)"]
        WP35["WP-35: core-sdk transport/ + telemetry/\nquinn QUIC + WSS <=2s, Mars Smart Heartbeat\n45s-300s & HTTP E2EE/Telemetry/Region\n(dev-wp35: neon-high, share)"]
        WP36["WP-36: server sync-engine/sfu-node/admin-cli/common\nClusterBroker TCP, Singleflight 500->1, ShardRouter,\nCLOSE_PRODUCER, RegionMedia, TURN IP & AEAD CLI\n(dev-wp36: neon-high, share)"]
    end

    subgraph W2["Wave 2 - Gateway Wiring, 5-OS Packaging/CI & Flutter UI (3 Workers song song)"]
        WP37["WP-37: server/gateway + phase4_* PG18 tests\nQUIC Listener, Cluster/Telemetry/E2EE Wiring,\nphase4_cluster_load_harness.py & .sqlx\n(dev-wp37: neon-high, share)"]
        WP38["WP-38: deploy/, .github/, scripts/packaging/,\nclient/{windows..ios}/, docs/06-release/\n5-OS <=35/45/75MB, iOS NSE <24MB, CI SHA, WAL S3\n(devops-wp38: hydrogen-high, share)"]
        WP39["WP-39: Flutter FSD UI (trừ sdk/app/rust)\nE2EE Safety/KeyChange/Desync, Backup/QR LAN,\nLow Storage <50MB, Telemetry & CLOSE_PRODUCER\n(dev-wp39: hydrogen-high, share)"]
    end

    subgraph W3["Wave 3 - FRB v2 Codegen & Client E2E Wiring (Tuan tu)"]
        WP40["WP-40: core-sdk/src/api/, frb_generated.rs,\nclient/lib/{src/rust,shared/sdk,app}/ &\nphase4_e2ee_backup_and_packaging_e2e_test.dart\n(dev-wp40: neon-high, share)"]
    end

    subgraph W4["Wave 4 - AppSec, QA Multi-Node Cluster & Critic Gate 3 (Tuan tu)"]
        WP41["WP-41: Independent AppSec Audit\nDong SEC-G2-L01..L03, E2EE/VFS/NSE & Zero-PII\n(sec-audit-p4: carbon-high, inherit)"]
        WP42["WP-42: Independent QA & Multi-Node Load\nClusterBroker, 500->1, Geo-SFU <=30s, 5-OS Size\n(qa-wp42: carbon-medium / argon-high, inherit)"]
        WP43["WP-43: Independent Critique & Gate 3 GD4\n(critic-wp43: carbon-high, inherit)"]
    end

    WP32 --> WP33
    WP32 --> WP34
    WP32 --> WP35
    WP32 --> WP36

    WP36 --> WP37
    WP32 --> WP38
    WP33 --> WP39
    WP34 --> WP39
    WP35 --> WP39

    WP33 --> WP40
    WP34 --> WP40
    WP35 --> WP40
    WP38 --> WP40
    WP39 --> WP40

    WP37 --> WP41
    WP38 --> WP41
    WP40 --> WP41
    WP41 --> WP42
    WP42 --> WP43
```

### 9.4. Chi Tiết Các Gói Công Việc Giai Đoạn 4 (`WP-32` .. `WP-43`)

---

#### Wave 0B — Khóa Hợp Đồng `.proto`, Migration `000004`, Dependencies (`Cargo.lock`-Only) & Policy Gate *(Chạy tuần tự sau Wave 0A)*

##### `WP-32`: Khóa `.proto` (`CLOSE_PRODUCER` & E2EE), PG18 Migration `000004`, Nối `[workspace.dependencies]` (`0` OpenSSL), Pre-Wired Stubs & Policy `encrypted_vfs.rs`
- **Worker, Vai trò & Model**: `dev-wp32` (`agile-developer` Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **Phạm vi đóng góp**: Nền móng hợp đồng, lược đồ DB, phụ thuộc và khung thư mục cho toàn bộ Wave 1–4. Sau khi `WP-32` merge lên `main`, **khóa cứng** `.proto`, `server/migrations/*.sql`, `Cargo.*` và `client/pubspec.*`.
- **File / Thư mục độc quyền được tạo / sửa**:
  - `proto/**`: Cập nhật `proto/v1/signaling.proto` bổ sung **`CLOSE_PRODUCER`** trong `SfuControlAction` (đóng `LOW-G3-P3-01`), bổ sung thông điệp E2EE PreKeys / SenderKeys / SFrame / Telemetry trong `proto/v1/*.proto` khớp `api-design.md` (Wave 0A) và sinh lại `proto/src/generated/**`.
  - `server/migrations/20261124000004_phase4_e2ee_telemetry_and_sharding.sql`: Tạo lược đồ PostgreSQL 18 cho E2EE Identity/SignedPreKeys/OneTimePreKeys/SenderKeyDistributions, Remote Client Telemetry Ingestion (`client_telemetry_events`, Zero-PII, partition/TTL), và bảng siêu dữ liệu Sharding / Region Media Directory khớp `database-design.md` (Wave 0A).
  - `Cargo.toml`, `server/{common,sync-engine,sfu-node,gateway,admin-cli}/Cargo.toml`, `core-sdk/Cargo.toml`: Nối `[workspace.dependencies]` **chỉ sử dụng các crate đã có sẵn trong `Cargo.lock`** (**`ring`**, **`chacha20`**, **`hkdf`**, **`curve25519-dalek`**, **`ed25519-dalek`**, **`quinn`**) — **`0` OpenSSL**, không thêm crate mới ngoài `Cargo.lock`.
  - **Pre-wired Stubs** (tách sạch để Wave 1 chạy 4 workers song song 0% xung đột): `core-sdk/src/lib.rs`, `core-sdk/src/{backup_transfer,e2ee,telemetry}/mod.rs`, `server/sync-engine/src/lib.rs`, `server/common/src/config*` (cấu hình Phase 4: `ClusterBroker`, `ShardRouter`, `ReadReplica`, `RegionMedia`, `QuicConfig`, `TelemetryConfig` bọc `Redacted<T>`).
  - `scripts/check-dependency-policy.{ps1,sh}`: Mở rộng whitelist `unsafe_code` cho **`core-sdk/src/storage/encrypted_vfs.rs`** (song song với `core-sdk/src/storage/fts_vi.rs`), tiếp tục khóa cứng `<= 400` dòng toàn kho, `0` OpenSSL, `0` `utils`/`helpers`, `0` inline `mod tests {`.
- **Ràng buộc cấm sửa**: KHÔNG sửa `client/pubspec.yaml`, `client/pubspec.lock`; `0` OpenSSL; `0` crate ngoài `Cargo.lock`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy --workspace --all-targets --all-features -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings
  SQLX_OFFLINE=true cargo check --workspace --all-targets
  cargo test --workspace --lib --bins
  bash scripts/check-dependency-policy.sh
  ```
  - **DoD**: Toàn workspace biên dịch & test xanh `0` warning; `Cargo.lock` không kéo `openssl`/`openssl-sys`; `check-dependency-policy.{ps1,sh}` exit code `0` và chỉ whitelist đúng `fts_vi.rs` + `encrypted_vfs.rs`; `<= 400` dòng/file; `CR = 0`.

---

#### Wave 1 — Core Storage/Transfer, E2EE/SFrame, QUIC/Telemetry & Cluster/SFU Engine *(4 Workers song song trên `workspace: "share"` — 0% File Collision)*

##### `WP-33`: `core-sdk` Encrypted VFS (`ChaCha20` + `HKDF` + `.keymeta`), Encrypt-in-Place, SQLite `v2`, Backup AEAD, LAN QR Transfer (`60%`) & Low-Disk `< 50 MB`
- **Worker, Vai trò & Model**: `dev-wp33` (`agile-developer` Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-032` *(6/8 SP)*, `US-031` *(Low Storage `< 50 MB` LRU evict — 2/5 SP)*, `US-030` *(upgrade DB preservation — 1/8 SP)* — **9 SP**
- **Thư mục lát cắt độc quyền (`Directory-Scoped Slice` — mọi file prod `<= 400` dòng, test `<= 360` dòng, tách riêng `tests.rs`/`*_tests.rs`)**:
  - `core-sdk/src/storage/**`:
    - `encrypted_vfs.rs` (+ `encrypted_vfs_tests.rs`): Pure-Rust Encrypting SQLite VFS dùng **`ChaCha20` + `HKDF` + `.keymeta`** (bảo vệ khóa trong `Zeroize` + `SecretStore`), kèm đầy đủ `// SAFETY:` comments cho ranh giới C-FFI VFS.
    - **Encrypt-in-Place Migration & SQLite `v2`**: Nâng cấp an toàn từ DB plain-text GĐ1–GĐ3 sang DB mã hóa (không thể đọc bằng `sqlite3` thường khi sao chép file), nâng schema SQLite lên `v2` (bảng E2EE state/keys & transfer checkpoints) bảo toàn toàn vẹn lịch sử/phiên cũ và giữ nguyên SLO Cold-start / FTS5 (`NFR-01`, `SQLITE_BUSY = 0`).
    - **Low-Disk `< 50 MB` LRU Eviction (`US-031` AC#3)**: Giám sát dung lượng trống thiết bị; khi `< 50 MB`, tự dọn bộ đệm thumbnail/media tạm theo LRU (tuyệt đối giữ nguyên tin nhắn text trong SQLite) và phát sự kiện cảnh báo lên UI thay vì crash.
  - `core-sdk/src/backup_transfer/**`:
    - **Encrypted Local Backup AEAD**: Xuất/nhập tệp backup cục bộ mã hóa AEAD bằng mật khẩu khôi phục (`HKDF` + `ChaCha20-Poly1305` / `ring`), kiểm tra toàn vẹn chống sửa đổi.
    - **LAN QR Transfer Resumable (`60%`)**: Ghép đôi qua mã QR (khóa phiên tạm thời + địa chỉ LAN), truyền lịch sử theo khối có checkpoint (**resumable chunking**: đứt kết nối ở `60%` nối lại tiếp tục đúng khối hoặc rollback sạch không hỏng DB Thiết bị B), hợp nhất chống trùng theo `server_msg_id`/`seq_id`, áp dụng **Revocation Tombstone** hiện có và tự đánh chỉ mục lại **FTS5 `vi_norm`**.
  - `core-sdk/tests/encrypted_db_and_transfer_test.rs` *(`<= 360` dòng — kiểm chứng Encrypt-in-Place, file ciphertext không đọc được bằng SQLite thường, FTS5 100k giữ SLO, LAN QR Transfer ngắt ở `60%` nối tiếp thành công + Tombstone + FTS5 re-index, và Low-disk `< 50 MB` LRU evict)*.
- **Ràng buộc cấm sửa**: KHÔNG sửa `Cargo.*`, `core-sdk/src/{lib.rs,e2ee/**,transport/**,telemetry/**,api/**}`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy -p core-sdk --all-targets -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings
  cargo test -p core-sdk --lib storage:: backup_transfer::
  cargo test -p core-sdk --test encrypted_db_and_transfer_test
  bash scripts/check-dependency-policy.sh
  ```
  - **DoD**: `0` lỗi `SQLITE_BUSY`; file DB sau Encrypt-in-Place bị `sqlite3` thường từ chối; LAN Transfer phục hồi sạch từ `60%`; Low-disk `< 50 MB` giữ `100%` tin nhắn text; `<= 400` dòng toàn bộ file, `CR = 0`.

##### `WP-34`: `core-sdk` E2EE Core — X3DH, Double Ratchet, Sender Keys, 60-Digit Safety Number, Key Change, Desync, SFrame & `ingest_ios_nse_spool`
- **Worker, Vai trò & Model**: `dev-wp34` (`agile-developer` Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-033` *(E2EE core + SFrame + spool ingest — 5/8 SP)* + phần client `OsRng` của **`SEC-G2-L02`** — **5 SP**
- **Thư mục lát cắt độc quyền (`Directory-Scoped Slice` — mọi file prod `<= 400` dòng, test `<= 360` dòng)**:
  - `core-sdk/src/e2ee/**`:
    - **X3DH + Double Ratchet (`1-1`)**: Trao đổi khóa bất đồng bộ (Identity Key `ed25519-dalek` / `curve25519-dalek`, Signed PreKey, One-Time PreKeys, `hkdf`, `ring`/`chacha20`), sinh mọi khóa/nonce bằng CSPRNG **`OsRng`** (`SEC-G2-L02`), xóa trắng khóa tạm bằng `Zeroize`.
    - **Sender Keys (`Nhóm`) & SFrame (`SFU`)**: Phân phối và xoay vòng Sender Key khi thành viên vào/rời/bị kick nhóm; khung **SFrame** (encrypt/decrypt media frame với key-id & counter chống replay) sao cho SFU chỉ định tuyến bản mã.
    - **60-Digit Safety Number, Key Change & Decryption Desync**: Tính toán **Safety Number 60 chữ số** định danh ổn định giữa 2 bên; phát hiện đổi Identity Key phát sự kiện **Key Change Notification** minh bạch cho phòng; xử lý **Decryption Desync** (trả trạng thái chờ đồng bộ lại khóa + tự khởi tạo phiên mới, không bao giờ xuất ký tự rác).
    - **`ingest_ios_nse_spool`**: Đọc các tệp hàng đợi phẳng mã hóa (`append-only encrypted spool files`) do iOS NSE ghi trong App Group, giải mã/xác thực, hợp nhất an toàn vào SQLite private sandbox thông qua `core-sdk` Single-Writer rồi xóa sạch tệp spool đã xử lý.
  - `core-sdk/tests/e2ee_protocol_and_spool_test.rs` *(`<= 360` dòng — kiểm chứng X3DH + Double Ratchet gửi/nhận lệch thứ tự, Sender Keys xoay khóa khi kick, 60-digit Safety Number, Key Change, Desync auto-recovery, SFrame round-trip & chống replay, và `ingest_ios_nse_spool` không chạm WAL từ tiến trình ngoài)*.
- **Ràng buộc cấm sửa**: KHÔNG sửa `Cargo.*`, `core-sdk/src/{lib.rs,storage/**,backup_transfer/**,transport/**,telemetry/**,api/**}`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy -p core-sdk --all-targets -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings
  cargo test -p core-sdk --lib e2ee::
  cargo test -p core-sdk --test e2ee_protocol_and_spool_test
  bash scripts/check-dependency-policy.sh
  ```
  - **DoD**: `0` `unsafe_code` trong `e2ee/**`; `100%` khóa sinh qua `OsRng` & `Zeroize`; pass 100% kịch bản E2EE/SFrame/Desync/KeyChange/Spool; `<= 400` dòng/file, `CR = 0`.

##### `WP-35`: `core-sdk` Transport (`quinn` QUIC + WSS Fallback `<= 2s`, Mars Smart Heartbeat `45s..300s`) & Remote Client Telemetry
- **Worker, Vai trò & Model**: `dev-wp35` (`agile-developer` Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-045` *(client QUIC + Smart Heartbeat — 6/8 SP)*, `US-043` *(client Telemetry — 2/8 SP)*, `US-044` *(client Region discovery — 1/8 SP)* — **9 SP**
- **Thư mục lát cắt độc quyền (`Directory-Scoped Slice` — mọi file prod `<= 400` dòng, test `<= 360` dòng)**:
  - `core-sdk/src/transport/**`:
    - **QUIC Transport (`quinn`) & WSS Fallback `<= 2s`**: Kết nối QUIC (0-RTT reconnect qua TLS 1.3 `rustls`, không TCP Head-of-Line Blocking); khi mạng chặn UDP hoặc bắt tay QUIC vượt ngưỡng, tự động fallback mượt sang WSS/TLS 1.3 trong **`<= 2 giây`** không làm mất tin Outbox.
    - **Mars Smart Heartbeat (`45s..300s`)**: Tự dò chu kỳ NAT tối đa an toàn theo hồ sơ mạng hiện tại (`45s` → bước tăng thích ứng tới `300s`), ghi nhận chu kỳ ổn định; khi đổi hồ sơ mạng (vd: NAT `300s` → Wi-Fi công cộng `45s`) hoặc probe thất bại, **lập tức hạ về chu kỳ an toàn `30s`** và học lại.
    - **HTTP Endpoints GĐ4 (`http_client/**`)**: Bổ sung client cho E2EE PreKeys/SenderKeys bundle, Remote Client Telemetry Ingestion (`POST /api/v1/telemetry/events`), và Region Media Directory (`GET /api/v1/calls/regions`).
  - `core-sdk/src/telemetry/**`: Bộ thu thập **Remote Client Telemetry** (mặc định opt-in/sampled, **0% PII** — chỉ gửi ẩn danh `crash_free`, `cold_start_p95_ms`, `sqlite_busy_count`, `wal_size_bytes`, `transport_mode`, gom lô tiết kiệm pin).
  - `core-sdk/tests/quic_and_smart_heartbeat_test.rs` *(`<= 360` dòng — kiểm chứng QUIC → WSS fallback `<= 2s` bằng clock tiêm được, Mars Smart Heartbeat học `45s..300s` & reset `30s` khi đổi mạng, và Zero-PII Telemetry payload)*.
- **Ràng buộc cấm sửa**: KHÔNG sửa `Cargo.*`, `core-sdk/src/{lib.rs,storage/**,backup_transfer/**,e2ee/**,api/**}`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy -p core-sdk --all-targets -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings
  cargo test -p core-sdk --lib transport:: telemetry::
  cargo test -p core-sdk --test quic_and_smart_heartbeat_test
  bash scripts/check-dependency-policy.sh
  ```
  - **DoD**: `0` `unsafe_code`; QUIC fallback `<= 2s` & Smart Heartbeat `45s..300s` → `30s` pass `100%`; Telemetry Zero-PII; `<= 400` dòng/file, `CR = 0`.

##### `WP-36`: Server Core Scale & SFU (`ClusterBroker`, `SingleflightCoalescer`, `ShardRouter`, `CLOSE_PRODUCER`, `RegionMediaDirectory`, TURN IP-Binding & AEAD `admin-cli`)
- **Worker, Vai trò & Model**: `dev-wp36` (`agile-developer` Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-043` *(`ClusterBroker` + `SingleflightCoalescer` — 4/8 SP)*, `US-044` *(`ShardRouter` + `ReadReplicaSelector` + `RegionMediaDirectory` — 5/8 SP)* + **`CLOSE_PRODUCER`** + đóng phần server của **`SEC-G2-L01`** & **`SEC-G2-L03`** — **9 SP**
- **Thư mục lát cắt độc quyền (`Directory-Scoped Slice` — mọi file prod `<= 400` dòng, test `<= 360` dòng)**:
  - `server/sync-engine/src/**`:
    - **`ClusterBroker` TCP Pub/Sub**: Hiện thực trait `MessageBroker` cho cụm đa node (kết nối TCP framed + reconnect backoff + bounded queue, cho phép 2+ Stateless Gateway Nodes trao đổi sự kiện tin nhắn/thu hồi/signaling với **`P95 <= 200 ms`**).
    - **`SingleflightCoalescer`**: Gộp đồng thời **`500` yêu cầu mở cùng phòng nóng → `1` truy vấn DB duy nhất**, chia sẻ kết quả không khóa toàn cục và tự dọn map bounded memory.
    - **`ShardRouter` & `ReadReplicaSelector`**: Định tuyến nhất quán theo `conversation_id` sang shard mục tiêu và chọn Read Replica cho truy vấn đọc (fallback primary an toàn khi replica lag/lỗi).
  - `server/sfu-node/src/**` & `server/sfu-node/tests/**`:
    - **`CLOSE_PRODUCER`**: Xử lý lệnh `CLOSE_PRODUCER` trong `SfuMediaBackend` / `SfuRoomRegistry`, đóng đúng producer/forwarding route của peer gọi lệnh (chống BOLA xóa producer người khác) và phát `PRODUCER_CLOSED` kèm `kind`/`source_kind` ngay lập tức.
    - **`RegionMediaDirectory`**: Danh mục cụm SFU/TURN đa vùng địa lý, chấm điểm độ trễ thấp nhất + kiểm tra healthcheck tự động **failover sang vùng dự phòng trong `<= 30s`**.
    - **SDP/RTP Parser Fuzz/Property Tests (`SEC-G2-L03`)**: Bộ kiểm thử fuzzing/property-based có hạt giống tất định trên `rtp_parser.rs` & SDP parser xác nhận `0` panic trên gói dị dạng/cắt cụt.
  - `server/common/src/**`: Bổ sung helper **TURN IP/ASN-binding** (`SEC-G2-L01`) và thư viện mã hóa/giải mã AEAD (`ChaCha20-Poly1305` / `ring` + `HKDF`) dùng chung cho backup (`SEC-G2-L03`).
  - `server/admin-cli/src/**`: Bổ sung lệnh **`backup-seal`** và **`backup-open`** mã hóa/giải mã AEAD bản sao lưu (`SEC-G2-L03`), kiểm tra tag toàn vẹn trước khi xuất file.
- **Ràng buộc cấm sửa**: KHÔNG sửa `Cargo.*`, `proto/**`, `server/migrations/**`, `server/gateway/**`, `core-sdk/**`, `client/**`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy -p chat-common -p chat-sync-engine -p chat-sfu-node -p chat-admin-cli --all-targets -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings
  cargo test -p chat-common -p chat-sync-engine -p chat-sfu-node -p chat-admin-cli --lib --tests
  bash scripts/check-dependency-policy.sh
  ```
  - **DoD**: `ClusterBroker` TCP Pub/Sub truyền liên node xanh; `SingleflightCoalescer` test chứng minh **`500 -> 1`** DB query; `RegionMediaDirectory` failover `<= 30s`; `CLOSE_PRODUCER` chặn cross-peer BOLA; `backup-seal`/`backup-open` AEAD chống tamper; `0` `unsafe_code`; `<= 400` dòng/file, `CR = 0`.

---

#### Wave 2 — Gateway Cluster/QUIC Wiring, 5-OS Packaging/CI Hardening & Flutter Phase 4 UI *(3 Workers song song trên `workspace: "share"` — 0% File Collision)*

##### `WP-37`: Server Gateway Wiring (`ClusterBroker`, QUIC Listener, E2EE/Telemetry/Region, `CLOSE_PRODUCER`, TURN IP-Binding), Live PG18 `phase4_*` Tests, Cluster Load Harness & `.sqlx`
- **Worker, Vai trò & Model**: `dev-wp37` (`agile-developer` Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-033` *(server PreKeys — 1/8 SP)*, `US-043` *(Gateway cluster + Telemetry Ingestion — 2/8 SP)*, `US-044` *(Gateway Sharding/Geo-SFU — 1/8 SP)*, `US-045` *(Gateway QUIC listener — 2/8 SP)* + **`CLOSE_PRODUCER`** + **`SEC-G2-L01..L02`** — **6 SP**
- **File / Thư mục độc quyền được tạo / sửa**:
  - `server/gateway/src/**`:
    - Đấu nối `ClusterBroker` TCP Pub/Sub, `SingleflightCoalescer`, `ShardRouter`, `ReadReplicaSelector`, `RegionMediaDirectory` vào `state/**`, `app/**`, `modules/**`, `ws_dispatch/**`.
    - Mở **QUIC Listener (`quinn`)** chia sẻ cùng `WireEnvelope` Protobuf với WSS; chuyển tiếp **`CLOSE_PRODUCER`** qua `signaling/**` & `ws_dispatch/**`.
    - Triển khai các miền VSA mới (cửa ngõ `mod.rs`, `0` `sqlx::query` ngoài `repo.rs`): **E2EE PreKeys/SenderKeys** (`/api/v1/e2ee/**`), **Remote Client Telemetry Ingestion** (`/api/v1/telemetry/events` tách rời, rate-limited, Zero-PII), **Region Media Directory** (`/api/v1/calls/regions`), và **TURN IP/ASN-binding** trong `/api/v1/calls/ice-servers` (`SEC-G2-L01`) + chuẩn hóa `OsRng` (`SEC-G2-L02`).
  - `server/gateway/tests/phase4_*` *(mỗi file `<= 360` dòng — Live PG18 integration tests cho: `phase4_cluster_and_singleflight_test.rs`, `phase4_e2ee_and_telemetry_test.rs`, `phase4_quic_region_and_close_producer_test.rs`)*.
  - `scripts/load-test/phase4_cluster_load_harness.py` *(`<= 360` dòng — tái sử dụng `harness_common.py`, mô phỏng **Multi-Node Cluster** 2+ Gateway Nodes qua `ClusterBroker` `P95 <= 200 ms`, `500` concurrent hot-room opens -> `1` DB query, Region failover `<= 30s`, đo Peak RSS & `0%` PII)*.
  - `.sqlx/**`: Chạy `cargo sqlx prepare --workspace` cập nhật cache biên dịch offline cho migration `000004`.
- **Ràng buộc cấm sửa**: KHÔNG sửa `Cargo.*`, `proto/**`, `server/migrations/**`, `server/{common,sync-engine,sfu-node,admin-cli}/**`, `core-sdk/**`, `client/**`, `deploy/**`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy --workspace --all-targets --all-features -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings
  SQLX_OFFLINE=true cargo check --workspace --all-targets
  cargo test --workspace --lib --bins
  TEST_REQUIRE_LIVE_DB=1 cargo test -p chat-gateway --test phase4_cluster_and_singleflight_test --test phase4_e2ee_and_telemetry_test --test phase4_quic_region_and_close_producer_test
  python -B -m py_compile scripts/load-test/phase4_cluster_load_harness.py
  bash scripts/check-dependency-policy.sh
  ```
  - **DoD**: `SQLX_OFFLINE=true` `0` warning; `3/3` bộ Live PG18 `phase4_*` tests xanh `100%`; `phase4_cluster_load_harness.py` sạch cú pháp; `0` vi phạm VSA/`<= 400` dòng, `CR = 0`.

##### `WP-38`: Đóng Gói 5 OS (`<= 35/45/75 MB`), iOS NSE Swift (`< 24 MB` Spool), CI SHA-Pinning & `cargo-audit` (`SEC-G2-L01..L02`), `wal-archive-s3.sh` (`RPO <= 15m`) & AEAD `backup-persistent.sh` (`SEC-G2-L03`)
- **Worker, Vai trò & Model**: `devops-wp38` (`agile-devops`) — **`gemini-4-hydrogen-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-030` *(7/8 SP)*, `US-031` *(2/5 SP)*, `US-033` *(iOS NSE Swift `< 24 MB` spool — 1/8 SP)*, `US-044` *(`wal-archive-s3.sh` `RPO <= 15m` — 2/8 SP)* + **`SEC-G2-L01..L03`** — **12 SP**
- **File / Thư mục độc quyền được tạo / sửa**:
  - `scripts/packaging/**` *(mỗi script `<= 360` dòng, `LF`): Đóng gói chuẩn 5 OS với strip symbols & size-budget assertions cứng — Windows `.msi`/`.exe` (`<= 45 MB`, Firewall rule + uninstall sạch), macOS single-arch `.dmg` (`<= 45 MB`, Hardened Runtime + Apple Notarization script), Ubuntu/Debian `.deb` (`<= 45 MB`, đủ `Depends:`), Linux `AppImage` (`<= 75 MB`, `RPATH=$ORIGIN/lib`, **kiểm tra cứng không đóng gói `libpipewire`/`xdg-desktop-portal` host ABI**), Android split-ABI `.apk`/`.aab` (`<= 35 MB`), iOS `.ipa` (`<= 35 MB`).
  - `client/{windows,macos,linux,android,ios}/**`: Cấu hình đóng gói/ký số 5 OS (Windows Inno/WiX manifest, macOS entitlements/notarization plist, Linux `.desktop`/AppDir, Android `build.gradle` ABI splits & proguard/R8); và **iOS Notification Service Extension (Swift)** (`< 24 MB RAM`, đọc khóa từ Keychain Group, giải mã E2EE push payload và **chỉ ghi append-only encrypted spool files trong App Group — tuyệt đối `0` truy cập SQLite WAL**).
  - `.github/workflows/**`: **Đóng `SEC-G2-L02`** — khai báo `permissions: contents: read` tối thiểu, ghim **commit SHA đầy đủ** cho 100% GitHub Actions, thêm job **`cargo-audit`** tự động và workflow phát hành 5 OS kèm kiểm soát trần dung lượng `<= 35/45/75 MB`.
  - `deploy/**`:
    - **Đóng `SEC-G2-L01`**: Ghim **SHA256 digest** cho toàn bộ ảnh container trong `deploy/docker-compose.yml` & `deploy/ci/**`; mở cổng UDP QUIC & cấu hình profile cụm đa node (`gateway-1`, `gateway-2`, `cluster-broker`).
    - **`deploy/backup/wal-archive-s3.sh`**: Lưu trữ WAL PostgreSQL 18 sang S3/R2 đạt **`RPO <= 15 phút`** (`US-044` AC#1).
    - **Đóng `SEC-G2-L03`**: Nâng cấp `deploy/backup/backup-persistent.sh` sử dụng mã hóa **AEAD** qua `admin-cli backup-seal` (và kiểm chứng mở lại qua `backup-open`).
  - `docs/06-release-deployment/**`: Cập nhật `release-plan.md`, `deployment-checklist.md`, `rollback-plan.md` cho 5-OS Packaging, Apple/Google Store Compliance Checklist, Multi-Node Cluster Rolling Deploy (`>= 99.9%`), `wal-archive-s3.sh` (`RPO <= 15m`) & AEAD Backup Drill.
- **Ràng buộc cấm sửa**: KHÔNG sửa `Cargo.*`, `proto/**`, `server/**`, `core-sdk/**`, `client/lib/**`, `client/test/**`, `client/pubspec.*`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  docker compose -f deploy/docker-compose.yml config -q
  bash -n deploy/backup/backup-persistent.sh deploy/backup/wal-archive-s3.sh scripts/packaging/*.sh
  bash scripts/check-dependency-policy.sh
  ```
  - **DoD**: `docker compose config` & `bash -n` xanh `100%`; `100%` GitHub Actions ghim SHA + `permissions: contents: read` + `cargo-audit`; `100%` container images ghim SHA256 digest; iOS NSE Swift `0` truy cập SQLite WAL; `<= 400` dòng/file, `CR = 0`.

##### `WP-39`: Flutter FSD UI Giai Đoạn 4 — E2EE (Safety Number 60 Số, Key Change, Desync), Backup/LAN QR Transfer, Low Storage `< 50 MB`, Opt-in Telemetry & `CLOSE_PRODUCER`
- **Worker, Vai trò & Model**: `dev-wp39` (`agile-developer` Chuẩn) — **`gemini-4-hydrogen-high`** | **Workspace**: `share`
- **User Stories & SP**: `US-031` *(Low Storage UI — 1/5 SP)*, `US-032` *(Backup & LAN QR UI — 2/8 SP)*, `US-033` *(E2EE Safety/KeyChange/Desync UI — 1/8 SP)* + **`CLOSE_PRODUCER`** UI & Telemetry Opt-in UI — **4 SP**
- **Thư mục lát cắt độc quyền (`Directory-Scoped Slice` — tuân thủ nghiêm FSD 6 tầng, mọi file prod `<= 400` dòng, test `<= 360` dòng)**:
  - `client/lib/entities/**`, `client/lib/features/**`, `client/lib/widgets/**`, `client/lib/pages/**`, `client/lib/shared/{l10n,platform,ui}/**`:
    - **E2EE UI (`US-033`)**: Màn hình/hộp thoại đối chiếu **Safety Number 60 chữ số** (12 nhóm × 5 số + QR xác minh), biểu ngữ minh bạch **Key Change Notification** trong phòng chat, trạng thái **Decryption Desync** (chờ đồng bộ lại khóa, không hiển thị ký tự rác), huy hiệu SFrame E2EE trên phòng gọi nhóm.
    - **Backup AEAD & LAN QR Transfer UI (`US-032`)**: Luồng xuất/nhập tệp backup mã hóa mật khẩu, màn hình ghép đôi QR LAN Transfer hiển thị tiến độ khối, xử lý nối tiếp sau ngắt ở `60%` hoặc rollback sạch.
    - **Low Storage `< 50 MB` (`US-031`) & Opt-in Telemetry (`US-043`)**: Biểu ngữ cảnh báo bộ nhớ trống `< 50 MB` kèm nút dọn bộ đệm thumbnail/media (giữ nguyên tin nhắn), và công tắc **Opt-in Remote Telemetry** trong Cài đặt (mặc định tắt, giải thích Zero-PII).
    - **`CLOSE_PRODUCER` UI**: Gọi đóng producer tức thì khi người dùng dừng chia sẻ màn hình hoặc tắt camera giữa phiên gọi nhóm SFU.
    - `client/lib/shared/l10n/**`: Bổ sung đủ keys VI/EN cho toàn bộ GĐ4.
  - `client/test/features/**`, `client/test/widgets/**`, `client/test/ui/**` *(unit & widget tests dùng `mocktail`, mỗi file `<= 360` dòng)*.
- **Ràng buộc cấm sửa**: KHÔNG sửa `client/pubspec.*`, `client/{windows..ios}/**`, `client/lib/{src/rust,shared/sdk,app}/**`, `client/test/integration/**`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  bash scripts/check-dependency-policy.sh
  cd client && dart format --line-length=100 --output=none --set-exit-if-changed lib test && flutter analyze --fatal-infos --fatal-warnings && flutter test test/features/ test/widgets/ test/ui/ --reporter expanded
  ```
  - **DoD**: `0` vi phạm FSD 6 tầng & trần `<= 400` dòng; `dart format`, `flutter analyze --fatal-infos --fatal-warnings` & `100%` widget/unit tests xanh trong Docker `chat-flutter-sdk:local`; `CR = 0`.

---

#### Wave 3 — Đấu Nối FRB v2 Codegen & Client E2E Tích Hợp *(Chạy tuần tự sau Wave 1 & Wave 2)*

##### `WP-40`: Đấu Nối `core-sdk/src/api/**`, `frb_generated.rs` (`FRB_DRIFT = 0`), `client/lib/{src/rust,shared/sdk,app}/**` & Phase 4 E2E
- **Worker, Vai trò & Model**: `dev-wp40` (`agile-developer` Lõi) — **`gemini-4-neon-high`** | **Workspace**: `share`
- **Phạm vi đóng góp**: Đấu nối đầu-cuối phía Client cho toàn bộ GĐ4 (`US-031`..`US-033`, `US-043`, `US-045`, `CLOSE_PRODUCER`), bảo đảm `FRB_DRIFT = 0` và 5-OS cross-compile xanh.
- **File / Thư mục độc quyền được tạo / sửa**:
  - `core-sdk/src/api/**` *(mỗi file prod `<= 400` dòng — phơi bày đầy đủ hàm `#[frb]` cho Encrypted VFS migration/status, Backup AEAD export/import, LAN QR Transfer start/resume/cancel, Low Storage `< 50 MB` cache evict, E2EE Safety Number/Key Change/Desync/SFrame/`ingest_ios_nse_spool`, QUIC/Smart Heartbeat diagnostics, Telemetry opt-in & `CLOSE_PRODUCER`)*.
  - `core-sdk/src/frb_generated.rs` & `client/lib/src/rust/**` *(mã tự sinh bởi `flutter_rust_bridge_codegen generate` — yêu cầu **`FRB_DRIFT = 0`**)*.
  - `client/lib/shared/sdk/**` *(cửa ngõ duy nhất import `src/rust/**` — cập nhật `sdk_interface.dart`, `sdk_bridge_provider.dart`, mixins, mappers, events, mỗi file `<= 400` dòng)*.
  - `client/lib/app/**` *(đấu nối tuyến mới trong `router.dart`, vòng đời `ingest_ios_nse_spool` khi Main App khởi động/foreground, low-storage listener & `CLOSE_PRODUCER` trong `app_call_coordinator.dart`)*.
  - `client/test/integration/phase4_e2ee_backup_and_packaging_e2e_test.dart` *(`<= 360` dòng — E2E kiểm chứng E2EE Safety Number 60 số/Key Change/Desync, Backup AEAD + LAN QR Transfer resumable `60%`, Low Storage `< 50 MB`, Opt-in Telemetry & `CLOSE_PRODUCER`)*.
- **Ràng buộc cấm sửa**: KHÔNG sửa `Cargo.*`, `client/pubspec.*`, `proto/**`, `server/**`.
- **Bộ lệnh kiểm chứng bắt buộc & DoD**:
  ```bash
  cargo fmt --all -- --check
  cargo clippy -p core-sdk --all-targets -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings
  cargo test -p core-sdk --lib
  flutter_rust_bridge_codegen generate && git diff --exit-code core-sdk/src/frb_generated.rs client/lib/src/rust/
  bash scripts/ci-cross-compile-5os.sh
  bash scripts/check-dependency-policy.sh
  cd client && dart format --line-length=100 --output=none --set-exit-if-changed lib test && flutter analyze --fatal-infos --fatal-warnings && flutter test --reporter expanded
  ```
  - **DoD**: **`FRB_DRIFT = 0`**; `phase4_e2ee_backup_and_packaging_e2e_test.dart` & toàn bộ `flutter test` xanh; `ci-cross-compile-5os.{ps1,sh}` PASS; `<= 400` dòng toàn kho; `CR = 0`.

---

#### Wave 4 — Kiểm Toán AppSec, Kiểm Định QA Multi-Node Cluster Load & Phản Biện Gate 3 GĐ4 *(Chạy tuần tự trên `inherit`: `WP-41` → `WP-42` → `WP-43`)*

##### `WP-41`: Kiểm Toán Bảo Mật Ứng Dụng Độc Lập Giai Đoạn 4 (AppSec, E2EE/VFS & Đóng `SEC-G2-L01..L03`)
- **Worker, Vai trò & Model**: `sec-audit-p4` (`agile-security`) — **`gemini-4-carbon-high`** | **Workspace**: `inherit`
- **Phạm vi kiểm toán**:
  - Xác minh đóng triệt để **`SEC-G2-L01`** (TURN IP/ASN-binding + SHA256 container digest pinning), **`SEC-G2-L02`** (CSPRNG `OsRng` tại điểm sinh khóa E2EE/nhạy cảm + CI `permissions: contents: read` + GitHub Actions SHA-pinning + `cargo-audit`), và **`SEC-G2-L03`** (AEAD `admin-cli backup-seal/open` + `backup-persistent.sh` + SDP/RTP parser fuzzing).
  - Kiểm toán sâu ranh giới `unsafe` của `core-sdk/src/storage/encrypted_vfs.rs`, mật mã E2EE (X3DH, Double Ratchet, Sender Keys, SFrame, `Zeroize`), tính cô lập iOS NSE (`0` WAL access, `< 24 MB` spool), chống BOLA `CLOSE_PRODUCER`, chống injection/SSRF `ClusterBroker`/`RegionMediaDirectory`, và **`0%` PII** trong log JSON + Remote Client Telemetry.
- **File / Thư mục độc quyền được tạo / sửa**:
  - `docs/03-system-design/security-design.md` *(cập nhật Threat Model STRIDE GĐ4: Encrypted VFS, E2EE/SFrame, iOS NSE Spool, ClusterBroker, QUIC & Telemetry)*
  - `docs/05-quality-assurance/security-audit-report.md` *(bổ sung kết quả kiểm toán GĐ4 & xác nhận `CLOSED (VERIFIED)` toàn bộ `SEC-G2-L01..L03`)*
  - `server/gateway/tests/phase4_appsec_abuse_test.rs` *(`<= 360` dòng — Live PG18 abuse-case tests cho cross-peer `CLOSE_PRODUCER` BOLA, TURN IP-binding spoofing, E2EE PreKey exhaustion/forgery, Telemetry PII/flood rejection & AEAD backup tamper detection)*
- **Tiêu chí hoàn thành (DoD)**: `0` Critical / `0` High mở; `SEC-G2-L01..L03` xác nhận `CLOSED (VERIFIED)`; `phase4_appsec_abuse_test.rs` PASS `100%` trên Live PG18; đóng dấu **`[SECURITY PASS]`**.

##### `WP-42`: Kiểm Định QA Độc Lập Giai Đoạn 4 & Multi-Node Cluster Load Test
- **Worker, Vai trò & Model**: `qa-wp42` (`agile-qa`) — **`gemini-4-carbon-medium`** *(dự phòng: **`gemini-4-argon-high`**, tách biệt hoàn toàn với nhánh viết code)* | **Workspace**: `inherit`
- **Phạm vi kiểm định**: Nghiệm thu độc lập toàn bộ **7 User Stories GĐ4 (`US-030`..`US-033`, `US-043`..`US-045` = 53 SP)** + **`CLOSE_PRODUCER`** + **`SEC-G2-L01..L03`**, đồng thời xác nhận `0` hồi quy trên toàn bộ 38 US GĐ1–GĐ3.
- **File / Thư mục độc quyền được tạo / sửa**:
  - `docs/05-quality-assurance/test-reports/phase-4-qa-report.md` *(Báo cáo kiểm định GĐ4 đầy đủ số liệu đo thực tế, bảng đối chiếu SLO và khuyến nghị Gate 3 GĐ4)*
  - Cập nhật bổ sung phần GĐ4 vào bộ tài liệu QA chuẩn: `docs/05-quality-assurance/{test-plan.md,test-cases.md,bug-reports.md,dod-verification.md}`
  - Các bài test hồi quy bổ sung (nếu cần) trong `server/gateway/tests/**`, `server/sfu-node/tests/**`, `core-sdk/tests/**`, `client/test/integration/**` (`<= 360` dòng/file).
- **Ma trận Kiểm chứng Bắt buộc phải ghi nhận số liệu thực**:
  1. **Tĩnh, Kiến trúc & Khóa Hợp Đồng hậu `WP-32`**: Xác nhận `0` diff hậu `WP-32` trên `proto/v1/*.proto`, `server/migrations/*.sql`, `Cargo.*`, `client/pubspec.*`; `0` OpenSSL; `0` file code/test/script `> 400` dòng toàn kho; `0` tên `utils`/`helpers`; `0` inline `mod tests {`; `cargo fmt`, `cargo clippy -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings`, `SQLX_OFFLINE=true cargo check`, `check-dependency-policy.{ps1,sh}`, `ci-cross-compile-5os.{ps1,sh}`, `dart format`, `flutter analyze --fatal-infos --fatal-warnings`, `FRB_DRIFT = 0`, `CR = 0`.
  2. **Toàn bộ Unit, Live PG18 & E2E Tests**: `100%` Rust unit/integration (gồm GĐ1–GĐ3 không hồi quy + `encrypted_db_and_transfer_test`, `e2ee_protocol_and_spool_test`, `quic_and_smart_heartbeat_test`, `phase4_*` Live PG18 + `phase4_appsec_abuse_test`) và `100%` Flutter unit/widget/E2E (`phase4_e2ee_backup_and_packaging_e2e_test.dart`) xanh.
  3. **Multi-Node Cluster Load Test (`phase4_cluster_load_harness.py`)**: Chạy cụm 2+ Stateless Gateway Nodes qua `ClusterBroker` → xác minh định tuyến liên node **`P95 <= 200 ms`**, `SingleflightCoalescer` **`500 -> 1`** DB query, `RegionMediaDirectory` failover **`<= 30s`**, QUIC fallback WSS **`<= 2s`**, **`0` lỗi** và **`0%` PII** trong log JSON + Telemetry.
  4. **Đối soát 5-OS Packaging, Encrypted VFS & E2EE**: Xác minh ngưỡng kích thước đóng gói (`<= 35 MB` Mobile per-ABI, `<= 45 MB` Windows/macOS/`.deb`, `<= 75 MB` Linux `AppImage` không bundle PipeWire), Encrypt-in-Place + FTS5 100k giữ SLO `NFR-01`, LAN QR Transfer nối tiếp ở `60%`, Low-disk `< 50 MB`, và iOS NSE `< 24 MB` `0` WAL.
- **Tiêu chí hoàn thành (DoD)**: Đóng dấu **`[PASS - ĐẠT DoD]`** với `0` bug Blocker/High mở.

##### `WP-43`: Phản Biện Độc Lập & Rà Soát Gate 3 Giai Đoạn 4 (Tổng Kết 45/45 Stories — 258/258 SP)
- **Worker, Vai trò & Model**: `critic-wp43` (`agile-critic`) — **`gemini-4-carbon-high`** | **Workspace**: `inherit`
- **Phạm vi phản biện**: Đánh giá độc lập toàn bộ sản phẩm bàn giao GĐ4 (`ADR-010`, mã nguồn, `security-audit-report.md` từ `WP-41`, `phase-4-qa-report.md` & bộ tài liệu QA từ `WP-42`) cùng tính toàn vẹn 45/45 User Stories (`258 SP`) trước khi trình Người dùng duyệt **Gate 3 (GĐ4)**.
- **File / Thư mục độc quyền được tạo / sửa**:
  - `docs/05-quality-assurance/critique-reviews/gate-3-phase-4-critique.md`
- **Tiêu chí hoàn thành (DoD)**: Xác nhận `0` `BLOCKER` / `HIGH` mở, `0` vi phạm ràng buộc cứng GĐ4 (`0` OpenSSL, `Cargo.lock`-only, khóa hợp đồng hậu `WP-32`, `<= 400` dòng toàn kho, `0` `utils`/`helpers`, `FRB_DRIFT = 0`, `CR = 0`), xác nhận đóng `SEC-G2-L01..L03` & `CLOSE_PRODUCER`, đóng dấu **`[APPROVED FOR GATE]`** để Scrum Master cập nhật `agile-state.md` và trình Người dùng duyệt **Gate 3 (GĐ4)**.

### 9.5. Ma Trận Kiểm Toán 0% Xung Đột Tệp Giai Đoạn 4 (Wave 0A → Wave 4)

| Wave | Các WP chạy song song | Phạm vi sở hữu độc quyền (`Directory-Scoped Slice`) & Kiểm chứng tệp dùng chung | Trạng thái xung đột |
| :---: | :--- | :--- | :---: |
| **Wave 0A** | `tech-lead-p4`, `architect-p4`, `ui-ux-p4`, `scrum-master-p4` | Tách cứng 4 nhóm tài liệu: `ADR-010` + `tech-stack-decision.md` (`tech-lead-p4`) vs `api-design.md` + `database-design.md` + `system-architecture.md` (`architect-p4`) vs `ui-ux-design-system.md` + `screen-specs.md` (`ui-ux-p4`) vs `sprint-backlog.md` Mục 9 (`scrum-master-p4`). | **0% Xung đột** |
| **Wave 0B** | `WP-32` *(đơn luồng)* | Độc quyền `proto/**`, `server/migrations/20261124000004_phase4_e2ee_telemetry_and_sharding.sql`, `Cargo.toml`, `server/*/Cargo.toml`, `core-sdk/Cargo.toml` (chỉ nối crate sẵn trong `Cargo.lock`, `0` OpenSSL), pre-wired stubs (`core-sdk/src/{lib.rs,backup_transfer/mod.rs,e2ee/mod.rs,telemetry/mod.rs}`, `server/sync-engine/src/lib.rs`, `server/common/src/config*`), `scripts/check-dependency-policy.{ps1,sh}`. Sau `WP-32` khóa cứng `.proto`, `migrations`, `Cargo.*`, `client/pubspec.*`. | **0% (Tuần tự)** |
| **Wave 1** | `WP-33`, `WP-34`, `WP-35`, `WP-36` | Không WP nào sửa `Cargo.*`, `proto/**`, `migrations/**`, `core-sdk/src/{lib.rs,api/**}`, `server/gateway/**`, `client/**`, `deploy/**`. Tách cứng 4 vùng: `core-sdk/src/{storage,backup_transfer}/**` + `core-sdk/tests/encrypted_db_and_transfer_test.rs` (`WP-33`) vs `core-sdk/src/e2ee/**` + `core-sdk/tests/e2ee_protocol_and_spool_test.rs` (`WP-34`) vs `core-sdk/src/{transport,telemetry}/**` + `core-sdk/tests/quic_and_smart_heartbeat_test.rs` (`WP-35`) vs `server/{sync-engine,sfu-node,admin-cli,common}/src/**` + `server/sfu-node/tests/**` (`WP-36`). | **0% Xung đột** |
| **Wave 2** | `WP-37`, `WP-38`, `WP-39` | Không WP nào sửa `Cargo.*`, `pubspec.*`, `proto/**`, `migrations/**`, `core-sdk/**`, `client/lib/{src/rust,shared/sdk,app}/**`, `client/test/integration/**`. Tách cứng 3 vùng: `server/gateway/src/**` + `server/gateway/tests/phase4_*` + `scripts/load-test/phase4_cluster_load_harness.py` + `.sqlx/**` (`WP-37`) vs `deploy/**` + `.github/workflows/**` + `scripts/packaging/**` + `client/{windows,macos,linux,android,ios}/**` + `docs/06-release-deployment/**` (`WP-38`) vs `client/lib/{entities,features,widgets,pages,shared/{l10n,platform,ui}}/**` + `client/test/{features,widgets,ui}/**` (`WP-39`). | **0% Xung đột** |
| **Wave 3** | `WP-40` *(đơn luồng)* | Độc quyền `core-sdk/src/api/**`, `core-sdk/src/frb_generated.rs`, `client/lib/{src/rust,shared/sdk,app}/**`, `client/test/integration/phase4_e2ee_backup_and_packaging_e2e_test.dart` (`FRB_DRIFT = 0`). | **0% (Tuần tự)** |
| **Wave 4** | `WP-41` → `WP-42` → `WP-43` *(tuần tự trên `inherit`)* | `WP-41` ghi `security-design.md`, `security-audit-report.md`, `phase4_appsec_abuse_test.rs`; `WP-42` ghi `test-reports/phase-4-qa-report.md` + cập nhật bộ tài liệu QA chuẩn; `WP-43` ghi `critique-reviews/gate-3-phase-4-critique.md`. | **0% (Tuần tự)** |

---

## 10. Backlog Đợt Tiếp Theo: Wave 5.4 — Tối Ưu Vi Mô Tài Nguyên, RAM & Tiết Kiệm Pin (`OPT-W54-01`..`OPT-W54-04`)

- **Mục tiêu**: Siết chặt hơn nữa mức tiêu thụ RAM, CPU nhàn rỗi và chu kỳ đánh thức UI/pin trên thiết bị người dùng dựa trên rà soát mã nguồn `v0.4.0` (2026-12-03), chuẩn bị triển khai ở đợt tiếp theo sau khi kiểm định CI và phát hành `v0.4.0`.

| Mã | Hạng mục tối ưu | Tệp mục tiêu dự kiến | Tiêu chí hoàn thành (DoD) |
| :--- | :--- | :--- | :--- |
| **`OPT-W54-01`** | **UI Call Timer Zero-Wakeup** | `client/lib/pages/call/call_page.dart`, `client/lib/widgets/call/active_call_return_bar.dart` | Hủy/tạm dừng `Timer.periodic(1s)` khi `appIsForegroundProvider == false`; tính lại thời lượng từ mốc `startedAt` khi quay lại foreground (`0` UI wake-up/giây khi tắt màn hình), kèm widget test xác minh. |
| **`OPT-W54-02`** | **Mobile SQLite Reader Pool & Tokio Threads** | `core-sdk/src/storage/factory.rs`, `core-sdk/src/api/runtime_bootstrap.rs` | Hạ mặc định `reader_pool_size` của `DeviceMemoryProfile::Mobile` từ `4` xuống `2` (trần page cache giảm từ `32 MiB` xuống `16 MiB`) và giới hạn worker thread Tokio của `core-sdk` trên Mobile ở `2` luồng, kèm unit test xác nhận. |
| **`OPT-W54-03`** | **Lightbox Image Decode Cap** | `client/lib/pages/chat/media_lightbox_page.dart` | Áp trần `cacheWidth` theo độ phân giải vật lý màn hình (`× 2–3` `devicePixelRatio`) cho `Image.file` để ngăn vọt RAM đột biến khi mở ảnh gốc `4K`–`8K`, vẫn giữ độ sắc nét khi zoom, kèm widget test. |
| **`OPT-W54-04`** | **Live Resource & Idle Battery Benchmark Gate** | `scripts/load-test/**`, `docs/05-quality-assurance/**` | Bổ sung script đo thực nghiệm RSS RAM, `% CPU Idle` và lưu lượng/timer nền thực tế cho `chat-gateway` + Client; đối chiếu đạt SLO trong `docs/01-discovery/vision-statement.md` (`Desktop Idle <= 120 MB`, `Mobile <= 90 MB`, `CPU Idle < 0.5%–1%`). |

