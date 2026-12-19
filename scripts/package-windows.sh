#!/usr/bin/env bash
# 交叉编译 Windows 便携包（在 Linux / macOS 上执行）
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DIST="$ROOT/dist"
TARGET=x86_64-pc-windows-gnu
OUT="$DIST/GitLite-Windows-x64"

echo "==> 编译 (target $TARGET)"
rustup target add "$TARGET" >/dev/null 2>&1 || true
cargo build --release --target "$TARGET" --manifest-path "$ROOT/Cargo.toml"

rm -rf "$OUT"
mkdir -p "$OUT"
cp "$ROOT/target/$TARGET/release/gitlite.exe" "$OUT/GitLite.exe"
cp "$ROOT/docs/使用说明-Windows.txt" "$OUT/使用说明.txt"

echo "==> 压缩"
cd "$DIST"
rm -f GitLite-Windows-x64.zip
zip -9 -r GitLite-Windows-x64.zip GitLite-Windows-x64 >/dev/null
echo "完成: $DIST/GitLite-Windows-x64.zip"
ls -lh "$DIST/GitLite-Windows-x64.zip"
