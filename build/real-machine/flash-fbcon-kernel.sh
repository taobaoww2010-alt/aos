#!/usr/bin/env bash
# 真机写盘：替换 ESP 的 bzImage.efi 为带 fbcon 的新内核（2026-12-21，方案 A）
# 安全边界：
#   - 旧内核 ac155380 备份为 bzImage.efi.pre-fbcon（一键回退）
#   - 不动 GRUB(0004)/Windows(0003)/BootOrder/分区表/rootfs/initrd
#   - BootNext=0002 一次性，失败自动回落旧栈
#   - 门卫：AOS_REALMACHINE_FLASH_CONFIRM=YES
# 双重验证：initrd-v3 埋点写 AOS_STRICT_DIAG.txt（含 dmesg），本次应能看到 efifb/fbcon 行。
set -euo pipefail
[ "${AOS_REALMACHINE_FLASH_CONFIRM:-}" = YES ] || { echo "REFUSE: need AOS_REALMACHINE_FLASH_CONFIRM=YES" >&2; exit 1; }

IN=/var/home/aos/aos-incoming/strict-p7
ESP=/boot/efi/EFI/aos-strict
NEW_SHA=22a7f35e69ae5ff9df9c39778feed04839f8bce18a0ce0bb30ed43e544246c97
OLD_SHA=ac155380f7894b312c7085275bdcd4ee0b35f2c96252e47326eb0b80865d5ec7
BACKUP=/var/home/aos/aos-strict-backup-20261221

die(){ echo "FBCON_FLASH_FAIL: $*" >&2; exit 1; }
ok(){ echo "FBCON_FLASH_OK: $*"; }

echo "[0/5] 校验新内核 SHA + 前置"
[ -f "$IN/bzImage-fbcon" ] || die "新内核未传到真机"
[ "$(sha256sum "$IN/bzImage-fbcon" | cut -d' ' -f1)" = "$NEW_SHA" ] || die "新内核 SHA 不符"
[ "$(sha256sum "$ESP/bzImage.efi" | cut -d' ' -f1)" = "$OLD_SHA" ] || die "当前 ESP 内核非预期基线 ac155380（可能被改过，停止）"
ok "SHA 校验通过（新 22a7f35e / 旧 ac155380）"

echo "[1/5] 备份旧内核（一键回退）"
cp -f "$ESP/bzImage.efi" "$ESP/bzImage.efi.pre-fbcon"
[ "$(sha256sum "$ESP/bzImage.efi.pre-fbcon" | cut -d' ' -f1)" = "$OLD_SHA" ] || die "备份失败"
ok "旧内核备份 → bzImage.efi.pre-fbcon"

echo "[2/5] 替换 ESP 内核"
cp "$IN/bzImage-fbcon" "$ESP/bzImage.efi"
chmod 600 "$ESP/bzImage.efi"
[ "$(sha256sum "$ESP/bzImage.efi" | cut -d' ' -f1)" = "$NEW_SHA" ] || die "替换后 SHA 不符"
ok "ESP bzImage.efi 已换为 fbcon 内核 22a7f35e"

echo "[3/5] 清空历史诊断文件（确保本次埋点干净）"
rm -f /boot/AOS_STRICT_DIAG.txt
ok "诊断文件已清空"

echo "[4/5] 设 BootNext=0002（一次性，不改 BootOrder）"
efibootmgr -n 0002 | tee /tmp/aos-fbcon-bootnext.txt
grep -q 'BootNext: 0002' /tmp/aos-fbcon-bootnext.txt || die "BootNext 未设"
ok "BootNext=0002"

echo "[5/5] 最终状态"
efibootmgr | grep -E '^BootNext|^BootCurrent|^BootOrder|^Boot0002|^Boot0003|^Boot0004'
echo "--- BLS ---"; cat /boot/efi/loader/entries/aos-strict.conf
echo "--- ESP kernels ---"; sha256sum "$ESP/bzImage.efi" "$ESP/bzImage.efi.pre-fbcon"
echo "FBCON_FLASH_DONE"
