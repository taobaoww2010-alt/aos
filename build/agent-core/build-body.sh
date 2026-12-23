#!/usr/bin/env bash
# 在构建机编译 ESP32 最小身体（包 C）：
#   1) 宿主同源仿真板 aos-body-sim（x86_64 严格链 GCC 15.2.0 + sysroot-p6，纯 libc）
#   2) 遥测桥 aos-body-bridge（同一严格链）
#   3) RV32IMC 裸机 ELF esp32-body-rv32.elf（riscv32-unknown-elf 自建工具链
#      binutils 2.41 + GCC 15.2.0 + picolibc 1.8.6；与 ESP32-C3 同 ISA）
# 用法：bash build/agent-core/build-body.sh [OUT_DIR] [SRC_DIR]
set -euo pipefail
LAB=/glibc-lab
SYSROOT=$LAB/sysroot-p6
OUT=${1:-/tmp/aos-body-out}
SRC=${2:-$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)}
RV_PREFIX=${RV_PREFIX:-/tmp/aos-riscv32-toolchain}
CC=$LAB/cross2/bin/x86_64-unknown-linux-gnu-gcc
READELF=$LAB/cross2/bin/x86_64-unknown-linux-gnu-readelf
RVCC=$RV_PREFIX/bin/riscv32-unknown-elf-gcc
RVREADELF=$RV_PREFIX/bin/riscv32-unknown-elf-readelf
die(){ echo "BODY_BUILD_FAIL: $*" >&2; exit 1; }
ok(){ echo "BODY_BUILD_OK: $*"; }
for f in "$CC" "$READELF" "$SRC/aos_core.c" "$SRC/port_bare.c" "$SRC/esp32_body.c" \
         "$SRC/board_host.c" "$SRC/aos-body-bridge.c"; do
  [ -f "$f" ] || die "缺前置: $f"
done
rm -rf "$OUT"; mkdir -p "$OUT"
export PATH="$LAB/cross2/bin:$PATH"

CFLAGS="-std=gnu17 -O2 -Wall -Wextra -fno-stack-protector -D_FORTIFY_SOURCE=0 -ffile-prefix-map=$LAB=/aos-strict -B$LAB/cross2/bin/ -Wno-format-truncation"
LDFLAGS="--sysroot=$SYSROOT -Wl,-rpath-link,$SYSROOT/usr/lib"

# 1) 宿主同源仿真身体（同一 esp32_body.c + port_bare.c + aos_core.c）
for u in aos_core port_bare esp32_body board_host; do
  "$CC" $CFLAGS --sysroot="$SYSROOT" -I"$SYSROOT/usr/include" -I"$SRC" \
    -DAOS_BOARD_HOST -DAOS_BODY_BOARD='"host-sim"' \
    -c "$SRC/$u.c" -o "$OUT/$u.host.o"
done
"$CC" $CFLAGS $LDFLAGS "$OUT/aos_core.host.o" "$OUT/port_bare.host.o" \
  "$OUT/esp32_body.host.o" "$OUT/board_host.host.o" -o "$OUT/aos-body-sim"
"$CC" $CFLAGS --sysroot="$SYSROOT" -I"$SYSROOT/usr/include" \
  -c "$SRC/aos-body-bridge.c" -o "$OUT/aos-body-bridge.o"
"$CC" $CFLAGS $LDFLAGS "$OUT/aos-body-bridge.o" -o "$OUT/aos-body-bridge"
for f in aos-body-sim aos-body-bridge; do
  "$READELF" -p .comment "$OUT/$f" | grep -q "15.2.0" || die "$f .comment 非 GCC 15.2.0"
  file "$OUT/$f" | grep -q 'ELF 64-bit' || die "$f 非 ELF64"
done
ok "aos-body-sim SHA=$(sha256sum "$OUT/aos-body-sim" | cut -c1-16)"
ok "aos-body-bridge SHA=$(sha256sum "$OUT/aos-body-bridge" | cut -c1-16)"
if [ "${ONLY_HOST:-0}" = "1" ]; then
  echo "BODY_BUILD_HOST_ONLY_OK OUT=$OUT"
  exit 0
fi

# 2) RV32IMC 裸机固件（同一 esp32_body.c + port_bare.c + aos_core.c + 板级 HAL）
[ -x "$RVCC" ] || die "缺 riscv32 工具链 $RVCC（先跑 build-riscv32-toolchain.sh）"
RVFLAGS="-march=rv32imc_zicsr -mabi=ilp32 -O2 -Wall -Wextra -ffreestanding -ffile-prefix-map=$LAB=/aos-strict --specs=picolibc.specs -DAOS_BODY_BOARD=\"qemu-virt\""
for u in aos_core port_bare esp32_body board_qemu_virt; do
  "$RVCC" $RVFLAGS -I"$SRC" -c "$SRC/$u.c" -o "$OUT/$u.rv32.o"
done
"$RVCC" $RVFLAGS -I"$SRC" -c "$SRC/start_virt.S" -o "$OUT/start_virt.o"
# picolibc specs：头文件/库路径与 --specs=picolibc.specs（-nostartfiles 用自带 _start）
"$RVCC" -march=rv32imc_zicsr -mabi=ilp32 -nostartfiles --specs=picolibc.specs \
  -T "$SRC/esp32_body_virt.ld" -Wl,--gc-sections \
  "$OUT/start_virt.o" "$OUT/aos_core.rv32.o" "$OUT/port_bare.rv32.o" \
  "$OUT/esp32_body.rv32.o" "$OUT/board_qemu_virt.rv32.o" \
  -o "$OUT/esp32-body-rv32.elf"
file "$OUT/esp32-body-rv32.elf" | grep -q 'ELF 32-bit' || die "esp32-body 非 ELF32"
"$RVREADELF" -h "$OUT/esp32-body-rv32.elf" | grep -q 'RISC-V' || die "esp32-body 非 RISC-V"
"$RVREADELF" -A "$OUT/esp32-body-rv32.elf" | grep -Eq 'rv32i[^ ]*_m[^ ]*_c[^ ]*' || die "esp32-body 非 rv32imc(+zicsr)"
"$RVREADELF" -p .comment "$OUT/esp32-body-rv32.elf" | grep -q "15.2.0" || die "esp32-body .comment 非 GCC 15.2.0"
ok "esp32-body-rv32.elf SHA=$(sha256sum "$OUT/esp32-body-rv32.elf" | cut -c1-16) size=$(stat -c %s "$OUT/esp32-body-rv32.elf")"
echo "BODY_BUILD_ALL_OK OUT=$OUT"
