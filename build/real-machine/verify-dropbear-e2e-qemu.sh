#!/usr/bin/env bash
# 端到端 SSH 登录验证（构建机执行，零真机风险）。
# 与 verify-tui-network-qemu.sh 的区别：不只看 netstat 监听 :22，而是真正从宿主机
# 用 OpenSSH 客户端经 QEMU user-net hostfwd 握手+认证+执行命令，杜绝
# "监听 22 但握手即断" 这类问题漏到真机（2026-12-22 -E / KEX reset 教训）。
#
# 用法：bash verify-dropbear-e2e-qemu.sh [待测 dropbear 二进制路径]
set -euo pipefail

DROPBEAR_BIN=${1:-/tmp/dropbear-src/dropbear-2026.95/dropbear}
D3=${AOS_D3_WORK:-/home/ubuntu/aos-bootstrap/live-bootstrap/target/glibc-lab/work/p8-formal-d3-ovmf-20261218-1005}
CODE=$D3/edk2/Build/OvmfX64/RELEASE_GCC/FV/OVMF_CODE.fd
VARS=$D3/fw/OVMF_VARS.fd
SDBOOT=${AOS_SDBOOT:-/glibc-lab/work/p5-systemd-boot/build/src/boot/efi/systemd-bootx64.efi}
BUNDLE=${AOS_BUNDLE:-/home/ubuntu/aos-kernel-bundle-fbcon}
INITRD=${AOS_INITRD:-/tmp/aos-realmachine-initrd-v2.cpio}
ROOTFS=${AOS_ROOTFS:-/tmp/aos-realmachine-l3-rootfs-tui}
RUN=${AOS_RUN:-/tmp/aos-dropbear-e2e}
QEMU=${AOS_QEMU:-qemu-system-x86_64}
BOOT_TIMEOUT=${AOS_BOOT_TIMEOUT:-120}
HOSTPORT=${AOS_HOSTPORT:-22222}
SUBDIR=aos-strict-rootfs
PARTNUM=7

die(){ echo "DROPBEAR_E2E_FAIL: $*" >&2; exit 1; }
ok(){ echo "DROPBEAR_E2E_OK: $*"; }

[ -x "$DROPBEAR_BIN" ] || die "缺待测 dropbear: $DROPBEAR_BIN"
for f in "$CODE" "$VARS" "$SDBOOT" "$BUNDLE/bzImage" "$INITRD" "$ROOTFS/AOS_TUI_NETWORK_MANIFEST.txt"; do
  [ -f "$f" ] || die "缺前置: $f"
done

echo "=== 待测 dropbear ==="
sha256sum "$DROPBEAR_BIN"
/glibc-lab/sysroot-p6/lib64/ld-linux-x86-64.so.2 --library-path /glibc-lab/sysroot-p6/usr/lib \
  "$DROPBEAR_BIN" -Q kex 2>&1 | tr '\n' ' '; echo

sudo -n rm -rf "$RUN"; mkdir -p "$RUN"
QROOT=$RUN/rootfs
sudo -n cp -a "$ROOTFS" "$QROOT"

echo "=== [1/4] 注入待测 dropbear + QEMU-only 网络/认证/日志 ==="
# 替换二进制为待测版本
sudo -n install -m755 "$DROPBEAR_BIN" "$QROOT/usr/sbin/dropbear"
# -R 延迟生成主机密钥必须有 /etc/dropbear 目录——这是产物门禁，绝不在 QEMU-only 侧补建
[ -d "$QROOT/etc/dropbear" ] || die "产物缺 /etc/dropbear（-R 生成主机密钥会失败，握手即断）"
# QEMU 用 ttyS0 跑 TUI（真机用 tty1）
sudo -n rm -f "$QROOT/etc/systemd/system/multi-user.target.wants/aos-tui@tty1.service"
sudo -n ln -sf /usr/lib/systemd/system/aos-tui@.service \
  "$QROOT/etc/systemd/system/multi-user.target.wants/aos-tui@ttyS0.service"
sudo -n rm -f "$QROOT/etc/systemd/system/multi-user.target.wants/aos-console.service"
# 生成一次性测试密钥对（公钥注入 guest root，宿主机用私钥免密登录，纯测 KEX+认证+exec）
ssh-keygen -q -t ed25519 -N '' -f "$RUN/testkey"
PUB=$(cat "$RUN/testkey.pub")
sudo -n mkdir -p "$QROOT/root/.ssh"
printf '%s\n' "$PUB" | sudo -n tee "$QROOT/root/.ssh/authorized_keys" >/dev/null
sudo -n chown root:root "$QROOT/root"
sudo -n chown -R root:root "$QROOT/root/.ssh"
sudo -n chmod 700 "$QROOT/root"; sudo -n chmod 700 "$QROOT/root/.ssh"; sudo -n chmod 600 "$QROOT/root/.ssh/authorized_keys"
# QEMU-only: 让 networkd 给 user-net 虚拟网卡 DHCP（QEMU slirp 自带 DHCP 分配 10.0.2.15）
sudo -n tee "$QROOT/etc/systemd/network/10-qemu-net.network" >/dev/null <<'NET'
[Match]
Name=en* eth*

[Network]
DHCP=yes
NET
# 让 dropbear stderr 继承到 console（serial.log 可见 KEX/认证失败原因，不动 ExecStart 参数）
sudo -n mkdir -p "$QROOT/etc/systemd/system/dropbear.service.d"
sudo -n tee "$QROOT/etc/systemd/system/dropbear.service.d/console.conf" >/dev/null <<'UNIT'
[Service]
StandardOutput=inherit
StandardError=inherit
UNIT
# 监听检查（串口可见）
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
ok "QEMU-only 注入完成"

echo "=== [2/4] 造 GPT NVMe 镜像（p$PARTNUM 子目录，复刻真机）==="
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

echo "=== [3/4] 造 ESP（sd-boot + bzImage.efi + initrd + BLS console=ttyS0）==="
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
title AOS Strict TUI e2e SSH verify
version 1
linux /bzImage.efi
initrd /initrd-nvme.cpio
options rw root=/dev/nvme0n1p$PARTNUM aosroot=$SUBDIR console=ttyS0,115200 loglevel=7 panic=-1
EOF
sudo -n umount "$ESPM"
cp "$VARS" "$RUN/OVMF_VARS.fd"
ok "磁盘与 ESP 就绪"

echo "=== [4/4] QEMU 冷启 + 宿主机真实 SSH 登录轮询 ==="
SERIAL=$RUN/serial.log
AOS_CODE="$CODE" AOS_VARS="$VARS" AOS_RUN="$RUN" AOS_TIMEOUT="$BOOT_TIMEOUT" \
AOS_HOSTPORT="$HOSTPORT" AOS_KEY="$RUN/testkey" \
python3 - "$RUN" <<'PYEOF'
import os, sys, time, subprocess, signal
import pexpect
RUN = sys.argv[1]
QEMU = os.environ.get("AOS_QEMU", "qemu-system-x86_64")
CODE = os.environ["AOS_CODE"]
VARS = os.environ["AOS_VARS"]
TIMEOUT = int(os.environ.get("AOS_TIMEOUT", "120"))
HOSTPORT = os.environ.get("AOS_HOSTPORT", "22222")
KEY = os.environ["AOS_KEY"]
SERIAL = f"{RUN}/serial.log"
cmd = [
    QEMU, "-machine", "q35,smm=on", "-accel", "tcg", "-m", "768", "-smp", "2",
    "-nographic", "-serial", f"file:{SERIAL}", "-monitor", "none",
    "-drive", f"if=pflash,format=raw,readonly=on,file={CODE}",
    "-drive", f"if=pflash,format=raw,file={VARS}",
    "-drive", f"file={RUN}/esp.img,format=raw,if=none,id=esp", "-device", "virtio-blk-pci,drive=esp",
    "-drive", f"file={RUN}/nvme-root.img,format=raw,if=none,id=nvm", "-device", "nvme,drive=nvm,serial=aosstrict",
    "-netdev", f"user,id=net0,hostfwd=tcp:127.0.0.1:{HOSTPORT}-:22",
    "-device", "virtio-net-pci,netdev=net0",
    "-fw_cfg", "name=opt/org.tianocore/X-Cpuhp-Bugcheck-Override,string=yes",
    "-no-reboot",
]
proc = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
deadline = time.time() + TIMEOUT
seen_kernel = seen_prompt = seen_listen = False
ssh_ok = False
ssh_out = ""
ssh_probe_started = False
while time.time() < deadline:
    try:
        with open(SERIAL, "rb") as f:
            data = f.read()
    except FileNotFoundError:
        data = b""
    if b"Linux version 6.18.67" in data: seen_kernel = True
    if b"aos>" in data: seen_prompt = True
    if b"SSH_LISTEN_OK" in data: seen_listen = True
    if seen_listen and not ssh_probe_started:
        ssh_probe_started = True
    if seen_listen:
        # 真机登录方式：密码（见安全交接渠道）（sha512crypt）+ 执行命令，端到端验证 KEX+认证+exec
        try:
            child = pexpect.spawn(
                "ssh", ["-p", HOSTPORT,
                        "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null",
                        "-o", "ConnectTimeout=4", "-o", "PubkeyAuthentication=no",
                        "-o", "PreferredAuthentications=password",
                        "root@127.0.0.1", "echo DROPBEAR_E2E_LOGIN_OK; id -u; hostname"],
                timeout=10, encoding="utf-8")
            i = child.expect([r"password:", pexpect.EOF, pexpect.TIMEOUT])
            if i == 0:
                child.sendline("aos")
                j = child.expect(["DROPBEAR_E2E_LOGIN_OK", pexpect.EOF, pexpect.TIMEOUT])
                ssh_out = child.before.strip()
                if j == 0:
                    ssh_ok = True
                    child.close()
                    break
            else:
                ssh_out = child.before.strip()
            child.close()
        except Exception as e:
            ssh_out = str(e)
    if proc.poll() is not None:
        break
    time.sleep(2)
try:
    proc.send_signal(signal.SIGTERM)
    proc.wait(timeout=10)
except Exception:
    try: proc.kill()
    except Exception: pass
print(f"PYDRIVER: kernel={seen_kernel} prompt={seen_prompt} listen={seen_listen} ssh_login={ssh_ok}")
print("PYDRIVER_SSH_OUTPUT:", ssh_out[:500])
if not seen_kernel:
    print("PYDRIVER_FAIL: kernel not started"); sys.exit(1)
if not ssh_ok:
    print("PYDRIVER_FAIL: real SSH login did not succeed")
    try:
        lines = open(SERIAL, "r", errors="replace").read().splitlines()
        print("=== SERIAL TAIL ===")
        print("\n".join(lines[-60:]))
    except Exception:
        pass
    sys.exit(1)
print("PYDRIVER_OK: real SSH handshake + auth + command execution succeeded")
PYEOF
ok "端到端 SSH 登录成功"
echo "DROPBEAR_E2E_RESULT: serial=$SERIAL"
