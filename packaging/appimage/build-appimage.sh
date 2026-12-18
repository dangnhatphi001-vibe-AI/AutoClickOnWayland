#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/../.." && pwd)"
APP_NAME="autoclick-on-wayland"
VERSION="0.1.0"
ARCH="x86_64"
BIN_PATH="${ROOT_DIR}/target/release/${APP_NAME}"
APPDIR="${ROOT_DIR}/dist/AppDir"
TOOLS_DIR="${ROOT_DIR}/dist/.tools"
OUT_APPIMAGE="${ROOT_DIR}/dist/AutoClickOnWayland-${VERSION}-${ARCH}.AppImage"

REBUILD=0
for arg in "$@"; do
  if [[ "$arg" == "--rebuild" ]]; then
    REBUILD=1
  fi
done

if [[ "$REBUILD" -eq 1 || ! -x "$BIN_PATH" ]]; then
  echo "[appimage] Building release binary..."
  (cd "$ROOT_DIR" && cargo build --release)
fi

rm -rf "$APPDIR"
mkdir -p \
  "${APPDIR}/usr/bin" \
  "${APPDIR}/usr/share/applications" \
  "${APPDIR}/usr/share/icons/hicolor/scalable/apps"

install -m 0755 "$BIN_PATH" "${APPDIR}/usr/bin/${APP_NAME}"
install -m 0644 "${ROOT_DIR}/assets/io.github.phishadow.AutoClickOnWayland.desktop" \
  "${APPDIR}/usr/share/applications/io.github.phishadow.AutoClickOnWayland.desktop"
install -m 0644 "${ROOT_DIR}/assets/io.github.phishadow.AutoClickOnWayland.svg" \
  "${APPDIR}/usr/share/icons/hicolor/scalable/apps/io.github.phishadow.AutoClickOnWayland.svg"

cp "${ROOT_DIR}/assets/io.github.phishadow.AutoClickOnWayland.desktop" \
  "${APPDIR}/io.github.phishadow.AutoClickOnWayland.desktop"
cp "${ROOT_DIR}/assets/io.github.phishadow.AutoClickOnWayland.svg" \
  "${APPDIR}/io.github.phishadow.AutoClickOnWayland.svg"
cp "${ROOT_DIR}/assets/io.github.phishadow.AutoClickOnWayland.svg" \
  "${APPDIR}/.DirIcon"

cat > "${APPDIR}/AppRun" <<'EOF'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
export XDG_DATA_DIRS="${HERE}/usr/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
exec "${HERE}/usr/bin/autoclick-on-wayland" "$@"
EOF
chmod 0755 "${APPDIR}/AppRun"

TOOL_BIN="${APPIMAGETOOL:-}"
if [[ -z "$TOOL_BIN" ]]; then
  if command -v appimagetool >/dev/null 2>&1; then
    TOOL_BIN="$(command -v appimagetool)"
  else
    mkdir -p "$TOOLS_DIR"
    TOOL_BIN="${TOOLS_DIR}/appimagetool-${ARCH}.AppImage"
    if [[ ! -x "$TOOL_BIN" ]]; then
      echo "[appimage] Downloading appimagetool..."
      curl -fL --retry 2 \
        "https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-${ARCH}.AppImage" \
        -o "$TOOL_BIN"
      chmod 0755 "$TOOL_BIN"
    fi
  fi
fi

mkdir -p "${ROOT_DIR}/dist"
if ARCH="$ARCH" "$TOOL_BIN" --appimage-extract-and-run "$APPDIR" "$OUT_APPIMAGE" 2>/dev/null; then
  :
else
  ARCH="$ARCH" "$TOOL_BIN" "$APPDIR" "$OUT_APPIMAGE"
fi
chmod 0755 "$OUT_APPIMAGE"
echo "[appimage] Created: ${OUT_APPIMAGE}"
