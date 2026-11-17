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
# 离线构建机没有外网时设 PULL=0，复用本地基础镜像
PULL=${PULL:-1}

# 优先 podman：bootc-image-builder 只读 podman 的容器存储
if [[ -n ${ENGINE:-} ]]; then
  engine=$ENGINE
elif command -v podman >/dev/null; then
  engine=podman
elif command -v docker >/dev/null; then
  engine=docker
else
  echo "需要 docker 或 podman" >&2
  exit 1
fi

engine_args=()
if [[ $engine == podman ]]; then
  # Ubuntu 22.04 的 podman 3.4 rootless 无法为 /etc/resolv.conf 建挂载点，
  # 且 OCI 格式会忽略 SHELL 指令；chroot 隔离 + docker 格式可绕开两者。
  engine_args+=(--isolation chroot --format docker)
fi

cd "$ROOT"

# 默认先把 Shell 二进制构建好；只想复用已有产物时设 SKIP_SHELL_BUILD=1
if [[ ${SKIP_SHELL_BUILD:-0} != 1 ]]; then
  "$ROOT/build/build-shell.sh"
fi

pull_args=()
if [[ $PULL == 1 ]]; then
  pull_args+=(--pull)
fi

"$engine" build \
  "${pull_args[@]}" \
  "${engine_args[@]}" \
  --build-arg "AOS_VERSION=$VERSION" \
  --build-arg "AOS_CHANNEL=$CHANNEL" \
  -f os/Containerfile \
  -t "$IMAGE:$TAG" \
  -t "$IMAGE:latest" \
  .

echo "built $IMAGE:$TAG (AOS $VERSION, $CHANNEL)"
