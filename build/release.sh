#!/bin/bash
# 生成 AOS 发布产物：镜像 + 安装 ISO + 校验和
#
# 用法（在构建服务器上运行，需要 sudo 构建 ISO）：
#   ./build/release.sh
#   TAG=0.1-rc1 ./build/release.sh
#   WITH_QCOW2=1 ./build/release.sh

set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
VERSION=$(<"$ROOT/VERSION")
REGISTRY=${REGISTRY:-127.0.0.1:5000}
REPO=${REPO:-aos/os}
TAG=${TAG:-0.1-$(date +%Y%m%d)}
ENGINE=${ENGINE:-podman}
OUT=${OUT:-$ROOT/build/output/release}
WITH_QCOW2=${WITH_QCOW2:-0}

IMAGE="$REGISTRY/$REPO:$TAG"
mkdir -p "$OUT"

echo "== 1/4 构建并推送 $IMAGE =="
IMAGE="$REGISTRY/$REPO" TAG="$TAG" ENGINE="$ENGINE" "$ROOT/build/build-image.sh"
"$ENGINE" push --tls-verify=false "$IMAGE"
"$ENGINE" push --tls-verify=false "$REGISTRY/$REPO:latest"

echo "== 2/4 构建安装 ISO =="
sudo IMAGE="$IMAGE" ENGINE="$ENGINE" OUT="$OUT/iso" "$ROOT/build/build-iso.sh"

if [[ $WITH_QCOW2 == 1 ]]; then
  echo "== 附加：构建 qcow2 =="
  sudo TYPE=qcow2 IMAGE="$IMAGE" ENGINE="$ENGINE" OUT="$OUT/vm" "$ROOT/build/make-disk.sh"
fi

echo "== 3/4 归还产物权限 =="
sudo chown -R "$(id -u):$(id -g)" "$OUT"

echo "== 4/4 生成校验和 =="
(
  cd "$OUT"
  find . -type f \( -name '*.iso' -o -name '*.qcow2' -o -name '*.raw' \) -print0 \
    | sort -z | xargs -0 sha256sum > SHA256SUMS
  {
    echo "AOS $VERSION"
    echo "tag: $TAG"
    echo "image: $IMAGE"
    echo "built: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
  } > RELEASE.txt
)

echo "发布目录：$OUT"
ls -lh "$OUT"
cat "$OUT/SHA256SUMS"
