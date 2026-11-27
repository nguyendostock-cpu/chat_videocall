# Hướng Dẫn Cài Đặt & Kiểm Thử Trên Thiết Bị Giả Lập (5 OS) — `v0.4.0 (Wave 5.1 + 5.2 M2/S-Phase 2 + 5.3 M3 E2EE Media)`

- **Phiên bản đóng gói**: `0.4.0` — **Combined Wave 5.2 + 5.3 Stage 4** (chế độ **Local Emulator Test**, không yêu cầu chứng chỉ TLS công khai)
- **Thư mục chứa gói cài đặt**: `dist/packages/` (không track trong Git)
- **Script khởi động Backend cục bộ**: [start-emulator-backend.ps1](../../scripts/packaging/start-emulator-backend.ps1)

---

## 0. Danh Mục Gói Đã Đóng Gói & Kiểm Chứng Trên Host Windows

Toàn bộ các gói dưới đây đã được biên dịch thực tế từ mã nguồn Wave 5.3 (`main @ 8c978b2`, gộp trọn vẹn `M1` + `M2` + `S-Phase 2` + `M3`) kèm native Rust `core-sdk` (`libcore_sdk.so` / `core_sdk.dll`), vượt qua kiểm định ngưỡng kích thước (`scripts/packaging/verify-package-budgets.sh` & `verify-package-budgets.ps1` `6/6 PASS`) và ghi nhận SHA-256 từ các tệp `SHA256SUMS.txt`:

| Nền tảng / Thành phần | Tệp tạo sẵn (`dist/packages/...`) | Dung lượng thực tế | Giới hạn | SHA-256 |
| :--- | :--- | :---: | :---: | :--- |
| **Android Emulator (`x86_64`)** | `android/ChatVideoCall-0.4.0-android-x86_64-emulator.apk` | `31.55 MiB` (`33,077,946 B`) | `≤ 35 MiB` | `47d2b82fe30688379bba93eff47698a3571e12958fb9a0d20850c19928be435e` |
| **Android Thiết bị thật (`arm64-v8a`)** | `android/ChatVideoCall-0.4.0-android-arm64-v8a.apk` | `28.05 MiB` (`29,408,990 B`) | `≤ 35 MiB` | `54cb627755d92c97bf2ac9bb8daf092e77025723a772d06da7d1c0757b88e0ca` |
| **Android Play Bundle (`arm64-v8a`)** | `android/ChatVideoCall-0.4.0-android-release.aab` | `22.89 MiB` (`24,004,313 B`) | `≤ 35 MiB` | `a8275162ae54b7ff3007ffe234b7b223a7c67d18ce599968734fadc6258bf279` |
| **Linux Desktop (`.deb`, `amd64`)** | `linux/chat-videocall_0.4.0_amd64.deb` | `11.36 MiB` (`11,913,168 B`) | `≤ 45 MiB` | `7c108a0cde12347f982e09c5fd2c74a5b698b166710c658ebb8484b402e34f49` |
| **Linux Desktop Portable (`.tar.gz`)** | `linux/ChatVideoCall-0.4.0-linux-x64-portable.tar.gz` | `15.36 MiB` (`16,105,978 B`) | — | `2c058d3bfed32f3ccf0775bf2b94538b171b060c844ee5f5fc74e54edb0d074a` |
| **Backend Server (Windows x64)** | `server/windows-x64/chat-gateway.exe` | `11.50 MiB` (`12,056,576 B`) | `≤ 45 MiB` | `851a9673a6fdf3dc1b473e5112a25660ec9b63b267162e23ac98bbcdf0a234c0` |
| **Admin CLI (Windows x64)** | `server/windows-x64/chat-admin-cli.exe` | `0.62 MiB` (`652,800 B`) | `≤ 45 MiB` | `e5f10796c601ec6c599c1a46c95fd40ce52c884deb0fa8680deee7b2e0e20b3e` |
| **Core SDK DLL (Windows x64)** | `server/windows-x64/core_sdk.dll` | `9.99 MiB` (`10,473,984 B`) | — | `606959d69e5c28c64fa4f0197c36dda403f80c6bd0534767bea87c808324d007` |
| **Backend Server (Linux x64)** | `server/linux-x64/chat-gateway` | `14.12 MiB` (`14,806,376 B`) | — | `fb43bd9569edd54aaef5b1a664f1302c67ac177ed2a29795584e4a9e6e2ef29d` |
| **Admin CLI (Linux x64)** | `server/linux-x64/chat-admin-cli` | `0.95 MiB` (`994,648 B`) | — | `7f5e2c5fe3c2695d6664a4770e815c7fa383af3b13a2eb863a0e2eeac84b9486` |
| **Core SDK `.so` (Linux x64)** | `server/linux-x64/libcore_sdk.so` | `13.06 MiB` (`13,692,728 B`) | — | `02d398c0fc35250df81a68e5f1ed47526b6d5392a5772af39155833ef1e0f63c` |

> **Lưu ý về Windows Desktop & macOS / iOS**: Trên máy Windows hiện tại không cài sẵn Flutter Windows/CMake/Inno Setup/WiX hoặc Xcode/macOS, vì vậy Mục 4 và Mục 5 bên dưới cung cấp quy trình tự build và chạy giả lập đầy đủ cho 2 nền tảng này.

---

## 1. Khởi Động Backend Cục Bộ Trên Windows Host

Các bản cài Android và Linux trong `dist/packages/` được cấu hình sẵn ở chế độ **Local Emulator Test** (`http`/`ws` tới cổng `8080`, `CHAT_APP_VERSION=0.4.0`). Hãy bật backend trước khi mở app trên bất kỳ thiết bị giả lập nào:

1. **Đảm bảo Docker Desktop đang chạy**. Script sẽ tự kiểm tra hai container `chat-videocall-postgres-1` (PostgreSQL 18, tự động đọc port đang map như `127.0.0.1:15432`) và `chat-videocall-minio-1` (cổng `9000`); nếu chưa bật, script sẽ chạy `docker compose -f deploy/docker-compose.yml up -d --wait postgres minio` và `minio-init`. Đồng thời, script kiểm tra `docker port chat-videocall-minio-1 9000/tcp` theo `MINIO_HOST_BIND` (mặc định `0.0.0.0:9000` khi `-BindHost 0.0.0.0` để emulator/LAN tải và upload qua Presigned URL `S3_PUBLIC_ENDPOINT`, giữ MinIO Console khóa cứng ở `127.0.0.1:9001`) và tự động recreate `minio` + `minio-init` nếu phát hiện lệch bind `127.0.0.1`.
2. **Mở PowerShell tại thư mục gốc repo** (`D:\Project\Idea\chat_videocall`) và chạy:
   ```powershell
   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\packaging\start-emulator-backend.ps1
   ```
   *(Nếu chỉ test cô lập bên trong Android AVD không đi qua IP LAN host, có thể truyền thêm `-PublicHost 10.0.2.2`; mặc định script tự chọn IP LAN đầu tiên `$LanIps[0]` cho `PUBLIC_BASE_URL` và `S3_PUBLIC_ENDPOINT`.)*
   Các biến được script tự thiết lập an toàn cho môi trường test:
   - `GATEWAY_LISTEN_ADDR=0.0.0.0:8080`, `METRICS_LISTEN_ADDR=127.0.0.1:9091`, `ADMIN_BIND_ADDR=127.0.0.1:9092`
   - `S3_ENDPOINT=http://127.0.0.1:9000`, `S3_PUBLIC_ENDPOINT=http://<LanIp>:9000`, `PUBLIC_BASE_URL=http://<LanIp>:8080`
   - `ALLOW_PUBLIC_SIGNUP=true`, `SFU_ENABLED=true`, `TELEMETRY_ENABLED=true`, `RUN_MIGRATIONS=true`
   - `QUIC_ENABLED=false`, `TURN_IP_BINDING_ENABLED=false` (tránh chặn NAT giả lập)
   - Sinh ngẫu nhiên `JWT_ED25519_SEED_HEX` và `AUDIT_LOG_SALT_HEX` 32 byte mỗi phiên bằng `System.Security.Cryptography.RandomNumberGenerator`.
3. **Kiểm tra trạng thái sống từ cửa sổ PowerShell khác**:
   ```powershell
   Invoke-RestMethod http://127.0.0.1:8080/healthz
   Invoke-RestMethod http://127.0.0.1:8080/readyz
   ```
   Cả hai phải trả về HTTP `200` (`{"status":"ok"}` và `{"status":"ready"}`).
4. **Nếu test từ máy ảo cầu nối LAN (như MuMuPlayer) / VM / điện thoại cùng Wi-Fi / macOS khác máy**: Mở cổng inbound TCP `8080,9000` trên Windows Firewall để thiết bị ngoài localhost gọi được cả `chat-gateway` (`8080`) lẫn Presigned URL MinIO (`9000`) (chạy PowerShell quyền Administrator):
   ```powershell
   New-NetFirewallRule -DisplayName "ChatVideoCall Gateway Local 8080-9000" -Direction Inbound -Protocol TCP -LocalPort 8080,9000 -Action Allow -Profile Private
   ```
   (Xóa quy tắc sau khi test xong: `Remove-NetFirewallRule -DisplayName "ChatVideoCall Gateway Local 8080-9000"`.)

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
5. **Cuộc gọi 1-1 & nhóm SFU (`/calls/:callId`) & Bộ Kịch Bản Wave 5**:
   - Thực hiện cuộc gọi từ `alice` tới `bob`; kiểm tra báo cuộc gọi đến, chấp nhận/kết thúc cuộc gọi (Android `ConnectionService` / foreground service, Linux desktop notification bridge), và nâng cấp/tham gia phòng nhóm SFU.
   - **6.5a — Khôi phục cuộc gọi 1-1 sau khi tắt/mở lại app trong `20s` (Track C)**:
     1. Thực hiện cuộc gọi 1-1 đang kết nối (`ACTIVE`) giữa thiết bị **A** (ví dụ Android MuMuPlayer / AVD) và thiết bị **B** (Linux Desktop / Android clone).
     2. Tắt hẳn app **A** (*Force stop* hoặc vuốt đóng từ Recents). Trên **B**, biểu ngữ nổi `"Đối phương đang kết nối lại... (20s)"` xuất hiện nhưng nút Kết thúc vẫn thao tác được bình thường.
     3. Mở lại app **A** trong vòng `< 20s`: app **A** tự động truy vấn `GET /api/v1/calls/active`, khôi phục `CallPage` với biểu ngữ `"Đang kết nối lại cuộc gọi... (Xs)"`, trao đổi 2-way `CallIceRestart` Offer/Answer và trở lại trạng thái `ACTIVE` với bộ đếm thời lượng liên tục. *(Nếu mở lại sau khi hết `20s`, server ngắt phiên sạch với lý do `PEER_DISCONNECTED` và không bị kẹt `CallBusy` ở lần gọi tiếp theo.)*
   - **6.5b — Thu nhỏ cuộc gọi, thanh quay lại toàn cục & thông báo Android (`41001`)**:
     1. Trong lúc gọi 1-1 hoặc nhóm, nhấn nút thu nhỏ (`↓`), phím Back hoặc phím `Escape` (khi không focus ô nhập chữ) để quay về màn hình chat: thanh `ActiveCallReturnBar` xuất hiện ở đầu ứng dụng kèm bộ đếm `MM:SS`, chạm để quay thẳng lại màn hình gọi mà không tạo cuộc gọi trùng.
     2. Trên Android, chạm vào thông báo cuộc gọi đang diễn ra (`notification 41001`, `ACTION_OPEN_ACTIVE_CALL`) để nhảy thẳng về đúng màn gọi; vuốt tắt app khỏi Recents sẽ gọi `onTaskRemoved` hủy sạch thông báo `41001`.
   - **6.5c — Tham gia lại phòng họp nhóm SFU tự nguyện**:
     - Khi một phòng gọi nhóm SFU vẫn đang có người hoạt động, tắt rồi mở lại app trên thiết bị thành viên: thanh biểu ngữ `ActiveSfuRoomBanner` hiển thị lời nhắc **"Cuộc gọi nhóm đang diễn ra · Tham gia lại"** (`Tham gia lại` / `Bỏ qua`) mà **tuyệt đối không** tự động bật Mic/Cam hoặc tự nối lại SFU.
   - **6.5d — Trải nghiệm đồng nhất 5-OS & Cô lập nút Media**:
     - Xác nhận sân khấu tối đồng nhất giữa `CallPage` và `GroupCallPage`, thanh 5 nút điều khiển P2P nằm trọn trên 1 hàng ở màn hình `390px`, và thao tác tắt Mic/tắt Camera trên **A** chỉ hiển thị nhãn trạng thái đối phương bên **B** mà không làm đổi trạng thái nút cục bộ của **B**.
6. **Lưu trữ mã hóa, LAN Transfer & Quyền riêng tư**:
   - Mở `/settings/storage-security`: kiểm tra thông tin SQLite mã hóa & thao tác sao lưu cục bộ.
   - Mở `/settings/lan-transfer`: kiểm tra màn hình chuyển dữ liệu QR LAN.
   - Kiểm tra luồng báo cáo / chặn / xóa tài khoản trong phần Cài đặt (`/settings`).

### 6.6. Bộ Kịch Bản Nghiệm Thu Thực Địa Wave 5.1 (Sub-Wave 5.1A + Sub-Wave 5.1B)
- **6.6a — Typed Conversation Preview & Tự Chữa Lành `call_id` (5.1A)**:
  1. Thực hiện cuộc gọi thoại/video nhỡ, bị từ chối hoặc hoàn tất có thời lượng giữa `alice` và `bob`: xác nhận danh sách hội thoại hiển thị nhãn sạch chuẩn ngôn ngữ (ví dụ `"Cuộc gọi video nhỡ"`, `"Cuộc gọi thoại · 00:15"` hoặc bản tiếng Anh tương ứng khi chuyển `Locale('en')`), **tuyệt đối không** rò rỉ chuỗi JSON `{"call_id":...`.
  2. Gửi ảnh/tệp (có caption & không caption), thu hồi tin nhắn cuối, và gửi tin nhắn E2EE: preview cập nhật tức thì ở `0 ms`, tin thu hồi không lộ nội dung cũ.
  3. Gõ từ khóa `"call_id"`, `"{"` hoặc một đoạn UUID vào ô tìm kiếm danh sách hội thoại: **không** khớp nhầm các hội thoại có bản ghi cuộc gọi/tin thu hồi.
- **6.6b — Đính Kèm Media 5 OS (`5.1B M1`) & MinIO `S3_PUBLIC_ENDPOINT`**:
  1. Bật `start-emulator-backend.ps1` (với cổng `8080,9000` đã mở nếu test trên MuMuPlayer/LAN): trên Android & Linux Desktop, bấm nút đính kèm `+` mở Native Picker (chụp ảnh / chọn ảnh-video / chọn tài liệu), chọn tệp > `25 MB` hoặc tệp đuôi thực thi (`.apk`, `.exe`, `.sh`, `.bat`) để xác nhận `ComposerAttachmentTray` chặn sớm ngay trước khi upload.
  2. Chọn ảnh hợp lệ, nhập caption, thử tắt mạng giả lập rồi bấm Gửi: **caption & tệp staging được giữ nguyên** để bấm thử lại, không bị xóa mất; bật mạng lại và gửi thành công sang thiết bị nhận.
  3. Bên nhận kiểm tra bong bóng ảnh hiển thị khung đúng tỷ lệ (`0-CLS`), chạm mở `MediaLightboxPage` thực hiện zoom, **Lưu**, **Chia sẻ** và **Mở bằng app ngoài** (không hiển thị đường dẫn hệ thống cục bộ), đồng thời kiểm tra mục **Ảnh & Tệp** (`GroupInspectorMediaSection`) hoạt động trên cả Desktop lẫn màn hình Chi tiết Nhóm Mobile (`< 720px`).
- **6.6c — Quản Lý Dung Lượng, Cổng Đồng Thuận (`5.1B S-Phase 1`) & Đổi Tài Khoản**:
  1. Xác nhận cấu hình mặc định là `ASK_BEFORE_FREE` (`500 MB`): khi bộ nhớ xuống thấp (hoặc kích kiểm tra áp lực dung lượng ở `/settings/storage-security`), banner 3 cấp hiển thị trên `AppThemeShell` cho cả Mobile `< 720px` & Desktop và **tuyệt đối không** tự động xóa ngầm tệp nào.
  2. Mở `StorageCleanupConsentDialog`: xác nhận mục ảnh/tệp hết hạn trên máy chủ (`>= 14 ngày`) mặc định **bỏ chọn**; chỉ khi tự tích vào mục này mới kích hoạt hộp thoại xác nhận lớp 2 cảnh báo mất vĩnh viễn, và sau khi giải phóng **100% tin nhắn chữ & FTS5** vẫn giữ nguyên.
  3. Đăng xuất `User A` và đăng nhập sang `User B` trên cùng thiết bị (kể cả trên Mobile): thư mục `media_staging/` của `User A` bị xóa sạch 100%, không trộn dữ liệu sang `User B`, và khi tắt/mở lại app thì phiên đăng nhập `User B` vẫn được giữ bền vững qua Keychain/Keystore.

### 6.7. Bộ Kịch Bản Nghiệm Thu Thực Địa Wave 5.2 (`M2` + `S-Phase 2`) & Wave 5.3 (`M3` E2EE Streaming Media)
- **6.7a — Offline `SEND_MEDIA` Outbox, EXIF/HD Scrub, Desktop DnD/Paste & Avatar (`Wave 5.2 M2`)**:
  1. Tắt mạng tạm thời trên thiết bị gửi, chọn ảnh/tệp (tối đa `5` tệp trong khay soạn thảo) rồi bấm Gửi để xác nhận bubble hiển thị trạng thái chờ đồng bộ (`STAGED_OUTBOX`) và có thể hủy sạch mà không để lại bubble ma; bật mạng lại để `OutboxDispatcher` đẩy qua `Idempotency-Key` không trừ lặp quota.
  2. Gửi ảnh JPEG dọc có tọa độ GPS/EXIF ở chế độ **Chuẩn** và **Gốc HD**: kiểm tra ảnh tải về không còn thông số GPS/EXIF nhưng ảnh Gốc HD vẫn giữ đúng chiều xoay (`0x0112`).
  3. Trên Desktop (Windows/Linux/macOS), kéo-thả tệp hoặc dán ảnh clipboard (`Ctrl+V`) vào khung chat, và đổi avatar cá nhân/nhóm (`<= 5 MiB`).
- **6.7b — Dashboard Quản Lý Dung Lượng & Tự Động Dọn Idle (`Wave 5.2 S-Phase 2`)**:
  1. Mở `/settings/storage-management`: kiểm tra biểu đồ breakdown 6 nhóm (`< 14 ngày` vs `>= 14 ngày`), ngưỡng cảnh báo `250 MB`–`2 GB`, tùy chọn opt-in `AUTO_CLEAN_RECOVERABLE_UNDER_14D`, và nút **"Dọn phòng..."** giữ cổng đồng thuận 2 lớp.
- **6.7c — Truyền Tải Tệp Mã Hóa Đầu Cuối `CME1` (`Wave 5.3 M3`)**:
  1. Trong hội thoại đã bật E2EE: xác nhận `ComposerAttachmentTray` hiển thị huy hiệu ổ khóa **`ChaCha20-Poly1305`** (VI/EN); gửi ảnh/tệp (`<= 25 MiB`) kèm thumbnail và đối chiếu trên MinIO/Postgres rằng server chỉ ghi nhận `file_name = "encrypted.bin"`, `width/height = NULL`, `is_encrypted = TRUE`.
  2. Dọn cache `< 14 ngày` trên máy nhận trong `/settings/storage-management`, sau đó mở lại ảnh/tệp trong khung chat và ngăn **Ảnh & Tệp**: thiết bị tự tải lại bản mã hóa từ MinIO và giải mã mượt từ khóa `e2ee_media` lưu cục bộ trong SQLCipher mà không cần hỏi lại người gửi.
  3. Khi một bản tin media rơi vào trạng thái `E2EE_DESYNC`, xác nhận khung chat hiện thẻ cảnh báo desync an toàn, ngăn **Ảnh & Tệp** loại bỏ mục đó và không rò rỉ tên `"encrypted.bin"`.
