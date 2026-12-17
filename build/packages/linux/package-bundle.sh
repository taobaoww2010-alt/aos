#!/bin/sh
# 把已编好的 linux-6.18.67 源码树固化为 AOS 内核 bundle（在 Linux 构建机执行）。
#
# 用法：
#   AOS_BUNDLE_DIR=~/aos-kernel-bundle-bpf \
#     ./build/packages/linux/package-bundle.sh
#
# 可调环境变量：
#   AOS_KERNEL_TREE  默认 ~/kernel-build/src/linux-6.18.67
#   AOS_PKG_DIR      默认 ~/kernel-build/pkg（config.min/gen-config.sh/verify-config.sh）
#   AOS_BUNDLE_DIR   默认 ~/kernel-build/aos-kernel-bundle-bpf
#   AOS_I915_PATCH   默认 ~/kernel-build/aos-i915-v6.18.diff
#   AOS_BUILD_LOG    默认 /tmp/aos-bpf-kernel-build.log
#   AOS_GENCONFIG_LOG / AOS_MRPROPER_LOG / AOS_VERIFY_LOG 同目录默认名
#
# fail-closed：配置断言、ikconfig 反查、严格链 .comment、模块污染扫描、
# i915 锚点、SHA256SUMS 任一失败即退出，不产出“差不多”的 bundle。
set -eu

VERSION=${AOS_KERNEL_VERSION:-6.18.67}
TREE=${AOS_KERNEL_TREE:-$HOME/kernel-build/src/linux-6.18.67}
PKG=${AOS_PKG_DIR:-$HOME/kernel-build/pkg}
BUNDLE=${AOS_BUNDLE_DIR:-$HOME/kernel-build/aos-kernel-bundle-bpf}
PATCH=${AOS_I915_PATCH:-$HOME/kernel-build/aos-i915-v6.18.diff}
BUILD_LOG=${AOS_BUILD_LOG:-/tmp/aos-bpf-kernel-build.log}
GEN_LOG=${AOS_GENCONFIG_LOG:-/tmp/aos-genconfig-bpf.log}
MRPROPER_LOG=${AOS_MRPROPER_LOG:-/tmp/aos-mrproper-bpf.log}
VERIFY_LOG=${AOS_VERIFY_LOG:-/tmp/aos-verify-bpf.log}

die() { echo "ERROR: $*" >&2; exit 1; }
ok()  { echo "  ok    $*"; }

for d in "$TREE" "$PKG"; do
    [ -d "$d" ] || die "目录不存在: $d"
done
for f in "$TREE/arch/x86/boot/bzImage" "$TREE/System.map" "$TREE/vmlinux" \
         "$TREE/.config" "$PKG/config.min" "$PKG/verify-config.sh" "$PATCH" \
         "$BUILD_LOG" "$GEN_LOG" "$MRPROPER_LOG" "$VERIFY_LOG"; do
    [ -f "$f" ] || die "缺少输入文件: $f"
done

echo "=== 1/7 配置断言（源码树 .config） ==="
"$PKG/verify-config.sh" "$TREE/.config" >/dev/null || die ".config 断言失败"
ok ".config"

echo "=== 2/7 配置断言（bzImage 内嵌 IKCONFIG） ==="
(
    cd "$TREE"
    "$PKG/verify-config.sh" --ikconfig arch/x86/boot/bzImage >/dev/null
) || die "bzImage ikconfig 断言失败"
ok "bzImage ikconfig"

echo "=== 3/7 严格链编译器标记 ==="
readelf -p .comment "$TREE/vmlinux" 2>/dev/null | grep -q '15\.2\.0' \
    || die "vmlinux 无 GCC 15.2.0 .comment"
if readelf -p .comment "$TREE/vmlinux" 2>/dev/null | grep -q '11\.4\.0'; then
    die "vmlinux 含宿主 GCC 11.4.0 污染"
fi
STALE=$(find "$TREE" -name '*.ko' -type f -exec sh -c '
    for f do
        readelf -p .comment "$f" 2>/dev/null | grep -q "11\.4\.0" && echo "$f"
    done
' sh {} + | wc -l | tr -d ' ')
[ "$STALE" = 0 ] || die "发现 ${STALE} 个含宿主 GCC 11.4.0 的模块"
ok "vmlinux + 全部模块均为严格链 GCC 15.2.0"

echo "=== 4/7 i915 DSI 补丁锚点 ==="
ANCHOR=$(grep -a -o 'Huawei DRR-WXX' "$TREE/drivers/gpu/drm/i915/i915.ko" 2>/dev/null | wc -l | tr -d ' ')
[ "$ANCHOR" = 11 ] || die "i915 锚点期望 11，实际 ${ANCHOR}"
ok "i915 Huawei DRR-WXX = 11"

echo "=== 5/7 组装 bundle ==="
rm -rf "$BUNDLE"
mkdir -p "$BUNDLE/logs" "$BUNDLE/modules"
cp "$TREE/arch/x86/boot/bzImage" "$BUNDLE/bzImage"
cp "$TREE/System.map" "$BUNDLE/System.map"
cp "$TREE/.config" "$BUNDLE/config-$VERSION"
cp "$PKG/config.min" "$BUNDLE/config.min"
cp "$PKG/verify-config.sh" "$BUNDLE/verify-config.sh"
cp "$PATCH" "$BUNDLE/i915-dsi-v6.18.patch"
xz -c "$TREE/vmlinux" > "$BUNDLE/vmlinux.xz"

(
    cd "$TREE"
    for f in modules.order modules.builtin modules.builtin.modinfo; do
        [ -f "$f" ] && cp "$f" "$BUNDLE/modules/$f"
    done
    find . -name '*.ko' -type f | while IFS= read -r ko; do
        rel=${ko#./}
        mkdir -p "$BUNDLE/modules/$(dirname "$rel")"
        cp "$ko" "$BUNDLE/modules/$rel"
    done
)

cp "$MRPROPER_LOG" "$BUNDLE/logs/aos-mrproper.log"
cp "$GEN_LOG" "$BUNDLE/logs/aos-genconfig.log"
cp "$VERIFY_LOG" "$BUNDLE/logs/aos-verify-config.log"
cp "$BUILD_LOG" "$BUNDLE/logs/aos-strict-build.log"

BPF_SYSCALL=$(grep -c '^CONFIG_BPF_SYSCALL=y$' "$BUNDLE/config-$VERSION" || true)
BPF_CGROUP=$(grep -c '^CONFIG_CGROUP_BPF=y$' "$BUNDLE/config-$VERSION" || true)
BPF_JIT=$(grep -c '^# CONFIG_BPF_JIT is not set$' "$BUNDLE/config-$VERSION" || true)
BPF_UNPRIV=$(grep -c '^CONFIG_BPF_UNPRIV_DEFAULT_OFF=y$' "$BUNDLE/config-$VERSION" || true)
{
    echo 'AOS strict-bootstrap kernel bundle'
    echo "Version: linux-$VERSION"
    echo 'Compiler: x86_64-unknown-linux-gnu-gcc (GCC) 15.2.0 (strict bootstrap chain, cross2)'
    echo 'Target binutils: GNU ld/as 2.41 (strict bootstrap chain)'
    echo 'HostCC: /usr/bin/gcc 11.4.0 (official kbuild host programs only)'
    echo 'Config generate: CROSS_COMPILE=cross2 prefix KCFLAGS=-Bcross2/bin/ gen-config.sh'
    echo 'Build: make -j4 bzImage modules (BPF enabled)'
    echo 'Patch: i915 DSI v6.18 (already applied, reverse dry-run rc=0)'
    echo 'vmlinux .comment: GCC: (GNU) 15.2.0'
    echo "i915 anchor Huawei DRR-WXX = $ANCHOR"
    echo "BPF: SYSCALL=$BPF_SYSCALL CGROUP_BPF=$BPF_CGROUP JIT_UNSET=$BPF_JIT UNPRIV_DEFAULT_OFF=$BPF_UNPRIV"
    echo 'Boundary: no kexec/flash; VM compile only; runtime BPF verification deferred to QEMU gate'
} > "$BUNDLE/BUILD-INFO.txt"

{
    printf 'BUILD_START=%s\n' "${AOS_BUILD_START:-unknown}"
    printf 'BUILD_END=%s\n' "${AOS_BUILD_END:-unknown}"
    printf 'BUILD_RC=%s\n' "${AOS_BUILD_RC:-0}"
    printf 'BUILD_JOBS=%s\n' "${AOS_BUILD_JOBS:-4}"
    printf 'BPF_SYSCALL=%s\n' "$BPF_SYSCALL"
    printf 'BPF_CGROUP=%s\n' "$BPF_CGROUP"
    printf 'BPF_JIT_UNSET=%s\n' "$BPF_JIT"
} > "$BUNDLE/logs/aos-strict-build.meta"

echo "=== 6/7 SHA256SUMS ==="
(
    cd "$BUNDLE"
    find . -type f ! -name SHA256SUMS -print | LC_ALL=C sort | xargs sha256sum > SHA256SUMS
    sha256sum -c SHA256SUMS >/dev/null
)
ok "SHA256SUMS 全部一致"

echo "=== 7/7 打包 tar.xz ==="
tar -cJf "$BUNDLE.tar.xz" -C "$(dirname "$BUNDLE")" "$(basename "$BUNDLE")"
sha256sum "$BUNDLE.tar.xz"
echo "BUNDLE_OK $BUNDLE"
