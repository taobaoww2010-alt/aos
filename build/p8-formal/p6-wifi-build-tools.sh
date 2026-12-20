#!/bin/bash
# P6 Wi-Fi 关联门 · 构建工具链（构建机执行）
# 目标：在不动 bzImage 基线的前提下，产出两个严格链件：
#   1) mac80211_hwsim.ko  —— 内核源码树增量编（cross2 GCC 15.2.0，CONFIG_MAC80211_HWSIM=m）
#   2) wpa_supplicant (AP+STA) —— 复用 P6 严格链 libnl + 工具链，加 CONFIG_AP=y 重编
# 两个件都落到 $OUT，供后续 QEMU 探针注入 guest rootfs。
set -euo pipefail

K=/home/ubuntu/kernel-build/src/linux-6.18.67
CROSS=/glibc-lab/cross2/bin
LAB=/glibc-lab
SYSROOT=$LAB/sysroot-p6
SRC=$LAB/src
TOOLS3=$LAB/tools3/usr/bin
OUT=${OUT:-/tmp/aos-p6-wifi-tools}
JOBS=${JOBS:-4}
DATE=$(date -u +%F)
EVIDENCE=${EVIDENCE:-/tmp/aos-p6-wifi-tools/evidence/$DATE}

say() { echo "=== $* ==="; }
die() { echo "WIFI_BUILD_FAIL: $*" >&2; exit 1; }

[ -d "$K/drivers/net/wireless/virtual" ] || die "kernel tree missing"
[ -x "$CROSS/x86_64-unknown-linux-gnu-gcc" ] || die "cross2 gcc missing"
[ -f "$SRC/wpa_supplicant-2.12.2.tar.gz" ] || die "wpa tarball missing"
[ -f "$SYSROOT/usr/lib/libc.so.6" ] || die "P6 sysroot missing"

rm -rf "$OUT"
mkdir -p "$OUT" "$EVIDENCE"

# ---------------------------------------------------------------------------
say "1/2 增量编 mac80211_hwsim.ko（严格链 cross2 GCC 15.2.0）"

# 备份内核 config 三件套，编完还原（保留 .ko 产物）
for f in .config include/config/auto.conf include/generated/autoconf.h; do
    [ -f "$K/$f" ] && cp -a "$K/$f" "$OUT/$(echo "$f" | tr / _).bak"
done

# 打开 HWSIM=m（幂等）
if grep -q '^# CONFIG_MAC80211_HWSIM is not set' "$K/.config"; then
    sed -i 's/^# CONFIG_MAC80211_HWSIM is not set/CONFIG_MAC80211_HWSIM=m/' "$K/.config"
elif ! grep -q '^CONFIG_MAC80211_HWSIM=m' "$K/.config"; then
    echo 'CONFIG_MAC80211_HWSIM=m' >> "$K/.config"
fi
grep -q '^CONFIG_MAC80211_HWSIM=m' "$K/.config" || die "set HWSIM config failed"

# 同步 auto.conf（modules_prepare 会重生成 autoconf.h/auto.conf，但 .config 变更需 olddefconfig）
K_OOT=$K/drivers/net/wireless/virtual/mac80211_hwsim.ko
if [ -f "$K_OOT" ]; then
    say "hwsim.ko 已由前次增量编产出，复用（幂等）"
else
    (
        cd "$K"
        export PATH="$CROSS:$PATH"
        export CROSS_COMPILE=x86_64-unknown-linux-gnu-
        # 关键：syncconfig 才把 .config 变更写进 auto.conf/autoconf.h；
        # olddefconfig 在"配置无变化"判定下不重写 header（实测坑）。
        make syncconfig >/dev/null 2>&1 || die "syncconfig failed"
        grep -q '^CONFIG_MAC80211_HWSIM=m' include/config/auto.conf || die "HWSIM not in auto.conf"
        # 增量编 hwsim 模块（M= 只编该目录，链接到已有 Module.symvers）
        make -j"$JOBS" M=drivers/net/wireless/virtual 2>&1 | tee "$OUT/hwsim-build.log"
    )
fi

HWSIM=$K_OOT
[ -f "$HWSIM" ] || die "mac80211_hwsim.ko not produced"
cp -a "$HWSIM" "$OUT/mac80211_hwsim.ko"

# 还原内核 config 三件套（不动严格链基线）
for f in .config include/config/auto.conf include/generated/autoconf.h; do
    bak="$OUT/$(echo "$f" | tr / _).bak"
    [ -f "$bak" ] && cp -a "$bak" "$K/$f"
done

# 验证严格链纯度
say "验证 hwsim.ko 严格链纯度"
file "$OUT/mac80211_hwsim.ko" | tee "$OUT/hwsim-verify.txt"
readelf -p .comment "$OUT/mac80211_hwsim.ko" 2>&1 | tee -a "$OUT/hwsim-verify.txt"
readelf -d "$OUT/mac80211_hwsim.ko" 2>&1 | grep -i needed | tee -a "$OUT/hwsim-verify.txt" || true
grep -q 'GCC: (GNU) 15.2.0' "$OUT/hwsim-verify.txt" || die "hwsim .comment 非 15.2.0"

# ---------------------------------------------------------------------------
# AOS_WPA_EXTRA_CONFIG：追加额外 .config 行（如 CONFIG_SAE=y 用于 WPA3 门）。
# 设置后产物改名 wpa_supplicant-ap-sae，不覆盖原 WPA2 门的 wpa_supplicant-ap。
WPA_EXTRA=${AOS_WPA_EXTRA_CONFIG:-}
WPA_SUFFIX=""
if [ -n "$WPA_EXTRA" ]; then WPA_SUFFIX="-sae"; fi
say "2/2 重编 wpa_supplicant 加 CONFIG_AP=y${WPA_EXTRA:+ + $WPA_EXTRA}（严格链 libnl + 工具链）"
WPA_DIR=$SRC/wpa_supplicant-2.12.2
[ -d "$WPA_DIR" ] || tar xzf "$SRC/wpa_supplicant-2.12.2.tar.gz" -C "$SRC"

# 严格链 build-tool wrappers（复用 build-wpa-strict.sh 的同款做法）
WT=$OUT/wpa-tools
mkdir -p "$WT"
LOADER=$SYSROOT/lib64/ld-linux-x86-64.so.2
LIBPATH=$SYSROOT/usr/lib
for name in m4 bison flex; do
    [ -x "$TOOLS3/$name" ] || die "strict-chain $name missing"
    cat > "$WT/$name" <<EOF
#!/bin/sh
exec "$LOADER" --library-path "$LIBPATH" "$TOOLS3/$name" "\$@"
EOF
    chmod 0755 "$WT/$name"
done
# AOS_WPA_EXTRA_CFLAGS：SAE 用 OpenSSL 后端时需注入严格链 openssl include/lib 路径。
EXTRA_CFLAGS=${AOS_WPA_EXTRA_CFLAGS:-}
cat > "$WT/aos-gcc" <<EOF
#!/bin/sh
exec "$CROSS/x86_64-unknown-linux-gnu-gcc" \
    -B"$CROSS/" --sysroot="$SYSROOT" -I"$SYSROOT/usr/include" $EXTRA_CFLAGS \
    -std=gnu17 -O2 -DNLA_S8=NLA_U8 -Dnla_get_s8=nla_get_u8 \
    -Dnla_put_s8=nla_put_u8 -ffile-prefix-map=/glibc-lab=/aos-strict \
    -Wl,-rpath-link,"$SYSROOT/usr/lib" "\$@"
EOF
chmod 0755 "$WT/aos-gcc"

# 在独立副本里编，避免污染 P6 源码树
WPA_BUILD=$OUT/wpa-ap-build
cp -a "$WPA_DIR" "$WPA_BUILD"
(
    cd "$WPA_BUILD/wpa_supplicant"
    # 关键：加 CONFIG_AP=y，其余沿用 P6 严格链配置
    cat > .config <<'EOF'
CONFIG_DRIVER_NL80211=y
CONFIG_LIBNL32=y
CONFIG_CTRL_IFACE=y
CONFIG_CTRL_IFACE_UNIX=y
CONFIG_TLS=internal
CONFIG_INTERNAL_LIBTOMMATH=y
CONFIG_WPA_CLI_EDIT=y
CONFIG_IEEE80211N=y
CONFIG_NO_GITVER=y
CONFIG_AP=y
LIBS += -lnl-genl-3 -lnl-3
EOF
    # 额外配置（如 SAE）单独追加：heredoc 用 'EOF' 不展开变量，避免破坏其他行。
    # 用 '|' 分隔多行（shell 变量不便嵌换行），SAE 需要 CONFIG_CRYPTO=internal 提供 bignum/DH。
    if [ -n "$WPA_EXTRA" ]; then
        printf '%s\n' "$WPA_EXTRA" | tr '|' '\n' >> .config
    fi
    export PATH="$WT:$CROSS:$PATH"
    unset PKG_CONFIG_PATH || true
    export PKG_CONFIG_LIBDIR="$SYSROOT/usr/lib/pkgconfig:$SYSROOT/usr/share/pkgconfig"
    export PKG_CONFIG_SYSROOT_DIR="$SYSROOT"
    # 必须显式传 CC=aos-gcc：wpa Makefile 默认 CC=gcc（宿主），
    # 会绕过 -DNLA_S8=NLA_U8 宏导致 driver_nl80211.c 编译失败。
    make -j"$JOBS" \
        CC="$WT/aos-gcc" \
        AR="$CROSS/x86_64-unknown-linux-gnu-ar" \
        RANLIB="$CROSS/x86_64-unknown-linux-gnu-ranlib" \
        PKG_CONFIG=/usr/bin/pkg-config \
        wpa_supplicant 2>&1 | tee "$OUT/wpa-ap-build.log"
)

WPAS=$WPA_BUILD/wpa_supplicant/wpa_supplicant
[ -f "$WPAS" ] || die "AP wpa_supplicant not produced"
cp -a "$WPAS" "$OUT/wpa_supplicant-ap${WPA_SUFFIX}"

say "验证 wpa_supplicant-ap 严格链纯度"
file "$OUT/wpa_supplicant-ap" | tee "$OUT/wpa-ap-verify.txt"
readelf -l "$OUT/wpa_supplicant-ap" 2>&1 | grep -A1 INTERP | tee -a "$OUT/wpa-ap-verify.txt"
readelf -p .comment "$OUT/wpa_supplicant-ap" 2>&1 | tee -a "$OUT/wpa-ap-verify.txt"
# 确认 AP 模式编进去了（用 nm 符号判据：ap_ctrl_iface_sta 只在 CONFIG_AP=y 时出现）
if nm "$OUT/wpa_supplicant-ap" 2>/dev/null | grep -q 'ap_ctrl_iface_sta'; then
    echo "AP_MODE_PRESENT" | tee -a "$OUT/wpa-ap-verify.txt"
else
    die "AP mode not compiled in"
fi

say "ALL TOOLS BUILT"
ls -la "$OUT"/*.ko "$OUT"/wpa_supplicant-ap
echo "WIFI_BUILD_TOOLS_OK: $OUT"
