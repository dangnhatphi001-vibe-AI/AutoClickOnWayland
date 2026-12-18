# AutoClickOnWayland

![logo](logo.png)

[![Rust](https://img.shields.io/badge/Rust-stable-orange)](https://www.rust-lang.org/) [![GTK4](https://img.shields.io/badge/GTK4-libadwaita-blue)](https://gtk.org/) [![Wayland](https://img.shields.io/badge/Wayland-GNOME-green)](https://wayland.freedesktop.org/)

> **English:** AutoClickOnWayland is a single-binary auto click and macro tool for GNOME Wayland, written in Rust with GTK4/libadwaita. It creates a virtual mouse through `/dev/uinput` and reads hotkeys passively through `evdev` — no daemon, no X11 hacks. Three modes (Auto Click, Macro, Hybrid), system tray background mode, customizable hotkeys and JSON profiles.

## Download / Tải về

Bản mới nhất: [GitHub Releases](https://github.com/dangnhatphi001-vibe-AI/AutoClickOnWayland/releases/latest)

- **Debian / Ubuntu:** tải `autoclick-on-wayland_0.1.0_amd64.deb`, cài bằng `sudo apt install ./autoclick-on-wayland_0.1.0_amd64.deb`
- **Fedora / RHEL:** tải `autoclick-on-wayland-0.1.0-1.x86_64.rpm`, cài bằng `sudo dnf install ./autoclick-on-wayland-0.1.0-1.x86_64.rpm`
- **AppImage:** tải `AutoClickOnWayland-0.1.0-x86_64.AppImage`, chạy bằng `chmod +x AutoClickOnWayland-0.1.0-x86_64.AppImage && ./AutoClickOnWayland-0.1.0-x86_64.AppImage`

Sau khi cài, thêm user vào nhóm `input` rồi đăng nhập lại: `sudo usermod -aG input $USER`

Ứng dụng auto click và macro **một binary duy nhất (không daemon)** bằng **Rust + GTK4 / libadwaita**, thiết kế riêng cho **GNOME Wayland**.

- Giả lập chuột qua `/dev/uinput` (`ABS_X`/`ABS_Y` cho điểm tọa độ & kéo thả, `REL_X`/`REL_Y` cho click trực tiếp tại vị trí con trỏ hiện tại không làm nhảy chuột).
- Đọc phím tắt và chuyển động chuột thật **thụ động** qua `evdev` (**không `grab()`**).
- Hỗ trợ **chạy nền trong khay hệ thống** (StatusNotifierItem + DBusMenu qua `gio` D-Bus — tương thích Ubuntu AppIndicators, không thêm dependency GTK3).
- Không đóng gói Flatpak vì sandbox Flatpak chặn truy cập trực tiếp `/dev/uinput` và `/dev/input/event*`.

## Cấu trúc thư mục

```text
AutoClickOnWayland/
├── Cargo.toml
├── README.md
├── assets/
│   ├── 99-autoclick-on-wayland.rules
│   ├── io.github.phishadow.AutoClickOnWayland.desktop
│   └── io.github.phishadow.AutoClickOnWayland.svg
├── packaging/
│   ├── appimage/build-appimage.sh
│   └── deb/build-deb.sh
└── src/
    ├── main.rs
    ├── model.rs
    ├── storage.rs
    ├── display.rs
    ├── engine.rs
    ├── tray.rs
    ├── input/
    │   ├── mod.rs
    │   ├── uinput_mouse.rs
    │   └── evdev_monitor.rs
    └── ui/
        ├── mod.rs
        ├── main_window.rs
        ├── overlay_editor.rs
        └── point_popover.rs
```

## Tính năng chính

1. **Ba chế độ hoạt động — nhấn phím là chạy luôn, không bắt buộc thêm điểm**:
   - **Auto Click**: mặc định click trực tiếp **tại vị trí con trỏ chuột hiện tại** (không cần thêm điểm), chọn nhanh tốc độ (`10ms`..`1s` hoặc tùy chỉnh tới `1ms`), nút trái/phải/giữa, bật/tắt **Chạy vô hạn** hoặc đặt số lần cố định; hoặc chuyển sang click theo các điểm đã đặt.
   - **Macro**: chạy tuần tự điểm click & kéo thả theo số `#order`; nếu chưa thêm điểm vẫn tự động chạy click tại con trỏ.
   - **Kết hợp (Hybrid)**: click nền liên tục (tự động tại con trỏ nếu chưa đặt điểm nền), xen kẽ các bước kéo thả định kỳ.
2. **Chạy nền gọn nhẹ + Khay hệ thống (System Tray)**:
   - Đóng cửa sổ (`X`) hoặc bấm **Chạy nền** sẽ ẩn xuống khay hệ thống (Ubuntu top bar), phím tắt (`F6`) luôn sẵn sàng bật/tắt tức thì ở mọi ứng dụng/game.
   - Hỗ trợ cờ khởi động `autoclick-on-wayland --background` để chạy thẳng xuống nền.
   - Tự động ẩn cửa sổ khi bấm nút **Bắt đầu ngay** trong UI để chuột click thẳng vào ứng dụng phía dưới.
3. **Trình chỉnh điểm toàn màn hình trong suốt** (tùy chọn khi cần tọa độ cố định / kéo thả):
   - Mở cửa sổ trong suốt toàn màn hình trên màn hình mục tiêu, **tự động ẩn khi chạy thật**.
   - Bấm `+ Điểm click` hoặc `+ Kéo thả`, kéo thả vị trí trực tiếp, bấm vào vòng tròn để chỉnh chi tiết.
4. **Phím tắt tự chọn qua evdev**:
   - Bấm `Đổi phím` rồi gõ phím (hỗ trợ tổ hợp `Ctrl`/`Alt`/`Shift`/`Super`) cho cả phím bật/tắt và phím dừng khẩn cấp.
5. **Profile JSON linh hoạt**:
   - Chế độ **Phiên tạm (không lưu tự động)** hoặc **Tự lưu profile** trong `~/.config/autoclick-on-wayland/profiles/`, hỗ trợ Xuất/Nhập JSON bất kỳ.
6. **An toàn**:
   - Kẹp mọi tọa độ click và đường kéo trong khung vùng an toàn người dùng khoanh trên màn hình.
   - Phím dừng khẩn cấp và phím tắt dừng ngắt ngay lập tức trong luồng evdev (< 1ms) và thả toàn bộ nút chuột.
   - Tự động dừng khi phát hiện chuột thật di chuyển mạnh trong cửa sổ 150ms.

## Cài thư viện và build từ mã nguồn (Ubuntu / Debian)

```bash
sudo apt-get update
sudo apt-get install -y libgtk-4-dev libadwaita-1-dev build-essential pkg-config dpkg-deb curl

cargo test
cargo build --release
./target/release/autoclick-on-wayland --check-env
./target/release/autoclick-on-wayland
```

## Cấp quyền `/dev/uinput` và `evdev`

User cần quyền ghi `/dev/uinput` và quyền đọc `/dev/input/event*`:

```bash
sudo usermod -aG input "$USER"
sudo cp assets/99-autoclick-on-wayland.rules /etc/udev/rules.d/
sudo modprobe uinput
sudo udevadm control --reload-rules && sudo udevadm trigger --name-match=uinput
```
*(Đăng xuất và đăng nhập lại nếu user vừa mới được thêm vào nhóm `input`.)*

## Đóng gói `.deb` và `AppImage`

```bash
./packaging/deb/build-deb.sh
./packaging/appimage/build-appimage.sh
```

Tệp đóng gói được tạo tại `dist/`:
- `dist/autoclick-on-wayland_0.1.0_amd64.deb`
- `dist/AutoClickOnWayland-0.1.0-x86_64.AppImage`



## Vì sao không dùng xdotool / ydotool?

Trên Wayland, X11 tool như `xdotool` không điều khiển được cửa sổ Wayland thật. `ydotool` cần daemon chạy nền với quyền cao. AutoClickOnWayland đi đường thẳng ở tầng kernel: tạo thiết bị chuột ảo qua `/dev/uinput` và đọc phím tắt thụ động qua `evdev`, một binary duy nhất, không daemon, không cần root khi chạy hằng ngày.

## Trạng thái

- Phiên bản hiện tại: **v0.1.0**
- Nền tảng mục tiêu: GNOME Wayland trên Ubuntu/Debian
- Đã đóng gói `.deb`, `.rpm` và AppImage, tải tại [GitHub Releases](https://github.com/dangnhatphi001-vibe-AI/AutoClickOnWayland/releases)

## Giấy phép

MIT — xem file [LICENSE](LICENSE).
