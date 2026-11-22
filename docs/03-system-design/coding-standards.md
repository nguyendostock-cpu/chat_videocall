# Bộ Quy Chuẩn Mã Nguồn & Kỷ Luật Kỹ Thuật (`coding-standards.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (5 OS)
- **Chặng**: Chặng 2–3 — Chuẩn hóa Mã nguồn, Kiến trúc VSA/FSD & Architecture-as-Code Linters
- **Vai trò sở hữu**: `agile-tech-lead`
- **Cập nhật lần cuối**: 2026-11-22
- **Tệp cấu hình & công cụ thực thi tại gốc dự án**:
  - [.editorconfig](file:///D:/Project/Idea/chat_videocall/.editorconfig)
  - [.gitattributes](file:///D:/Project/Idea/chat_videocall/.gitattributes)
  - [rustfmt.toml](file:///D:/Project/Idea/chat_videocall/rustfmt.toml)
  - [clippy.toml](file:///D:/Project/Idea/chat_videocall/clippy.toml)
  - [analysis_options.yaml](file:///D:/Project/Idea/chat_videocall/analysis_options.yaml)
  - [scripts/check-dependency-policy.sh](file:///D:/Project/Idea/chat_videocall/scripts/check-dependency-policy.sh) / [scripts/check-dependency-policy.ps1](file:///D:/Project/Idea/chat_videocall/scripts/check-dependency-policy.ps1)

---

## 1. Quy Tắc Định Dạng, Bố Cục File & Context-Budget Sizing

| Quy tắc | Rust (`server/`, `core-sdk/`, `proto/`) | Dart / Flutter (`client/lib/`) | SQL / Protobuf / Native (Swift, Kotlin) |
| :--- | :--- | :--- | :--- |
| **Độ rộng dòng tối đa** | `100` ký tự (`rustfmt.toml`) | `100` ký tự (`dart format -l 100`) | `100` ký tự (`.editorconfig`) |
| **Thụt đầu dòng** | `4` spaces (không dùng Tab) | `2` spaces (không dùng Tab) | `4` spaces (`Makefile`: Tab) |
| **Xuống dòng** | `LF` (`Unix`) | `LF` (`Unix`) | `LF` (riêng `.ps1`/`.bat`: `CRLF`) |
| **Dấu nháy & Dấu phẩy cuối** | Nháy kép `"` cho chuỗi; trailing comma trên struct/enum nhiều dòng | **Nháy đơn `'`** (`prefer_single_quotes`); **bắt buộc trailing comma** (`require_trailing_commas`) | Theo chuẩn ngôn ngữ |
| **Thứ tự gom nhóm `import` / `use`** | 3 nhóm cách nhau 1 dòng trống:<br>1. `std::*` / `core::*`<br>2. External crates (`axum`, `tokio`, `sqlx`...)<br>3. Workspace / internal (`chat_proto`, `crate::*`, `super::*`) | Bắt buộc theo `directives_ordering`:<br>1. `dart:*`<br>2. `package:flutter/*`<br>3. Third-party `package:*`<br>4. Internal `package:chat_client/*` / relative | Gom std → 3rd-party → internal |

> **Lưu ý quan trọng về `rustfmt.toml` & `.gitattributes`**: File `rustfmt.toml` chỉ chứa các tùy chọn **100% stable** của Rust Edition 2024 để mọi developer chạy `cargo fmt --all -- --check` mượt trên toolchain stable mà không cần nightly. File `.gitattributes` khóa cứng `eol=lf` cho mọi mã nguồn, `*.sql`, `Dockerfile*` và `*.sh` để làm việc trên Windows không bao giờ sinh lỗi `/bin/bash^M: bad interpreter` khi mount vào Docker Linux. Thứ tự 3 nhóm `use` ở trên được kiểm tra bắt buộc trong Code Review.

### 1.1. Bố Cục File Đọc Xuôi (*Stepdown File Layout*)
Mọi tệp mã nguồn production (Rust và Dart) bắt buộc tổ chức theo trật tự đọc từ trên xuống dưới (*Stepdown Rule*) để người đọc nắm trọn ý đồ ngay trong màn hình đầu tiên mà không phải nhảy qua lại:
1. **Imports phân nhóm** (`stdlib` → `third-party` → `workspace/internal`, phân tách bằng 1 dòng trống).
2. **Constants / Types / Errors** (hằng số miền, hằng số `const SQL_...: &str` ở đầu `repo.rs`, Domain Newtypes, Request/Response DTOs, kiểu lỗi).
3. **Public Entrypoints** (`pub fn` / `pub async fn` / `pub struct` impl công khai / lớp `Widget` & `Notifier` công khai).
4. **Private Helpers** (hàm bổ trợ nội bộ, sắp xếp theo thứ tự được gọi từ cao xuống thấp; tránh đặt helper phía trên hàm công khai gọi nó).
5. **Khai báo mô-đun test tách rời** (riêng Rust, nếu có): chỉ 1–2 dòng ở cuối file (`#[cfg(test)] mod tests;` hoặc `#[cfg(test)] #[path = "..._tests.rs"] mod tests;`).

### 1.2. Context-Budget Sizing & Tách Riêng Unit Tests (Khóa Cứng CI)
| Chỉ số | Mục tiêu thiết kế | Trần cứng (CI Gate) | Công cụ thực thi |
| :--- | :--- | :--- | :--- |
| **Kích thước file production** | `150–300` dòng | **`<= 400` dòng** | `scripts/check-dependency-policy.{ps1,sh}` |
| **Kích thước mỗi hàm** | `<= 40–50` dòng | **`<= 60` dòng** | `clippy.toml` (`too-many-lines-threshold = 60`) & Review |
| **Cognitive Complexity** | `<= 10` | **`<= 15`** | `clippy.toml` (`cognitive-complexity-threshold = 15`) |
| **Độ sâu lồng nhau (Nesting)** | `<= 2` | **`<= 3`** | Guard Clauses / Early Return (`let ... else`, `?`, `return`) |
| **Số tham số hàm** | `<= 4–5` | **`<= 7`** | `clippy.toml` (`too-many-arguments-threshold = 7`); gom thành struct/config nếu vượt |
| **Vị trí Unit Tests** | Tách file riêng | **0 khối `mod tests { ... }` nội tuyến** | `scripts/check-dependency-policy.{ps1,sh}` |

- **Phạm vi loại trừ trần 400 dòng**: Chỉ loại trừ mã tự sinh (`proto/src/generated/**`, `core-sdk/src/frb_generated*.rs`, `client/lib/src/rust/**`) và các tệp kiểm thử tách riêng (`**/tests.rs`, `**/*_tests.rs`, `**/tests/**`, `client/test/**`, `**/*_test.dart`).
- **Giữ thân hàm gọn với hằng số SQL**: Mọi câu SQL dài trong `repo.rs` / `repo/*.rs` phải tách lên phần Constants ở đầu tệp dưới dạng `const SQL_<ACTION>: &str = r#"... "#;` thay vì nhúng chuỗi SQL nhiều dòng làm phình thân hàm vượt quá `60` dòng.
- **Guard Clauses & Early Return**: Xử lý các điều kiện biên/lỗi ngay ở đầu hàm để giữ luồng nghiệp vụ chính nằm thẳng hàng ở độ sâu lồng nhau `<= 3`.
- **Bắt buộc tách riêng tệp Unit Tests**:
  - Rust: Đặt unit tests tại `tests.rs` (trong thư mục module), `<module>_tests.rs` (ngang hàng file), hoặc `tests/**` (integration tests). **Cấm tuyệt đối** viết khối `#[cfg(test)] mod tests { ... }` nội tuyến trong tệp production `.rs`; chỉ được đặt khai báo liên kết `#[cfg(test)] mod tests;` hoặc `#[cfg(test)] #[path = "<name>_tests.rs"] mod tests;`.
  - Dart / Flutter: Đặt toàn bộ unit & widget tests dưới `client/test/**` theo hậu tố `*_test.dart`, không trộn mã test vào `client/lib/**`.

---

## 2. Quy Ước Đặt Tên Thống Nhất & Anti-Junk-Drawer

| Đối tượng | Rust | Dart / Flutter | PostgreSQL / SQLite | Protobuf & HTTP API |
| :--- | :--- | :--- | :--- | :--- |
| **Thư mục / Crate / Package** | `kebab-case` (crate: `chat-gateway`, `core-sdk`), `snake_case` (module dir) | `snake_case` (`chat_room/`, `call_controls/`) | — | `proto/v1/` |
| **Tên Tệp (File)** | `snake_case.rs` (`sync_engine.rs`, `fts_vi_tests.rs`) | `snake_case.dart` (`chat_room_page.dart`, `chat_room_test.dart`) | `YYYYMMDDHHMMSS_desc.sql` | `snake_case.proto` (`messaging.proto`) |
| **Struct / Class / Enum / Trait** | `PascalCase` (`MessageEnvelope`, `ObjectStorage`) | `PascalCase` (`ChatRoomPage`, `CallState`) | — | `PascalCase` (`SendMessageRequest`) |
| **Biến / Hàm / Phương thức** | `snake_case` (`dispatch_delta`, `local_last_seq`) | `lowerCamelCase` (`sendTextMessage`, `_isMuted`) | — | Protobuf field: `snake_case`; JSON API field: `snake_case` (nhất quán 100% giữa DB ↔ Rust ↔ API) |
| **Hằng số (Constants)** | `SCREAMING_SNAKE_CASE` (`MAX_WS_CONN_BYTES`, `SQL_INSERT_MESSAGE`) | `lowerCamelCase` (`kMaxAttachmentBytes` hoặc `maxAttachmentBytes`) | — | Enum value: `SCREAMING_SNAKE_CASE` (`ERROR_CODE_RATE_LIMITED`) |
| **Bảng & Cột DB** | — | — | Bảng: `snake_case` số nhiều (`conversations`, `conversation_members`, `message_tombstones`, `user_blocks`); Phân vùng: `messages_YYYY_MM_DD`; Cột: `snake_case`; Index: `idx_<table>_<cols>`; Unique: `uq_<table>_<cols>`; FK: `fk_<table>_<ref>` | — |
| **HTTP REST Endpoints** | — | — | — | `/api/v1/<plural-kebab-case>` (vd: `POST /api/v1/auth/refresh`, `POST /api/v1/media/presign-upload`, `DELETE /api/v1/devices/{device_id}`); Probes gốc: `/healthz`, `/readyz`, `/metrics` (chỉ nội bộ) |

### 2.1. Quy Tắc *Anti-Junk-Drawer* (Cấm File Rác Chung Chung)
- **Cấm tuyệt đối** tạo hoặc duy trì các tệp mang tên chung chung không gắn miền: `utils.rs`, `helpers.rs`, `util.rs`, `helper.rs`, `utils.dart`, `helpers.dart`, `util.dart`, `helper.dart` (bị chặn tự động bởi `scripts/check-dependency-policy.{ps1,sh}`).
- Mọi tiện ích phải đặt tên theo **đúng hành vi hoặc miền trách nhiệm cụ thể** (ví dụ: `backoff.rs`, `image_guard.rs`, `codec.rs`, `l10n_keys.dart`, `timestamp_formatter.dart`) để ngăn file phình to thành "ngăn kéo chứa rác".

---

## 3. Ranh Giới Kiến Trúc & Danh Sách Cấm Tuyệt Đối (Strict Guardrails)

### 3.1. Kỷ luật Rust (Zero-Panic & An toàn Bộ nhớ)
1. **Cấm tuyệt đối `unwrap()`, `expect()`, `panic!()`, `todo!()`, `unimplemented!()`, `dbg!()` trong production code**:
   - Mọi crate trong Rust workspace **bắt buộc kế thừa** cấu hình `[workspace.lints]` trong root `Cargo.toml` kết hợp `clippy.toml` (`cognitive-complexity-threshold = 15`, `too-many-lines-threshold = 60`, `too-many-arguments-threshold = 7`):

```toml
[workspace.lints.rust]
unsafe_code = "deny"
missing_debug_implementations = "warn"
unreachable_pub = "warn"

[workspace.lints.clippy]
all = { level = "warn", priority = -1 }
pedantic = { level = "warn", priority = -1 }
unwrap_used = "deny"
expect_used = "deny"
panic = "deny"
todo = "deny"
unimplemented = "deny"
dbg_macro = "deny"
indexing_slicing = "deny"
print_stdout = "deny"
print_stderr = "deny"
await_holding_lock = "deny"
large_futures = "warn"
# Đã bật cứng trong Cargo.toml sau Wave 2.5-B (ngưỡng khóa tại clippy.toml: 15 / 60 / 7):
cognitive_complexity = "warn"
too_many_lines = "warn"
# too_many_arguments = "warn" (kiểm soát trực tiếp bởi pedantic)
# Giảm nhiễu pedantic không cần thiết:
module_name_repetitions = "allow"
missing_errors_doc = "allow"
missing_panics_doc = "allow"
```

   - *Ngoại lệ có kiểm soát duy nhất*:
     - Trong `#[cfg(test)]`: `clippy.toml` bật `allow-unwrap-in-tests = true`, `allow-expect-in-tests = true`, `allow-indexing-slicing-in-tests = true`.
     - `unsafe_code`: **Chỉ được phép** đặt `#[allow(unsafe_code)]` kèm comment `// SAFETY: ...` giải thích bất biến bộ nhớ ở **đúng đường dẫn duy nhất** `core-sdk/src/storage/fts_vi.rs` (đăng ký custom FTS5 tokenizer `vi_norm`, kèm file test tách riêng `core-sdk/src/storage/fts_vi_tests.rs`). Ngoại lệ bọc mã tự sinh duy nhất: `core-sdk/src/lib.rs` chỉ được đặt đúng 1 thuộc tính `#[allow(unsafe_code, ...)]` trực tiếp phía trên `mod frb_generated;` để biên dịch `core-sdk/src/frb_generated*.rs` do `flutter_rust_bridge_codegen` sinh ra (và không được chứa bất kỳ block/hàm `unsafe` nào trong `lib.rs`). Nghiêm cấm `unsafe` ở mọi module khác.
     - `print_stdout`/`print_stderr`: Chỉ cho phép trong binary `server/admin-cli/`.
2. **Cấm block luồng Tokio Async**: Mọi tác vụ CPU nặng (`argon2`, `zstd` gói lớn, `image` nén ảnh) hoặc I/O đồng bộ (`rusqlite`) bắt buộc chạy trên `tokio::task::spawn_blocking` hoặc Dedicated OS Thread (như Single-Writer thread của SQLite).
3. **Cấm `std::sync::Mutex` giữ qua `.await`**: Đã khóa bằng `await_holding_lock = "deny"`.
4. **Cấm kênh không giới hạn cho dữ liệu mạng**: Cấm `tokio::sync::mpsc::unbounded_channel()` (đã khóa cứng ở mức AST trong `clippy.toml` qua `disallowed-methods` và script policy); mọi hàng đợi gửi WS phải kiểm tra đồng thời trần `64–128 KB/conn` và `GlobalWsSendBufferCap`.
5. **Bắt buộc `Zeroize`**: Mọi struct giữ secret (khóa Ed25519, khóa SQLCipher, password plaintext, refresh token thô) phải derive `Zeroize` + `ZeroizeOnDrop` và implement `Debug` ẩn giá trị (`[REDACTED]`).
6. **Quy chuẩn Directory-Scoped Module Slices cho Chạy Song song**: Mỗi gói việc song song sở hữu trọn vẹn thư mục slice (`modules/<domain>/**`, `sync-engine/src/<component>/**`, `core-sdk/src/<component>/**`) với cửa ngõ `mod.rs` đã nối sẵn, đảm bảo 0% xung đột file chung và mỗi tệp production luôn `<= 400` dòng.
7. **Không dùng `r2d2`/`r2d2_sqlite` trong `core-sdk`**: Bắt buộc dùng `SqliteReadOnlyPool` nội bộ (`core-sdk/src/storage/reader/`) khởi tạo qua `DbConnectionFactory` trên đúng phiên bản duy nhất `rusqlite 0.43.0` (chống xung đột `links = "sqlite3"` và sẵn sàng SQLCipher GĐ4).

### 3.2. Parse, Don't Validate & Functional Core / Imperative Shell (Backend VSA & `core-sdk`)
1. **Parse, Don't Validate (`types.rs`)**:
   - Không truyền chuỗi/số nguyên thô (`String`, `i64`) chưa kiểm chứng sâu vào tầng nghiệp vụ hay lặp lại `if input.is_empty()` ở nhiều nơi.
   - Parse dữ liệu thô ngay tại lớp biên thành **Domain Types / Newtypes bất biến** có constructor `TryFrom` / `parse(...) -> Result<Self, AppError>` (vd: `Username`, `PasswordPlaintext`, `InviteCode`, `MessageBody`, `UploadSizeBytes`, `PageLimit`) để trạng thái sai không thể tồn tại bên trong lõi nghiệp vụ.
2. **Functional Core (`domain.rs` — 0% SQL / 0% HTTP / 0% System Clock)**:
   - Chứa toàn bộ luật nghiệp vụ, máy trạng thái, tính toán quota/TTL/watermark, quyết định phân quyền (RBAC/block check).
   - **Tuyệt đối không import `sqlx`, `axum`, `reqwest`, không đọc đồng hồ tường thực** (`Utc::now()` / `SystemTime::now()` — phải truyền `now` hoặc trait `Clock`), giúp unit test chạy tức thì, tất định và không cần DB hay mạng.
3. **Imperative Shell (`handlers.rs` mỏng + `repo.rs` cô lập SQL)**:
   - `handlers.rs` / `handlers/*.rs`: Chỉ làm nhiệm vụ điều phối mỏng — trích xuất HTTP/WS request, parse sang Domain Types, gọi `domain.rs` và `repo.rs`, ánh xạ sang HTTP/Protobuf response.
   - `repo.rs` / `repo/*.rs`: Cô lập **100% truy vấn `sqlx::query*`** và đặt các câu SQL dài dưới dạng `const SQL_...: &str` ở đầu file.
   - **Khóa cứng CI**: Nghiêm cấm xuất hiện `sqlx::query` trong bất kỳ tệp `handlers.rs`, `handlers/*.rs`, `domain.rs`, `domain/*.rs` nào dưới `server/`.
4. **Ranh Giới Module Liên Miền (`server/gateway/src/modules/<mod>/`)**:
   - Mỗi miền nghiệp vụ (`auth`, `devices`, `users`, `blocks`, `invites`, `conversations`, `media`, `probes`) chỉ phơi bày **1 cửa ngõ `mod.rs` duy nhất** (export router và các hàm/kiểu liên miền cần thiết).
   - **Khóa cứng CI**: Trong `server/gateway/src/modules/<mod_a>/**`, nghiêm cấm `use crate::modules::<mod_b>::(repo|handlers)` khi `<mod_b> != <mod_a>`. Mọi giao tiếp giữa hai miền bắt buộc đi qua cửa ngõ công khai `crate::modules::<mod_b>`.

### 3.3. Kỷ luật Dart / Flutter & Kiến Trúc FSD 1 Chiều (`client/lib/`)
1. **Kiến Trúc Feature-Sliced Design (FSD) 6 Tầng — Phụ Thuộc 1 Chiều Nghiêm Ngặt**:
   - Toàn bộ mã nguồn dưới `client/lib/` (trừ điểm vào `main.dart` và mã tự sinh `src/rust/**`) bắt buộc nằm trong **1 trong 6 thư mục tầng FSD** theo thứ bậc phụ thuộc 1 chiều từ trên xuống dưới:

```text
app (6) ──▶ pages (5) ──▶ widgets (4) ──▶ features (3) ──▶ entities (2) ──▶ shared (1)
```

   - **Cấm import ngược tầng**: Một tệp ở tầng có thứ bậc thấp hơn **tuyệt đối không được import** tầng có thứ bậc cao hơn (kể cả bằng `package:chat_client/<upper>/...` lẫn relative import `../`).
   - **Cấm import chéo giữa các slice ngang hàng trong `features/`**: Tệp trong `client/lib/features/<slice_a>/**` không được import trực tiếp `features/<slice_b>/` (`<slice_b> != <slice_a>`). Mọi tổ hợp giữa nhiều feature thực hiện ở tầng `widgets/` hoặc `pages/`.
   - **Cổng FFI `core-sdk` duy nhất**: Chỉ các tệp bên trong `client/lib/shared/sdk/**` được phép import trực tiếp `package:chat_client/src/rust/` (hoặc relative path vào `src/rust/`). Mọi tầng khác chỉ dùng interface/provider do `shared/sdk/` phơi bày.
   - Tất cả 4 luật FSD trên đều được khóa cứng tự động bởi `scripts/check-dependency-policy.{ps1,sh}`.
2. **Cấm `dynamic` tràn lan**: Bật cứng `strict-casts: true`, `strict-inference: true`, `strict-raw-types: true` và `avoid_dynamic_calls: error` trong `analysis_options.yaml`. Mọi JSON/MethodChannel map từ native bridge phải parse ngay ở lớp biên sang kiểu tường minh có kiểm tra null.
3. **Cấm tuyệt đối Dart mở SQLite hoặc Socket/HTTP nghiệp vụ trực tiếp**:
   - Không import `sqflite`, `drift`, `hive`, `isar`, `objectbox`, `dio`, `http`, `web_socket_channel` trong `client/lib/`.
   - Mọi thao tác đọc/ghi dữ liệu và gọi mạng **bắt buộc đi qua `core-sdk`** thông qua `shared/sdk/` và API do `flutter_rust_bridge` v2 sinh ra.
4. **Cấm truyền dữ liệu Media nặng qua FFI**:
   - Không truyền `Uint8List` ảnh/tệp 25 MB hay khung hình video qua FRB v2; chỉ truyền đường dẫn tệp (`file_path`) để `core-sdk` đọc stream từ đĩa, và render video bằng Native Texture của `flutter_webrtc`.
5. **Kỷ luật Riverpod, Flutter 3.50 & Chống Rò Rỉ Tài Nguyên**:
   - Chỉ sử dụng `flutter_riverpod` (`^3.4.3`).
   - Tương thích Flutter `3.50`: `analysis_options.yaml` cấu hình `deprecated_member_use: ignore` (tránh gãy `--fatal-infos` bởi thông báo lộ trình tách gói `material_ui` của SDK 3.50) nhưng giữ cứng `deprecated_member_use_from_same_package: warning` để không bỏ lọt deprecation nội bộ; chạy `dart fix --dry-run` định kỳ khi nâng cấp SDK.
   - Mọi `StreamProvider` gắn với phòng chat cụ thể phải dùng `.autoDispose` để giải phóng `StreamSink` khi đóng phòng.
   - Bắt buộc `ref.select(...)` khi lắng nghe trạng thái lớn để tránh rebuild toàn bộ cây widget.
   - Mọi `StreamSubscription`, `TextEditingController`, `FocusNode`, `RTCVideoRenderer` phải hủy sạch trong `dispose()` / `ref.onDispose()` (được kiểm tra bởi `cancel_subscriptions: error` và `close_sinks: error`).
   - Cấm `print()` trong toàn bộ code Flutter (`avoid_print: error`); dùng logger bridge gửi về `core-sdk` (Zero-PII).

### 3.4. Kỷ luật Native Bridges (iOS Swift & Android Kotlin)
- **iOS Swift (`PushKit` / `CallKit` / `NSE`)**:
  - 100% callback `pushRegistry(_:didReceiveIncomingPushWith:completion:)` **phải** gọi `CXProvider.reportNewIncomingCall` ngay trong run-loop trước khi khởi chạy Flutter/Rust (kể cả khi cuộc gọi đã hủy/nghe nơi khác → gọi ngay `reportCall(with:endedAt:reason:)`).
  - **Nghiêm cấm** bất kỳ extension iOS (NSE) nào mở file SQLite WAL của Main App.
- **Android Kotlin (Android 14/15)**:
  - Khai báo tường minh `foregroundServiceType` trong `AndroidManifest.xml` và kiểm tra quyền runtime trước mọi lời gọi `startForeground(...)`.
  - Luôn kiểm tra `NotificationManager.canUseFullScreenIntent()` trước khi kích hoạt UI toàn màn hình cuộc gọi đến.

---

## 4. Chuẩn Xử Lý Lỗi Thống Nhất (`AppError`)

Toàn bộ hệ thống sử dụng **một mô hình lỗi nhất quán có mã lỗi định danh ổn định (`error_code`)** từ Backend → Wire Protobuf → `core-sdk` → Flutter UI (không bao giờ để lộ stack trace, câu SQL hay chi tiết nội bộ ra Client).

### 4.1. Cấu trúc `AppError` Chuẩn trong Rust

```rust
use thiserror::Error;

/// Mã lỗi ổn định truyền qua HTTP JSON / Protobuf ErrorFrame / FRB v2 sang Flutter UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    InvalidInput,
    Unauthenticated,
    SessionRevoked,
    SessionCompromised,
    Forbidden,
    NotFound,
    Conflict,
    RateLimited,
    PayloadTooLarge,
    QuotaExceeded,
    MediaExpired,
    SyncGapExpired,
    TimelineEpochReset,
    UpgradeRequired,
    RoomCapacityReached,
    ServiceUnavailable,
    Internal,
}

#[derive(Debug, Error)]
pub enum AppError {
    #[error("invalid input: {message}")]
    InvalidInput { message: String },

    #[error("authentication failed: {code:?}")]
    Auth { code: ErrorCode },

    #[error("forbidden")]
    Forbidden,

    #[error("resource not found")]
    NotFound,

    #[error("rate limited, retry after {retry_after_secs}s")]
    RateLimited { retry_after_secs: u64 },

    #[error("storage or database error")]
    Storage(#[source] Box<dyn std::error::Error + Send + Sync>),

    #[error("external dependency unavailable: {service}")]
    ExternalUnavailable { service: &'static str },

    #[error("internal error")]
    Internal(#[source] Box<dyn std::error::Error + Send + Sync>),
}
```

### 4.2. Quy tắc Ánh xạ Lỗi Xuyên Tầng
1. **HTTP REST (Axum `IntoResponse`)**: Luôn trả JSON thống nhất `{ "error_code": "SESSION_REVOKED", "message": "...", "request_id": "...", "retry_after_secs": null }` kèm HTTP status chuẩn (`400`, `401`, `403`, `404`, `409`, `413`, `429`, `503`, `500`).
2. **Binary WebSocket**: Trả `ErrorFrame` Protobuf chứa đúng `ErrorCode` + `correlation_id` + `retry_after_ms`; **không** ngắt kết nối cho lỗi nghiệp vụ thông thường (`RATE_LIMITED` lần đầu, `FORBIDDEN`, `PAYLOAD_TOO_LARGE`).
3. **`core-sdk` → Flutter (FRB v2)**: Mọi lỗi đi qua biên FFI phải được chuyển sang `CoreError { code: CoreErrorCode, is_retryable: bool, user_hint_key: String }` — Flutter ánh xạ `user_hint_key` sang chuỗi hiển thị bản địa hóa, tuyệt đối không hiển thị raw Rust error string cho người dùng cuối.
4. **Cấm nuốt lỗi im lặng**: Nghiêm cấm `let _ = fallible_op();` hoặc `catch (_) {}` rỗng mà không ghi log cảnh báo có cấu trúc kèm lý do rõ ràng.

---

## 5. Chuẩn Logging Zero-PII & Vệ Sinh Bảo Mật

1. **Định dạng Log Bắt buộc**: JSON có cấu trúc qua `tracing` (`tracing-subscriber` JSON layer) ra `stdout`/`stderr`.
2. **Các trường bắt buộc trên mọi log nghiệp vụ / request**:
   - `timestamp` (RFC 3339 UTC)
   - `level` (`ERROR`, `WARN`, `INFO`, `DEBUG`)
   - `service` (`gateway`, `sync-engine`, `sfu-node`, `core-sdk`)
   - `module` (tự động từ `tracing` target)
   - `request_id` / `trace_id` / `conn_id`
   - `user_id_hash` (băm 1 chiều có salt hoặc UUID nội bộ ẩn danh, không phải email/username thô)
   - `device_id`, `latency_ms`, `error_code` (khi có lỗi)
3. **Danh sách Dữ liệu BỊ CẤM xuất hiện trong Log (Zero-PII Policy — `US-036`)**:
   - Nội dung tin nhắn (text, caption, kết quả FTS5).
   - Mật khẩu, mã băm Argon2id, Access Token, Refresh Token, Call Join Token, chứng chỉ TURN HMAC, khóa SQLCipher/E2EE.
   - SDP thô chứa địa chỉ IP cá nhân (`candidate:...`), số điện thoại, địa chỉ email đầy đủ.
   - Bắt buộc bọc mọi trường nhạy cảm trong struct có `#[derive(Zeroize)]` và custom `Debug` in ra `"[REDACTED]"`.
4. **Audit Log Tách biệt**: Sự kiện bảo mật (`US-036` AC#3) ghi vào bảng `audit_logs` bất biến (lưu 90–180 ngày), tách hoàn toàn khỏi `stdout` app logs và bảng TTL 7–30 ngày.

---

## 6. Quy Chuẩn Kiểm Thử (Testing Conventions)

### 6.1. Cấu trúc Test Case Bắt buộc (`Arrange – Act – Assert`) & Vị trí Tệp Test
Mọi unit test và integration test (cả Rust lẫn Dart) bắt buộc tách riêng khỏi file production (Mục 1.2), tuân thủ cấu trúc 3 đoạn rõ ràng và đặt tên mô tả hành vi:
- **Vị trí tệp**:
  - Rust: `tests.rs` (trong thư mục module), `<name>_tests.rs` (liên kết bằng `#[cfg(test)] #[path = "<name>_tests.rs"] mod tests;`), hoặc `tests/*.rs` (tách theo miền, mỗi file `<= 400` dòng khi là integration test). **Cấm** viết khối `mod tests { ... }` nội tuyến trong file production `.rs`.
  - Dart: `client/test/**` với tên `<subject>_test.dart`.
- **Quy tắc đặt tên Test**:
  - Rust: `<subject>_<scenario>_<expected_outcome>` (vd: `sync_delta_when_room_idle_past_ttl_returns_up_to_date`, `fts5_vi_norm_maps_d_stroke_and_diacritics`).
  - Dart: `group('<Component>', () { test('should <expected> when <scenario>', ...); });`.
- **Cấu trúc AAA**: Tách biệt rõ 3 khối `// Arrange`, `// Act`, `// Assert` trong thân test; bao phủ cả Negative space; mỗi test kiểm chứng một bất biến rõ ràng, không phụ thuộc thứ tự chạy hay đồng hồ tường thực (`Clock` trait tiêm được để test TTL/backoff tức thì).

### 6.2. Kim tự tháp Kiểm thử & Yêu cầu Bắt buộc Theo Lớp
1. **Unit Tests (Nhanh, 0 mạng, 0 DB ngoài)**:
   - Rust: Logic `domain.rs` (0% SQL/HTTP/clock), `seq_id` gap-fill, khóa điều kiện `SYNC_GAP_EXPIRED` & `TIMELINE_EPOCH_RESET`, custom FTS5 `vi_norm` (`đ/Đ ↔ d`, ký tự đặc biệt FTS5), byte-budget WS queue, Argon2id semaphore limit, Image Bomb header check (`> 8192×8192 px`), `Zero-PII` log redaction test.
   - Dart: Riverpod `Notifier` / `ProviderContainer` với mock `core-sdk` qua `mocktail`, Widget tests cho các màn hình chat/cuộc gọi/offline banner.
2. **Integration Tests**:
   - Backend + PostgreSQL 18 (Docker) + MinIO (test `S3PresignedStorage` theo `G1-D2`): kiểm chứng `DROP PARTITION`, idempotency `client_msg_id`, `revoked_sessions` trên cả HTTP & WS, RBAC chống IDOR, Graceful Shutdown `SERVER_DRAINING`.
   - `core-sdk` SQLite Concurrency Stress Test: ghi lô 5.000 tin song song với 4 luồng đọc FTS5 liên tục → khẳng định **0 lỗi `SQLITE_BUSY`**.
3. **CI Cross-Compile Gate 5 OS (Từ `GĐ1a` — `G1-D4`)**:
   - Mọi PR đều chạy `cargo check` cho `core-sdk` trên đủ 5 target nền tảng (`x86_64-pc-windows-msvc`, `aarch64-apple-darwin`, `x86_64-unknown-linux-gnu`, `aarch64-linux-android`, `aarch64-apple-ios`) + `flutter analyze` + kiểm chứng kích thước bộ cài.

---

## 7. Quy Chuẩn Git, Branching & Pull Request (Conventional Commits)

### 7.1. Conventional Commits (Bắt buộc)
Định dạng: `<type>(<scope>): <short imperative summary>` (≤ 72 ký tự tiêu đề)

- **`type` được phép**: `feat`, `fix`, `perf`, `refactor`, `test`, `docs`, `chore`, `build`, `ci`, `security`.
- **`scope` chuẩn**: `gateway`, `sync`, `storage`, `auth`, `media`, `sfu`, `proto`, `core-sdk`, `fts`, `client`, `ios`, `android`, `linux`, `macos`, `windows`, `deploy`, `docs`.
- **Ví dụ hợp lệ**:
  - `feat(fts): register custom vi_norm FTS5 tokenizer mapping d-stroke`
  - `fix(auth): enforce revoked_sessions middleware on media presign routes`
  - `perf(gateway): cap per-connection ws send buffer at 128KB`
  - `security(media): reject images exceeding 8192x8192 before decode`

### 7.2. Quy tắc Branch & PR Gate
- Nhánh chính: `main` (luôn xanh, chỉ merge qua PR đã qua CI & review).
- Nhánh công việc: `<type>/<story-id>-<short-slug>` (vd: `feat/us-008-sqlite-single-writer`).
- Mọi PR bắt buộc có: liên kết `US-xxx`, mô tả tác động RAM/Disk/Security (nếu có), và vượt qua **100% Bộ lệnh Kiểm định Chuẩn** ở Mục 8.

---

## 8. Bộ Lệnh Kiểm Định Chuẩn (Standard Check Commands)

Mọi Developer bắt buộc chạy xanh **100%** các lệnh tương ứng phạm vi sửa đổi trước khi bàn giao hoặc tạo PR (không bỏ qua bằng `--no-verify` hay `#[allow(...)]` tùy tiện).

### 8.1. Kiểm định Chính sách Phụ thuộc, Trần 400 Dòng & Kiến trúc VSA/FSD
```bash
# Linux / macOS / CI (kiểm tra toàn diện: dependencies + <= 400 dòng + no inline tests + anti-junk-drawer + VSA/FSD)
bash scripts/check-dependency-policy.sh

# Windows PowerShell 5.1 / pwsh (mặc định kiểm tra đầy đủ cả kiến trúc & trần 400 dòng)
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/check-dependency-policy.ps1

# Chỉ kiểm tra dependency/unbounded_channel/unsafe_code trong giai đoạn trung chuyển (không dùng trên PR hoàn chỉnh)
bash scripts/check-dependency-policy.sh --skip-arch
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/check-dependency-policy.ps1 -SkipArchitecture
```

### 8.2. Kiểm định Rust Workspace (`proto/`, `server/`, `core-sdk/`)

```bash
# 1. Kiểm tra Format chuẩn (rustfmt.toml — Edition 2024)
cargo fmt --all -- --check

# 2. Kiểm tra Linter tĩnh nghiêm ngặt (clippy.toml: complexity <= 15, lines <= 60; mọi cảnh báo = lỗi)
cargo clippy --workspace --all-targets --all-features -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings

# 3. Kiểm tra biên dịch SQLx offline (không cần DB live trên CI tĩnh)
SQLX_OFFLINE=true cargo check --workspace --all-targets

# 4. Chạy toàn bộ Unit Tests & Doc Tests
cargo test --workspace --lib --bins
cargo test --workspace --doc

# 5. Chạy Integration Tests (cần Docker Postgres 18 + MinIO cho server)
cargo test --workspace --tests

# 6. Kiểm tra bảo mật & phụ thuộc trùng lặp (CI Security Gate)
cargo audit
```

### 8.3. Kiểm định Biên dịch Chéo 5 OS cho `core-sdk` (CI Gate từ `GĐ1a`)

```bash
# Kiểm tra biên dịch chéo core-sdk cho 5 mục tiêu OS (trên các runner CI tương ứng)
cargo check -p core-sdk --target x86_64-pc-windows-msvc
cargo check -p core-sdk --target x86_64-unknown-linux-gnu
cargo check -p core-sdk --target aarch64-apple-darwin
cargo check -p core-sdk --target aarch64-linux-android
cargo check -p core-sdk --target aarch64-apple-ios
```

### 8.4. Kiểm định Flutter 5-OS Client (`client/`) & Đồng bộ Cầu nối FFI

> **Điều kiện môi trường `WP-00`**: Xác minh sự sẵn có của `flutter` (`3.50.0`), `dart` (`3.14.x`) và `flutter_rust_bridge_codegen` (`2.13.0`) trên `PATH`, hoặc chạy đồng nhất qua Docker CI SDK container (`scripts/run-flutter-ci.sh`).

```bash
# Chạy từ thư mục client/
# 1. Kiểm tra Format chuẩn (độ rộng dòng 100)
dart format --line-length=100 --output=none --set-exit-if-changed lib test

# 2. Kiểm tra Linter & Strict Type Analyzer (analysis_options.yaml đã tinh chỉnh tương thích Flutter 3.50)
flutter analyze --fatal-infos --fatal-warnings

# 3. Chạy toàn bộ Unit & Widget Tests
flutter test --reporter expanded

# 4. Xác minh mã sinh FRB v2 không bị lệch so với Rust API (CI drift check)
flutter_rust_bridge_codegen generate && git diff --exit-code client/lib/src/rust/
```
