# Product Backlog Chuẩn Production (`product-backlog.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng
- **Chặng**: Chặng 1 — Discovery & Product Backlog *(Đã cập nhật sau Phản biện Gate 1 — Vòng 1)*
- **Vai trò thực hiện**: `agile-po-ba`
- **Cập nhật lần cuối**: 2026-11-21
- **Căn cứ đầu vào**: `agile-state.md` (A1–A4), `reference-systems-benchmark.md`, `production-readiness-requirements.md`, `project-charter.md`, `user-personas.md`, `gate-1-critique.md`

---

## 1. Quy Ước Backlog, Thang Điểm & Truy Vết NFR/SLO

### 1.1. Quy ước Phân loại
- **Chuẩn INVEST**: Mọi User Story (`US-001`..`US-045`) đều độc lập tối đa, có giá trị rõ ràng, ước lượng được, kích thước nhỏ (**Story Points ≤ 8**, thang Fibonacci: `1, 2, 3, 5, 8`; riêng toàn bộ **GĐ1 mọi story đều ≤ 5 SP** để dễ chia song song và chống phình phạm vi) và kiểm thử được bằng **Acceptance Criteria chuẩn `Given / When / Then`** (đầy đủ: *Happy Path*, *Edge Cases*, và *Offline / Network Loss / Failure Handling*).
- **Phân hạng MoSCoW**:
  - `Must-have`: Bắt buộc hoàn thành ở **GĐ1** (chia 2 mốc tăng dần `GĐ1a` Core Local-First Chat & Ops Foundation → `GĐ1b` Group RBAC, Edit/Revoke & HTTP/2 Streaming Media).
  - `Should-have`: Trọng tâm **GĐ2** (1-1 P2P Call, 5 OS Call Lifecycle & Store Safety Compliance) và **GĐ3** (Group SFU 3–16 & Screen Share 5 OS).
  - `Could-have`: Trọng tâm **GĐ4** (Đóng gói chuẩn 5 OS, SQLCipher/E2EE & Scale ngang 100k+ users + Remote Client Telemetry).
- **Ranh giới thiết kế**: Backlog đặc tả *hành vi sản phẩm, hợp đồng nghiệp vụ và ngưỡng SLO đo lường được*; việc lựa chọn crate/thư viện con cấp thấp, định dạng khung wire chi tiết và thiết kế bảng DB vật lý sẽ được chốt ở **Chặng 2** (`agile-tech-lead`, `agile-architect`).

### 1.2. Ma Trận Truy Vết NFR & SLO (`production-readiness-requirements.md` → Backlog)

| Mã NFR | Nội dung Cốt lõi & SLO Định lượng | User Stories Chịu Trách Nhiệm |
| :--- | :--- | :--- |
| **`NFR-01`** | **Local-First Concurrency, FTS5 Vietnamese & iOS Sandbox Safety**: Lõi Rust sở hữu độc quyền SQLite (`WAL` + `FTS5` external content, Single-Writer + Reader Pool) trong **private sandbox** (nghiêm cấm iOS NSE mở ghi chung SQLite WAL; GĐ4 dùng append-only spool files); 0 lỗi `SQLITE_BUSY`; tự động checkpoint `-wal` & incremental vacuum; Cold-start ≤ 800 ms (Desktop) / ≤ 1.000 ms (Mobile); FTS5 100k tin (hỗ trợ tiếng Việt có dấu & không dấu gồm **`đ/Đ ↔ d`**) ≤ 30 ms / ≤ 60 ms. | `US-007`, `US-008`, `US-015`, `US-021`, `US-033`, `US-040` |
| **`NFR-02`** | **Sync Integrity, TTL Expiry, Backup Epoch & Tombstone**: Outbox `client_msg_id` idempotency (0% mất tin sau ACK), tách bạch bảng trạng thái bền vững (`head_seq_id`, `min_retained_seq_id`, `last_read_seq_id`, `timeline_epoch`) khỏi bảng TTL, Delta ≤ 400 ms cho 200 tin, 1-1 P95 ≤ 150 ms / P99 ≤ 350 ms, Nhóm P95 ≤ 250 ms / P99 ≤ 500 ms, khóa điều kiện `SYNC_GAP_EXPIRED` chống báo động giả, `TIMELINE_EPOCH_RESET` sau restore backup `RPO > 0`, và **Revocation Tombstone (90–180 ngày)** xóa sạch tin thu hồi khỏi SQLite & FTS5. | `US-009`, `US-010`, `US-011`, `US-013`, `US-014`, `US-016`, `US-038`, `US-042` |
| **`NFR-03`** | **Native 5 OS Call Lifecycle & Packaging Parity**: iOS Native Swift PushKit *"Unconditional Report-Then-Immediate-End"* → CallKit; Android 14+ FGS types + `canUseFullScreenIntent()` + `ConnectionService` + FCM High-Priority; Ubuntu/Debian Wayland PipeWire `xdg-desktop-portal` + `xdg-activation` / action notification; macOS Screen Recording TCC; Windows WGC + Per-Monitor DPI v2; bộ cài thực tế (Mobile per-ABI ≤ 20 MB GĐ1 / ≤ 35 MB GĐ2–4; Desktop ≤ 45 MB; `AppImage` ≤ 75 MB không xung đột PipeWire host); CI compile-check 5 OS từ GĐ1; tuân thủ Store (Block/Report & In-App Account Deletion). | `US-006`, `US-007`, `US-021`, `US-022`, `US-023`, `US-028`, `US-029`, `US-030`, `US-031` |
| **`NFR-04`** | **Honest Resource Budget, HTTP/2 Media Streaming & Graceful Degradation**: Đo RAM Client bằng `PSS`/`phys_footprint`/`Private WS` (Idle ≤ 120 MB / ≤ 90 MB; Group Call ≤ 320 MB / ≤ 220 MB); CPU Idle < 1% / < 0.5%; Pin Standby (CI: 0 mạng/timer sau 30s nền; Thực địa 24h: < 2%); phân tầng **VPS 2 GB (GĐ1–GĐ2 ≤ 2k WS, Peak RSS ≤ 1.400 MB)** và **VPS 4 GB (GĐ3 bật SFU ≤ 5k WS, Peak RSS ≤ 3.000 MB)**; Slow-Consumer `64–128 KB/conn` + Global Cap; HTTP/2 Streaming Media (`≤ 64 KB` buffer) + Hard Media Budget ≤ 40–50% SSD + Early Eviction > 75%; L4 TLS SNI cổng 443; Opus 16–32 kbps (< 2 kbps DTX); Audio-first Fallback (< 150 kbps / loss > 8% trong 5s); Group ≤ 1.2 Mbps Up / ≤ 1.5 Mbps Down; Screen Share 200–800 kbps. | `US-012`, `US-018`, `US-019`, `US-024`, `US-025`, `US-027`, `US-030`, `US-031`, `US-037`, `US-038`, `US-039`, `US-040` |
| **`NFR-05`** | **Security, TTL GC & Lean Operability Day-1**: TLS 1.3 + DTLS-SRTP; JWT 15m + Rotating Refresh Token gắn `device_id`; **`revoked_sessions` (TTL 15m) kiểm tra cả WS lẫn HTTP REST**; Đổi/Đặt lại mật khẩu; OS Keychain; Argon2id `32 MB × 2 luồng` (VPS 2 GB); RBAC + Call Join Token ≤ 5m + TURN ephemeral HMAC/`max-bps`; Rate Limit đa tầng + Quota 100 MB/ngày; chống Image Bomb (`> 8192×8192 px`) + magic bytes + `nosniff`/`attachment`; Zero-PII JSON Logs + Audit Log (90–180 ngày); Daily `DROP PARTITION` (< 50 ms); Graceful Shutdown `SERVER_DRAINING`; `/healthz`, `/readyz`, `/metrics` siêu nhẹ (≤ 80 MB RAM, dời Remote Client Telemetry sang GĐ3/GĐ4); `SIGHUP`/CLI reload config; Backup & Weekly Restore Drill (`RPO ≤ 24h`, `RTO ≤ 30m`). | `US-001`, `US-002`, `US-003`, `US-004`, `US-005`, `US-012`, `US-025`, `US-034`, `US-035`, `US-036`, `US-037`, `US-038`, `US-039`, `US-040`, `US-041`, `US-042` |

---

## 2. Danh Mục Tổng Hợp Epics (9 Epics — 45 User Stories — 258 SP)

| Mã Epic | Phân loại | Tên Epic | Giai đoạn | MoSCoW (Tổng thể) | Số Stories | Tổng SP |
| :--- | :--- | :--- | :---: | :---: | :---: | :---: |
| **`EP-01`** | Functional | Định danh, Bảo mật Phiên Đa thiết bị, An toàn Người dùng & Phân quyền Phòng | `GĐ1` (`GĐ2` Store) | `Must-have` | 6 | 24 |
| **`EP-02`** | Functional | Nhắn tin Siêu nhẹ Local-First, Tìm kiếm FTS5 & Đồng bộ Delta Đa thiết bị | `GĐ1a` / `GĐ1b` | `Must-have` | 10 | 48 |
| **`EP-07`** | Prod-Readiness | Bảo mật Đa tầng, Chống Lạm dụng & Tuân thủ Dữ liệu (Security & Anti-Abuse) | `GĐ1` (`GĐ2` TURN) | `Must-have` | 4 | 18 |
| **`EP-08`** | Prod-Readiness | Độ Tin cậy, Dọn Rác TTL Không Khóa Bảng & Vận hành Siêu nhẹ Day-1 trên 1 VPS | `GĐ1a` | `Must-have` | 5 | 23 |
| **`EP-03`** | Functional | Gọi Thoại & Video 1-1 P2P Thích ứng Mạng yếu | `GĐ2` | `Should-have` (`Must` GĐ2) | 4 | 26 |
| **`EP-04`** | Functional | Tích hợp Sâu Vòng đời Cuộc gọi & Thông báo Đa nền tảng (5 OS) | `GĐ2` | `Should-have` (`Must` GĐ2) | 4 | 26 |
| **`EP-05`** | Functional | Gọi Nhóm 3–16 Người qua SFU Không Giải Mã & Chia sẻ Màn hình Đa OS | `GĐ3` | `Should-have` (`Must` GĐ3) | 5 | 40 |
| **`EP-06`** | Functional | Đóng gói Phát hành Chuẩn 5 Hệ điều hành & Bảo mật Dữ liệu Nâng cao | `GĐ4` | `Could-have` (`Must` GĐ4) | 4 | 29 |
| **`EP-09`** | Prod-Readiness | Mở rộng Ngang Kiến trúc (100.000+ Người dùng) & Remote Client Telemetry | `GĐ4` | `Could-have` | 3 | 24 |

> **Phân bổ tổng khối lượng theo Giai đoạn (Mọi Story GĐ1 đều ≤ 5 SP)**:
> - **GĐ1 — MVP Core Chat & Ops Day-1 (VPS 2 GB)**: **23 Stories — 103 SP**, chia 2 mốc bàn giao sạch:
>   - *Mốc GĐ1a (Core 1-1 Local-First Chat & Production Foundation)*: 19 Stories (`US-001`..`US-003`, `US-005`, `US-007`..`US-009`, `US-013`..`US-016`, `US-034`..`US-036`, `US-038`..`US-042`) — **85 SP**
>   - *Mốc GĐ1b (Group Chat RBAC, Edit/Revoke Tombstone & HTTP/2 Streaming Media)*: 4 Stories (`US-004`, `US-010`, `US-011`, `US-012`) — **18 SP**
> - **GĐ2 — Voice & Video 1-1 P2P, Store Safety & 5 OS Lifecycle (VPS 2 GB)**: 10 Stories (`US-006`, `US-017`..`US-024`, `US-037`) — **62 SP**
> - **GĐ3 — Group Call 3–16 SFU & Screen Share 5 OS (VPS 4 GB)**: 5 Stories (`US-025`..`US-029`) — **40 SP**
> - **GĐ4 — 5 OS Packaging, Bảo mật Nâng cao & Scale 100k+ (Cluster)**: 7 Stories (`US-030`..`US-033`, `US-043`..`US-045`) — **53 SP**
> *(Tổng: 45 Stories — 258 SP; 100% Stories ≤ 8 SP; 100% Stories GĐ1 ≤ 5 SP).*

---

## 3. Chi Tiết Functional Epics & INVEST User Stories

### `EP-01`: Định danh, Bảo mật Phiên Đa thiết bị, An toàn Người dùng & Phân quyền Phòng

#### `US-001`: Đăng ký, Đăng nhập & Cấp phát Token Ngắn hạn Gắn Thiết bị
- **Giai đoạn**: `GĐ1a` | **MoSCoW**: `Must-have` | **Story Points**: `5` | **Truy vết**: `NFR-05`
- **User Story**: Là một **Người dùng mới hoặc hiện tại (`P-01`, `P-02`)**, tôi muốn đăng ký/đăng nhập trên nhiều thiết bị bằng cơ chế phiên ngắn hạn có xoay vòng gắn chặt `device_id`, để đồng bộ an toàn mà không bị đánh cắp phiên.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path)* **Given** người dùng nhập thông tin đăng nhập hợp lệ qua TLS 1.3, **When** máy chủ xác thực thành công, **Then** máy chủ cấp Access Token ngắn hạn (**15 phút**, chứa `user_id`, `device_id`, `session_ver`) cùng Refresh Token (**30 ngày**, chỉ lưu mã băm trên server) gắn chặt `device_id`.
  2. *(Happy Path — Rotation)* **Given** Access Token hết hạn 15 phút, **When** lõi Rust gửi Refresh Token hợp lệ để làm mới, **Then** máy chủ cấp cặp Token mới và vô hiệu hóa ngay Refresh Token cũ (Refresh Token Rotation) không làm gián đoạn người dùng.
  3. *(Edge Case — Token Reuse Detection)* **Given** kẻ tấn công sử dụng lại một Refresh Token đã từng xoay vòng, **When** máy chủ phát hiện reuse, **Then** máy chủ thu hồi toàn bộ chuỗi phiên của `device_id` đó (đưa ngay vào `revoked_sessions`), trả `401 SESSION_COMPROMISED` và ghi Audit Log.
  4. *(Offline / Failure Handling)* **Given** thiết bị mất mạng khi Access Token vừa hết hạn, **When** người dùng mở ứng dụng, **Then** người dùng vẫn đọc và tìm kiếm được dữ liệu cục bộ trên SQLite (hiện trạng thái "Ngoại tuyến"), và hệ thống tự làm mới token ngay khi có mạng trở lại mà không ép đăng nhập lại oan.

#### `US-002`: Quản lý Danh sách Thiết bị & Thu hồi Phiên Tức thì trên Cả WS và HTTP (`revoked_sessions`)
- **Giai đoạn**: `GĐ1a` | **MoSCoW**: `Must-have` | **Story Points**: `3` | **Truy vết**: `NFR-05`
- **User Story**: Là một **Quản lý Dự án dùng đa thiết bị (`P-02`)**, tôi muốn xem danh sách thiết bị đang đăng nhập và thu hồi từ xa một thiết bị bất kỳ sao cho thiết bị đó bị chặn ngay lập tức cả nhắn tin lẫn tải tệp qua HTTP, để đóng hoàn toàn cửa sổ mù 15 phút của JWT.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Zero Blind-Window Revocation)* **Given** người dùng bấm "Thu hồi" trên Thiết bị B đang trực tuyến, **When** máy chủ xử lý thu hồi, **Then** máy chủ vô hiệu hóa Refresh Token, ghi `device_id`/`session_ver` vào bảng **`revoked_sessions` trong RAM (TTL = 15 phút)**, đẩy lệnh `FORCE_LOGOUT` qua WebSocket để Thiết bị B ngắt kết nối trong ≤ 3 giây và xóa khóa phiên cục bộ; đồng thời **mọi HTTP REST API bảo vệ bằng JWT** (bao gồm tải tệp đính kèm, đổi mật khẩu, lấy danh sách phòng) kiểm tra `revoked_sessions` và từ chối ngay lập tức (`401 SESSION_REVOKED`) nếu Thiết bị B cố tái sử dụng Access Token cũ trong 15 phút còn lại.
  2. *(Edge Case — Self-Revoke Protection)* **Given** người dùng chọn đúng thiết bị hiện tại đang dùng, **When** bấm thao tác, **Then** hệ thống hiển thị hộp thoại xác nhận "Đăng xuất thiết bị này" để tránh thao tác nhầm.
  3. *(Offline / Failure Handling)* **Given** Thiết bị B đang ngoại tuyến lúc bị thu hồi, **When** Thiết bị B kết nối mạng trở lại, **Then** máy chủ từ chối mọi yêu cầu đồng bộ/refresh với `SESSION_REVOKED`, buộc Thiết bị B đăng xuất sạch sẽ và xóa khóa phiên cục bộ.

#### `US-003`: Đổi Mật khẩu (Thu hồi Phiên Thiết bị Khác) & Đặt lại Mật khẩu
- **Giai đoạn**: `GĐ1a` | **MoSCoW**: `Must-have` | **Story Points**: `3` | **Truy vết**: `NFR-05`
- **User Story**: Là một **Người dùng gặp rủi ro lộ mật khẩu hoặc quên mật khẩu (`P-01`, `P-02`)**, tôi muốn đổi mật khẩu để tự động đăng xuất mọi thiết bị lạ và có luồng đặt lại mật khẩu khi quên, để không bị khóa vĩnh viễn khỏi tài khoản ở GĐ1.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Change Password & Revoke Others)* **Given** người dùng nhập đúng mật khẩu hiện tại và mật khẩu mới đạt chuẩn độ mạnh, **When** xác nhận đổi mật khẩu, **Then** máy chủ cập nhật mã băm mật khẩu mới (Argon2id), tự động thu hồi toàn bộ Refresh Token của **tất cả các thiết bị khác** (đưa vào `revoked_sessions` + gửi `FORCE_LOGOUT`), giữ phiên hiện tại hoạt động và ghi Audit Log sự kiện đổi mật khẩu.
  2. *(Happy Path — Password Reset)* **Given** người dùng quên mật khẩu trên màn hình đăng nhập, **When** yêu cầu đặt lại mật khẩu, **Then** hệ thống hỗ trợ gửi mã khôi phục một lần ngắn hạn (≤ 15 phút) qua Email (chế độ mở `OQ-01`) **hoặc** sinh mã đặt lại một lần bởi Quản trị viên qua Admin CLI (chế độ tự host đóng `OQ-04`); sau khi đặt lại thành công, toàn bộ phiên thiết bị cũ bị thu hồi sạch.
  3. *(Edge Case — Rate Limit & Anti-Enumeration)* **Given** kẻ tấn công gửi > 5 yêu cầu quên mật khẩu/phút/IP hoặc nhập email không tồn tại, **When** máy chủ xử lý, **Then** yêu cầu vượt ngưỡng bị chặn `429 Too Many Requests`, còn yêu cầu hợp lệ luôn trả thông báo trung lập không tiết lộ tài khoản có tồn tại hay không.
  4. *(Offline / Failure Handling)* **Given** thiết bị mất mạng khi bấm đổi mật khẩu, **When** không thể liên hệ máy chủ, **Then** giao diện thông báo lỗi mạng rõ ràng và giữ nguyên phiên cục bộ không làm hỏng dữ liệu.

#### `US-004`: Tạo Hội thoại 1-1 / Nhóm & Phân quyền Vai trò Phòng (RBAC)
- **Giai đoạn**: `GĐ1b` | **MoSCoW**: `Must-have` | **Story Points**: `5` | **Truy vết**: `NFR-05`
- **User Story**: Là một **Trưởng nhóm (`P-02`)**, tôi muốn tạo hội thoại 1-1 hoặc phòng chat nhóm (≤ 50 thành viên online mục tiêu MVP) với phân quyền rõ ràng (`OWNER`, `ADMIN`, `MEMBER`), để kiểm soát việc thêm/xóa thành viên và ngăn truy cập trái phép.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path)* **Given** người dùng có vai trò `OWNER` hoặc `ADMIN` trong phòng nhóm, **When** thêm/xóa `MEMBER` hoặc đổi tên phòng, **Then** máy chủ xác thực quyền trong bảng bền vững `conversation_members`, cập nhật trạng thái phòng, sinh sự kiện hệ thống có `seq_id` và phân phối tới các thành viên trực tuyến.
  2. *(Edge Case — Chống IDOR & Leo thang Quyền)* **Given** `MEMBER` hoặc người ngoài phòng cố gọi API/khung nhị phân với `conversation_id` bất kỳ để xem lịch sử, gửi tin hoặc đuổi người khác, **When** máy chủ tiếp nhận, **Then** máy chủ kiểm tra quyền thành viên thực tế trên DB, từ chối với `403 FORBIDDEN` và không tiết lộ phòng có tồn tại hay không.
  3. *(Edge Case — Chuyển quyền Chủ phòng)* **Given** `OWNER` rời khỏi nhóm khi còn thành viên khác, **When** xác nhận rời phòng, **Then** hệ thống yêu cầu chọn người kế nhiệm (hoặc tự chuyển `OWNER` cho `ADMIN`/thành viên lâu năm nhất) để không tạo nhóm vô chủ.
  4. *(Offline / Failure Handling)* **Given** người dùng đang ngoại tuyến và bấm tạo nhóm/đổi quyền, **When** không thể xác nhận trên máy chủ, **Then** giao diện thông báo cần kết nối mạng và không tạo phòng "ảo" gây lệch ID.

#### `US-005`: Quản lý Hồ sơ, Tìm Liên hệ & Lưu trữ Khóa Phiên An toàn theo 5 OS
- **Giai đoạn**: `GĐ1a` | **MoSCoW**: `Must-have` | **Story Points**: `3` | **Truy vết**: `NFR-05`
- **User Story**: Là một **Người dùng trên bất kỳ hệ điều hành nào trong 5 OS (`P-01`..`P-04`)**, tôi muốn cập nhật hồ sơ, tìm liên hệ qua Username và được lưu trữ khóa phiên tự động trong kho khóa bảo mật của hệ điều hành, để không bao giờ lộ token dưới dạng văn bản thuần.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path)* **Given** người dùng đăng nhập thành công trên Windows, macOS, Ubuntu/Debian, Android hoặc iOS, **When** ứng dụng lưu Refresh Token / khóa phiên, **Then** thông tin nhạy cảm được lưu qua kho khóa bảo mật gốc từng OS (Windows DPAPI/Credential Manager, macOS Keychain, Linux `libsecret`, Android Keystore, iOS Keychain) — tuyệt đối không lưu plain-text trong file cấu hình.
  2. *(Edge Case — Linux thiếu Secret Service)* **Given** người dùng chạy trên bản Linux tối giản chưa bật keyring daemon (`libsecret`), **When** ứng dụng khởi tạo kho khóa, **Then** hệ thống hiển thị cảnh báo bảo mật rõ ràng kèm hướng dẫn kích hoạt hoặc chế độ phiên tạm trong RAM (hết hạn khi đóng app), không crash im lặng.
  3. *(Failure Handling)* **Given** người dùng tìm Username không tồn tại hoặc cập nhật ảnh đại diện vượt giới hạn/sai định dạng, **When** máy chủ phản hồi lỗi, **Then** giao diện hiển thị thông báo rõ ràng và giữ nguyên hồ sơ cũ trong SQLite cục bộ.

#### `US-006`: Chặn/Bỏ chặn Người dùng, Báo cáo Vi phạm & Xóa Tài khoản Trong Ứng dụng (Store Compliance)
- **Giai đoạn**: `GĐ2` | **MoSCoW**: `Should-have` (`Must-have GĐ2 & Store`) | **Story Points**: `5` | **Truy vết**: `NFR-03`, `NFR-05`
- **User Story**: Là một **Người dùng trên thiết bị di động/desktop (`P-02`, `P-04`)**, tôi muốn chặn người làm phiền, báo cáo nội dung vi phạm và có thể tự xóa hoàn toàn tài khoản ngay trong ứng dụng, để bảo vệ sự riêng tư và đáp ứng đầy đủ chính sách bắt buộc của Apple App Store & Google Play.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Block/Unblock)* **Given** Người A bấm "Chặn" Người B, **When** Người B gửi tin nhắn 1-1 hoặc bấm gọi cho Người A, **Then** máy chủ chặn chuyển tiếp toàn bộ tin nhắn 1-1 và **từ chối đẩy PushKit/FCM cuộc gọi đến** từ Người B sang Người A (trạng thái chặn đồng bộ trên mọi thiết bị của Người A); khi Người A bấm "Bỏ chặn", liên lạc được khôi phục cho các tin nhắn mới sau đó.
  2. *(Happy Path — Report Abuse — Apple Guideline 1.2)* **Given** người dùng chọn "Báo cáo vi phạm" trên một tin nhắn hoặc tài khoản, **When** gửi lý do báo cáo, **Then** máy chủ ghi nhận bản ghi báo cáo vào hàng đợi xử lý cho Admin kèm Audit Log và gợi ý ngay tùy chọn "Chặn người dùng này".
  3. *(Happy Path — In-App Account Deletion — Apple 5.1.1(v) & Play Policy)* **Given** người dùng mở Cài đặt → "Xóa tài khoản" và xác thực lại mật khẩu, **When** xác nhận xóa, **Then** máy chủ thu hồi ngay toàn bộ thiết bị qua `revoked_sessions`, ẩn danh/xóa dữ liệu định danh tài khoản khỏi hệ thống theo chính sách bảo lưu Audit Log tối thiểu, rời sạch các phòng nhóm và xóa sạch dữ liệu cục bộ trên thiết bị hiện tại.
  4. *(Offline / Failure Handling)* **Given** thiết bị mất mạng khi bấm Chặn hoặc Xóa tài khoản, **When** thao tác không thể ghi nhận lên máy chủ, **Then** giao diện thông báo cần có Internet để hoàn tất và không hiển thị trạng thái đã chặn/đã xóa giả.

---

### `EP-02`: Nhắn tin Siêu nhẹ Local-First, Tìm kiếm FTS5 & Đồng bộ Delta Đa thiết bị *(GĐ1 — Must-have)*

#### `US-007`: Khung Nền tảng `core-sdk` Rust, Cầu nối `flutter_rust_bridge` v2, Kênh Binary WebSocket & CI Cross-Compile 5 OS
- **Giai đoạn**: `GĐ1a` | **MoSCoW**: `Must-have` | **Story Points**: `5` | **Truy vết**: `NFR-01`, `NFR-03`
- **User Story**: Là một **Đội ngũ phát triển đa nền tảng (`A4`)**, tôi muốn thiết lập sẵn lõi `core-sdk` Rust gắn với giao diện Flutter qua `flutter_rust_bridge` v2 (Control Plane), kết nối Binary WebSocket over TLS 1.3 và kiểm tra biên dịch chéo tự động cho cả 5 hệ điều hành trên CI ngay từ GĐ1, để mọi tính năng chat/call xây trên cùng một nền móng chắc chắn.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Clean Boundary)* **Given** ứng dụng Flutter khởi chạy và gọi khởi tạo `core-sdk` qua `flutter_rust_bridge` v2, **When** đăng nhập và thiết lập kênh nhị phân (WSS over TLS 1.3), **Then** `core-sdk` đẩy luồng sự kiện trạng thái kết nối (`CONNECTING`, `CONNECTED`, `OFFLINE`) về Flutter qua `StreamSink` bất đồng bộ mà không chặn Main UI Thread; Dart tuyệt đối không mở trực tiếp socket mạng hay file SQLite.
  2. *(Happy Path — 5 OS Cross-Compile CI Gate)* **Given** mọi thay đổi mã nguồn ở GĐ1, **When** pipeline CI chạy tự động, **Then** hệ thống xác minh biên dịch thành công (`compile check` cho `core-sdk` Rust + codegen FFI) trên đủ **5 target nền tảng** (Windows, macOS, Ubuntu/Debian Linux, Android, iOS) để phát hiện ngay lỗi phụ thuộc đặc thù OS.
  3. *(Edge Case — Protocol Version Negotiation)* **Given** Client phiên bản cũ kết nối với Server có thay đổi phá vỡ giao thức trong tương lai, **When** bắt tay khởi tạo phiên, **Then** Server kiểm tra `protocol_version` và trả mã `UPGRADE_REQUIRED` rõ ràng thay vì giải mã sai khung nhị phân gây crash.
  4. *(Offline / Failure Handling)* **Given** chứng chỉ TLS không hợp lệ hoặc mất kết nối mạng trong lúc bắt tay WSS, **When** kết nối thất bại, **Then** lõi Rust từ chối kết nối không an toàn (không bỏ qua kiểm tra TLS), phát sự kiện `OFFLINE` về UI và kích hoạt chu kỳ kết nối lại an toàn.

#### `US-008`: Lõi Lưu trữ SQLite WAL Single-Writer/Reader Pool (Private Sandbox), Bảo trì `-wal` & Cold-Start UI Tức thì
- **Giai đoạn**: `GĐ1a` | **MoSCoW**: `Must-have` | **Story Points**: `5` | **Truy vết**: `NFR-01`, `NFR-04`
- **User Story**: Là một **Người dùng đa thiết bị (`P-01`, `P-03`)**, tôi muốn mở ứng dụng là thấy ngay danh sách hội thoại từ SQLite cục bộ không cần chờ mạng, và không bao giờ gặp lỗi đứng app (`SQLITE_BUSY`), phình file `-wal` hay crash khóa file trên iOS.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Cold Start & Private Sandbox)* **Given** thiết bị có sẵn 100.000 tin nhắn trong SQLite cục bộ (lưu độc quyền trong **private sandbox của Main App**, không chia sẻ ghi xuyên tiến trình với iOS NSE) và **đang tắt mạng**, **When** mở lạnh ứng dụng, **Then** Flutter đọc qua Read-Only Pool của lõi Rust và hiển thị danh sách hội thoại trong **≤ 800 ms (P95 Desktop)** / **≤ 1.000 ms (P95 Mobile tầm trung)**.
  2. *(Happy Path — Concurrency Safety)* **Given** lõi Rust đang ghi lô 5.000 tin nhắn đồng bộ (chia nhỏ 500–1.000 dòng/transaction) trong khi UI cuộn nhanh và đọc song song, **When** chạy bài test tải đồng thời, **Then** 100% thao tác ghi đi qua **Single-Writer** tách biệt với **Read-Only Pool**, ghi nhận **0 lỗi `SQLITE_BUSY`** và UI không khựng khung hình.
  3. *(Edge Case — WAL Checkpoint & Storage Hygiene)* **Given** ứng dụng phát sinh lượng ghi WAL lớn, **When** ứng dụng vào trạng thái nhàn rỗi hoặc sạc pin, **Then** lõi Rust chủ động chạy `wal_checkpoint(PASSIVE/TRUNCATE)` và `incremental_vacuum`, bảo đảm file `-wal` được thu gọn sạch.
  4. *(Failure Handling — Power Loss Recovery)* **Given** thiết bị tắt nguồn đột ngột giữa giao dịch ghi, **When** khởi động lại ứng dụng, **Then** SQLite WAL phục hồi nguyên vẹn trạng thái nhất quán cuối cùng, không mất tin đã lưu và tự đồng bộ tiếp từ `local_last_seq`.

#### `US-009`: Gửi & Nhận Tin nhắn Văn bản 1-1 Thời gian thực, Optimistic UI & Chống Trùng lặp (`client_msg_id`)
- **Giai đoạn**: `GĐ1a` | **MoSCoW**: `Must-have` | **Story Points**: `5` | **Truy vết**: `NFR-02`, `NFR-04`
- **User Story**: Là một **Người dùng nhắn tin 1-1 hàng ngày (`P-01`..`P-04`)**, tôi muốn tin nhắn xuất hiện tức thì khi bấm gửi, đến tay đối phương trong tích tắc và tuyệt đối không bị gửi lặp hay mất tin khi mạng chập chờn.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Optimistic UI & 1-1 Latency SLO)* **Given** hai người dùng đang trực tuyến cùng khu vực trên 1 VPS 2 GB RAM, **When** Người A gửi tin văn bản (≤ 16 KB), **Then** lõi Rust ghi ngay vào Outbox SQLite kèm `client_msg_id` duy nhất và đẩy lên UI ở **0ms cảm nhận** (`SENDING`), gửi qua khung nhị phân tới server, và Người B nhận tin với độ trễ End-to-End **P95 ≤ 150 ms / P99 ≤ 350 ms** (0% mất tin sau Server ACK).
  2. *(Edge Case — Server Idempotency)* **Given** Server đã lưu tin nhắn của Người A nhưng gói `ACK` bị rơi trên đường về khiến Client gửi lại đúng `client_msg_id` 3 lần, **When** Server nhận các gói trùng, **Then** Server không tạo bản ghi mới mà trả lại đúng `server_msg_id` và `seq_id` ban đầu; cả hai phía chỉ hiển thị đúng 1 tin nhắn.
  3. *(Failure Handling — Oversized / Rate Limited)* **Given** tin nhắn vượt 16 KB hoặc chạm ngưỡng `RATE_LIMITED`, **When** Server từ chối, **Then** tin nhắn giữ nguyên nội dung trên UI với trạng thái lỗi rõ ràng (kèm nút "Thử lại" nếu bị giới hạn tốc độ) và không ngắt kết nối WebSocket tức thì.

#### `US-010`: Phân phối Tin nhắn Nhóm (≤ 50 thành viên online) & Đồng bộ Đa thiết bị
- **Giai đoạn**: `GĐ1b` | **MoSCoW**: `Must-have` | **Story Points**: `3` | **Truy vết**: `NFR-02`, `NFR-04`
- **User Story**: Là một **Thành viên làm việc nhóm trên nhiều thiết bị (`P-01`, `P-02`)**, tôi muốn tin nhắn trong nhóm chat được phân phối nhanh tới tất cả thành viên trực tuyến và tự động đồng bộ sang mọi thiết bị khác của chính tôi.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Group Delivery SLO)* **Given** phòng nhóm có 50 thành viên đang trực tuyến trên 1 VPS 2 GB RAM, **When** một thành viên gửi tin nhắn, **Then** máy chủ kiểm tra quyền thành viên hợp lệ, cấp `seq_id` tăng đơn điệu cho phòng và phân phối tin tới toàn bộ thành viên online với độ trễ **P95 ≤ 250 ms / P99 ≤ 500 ms**.
  2. *(Happy Path — Self Multi-Device Echo)* **Given** Người A đăng nhập đồng thời trên Laptop và Điện thoại, **When** Người A gửi tin nhắn (1-1 hoặc nhóm) từ Laptop, **Then** Điện thoại tự nhận bản đồng bộ tin nhắn đã gửi đó đúng thứ tự `seq_id` và không đếm thành tin chưa đọc.
  3. *(Edge Case — Thành viên bị xóa đồng thời)* **Given** Người B vừa bị `ADMIN` xóa khỏi phòng 100 ms trước khi gửi tin, **When** tin nhắn của Người B chạm máy chủ, **Then** máy chủ từ chối với `403 FORBIDDEN` và không phân phối tin đó tới các thành viên còn lại.

#### `US-011`: Sửa & Thu hồi Tin nhắn / Tệp Đính kèm Kèm Revocation Tombstone (90–180 ngày) & Xóa FTS5
- **Giai đoạn**: `GĐ1b` | **MoSCoW**: `Must-have` | **Story Points**: `5` | **Truy vết**: `NFR-01`, `NFR-02`
- **User Story**: Là một **Kỹ sư hoặc Quản lý (`P-01`, `P-02`)**, tôi muốn sửa lỗi chính tả hoặc thu hồi vĩnh viễn tin nhắn/tệp nhạy cảm vừa gửi nhầm cho mọi người, và chắc chắn rằng ngay cả các thiết bị phụ mở muộn sau khi hết TTL 30 ngày cũng tự xóa sạch tin đó khỏi lịch sử lẫn ô tìm kiếm.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Edit Message)* **Given** người gửi chọn "Sửa tin nhắn" văn bản của chính mình (trong cửa sổ cho phép, ví dụ 24 giờ), **When** lưu nội dung mới, **Then** Server phát delta cập nhật kèm cờ `edited_at`; mọi thiết bị trực tuyến cập nhật nội dung mới trong SQLite lẫn chỉ mục FTS5 và hiển thị nhãn nhỏ *"Đã chỉnh sửa"*.
  2. *(Happy Path — Revoke for Everyone & Tombstone)* **Given** người gửi (hoặc `OWNER`/`ADMIN` trong nhóm) bấm "Thu hồi cho mọi người" một tin nhắn hoặc tệp đính kèm, **When** máy chủ thực thi, **Then** máy chủ xóa ngay nội dung/blob tệp đính kèm trên server, ghi bản ghi **Revocation Tombstone siêu nhẹ** (`conversation_id`, `msg_id`, `revoked_at`, lưu bền vững **90–180 ngày** tách khỏi bảng TTL), và phát sự kiện thu hồi để mọi Client thay nội dung bằng *"Tin nhắn đã được thu hồi"* đồng thời **xóa sạch khỏi chỉ mục tìm kiếm FTS5**.
  3. *(Edge Case — Chống "Bóng ma tin nhắn" sau TTL 7–30 ngày)* **Given** Tin nhắn X bị thu hồi ở Ngày 3, đến Ngày 20 phân vùng TTL chứa tin gốc đã bị xóa, rồi Ngày 45 Thiết bị B (từng tải Tin nhắn X lúc Ngày 1) mở lại ứng dụng, **When** Thiết bị B đồng bộ lại với Server, **Then** Thiết bị B nhận danh sách **Revocation Tombstone** còn hạn (90–180 ngày), lập tức xóa sạch nội dung Tin nhắn X và xóa khỏi chỉ mục FTS5 trên Thiết bị B — tìm kiếm từ khóa của Tin nhắn X trả về 0 kết quả.
  4. *(Failure Handling — Sửa/Thu hồi ngoại tuyến hoặc sai quyền)* **Given** người dùng không phải tác giả (và không phải `ADMIN`/`OWNER`) cố sửa/thu hồi tin nhắn người khác, **When** gửi lệnh lên server, **Then** máy chủ từ chối `403 FORBIDDEN`; nếu người dùng ngoại tuyến khi bấm thu hồi, UI báo rõ cần kết nối mạng để xác nhận thu hồi cho mọi người.

#### `US-012`: Gửi & Nhận Ảnh / Tệp Đính kèm qua HTTP/2 Streaming I/O, Chống Image Bomb & Trần Đĩa Media
- **Giai đoạn**: `GĐ1b` | **MoSCoW**: `Must-have` | **Story Points**: `5` | **Truy vết**: `NFR-04`, `NFR-05`
- **User Story**: Là một **Người dùng chia sẻ ảnh chụp lỗi/tài liệu (`P-01`, `P-03`)**, tôi muốn gửi ảnh nén và tệp tin ≤ 25 MB mà không làm nghẽn khung chat WebSocket, không làm sập RAM máy chủ/thiết bị bởi ảnh độc hại và bảo vệ an toàn dung lượng ổ cứng VPS.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Separate HTTP/2 Streaming Plane)* **Given** người dùng gửi ảnh hoặc tệp ≤ 25 MB trong phòng hợp lệ, **When** truyền tải, **Then** tệp đi qua **luồng HTTP/2 Streaming I/O riêng biệt** (hoặc Presigned URL lên Object Storage S3/R2), tách hoàn toàn khỏi WebSocket Chat Plane; Server xử lý theo khối nhỏ (**≤ 64 KB buffer/stream**, không giữ trọn file 25 MB trong RAM) và kiểm tra quyền thành viên + `revoked_sessions` trên mọi yêu cầu tải lên/tải xuống.
  2. *(Happy Path — Anti-Image Decompression Bomb & Safe Headers)* **Given** Client nhận hoặc chọn một tệp ảnh, **When** nén ảnh & sinh thumbnail tại Client trước khi gửi, **Then** Client kiểm tra header độ phân giải đầu vào và **từ chối giải mã mọi ảnh `> 8192 × 8192 px`** trước khi cấp phát bitmap; phía Server kiểm tra **Magic Bytes** thực tế (không tin đuôi file) và luôn trả về header **`X-Content-Type-Options: nosniff`** + **`Content-Disposition: attachment`** (trừ whitelist ảnh an toàn đã xác thực magic bytes).
  3. *(Edge Case — Quá cỡ / Quá quota / Tệp hết TTL hoặc bị Early Eviction)* **Given** tệp > 25 MB hoặc người dùng vượt quota **100 MB/ngày** hoặc tệp đã hết hạn TTL / bị giải phóng sớm do đĩa > 75%, **When** tải lên hoặc tải xuống, **Then** Server chặn ngay ở tầng `Content-Length`/quota trước khi ghi đĩa, hoặc trả `MEDIA_EXPIRED` để UI hiển thị *"Tệp đính kèm đã hết hạn lưu trữ trên máy chủ"* không quay vòng vô hạn.
  4. *(Offline / Failure Handling)* **Given** đứt mạng giữa chừng khi đang tải tệp 15 MB, **When** luồng HTTP/2 bị ngắt, **Then** UI đánh dấu `UPLOAD_FAILED` kèm nút "Thử lại", và tệp mồ côi tải dở trên máy chủ được dọn sạch sau thời gian ân hạn 24 giờ.

#### `US-013`: Đồng bộ Delta theo `seq_id`, Vá Lỗ hổng (Gap-Fill), `last_read_seq_id` Bền vững & Gom gói (Batching)
- **Giai đoạn**: `GĐ1a` | **MoSCoW**: `Must-have` | **Story Points**: `5` | **Truy vết**: `NFR-02`, `NFR-04`
- **User Story**: Là một **Người dùng đa thiết bị (`P-01`, `P-02`)**, tôi muốn khi mở lại app chỉ tải phần Delta còn thiếu siêu nhanh, đúng thứ tự tuyệt đối, bảo toàn chính xác số tin chưa đọc dù qua nhiều chu kỳ TTL và gom gọn các gói ACK/đã xem để tiết kiệm băng thông/pin.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Delta Sync SLO)* **Given** thiết bị ngoại tuyến và có ≤ 200 tin mới trong cửa sổ TTL, **When** kết nối lại kèm `(client_epoch, local_last_seq)`, **Then** Server gửi phần Delta nhị phân (nén khi payload lớn) và Client ghi SQLite + cập nhật UI trong **P95 ≤ 400 ms**.
  2. *(Happy Path — Persistent Read State & Batching)* **Given** người dùng đọc qua 30 tin nhắn liên tiếp, **When** gửi ACK/đã xem, **Then** lõi Rust gom nhiều sự kiện nhỏ vào 1 khung nhị phân theo cửa sổ **50–150 ms**; Server lưu `last_read_seq_id` trong bảng bền vững `conversation_members` (tách khỏi phân vùng TTL) nên số tin chưa đọc (`unread badge`) luôn chính xác giữa mọi thiết bị kể cả sau nhiều tháng xóa phân vùng.
  3. *(Edge Case — Gap Detection & Recovery)* **Given** thiết bị nhận sự kiện `seq_id = 105` khi `local_last_seq = 102`, **When** lõi Rust phát hiện khoảng hở (`105 > 102 + 1`), **Then** lõi tự gọi vá đúng đoạn `[103..104]`, chỉ nâng `local_last_seq` khi chuỗi liên tiếp đầy đủ.
  4. *(Failure Handling — Server Drop)* **Given** Server ngắt kết nối do slow-consumer giữa lúc đồng bộ Delta, **When** Client nối lại, **Then** Client tiếp tục từ `local_last_seq` mới nhất đã commit vào SQLite mà không mất hay trùng tin.

#### `US-014`: Xử lý Hết hạn TTL (`SYNC_GAP_EXPIRED` Chống Báo động Giả) & Phục hồi Sau Backup (`TIMELINE_EPOCH_RESET`)
- **Giai đoạn**: `GĐ1a` | **MoSCoW**: `Must-have` | **Story Points**: `5` | **Truy vết**: `NFR-02`
- **User Story**: Là một **Người dùng lâu ngày mới mở thiết bị phụ (`P-04`) hoặc đang dùng hệ thống vừa phục hồi sau sự cố đĩa (`P-05`)**, tôi muốn ứng dụng chỉ báo khoảng trống TTL khi thực sự có tin nhắn bị quá hạn, và tự phục hồi mượt mà nếu máy chủ vừa khôi phục từ bản backup có lùi `seq_id`.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Strict `SYNC_GAP_EXPIRED` Condition)* **Given** Server duy trì bảng bền vững `conversations (head_seq_id, min_retained_seq_id, timeline_epoch)`, **When** Thiết bị B gửi `local_last_seq` của một phòng đã tắt máy 45 ngày, **Then** Server **CHỈ trả `SYNC_GAP_EXPIRED`** khi thỏa mãn đồng thời **`local_last_seq < head_seq_id` VÀ `local_last_seq + 1 < min_retained_seq_id`**; Thiết bị B giữ nguyên lịch sử cũ, chèn dấu mốc UI tường minh (*"Một số tin nhắn cũ hơn [N] ngày không còn trên máy chủ"*) và tải Snapshot + Delta trong cửa sổ TTL còn lại.
  2. *(Edge Case — Zero False-Positive trên Phòng Im lặng > 30 ngày)* **Given** Phòng A dừng chat ở `head_seq_id = 50`, sau 30 ngày toàn bộ phân vùng tin nhắn cũ đã bị `DROP PARTITION` nhưng không có tin mới (`local_last_seq == head_seq_id == 50`), **When** Thiết bị B mở lại và đồng bộ, **Then** Server trả `UP_TO_DATE` — **tuyệt đối không hiện cảnh báo mất tin giả tạo** và giữ nguyên `last_read_seq_id`.
  3. *(Edge Case — `TIMELINE_EPOCH_RESET` sau Backup Restore có `RPO > 0`)* **Given** VPS vừa khôi phục từ bản backup `00:00` khiến `timeline_epoch` tăng lên `epoch + 1` và `server_head_seq (1.000) < local_last_seq (1.500)` của Client, **When** Client kết nối gửi `(client_epoch, local_last_seq)`, **Then** Server trả mã **`TIMELINE_EPOCH_RESET (new_epoch, server_head_seq)`**; lõi Rust đóng an toàn nhánh lịch sử cục bộ cũ (giữ nguyên các tin đã lưu dưới `old_epoch` không xung đột khóa chính), chèn dấu mốc khôi phục hệ thống vào UI và đặt lại con trỏ đồng bộ theo `(new_epoch, server_head_seq)` để chat tiếp bình thường.
  4. *(Failure Handling — Interrupted Snapshot)* **Given** đứt mạng giữa lúc tải Snapshot sau `SYNC_GAP_EXPIRED` hoặc `TIMELINE_EPOCH_RESET`, **When** mạng nối lại, **Then** thao tác phục hồi chạy lại an toàn (idempotent), không tạo dấu mốc trùng lặp.

#### `US-015`: Tìm kiếm Toàn văn Tin nhắn Ngoại tuyến Tức thì (FTS5 Tiếng Việt `đ/Đ ↔ d`) & Phân trang Lịch sử
- **Giai đoạn**: `GĐ1a` | **MoSCoW**: `Must-have` | **Story Points**: `5` | **Truy vết**: `NFR-01`
- **User Story**: Là một **Kỹ sư có hàng trăm nghìn tin nhắn tiếng Việt (`P-01`)**, tôi muốn tìm kiếm từ khóa có dấu lẫn không dấu (kể cả chữ `đ/Đ`) ngay khi không có mạng trong vài chục mili-giây và nhảy đúng vị trí tin nhắn cũ.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — FTS5 Latency SLO)* **Given** SQLite cục bộ chứa 100.000 tin nhắn và thiết bị đang ngoại tuyến, **When** người dùng tìm kiếm từ khóa (phân trang limit 50/lần), **Then** truy vấn FTS5 External Content (`content='messages'`) qua Read-Only Pool trả kết quả trong **P95 ≤ 30 ms (Desktop)** / **P95 ≤ 60 ms (Mobile)** kèm đoạn trích nổi bật.
  2. *(Happy Path — Vietnamese Normalization `đ/Đ ↔ d`)* **Given** lịch sử có tin nhắn chứa *"đồng bộ dữ liệu ĐỒNG HỒ"*, **When** người dùng gõ tìm không dấu `"dong bo"` hoặc `"dong ho"` hoặc gõ có dấu đầy đủ, **Then** bộ chuẩn hóa văn bản ánh xạ **`đ/Đ ↔ d`** khớp chính xác 100% kết quả mà vẫn đảm bảo SLO ≤ 30–60 ms.
  3. *(Edge Case — Ký tự đặc biệt & Jump to Context)* **Given** người dùng nhập ký tự cú pháp FTS5 (`"`, `*`, `OR`, `-`) rồi bấm vào một kết quả từ 6 tháng trước, **When** thực thi, **Then** lõi Rust thoát ký tự an toàn (không lỗi SQL), mở phòng chat và tải phân trang xung quanh tin nhắn đích mà không nạp toàn bộ 100.000 dòng vào RAM.
  4. *(Edge Case — Loại trừ Tin đã Thu hồi)* **Given** tin nhắn đã bị thu hồi qua `US-011`, **When** tìm lại từ khóa cũ của tin đó, **Then** FTS5 trả về 0 kết quả cho tin đã thu hồi.

#### `US-016`: Hàng đợi Gửi Ngoại tuyến (Offline Outbox) & Kết nối lại Chống Bão (Backoff + Jitter)
- **Giai đoạn**: `GĐ1a` | **MoSCoW**: `Must-have` | **Story Points**: `5` | **Truy vết**: `NFR-02`, `NFR-04`
- **User Story**: Là một **Người dùng ở vùng sóng yếu (`P-03`, `P-04`)**, tôi muốn tiếp tục soạn và gửi tin nhắn khi mất sóng để ứng dụng tự gửi đúng thứ tự khi có mạng lại, đồng thời không đốt pin thử kết nối liên tục trong thang máy.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path)* **Given** thiết bị mất Internet, **When** người dùng gửi 5 tin nhắn liên tiếp rồi tắt app mở lại, **Then** 5 tin lưu bền vững trong `outbox` SQLite (`PENDING`) và tự gửi đúng thứ tự kèm `client_msg_id` gốc ngay khi có mạng lại.
  2. *(Happy Path — Truncated Exponential Backoff + Full Jitter)* **Given** kết nối WSS bị rớt hoặc máy chủ đang bảo trì, **When** lõi Rust kết nối lại, **Then** chu kỳ giãn dần từ **500 ms** tới tối đa **30 giây** kèm **±30% Jitter** chống *Thundering Herd*.
  3. *(Edge Case — OS Connectivity Change)* **Given** backoff đang chờ ở mốc 25 giây, **When** hệ điều hành báo thiết bị vừa chuyển sang mạng Wi-Fi/4G khả dụng, **Then** lõi Rust đặt lại backoff và kết nối ngay (≤ 1 giây).
  4. *(Failure Handling — Permanent Error Isolation)* **Given** tin nhắn 1 gửi vào phòng đã bị đuổi (`403 FORBIDDEN`) nằm trước tin nhắn 2 gửi vào phòng khác, **When** đẩy hàng đợi Outbox, **Then** tin 1 dừng retry chuyển sang `FAILED_NO_PERMISSION`, không làm tắc tin 2.

---

### `EP-03`: Gọi Thoại & Video 1-1 P2P Thích ứng Mạng yếu *(GĐ2 — Should-have / Must-have GĐ2)*

#### `US-017`: Báo hiệu Cuộc gọi 1-1 (Call Signaling) trên Kênh Nhị phân & Đồng bộ Đổ chuông Đa thiết bị
- **Giai đoạn**: `GĐ2` | **MoSCoW**: `Should-have` (`Must-have GĐ2`) | **Story Points**: `5` | **Truy vết**: `NFR-03`
- **User Story**: Là một **Người dùng đa thiết bị (`P-02`)**, tôi muốn bấm gọi thoại/video 1-1 tức thì ngay trong phòng chat, và khi tôi nhấc máy trên một thiết bị thì mọi thiết bị còn lại tự ngừng đổ chuông.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path)* **Given** Người A gọi 1-1 cho Người B đang trực tuyến (và không bị Người B chặn), **When** lõi Rust gửi `CALL_INVITE` + Trickle ICE qua kênh nhị phân, **Then** mọi thiết bị hoạt động của Người B đổ chuông; khi Người B nhận máy trên Laptop, Server phát `CALL_ANSWERED_ELSEWHERE` để Điện thoại tắt chuông trong ≤ 1 giây.
  2. *(Edge Case — Glare / Gọi nhau đồng thời)* **Given** Người A và Người B gọi 1-1 cho nhau trong cùng < 500 ms, **When** hai `CALL_INVITE` giao nhau, **Then** máy trạng thái giải quyết tất định để tự khớp nối thành 1 cuộc gọi duy nhất.
  3. *(Edge Case — Timeout & Cancel)* **Given** không bắt máy sau 45 giây hoặc Người A hủy sớm, **When** kết thúc đổ chuông, **Then** Server phát `CALL_CANCEL`/`CALL_TIMEOUT` và ghi 1 sự kiện "Cuộc gọi nhỡ" có `seq_id` vào lịch sử hội thoại.
  4. *(Failure Handling — Busy)* **Given** Người B đang bận cuộc gọi khác, **When** Người A gọi tới, **Then** Người A nhận `BUSY` và không ảnh hưởng cuộc gọi hiện tại của Người B.

#### `US-018`: Gọi Thoại 1-1 WebRTC P2P qua STUN & Fallback TURN (UDP/TCP/TLS 443 L4 SNI) với Opus DTX/FEC/RED
- **Giai đoạn**: `GĐ2` | **MoSCoW**: `Should-have` (`Must-have GĐ2`) | **Story Points**: `8` | **Truy vết**: `NFR-04`
- **User Story**: Là một **Người dùng gọi thoại qua mạng di động hoặc văn phòng có tường lửa chặt (`P-02`, `P-04`)**, tôi muốn cuộc gọi đi thẳng P2P siêu nhẹ nhưng tự vượt tường lửa chỉ mở cổng 443 khi cần, và tiết kiệm tối đa lưu lượng 4G.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — P2P Direct & Setup SLO)* **Given** hai thiết bị không bị Symmetric NAT chặn, **When** bấm chấp nhận cuộc gọi thoại, **Then** WebRTC thiết lập P2P trực tiếp (DTLS-SRTP) qua STUN với thời gian từ lúc bấm nhận đến khi có tiếng **P95 ≤ 1.5 s** (0 băng thông media qua server).
  2. *(Happy Path — Opus Bandwidth Budget)* **Given** cuộc gọi thoại đang chạy, **When** đo băng thông media, **Then** Opus (Mono, 20ms, bật **DTX + In-band FEC**; bật **RED** khi packet loss > 3%) tiêu thụ **16–32 kbps** khi nói và **< 2 kbps** khi im lặng.
  3. *(Edge Case — Symmetric NAT / Corporate Firewall Port 443 L4 SNI)* **Given** tường lửa doanh nghiệp chặn toàn bộ UDP và chỉ mở cổng `TCP 443` trên 1 VPS 1 IPv4, **When** P2P STUN thất bại, **Then** hệ thống tự fallback sang `coturn` (UDP/TCP 3478 hoặc **TURN over TLS cổng 443** định tuyến qua **L4 TLS SNI `turn.<domain>`**) và có tiếng trong **P95 ≤ 2.0 s**.
  4. *(Failure Handling — Thiếu quyền Micro)* **Given** người dùng từ chối quyền micro, **When** nhận cuộc gọi, **Then** vẫn cho phép nghe (tắt mic) kèm nút mở cài đặt quyền micro, không crash.

#### `US-019`: Gọi Video 1-1 P2P Thích ứng Băng thông & Tự động Audio-First Fallback Khi Mạng yếu
- **Giai đoạn**: `GĐ2` | **MoSCoW**: `Should-have` (`Must-have GĐ2`) | **Story Points**: `8` | **Truy vết**: `NFR-04`
- **User Story**: Là một **Người dùng gọi video trên 3G/4G chập chờn (`P-04`)**, tôi muốn chất lượng video tự thích ứng và tự chuyển sang ưu tiên âm thanh khi sóng tụt mạnh để cuộc trò chuyện không bị đứt tiếng.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Native Texture & Adaptive Bitrate)* **Given** gọi video 1-1 trên mạng ổn định, **When** truyền VP9/H.264 phần cứng (360p–720p @ 24–30fps), **Then** video render trực tiếp qua Native Texture (không copy frame qua FFI vào Dart heap) với băng thông **250–900 kbps/chiều**.
  2. *(Happy Path — Audio-First Fallback)* **Given** cuộc gọi video 1-1 đang chạy, **When** băng thông giảm xuống **< 150 kbps** hoặc **packet loss > 8% trong 5 giây liên tiếp**, **Then** hệ thống tự tắt tạm luồng video, dồn ưu tiên cho Opus 12–16 kbps + FEC/RED và hiện biểu ngữ *"Mạng yếu — Đã tạm tắt video để giữ rõ tiếng"*.
  3. *(Edge Case — Auto Recovery)* **Given** đang ở chế độ Audio-first Fallback, **When** mạng ổn định lại ≥ 300 kbps và loss < 3% trong 10 giây, **Then** video tự khôi phục mượt (trừ khi người dùng đã chủ động bấm tắt camera).
  4. *(Failure Handling — Hardware Codec Fallback)* **Given** máy cấu hình thấp không có phần cứng mã hóa VP9, **When** thương lượng SDP, **Then** tự fallback sang H.264 HW (hoặc trần 360p@24fps) chống nóng máy.

#### `US-020`: Điều khiển Trong Cuộc gọi & Phục hồi ICE Khi Chuyển Mạng (Wi-Fi ↔ 4G/5G)
- **Giai đoạn**: `GĐ2` | **MoSCoW**: `Should-have` | **Story Points**: `5` | **Truy vết**: `NFR-04`
- **User Story**: Là một **Người dùng hay di chuyển (`P-02`)**, tôi muốn dễ dàng đổi mic/loa/Bluetooth/camera và giữ cuộc gọi không bị đứt khi chuyển giữa Wi-Fi và 4G/5G.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Controls)* **Given** đang trong cuộc gọi 1-1, **When** tắt/bật mic, cam, đổi camera trước/sau hoặc đổi thiết bị âm thanh (Loa ngoài/Loa trong/Bluetooth/Mic rời), **Then** áp dụng trong ≤ 500 ms và đồng bộ trạng thái mic/cam sang đầu bên kia.
  2. *(Edge Case — Network Handover)* **Given** đang gọi trên Wi-Fi và chuyển sang 4G/5G làm đổi IP, **When** kết nối media đứt tạm thời, **Then** hệ thống thực thi **ICE Restart**, hiện *"Đang kết nối lại..."* và khôi phục trong **≤ 5 giây**.
  3. *(Failure Handling — Total Loss)* **Given** mất mạng hoàn toàn > 20 giây và ICE Restart thất bại, **When** hết timeout, **Then** cuộc gọi đóng sạch sẽ, giải phóng hoàn toàn camera/mic/socket ở hai đầu và hiện *"Mất kết nối mạng"*.

---

### `EP-04`: Tích hợp Sâu Vòng đời Cuộc gọi & Thông báo Đa nền tảng (5 OS) *(GĐ2 — Should-have / Must-have GĐ2)*

#### `US-021`: Xử lý Cuộc gọi Đến & Thông báo Nền trên iOS (Native Swift PushKit "Unconditional Report-Then-End" & Private Sandbox)
- **Giai đoạn**: `GĐ2` | **MoSCoW**: `Should-have` (`Must-have GĐ2`) | **Story Points**: `8` | **Truy vết**: `NFR-01`, `NFR-03`
- **User Story**: Là một **Người dùng iPhone (`P-02`)**, tôi muốn nhận cuộc gọi chuẩn CallKit ngay cả khi tắt app/khóa máy mà tuyệt đối không bao giờ bị iOS thu hồi quyền VoIP Push hay crash `0xdead10cc`.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Instant Native PushKit→CallKit)* **Given** ứng dụng iOS ở nền hoặc đã bị tắt hẳn, **When** nhận VoIP Push qua PushKit, **Then** tầng **Native Swift** gọi `CXProvider.reportNewIncomingCall` **ngay lập tức trong cùng run-loop** (trước khi khởi động Flutter/Rust), hiển thị màn hình chuông CallKit trong ≤ 2 giây.
  2. *(Edge Case — Quy tắc Bắt buộc "Unconditional Report-Then-Immediate-End")* **Given** Người A hủy cuộc gọi sau 300 ms hoặc Người B vừa nhấc máy trên Laptop ngay trước/cùng lúc gói PushKit chạm tới iPhone, **When** callback `pushRegistry(_:didReceiveIncomingPushWith:completion:)` chạy, **Then** Native Swift **vẫn bắt buộc 100% gọi `reportNewIncomingCall`** rồi lập tức gọi `reportCall(with:endedAt:reason: .remoteEnded / .answeredElsewhere)` trong cùng luồng xử lý — tuyệt đối không bỏ qua báo CallKit (0 lần bị iOS kill hoặc khóa VoIP Push).
  3. *(Edge Case — APNs Background & Cấm NSE Chạm SQLite Chính)* **Given** app iOS ở nền > 30 giây và nhận thông báo tin nhắn mới qua APNs, **When** hiển thị thông báo ở GĐ1–GĐ3, **Then** hệ thống dùng APNs Alert chuẩn (hoặc NSE siêu nhẹ `< 24 MB` không chạm SQLite chính), **nghiêm cấm NSE mở ghi chung App Group SQLite WAL** (0 crash `0xdead10cc`, 0 Jetsam kill); Main App giữ độc quyền SQLite trong private sandbox và đồng bộ Delta `≤ 400 ms` khi mở.
  4. *(Failure Handling — Mất mạng khi vừa nhận trên CallKit)* **Given** bấm "Chấp nhận" trên CallKit lúc mạng vừa sập, **When** WebRTC không kết nối được trong 10 giây, **Then** Native Swift đóng phiên CallKit sạch và giải phóng `AVAudioSession`.

#### `US-022`: Xử lý Cuộc gọi Đến & Chạy Nền trên Android 14+ (FGS Types, ConnectionService, `canUseFullScreenIntent()` & FCM)
- **Giai đoạn**: `GĐ2` | **MoSCoW**: `Should-have` (`Must-have GĐ2`) | **Story Points**: `8` | **Truy vết**: `NFR-03`
- **User Story**: Là một **Người dùng Android 14+ / máy OEM Xiaomi, Oppo, Samsung (`P-01`, `P-03`)**, tôi muốn nhận chuông toàn màn hình khi khóa máy và giữ cuộc gọi nền ổn định không bị crash quyền hệ thống.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Strict FGS & Telecom)* **Given** thiết bị Android 14/15 đang trong cuộc gọi và thu nhỏ ứng dụng, **When** dịch vụ nền chạy, **Then** ứng dụng khởi chạy đúng `foregroundServiceType` (`phoneCall`, `microphone`, `camera`) sau khi xác minh đủ quyền runtime, tích hợp Telecom `ConnectionService` (nhường âm thanh khi có cuộc gọi SIM thường), ghi nhận **0 `SecurityException`**.
  2. *(Happy Path — OEM Doze & Full-Screen Intent Check)* **Given** điện thoại ở chế độ Doze (khóa màn hình), **When** có cuộc gọi đến, **Then** Server gửi **FCM High-Priority Data Message** có **TTL 30–45 giây** đánh thức máy; nếu `NotificationManager.canUseFullScreenIntent()` trả `true`, hiển thị màn hình chuông toàn màn hình, ngược lại hiển thị heads-up notification ưu tiên cao kèm nút nghe/từ chối.
  3. *(Edge Case — Stale Call Push)* **Given** gói FCM đến trễ quá 45 giây do mất sóng, **When** thiết bị nhận được, **Then** bỏ qua gói quá hạn (hoặc đối chiếu trạng thái cuộc gọi từ server) để không đổ chuông ma.
  4. *(Failure Handling — Permission Health Wizard)* **Given** thiết bị Android 14+ chưa cấp `POST_NOTIFICATIONS`, **`USE_FULL_SCREEN_INTENT`** (`canUseFullScreenIntent() == false`), hoặc bị OEM hạn chế pin, **When** người dùng mở mục "Kiểm tra Thông báo & Cuộc gọi" (hoặc lần đầu cấp quyền gọi), **Then** ứng dụng hướng dẫn trực tiếp mở đúng trang hệ thống (gồm `ACTION_MANAGE_APP_USE_FULL_SCREEN_INTENT` và cài đặt pin không hạn chế).

#### `US-023`: Thông báo Tin nhắn & Cuộc gọi Đến Native trên Desktop (Windows, macOS, Linux Wayland `xdg-activation`)
- **Giai đoạn**: `GĐ2` | **MoSCoW**: `Should-have` (`Must-have GĐ2`) | **Story Points**: `5` | **Truy vết**: `NFR-03`
- **User Story**: Là một **Người dùng Desktop trên Windows, macOS hoặc Ubuntu Wayland (`P-01`, `P-02`, `P-03`)**, tôi muốn nhận và phản hồi thông báo tin nhắn/cuộc gọi đến bản địa ngay cả trên Wayland vốn cấm tự ép cửa sổ nhảy lên trước.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Native Notifications)* **Given** ứng dụng đang thu nhỏ/chạy nền trên Windows, macOS hoặc Ubuntu/Debian, **When** có tin nhắn hoặc cuộc gọi đến, **Then** hiển thị thông báo bản địa (Windows Toast, macOS Notification Center, Linux `org.freedesktop.Notifications`) kèm âm báo phù hợp.
  2. *(Edge Case — Linux Wayland `xdg-activation` & Action Buttons)* **Given** ứng dụng chạy trên **Ubuntu/Debian Wayland** (nơi compositor chặn app tự giành tiêu điểm cửa sổ và GNOME có thể ẩn khay hệ thống nếu thiếu AppIndicator), **When** có cuộc gọi đến lúc cửa sổ đang ẩn, **Then** thông báo hệ thống đính kèm trực tiếp nút hành động **`Accept` / `Decline`** (trả lời ngay không cần giành focus) + âm chuông, và khi người dùng bấm vào thân thông báo sẽ truyền **`xdg-activation` token** hợp lệ để compositor đưa cửa sổ lên tiền cảnh sạch sẽ.
  3. *(Edge Case — Active Room / DND)* **Given** người dùng đang xem đúng phòng chat X (cửa sổ active) hoặc bật Do Not Disturb, **When** có tin mới trong phòng X, **Then** không phát pop-up thông báo thừa.
  4. *(Failure Handling — Missing Linux Notification Daemon)* **Given** môi trường Linux tối giản không có notification daemon, **When** có cuộc gọi đến, **Then** ứng dụng vẫn phát âm chuông và gắn cờ khẩn cấp (`demands attention`) trên thanh tác vụ thay vì crash.

#### `US-024`: Tối ưu Pin Di động bằng Adaptive Heartbeat, Ngắt WebSocket Nền & Kiểm thử CI/24h
- **Giai đoạn**: `GĐ2` | **MoSCoW**: `Should-have` (`Must-have GĐ2`) | **Story Points**: `5` | **Truy vết**: `NFR-04`
- **User Story**: Là một **Người dùng di động (`P-02`, `P-03`, `P-04`)**, tôi muốn ứng dụng tiêu hao dưới 2% pin/24h khi chờ và có bài kiểm thử tự động trên CI ngăn mọi hồi quy đốt pin.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Background Sleep & Foreground Piggybacking)* **Given** ứng dụng Android/iOS được đưa xuống nền (không có cuộc gọi), **When** quá 15–30 giây, **Then** lõi Rust đóng gọn WebSocket (0% CPU/WebSocket nền), chuyển toàn bộ đánh thức sang APNs/FCM; khi ở Foreground trên 4G/5G, duy trì chu kỳ heartbeat 30–60 giây kèm piggybacking (đặt lại đồng hồ mỗi khi có khung dữ liệu thật).
  2. *(Happy Path — CI Proxy Test & Release Gate 24h)* **Given** quy trình kiểm thử chất lượng pin tách 2 tầng:
     - **(a) Kiểm thử tự động trên CI**: xác minh **0 khung mạng và 0 timer đánh thức** phát sinh từ ứng dụng sau 30 giây vào chế độ nền.
     - **(b) Kiểm thử thực địa Release Gate cuối GĐ2**: đo 24 giờ Standby (nhận 50 push rải rác) đạt **< 2% pin/24h** và CPU Idle **< 0.5%** (Mobile) / **< 1%** (Desktop).
  3. *(Failure Handling — Early NAT Cut)* **Given** nhà mạng cắt socket im lặng sớm hơn chu kỳ 60 giây, **When** gói ping timeout, **Then** lõi Rust phát hiện trong ≤ 5 giây, kết nối lại và hạ tạm chu kỳ heartbeat cho phiên mạng hiện tại.

---

### `EP-05`: Gọi Nhóm 3–16 Người qua SFU Không Giải Mã & Chia sẻ Màn hình Đa OS *(GĐ3 — Should-have / Must-have GĐ3)*

#### `US-025`: Gọi Nhóm 3–16 Người qua SFU Không Giải Mã (VPS 4 GB) với Call Join Token Ngắn hạn
- **Giai đoạn**: `GĐ3` | **MoSCoW**: `Should-have` (`Must-have GĐ3`) | **Story Points**: `8` | **Truy vết**: `NFR-04`, `NFR-05`
- **User Story**: Là một **Thành viên nhóm dự án (`P-01`, `P-02`)**, tôi muốn họp nhóm thoại/video từ 3 đến 16 người với độ trễ thấp, kiểm soát quyền chặt chẽ và chạy gọn 5–10 phòng đồng thời trên 1 VPS 4 GB RAM.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path)* **Given** phòng chat nhóm hợp lệ có 3–16 thành viên tham gia trên VPS 4 GB RAM, **When** từng thành viên bấm vào cuộc gọi, **Then** Server xác minh RBAC phòng và cấp **Call Join Token** có chữ ký (hạn **≤ 5 phút**, chứa `room_id`, `user_id`, `device_id`, `can_publish`, `can_screen_share`); SFU không giải mã (`mediasoup-rs` 1–2 workers) định tuyến gói SRTP với thời gian vào phòng **P95 ≤ 2.0 s** và CPU/core SFU ≤ 70%.
  2. *(Edge Case — Capacity Cap 16)* **Given** phòng gọi đã đủ 16 người, **When** người thứ 17 bấm tham gia, **Then** từ chối lịch sự với `ROOM_CAPACITY_REACHED`, không ảnh hưởng phòng đang chạy.
  3. *(Edge Case — Kick Mid-Call)* **Given** một thành viên bị `ADMIN` xóa khỏi phòng chat trong lúc đang họp SFU, **When** sự kiện xóa xảy ra, **Then** Server ngắt transport SFU của người đó trong ≤ 3 giây và từ chối mọi reconnect.
  4. *(Failure Handling — SFU Worker Crash)* **Given** worker SFU gặp sự cố/khởi động lại, **When** mất kết nối media, **Then** Client nhận `RECONNECT_MEDIA` và tự thương lượng lại phòng SFU mới trong ≤ 5 giây không đóng cửa sổ họp.

#### `US-026`: Nâng cấp Liền mạch từ Gọi 1-1 P2P sang Phòng Nhóm SFU Khi Thêm Người Thứ 3
- **Giai đoạn**: `GĐ3` | **MoSCoW**: `Should-have` (`Must-have GĐ3`) | **Story Points**: `8` | **Truy vết**: `NFR-04`
- **User Story**: Là một **Kỹ sư đang gọi 1-1 (`P-01`)**, tôi muốn mời thêm người thứ 3 ngay trong cuộc gọi để hệ thống tự chuyển sang SFU mà không cần cúp máy gọi lại.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Make-Before-Break)* **Given** A và B đang gọi 1-1 P2P, **When** A mời C và C bấm tham gia, **Then** Server tạo phòng SFU, cấp `Call Join Token` cho A, B, C; A và B thiết lập transport SFU xong trước khi đóng P2P cũ với độ gián đoạn âm thanh chuyển mạch **≤ 1.5 giây**.
  2. *(Edge Case — Invitee Declines / Timeout)* **Given** C từ chối hoặc không nghe sau 45 giây, **When** lời mời kết thúc, **Then** cuộc gọi giữa A và B **giữ nguyên 1-1 P2P**, không tốn tài nguyên SFU.
  3. *(Edge Case — Empty Room Cleanup)* **Given** phòng SFU chỉ còn ≤ 1 người quá 60 giây, **When** hết thời gian chờ, **Then** phòng SFU tự đóng giải phóng ngay RAM worker trên VPS.
  4. *(Failure Handling — SFU Upgrade Error)* **Given** SFU đang đầy hoặc lỗi khởi tạo khi mời C, **When** nâng cấp thất bại, **Then** A nhận thông báo lỗi rõ ràng và **cuộc gọi 1-1 P2P giữa A và B vẫn giữ nguyên**.

#### `US-027`: Tối ưu Băng thông & RAM Gọi Nhóm bằng VP9/AV1 SVC & Viewport-Aware Subscription
- **Giai đoạn**: `GĐ3` | **MoSCoW**: `Should-have` (`Must-have GĐ3`) | **Story Points**: `8` | **Truy vết**: `NFR-04`
- **User Story**: Là một **Người dùng họp nhóm 4–16 người (`P-01`, `P-03`)**, tôi muốn băng thông và RAM luôn nằm trong ngưỡng gọn nhẹ trên cả laptop lẫn điện thoại.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Bandwidth & RAM Budget)* **Given** phòng SFU có 9 người bật cam + 1 người chia sẻ màn hình, **When** đo tài nguyên trên Client, **Then** băng thông giữ **Upload ≤ 1.2 Mbps** và **Download ≤ 1.5 Mbps**; RAM (`Private WS`/`Pss`/`phys_footprint`) giữ **≤ 320 MB (Desktop)** / **≤ 220 MB (Mobile)**.
  2. *(Happy Path — Viewport-Aware & Active Speaker)* **Given** màn hình điện thoại chỉ hiện 4 ô trong 12 người, **When** xem trang 1 hoặc thu nhỏ app, **Then** Client chỉ đăng ký lớp 180p cho ô nhỏ, ưu tiên **2–4 Active Speakers**, và gửi lệnh `pause` luồng video ngoài khung nhìn (hoặc pause toàn bộ video khi thu nhỏ app).
  3. *(Edge Case — Independent BWE)* **Given** 1 thành viên mạng 4G yếu trong phòng 8 người, **When** SFU chạy `transport-cc`/GCC, **Then** chỉ hạ lớp SVC (hoặc Audio-first Fallback) cho **riêng thành viên mạng yếu đó**, 7 người còn lại giữ nguyên độ nét.
  4. *(Failure Handling — Fast Grid Swiping)* **Given** người dùng vuốt trang video liên tục trong < 1 giây, **When** viewport đổi liên tục, **Then** Client áp dụng debounce (200–300 ms) trước khi gửi lệnh pause/resume lên SFU.

#### `US-028`: Chia sẻ Màn hình Chất lượng Chữ Sắc nét trên Windows (WGC + DPI v2) & macOS (TCC Preflight)
- **Giai đoạn**: `GĐ3` | **MoSCoW**: `Should-have` (`Must-have GĐ3`) | **Story Points**: `8` | **Truy vết**: `NFR-03`, `NFR-04`
- **User Story**: Là một **Người dùng Windows nhiều màn hình DPI khác nhau hoặc macOS (`P-02`, `P-03`)**, tôi muốn chia sẻ màn hình/cửa sổ sắc nét chữ viết và có hướng dẫn cấp quyền rõ ràng trên macOS.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Crisp Text & Low Bitrate)* **Given** chia sẻ màn hình/cửa sổ trên Windows hoặc macOS, **When** phát luồng, **Then** gắn `contentHint="detail"`, **5–15 fps**, tiêu thụ **200–800 kbps** khi nội dung tĩnh và hiển thị rõ nét trên cả 5 OS người xem.
  2. *(Edge Case — Windows Mixed DPI)* **Given** Windows 11 có 2 màn hình tỷ lệ **150% DPI** và **100% DPI**, **When** chia sẻ qua Windows Graphics Capture (WGC) + Per-Monitor DPI Awareness v2, **Then** khung hình không bị cắt góc hay lệch tọa độ chuột.
  3. *(Edge Case — macOS TCC Preflight)* **Given** người dùng macOS chưa cấp quyền Screen Recording TCC, **When** bấm "Chia sẻ màn hình", **Then** app kiểm tra trước bằng `CGPreflightScreenCaptureAccess` (không phát hình nền desktop trống), hiện hộp thoại mở thẳng System Settings và nút *"Khởi động lại ứng dụng để áp dụng"*.
  4. *(Failure Handling — Shared Window Closed)* **Given** cửa sổ đang chia sẻ bị đóng đột ngột, **When** nguồn capture dừng, **Then** kết thúc chia sẻ sạch sẽ, báo cả phòng và không làm rớt cuộc gọi.

#### `US-029`: Chia sẻ Màn hình trên Ubuntu/Debian (Wayland PipeWire + X11) & Android (`mediaProjection` FGS)
- **Giai đoạn**: `GĐ3` | **MoSCoW**: `Should-have` (`Must-have GĐ3`) | **Story Points**: `8` | **Truy vết**: `NFR-03`, `NFR-04`
- **User Story**: Là một **Kỹ sư Ubuntu Wayland hoặc Người dùng Android 14+ (`P-01`, `P-03`)**, tôi muốn chia sẻ màn hình mượt mà không bị đen màn hình, treo UI hay văng lỗi hệ thống.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Ubuntu/Debian Wayland PipeWire)* **Given** Ubuntu 22.04/24.04 hoặc Debian 12 chạy **Wayland**, **When** bấm "Chia sẻ màn hình", **Then** gọi bất đồng bộ **`xdg-desktop-portal` + PipeWire** (không treo UI khi chờ hộp thoại hệ thống), chọn màn hình/cửa sổ và phát sắc nét (không màn hình đen) ở 200–800 kbps.
  2. *(Edge Case — X11 Fallback & Portal Cancel)* **Given** phiên X11 (hoặc người dùng bấm Cancel trên hộp thoại Portal Wayland), **When** thực hiện, **Then** X11 dùng capture X11 sạch; bấm Cancel quay lại trạng thái bình thường ngay không kẹt UI.
  3. *(Happy Path — Android 14+ `mediaProjection`)* **Given** Android 14+ đồng ý hộp thoại chia sẻ màn hình hệ thống, **When** bắt đầu phát, **Then** khởi chạy đúng FGS loại `mediaProjection` đúng trình tự Android 14+, ghi nhận **0 `SecurityException`**.
  4. *(Failure Handling — Missing Portal/PipeWire)* **Given** máy Linux thiếu `xdg-desktop-portal` hoặc PipeWire tắt, **When** bấm chia sẻ, **Then** bắt lỗi sạch và hiển thị rõ gói hệ thống cần cài, không crash.

---

### `EP-06`: Đóng gói Phát hành Chuẩn 5 Hệ điều hành & Bảo mật Dữ liệu Nâng cao *(GĐ4 — Could-have / Must-have GĐ4)*

#### `US-030`: Đóng gói & Ký số Bộ cài Chuẩn Desktop (Windows, macOS, Ubuntu/Debian)
- **Giai đoạn**: `GĐ4` | **MoSCoW**: `Could-have` (`Must-have GĐ4`) | **Story Points**: `8` | **Truy vết**: `NFR-03`, `NFR-04`
- **User Story**: Là một **Người dùng Desktop (`P-01`, `P-02`, `P-03`)**, tôi muốn cài đặt ứng dụng gọn nhẹ theo đúng chuẩn hệ điều hành của mình mà không gặp lỗi thiếu thư viện hay xung đột ABI PipeWire.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Realistic Size Budget)* **Given** quy trình build phát hành (strip symbols Rust, `lto=true`), **When** xuất gói cài đặt, **Then** dung lượng đạt chuẩn: Windows `.msi`/`.exe` **≤ 45 MB**, macOS single-arch `.dmg` **≤ 45 MB**, Ubuntu/Debian `.deb` **≤ 45 MB**, và Linux **`AppImage` ≤ 75 MB**.
  2. *(Happy Path — OS Compliance & Host ABI Safety)* **Given** cài trên máy sạch:
     - **Ubuntu 22.04/24.04 & Debian 12**: `AppImage` (build trên glibc nền thấp, `RPATH=$ORIGIN/lib` cho `libcore_sdk.so`, **không đóng gói cứng thư viện daemon xung đột ABI với host PipeWire / XDG Portal**) và `.deb` (khai báo đủ `Depends:`) chạy và chia sẻ màn hình thành công.
     - **macOS**: `.dmg` vượt Gatekeeper với Hardened Runtime, Apple Notarization và đầy đủ Entitlements (`audio-input`, `camera`, `network.client`).
     - **Windows**: Tạo ngoại lệ Firewall hợp lệ, ký số và gỡ cài đặt sạch.
  3. *(Failure Handling — Upgrade DB Preservation)* **Given** cài đè phiên bản mới lên máy có lịch sử SQLite cũ, **When** mở lại app, **Then** dữ liệu lịch sử & phiên đăng nhập bảo toàn nguyên vẹn qua schema migration an toàn.

#### `US-031`: Đóng gói & Tối ưu Bộ cài Mobile (Android `.apk`/`.aab` & iOS `.ipa`)
- **Giai đoạn**: `GĐ4` | **MoSCoW**: `Could-have` (`Must-have GĐ4`) | **Story Points**: `5` | **Truy vết**: `NFR-03`, `NFR-04`
- **User Story**: Là một **Người dùng Mobile (`P-02`, `P-03`, `P-04`)**, tôi muốn tải bản cài gọn nhẹ trên từng kiến trúc CPU và vượt qua kiểm duyệt Google Play / Apple App Store.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Realistic Per-ABI Budget)* **Given** bản phát hành tách ABI (`arm64-v8a`, `armeabi-v7a`) cho Android `.apk`/`.aab` và iOS `.ipa`, **When** đo kích thước tải xuống per-ABI, **Then** đạt **≤ 20 MB** (nhánh GĐ1 chưa WebRTC) và **≤ 35 MB** (nhánh GĐ2–GĐ4 chứa đủ `libwebrtc` + `SQLCipher`).
  2. *(Happy Path — Store Policy Checklist)* **Given** hồ sơ nộp Apple App Store & Google Play, **When** rà soát chính sách, **Then** đầy đủ tính năng Xóa tài khoản (`US-006`), Chặn/Báo cáo vi phạm (`US-006`), mô tả minh bạch quyền FGS/PushKit/CallKit/Camera/Mic, và NSE trên iOS không chạm SQLite WAL của Main App.
  3. *(Failure Handling — Low Device Storage)* **Given** điện thoại còn < 50 MB dung lượng trống, **When** bộ đệm chạm ngưỡng cảnh báo, **Then** app tự dọn bộ đệm thumbnail/media tạm (giữ nguyên tin nhắn text) và cảnh báo người dùng thay vì crash.

#### `US-032`: Mã hóa Toàn bộ CSDL SQLite Cục bộ (SQLCipher) & Đồng bộ Lịch sử Vượt Cửa sổ TTL
- **Giai đoạn**: `GĐ4` | **MoSCoW**: `Could-have` | **Story Points**: `8` | **Truy vết**: `NFR-01`, `NFR-02`
- **User Story**: Là một **Người dùng coi trọng quyền riêng tư & lịch sử dài hạn (`P-01`, `P-04`)**, tôi muốn mã hóa toàn phần file SQLite cục bộ và có thể chuyển lịch sử cũ hơn 30 ngày sang máy mới không cần lưu vĩnh viễn trên server.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — SQLCipher & Encrypt-in-Place Migration)* **Given** bật SQLCipher bằng khóa lưu trong OS Keychain, **When** nâng cấp từ DB GĐ1–GĐ3 (encrypt-in-place migration) hoặc tạo mới, **Then** file SQLite không thể đọc được bằng công cụ SQLite thường khi bị sao chép; Cold-start & FTS5 vẫn giữ trong SLO `NFR-01`.
  2. *(Happy Path — P2P/LAN or Encrypted Local Backup Transfer)* **Given** Thiết bị A giữ lịch sử 2 năm và Thiết bị B mới đăng nhập, **When** ghép đôi quét QR truyền lịch sử mã hóa qua LAN/P2P (hoặc nhập file backup cục bộ đã mã hóa bằng mật khẩu khôi phục), **Then** Thiết bị B hợp nhất không trùng lặp (dựa trên `server_msg_id`/`seq_id`), áp dụng Revocation Tombstone hiện có và đánh chỉ mục lại FTS5.
  3. *(Failure Handling — Interruption)* **Given** kết nối LAN/P2P ngắt ở 60%, **When** nối lại, **Then** tiếp tục theo khối (resumable chunking) hoặc rollback sạch không hỏng DB Thiết bị B.

#### `US-033`: Tùy chọn Mã hóa Đầu cuối Nâng cao (E2EE Chat + iOS NSE Spool Files & SFrame cho SFU)
- **Giai đoạn**: `GĐ4` | **MoSCoW**: `Could-have` | **Story Points**: `8` | **Truy vết**: `NFR-01`, `NFR-05`
- **User Story**: Là một **Người dùng trao đổi thông tin tối mật (`P-01`, `P-02`)**, tôi muốn bật chế độ E2EE cho hội thoại & cuộc gọi nhóm SFU để máy chủ hoàn toàn không đọc được nội dung, đồng thời thông báo đẩy E2EE trên iOS vẫn hoạt động an toàn không lỗi `0xdead10cc`.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — E2EE Messaging & SFrame)* **Given** hội thoại bật E2EE (Double Ratchet / Sender Keys + SFrame cho SFU), **When** gửi tin nhắn hoặc gọi nhóm, **Then** máy chủ/SFU chỉ thấy bản mã; thành viên hợp lệ đối chiếu được Safety Number và giải mã bình thường.
  2. *(Happy Path — iOS NSE Spool Files Architecture)* **Given** iPhone nhận thông báo đẩy E2EE khi app ở nền, **When** tiến trình iOS NSE (< 24 MB RAM) giải mã nội dung hiển thị, **Then** NSE đọc khóa từ Keychain Group và **chỉ ghi bản tin đã giải mã vào các tệp hàng đợi phẳng độc lập (`append-only encrypted spool files`, tuyệt đối không mở SQLite WAL)** trong App Group; khi Main App mở lại, duy nhất `core-sdk` Single-Writer hợp nhất spool files vào SQLite private sandbox rồi xóa spool.
  3. *(Edge Case — Key Change Notification)* **Given** một thành viên cài lại app làm đổi khóa định danh, **When** tiếp tục chat, **Then** cả phòng nhận cảnh báo minh bạch về thay đổi khóa bảo mật.
  4. *(Failure Handling — Decryption Desync)* **Given** lỗi lệch khóa phiên hiếm gặp, **When** không giải mã được gói tin, **Then** UI hiện trạng thái chờ đồng bộ lại khóa bảo mật và tự tái thiết lập phiên thay vì hiện ký tự rác.

---

## 4. Chi Tiết Production-Readiness, Operations & Scalability Epics

### `EP-07`: Bảo mật Đa tầng, Chống Lạm dụng & Tuân thủ Dữ liệu *(GĐ1 Day-1 & GĐ2 TURN — Must-have)*

#### `US-034`: Bảo vệ Xác thực Mật khẩu Chống Cạn RAM VPS (Argon2id `32 MB × 2 luồng` trên VPS 2 GB)
- **Giai đoạn**: `GĐ1a` | **MoSCoW**: `Must-have` | **Story Points**: `3` | **Truy vết**: `NFR-04`, `NFR-05`
- **User Story**: Là một **Quản trị viên VPS 2 GB RAM (`P-05`)**, tôi muốn băm mật khẩu Argon2id được khóa trần đồng thời nghiêm ngặt để một đợt flood đăng nhập không bao giờ làm cạn RAM máy chủ.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path)* **Given** Argon2id cấu hình **`32 MB × tối đa 2 luồng` (= 64 MB trần RAM)** trên VPS 2 GB (và `32 MB × 3–4 luồng` trên VPS 4 GB), **When** người dùng bình thường đăng nhập, **Then** xác minh hoàn tất trong < 500 ms.
  2. *(Edge Case — Login Flood OOM Defense)* **Given** kẻ tấn công bắn đồng loạt 100 yêu cầu đăng nhập vào VPS 2 GB, **When** chạm trần 2 luồng + hàng đợi ngắn, **Then** RAM Argon2id bị khóa cứng ≤ 64 MB, các yêu cầu thừa nhận nhanh `429`/`503` và VPS không bị OOM Killer giết.
  3. *(Failure Handling — Progressive Lockout)* **Given** sai mật khẩu 5 lần liên tiếp, **When** thử lần 6, **Then** áp dụng khóa tạm tăng dần, ghi Audit Log và giữ thời gian phản hồi đồng nhất chống timing attack.

#### `US-035`: Hệ thống Giới hạn Tốc độ Đa tầng (Rate Limiting), Quota Upload 100 MB/Ngày & Chống Spam
- **Giai đoạn**: `GĐ1a` | **MoSCoW**: `Must-have` | **Story Points**: `5` | **Truy vết**: `NFR-04`, `NFR-05`
- **User Story**: Là một **Quản trị viên Hệ thống (`P-05`)**, tôi muốn áp dụng Rate Limiting gọn nhẹ ở nhiều tầng kèm hạn mức upload ngày để chặn spam tin nhắn/cuộc gọi và ngăn làm đầy ổ cứng VPS.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Multi-Tier Quotas)* **Given** Token Bucket / GCRA chạy ở Proxy & Rust Gateway, **When** kiểm thử vượt ngưỡng:
     - Đăng nhập / Đặt lại mật khẩu: > 5 lần/phút/IP → `429` + `Retry-After`.
     - Mở kết nối WebSocket: > 20 kết nối đồng thời/IP → từ chối ở tầng Proxy.
     - Gửi tin nhắn (`user_id`): > 30 tin/10 giây (burst 15), tối đa 16 KB/tin → trả `RATE_LIMITED` (vi phạm lặp liên tục mới ngắt socket).
     - Tải tệp lên *(GĐ1b)*: > 25 MB/tệp hoặc **> 100 MB/ngày/user** → từ chối ngay trước khi ghi đĩa.
     - Khởi tạo cuộc gọi *(GĐ2)*: > 5 cuộc gọi mới/phút/user → chặn spam chuông.
  2. *(Edge Case — Office Shared NAT)* **Given** 15 nhân viên dùng chung 1 IP văn phòng chat bình thường, **When** truy cập đồng thời, **Then** không ai bị chặn oan.
  3. *(Failure Handling — Bounded Memory)* **Given** hàng chục nghìn IP lạ quét server, **When** bộ đếm hết hạn, **Then** giải phóng tự động (bounded memory), không rò rỉ RAM trên VPS 2 GB.

#### `US-036`: Ghi Nhật ký Không Lộ PII (Zero-PII Structured Logging) & Nhật ký Kiểm toán Bền vững (Audit Log)
- **Giai đoạn**: `GĐ1a` | **MoSCoW**: `Must-have` | **Story Points**: `5` | **Truy vết**: `NFR-05`
- **User Story**: Là một **Quản trị viên Hệ thống (`P-05`)**, tôi muốn log JSON có cấu trúc giúp truy vết sự cố nhanh nhưng 0% lộ dữ liệu cá nhân/nội dung chat, và lưu tách biệt Audit Log bảo mật 90–180 ngày.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Structured Log & Rotation)* **Given** hệ thống chạy sản xuất, **When** ghi log ra `stdout/stderr`, **Then** xuất JSON đủ trường (`timestamp`, `level`, `service`, `trace_id`/`conn_id`, `user_id_hash`, `device_id`, `latency_ms`, `error_code`) với xoay vòng giới hạn tổng dung lượng log **≤ 500 MB**.
  2. *(Happy Path — Zero-PII Check)* **Given** kiểm thử quét tự động toàn bộ log sau chuỗi kịch bản (đăng nhập, đổi mật khẩu, nhắn tin, upload, gọi thoại, lỗi), **When** kiểm tra đầu ra, **Then** ghi nhận **0 lần xuất hiện** nội dung tin nhắn, mật khẩu, Token, SDP chứa IP cá nhân thô hay email/SĐT đầy đủ.
  3. *(Happy Path — Security Audit Log 90–180 ngày)* **Given** sự kiện trọng yếu (đăng nhập, đổi/đặt lại mật khẩu, thêm/thu hồi thiết bị, đổi vai trò phòng, xóa phòng, chặn/báo cáo, xóa tài khoản, Admin khóa tài khoản), **When** hoàn tất, **Then** lưu bản ghi bất biến vào Audit Log tách riêng với cửa sổ **90–180 ngày** (không bị TTL GC 7–30 ngày xóa nhầm).
  4. *(Failure Handling — Disk Pressure)* **Given** phân vùng log chạm ngưỡng cảnh báo, **When** log rotation chạy, **Then** ưu tiên xoay xóa tệp log cũ nhất và phát cảnh báo Sev-1, không làm treo luồng chat.

#### `US-037`: Cấp phát Chứng chỉ TURN Tạm thời (Ephemeral HMAC), L4 TLS SNI Cổng 443 & Giới hạn Băng thông Relay
- **Giai đoạn**: `GĐ2` | **MoSCoW**: `Should-have` (`Must-have GĐ2`) | **Story Points**: `5` | **Truy vết**: `NFR-04`, `NFR-05`
- **User Story**: Là một **Quản trị viên vận hành 1 VPS 1 IPv4 (`P-05`)**, tôi muốn `coturn` chạy TURN-TLS chung cổng `TCP 443` với HTTPS/WSS không xung đột và chỉ cấp chứng chỉ tạm có giới hạn băng thông để chống bị chiếm dụng làm proxy miễn phí.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — L4 TLS SNI Port 443 & Ephemeral HMAC)* **Given** 1 VPS chỉ có 1 IPv4 công cộng, **When** Reverse Proxy cấu hình **L4 TLS SNI/ALPN Multiplexing trên cổng `TCP 443`** (`chat.<domain>` → Rust Gateway, `turn.<domain>` → `coturn`) và người dùng hợp lệ yêu cầu cấu hình ICE, **Then** cả HTTPS/WSS và TURN-TLS 443 hoạt động đồng thời không xung đột cổng; Server cấp chứng chỉ TURN tạm thời (HMAC, gắn `user_id`, hạn **12–24 giờ**) kèm `max-bps` (2–3 Mbps/allocation) và trần số allocation/user.
  2. *(Edge Case — Expired / SSRF Blocking)* **Given** kẻ xấu dùng lại chứng chỉ TURN đã hết hạn hoặc cố relay tới IP nội bộ (`127.0.0.1`, RFC1918), **When** kết nối `coturn`, **Then** bị từ chối ngay (`401`/`403`) và chặn hoàn toàn relay vào mạng nội bộ VPS.
  3. *(Failure Handling — Long Call Credential Refresh)* **Given** cuộc gọi kéo dài sát mốc hết hạn chứng chỉ TURN, **When** cần tạo allocation mới/ICE Restart, **Then** Client tự làm mới chứng chỉ trước khi hết hạn không làm rớt cuộc gọi.

---

### `EP-08`: Độ Tin cậy, Dọn Rác TTL Không Khóa Bảng & Vận hành Siêu nhẹ Day-1 trên 1 VPS *(GĐ1a Day-1 — Must-have)*

#### `US-038`: Tác vụ Dọn Rác TTL 7–30 Ngày Không Khóa Bảng (Daily Partition Drop), Dọn Media Mồ côi & Early Eviction (> 75% SSD)
- **Giai đoạn**: `GĐ1a` | **MoSCoW**: `Must-have` | **Story Points**: `5` | **Truy vết**: `NFR-02`, `NFR-04`, `NFR-05`
- **User Story**: Là một **Quản trị viên VPS (`P-05`)**, tôi muốn hệ thống tự động dọn tin nhắn quá hạn TTL trong < 50 ms không khóa DB và tự giải phóng sớm tệp media cũ nếu ổ SSD chạm 75%, để PostgreSQL không bao giờ bị PANIC vì đầy đĩa.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Daily Partition Drop)* **Given** bảng tin nhắn đệm phân vùng theo ngày và cấu hình TTL `N` ngày (7–30 ngày), **When** tác vụ TTL GC chạy hàng ngày, **Then** tạo sẵn phân vùng các ngày tới, xóa phân vùng quá hạn bằng `DROP PARTITION` trong **< 50 ms**, cập nhật `min_retained_seq_id` trên bảng bền vững `conversations` và **tuyệt đối không chạm vào `conversation_members` (`last_read_seq_id`) hay Revocation Tombstone (90–180 ngày)**.
  2. *(Happy Path — Hard Media Budget & Early Eviction)* **Given** thư mục Media cục bộ trên VPS có trần cứng **≤ 40–50% SSD** (nếu không dùng S3/R2 ngoài), **When** tác vụ dọn media chạy theo lô (`500–1.000` tệp/lô, nghỉ `100–200 ms`, ân hạn **24 giờ** cho tệp mồ côi) HOẶC khi tổng dung lượng SSD vượt **75%**, **Then** cơ chế **LRU/FIFO Early Media Eviction** tự kích hoạt giải phóng sớm các blob media cũ nhất để kéo dung lượng đĩa về vùng an toàn mà vẫn giữ nguyên toàn bộ tin nhắn text & PostgreSQL WAL.
  3. *(Edge Case — Zero Latency Spike)* **Given** hệ thống đang chịu tải 100–150 msg/s trên VPS 2 GB, **When** TTL GC chạy đồng thời, **Then** độ trễ tin nhắn vẫn đạt **P95 ≤ 150 ms** và 0 lỗi lock timeout.
  4. *(Failure Handling — GC Alert)* **Given** TTL GC thất bại 2 lần liên tiếp, **When** ghi nhận lỗi, **Then** giữ nguyên tính nhất quán dữ liệu và gửi cảnh báo **Sev-2** cho Ops.

#### `US-039`: Bảo vệ RAM VPS bằng Slow-Consumer Backpressure (`64–128 KB/conn` + Global Cap) & Circuit Breaker Dịch vụ Ngoài
- **Giai đoạn**: `GĐ1a` | **MoSCoW**: `Must-have` | **Story Points**: `5` | **Truy vết**: `NFR-04`, `NFR-05`
- **User Story**: Là một **Quản trị viên VPS 2 GB RAM (`P-05`)**, tôi muốn các kết nối mạng di động cực chậm hoặc sự cố dịch vụ ngoài (Push/Object Storage) không bao giờ đẩy Peak RSS vượt ngân sách RAM VPS.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Tight Per-Conn & Global WS Buffer Cap)* **Given** mỗi kết nối WebSocket có hàng đợi gửi giới hạn cứng **`64–128 KB/conn`** kèm **Global WS Send Buffer Cap** (**≤ 128 MB trên VPS 2 GB** / **≤ 256 MB trên VPS 4 GB**), **When** 10–20% kết nối bị nghẽn/đọc chậm, **Then** máy chủ chủ động ngắt kết nối các slow consumer (tăng `slow_consumer_drops`) giữ tổng bộ đệm gửi nằm dưới trần Global Cap; khi client nối lại sẽ tự đồng bộ đủ tin qua `seq_id`.
  2. *(Happy Path — External Circuit Breaker)* **Given** APNs/FCM hoặc Object Storage bên ngoài lỗi/treo liên tiếp vượt ngưỡng, **When** tin nhắn mới đến, **Then** Circuit Breaker mở mạch (fail-fast) cho riêng dịch vụ ngoài đó, giữ nguyên luồng nhắn tin trực tuyến đạt **P95 ≤ 150 ms** và tự thăm dò đóng mạch khi hồi phục.
  3. *(Failure Handling — Explicit Timeouts)* **Given** mọi lời gọi HTTP/RPC, **When** đích không phản hồi, **Then** ngắt đúng timeout tường minh (Connect ≤ 5s, Read ≤ 10s), không rò rỉ file descriptor.

#### `US-040`: Quy trình Tắt Máy Mượt (`Graceful Shutdown`) & Kiểm chứng Ngân sách Peak RSS Phân tầng VPS 2 GB / 4 GB + Chuẩn Đo RAM Client
- **Giai đoạn**: `GĐ1a` | **MoSCoW**: `Must-have` | **Story Points**: `5` | **Truy vết**: `NFR-01`, `NFR-04`, `NFR-05`
- **User Story**: Là một **Quản trị viên Hệ thống (`P-05`)**, tôi muốn nâng cấp máy chủ không mất tin nhắn đang xử lý, và có bộ kiểm thử tự động xác nhận chính xác Peak RSS trên VPS 2 GB (GĐ1–GĐ2) / 4 GB (GĐ3) cùng chuẩn đo RAM thực tế của từng hệ điều hành Client.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Graceful Shutdown)* **Given** Server đang phục vụ 2.000 WS và tin nhắn `in-flight`, **When** nhận `SIGTERM`/`SIGINT`, **Then** lần lượt: (1) `/readyz` trả `503`; (2) gửi `SERVER_DRAINING (reconnect_jitter_ms)` tới toàn bộ client; (3) hoàn tất ghi DB & trả ACK 100% tin `in-flight` (chờ tối đa 15–30s); (4) flush log/metrics, đóng DB pool và thoát mã `0` với **0% mất tin đã ACK**.
  2. *(Happy Path — Honest Tiered VPS Load Test)* **Given** kịch bản chịu tải ≥ 30 phút (đã tuning `ulimit -n ≥ 65.535`, TCP BBR, Postgres `max_connections=20–25`):
     - **Cấu hình A — VPS 2 GB RAM / 2 vCPU (GĐ1–GĐ2, không SFU)**: ≤ 2.000 WS, 100–150 msg/s (+ 20–30 P2P ở GĐ2) → tổng Peak RSS toàn VPS **≤ 1.400 MB (68.4% < 80%)**.
     - **Cấu hình B — VPS 4 GB RAM / 2–4 vCPU (GĐ3, bật SFU)**: ≤ 5.000 WS, 150–300 msg/s, 30–50 P2P, 5–10 SFU → tổng Peak RSS toàn VPS **≤ 3.000 MB (73.2% < 80%)**.
  3. *(Happy Path — Standardized Client RAM Measurement)* **Given** bài đo RAM Client khi nghỉ mở 1 phòng chat trên máy tham chiếu chuẩn, **When** đo bằng đúng chỉ số chuẩn OS (**`PSS`** Android, **`phys_footprint`** iOS/macOS, **`Private Working Set`** Windows, **`Pss`** `/proc/<pid>/smaps_rollup` Linux), **Then** đạt **≤ 120 MB (Desktop)** và **≤ 90 MB (Mobile)**.
  4. *(Failure Handling — Hard Exit)* **Given** kết nối kẹt quá grace period 30s, **When** hết hạn, **Then** đóng cưỡng bức kết nối còn sót và thoát an toàn để trình quản lý dịch vụ khởi động bản mới.

#### `US-041`: Giám sát Sức khỏe (`/healthz`, `/readyz`), `/metrics` OpenMetrics Siêu nhẹ (≤ 80 MB RAM), Synthetic Probe & Cảnh báo Sev-1/Sev-2
- **Giai đoạn**: `GĐ1a` | **MoSCoW**: `Must-have` | **Story Points**: `3` | **Truy vết**: `NFR-04`, `NFR-05`
- **User Story**: Là một **Quản trị viên VPS 2 GB RAM (`P-05`)**, tôi muốn theo dõi sức khỏe, độ trễ và nhận cảnh báo sự cố kịp thời mà tầng giám sát trên VPS chỉ tốn ≤ 80 MB RAM (không cài full Prometheus Server nặng nề).
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Probes)* **Given** hệ thống đang chạy, **When** gọi `GET /healthz`, **Then** trả `200 OK` trong **< 50 ms**; **When** gọi `GET /readyz`, **Then** chỉ trả `200 OK` khi DB pool (và SFU worker ở GĐ3+) sẵn sàng và không trong trạng thái `SERVER_DRAINING`.
  2. *(Happy Path — Ultra-Lean OpenMetrics ≤ 80 MB)* **Given** Rust Server mở endpoint **`/metrics` chuẩn OpenMetrics** (bảo vệ nội bộ/mTLS) để hệ thống giám sát ngoài scrape (hoặc VictoriaMetrics single-node giới hạn `-memory.allowedBytes=64MB`; **tuyệt đối không chạy full Go Prometheus Server + Alertmanager + Grafana trên VPS 2 GB**), **When** thu thập số liệu, **Then** cung cấp đủ 4 nhóm metric VPS/Server: USE VPS (gồm `global_ws_send_buffer_bytes`, `media_disk_usage_pct`), RED Messaging/Sync (gồm `SYNC_GAP_EXPIRED`, `TIMELINE_EPOCH_RESET`), TTL GC & DB (`early_eviction_count`, Postgres conns ≤ 25), và *(GĐ2+)* WebRTC QoE (**TURN Relay Ratio %**); tổng RAM observability trên VPS 2 GB giữ **≤ 80 MB** (≤ 150 MB trên VPS 4 GB). *(GĐ1–GĐ2 Client chỉ ghi bộ đếm chẩn đoán cục bộ/CI; Remote Client Telemetry Ingestion dời sang GĐ3/GĐ4 `US-043`)*.
  3. *(Happy Path — Synthetic Probe & Alerts)* **Given** script Synthetic Probe chạy mỗi 5 phút (login canary + *(GĐ2+)* kiểm tra STUN/TURN qua UDP 3478 & TLS SNI 443), **When** vi phạm ngưỡng **Sev-1** (`/readyz` lỗi > 1m, RAM > 85% trong 5m, Disk > 80% hoặc Early Eviction liên tục, Call Failure > 5%) hoặc **Sev-2** (P99 > 500 ms 10m, TURN Ratio > 30%, GC lỗi 2 lần, Push fail > 5%), **Then** bắn cảnh báo qua Webhook/Telegram Ops trong ≤ 1 phút.
  4. *(Failure Handling — Endpoint Isolation)* **Given** truy cập từ Internet công khai tới `/metrics`, **When** gửi request, **Then** Reverse Proxy chặn hoàn toàn (`403`/`404`).

#### `US-042`: Công cụ Vận hành Tối thiểu (CLI/`SIGHUP` Reload Config, `kick_user`) & Sao lưu – Khôi phục Có `timeline_epoch`
- **Giai đoạn**: `GĐ1a` | **MoSCoW**: `Must-have` | **Story Points**: `5` | **Truy vết**: `NFR-02`, `NFR-05`
- **User Story**: Là một **Quản trị viên Hệ thống (`P-05`)**, tôi muốn công cụ CLI cục bộ để giám sát nóng, khóa tài khoản vi phạm tức thì, nạp lại cấu hình đơn giản qua `SIGHUP`, và quy trình backup/restore hàng tuần bảo đảm tăng `timeline_epoch` không làm kẹt đồng bộ.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Lean Admin CLI & `SIGHUP` Config Reload)* **Given** quản trị viên thao tác qua CLI cục bộ / endpoint nội bộ (không lộ Internet), **When** chạy lệnh vận hành, **Then** có thể: (a) xem thống kê trực tiếp (kết nối, phòng nóng, dung lượng đĩa media, *(GĐ3)* phòng SFU); (b) thực thi `kick_user` / `revoke_device` (ghi ngay vào `revoked_sessions` chặn cả WS & HTTP trong ≤ 3 giây + Audit Log) và sinh mã đặt lại mật khẩu cho bản self-host; (c) nạp lại cấu hình vận hành đơn giản qua **`SIGHUP`/CLI** (ngưỡng Rate Limit, TTL 7–30 ngày, bật Drain mode) không cần xây dựng hệ thống Feature Flag phức tạp.
  2. *(Happy Path — Backup & Weekly Restore Drill with `timeline_epoch`)* **Given** lịch backup mã hóa hàng ngày toàn bộ **Bảng Trạng thái Bền vững** (Tài khoản, Thiết bị, `conversations` gồm `head_seq_id`/`min_retained_seq_id`/`timeline_epoch`, `conversation_members` gồm `last_read_seq_id`, Revocation Tombstone, Audit Log), **When** chạy kịch bản kiểm thử khôi phục tự động hàng tuần, **Then** khôi phục toàn vẹn đạt **RPO ≤ 24 giờ**, **RTO ≤ 30 phút**, và quy trình restore **bắt buộc tăng `timeline_epoch = timeline_epoch + 1`** kèm kiểm chứng client đang ở `local_last_seq > server_head_seq` nhận đúng `TIMELINE_EPOCH_RESET` và hoạt động lại bình thường.
  3. *(Failure Handling — Backup/Restore Failure Alert)* **Given** tác vụ backup hàng ngày hoặc bài test restore hàng tuần thất bại (sai checksum, hết dung lượng), **When** phát hiện lỗi, **Then** gửi ngay cảnh báo Ops (Sev-1/Sev-2) và giữ nguyên bản backup hợp lệ gần nhất.

---

### `EP-09`: Mở rộng Ngang Kiến trúc (100.000+ Người dùng) & Remote Client Telemetry *(GĐ4 — Could-have)*

#### `US-043`: Tách Cụm Stateless Gateway Nodes qua Message Broker, Request Coalescing & Pipeline Client Telemetry Từ xa
- **Giai đoạn**: `GĐ4` | **MoSCoW**: `Could-have` | **Story Points**: `8` | **Truy vết**: `A1`, `NFR-04`
- **User Story**: Là một **Quản trị viên Hạ tầng tăng trưởng lên 100.000+ người dùng (`P-05`)**, tôi muốn nhân bản Stateless Gateway Nodes, gộp truy vấn phòng nóng và thu thập telemetry ẩn danh từ thiết bị người dùng trên hạ tầng tách riêng để tối ưu chất lượng toàn cầu.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Horizontal Gateway Scaling)* **Given** 2+ Stateless Rust Gateway Nodes sau Load Balancer liên thông qua Message Broker (NATS JetStream / Redis Streams), **When** A trên Node 1 nhắn tin cho B trên Node 2, **Then** định tuyến thành công với **P95 ≤ 200 ms** và mỗi node (2 vCPU / 2 GB RAM) chịu **10.000–25.000 WS**.
  2. *(Happy Path — Request Coalescing & Remote Client Telemetry)* **Given** 500 thành viên mở cùng phòng chat nóng đồng thời, **When** yêu cầu Snapshot phòng, **Then** gộp thành **1 truy vấn DB duy nhất** chia sẻ kết quả; đồng thời kích hoạt **Remote Client Telemetry Ingestion** tách khỏi cụm chat lõi (thu thập ẩn danh opt-in/sampled: Crash-free %, Cold-start P95, `SQLITE_BUSY`, `-wal` size).
  3. *(Failure Handling — Zero-Downtime Rolling Deploy)* **Given** 1 Gateway Node nâng cấp Drain hoặc gặp sự cố, **When** chuyển lưu lượng sang node còn lại, **Then** Availability đạt **≥ 99.9%** và 0% mất tin đã ACK.

#### `US-044`: Mở rộng Tầng Lưu trữ (Sharding/Read Replicas, RPO ≤ 15m) & Cụm Media SFU/TURN Đa Vùng (Geo-Routing)
- **Giai đoạn**: `GĐ4` | **MoSCoW**: `Could-have` | **Story Points**: `8` | **Truy vết**: `A1`, `A3`, `NFR-04`
- **User Story**: Là một **Quản trị viên Hạ tầng quy mô lớn (`P-05`)**, tôi muốn phân mảnh lưu trữ theo hội thoại, lưu Media 100% trên S3/R2 đa vùng và triển khai cụm SFU/TURN theo khu vực địa lý.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — Storage Scale & RPO ≤ 15m)* **Given** tải ghi vượt 1 node DB đơn, **When** bật Sharding theo `conversation_id` (Read Replicas/Citus hoặc ScyllaDB) + WAL archiving sang S3/R2 + Media Lifecycle TTL, **Then** chi phí lưu trữ giữ **< 10%** so với lưu vĩnh viễn và đạt **RPO ≤ 15 phút**.
  2. *(Happy Path — Multi-Region SFU/TURN)* **Given** cụm SFU & TURN Anycast tại ≥ 2 khu vực địa lý, **When** mở cuộc gọi, **Then** chọn cụm Edge độ trễ thấp nhất, CPU/core SFU **≤ 70%**, thiết lập cuộc gọi **P95 ≤ 2.0 s**.
  3. *(Failure Handling — Region Failover)* **Given** cụm SFU/TURN Vùng A lỗi healthcheck, **When** có cuộc gọi mới, **Then** tự định tuyến sang Vùng B trong ≤ 30 giây.

#### `US-045`: Nâng cấp Truyền tải QUIC/WebTransport & Smart Heartbeat Tự học Chu kỳ NAT
- **Giai đoạn**: `GĐ4` | **MoSCoW**: `Could-have` | **Story Points**: `8` | **Truy vết**: `A2`, `NFR-04`
- **User Story**: Là một **Người dùng di động thường xuyên chuyển mạng (`P-02`, `P-04`)**, tôi muốn tận dụng QUIC/WebTransport để nối lại 0-RTT không nghẽn cổ chai TCP và tự học chu kỳ NAT nhà mạng tiết kiệm pin tối đa.
- **Acceptance Criteria (`Given / When / Then`)**:
  1. *(Happy Path — QUIC with WSS Fallback)* **Given** mạng di động mở UDP/QUIC, **When** lõi Rust kết nối, **Then** dùng QUIC/WebTransport (0-RTT reconnect, không TCP Head-of-Line Blocking); nếu mạng chặn UDP, fallback mượt sang WSS/TLS 1.3 trong ≤ 2 giây.
  2. *(Happy Path — Smart Heartbeat)* **Given** các nhà mạng có NAT timeout khác nhau, **When** thuật toán Smart Heartbeat chạy (mô hình WeChat Mars), **Then** tự dò chu kỳ giữ kết nối an toàn dài nhất cho mạng hiện tại để giảm thêm tần suất đánh thức sóng vô tuyến.
  3. *(Failure Handling — Network Profile Change)* **Given** chuyển từ mạng NAT timeout dài (5 phút) sang Wi-Fi công cộng (45 giây), **When** thăm dò thất bại, **Then** lập tức hạ về chu kỳ an toàn 30 giây và học lại cho hồ sơ mạng mới.
