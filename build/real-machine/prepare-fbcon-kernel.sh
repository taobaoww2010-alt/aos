#!/usr/bin/env bash
# 准备 AOS 严格链 fbcon 内核工作树（2026-12-21，方案 A）
# 目标：在真机部署内核 ac155380 的精确基线上，仅加 framebuffer console 三件套，
#       让严格链内核在真机有可见输出（解决"黑屏假死"）。
# 基线：aos-kernel-bundle-strict（config-6.18.67 sha 8b3176f4 + i915 DSI 补丁 7a20633b，GCC 15.2.0）
# 策略：复制 kernel-build 的干净 6.18.67 树 → reverse 旧补丁 → apply 部署补丁 →
#       用部署 config → 开 FB/FB_EFI/FRAMEBUFFER_CONSOLE → make olddefconfig 闭合依赖。
# 不碰原树、不碰部署产物；本脚本只准备源码树与 .config，不编译。
set -euo pipefail

SRC=/home/ubuntu/kernel-build/src/linux-6.18.67
W=/home/ubuntu/kernel-build/src/linux-6.18.67-fbcon
DEPLOY=/home/ubuntu/aos-kernel-bundle-strict
OLD_PATCH=/home/ubuntu/kernel-build/aos-i915-v6.18.diff
DEP_PATCH=$DEPLOY/i915-dsi-v6.18.patch
DEP_CONFIG=$DEPLOY/config-6.18.67

log(){ echo "[$(date +%H:%M:%S)] $*"; }
die(){ echo "PREP_FAIL: $*" >&2; exit 1; }

log "[1/6] 复制内核树到独立工作树（2.6G，可能需要几分钟）"
rm -rf "$W"
cp -a "$SRC" "$W"
[ -f "$W/Makefile" ] || die "copy 失败"
log "copy 完成"

log "[2/6] 回退 kernel-build 旧补丁（还原到干净 6.18.67）"
cd "$W"
patch -p1 -R < "$OLD_PATCH" >/tmp/fbcon-prep-reverse.log 2>&1 || die "reverse 旧补丁失败: $(tail -5 /tmp/fbcon-prep-reverse.log)"
echo "reverse OK: $(grep -c '^patching file' /tmp/fbcon-prep-reverse.log) files"

log "[3/6] 应用部署基线补丁（i915 DSI 7a20633b）"
patch -p1 < "$DEP_PATCH" >/tmp/fbcon-prep-apply.log 2>&1 || die "apply 部署补丁失败: $(tail -5 /tmp/fbcon-prep-apply.log)"
echo "apply OK: $(grep -c '^patching file' /tmp/fbcon-prep-apply.log) files"
ANC=$(grep -c 'huawei_drr_wxx' drivers/gpu/drm/i915/display/icl_dsi.c || true)
echo "huawei anchor count=$ANC (部署基线应为 11)"
[ "$ANC" -ge 1 ] || die "补丁 anchor 丢失"

log "[4/6] 用部署 config 覆盖 .config"
cp "$DEP_CONFIG" .config
CS=$(sha256sum .config | cut -d' ' -f1)
echo "config sha=$CS (期望 8b3176f493b535acb93f987b8428a947b2669e2fb985960185309480aa92c61e)"
[ "$CS" = "8b3176f493b535acb93f987b8428a947b2669e2fb985960185309480aa92c61e" ] || die "config 基线不符"

log "[5/6] 开启 framebuffer console 三件套（最小改动）"
# 用 scripts/config 开启；FB_EFI 依赖 FB=y && EFI=y，FRAMEBUFFER_CONSOLE 依赖 FB_CORE（FB=y 自动带）
scripts/config --enable FB
scripts/config --enable FB_EFI
scripts/config --enable FRAMEBUFFER_CONSOLE
# 字体与 VT 已在基线里，显式确认
scripts/config --enable FONT_8x16
scripts/config --enable VT_CONSOLE
# 关闭 simpledrm，避免与 efifb 抢 framebuffer（我们要 efifb 提供早期 console）
scripts/config --disable DRM_SIMPLEDRM
scripts/config --disable SYSFB_SIMPLEFB

log "[6/6] make olddefconfig 闭合依赖"
export CROSS_COMPILE=/glibc-lab/cross2/bin/x86_64-unknown-linux-gnu-
export KCFLAGS=-B/glibc-lab/cross2/bin/
make olddefconfig >/tmp/fbcon-prep-olddefconfig.log 2>&1 || die "olddefconfig 失败: $(tail -10 /tmp/fbcon-prep-olddefconfig.log)"

echo "=== 最终 fbcon 相关 config ==="
grep -E "^CONFIG_(FB|FB_CORE|FB_EFI|FB_IOMEM_HELPERS|FRAMEBUFFER_CONSOLE|VT_CONSOLE|FONT_8x16|DRM_SIMPLEDRM|SYSFB_SIMPLEFB|DRM_FBDEV_EMULATION|EFI)=" .config | sort
echo "=== 补丁 anchor 复核 ==="
grep -c 'huawei_drr_wxx' drivers/gpu/drm/i915/display/icl_dsi.c
echo "=== config sha (new) ==="
sha256sum .config
echo "PREP_OK: $W 已就绪，可编译"
