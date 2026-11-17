#!/bin/bash
# 把 AOS 镜像转换成可安装的 ISO（Anaconda 安装介质）
#
# ISO 走 bootc-image-builder 的 Anaconda 路线：
#   - 默认交互安装：语言、键盘、磁盘、LUKS、双系统、用户在向导里选择
#   - AUTOMATED=1 时注入 kickstart，用环境变量完成无人值守安装
#
# 需要 rootful podman（bootc-image-builder 要读取容器存储并运行目标镜像）。
#
# 用法（在构建服务器上运行）：
#   sudo ./build/build-iso.sh
#   sudo AUTOMATED=1 USER=amy PASSWORD='secret' LUKS='luks-pass' ./build/build-iso.sh
#   sudo IMAGE=127.0.0.1:5000/aos/os:nightly-20261117-m6 ROOTFS=xfs ./build/build-iso.sh

set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
IMAGE=${IMAGE:-127.0.0.1:5000/aos/os:latest}
ROOTFS=${ROOTFS:-xfs}
OUT=${OUT:-$ROOT/build/output/iso}
ENGINE=${ENGINE:-podman}
AUTOMATED=${AUTOMATED:-0}
# anaconda-iso：无人值守安装到首个磁盘；iso：传统交互式 Anaconda
ISO_TYPE=${ISO_TYPE:-anaconda-iso}
# 默认从 registry 刷新：本地 rootful 存储可能缓存旧镜像
PULL=${PULL:-1}

if [[ $EUID -ne 0 ]]; then
  echo "请用 root 运行：sudo $0" >&2
  exit 1
fi

mkdir -p "$OUT"

# 默认刷新镜像，避免 rootful 存储里的旧标签造成构建内容不一致
if [[ $PULL == 1 ]]; then
  "$ENGINE" pull --tls-verify=false "$IMAGE"
elif "$ENGINE" image exists "$IMAGE"; then
  echo "使用本地镜像 $IMAGE"
else
  "$ENGINE" pull --tls-verify=false "$IMAGE"
fi

mount_args=(-v /var/lib/containers/storage:/var/lib/containers/storage -v "$OUT:/output")
builder_args=(build --type "$ISO_TYPE" --rootfs "$ROOTFS" --output /output)

if [[ $AUTOMATED == 1 ]]; then
  : "${USER:?无人值守安装需要 USER}"
  : "${PASSWORD:?无人值守安装需要 PASSWORD}"
  LANG_CODE=${LANG_CODE:-en_US.UTF-8}
  KEYBOARD=${KEYBOARD:-us}
  TIMEZONE=${TIMEZONE:-Asia/Shanghai}
  LUKS=${LUKS:-}
  # 与镜像默认文件系统保持一致；Anaconda 的 autopart 走 LVM
  PART_TYPE=${PART_TYPE:-lvm}

  rendered=$(mktemp)
  trap 'rm -f "$rendered"' EXIT
  sed \
    -e "s|@LANG@|$LANG_CODE|g" \
    -e "s|@KEYBOARD@|$KEYBOARD|g" \
    -e "s|@TIMEZONE@|$TIMEZONE|g" \
    -e "s|@USER@|$USER|g" \
    -e "s|@PASSWORD@|$PASSWORD|g" \
    -e "s|@PART_TYPE@|$PART_TYPE|g" \
    "$ROOT/build/install/kickstart.toml.in" > "$rendered"

  if [[ -n $LUKS ]]; then
    sed -i "s|@ENCRYPTED@| --encrypted --passphrase=$LUKS|" "$rendered"
  else
    sed -i "s|@ENCRYPTED@||" "$rendered"
  fi

  mount_args+=(-v "$rendered:/config.toml:ro")
  builder_args+=(--config /config.toml)
  echo "无人值守安装：user=$USER lang=$LANG_CODE keyboard=$KEYBOARD luks=${LUKS:+on}"
else
  if [[ $ISO_TYPE == anaconda-iso ]]; then
    echo "无人值守安装到首个磁盘（anaconda-iso）；需要自定义用户/LUKS 时设 AUTOMATED=1"
  else
    echo "交互式安装（$ISO_TYPE）：语言/键盘/磁盘/LUKS/双系统由 Anaconda 向导处理"
  fi
fi

"$ENGINE" run --rm --privileged --network host \
  --security-opt label=type:unconfined_t \
  "${mount_args[@]}" \
  quay.io/centos-bootc/bootc-image-builder:latest \
  "${builder_args[@]}" \
  "$IMAGE"

echo "ISO 已写入 $OUT"
ls -lh "$OUT"
