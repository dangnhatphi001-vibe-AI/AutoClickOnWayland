#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/../.." && pwd)"
APP_NAME="autoclick-on-wayland"
VERSION="0.1.0"
ARCH="$(dpkg --print-architecture)"
BIN_PATH="${ROOT_DIR}/target/release/${APP_NAME}"
DEB_ROOT="${ROOT_DIR}/dist/deb-root"
OUT_DEB="${ROOT_DIR}/dist/${APP_NAME}_${VERSION}_${ARCH}.deb"

REBUILD=0
for arg in "$@"; do
  if [[ "$arg" == "--rebuild" ]]; then
    REBUILD=1
  fi
done

if [[ "$REBUILD" -eq 1 || ! -x "$BIN_PATH" ]]; then
  echo "[deb] Building release binary..."
  (cd "$ROOT_DIR" && cargo build --release)
fi

rm -rf "$DEB_ROOT"
mkdir -p \
  "${DEB_ROOT}/DEBIAN" \
  "${DEB_ROOT}/usr/bin" \
  "${DEB_ROOT}/usr/share/applications" \
  "${DEB_ROOT}/usr/share/icons/hicolor/scalable/apps" \
  "${DEB_ROOT}/usr/lib/udev/rules.d"

install -m 0755 "$BIN_PATH" "${DEB_ROOT}/usr/bin/${APP_NAME}"
install -m 0644 "${ROOT_DIR}/assets/io.github.phishadow.AutoClickOnWayland.desktop" \
  "${DEB_ROOT}/usr/share/applications/io.github.phishadow.AutoClickOnWayland.desktop"
install -m 0644 "${ROOT_DIR}/assets/io.github.phishadow.AutoClickOnWayland.svg" \
  "${DEB_ROOT}/usr/share/icons/hicolor/scalable/apps/io.github.phishadow.AutoClickOnWayland.svg"
install -m 0644 "${ROOT_DIR}/assets/99-autoclick-on-wayland.rules" \
  "${DEB_ROOT}/usr/lib/udev/rules.d/99-autoclick-on-wayland.rules"

INSTALLED_SIZE="$(du -sk "${DEB_ROOT}/usr" | awk '{print $1}')"

cat > "${DEB_ROOT}/DEBIAN/control" <<EOF
Package: ${APP_NAME}
Version: ${VERSION}
Section: utils
Priority: optional
Architecture: ${ARCH}
Installed-Size: ${INSTALLED_SIZE}
Maintainer: PhiShadow <phishadow@users.noreply.github.com>
Depends: libgtk-4-1, libadwaita-1-0, udev
Description: Auto click và macro cho GNOME Wayland (Rust + GTK4/libadwaita)
 Ứng dụng một binary duy nhất sử dụng /dev/uinput (virtual mouse ABS_X/ABS_Y)
 và đọc phím/chuột thật thụ động qua evdev (không grab). Hỗ trợ Auto Click,
 Macro kéo thả, Kết hợp, overlay trong suốt toàn màn hình và lưu JSON.
EOF

cat > "${DEB_ROOT}/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e

if command -v modprobe >/dev/null 2>&1; then
  modprobe uinput || true
fi

if command -v udevadm >/dev/null 2>&1; then
  udevadm control --reload-rules || true
  udevadm trigger --name-match=uinput || true
fi

echo ""
echo "AutoClickOnWayland đã cài đặt."
echo "Để đọc phím tắt và chuột thật qua evdev (/dev/input/event*), hãy đảm bảo user thuộc nhóm 'input':"
echo "  sudo usermod -aG input \$USER"
echo "(Đăng xuất và đăng nhập lại nếu vừa thêm nhóm.)"
EOF
chmod 0755 "${DEB_ROOT}/DEBIAN/postinst"

mkdir -p "${ROOT_DIR}/dist"
dpkg-deb --build --root-owner-group "$DEB_ROOT" "$OUT_DEB"
echo "[deb] Created: ${OUT_DEB}"
