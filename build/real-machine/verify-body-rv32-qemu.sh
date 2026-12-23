#!/usr/bin/env bash
# 包 C · ESP32 最小身体 RV32IMC 固件 QEMU 门禁
# 在构建机执行：qemu-system-riscv32 -machine virt 运行 esp32-body-rv32.elf
#   （自建 riscv32-unknown-elf 工具链 binutils 2.41 + GCC 15.2.0 + picolibc 1.8.6 编译）
# 断言：启动横幅（rv32imc/abi1）→ 核心 aos_core ABI 1 就绪（同一主体）→
#       WillPatch 被核心接受（Event|WillApplied|boot-1|1|1|）→ 遥测帧 30/33→36℃ 上报。
# 注：模拟的是 QEMU virt 板（UART 0x10000000 / CLINT mtime），与 ESP32-C3 同 ISA；
#     真实 ESP32-C3 硅片/Wi-Fi 协议栈属 UNVERIFIED 边界，不在此脚本声称范围。
set -euo pipefail
BODY_OUT=${AOS_BODY_OUT:-/tmp/aos-body-out}
ELF=${BODY_ELF:-$BODY_OUT/esp32-body-rv32.elf}
RV_PREFIX=${RV_PREFIX:-/tmp/aos-riscv32-toolchain}
QEMU=${AOS_QEMU_RV32:-qemu-system-riscv32}
RUN=${AOS_BODY_RV32_RUN:-/tmp/aos-body-rv32-qemu}
TIMEOUT=${BODY_RV32_TIMEOUT:-8}
die(){ echo "BODY_RV32_QEMU_FAIL: $*" >&2; exit 1; }
[ -f "$ELF" ] || die "缺固件 $ELF（先跑 build/agent-core/build-body.sh）"
[ -x "$RV_PREFIX/bin/riscv32-unknown-elf-readelf" ] || die "缺 riscv32 readelf"
rm -rf "$RUN"; mkdir -p "$RUN"
cp "$ELF" "$RUN/esp32-body-rv32.elf"
SERIAL=$RUN/serial.log
set +e
timeout "$TIMEOUT" "$QEMU" -machine virt -cpu rv32 -m 128M -bios none \
  -display none -monitor none -serial "file:$SERIAL" \
  -kernel "$ELF" >"$RUN/qemu-stdout.txt" 2>"$RUN/qemu-stderr.txt"
QRC=$?
set -e
# timeout 124 是预期的（裸机固件持续上报，由门禁超时收尾）；其它非零失败
if [ "$QRC" -ne 0 ] && [ "$QRC" -ne 124 ]; then
  cat "$RUN/qemu-stderr.txt" >&2 || true
  die "qemu-system-riscv32 退出码 $QRC"
fi
[ -s "$SERIAL" ] || die "串口无输出（qemu rc=$QRC）"
grep -q '^AOS_BODY boot board=qemu-virt isa=rv32imc abi=1 body=esp32c3-01$' "$SERIAL" || die "缺启动横幅"
grep -q '^AOS_BODY core aos-core ABI=1 ready generation=0 body_id=657370333263332d3031 state=/aos$' "$SERIAL" || die "核心 ABI1 未就绪（body_id 应为 esp32c3-01 的 hex）"
grep -q '^AOS_BODY will Event|WillApplied|boot-1|1|1|$' "$SERIAL" || die "WillPatch 未被核心接受"
grep -q '^AOS_BODY telemetry temp_c=30 hum_pct=58 sample=1 body=esp32c3-01 core=abi1$' "$SERIAL" || die "缺 sample=1 遥测帧(30℃)"
grep -q '^AOS_BODY telemetry temp_c=33 hum_pct=58 sample=2 body=esp32c3-01 core=abi1$' "$SERIAL" || die "缺 sample=2 遥测帧(33℃)"
grep -q '^AOS_BODY telemetry temp_c=36 hum_pct=58 sample=3 body=esp32c3-01 core=abi1$' "$SERIAL" || die "缺 sample=3 遥测帧(36℃ 超阈值)"
HOT=$(grep -c '^AOS_BODY telemetry temp_c=36 hum_pct=58 sample=[0-9]* body=esp32c3-01 core=abi1$' "$SERIAL" || true)
SAMPLE_MAX=$(sed -n 's/^AOS_BODY telemetry .* sample=\([0-9]*\) .*/\1/p' "$SERIAL" | sort -n | tail -1)
{
  echo "BODY_RV32_ELF_SHA=$(sha256sum "$ELF" | awk '{print $1}')"
  echo "BODY_RV32_ISA=$(/tmp/aos-riscv32-toolchain/bin/riscv32-unknown-elf-readelf -A "$ELF" | grep -m1 'Tag_RISCV_arch' || true)"
  echo "BODY_RV32_QEMU=$(qemu-system-riscv32 --version 2>&1 | head -1)"
  echo "BODY_RV32_BOOT=$(grep -m1 '^AOS_BODY boot ' "$SERIAL")"
  echo "BODY_RV32_CORE=$(grep -m1 '^AOS_BODY core ' "$SERIAL")"
  echo "BODY_RV32_WILL=$(grep -m1 '^AOS_BODY will ' "$SERIAL")"
  echo "BODY_RV32_FRAME1=$(grep -m1 '^AOS_BODY telemetry ' "$SERIAL")"
  echo "BODY_RV32_FRAME3=$(grep -m1 '^AOS_BODY telemetry .*sample=3 ' "$SERIAL")"
  echo "BODY_RV32_HOT_FRAMES=$HOT"
  echo "BODY_RV32_SAMPLE_MAX=$SAMPLE_MAX"
  echo "BODY_RV32_RESULT: OK"
} > "$RUN/RESULTS.txt"
cat "$RUN/RESULTS.txt"
