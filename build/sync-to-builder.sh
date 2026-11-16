#!/bin/bash
# 把本仓库同步到构建服务器
#
# 用法：./build/sync-to-builder.sh
#      REMOTE=<builder-user>@<builder-host> DEST=aos ./build/sync-to-builder.sh

set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
REMOTE=${REMOTE:-<builder-user>@<builder-host>}
DEST=${DEST:-aos}

rsync -az --delete \
  --exclude '.git/' \
  --exclude 'reference/' \
  --exclude 'build/output/' \
  --exclude 'build/snapshots/' \
  --exclude 'build/shell/' \
  --exclude 'compositor/target/' \
  --exclude '.DS_Store' \
  "$ROOT/" "$REMOTE:$DEST/"

echo "synced to $REMOTE:$DEST"
