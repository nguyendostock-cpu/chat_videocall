# Sổ Quyết Định Kiến Trúc & Công Nghệ (`architecture-decision-record.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (5 OS)
- **Chặng**: Chặng 2 — Tech Stack, Kiến trúc, Contracts & Kế hoạch Sprint
- **Vai trò sở hữu**: `agile-tech-lead`
- **Cập nhật lần cuối**: 2026-11-21
- **Tham chiếu liên quan**: [tech-stack-decision.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/tech-stack-decision.md), [coding-standards.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/coding-standards.md), [agile-state.md](file:///D:/Project/Idea/chat_videocall/docs/04-sprint-management/agile-state.md)

---

## Mục Lục ADRs

| Mã ADR | Tiêu đề Quyết định | Trạng thái | Quyết định/NFR liên kết |
| :--- | :--- | :---: | :--- |
| **`ADR-001`** | Modular Monolith Rust Backend (`tokio` + `axum` + `sqlx`) trên VPS Phân tầng 2 GB → 4 GB với Slow-Consumer Cap & Argon2id Semaphore | `ACCEPTED` | `A1`, `NFR-04`, `NFR-05`, `US-034`, `US-039`, `US-040` |
| **`ADR-002`** | Local-First SQLite (`rusqlite` WAL Single-Writer + Read-Only Pool), Custom Rust FTS5 Vietnamese Tokenizer (`đ/Đ → d`), iOS Private Sandbox & `DbConnectionFactory` Sẵn sàng SQLCipher GĐ4 | `ACCEPTED` | `A2`, `G1-D4`, `NFR-01`, `US-008`, `US-015`, `US-021`, `US-032` |
| **`ADR-003`** | Giao thức Nhị phân Protobuf (`prost` + `zstd`) qua WSS Tách biệt Hoàn toàn với Kênh Tải Tệp HTTP/2 Streaming & Object Storage S3/R2 Presigned URL qua trait `ObjectStorage` (`rusty-s3`) | `ACCEPTED` | `A2`, `G1-D2`, `NFR-04`, `NFR-05`, `US-007`, `US-012`, `US-038` |
| **`ADR-004`** | Xác thực Ed25519 JWT Ngắn hạn (15m), Refresh Token Rotation & Bộ nhớ đệm `revoked_sessions` (`moka`, TTL 15m) Kiểm tra Đồng bộ Trên Cả WebSocket & HTTP REST | `ACCEPTED` | `G1-D3`, `NFR-05`, `US-001`, `US-002`, `US-003`, `US-042` |
| **`ADR-005`** | Mạng 1 VPS 1 IPv4 — L4 TLS SNI Multiplexing Cổng `TCP 443` bằng Nginx `1.30.7+` (`stream ssl_preread`), `coturn` (GĐ2) & `mediasoup` Rust Crate Không Node.js (GĐ3) | `ACCEPTED` | `A1`, `A3`, `NFR-04`, `US-018`, `US-025`, `US-037` |
| **`ADR-006`** | Kiến trúc Client 5 OS — Shared `core-sdk` Rust qua `flutter_rust_bridge` v2 (Control Plane), `flutter_riverpod` Duy nhất, `flutter_webrtc` Native Texture (Media Plane) & Native Swift/Kotlin Call Bridges | `ACCEPTED` | `A4`, `G1-D4`, `NFR-01`, `NFR-03`, `US-007`, `US-021`, `US-022`, `US-023` |
| **`ADR-007`** | Mô hình Dữ liệu Server Tách Bảng Bền Vững khỏi Bảng Phân vùng TTL theo Ngày (`DROP PARTITION < 50 ms`), Khóa Điều kiện `SYNC_GAP_EXPIRED`, `timeline_epoch` & Revocation Tombstone (90–180 ngày) | `ACCEPTED` | `A2`, `G1-D2`, `NFR-02`, `US-011`, `US-013`, `US-014`, `US-038`, `US-042` |
| **`ADR-008`** | Giám sát Siêu nhẹ Day-1 (`tracing` JSON Zero-PII + `metrics-exporter-prometheus` `/metrics` ≤ 80 MB RAM) & Nạp Cấu hình Động `SIGHUP` (`arc-swap`) + Admin CLI | `ACCEPTED` | `A1`, `NFR-05`, `US-036`, `US-041`, `US-042` |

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
