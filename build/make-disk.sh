#!/bin/bash
# 把 AOS 镜像转换成可启动磁盘镜像（qcow2 / raw / iso）
#
# 用法（在构建服务器上运行）：
#   ./build/make-disk.sh
#   TYPE=raw IMAGE=127.0.0.1:5000/aos/os:latest ./build/make-disk.sh

set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
TYPE=${TYPE:-qcow2}
IMAGE=${IMAGE:-127.0.0.1:5000/aos/os:latest}
OUT=${OUT:-$ROOT/build/output}
ENGINE=${ENGINE:-docker}

mkdir -p "$OUT"

"$ENGINE" run --rm --privileged --network host \
  -v "$OUT:/output" \
  quay.io/centos-bootc/bootc-image-builder:latest \
  --type "$TYPE" \
  --tls-verify=false \
  "$IMAGE"

echo "disk image written to $OUT"
