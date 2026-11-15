#!/bin/bash
# 构建 AOS 系统镜像
#
# 用法：
#   ./build/build-image.sh
#   IMAGE=127.0.0.1:5000/aos/os TAG=nightly-20261115 ./build/build-image.sh

set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
IMAGE=${IMAGE:-aos-os}
TAG=${TAG:-nightly-$(date +%Y%m%d)}
CHANNEL=${CHANNEL:-rolling}
VERSION=$(<"$ROOT/VERSION")

if [[ -n ${ENGINE:-} ]]; then
  engine=$ENGINE
elif command -v docker >/dev/null; then
  engine=docker
elif command -v podman >/dev/null; then
  engine=podman
else
  echo "需要 docker 或 podman" >&2
  exit 1
fi

cd "$ROOT"

"$engine" build \
  --pull=always \
  --build-arg "AOS_VERSION=$VERSION" \
  --build-arg "AOS_CHANNEL=$CHANNEL" \
  -f os/Containerfile \
  -t "$IMAGE:$TAG" \
  -t "$IMAGE:latest" \
  .

echo "built $IMAGE:$TAG (AOS $VERSION, $CHANNEL)"
