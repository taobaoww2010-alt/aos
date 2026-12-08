#!/bin/bash
# 构建 AOS Shell 二进制，并放进镜像构建上下文
#
# 产物目录：build/shell/，由 os/Containerfile 复制到 /usr/libexec/aos。
# 用法：
#   ./build/build-shell.sh
#   PROFILE=debug ./build/build-shell.sh

set -euo pipefail

# 非交互式 SSH / systemd 调用时不会加载 ~/.cargo/env，手动补 PATH
if ! command -v cargo >/dev/null && [[ -f $HOME/.cargo/env ]]; then
  # shellcheck disable=SC1091
  . "$HOME/.cargo/env"
fi

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
PROFILE=${PROFILE:-release}
OUT=${OUT:-$ROOT/build/shell}

# 镜像里需要的可执行文件（与各 systemd 单元、launch.rs 的约定一致）
BINARIES=(
  aos-comp
  aos-shell-bar
  aos-starmap
  aos-voiced
  aos-hud
  aos-launcher
  aos-notifyd
  aos-lock
  aos-agent-panel
  aos-agent-console
  aos-capsule
  aos-idle
  aos-capture
  aos-clipboard
  aos-control
  aos-glance
  aos-menu
  aos-theme
  aos-welcome
  aos-agentd
  aos-agent-chat
  aos-crash
  aos-skills
  aos-update
  aos-security
  aos-show
)

if [[ $PROFILE == release ]]; then
  cargo_args=(--release)
else
  cargo_args=()
fi

echo "构建 Shell（${PROFILE}）..."
(cd "$ROOT/compositor" && cargo build --workspace "${cargo_args[@]}")

rm -rf "$OUT"
mkdir -p "$OUT"
for bin in "${BINARIES[@]}"; do
  install -m 0755 "$ROOT/compositor/target/$PROFILE/$bin" "$OUT/$bin"
done

echo "已输出到 $OUT："
ls -1 "$OUT"
