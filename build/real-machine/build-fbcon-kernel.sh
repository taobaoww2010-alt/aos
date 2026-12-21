#!/usr/bin/env bash
# 编译 AOS 严格链 fbcon 内核（2026-12-21，方案 A）
# 前置：prepare-fbcon-kernel.sh 已完成，工作树 .config 已开 FB/FB_EFI/FRAMEBUFFER_CONSOLE。
# 编译：严格链 cross2 GCC 15.2.0 + 华为 i915 DSI 补丁（基线 7a20633b）。
# 产物：独立目录 /home/ubuntu/aos-kernel-bundle-fbcon/，不覆盖部署内核 ac155380。
set -euo pipefail

W=/home/ubuntu/kernel-build/src/linux-6.18.67-fbcon
OUT=/home/ubuntu/aos-kernel-bundle-fbcon
log(){ echo "[$(date +%H:%M:%S)] $*"; }
die(){ echo "BUILD_FAIL: $*" >&2; exit 1; }

[ -f "$W/.config" ] || die "工作树未就绪（.config 缺失），先跑 prepare"
log "[1/5] 复核前置：fbcon config + 补丁锚点"
grep -qE '^CONFIG_FB=y' "$W/.config" || die "CONFIG_FB 未开"
grep -qE '^CONFIG_FRAMEBUFFER_CONSOLE=y' "$W/.config" || die "CONFIG_FRAMEBUFFER_CONSOLE 未开"
grep -qE '^CONFIG_FB_EFI=y' "$W/.config" || die "CONFIG_FB_EFI 未开"
ANC=$(grep -c 'huawei_drr_wxx' "$W/drivers/gpu/drm/i915/display/icl_dsi.c" || true)
echo "huawei anchor=$ANC (部署 BUILD-INFO 记 11；当前树 apply 后 grep 口径为 13，均属同一补丁 7a20633b)"
[ "$ANC" -ge 11 ] || die "补丁锚点丢失，实得 $ANC"

log "[2/5] 严格链编译 bzImage（make -j8，约 14 分钟）"
cd "$W"
export CROSS_COMPILE=/glibc-lab/cross2/bin/x86_64-unknown-linux-gnu-
export KCFLAGS=-B/glibc-lab/cross2/bin/
make -j8 bzImage > /tmp/fbcon-build.log 2>&1 || die "编译失败: $(tail -20 /tmp/fbcon-build.log)"
echo "编译完成，最后几行："; tail -5 /tmp/fbcon-build.log

log "[3/5] 归集产物到 $OUT"
mkdir -p "$OUT"
cp "$W/arch/x86/boot/bzImage" "$OUT/bzImage"
cp "$W/.config" "$OUT/config-6.18.67-fbcon"
cp "$W/System.map" "$OUT/System.map"

log "[4/5] 验证严格链与 fbcon 编入"
echo "--- bzImage sha ---"; sha256sum "$OUT/bzImage"
echo "--- .comment (应为 GCC 15.2.0) ---"; strings "$OUT/bzImage" | grep -m3 "GCC: (GNU)"
echo "--- fbcon/efifb symbols in System.map ---"; grep -iE "fbcon|efifb|fb_efi|framebuffer_console" "$OUT/System.map" | head -15
echo "--- kernel version ---"; strings "$OUT/bzImage" | grep -m1 "Linux version 6.18.67"

log "[5/5] 校验补丁锚点仍在新内核"
# 用补丁 reverse dry-run 验证新树仍带部署补丁
patch -p1 --dry-run -R < /home/ubuntu/aos-kernel-bundle-strict/i915-dsi-v6.18.patch >/tmp/fbcon-patch-check.log 2>&1 && echo "补丁仍在（reverse dry-run OK）" || die "补丁校验失败"

echo "BUILD_OK: $OUT/bzImage"
sha256sum "$OUT/bzImage"
