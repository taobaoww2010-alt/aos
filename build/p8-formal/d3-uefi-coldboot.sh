#!/bin/bash
# P8 D3 三阶段：UEFI 冷启门（G3）——用 QEMU 真正引导严格链自编的 OVMF.fd。
#
# 目标（对应 OVMF-GATE-SPEC.md §2 A10「direct-kernel 不得顶替 UEFI 冷启」）：
#   把 d3-ovmf.sh 产出的 OVMF_CODE.fd/OVMF_VARS.fd，配合同一条严格链编出的 Shell.efi，
#   在 QEMU 里从 SEC/PEI/DXE/BDS 一路冷启到 UEFI Shell，并让 Shell 执行 AOS 标记命令。
#   这是固件「能不能真跑」的运行时证据，区别于 d3-ovmf.sh 的「编得出来」构建门。
#
# 阶段：本脚本只有一个阶段（coldboot），不做构建。要求 d3-ovmf.sh b 已通过、
#   产物齐全（OVMF_CODE.fd/OVMF_VARS.fd/Shell.efi 均存在且 SHA 与清单一致）。
#
# 一手依据（全部来自 pinned 源码与实测，不猜）：
#   - q35,smm=on        : OvmfPkg/OvmfPkgX64.dsc 的 Platform.c 要求 Q35 host bridge DID=0x29c0 + TSEG/SMRAM。
#   - cpuhp override    : OvmfPkg/Library/PlatformInitLib/Platform.c:42,492-533 PlatformCpuCountBugCheck;
#                         QEMU 6.2 的 CPU hotplug 拓扑触发 tianocore bug 4250，源码给出官方绕过
#                         -fw_cfg name=opt/org.tianocore/X-Cpuhp-Bugcheck-Override,string=yes。
#                         【边界】这是绕过宿主 QEMU bug，不是我们固件的缺陷；固件主动 CpuDeadLoop 是正确行为。
#   - pflash 分离加载  : OVMF_CODE.fd(unit0,ro) + OVMF_VARS.fd(unit1,rw 副本)，标准 OVMF 引导姿势。
#   - Shell.efi 当载荷 : 严格链自编的 EFI app，放 ESP 的 EFI/BOOT/BOOTX64.EFI，BdsDxe 自动加载。
#
# ===== 边界（写死，不默默越界）=====
#   本脚本证明的是【QEMU 冷启门】：固件能引导到 UEFI Shell 并执行 EFI 应用。
#   不证明：Linux 内核引导、systemd-boot、A/B 回滚、Secure Boot 运行时、真机固件、ESP32。
#   未用宿主预编译 GRUB/kernel；Shell.efi 与固件同出一条严格链。cpuhp override 是已知宿主 bug 绕过。
#   本机 macOS 无 /glibc-lab、QEMU、EDK2 产物；不得在本机运行或宣称任何 PASS。
set -euo pipefail

die() { printf 'die: %s\n' "$*" >&2; exit 1; }
say() { printf '%s\n' "$*"; }
vok() { printf 'VOK: %s\n' "$*" | tee -a "$VERIFY_LOG"; }

# ---- 变量（必须显式导出，拒绝隐式继承）----
: "${AOS_D3_WORK:?需要 AOS_D3_WORK（d3-ovmf 的 WORK 根，含 edk2/Build 与 fw/）}"
: "${AOS_D3_FW:=${AOS_D3_WORK}/fw}"
: "${AOS_D3_EVID:=${AOS_D3_WORK}/evidence}"
: "${AOS_D3_QEMU:=qemu-system-x86_64}"
: "${AOS_D3_BOOT_TIMEOUT:=70}"

EDK2_BUILD="${AOS_D3_EDK2:-${AOS_D3_WORK}/edk2}/Build/OvmfX64/RELEASE_GCC"
FW_DIR="$AOS_D3_FW"
# 固件来源可覆盖：默认取 d3-ovmf 构建树；A1（sysroot3 并入门）可指向
# /usr/share/aos/firmware/ 的交付副本，用同一套已验证冷启逻辑验证「并入后的产物」。
CODE="${AOS_D3_FW_CODE:-$EDK2_BUILD/FV/OVMF_CODE.fd}"
VARS="${AOS_D3_FW_VARS:-$FW_DIR/OVMF_VARS.fd}"
SHELL_EFI="${AOS_D3_FW_SHELL:-$EDK2_BUILD/X64/Shell.efi}"
VERIFY_LOG="$AOS_D3_EVID/d3-uefi-coldboot.log"
PROV="$AOS_D3_EVID/d3-uefi-coldboot-PROVENANCE.txt"
# 证据目录必须在使用 vok(tee -a) 之前就存在（原 mkdir 靠后，A1 传独立子目录时暴露）。
mkdir -p "$AOS_D3_EVID"

# 唯一运行目录：WORK 下独立子目录，不复用/不污染 d3-ovmf 产物
RUN_DIR="$AOS_D3_WORK/uefi-coldboot"
ESP="$RUN_DIR/esp"
SOCK="$RUN_DIR/qmp.sock"
SERIAL="$RUN_DIR/serial.log"
SHOT="$RUN_DIR/screen.ppm"
VARS_COPY="$RUN_DIR/OVMF_VARS.fd"

say "D3 UEFI 冷启门（G3）：CODE=$CODE VARS=$VARS SHELL=$SHELL_EFI"
say "边界：证明固件能引导到 UEFI Shell；非内核/systemd-boot/A-B/真机门。"

# ---- 前置：产物齐全 + 严格链来源 + SHA 清单 ----
[ -f "$CODE" ] || die "缺 OVMF_CODE.fd: $CODE"
[ -f "$VARS" ] || die "缺 OVMF_VARS.fd: $VARS"
[ -f "$SHELL_EFI" ] || die "缺 Shell.efi（须来自严格链 EDK2 构建）: $SHELL_EFI"
MANIFEST=${AOS_D3_FW_MANIFEST:-$FW_DIR/OVMF.SHA256SUMS}
[ -f "$MANIFEST" ] || die "缺 OVMF.SHA256SUMS（d3-ovmf 构建门产物）: $MANIFEST"

# Shell.efi 必须是 PE32+ EFI 应用，且来自本次严格链构建树或其经 SHA 对账的交付副本
# （A1 sysroot3 并入门会用 AOS_D3_FW_SHELL 指向 /usr/share/aos/firmware/Shell.efi）。
file "$SHELL_EFI" | grep -q 'PE32+ executable (EFI application)' || die "Shell.efi 不是 EFI 应用"
case "$SHELL_EFI" in
    "$EDK2_BUILD/X64/Shell.efi") ;;
    *) [ -n "${AOS_D3_FW_SHELL:-}" ] || die "Shell.efi 路径不在严格链构建树且未显式声明覆盖" ;;
esac

# 校验 OVMF.fd/VARS 与构建门清单一致（防止拿错宿主 OVMF）
( cd "$(dirname "$MANIFEST")" && sha256sum -c "$MANIFEST" ) || die "OVMF 产物 SHA 与构建门清单不符"
CODE_SHA=$(sha256sum "$CODE" | awk '{print $1}')
VARS_SHA=$(sha256sum "$VARS" | awk '{print $1}')
SHELL_SHA=$(sha256sum "$SHELL_EFI" | awk '{print $1}')
vok "A1 产物齐全 + OVMF SHA 对账 + Shell.efi=EFI应用且来自严格链构建树"

# ---- 准备干净运行目录与 ESP ----
rm -rf "$RUN_DIR"; mkdir -p "$ESP/EFI/BOOT"
cp "$SHELL_EFI" "$ESP/EFI/BOOT/BOOTX64.EFI"
printf 'ver\r\necho %s\r\n' 'AOS_UEFI_COLD_BOOT_SHELL_OK' > "$ESP/startup.nsh"
cp "$VARS" "$VARS_COPY"
vok "A2 ESP 就绪（BOOTX64.EFI=严格链 Shell.efi，startup.nsh 输出 AOS 标记）"

# ---- 冷启：q35,smm=on + cpuhp override + pflash 分离 ----
command -v "$AOS_D3_QEMU" >/dev/null 2>&1 || die "找不到 QEMU: $AOS_D3_QEMU"
mkdir -p "$AOS_D3_EVID"
: > "$VERIFY_LOG"
vok "A0 冷启门开始（QEMU $( "$AOS_D3_QEMU" --version | head -1 )）"

set +e
timeout "${AOS_D3_BOOT_TIMEOUT}" "$AOS_D3_QEMU" \
    -machine q35,smm=on -accel tcg -m 512 -display none \
    -qmp "unix:$SOCK,server=on,wait=off" -monitor none \
    -serial "file:$SERIAL" \
    -fw_cfg name=opt/org.tianocore/X-Cpuhp-Bugcheck-Override,string=yes \
    -drive "if=pflash,unit=0,format=raw,readonly=on,file=$CODE" \
    -drive "if=pflash,unit=1,format=raw,file=$VARS_COPY" \
    -drive "file=fat:rw:$ESP,format=raw,if=ide" \
    -nic none > "$RUN_DIR/qemu.stdout" 2>&1
QEMU_RC=$?
set -e
# QEMU 由 timeout 终止属预期（Shell 是交互应用，不会自行退出）；124=超时终止
case "$QEMU_RC" in
    0|124) ;;
    *) die "QEMU 异常退出 rc=$QEMU_RC（见 $RUN_DIR/qemu.stdout）" ;;
esac
rm -f "$SOCK"
vok "A3 QEMU 冷启运行完成（rc=$QEMU_RC，124=timeout 预期终止）"

# ---- 断言：串口必须出现完整引导链 + AOS 标记，且无 deadloop ----
[ -s "$SERIAL" ] || die "串口日志为空：固件未输出（可能未执行）"
grep -q 'BdsDxe: loading Boot' "$SERIAL" || die "A4 无 BdsDxe 加载记录：未到 BDS 阶段"
grep -q 'BdsDxe: starting Boot' "$SERIAL" || die "A4 无 BdsDxe 启动记录"
grep -q 'UEFI Interactive Shell' "$SERIAL" || die "A5 无 Shell banner：Shell.efi 未被加载执行"
grep -q 'EDK II' "$SERIAL" || die "A5 无 EDK II 版本串"
grep -q 'UEFI v2.70' "$SERIAL" || die "A5 无 UEFI 版本串"
grep -q 'AOS_UEFI_COLD_BOOT_SHELL_OK' "$SERIAL" || die "A6 无 AOS 标记：startup.nsh 未真正执行"
if grep -qiE 'CpuDeadLoop|deadloop|no TSEG|cpu hotplug|ASSERT.*failed' "$SERIAL"; then
    die "A7 串口出现死循环/断言失败痕迹"
fi
vok "A4 BDS 加载启动 + A5 Shell banner + A6 AOS 标记 + A7 无 deadloop 全过"

# 从固件视角复核：Shell 输出的 mapping table 证明 ESP 被识别为 FS0:
grep -q 'FS0:' "$SERIAL" || die "A8 无 FS0: 映射：ESP 未被固件识别"
vok "A8 ESP 被固件识别为 FS0:（Sata → MBR → FAT 链路通）"

# ---- PROVENANCE + PASS 标记 ----
{
    printf 'AOS_UEFI_COLDBOOT=1\n'
    printf 'QEMU_VERSION=%s\n' "$( "$AOS_D3_QEMU" --version | head -1 )"
    printf 'QEMU_MACHINE=q35,smm=on\n'
    printf 'QEMU_CPUHP_OVERRIDE=opt/org.tianocore/X-Cpuhp-Bugcheck-Override,string=yes\n'
    printf 'CPUHP_OVERRIDE_REASON=tianocore bug 4250 / QEMU 6.2 CPU hotplug topology; host-bug workaround, not firmware defect\n'
    printf 'BOOT_CODE=if=pflash,unit=0,readonly\n'
    printf 'BOOT_VARS=if=pflash,unit=1,copy\n'
    printf 'PAYLOAD=EFI/BOOT/BOOTX64.EFI (StrictChain Shell.efi)\n'
    printf 'OVMF_CODE_SHA256=%s\n' "$CODE_SHA"
    printf 'OVMF_VARS_SHA256=%s\n' "$VARS_SHA"
    printf 'SHELL_EFI_SHA256=%s\n' "$SHELL_SHA"
    printf 'QEMU_RC=%s\n' "$QEMU_RC"
    printf 'BOOT_MARKER=AOS_UEFI_COLD_BOOT_SHELL_OK\n'
    printf 'SCOPE=QEMU cold boot to UEFI Shell only; no kernel/systemd-boot/A-B/SecureBoot-runtime/real-hardware\n'
} > "$PROV"
cp "$SERIAL" "$AOS_D3_EVID/d3-uefi-coldboot-serial.log"
cp "$RUN_DIR/qemu.stdout" "$AOS_D3_EVID/d3-uefi-coldboot-qemu.stdout"

printf 'D3_UEFI_COLDBOOT_OK\n' >> "$VERIFY_LOG"
grep -qxF 'D3_UEFI_COLDBOOT_OK' "$VERIFY_LOG" || die "A9 缺整行 PASS 标记"

# 证据清单在所有日志写全后统一生成（吸取 A13 自校时序 bug）
( cd "$AOS_D3_EVID" && sha256sum d3-uefi-coldboot.log d3-uefi-coldboot-serial.log \
    d3-uefi-coldboot-qemu.stdout d3-uefi-coldboot-PROVENANCE.txt > D3-UEFI-COLDBOOT.SHA256SUMS ) \
    || die "A10 生成证据清单失败"
( cd "$AOS_D3_EVID" && sha256sum -c D3-UEFI-COLDBOOT.SHA256SUMS >/dev/null ) || die "A10 证据自校失败"

echo "D3_UEFI_COLDBOOT_OK"
say "边界：QEMU 冷启到 UEFI Shell 通过；非内核/systemd-boot/A-B/真机门。"
