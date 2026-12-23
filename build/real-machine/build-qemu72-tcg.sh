#!/usr/bin/env bash
# 构建机（Ubuntu 22.04）自编 QEMU 7.2.0 x86_64-softmmu（TCG）——T04 QEMU 门禁前置。
#
# 背景：Ubuntu 22.04 自带 QEMU 6.2 的 TCG 不支持 AVX/AVX2 指令翻译，严格链
#   aos-strict-inference 用 -march=x86-64-v3 编译，在 6.2 TCG 内直接
#   `Illegal instruction (core dumped)`。QEMU 7.2 起 TCG 支持 AVX/AVX2/F16C/FMA3/VAES，
#   verify-strict-inference-qemu.sh 以 `-cpu max` 运行即可通过 T04。
#
# 产物：$DEST/qemu-system-x86_64（7.2.0）与 $DEST/data/（BIOS/option ROM 资源，供 -L）。
# 说明：Debian dfsg orig 源码不含非自由二进制 blobs；运行时 ROM 从同一镜像源的
#   qemu-system-data 与 vgabios 二进制包提取（仅数据文件，不执行包内程序）。
#   -nic none 避开未提取的 iPXE 网卡 option ROM；OVMF 用严格链自编 FV（pflash）。
# 用法：bash build/real-machine/build-qemu72-tcg.sh
set -euo pipefail

WORK=${WORK:-/tmp/qemu-new}
DEST=${DEST:-/glibc-lab/work/qemu-7.2-tcg}
JOBS=${JOBS:-4}
MIRROR=${AOS_DEBIAN_MIRROR:-https://mirrors.tuna.tsinghua.edu.cn/debian/pool/main}
PYPI=${AOS_PYPI:-https://pypi.tuna.tsinghua.edu.cn/simple}
MESON=${MESON:-$HOME/.local/bin/meson}

die(){ echo "QEMU72_BUILD_FAIL: $*" >&2; exit 1; }
ok(){ echo "QEMU72_BUILD_OK: $*"; }

echo "[1/6] 依赖与 meson（>= 0.61.3，系统 0.61.2 不够）"
sudo -n apt-get install -y -q libpixman-1-dev libslirp-dev libfdt-dev ninja-build >/dev/null 2>&1 || \
  die "apt 安装依赖失败（需要 sudo）"
if ! [ -x "$MESON" ] || ! "$MESON" --version 2>/dev/null | awk -F. '{v=$1*10000+$2*100+$3; exit !(v>=6103)}'; then
  pip3 install -q --user -i "$PYPI" "meson==1.1.0" || die "pip 安装 meson 失败"
  MESON=$HOME/.local/bin/meson
fi
"$MESON" --version | head -1

echo "[2/6] 下载并解包 QEMU 7.2.0 源码（Debian dfsg orig）"
mkdir -p "$WORK" && cd "$WORK"
if [ ! -d qemu-7.2.0 ]; then
  curl -sSL -m 300 -o qemu-7.2.tar.xz \
    "$MIRROR/q/qemu/qemu_7.2%2Bdfsg.orig.tar.xz" || die "下载源码失败"
  tar -xf qemu-7.2.tar.xz || die "解压源码失败"
fi
# dfsg 源码缺 edk2 固件 bz2；x86 门禁不用这些 fd（OVMF 走 pflash），补合法空 bz2 占位通过 meson
cd qemu-7.2.0/pc-bios
for f in edk2-aarch64-code.fd edk2-arm-code.fd edk2-arm-vars.fd edk2-i386-code.fd \
         edk2-i386-secure-code.fd edk2-i386-vars.fd edk2-x86_64-code.fd edk2-x86_64-secure-code.fd; do
  [ -f "$f.bz2" ] || printf '' | bzip2 > "$f.bz2"
done
cd "$WORK/qemu-7.2.0"
ok "源码就绪 qemu-7.2.0"

echo "[3/6] configure（仅 x86_64-softmmu，无 docs/GUI/slirp/tools）"
rm -rf build && mkdir build && cd build
../configure --target-list=x86_64-softmmu --disable-docs --disable-werror \
  --disable-slirp --disable-gtk --disable-vnc --disable-sdl --disable-spice \
  --disable-opengl --disable-tools --disable-guest-agent --disable-install-blobs \
  --meson="$MESON" > ../configure.log 2>&1 || { tail -5 ../configure.log; die "configure 失败"; }

echo "[4/6] 编译 qemu-system-x86_64（-j$JOBS）"
ninja -j"$JOBS" qemu-system-x86_64 > ../build.log 2>&1 || { tail -5 ../build.log; die "编译失败"; }
[ -x qemu-system-x86_64 ] || die "编译产物缺失"
ok "编译完成 $(./qemu-system-x86_64 --version | head -1)"

echo "[5/6] 提取 ROM 资源（qemu-system-data + vgabios）"
mkdir -p "$DEST/data" "$WORK/deb-data" "$WORK/deb-vg"
cd "$WORK/deb-data" && rm -rf u* data.tar.xz control.tar.xz debian-binary
curl -sSL -m 180 -o pkg.deb \
  "$MIRROR/q/qemu/qemu-system-data_7.2%2Bdfsg-7%2Bdeb12u18_all.deb" || die "下载 qemu-system-data 失败"
ar x pkg.deb && tar -xf data.tar.xz || die "解包 qemu-system-data 失败"
cp -f usr/share/qemu/* "$DEST/data/" 2>/dev/null || true
cd "$WORK/deb-vg" && rm -rf u* data.tar.xz control.tar.xz debian-binary
curl -sSL -m 120 -o pkg.deb \
  "$MIRROR/v/vgabios/vgabios_0.8a%2Bds-2_all.deb" || die "下载 vgabios 失败"
ar x pkg.deb && tar -xf data.tar.xz || die "解包 vgabios 失败"
cp -f usr/share/vgabios/*.bin "$DEST/data/" || die "无 vgabios bin"
[ -f "$DEST/data/vgabios-stdvga.bin" ] || die "缺 vgabios-stdvga.bin"

echo "[6/6] 安装到 $DEST 并自检"
install -m 0755 "$WORK/qemu-7.2.0/build/qemu-system-x86_64" "$DEST/qemu-system-x86_64"
"$DEST/qemu-system-x86_64" --version | grep -q 'version 7\.2\.0' || die "版本不符"
V=$("$DEST/qemu-system-x86_64" --version | head -1)
ok "$V → $DEST（data/ 含 vgabios-stdvga.bin）；门禁：AOS_QEMU=$DEST/qemu-system-x86_64 AOS_QEMU_DATA=$DEST/data bash build/real-machine/verify-strict-inference-qemu.sh"
