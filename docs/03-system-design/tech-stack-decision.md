# Quyết Định Công Nghệ & Chính Sách Phụ Thuộc (`tech-stack-decision.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (5 OS)
- **Chặng**: Chặng 2–3 — Tech Stack, Kiến trúc, Contracts & Sprint Delta (GĐ1–GĐ4)
- **Vai trò sở hữu**: `agile-tech-lead` (Principal Tech Lead & Engineering Standards Owner)
- **Cập nhật lần cuối**: 2026-11-24
- **Căn cứ bắt buộc**: `A1`–`A4`, `G1-D1`..`G1-D4`, `G3-P3-D2` ([agile-state.md](file:///D:/Project/Idea/chat_videocall/docs/04-sprint-management/agile-state.md)), `NFR-01`..`NFR-05` ([production-readiness-requirements.md](file:///D:/Project/Idea/chat_videocall/docs/01-discovery/production-readiness-requirements.md)), `ADR-001`..`ADR-010` ([architecture-decision-record.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/architecture-decision-record.md)), [reference-systems-benchmark.md](file:///D:/Project/Idea/chat_videocall/docs/01-discovery/reference-systems-benchmark.md) và Guardrails §5 ([gate-1-critique.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/critique-reviews/gate-1-critique.md)).

---

## 1. Triết Lý Lựa Chọn Công Nghệ & Ràng Buộc Nền Tảng

Mọi lựa chọn Compiler, SDK, Framework và thư viện trong tài liệu này bắt buộc tuân thủ 5 nguyên tắc cứng:
1. **Không GC Spike — Kiểm soát RAM tuyệt đối (`A1`, `NFR-04`)**: Backend & Client Core viết bằng **Rust** để vận hành mượt trên **VPS 2 GB RAM** ở GĐ1–GĐ2 (Peak RSS ≤ 1.400 MB / 68,4%), nâng lên **VPS 4 GB RAM** ở GĐ3 khi bật SFU (Peak RSS ≤ 3.000 MB / 73,2%), mở rộng ngang **100k+ người dùng** ở GĐ4 (`10.000–25.000 WS/node`) và đạt RAM Client Idle ≤ 120 MB (Desktop) / ≤ 90 MB (Mobile).
2. **Đơn nhất, `100%` Offline `Cargo.lock` & Không trùng lặp (Single Responsibility Library)**: Mỗi chức năng (HTTP client, DB driver, Serialization, State Management, Logging, Crypto, Testing) chỉ có **duy nhất 1 thư viện chuẩn** trong toàn bộ codebase để giữ bộ cài nhỏ gọn (Mobile per-ABI ≤ 20 MB GĐ1 / ≤ 35 MB GĐ2–GĐ4; Desktop ≤ 45 MB; Linux `AppImage` ≤ 75 MB). Ở **GĐ4 (`ADR-010`)**, chỉ sử dụng các crate **đã có sẵn trong `Cargo.lock`** (khai báo vào `[workspace.dependencies]` tại `WP-32`, `0` tải crate ngoài mới) và giữ `0` sửa đổi `client/pubspec.yaml`.
3. **Pure-Rust TLS/QUIC & `0` OpenSSL Vĩnh Viễn**: Dùng thống nhất `rustls` + `quinn` (`ring` provider) xuyên suốt Server và `core-sdk`, **loại bỏ vĩnh viễn `openssl`/`openssl-sys`/`bundled-sqlcipher-vendored-openssl`** trên cả 4 giai đoạn (tránh lệch ABI trên 5 OS và giữ biên dịch chéo gọn nhẹ); **cấm** cài `aws-sdk-s3` nặng nề, dùng Presigned URL siêu nhẹ qua `rusty-s3` + `reqwest` theo quyết định `G1-D2`.
4. **Local-First Single Owner & Pure-Rust Encrypting SQLite VFS GĐ4 (`A2`, `G1-D4`, `ADR-010`)**: Toàn bộ SQLite (`WAL` + `FTS5` custom Vietnamese tokenizer `đ/Đ → d`) do `core-sdk` sở hữu độc quyền trong private sandbox, bọc qua `DbConnectionFactory`. Ở **GĐ4**, mã hóa toàn bộ DB bằng **Pure-Rust Encrypting VFS Shim (`core-sdk/src/storage/encrypted_vfs.rs`, `<= 320` dòng)** dùng `ChaCha20` + `HKDF-SHA256` + sidecar `.keymeta` AEAD (`ring::aead::CHACHA20_POLY1305`) kèm Encrypt-in-Place migration (không dùng `bundled-sqlcipher-vendored-openssl`), giữ nguyên `WAL`, `SqliteReadOnlyPool` và `FTS5` `vi_norm` (`P95 <= 30 ms` 100k tin).
5. **Chính quy 5 OS & Chuỗi Cung Ứng An Toàn (`A4`, `G1-D4`, `SEC-G2-L01..L03`)**: Toàn bộ stack hỗ trợ biên dịch chéo (`compile check`) đủ 5 OS ngay từ GĐ1a và hoàn tất đóng gói/ký số 5 OS, ghim SHA256 digest container, ghim commit SHA GitHub Actions (`permissions: contents: read`) và AEAD backup (`admin-cli backup-seal/open`) ở GĐ4.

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
| **Async Runtime** | `tokio` | `1.54.1` | `["rt-multi-thread", "macros", "net", "signal", "sync", "time"]` *(Cấm bật `"full"`)* |
| **HTTP/2 & WebSocket** | `axum` | `0.8.9` | `["ws", "http2", "macros", "multipart", "json", "query", "tokio"]` + `tower = "0.5.3"`, `tower-http = "0.7.1"` (`trace`, `limit`, `timeout`, `cors`, `set-header`) |
| **Truyền tải QUIC (GĐ4 — `US-045`)** | `quinn` | `0.11.12` | Có sẵn trong `Cargo.lock` (`quinn-proto 0.11.19` + `quinn-udp 0.5.16` + `rustls 0.23.46` `ring` provider, `0` OpenSSL); listener UDP QUIC trên `chat-gateway` dùng chung framing `chat-proto`, hỗ trợ 0-RTT & fallback WSS `<= 2.000 ms` |
| **Binary Serialization** | `prost` / `prost-build` | `0.14.6` | Dùng chung crate `proto/` với `core-sdk`; hỗ trợ `protocol_version` negotiation & 10 lệnh `SfuControlAction` (bổ sung `CLOSE_PRODUCER` ở GĐ4) |
| **Nén Payload Delta** | `zstd` | `0.14.4` | Nén mức `3` cho gói Delta Sync / Snapshot ≥ 1 KB; bỏ qua khung chat đơn < 512 B |
| **PostgreSQL Driver** | `sqlx` | `0.9.1` | `["postgres", "runtime-tokio", "tls-rustls-ring-webpki", "macros", "uuid", "chrono", "migrate"]`; pool `max_connections = 20` (VPS 2 GB) / `25` (VPS 4 GB); `SQLX_OFFLINE=true` trên CI; GĐ4 bổ sung `ShardRouter` (`conversation_id`) + `ReadReplicaSelector` (`US-044`) |
| **Băm mật khẩu** | `argon2` | `0.6.0` | `Argon2id` (`m_cost=32768` KiB, `t_cost=2`, `p_cost=1`) bọc bởi `tokio::sync::Semaphore` cứng **`2` luồng (64 MB)** trên VPS 2 GB / **`3–4` luồng** trên VPS 4 GB, chạy qua `spawn_blocking` |
| **Xác thực Token & AEAD Backup (GĐ4)** | `jsonwebtoken`, `ed25519-dalek`, `ring`, `hkdf`, `rand` | `11.1.0`, `3.0.0`, `0.17.14`, `0.13.0`, `0.10.4` | Khóa cứng **`Algorithm::EdDSA`** (Access Token 15m + Call Join Token ≤ 5m); Refresh Token 32-byte CSPRNG `OsRng` băm `sha2 0.11.1` lưu DB + rotation; GĐ4 dùng `ring::aead::CHACHA20_POLY1305` + `hkdf 0.13.0` cho `admin-cli backup-seal/open` (`SEC-G2-L03`) |
| **Cache `revoked_sessions`** | `moka` | `0.12.16` | `["sync"]`, `max_capacity = 50_000` (~3–4 MB RAM), `time_to_live = 900s` (15 phút); middleware bắt buộc trên **CẢ WebSocket, QUIC và mọi HTTP REST API**; GĐ4 đồng bộ xuyên node qua `ClusterBroker` |
| **Mở rộng Cụm `100k+` (GĐ4 — `US-043`)** | **`ClusterBroker` TCP Pub/Sub + `SingleflightCoalescer`** | Nội bộ `server/sync-engine/` (`0` crate ngoài mới) | Cài đặt sau trait `MessageBroker` hiện có (100% Pure-Rust `tokio`, `P95 <= 200 ms`, `10k–25k WS/node`, `>= 99,9%` rolling drain; giữ trait sạch sẵn sàng cắm NATS JetStream / Redis Streams); `SingleflightCoalescer` gộp `500 -> 1` truy vấn DB phòng nóng |
| **Rate Limiter (GCRA)** | `governor` | `0.10.4` | Keyed GCRA in-memory (IP / `user_id`), chạy tác vụ nền dọn key hết hạn mỗi 60s (`retain_recent` + `shrink_to_fit`) bảo đảm bounded memory |
| **Object Storage S3/R2 (`G1-D2`)** | `rusty-s3` + `reqwest` | `0.12.0` + `0.13.5` | Bọc sau trait **`ObjectStorage`** (`S3PresignedStorage` cho R2/S3/MinIO + `LocalFsStorage` cho dev/test); `reqwest` dùng `default-features = false, features = ["rustls", "http2", "stream", "json"]` (tái sử dụng cho APNs/FCM Push & WAL archive S3 `RPO <= 15m`!) |
| **Kiểm tra Magic Bytes** | `infer` | `0.22.0` | Kiểm tra magic bytes trên 8 KB đầu của tệp tải lên; server **không** decode bitmap ảnh |
| **Logging Zero-PII** | `tracing` + `tracing-subscriber` | `0.1.44` + `0.3.23` | `["json", "env-filter", "fmt"]`; xuất JSON ra `stdout/stderr` xoay vòng ≤ 500 MB |
| **Metrics OpenMetrics** | `metrics` + `metrics-exporter-prometheus` | `0.24.6` + `0.18.3` | Xuất `/metrics` trên cổng nội bộ (≤ 80 MB RAM VPS 2 GB); GĐ4 bổ sung đường nhận Remote Client Telemetry Opt-in Zero-PII tách khỏi đường nóng chat (`US-043`) |
| **Hot Reload & CLI** | `arc-swap` + `clap` | `1.9.5` + `4.6.9` | `SIGHUP` nạp lại `RuntimeConfig` lock-free (TTL 7–30 ngày, rate limit, drain flag); `clap` cho Admin CLI (`kick_user`, `revoke_device`, `reset_password`, `stats`, và GĐ4 `backup-seal`/`backup-open`) |
| **Error, ID & Time** | `thiserror`, `uuid`, `chrono`, `zeroize` | `2.0.21`, `1.29.3`, `0.4.45`, `1.9.2` | `AppError` chuẩn hóa; `uuid` (`v4`, `v7`, `serde`); `chrono` (`clock`, `std`, `serde`); `zeroize` xóa khóa nhạy cảm khỏi RAM |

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
| **STUN / TURN Relay (GĐ2+ / GĐ4 Geo & IP-Binding)** | **`coturn`** | **`4.19.2+`** *(ghim SHA256 digest ảnh container ở GĐ4)* | UDP/TCP `3478` + TLS loopback `5349` (nhận lưu lượng SNI từ Nginx cổng 443); `use-auth-secret` (ephemeral HMAC TTL 12–24h), `max-bps=3000000`, `user-quota=4`, chặn tuyệt đối dải IP nội bộ/RFC1918/IPv6 (`denied-peer-ip`), GĐ4 bổ sung **TURN IP-binding (`SEC-G2-L01`)** & điều hướng đa vùng qua `RegionMediaDirectory` (`<= 30s` failover, `US-044`). Peak RSS ≤ 150 MB (VPS 2 GB) / ≤ 250 MB (VPS 4 GB). |
| **SFU Media Server (GĐ3–GĐ4 — `ADR-009`, `ADR-010`)** | **`chat-sfu-node` (`SfuRouterBackend` Pure-Rust sau trait `SfuMediaBackend`)** | **Workspace crate `server/sfu-node` (`#![forbid(unsafe_code)]`, `0` crate ngoài mới)** | **Cập nhật theo `ADR-009` & `ADR-010`**: chỉ dùng crate có sẵn trong `[workspace.dependencies]` (`0` OpenSSL, `0` Node.js, không đòi hỏi `C++20`/`Meson` trên Windows MSVC hay runner 5 OS). Chạy `tokio::net::UdpSocket` (`40000..=49999`), đọc tối thiểu RTP header 12-byte RFC 3550 + Audio-Level RFC 8285/6464 + SVC (`spatial`/`temporal 0..=2`), định tuyến SRTP/SFrame **0% giải mã payload** (`US-033`); giới hạn cứng `MAX_ROOMS=10`, `MAX_PEERS_PER_ROOM=16`; GĐ4 mở rộng lệnh thứ 10 **`SfuControlAction::CloseProducer` (`CLOSE_PRODUCER`)** và **`RegionMediaDirectory`** (`<= 30s` failover đa vùng, `US-044`); Peak RSS SFU ≤ 650 MB trong tổng ngân sách **VPS 4 GB RAM (`Peak RSS ≤ 3.000 MB` / 73,2%)**. |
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
| **SQLite Local-First & Mã hóa GĐ4 (`G1-D4`, `ADR-010`)** | `rusqlite` + **Pure-Rust Encrypting VFS Shim** (`encrypted_vfs.rs` `<= 320` dòng) | `0.43.0` (`libsqlite3-sys 0.40.0`) | Giữ thống nhất `features = ["bundled", "modern_sqlite", "limits"]` xuyên suốt GĐ1–GĐ4 (**KHÔNG dùng `bundled-sqlcipher-vendored-openssl`**, `0` OpenSSL). Ở **GĐ4 (`US-032`)**, kích hoạt VFS shim `core-sdk/src/storage/encrypted_vfs.rs` (`chacha20 0.10.2` + `hkdf 0.13.0` + sidecar `.keymeta` `ring::aead::CHACHA20_POLY1305`) mã hóa trang `4096` byte `MAIN_DB`, payload khung `-wal` và journal, kèm **Encrypt-in-Place migration** trong **`DbConnectionFactory`**; giữ nguyên `WAL`, `SqliteReadOnlyPool` và `FTS5` `vi_norm` (`P95 <= 30 ms` Desktop / `<= 60 ms` Mobile @ 100k tin). |
| **Read-Only Connection Pool** | **`SqliteReadOnlyPool` nội bộ** *(không dùng `r2d2`/`r2d2_sqlite`)* | `core-sdk/src/storage/reader/` | Pool nội bộ siêu gọn (safe Rust dùng `tokio::sync::Semaphore` + `Mutex<Vec<rusqlite::Connection>>` + `tokio::task::spawn_blocking`), cấp phát 2–4 kết nối chỉ đọc (`SQLITE_OPEN_READ_ONLY`, `PRAGMA query_only = ON`) trực tiếp qua `DbConnectionFactory` trên đúng phiên bản duy nhất `rusqlite 0.43.0` — tương thích 100% với Encrypting VFS Shim ở GĐ4. |
| **Custom FTS5 Vietnamese Tokenizer** | `unicode-normalization` + `rusqlite::ffi` | `0.1.26` | Đăng ký tokenizer `vi_norm` qua `fts5_api` (`xCreate`/`xDelete`/`xTokenize`): NFD khử dấu thanh/mũ + ánh xạ trực tiếp **`đ/Đ (U+0111/U+0110) → d`** + hạ chữ thường ngay trên luồng tokenize của bảng **FTS5 External Content (`content='messages'`)** — không lưu nhân đôi cột văn bản không dấu. |
| **Mật mã E2EE, SFrame, Backup & LAN Transfer (GĐ4 — `US-032`, `US-033`)** | `ring`, `chacha20`, `hkdf`, `curve25519-dalek`, `ed25519-dalek`, `argon2`, `zeroize`, `rand` | `0.17.14`, `0.10.2`, `0.13.0`, `5.0.0`, `3.0.0`, `0.6.0`, `1.9.2`, `0.10.4` | **`100%` có sẵn trong `Cargo.lock`** (`0` tải crate ngoài mới, `0` OpenSSL; khai báo ở `[workspace.dependencies]` tại `WP-32`). Safe Rust `X3DH` + `Double Ratchet` + `Sender Keys` + 60-digit Safety Number + SFrame + `ingest_ios_nse_spool` (`core-sdk/src/e2ee/`); Backup/LAN TCP chunk `64 KiB` (`Argon2id` + `ChaCha20-Poly1305` + QR `X25519`/SAS + `resume_from_chunk` từ `60%` trong `core-sdk/src/backup_transfer/`). |
| **Truyền tải QUIC & Smart Heartbeat (GĐ4 — `US-045`)** | `quinn` + `tokio-tungstenite` + `rustls` | `0.11.12` + `0.30.0` + `0.23.46` | `quinn 0.11.12` (`rustls` ring provider, 0-RTT, không TCP HoL Blocking) ưu tiên trên mạng mở UDP, tự động **fallback sang WSS/TLS 1.3 (`tokio-tungstenite` `rustls-tls-webpki-roots`) trong `<= 2.000 ms`** nếu UDP bị chặn; tích hợp **Smart Heartbeat Mars (`45s..300s`)** tự hạ về `30s` khi đổi mạng/timeout. |
| **HTTP/2 Media & Auth Client** | `reqwest` | `0.13.5` | `default-features = false, features = ["rustls", "http2", "stream", "json"]` — stream tải lên/xuống S3/R2 Presigned URL hoặc HTTP/2 theo khối ≤ 64 KB trực tiếp từ/vào đĩa (không copy qua FFI); GĐ4 tái dùng cho API E2EE PreKeys, Region Directory và Opt-in Zero-PII Telemetry (`core-sdk/src/telemetry/`). |
| **Wire Protocol & Nén** | `prost` + `zstd` | `0.14.6` + `0.14.4` | Dùng chung crate `proto/` với Backend (Single Source of Truth cho wire contract). |
| **Nén ảnh, Chống Image Bomb & Low-Disk LRU (`US-031`)** | `image` | `0.25.10` | `default-features = false, features = ["jpeg", "png", "webp"]`; kiểm tra `image::image_dimensions()` cho cả ảnh gửi/nhận (`<= 8192 × 8192 px`, thumbnail `<= 1024 × 1024 px`); GĐ4 bổ sung tự động **LRU evict** media/thumbnail cache khi dung lượng trống `< 50 MB` (giữ nguyên 100% tin text SQLite). |
| **Kho khóa 5 OS (`US-005`, `US-032`, `US-033`)** | `keyring` *(Desktop)* + Native Bridge Trait *(Mobile)* | `4.2.0` | Bọc sau trait `SecretStore`: Desktop 3 OS dùng `keyring` (`v1`: Windows DPAPI/Credential Manager, macOS Keychain, Linux `libsecret` kèm fallback RAM-only + cảnh báo); Mobile 2 OS gọi ngược lên Android Keystore / iOS Keychain (và **Keychain Access Group** ở GĐ4 cho iOS NSE spool). Kết hợp `zeroize = "1.9.2"`. |
| **FFI Bridge sang Flutter** | `flutter_rust_bridge` | `2.13.0` | Đồng bộ cứng phiên bản với `flutter_rust_bridge_codegen = "2.13.0"` và package Dart `flutter_rust_bridge: ^2.13.0`. Chỉ truyền Control Plane, DTO gọn và `StreamSink` deltas. |
| **Async Runtime & Utils** | `tokio`, `thiserror`, `uuid`, `chrono`, `tracing` | `1.54.1`, `2.0.21`, `1.29.3`, `0.4.45`, `0.1.44` | `tokio` chỉ bật `["rt-multi-thread", "macros", "sync", "time", "net", "io-util", "fs"]` với số worker thread giới hạn (2 threads trên Mobile / 2–4 trên Desktop) để giữ RAM Idle siêu thấp. |

#### Ma trận Đánh đổi (Trade-off Matrix) — Shared Client `core-sdk`

| Quyết định | Phương án Chọn | Phương án Thay thế | Lý do chọn & Đánh đổi chấp nhận |
| :--- | :--- | :--- | :--- |
| **SQLite Driver & Mã hóa GĐ4 (`ADR-010`)** | **`rusqlite 0.43` + `SqliteReadOnlyPool` nội bộ + Pure-Rust Encrypting VFS Shim (`encrypted_vfs.rs` `<= 320` dòng)** | `bundled-sqlcipher-vendored-openssl`, `r2d2_sqlite`, `sqlx` (SQLite), `drift` (Dart) | Loại bỏ vĩnh viễn phụ thuộc C/Perl OpenSSL (`0` `openssl`/`openssl-sys`), đạt `100%` build offline từ `Cargo.lock`, giữ nguyên `WAL` + `SqliteReadOnlyPool` + `FTS5` `vi_norm` (`P95 <= 30 ms` 100k tin) và giữ bộ cài gọn nhẹ trên 5 OS. Đánh đổi: đăng ký `encrypted_vfs.rs` (`<= 320` dòng) là ngoại lệ `unsafe` C-FFI thứ hai (cùng `fts_vi.rs`) kèm kiểm thử chuyên sâu sai khóa/tamper `.keymeta`/crash WAL. |
| **Lõi E2EE & SFrame (`US-033`, `ADR-010`)** | **100% Safe Rust trên nguyên thủy `Cargo.lock` (`curve25519-dalek 5.0.0`, `ed25519-dalek 3.0.0`, `ring 0.17.14`, `hkdf 0.13.0`, `zeroize 1.9.2`)** | Kéo `libsignal-protocol` / `vodozemac` từ ngoài | Đảm bảo `100%` offline `Cargo.lock`, `#![forbid(unsafe_code)]`, không kéo thêm cây phụ thuộc C/OpenSSL hay lệch phiên bản crate, đồng nhất với SFrame trên `chat-sfu-node` zero-decryption và iOS NSE AEAD spool. Đánh đổi: tự sở hữu bộ kiểm thử vector mật mã, Double Ratchet out-of-order/desync và Sender Keys rotation. |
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
| **Native iOS Call & NSE Spool Bridge (GĐ2–GĐ4)** | **Native Swift** (`PushKit` + `CallKit` + `AVAudioSession` + `NotificationServiceExtension`) | Mã nguồn trong `client/ios/` (`0` package Flutter mới) | Thực thi quy tắc **"Unconditional Report-Then-Immediate-End"** (`US-021`); ở **GĐ4 (`US-033`)**, `NotificationServiceExtension` (`< 24 MB` RAM) đọc khóa từ Keychain Group và **chỉ ghi `append-only AEAD spool files`** trong App Group (**`0` mở SQLite WAL → `0` `0xdead10cc`**), để `core-sdk` `ingest_ios_nse_spool` idempotent khi Main App mở. |
| **Native Android Call & Projection Bridge (GĐ2–GĐ4)** | **Native Kotlin** (`ConnectionService` + `ForegroundService` + `NotificationManager` + `MediaProjection`) | Mã nguồn trong `client/android/app/` | Khai báo & kiểm tra quyền runtime chuẩn Android 14/15 (`phoneCall`, `microphone`, `camera`, `mediaProjection`); tuân thủ đúng trình tự `MediaProjectionManager` consent -> `startForeground(..., FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION)` (`US-029`), kiểm tra `canUseFullScreenIntent()` (`US-022`), và đóng gói split-ABI `<= 35 MB` (`US-031`). |
| **Native Desktop Bridges & Packaging (GĐ2–GĐ4)** | **Linux GIO `GDBus` (`org.freedesktop.portal.ScreenCast` + X11, `xdg-activation`)**, **macOS Swift (`CGPreflightScreenCaptureAccess`, Hardened Runtime + Notarization)**, **Windows C++ (WGC + Per-Monitor DPI v2 + Firewall)** | Mã nguồn trong `client/{linux,macos,windows}/` & `scripts/packaging/` | Giải quyết triệt để 4 bẫy đặc thù Desktop (`US-023`, `US-028`, `US-029`) và xuất bộ cài GĐ4 đạt chuẩn `<= 45 MB` (`.msi`/`.exe`, `.dmg`, `.deb`) / `<= 75 MB` (`AppImage` `RPATH=$ORIGIN/lib`, cấm bundle `libpipewire`/`libdbus`, `US-030`). |
| **Testing & Linting (Dart)** | `flutter_test`, `mocktail`, `flutter_lints` | SDK, `^1.0.5`, `^6.0.0` | `mocktail` không cần `build_runner` (tránh nặng CI); `flutter_lints` + `analysis_options.yaml` strict. Giữ **`0` thay đổi `client/pubspec.yaml`** xuyên suốt GĐ4 (`ADR-010`). |

#### Ma trận Đánh đổi (Trade-off Matrix) — Flutter Client

| Quyết định | Phương án Chọn | Phương án Thay thế | Lý do chọn & Đánh đổi chấp nhận |
| :--- | :--- | :--- | :--- |
| **State Management** | **`flutter_riverpod 3.x`** | `flutter_bloc`, `provider`, `get` (GetX) | Kết nối tự nhiên với `StreamSink` của FRB v2 qua `StreamProvider.autoDispose`, tối ưu rebuild mịn bằng `ref.select()` (giữ CPU Idle < 0.5–1%), ít boilerplate hơn `bloc` và an toàn biên dịch tuyệt đối (trái ngược GetX). |
| **Platform-Adaptive UI & 5-OS Bridges (`UI-D1`, `ADR-009`, `ADR-010`)** | **Thuần `flutter/material.dart` + `flutter/cupertino.dart` `.adaptive` & Native Bridges (`0` package ngoài `pubspec.yaml`)** | `fluent_ui`, `macos_ui`, kéo plugin QR/WebRTC/Screen Share bên thứ 3 vào `pubspec.yaml` | Tránh phình kích thước bộ cài (`<= 35 MB` Mobile / `<= 45 MB` Desktop), giữ `0` thay đổi `client/pubspec.yaml` xuyên suốt GĐ3–GĐ4, không phụ thuộc plugin cộng đồng gãy trên Android 14+ / Wayland / iOS NSE; đánh đổi là tự duy trì parity bridge native 5 OS dưới `client/{windows,macos,linux,android,ios}/`. |
| **iOS/Android Call & NSE Spool Lifecycle** | **Native Swift (PushKit/CallKit + NSE `< 24 MB` AEAD Spool) + Native Kotlin (Android 14+ FGS/ConnectionService) tự chủ** | Plugin cộng đồng `flutter_callkit_incoming` hoặc mở chung SQLite WAL trong App Group | Kiểm soát 100% quy tắc *"Unconditional Report-Then-Immediate-End"*, tuân thủ Android 14/15 FGS và đảm bảo `0` mở SQLite WAL từ iOS NSE (`0` `0xdead10cc`, `0` Jetsam kill). |
| **Model Serialization Dart** | **DTO sinh trực tiếp bởi `flutter_rust_bridge` v2** | `freezed` + `json_serializable` | Loại bỏ hoàn toàn `build_runner` ở tầng UI, không tạo 2 bản sao model trùng lặp, giảm thời gian build và tránh lệch kiểu dữ liệu giữa Rust ↔ Dart. |

---

### 3.5. Tổng Hợp Danh Mục Crate Giai Đoạn 4 (`100%` Offline `Cargo.lock` — `ADR-010`)

Toàn bộ công nghệ mới của Giai đoạn 4 (`US-030`..`US-033`, `US-043`..`US-045`, `CLOSE_PRODUCER`, `SEC-G2-L01..L03`) **chỉ sử dụng các crate đã có sẵn trong `Cargo.lock`**, được nối tường minh vào `[workspace.dependencies]` tại **`WP-32`** (`0` tải crate ngoài mới, `0` OpenSSL, `0` sửa `client/pubspec.yaml`) và đóng băng ngay sau `WP-32` cho toàn bộ Wave 1..Wave 4:

| Crate (Đã có trong `Cargo.lock`) | Phiên bản chốt | Phạm vi sử dụng duy nhất được phê duyệt trong GĐ4 (`ADR-010`) |
| :--- | :---: | :--- |
| **`ring`** | `0.17.14` | `ring::aead::CHACHA20_POLY1305` (niêm phong `.keymeta`, Backup/LAN `64 KiB` chunks, E2EE Double Ratchet/Sender Keys/SFrame, iOS NSE spool, `admin-cli backup-seal/open`), `SystemRandom`, crypto provider cho `rustls`/`quinn` |
| **`chacha20`** | `0.10.2` | Mã hóa dòng trang `4096` byte (`MAIN_DB`, `-wal` payload, journal) trong `core-sdk/src/storage/encrypted_vfs.rs` (`<= 320` dòng) |
| **`hkdf`** | `0.13.0` | `HKDF-SHA256` (cùng `sha2 0.11.1` / `hmac 0.13.0`) dẫn xuất khóa trang VFS, X3DH, Double Ratchet, Sender Keys, SFrame, khóa phiên LAN Transfer và khóa Backup |
| **`curve25519-dalek`** | `5.0.0` | Montgomery `X25519` Diffie-Hellman cho X3DH, Double Ratchet DH ratchet và ghép đôi QR LAN Transfer |
| **`ed25519-dalek`** | `3.0.0` | Identity Key E2EE, ký/xác minh Signed PreKey, tiếp tục ký EdDSA JWT & `CallJoinToken` |
| **`argon2`** | `0.6.0` | `Argon2id` KDF cho mật khẩu khôi phục Encrypted Local Backup (`US-032`) và băm mật khẩu người dùng |
| **`quinn`** | `0.11.12` | Truyền tải QUIC 0-RTT (cùng `quinn-proto 0.11.19` + `quinn-udp 0.5.16` + `rustls 0.23.46`) cho `core-sdk` & `chat-gateway`, fallback WSS `<= 2.000 ms` (`US-045`) |
| **`zeroize`** | `1.9.2` | Xóa trắng tự động mọi DEK, khóa VFS, ratchet chain/root key, passphrase và prekey secret ngay khi giải phóng |
| **`rand`** | `0.10.4` | CSPRNG `OsRng` thống nhất cho mọi thao tác sinh khóa, nonce, salt, SAS/Safety entropy (`SEC-G2-L02`) |

---

## 4. Chính Sách Quản Lý Phụ Thuộc (Dependency Policy — Được Phép & Bị Cấm)

Mọi Developer (kể cả AI agents) **bắt buộc tuân thủ** bảng dưới đây. Mọi đề xuất thêm crate/package mới ngoài danh mục phải có lý do đo lường được (kích thước binary, RAM, CVE) và được `agile-tech-lead` phê duyệt.

### 4.1. Danh sách Bị Cấm Tuyệt Đối (Forbidden Dependencies) & Ngoại Lệ `unsafe`

| Hạng mục | Thư viện / Công cụ BỊ CẤM | Lý do cấm & Phương án thay thế bắt buộc |
| :--- | :--- | :--- |
| **Rust — OpenSSL / Native TLS (`0` OpenSSL vĩnh viễn)** | `openssl`, `openssl-sys`, `native-tls`, `reqwest` với `default-tls`, **`bundled-sqlcipher-vendored-openssl`** *(bãi bỏ hoàn toàn ngoại lệ cũ từ GĐ4 theo `ADR-010`)* | Gây lỗi biên dịch chéo, kéo C/Perl OpenSSL và xung đột ABI trên Linux `AppImage`/Android/iOS/Windows. **Thay thế**: `rustls` (`ring` provider) + `quinn 0.11.12` cho TLS/QUIC và **Pure-Rust Encrypting SQLite VFS Shim** (`core-sdk/src/storage/encrypted_vfs.rs` dùng `chacha20` + `hkdf` + `.keymeta` `ring::aead::CHACHA20_POLY1305`) cho `US-032`. |
| **Rust — S3 Bloat SDK** | `aws-sdk-s3`, `aws-config` | Tăng +15–25 MB binary, >100 crate phụ thuộc, tốn RAM & thời gian build CI. **Thay thế**: `rusty-s3` + `reqwest` sau trait `ObjectStorage`. |
| **Rust — Trùng HTTP / Async / ORM / Pool** | `surf`, `ureq`, `isahc`, `async-std`, `smol`, `actix-web`, `diesel`, `sea-orm`, `r2d2`, `r2d2_sqlite`, `hyper` trực tiếp cho client | Gây trùng lặp runtime/TLS stack, đội kích thước bộ cài; đặc biệt `r2d2_sqlite` gây xung đột biên dịch `links = "sqlite3"` với `rusqlite 0.43`. **Thay thế**: `tokio` + `axum` (Server) + `reqwest` (HTTP client) + `sqlx` (Postgres) + `rusqlite 0.43` cùng `SqliteReadOnlyPool` nội bộ (Client SQLite). |
| **Rust — Tải Crate Ngoài `Cargo.lock` (GĐ4)** | Mọi crate ngoài chưa có sẵn trong `Cargo.lock` (ví dụ `libsignal-protocol`, `async-nats`, `redis`, `age`) | Phá vỡ ràng buộc `100%` offline `Cargo.lock` của `G3-P3-D2` / `ADR-010`. **Thay thế**: 9 crate mật mã/QUIC sẵn trong `Cargo.lock` (§3.5) + `ClusterBroker` TCP Pub/Sub sau trait `MessageBroker` + `admin-cli backup-seal/open` AEAD. |
| **Rust — Kênh không giới hạn** | `tokio::sync::mpsc::unbounded_channel` trên luồng WebSocket/Media *(khóa cứng mức AST trong `clippy.toml`)* | Nguyên nhân số 1 gây OOM VPS 2 GB/4 GB khi gặp Slow Consumer. **Thay thế**: Byte-budgeted bounded queue (`64–128 KB/conn`) + Global Cap. |
| **Rust — Log / Crypto lỗi thời & Không kiểm soát** | `log` + `env_logger` (làm logger chính), `md5`, `sha1` (cho password/token/E2EE), `bcrypt`, `ring` ngoài phạm vi được duyệt trong `ADR-010` §3.5, sinh khóa bí mật không dùng CSPRNG `OsRng` (`SEC-G2-L02`), mã hóa backup không có AEAD (`SEC-G2-L03`) | Phải dùng `tracing` (JSON Zero-PII), `argon2` (`Argon2id`), `ed25519-dalek`, `curve25519-dalek`, `hkdf`, `chacha20`, `ring::aead::CHACHA20_POLY1305` (được phép có kiểm soát từ GĐ4 theo `ADR-010`), `zeroize` và `OsRng`. *(Lưu ý: `coturn` dùng HMAC-SHA1 theo chuẩn RFC 5389/5769 chỉ riêng cho TURN REST API ephemeral credential).* |
| **Rust — `unsafe_code` Ngoài Danh Mục Duyệt** | Mọi `unsafe` / `#[allow(unsafe_code)]` ngoài danh sách trắng của `scripts/check-dependency-policy.{ps1,sh}` | Toàn bộ `server/*` bật `#![forbid(unsafe_code)]`. Trong `core-sdk/`, **CHỈ 2 tệp C-FFI được phép** dùng `unsafe` cô lập: **`core-sdk/src/storage/fts_vi.rs`** và **`core-sdk/src/storage/encrypted_vfs.rs`** (`<= 320` dòng, đăng ký tại `WP-32`), cùng tệp sinh tự động `core-sdk/src/frb_generated*.rs`. Mọi module khác (`e2ee`, `backup_transfer`, `telemetry`, `transport`, `sfu`, ...) phải là `100%` Safe Rust. |
| **Dart/Flutter — Trùng State Management** | `get` (GetX), `flutter_bloc`, `bloc`, `provider`, `mobx`, `signals` | Cấm tuyệt đối trộn 2 thư viện State Management; GetX phá vỡ kiến trúc testing & vòng đời Widget. **Thay thế**: Duy nhất `flutter_riverpod`. |
| **Dart/Flutter — Mở DB / Mạng trực tiếp** | `sqflite`, `drift`, `hive`, `isar`, `objectbox`, `dio`, `http`, `web_socket_channel` | **Vi phạm nghiêm trọng `A2` & `A4`**: Dart tuyệt đối không được mở SQLite (gây `SQLITE_BUSY` / crash `0xdead10cc` trên iOS) và không được mở socket/HTTP nghiệp vụ song song với `core-sdk`. Toàn bộ lưu trữ & mạng đi qua `core-sdk` Rust! |
| **Dart/Flutter — Codegen dư thừa & Bloat** | `freezed`, `json_serializable`, `injectable`, `firebase_core` trên Desktop, thêm plugin vào `client/pubspec.yaml` ở GĐ3–GĐ4 | DTO đã do FRB v2 sinh; `firebase_messaging` chỉ gắn cho Mobile (Android/iOS), cấm kéo Firebase SDK vào Desktop làm phình bộ cài > 45 MB; giữ `0` thay đổi `client/pubspec.yaml` ở GĐ4. |
| **Hạ tầng VPS & Supply Chain (`SEC-G2-L01..L02`)** | Full Go `Prometheus Server` + `Alertmanager` + `Grafana` trên VPS 2 GB, `Node.js` (cho Mediasoup), `Electron`, container image thả nổi không ghim SHA256 digest ở phát hành, GitHub Actions dùng tag lỏng không ghim commit SHA / thiếu `permissions: contents: read` | Bảo vệ Peak RSS trên VPS 2 GB/4 GB và chống tấn công chuỗi cung ứng CI/CD (`SEC-G2-L01`, `SEC-G2-L02`). |
| **Linux AppImage Bundling (`US-030`)** | Đóng gói cứng **`libpipewire`, `libspa`, `libdbus`, `xdg-desktop-portal`** vào trong `.AppImage` | Gây lệch ABI với daemon PipeWire / D-Bus / XDG Portal của host Ubuntu 22.04/24.04 & Debian 12 (`US-030`, `HRK-02`). Bắt buộc dùng **`RPATH=$ORIGIN/lib`** cho `libcore_sdk.so` và liên kết động với thư viện hệ thống của host. |

### 4.2. Kiểm soát Kích thước Bộ cài & Quản Trị Đĩa (Binary Size, 5-OS Packaging & Low-Disk Policy)

Mọi cấu hình Release build trong `Cargo.toml` gốc bắt buộc áp dụng profile tinh gọn sau để đạt chuẩn ngân sách bộ cài (`≤ 20 MB` Mobile GĐ1 / `≤ 35 MB` Mobile GĐ2–GĐ4 per-ABI; `≤ 45 MB` Desktop `.msi`/`.exe`/`.dmg`/`.deb`; `≤ 75 MB` Linux `AppImage`):

```toml
[profile.release]
opt-level = "z"        # Ưu tiên kích thước nhỏ cho core-sdk; server dùng opt-level = 3
lto = "thin"           # Tối ưu liên kết loại mã chết, giữ thời gian build CI hợp lý
codegen-units = 1      # Giảm kích thước binary tối đa
strip = "symbols"      # Loại debug symbols khỏi binary phát hành (lưu bản debuginfo riêng cho symbolicate)
panic = "abort"        # Cắt bảng unwind (giảm ~10–15% binary size, bắt buộc zero-panic ở production)
```

- **Flutter Release (`US-030`, `US-031`)**: Bắt buộc `--split-per-abi` (Android `arm64-v8a` / `armeabi-v7a`), `--obfuscate --split-debug-info=...` (Mobile), và `--tree-shake-icons` trên cả 5 OS; Desktop ký số Authenticode (Windows + Firewall rule), Hardened Runtime + Apple Notarization + entitlements (`audio-input`, `camera`, `network.client`) trên macOS, `.deb` đủ `Depends:` và `AppImage` (`glibc 2.35`, `RPATH=$ORIGIN/lib`, `0` bundle `libpipewire`/`libspa`/`libdbus`).
- **Low-Disk `< 50 MB` (`US-031`)**: Khi dung lượng trống thiết bị xuống `< 50 MB`, `core-sdk` tự động kích hoạt **LRU eviction** dọn thumbnail/media cache tạm trong `media_cache`, giữ nguyên `100%` tin nhắn văn bản SQLite và cảnh báo UI an toàn.

---

## 5. Khung Cấu Trúc Monorepo Đề Xuất Cho `agile-architect` & `agile-scrum-master`

```text
chat_videocall/
├── .editorconfig
├── rustfmt.toml
├── clippy.toml
├── analysis_options.yaml
├── Cargo.toml                 # Rust Workspace root ([workspace.lints], [workspace.dependencies] — 100% offline Cargo.lock)
├── proto/                     # Protobuf v3 wire schemas + crate `chat-proto` dùng chung Server & Client (GĐ4: +CLOSE_PRODUCER)
├── server/
│   ├── common/                # Config, Security/EdDSA, ObjectStorage S3/LocalFs, ShardRouter/ReadReplicaSelector, RegionMediaDirectory
│   ├── gateway/               # Axum HTTP/2 + Binary WS + QUIC Listener (`quinn`) + Auth + Rate Limit + E2EE PreKeys + Telemetry
│   ├── sync-engine/           # Seq_id, Partition TTL GC, Tombstone, timeline_epoch, ClusterBroker TCP Pub/Sub, SingleflightCoalescer
│   ├── sfu-node/              # (GĐ3–GĐ4) chat-sfu-node Pure-Rust SFU Router (0% decrypt SFrame/SRTP, 10 actions + CLOSE_PRODUCER)
│   └── admin-cli/             # CLI vận hành cục bộ (kick_user, stats, reload, reset_pw, GĐ4 backup-seal/backup-open AEAD)
├── core-sdk/                  # Shared Rust Client Core (SQLite WAL/FTS5 vi_norm + encrypted_vfs.rs, backup_transfer, e2ee, quinn QUIC/WSS, telemetry, FRB v2)
├── client/                    # Flutter 5-OS Application (`0` thay đổi pubspec.yaml ở GĐ3–GĐ4)
│   ├── lib/                   # Riverpod UI (.adaptive) + go_router + Native Texture bridges + E2EE/Backup/Low-Disk/Telemetry UI
│   ├── ios/                   # Native Swift PushKit/CallKit + NotificationServiceExtension (< 24 MB, append-only AEAD spool, 0 WAL)
│   ├── android/               # Native Kotlin Android 14+ FGS/ConnectionService/MediaProjection/FCM bridge
│   ├── linux/                 # Wayland PipeWire Portal + xdg-activation + org.freedesktop.Notifications
│   ├── macos/                 # TCC Screen Recording preflight + Hardened Runtime entitlements
│   └── windows/               # Per-Monitor DPI v2 manifest + WGC + Firewall installer rules
├── scripts/
│   ├── check-dependency-policy.{ps1,sh} # Khóa 0 OpenSSL, <= 400 LOC, VSA/FSD & chỉ 2 ngoại lệ unsafe (fts_vi.rs, encrypted_vfs.rs)
│   └── packaging/             # (GĐ4) Script đóng gói 5 OS (.msi/.exe, .dmg, .deb, AppImage RPATH=$ORIGIN/lib, .apk/.aab/.ipa)
├── deploy/                    # Nginx 1.30.7+ L4 SNI, coturn (TURN IP-binding), docker-compose (SHA256 digest), wal-archive-s3.sh, backup-persistent.sh (AEAD)
└── docs/                      # Tài liệu Discovery, Backlog, System Design, Sprint, Release & QA
```
