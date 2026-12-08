#!/bin/bash
# 无 U 盘安装的 QEMU 端到端测试（Linux 构建机上运行，需 root）
#
#   sudo bash build/test-bootstrap.sh prepare   # 造一个 Windows 式 GPT 测试盘
#   sudo bash build/test-bootstrap.sh install   # 引导 live 并无人值守安装到空闲区
#   sudo bash build/test-bootstrap.sh boot      # 启动已安装的 AOS，触发首启清理
#   sudo bash build/test-bootstrap.sh verify    # 离线检查分区与清理日志
#
# 布局：p1 ESP(512M) + p2 data(8G) + 空闲(~34.5G) + p3 AOSLIVE(5G)
# live 内容放在 p3，模拟 Windows 启动器创建的临时分区。

set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
W=${W:-/var/tmp/aos-bootstrap-test}
# ISO 必须显式指定：默认值曾经指向旧包，导致 prepare 用旧 live、install 用新包，
# 测出来的结论对不上。宁可直接报错，也不要偷偷跑旧介质。
ISO=${ISO:-}
if [[ -z $ISO ]]; then
  echo "必须指定 ISO，例如：ISO=$ROOT/build/output/installer/aos-2.0.iso sudo $0 $*" >&2
  ls -1 "$ROOT/build/output/installer"/aos-*.iso 2>/dev/null | sed 's/^/  可用：/' >&2
  exit 2
fi
[[ -f $ISO ]] || { echo "ISO 不存在：$ISO" >&2; exit 2; }
echo "== 使用介质 $(basename "$ISO") sha256=$(sha256sum "$ISO" | cut -c1-12) =="
IMAGES=${IMAGES:-$ROOT/build/output/installer/images}
DISK=$W/disk.raw
VARS=$W/OVMF_VARS.fd
MNT=$W/mnt
VNC=${VNC:-:17}
MEM=${MEM:-4096}
SMP=${SMP:-2}

need_root() {
  [[ $EUID -eq 0 ]] || { echo "请用 root 运行：sudo $0 $*" >&2; exit 1; }
}

qemu() {
  local serial=$1
  local qmp=$2
  local extra=()
  if [[ -e /dev/kvm ]]; then
    extra=(-enable-kvm -cpu host)
  fi
  timeout "${QEMU_TIMEOUT:-2400}" qemu-system-x86_64 \
    -machine q35 -m "$MEM" -smp "$SMP" "${extra[@]}" \
    -drive if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd \
    -drive if=pflash,format=raw,file="$VARS" \
    -drive file="$DISK",format=raw,if=virtio \
    -display none -vnc "$VNC" \
    -serial "file:$serial" \
    -qmp "unix:$qmp,server,nowait" \
    -no-reboot
}

powerdown_after() {
  local qmp=$1
  local secs=$2
  (
    sleep "$secs"
    python3 - "$qmp" <<'PY'
import json, socket, sys, time
sock = sys.argv[1]
s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.settimeout(10)
s.connect(sock)
s.sendall(b'{"execute":"qmp_capabilities"}\n')
time.sleep(0.3)
s.sendall(b'{"execute":"system_powerdown"}\n')
time.sleep(1)
s.close()
PY
  ) &
}

prepare() {
  need_root "$@"
  for l in $(losetup -a 2>/dev/null | awk -F: '/aos-bootstrap-test/ {print $1}'); do
    losetup -d "$l" 2>/dev/null || true
  done
  rm -rf "$W"
  mkdir -p "$MNT/esp" "$MNT/live" "$MNT/iso" "$W/esp"

  echo "== 创建 48G GPT 测试盘 =="
  truncate -s 48GiB "$DISK"
  local loop
  loop=$(losetup -fP --show "$DISK")
  parted -s "$loop" mklabel gpt
  parted -s "$loop" mkpart ESP fat32 1MiB 513MiB
  parted -s "$loop" set 1 esp on
  parted -s "$loop" mkpart data ext4 513MiB 8.5GiB
  parted -s "$loop" mkpart AOSLIVE fat32 43GiB 100%
  partprobe "$loop"
  udevadm settle --timeout=20 || true
  mkfs.vfat -F32 -n ESP "${loop}p1" >/dev/null
  mkfs.ext4 -F -L DATA "${loop}p2" >/dev/null 2>&1
  mkfs.vfat -F32 -n AOSLIVE "${loop}p3" >/dev/null
  mount "${loop}p1" "$MNT/esp"
  mount "${loop}p3" "$MNT/live"

  echo "== 复制 ISO 内容 =="
  mount -o loop,ro "$ISO" "$MNT/iso"
  cp -a "$MNT/iso/." "$MNT/live/"
  umount "$MNT/iso"

  echo "== 写入签名 shim/grub =="
  tar --zstd -xf "$IMAGES/esp.tar.zst" -C "$W/esp"
  mkdir -p "$MNT/live/EFI/fedora" "$MNT/esp/EFI/BOOT"
  cp "$W/esp/EFI/fedora/shimx64.efi" "$MNT/live/EFI/fedora/"
  cp "$W/esp/EFI/fedora/grubx64.efi" "$MNT/live/EFI/fedora/"
  cat > "$MNT/live/EFI/fedora/grub.cfg" <<'EOF'
set timeout=1
set default=0
menuentry 'AOS Installer (auto test)' {
    linux /live/vmlinuz root=live:LABEL=AOSLIVE rd.live.image rd.live.overlay.overlayfs=1 rw console=tty0 console=ttyS0,115200 enforcing=0 aos.disk=/dev/vda aos.user=amy aos.password=<test-password> aos.enc=none aos.poweroff
    initrd /live/initrd.img
}
EOF

  # ESP 默认引导路径：签名 shim -> grub -> 搜索 AOSLIVE -> 加载临时分区的 grub.cfg
  cp "$W/esp/EFI/fedora/shimx64.efi" "$MNT/esp/EFI/BOOT/BOOTX64.EFI"
  cp "$W/esp/EFI/fedora/grubx64.efi" "$MNT/esp/EFI/BOOT/grubx64.efi"
  cat > "$MNT/esp/EFI/BOOT/grub.cfg" <<'EOF'
set timeout=1
set default=0
search --no-floppy --label AOSLIVE --set=root
set prefix=($root)/EFI/fedora
configfile ($root)/EFI/fedora/grub.cfg
EOF

  local p2_start p2_size p3_start
  p2_start=$(parted -s "$DISK" unit s print | awk '$1=="2"{gsub(/s/,"",$2); print $2}')
  p2_size=$(parted -s "$DISK" unit s print | awk '$1=="2"{gsub(/s/,"",$4); print $4}')
  p3_start=$(parted -s "$DISK" unit s print | awk '$1=="3"{gsub(/s/,"",$2); print $2}')
  local free_start=$((p2_start + p2_size))
  local free_size=$((p3_start - free_start))
  echo "free_start=$free_start free_size=$free_size"
  cat > "$MNT/live/aos-bootstrap.conf" <<EOF
AOS_TEMP_LABEL='AOSLIVE'
AOS_FREE_START=$free_start
AOS_FREE_SIZE=$free_size
EOF

  sync
  umount "$MNT/live" "$MNT/esp"
  losetup -d "$loop"

  cp /usr/share/OVMF/OVMF_VARS_4M.fd "$VARS"
  echo "测试盘已就绪：$DISK"
  parted -s "$DISK" unit GiB print
}

install() {
  need_root "$@"
  [[ -f $DISK ]] || { echo "先运行 prepare" >&2; exit 1; }
  echo "== 引导 live 并自动安装 =="
  qemu "$W/console-install.log" "$W/qmp-install"
}

boot() {
  need_root "$@"
  [[ -f $DISK ]] || { echo "先运行 prepare" >&2; exit 1; }
  echo "== 启动已安装的 AOS（等待首启清理）=="
  powerdown_after "$W/qmp-boot" "${BOOT_SECS:-150}"
  qemu "$W/console-boot.log" "$W/qmp-boot"
}

verify() {
  need_root "$@"
  echo "== 分区表 =="
  parted -s "$DISK" unit GiB print
  local loop
  loop=$(losetup -fP --show "$DISK")
  partprobe "$loop" || true
  udevadm settle --timeout=20 || true
  lsblk -o NAME,SIZE,FSTYPE,LABEL,PARTUUID "$loop"
  if blkid "$loop"p3 >/dev/null 2>&1 || blkid -L AOSLIVE >/dev/null 2>&1; then
    echo "FAIL: AOSLIVE 临时分区仍然存在"
  else
    echo "PASS: AOSLIVE 临时分区已删除"
  fi
  local rootpart bootpart
  rootpart=$(lsblk -lnpo NAME,FSTYPE "$loop" | awk '$2=="btrfs"{print $1; exit}')
  bootpart=$(lsblk -lnpo NAME,LABEL "$loop" | awk '$2=="AOSBOOT"{print $1; exit}')
  if [[ -z $rootpart ]]; then
    echo "FAIL: 未找到 btrfs 根分区"
  else
    mkdir -p "$MNT/root"
    mount "$rootpart" "$MNT/root"
    echo "== 根分区容量 =="
    btrfs filesystem usage -T "$MNT/root" | head -8 || true
    local dep
    dep=$(ls -d "$MNT/root"/ostree/deploy/*/deploy/*.0 2>/dev/null | head -1)
    [[ -n $dep && -f $dep/etc/aos/installer-cleanup.conf ]] \
      && echo "FAIL: 清理配置未删除" || echo "PASS: 清理配置已删除"
    if [[ -n $bootpart ]]; then
      mkdir -p "$MNT/boot"
      mount "$bootpart" "$MNT/boot"
      if [[ -f $MNT/boot/aos-installer-cleanup.log ]]; then
        echo "== 清理日志（/boot） =="
        cat "$MNT/boot/aos-installer-cleanup.log"
      else
        echo "WARN: /boot 上没有清理日志"
      fi
      umount "$MNT/boot"
    fi
    if [[ -f $MNT/root/var/log/aos-installer-cleanup.log ]]; then
      echo "== 清理日志（/var/log） =="
      cat "$MNT/root/var/log/aos-installer-cleanup.log"
    fi
    umount "$MNT/root"
  fi
  losetup -d "$loop"
}

case "${1:-}" in
  prepare) prepare "$@" ;;
  install) install "$@" ;;
  boot) boot "$@" ;;
  verify) verify "$@" ;;
  *) echo "用法：sudo $0 {prepare|install|boot|verify}" >&2; exit 2 ;;
esac
