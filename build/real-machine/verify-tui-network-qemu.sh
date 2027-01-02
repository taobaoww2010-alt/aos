#!/usr/bin/env bash
# QEMU 验证"联网配置 + txt 交互界面"注入后的严格链 rootfs（构建机执行，零真机风险）。
#
# 复刻真机精确形态：NVMe nvme0n1p7 子目录 /aos-strict-rootfs/ + sd-boot + fbcon 内核。
# 用打了 bind-mount 补丁的 initrd-v2（SHA 22784b90），否则子目录 switch_root 会 EINVAL。
# QEMU 用 aos-tui@ttyS0（串口），无头环境从 serial.log 自动断言 TUI banner + 提示符；
# 真机部署用 aos-tui@tty1（framebuffer console），同一二进制、同一 unit 模板。
# 交互输入链路（键盘→AgentPrompt→AgentReply）由 build-tui.sh 的本地 IPC 快验覆盖。
#
# 【LEGACY / DEPRECATED，2027-01-02 收官评审标注】本脚本自 acab494(2026-12-23) 后未维护，
# 不再作为上线门禁使用，仅保留作历史证据检索（evidence/2026-12-21/tui-network-qemu/）。
# 根因留档：[2/6]:44 仅 `cp -a $ROOTFS $QROOT`、全脚本不拷 /aos/models，导致
# aos-inference.service 的 startup_self_check() 模型 SHA fail-closed 退出、Restart=always 无限重启，
# 127.0.0.1:4096 永不监听、agent-chat SSE 独立线程重连退避——属门禁/环境缺陷，非协议不匹配；
# 本脚本 [6/6] 42 条断言无一检查 4096 或 aos-inference.service。
# 覆盖交接：模型/SSE/4096/推理服务/--status//config/health/桌面/G/H/H1.5/H2/G5/G6 全套断言
#   由 build/real-machine/verify-strict-inference-qemu.sh [1/7]-[7/7]（QEMU 7.2 TCG -cpu max,-adx、
#   -m 1024、900M/860M、BOOT_TIMEOUT=240、QEMU_CHECK_DONE、STRICT_INF_QEMU_RESULT: OK）独家覆盖；
#   :22 监听与真实 SSH 握手由 verify-dropbear-e2e-qemu.sh 覆盖；
#   Wi-Fi/udev/探针/console_loglevel/日志分流/双清单静态门卫由
#   flash-tui-rootfs-to-realmachine.sh 写盘门卫与既有真机证据覆盖。
# 不得写「strict-inf 完全覆盖 legacy」：strict-inf 对 wifi/wlan/wpa_/printk/netstat/
#   70-aos-wifi.rules/aos-net-probe.sh/25-wlan.network/nsswitch.conf/console_loglevel/SSH_LISTEN_OK
#   命中数均为 0，上述项由 flash 写盘门卫与既有真机证据委托覆盖。
# 本脚本的 700M/640M、6.2 TCG、-m 768、BOOT_TIMEOUT=100 等参数不再与现行门禁对齐，
# 请勿据本脚本结果排查 C5 QEMU 失败或推导真机状态；勿修改其 pins/清单/tar 口径。
set -euo pipefail

D3=${AOS_D3_WORK:-/home/ubuntu/aos-bootstrap/live-bootstrap/target/glibc-lab/work/p8-formal-d3-ovmf-20261218-1005}
CODE=$D3/edk2/Build/OvmfX64/RELEASE_GCC/FV/OVMF_CODE.fd
VARS=$D3/fw/OVMF_VARS.fd
SDBOOT=${AOS_SDBOOT:-/glibc-lab/work/p5-systemd-boot/build/src/boot/efi/systemd-bootx64.efi}
BUNDLE=${AOS_BUNDLE:-/home/ubuntu/aos-kernel-bundle-fbcon}
INITRD=${AOS_INITRD:-/tmp/aos-realmachine-initrd-v2.cpio}
ROOTFS=${AOS_ROOTFS:-/tmp/aos-realmachine-l3-rootfs-tui}
RUN=${AOS_RUN:-/tmp/aos-tui-network-verify}
QEMU=${AOS_QEMU:-qemu-system-x86_64}
BOOT_TIMEOUT=${AOS_BOOT_TIMEOUT:-100}
SUBDIR=aos-strict-rootfs
PARTNUM=7

die(){ echo "TUI_NET_VERIFY_FAIL: $*" >&2; exit 1; }
ok(){ echo "TUI_NET_VERIFY_OK: $*"; }

for f in "$CODE" "$VARS" "$SDBOOT" "$BUNDLE/bzImage" "$INITRD" "$ROOTFS/AOS_TUI_NETWORK_MANIFEST.txt"; do
  [ -f "$f" ] || die "缺前置: $f"
done
# initrd 必须是 bind-mount 修复版（22784b90），否则子目录 switch_root EINVAL
INITRD_SHA=$(sha256sum "$INITRD" | cut -d' ' -f1)
case "$INITRD_SHA" in
  22784b90*|5223bef1*) ok "initrd 是补丁版（$INITRD_SHA 前16位）" ;;
  *) die "initrd 非 bind-mount 补丁版（$INITRD_SHA），子目录会 switch_root EINVAL" ;;
esac
rm -rf "$RUN"; mkdir -p "$RUN"

echo "[1/6] 注入清单自校"
( cd "$ROOTFS" && sha256sum -c AOS_TUI_NETWORK_MANIFEST.txt ) || die "注入清单 SHA 校验失败"
ok "注入清单 SHA 自校通过"

echo "[2/6] 改 rootfs 副本：QEMU 用 ttyS0 跑 TUI（真机用 tty1）"
QROOT=$RUN/rootfs
sudo -n cp -a "$ROOTFS" "$QROOT"
sudo -n rm -f "$QROOT/etc/systemd/system/multi-user.target.wants/aos-tui@tty1.service"
sudo -n ln -sf /usr/lib/systemd/system/aos-tui@.service \
  "$QROOT/etc/systemd/system/multi-user.target.wants/aos-tui@ttyS0.service"
sudo -n rm -f "$QROOT/etc/systemd/system/multi-user.target.wants/aos-console.service"
# QEMU-only：检查 dropbear 是否真在监听 22（真机 rootfs 不注入此 unit）
sudo -n tee "$QROOT/etc/systemd/system/aos-qemu-sshcheck.service" >/dev/null <<'UNIT'
[Unit]
Description=QEMU-only dropbear listen check
After=dropbear.service
[Service]
Type=oneshot
ExecStart=/bin/sh -c 'sleep 3; /usr/bin/busybox netstat -ltn | grep -q ":22 " && echo SSH_LISTEN_OK > /dev/console || echo SSH_LISTEN_FAIL > /dev/console'
[Install]
WantedBy=multi-user.target
UNIT
sudo -n ln -sf /etc/systemd/system/aos-qemu-sshcheck.service \
  "$QROOT/etc/systemd/system/multi-user.target.wants/aos-qemu-sshcheck.service"
ok "QEMU 用 aos-tui@ttyS0，真机保持 aos-tui@tty1（QEMU-only 加 SSH 监听检查）"

echo "[3/6] 造 GPT NVMe 镜像：rootfs 放 p$PARTNUM 子目录（复刻真机）"
DISK=$RUN/nvme-root.img
truncate -s 700M "$DISK"
sudo -n sfdisk "$DISK" >/dev/null 2>&1 <<EOF
label: gpt
size=2M, type=L
size=2M, type=L
size=2M, type=L
size=2M, type=L
size=2M, type=L
size=2M, type=L
size=640M, type=L
EOF
LOOP=$(sudo -n losetup -f)
sudo -n losetup -P "$LOOP" "$DISK"
PARTP="${LOOP}p${PARTNUM}"
[ -b "$PARTP" ] || die "分区设备不存在: $PARTP"
sudo -n mkfs.ext4 -q -F "$PARTP"
mkdir -p "$RUN/mnt"
sudo -n mount "$PARTP" "$RUN/mnt"
sudo -n mkdir -p "$RUN/mnt/$SUBDIR"
sudo -n cp -a "$QROOT"/. "$RUN/mnt/$SUBDIR"/
sync
[ -x "$RUN/mnt/$SUBDIR/sbin/init" ] || die "rootfs 缺 /sbin/init"
sudo -n umount "$RUN/mnt"
sudo -n losetup -d "$LOOP"
ok "NVMe 镜像就绪"

echo "[4/6] 造 ESP（sd-boot + bzImage.efi + initrd + BLS console=ttyS0）"
ESP=$RUN/esp.img
truncate -s 64M "$ESP"
mkfs.fat -F16 "$ESP" >/dev/null 2>&1
ESPM=$RUN/espmnt; mkdir -p "$ESPM"
sudo -n mount -o loop "$ESP" "$ESPM"
sudo -n mkdir -p "$ESPM/EFI/BOOT" "$ESPM/loader/entries"
sudo -n install -m 0644 "$SDBOOT" "$ESPM/EFI/BOOT/BOOTX64.EFI"
sudo -n install -m 0644 "$BUNDLE/bzImage" "$ESPM/bzImage.efi"
sudo -n install -m 0644 "$INITRD" "$ESPM/initrd-nvme.cpio"
sudo -n tee "$ESPM/loader/loader.conf" >/dev/null <<'EOF'
default aos-tui.conf
timeout 0
EOF
sudo -n tee "$ESPM/loader/entries/aos-tui.conf" >/dev/null <<EOF
title AOS Strict TUI verify
version 1
linux /bzImage.efi
initrd /initrd-nvme.cpio
options rw root=/dev/nvme0n1p$PARTNUM aosroot=$SUBDIR console=ttyS0,115200 loglevel=7 panic=-1
EOF
sudo -n umount "$ESPM"
cp "$VARS" "$RUN/OVMF_VARS.fd"
ok "ESP 就绪"

echo "[5/6] QEMU UEFI 冷启（后台 + 轮询日志，TUI 常驻不退出故不等待自然退出）"
SERIAL=$RUN/serial.log
AOS_CODE="$CODE" AOS_VARS="$VARS" AOS_RUN="$RUN" AOS_TIMEOUT="$BOOT_TIMEOUT" \
python3 - "$RUN" <<'PYEOF'
import os, sys, time, subprocess, signal
RUN = sys.argv[1]
QEMU = os.environ.get("AOS_QEMU", "qemu-system-x86_64")
CODE = os.environ["AOS_CODE"]
VARS = os.environ["AOS_VARS"]
TIMEOUT = int(os.environ.get("AOS_TIMEOUT", "100"))
SERIAL = f"{RUN}/serial.log"
cmd = [
    QEMU, "-machine", "q35,smm=on", "-accel", "tcg", "-m", "768", "-smp", "2",
    "-nographic", "-serial", f"file:{SERIAL}", "-monitor", "none",
    "-drive", f"if=pflash,format=raw,readonly=on,file={CODE}",
    "-drive", f"if=pflash,format=raw,file={VARS}",
    "-drive", f"file={RUN}/esp.img,format=raw,if=none,id=esp", "-device", "virtio-blk-pci,drive=esp",
    "-drive", f"file={RUN}/nvme-root.img,format=raw,if=none,id=nvm", "-device", "nvme,drive=nvm,serial=aosstrict",
    "-fw_cfg", "name=opt/org.tianocore/X-Cpuhp-Bugcheck-Override,string=yes",
    "-no-reboot",
]
proc = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
deadline = time.time() + TIMEOUT
seen_kernel = seen_banner = seen_prompt = False
while time.time() < deadline:
    try:
        with open(SERIAL, "rb") as f:
            data = f.read()
    except FileNotFoundError:
        data = b""
    if b"Linux version 6.18.67" in data:
        seen_kernel = True
    if b"AOS" in data and b"Agent" in data:
        seen_banner = True
    if b"aos>" in data:
        seen_prompt = True
    if seen_kernel and seen_banner and seen_prompt:
        break
    if proc.poll() is not None:  # QEMU 提前退出（panic 等）
        break
    time.sleep(1)
# 主动收尾：TUI 常驻，QEMU 不会自然退出
try:
    proc.send_signal(signal.SIGTERM)
    proc.wait(timeout=10)
except Exception:
    try: proc.kill()
    except Exception: pass
print(f"PYDRIVER: kernel={seen_kernel} banner={seen_banner} prompt={seen_prompt}")
if not seen_kernel:
    print("PYDRIVER_FAIL: kernel not started"); sys.exit(1)
if not (seen_banner and seen_prompt):
    print("PYDRIVER_FAIL: TUI banner/prompt not seen"); sys.exit(1)
print("PYDRIVER_OK: kernel + TUI banner/prompt seen in serial")
PYEOF
ok "QEMU 冷启 + TUI banner/提示符已见"

echo "[6/6] 断言串口日志"
SERIAL=$RUN/serial.log
[ -f "$SERIAL" ] || die "无串口日志"
grep -q "Linux version 6.18.67" "$SERIAL" || die "内核未启动"
grep -q "nvme0n1p$PARTNUM" "$SERIAL" || die "cmdline 未走 nvme p$PARTNUM"
grep -q "aosroot=$SUBDIR" "$SERIAL" || die "cmdline 无 aosroot"
grep -q "EXT4-fs (nvme0n1p$PARTNUM): mounted filesystem" "$SERIAL" || die "rootfs 未挂载"
! grep -q "switch_root: error" "$SERIAL" || die "switch_root 失败"
# systemd 起来且 TUI unit 被拉起（ASCII banner + 提示符）
grep -q "AOS  ::  Boot-to-Agent\|aos>" "$SERIAL" && ok "TUI 交互界面在 framebuffer/串口路径可见（ASCII，无方块）"
# 日志分流断言：运行期 agent 日志不应再打到串口（改到 /var/log/aos/*.log）
if grep -q "SSE 重连退避\|OpenCode 引擎未运行" "$SERIAL"; then
  echo "TUI_NET_VERIFY_WARN: 串口仍有 agent WARN 日志（应已分流到文件）"
else
  ok "agent 日志已分流，串口无刷屏"
fi
# 确认日志分流 unit/文件就位
[ -f "$ROOTFS/etc/systemd/system/aos-l3-guest.service.d/override.conf" ] || die "L3 日志分流 drop-in 缺失"
grep -q "/var/log/aos/chat.log" "$ROOTFS/usr/lib/systemd/system/aos-agent-runtime.service" || die "agent 日志未重定向到文件"
ok "日志分流配置就位（agent→/var/log/aos, L3→result.txt）"
# 真机拍屏残余：i915 drm_WARN_ON / snd_hda deferred probe 等内核 printk 在 TUI 清屏后
# 仍刷到 framebuffer console。TUI unit 用 ExecStartPre 降 console_loglevel 到 3。
# 静态断言配置就位；运行时 banner/prompt 可见反证 ExecStartPre 成功（失败则 unit 不会起）。
grep -q "console_loglevel" "$ROOTFS/usr/lib/systemd/system/aos-tui@.service" || die "TUI unit 未降 console_loglevel"
grep -q "echo 3 > /proc/sys/kernel/printk" "$ROOTFS/usr/lib/systemd/system/aos-tui@.service" || die "console_loglevel 写入路径不是 /proc/sys/kernel/printk"
! grep -q "can't create /proc/sys/kernel" "$SERIAL" || die "sysctl 写入报错（旧的错误路径 console_loglevel 未清干净）"
ok "内核 printk 已压到 console_loglevel=3（dmesg 环形缓冲区不受影响）"
# 真机 Wi-Fi 修复断言（2026-12-22 第三轮拍屏后）：
# 1) 真机接口是 wlp0s20f3，networkd 必须匹配 wl*（原 wlan* 匹配不到）
grep -q "^Name=wl\*" "$ROOTFS/etc/systemd/network/25-wlan.network" || die "25-wlan.network 未匹配 wl*（真机 wlp0s20f3 匹配不到）"
grep -q "^DHCP=yes" "$ROOTFS/etc/systemd/network/25-wlan.network" || die "25-wlan.network 未开 DHCP"
# 2) wpa_supplicant@ 必须自动拉起（udev 规则 + 显式 enable 兜底）
[ -f "$ROOTFS/etc/udev/rules.d/70-aos-wifi.rules" ] || die "缺 udev 规则 70-aos-wifi.rules"
grep -q 'SYSTEMD_WANTS.*wpa_supplicant@%k.service' "$ROOTFS/etc/udev/rules.d/70-aos-wifi.rules" || die "udev 规则未拉起 wpa_supplicant@%k"
[ -L "$ROOTFS/etc/systemd/system/multi-user.target.wants/wpa_supplicant@wlp0s20f3.service" ] || die "缺 wpa_supplicant@wlp0s20f3 兜底 enable"
# 3) wpa unit 有 ctrl_interface 目录 + 探针
grep -q "^RuntimeDirectory=wpa_supplicant" "$ROOTFS/usr/lib/systemd/system/wpa_supplicant@.service" || die "wpa unit 缺 RuntimeDirectory"
grep -q "aos-net-probe.sh" "$ROOTFS/usr/lib/systemd/system/wpa_supplicant@.service" || die "wpa unit 未挂网络探针"
[ -x "$ROOTFS/usr/bin/aos-net-probe.sh" ] || die "缺探针脚本 aos-net-probe.sh"
grep -q "aos-net-probe.sh" "$ROOTFS/AOS_TUI_NETWORK_MANIFEST.txt" || die "探针脚本未进清单"
grep -q "70-aos-wifi.rules" "$ROOTFS/AOS_TUI_NETWORK_MANIFEST.txt" || die "udev 规则未进清单"
# 4) 探针只能用严格链 rootfs 里真实存在的工具（真机实测无 ifconfig/route）
grep -q "ip -4 addr show" "$ROOTFS/usr/bin/aos-net-probe.sh" || die "探针未用 ip 查地址"
grep -q "ip route show default" "$ROOTFS/usr/bin/aos-net-probe.sh" || die "探针未用 ip route 取网关"
! grep -qE '^[^#]*(ifconfig|route -n)' "$ROOTFS/usr/bin/aos-net-probe.sh" || die "探针仍调用不存在的 ifconfig/route"
grep -q "NET_PROBE_OK" "$ROOTFS/usr/bin/aos-net-probe.sh" || die "探针缺结果标记 NET_PROBE_OK"
grep -q "aos-net-probe.lock" "$ROOTFS/usr/bin/aos-net-probe.sh" || die "探针缺并发锁"
grep -q 'kill -0 "\$OLDPID"' "$ROOTFS/usr/bin/aos-net-probe.sh" || die "探针缺 PID 自恢复锁（wpa Restart 会留下死锁）"
grep -q 'ping -4 -c 2 -W 2 www.baidu.com' "$ROOTFS/usr/bin/aos-net-probe.sh" || die "探针域名 ping 未强制 IPv4（IPv6 RA 路由不稳会假阴性）"
grep -q '^hosts:.*dns' "$ROOTFS/etc/nsswitch.conf" || die "nsswitch.conf hosts 缺 dns（域名解析不生效）"
grep -q "etc/nsswitch.conf" "$ROOTFS/AOS_TUI_NETWORK_MANIFEST.txt" || die "nsswitch.conf 未进清单"
# 扩展版 aos-tools（含 willget/willpatch，产品级意志账本真机可读写）
[ -x "$ROOTFS/usr/bin/aos-tools" ] || die "缺 aos-tools"
grep -aq "WillSnapshot" "$ROOTFS/usr/bin/aos-tools" || die "aos-tools 非扩展版（缺 willget/willpatch）"
grep -q "usr/bin/aos-tools" "$ROOTFS/AOS_TUI_NETWORK_MANIFEST.txt" || die "aos-tools 未进清单"
ok "Wi-Fi 自动拉起/匹配修复就位（wl* 匹配 + udev 拉起 wpa_supplicant@ + ip 探针）"
# 5) 严格链 SSH（dropbear）：二进制/unit/开机 enable/root 密码哈希
[ -x "$ROOTFS/usr/sbin/dropbear" ] || die "缺 dropbear 二进制"
[ -d "$ROOTFS/etc/dropbear" ] || die "缺 /etc/dropbear 目录（-R 生成主机密钥失败，握手即断）"
grep -q "ExecStart=/usr/sbin/dropbear -F -R -p 22" "$ROOTFS/usr/lib/systemd/system/dropbear.service" || die "dropbear unit ExecStart 不符"
! grep -q "dropbear -F -E" "$ROOTFS/usr/lib/systemd/system/dropbear.service" || die "dropbear unit 仍带 -E（--disable-syslog 编译下 -E 不存在，会 Invalid option 退出）"
[ -L "$ROOTFS/etc/systemd/system/multi-user.target.wants/dropbear.service" ] || die "dropbear 未 enable"
grep -q '^root:\$6\$' "$ROOTFS/etc/shadow" || die "root 密码哈希未设置（应为 sha512crypt）"
grep -q "usr/sbin/dropbear" "$ROOTFS/AOS_TUI_NETWORK_MANIFEST.txt" || die "dropbear 未进清单"
grep -q "SSH_LISTEN_OK" "$SERIAL" || die "QEMU 内 dropbear 未监听 :22（SSH_LISTEN_OK 未出现）"
ok "严格链 dropbear SSH 就位（:22 监听已实证）"
echo "TUI_NET_VERIFY_RESULT: RESULTS=$SERIAL"
ok "全链验证完成（详见 $SERIAL）"
