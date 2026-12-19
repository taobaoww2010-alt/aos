#!/usr/bin/env bash
# 全链冷启门：严格链 OVMF → UEFI Shell → 内核 EFI stub → initramfs →
# systemd → 登录 → Agent（L3 unit 自动跑四门）。构建机执行。
#
# 与 d3-uefi-coldboot.sh 的区别：那道门只到 Shell；这里从 Shell 继续执行
# bzImage.efi，真引导内核，一路到 systemd + Agent。内核 bzImage 自带
# CONFIG_EFI_STUB（0x3c 处 PE 头偏移），可直接改名 .efi 放 ESP 被固件加载。
#
# 判据（串口全链断言）：
#   固件 SEC/PEI/DXE/BDS → Shell banner → 内核启动（Linux version 6.18.67）
#   → initramfs AOS_MINIMAL_IDENTITY → switch_root → systemd 255
#   → Reached target Multi-User → L3_GUEST_VERIFY_OK（Agent 在 guest 内跑完四门 + 换模型身份强门）
# 边界：QEMU virtio 磁盘路径，非真机；G-L3-2 为换 provider/model 配置强形式（仍离线身份切换、非真权重）。
set -euo pipefail

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
D3_WORK=${AOS_D3_WORK:-/home/ubuntu/aos-bootstrap/live-bootstrap/target/glibc-lab/work/p8-formal-d3-ovmf-20261218-1005}
EDK2_BUILD=$D3_WORK/edk2/Build/OvmfX64/RELEASE_GCC/FV
FW_DIR=$D3_WORK/fw
CODE=$EDK2_BUILD/OVMF_CODE.fd
VARS=$FW_DIR/OVMF_VARS.fd
SHELL_EFI=$D3_WORK/edk2/Build/OvmfX64/RELEASE_GCC/X64/Shell.efi
BUNDLE=${AOS_BUNDLE:-/home/ubuntu/aos-minimal-bundle-v4}
DISK=${AOS_L3_DISK:-$HOME/aos-p8/build/p8-formal/evidence/2026-12-19/l3-runtime-verify/guest/aos-l3.raw}
QEMU=${AOS_QEMU:-qemu-system-x86_64}
RUN=$HERE/run
SERIAL=$HERE/fullchain-serial.log
PROV=$HERE/fullchain-PROVENANCE.txt
BOOT_TIMEOUT=${AOS_BOOT_TIMEOUT:-180}

die() { echo "FULLCHAIN_FAIL: $*" >&2; exit 1; }
ok()  { echo "FULLCHAIN_OK: $*"; }

# ---------- 0. 前置 ----------
for f in "$CODE" "$VARS" "$SHELL_EFI" "$BUNDLE/bzImage" "$BUNDLE/initramfs.cpio" "$DISK"; do
    [ -f "$f" ] || die "缺前置: $f"
done
file "$SHELL_EFI" | grep -q 'PE32+ executable (EFI application)' || die "Shell.efi 非 EFI 应用"
python3 - "$BUNDLE/bzImage" <<'PY' || die "bzImage 无 EFI stub PE 头"
import struct, sys
b = open(sys.argv[1], 'rb').read()
pe = struct.unpack_from('<I', b, 0x3c)[0]
assert b[pe:pe+4] == b'PE\0\0', 'no PE/COFF header at 0x3c offset'
print('bzImage EFI stub PE header OK at', hex(pe))
PY
command -v "$QEMU" >/dev/null || die "找不到 QEMU: $QEMU"

# ---------- 1. ESP 构造 ----------
rm -rf "$RUN"; mkdir -p "$RUN/esp/EFI/BOOT"
cp "$SHELL_EFI" "$RUN/esp/EFI/BOOT/BOOTX64.EFI"
cp "$BUNDLE/bzImage" "$RUN/esp/bzImage.efi"
cp "$BUNDLE/initramfs.cpio" "$RUN/esp/initramfs.cpio"
# initramfs 的 init 只认 root=/dev/vda（显式 switch_root），不可用 UUID
printf 'bzImage.efi initrd=\\initramfs.cpio console=ttyS0 root=/dev/vda rw panic=-1\r\necho AOS_FULLCHAIN_KERNEL_LAUNCHED\r\n' > "$RUN/esp/startup.nsh"
cp "$VARS" "$RUN/OVMF_VARS.fd"
ok "ESP 就绪（Shell.efi + bzImage.efi + initramfs + startup.nsh）"

# ---------- 2. QEMU 冷启 ----------
SOCK=$RUN/qmp.sock
: > "$SERIAL"
set +e
timeout "$BOOT_TIMEOUT" "$QEMU" \
    -machine q35,smm=on -accel tcg -m 1024 -display none \
    -qmp "unix:$SOCK,server=on,wait=off" -monitor none \
    -serial "file:$SERIAL" \
    -fw_cfg name=opt/org.tianocore/X-Cpuhp-Bugcheck-Override,string=yes \
    -drive "if=pflash,unit=0,format=raw,readonly=on,file=$CODE" \
    -drive "if=pflash,unit=1,format=raw,file=$RUN/OVMF_VARS.fd" \
    -drive "file=fat:rw:$RUN/esp,format=raw,if=ide" \
    -drive "file=$DISK,format=raw,if=virtio,snapshot=on" \
    -nic none > "$RUN/qemu.stdout" 2>&1
RC=$?
set -e
rm -f "$SOCK"
case "$RC" in 0|124) ;; *) die "QEMU 异常退出 rc=$RC（见 $RUN/qemu.stdout）" ;; esac
ok "QEMU 冷启完成（rc=$RC）"

# ---------- 3. 全链断言 ----------
[ -s "$SERIAL" ] || die "串口日志为空"
grep -q 'BdsDxe: loading Boot' "$SERIAL" || die "A1 无 BdsDxe 加载：固件未到 BDS"
grep -q 'UEFI Interactive Shell' "$SERIAL" || die "A2 无 Shell banner：固件未引导到 Shell"
grep -q 'Linux version 6.18.67' "$SERIAL" || die "A3 无内核启动：EFI stub 未引导内核"
grep -q 'AOS_MINIMAL_IDENTITY_BEGIN' "$SERIAL" || die "A4 无 initramfs 身份：initrd 未接管"
grep -q 'switch_root' "$SERIAL" || grep -q 'Reached target' "$SERIAL" || die "A5 无 switch_root/systemd：未进 rootfs"
grep -q 'systemd 255' "$SERIAL" || grep -q 'Reached target' "$SERIAL" || die "A6 无 systemd：rootfs 未起 systemd"
grep -q 'L3_GUEST_VERIFY_OK' "$SERIAL" || die "A7 无 L3_GUEST_VERIFY_OK：Agent 未在 guest 内跑完四门"
if grep -qiE 'CpuDeadLoop|ASSERT.*failed|Kernel panic' "$SERIAL"; then
    die "A8 串口出现 deadloop/assert/panic"
fi
ok "A1 固件→A2 Shell→A3 内核→A4 initramfs→A5 rootfs→A6 systemd→A7 Agent 全链断言通过"

# ---------- 4. PROVENANCE ----------
{
    echo "AOS_FULLCHAIN_COLDBOOT=1"
    echo "QEMU_VERSION=$($QEMU --version | head -1)"
    echo "QEMU_MACHINE=q35,smm=on"
    echo "CPUHP_OVERRIDE=opt/org.tianocore/X-Cpuhp-Bugcheck-Override,string=yes"
    echo "OVMF_CODE_SHA256=$(sha256sum "$CODE" | awk '{print $1}')"
    echo "OVMF_VARS_SHA256=$(sha256sum "$VARS" | awk '{print $1}')"
    echo "SHELL_EFI_SHA256=$(sha256sum "$SHELL_EFI" | awk '{print $1}')"
    echo "BZIMAGE_SHA256=$(sha256sum "$BUNDLE/bzImage" | awk '{print $1}')"
    echo "INITRAMFS_SHA256=$(sha256sum "$BUNDLE/initramfs.cpio" | awk '{print $1}')"
    echo "DISK_SHA256=$(sha256sum "$DISK" | awk '{print $1}')"
    echo "BOOT_CMD=bzImage.efi initrd=\\initramfs.cpio console=ttyS0 root=/dev/vda rw panic=-1"
    echo "SCOPE=QEMU full cold chain firmware→kernel→systemd→agent; NOT real hardware"
} > "$PROV"

{
    echo "# 全链冷启验证（严格链 OVMF → 内核 → systemd → Agent）"
    echo
    echo "性质：QEMU 加电冷启，UEFI 固件从 ESP 加载 bzImage.efi（内核 EFI stub），"
    echo "经 initramfs switch_root 到严格链 P7 rootfs，systemd 起 L3 unit，"
    echo "在 guest 内跑 G-L3-1..4 + G-L3-2 换模型身份强门，串口 L3_GUEST_VERIFY_OK。"
    echo "模型身份 A→B 切换（aos-local/Bonsai-2-27B → alt-provider/Trial-7B）后，"
    echo "知识 theme=nord generation 3 与身份 atlas 不变，证明知识属 OS 跨模型持久。"
    echo
    echo "## 串口关键行"
    grep -E 'BdsDxe: starting|UEFI Interactive Shell|Linux version|AOS_MINIMAL_IDENTITY|Reached target|systemd 255|L3_GUEST' "$SERIAL" | sed 's/^/- /' | head -40
    echo
    echo "## 边界"
    echo "- QEMU virtio 磁盘路径，cpuhp override 是宿主 QEMU 6.2 bug 绕过，非真机。"
    echo "- G-L3-2 为换 provider/model 配置（A→B）的强形式，但仍离线身份切换、"
    echo "  非真·换模型权重；A-B/SecureBoot 运行时/真机未验。"
    echo "- 复跑：构建机执行 \`build/p8-formal/evidence/2026-12-19/fullchain-coldboot/fullchain-coldboot.sh\`。"
} > "$HERE/RESULTS.md"

ok "全链冷启门通过，证据见 $HERE/RESULTS.md"
