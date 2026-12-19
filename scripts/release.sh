#!/usr/bin/env bash
# Gitea Release 发布脚本：读取项目根目录 .env 中的令牌，完成 tag → Release → 附件上传。
# 令牌只从 .env 读取，不会回显、不会写入任何输出。
#
# 用法:
#   scripts/release.sh <tag>                                  # 自动标题与发布说明（自上个 tag 以来的提交），无附件
#   scripts/release.sh <tag> "<标题>" <说明.md> <附件1> [...]  # 全自定义
#   scripts/release.sh <tag> "<标题>" - <附件1> [...]         # 自动发布说明 + 自定义附件
# 附件直接传原始文件（如 GitLite.exe、GitLite-x86_64.AppImage），不要打压缩包。
# 例: scripts/release.sh v2.0.0 "GitLite v2.0.0" - target/release/gitlite.exe GitLite-x86_64.AppImage
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ENV_FILE="$ROOT/.env"

if [[ ! -f "$ENV_FILE" ]]; then
  echo "✗ 找不到 $ENV_FILE" >&2
  echo "  请在该文件里配置: GITEA_TOKEN / GITEA_API / GITEA_REPO / GITEA_REMOTE" >&2
  exit 1
fi
# shellcheck disable=SC1090
set -a; source "$ENV_FILE"; set +a
: "${GITEA_TOKEN:?缺少 GITEA_TOKEN}"
: "${GITEA_API:?缺少 GITEA_API}"
: "${GITEA_REPO:?缺少 GITEA_REPO}"
REMOTE="${GITEA_REMOTE:-gitea}"

if [[ $# -lt 1 ]]; then
  echo "用法: scripts/release.sh <tag> [标题] [说明文件|-] [附件...]" >&2
  exit 1
fi

TAG="$1"; shift
TITLE="${1:-}"; [[ $# -gt 0 ]] && shift
NOTES_FILE="${1:-}"; [[ $# -gt 0 ]] && shift

AUTH="Authorization: token $GITEA_TOKEN"

# ---------- 0. 门禁：干净工作区 + 测试 + clippy + 版本/tag 一致 ----------
# 目的是堵住「红灯照推」和「旧 tag 挂新产物」（复审 W-P3/W-P4、P1-4）。
if command -v pwsh >/dev/null 2>&1; then
  pwsh -NoProfile -File "$ROOT/scripts/gate.ps1" || { echo "✗ 门禁未通过，已中止发布" >&2; exit 1; }
else
  echo "==> 未找到 pwsh，退化为 bash 门禁"
  [[ -z "$(git status --porcelain)" ]] || { echo "✗ 工作区有未提交改动" >&2; exit 1; }
  ( cd "$ROOT" && cargo test --quiet ) || { echo "✗ cargo test 未通过" >&2; exit 1; }
  ( cd "$ROOT" && cargo clippy --release --quiet -- -D warnings ) || { echo "✗ clippy 有警告" >&2; exit 1; }
fi

# tag 已存在时必须指向 HEAD：否则新产物会挂到旧提交上，产物不可追溯
if git rev-parse -q --verify "refs/tags/$TAG" >/dev/null; then
  if [[ "$(git rev-parse HEAD)" != "$(git rev-list -n1 "$TAG")" ]]; then
    echo "✗ $TAG 已存在且不指向 HEAD；请打新 tag（禁止旧 tag 挂新二进制）" >&2
    exit 1
  fi
fi

# ---------- 1. tag：本地不存在则在 HEAD 打 tag，并推送到远程 ----------
if ! git rev-parse -q --verify "refs/tags/$TAG" >/dev/null; then
  git tag -a "$TAG" -m "Release $TAG"
  echo "==> 已打 tag $TAG"
fi
git push "$REMOTE" "refs/tags/$TAG" >/dev/null 2>&1 || true
# 推 tag 失败时不能当作没事（否则后面建 Release 会报 "Release is has no Tag"）：复核远程是否真有这个 tag
if ! git ls-remote --tags "$REMOTE" "refs/tags/$TAG" | grep -q "refs/tags/$TAG$"; then
  echo "✗ 远程没有 tag $TAG，推送 tag 失败（检查远程权限/网络）" >&2
  exit 1
fi

# ---------- 2. 发布说明：自定义文件，或自上个 tag 以来的提交自动生成 ----------
if [[ -n "$NOTES_FILE" && "$NOTES_FILE" != "-" ]]; then
  NOTES=$(tr -d '\r' < "$NOTES_FILE")
else
  PREV=$(git describe --tags --abbrev=0 "$TAG^" 2>/dev/null || true)
  if [[ -n "$PREV" ]]; then
    NOTES=$(git log --pretty=format:"- %s (%h)" "$PREV..$TAG")
  else
    NOTES=$(git log --pretty=format:"- %s (%h)" -n 20)
  fi
fi

# ---------- 3. 建 Release（已存在则复用） ----------
# 注意：Gitea 在「tag 上已有 Release」时 POST 会失败且报 "Release is has no Tag"（误导性文案），
# 所以必须先查后建；且所有解析管道的失败都要兜住，否则 set -e/pipefail 会把回退分支直接掐死。
json_escape() { sed -e 's/\\/\\\\/g' -e 's/"/\\"/g' -e 's/\r$//' | awk '{printf "%s\\n", $0}' | sed -e 's/\\n$//'; }
TITLE_ESC=$(printf '%s' "${TITLE:-$TAG}" | json_escape)
BODY_ESC=$(printf '%s' "$NOTES" | json_escape)

extract_id() { printf '%s' "$1" | grep -o '"id":[0-9]*' | head -1 | cut -d: -f2 || true; }

REL_ID=""
EXISTING_REL=$(curl -s -m 20 "$GITEA_API/repos/$GITEA_REPO/releases/tags/$TAG" -H "$AUTH" || true)
if [[ "$EXISTING_REL" == *'"id":'* ]]; then
  REL_ID=$(extract_id "$EXISTING_REL")
  echo "==> 该 tag 已有 Release，复用 (id=$REL_ID)，仅更新说明与附件"
  # 说明/标题变了就同步，避免「发布说明还停在上一次」
  TMP_UPD="$(mktemp)"
  cat > "$TMP_UPD" <<EOF
{"tag_name":"$TAG","name":"$TITLE_ESC","body":"$BODY_ESC"}
EOF
  curl -s -m 20 -X PATCH "$GITEA_API/repos/$GITEA_REPO/releases/$REL_ID" -H "$AUTH" -H "Content-Type: application/json" -d @"$TMP_UPD" >/dev/null || true
  rm -f "$TMP_UPD"
else
  TMP_JSON="$(mktemp)"
  trap 'rm -f "$TMP_JSON"' EXIT
  cat > "$TMP_JSON" <<EOF
{"tag_name":"$TAG","name":"$TITLE_ESC","body":"$BODY_ESC","draft":false,"prerelease":false}
EOF
  RESP=$(curl -s -m 20 -X POST "$GITEA_API/repos/$GITEA_REPO/releases" -H "$AUTH" -H "Content-Type: application/json" -d @"$TMP_JSON" || true)
  REL_ID=$(extract_id "$RESP")
  if [[ -z "${REL_ID:-}" ]]; then
    echo "✗ 创建 Release 失败（令牌失效时请更新 .env）:" >&2
    printf '%s\n' "$RESP" | head -c 300 >&2
    exit 1
  fi
fi
echo "==> Release 就绪 (id=$REL_ID)"

# ---------- 4. 上传附件（同名先删后传，保证幂等） ----------
if [[ $# -gt 0 ]]; then
  EXISTING=$(curl -s -m 20 "$GITEA_API/repos/$GITEA_REPO/releases/$REL_ID/assets" -H "$AUTH")
  for f in "$@"; do
    if [[ ! -f "$f" ]]; then
      echo "✗ 附件不存在: $f" >&2; exit 1
    fi
    NAME=$(basename "$f")
    OLD_ID=$(printf '%s' "$EXISTING" | grep -o "{[^{}]*\"name\":\"$NAME\"[^{}]*}" | grep -o '"id":[0-9]*' | head -1 | cut -d: -f2 || true)
    if [[ -n "$OLD_ID" ]]; then
      curl -s -m 20 -X DELETE "$GITEA_API/repos/$GITEA_REPO/releases/$REL_ID/assets/$OLD_ID" -H "$AUTH" >/dev/null
      echo "==> 已替换同名附件 $NAME"
    fi
    UP=$(curl -s -m 300 -X POST "$GITEA_API/repos/$GITEA_REPO/releases/$REL_ID/assets?name=$NAME" -H "$AUTH" -F "attachment=@$f")
    URL=$(printf '%s' "$UP" | grep -o '"browser_download_url":"[^"]*"' | head -1 | cut -d'"' -f4)
    if [[ -n "$URL" ]]; then
      echo "==> 附件 $NAME → $URL"
    else
      echo "✗ 附件 $NAME 上传失败:" >&2
      printf '%s\n' "$UP" | head -c 300 >&2
      exit 1
    fi
  done
fi

BASE=$(printf '%s' "$GITEA_API" | sed -E 's#^https?://[^/]+##; s#/api/v1/?$##')
HOST=$(printf '%s' "$GITEA_API" | sed -E 's#^(https?://[^/]+)/.*#\1#')
echo "✓ 完成: $HOST/$GITEA_REPO/releases/tag/$TAG"
