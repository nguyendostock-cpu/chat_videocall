# Hướng Dẫn Cài Đặt & Kiểm Thử Trên Thiết Bị Giả Lập (5 OS) — `v0.4.0`

- **Phiên bản đóng gói**: `0.4.0` (chế độ **Local Emulator Test**, không yêu cầu chứng chỉ TLS công khai)
- **Thư mục chứa gói cài đặt**: `dist/packages/` (không track trong Git)
- **Script khởi động Backend cục bộ**: [start-emulator-backend.ps1](../../scripts/packaging/start-emulator-backend.ps1)

---

## 0. Danh Mục Gói Đã Đóng Gói & Kiểm Chứng Trên Host Windows

Toàn bộ các gói dưới đây đã được biên dịch thực tế kèm native Rust `core-sdk` (`libcore_sdk.so` / `core_sdk.dll`), vượt qua kiểm định ngưỡng kích thước (`scripts/packaging/verify-package-budgets.sh`) và ghi nhận SHA-256 từ các tệp `SHA256SUMS.txt`:

| Nền tảng / Thành phần | Tệp tạo sẵn (`dist/packages/...`) | Dung lượng thực tế | Giới hạn | SHA-256 |
| :--- | :--- | :---: | :---: | :--- |
| **Android Emulator (`x86_64`)** | `android/ChatVideoCall-0.4.0-android-x86_64-emulator.apk` | `30.53 MiB` (`32,010,846 B`) | `≤ 35 MiB` | `9cfa8aa7ee2bb7b2fb40813323665a78a4ec196034f6d5cc5ac14684fb650bb3` |
| **Android Thiết bị thật (`arm64-v8a`)** | `android/ChatVideoCall-0.4.0-android-arm64-v8a.apk` | `27.14 MiB` (`28,456,582 B`) | `≤ 35 MiB` | `b59b3b8fcd1e4c4391609d595c7bb680ffadc02a600335311fa49be78508b4b1` |
| **Android Play Bundle (`arm64-v8a`)** | `android/ChatVideoCall-0.4.0-android-release.aab` | `22.34 MiB` (`23,422,448 B`) | `≤ 35 MiB` | `9fbabf8b2ca582e45d08ea51784d647778a91ba3a9716cab2c8b9308f7ebfdc4` |
| **Linux Desktop (`.deb`, `amd64`)** | `linux/chat-videocall_0.4.0_amd64.deb` | `11.18 MiB` (`11,723,768 B`) | `≤ 45 MiB` | `326b272b5104295b70589a8cd04b1076a3ffe9ec3fc38a9ff2d93a2d7d5e0eb7` |
| **Linux Desktop Portable (`.tar.gz`)** | `linux/ChatVideoCall-0.4.0-linux-x64-portable.tar.gz` | `15.10 MiB` (`15,830,917 B`) | — | `341380eac804ba9ef4575695ee41605e9675d8da0887d35da26fd1fc07c9d3c8` |
| **Backend Server (Windows x64)** | `server/windows-x64/chat-gateway.exe` | `12.06 MiB` (`12,645,376 B`) | — | `f739b8db7b3d1654751b0ee574c21558deb7da269885f12767e0737b291cb463` |
| **Admin CLI (Windows x64)** | `server/windows-x64/chat-admin-cli.exe` | `0.62 MiB` (`652,800 B`) | — | `103df31ccb48e230535462006c26b4b395daf1fb2cc26df645ec5329b6070a61` |
| **Core SDK DLL (Windows x64)** | `server/windows-x64/core_sdk.dll` | `9.49 MiB` (`9,952,256 B`) | — | `d75082cba54c025b6d9648fa8fb7a5d8457d105d43ee0991d59163cb28960d19` |
| **Backend Server (Linux x64)** | `server/linux-x64/chat-gateway` | `18.41 MiB` (`19,306,888 B`) | — | `f5624991d96a3f006a24006ba3e4ef36faafb62fe64cd30efac9828d0dd9011d` |
| **Admin CLI (Linux x64)** | `server/linux-x64/chat-admin-cli` | `0.95 MiB` (`994,856 B`) | — | `2f9f5d702d9fafda879786c30b2b5b2207e4545e76910ac874d15872efdc7fdd` |
| **Core SDK `.so` (Linux x64)** | `server/linux-x64/libcore_sdk.so` | `12.39 MiB` (`12,990,904 B`) | — | `85b7c1814df8fe587b32a2edaba32e3c0059c3575bb1b91dc409928bea496deb` |

> **Lưu ý về Windows Desktop & macOS / iOS**: Trên máy Windows hiện tại không cài sẵn Flutter Windows/CMake/Inno Setup/WiX hoặc Xcode/macOS, vì vậy Mục 4 và Mục 5 bên dưới cung cấp quy trình tự build và chạy giả lập đầy đủ cho 2 nền tảng này.

---

## 1. Khởi Động Backend Cục Bộ Trên Windows Host

Các bản cài Android và Linux trong `dist/packages/` được cấu hình sẵn ở chế độ **Local Emulator Test** (`http`/`ws` tới cổng `8080`, `CHAT_APP_VERSION=0.4.0`). Hãy bật backend trước khi mở app trên bất kỳ thiết bị giả lập nào:

1. **Đảm bảo Docker Desktop đang chạy**. Script sẽ tự kiểm tra hai container `chat-videocall-postgres-1` (PostgreSQL 18, tự động đọc port đang map như `127.0.0.1:15432`) và `chat-videocall-minio-1` (`127.0.0.1:9000`); nếu chưa bật, script sẽ chạy `docker compose -f deploy/docker-compose.yml up -d --wait postgres minio` và `minio-init`.
2. **Mở PowerShell tại thư mục gốc repo** (`D:\Project\Idea\chat_videocall`) và chạy:
   ```powershell
   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\packaging\start-emulator-backend.ps1
   ```
   Các biến được script tự thiết lập an toàn cho môi trường test:
   - `GATEWAY_LISTEN_ADDR=0.0.0.0:8080`, `METRICS_LISTEN_ADDR=127.0.0.1:9091`, `ADMIN_BIND_ADDR=127.0.0.1:9092`
   - `ALLOW_PUBLIC_SIGNUP=true`, `SFU_ENABLED=true`, `TELEMETRY_ENABLED=true`, `RUN_MIGRATIONS=true`
   - `QUIC_ENABLED=false`, `TURN_IP_BINDING_ENABLED=false` (tránh chặn NAT giả lập)
   - Sinh ngẫu nhiên `JWT_ED25519_SEED_HEX` và `AUDIT_LOG_SALT_HEX` 32 byte mỗi phiên bằng `System.Security.Cryptography.RandomNumberGenerator`.
3. **Kiểm tra trạng thái sống từ cửa sổ PowerShell khác**:
   ```powershell
   Invoke-RestMethod http://127.0.0.1:8080/healthz
   Invoke-RestMethod http://127.0.0.1:8080/readyz
   ```
   Cả hai phải trả về HTTP `200` (`{"status":"ok"}` và `{"status":"ready"}`).
4. **Nếu test từ máy ảo LAN / VM / điện thoại cùng Wi-Fi / macOS khác máy**: Mở cổng inbound TCP `8080` trên Windows Firewall (chạy PowerShell quyền Administrator):
   ```powershell
   New-NetFirewallRule -DisplayName "ChatVideoCall Gateway Local 8080" -Direction Inbound -Protocol TCP -LocalPort 8080 -Action Allow -Profile Private
   ```
   (Xóa quy tắc sau khi test xong: `Remove-NetFirewallRule -DisplayName "ChatVideoCall Gateway Local 8080"`.)

---

## 2. Android Emulator (AVD) & Thiết Bị Thật

### 2.1. Cấu hình mạng đóng gói sẵn
- `ChatVideoCall-0.4.0-android-x86_64-emulator.apk` và `ChatVideoCall-0.4.0-android-arm64-v8a.apk` đều được build với:
  - `CHAT_SERVER_URL=http://10.0.2.2:8080`
  - `CHAT_WS_URL=ws://10.0.2.2:8080/v1/ws`
  - `CHAT_APP_VERSION=0.4.0`
- Tệp [network_security_config.xml](../../client/android/app/src/main/res/xml/network_security_config.xml) chỉ cho phép cleartext HTTP/WS tới `10.0.2.2`, `127.0.0.1`, và `localhost` (mọi domain ngoài vẫn bắt buộc TLS).

### 2.2. Cài đặt trên Android Studio Emulator (AVD `x86_64`, API 26–36)
1. Mở Android Studio → **Device Manager** → tạo hoặc khởi động AVD hệ kiến trúc **`x86_64`** (API >= 26, khuyến nghị API 34/35 Play Store hoặc Google APIs).
2. Cài đặt APK bằng `adb` (từ SDK `platform-tools`, hoặc kéo thả trực tiếp `.apk` vào cửa sổ emulator):
   ```powershell
   adb devices
   adb install -r dist\packages\android\ChatVideoCall-0.4.0-android-x86_64-emulator.apk
   ```
3. Mở ứng dụng **Chat & Video Call** (`com.chatvideocall.client`). Trong AVD, `10.0.2.2:8080` tự trỏ thẳng về `127.0.0.1:8080` của Windows host đang chạy `start-emulator-backend.ps1`.
4. Kiểm tra log nhanh nếu cần:
   ```powershell
   adb logcat -s flutter ChatConnectionService IncomingCallPushService
   ```

### 2.3. Cài đặt trên điện thoại Android thật (`arm64-v8a`) qua USB
- Bật **USB Debugging** trên điện thoại và kết nối cáp USB tới Windows host.
- Cài bản `arm64-v8a`:
  ```powershell
  adb install -r dist\packages\android\ChatVideoCall-0.4.0-android-arm64-v8a.apk
  ```
- Vì bản APK mặc định gọi `http://10.0.2.2:8080`, nếu chạy trên máy thật không có router AVD `10.0.2.2`, cần **build lại với `http://127.0.0.1:8080` kết hợp `adb reverse tcp:8080 tcp:8080`** hoặc trỏ tới IP LAN Windows host (cần thêm IP LAN đó vào `network_security_config.xml` hoặc dùng HTTPS qua Nginx `:8443`).
- Tệp `dist/packages/android/ChatVideoCall-0.4.0-android-release.aab` đóng gói `arm64-v8a` kèm bảng ký hiệu `SYMBOL_TABLE` dành cho phát hành Google Play hoặc kiểm thử bằng `bundletool build-apks`.

---

## 3. Linux Desktop (WSL2 / WSLg & Ubuntu / Debian VM)

Gói Linux được cấu hình mặc định:
- `CHAT_SERVER_URL=http://127.0.0.1:8080`
- `CHAT_WS_URL=ws://127.0.0.1:8080/v1/ws`
- `CHAT_APP_VERSION=0.4.0`
- Không bundle `libpipewire`, `libspa`, hay `libdbus` trong gói (`RPATH=$ORIGIN/lib` tải `libcore_sdk.so`).

### 3.1. Chạy trực tiếp trên Windows qua WSL2 + WSLg (Khuyến nghị trên máy Windows này)
Trong WSLg Ubuntu (22.04/24.04) có sẵn XWayland/Wayland GUI hiển thị thẳng lên desktop Windows và chia sẻ localhost với backend hoặc gọi gateway qua IP host:
1. Mở terminal Ubuntu WSL2 và kiểm tra đường dẫn `/mnt/d/Project/Idea/chat_videocall`:
   ```bash
   cd /mnt/d/Project/Idea/chat_videocall
   ```
2. **Cách A — Cài đặt chính thức từ gói `.deb`**:
   ```bash
   sudo apt-get update
   sudo apt-get install -y ./dist/packages/linux/chat-videocall_0.4.0_amd64.deb
   chat-videocall
   ```
   Các phụ thuộc khai báo trong `Depends:` (`libgtk-3-0`, `libsecret-1-0`, `libpipewire-0.3-0`, `xdg-desktop-portal`, `ca-certificates`) sẽ được `apt` tự động giải quyết. Gỡ sạch bằng `sudo apt-get remove -y chat-videocall`.
3. **Cách B — Chạy bản portable `.tar.gz` không cần quyền `sudo` cài đặt app** (chỉ cần sẵn các thư viện GTK3/libsecret):
   ```bash
   mkdir -p ~/chat-videocall-portable
   tar -xzf dist/packages/linux/ChatVideoCall-0.4.0-linux-x64-portable.tar.gz -C ~/chat-videocall-portable
   ~/chat-videocall-portable/chat-videocall/chat_client
   ```
4. **Kiểm tra lưu lượng tới `127.0.0.1:8080` trong WSL2**:
   - Nếu WSL2 dùng `networkingMode=mirrored`, `127.0.0.1:8080` nối thẳng tới `chat-gateway.exe` trên Windows.
   - Nếu WSL2 dùng NAT truyền thống và `127.0.0.1:8080` từ bên trong WSL2 chưa thông sang Windows, có 2 cách:
     - Chạy `dist/packages/server/linux-x64/chat-gateway` ngay trong WSL2 trỏ tới IP host Windows (PG18/MinIO), **hoặc** dùng `socat` chuyển tiếp loopback trong WSL2 sang IP Windows host (`HOST_IP=$(ip route | awk '/default/ {print $3}')`):
       ```bash
       nohup socat TCP-LISTEN:8080,bind=127.0.0.1,fork,reuseaddr TCP:${HOST_IP}:8080 >/tmp/gw-fwd.log 2>&1 &
       ```
       (Nhớ mở Windows Firewall port `8080` ở Mục 1 bước 4.)

### 3.2. Chạy trên Ubuntu 22.04/24.04 hoặc Debian 12 VM (VirtualBox / VMware / Hyper-V)
1. Copy `chat-videocall_0.4.0_amd64.deb` vào VM và chạy:
   ```bash
   sudo apt-get update
   sudo apt-get install -y ./chat-videocall_0.4.0_amd64.deb
   ```
2. Trong VM có IP mạng riêng với host (ví dụ host Windows là `192.168.1.50`), bật `socat` forward `127.0.0.1:8080` -> `192.168.1.50:8080` trong VM (hoặc build lại binary với `--dart-define=CHAT_SERVER_URL=http://192.168.1.50:8080`) rồi mở `chat-videocall`.

---

## 4. Tự Build & Đóng Gói Windows Desktop (`.exe` Inno Setup / `.msi` WiX v4)

Vì môi trường build Windows yêu cầu toolchain desktop mà host hiện chưa cài (`flutter` Windows, `cmake`, `iscc`/`wix`), hãy thực hiện theo thứ tự sau khi cần tạo bộ cài Windows:

1. **Cài công cụ yêu cầu**:
   - **Flutter SDK** (`3.44.x+`, đã bật `flutter config --enable-windows-desktop`)
   - **Visual Studio 2022** với workload **Desktop development with C++** (gồm MSVC v143 + Windows 10/11 SDK + CMake)
   - **Inno Setup 6** (`iscc.exe`) để tạo `.exe`, và/hoặc **WiX Toolset v4** (`dotnet tool install --global wix`) để tạo `.msi`
2. **Build Flutter Windows với cấu hình Local Emulator**:
   ```powershell
   $env:SQLX_OFFLINE = 'true'
   cargo build -p core-sdk --release --target x86_64-pc-windows-msvc
   Push-Location client
   flutter pub get
   flutter build windows --release `
     --dart-define=CHAT_SERVER_URL=http://127.0.0.1:8080 `
     --dart-define=CHAT_WS_URL=ws://127.0.0.1:8080/v1/ws `
     --dart-define=CHAT_APP_VERSION=0.4.0
   Pop-Location
   ```
3. **Đóng gói `.exe` / `.msi` chuẩn ngưỡng `≤ 45 MiB`**:
   ```powershell
   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\packaging\package-windows.ps1 -Version 0.4.0 -SkipBuild
   ```
   - Cấu hình installer tại [chat-client.iss](../../client/windows/installer/chat-client.iss) và [chat-client.wxs](../../client/windows/installer/chat-client.wxs): tự tạo rule Firewall cho `chat_client.exe`, tách `.pdb` ra ngoài, và **giữ nguyên thư mục dữ liệu `%LOCALAPPDATA%\ChatVideoCall\` khi cài đè hoặc nâng cấp**.
4. **Chạy test nhanh trước khi đóng gói**:
   ```powershell
   cd client
   flutter run -d windows `
     --dart-define=CHAT_SERVER_URL=http://127.0.0.1:8080 `
     --dart-define=CHAT_WS_URL=ws://127.0.0.1:8080/v1/ws `
     --dart-define=CHAT_APP_VERSION=0.4.0
   ```

---

## 5. Tự Build & Kiểm Thử Trên macOS (`.dmg`) & iOS Simulator / `.ipa`

Biên dịch macOS và iOS bắt buộc thực hiện trên máy **macOS** có **Xcode**, **CocoaPods**, **Rust (`aarch64-apple-darwin` / `aarch64-apple-ios` / `aarch64-apple-ios-sim` / `x86_64-apple-ios`)**, và **Flutter SDK**.

### 5.1. Chạy trực tiếp trên iOS Simulator (trỏ Local Backend)
1. Nếu chạy backend trên Windows host trong cùng mạng LAN (ví dụ `192.168.1.50:8080`), kiểm tra trên Mac `curl http://192.168.1.50:8080/healthz` trả về `{"status":"ok"}` (hoặc chạy [chat-gateway](../../server/gateway/src/main.rs) ngay trên Mac tại `127.0.0.1:8080`).
2. Cài CocoaPods và khởi chạy Simulator:
   ```bash
   cd client/ios && pod install && cd ..
   open -a Simulator
   flutter run -d "iPhone" \
     --dart-define=CHAT_SERVER_URL=http://192.168.1.50:8080 \
     --dart-define=CHAT_WS_URL=ws://192.168.1.50:8080/v1/ws \
     --dart-define=CHAT_APP_VERSION=0.4.0
   ```
   *(Thay `192.168.1.50` bằng `127.0.0.1` nếu `chat-gateway` chạy cùng máy Mac.)*

### 5.2. Đóng gói `.dmg` (macOS) & `.ipa` (iOS) theo pipeline phát hành
- **macOS Single-Arch `.dmg` (`≤ 45 MiB`)**:
  ```bash
  # Build Apple Silicon (arm64) hoặc Intel (x86_64) theo scripts/packaging/package-macos.sh
  bash scripts/packaging/package-macos.sh --version 0.4.0 --arch arm64
  ```
- **iOS `.ipa` (`≤ 35 MiB`)** *(cần `client/ios/ExportOptions.plist` và Apple Developer signing profile)*:
  ```bash
  bash scripts/packaging/package-mobile.sh --platform ios --version 0.4.0
  ```

---

## 6. Kịch Bản Kiểm Thử E2E Trên Thiết Bị Giả Lập (Android + Linux/Windows)

Sau khi bật `start-emulator-backend.ps1` và cài ứng dụng lên **ít nhất 2 môi trường** (ví dụ: **1 máy ảo Android `x86_64` AVD** + **1 app Linux Desktop WSLg / Ubuntu VM**):

1. **Đăng ký hai tài khoản thử nghiệm (`/register`)**:
   - Trên Android AVD: chuyển từ màn hình `/login` sang **Đăng ký tài khoản** (`/register`), tạo tài khoản `alice` (vì `ALLOW_PUBLIC_SIGNUP=true`, không bắt buộc mã mời).
   - Trên Linux Desktop: tạo tài khoản `bob` tương tự.
2. **Nhắn tin realtime WebSocket (`/`)**:
   - Từ `alice` tìm hoặc tạo hội thoại với `bob`, gửi tin nhắn tiếng Việt có dấu (ví dụ: `"Chào buổi sáng Đặng Minh, hẹn gặp lúc 9h ở Đường Láng"`).
   - Xác nhận tin nhắn xuất hiện tức thì bên phía `bob` qua kết nối `/v1/ws`.
3. **Tìm kiếm FTS5 tiếng Việt không dấu (`/search`)**:
   - Ngắt mạng tạm thời trên một giả lập hoặc giữ nguyên, mở tìm kiếm `/search` và gõ không dấu: `dang minh duong lang`.
   - Xác nhận SQLite FTS5 (`vi_norm`) vẫn khớp và định vị đúng tin nhắn.
4. **Tải lên / tải xuống tệp đính kèm qua MinIO**:
   - Gửi 1 ảnh hoặc tệp từ máy khách; kiểm tra bên nhận tải được thông qua Presigned URL tới `http://127.0.0.1:9000` (lưu ý nếu test trên thiết bị ngoài localhost cần cấu hình MinIO endpoint phù hợp).
5. **Cuộc gọi 1-1 & nhóm SFU (`/calls/:callId`)**:
   - Thực hiện cuộc gọi từ `alice` tới `bob`; kiểm tra báo cuộc gọi đến, chấp nhận/kết thúc cuộc gọi (Android `ConnectionService` / foreground service, Linux desktop notification bridge), và nâng cấp/tham gia phòng nhóm SFU.
6. **Lưu trữ mã hóa, LAN Transfer & Quyền riêng tư**:
   - Mở `/settings/storage-security`: kiểm tra thông tin SQLite mã hóa & thao tác sao lưu cục bộ.
   - Mở `/settings/lan-transfer`: kiểm tra màn hình chuyển dữ liệu QR LAN.
   - Kiểm tra luồng báo cáo / chặn / xóa tài khoản trong phần Cài đặt (`/settings`).
