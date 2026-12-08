#!/bin/bash
# 把本仓库同步到构建服务器
#
# 用法：REMOTE=user@builder-host DEST=aos ./build/sync-to-builder.sh
# 不设 REMOTE 会直接报错——构建机地址属于部署环境信息，不入库。

set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
REMOTE=${REMOTE:?请用 REMOTE=user@host 指定构建机}
DEST=${DEST:-aos}

rsync -az --delete \
  --exclude '.git/' \
  --include 'reference/' \
  --include 'reference/installer-v1/' \
  --include 'reference/installer-v1/**' \
  --exclude 'reference/**' \
  --exclude 'build/output/' \
  --exclude 'build/snapshots/' \
  --exclude 'build/shell/' \
  --exclude 'build/opencode/' \
  --exclude 'compositor/target/' \
  --exclude 'installer/target/' \
  --exclude 'dist/' \
  --exclude '.DS_Store' \
  "$ROOT/" "$REMOTE:$DEST/"

echo "synced to $REMOTE:$DEST"
