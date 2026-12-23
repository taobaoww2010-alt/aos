#!/usr/bin/env bash
# 真机写盘：把注入了 aos-tui + 联网配置 + AX211 固件的 rootfs 换到
# /boot/aos-strict-rootfs（NVMe p7 子目录），让 aos-tui@tty1 在真机屏幕生效。
#
# 安全边界（与 fbcon 写盘同款）：
#   - 旧 rootfs 备份为 /boot/aos-strict-rootfs.pre-tui-wifi（一键回退）
#     保留 .pre-tui / .pre-tui-display / .pre-tui-loglevel 不动，
#     回退链：.pre-tui → .pre-tui-display → .pre-tui-loglevel → .pre-tui-wifi → 当前
#   - 不动 ESP 内核/initrd/BLS/GRUB(0004)/Windows(0003)/BootOrder/分区表
#   - BootNext=0002 一次性，失败自动回落旧栈
#   - 门卫：AOS_REALMACHINE_FLASH_CONFIRM=YES
# 在真机上以 aos 用户执行（内部 sudo），全程不自动重启。
set -euo pipefail
[ "${AOS_REALMACHINE_FLASH_CONFIRM:-}" = YES ] || { echo "REFUSE: need AOS_REALMACHINE_FLASH_CONFIRM=YES" >&2; exit 1; }

IN=/var/home/aos/aos-incoming/strict-tui/rootfs-tui.tar
TAR_SHA=3239510b404213ebe9c3fc963ef4409617d4e9b861ca5a4ea24c1c2ae2d957d9
ROOT=/boot/aos-strict-rootfs
BACKUP=/boot/aos-strict-rootfs.pre-tui-wifi
STAGE=/boot/.aos-strict-rootfs.tui-new
SUDO_PW="${AOS_SUDO_PW:?set AOS_SUDO_PW}"
su_run(){ echo "$SUDO_PW" | sudo -S -p "" "$@"; }

die(){ echo "TUI_FLASH_FAIL: $*" >&2; exit 1; }
ok(){ echo "TUI_FLASH_OK: $*"; }

echo "[0/6] 前置校验"
[ -f "$IN" ] || die "rootfs tar 未传到真机: $IN"
[ "$(su_run sha256sum "$IN" | cut -d' ' -f1)" = "$TAR_SHA" ] || die "rootfs tar SHA 不符"
[ -d "$ROOT" ] || die "当前 strict rootfs 不存在: $ROOT"
[ -x "$ROOT/sbin/init" ] || die "当前 rootfs 缺 sbin/init（状态异常，停止）"
# p7 只有 974M，多个备份并存时会被占满导致 tar 解包失败（2026-12-22 实测）
AVAIL_KB=$(df -Pk /boot | awk 'NR==2{print $4}')
[ "$AVAIL_KB" -ge 204800 ] || die "p7 /boot 可用空间不足 200M（当前 ${AVAIL_KB}KB），请先清理旧备份"
# 确认当前引导栈是旧栈（不允许在严格链运行时写自己的 rootfs）
CUR=$(su_run efibootmgr 2>/dev/null | grep -oP 'BootCurrent: \K[0-9A-F]+' || true)
[ "$CUR" = "0004" ] || die "BootCurrent=$CUR 非旧栈 0004（可能在严格链运行时，停止）"
ok "SHA 一致、当前旧栈 0004、rootfs 就位"

echo "[1/6] 备份当前 rootfs → $BACKUP"
su_run rm -rf "$BACKUP"
su_run cp -a "$ROOT" "$BACKUP"
[ -x "$BACKUP/sbin/init" ] || die "备份失败"
ok "备份完成：$BACKUP"

echo "[2/6] 解包新 rootfs 到 staging"
su_run rm -rf "$STAGE"
su_run mkdir -p "$STAGE"
su_run tar -xf "$IN" -C "$STAGE"
[ -x "$STAGE/sbin/init" ] || die "新 rootfs 缺 sbin/init"
[ -x "$STAGE/usr/bin/aos-tui" ] || die "新 rootfs 缺 aos-tui"
[ -f "$STAGE/usr/lib/firmware/iwlwifi-so-a0-gf-a0-89.ucode" ] || die "新 rootfs 缺 AX211 固件"
grep -q 'echo 3 > /proc/sys/kernel/printk' "$STAGE/usr/lib/systemd/system/aos-tui@.service" || die "新 rootfs 未压制内核 console 日志"
# Wi-Fi 修复门卫（接口名匹配 + udev 自动拉起 + 探针）
grep -q '^Name=wl\*' "$STAGE/etc/systemd/network/25-wlan.network" || die "25-wlan.network 未匹配 wl*"
grep -q 'DHCP=yes' "$STAGE/etc/systemd/network/25-wlan.network" || die "25-wlan.network 缺 DHCP=yes"
grep -q 'SYSTEMD_WANTS.*wpa_supplicant@%k.service' "$STAGE/etc/udev/rules.d/70-aos-wifi.rules" || die "缺 Wi-Fi udev 自动拉起规则"
[ -x "$STAGE/usr/bin/aos-net-probe.sh" ] || die "缺网络探针脚本"
[ -L "$STAGE/etc/systemd/system/multi-user.target.wants/wpa_supplicant@wlp0s20f3.service" ] || die "wpa_supplicant@wlp0s20f3 未 enable"
grep -q 'RuntimeDirectory=wpa_supplicant' "$STAGE/usr/lib/systemd/system/wpa_supplicant@.service" || die "wpa unit 缺 RuntimeDirectory"
grep -q 'aos-net-probe.sh' "$STAGE/usr/lib/systemd/system/wpa_supplicant@.service" || die "wpa unit 缺探针钩子"
grep -q 'ip -4 addr show' "$STAGE/usr/bin/aos-net-probe.sh" || die "探针未用 ip（rootfs 无 ifconfig/route）"
! grep -qE '^[^#]*(ifconfig|route -n)' "$STAGE/usr/bin/aos-net-probe.sh" || die "探针仍调用不存在的 ifconfig/route"
grep -q 'kill -0 "\$OLDPID"' "$STAGE/usr/bin/aos-net-probe.sh" || die "探针缺 PID 自恢复锁"
grep -q 'ping -4 -c 2 -W 2 www.baidu.com' "$STAGE/usr/bin/aos-net-probe.sh" || die "探针域名 ping 未强制 IPv4"
grep -q '^hosts:.*dns' "$STAGE/etc/nsswitch.conf" || die "nsswitch.conf hosts 缺 dns（域名解析不生效）"
[ -x "$STAGE/usr/bin/aos-tools" ] || die "缺 aos-tools"
grep -aq 'WillSnapshot' "$STAGE/usr/bin/aos-tools" || die "aos-tools 非扩展版（缺 willget/willpatch）"
# 严格链 SSH（dropbear）门卫：二进制/unit/enable/root 哈希/无 -E
[ -x "$STAGE/usr/sbin/dropbear" ] || die "新 rootfs 缺 dropbear"
[ -d "$STAGE/etc/dropbear" ] || die "新 rootfs 缺 /etc/dropbear 目录（-R 生成主机密钥失败，SSH 握手即断）"
grep -q 'ExecStart=/usr/sbin/dropbear -F -R -p 22' "$STAGE/usr/lib/systemd/system/dropbear.service" || die "dropbear unit ExecStart 不符"
! grep -q 'dropbear -F -E' "$STAGE/usr/lib/systemd/system/dropbear.service" || die "dropbear unit 仍带 -E"
[ -L "$STAGE/etc/systemd/system/multi-user.target.wants/dropbear.service" ] || die "dropbear 未 enable"
grep -q '^root:\$6\$' "$STAGE/etc/shadow" || die "root 密码哈希未设置"
# 清单 SHA 自校
( cd "$STAGE" && su_run sha256sum -c AOS_TUI_NETWORK_MANIFEST.txt ) || die "新 rootfs 清单 SHA 校验失败"
ok "新 rootfs 解包 + 清单自校通过（含 aos-tui + 固件）"

echo "[3/6] 原子切换 rootfs"
# 先把旧的挪走（保留 BACKUP），再把 staging 移到 ROOT
su_run mv "$ROOT" "$ROOT.pre-swap-old"
if su_run mv "$STAGE" "$ROOT"; then
  su_run rm -rf "$ROOT.pre-swap-old"
else
  # 回滚
  su_run mv "$ROOT.pre-swap-old" "$ROOT"
  die "切换失败，已回滚"
fi
[ -x "$ROOT/usr/bin/aos-tui" ] || die "切换后 aos-tui 缺失"
ok "rootfs 已切换为 TUI 版"

echo "[4/6] 确认系统 unit 未受影响（ESP 内核/initrd/BLS 不动）"
su_run sha256sum /boot/efi/EFI/aos-strict/bzImage.efi /boot/efi/EFI/aos-strict/initrd-v3.cpio 2>/dev/null || true
echo "--- BLS ---"
su_run cat /boot/efi/loader/entries/aos-strict.conf 2>/dev/null || true

echo "[5/6] 设 BootNext=0002（一次性，不改 BootOrder/Windows）"
su_run efibootmgr -n 0002 | tee /tmp/aos-tui-bootnext.txt
grep -q 'BootNext: 0002' /tmp/aos-tui-bootnext.txt || die "BootNext 未设"
ok "BootNext=0002"

echo "[6/6] 最终状态"
su_run efibootmgr | grep -E '^BootNext|^BootCurrent|^BootOrder|^Boot0002|^Boot0003|^Boot0004'
echo "--- rootfs ---"
su_run ls -ld "$ROOT" "$BACKUP"
echo "--- TUI 件 ---"
su_run ls -la "$ROOT/usr/bin/aos-tui" "$ROOT/usr/lib/systemd/system/aos-tui@.service"
echo "TUI_FLASH_DONE"
echo "回退：重启回旧栈后，sudo rm -rf $ROOT && sudo mv $BACKUP $ROOT && sudo efibootmgr -n 0004（或直接 BootNext 回落）"
