#!/bin/sh
# 网络优先阶段：从 P2/P3 已验证的自编译链继续编出 systemd-networkd + wpa_supplicant/wpa_cli。
#
# 前置（均在 chroot /glibc-lab 内，路径与 P3 报告一致）：
#   /glibc-lab/cross2/bin/x86_64-unknown-linux-gnu-gcc   P2 pass2 交叉编译器
#   /glibc-lab/prefix1                                  自建 glibc 2.40 sysroot
#   /glibc-lab/meson-cross.txt                          P3 meson cross file（单引号版）
#   /glibc-lab/src/systemd-255.7                        P3 已校验源码
#   /usr/bin/meson、/usr/local/bin/ninja                P3 自举出的构建工具
#
# 用法：
#   sh build-network-userland.sh --dry-run     # 只打印将执行的步骤
#   sh build-network-userland.sh               # 真实下载、校验、编译、安装到 SYSROOT
#
# 信任边界：源码包 sha256 固化在下方；不拉取任何预编译二进制。
# iwlwifi 固件不属于本脚本，运行时从 /lib/firmware 热插拔加载。
set -eu

HERE=$(cd "$(dirname "$0")" && pwd)
LAB=${GLIBC_LAB:-/glibc-lab}
CC=${CC:-$LAB/cross2/bin/x86_64-unknown-linux-gnu-gcc}
PREFIX1=${PREFIX1:-$LAB/prefix1}
SYSROOT=${SYSROOT:-$LAB/sysroot}
CROSS=${CROSS:-$LAB/meson-cross.txt}
SYSTEMD_SRC=${SYSTEMD_SRC:-$LAB/src/systemd-255.7}
BUILDDIR=${BUILDDIR:-$LAB/build-networkd}
SRCDIR=${SRCDIR:-$LAB/src}
JOBS=${JOBS:-4}

WPA_VERSION=2.12.2
WPA_SHA256=69355cba5418b1beefbb0ab1dee8516ad863b19abab942b22535b6cd113012c5
WPA_URL=https://w1.fi/releases/wpa_supplicant-$WPA_VERSION.tar.gz

NL_VERSION=3.2.25
NL_SHA256=8beb7590674957b931de6b7f81c530b85dc7c1ad8fbda015398bc1e8d1ce8ec5
NL_URL=http://www.infradead.org/~tgr/libnl/files/libnl-$NL_VERSION.tar.gz

DRY_RUN=0
if [ "${1:-}" = "--dry-run" ]; then
    DRY_RUN=1
elif [ "$#" -ne 0 ]; then
    echo "用法: $0 [--dry-run]" >&2
    exit 2
fi

plan() {
    printf '[DRY-RUN] %s\n' "$*"
}

run() {
    if [ "$DRY_RUN" -eq 1 ]; then
        plan "$@"
    else
        "$@"
    fi
}

need() {
    [ -e "$1" ] || { echo "缺少前置: $1" >&2; exit 1; }
}

verify_sha256() {
    file=$1
    want=$2
    got=$(shasum -a 256 "$file" 2>/dev/null | cut -d' ' -f1 || true)
    [ -n "$got" ] || got=$(sha256sum "$file" 2>/dev/null | cut -d' ' -f1 || true)
    if [ "$got" != "$want" ]; then
        echo "sha256 不匹配: $file" >&2
        echo "  期望 $want" >&2
        echo "  实际 ${got:-<读取失败>}" >&2
        exit 1
    fi
    echo "sha256 OK: $(basename "$file")"
}

fetch() {
    url=$1
    out=$2
    want=$3
    need_dir=$(dirname "$out")
    if [ "$DRY_RUN" -eq 1 ]; then
        plan "download $url -> ${out}; 校验 sha256=$want"
        return
    fi
    mkdir -p "$need_dir"
    if [ ! -f "$out" ]; then
        curl -fsSL --retry 3 "$url" -o "$out"
    fi
    verify_sha256 "$out" "$want"
}

echo "=== AOS 网络用户态自编译 ==="
echo "LAB=$LAB  PREFIX1=$PREFIX1  SYSROOT=$SYSROOT"
echo "CC=$CC"
echo "WPA=$WPA_URL  sha256=$WPA_SHA256"
echo "libnl=$NL_URL  sha256=$NL_SHA256"
echo

if [ "$DRY_RUN" -eq 0 ]; then
    need "$CC"
    need "$CROSS"
    need "$SYSTEMD_SRC/meson.build"
fi

# ---------------------------------------------------------------------------
# 1) systemd-networkd：在 P3 的 systemd 255.7 源码上重开 networkd，不启用 resolved，
#    避免为 DNS-over-TLS 引入 gnutls/openssl。DHCP 由 networkd 自己提供。
# ---------------------------------------------------------------------------
echo "--- [1/3] systemd-networkd ---"
MESON_ARGS="--cross-file=$CROSS --prefix=$SYSROOT -Dmode=release -Dman=false -Dhtml=false -Dtranslations=false -Dtests=false -Dseccomp=false -Dselinux=false -Dapparmor=false -Dsmack=false -Dpolkit=false -Dima=false -Daudit=false -Dacl=false -Dpam=false -Dnetworkd=true -Dresolve=false -Ddefault-network=false"
if [ "$DRY_RUN" -eq 1 ]; then
    plan "meson setup $BUILDDIR $SYSTEMD_SRC $MESON_ARGS"
    plan "ninja -C $BUILDDIR systemd-networkd networkctl"
    plan "install systemd-networkd -> $SYSROOT/lib/systemd/systemd-networkd"
    plan "install networkctl -> $SYSROOT/bin/networkctl"
else
    mkdir -p "$BUILDDIR"
    if [ -f "$BUILDDIR/meson-info/intro-buildoptions.json" ]; then
        meson setup --reconfigure $MESON_ARGS "$BUILDDIR" "$SYSTEMD_SRC"
    else
        meson setup $MESON_ARGS "$BUILDDIR" "$SYSTEMD_SRC"
    fi
    ninja -C "$BUILDDIR" -j"$JOBS" systemd-networkd networkctl
    install -Dm755 "$BUILDDIR/systemd-networkd" "$SYSROOT/lib/systemd/systemd-networkd"
    install -Dm755 "$BUILDDIR/networkctl" "$SYSROOT/bin/networkctl"
fi

# ---------------------------------------------------------------------------
# 2) libnl 3.2.25：wpa_supplicant nl80211 驱动的官方依赖，官网最新稳定版即 3.2.25。
# ---------------------------------------------------------------------------
echo "--- [2/3] libnl（nl80211 依赖）---"
NL_TAR=$SRCDIR/libnl-$NL_VERSION.tar.gz
fetch "$NL_URL" "$NL_TAR" "$NL_SHA256"
if [ "$DRY_RUN" -eq 1 ]; then
    plan "tar xzf $NL_TAR -C $SRCDIR"
    plan "./configure --host=x86_64-unknown-linux-gnu --prefix=$SYSROOT CC=$CC"
    plan "make -j$JOBS && make install"
else
    [ -d "$SRCDIR/libnl-$NL_VERSION" ] || tar xzf "$NL_TAR" -C "$SRCDIR"
    (
        cd "$SRCDIR/libnl-$NL_VERSION"
        ./configure --host=x86_64-unknown-linux-gnu --prefix="$SYSROOT" \
            CC="$CC" \
            CFLAGS="--sysroot=$PREFIX1 -I$PREFIX1/include" \
            LDFLAGS="--sysroot=$PREFIX1 -L$PREFIX1/lib"
        make -j"$JOBS"
        make install
    )
fi

# ---------------------------------------------------------------------------
# 3) wpa_supplicant 2.12.2 + wpa_cli：CONFIG_TLS=internal 避开 OpenSSL，
#    用官方 nl80211 驱动接 cfg80211；wpa_cli 即本轮的文本界面。
# ---------------------------------------------------------------------------
echo "--- [3/3] wpa_supplicant + wpa_cli ---"
WPA_TAR=$SRCDIR/wpa_supplicant-$WPA_VERSION.tar.gz
fetch "$WPA_URL" "$WPA_TAR" "$WPA_SHA256"
if [ "$DRY_RUN" -eq 1 ]; then
    plan "tar xzf $WPA_TAR -C $SRCDIR"
    plan "cp defconfig .config; 去掉 DBus 控制接口；追加 CONFIG_DRIVER_NL80211=y / CONFIG_LIBNL32=y / CONFIG_TLS=internal / CONFIG_INTERNAL_LIBTOMMATH=y / CONFIG_WPA_CLI_EDIT=y"
    plan "make -j$JOBS CC=$CC"
    plan "install wpa_supplicant wpa_cli -> $SYSROOT/bin"
    plan "install networkd/*.network -> $SYSROOT/etc/systemd/network"
    plan "install wpa_supplicant@.service -> $SYSROOT/lib/systemd/system"
else
    [ -d "$SRCDIR/wpa_supplicant-$WPA_VERSION" ] || tar xzf "$WPA_TAR" -C "$SRCDIR"
    (
        cd "$SRCDIR/wpa_supplicant-$WPA_VERSION/wpa_supplicant"
        cp -f defconfig .config
        # P3 最小 systemd 未构建 dbus，去掉 wpa_supplicant 的 DBus 控制接口依赖。
        grep -v '^CONFIG_CTRL_IFACE_DBUS' .config >.config.aos && mv .config.aos .config
        # 官方 defconfig 已启用 nl80211/libnl32/ctrl_iface；以下只覆盖 TLS 与文本行编辑。
        cat >>.config <<'EOF'
CONFIG_DRIVER_NL80211=y
CONFIG_LIBNL32=y
CONFIG_CTRL_IFACE=y
CONFIG_TLS=internal
CONFIG_INTERNAL_LIBTOMMATH=y
CONFIG_WPA_CLI_EDIT=y
EOF
        PKG_CONFIG_PATH="$SYSROOT/lib/pkgconfig:$SYSROOT/share/pkgconfig" \
        PKG_CONFIG_LIBDIR="$SYSROOT/lib/pkgconfig:$SYSROOT/share/pkgconfig:/usr/lib/pkgconfig" \
        make -j"$JOBS" CC="$CC" \
            CFLAGS="--sysroot=$PREFIX1 -I$PREFIX1/include -I$SYSROOT/include" \
            LDFLAGS="--sysroot=$PREFIX1 -L$PREFIX1/lib -L$SYSROOT/lib -Wl,-rpath-link,$SYSROOT/lib"
        install -Dm755 wpa_supplicant "$SYSROOT/bin/wpa_supplicant"
        install -Dm755 wpa_cli "$SYSROOT/bin/wpa_cli"
    )
    install -Dm644 "$HERE/networkd/10-wlan-dhcp.network" \
        "$SYSROOT/etc/systemd/network/10-wlan-dhcp.network"
    install -Dm644 "$HERE/networkd/10-eth-dhcp.network" \
        "$SYSROOT/etc/systemd/network/10-eth-dhcp.network"
    install -Dm644 "$HERE/wpa_supplicant@.service" \
        "$SYSROOT/lib/systemd/system/wpa_supplicant@.service"
fi

echo
echo "=== 网络用户态步骤完成 (dry-run=${DRY_RUN}) ==="
echo "验收命令（在目标机）："
echo "  ip link"
echo "  wpa_cli -i wlan0 status        # 期望 wpa_state=COMPLETED"
echo "  networkctl status wlan0        # 期望拿到地址"
echo "  systemctl status systemd-networkd"
