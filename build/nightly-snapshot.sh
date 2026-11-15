#!/bin/bash
# 滚动快照：构建当天镜像，推送到自建 registry，并记录摘要
#
# 用法（在构建服务器上运行）：
#   ./build/nightly-snapshot.sh
#   REGISTRY=127.0.0.1:5000 REPO=aos/os ./build/nightly-snapshot.sh

set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
REGISTRY=${REGISTRY:-127.0.0.1:5000}
REPO=${REPO:-aos/os}
TAG=${TAG:-nightly-$(date +%Y%m%d)}
ENGINE=${ENGINE:-docker}

IMAGE="$REGISTRY/$REPO" TAG="$TAG" ENGINE="$ENGINE" "$ROOT/build/build-image.sh"

"$ENGINE" push "$REGISTRY/$REPO:$TAG"
"$ENGINE" push "$REGISTRY/$REPO:latest"

mkdir -p "$ROOT/build/snapshots"
digest=$("$ENGINE" inspect --format '{{index .RepoDigests 0}}' "$REGISTRY/$REPO:$TAG")
printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$digest" >> "$ROOT/build/snapshots/manifest.txt"

echo "snapshot pushed: $digest"
