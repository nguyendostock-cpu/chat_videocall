# Sổ Quyết Định Kiến Trúc & Công Nghệ (`architecture-decision-record.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (5 OS)
- **Chặng**: Chặng 2–3 — Tech Stack, Kiến trúc, Contracts & Sprint Delta (GĐ1–GĐ4)
- **Vai trò sở hữu**: `agile-tech-lead`
- **Cập nhật lần cuối**: 2026-11-24
- **Tham chiếu liên quan**: [tech-stack-decision.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/tech-stack-decision.md), [coding-standards.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/coding-standards.md), [agile-state.md](file:///D:/Project/Idea/chat_videocall/docs/04-sprint-management/agile-state.md)

---

## Mục Lục ADRs

| Mã ADR | Tiêu đề Quyết định | Trạng thái | Quyết định/NFR liên kết |
| :--- | :--- | :---: | :--- |
| **`ADR-001`** | Modular Monolith Rust Backend (`tokio` + `axum` + `sqlx`) trên VPS Phân tầng 2 GB → 4 GB với Slow-Consumer Cap & Argon2id Semaphore | `ACCEPTED` | `A1`, `NFR-04`, `NFR-05`, `US-034`, `US-039`, `US-040` |
| **`ADR-002`** | Local-First SQLite (`rusqlite` WAL Single-Writer + Read-Only Pool), Custom Rust FTS5 Vietnamese Tokenizer (`đ/Đ → d`), iOS Private Sandbox & `DbConnectionFactory` Sẵn sàng Mã hóa GĐ4 *(tinh chỉnh thực thi mã hóa bởi `ADR-010`)* | `ACCEPTED` | `A2`, `G1-D4`, `NFR-01`, `US-008`, `US-015`, `US-021`, `US-032` |
| **`ADR-003`** | Giao thức Nhị phân Protobuf (`prost` + `zstd`) qua WSS Tách biệt Hoàn toàn với Kênh Tải Tệp HTTP/2 Streaming & Object Storage S3/R2 Presigned URL qua trait `ObjectStorage` (`rusty-s3`) | `ACCEPTED` | `A2`, `G1-D2`, `NFR-04`, `NFR-05`, `US-007`, `US-012`, `US-038` |
| **`ADR-004`** | Xác thực Ed25519 JWT Ngắn hạn (15m), Refresh Token Rotation & Bộ nhớ đệm `revoked_sessions` (`moka`, TTL 15m) Kiểm tra Đồng bộ Trên Cả WebSocket & HTTP REST | `ACCEPTED` | `G1-D3`, `NFR-05`, `US-001`, `US-002`, `US-003`, `US-042` |
| **`ADR-005`** | Mạng 1 VPS 1 IPv4 — L4 TLS SNI Multiplexing Cổng `TCP 443` bằng Nginx `1.30.7+` (`stream ssl_preread`), `coturn` (GĐ2) & `mediasoup` Rust Crate Không Node.js (GĐ3) | `ACCEPTED` | `A1`, `A3`, `NFR-04`, `US-018`, `US-025`, `US-037` |
| **`ADR-006`** | Kiến trúc Client 5 OS — Shared `core-sdk` Rust qua `flutter_rust_bridge` v2 (Control Plane), `flutter_riverpod` Duy nhất, `flutter_webrtc` Native Texture (Media Plane) & Native Swift/Kotlin Call Bridges | `ACCEPTED` | `A4`, `G1-D4`, `NFR-01`, `NFR-03`, `US-007`, `US-021`, `US-022`, `US-023` |
| **`ADR-007`** | Mô hình Dữ liệu Server Tách Bảng Bền Vững khỏi Bảng Phân vùng TTL theo Ngày (`DROP PARTITION < 50 ms`), Khóa Điều kiện `SYNC_GAP_EXPIRED`, `timeline_epoch` & Revocation Tombstone (90–180 ngày) | `ACCEPTED` | `A2`, `G1-D2`, `NFR-02`, `US-011`, `US-013`, `US-014`, `US-038`, `US-042` |
| **`ADR-008`** | Giám sát Siêu nhẹ Day-1 (`tracing` JSON Zero-PII + `metrics-exporter-prometheus` `/metrics` ≤ 80 MB RAM) & Nạp Cấu hình Động `SIGHUP` (`arc-swap`) + Admin CLI | `ACCEPTED` | `A1`, `NFR-05`, `US-036`, `US-041`, `US-042` |
| **`ADR-009`** | `chat-sfu-node` Pure-Rust Zero-Decryption UDP RTP/SRTP Router (sau trait `SfuMediaBackend`), Cầu nối Screen Share 5 OS & Phân tách Giới hạn HTTP Body `64 KiB / 26 MiB` | `ACCEPTED` | `G3-P2-D2`, `UI-D1`, `NFR-03`, `NFR-04`, `NFR-05`, `US-025`..`US-029`, `SEC-G2-M01`, `SEC-G2-M02` |
| **`ADR-010`** | GĐ4 `0` OpenSSL / `100%` Offline `Cargo.lock`, Pure-Rust Encrypting SQLite VFS Shim (`ChaCha20` + `HKDF` + `.keymeta`) & LAN Resumable Transfer, Safe-Rust E2EE (`X3DH`/`Double Ratchet`/`Sender Keys`/SFrame/iOS NSE Spool), `ClusterBroker`/`Singleflight`/`ShardRouter`/Geo-SFU `CLOSE_PRODUCER`, `quinn` QUIC/Smart Heartbeat, Đóng gói 5 OS & Đóng `SEC-G2-L01..L03` | `ACCEPTED` | `G3-P3-D2`, `A1`..`A4`, `NFR-01`..`NFR-05`, `US-030`..`US-033`, `US-043`..`US-045`, `SEC-G2-L01`..`L03`, `LOW-G3-P3-01` |

---

## `ADR-001`: Modular Monolith Rust Backend (`tokio` + `axum` + `sqlx`) trên VPS Phân tầng 2 GB → 4 GB

- **Trạng thái**: `ACCEPTED` (2026-11-21)
- **Bối cảnh (Context)**:
  Hệ thống cần phục vụ ≤ 2.000 kết nối WebSocket đồng thời (100–150 msg/s) + gọi 1-1 P2P/`coturn` trên **1 VPS 2 GB RAM / 2 vCPU** ở GĐ1–GĐ2 (Peak RSS toàn hệ thống ≤ 1.400 MB / 68,4%), mở rộng lên **1 VPS 4 GB RAM** ở GĐ3 khi bật SFU (Peak RSS ≤ 3.000 MB / 73,2%), và có đường nâng lên 100.000+ người dùng ở GĐ4 mà không viết lại lõi (`A1`). Bài học từ Discord cho thấy ngôn ngữ có Garbage Collector (Go/Java/Node.js) dễ tạo đỉnh độ trễ P99 và phình RAM khó lường dưới tải kết nối dài hạn.
- **Các phương án xem xét (Options)**:
  1. **Option A — Rust Modular Monolith (`tokio 1.53` + `axum 0.8` + `sqlx 0.9`)**: Chia rõ các crate/module nội bộ (`gateway`, `sync-engine`, `sfu-node`, `admin-cli`) giao tiếp qua trait bất đồng bộ; deploy thành 1 tiến trình chính trên VPS 2 GB và tách ngang ở GĐ4.
  2. **Option B — Go (`net/http` / `fiber`) hoặc Elixir/BEAM**: Dễ viết nhanh nhưng Go có GC latency spike + tiêu thụ RAM/WS cao hơn Rust; BEAM mạnh về actor nhưng tách rời ngôn ngữ với `core-sdk` Rust trên Client (mất lợi thế dùng chung crate `proto/` và logic đồng bộ).
  3. **Option C — Microservices tách nhỏ ngay từ GĐ1 (Auth, Chat, Sync, Media + Redis + Kafka)**: Đội nặng RAM nền (>1.5 GB ngay cả khi 0 user), không thể chạy trên VPS 2 GB.
- **Quyết định (Decision)**:
  Chọn **Option A — Rust Modular Monolith** (`tokio 1.53` + `axum 0.8.9` + `sqlx 0.9.1` với pool `max_connections = 20` trên VPS 2 GB / `25` trên VPS 4 GB) kết hợp 3 lớp bảo vệ RAM cứng:
  1. **Slow-Consumer Backpressure**: Hàng đợi gửi WS giới hạn cứng theo byte **`64–128 KB/conn`** + bộ đếm nguyên tử toàn cục **`GlobalWsSendBufferCap` ≤ 128 MB** (VPS 2 GB) / **≤ 256 MB** (VPS 4 GB); vi phạm → ngắt kết nối ngay.
  2. **Argon2id Concurrency Semaphore**: `Argon2id` (`m_cost=32 MB`, `t_cost=2`, `p_cost=1`) khóa cứng qua `tokio::sync::Semaphore` = **`2` luồng (64 MB)** trên VPS 2 GB và **`3–4` luồng** trên VPS 4 GB; quá tải → fail-fast `429`/`503`.
  3. **Trait-driven Modularity**: Tách các boundary `MessageBroker`, `ObjectStorage`, `SessionStore` bằng trait Rust để GĐ4 chỉ cần cắm thêm adapter NATS JetStream / Redis Streams mà giữ nguyên toàn bộ domain logic.
- **Hệ quả (Consequences)**:
  - *(Tích cực)* Peak RSS Rust Server ổn định ≤ 420 MB (VPS 2 GB), 0 GC spike, dùng chung 100% crate `proto/` giữa Server và `core-sdk`, tiết kiệm 40–50% chi phí hạ tầng GĐ1–GĐ2.
  - *(Đánh đổi)* Thời gian biên dịch Rust lâu hơn Go; đội ngũ bắt buộc tuân thủ kỷ luật zero-panic (`unwrap_used = "deny"`) và async non-blocking (`spawn_blocking` cho tác vụ CPU như Argon2id/zstd).

---

## `ADR-002`: Local-First SQLite (`rusqlite` WAL Single-Writer + Read-Only Pool), Custom Rust FTS5 Vietnamese Tokenizer & `DbConnectionFactory` Sẵn sàng SQLCipher

- **Trạng thái**: `ACCEPTED` (2026-11-21)
- **Bối cảnh (Context)**:
  Theo `A2`, SQLite trên máy người dùng là *Single Source of Truth* giúp Cold-Start ≤ 800/1.000 ms và tìm kiếm ngoại tuyến 100.000 tin nhắn tiếng Việt ≤ 30/60 ms (`NFR-01`). Có 3 cạm bẫy nghiêm trọng đã nhận diện ở Gate 1: (1) tranh chấp ghi đa luồng gây `SQLITE_BUSY` và phình `-wal`; (2) tokenizer mặc định `unicode61` của FTS5 không chuẩn hóa chữ **`đ/Đ → d`**; (3) iOS Notification Service Extension (NSE) ghi chung App Group SQLite WAL gây crash `0xdead10cc` & vượt trần Jetsam 24 MB (`BLK-02`). Ngoài ra, theo `G1-D4`, GĐ1–GĐ3 dùng SQLite chuẩn + OS Keychain, còn GĐ4 bật **SQLCipher** kèm *encrypt-in-place migration*.
- **Các phương án xem xét (Options)**:
  1. **Option A — `rusqlite 0.43` (Single-Writer OS Thread + `SqliteReadOnlyPool` nội bộ ~50 dòng safe Rust) + Custom Rust FTS5 Tokenizer `vi_norm` + `DbConnectionFactory`**: Mọi kết nối SQLite nằm độc quyền trong `core-sdk` tại private sandbox; bọc toàn bộ mở kết nối & PRAGMA qua 1 factory duy nhất (không phụ thuộc `r2d2`/`r2d2_sqlite` để tránh xung đột `links = "sqlite3"`).
  2. **Option B — Lưu thêm cột shadow `body_unaccented` riêng trong SQLite**: Không cần viết FTS5 C-FFI tokenizer nhưng làm phình ~40–50% dung lượng DB thiết bị với 100k tin nhắn và phức tạp đồng bộ khi sửa/thu hồi tin.
  3. **Option C — `sqlx` (SQLite) hoặc `drift` (Dart)**: `drift` vi phạm `A4` (Dart mở SQLite trực tiếp); `sqlx` không hỗ trợ thuận tiện việc đăng ký custom FTS5 C-FFI tokenizer và nâng cấp `bundled-sqlcipher`.
- **Quyết định (Decision)**:
  Chọn **Option A**:
  1. **Single-Writer + `SqliteReadOnlyPool` nội bộ**: Duy nhất 1 luồng OS ghi nhận lệnh qua bounded `mpsc` channel, mở `BEGIN IMMEDIATE`, gom lô 500–1.000 dòng/transaction, chạy định kỳ `PRAGMA wal_checkpoint(PASSIVE/TRUNCATE)` và `PRAGMA incremental_vacuum(200)`. UI đọc qua `SqliteReadOnlyPool` nội bộ trong `core-sdk/src/storage/reader.rs` (`tokio::sync::Semaphore` + `Mutex<Vec<rusqlite::Connection>>` + `spawn_blocking`, 2–4 kết nối khởi tạo trực tiếp qua `DbConnectionFactory` với `SQLITE_OPEN_READ_ONLY`, `PRAGMA query_only = ON`, `busy_timeout = 5000`). Loại bỏ hoàn toàn `r2d2`/`r2d2_sqlite` để tránh lỗi Cargo `links = "sqlite3"` và bảo đảm đồng bộ 100% khi bật SQLCipher ở GĐ4.
  2. **Custom Rust FTS5 Tokenizer (`vi_norm`)**: Cô lập trong duy nhất module `core-sdk/src/storage/fts_vi.rs` (`fts5_api` + `unicode-normalization`), khử dấu thanh/mũ và ánh xạ **`đ/Đ → d`** ngay trong luồng tokenize cho bảng **FTS5 External Content (`content='messages'`)**.
  3. **Khóa chính có `timeline_epoch`**: Bảng `messages` dùng định danh thứ tự `(conversation_id, timeline_epoch, seq_id)` (theo Guardrail #2 của `gate-1-critique.md`) để chống xung đột khóa sau `TIMELINE_EPOCH_RESET`.
  4. **Private Sandbox & `DbConnectionFactory` (`G1-D4`)**: Tuyệt đối chỉ mở SQLite trong private sandbox của Main App (cấm iOS NSE đụng SQLite WAL; GĐ4 dùng *append-only encrypted spool files* trong App Group). `DbConnectionFactory` tách biệt lớp mở DB sẵn móc `PRAGMA key` / `sqlcipher_export` dưới feature flag `encrypted-db` cho GĐ4.
- **Hệ quả (Consequences)**:
  - *(Tích cực)* 0 lỗi `SQLITE_BUSY`, 0 crash `0xdead10cc`, tìm kiếm tiếng Việt không dấu chuẩn xác 100% kể cả `đ/Đ`, không nhân đôi dung lượng đĩa, nâng cấp SQLCipher ở GĐ4 không phải sửa câu truy vấn nghiệp vụ.
  - *(Đánh đổi)* Module `fts_vi.rs` chứa ~120 dòng `unsafe` C-FFI — bắt buộc có kiểm thử fuzzing/unit test riêng cho chuỗi rỗng, UTF-8 đa byte, ký tự đặc biệt FTS5 và thu hồi bộ nhớ `xDelete`.

---

## `ADR-003`: Giao thức Nhị phân Protobuf (`prost` + `zstd`) Tách biệt Kênh Media HTTP/2 & Object Storage S3/R2 Presigned URL (`G1-D2`)

- **Trạng thái**: `ACCEPTED` (2026-11-21)
- **Bối cảnh (Context)**:
  Gửi tệp 25 MB qua cùng kênh WebSocket chat sẽ gây Head-of-Line Blocking và bị ngắt ngay bởi ngưỡng Slow-Consumer `64–128 KB/conn` (`HRK-03`). Đồng thời, theo quyết định **`G1-D2`** tại Gate 1, người dùng chốt tách lưu Ảnh/Tệp đính kèm lên **Object Storage tương thích S3 (Cloudflare R2 / MinIO ngoài) qua Presigned URL ngay từ GĐ1b** để giải phóng hoàn toàn ổ đĩa SSD và I/O cho VPS 2 GB, kèm trait sạch cho dev/test local.
- **Các phương án xem xét (Options)**:
  1. **Option A — Tách 2 Plane: Protobuf (`prost` + `zstd`) trên WSS (Control/Chat) + S3/R2 Presigned URL qua trait `ObjectStorage` (`rusty-s3` + `reqwest`) cho Media Plane**.
  2. **Option B — Dùng `aws-sdk-s3` chính thức của AWS**: Đầy đủ tính năng nhưng kéo >100 crate, tăng +15–25 MB binary và làm chậm CI đáng kể.
  3. **Option C — Truyền tệp 25 MB qua các khung chunk trên WebSocket**: Đơn giản 1 kết nối nhưng phá vỡ hoàn toàn giới hạn Slow-Consumer 64–128 KB/conn và tăng vọt độ trễ P99 tin nhắn văn bản.
- **Quyết định (Decision)**:
  Chọn **Option A**:
  1. **Chat & Signaling Plane**: Khung nhị phân `prost 0.14` (Protobuf v3) qua WSS/TLS 1.3, nén `zstd` mức 3 cho gói Delta ≥ 1 KB, kèm trường `protocol_version` khi bắt tay và gộp con trỏ đồng bộ phòng (`watermark` / danh sách phòng thay đổi thay vì bắn 200 request lẻ, theo Guardrail #1 của `gate-1-critique.md`).
  2. **Media Plane (`G1-D2`)**: Thiết kế trait `ObjectStorage` với 2 adapter:
     - `S3PresignedStorage` (`rusty-s3 0.5` + `reqwest 0.13` `rustls-tls`) cho Cloudflare R2 / MinIO / S3: Server kiểm tra RBAC, `revoked_sessions`, thực hiện **Atomic Quota Reservation** (≤ 100 MiB/ngày/user) ngay tại `POST /presign-upload` với trần ≤ 25 MiB/tệp, rồi cấp Presigned PUT URL (hạn ngắn 5 phút); Presigned GET URL chỉ ký các tham số ghi đè hợp chuẩn AWS SigV4 (`response-content-disposition`, `response-content-type`), còn `X-Content-Type-Options: nosniff` được áp qua Bucket/Domain Response Header Rule trên R2/MinIO (và trực tiếp trên HTTP stream của `LocalFsStorage`). Server gọi `HEAD` + `Range 0-8191` xác nhận Magic Bytes (`infer`) cho **cả tệp chính lẫn `thumbnail_object_key`** (≤ 512 KiB) trước khi cam kết tin nhắn media, kết hợp S3/R2 Lifecycle 14 ngày + tác vụ dọn object mồ côi sau 24 giờ.
     - `LocalFsStorage` (dev/test/tùy chọn self-host không S3): HTTP/2 Streaming I/O với buffer ≤ 64 KB/stream + Hard Media Budget ≤ 40–50% SSD + Early Eviction > 75% SSD.
  3. **Image Bomb Defense hai đầu**: Client kiểm tra header bằng `image::image_dimensions()` cho **cả ảnh gửi đi lẫn ảnh/thumbnail tải từ mạng về** — từ chối ngay mọi ảnh **`> 8192 × 8192 px`** và mọi thumbnail **`> 1024 × 1024 px`** trước khi cấp phát bitmap.
- **Hệ quả (Consequences)**:
  - *(Tích cực)* Tách tuyệt đối tải nặng 25 MB khỏi VPS 2 GB và kênh chat thời gian thực; giữ binary server gọn nhẹ không dính bloat của `aws-sdk-s3`; dễ dàng test local với MinIO hoặc `LocalFsStorage`.
  - *(Đánh đổi)* Luồng gửi tệp gồm 3 bước (Request Upload Ticket → Upload trực tiếp S3/R2 → Commit Media Message); cần xử lý idempotent cho bước Commit và tác vụ GC dọn object upload dở.

---

## `ADR-004`: Ed25519 JWT Ngắn hạn (15m), Refresh Token Rotation & Cache Thu Hồi Tức Thì `revoked_sessions` (`moka`)

- **Trạng thái**: `ACCEPTED` (2026-11-21)
- **Bối cảnh (Context)**:
  JWT stateless thuần có lỗ hổng cố hữu: sau khi thu hồi thiết bị (`US-002`), đổi mật khẩu (`US-003`) hoặc Admin chạy `kick_user` (`US-042`), Access Token vẫn còn hiệu lực tới 15 phút trên các HTTP REST API (tải tệp đính kèm, xem phòng, đổi mật khẩu — `MED-03`). Đồng thời VPS 2 GB không đủ dư dả để chạy riêng tiến trình Redis chỉ cho danh sách thu hồi phiên ở GĐ1–GĐ3.
- **Các phương án xem xét (Options)**:
  1. **Option A — Ed25519 JWT (`jsonwebtoken 11` khóa cứng `EdDSA`) + Rotating Refresh Token + `moka` In-Memory `revoked_sessions` (TTL 15m) trên CẢ WS & HTTP REST**.
  2. **Option B — PASETO v4.public (`pasetors`)**: Chống alg-confusion tự nhiên nhưng hệ sinh thái nhỏ hơn và vẫn cần bảng `revoked_sessions` tương tự để đóng cửa sổ 15 phút.
  3. **Option C — Session ID hoàn toàn stateful tra PostgreSQL trên mọi HTTP/WS request**: Tăng tải đọc PostgreSQL gấp nhiều lần, dễ cạn pool 20 kết nối trên VPS 2 GB.
- **Quyết định (Decision)**:
  Chọn **Option A**:
  1. Access Token (TTL **15 phút**, chứa `sub=user_id`, `did=device_id`, `sver=session_ver`) và Call Join Token (TTL **≤ 5 phút**) ký bằng **Ed25519** (`Algorithm::EdDSA` duy nhất; Clippy cấm `Validation::default()`).
  2. Refresh Token (TTL **30 ngày**, 32-byte CSPRNG, chỉ lưu hash SHA-256 trên DB) xoay vòng mỗi lần refresh gắn chặt `device_id`; phát hiện tái sử dụng token cũ → thu hồi toàn bộ chuỗi phiên thiết bị và trả `401 SESSION_COMPROMISED`.
  3. Bảng **`revoked_sessions`** dùng `moka::sync::Cache<(Uuid, u32), ()>` (`max_capacity = 50_000`, `time_to_live = 15 phút`, ~3–4 MB RAM), gắn thành Axum middleware bắt buộc cho **mọi HTTP REST endpoint có auth lẫn WS upgrade/session**, đồng thời đẩy `FORCE_LOGOUT` đóng WS trong ≤ 3 giây. Khi Server khởi động lại, nạp lại các phiên bị thu hồi trong 15 phút gần nhất từ bảng bền vững `revoked_device_events` để không mất trạng thái thu hồi qua restart!
- **Hệ quả (Consequences)**:
  - *(Tích cực)* Đóng kín 100% cửa sổ mù 15 phút trên cả HTTP và WebSocket với độ trễ kiểm tra O(1) (~100 ns), 0 query DB thêm trên đường nóng, không cần Redis ở GĐ1–GĐ3.
  - *(Đánh đổi)* Cần persist sự kiện thu hồi mới nhất (TTL 15m) xuống Postgres để khôi phục cache `moka` khi restart tiến trình; ở GĐ4 đa node, phát sự kiện revoke qua NATS/Redis Streams đồng bộ các node.

---

## `ADR-005`: L4 TLS SNI Multiplexing Cổng `TCP 443` bằng Nginx `1.30.7+`, `coturn` (GĐ2) & `mediasoup` Rust Crate (GĐ3)

- **Trạng thái**: `ACCEPTED` (2026-11-21)
- **Bối cảnh (Context)**:
  Trên 1 VPS 1 địa chỉ IPv4 công cộng, cả HTTPS/WSS (`chat.<domain>`) và `coturn` TURN-TLS vượt tường lửa doanh nghiệp (`turn.<domain>`) đều phải chạy trên cổng **`TCP 443`** (`MED-01`). Đồng thời ở GĐ3 (VPS 4 GB), SFU gọi nhóm 3–16 người cần tiêu thụ tối thiểu RAM và CPU.
- **Các phương án xem xét (Options)**:
  1. **Option A — Nginx `1.30.7+` (`ngx_stream_ssl_preread_module`) + `coturn 4.19.2+` + `mediasoup` Rust (`0.33.2`)**.
  2. **Option B — Caddy `2.10` + plugin `caddy-l4`**: Tự động gia hạn ACME nhưng cần biên dịch custom binary qua `xcaddy` mỗi lần cập nhật bảo mật và ngốn RAM Go runtime (~35–55 MB vs ~10–15 MB của Nginx).
  3. **Option C — `mediasoup` chạy trên Node.js hoặc `LiveKit` (Go)**: Tốn thêm 50–150 MB RAM runtime (Node/Go/Redis), làm hẹp khoảng đệm an toàn trên VPS 4 GB.
- **Quyết định (Decision)**:
  Chọn **Option A**:
  1. **Nginx `1.30.7+` (đã vá `CVE-2026-123640` & `CVE-2026-120967`)**: Lớp `stream` lắng nghe `0.0.0.0:443` với `ssl_preread on;` đọc SNI `chat.<domain>` chuyển tiếp nội bộ sang khối `http` TLS/HTTP2/WSS (`127.0.0.1:8443` kèm PROXY protocol bảo toàn IP thật của Client cho Rate Limiter `governor` & `limit_conn`) và `turn.<domain>` sang `coturn` TLS (`127.0.0.1:5349`).
  2. **`coturn 4.19.2+` (GĐ2+)**: Mở UDP/TCP `3478` + TLS loopback `5349`, bật ephemeral HMAC (`use-auth-secret`, TTL 12–24h), `max-bps=3000000`, `user-quota=4` và danh sách `denied-peer-ip` chặn tuyệt đối SSRF nội bộ.
  3. **`mediasoup 0.33.2` Rust crate (GĐ3+)**: Điều phối trực tiếp 1–2 C++ workers ngay trong tiến trình Rust (`sfu-node`), không cài Node.js; bật Opus DTX+FEC/RED, VP9 SVC + `transport-cc` + Viewport-aware `pause`/`resume`.
- **Hệ quả (Consequences)**:
  - *(Tích cực)* Giải quyết dứt điểm xung đột cổng 443 trên 1 IPv4 với ~15 MB RAM Proxy; loại bỏ hoàn toàn Node.js khi lên GĐ3 SFU; giữ IP thật của người dùng sạch sẽ qua PROXY protocol.
  - *(Đánh đổi)* Cần cấu hình `certbot` tự động gia hạn chứng chỉ định kỳ với deploy hook `systemctl reload nginx coturn`; khi bật SFU ở GĐ3 bắt buộc nâng VPS lên 4 GB theo `A1`.

---

## `ADR-006`: Shared `core-sdk` Rust + `flutter_rust_bridge` v2 + `flutter_riverpod` + `flutter_webrtc` & Native 5-OS Call Bridges

- **Trạng thái**: `ACCEPTED` (2026-11-21)
- **Bối cảnh (Context)**:
  Dự án nhắm đồng thời 5 hệ điều hành (Windows, macOS, Ubuntu/Debian Linux, Android, iOS) với ngân sách tài nguyên cực gắt (RAM Idle ≤ 120/90 MB, bộ cài ≤ 20–35 MB Mobile / ≤ 45 MB Desktop / ≤ 75 MB AppImage) và hàng loạt yêu cầu vòng đời OS khắt khe (iOS PushKit *"Unconditional Report-Then-Immediate-End"*, Android 14+ FGS & `canUseFullScreenIntent()`, Linux Wayland PipeWire + `xdg-activation`).
- **Các phương án xem xét (Options)**:
  1. **Option A — Shared `core-sdk` Rust (`flutter_rust_bridge 2.13` cho Control Plane) + Flutter `3.50` (`flutter_riverpod 3.x` duy nhất) + `flutter_webrtc 1.6` (Native Texture Media Plane) + Native Swift/Kotlin/Linux Bridges tự chủ**.
  2. **Option B — Viết 5 ứng dụng Native hoàn toàn riêng biệt (SwiftUI, Jetpack Compose, WinUI, GTK)**: Tốn gấp 4–5 lần nhân lực và phân mảnh UI/UX.
  3. **Option C — Electron / React Native**: Electron ngốn 300–800 MB RAM Desktop; React Native thiếu nhất quán trên Linux Ubuntu/Debian và vẫn cần cầu nối C++/Rust cho lõi đồng bộ.
- **Quyết định (Decision)**:
  Chọn **Option A** với ranh giới trách nhiệm bất khả xâm phạm:
  1. **`core-sdk` (Rust)**: Sở hữu 100% SQLite, Outbox, đồng bộ `seq_id`, WebSocket TLS 1.3, HTTP/2 Media Streaming, nén ảnh/chống Image Bomb, và máy trạng thái Signaling cuộc gọi.
  2. **`flutter_rust_bridge` v2 (`2.13.0`)**: Chỉ truyền Control Plane (lệnh gọi API, DTO nhẹ, `StreamSink` sự kiện/delta) — **nghiêm cấm** đẩy frame video thô hoặc buffer tệp 25 MB qua FFI.
  3. **Flutter + `flutter_riverpod` (`^3.4.3`)**: Duy nhất 1 thư viện State Management; UI là tầng phản chiếu thuần túy (Reactive View) gắn `StreamProvider.autoDispose` + `ref.select()`.
  4. **`flutter_webrtc` (`^1.6.3`)**: Xử lý Media Plane trực tiếp ở native C++/OS và vẽ lên màn hình bằng Native Texture (`RTCVideoRenderer`).
  5. **Native Bridges tự chủ**: Tự viết Native Swift (`PushKit`→`CallKit`), Native Kotlin (Android 14+ FGS/`ConnectionService`/`canUseFullScreenIntent()`), và Native Desktop helpers (Wayland `xdg-activation` + `org.freedesktop.Notifications`, macOS TCC preflight, Windows Per-Monitor DPI v2 manifest) thay vì phụ thuộc plugin cộng đồng dễ gãy.
- **Hệ quả (Consequences)**:
  - *(Tích cực)* Chia sẻ ~85–90% mã nguồn nghiệp vụ & UI trên 5 OS, đạt ngân sách RAM thấp hơn 3–6x Electron, kiểm soát 100% chính sách nghiêm ngặt của Apple/Google/Wayland.
  - *(Đánh đổi)* Pipeline CI phải chạy cross-compile check 5 OS ngay từ GĐ1a (`G1-D4`); đội dev cần hiểu rõ ranh giới FFI và giữ DTO gọn nhẹ.

---

## `ADR-007`: Tách Bảng Bền Vững khỏi Phân vùng TTL, Khóa `SYNC_GAP_EXPIRED`, `timeline_epoch` & Revocation Tombstone

- **Trạng thái**: `ACCEPTED` (2026-11-21)
- **Bối cảnh (Context)**:
  Mô hình Server TTL mặc định 14 ngày (`G1-D2`, chỉnh động 7–30 ngày) giải phóng chi phí lưu trữ server nhưng dễ gây 3 sự cố nghiêm trọng (`BLK-03`, `HRK-01`): (a) xóa nhầm `last_read_seq_id` và gây báo động giả `SYNC_GAP_EXPIRED` ở phòng im lặng; (b) khôi phục backup (`RPO ≤ 24h`) làm lùi `head_seq_id` gây tê liệt đồng bộ client; (c) tin nhắn bị thu hồi thành "bóng ma" trên thiết bị mở muộn sau TTL.
- **Các phương án xem xét (Options)**:
  1. **Option A — Kiến trúc 3 tầng bảng trên PostgreSQL 18**: (1) Bảng trạng thái bền vững (`conversations`, `conversation_members`, `user_blocks` — backup đầy đủ, không TTL); (2) Bảng `messages` phân vùng theo ngày (`PARTITION BY RANGE (created_at)`) xóa tức thì bằng `DROP TABLE messages_YYYY_MM_DD`; (3) Bảng `message_tombstones` & `audit_logs` lưu 90–180 ngày.
  2. **Option B — Xóa tin nhắn hết TTL bằng `DELETE FROM messages WHERE created_at < ...` trên 1 bảng phẳng**: Tạo lượng dead tuples khổng lồ, gây bão Autovacuum, khóa I/O và độ trễ spike trên VPS 2 GB.
- **Quyết định (Decision)**:
  Chọn **Option A**:
  1. Tách tuyệt đối `conversations (head_seq_id, min_retained_seq_id, timeline_epoch)` và `conversation_members (last_read_seq_id, role)` khỏi bảng phân vùng `messages_YYYY_MM_DD`. Đưa bảng `user_blocks` vào ngay thiết kế nền tảng `GĐ1b` theo `G1-D3`.
  2. Job TTL GC tạo trước phân vùng 3 ngày tới và `DROP TABLE` phân vùng quá hạn trong `< 50 ms`, cập nhật `min_retained_seq_id` nguyên tử.
  3. Khóa cứng điều kiện `SYNC_GAP_EXPIRED`: chỉ phát khi **`local_last_seq < head_seq_id` VÀ `local_last_seq + 1 < min_retained_seq_id`**.
  4. Quy trình Restore Backup bắt buộc tăng `timeline_epoch = timeline_epoch + 1`, khiến Server trả `TIMELINE_EPOCH_RESET (new_epoch, server_head_seq)` cho mọi Client lệch epoch hoặc `local_last_seq > server_head_seq`.
  5. Bảng `message_tombstones` (lưu 90–180 ngày) được đồng bộ kèm mỗi phiên reconnect để Client xóa sạch cả tin thu hồi lẫn chỉ mục FTS5.
- **Hệ quả (Consequences)**:
  - *(Tích cực)* Thu hồi đĩa tức thì < 50 ms không tạo bloat Postgres, 0 báo động giả, tự phục hồi sau thảm họa backup `RPO > 0`, xóa sạch tin thu hồi trên thiết bị offline lâu ngày.
  - *(Đánh đổi)* `agile-architect` phải thiết kế khóa chính/index phù hợp quy tắc PostgreSQL partitioned tables (khóa phân vùng nằm trong PK/unique index hoặc quản lý idempotency riêng) và viết script restore tăng `timeline_epoch` tự động kiểm thử hàng tuần.

---

## `ADR-008`: Giám sát Siêu nhẹ Day-1 (`tracing` JSON Zero-PII + `/metrics` ≤ 80 MB RAM) & Nạp Cấu hình Động `SIGHUP`

- **Trạng thái**: `ACCEPTED` (2026-11-21)
- **Bối cảnh (Context)**:
  Triển khai đầy đủ Go Prometheus Server + Alertmanager + Grafana ngay trên VPS 2 GB RAM sẽ ngốn 350–600 MB RAM và làm sập ngân sách Peak RSS (`BLK-01`). Tương tự, xây hệ thống Feature Flag phức tạp hoặc gửi Remote Client Telemetry sớm ở GĐ1 sẽ tạo thêm tải ghi không cần thiết.
- **Các phương án xem xét (Options)**:
  1. **Option A — Rust `tracing` JSON Zero-PII (xoay vòng `journald` ≤ 500 MB) + `metrics-exporter-prometheus` mở `/metrics` nội bộ (scrape ngoài hoặc VictoriaMetrics ≤ 64 MB) + `SIGHUP` (`arc-swap`) & Admin CLI**.
  2. **Option B — Cài stack Prometheus + Grafana + Loki trực tiếp trên VPS 2 GB**: Vi phạm trực tiếp ngân sách ≤ 80 MB RAM cho Observability trên VPS 2 GB.
- **Quyết định (Decision)**:
  Chọn **Option A**:
  1. Log xuất JSON chuẩn ra `stdout/stderr` bằng `tracing` + `tracing-subscriber` với Wrapper type `Redacted<T>` bảo đảm 0% PII/token/mật khẩu/nội dung tin nhắn/IP SDP lọt log.
  2. Endpoint `/metrics` chuẩn OpenMetrics (`metrics-exporter-prometheus 0.18.3`) chỉ lắng nghe trên địa chỉ nội bộ (`127.0.0.1:9091`), bị Nginx chặn cứng từ Internet (`403`/`404`). Hệ thống giám sát ngoài scrape qua WireGuard/mTLS (hoặc chạy VictoriaMetrics single-node giới hạn `-memory.allowedBytes=64MB`). Dời Remote Client Telemetry sang GĐ4 (`US-043`).
  3. Nạp lại cấu hình vận hành (TTL 7–30 ngày, rate limits, `ALLOW_PUBLIC_SIGNUP`, chế độ Drain) tức thì không downtime qua tín hiệu **`SIGHUP`** cập nhật `ArcSwap<RuntimeConfig>`, kết hợp `admin-cli` cục bộ (`kick_user`, `revoke_device`, `reset_password_token`, `stats`).
- **Hệ quả (Consequences)**:
  - *(Tích cực)* Toàn bộ tầng Observability & Ops giữ gọn ≤ 80 MB RAM trên VPS 2 GB, đảm bảo đầy đủ 4 nhóm metric (USE, RED, TTL GC/DB, WebRTC QoE) và cảnh báo Sev-1/Sev-2 ngay từ ngày đầu.
  - *(Đánh đổi)* Biểu đồ dashboard lịch sử dài hạn đặt ở máy chủ giám sát tách biệt hoặc máy quản trị viên (scrape ngoài) thay vì xem trực tiếp trên VPS chat.

---

## `ADR-009`: `chat-sfu-node` Pure-Rust Zero-Decryption UDP RTP/SRTP Router (sau trait `SfuMediaBackend`), Cầu nối Screen Share 5 OS & Phân tách Giới hạn HTTP Body `64 KiB / 26 MiB`

- **Trạng thái**: `ACCEPTED` (2026-11-23 — Mở khóa có kiểm soát GĐ3 theo `G3-P2-D2`; cập nhật & tinh chỉnh thực thi GĐ3 cho `ADR-005` §3 và `ADR-006` §4)
- **Truy vết & Liên kết**: `G3-P2-D2`, `UI-D1`, `US-025`, `US-026`, `US-027`, `US-028`, `US-029`, `SEC-G2-M01`, `SEC-G2-M02`, `NFR-03`, `NFR-04`, `NFR-05`
- **Bối cảnh (Context)**:
  Theo quyết định **`G3-P2-D2`**, Giai đoạn 3 kích hoạt gọi nhóm **3–16 người qua SFU**, nâng cấp **Make-Before-Break** từ 1-1 P2P sang SFU, **VP9/AV1 SVC & Viewport-Aware Subscription**, **chia sẻ màn hình trên 5 hệ điều hành**, **Platform-Adaptive UI (`UI-D1`)**, và đóng hai phát hiện AppSec mức Medium **`SEC-G2-M01`..`SEC-G2-M02`** trên ngân sách **1 VPS 4 GB RAM / 2–4 vCPU (`Peak RSS <= 3.000 MB / 73,2%`)**. Đồng thời `G3-P2-D2` khóa chặt yêu cầu giữ **`0` thay đổi** trên `proto/v1/*.proto`, `server/migrations/*.sql`, và `client/pubspec.yaml`.

  Kiểm chứng thực nghiệm trên toolchain đa nền tảng và cây phụ thuộc chỉ ra ba ràng buộc thực tế khiến việc kéo trực tiếp crate `mediasoup` (`mediasoup-sys` C++) vào `[workspace.dependencies]` mặc định (như phác thảo ban đầu ở `ADR-005`) không khả thi trong Wave thực thi:
  1. **Vi phạm chính sách cấm OpenSSL (`tech-stack-decision.md` §4.1)**: `mediasoup-sys` kéo `openssl`/`openssl-sys` hoặc buộc biên dịch OpenSSL/libuv C++20, vi phạm trực tiếp quy tắc cấm `openssl` và `openssl-sys` do `scripts/check-dependency-policy.{ps1,sh}` khóa cứng (ngoại lệ duy nhất `bundled-sqlcipher-vendored-openssl` chỉ áp dụng cho `rusqlite` ở GĐ4).
  2. **Rào cản biên dịch chéo Windows MSVC & 5 OS**: Host Windows MSVC (`scripts/ci-cross-compile-5os.ps1`) và các runner CI 5 OS chuẩn không đòi hỏi cài đặt sẵn `C++20` compiler, `Meson`, `Ninja`, `Python` build harness hay header `OpenSSL` chỉ để biên dịch/kiểm thử `cargo check`, `cargo clippy` và `cargo test --workspace`.
  3. **Mở rộng bề mặt 5 OS & AppSec GĐ2→GĐ3**: Screen Share 5 OS đòi hỏi chuẩn hóa cầu nối native + multi-stream GPU `Texture(textureId)` mà không kéo thêm package Flutter nào vào `client/pubspec.yaml`; đồng thời phải tách rạch ròi `DefaultBodyLimit` trong `server/gateway/src/app/router.rs` (`SEC-G2-M01`) và kiểm tra tư cách thành viên `conversation_members` trên `POST /api/v1/reports` (`SEC-G2-M02`).

- **Các phương án xem xét (Options)**:
  1. **Option A — `chat-sfu-node` Pure-Rust Zero-Decryption UDP RTP/SRTP Router (`SfuRouterBackend` sau trait `SfuMediaBackend`) + Cầu nối `chat.videocall/screen_share` 5 OS + Route-Scoped Body Limit `64 KiB / 26 MiB`**: 100% Safe Rust, `0` OpenSSL, `0` crate ngoài mới ngoài `[workspace.dependencies]`, giữ `SfuMediaBackend` sẵn sàng cắm adapter IPC `mediasoup-worker` C++ cho Linux bare-metal khi cần.
  2. **Option B — Kéo trực tiếp `mediasoup` (`mediasoup-sys` C++) vào `Cargo.toml` workspace mặc định**: Vi phạm chính sách cấm `openssl`/`openssl-sys` (§4.1), làm gãy biên dịch trên Windows MSVC và runner CI không có `C++20`/`Meson`/`OpenSSL`, tăng chi phí bảo trì ABI C++.
  3. **Option C — Triển khai `LiveKit` (Go) hoặc `mediasoup` Node.js làm tiến trình ngoài**: Đã bị loại từ `ADR-005` do tiêu tốn thêm 50–150 MB RAM runtime + phụ thuộc Go/Node/Redis trên VPS 4 GB (`<= 3.000 MB`).

- **Quyết định (Decision)**:
  Chọn **Option A** với 4 trụ cột kiến trúc bắt buộc trên toàn Wave 0B–Wave 4 (GĐ3):

  1. **Khởi tạo crate workspace mới `server/sfu-node` (`chat-sfu-node`) 100% Safe Rust & Khớp 100% Wire Contract**:
     - Thêm thành viên `"server/sfu-node"` vào root `Cargo.toml` (`[workspace] members` + `[profile.release.package.chat-sfu-node] opt-level = 3`), bật **`#![forbid(unsafe_code)]`**, kế thừa nghiêm ngặt `[workspace.lints]` (`unwrap_used = "deny"`, `expect_used = "deny"`, `panic = "deny"`, `cognitive_complexity <= 15`, `too_many_lines <= 60`), giữ **`<= 400` dòng/tệp production**, `100% LF`, tách riêng tệp unit/integration tests.
     - **`0` OpenSSL & `0` crate ngoài mới**: Chỉ sử dụng các crate đã khóa sẵn trong `[workspace.dependencies]` của `Cargo.toml` (`tokio`, `async-trait`, `bytes`, `serde`, `serde_json`, `uuid`, `thiserror`, `tracing`, `metrics`, `jsonwebtoken`, `chat-common`, `chat-proto`, v.v.).
     - **`0` thay đổi hợp đồng đóng băng**: Không sửa `proto/v1/*.proto`, `server/migrations/*.sql`, hay `client/pubspec.yaml`.
     - **Khớp 100% hợp đồng báo hiệu `proto/v1/signaling.proto` & `proto/v1/wire.proto` (fields `62..67`)**:
       - `CallInviteThirdParty` (62) → tạo phòng SFU và phát `CallUpgradeToSfu` (63) kèm `room_id`, `sfu_signaling_endpoint`, `call_join_token` (Ed25519 JWT `CallJoinTokenClaims` trong `server/common/src/security.rs`, TTL `<= 300s` = 5 phút, mang `can_publish` và `can_screen_share`), `participant_user_ids` để thực thi Make-Before-Break (`US-026`) giữ cuộc gọi P2P gốc nếu lời mời bị từ chối/timeout `45s` hoặc nâng cấp lỗi.
       - `SfuControlRequest` (64) & `SfuControlResponse` (65): xử lý đầy đủ 9 action (`JOIN`, `CREATE_TRANSPORT`, `CONNECT_TRANSPORT`, `PRODUCE`, `CONSUME`, `PAUSE_CONSUMER`, `RESUME_CONSUMER`, `SET_LAYERS`, `LEAVE`) qua `json_params`/`json_result`.
       - `SfuEvent` (66): phát đủ 7 loại sự kiện (`MEDIA_READY`, `PEER_JOINED`, `PEER_LEFT`, `NEW_PRODUCER`, `PRODUCER_CLOSED`, `ACTIVE_SPEAKERS`, `PEER_KICKED`).
       - `ReconnectMedia` (67): phát kèm `jitter_ms` & `reason` (`SFU_WORKER_RESTART`, `SERVER_DRAINING`) khi worker SFU khởi động lại để client thương lượng lại trong **`<= 5s`** mà không đóng cửa sổ cuộc gọi.

  2. **Kiến trúc Trait `SfuMediaBackend` & Bộ định tuyến `SfuRouterBackend` (Zero-Decryption UDP RTP/SRTP)**:
     - Đóng gói toàn bộ tầng media SFU sau trait bất đồng bộ **`SfuMediaBackend`**; cài đặt mặc định của GĐ3 là **`SfuRouterBackend`** và giữ nguyên ranh giới trait sạch sẵn sàng gắn **adapter IPC `mediasoup-worker` C++ cho Linux bare-metal** khi có nhu cầu triển khai hạ tầng chuyên biệt.
     - **UDP Socket thật & Zero-Decryption Forwarding**:
       - `SfuRouterBackend` mở `tokio::net::UdpSocket` thật trên dải cổng cấu hình **`40000..=49999`** (hoặc ephemeral port `:0` trong môi trường kiểm thử tự động).
       - Chỉ phân tích **RTP fixed header 12-byte (RFC 3550)**, phần mở rộng **Audio-Level header extension (RFC 8285 / RFC 6464)** để bầu chọn **top-4 `ACTIVE_SPEAKERS`**, và **Simulcast/SVC descriptor** (`spatial` `0..=2`, `temporal` `0..=2`).
       - Định tuyến nguyên vẹn payload **SRTP với `0%` giải mã nội dung media** trên SFU — bảo toàn tính riêng tư đường truyền và **sẵn sàng trực tiếp cho SFrame E2EE ở GĐ4 (`US-033`)**.
     - **Điều khiển lớp SVC, Sức chứa & Dọn dẹp**:
       - Thực thi trực tiếp `PAUSE_CONSUMER`, `RESUME_CONSUMER`, và `SET_LAYERS` (`spatial 0..=2`, `temporal 0..=2`) độc lập cho từng consumer/BWE (người mạng yếu nhận lớp thấp hoặc Audio-first mà không kéo tụt chất lượng của các thành viên còn lại).
       - Áp giới hạn cứng mặc định cho cấu hình VPS 4 GB: **`MAX_ROOMS = 10`** và **`MAX_PEERS_PER_ROOM = 16`**; từ chối thành viên thứ 17 (hoặc phòng vượt ngưỡng) bằng mã lỗi ổn định `ErrorCode::RoomCapacityReached` (`ROOM_CAPACITY_REACHED`).
       - **Kick Mid-Call**: Khi thành viên bị `ADMIN`/`OWNER` xóa khỏi phòng chat giữa cuộc họp, ngắt transport SFU trong **`< 3s`**, phát `SfuEvent(PEER_KICKED)` và chặn mọi nỗ lực reconnect.
       - **Auto-Cleanup & Restart Recovery**: Tự động đóng và thu hồi tài nguyên phòng SFU còn **`<= 1` người sau `60s`**; phát `ReconnectMedia` khi worker restart để khôi phục phiên trong **`<= 5s`**.

  3. **Cầu nối Screen Share 5 OS (`chat.videocall/screen_share`), Multi-Stream GPU `Texture(textureId)` & `UI-D1` (`0` Package Flutter Mới)**:
     - **Không thêm bất kỳ package Flutter/Dart nào vào `client/pubspec.yaml`**: Toàn bộ điều khiển media & chia sẻ màn hình 5 OS đi qua cầu nối native tự chủ dưới `client/lib/shared/platform/` và `client/{windows,macos,linux,android,ios}/`.
     - Chuẩn hóa cặp kênh Flutter **`MethodChannel('chat.videocall/screen_share')`** + **`EventChannel('chat.videocall/screen_share_events')`** với các phương thức bắt buộc đồng nhất trên 5 OS:
       - `preflightPermission`, `requestPermission`, `openSystemSettings`, `listSources`, `startScreenShare`, `stopScreenShare`, và sự kiện đẩy về Dart `screen_share_stopped` (khi người dùng dừng từ OS/Control Center hoặc cửa sổ đang chia sẻ bị đóng đột ngột, tự thu hồi stage mà không làm rớt cuộc gọi).
     - Chuẩn hóa **Multi-Stream GPU `Texture(textureId)`** (hỗ trợ đồng thời camera cục bộ + lưới nhiều remote video tiles + stage chia sẻ màn hình sắc nét `contentHint="detail"` `5–15 fps` ở `200–800 kbps`, giữ kẹp biên kích thước texture `1..=4096` theo `SEC-G2-L03` và giải phóng `disposeRendererTexture` khi đóng tile):
       - **Windows**: Windows Graphics Capture (WGC) + **Per-Monitor DPI Awareness v2** (`client/windows/runner/runner.exe.manifest` bật `PerMonitorV2`), trả kèm nhãn tỷ lệ DPI % cho từng màn hình/cửa sổ trong `listSources` để chống cắt góc/lệch tọa độ khi mixed DPI (`100%` / `150%`).
       - **macOS**: Tiền kiểm quyền Screen Recording TCC qua **`CGPreflightScreenCaptureAccess()`** (tránh phát nền desktop trống); nếu chưa cấp quyền thì hướng dẫn mở System Settings (`Privacy_ScreenCapture`) kèm nút *"Khởi động lại ứng dụng để áp dụng"*, capture qua ScreenCaptureKit / CoreGraphics (`CVPixelBuffer` GPU texture).
       - **Linux (Ubuntu/Debian)**: Gọi bất đồng bộ qua **GIO `GDBus`** giao tiếp **`org.freedesktop.portal.ScreenCast`** (Wayland PipeWire Portal — không chặn UI thread, xử lý Cancel mượt, báo lỗi rõ gói cần cài khi thiếu `xdg-desktop-portal`/PipeWire) + **X11 fallback** khi không chạy Wayland; tuân thủ tuyệt đối §4.1 **không bundle `libpipewire`/`libspa`/`xdg-desktop-portal`** vào `.AppImage`/`.deb`.
       - **Android 14+ (API 34/35)**: Khai báo dịch vụ nền với `foregroundServiceType` hỗ trợ `mediaProjection` trong `AndroidManifest.xml` và tuân thủ tuyệt đối trình tự bắt buộc của Android 14+: **xin user consent qua `MediaProjectionManager.createScreenCaptureIntent()` (`RESULT_OK`) → gọi `startForeground(..., FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION)` → mới nhận `MediaProjection`**, ghi nhận `0 SecurityException`.
       - **iOS**: Tích hợp **ReplayKit** (`RPScreenRecorder` / Broadcast Extension bridge) đổ khung hình qua `CVPixelBuffer` GPU texture; bảo toàn tuyệt đối nguyên tắc không mở ghi chung SQLite WAL của Main App (`ADR-002`).
     - **Platform-Adaptive UI (`UI-D1`)**: Tầng trình bày dùng thuần **`flutter/material.dart`** + **`flutter/cupertino.dart`** `.adaptive` (`Switch.adaptive`, `CircularProgressIndicator.adaptive`, `AlertDialog.adaptive`, bố cục Desktop `>= 720px` 2–3 cột Master-Detail + phím tắt/hover/context menu), giữ `flutter_riverpod` duy nhất.

  4. **Hardening Bảo mật AppSec GĐ2 → GĐ3 (`SEC-G2-M01` & `SEC-G2-M02`)**:
     - **`SEC-G2-M01` (`CWE-770` — Tách Giới hạn HTTP Body `64 KiB / 26 MiB`)**:
       Cập nhật `server/gateway/src/app/router.rs` (hiện đang gắn `DefaultBodyLimit::max(26 MiB)` chung toàn router) để phân tách rõ:
       - **`64 KiB` (`64 * 1024` bytes)** mặc định cho toàn bộ JSON REST API (`/api/v1/*`: auth, devices, users, blocks, invites, conversations, calls, reports, media metadata).
       - **`26 MiB` (`26 * 1024 * 1024` bytes)** chỉ áp dụng riêng cho tuyến tải tệp dự phòng **`PUT /api/v1/media/{media_id}/upload-stream`** (`LocalFsStorage` 25 MiB + framing). Đồng bộ cấu hình `client_max_body_size` tương ứng trên Nginx (`deploy/nginx/nginx.conf` & `nginx.docker.conf`: `64k` cho `/api/` chung và `26m` riêng cho `upload-stream`).
     - **`SEC-G2-M02` (`CWE-863` — Khóa Kiểm tra Thành viên `conversation_members` trên `POST /api/v1/reports`)**:
       Khi `POST /api/v1/reports` đính kèm `conversation_id` và/hoặc `message_id`, tầng repository (`server/gateway/src/modules/reports/`) bắt buộc xác minh `reporter_id` có bản ghi thành viên hợp lệ trong **`conversation_members`** của hội thoại tương ứng (và khi có cả `message_id` thì kiểm chứng tin nhắn nằm đúng trong `conversation_id` đó nếu còn trong cửa sổ TTL; nếu chỉ truyền `message_id` thì đối chiếu qua `messages JOIN conversation_members`), trả lỗi đồng nhất (`403 FORBIDDEN` hoặc `404 NOT_FOUND`) để chống dò UUID phòng trước khi chèn `abuse_reports`.

- **Hệ quả (Consequences)**:
  - *(Tích cực)* Toàn bộ Rust workspace duy trì **100% Safe Rust (`#![forbid(unsafe_code)]`, trừ `fts_vi.rs`)**, **`0` OpenSSL**, **`0` crate Rust hay package Flutter mới**, biên dịch mượt trên Windows MSVC và cả 5 OS, vận hành gọn trong ngân sách **VPS 4 GB RAM (`Peak RSS <= 3.000 MB`, `SFU <= 650 MB`)**, định tuyến SRTP không giải mã sẵn sàng SFrame E2EE GĐ4, và đóng dứt điểm `SEC-G2-M01` + `SEC-G2-M02`.
  - *(Đánh đổi)* `SfuRouterBackend` chuyển tiếp UDP RTP/SRTP dựa trên header/extension metadata mà không chạy vòng lập trình mã hóa/giải mã WebRTC C++ trên server; các kịch bản sản xuất Linux chuyên sâu cần RTCP/GCC C++ của `mediasoup` sẽ cắm adapter IPC `mediasoup-worker` qua trait `SfuMediaBackend` mà không thay đổi kiến trúc gateway hay giao thức client. Tương tự, việc giữ `0` plugin Flutter mới đòi hỏi bảo trì parity cho kênh `chat.videocall/screen_share` trên đủ 5 thư mục native của `client/`.

---

## `ADR-010`: Kiến Trúc GĐ4 — `0` OpenSSL / `100%` Offline `Cargo.lock`, Pure-Rust Encrypting SQLite VFS Shim, Safe-Rust E2EE/SFrame/iOS NSE Spool, Mở Rộng Cụm `100k+`, `quinn` QUIC, Đóng Gói 5 OS & Đóng Nợ `SEC-G2-L01..L03`

- **Trạng thái**: `ACCEPTED` (2026-11-24 — Mở khóa có kiểm soát GĐ4 theo `G3-P3-D2`; thay thế phần kích hoạt `bundled-sqlcipher-vendored-openssl` trong `ADR-002` §4 và mở rộng `ADR-001`, `ADR-003`, `ADR-004`, `ADR-008`, `ADR-009` cho quy mô Cluster 100k+, E2EE & Phát hành 5 OS)
- **Truy vết & Liên kết**: `G3-P3-D2`, `A1`..`A4`, `NFR-01`..`NFR-05`, `US-030`, `US-031`, `US-032`, `US-033`, `US-043`, `US-044`, `US-045`, `SEC-G2-L01`, `SEC-G2-L02`, `SEC-G2-L03`, `LOW-G3-P3-01`
- **Bối cảnh (Context)**:
  Theo quyết định **`G3-P3-D2`** (khởi động Giai đoạn 4 từ `main @ 9f6ab6a`, `7 US / 53 SP`), hệ thống cần hoàn thiện đồng thời 6 năng lực cấp Production: (1) Đóng gói chuẩn & ký số 5 hệ điều hành kèm dọn đệm khi ổ đĩa `< 50 MB` (`US-030`, `US-031`); (2) Mã hóa toàn bộ CSDL SQLite cục bộ, Encrypt-in-Place migration từ DB GĐ1–GĐ3 và truyền/nhập lịch sử mã hóa vượt TTL qua LAN QR / Backup (`US-032`); (3) E2EE Chat (`X3DH` + `Double Ratchet` + `Sender Keys`), SFrame cho SFU và giải mã thông báo đẩy iOS NSE không chạm SQLite WAL (`US-033`); (4) Nhân bản Stateless Gateway `100k+` người dùng, Request Coalescing `500 -> 1` và Remote Client Telemetry ẩn danh (`US-043`); (5) Sharding theo `conversation_id`, Read Replicas, WAL Archiving `RPO <= 15m` và Geo-SFU/TURN Failover `<= 30s` (`US-044`); (6) Truyền tải QUIC + Fallback WSS `<= 2.000 ms` + Smart Heartbeat tự học NAT (`US-045`); đồng thời đóng triệt để `CLOSE_PRODUCER` (`LOW-G3-P3-01`) và nợ bảo mật `SEC-G2-L01..L03`.

  Tuy nhiên, phương án dự kiến ban đầu từ Chặng 2 (`bundled-sqlcipher-vendored-openssl` trong `ADR-002` §4 và kéo thêm crate ngoài như `libsignal`/`async-nats`/`redis`) đụng trực diện 3 rào cản kỹ thuật và chuỗi cung ứng ở môi trường thực thi đa nền tảng:
  1. **Xung đột tuyệt đối với chính sách `0` OpenSSL & Biên dịch chéo 5 OS**: `bundled-sqlcipher-vendored-openssl` kéo toàn bộ bộ biên dịch C/Perl OpenSSL vào `core-sdk`, vi phạm lệnh cấm `openssl`/`openssl-sys` của `scripts/check-dependency-policy.{ps1,sh}`, phình kích thước binary Mobile/Desktop và dễ gãy biên dịch chéo Windows MSVC / Android NDK / iOS / Linux AppImage.
  2. **Ràng buộc `100%` Offline `Cargo.lock` & `0` sửa `client/pubspec.yaml`**: Toàn bộ cây phụ thuộc đã có sẵn đầy đủ các nguyên thủy mật mã & truyền tải chuẩn công nghiệp trong `Cargo.lock` (`ring 0.17.14`, `chacha20 0.10.2`, `hkdf 0.13.0`, `curve25519-dalek 5.0.0`, `ed25519-dalek 3.0.0`, `argon2 0.6.0`, `quinn 0.11.12`, `zeroize 1.9.2`, `rand 0.10.4`), cho phép dựng trọn vẹn GĐ4 với **`0` crate ngoài mới tải từ Internet** và **`0` package Flutter mới**.
  3. **Bảo toàn tuyệt đối kiến trúc Local-First (`NFR-01`)**: Cơ chế mã hóa SQLite bắt buộc giữ nguyên chế độ `WAL`, `SqliteReadOnlyPool` (2–4 reader), custom tokenizer `FTS5` `vi_norm` (`đ/Đ -> d`, `P95 <= 30 ms` Desktop / `<= 60 ms` Mobile ở 100k tin) và không phá vỡ tính cô lập Private Sandbox trên iOS (`0` `0xdead10cc`).

- **Các phương án xem xét (Options)**:
  1. **Option A — `0` OpenSSL Vĩnh Viễn + `100%` Offline `Cargo.lock` (`ring`/`chacha20`/`hkdf`/`curve25519-dalek`/`ed25519-dalek`/`argon2`/`quinn`/`zeroize`/`rand`) + Pure-Rust Encrypting SQLite VFS Shim (`encrypted_vfs.rs` `<= 320` dòng) + Safe-Rust E2EE/SFrame/iOS NSE Spool + `ClusterBroker` TCP Pub/Sub / `Singleflight` / `ShardRouter` / Geo-SFU `CLOSE_PRODUCER`**: Kiểm soát 100% bề mặt mật mã & bộ nhớ bằng Rust thuần, `0` OpenSSL, `0` tải crate mới, biên dịch mượt trên 5 OS, đáp ứng trọn vẹn `US-030`..`US-033`, `US-043`..`US-045` & `SEC-G2-L01..L03`.
  2. **Option B — Kích hoạt `rusqlite` `bundled-sqlcipher-vendored-openssl` + Kéo thêm `libsignal-protocol`, `async-nats`, `redis`, `age`**: Kéo OpenSSL C vào `core-sdk` (phá vỡ chính sách `0` OpenSSL và phình binary > ngân sách Mobile/Desktop), phá vỡ nguyên tắc `100%` offline `Cargo.lock` và bắt buộc dựng thêm tiến trình môi giới ngoài trong mọi bài kiểm thử cụm.
  3. **Option C — Chỉ mã hóa từng cột `body_text` ở tầng ứng dụng (không mã hóa page SQLite) và giữ nguyên Single-Node WSS**: Không bảo vệ metadata bảng/chỉ mục `FTS5` trên đĩa khi bị sao chép file `.db` (không đạt `US-032` AC#1) và không đáp ứng mục tiêu mở rộng `100k+` / `QUIC` (`US-043`..`US-045`).

- **Quyết định (Decision)**:
  Chọn **Option A** với 6 trụ cột kỹ thuật bắt buộc xuyên suốt GĐ4 (`WP-32` → `WP-43`):

  1. **Chính Sách `0` OpenSSL Vĩnh Viễn, `100%` Offline `Cargo.lock` & Khóa Hợp Đồng Tại `WP-32`**:
     - **Cấm tuyệt đối `openssl`, `openssl-sys`, `native-tls` và `bundled-sqlcipher-vendored-openssl`** xuyên suốt mọi giai đoạn GĐ1–GĐ4; **giữ `0` thay đổi trên `client/pubspec.yaml` và `client/pubspec.lock`**.
     - **Chỉ khai báo vào `[workspace.dependencies]` tại `WP-32` các crate đã có sẵn chính xác phiên bản trong `Cargo.lock`** (không tải thêm bất kỳ crate ngoài nào):
       - `ring = "0.17.14"` (AEAD `ring::aead::CHACHA20_POLY1305` cho `.keymeta`, backup/LAN chunks, E2EE Double Ratchet / Sender Keys / SFrame, iOS NSE spool và `admin-cli backup-seal/open`; CSPRNG `SystemRandom`; backend TLS 1.3 cho `rustls`/`quinn`).
       - `chacha20 = "0.10.2"` (mã hóa dòng theo trang `4096` byte trong `encrypted_vfs.rs`).
       - `hkdf = "0.13.0"` (kết hợp `sha2 = "0.11.1"` / `hmac = "0.13.0"` cho `HKDF-SHA256` dẫn xuất khóa trang VFS, X3DH, Double Ratchet, Sender Keys, SFrame, LAN session key).
       - `curve25519-dalek = "5.0.0"` (`X25519` Montgomery DH cho X3DH, Double Ratchet DH step và ghép đôi QR LAN Transfer).
       - `ed25519-dalek = "3.0.0"` (Identity Key, ký Signed PreKey, EdDSA JWT).
       - `argon2 = "0.6.0"` (`Argon2id` KDF cho mật khẩu khôi phục Backup cục bộ & băm mật khẩu người dùng).
       - `quinn = "0.11.12"` (cùng `quinn-proto 0.11.19` + `quinn-udp 0.5.16` + `rustls 0.23.46` ring provider cho truyền tải QUIC ở `core-sdk` & `chat-gateway`).
       - `zeroize = "1.9.2"` (xóa trắng tự động khóa DEK, ratchet state, prekey secret, passphrase ngay khi drop).
       - `rand = "0.10.4"` (CSPRNG `OsRng` thống nhất cho mọi thao tác sinh khóa/nonce/salt).
     - Sau mốc `WP-32`, khóa cứng `proto/v1/*.proto`, `server/migrations/*.sql`, `Cargo.toml`, `Cargo.lock`, `client/pubspec.yaml` cho toàn bộ Wave 1..Wave 4. Duy trì trần cứng **`<= 400` dòng/tệp** toàn kho (kể cả prod, test, script), `100% LF` (`CR = 0`), và `#![forbid(unsafe_code)]` trên toàn bộ crate `server/*` cũng như mọi module không-FFI của `core-sdk`.

  2. **`US-032` — Pure-Rust Encrypting SQLite VFS Shim (`encrypted_vfs.rs`), Encrypt-in-Place & LAN Resumable Transfer**:
     - **Pure-Rust Encrypting VFS Shim (`core-sdk/src/storage/encrypted_vfs.rs`, giới hạn cứng `<= 320` dòng)**:
       - Giữ nguyên `rusqlite = "0.43.0"` với `features = ["bundled", "modern_sqlite", "limits"]` (`libsqlite3-sys 0.40.0`, `0` OpenSSL).
       - Đăng ký VFS tùy biến bọc trên OS VFS mặc định (`sqlite3_vfs_find(NULL)` → `sqlite3_vfs_register`) để chặn trong suốt các lời gọi I/O ở mức trang **`4096` byte**: mã hóa toàn bộ **`MAIN_DB`** (`SQLITE_OPEN_MAIN_DB`), **payload `4096` byte của từng khung `-wal`** (`SQLITE_OPEN_WAL` — bảo toàn cấu trúc header WAL 32 byte & header khung 24 byte để SQLite WAL recovery/checksum vận hành nguyên vẹn) và **rollback journal** (`SQLITE_OPEN_MAIN_JOURNAL`).
       - Dùng **`ChaCha20` (`chacha20 0.10.2`)** kết hợp **`HKDF-SHA256` (`hkdf 0.13.0`)** dẫn xuất `(page_key, page_nonce)` tách biệt theo `(db_salt, file_domain, page_no/frame_no)` từ khóa chủ 256-bit lưu trong OS Keychain/Keystore (`SecretStore`).
       - Duy trì tệp sidecar **`.keymeta`** lưu phiên bản định dạng VFS, `page_size = 4096`, `db_salt` và bản kiểm tra khóa được niêm phong AEAD bằng **`ring::aead::CHACHA20_POLY1305`** (`ring 0.17.14`) — phát hiện ngay khóa sai hoặc giả mạo tệp trước khi SQLite đọc trang dữ liệu.
       - Bảo toàn nguyên vẹn kiến trúc `WAL` Single-Writer + **`SqliteReadOnlyPool`** (2–4 reader) + **`FTS5` `vi_norm`** (`đ/Đ ↔ d`), giữ hiệu năng tìm kiếm 100.000 tin nhắn **`P95 <= 30 ms` (Desktop) / `<= 60 ms` (Mobile)** và `0` `SQLITE_BUSY`; file `.db` trên đĩa không còn header `"SQLite format 3\0"` và không thể mở bằng công cụ `sqlite3` thông thường.
       - **Encrypt-in-Place Migration trong `DbConnectionFactory` (`core-sdk/src/storage/factory.rs`)**: Phát hiện DB bản rõ GĐ1–GĐ3 qua `is_plaintext_sqlite_header`, thực thi `PRAGMA wal_checkpoint(TRUNCATE)`, sao chép chuyển đổi toàn bộ sang tệp đích đã mã hóa qua VFS mới + ghi `.keymeta` niêm phong AEAD + `fsync` + hoán đổi nguyên tử (tự hồi phục nguyên vẹn nếu mất điện giữa chừng).
       - **Đăng ký Ngoại lệ `unsafe` C-FFI Thứ Hai**: Tại `WP-32`, cập nhật `scripts/check-dependency-policy.{ps1,sh}` cho phép **`core-sdk/src/storage/encrypted_vfs.rs`** là ngoại lệ `unsafe` C-FFI thứ hai duy nhất bên cạnh `core-sdk/src/storage/fts_vi.rs` (và mã sinh tự động `frb_generated*.rs`), bắt buộc kèm bộ kiểm thử tách riêng (`encrypted_vfs_tests.rs` / `encrypted_db_and_transfer_test.rs`).
     - **Encrypted Local Backup & LAN Resumable Transfer (`core-sdk/src/backup_transfer/`)**:
       - **Backup cục bộ mã hóa**: Dẫn xuất khóa từ mật khẩu khôi phục qua **`Argon2id` (`argon2 0.6.0`)** + niêm phong từng khối **`64 KiB`** bằng **`ChaCha20-Poly1305` (`ring 0.17.14`)** kèm AAD gắn `chunk_index`/`backup_id`; nhập vào thiết bị mới hợp nhất không trùng lặp theo `server_msg_id` / `(conversation_id, timeline_epoch, seq_id)`, áp dụng Revocation Tombstone và tái lập chỉ mục FTS5.
       - **LAN TCP Transfer có thể tiếp tục (Resumable Chunking)**: Ghép đôi hai thiết bị qua **QR chứa khóa công khai tạm thời `X25519` (`curve25519-dalek 5.0.0`) + session nonce + địa chỉ LAN** kèm xác nhận **SAS (Short Authentication String)** chống MITM; dẫn xuất khóa phiên bằng `HKDF-SHA256`; truyền theo khối **`64 KiB`** mã hóa AEAD `ChaCha20-Poly1305` hỗ trợ lệnh **`resume_from_chunk`** để khi đứt kết nối tại **`60%`** có thể nối tiếp chính xác từ khối đã xác thực cuối cùng (hoặc rollback sạch không hỏng DB Thiết bị B).

  3. **`US-033` — Safe-Rust E2EE (`X3DH` + `Double Ratchet` + `Sender Keys`), SFrame Media & iOS NSE Spool**:
     - **100% Safe Rust (`#![forbid(unsafe_code)]`) trong `core-sdk/src/e2ee/`**:
       - **1-1 E2EE (`X3DH` + `Double Ratchet`)**: Cặp khóa định danh dài hạn `ed25519-dalek 3.0.0` + trao đổi khóa `X25519` (`curve25519-dalek 5.0.0`) với bộ PreKeys (`IdentityKey`, `SignedPreKey` có chữ ký Ed25519, `OneTimePreKeys`) công bố qua server; tiến hóa khóa phiên liên tục bằng `Double Ratchet` (`HKDF-SHA256` + `ChaCha20-Poly1305` `ring 0.17.14`, giới hạn số khóa tin nhắn bỏ qua `MAX_SKIP` chống DoS, tự động `Zeroize`).
       - **Group E2EE (`Sender Keys`)**: Mỗi thành viên duy trì chuỗi `Sender Key` riêng ratcheted bằng `HKDF-SHA256`, phân phối `SenderKeyDistributionMessage` tới từng thành viên qua kênh Double Ratchet 1-1 và xoay vòng khóa ngay khi có thành viên bị xóa khỏi nhóm.
       - **Xác minh & Phục hồi**: Sinh **Safety Number 60 chữ số** (12 nhóm 5 số từ băm SHA-256 chuẩn hóa khóa định danh hai đầu + QR), phát **Key-Change Warning** minh bạch khi khóa định danh đối phương đổi, và xử lý **Decryption Desync** bằng trạng thái chờ đồng bộ khóa kèm luồng tự tái thiết lập phiên (tuyệt đối không hiển thị ký tự rác).
       - **SFrame Media Encryption cho SFU**: Mã hóa khung media ở tầng ứng dụng (**SFrame** dùng `ChaCha20-Poly1305` + `HKDF-SHA256` từ khóa phiên E2EE) nằm bên trong payload SRTP; **`chat-sfu-node` tiếp tục vận hành `0%` giải mã** (`ADR-009`), chỉ đọc header RTP 12 byte + Audio-Level + SVC descriptor để chuyển tiếp an toàn.
     - **iOS `NotificationServiceExtension` (NSE) Append-Only Spool (`< 24 MB` RAM, `0` `0xdead10cc`)**:
       - Tiến trình iOS NSE viết bằng Native Swift giới hạn bộ nhớ **`< 24 MB` RAM**, đọc khóa giải mã push từ **Keychain Access Group** và **CHỈ ghi bản tin vào các tệp hàng đợi phẳng độc lập (`append-only AEAD spool files`) trong App Group** — **`0` mở SQLite WAL** (triệt tiêu hoàn toàn nguy cơ crash `0xdead10cc` và Jetsam).
       - Khi Main App mở lại, duy nhất Single-Writer của `core-sdk` chạy **`ingest_ios_nse_spool`** theo kiểu **idempotent** (xác thực AEAD, khử trùng theo `server_msg_id`/`seq_id`, ghi vào SQLite private sandbox + FTS5 rồi xóa sạch tệp spool đã xử lý).

  4. **`US-043` / `US-044` / `LOW-G3-P3-01` — Mở Rộng Ngang `100k+`, Sharding/Replicas, Geo-SFU & Lệnh Thứ 10 `CLOSE_PRODUCER`**:
     - **`ClusterBroker` TCP Pub/Sub (`server/sync-engine/src/broker/`)**: Cài đặt trực tiếp sau trait `MessageBroker` hiện có (100% Pure-Rust `tokio::net::TcpStream`, `0` crate ngoài mới, sẵn sàng thay cắm NATS JetStream / Redis Streams trong triển khai lớn mà không đổi code nghiệp vụ), định tuyến tin nhắn, báo hiệu cuộc gọi và `SessionRevoked` xuyên `2+` Stateless `chat-gateway` nodes với **`P95 <= 200 ms`**, sức chịu tải **`10.000–25.000 WS/node`** (2 vCPU / 2 GB RAM) và Rolling Drain Availability **`>= 99,9%`**.
     - **`SingleflightCoalescer`**: Gộp đồng thời các yêu cầu đọc Snapshot/lịch sử phòng nóng (ví dụ **500 thành viên mở cùng lúc -> `1` truy vấn PostgreSQL duy nhất**), có trần hàng đợi và timeout tường minh.
     - **Remote Client Telemetry Ingestion (`US-043`)**: Luồng thu thập ẩn danh Opt-in/Sampled (`crash_free`, `cold_start_ms`, `sqlite_busy`, `wal_size_bytes`) tách biệt khỏi đường nóng nhắn tin, khóa chặt Zero-PII và giới hạn tốc độ riêng.
     - **`ShardRouter` + `ReadReplicaSelector` & WAL Archiving (`US-044`)**: Định tuyến phân mảnh nhất quán theo `conversation_id` kết hợp bộ chọn Read Replica có healthcheck fallback về Primary; tích hợp **`wal-archive-s3.sh`** lưu trữ liên tục WAL sang S3/R2 đạt **`RPO <= 15 phút`** cùng Media Lifecycle TTL (chi phí lưu trữ **`< 10%`** so với lưu vĩnh viễn).
     - **Geo-SFU/TURN `RegionMediaDirectory`**: Bảng điều hướng cụm SFU/TURN theo vùng địa lý (`>= 2` vùng), ưu tiên cụm Edge độ trễ thấp nhất (`CPU/core SFU <= 70%`, thiết lập cuộc gọi `P95 <= 2.0 s`), tự động **failover sang vùng khỏe mạnh trong `<= 30s`** khi vùng hiện tại lỗi healthcheck.
     - **`SfuControlAction::CloseProducer` (`CLOSE_PRODUCER` — lệnh thứ 10)**: Bổ sung lệnh thứ 10 vào `proto/v1/signaling.proto` & `chat-sfu-node` tại `WP-32`, giải quyết dứt điểm giới hạn `LOW-G3-P3-01` của GĐ3 để khi người dùng dừng chia sẻ màn hình hoặc tắt camera giữa phiên, SFU thu hồi ngay producer tương ứng và phát `PRODUCER_CLOSED(kind, source_kind)` tức thì tới phòng.

  5. **`US-045` — Truyền Tải `quinn` QUIC, Fallback WSS `<= 2.000 ms` & Smart Heartbeat Mars (`45s..300s`)**:
     - Sử dụng **`quinn = "0.11.12"`** (`rustls 0.23.46` ring provider, `0` OpenSSL) làm kênh truyền tải ưu tiên trên UDP ở cả `core-sdk` và `chat-gateway` QUIC listener, dùng chung khung nhị phân `chat-proto`, hỗ trợ **0-RTT reconnect** và loại bỏ TCP Head-of-Line Blocking.
     - **Fallback WSS Tự Động `<= 2.000 ms`**: Nếu mạng doanh nghiệp/nhà mạng chặn UDP hoặc bắt tay QUIC vượt ngưỡng **`<= 2.000 ms`**, `core-sdk` chuyển mượt sang WSS/TLS 1.3 (`tokio-tungstenite`) mà không mất phiên hay rơi tin nhắn Outbox.
     - **Smart Heartbeat Mô Hình WeChat Mars (`45s..300s`)**: Tự học chu kỳ NAT tối ưu theo từng hồ sơ mạng (Wi-Fi/4G/5G/SSID hash ẩn danh) bằng chiến lược bước nhảy thăm dò trong biên **`45s..300s`**; khi gói thăm dò timeout hoặc đổi mạng (ví dụ từ NAT 5 phút sang Wi-Fi công cộng 45 giây), lập tức hạ về chu kỳ an toàn **`30s`** và học lại để tối ưu pin di động.

  6. **`US-030`..`US-031` Đóng Gói 5 OS, Low-Disk `< 50 MB` & Đóng Triệt Để `SEC-G2-L01..L03`**:
     - **Đóng gói chuẩn 5 OS (`scripts/packaging/`, `.github/workflows/`)**:
       - **Desktop (`US-030`)**: Windows `.msi`/`.exe` **`<= 45 MB`** (Authenticode signing, Windows Firewall rule, gỡ cài đặt sạch); macOS single-arch `.dmg` **`<= 45 MB`** (Hardened Runtime, Apple Notarization, entitlements `audio-input`/`camera`/`network.client`); Ubuntu/Debian `.deb` **`<= 45 MB`** (khai báo đủ `Depends:`); Linux **`AppImage` `<= 75 MB`** dựng trên Ubuntu `22.04` (`glibc 2.35`), gắn **`RPATH=$ORIGIN/lib`** cho `libcore_sdk.so` và **cấm tuyệt đối đóng gói cứng `libpipewire`, `libspa`, `libdbus`, `xdg-desktop-portal`** để không xung đột ABI host.
       - **Mobile (`US-031`)**: Android `.apk`/`.aab` `--split-per-abi` (`arm64-v8a`, `armeabi-v7a`) & iOS `.ipa` **`<= 35 MB`** per-ABI (`--obfuscate --split-debug-info`, `--tree-shake-icons`), đáp ứng Store Policy Checklist (gồm `US-006` và iOS NSE `0` WAL).
       - **Low-Disk Resilience (`< 50 MB`)**: Khi bộ nhớ thiết bị xuống dưới **`50 MB`**, `core-sdk` kích hoạt tự động **LRU eviction** giải phóng thumbnail/media cache tạm trong `media_cache`, **bảo toàn 100% tin nhắn văn bản** trong SQLite và phát cảnh báo tới UI không crash.
     - **Đóng Triệt Để Nợ AppSec GĐ2–GĐ3 (`SEC-G2-L01..L03`)**:
       - **`SEC-G2-L01`**: Hoàn tất 1/3 còn lại — ghim **SHA256 digest** cho mọi container image phát hành trong `deploy/docker-compose.yml` / release manifest, kết hợp ràng buộc **TURN IP-binding** tăng cường cho chứng chỉ TURN tạm thời.
       - **`SEC-G2-L02`**: Khai báo quyền tối thiểu **`permissions: contents: read`**, ghim **commit SHA đầy đủ** cho mọi GitHub Action trong `.github/workflows/*.yml`, kích hoạt kiểm tra CVE/SCA tự động (`cargo-audit` / offline advisory check), và chuẩn hóa `OsRng` (`rand 0.10.4` / `ring::rand::SystemRandom`) cho mọi điểm sinh khóa mật mã.
       - **`SEC-G2-L03`**: Hoàn tất phần Backup AEAD còn lại — bổ sung lệnh **`admin-cli backup-seal` / `backup-open`** (dùng Pure-Rust AEAD **`ChaCha20-Poly1305` `ring 0.17.14`** + `HKDF-SHA256` / `Argon2id`) tích hợp trực tiếp vào `backup-persistent.sh` thay cho cơ chế mã hóa cũ không xác thực, đồng thời duy trì kiểm thử biên/fuzzing cho parser RTP/SDP/E2EE.

- **Hệ quả (Consequences)**:
  - *(Tích cực)* Duy trì **`0` OpenSSL vĩnh viễn** trên toàn bộ 4 giai đoạn, **`100%` build offline từ `Cargo.lock` sẵn có**, **`0` thay đổi `client/pubspec.yaml`**, đạt đầy đủ SLO bảo mật/hiệu năng (`FTS5 100k <= 30/60 ms`, `Cluster P95 <= 200 ms`, `Failover <= 30s`, `QUIC->WSS <= 2s`, `RPO <= 15m`, `0` `0xdead10cc`, bộ cài `<= 35/45/75 MB`) và đóng sạch 100% nợ `SEC-G2-L01..L03` + `CLOSE_PRODUCER`.
  - *(Đánh đổi)* `core-sdk/src/storage/encrypted_vfs.rs` (`<= 320` dòng) là module C-FFI `unsafe` thứ hai cần kiểm toán bảo mật và kiểm thử độ bền crash/WAL/sai khóa nghiêm ngặt ngang hàng `fts_vi.rs`; `ClusterBroker` TCP Pub/Sub đáp ứng đầy đủ cụm đa node và CI offline nhưng cụm quy mô triệu kết nối sau GĐ4 có thể cắm adapter NATS JetStream / Redis Streams qua đúng trait `MessageBroker` đã tách sẵn; bước ký số Authenticode / Apple Notarization thực tế phụ thuộc chứng chỉ tổ chức trên runner release chuyên dụng.
