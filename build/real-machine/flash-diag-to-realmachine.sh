#!/usr/bin/env bash
# 诊断版落盘到真机（2026-12-21）：ESP initrd-v3 + rootfs-v2(带启动里程碑 marker)
# + BLS 改指 initrd-v3 + 一次性 BootNext=0002。
# 安全边界：不动 GRUB(0004)/Windows(0003)/BootOrder/分区表；旧 rootfs 保留 .pre-diag；
#           BLS 保留 .pre-diag。回退只需改回 BLS 一行 + 目录名。
# 门卫：必须 AOS_REALMACHINE_FLASH_CONFIRM=YES。
set -euo pipefail
[ "${AOS_REALMACHINE_FLASH_CONFIRM:-}" = YES ] || { echo "REFUSE: need AOS_REALMACHINE_FLASH_CONFIRM=YES" >&2; exit 1; }

IN=/var/home/aos/aos-incoming/strict-p7
ESP=/boot/efi/EFI/aos-strict
BLS=/boot/efi/loader/entries/aos-strict.conf
RF=/boot/aos-strict-rootfs
RF_NEW=/boot/aos-strict-rootfs-diag
RF_OLD=/boot/aos-strict-rootfs-pre-diag
SHA_INITRD=5223bef130f603c74ba3e5c8ee04090f01c970933f37fb7053cf2e455a9780c7
SHA_TAR=940c6fa6b6fb59f095209dae85986cebe0506f044fa5d4f7011532423689aea2

die(){ echo "DIAG_FLASH_FAIL: $*" >&2; exit 1; }
ok(){ echo "DIAG_FLASH_OK: $*"; }

echo "[0/6] SHA 校验产物"
echo "$SHA_INITRD  $IN/aos-realmachine-initrd-v3.cpio" | sha256sum -c - || die "initrd-v3 SHA 不符"
echo "$SHA_TAR  $IN/aos-l3-rootfs-v2.tar" | sha256sum -c - || die "rootfs-v2 SHA 不符"
ok "产物 SHA 对齐"

echo "[1/6] 备份 BLS"
cp -f "$BLS" "$BLS.pre-diag" || die "BLS 备份失败"
ok "BLS 备份 $BLS.pre-diag"

echo "[2/6] 传 initrd-v3 到 ESP（保留 v2）"
cp "$IN/aos-realmachine-initrd-v3.cpio" "$ESP/initrd-v3.cpio" || die "initrd 复制失败"
chmod 600 "$ESP/initrd-v3.cpio"
[ "$(sha256sum "$ESP/initrd-v3.cpio" | cut -d' ' -f1)" = "$SHA_INITRD" ] || die "ESP initrd SHA 不符"
ok "ESP initrd-v3 就位"

echo "[3/6] 解包 rootfs-v2 到临时目录"
rm -rf "$RF_NEW"
mkdir -p "$RF_NEW"
tar -xf "$IN/aos-l3-rootfs-v2.tar" -C "$RF_NEW" || die "rootfs 解包失败"
[ -x "$RF_NEW/sbin/init" ] || die "新 rootfs 无 /sbin/init"
[ -f "$RF_NEW/etc/systemd/system/aos-bootmark.service" ] || die "新 rootfs 无 marker service"
[ -f "$RF_NEW/etc/systemd/system/aos-l3-after.service" ] || die "新 rootfs 无 l3 marker service"
ok "rootfs-v2 解包完成"

echo "[4/6] 原子切换 rootfs"
rm -rf "$RF_OLD"
mv "$RF" "$RF_OLD" || die "旧 rootfs 备份失败"
mv "$RF_NEW" "$RF" || die "新 rootfs 切换失败"
ok "rootfs 切换完成（旧版保留在 $RF_OLD）"

echo "[5/6] BLS 改指 initrd-v3"
sed -i 's|initrd /EFI/aos-strict/initrd-v2.cpio|initrd /EFI/aos-strict/initrd-v3.cpio|' "$BLS"
grep -q 'initrd-v3.cpio' "$BLS" || die "BLS 未更新"
ok "BLS 已改指 initrd-v3"

echo "[6/6] 设 BootNext=0002（不改 BootOrder）"
efibootmgr -n 0002 | tee /tmp/aos-diag-bootnext.txt
grep -q 'BootNext: 0002' /tmp/aos-diag-bootnext.txt || die "BootNext 未设"
ok "BootNext=0002 已设"

echo "=== 最终状态 ==="
efibootmgr | grep -E '^BootNext|^BootCurrent|^BootOrder|^Boot0002|^Boot0004'
echo "--- BLS ---"; cat "$BLS"
echo "--- marker ---"; ls -l "$RF/sbin/init" "$RF/etc/systemd/system/aos-bootmark.service" "$RF/etc/systemd/system/aos-l3-after.service"
echo "DIAG_FLASH_DONE"
