# Nghiên Cứu & Đối Chiếu Hệ Thống Tham Chiếu (`reference-systems-benchmark.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng
- **Chặng**: Chặng 1 — Discovery & Product Backlog *(Đã cập nhật sau Phản biện Gate 1 — Vòng 1)*
- **Vai trò thực hiện**: `agile-researcher`
- **Cập nhật lần cuối**: 2026-11-21
- **Căn cứ quyết định nền tảng**: `A1` (Hybrid 1 VPS 2–4 GB RAM → 100k+ users), `A2` (Local-First SQLite WAL/FTS5 + Server TTL 7–30 ngày), `A3` (1-1 WebRTC P2P + 3–16 người SFU + Screen Share), `A4` (Shared Rust Core SDK + Flutter qua `flutter_rust_bridge` cho 5 OS: Windows, macOS, Ubuntu/Debian, Android, iOS).

---

## 1. Mục Tiêu Nghiên Cứu

Khảo sát chuyên sâu các hệ thống chat & gọi thoại/video hàng đầu đã chứng minh hiệu quả trên môi trường thực tế (cả thương mại lẫn mã nguồn mở) để:
1. Chắt lọc tinh hoa kiến trúc & trải nghiệm người dùng (**không phát minh lại bánh xe**).
2. Phân tách rạch ròi giữa **Tinh hoa áp dụng ngay cho MVP** (phân tầng phần cứng trung thực: 1 VPS 2 GB RAM cho GĐ1–GĐ2, nâng lên 1 VPS 4 GB RAM từ GĐ3 khi bật SFU) và **Lộ trình mở rộng khi Scale (100.000+ người dùng)**.
3. Nhận diện sớm các **cạm bẫy kỹ thuật đặc thù trên cả 5 hệ điều hành** (Windows, macOS, Ubuntu/Debian, Android, iOS) và bài toán mạng/lưu trữ cốt lõi trước khi bước sang giai đoạn thiết kế kiến trúc.

---

## 2. Phân Tích Chuyên Sâu Các Hệ Thống Tham Chiếu

### 2.1. WhatsApp — Tối Ưu Tài Nguyên Server & Lưu Trữ Local-First

* **Điểm sáng Nghiệp vụ & UX (Best Practices to Adopt)**:
  * **Mở app tức thì (Instant Cold-Start)**: Toàn bộ lịch sử tin nhắn nằm trên máy người dùng, mở lên đọc và tìm kiếm ngay lập tức không phụ thuộc chất lượng mạng.
  * **Chuyển tiếp tin nhắn nhẹ nhàng (Store-and-Forward tối giản)**: Server chỉ giữ hàng đợi tin nhắn chờ nhận (hoặc bộ đệm ngắn hạn cho đa thiết bị), giảm gần như tuyệt đối chi phí lưu trữ đĩa cứng trên server.
* **Mô hình Kiến trúc & Kỹ thuật cốt lõi**:
  * **Backend Erlang/BEAM Actor Model**: Mỗi kết nối/phiên hoạt động là một actor nhẹ (~vài KB RAM), từng đạt mốc hàng triệu kết nối TCP đồng thời trên một máy chủ vật lý với cơ chế chịu lỗi *"Let It Crash"*.
  * **Client SQLite cục bộ**: Lưu toàn bộ hội thoại, trạng thái gửi/nhận, danh bạ cục bộ.
  * **Bảo mật Noise Pipes + Signal Protocol**: Thiết lập kênh mã hóa nhanh (giảm số vòng bắt tay RTT khi kết nối lại trên mạng di động yếu) kết hợp mã hóa đầu cuối E2EE.
* **Bài học xương máu / Cạm bẫy**:
  * Khi triển khai đa thiết bị (Multi-Device) với mô hình server không giữ lịch sử vĩnh viễn, việc đồng bộ lịch sử cho thiết bị mới đăng nhập gặp khó khăn lớn; WhatsApp phải xây dựng cơ chế truyền lịch sử mã hóa từ thiết bị chính sang thiết bị phụ (History Sync Chunking).

### 2.2. Facebook Messenger — Project LightSpeed, MSYS & Iris

* **Điểm sáng Nghiệp vụ & UX (Best Practices to Adopt)**:
  * **Giảm mạnh dấu chân ứng dụng**: Sau khi viết lại theo Project LightSpeed, Messenger giảm **~75% dung lượng cài đặt** (từ >130 MB), cắt giảm **84% mã nguồn lõi** (từ >1,7 triệu dòng xuống ~360.000 dòng) và **giảm 50% thời gian khởi động lạnh (cold-start)**.
  * **Giảm 40% lưu lượng mạng phi-media** nhờ giao thức đồng bộ đẩy *Snapshot + Delta* thay cho pull JSON lặp lại.
* **Mô hình Kiến trúc & Kỹ thuật cốt lõi**:
  * **MSYS (Messenger Sync System)**: Một thư viện lõi viết bằng **C** dùng chung cho iOS, Android, Desktop — gom toàn bộ logic mạng, hàng đợi đồng bộ, ưu tiên tài nguyên (ưu tiên luồng đọc UI hơn tác vụ nền). *(Tương đồng trực tiếp với quyết định **A4 — Shared Rust Core SDK** của dự án, nhưng Rust mang lại an toàn bộ nhớ vượt trội so với C).*
  * **SQLite là "Hệ điều hành dữ liệu" (Single Source of Truth)**: Giao diện UI chỉ là lớp phản chiếu (reactive view) đọc trực tiếp từ SQLite; mọi thay đổi từ mạng đều đi qua lõi ghi vào SQLite trước rồi bắn sự kiện cập nhật UI.
  * **Iris Sync Protocol**: Lần đầu tải *Snapshot*, sau đó chỉ truyền các *Delta* cực nhỏ theo chuỗi thứ tự tăng dần.
* **Bài học xương máu / Cạm bẫy**:
  * Nếu để lớp UI tự mở kết nối SQLite ghi song song với lõi nền (hoặc chạy query nặng trên Main Thread), ứng dụng sẽ bị khựng khung hình (jank) và dính lỗi khóa `SQLITE_BUSY`. Mọi thao tác ghi phải tập trung qua lõi dùng chung trong cùng một tiến trình.

### 2.3. Telegram — TDLib, MTProto & `tgcalls`

* **Điểm sáng Nghiệp vụ & UX (Best Practices to Adopt)**:
  * **Độ mượt và cảm giác "tức thì"**: Tách biệt hoàn toàn lõi xử lý (TDLib) khỏi lớp giao diện; mọi thao tác gửi tin được phản hồi lạc quan (Optimistic UI) ngay 0ms.
  * **Đồng bộ nối tiếp không mất gói**: Theo dõi trạng thái bằng con trỏ thứ tự (`pts`/`seq`); khi mạng chập chờn hoặc bỏ sót gói tin, client phát hiện lỗ hổng (`gap`) và tự động gọi `getDifference` để vá đúng đoạn thiếu.
* **Mô hình Kiến trúc & Kỹ thuật cốt lõi**:
  * **TDLib (Telegram Database Library)**: Lõi C++ đa nền tảng đóng gói kết nối nhị phân, mã hóa, SQLite cục bộ, hàng đợi gửi lại (retry queue) và phân luồng tải media. Giao tiếp với UI qua giao diện bất đồng bộ hướng thông điệp.
  * **MTProto (Binary Framing & Batching)**: Đóng gói nhiều RPC/ACK nhỏ vào một khung nhị phân duy nhất (Container) giúp giảm mạnh chi phí header TCP/TLS và tiết kiệm pin di động.
  * **`tgcalls`**: Lõi C++ tích hợp WebRTC xử lý linh hoạt cả gọi 1-1 P2P lẫn gọi nhóm SFU.
* **Bài học xương máu / Cạm bẫy**:
  * Tự thiết kế giao thức mã hóa tự chế (như MTProto đời đầu) rất dễ phát sinh lỗ hổng mật mã học và tốn công kiểm toán. Dự án nên **kế thừa triết lý đóng gói nhị phân + batching + `seq_id` gap recovery của Telegram**, nhưng dùng chuẩn mã hóa công nghiệp đã kiểm chứng (TLS 1.3 / Noise / DTLS-SRTP).

### 2.4. Discord — Dịch Vụ Rust, Request Coalescing & Tối Ưu Bộ Nhớ

* **Điểm sáng Nghiệp vụ & UX (Best Practices to Adopt)**:
  * **Độ trễ đuôi (P99) cực kỳ ổn định**: Không có hiện tượng "đứng hình vài giây" định kỳ khi phòng chat đông người hoặc nhiều tin nhắn dồn dập.
  * **Chịu tải đột biến (Thundering Herd) tốt**: Hàng nghìn thành viên mở cùng một phòng chat/kênh không làm sập cơ sở dữ liệu phía sau.
* **Mô hình Kiến trúc & Kỹ thuật cốt lõi**:
  * **Viết lại dịch vụ Read States từ Go sang Rust**: Loại bỏ hoàn toàn đỉnh độ trễ (latency spike) mỗi 2 phút do Garbage Collector của Go, **giảm ~50% CPU** và ổn định bộ nhớ RAM. *(Xác nhận tính đúng đắn khi dùng Rust cho cả backend/core nhạy cảm độ trễ và bị giới hạn RAM trên VPS 2–4 GB).*
  * **Request Coalescing (Gộp yêu cầu trùng lặp)**: Khi nhiều người dùng/thiết bị đồng thời yêu cầu cùng một dữ liệu (ví dụ: tải danh sách thành viên/lịch sử phòng chat nóng), tầng dịch vụ Rust chỉ tạo **1 tác vụ truy vấn DB duy nhất**, các yêu cầu đến sau cùng đăng ký (`subscribe`) vào kết quả đang chạy đó.
  * **Lộ trình Scale lưu trữ**: Tách tầng dữ liệu định tuyến theo Consistent Hashing (sau này di trú từ Cassandra sang ScyllaDB viết bằng C++, cắt số node từ 177 xuống 72 với độ trễ đọc P99 ~15ms).
* **Bài học xương máu / Cạm bẫy**:
  * Client Desktop của Discord dùng **Electron** nên thường ngốn 300–800 MB RAM ngay cả khi nghỉ. Quyết định **A4 (Flutter + Rust Core native, không dùng Electron)** của dự án giải quyết triệt để điểm yếu chí mạng này.

### 2.5. Signal — `libsignal`, RingRTC & Custom Rust SFU

* **Điểm sáng Nghiệp vụ & UX (Best Practices to Adopt)**:
  * **Gọi nhóm mượt và bảo mật không cần server giải mã**: Server SFU chỉ chuyển tiếp gói tin đã mã hóa (Zero-trust Media Routing), không giải mã/trộn video (MCU), giúp tiết kiệm >85–90% CPU server so với MCU.
  * **Tự động thích nghi mạng yếu**: Điều chỉnh lớp chất lượng video tức thì theo băng thông từng người nhận mà không kéo tụt chất lượng của cả phòng.
* **Mô hình Kiến trúc & Kỹ thuật cốt lõi**:
  * **RingRTC**: Thư viện trung gian viết bằng Rust bọc quanh ngăn xếp WebRTC, quản lý máy trạng thái cuộc gọi (ICE, signaling, chuyển đổi P2P/nhóm) thống nhất cho đa nền tảng.
  * **Rust SFU tùy chỉnh**: Triển khai điều khiển tắc nghẽn (**GCC / `transport-cc`**), nhận nhiều lớp video (Simulcast/SVC) và chọn lọc/viết lại header gói RTP chuyển tiếp đúng lớp phù hợp băng thông từng người nhận.
  * **Bảo mật `libsignal` (Double Ratchet / Sender Keys)**: Chuẩn vàng cho mã hóa E2EE chat 1-1 và nhóm nhỏ.
* **Bài học xương máu / Cạm bẫy**:
  * Gọi nhóm dạng **Full-Mesh P2P** ($O(N^2)$ kết nối) nhanh chóng làm kiệt quệ băng thông upload và nóng máy từ người thứ 3–4 trở đi. Chuyển sang SFU ngay khi phòng có $\ge 3$ người (đúng quyết định **A3**) là ranh giới tối ưu.

### 2.6. WeChat (`Mars` / `WCDB`) & Zalo — Tinh Hoa Cho Mạng Di Động Châu Á

* **WeChat `Mars` (Smart Heartbeat)**: Chủ động dò tìm chu kỳ NAT timeout thực tế của nhà mạng/router để kéo giãn khoảng cách gói tin giữ kết nối (heartbeat) lên mức an toàn tối đa, kết hợp **gom gói (piggybacking)** dữ liệu nền vào cùng một đợt đánh thức sóng vô tuyến, giảm mạnh hao pin do *Radio Tail Energy*.
* **WeChat `WCDB`**: Lớp bọc SQLite có sẵn mã hóa (SQLCipher), FTS và bộ công cụ phục hồi CSDL khi bị lỗi hỏng file (corruption repair) do tắt nguồn đột ngột trên điện thoại.
* **Zalo (Tiết kiệm băng thông & TTL thực dụng)**: Chuyển tải ảnh/media nén thích ứng theo băng thông 3G/4G/Wi-Fi, tách dữ liệu nóng/lạnh có thời hạn lưu server hợp lý, tối ưu cực mạnh cho thiết bị Android cấu hình thấp tại thị trường Đông Nam Á.

---

## 3. Đối Chiếu Ngăn Xếp Mã Nguồn Mở Cho Media SFU & Client Đa Nền Tảng

### 3.1. So sánh SFU: `Mediasoup` vs `str0m` vs `atm0s-media-server`

| Tiêu chí | `Mediasoup` (C++ Core + Rust/Node Control) | `atm0s-media-server` (Pure Rust) | `str0m` (Pure Rust Library — Sans-I/O) |
| :--- | :--- | :--- | :--- |
| **Bản chất** | Động cơ SFU sản xuất hoàn chỉnh, cực kỳ chín muồi (industry gold standard) | Media server phân tán thuần Rust tích hợp sẵn clustering | Thư viện WebRTC thuần Rust bậc thấp (tự xây khung SFU) |
| **RAM nền (Idle)** | Thấp–Trung bình (~25–50 MB/worker C++; dùng **Rust binding `mediasoup-rs`** bỏ Node.js tiết kiệm 50–100 MB RAM) | Rất thấp (~15–30 MB) | Tối thiểu (~10–20 MB, phụ thuộc kiến trúc tự viết) |
| **Hiệu năng CPU & Độ trễ** | Xuất sắc (C++ worker ghim theo core, không GC, hỗ trợ đầy đủ Simulcast, VP9/AV1 SVC, `transport-cc`, AudioLevel) | Xuất sắc (Rust async, không GC) | Xuất sắc nếu viết theo mô hình **thread-per-core**; dễ dính spike P99 nếu dùng sai Tokio work-stealing |
| **Khả năng Scale 100k+ users** | Hỗ trợ `PipeTransport` liên kết nhiều worker/node (cần viết lớp điều phối phòng) | Thiết kế sẵn cho kiến trúc phân tán đa node/đa vùng | Phải tự thiết kế toàn bộ router, ICE/congestion tuning, clustering |
| **Rủi ro & Thời gian ra MVP** | **Thấp nhất** — đã kiểm chứng qua hàng nghìn hệ thống hội nghị thực tế | **Trung bình** — hệ sinh thái trẻ hơn Mediasoup, ít tài liệu xử lý edge-case hơn | **Cao** — tốn nhiều tháng tinh chỉnh GCC/BWE, SVC, screen-share corner cases |
| **Khuyến nghị theo pha** | **Khuyến nghị số 1 cho GĐ3 & Production** (dùng kèm **`mediasoup` Rust crate**, triển khai từ VPS 4 GB RAM trở lên) | Ứng viên dự phòng tốt cho giai đoạn mở rộng cụm đa vùng thuần Rust | Chỉ cân nhắc nếu cần tối ưu cực đoan ở tầng byte hoặc nhúng WebRTC trực tiếp vào gateway nhỏ |

### 3.2. Ngăn xếp Client: `flutter_rust_bridge` v2 + `flutter-webrtc`

| Thành phần | Trách nhiệm cốt lõi | Quy tắc kiến trúc bắt buộc |
| :--- | :--- | :--- |
| **`core-sdk` (Rust)** | Giao thức nhị phân (Protobuf/FlatBuffers qua WebSocket/QUIC), Smart Heartbeat, Hàng đợi Offline (Outbox), Đồng bộ `seq_id` (Snapshot+Delta), Mã hóa, Quản lý toàn bộ SQLite (`WAL` + `FTS5`), Máy trạng thái Signaling cuộc gọi, HTTP/2 Streaming upload/download tệp. | **Single Owner độc quyền của SQLite & Network (cả trong tiến trình lẫn xuyên tiến trình)**. Tuyệt đối **không để Dart mở trực tiếp file SQLite song song với Rust**, và trên iOS **nghiêm cấm tiến trình Notification Service Extension (NSE) mở ghi chung file SQLite WAL trong App Group** (tránh crash `0xdead10cc` và trần Jetsam 24 MB — xem §6.1). |
| **`flutter_rust_bridge` v2 (FRB v2)** | Cầu nối FFI bất đồng bộ Zero-boilerplate giữa Dart và Rust; dùng `StreamSink` đẩy delta UI & trạng thái kết nối từ Rust sang Flutter. | **Chỉ truyền dữ liệu điều khiển (Control Plane) & dữ liệu Chat/Query gọn nhẹ**. **Nghiêm cấm** đẩy từng frame video thô hoặc buffer tệp 25 MB qua FFI copy giữa Rust ↔ Dart (gây nghẽn Main Thread và ngốn RAM). |
| **`flutter-webrtc` (Native WebRTC)** | Thu/phát camera, mic, chia sẻ màn hình, mã hóa/giải mã phần cứng (Hardware H.264/VP9/AV1/Opus), render video trực tiếp qua Native Texture (`RTCVideoRenderer`) không copy về Dart heap. | Nhận SDP/ICE/Policy từ `core-sdk` qua tầng điều phối mỏng, thực thi Data/Media Plane hoàn toàn ở native C++/OS. |

---

## 4. Bảng Tổng Hợp Đối Chiếu Hệ Thống Tham Chiếu

| Hệ thống | Kiến trúc Server | Lưu trữ & Đồng bộ | Gọi thoại / Video | Điểm mạnh nổi bật nhất | Điểm cần tránh |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **WhatsApp** | Erlang/BEAM Actor | Client SQLite; Server giữ hàng đợi tạm | P2P + Relay/SFU, E2EE | Chi phí server/user cực thấp, mở app 0ms | Đồng bộ đa thiết bị phức tạp nếu không có cửa sổ TTL |
| **Messenger (LightSpeed)** | Gateway + MSYS | SQLite là Single Source of Truth + Iris (Snapshot/Delta) | WebRTC tối ưu di động | Cắt 84% code, 75% binary, 40% traffic nền | Viết lõi bằng C khó bảo toàn bộ nhớ như Rust |
| **Telegram** | Cụm DC + MTProto | TDLib SQLite + Server Cloud vĩnh viễn + `pts` gap sync | `tgcalls` (P2P + SFU) | Đóng gói nhị phân, batching, lõi TDLib tách UI cực sạch | Lưu lịch sử vĩnh viễn trên server đội chi phí ổ cứng gấp 10x; crypto tự chế |
| **Discord** | Elixir + Rust Services + ScyllaDB | Server-first (hàng nghìn tỷ tin) | Voice/Video SFU lớn | Rust loại bỏ GC spike (-50% CPU); Request Coalescing | Client Desktop dùng Electron ngốn RAM (300–800 MB) |
| **Signal** | Java/Rust + Rust SFU | Client SQLite mã hóa; Server không lưu lịch sử | RingRTC + Rust SFU (Zero-trust E2EE) | SFU Rust siêu gọn, GCC/Simulcast mượt, bảo mật tuyệt đối | Không có đệm TTL 7–30 ngày khiến đồng bộ máy phụ khó khăn |
| **WeChat (`Mars`/`WCDB`)** | C++/Microservices | WCDB (SQLite + SQLCipher + Repair) | Native VoIP Engine | Smart Heartbeat tiết kiệm pin vượt trội; tự sửa DB hỏng | Kiến trúc super-app cồng kềnh không phù hợp MVP |
| **Hệ thống Mục tiêu (A1–A4)** | **Rust Gateway + `coturn` (GĐ2, VPS 2 GB) + `mediasoup-rs` SFU (GĐ3, VPS 4 GB)** | **SQLite WAL/FTS5 (Rust Core) + Server TTL 7–30 ngày (`seq_id` + `timeline_epoch` + Tombstone)** | **1-1 P2P (STUN/TURN) + 3–16 SFU + Screen Share (Opus DTX/FEC + VP9 SVC)** | **Phân tầng phần cứng trung thực trên 1 VPS 2–4 GB RAM, native 5 OS không Electron, sẵn sàng Scale 100k+** | Tránh nhồi cả SFU + 5.000 WS + Prometheus đầy đủ vào VPS 2 GB; tránh chia sẻ SQLite WAL với iOS NSE |

---

## 5. Phân Tách Rõ: Tinh Hoa Áp Dụng Ngay Cho MVP vs. Lộ Trình Scale (100k+ Users)

| Hạng mục | Tinh hoa áp dụng ngay cho MVP (Phân tầng 1 VPS 2 GB → 4 GB RAM) | Lộ trình mở rộng khi Scale (100.000+ người dùng) |
| :--- | :--- | :--- |
| **Kiến trúc Server & Phân tầng VPS** | **Modular Monolith bằng Rust** (HTTP Auth/REST + Binary WebSocket Gateway + Sync Engine + HTTP/2 Media Streaming). Phân tầng trung thực: **VPS 2 GB RAM** cho **GĐ1–GĐ2** (Chat + 1-1 P2P/`coturn`, ≤ 2.000 WS online, không chạy SFU); nâng lên **VPS 4 GB RAM (2–4 vCPU)** từ **GĐ3** khi bật `mediasoup-rs` SFU (5–10 phòng + ≤ 5.000 WS online). | Tách thành cụm ngang: **Stateless Gateway Nodes** (sau L4/L7 Load Balancer) + **Message Broker** (NATS JetStream / Redis Streams) + cụm **Media SFU/TURN** triển khai theo vùng địa lý (Geo-routing). |
| **Lưu trữ Server (TTL 7–30 ngày)** | **PostgreSQL tinh chỉnh chặt** (`shared_buffers=256MB`, `max_connections=20–25` trên VPS 2 GB), **tách bạch bảng trạng thái bền vững** (`conversations`, `conversation_members`) khỏi bảng tin nhắn **phân vùng theo ngày (`PARTITION BY RANGE`)** để `DROP PARTITION` tức thì khi hết TTL, kèm bảng **Revocation Tombstone** (90–180 ngày) và `timeline_epoch`. Tệp media đi qua **HTTP/2 Streaming** (trần ≤ 40–50% SSD hoặc khuyến nghị tách S3-compatible/R2 ngoài ngay từ GĐ1). | **PostgreSQL Read Replicas / Citus Sharding** theo `conversation_id` hoặc di trú sang **ScyllaDB** (bài học Discord) với native TTL ở tầng lưu trữ, kết hợp **Consistent Hashing + Request Coalescing** bằng Rust và Object Storage đa vùng. |
| **Giao thức truyền tải** | **Protobuf** đóng gói khung nhị phân qua **WSS (Binary WebSocket over TLS 1.3)** + **Batching** nhiều event/ACK trong 1 frame; **tách riêng HTTP/2 Streaming** cho tải tệp 25 MB để chống Head-of-Line Blocking. | Nâng cấp bổ sung **QUIC / WebTransport** cho client di động (giảm thời gian bắt tay 0-RTT & chống Head-of-Line Blocking khi chuyển Wi-Fi ↔ 4G/5G). |
| **Đồng bộ & Lưu trữ Client** | **Shared Rust Core SDK** quản lý độc quyền **SQLite (`WAL` + `FTS5` external content, chuẩn hóa tiếng Việt `đ/Đ ↔ d`)** trong private sandbox + hàng đợi Outbox cục bộ + đồng bộ **Snapshot + Delta (`seq_id`)** + xử lý `SYNC_GAP_EXPIRED` / `TIMELINE_EPOCH_RESET` + Optimistic UI. | Bổ sung **SQLCipher** mã hóa toàn DB cục bộ (mô hình WCDB), cơ chế **P2P/LAN History Transfer** khi thiết bị mới đăng nhập vượt quá cửa sổ TTL 7–30 ngày, và **E2EE Signal Protocol (`libsignal`)** kèm App Group spool files cho iOS NSE. |
| **Voice, Video & Screen Share** | **GĐ2**: **1-1 P2P** qua STUN (~80–85% trực tiếp) + `coturn` (UDP/TCP/TLS 443 qua L4 SNI multiplexing). **GĐ3**: **3–16 người + Screen Share** chuyển tự động sang **1–2 worker `mediasoup-rs`** trên VPS 4 GB. Bật **Opus (DTX + In-band FEC/RED)**, **VP9 SVC / Simulcast**, **Viewport-aware Subscription**, **Audio-first Fallback** khi mạng yếu. | **Multi-node SFU Cluster** (`PipeTransport` hoặc chuyển sang `atm0s-media-server`), cụm **TURN Anycast** đa khu vực, nâng cấp **AV1 SVC** (khi phần cứng phổ cập), và **SFrame E2EE** cho Media SFU (mô hình Signal). |
| **Pin & Mạng di động** | **Adaptive Heartbeat** cơ bản (tách chu kỳ Foreground 30–60s / Background dựa hoàn toàn vào APNs/FCM + PushKit) + Gom gói gửi (batching 50–150ms cho ACK/read-receipt). | Thuật toán **Smart Heartbeat** tự học NAT timeout theo nhà mạng (mô hình WeChat Mars) + **Client Telemetry Ingestion từ xa** (dời từ GĐ1 sang GĐ3/GĐ4 để giảm tải VPS 2 GB). |

---

## 6. Cạm Bẫy Kỹ Thuật Đặc Thù Trên 5 Hệ Điều Hành & Hệ Thống (Anti-Patterns & Pitfalls)

Đây là danh sách các "bẫy chết người" trong thực tế sản xuất mà `agile-architect` và đội dev bắt buộc phải xử lý bằng thiết kế ngay từ đầu:

### 6.1. Cạm bẫy Đặc thù 5 Hệ điều hành Client

| Hệ điều hành | Cạm bẫy thực chiến (Pitfall) | Hậu quả nếu bỏ qua | Giải pháp phòng ngừa bắt buộc |
| :--- | :--- | :--- | :--- |
| **iOS** | **PushKit + CallKit Enforcement (iOS 13+) & Race Condition khi Hủy sớm / Bắt máy ở thiết bị khác**: Nhận VoIP Push nhưng kiểm tra thấy cuộc gọi vừa hủy (sau 300ms) hoặc đã bắt máy trên Laptop rồi *bỏ qua không gọi `CXProvider.reportNewIncomingCall`*, hoặc chờ khởi tạo Flutter/Rust xong mới báo. | iOS **tiêu diệt tiến trình ngay lập tức** và thu hồi quyền nhận VoIP push vĩnh viễn cho ứng dụng trên thiết bị đó. | Áp dụng tuyệt đối quy tắc **"Unconditional Report-Then-Immediate-End"** ở tầng **Native Swift**: mọi gói PushKit VoIP tới đều **bắt buộc 100%** gọi `CXProvider.reportNewIncomingCall` trong cùng run-loop; nếu cuộc gọi đã hủy/đã nghe nơi khác thì lập tức gọi `reportCall(with:endedAt:reason: .remoteEnded / .answeredElsewhere)`. Chỉ khởi động Flutter Engine / Rust Core sau khi CallKit đã báo. |
| **iOS** | **Background Socket Kill & Bẫy `0xdead10cc` / Trần Jetsam 24 MB khi dùng Notification Service Extension (NSE)**: Đặt file SQLite WAL (`.db`, `.db-wal`, `.db-shm`) trong thư mục chia sẻ App Group để cả Main App và tiến trình NSE riêng biệt cùng mở ghi, hoặc nạp cả `core-sdk` + SQLite FTS5 vào NSE. | Daemon `runningboardd` của iOS **giết ngay ứng dụng với mã crash `0xdead10cc` ("dead lock")** mỗi khi app chuyển nền mà còn giữ file/shared-memory lock trên App Group SQLite; hoặc NSE bị **Jetsam kill do vượt trần cứng 24 MB RAM**. | **Nghiêm cấm** Main App và NSE mở ghi chung file SQLite WAL trong App Group. Chốt mô hình chuẩn công nghiệp (Signal/WhatsApp): **Main App giữ độc quyền SQLite trong private sandbox**; **GĐ1–GĐ3** dùng APNs Alert chuẩn từ server (hoặc NSE siêu nhẹ `< 24 MB` không chạm SQLite chính), Main App đồng bộ Delta (`≤ 400 ms`) khi mở; **GĐ4 (E2EE)** NSE chỉ giải mã ghi vào **các tệp hàng đợi phẳng độc lập (`append-only encrypted spool files`, không dùng SQLite lock)** trong App Group để duy nhất Main App (`core-sdk` Single-Writer) hợp nhất vào SQLite chính rồi xóa spool. |
| **Android** | **Android 14+ Strict Foreground Service (FGS) Types & Thu hồi mặc định `USE_FULL_SCREEN_INTENT`**: Thiếu khai báo `foregroundServiceType` (`phoneCall`, `microphone`, `camera`, `mediaProjection`), thiếu `POST_NOTIFICATIONS`, hoặc bỏ qua việc Android 14 QPR1+ thu hồi mặc định quyền bật màn hình khóa toàn màn hình. | Crash ngay lập tức bằng `SecurityException` khi gọi thoại/chia sẻ màn hình nền; hoặc cuộc gọi đến không hiện giao diện toàn màn hình khi khóa máy. | Khai báo đầy đủ FGS types trong `AndroidManifest.xml`, xin quyền đúng trình tự trước khi `startForeground()`, tích hợp **Telecom `ConnectionService`**, và kiểm tra bắt buộc **`NotificationManager.canUseFullScreenIntent()`** để điều hướng người dùng mở `ACTION_MANAGE_APP_USE_FULL_SCREEN_INTENT` khi chưa được cấp. |
| **Android** | **OEM Battery Killers (Xiaomi, Oppo, Vivo, Samsung Doze)**: Giết tiến trình nền và trì hoãn push thường. | Mất chuông gọi đến hoặc trễ tin nhắn hàng chục phút khi tắt màn hình. | Dùng **FCM High-Priority Data Message** riêng cho tín hiệu cuộc gọi đến (kèm TTL ngắn 30–45s để tránh đổ chuông muộn), hướng dẫn quyền AutoStart/Unrestricted battery thân thiện cho người dùng. |
| **Linux (Ubuntu / Debian)** | **Wayland + PipeWire Screen Sharing (`xdg-desktop-portal`) & Cấm tự giành tiêu điểm cửa sổ (`focus stealing prevention`)**: Wayland cấm tự chụp màn hình như X11 và **chặn hoàn toàn việc app tự ép cửa sổ nhảy lên tiền cảnh** khi có cuộc gọi đến; Ubuntu GNOME mặc định ẩn khay hệ thống nếu thiếu AppIndicator. | Chia sẻ màn hình bị màn hình đen hoặc treo UI; cửa sổ gọi đến không nổi lên trước khi app đang thu nhỏ/ẩn. | Dùng `flutter-webrtc` hỗ trợ bất đồng bộ **PipeWire + `xdg-desktop-portal`** (fallback X11 sạch). Cho cuộc gọi đến trên Wayland: dùng **`xdg-activation` token** khi bấm thông báo và **fallback sang thông báo hệ thống có nút hành động (`Accept`/`Decline` qua `org.freedesktop.Notifications`)** + âm chuông thay vì giả định ép focus cửa sổ. |
| **Linux (Ubuntu / Debian)** | **Đóng gói `.deb` & `AppImage` với Shared Rust Library & Xung đột ABI Host**: Sai `RPATH` (`$ORIGIN/lib`), lệch `glibc`/`libstdc++`, hoặc **đóng gói cứng `libpipewire` / `xdg-desktop-portal` vào trong `AppImage`** làm lệch ABI với daemon PipeWire của máy chủ Ubuntu 24.04. | Cài xong không khởi chạy được app hoặc chia sẻ màn hình lỗi giao thức PipeWire ngay lập tức. | Build `AppImage` trên nền **`glibc` thấp nhất mục tiêu** (vd: Ubuntu 22.04 LTS), cấu hình `RPATH=$ORIGIN/lib` cho `libcore_sdk.so`, **không đóng gói cứng thư viện daemon xung đột ABI với host PipeWire/XDG Portal** (chỉ giao tiếp qua D-Bus/socket chuẩn), khai báo rõ `Depends:` trong `DEBIAN/control` cho `.deb`. |
| **macOS** | **Quyền TCC Screen Recording & Hardened Runtime/Notarization**: macOS yêu cầu cấp quyền Screen Recording trong System Settings và **buộc khởi động lại ứng dụng** mới có hiệu lực; thiếu entitlements khiến camera/mic/mạng bị chặn khi ký notarization. | Người dùng bật Screen Share nhưng chỉ thấy hình nền desktop (không thấy cửa sổ app khác), hoặc bị Gatekeeper chặn cài đặt. | Kiểm tra trước qua `CGPreflightScreenCaptureAccess`, hướng dẫn mở đúng trang cài đặt và nút "Khởi động lại để áp dụng"; cấu hình đầy đủ Entitlements (`audio-input`, `camera`, `network.client`). |
| **Windows** | **DPI Scaling khi Screen Share & Windows Defender Firewall**: Màn hình nhiều tỷ lệ DPI (125%/150%) làm cắt khung hình chia sẻ; tường lửa Windows chặn cổng UDP khiến WebRTC P2P rơi về TURN liên tục. | Hình ảnh chia sẻ bị mờ/lệch tọa độ; tăng vọt chi phí băng thông TURN không cần thiết. | Bật Per-Monitor DPI Awareness v2 trong manifest Windows; sử dụng Windows Graphics Capture (WGC) API thay cho GDI cũ; cấu hình installer tạo ngoại lệ Firewall hợp lệ và hỗ trợ ICE-TCP/TURN-TLS 443. |

### 6.2. Cạm bẫy Hệ thống Cốt lõi (Lưu trữ, Mạng, Pin, Đồng bộ)

1. **SQLite Multi-thread Lock Contention, WAL Checkpoint Starvation & Tiếng Việt trong FTS5**:
   * *Bản chất*: SQLite WAL cho phép nhiều luồng đọc song song nhưng **chỉ 1 luồng ghi tại một thời điểm** (và không an toàn nếu chia sẻ xuyên tiến trình như iOS NSE). Khi Rust Core ghi hàng loạt kèm bảng chỉ mục **FTS5** trong lúc Flutter UI giữ giao dịch đọc mở lâu, sẽ xảy ra **`SQLITE_BUSY`** và **Checkpoint Starvation** làm file `-wal` phình hàng trăm MB/GB. Đồng thời, tokenizer mặc định `unicode61 remove_diacritics=2` của FTS5 khử được dấu thanh/mũ tiếng Việt nhưng **không coi chữ `đ/Đ` (`U+0111`/`U+0110`) là ký tự có dấu**, khiến tìm kiếm không dấu `"dong bo"` không khớp `"đồng bộ"`.
   * *Cách trị dứt điểm*:
     * Áp dụng mô hình **Single-Writer Thread** độc quyền trong Rust Core (mọi lệnh ghi đi qua `mpsc` channel, mở bằng `BEGIN IMMEDIATE`) tách biệt với **Read-Only Connection Pool** ngắn hạn.
     * Bật `PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA busy_timeout=5000;`.
     * Dùng **FTS5 External Content Table** (`content='messages'`) kết hợp **bộ tiền xử lý/chuẩn hóa văn bản ánh xạ `đ/Đ ↔ d`** trước khi lập chỉ mục & truy vấn; chia nhỏ lô đồng bộ tối đa **500–1.000 dòng/transaction** và chủ động gọi `PRAGMA wal_checkpoint(PASSIVE/TRUNCATE)` từ luồng ghi duy nhất.

2. **Symmetric NAT Traversal & Xung đột Cổng `TCP 443` trên 1 VPS 1 IPv4**:
   * *Bản chất*: Khoảng **15–20%** cuộc gọi WebRTC nằm sau Symmetric NAT / tường lửa công ty chặn UDP khiến STUN P2P thất bại và cần **TURN over TLS trên cổng `TCP 443`**. Tuy nhiên trên **1 VPS chỉ có 1 IPv4 công cộng**, Reverse Proxy (HTTPS/WSS) và `coturn` không thể cùng `bind()` trực tiếp vào `IP:443`.
   * *Cách trị dứt điểm*: Triển khai **Trickle ICE** song song, cấu hình **L4 TLS SNI/ALPN Multiplexing trên cổng `TCP 443`** tại Reverse Proxy (Nginx `stream ssl_preread` hoặc Caddy L4) định tuyến `chat.<domain>` → Rust Gateway và `turn.<domain>` → `coturn` (hoặc cấp 2 IPv4 riêng biệt), kèm `coturn` UDP/TCP 3478 và chứng chỉ TURN tạm thời (ephemeral HMAC TTL 12–24h).

3. **Mobile Radio Tail Energy (Hao pin ngầm trên 4G/5G)**:
   * *Bản chất*: Mỗi khi điện thoại gửi gói tin nhỏ lẻ tẻ, modem di động chuyển từ `RRC_IDLE` sang `RRC_CONNECTED` (công suất cao) và giữ **tail state** thêm **5–10 giây** sau khi truyền xong. Gửi lắt nhắt mỗi 15–30 giây khiến radio gần như không bao giờ được ngủ.
   * *Cách trị dứt điểm*: Áp dụng chiến lược **WeChat Mars**: gom các ACK/read-receipt/telemetry nhỏ thành 1 đợt (batching), chỉ giữ WebSocket khi app ở Foreground (chuyển hoàn toàn sang Push OS khi ở Background), giãn chu kỳ heartbeat thích ứng và dùng **Exponential Backoff có Jitter** khi rớt mạng.

4. **Đồng bộ Đa thiết bị khi Hết hạn TTL (7–30 ngày), Khôi phục Backup (`RPO > 0`) & Tin nhắn Đã Thu Hồi**:
   * *Bản chất*: Với quyết định **A2**, server tự động xóa phân vùng tin nhắn cũ hơn TTL (7–30 ngày). Nếu thiết kế ngây thơ sẽ vướng 3 lỗi chết người: (a) Phòng im lặng quá 30 ngày bị `DROP PARTITION` khiến thiết bị vốn đã đủ tin vẫn bị báo mất tin giả tạo (`false-positive SYNC_GAP_EXPIRED`) hoặc mất sạch `last_read_seq_id`; (b) Khi VPS khôi phục từ bản backup hàng ngày (`RPO > 0`), bộ đếm `seq_id` trên server lùi nhỏ hơn `local_last_seq` của client làm tê liệt đồng bộ vĩnh viễn; (c) Tin nhắn nhạy cảm bị thu hồi ở Ngày 3 nhưng phân vùng sự kiện xóa đã hết TTL trước khi Thiết bị B mở lại ở Ngày 45 sẽ biến thành "bóng ma" tồn tại mãi trong SQLite/FTS5 của Thiết bị B.
   * *Cách trị dứt điểm* *(chi tiết hóa trong `production-readiness-requirements.md` §3)*:
     * Tách bạch **Bảng Trạng thái Bền vững** (`conversations (head_seq_id, min_retained_seq_id, timeline_epoch)`, `conversation_members (last_read_seq_id, role)`) khỏi **Bảng Tin nhắn Phân vùng theo Ngày (TTL)**.
     * Khóa điều kiện kích hoạt **`SYNC_GAP_EXPIRED`**: chỉ phát khi đồng thời `local_last_seq < head_seq_id` **VÀ** `local_last_seq + 1 < min_retained_seq_id`.
     * Áp dụng **`timeline_epoch` & mã `TIMELINE_EPOCH_RESET`** mỗi khi khôi phục backup có `RPO > 0` để client đóng an toàn nhánh cục bộ cũ và đồng bộ tiếp theo epoch mới.
     * Duy trì bảng **Revocation Tombstone siêu nhẹ (90–180 ngày)** để đảm bảo thiết bị bật muộn vẫn xóa sạch tin nhắn/tệp bị thu hồi khỏi SQLite và chỉ mục FTS5.
     * Lộ trình mở rộng (Post-MVP): Đồng bộ lịch sử cũ trực tiếp giữa Thiết bị A ↔ Thiết bị B qua mạng LAN/P2P mã hóa (quét QR) hoặc khôi phục từ bản sao lưu mã hóa do người dùng tự quản lý.
