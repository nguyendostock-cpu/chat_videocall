# Quyết Định Công Nghệ & Chính Sách Phụ Thuộc (`tech-stack-decision.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (5 OS)
- **Chặng**: Chặng 2–3 — Tech Stack, Kiến trúc, Contracts & Sprint Delta (GĐ1–GĐ3)
- **Vai trò sở hữu**: `agile-tech-lead` (Principal Tech Lead & Engineering Standards Owner)
- **Cập nhật lần cuối**: 2026-11-23
- **Căn cứ bắt buộc**: `A1`–`A4`, `G1-D1`..`G1-D4` ([agile-state.md](file:///D:/Project/Idea/chat_videocall/docs/04-sprint-management/agile-state.md)), `NFR-01`..`NFR-05` ([production-readiness-requirements.md](file:///D:/Project/Idea/chat_videocall/docs/01-discovery/production-readiness-requirements.md)), [reference-systems-benchmark.md](file:///D:/Project/Idea/chat_videocall/docs/01-discovery/reference-systems-benchmark.md) và Guardrails §5 ([gate-1-critique.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/critique-reviews/gate-1-critique.md)).

---

## 1. Triết Lý Lựa Chọn Công Nghệ & Ràng Buộc Nền Tảng

Mọi lựa chọn Compiler, SDK, Framework và thư viện trong tài liệu này bắt buộc tuân thủ 5 nguyên tắc cứng:
1. **Không GC Spike — Kiểm soát RAM tuyệt đối (`A1`, `NFR-04`)**: Backend & Client Core viết bằng **Rust** để vận hành mượt trên **VPS 2 GB RAM** ở GĐ1–GĐ2 (Peak RSS ≤ 1.400 MB / 68,4%), nâng lên **VPS 4 GB RAM** ở GĐ3 khi bật SFU (Peak RSS ≤ 3.000 MB / 73,2%) và đạt RAM Client Idle ≤ 120 MB (Desktop) / ≤ 90 MB (Mobile).
2. **Đơn nhất & Không trùng lặp (Single Responsibility Library)**: Mỗi chức năng (HTTP client, DB driver, Serialization, State Management, Logging, Testing) chỉ có **duy nhất 1 thư viện chuẩn** trong toàn bộ codebase để giữ bộ cài nhỏ gọn (Mobile per-ABI ≤ 20 MB GĐ1 / ≤ 35 MB GĐ2–GĐ4; Desktop ≤ 45 MB; Linux `AppImage` ≤ 75 MB).
3. **Pure-Rust TLS & Không Bloat SDK**: Dùng thống nhất `rustls` xuyên suốt Server và `core-sdk` (loại bỏ phụ thuộc OpenSSL hệ thống gây lệch ABI trên 5 OS); **cấm** cài `aws-sdk-s3` nặng nề, dùng Presigned URL siêu nhẹ qua `rusty-s3` + `reqwest` theo quyết định `G1-D2`.
4. **Local-First Single Owner & Sẵn sàng SQLCipher GĐ4 (`A2`, `G1-D4`)**: Toàn bộ SQLite (`WAL` + `FTS5` custom Vietnamese tokenizer `đ/Đ → d`) do `core-sdk` sở hữu độc quyền trong private sandbox, bọc qua `DbConnectionFactory` để chuyển sang `bundled-sqlcipher` ở GĐ4 chỉ bằng feature flag + encrypt-in-place migration.
5. **Chính quy 5 OS ngay từ GĐ1a (`A4`, `G1-D4`)**: Toàn bộ stack hỗ trợ biên dịch chéo (`compile check`) đủ 5 OS (Windows, macOS, Ubuntu/Debian Linux, Android, iOS) trên CI ngay từ Sprint 1.

> **Lưu ý về AI/ML Stack**: Dự án hiện tại không có thành phần AI/SLM suy luận hay huấn luyện mô hình; do đó không áp dụng mục AI/ML Stack.

---

## 2. Phiên Bản Compiler, Runtime & Nền Tảng Cốt Lõi (Toolchain Pinning)

| Thành phần | Công nghệ / Sản phẩm | Phiên bản chốt (Pin) | Vai trò & Lý do cốt lõi |
| :--- | :--- | :--- | :--- |
| **Ngôn ngữ Backend & Core SDK** | **Rust** (Edition `2024`) | MSRV **`1.94.0`** / CI & Dev pin **`1.94.1`** | An toàn bộ nhớ không GC, khớp yêu cầu tối thiểu `rust-version = "1.94.0"` của `sqlx 0.9.1`, hỗ trợ `style_edition = "2024"`, workspace `[lints]`, biên dịch chéo 5 OS với `lto = "thin"` + `strip = "symbols"`. |
| **Client UI Framework (5 OS)** | **Flutter SDK / Dart** | Flutter **`3.50.0`** (Stable) / Dart **`3.14.x`** | 1 codebase duy nhất cho Windows, macOS, Ubuntu/Debian, Android, iOS; render Impeller/Native Texture không dùng Electron. *(Lưu ý: Flutter 3.50 tách dần `material_ui`; `analysis_options.yaml` cấu hình sẵn `deprecated_member_use: ignore` + `deprecated_member_use_from_same_package: warning` để `flutter analyze --fatal-infos --fatal-warnings` chạy xanh 100%, đồng thời `WP-00` xác minh đường dẫn Flutter SDK & `flutter_rust_bridge_codegen` trên host hoặc cung cấp Docker CI SDK container).* |
| **CSDL Máy chủ (Server DB)** | **PostgreSQL** | **`18.7`** (`18.x` stable track) | Nhánh major chín muồi ổn định nhất (hơn bản 19.0 vừa ra mắt), hiệu năng `PARTITION BY RANGE` & `DROP PARTITION < 50 ms` tối ưu, chạy gọn với `shared_buffers=256MB`, `max_connections=25` trên VPS 2 GB. |
| **Hệ điều hành Máy chủ** | **Ubuntu Server LTS** | **`24.04 LTS`** (Kernel ≥ 6.8, TCP BBR) | Hỗ trợ sẵn `ulimit -n ≥ 65535`, TCP BBR, `systemd`/`journald` xoay log ≤ 500 MB. |
| **Môi trường Build AppImage** | **Ubuntu Base Image** | **`22.04 LTS`** (`glibc 2.35`) | Đảm bảo binary Linux `AppImage` tương thích ngược cả Ubuntu 22.04/24.04 và Debian 12, không lệch ABI với PipeWire/XDG Portal của host. |
| **Native Mobile Toolchains** | **Swift (iOS) / Kotlin (Android)** | Xcode `16+` (iOS ≥ `15.0`, Swift `5.10/6`) / AGP `8.7+` (Kotlin `2.1+`, `minSdk 26`, `targetSdk 35`) | Đáp ứng bắt buộc iOS PushKit/CallKit và Android 14/15 strict Foreground Service Types + `canUseFullScreenIntent()`. |
| **Container & Local Dev** | **Docker Engine + Compose v2** | Docker `27+` / Compose `v2.29+` | Khởi chạy nhất quán PostgreSQL 18, MinIO (test S3 local theo `G1-D2`), `coturn` và Nginx L4 trong dev/CI. |

---

## 3. Chi Tiết Tech Stack & Ma Trận Đánh Đổi (4 Mảng Kiến Trúc)

### 3.1. Mảng (a) — Rust Backend Stack (`server/` Workspace)

#### Danh mục thư viện chốt phiên bản

| Hạng mục | Crate chốt | Phiên bản | Feature Flags tối giản / Cấu hình sản xuất |
| :--- | :--- | :--- | :--- |
| **Async Runtime** | `tokio` | `1.53.1` | `["rt-multi-thread", "macros", "net", "signal", "sync", "time"]` *(Cấm bật `"full"`)* |
| **HTTP/2 & WebSocket** | `axum` | `0.8.9` | `["ws", "http2", "macros", "multipart"]` + `tower = "0.5"`, `tower-http = "0.7.1"` (`trace`, `limit`, `timeout`, `cors`, `set-header`) |
| **Binary Serialization** | `prost` / `prost-build` | `0.14.6` | Dùng chung crate `proto/` với `core-sdk`; hỗ trợ `protocol_version` negotiation |
| **Nén Payload Delta** | `zstd` | `0.14.4` | Nén mức `3` cho gói Delta Sync / Snapshot ≥ 1 KB; bỏ qua khung chat đơn < 512 B |
| **PostgreSQL Driver** | `sqlx` | `0.9.1` | `["postgres", "runtime-tokio", "tls-rustls", "macros", "uuid", "chrono", "migrate"]`; pool `max_connections = 20` (VPS 2 GB) / `25` (VPS 4 GB); `SQLX_OFFLINE=true` trên CI |
| **Băm mật khẩu** | `argon2` | `0.6.0` | `Argon2id` (`m_cost=32768` KiB, `t_cost=2`, `p_cost=1`) bọc bởi `tokio::sync::Semaphore` cứng **`2` luồng (64 MB)** trên VPS 2 GB / **`3–4` luồng** trên VPS 4 GB, chạy qua `spawn_blocking` |
| **Xác thực Token** | `jsonwebtoken` + `ed25519-dalek` | `11.1.0` + `3.0.0` | Khóa cứng thuật toán **`Algorithm::EdDSA`** (Access Token 15m + Call Join Token ≤ 5m); Refresh Token 32-byte CSPRNG băm `sha2` lưu DB + rotation |
| **Cache `revoked_sessions`** | `moka` | `0.12.16` | `["sync"]`, `max_capacity = 50_000` (~3–4 MB RAM), `time_to_live = 900s` (15 phút); middleware bắt buộc trên **CẢ WebSocket và mọi HTTP REST API** |
| **Rate Limiter (GCRA)** | `governor` | `0.10.4` | Keyed GCRA in-memory (IP / `user_id`), chạy tác vụ nền dọn key hết hạn mỗi 60s (`retain_recent` + `shrink_to_fit`) bảo đảm bounded memory |
| **Object Storage S3/R2 (`G1-D2`)** | `rusty-s3` + `reqwest` | `0.5.0` + `0.13` | Bọc sau trait **`ObjectStorage`** (`S3PresignedStorage` cho R2/S3/MinIO + `LocalFsStorage` cho dev/test); `reqwest` dùng `default-features = false, features = ["rustls-tls", "http2", "stream", "json"]` (tái sử dụng cho APNs/FCM Push!) |
| **Kiểm tra Magic Bytes** | `infer` | `0.22.0` | Kiểm tra magic bytes trên 8 KB đầu của tệp tải lên; server **không** decode bitmap ảnh |
| **Logging Zero-PII** | `tracing` + `tracing-subscriber` | `0.1.44` + `0.3.23` | `["json", "env-filter", "fmt"]`; xuất JSON ra `stdout/stderr` xoay vòng ≤ 500 MB |
| **Metrics OpenMetrics** | `metrics` + `metrics-exporter-prometheus` | `0.24` + `0.18.3` | Xuất `/metrics` trên cổng nội bộ (≤ 80 MB RAM toàn tầng observability VPS 2 GB) |
| **Hot Reload & CLI** | `arc-swap` + `clap` | `1.7` + `4.5` | `SIGHUP` nạp lại `RuntimeConfig` lock-free (TTL 7–30 ngày, rate limit, drain flag); `clap` cho Admin CLI (`kick_user`, `revoke_device`, `reset_password`, `stats`) |
| **Error, ID & Time** | `thiserror`, `uuid`, `chrono`, `zeroize` | `2.0.21`, `1.29.2`, `0.4`, `1.9.2` | `AppError` chuẩn hóa; `uuid` (`v4`, `v7`, `serde`); `chrono` (`clock`, `std`, `serde`); `zeroize` xóa khóa nhạy cảm khỏi RAM |

> **Kiểm soát Bộ đệm WebSocket (`US-039`)**: Không dùng `mpsc::unbounded_channel`. Mỗi phiên WebSocket dùng cấu trúc **Byte-Budgeted Bounded Queue** giới hạn cứng **`64–128 KB/conn`** kết hợp bộ đếm nguyên tử toàn cục **`GlobalWsSendBufferBytes: AtomicUsize`** trần **`≤ 128 MB`** (VPS 2 GB) / **`≤ 256 MB`** (VPS 4 GB). Vượt ngưỡng → chủ động ngắt Slow Consumer ngay lập tức để client đồng bộ lại bằng `seq_id`.

#### Ma trận Đánh đổi (Trade-off Matrix) — Rust Backend

| Quyết định | Phương án Chọn | Phương án Thay thế | Lý do chọn & Đánh đổi chấp nhận |
| :--- | :--- | :--- | :--- |
| **Web/WS Framework** | **`axum 0.8`** | `actix-web 4`, `warp` | `axum` dùng chung trực tiếp `tokio`/`hyper`/`tower` (0 runtime kép), hỗ trợ HTTP/2 streaming mượt cho media, middleware Tower (`governor`, tracing, timeout) sạch. Đánh đổi: cần tự xây lớp quản lý byte-cap cho WS send queue (nhưng lại giúp kiểm soát chặt 64–128 KB/conn). |
| **DB Access** | **`sqlx 0.9`** | `diesel`, `sea-orm` | Kiểm tra câu SQL lúc biên dịch (`query!`), async native Tokio + `rustls`, toàn quyền viết SQL PostgreSQL partitioning (`DROP TABLE messages_YYYY_MM_DD`) và `ON CONFLICT` idempotency không bị ORM cản trở. |
| **Auth Token** | **Ed25519 JWT (`jsonwebtoken 11` khóa cứng `EdDSA`)** | `pasetors 0.8` (PASETO v4.public), HS256 JWT | Chữ ký Ed25519 nhỏ gọn (64 B), xác minh bất đối xứng ~50 µs sẵn sàng cho Stateless Gateway & SFU ở GĐ4 mà không cần chia sẻ private key; hệ sinh thái test/JWKS rộng hơn `pasetors`. Rủi ro alg-confusion bị triệt tiêu tuyệt đối qua Clippy `disallowed-methods` cấm `Validation::default()`. |
| **S3/R2 Client (`G1-D2`)** | **`rusty-s3` + `reqwest` sau trait `ObjectStorage`** | `aws-sdk-s3`, `object_store` | `aws-sdk-s3` kéo >100 crate, tăng ~20 MB binary và ~50s compile time. `rusty-s3` thuần SigV4 (~150 KB) kết hợp `reqwest` (đã có sẵn cho APNs/FCM) đủ sinh Presigned PUT/GET URL và gọi `HEAD`/`DeleteObjects` batch siêu nhẹ cho Cloudflare R2 & MinIO. |
| **Revoked Cache** | **`moka 0.12` (in-memory TTL 15m)** | Redis ngoài ngay GĐ1, `DashMap` tự dọn | `moka` tự động evict đúng TTL 15 phút và khóa cứng `max_capacity`, tốn ~3–4 MB RAM, **không cần cài thêm tiến trình Redis** trên VPS 2 GB (tiết kiệm 50–100 MB RAM). Đến GĐ4 đa node chỉ cần đồng bộ sự kiện revoke qua NATS/Redis Streams vào cache cục bộ mỗi node. |
| **Wire Format** | **`prost 0.14` (Protobuf v3) + `zstd`** | JSON, MessagePack, `flatbuffers`, `rkyv` | Nhỏ hơn JSON 3–5x, tiến hóa schema an toàn (`protocol_version`), không phức tạp lifetime như `flatbuffers` và không có rủi ro UB từ dữ liệu mạng không tin cậy như `rkyv`. |

---

### 3.2. Mảng (b) — Media & Reverse Proxy Stack

#### Danh mục công nghệ chốt phiên bản

| Hạng mục | Thành phần chốt | Phiên bản | Cấu hình & Ngân sách tài nguyên |
| :--- | :--- | :--- | :--- |
| **L4 TLS SNI Multiplexer & Reverse Proxy** | **Nginx (Stable)** với `ngx_stream_ssl_preread_module` | **`1.30.7+`** *(bắt buộc ≥ 1.30.7 để vá `CVE-2026-123640` & `CVE-2026-120967`)* | Peak RSS ~10–15 MB; mở duy nhất cổng `TCP 443` trên 1 IPv4 công cộng: `stream ssl_preread` định tuyến `chat.<domain>` → upstream HTTPS/WSS nội bộ (`127.0.0.1:8443` + PROXY protocol) và `turn.<domain>` → `coturn` TLS (`127.0.0.1:5349`); bật `limit_conn` ≤ 20 WS/IP, chặn cứng `/metrics` từ Internet (`403`/`404`). |
| **Quản lý chứng chỉ TLS** | **Certbot (Let's Encrypt)** | `2.x` / `3.x` (Ubuntu LTS) | Tự động gia hạn wildcard/SAN (`chat.<domain>`, `turn.<domain>`) + deploy hook reload Nginx & `coturn`; ép TLS 1.3 (`TLSv1.3` ưu tiên, tối thiểu TLS 1.2 chỉ cho TURN client cũ nếu cần). |
| **STUN / TURN Relay (GĐ2+)** | **`coturn`** | **`4.19.2+`** | UDP/TCP `3478` + TLS loopback `5349` (nhận lưu lượng SNI từ Nginx cổng 443); `use-auth-secret` (ephemeral HMAC TTL 12–24h), `max-bps=3000000`, `user-quota=4`, chặn tuyệt đối dải IP nội bộ/RFC1918 (`denied-peer-ip`). Peak RSS ≤ 150 MB (VPS 2 GB) / ≤ 250 MB (VPS 4 GB). |
| **SFU Media Server (GĐ3+, VPS 4 GB — `ADR-009`)** | **`chat-sfu-node` (`SfuRouterBackend` Pure-Rust sau trait `SfuMediaBackend`)** | **Workspace crate `server/sfu-node` (`#![forbid(unsafe_code)]`, `0` crate ngoài mới)** | **Cập nhật theo `ADR-009` (`G3-P2-D2`)**: thay cho việc kéo trực tiếp `mediasoup-sys` C++/OpenSSL lên cây phụ thuộc bắt buộc; chỉ dùng crate có sẵn trong `[workspace.dependencies]` (`0` OpenSSL, `0` Node.js, không đòi hỏi `C++20`/`Meson` trên Windows MSVC hay runner 5 OS). Chạy `tokio::net::UdpSocket` (`40000..=49999`), đọc tối thiểu RTP header 12-byte RFC 3550 + Audio-Level RFC 8285/6464 + SVC (`spatial`/`temporal 0..=2`), định tuyến SRTP **0% giải mã payload** (sẵn sàng SFrame E2EE GĐ4); giới hạn cứng `MAX_ROOMS=10`, `MAX_PEERS_PER_ROOM=16`; Peak RSS SFU ≤ 650 MB trong tổng ngân sách **VPS 4 GB RAM (`Peak RSS ≤ 3.000 MB` / 73,2%)**; trait `SfuMediaBackend` sẵn sàng gắn adapter IPC `mediasoup-worker` C++ cho Linux bare-metal khi cần. |
| **Observability Scrape (Tùy chọn trên VPS)** | **External Scrape** *(mặc định)* hoặc **VictoriaMetrics Single** | `v1.110+` *(chỉ nếu tự host trên VPS)* | Mặc định để monitoring bên ngoài scrape `/metrics` qua mTLS/WireGuard (0 MB thêm trên VPS). Nếu bắt buộc đặt trên VPS 2 GB: chỉ dùng VictoriaMetrics giới hạn cứng **`-memory.allowedBytes=64MB`**. |

#### Ma trận Đánh đổi (Trade-off Matrix) — Media & Reverse Proxy

| Quyết định | Phương án Chọn | Phương án Thay thế | Lý do chọn & Đánh đổi chấp nhận |
| :--- | :--- | :--- | :--- |
| **L4 TLS SNI Cổng 443** | **Nginx `1.30.7+` (`stream ssl_preread`)** | Caddy `2.10` + `caddy-l4`, HAProxy `3.x` | Nginx dùng C nên Peak RSS chỉ ~10–15 MB (Caddy Go ~35–55 MB), có sẵn gói chuẩn không cần biên dịch thủ công plugin bên thứ 3 (`xcaddy` cho `caddy-l4`) mỗi khi vá CVE, đồng thời hỗ trợ `limit_conn` WS/IP cực mạnh. Đánh đổi: cần cấu hình `certbot` tự động gia hạn TLS (đơn giản với 1 cron/systemd timer). *(Ghi chú: Caddy + `caddy-l4` được chấp nhận làm phương án thay thế cho triển khai tự host từ VPS ≥ 4 GB nếu ops ưu tiên auto-ACME).* |
| **SFU Engine (GĐ3 — `ADR-009`)** | **`chat-sfu-node` (`SfuRouterBackend` Pure-Rust sau trait `SfuMediaBackend`)** | Kéo trực tiếp `mediasoup-sys` (`mediasoup 0.33.2`), `LiveKit` (Go), `Node.js` | Kéo trực tiếp `mediasoup-sys` lên workspace mặc định kéo theo `OpenSSL`/`C++20`/`Meson`, vi phạm lệnh cấm `openssl`/`openssl-sys` tại §4.1 và gãy khả năng build gọn trên Windows MSVC / runner 5 OS chuẩn; `LiveKit` (Go) + Redis nặng RAM trên VPS 4 GB (`Peak RSS ≤ 3.000 MB`). `chat-sfu-node` đạt 100% Safe Rust, giữ `0` thay đổi `.proto`/`migrations`/`pubspec.yaml`, định tuyến SRTP 0% giải mã (sẵn sàng SFrame GĐ4) và giữ sẵn trait `SfuMediaBackend` để cắm adapter IPC `mediasoup-worker` C++ trên Linux bare-metal khi cần. |

---

### 3.3. Mảng (c) — Shared Client `core-sdk` (Rust)

#### Danh mục thư viện chốt phiên bản

| Hạng mục | Crate chốt | Phiên bản | Quy tắc kỹ thuật & Ràng buộc 5 OS |
| :--- | :--- | :--- | :--- |
| **SQLite Local-First (`G1-D4`)** | `rusqlite` | `0.43.0` | **GĐ1–GĐ3**: `features = ["bundled", "modern_sqlite", "limits"]` (đã tích hợp sẵn FTS5). **GĐ4**: kích hoạt qua Cargo feature `encrypted-db` → `["bundled-sqlcipher-vendored-openssl", "modern_sqlite", "limits"]`. Toàn bộ kết nối **bắt buộc** khởi tạo qua **`DbConnectionFactory`** (cấu hình WAL, `synchronous=NORMAL`, `busy_timeout=5000`, `auto_vacuum=INCREMENTAL`, đăng ký tokenizer `vi_norm`, và móc `PRAGMA key` sẵn cho GĐ4). |
| **Read-Only Connection Pool** | **`SqliteReadOnlyPool` nội bộ** *(không dùng `r2d2`/`r2d2_sqlite`)* | `core-sdk/src/storage/reader.rs` | Pool nội bộ siêu gọn (~50 dòng safe Rust dùng `tokio::sync::Semaphore` + `Mutex<Vec<rusqlite::Connection>>` + `tokio::task::spawn_blocking`), cấp phát 2–4 kết nối chỉ đọc (`SQLITE_OPEN_READ_ONLY`, `PRAGMA query_only = ON`) trực tiếp qua `DbConnectionFactory` trên đúng phiên bản duy nhất `rusqlite 0.43.0` — loại bỏ hoàn toàn xung đột `links = "sqlite3"` và tự động tương thích 100% `bundled-sqlcipher` ở GĐ4. |
| **Custom FTS5 Vietnamese Tokenizer** | `unicode-normalization` + `rusqlite::ffi` | `0.1.26` | Đăng ký tokenizer `vi_norm` qua `fts5_api` (`xCreate`/`xDelete`/`xTokenize`): NFD khử dấu thanh/mũ + ánh xạ trực tiếp **`đ/Đ (U+0111/U+0110) → d`** + hạ chữ thường ngay trên luồng tokenize của bảng **FTS5 External Content (`content='messages'`)** — không lưu nhân đôi cột văn bản không dấu. |
| **WebSocket Client (TLS 1.3)** | `tokio-tungstenite` + `rustls` | `0.30.0` + `0.23.46` | `features = ["rustls-tls-webpki-roots"]` (thuần Rust TLS 1.3, 0 phụ thuộc OpenSSL hệ thống; từ chối chứng chỉ không hợp lệ). |
| **HTTP/2 Media & Auth Client** | `reqwest` | `0.13` | `default-features = false, features = ["rustls-tls", "http2", "stream", "json"]` — stream tải lên/xuống S3/R2 Presigned URL hoặc HTTP/2 theo khối ≤ 64 KB trực tiếp từ/vào đĩa (không copy qua FFI). |
| **Wire Protocol & Nén** | `prost` + `zstd` | `0.14.6` + `0.14.4` | Dùng chung crate `proto/` với Backend (Single Source of Truth cho wire contract). |
| **Nén ảnh & Chống Image Bomb** | `image` | `0.25` | `default-features = false, features = ["jpeg", "png", "webp"]`; bắt buộc gọi `image::image_dimensions()` kiểm tra header cho **cả ảnh gửi đi lẫn ảnh/thumbnail tải từ mạng về** — từ chối mọi ảnh **`> 8192 × 8192 px`** và mọi thumbnail **`> 1024 × 1024 px`** trước khi cấp phát bitmap. |
| **Kho khóa 5 OS (`US-005`)** | `keyring` *(Desktop)* + Native Bridge Trait *(Mobile)* | `4.2.0` | Bọc sau trait `SecretStore`: Desktop 3 OS dùng `keyring` (Windows DPAPI/Credential Manager, macOS Keychain, Linux `libsecret` kèm fallback RAM-only + cảnh báo khi thiếu keyring daemon); Mobile 2 OS gọi ngược lên Android Keystore / iOS Keychain (và Keychain Group ở GĐ4 cho NSE). Kết hợp `zeroize = "1.9.2"`. |
| **FFI Bridge sang Flutter** | `flutter_rust_bridge` | `2.13.0` | Đồng bộ cứng phiên bản với `flutter_rust_bridge_codegen = "2.13.0"` và package Dart `flutter_rust_bridge: ^2.13.0`. Chỉ truyền Control Plane, DTO gọn và `StreamSink` deltas. |
| **Async Runtime & Utils** | `tokio`, `thiserror`, `uuid`, `chrono`, `tracing` | `1.53.1`, `2.0.21`, `1.29.2`, `0.4`, `0.1.44` | `tokio` chỉ bật `["rt-multi-thread", "sync", "time", "net", "io-util"]` với số worker thread giới hạn (2 threads trên Mobile / 2–4 trên Desktop) để giữ RAM Idle siêu thấp. |

#### Ma trận Đánh đổi (Trade-off Matrix) — Shared Client `core-sdk`

| Quyết định | Phương án Chọn | Phương án Thay thế | Lý do chọn & Đánh đổi chấp nhận |
| :--- | :--- | :--- | :--- |
| **SQLite Driver** | **`rusqlite 0.43` (Single-Writer Thread + `SqliteReadOnlyPool` nội bộ)** | `r2d2_sqlite`, `sqlx` (SQLite), `drift` (Dart) | `rusqlite 0.43` cho phép truy cập trực tiếp `rusqlite::ffi` để đăng ký **custom FTS5 Vietnamese tokenizer (`đ/Đ → d`)**, hỗ trợ bật `bundled-sqlcipher` sạch ở GĐ4, và kiểm soát chính xác `BEGIN IMMEDIATE` + `wal_checkpoint` trên Single-Writer thread (0 lỗi `SQLITE_BUSY`). Tự viết `SqliteReadOnlyPool` (~50 dòng safe Rust qua `DbConnectionFactory`) loại bỏ hoàn toàn xung đột `links = "sqlite3"` của `r2d2_sqlite` (vốn ghim `rusqlite ^0.42`). `sqlx` không hỗ trợ tốt custom C-FFI FTS5 tokenizer/SQLCipher; `drift` vi phạm `A4`. |
| **Lập chỉ mục Tiếng Việt FTS5** | **Custom Rust FTS5 Tokenizer (`vi_norm`) trên External Content Table** | Cột shadow `body_unaccented` riêng | Giảm ~40–50% dung lượng DB trên thiết bị di động (không lưu nhân đôi 100k tin nhắn), giữ nguyên văn bản có dấu trong `messages` để highlight snippet chuẩn, đáp ứng Guardrail #3 của `gate-1-critique.md`. Đánh đổi: ~120 dòng code `unsafe` cô lập trong 1 module duy nhất kèm unit test kiểm toán chặt. |
| **FFI Layer** | **`flutter_rust_bridge` v2 (`2.13.0`)** | `dart:ffi` thủ công, `uniffi` | Tự sinh binding async + `StreamSink` + zero-copy structs cho cả 5 OS, giảm 80% boilerplate và lỗi rò rỉ bộ nhớ C-ABI so với viết tay `dart:ffi`. |

---

### 3.4. Mảng (d) — Flutter 5-OS Client & Native Bridges

#### Danh mục thư viện & cầu nối bản địa chốt phiên bản

| Hạng mục | Thư viện / Cầu nối chốt | Phiên bản | Phạm vi & Lý do chọn |
| :--- | :--- | :--- | :--- |
| **State Management (Duy nhất)** | `flutter_riverpod` | `^3.4.3` | **Thư viện State Management duy nhất** trong toàn bộ Flutter app. Dùng `Notifier`, `AsyncNotifier`, `StreamProvider.autoDispose` gắn trực tiếp vào `StreamSink` của FRB v2 và `ref.select()` chống rebuild thừa. Không bắt buộc `build_runner` cho Riverpod để giữ tốc độ build nhanh và không xung đột codegen với FRB v2. |
| **Routing / Deep Link** | `go_router` | `^18.1.4` | Điều hướng chuẩn 5 OS, xử lý deep-link từ Push/CallKit/FCM/Wayland notification click nhảy thẳng vào đúng phòng chat/cuộc gọi. |
| **FFI Runtime (Dart)** | `flutter_rust_bridge` | `^2.13.0` | Khớp phiên bản `2.13.0` của Rust crate `core-sdk`. |
| **WebRTC & Screen Share Media Plane (GĐ2–GĐ3 — `ADR-009`)** | **Native 5-OS Bridges (`chat.videocall/webrtc_media` & `chat.videocall/screen_share` / `screen_share_events`)** *(theo đặc tả `flutter_webrtc` từ Gate 2, `0` plugin thêm vào `pubspec.yaml`)* | Mã nguồn nội bộ trong `client/lib/shared/platform/` & `client/{windows,macos,linux,android,ios}/` | Render multi-stream GPU **`Texture(textureId)`** (kẹp `1..=4096` theo `SEC-G2-L03`) không copy frame về Dart heap; hỗ trợ Opus DTX/FEC/RED, VP9/AV1 SVC (`spatial`/`temporal 0..=2`), và chia sẻ màn hình 5 OS (`preflightPermission`, `requestPermission`, `openSystemSettings`, `listSources`, `startScreenShare`, `stopScreenShare`, `screen_share_stopped`) — **giữ `0` thay đổi `client/pubspec.yaml`**. |
| **Platform-Adaptive UI (GĐ3 — `UI-D1`)** | **Thuần Flutter SDK (`flutter/material.dart` + `flutter/cupertino.dart` `.adaptive`)** | Flutter `3.50.0` SDK (`0` package UI/state ngoài `pubspec.yaml`) | Bố cục Desktop `>= 720px` 2–3 cột Master-Detail + phím tắt/hover/menu chuột phải; điều khiển thích ứng nền tảng qua widget `.adaptive` (`Switch.adaptive`, `CircularProgressIndicator.adaptive`, `AlertDialog.adaptive`, Material 3 Android/Desktop & Cupertino iOS/macOS), giữ duy nhất `flutter_riverpod` và **không thêm package UI hay state ngoài `client/pubspec.yaml`**. |
| **Mobile Secure Storage Bridge** | `flutter_secure_storage` | `^10.2.0` | Dùng làm backend cho trait `SecretStore` trên Android Keystore (`EncryptedSharedPreferences`/Keystore AES-GCM) và iOS Keychain (với `IOSOptions` hỗ trợ Keychain Access Group cho GĐ4). Desktop dùng trực tiếp `keyring` trong Rust `core-sdk`. |
| **FCM Push (Android — GĐ2+)** | `firebase_messaging` | `^15.2.0` | Nhận **FCM High-Priority Data Message** (TTL 30–45s) đánh thức máy ở chế độ Doze và chuyển thẳng sang Native Kotlin `CallForegroundService`. |
| **Local Notifications (5 OS)** | `flutter_local_notifications` | `^23.0.2` | Thông báo tin nhắn bản địa trên Windows Toast, macOS Notification Center, Linux, Android, iOS. |
| **Mạng OS Trigger** | `connectivity_plus` | `^7.3.1` | Lắng nghe sự kiện đổi mạng OS (Wi-Fi ↔ 4G/5G) để gọi `core-sdk` reset backoff (`US-016`) và kích hoạt ICE Restart (`US-020`). |
| **Native iOS Call Bridge (GĐ2+)** | **Native Swift** (`PushKit` + `CallKit` + `AVAudioSession`) | Mã nguồn trong `ios/Runner/` | Bắt buộc viết bằng **Native Swift** để thực thi quy tắc **"Unconditional Report-Then-Immediate-End"** trong cùng run-loop trước khi khởi động Flutter/Rust (`US-021`), tránh 100% án phạt khóa VoIP Push của Apple. |
| **Native Android Call & Projection Bridge (GĐ2–GĐ3)** | **Native Kotlin** (`ConnectionService` + `ForegroundService` + `NotificationManager` + `MediaProjection`) | Mã nguồn trong `android/app/` | Khai báo & kiểm tra quyền runtime chuẩn Android 14/15 (`phoneCall`, `microphone`, `camera`, `mediaProjection`); tuân thủ đúng trình tự `MediaProjectionManager` consent -> `startForeground(..., FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION)` (`US-029`), kiểm tra `canUseFullScreenIntent()` (`US-022`). |
| **Native Desktop Bridges (GĐ2–GĐ3)** | **Linux GIO `GDBus` (`org.freedesktop.portal.ScreenCast` + X11 fallback, `xdg-activation`, `org.freedesktop.Notifications`)**, **macOS Swift (`CGPreflightScreenCaptureAccess`)**, **Windows C++ (WGC + Per-Monitor DPI v2 manifest)** | Mã nguồn trong `linux/`, `macos/`, `windows/` | Giải quyết triệt để 4 bẫy đặc thù Desktop: Wayland cấm ép focus cửa sổ (`US-023`), Wayland PipeWire Portal không bundle `libpipewire` (`US-029`), macOS TCC Screen Recording (`US-028`), Windows Mixed DPI 125%/150% (`US-028`). |
| **Testing & Linting (Dart)** | `flutter_test`, `mocktail`, `flutter_lints` | SDK, `^1.0.5`, `^6.0.0` | `mocktail` không cần `build_runner` (tránh nặng CI); `flutter_lints` + `analysis_options.yaml` strict. |

#### Ma trận Đánh đổi (Trade-off Matrix) — Flutter Client

| Quyết định | Phương án Chọn | Phương án Thay thế | Lý do chọn & Đánh đổi chấp nhận |
| :--- | :--- | :--- | :--- |
| **State Management** | **`flutter_riverpod 3.x`** | `flutter_bloc`, `provider`, `get` (GetX) | Kết nối tự nhiên với `StreamSink` của FRB v2 qua `StreamProvider.autoDispose`, tối ưu rebuild mịn bằng `ref.select()` (giữ CPU Idle < 0.5–1%), ít boilerplate hơn `bloc` và an toàn biên dịch tuyệt đối (trái ngược GetX). |
| **Platform-Adaptive UI & 5-OS Screen Share (`UI-D1`, `ADR-009`)** | **Thuần `flutter/material.dart` + `flutter/cupertino.dart` `.adaptive` & Native `MethodChannel`/`EventChannel` (`0` package ngoài `pubspec.yaml`)** | `fluent_ui`, `macos_ui`, kéo plugin Screen Share / WebRTC bên thứ 3 vào `pubspec.yaml` | Tránh phình kích thước bộ cài (`<= 35 MB` Mobile / `<= 45 MB` Desktop), giữ `0` thay đổi `client/pubspec.yaml` theo `G3-P2-D2`, không bị phụ thuộc plugin cộng đồng gãy trên Android 14+ `mediaProjection` / Wayland Portal / macOS TCC; đánh đổi là tự duy trì parity bridge native 5 OS dưới `client/{windows,macos,linux,android,ios}/`. |
| **iOS/Android Call Lifecycle** | **Native Swift (PushKit/CallKit) + Native Kotlin (Android 14+ FGS/ConnectionService) tự chủ** | Plugin cộng đồng `flutter_callkit_incoming` | Plugin bên thứ 3 thường chậm vá breaking changes của iOS 18+/Android 14–15 FGS và khó bảo đảm tuyệt đối quy tắc *"Unconditional Report-Then-Immediate-End"* trước khi Flutter Engine khởi tạo. Tự viết ~250–350 dòng Swift + ~300 dòng Kotlin giúp kiểm soát 100% vòng đời OS và tránh rủi ro bị App Store/Play Store từ chối. |
| **Model Serialization Dart** | **DTO sinh trực tiếp bởi `flutter_rust_bridge` v2** | `freezed` + `json_serializable` | Loại bỏ hoàn toàn `build_runner` ở tầng UI, không tạo 2 bản sao model trùng lặp, giảm thời gian build và tránh lệch kiểu dữ liệu giữa Rust ↔ Dart. |

---

## 4. Chính Sách Quản Lý Phụ Thuộc (Dependency Policy — Được Phép & Bị Cấm)

Mọi Developer (kể cả AI agents) **bắt buộc tuân thủ** bảng dưới đây. Mọi đề xuất thêm crate/package mới ngoài danh mục phải có lý do đo lường được (kích thước binary, RAM, CVE) và được `agile-tech-lead` phê duyệt.

### 4.1. Danh sách Bị Cấm Tuyệt Đối (Forbidden Dependencies)

| Hạng mục | Thư viện / Công cụ BỊ CẤM | Lý do cấm & Phương án thay thế bắt buộc |
| :--- | :--- | :--- |
| **Rust — OpenSSL / Native TLS** | `openssl`, `native-tls`, `reqwest` với `default-tls` | Gây lỗi biên dịch chéo & xung đột ABI trên Linux `AppImage`/Android/Windows (ngoại lệ duy nhất: `bundled-sqlcipher-vendored-openssl` của `rusqlite` chỉ ở GĐ4). **Thay thế**: `rustls` (`rustls-tls-webpki-roots`). |
| **Rust — S3 Bloat SDK** | `aws-sdk-s3`, `aws-config` | Tăng +15–25 MB binary, >100 crate phụ thuộc, tốn RAM & thời gian build CI. **Thay thế**: `rusty-s3` + `reqwest` sau trait `ObjectStorage`. |
| **Rust — Trùng HTTP / Async / ORM / Pool** | `surf`, `ureq`, `isahc`, `async-std`, `smol`, `actix-web`, `diesel`, `sea-orm`, `r2d2`, `r2d2_sqlite`, `hyper` trực tiếp cho client | Gây trùng lặp runtime/TLS stack, đội kích thước bộ cài; đặc biệt `r2d2_sqlite` gây xung đột biên dịch `links = "sqlite3"` với `rusqlite 0.43` và không tự đồng bộ feature `encrypted-db` SQLCipher. **Thay thế**: `tokio` + `axum` (Server) + `reqwest` (HTTP client) + `sqlx` (Postgres) + `rusqlite 0.43` cùng `SqliteReadOnlyPool` nội bộ (Client SQLite). |
| **Rust — Kênh không giới hạn** | `tokio::sync::mpsc::unbounded_channel` trên luồng WebSocket/Media *(khóa cứng mức AST trong `clippy.toml`)* | Nguyên nhân số 1 gây OOM VPS 2 GB khi gặp Slow Consumer. **Thay thế**: Byte-budgeted bounded queue (`64–128 KB/conn`) + Global Cap. |
| **Rust — Log / Crypto lỗi thời** | `log` + `env_logger` (làm logger chính), `md5`, `sha1` (cho password/token), `bcrypt`, `ring` không kiểm soát | Phải dùng `tracing` (JSON Zero-PII), `argon2` (`Argon2id`), `ed25519-dalek` / `sha2`. *(Lưu ý: `coturn` dùng HMAC-SHA1 theo chuẩn RFC 5389/5769 chỉ riêng cho TURN REST API ephemeral credential).* |
| **Dart/Flutter — Trùng State Management** | `get` (GetX), `flutter_bloc`, `bloc`, `provider`, `mobx`, `signals` | Cấm tuyệt đối trộn 2 thư viện State Management; GetX phá vỡ kiến trúc testing & vòng đời Widget. **Thay thế**: Duy nhất `flutter_riverpod`. |
| **Dart/Flutter — Mở DB / Mạng trực tiếp** | `sqflite`, `drift`, `hive`, `isar`, `objectbox`, `dio`, `http`, `web_socket_channel` | **Vi phạm nghiêm trọng `A2` & `A4`**: Dart tuyệt đối không được mở SQLite (gây `SQLITE_BUSY` / crash `0xdead10cc` trên iOS) và không được mở socket/HTTP nghiệp vụ song song với `core-sdk`. Toàn bộ lưu trữ & mạng đi qua `core-sdk` Rust! |
| **Dart/Flutter — Codegen dư thừa & Bloat** | `freezed`, `json_serializable`, `injectable`, `firebase_core` trên Desktop | DTO đã do FRB v2 sinh; `firebase_messaging` chỉ gắn cho Mobile (Android/iOS), cấm kéo Firebase SDK vào Desktop làm phình bộ cài > 45 MB. |
| **Hạ tầng VPS 2 GB** | Full Go `Prometheus Server` + `Alertmanager` + `Grafana`, `Node.js` (cho Mediasoup), `Redis` (ở GĐ1–GĐ3), `Electron` | Vỡ trần Peak RSS 1.400 MB trên VPS 2 GB hoặc 120 MB RAM trên Desktop Client. |
| **Linux AppImage Bundling** | Đóng gói cứng `libpipewire`, `libspa`, `xdg-desktop-portal` vào trong `.AppImage` | Gây lệch ABI với daemon PipeWire của máy chủ Ubuntu 24.04/Debian 12 (`US-030`, `HRK-02`). |

### 4.2. Kiểm soát Kích thước Bộ cài (Binary Size & Build Profile Policy)

Mọi cấu hình Release build trong `Cargo.toml` gốc bắt buộc áp dụng profile tinh gọn sau để đạt chuẩn ngân sách bộ cài (`≤ 20 MB` Mobile GĐ1 / `≤ 35 MB` Mobile GĐ2–4 per-ABI; `≤ 45 MB` Desktop; `≤ 75 MB` AppImage):

```toml
[profile.release]
opt-level = "z"        # Ưu tiên kích thước nhỏ cho core-sdk; server dùng opt-level = 3
lto = "thin"           # Tối ưu liên kết loại mã chết, giữ thời gian build CI hợp lý
codegen-units = 1      # Giảm kích thước binary tối đa
strip = "symbols"      # Loại debug symbols khỏi binary phát hành (lưu bản debuginfo riêng cho symbolicate)
panic = "abort"        # Cắt bảng unwind (giảm ~10–15% binary size, bắt buộc zero-panic ở production)
```

- **Flutter Release**: Bắt buộc `--split-per-abi` (Android), `--obfuscate --split-debug-info=...` (Mobile), và `--tree-shake-icons` trên cả 5 OS.

---

## 5. Khung Cấu Trúc Monorepo Đề Xuất Cho `agile-architect` & `agile-scrum-master`

```text
chat_videocall/
├── .editorconfig
├── rustfmt.toml
├── clippy.toml
├── analysis_options.yaml
├── Cargo.toml                 # Rust Workspace root ([workspace.lints], [workspace.dependencies])
├── proto/                     # Protobuf v3 wire schemas + crate `chat-proto` dùng chung Server & Client
├── server/
│   ├── gateway/               # Axum HTTP/2 + Binary WS Gateway + Auth + Rate Limit + S3 Presigned
│   ├── sync-engine/           # Seq_id, Partition TTL GC, Tombstone, timeline_epoch
│   ├── sfu-node/              # (GĐ3, ADR-009) chat-sfu-node Pure-Rust SFU Router sau trait SfuMediaBackend
│   └── admin-cli/             # (GĐ1a) CLI vận hành cục bộ (kick_user, stats, reload, reset_pw)
├── core-sdk/                  # Shared Rust Client Core (SQLite WAL/FTS5 vi_norm, WSS, Outbox, FRB v2)
├── client/                    # Flutter 5-OS Application
│   ├── lib/                   # Riverpod UI (.adaptive) + go_router + Native Texture bridges
│   ├── ios/                   # Native Swift PushKit/CallKit bridge (+ GĐ4 NSE spool writer)
│   ├── android/               # Native Kotlin Android 14+ FGS/ConnectionService/FCM bridge
│   ├── linux/                 # Wayland xdg-activation + org.freedesktop.Notifications + AppImage/.deb scripts
│   ├── macos/                 # TCC Screen Recording preflight + Hardened Runtime entitlements
│   └── windows/               # Per-Monitor DPI v2 manifest + WGC + Firewall installer rules
├── deploy/                    # Nginx 1.30.7+ L4 SNI config, coturn.conf, systemd units, docker-compose
└── docs/                      # Tài liệu Discovery, Backlog, System Design, Sprint & QA
```
