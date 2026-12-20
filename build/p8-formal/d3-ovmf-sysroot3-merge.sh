#!/bin/bash
# P8 D3 · OVMF 并入 sysroot3 门（A1 收尾）
#
# 目标：把 d3-ovmf.sh 严格链构建门已通过、d3-uefi-coldboot.sh 已实跑过的固件，
#       以 AOS 自有命名空间并入 pass3 sysroot3，使固件成为 sysroot3 的正式交付物，
#       并用「并入后的固件」重新冷启一次，证明交付路径可用（不是只把文件拷进去）。
#
# 为什么需要这一门：OVMF-GATE-SPEC A11 明令「并入 sysroot3 且 G3/G4 通过前不得写
#       D3=B 全链 PASS」。d3-ovmf.sh/d3-uefi-coldboot.sh 的产物一直在 $FW 工作目录，
#       从未进 sysroot3，故 D3 交付口径一直缺这一环。本脚本补齐它。
#
# 目录选择（一手依据见下）：Linux 发行版把 OVMF 放 /usr/share/edk2/ovmf/（Fedora）
#       或 /usr/share/OVMF/（Debian）；AOS 不复用发行版命名空间，使用自有
#       /usr/share/aos/firmware/，避免与 distro 包冲突，且路径可审计。
#
# 铁律：
#   - 只搬严格链本轮产物，绝不拿宿主/发行版 OVMF；源 SHA 必须与构建门清单一致。
#   - 幂等：重复跑不得改变目标字节；目标已存在且 SHA 一致则跳过写入，仅复核。
#   - 不修改内核 bundle、initramfs、systemd 等任何基线；只在 sysroot3 新增 aS 命名空间。
#   - 并入后用 sysroot3 路径的固件跑 QEMU 冷启到 Shell（复用 d3-uefi-coldboot.sh 逻辑），
#     证明「并入后的交付物」可用，而不是「工作目录的原件」可用。
#   - 本机 macOS 无 sysroot3/QEMU，不得在本机运行或宣称 PASS。
set -euo pipefail

die() { printf 'die: %s\n' "$*" >&2; exit 1; }
say() { printf '%s\n' "$*"; }
vok() { printf 'VOK: %s\n' "$*" | tee -a "$VERIFY_LOG"; }

# ---- 变量（显式，拒绝隐式继承）----
: "${AOS_GLIBC_LAB:=${AOS_GLIBC_LAB:-/glibc-lab}}"
LAB="$AOS_GLIBC_LAB"
SYSROOT="$LAB/sysroot3"
# 源目录必须指向「与 2026-12-18 构建门证据 + 冷启门 PROVENANCE 吻合」的那套产物。
# 查证：默认的 p8-formal-d3-ovmf-clean 已被后续探针覆盖（OVMF.fd=1880a865、CODE=3b171990），
# 与证据清单 2601020e / 冷启门 f833254a 不符；p8-formal-d3-ovmf-1030 才是证据对应的原始产物
# （OVMF.fd=2601020e、VARS=5d2ac383、CODE=f833254a、Shell=89ac1302 四个 SHA 全吻合）。
# 故 A1 默认指向 1030，且 M2 强制与证据清单 + 冷启门 PROVENANCE 交叉对账，拿错即 die。
: "${AOS_D3_WORK:=${AOS_D3_WORK:-$LAB/work/p8-formal-d3-ovmf-1030}}"
FW=${AOS_D3_FW:-$LAB/work/p8-formal-d3-ovmf-1030/fw}
FIRMWARE_DEST=${AOS_FIRMWARE_DEST:-$SYSROOT/usr/share/aos/firmware}
EVID=${AOS_D3_EVID:-$(cd "$(dirname "$0")" && pwd)/evidence/$(date +%Y-%m-%d)/ovmf-sysroot3-merge}
QEMU=${AOS_D3_QEMU:-qemu-system-x86_64}
BOOT_TIMEOUT=${AOS_D3_BOOT_TIMEOUT:-70}

EDK2_BUILD=${AOS_D3_EDK2:-$AOS_D3_WORK/edk2}/Build/OvmfX64/RELEASE_GCC
SRC_CODE="$EDK2_BUILD/FV/OVMF_CODE.fd"
SRC_VARS="$FW/OVMF_VARS.fd"
SRC_SHELL="$EDK2_BUILD/X64/Shell.efi"
# 构建门 SHA 清单归档在 D3 证据目录（d3-ovmf.sh 的 A8 产物），不在 FW 工作目录。
SRC_MANIFEST=${AOS_D3_OVMF_MANIFEST:-$(cd "$(dirname "$0")" && pwd)/evidence/2026-12-18/ovmf/OVMF.SHA256SUMS}

VERIFY_LOG="$EVID/merge-verify.log"
PROV="$EVID/merge-PROVENANCE.txt"

mkdir -p "$EVID"
: > "$VERIFY_LOG"

say "D3 OVMF 并入 sysroot3 门：源=$FW → 目标=$FIRMWARE_DEST"
say "边界：本门证明固件进入 sysroot3 且从交付路径可冷启；非内核/systemd/A-B/真机/SecureBoot 门。"

# ---- M1：源产物齐全且来自严格链构建树 ----
[ -f "$SRC_CODE" ] || die "M1 缺 OVMF_CODE.fd: $SRC_CODE"
[ -f "$SRC_VARS" ] || die "M1 缺 OVMF_VARS.fd: $SRC_VARS"
[ -f "$SRC_SHELL" ] || die "M1 缺 Shell.efi: $SRC_SHELL"
[ -f "$SRC_MANIFEST" ] || die "M1 缺构建门 SHA 清单: $SRC_MANIFEST"
file "$SRC_SHELL" | grep -q 'PE32+ executable (EFI application)' || die "M1 Shell.efi 非 EFI 应用"
case "$SRC_SHELL" in "$AOS_D3_WORK"/*) ;; *) die "M1 Shell.efi 不在严格链构建树" ;; esac
vok "M1 源产物齐全（CODE/VARS/Shell.efi）+ Shell.efi=EFI应用且在严格链构建树"

# ---- M2：源 SHA 与构建门清单一致（拒绝拿错/污染产物）----
# 构建门清单只含 OVMF.fd/OVMF_VARS.fd；CODE.fd 与 OVMF.fd 同源，单独与证据目录对账。
( cd "$FW" && sha256sum -c "$SRC_MANIFEST" ) || die "M2 源固件 SHA 与构建门清单不符"
CODE_SHA=$(sha256sum "$SRC_CODE" | awk '{print $1}')
VARS_SHA=$(sha256sum "$SRC_VARS" | awk '{print $1}')
SHELL_SHA=$(sha256sum "$SRC_SHELL" | awk '{print $1}')
# 冷启门 PROVENANCE 里有 CODE/VARS/SHELL 的 SHA，交叉对账（若存在）。
CB_PROV=${AOS_D3_COLDBOOT_PROV:-$(cd "$(dirname "$0")" && pwd)/evidence/2026-12-18/uefi-coldboot/d3-uefi-coldboot-PROVENANCE.txt}
[ -f "$CB_PROV" ] || die "M2 缺冷启门 PROVENANCE: $CB_PROV"
# 逐个字段整行对账（OVMF_CODE/VARS/Shell），拒绝拿被覆盖的构建目录产物。
for kv in "OVMF_CODE_SHA256=$CODE_SHA" "OVMF_VARS_SHA256=$VARS_SHA" "SHELL_EFI_SHA256=$SHELL_SHA"; do
    grep -qxF "$kv" "$CB_PROV" || die "M2 $kv 与冷启门 PROVENANCE 不符（源产物被污染？）"
done
vok "M2 源 SHA（CODE/VARS/Shell）与构建门清单 + 冷启门 PROVENANCE 三向交叉对账全吻合"

# ---- M3：幂等并入 sysroot3（只用 AOS 自有命名空间）----
[ -d "$SYSROOT/usr/share" ] || die "M3 sysroot3/usr/share 不存在: $SYSROOT"
# 拒绝落到发行版命名空间（防污染宿主口径）
case "$FIRMWARE_DEST" in
    "$SYSROOT/usr/share/aos/firmware"|"$SYSROOT/usr/share/aos/firmware/"*) ;;
    *) die "M3 目标路径不是 AOS 自有命名空间: $FIRMWARE_DEST" ;;
esac
mkdir -p "$FIRMWARE_DEST"
for spec in "OVMF_CODE.fd:$SRC_CODE:$CODE_SHA" "OVMF_VARS.fd:$SRC_VARS:$VARS_SHA" "Shell.efi:$SRC_SHELL:$SHELL_SHA"; do
    name=${spec%%:*}; rest=${spec#*:}; src=${rest%%:*}; sha=${rest##*:}
    dst="$FIRMWARE_DEST/$name"
    if [ -f "$dst" ]; then
        dst_sha=$(sha256sum "$dst" | awk '{print $1}')
        [ "$dst_sha" = "$sha" ] || die "M3 目标 $name 已存在且 SHA 不同（$dst_sha != $sha），拒绝覆盖（人工介入）"
        say "M3 $name 已并入且 SHA 一致，跳过写入（幂等）"
    else
        cp "$src" "$dst.tmp" || die "M3 拷贝 $name 失败"
        mv "$dst.tmp" "$dst" || die "M3 原子落位 $name 失败"
        say "M3 并入 $name"
    fi
    [ "$(sha256sum "$dst" | awk '{print $1}')" = "$sha" ] || die "M3 目标 $name 写入后 SHA 不符"
done
vok "M3 三件固件已幂等并入 $FIRMWARE_DEST，目标 SHA 全部复核一致"

# ---- M4：目标清单落盘 + sysroot3 内自校 ----
( cd "$FIRMWARE_DEST" && sha256sum OVMF_CODE.fd OVMF_VARS.fd Shell.efi > AOS-FIRMWARE.SHA256SUMS ) \
    || die "M4 生成目标清单失败"
( cd "$FIRMWARE_DEST" && sha256sum -c AOS-FIRMWARE.SHA256SUMS >/dev/null ) \
    || die "M4 目标清单自校失败"
cp "$FIRMWARE_DEST/AOS-FIRMWARE.SHA256SUMS" "$EVID/"
vok "M4 sysroot3 内 AOS-FIRMWARE.SHA256SUMS 生成并自校通过"

# ---- M5：用并入后的固件从 sysroot3 交付路径冷启到 UEFI Shell ----
# 直接复用已验证的 d3-uefi-coldboot.sh（q35,smm=on + cpuhp override + pflash 分离 +
# timeout/if=ide/完整串口断言），只把 CODE/VARS/SHELL 三个来源指向 sysroot3 交付副本。
# 绝不重写 QEMU 姿势——那只会引入未验证的假绿风险。
CB_SCRIPT=$(cd "$(dirname "$0")" && pwd)/d3-uefi-coldboot.sh
[ -f "$CB_SCRIPT" ] || die "M5 缺已验证冷启脚本: $CB_SCRIPT"
CB_EVID="$EVID/coldboot-from-sysroot3"
AOS_D3_WORK="$AOS_D3_WORK" \
AOS_D3_FW="$FW" \
AOS_D3_EVID="$CB_EVID" \
AOS_D3_QEMU="$QEMU" \
AOS_D3_BOOT_TIMEOUT="$BOOT_TIMEOUT" \
AOS_D3_FW_CODE="$FIRMWARE_DEST/OVMF_CODE.fd" \
AOS_D3_FW_VARS="$FIRMWARE_DEST/OVMF_VARS.fd" \
AOS_D3_FW_SHELL="$FIRMWARE_DEST/Shell.efi" \
AOS_D3_FW_MANIFEST="$FIRMWARE_DEST/AOS-FIRMWARE.SHA256SUMS" \
    bash "$CB_SCRIPT" > "$EVID/merge-coldboot.log" 2>&1 \
    || die "M5 并入后固件冷启门失败（见 $EVID/merge-coldboot.log）"
grep -qxF 'D3_UEFI_COLDBOOT_OK' "$EVID/merge-coldboot.log" \
    || die "M5 冷启脚本未输出整行 PASS 标记"
cp "$CB_EVID/d3-uefi-coldboot-serial.log" "$EVID/merge-coldboot-serial.log" \
    || die "M5 缺冷启串口证据"
grep -q 'UEFI Interactive Shell' "$EVID/merge-coldboot-serial.log" \
    || die "M5 串口未见 UEFI Shell banner"
vok "M5 并入后的固件从 sysroot3 路径冷启到 UEFI Shell（复用已验证冷启门，非工作目录原件）"

# ---- M6：PROVENANCE + 证据自校 ----
{
    echo "# D3 OVMF sysroot3 merge - $(date -u +%Y-%m-%dT%H:%M:%SZ)"
    echo "# SYSROOT=$SYSROOT FIRMWARE_DEST=$FIRMWARE_DEST"
    echo "# source=$FW EDK2_BUILD=$EDK2_BUILD"
    echo "# OVMF_CODE.fd sha256=$CODE_SHA"
    echo "# OVMF_VARS.fd sha256=$VARS_SHA"
    echo "# Shell.efi sha256=$SHELL_SHA"
    echo "# qemu=$($QEMU --version | head -1)"
    echo "# qemu_mode=q35,smm=on + cpuhp-override(host QEMU6.2 bug4250 workaround) + pflash-split"
    echo "# marker=AOS_OVMF_SYSROOT3_MERGE_OK (from sysroot3 firmware, not workdir originals)"
    echo "# boundary: sysroot3 delivered firmware cold-boot only; NOT kernel/systemd/A-B/bare-metal/SecureBoot PASS"
} > "$PROV" || die "M6 写 PROVENANCE 失败"
printf 'D3_OVMF_SYSROOT3_MERGE_OK\n' >> "$VERIFY_LOG"
# 生成可复跑清单（排除自身），再独立自校
( cd "$EVID" && sha256sum merge-verify.log merge-PROVENANCE.txt AOS-FIRMWARE.SHA256SUMS merge-coldboot-serial.log > EVIDENCE.SHA256SUMS )
( cd "$EVID" && sha256sum -c EVIDENCE.SHA256SUMS >/dev/null ) || die "M6 EVIDENCE.SHA256SUMS 自校失败"

echo "D3_OVMF_SYSROOT3_MERGE_OK"
say "边界：仅证明 OVMF 并入 sysroot3 且从交付路径可冷启；内核/systemd/A-B/真机/SecureBoot 未验。"
