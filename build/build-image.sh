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

# 固定版本的 OpenCode 引擎；有缓存时只做存在性复用
if [[ ${SKIP_OPENCODE_FETCH:-0} != 1 ]]; then
  "$ROOT/build/fetch-opencode.sh"
fi

# 默认先把 Shell 二进制构建好；只想复用已有产物时设 SKIP_SHELL_BUILD=1
if [[ ${SKIP_SHELL_BUILD:-0} != 1 ]]; then
  "$ROOT/build/build-shell.sh"
elif [[ -x build/shell/aos-comp ]] \
  && [[ -n $(find compositor/crates -newer build/shell/aos-comp -name '*.rs' -print -quit) ]]; then
  # 防呆：复用的产物比源码旧时，镜像会静默装进旧二进制（verify-image.sh 查不出）
  echo "警告：build/shell 早于源码，先跑 build/build-shell.sh 再打包" >&2
fi

pull_args=(--pull-never)
if [[ $PULL == 1 ]]; then
  pull_args=(--pull-always)
fi

# 额外构建参数，如走本地镜像源避免 CDN 限速：
#   BUILD_ARGS="--build-arg MISE_URL=http://127.0.0.1:8100/mise-v2026.11.9-linux-x64.tar.xz"
extra_args=()
if [[ -n ${BUILD_ARGS:-} ]]; then
  read -r -a extra_args <<<"$BUILD_ARGS"
fi

"$engine" build \
  "${pull_args[@]}" \
  "${engine_args[@]}" \
  "${extra_args[@]}" \
  --build-arg "AOS_VERSION=$VERSION" \
  --build-arg "AOS_CHANNEL=$CHANNEL" \
  -f os/Containerfile \
  -t "$IMAGE:$TAG" \
  -t "$IMAGE:latest" \
  .

echo "built $IMAGE:$TAG (AOS $VERSION, $CHANNEL)"
