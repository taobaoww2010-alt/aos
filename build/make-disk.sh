#!/bin/bash
# 把 AOS 镜像转换成可启动磁盘镜像（qcow2 / raw / iso）
#
# 需要 rootful podman：bootc-image-builder 要读取容器存储并运行目标镜像，
# Docker 的嵌套 cgroup 环境跑不通。
#
# 用法（在构建服务器上运行）：
#   sudo ./build/make-disk.sh
#   sudo TYPE=raw ROOTFS=btrfs IMAGE=127.0.0.1:5000/aos/os:latest ./build/make-disk.sh

set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
TYPE=${TYPE:-qcow2}
ROOTFS=${ROOTFS:-xfs}
IMAGE=${IMAGE:-127.0.0.1:5000/aos/os:latest}
OUT=${OUT:-$ROOT/build/output}
ENGINE=${ENGINE:-podman}

if [[ $EUID -ne 0 ]]; then
  echo "请用 root 运行：sudo $0" >&2
  exit 1
fi

mkdir -p "$OUT"

# 本地已导入的镜像不必再拉
if "$ENGINE" image exists "$IMAGE"; then
  echo "使用本地镜像 $IMAGE"
else
  "$ENGINE" pull --tls-verify=false "$IMAGE"
fi

"$ENGINE" run --rm --privileged --network host \
  -v /var/lib/containers/storage:/var/lib/containers/storage \
  -v "$OUT:/output" \
  quay.io/centos-bootc/bootc-image-builder:latest \
  build \
  --type "$TYPE" \
  --rootfs "$ROOTFS" \
  --output /output \
  "$IMAGE"

echo "disk image written to $OUT"
