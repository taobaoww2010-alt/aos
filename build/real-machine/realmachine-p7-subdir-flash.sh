#!/usr/bin/env bash
# 真机严格链落盘（不可逆授权门）— 2026-12-21
# 前置：用户已明确授权"写盘 + 改启动顺序 + 真机重启"。未授权禁止运行。
#
# 形态已由 p7-subdir-preflight 在 QEMU 零风险实测通过（P7SUB_OK）。
# 本脚本在真机 aos@192.0.2.113 上执行，做三件事：
#   1) ESP(p1) 新增 /EFI/aos-strict/（sd-boot + bzImage + initrd-v2 + BLS）
#   2) /boot(p7) 新增子目录 /boot/aos-strict-rootfs/（113M L3 rootfs）
#   3) efibootmgr -c 新增一次性启动项 + --bootnext（不改 BootOrder 默认项）
# 不动：分区表、Windows NTFS p3/p4/p5、btrfs /sysroot p8、旧栈 GRUB/ostree 条目。
# 回退：失败下次启动自动回 0004(GRUB)，或 backup 还原 + efibootmgr -o 恢复 BootOrder。
set -euo pipefail

# ---- 必须显式确认，防止误运行 ----
[ "${AOS_REALMACHINE_FLASH_CONFIRM:-}" = "YES" ] || {
    echo "REFUSE: 未授权。真机写盘属不可逆授权门，需显式 AOS_REALMACHINE_FLASH_CONFIRM=YES。" >&2
    exit 1
}

# ---- 严格链产物（从构建机预先传到真机 /var/home/aos/aos-incoming/strict-p7/）----
INCOMING=${AOS_INCOMING:-/var/home/aos/aos-incoming/strict-p7}
BZIMAGE=$INCOMING/bzImage          # SHA ac155380f789...（严格链 base）
SDBOOT=$INCOMING/systemd-bootx64.efi  # 117760B（S5c 严格链）
INITRD=$INCOMING/initrd-v2.cpio    # SHA 22784b90...（bind-mount 修复版）
ROOTFS_TAR=$INCOMING/l3-rootfs.tar # 113M L3 rootfs
EXPECT_BZ=ac155380f7894b312c7085275bdcd4ee0b35f2c96252e47326eb0b80865d5ec7
EXPECT_INITRD=22784b9044dfaa1380465dc112be051db1c63faddbc8f7b5fc04b4cc64a40359

ESP=/boot/efi
BOOT=/boot
STRICT_ESP=$ESP/EFI/aos-strict
STRICT_ROOTFS=$BOOT/aos-strict-rootfs
BACKUP=/var/home/aos/aos-strict-backup-20261221

die(){ echo "FLASH_FAIL: $*" >&2; exit 1; }
ok(){ echo "FLASH_OK: $*"; }

# ---- 0. 前置校验（fail-closed）----
echo "[0/6] 前置校验"
[ "$(id -u)" -eq 0 ] || die "需 root（sudo）"
for f in "$BZIMAGE" "$SDBOOT" "$INITRD" "$ROOTFS_TAR"; do [ -f "$f" ] || die "缺产物: $f"; done
[ -f "$BACKUP/esp-boot-efi.tar.gz" ] || die "缺备份: $BACKUP/esp-boot-efi.tar.gz"
[ "$(sha256sum "$BZIMAGE" | cut -d' ' -f1)" = "$EXPECT_BZ" ] || die "bzImage SHA 不符"
[ "$(sha256sum "$INITRD" | cut -d' ' -f1)" = "$EXPECT_INITRD" ] || die "initrd SHA 不符"
[ -d "$STRICT_ROOTFS" ] && die "$STRICT_ROOTFS 已存在，拒绝覆盖（幂等保护）"
df -P "$BOOT" | awk 'NR==2{exit !($4>200000)}' || die "/boot 空闲不足 200M"
ok "前置校验通过（产物 SHA 对、备份在、目标不存在、空间足）"

# ---- 1. 写 ESP（不覆盖 GRUB BOOTX64.EFI）----
echo "[1/6] 写 ESP: $STRICT_ESP"
install -d -m 0700 "$STRICT_ESP" "$ESP/loader/entries"
install -m 0644 "$SDBOOT" "$STRICT_ESP/systemd-bootx64.efi"
install -m 0644 "$BZIMAGE" "$STRICT_ESP/bzImage.efi"
install -m 0644 "$INITRD" "$STRICT_ESP/initrd-v2.cpio"
cat > "$ESP/loader/entries/aos-strict.conf" <<'EOF'
title AOS Strict (nvme0n1p7)
version 1
linux /EFI/aos-strict/bzImage.efi
initrd /EFI/aos-strict/initrd-v2.cpio
options rw root=/dev/nvme0n1p7 aosroot=aos-strict-rootfs
EOF
ok "ESP 写入完成（sd-boot + bzImage + initrd-v2 + BLS）"

# ---- 2. 写 /boot 子目录 rootfs ----
echo "[2/6] 写 rootfs: $STRICT_ROOTFS"
install -d -m 0755 "$STRICT_ROOTFS"
tar -xf "$ROOTFS_TAR" -C "$STRICT_ROOTFS"
[ -x "$STRICT_ROOTFS/sbin/init" ] || die "rootfs /sbin/init 缺失"
sync
ok "rootfs 写入完成（/sbin/init 在）"

# ---- 3. efibootmgr 新增一次性启动项（不改 BootOrder）----
echo "[3/6] efibootmgr 新增严格链启动项"
# 找到 ESP 所在磁盘（nvme0n1）与分区号 1
BOOTDISK=/dev/$(lsblk -no PKNAME $(findmnt -no SOURCE /boot/efi))
[ -b "$BOOTDISK" ] || die "无法确定 ESP 磁盘: $BOOTDISK"
NEW_DESC="AOS Strict 6.18.67"
# loader 路径用反斜杠（UEFI 约定）
NEW_LOADER="\\EFI\\aos-strict\\systemd-bootx64.efi"
efibootmgr -c -d "$BOOTDISK" -p 1 -L "$NEW_DESC" -l "$NEW_LOADER" | tee "$STRICT_ROOTFS/.efibootmgr-added"
NEW_NUM=$(grep -oE 'Boot[0-9A-F]{4}' "$STRICT_ROOTFS/.efibootmgr-added" | head -1 | sed 's/Boot//')
[ -n "$NEW_NUM" ] || die "未能解析新增 Boot 号"
echo "$NEW_NUM" > "$STRICT_ROOTFS/.strict-bootnum"
# 记录回退基线（若备份里没有）
[ -f "$BACKUP/BootOrder-before.txt" ] || efibootmgr | grep -E '^BootOrder' > "$BACKUP/BootOrder-before.txt"
ok "新增启动项 Boot$NEW_NUM（BootOrder 默认项未改）"

# ---- 4. 设置 --bootnext（一次性，重启后自动清除）----
echo "[4/6] 设置 --bootnext=$NEW_NUM"
efibootmgr -n "$NEW_NUM"
ok "--bootnext 已设为 Boot$NEW_NUM"

# ---- 5. 提示重启（本脚本不自动重启，留给用户确认时机）----
echo "[5/6] 落盘完成。请手动重启验证："
echo "  sudo reboot"
echo "  重启后登录 aos，检查："
echo "    uname -r                    # 期望 6.18.67"
echo "    cat /proc/cmdline           # 期望 root=/dev/nvme0n1p7 aosroot=aos-strict-rootfs"
echo "    查看 L3_GUEST_VERIFY_OK 日志（journalctl 或探针输出）"
ok "落盘阶段完成（未重启）"

# ---- 6. 回退说明 ----
echo "[6/6] 回退路径："
echo "  - 引导失败：下次启动自动回 Boot0004（GRUB 旧栈），--bootnext 已一次性消耗"
echo "  - 需彻底回退：sudo tar -xzf $BACKUP/esp-boot-efi.tar.gz -C / ; 删 $STRICT_ESP/$STRICT_ROOTFS"
echo "  - 恢复 BootOrder：efibootmgr -o <见 $BACKUP/BootOrder-before.txt>"
echo "  - Windows Boot Manager=Boot0003 全程未动"
ok "FLASH COMPLETE: 待用户重启验证"
