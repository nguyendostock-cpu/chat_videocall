# Đặc Tả Yêu Cầu Sẵn Sàng Lên Production (`production-readiness-requirements.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng
- **Chặng**: Chặng 1 — Discovery & Product Backlog *(Đã cập nhật sau Phản biện Gate 1 — Vòng 1)*
- **Vai trò thực hiện**: `agile-researcher`
- **Cập nhật lần cuối**: 2026-11-21
- **Căn cứ quyết định nền tảng**: `A1` (1 VPS 2–4 GB RAM → 100k+ users), `A2` (Local-First SQLite WAL/FTS5 + Server TTL 7–30 ngày), `A3` (1-1 P2P + 3–16 SFU + Screen Share), `A4` (Shared Rust Core + Flutter 5 OS).

---

## 1. Mục Tiêu Tài Liệu

Định lượng hóa toàn bộ yêu cầu phi chức năng (NFRs), ngưỡng cam kết dịch vụ (SLOs), cơ chế bảo mật, toàn vẹn dữ liệu, giám sát và vận hành tối thiểu **bắt buộc phải chuyển hóa thành User Stories / Acceptance Criteria** để hệ thống chạy ổn định theo **phân tầng phần cứng trung thực trên 1 VPS (2 GB cho GĐ1–GĐ2, 4 GB từ GĐ3 bật SFU)** và mở rộng an toàn lên **100.000+ người dùng** mà không phải đập đi xây lại.

---

## 2. Ngưỡng Hiệu Năng, Tài Nguyên & SLO Định Lượng

### 2.1. Ngân sách Tài nguyên Client (5 Hệ điều hành — Quyết định A4)

* **Chuẩn chỉ số đo RAM Client bắt buộc (tránh đo RSS thô dính bộ nhớ dùng chung GPU/GTK)**:
  * **Android**: `PSS` (Proportional Set Size qua `dumpsys meminfo`).
  * **iOS / macOS**: `phys_footprint` (Xcode Instruments / `task_vm_info`).
  * **Windows**: `Private Working Set` (Performance Monitor / ETW).
  * **Linux (Ubuntu/Debian)**: `Pss` đọc từ `/proc/<pid>/smaps_rollup`.

| Chỉ số | Desktop (Windows / macOS / Ubuntu-Debian) | Mobile (Android / iOS) | Ghi chú đo lường & Kiểm thử CI |
| :--- | :--- | :--- | :--- |
| **RAM khi nghỉ (Idle, đang mở 1 phòng chat)** | **≤ 120 MB** (Mục tiêu tối ưu: 60–100 MB) | **≤ 90 MB** (Mục tiêu tối ưu: 50–80 MB) | Đo theo chuẩn `Private WS` / `Pss` / `phys_footprint` trên cấu hình máy tham chiếu; thấp hơn 3–6x Electron |
| **RAM khi gọi Video nhóm (4–9 người + Screen Share)** | **≤ 320 MB** | **≤ 220 MB** | Giới hạn bộ nhớ decoder nhờ Viewport-aware Subscription |
| **Thời gian Khởi động Lạnh (Cold Start → Hiện hội thoại từ SQLite)** | **≤ 800 ms** (P95) | **≤ 1.000 ms** (P95 trên máy tầm trung) | Đọc trực tiếp SQLite cục bộ, 0ms chờ mạng |
| **Tìm kiếm toàn văn cục bộ (FTS5 trên 100.000 tin nhắn)** | **≤ 30 ms** (P95) | **≤ 60 ms** (P95) | FTS5 external content + phân trang limit 50; **hỗ trợ tiếng Việt có dấu & không dấu bao gồm chuẩn hóa `đ/Đ ↔ d`** |
| **CPU khi Idle (không có cuộc gọi)** | **< 1%** | **< 0.5%** (Background = 0% WebSocket, dùng Push OS) | Không polling timer ngắn; batch UI updates |
| **Tiêu hao pin (Mobile Standby)** | N/A | **CI tự động**: 0 khung mạng & 0 timer đánh thức sau 30s nền; **Release Gate thực địa**: **< 2% pin/24h** | Tách rõ bài kiểm thử tự động trên CI và bài đo thực địa 24h trước phát hành |
| **Dung lượng bộ cài (Download / Installer)** | **≤ 45 MB** (`.msi`, `.deb`, single-arch `.dmg`); riêng **Linux `AppImage` ≤ 75 MB** | **≤ 20 MB** per-ABI (GĐ1 chưa WebRTC) / **≤ 35 MB** per-ABI (GĐ2–GĐ4 có `libwebrtc` + `SQLCipher`) | Split ABI (`arm64-v8a`), `lto=true`, strip symbols; **`AppImage` không đóng gói cứng thư viện xung đột ABI với host PipeWire / XDG Portal** |

### 2.2. Ngân sách Tài nguyên Server Phân Tầng Trung Thực Trên 1 VPS (Peak RSS — Quyết định A1)

Toàn bộ ngân sách dưới đây được tính theo **Peak RSS thực tế dưới tải mục tiêu** (đã tính đủ kernel buffers, send buffers, Argon2id concurrency, Postgres backend processes và media buffers), đảm bảo tổng RAM sử dụng thực tế luôn **< 80%** để tuyệt đối tránh Linux OOM Killer:

#### Cấu hình A — VPS 2 GB RAM (2.048 MB) / 2 vCPU *(GĐ1–GĐ2: Chat + 1-1 P2P/`coturn`, KHÔNG chạy SFU)*
* **Tải mục tiêu**: **≤ 2.000 kết nối WebSocket online**, **100–150 tin nhắn/giây**, **20–30 cuộc gọi 1-1 P2P** đồng thời (~15–20% qua `coturn`).

| Thành phần trên VPS 2 GB | Ngân sách Peak RSS | Ràng buộc kỹ thuật bắt buộc |
| :--- | :---: | :--- |
| **OS Linux + Kernel Buffers + Reverse Proxy L4/L7** | **~300 MB** | Ubuntu LTS + `systemd`/`journald` + Nginx `stream ssl_preread` (hoặc Caddy L4) phân luồng **TLS SNI/ALPN cổng 443** (`chat.<domain>` vs `turn.<domain>`) |
| **Rust Core Server** *(Auth + Gateway + Sync + HTTP/2 Media + TTL GC)* | **≤ 420 MB** | 2k WS (~25–30 MB) + **Slow-Consumer Cap `64–128 KB/conn` & Global WS Send Buffer Cap ≤ 128 MB** + **Argon2id `32 MB × tối đa 2 luồng` (= 64 MB)** + HTTP/2 Streaming I/O (≤ 64 KB/stream) + headroom |
| **PostgreSQL** *(User/Room bền vững + Buffer TTL 7–30 ngày)* | **≤ 450 MB** | `shared_buffers=256MB`, **`max_connections=20–25`** (dùng connection pool chặt trong Rust), `work_mem=4MB` |
| **`coturn` (STUN/TURN Relay — bật từ GĐ2)** | **≤ 150 MB** | Giới hạn băng thông/phiên (`max-bps`) & số allocation/user chống lạm dụng |
| **Observability siêu nhẹ** | **≤ 80 MB** | **Chỉ mở `/metrics` chuẩn OpenMetrics** để scrape từ ngoài (hoặc chạy agent/VictoriaMetrics single-node giới hạn **`-memory.allowedBytes=64MB`**). **Tuyệt đối không chạy full Go Prometheus Server + Alertmanager + Grafana trên VPS 2 GB** |
| **TỔNG PEAK RSS / KHOẢNG ĐỆM AN TOÀN** | **≤ 1.400 MB (68.4%)** | **Khoảng đệm ≥ 648 MB (31.6%)** cho OS Page Cache & đỉnh tải đột biến |

#### Cấu hình B — VPS 4 GB RAM (4.096 MB) / 2–4 vCPU *(GĐ3: Đầy đủ Chat + 1-1 P2P + SFU 5–10 phòng)*
* **Tải mục tiêu**: **≤ 5.000 kết nối WebSocket online**, **150–300 tin nhắn/giây**, **30–50 cuộc gọi 1-1 P2P** và **5–10 phòng SFU (3–16 người + Screen Share)** đồng thời.

| Thành phần trên VPS 4 GB | Ngân sách Peak RSS | Ràng buộc kỹ thuật bắt buộc |
| :--- | :---: | :--- |
| **OS Linux + Kernel UDP Buffers + Reverse Proxy L4/L7** | **~400 MB** | Bổ sung `net.core.rmem_max`/`wmem_max` tối ưu cho UDP WebRTC + L4 TLS SNI cổng 443 |
| **Rust Core Server** | **≤ 700 MB** | 5k WS (~75 MB) + **Slow-Consumer Cap `64–128 KB/conn` & Global WS Send Buffer Cap ≤ 256 MB** + Argon2id `32 MB × tối đa 3–4 luồng` (= 96–128 MB) + HTTP/2 Streaming |
| **PostgreSQL** | **≤ 850 MB** | `shared_buffers=512MB`, `max_connections=25–30` qua Rust pool |
| **SFU (`mediasoup-rs` 1–2 C++ workers)** | **≤ 650 MB** | Không giải mã video; bao gồm jitter/NACK/RTP retransmission buffers cho 5–10 phòng |
| **`coturn` (STUN/TURN Relay ~15–20% fallback)** | **≤ 250 MB** | Hỗ trợ UDP 3478, TCP 3478 và TURN-TLS qua cổng 443 SNI |
| **Observability gọn** | **≤ 150 MB** | `/metrics` scrape từ ngoài hoặc VictoriaMetrics single-node giới hạn `≤ 128 MB` |
| **TỔNG PEAK RSS / KHOẢNG ĐỆM AN TOÀN** | **≤ 3.000 MB (73.2%)** | **Khoảng đệm ≥ 1.096 MB (26.8%)** cho OS Page Cache & Spike Headroom |

#### Ngân sách Ổ Đĩa & Quota Media Cứng (Hard Media Storage Budget — Bắt buộc từ GĐ1)
VPS 2–4 GB phổ thông chỉ có **20–80 GB SSD**. Để ngăn tệp đính kèm làm đầy cứng 100% ổ đĩa gây PostgreSQL PANIC trước khi hết chu kỳ TTL:
* **Trần dung lượng đĩa cục bộ cho Media**: Cố định **≤ 40–50% dung lượng SSD** của VPS (dành tối thiểu 50% cho OS, PostgreSQL + WAL + phân vùng TTL, logs và không gian backup tạm).
* **Quota tải lên theo người dùng**: **≤ 25 MB/tệp**, **≤ 100 MB/ngày/người dùng** (cấu hình được).
* **LRU/FIFO Early Media Eviction**: Khi tỷ lệ chiếm dụng đĩa vượt **75%**, tiến trình GC tự động kích hoạt giải phóng sớm các blob media cũ nhất (ưu tiên giữ nguyên metadata/tin nhắn text) trước hạn TTL để bảo vệ an toàn tuyệt đối cho PostgreSQL.
* **Khuyến nghị triển khai thực tế**: Khuyến nghị mạnh mẽ tách lưu trữ Media Blob sang **Object Storage tương thích S3** (như Cloudflare R2 / MinIO ngoài) qua Presigned URL ngay từ GĐ1 nếu người dùng thường xuyên gửi tệp nặng, chỉ lưu metadata nhẹ trong PostgreSQL của VPS.

#### Kiến trúc Mạng 1 VPS 1 IPv4 — L4 TLS SNI/ALPN Multiplexing (Cổng `TCP 443`)
* Vì trên 1 VPS 1 địa chỉ IPv4 công cộng cả HTTPS/WSS và `coturn` (TURN over TLS 443 vượt tường lửa công ty) đều cần cổng `TCP 443`, Reverse Proxy bắt buộc cấu hình **L4 TLS SNI/ALPN Multiplexing** (ví dụ: Nginx `stream { ssl_preread on; }` hoặc Caddy Layer-4) định tuyến:
  * `chat.<domain>` → Rust Core Gateway (HTTPS + Binary WebSocket + HTTP/2 Media).
  * `turn.<domain>` → `coturn` (TURN over TLS).
  * *(Hoặc cấu hình hạ tầng cấp 2 địa chỉ IPv4 công cộng riêng biệt).*

> **Mục tiêu khi Scale (100.000+ người dùng, 20.000–30.000 kết nối đồng thời)**:
> - **Gateway Nodes (Stateless Rust)**: ~10.000–25.000 kết nối/node (2 vCPU / 2 GB RAM), mở rộng ngang tuyến tính qua NATS/Redis Streams.
> - **Lưu trữ**: Phân mảnh (sharding) theo `conversation_id` hoặc ScyllaDB, duy trì chi phí lưu trữ < 10% so với lưu vĩnh viễn nhờ TTL 7–30 ngày; Media Blob lưu hoàn toàn trên S3/R2 có Lifecycle TTL tự động.
> - **Media Cluster**: Tách riêng cụm SFU + cụm TURN theo khu vực địa lý, tải CPU mỗi core SFU giữ **≤ 70%** để tránh jitter.

### 2.3. SLO Độ trễ Tin nhắn & Khả dụng

| Chỉ số SLO | Mục tiêu MVP (1 VPS 2–4 GB, cùng khu vực) | Mục tiêu Scale (100k+ users) |
| :--- | :--- | :--- |
| **Độ trễ gửi → nhận tin nhắn 1-1 online (End-to-End)** | **P95 ≤ 150 ms** / **P99 ≤ 350 ms** | **P95 ≤ 200 ms** / **P99 ≤ 450 ms** (liên vùng) |
| **Độ trễ phân phối tin nhóm (≤ 50 thành viên online)** | **P95 ≤ 250 ms** / **P99 ≤ 500 ms** | **P95 ≤ 300 ms** / **P99 ≤ 600 ms** |
| **Thời gian đồng bộ Delta khi mở lại app (≤ 200 tin chờ)** | **P95 ≤ 400 ms** | **P95 ≤ 500 ms** |
| **Thời gian thiết lập cuộc gọi (Bấm nhận → Có tiếng)** | **P95 ≤ 1.5 s** (P2P) / **≤ 2.0 s** (TURN/SFU) | **P95 ≤ 1.5 s** (P2P) / **≤ 2.0 s** (SFU) |
| **Mức độ sẵn sàng dịch vụ (Availability)** | **≥ 99.5%** (Downtime bảo trì ≤ 3.6h/tháng) | **≥ 99.9%** (Zero-downtime rolling deploy) |
| **Tỷ lệ mất tin nhắn đã được Server ACK** | **0%** (Durability tuyệt đối trong cửa sổ TTL) | **0%** |

### 2.4. Ngân sách Băng thông & Chất lượng Gọi Thoại / Video (Quyết định A3)

| Chế độ gọi | Codec & Cấu hình tối ưu | Băng thông mục tiêu / chiều | Cơ chế tự bảo vệ khi mạng yếu |
| :--- | :--- | :--- | :--- |
| **Gọi thoại (Audio-only)** | **Opus** (Mono, 20ms frame, **DTX** bật, **In-band FEC** bật; kích hoạt **RED** khi packet loss > 3%) | **16–32 kbps** khi nói; **< 2 kbps** khi im lặng (DTX) | Tự hạ bitrate xuống 12–16 kbps, ưu tiên gói âm thanh (DSCP EF / ưu tiên hàng đợi) |
| **Gọi Video 1-1 (P2P)** | **VP9 / H.264 HW** (360p–720p @ 24–30fps) | **250–900 kbps** (thích ứng GCC) | Mạng < 150 kbps hoặc loss > 8% trong 5 giây → tự chuyển **Audio-first Fallback** (tắt video, giữ thoại trong trẻo) |
| **Gọi nhóm SFU (3–16 người)** | **VP9 SVC (L3T3 / L2T3)** hoặc Simulcast (180p/360p/720p) + **Viewport-aware Subscription** | Upload: **≤ 1.2 Mbps**; Download: **≤ 1.5 Mbps** (chỉ tải lớp 180p cho ô nhỏ, tạm dừng video người ngoài khung nhìn) | Chỉ đăng ký luồng Active Speaker (tối đa 2–4 người đang nói) + tự tắt video nền khi thu nhỏ app |
| **Chia sẻ màn hình (Screen Share)** | **VP9 / H.264** nội dung tĩnh (`contentHint="detail"`, 5–15 fps thay vì 30 fps) | **200–800 kbps** (cực thấp khi slide/code đứng yên) | Ưu tiên độ nét chữ (resolution) hơn tốc độ khung hình (fps) |

---

## 3. Độ Tin Cậy & Toàn Vẹn Dữ Liệu (Reliability & Data Integrity)

### 3.1. Idempotency, Thứ Tự `seq_id`, Phân Tách Bảng Bền Vững & Revocation Tombstone

* **Client-side Outbox & `client_msg_id`**:
  * Trước khi gửi lên mạng, Rust Core ghi tin nhắn vào bảng `outbox` trong SQLite kèm khóa định danh duy nhất **`client_msg_id` (UUIDv7 / ULID)** và trạng thái `PENDING`. Gửi lại khi rớt mạng phải giữ nguyên `client_msg_id`.
* **Server-side Idempotency**:
  * Ràng buộc khóa duy nhất `(conversation_id, sender_id, client_msg_id)` trên server. Khi nhận trùng, server **không chèn mới** mà trả về `ACK` chứa `server_msg_id` và `seq_id` đã cấp trước đó.
* **Tách bạch Mô hình Lưu trữ Server (Khóa toàn vẹn khi xóa Partition TTL)**:
  1. **Bảng Trạng thái Bền vững (Persistent State Tables — KHÔNG bao giờ bị TTL xóa, được Backup đầy đủ)**:
     * `conversations`: Lưu bền vững `(conversation_id, head_seq_id, min_retained_seq_id, timeline_epoch)`.
     * `conversation_members`: Lưu bền vững `(conversation_id, user_id, last_read_seq_id, role)` — bảo đảm bộ đếm chưa đọc (`unread badge`) và quyền thành viên không bao giờ biến mất sau khi xóa phân vùng TTL.
  2. **Bảng Tin nhắn / Sự kiện Phân vùng theo Ngày (TTL Partitioned Tables — 7–30 ngày)**:
     * Lưu nội dung tin nhắn và delta sự kiện; hết TTL bị `DROP PARTITION`.
  3. **Bảng Revocation Tombstone (Lưu siêu nhẹ 90–180 ngày — tương đương Audit Log)**:
     * Lưu bản ghi thu hồi tin nhắn/tệp đính kèm (`conversation_id`, `msg_id`, `revoked_at`, `revoked_by` — chỉ vài chục byte/bản ghi).
     * Khi người dùng thu hồi tin nhắn/tệp: server xóa ngay blob media + cập nhật tombstone; khi thiết bị phụ mở muộn vượt quá TTL 7–30 ngày vẫn đối chiếu bảng Tombstone để **xóa sạch nội dung lẫn chỉ mục FTS5** của tin nhắn nhạy cảm đã thu hồi trên SQLite cục bộ.
* **Khóa chặt Điều kiện Kích hoạt `SYNC_GAP_EXPIRED`**:
  * Khi Client đồng bộ gửi `local_last_seq` cho một hội thoại, Server **CHỈ trả `SYNC_GAP_EXPIRED` khi thỏa mãn ĐỒNG THỜI hai điều kiện**:
    1. **`local_last_seq < head_seq_id`** *(thực sự có tin nhắn mới hơn mốc hiện tại của client)*, **VÀ**
    2. **`local_last_seq + 1 < min_retained_seq_id`** *(một phần tin nhắn mới đó đã rơi ra ngoài cửa sổ TTL bị xóa)*.
  * Nếu phòng im lặng 30 ngày và `local_last_seq == head_seq_id`, dù toàn bộ partition cũ đã bị `DROP`, server trả về `UP_TO_DATE` — **tuyệt đối không báo mất tin giả tạo**.

### 3.2. Retry, Timeout, Circuit Breaker & Backpressure

* **Client Reconnect & Retry**:
  * WebSocket rớt → **Truncated Exponential Backoff + Full Jitter** (500ms → tối đa 30s, ±30% jitter chống bão kết nối *Thundering Herd*).
  * RPC/HTTP có timeout tường minh (Connect ≤ 5s, Read ≤ 10s).
* **Server Slow-Consumer Backpressure & Global Buffer Cap**:
  * Giới hạn hàng đợi gửi mỗi kết nối WebSocket ở mức **`64–128 KB/conn`** (đủ chứa hàng chục khung chat nhị phân ≤ 16 KB/tin nhưng cắt giảm 75% RAM đỉnh so với 512 KB).
  * Áp dụng **Global WS Send Buffer Cap** cho toàn server (**≤ 128 MB trên VPS 2 GB** / **≤ 256 MB trên VPS 4 GB**). Nếu client quá chậm chạm ngưỡng per-conn hoặc hệ thống chạm trần global, server chủ động ngắt kết nối (drop slow consumer) để bảo vệ RAM VPS; client kết nối lại sẽ đồng bộ mượt qua `seq_id`.
* **Circuit Breaker cho dịch vụ ngoài**:
  * Tách biệt luồng gọi APNs/FCM Push và Object Storage bằng Circuit Breaker để lỗi dịch vụ bên thứ 3 không làm treo tiến trình gửi tin nhắn lõi.

### 3.3. Cơ Chế Dọn Rác TTL 7–30 Ngày (TTL GC Job)

* **Chiến lược chuẩn cho Tin nhắn (Daily Partition Drop)**:
  * Phân vùng bảng `messages` theo ngày (`messages_YYYY_MM_DD`). Khi quá hạn TTL (mặc định 14 hoặc 30 ngày), job GC thực thi **`DROP TABLE messages_YYYY_MM_DD`** (< 50 ms, không khóa bảng, không tạo dead tuples, thu hồi đĩa ngay lập tức) và cập nhật `min_retained_seq_id` cho các hội thoại liên quan mà **tuyệt đối không đụng vào bảng bền vững `conversations` / `conversation_members`**.
* **Dọn Media Blob & Early Eviction**:
  * Xóa theo từng lô nhỏ (`BATCH_SIZE = 500–1.000`, nghỉ `100–200 ms` giữa các lô) kèm **Grace Period 24 giờ** cho file upload mồ côi.
  * Tích hợp **LRU/FIFO Early Media Eviction** tự động kích hoạt khi dung lượng SSD vượt **75%**.
* **Bảo trì SQLite phía Client**:
  * Cấu hình `PRAGMA auto_vacuum = INCREMENTAL;` và chạy `PRAGMA incremental_vacuum(200);` + `PRAGMA wal_checkpoint(TRUNCATE);` định kỳ khi app nhàn rỗi hoặc đang sạc pin.

### 3.4. Sao Lưu (Backup), Khôi Phục (`timeline_epoch`) & Tắt Máy Mượt (Graceful Shutdown)

* **Backup & RPO/RTO (MVP trên 1 VPS)**:
  * Backup hàng ngày toàn bộ **Bảng Trạng thái Bền vững** (Tài khoản, Thiết bị, `conversations` gồm `head_seq_id`/`min_retained_seq_id`/`timeline_epoch`, `conversation_members` gồm `last_read_seq_id`, Revocation Tombstone, Audit Log) — **RPO ≤ 24 giờ**, **RTO ≤ 30 phút** cho MVP; nâng lên **RPO ≤ 15 phút** qua WAL archiving sang S3-compatible khi Scale.
  * Kiểm thử khôi phục backup tự động hàng tuần.
* **Cơ chế `timeline_epoch` & `TIMELINE_EPOCH_RESET` (Chống tê liệt đồng bộ sau Restore có `RPO > 0`)**:
  * Nếu VPS hỏng ổ đĩa và được khôi phục từ bản backup có `RPO > 0`, `head_seq_id` của Server sẽ lùi thấp hơn `local_last_seq` của các máy Client đã nhận tin trước khi sự cố xảy ra.
  * Quy trình Restore **bắt buộc tăng `timeline_epoch = timeline_epoch + 1`** trên Server trước khi mở nhận kết nối.
  * Mọi phiên đồng bộ Client đều gửi kèm `(client_epoch, local_last_seq)`. Khi Server phát hiện **`server_epoch > client_epoch`** HOẶC **`local_last_seq > server_head_seq`**, Server trả mã **`TIMELINE_EPOCH_RESET (new_epoch, server_head_seq)`**.
  * Khi nhận `TIMELINE_EPOCH_RESET`, Rust Core của Client **đóng an toàn nhánh lịch sử cục bộ cũ** (giữ nguyên tin nhắn đã có trong SQLite với mã epoch cũ để không đụng khóa chính), chèn dấu mốc khôi phục hệ thống vào UI và đặt lại con trỏ đồng bộ theo `(new_epoch, server_head_seq)` — bảo đảm hệ thống tiếp tục hoạt động trơn tru không bị kẹt.
* **Quy trình Graceful Shutdown (Bắt buộc trên Server)**:
  1. Nhận `SIGTERM` / `SIGINT` → chuyển `/readyz` sang `503` (ngừng nhận kết nối mới).
  2. Gửi khung điều khiển nhị phân `SERVER_DRAINING (reconnect_jitter_ms)` cho toàn bộ client WebSocket để client tự kết nối lại có giãn cách.
  3. Ngừng nhận tin nhắn mới nhưng **hoàn tất ghi & gửi ACK** cho các gói tin đang xử lý (`in-flight`).
  4. Với cuộc gọi SFU (GĐ3+): thông báo `RECONNECT_MEDIA` (hoặc đợi hết grace period tối đa **15–30 giây**).
  5. Flush toàn bộ log, metrics, đóng DB pool sạch sẽ rồi mới thoát tiến trình.

---

## 4. Bảo Mật, Xác Thực, Phân Quyền & Chống Lạm Dụng (Security & Compliance)

### 4.1. Xác Thực, Quản Lý Thiết Bị & Chống Cửa Sổ Mù Thu Hồi (AuthN)

* **Token ngắn hạn + Xoay vòng gắn thiết bị**:
  * **Access Token (JWT Ed25519 / PASETO)**: thời hạn ngắn **15 phút**, chứa `user_id`, `device_id`, `session_ver`.
  * **Refresh Token**: chuỗi ngẫu nhiên mật mã học (lưu hash SHA-256 trên server), thời hạn 30 ngày, **bắt buộc xoay vòng (Refresh Token Rotation)** mỗi lần làm mới và gắn chặt với `device_id`. Phát hiện dùng lại refresh token cũ → thu hồi toàn bộ chuỗi phiên thiết bị đó.
* **Thu hồi Phiên Tức thì (`revoked_sessions` trên CẢ WebSocket & HTTP REST)**:
  * Duy trì bảng **`revoked_sessions`** trong RAM tiến trình Rust với **TTL = 15 phút** (bằng thời hạn tối đa của Access Token — chỉ tốn vài chục byte/phiên bị thu hồi).
  * Mọi yêu cầu đến **cả cổng kết nối WebSocket lẫn mọi HTTP REST API được bảo vệ bằng JWT** (bao gồm API tải tệp đính kèm, đổi mật khẩu, lấy danh sách phòng) **bắt buộc kiểm tra `revoked_sessions`** để đóng hoàn toàn cửa sổ mù 15 phút sau khi người dùng thu hồi thiết bị hoặc Admin chạy `kick_user`.
* **Mật khẩu & Chống Cạn RAM DoS trên VPS Nhỏ**:
  * Hash mật khẩu bằng **Argon2id** được bảo vệ bằng semaphore giới hạn đồng thời chặt chẽ: **`32 MB × tối đa 2 luồng` (= 64 MB trần RAM)** trên VPS 2 GB (và tối đa 3–4 luồng = 96–128 MB trên VPS 4 GB).

### 4.2. Phân Quyền Chi Tiết (RBAC / ABAC)

* **Phạm vi Hội thoại (Conversation-Scoped RBAC)**:
  * Vai trò tối thiểu: `OWNER`, `ADMIN`, `MEMBER`.
  * Mọi hành động (gửi/sửa/thu hồi tin, xem lịch sử delta, thêm/xóa thành viên, khởi tạo/tham gia cuộc gọi, tải tệp đính kèm của phòng) phải xác thực quyền thành viên hợp lệ trên server (chống IDOR).
* **Phạm vi Cuộc gọi & TURN (Scoped Media Capability)**:
  * Client chỉ được vào phòng SFU khi xuất trình **Call Join Token** có chữ ký server giới hạn `(room_id, user_id, device_id, can_publish, can_screen_share, exp ≤ 5 phút)`.
  * Cấp phát thông tin đăng nhập `coturn` bằng **TURN REST API (ephemeral HMAC-SHA1/SHA256 TTL 12–24 giờ)** gắn với `user_id`.

### 4.3. Chống Lạm Dụng, Giới Hạn Tốc Độ & Bảo Mật Tải Tệp 25 MB (Rate Limiting & Media Security)

Áp dụng phòng thủ đa tầng ngay tại tầng Reverse Proxy & Rust Gateway (Token Bucket / GCRA):

| Tầng / Hành động | Ngưỡng giới hạn đề xuất (MVP) | Phản hồi khi vượt ngưỡng |
| :--- | :--- | :--- |
| **Đăng nhập / OTP / Đặt lại mật khẩu (IP & tài khoản)** | ≤ 5 lần/phút/IP; khóa tạm tăng dần sau 5 lần sai | `429 Too Many Requests` + `Retry-After` |
| **Mở kết nối WebSocket (theo IP)** | ≤ 20 kết nối đồng thời/IP | Từ chối bắt tay ở tầng Proxy |
| **Gửi tin nhắn (theo `user_id`)** | 30 tin/10 giây (burst 15); kích thước tối đa 16 KB/tin text | Trả mã lỗi `RATE_LIMITED`; vi phạm liên tục mới ngắt socket |
| **Khởi tạo cuộc gọi / Bấm chuông (Call Invite)** | ≤ 5 cuộc gọi mới/phút/user | Chặn spam ring & tốn quota PushKit/FCM |
| **Tải lên Tệp / Ảnh (Media Upload)** | **≤ 25 MB/tệp**; **≤ 100 MB/ngày/user**; trần tổng đĩa Media ≤ 40–50% SSD | Từ chối ngay ở tầng kiểm tra `Content-Length` / quota trước khi ghi đĩa |
| **Băng thông `coturn` Relay** | `max-bps` mỗi allocation (2–3 Mbps) + giới hạn số allocation/user | Chặn biến TURN server thành proxy tải dữ liệu/DDoS |

#### Quy tắc Bắt buộc Cho Tải Lên / Tải Xuống Tệp Đính Kèm (≤ 25 MB)
1. **Tách Kênh Hoàn Toàn Khỏi WebSocket**: Mọi thao tác tải lên/tải xuống tệp 25 MB bắt buộc đi qua **luồng HTTP/2 Streaming I/O riêng biệt** (hoặc Presigned URL lên Object Storage), tuyệt đối không gửi qua kênh Binary WebSocket chat/signaling để tránh Head-of-Line Blocking và bị ngắt bởi Slow-Consumer.
2. **Streaming I/O Không Giữ File Trong RAM**: Server đọc/ghi luồng tệp theo từng khối nhỏ (**≤ 64 KB buffer/stream**), tuyệt đối không nạp toàn bộ tệp 25 MB vào RAM trước khi ghi đĩa.
3. **Chống Tấn Công Image Decompression Bomb (Pixel Flood)**: Việc nén ảnh & sinh thumbnail thực hiện tại **Client trước khi gửi** kèm kiểm tra header kích thước ảnh đầu vào — **từ chối giải mã bất kỳ ảnh nào có độ phân giải `> 8192 × 8192 px`** trước khi cấp phát bitmap. Server không giải mã ảnh thô trên luồng xử lý chính.
4. **Chống Stored XSS & Malware Delivery**: Server xác thực **Magic Bytes** thực tế của tệp (không tin phần mở rộng hay header `Content-Type` từ client), luôn trả về header **`X-Content-Type-Options: nosniff`** và **`Content-Disposition: attachment`** (trừ whitelist định dạng ảnh an toàn đã xác thực magic bytes).

### 4.4. Bảo Vệ Dữ Liệu Nhạy Cảm, PII & Audit Log

* **Mã hóa truyền tải & lưu trữ**:
  * **In-transit**: Bắt buộc **TLS 1.3** cho HTTP/WSS; **DTLS-SRTP** bắt buộc cho toàn bộ WebRTC P2P/SFU.
  * **At-rest (Client)**: Lưu khóa phiên và khóa DB trong kho khóa OS (**Windows DPAPI / Credential Manager**, **macOS Keychain**, **Linux `libsecret`/Secret Service**, **Android Keystore**, **iOS Keychain**); lộ trình bật **SQLCipher** (GĐ4).
* **Zero-PII Logging**: Nghiêm cấm ghi nội dung tin nhắn, token, mật khẩu, SDP chứa IP cá nhân thô hoặc số điện thoại/email đầy đủ vào log ứng dụng.
* **Audit Log (Lưu bền vững 90–180 ngày)**: Đăng nhập thành công/thất bại, đổi/đặt lại mật khẩu, thêm/xóa thiết bị, đổi quyền thành viên phòng, xóa phòng, chặn/báo cáo người dùng, xóa tài khoản, khóa/mở khóa tài khoản bởi quản trị viên.

---

## 5. Giám Sát, Vận Hành & Quản Trị Tối Thiểu (Observability & Operations)

### 5.1. Structured Logging & Truy vết

* Xuất log dạng **JSON có cấu trúc** ra `stdout/stderr` (xoay vòng qua `journald` / Docker log driver, giới hạn tổng dung lượng log trên VPS ≤ 500 MB).
* Đính kèm: `timestamp`, `level`, `service`, `trace_id` / `conn_id`, `user_id_hash`, `device_id`, `latency_ms`, `error_code`.

### 5.2. Bộ Metrics Cốt Lõi (Siêu nhẹ cho VPS 2 GB → Scale)

* **Kiến trúc thu thập trên VPS 2 GB**: Rust Server chỉ mở endpoint **`/metrics` chuẩn OpenMetrics** (bảo vệ nội bộ/mTLS) để hệ thống giám sát bên ngoài scrape, **hoặc** chạy 1 agent/VictoriaMetrics single-node giới hạn cứng **`-memory.allowedBytes=64MB`**. Không chạy full Prometheus Server + Alertmanager + Grafana ngay trên VPS 2 GB.
* **Phân pha Client Telemetry**: Ở **GĐ1–GĐ2**, Client chỉ ghi bộ đếm chẩn đoán cục bộ (xuất file log chẩn đoán khi người dùng gặp lỗi) và kiểm chứng benchmark tự động trên CI; **dời pipeline thu thập Client Telemetry từ xa sang GĐ3/GĐ4** để tránh tạo thêm tải ghi/RAM lên VPS 2 GB.

| Nhóm Metric | Chỉ số bắt buộc phải đo | Ý nghĩa vận hành |
| :--- | :--- | :--- |
| **Tài nguyên VPS (USE)** | CPU %, Peak RSS từng tiến trình (Rust, Postgres, SFU, coturn), `global_ws_send_buffer_bytes`, Disk I/O wait, `media_disk_usage_pct`, File Descriptors (`ulimit -n`), Network RX/TX Mbps | Phát hiện sớm rò rỉ bộ nhớ, cạn socket FD, đầy đĩa media trước khi sập |
| **Messaging & Sync (RED)** | Active WebSocket connections, Message rate/sec, Delivery latency (P50/P95/P99), Slow-consumer drops, `SYNC_GAP_EXPIRED` count, `TIMELINE_EPOCH_RESET` count, Push APNs/FCM success/fail rate | Đo trực tiếp SLO chat và phát hiện bất thường đồng bộ |
| **TTL GC & DB** | Thời gian chạy `DROP PARTITION`, số partition hiện có, `early_eviction_count`, Postgres active connections (≤ 25), query latency P95 | Bảo đảm bảng TTL & kho Media không phình ngoài kiểm soát |
| **WebRTC & Media QoE (GĐ2+)** | Active 1-1 P2P calls vs SFU rooms, **TURN Relay Ratio (%)**, Call Setup Failure rate, Packet Loss %, Jitter ms, số lần rơi về **Audio-first Fallback** | Nếu TURN Relay Ratio vọt > 25% → phát hiện ngay lỗi STUN/SNI/Firewall |
| **Client Diagnostics (GĐ1 cục bộ/CI → GĐ3–GĐ4 từ xa)** | Crash-free sessions %, Cold-start P95, SQLite `SQLITE_BUSY` count, kích thước file `-wal` bất thường | Phát hiện lỗi đặc thù OS (Android OEM, Linux Wayland, iOS) |

### 5.3. Healthcheck Probes, Cảnh Báo (Alerting) & Công Cụ Vận Hành (Ops Hooks)

* **Probes chuẩn hóa**:
  * `GET /healthz` (Liveness): Tiến trình Rust còn sống và event loop không treo (`200 OK` < 50ms).
  * `GET /readyz` (Readiness): Kiểm tra DB pool + SFU worker (GĐ3+) + không trong trạng thái `SERVER_DRAINING`.
  * **Synthetic Probe định kỳ (mỗi 5 phút)**: Kiểm tra STUN/TURN allocation (qua cả UDP 3478 & TLS SNI 443) và đăng nhập tài khoản canary.
* **Ngưỡng Cảnh báo (Alerting Rules)**:
  * **Sev-1 (Báo động ngay — Telegram/Webhook Ops)**: `/readyz` lỗi > 1 phút; RAM hệ thống > 85% trong 5 phút; Disk > 80% (hoặc Early Media Eviction kích hoạt liên tục); Tỷ lệ thiết lập cuộc gọi thất bại > 5%; Crash loop tiến trình SFU/Gateway.
  * **Sev-2 (Cảnh báo theo dõi)**: Message P99 > 500 ms trong 10 phút; TURN Relay Ratio > 30%; TTL GC job lỗi 2 lần liên tiếp; Lỗi đẩy Push APNs/FCM > 5%.
* **Admin / Ops Hooks Tối thiểu (CLI / Internal Secured Endpoint — Không lộ ra Internet)**:
  * Xem thống kê trực tiếp (số kết nối, phòng SFU, top room nóng, dung lượng đĩa media).
  * Khóa tài khoản / ngắt cưỡng bức phiên vi phạm (`kick_user`, `revoke_device` ghi ngay vào `revoked_sessions`) / hỗ trợ đặt lại mật khẩu cho bản self-host.
  * Nạp lại cấu hình vận hành đơn giản qua **`SIGHUP` / CLI** (thay đổi ngưỡng Rate Limit, thời hạn TTL 7–30 ngày, bật Drain mode — không cần xây dựng hệ thống Feature Flag phức tạp ở GĐ1).

---

## 6. Bảng Đối Chiếu Checklist Go-Live: MVP (1 VPS 2–4 GB) vs. Scale (100k+ Users)

| Hạng mục Production | Bắt buộc có ngay cho MVP (VPS 2 GB GĐ1–GĐ2 / VPS 4 GB GĐ3) | Nâng cấp khi Scale (100k+ Users) |
| :--- | :--- | :--- |
| **OS Tuning & Mạng VPS** | `ulimit -n ≥ 65.535`; TCP BBR; tối ưu `rmem_max`/`wmem_max` UDP (GĐ2+); **L4 TLS SNI/ALPN multiplexing cổng `TCP 443`** (`chat.` vs `turn.`) trên 1 IPv4 | Tự động hóa Terraform/Ansible, kernel tuning đồng nhất toàn cụm, tách IP/cluster riêng |
| **Idempotency, `seq_id` & Backup** | Outbox SQLite + `client_msg_id` + **tách bảng bền vững** (`head_seq_id`, `min_retained_seq_id`, `last_read_seq_id`, `timeline_epoch`) + **`TIMELINE_EPOCH_RESET`** + **Revocation Tombstone (90–180 ngày)** | Giữ nguyên giao thức; nâng cấp cấp phát `seq_id` phân tán theo shard hội thoại + WAL archiving RPO ≤ 15 phút |
| **TTL GC & Media Storage** | Daily `DROP PARTITION` + **HTTP/2 Streaming I/O (≤ 64 KB buffer)** + **Hard Media Budget ≤ 40–50% SSD** + **Quota ≤ 100 MB/ngày** + **Early Eviction > 75% đĩa** (hoặc S3/R2 ngoài) | Native TTL trên ScyllaDB / Citus + Lifecycle policy tự động trên S3/R2 đa vùng |
| **Security & Auth** | TLS 1.3, JWT 15m + Rotating Refresh Token, **`revoked_sessions` (TTL 15m) trên cả WS & HTTP**, Argon2id `32 MB × 2 luồng`, RBAC + Call Token, chống Image Bomb (`> 8192×8192 px`) + `nosniff`/`attachment`, TURN ephemeral HMAC | WAF/DDoS L3-L4 (Cloudflare/Anycast), KMS xoay khóa tự động, Pentest độc lập & E2EE Signal/SFrame |
| **Media & 5 OS Calling** | STUN + `coturn` (GĐ2, VPS 2 GB), `mediasoup-rs` SFU (GĐ3, VPS 4 GB), Audio-first fallback, iOS PushKit *"Unconditional Report-Then-End"* + Private Sandbox SQLite (cấm NSE chia sẻ WAL), Android 14+ FGS + `canUseFullScreenIntent()`, Linux Wayland PipeWire + `xdg-activation` | Multi-region SFU/TURN Geo-DNS, chọn node Edge độ trễ thấp nhất |
| **Observability & Shutdown** | Structured JSON log, `/metrics` OpenMetrics (scrape ngoài hoặc VictoriaMetrics ≤ 64 MB), `/healthz`/`/readyz`, Graceful Shutdown có `SERVER_DRAINING`, `SIGHUP`/CLI reload config, Backup + test restore hàng tuần | OpenTelemetry Tracing tập trung, VictoriaMetrics/Grafana Cluster, Remote Client Telemetry Pipeline, Multi-AZ Failover |

---

## 7. Ánh Xạ Sang User Stories / NFRs Cho `agile-po-ba` & `agile-architect`

Các yêu cầu sau đây **bắt buộc chuyển hóa trực tiếp thành Epics / User Stories / Acceptance Criteria** trong Backlog:

1. **NFR-01 (Local-First Concurrency, FTS5 Vietnamese & iOS Sandbox Safety)**: Mọi luồng đọc/ghi SQLite đi qua Rust Core Single-Writer + Reader Pool + FTS5 external content hỗ trợ **chuẩn hóa tiếng Việt `đ/Đ ↔ d`**; 0 lỗi `SQLITE_BUSY`; trên iOS **Main App giữ độc quyền SQLite trong private sandbox** (nghiêm cấm NSE mở chung App Group SQLite WAL; GĐ4 dùng append-only spool files).
2. **NFR-02 (Sync Integrity, TTL Expiry, Backup Epoch & Tombstone)**: Hợp đồng đồng bộ hỗ trợ `client_msg_id` idempotency, tách bảng trạng thái bền vững (`head_seq_id`, `min_retained_seq_id`, `last_read_seq_id`), khóa điều kiện `SYNC_GAP_EXPIRED`, cơ chế **`timeline_epoch` / `TIMELINE_EPOCH_RESET`** sau restore backup `RPO > 0`, và **Revocation Tombstone (90–180 ngày)** xóa sạch tin thu hồi khỏi SQLite & FTS5.
3. **NFR-03 (Native 5 OS Call Lifecycle & Packaging Parity)**: iOS PushKit *"Unconditional Report-Then-End"* bằng Native Swift; Android 14+ FGS types + `canUseFullScreenIntent()` + FCM high-priority; Linux Wayland PipeWire `xdg-desktop-portal` + `xdg-activation` / action notification; macOS TCC Screen Recording; Windows WGC DPI; bộ cài đạt chuẩn dung lượng thực tế (`≤ 20/35 MB` Mobile per-ABI, `≤ 45 MB` Desktop, `≤ 75 MB` AppImage không bundle cứng thư viện xung đột PipeWire host).
4. **NFR-04 (Honest Resource Budget, HTTP/2 Media Streaming & Graceful Degradation)**: Đo RAM Client bằng `PSS`/`phys_footprint`/`Private WS` (`≤ 120 MB` Desktop / `≤ 90 MB` Mobile idle); phân tầng **VPS 2 GB (GĐ1–GĐ2 ≤ 2k WS)** và **VPS 4 GB (GĐ3 bật SFU ≤ 5k WS)** với Peak RSS `< 80%`, Slow-Consumer `64–128 KB/conn` + Global Cap, HTTP/2 Streaming Media (`≤ 64 KB` buffer) + Hard Disk Budget `≤ 40–50% SSD` + Early Eviction `> 75%`, L4 TLS SNI cổng 443, và Audio-first Fallback khi packet loss `> 8%`.
5. **NFR-05 (Security, TTL GC & Lean Operability Day-1)**: Rate Limiting đa tầng, RBAC + Call Join Token, **`revoked_sessions` kiểm tra cả HTTP REST lẫn WebSocket**, Argon2id `32 MB × 2 luồng`, chống Image Decompression Bomb (`> 8192×8192 px`) + magic bytes + `nosniff`/`attachment`, Daily `DROP PARTITION` TTL GC, Graceful Shutdown có `SERVER_DRAINING`, `/metrics` OpenMetrics siêu nhẹ (dời Client Telemetry từ xa sang GĐ3/GĐ4), `SIGHUP`/CLI reload config và Backup/Restore tự động kiểm thử hàng tuần.
