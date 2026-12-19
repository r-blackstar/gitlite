#!/usr/bin/env bash
# 构建 Linux AppImage
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DIST="$ROOT/dist"
APPDIR="$DIST/GitLite.AppDir"
APPIMAGETOOL="${APPIMAGETOOL:-appimagetool}"

BIN="${BIN:-$ROOT/target/release/gitlite}"
if [ -z "${SKIP_BUILD:-}" ]; then
  echo "==> 编译"
  cargo build --release --manifest-path "$ROOT/Cargo.toml"
fi

echo "==> 组装 AppDir"
rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/lib" "$APPDIR/usr/share/icons/hicolor/256x256/apps"
install -m755 "$BIN" "$APPDIR/usr/bin/gitlite"
cp "$ROOT/assets/gitlite.png" "$APPDIR/gitlite.png"
cp "$ROOT/assets/gitlite.png" "$APPDIR/.DirIcon"
cp "$ROOT/assets/gitlite.png" "$APPDIR/usr/share/icons/hicolor/256x256/apps/gitlite.png"

cat > "$APPDIR/gitlite.desktop" <<'DESK'
[Desktop Entry]
Type=Application
Name=GitLite
Name[zh_CN]=GitLite 轻 Git
Comment=The simplest Git client for beginners
Comment[zh_CN]=给第一次用 Git 的人准备的极简客户端
Exec=gitlite
Icon=gitlite
Categories=Development;RevisionControl;
Terminal=false
StartupWMClass=GitLite
DESK

cat > "$APPDIR/AppRun" <<'RUN'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
export LD_LIBRARY_PATH="$HERE/usr/lib:${LD_LIBRARY_PATH:-}"
exec "$HERE/usr/bin/gitlite" "$@"
RUN
chmod +x "$APPDIR/AppRun"

echo "==> 捆绑非系统库（libGL 等驱动相关库保持调用系统）"
ldd "$APPDIR/usr/bin/gitlite" | awk '{print $3}' | grep -E '^/' | while read -r lib; do
  base="$(basename "$lib")"
  case "$base" in
    libc.so*|libm.so*|libdl.so*|libpthread.so*|librt.so*|ld-linux*|libgcc_s.so*|libstdc++.so*) continue ;;
    libGL.so*|libEGL.so*|libGLX.so*|libgbm.so*|libdrm.so*|libGLdispatch*) continue ;;
  esac
  [ -f "$APPDIR/usr/lib/$base" ] || cp "$lib" "$APPDIR/usr/lib/" || true
done

echo "==> 打包"
EXTRA=()
if [ -n "${RUNTIME_FILE:-}" ]; then
  EXTRA+=("--runtime-file" "$RUNTIME_FILE")
fi
ARCH=x86_64 "$APPIMAGETOOL" --no-appstream "${EXTRA[@]}" "$APPDIR" "$DIST/GitLite-x86_64.AppImage"
chmod +x "$DIST/GitLite-x86_64.AppImage"
echo "完成: $DIST/GitLite-x86_64.AppImage"
