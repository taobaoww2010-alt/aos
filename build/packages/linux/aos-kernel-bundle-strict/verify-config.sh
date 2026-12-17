#!/bin/sh
# 断言内核配置的关键项真的生效；任何一项不满足即非零退出。
#
# 用法：
#   verify-config.sh <.config 路径>
#   verify-config.sh --ikconfig <vmlinuz 路径>   # 需在源码树内执行，用 scripts/extract-ikconfig
#
# 断言项与 config.min 一一对应，覆盖 headless agent 的硬约束与"网络优先"基线。
set -eu

usage() {
    echo "用法: $0 <.config 路径>" >&2
    echo "      $0 --ikconfig <vmlinuz 路径>（在源码树内执行）" >&2
    exit 2
}

if [ "$#" -eq 2 ] && [ "$1" = "--ikconfig" ]; then
    KERNEL=$2
    [ -f "$KERNEL" ] || { echo "内核镜像不存在: $KERNEL" >&2; exit 1; }
    [ -x scripts/extract-ikconfig ] || {
        echo "未找到 scripts/extract-ikconfig，请在源码树根目录执行" >&2
        exit 1
    }
    CFG=$(mktemp)
    trap 'rm -f "$CFG"' EXIT
    scripts/extract-ikconfig "$KERNEL" >"$CFG"
elif [ "$#" -eq 1 ]; then
    CFG=$1
    if [ -d "$CFG" ]; then
        CFG="$CFG/.config"
    fi
    [ -f "$CFG" ] || { echo "配置文件不存在: $CFG" >&2; exit 1; }
else
    usage
fi

fail=0

# 断言 CONFIG 的值精确等于期望
expect() {
    name=$1
    want=$2
    got=$(grep -E "^${name}=" "$CFG" | tail -n 1 | cut -d= -f2- || true)
    if [ "$got" = "$want" ]; then
        printf 'ok    %s=%s\n' "$name" "$want"
    else
        printf 'FAIL  %s 期望 %s，实际 %s\n' "$name" "$want" "${got:-<未设置>}"
        fail=1
    fi
}

# 断言 CONFIG 未被设置（既无 =y/m，也无 = 值）
expect_unset() {
    name=$1
    if grep -qE "^${name}=" "$CFG"; then
        printf 'FAIL  %s 不应被设置，实际 %s\n' "$name" "$(grep -E "^${name}=" "$CFG" | tail -n 1)"
        fail=1
    else
        printf 'ok    %s 未设置\n' "$name"
    fi
}

# 断言 CONFIG 有值（y 或 m 均可）
expect_any() {
    name=$1
    got=$(grep -E "^${name}=" "$CFG" | tail -n 1 | cut -d= -f2- || true)
    if [ -n "$got" ]; then
        printf 'ok    %s=%s\n' "$name" "$got"
    else
        printf 'FAIL  %s 未设置（期望 y 或 m）\n' "$name"
        fail=1
    fi
}

# --- headless agent 硬约束 ---
expect CONFIG_UNIX y
expect CONFIG_EXTRA_FIRMWARE '""'
expect CONFIG_MODULES y

# --- BPF 内核基础设施（P8-T1；用户态 bpf-framework/EDK2 前置见决策记录，不算 PASS）---
expect CONFIG_BPF_SYSCALL y
expect CONFIG_CGROUP_BPF y
expect_unset CONFIG_BPF_JIT
expect CONFIG_BPF_UNPRIV_DEFAULT_OFF y

# --- 网络优先：最小栈内建，无线驱动可热插拔 ---
expect CONFIG_NET y
expect CONFIG_INET y
expect CONFIG_PACKET y
expect CONFIG_NETDEVICES y
expect CONFIG_WIRELESS y
expect CONFIG_CFG80211 y
expect CONFIG_MAC80211 m
expect CONFIG_RFKILL y
expect CONFIG_FW_LOADER y
expect CONFIG_IWLWIFI m
expect CONFIG_IWLMVM m
expect_unset CONFIG_IWLDVM
# 配置可自证：否则 scripts/extract-ikconfig 无法从 vmlinuz 反查
expect CONFIG_IKCONFIG y
expect CONFIG_IKCONFIG_PROC y

# --- DRM/i915 可选模块层；xe 必须关闭（8086:46aa 争用）---
expect CONFIG_DRM m
expect CONFIG_DRM_I915 m
expect_unset CONFIG_DRM_XE

# --- VM 可启动性 ---
expect CONFIG_VIRTIO y
expect CONFIG_VIRTIO_PCI y
expect CONFIG_VIRTIO_BLK y
expect CONFIG_VIRTIO_NET y
expect CONFIG_EXT4_FS y

# --- 启动介质 + 基本挂载 ---
# 真机 ostree/composefs 根必须靠 initramfs 搭建，故 INITRD 必须开启。
expect CONFIG_BLK_DEV_INITRD y
# 真机 MateBook E：NVMe 盘 + btrfs 根，须内建以免挂根前模块缺失。
expect CONFIG_BLK_DEV_NVME y
expect CONFIG_BTRFS_FS y
# 真机根是 composefs = overlayfs + EROFS + fs-verity（metacopy 校验）。
expect CONFIG_OVERLAY_FS y
expect CONFIG_OVERLAY_FS_REDIRECT_DIR y
expect CONFIG_OVERLAY_FS_METACOPY y
expect CONFIG_FS_VERITY y
expect CONFIG_EROFS_FS y
expect CONFIG_DEVTMPFS y
expect CONFIG_DEVTMPFS_MOUNT y
expect CONFIG_TMPFS y

if [ "$fail" -ne 0 ]; then
    echo "配置断言失败" >&2
    exit 1
fi

echo "配置断言全部通过"
