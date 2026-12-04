#!/bin/bash
# 构建 AOS 安装介质：可直接写入 U 盘/光盘的自启动介质（Omarchy 式）
#
# 两种产物：
#   OUTPUT=iso（默认）：aos-1.1.iso —— ISO9660 + squashfs live 根，Etcher/Rufus/dd 写入
#   OUTPUT=img：aos-1.1-installer.img —— GPT 磁盘镜像（旧方式，保留用于调试）
#
# ISO 结构：
#   /LiveOS/squashfs.img             最小 live 根（安装器 + 分区/写盘工具）
#   /live/vmlinuz, /live/initrd.img  内核与 initramfs
#   /images/root.img.zst             预装根分区镜像（安装时 zstd | dd 直写）
#   /images/esp.tar.zst              ESP 引导文件包
#
# 需要 rootful podman（读取容器镜像、挂载 loop 设备）与 xorriso/mtools/mksquashfs。
# 用法：
#   sudo ./build/build-installer.sh
#   sudo IMAGE=127.0.0.1:5000/aos/os:1.1 COMPRESS=1 ./build/build-installer.sh

set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
IMAGE=${IMAGE:-127.0.0.1:5000/aos/os:1.1}
OUT=${OUT:-$ROOT/build/output/installer}
WORK=${WORK:-/var/tmp/aos-live}
ENGINE=${ENGINE:-podman}
LABEL=${LABEL:-AOSISO}
IMG_NAME=${IMG_NAME:-aos-1.1-installer.img}
ISO_NAME=${ISO_NAME:-aos-1.1.iso}
OUTPUT=${OUTPUT:-iso}
IMAGES_DIR=${IMAGES_DIR:-$ROOT/build/output/installer/images}
COMPRESS=${COMPRESS:-0}
SKIP_INSTALLER_BUILD=${SKIP_INSTALLER_BUILD:-0}
# 调试用：复用已导出的 rootfs / payload，跳过耗时步骤
REUSE=${REUSE:-0}
RUST_IMAGE=${RUST_IMAGE:-quay.io/fedora/fedora:44}
GRUB_IMAGE=${GRUB_IMAGE:-quay.io/fedora/fedora:44}
# 最小 live 根：只装安装器需要的组件，而不是整块桌面镜像。
# 桌面镜像仍作为 oci-archive 载荷完整带上，安装后系统不受影响。
MINLIVE=${MINLIVE:-1}
BASE_IMAGE=${BASE_IMAGE:-quay.io/fedora/fedora:44}
# ISO 的 live 根必须是精简根，桌面系统在预装镜像里
if [[ $OUTPUT == iso ]]; then
  MINLIVE=1
fi

# P0 防呆：华为 ADL-P 真机缺 i915 DMC/GuC 固件会开机黑屏（failure #5）。
# 固件修复曾只在工作区、未进 base.list，任何干净检出都会静默产出黑屏镜像。
# 出包前硬断言，宁可构建失败也不能再让缺固件的镜像流到真机。
grep -qE '^[[:space:]]*intel-gpu-firmware[[:space:]]*$' "$ROOT/os/packages/base.list" || {
  echo "致命：os/packages/base.list 缺少 intel-gpu-firmware，拒绝出包（真机会黑屏）" >&2
  exit 1
}

# 每次出包写一份指纹，出问题时先看它，不用再靠时间戳反推用的是哪个镜像/内核。
write_release() {
  local iso=$OUT/$ISO_NAME
  [[ -f $iso ]] || return 0
  local kernel digest
  kernel=$(zstd -dc "$IMAGES_DIR/boot.tar.zst" 2>/dev/null | tar -t 2>/dev/null \
    | grep -oE 'vmlinuz-[0-9][^/]*' | head -1 | sed 's/^vmlinuz-//')
  digest=$(podman image inspect --format '{{.Digest}}' "$IMAGE" 2>/dev/null || echo unknown)
  cat > "$OUT/release.json" <<EOF
{
  "iso": "$ISO_NAME",
  "sha256": "$(sha256sum "$iso" | awk '{print $1}')",
  "git_commit": "${GIT_COMMIT:-unknown}",
  "image": "$IMAGE",
  "image_digest": "$digest",
  "kernel": "${kernel:-unknown}",
  "built_at": "$(date -Is)"
}
EOF
  echo "指纹：$OUT/release.json"
}

if [[ $EUID -ne 0 ]]; then
  echo "请用 root 运行：sudo $0" >&2
  exit 1
fi

mkdir -p "$OUT" "$WORK"

log() { echo "== $* =="; }

# 1. 安装器二进制（v1 遗留：Rust TUI + Slint GUI）
# v2 的 installer/ 工作区只有 core/setup/winboot，没有 aos-installer；
# USB ISO 属 v1 路径，源码已归档到 reference/installer-v1/（v1 归档失效时整段删除）。
INSTALLER=$WORK/aos-installer
INSTALLER_GUI=$WORK/aos-installer-gui
if [[ $SKIP_INSTALLER_BUILD == 1 && -x $INSTALLER && -x $INSTALLER_GUI ]]; then
  echo "复用已有安装器 $INSTALLER / $INSTALLER_GUI"
else
  log "1/8 构建 v1 安装器（TUI + GUI，源码取 reference/installer-v1）"
  mkdir -p "$WORK/cargo"
  # 国内网络直连 crates.io 静态下载经常超时，允许用镜像源覆盖
  CARGO_MIRROR=${CARGO_MIRROR:-https://mirrors.ustc.edu.cn/crates.io-index/}
  "$ENGINE" run --rm -e "CARGO_MIRROR=$CARGO_MIRROR" \
    -v "$ROOT/reference/installer-v1:/src:z" -v "$WORK:/out:z" -v "$WORK/cargo:/tmp/cargo:z" -w /src "$RUST_IMAGE" \
    bash -c 'set -e
      dnf -y install cargo gcc gcc-c++ pkgconf-pkg-config \
        libseat-devel libinput-devel libdrm-devel libxkbcommon-devel \
        fontconfig-devel freetype-devel >/dev/null 2>&1 || \
      dnf -y --disablerepo='*updates*' install cargo gcc gcc-c++ pkgconf-pkg-config \
        libseat-devel libinput-devel libdrm-devel libxkbcommon-devel \
        fontconfig-devel freetype-devel >/dev/null
      export CARGO_HOME=/tmp/cargo
      if [ -n "$CARGO_MIRROR" ]; then
        mkdir -p "$CARGO_HOME"
        printf "[source.crates-io]\nreplace-with = \"mirror\"\n[source.mirror]\nregistry = \"sparse+%s\"\n" "$CARGO_MIRROR" > "$CARGO_HOME/config.toml"
      fi
      cargo build --release --offline --target-dir /tmp/ct 2>/dev/null || cargo build --release --target-dir /tmp/ct >&2
      cp /tmp/ct/release/aos-installer /out/aos-installer
      cd gui
      cargo build --release --offline --target-dir /tmp/ct 2>/dev/null || cargo build --release --target-dir /tmp/ct >&2
      cp /tmp/ct/release/aos-installer-gui /out/aos-installer-gui'
  chmod 0755 "$INSTALLER" "$INSTALLER_GUI"
fi

# 2. 系统镜像
log "2/8 准备系统镜像 $IMAGE"
if ! "$ENGINE" image exists "$IMAGE"; then
  "$ENGINE" pull --tls-verify=false "$IMAGE"
fi

# 3. 导出根文件系统（尽量保留 SELinux 标签，决定 live 是否 enforcing）
log "3/8 导出根文件系统"
SELINUX_OK=1
if [[ $REUSE == 1 && -x $WORK/rootfs/usr/bin/bash ]]; then
  echo "复用已有 rootfs"
elif [[ $MINLIVE == 1 ]]; then
  # 最小 live 根：分区工具 + bootc + 内核即可，省掉整块桌面（约 6 GiB）
  rm -rf "$WORK/rootfs"
  mkdir -p "$WORK/rootfs"
  SELINUX_OK=0
  "$ENGINE" run --rm -v "$WORK:/work:z" "$BASE_IMAGE" bash -c '
    set -e
    dnf -y --installroot=/work/rootfs --releasever=44 --use-host-config \
      --setopt=install_weak_deps=False --setopt=tsflags=nodocs \
      install \
      fedora-release systemd systemd-udev util-linux coreutils bash kmod \
      kernel kernel-modules kernel-modules-extra dracut dracut-live \
      xfsprogs btrfs-progs e2fsprogs dosfstools gdisk cryptsetup openssl \
      zstd tar efibootmgr seatd \
      bootc bootupd ostree \
      libseat libinput libdrm libxkbcommon fontconfig freetype wqy-zenhei-fonts \
      xkeyboard-config \
      glibc-langpack-en glibc-langpack-zh tzdata kbd' >/dev/null
  echo "最小 live 根 $(du -sh "$WORK/rootfs" | cut -f1)"
else
rm -rf "$WORK/rootfs"
mkdir -p "$WORK/rootfs"
ctr=aos-live-export
"$ENGINE" rm -f "$ctr" >/dev/null 2>&1 || true
"$ENGINE" create --name "$ctr" "$IMAGE" >/dev/null
SELINUX_OK=1
if mnt=$("$ENGINE" mount "$ctr" 2>/dev/null | tail -1) && [[ -d $mnt ]]; then
  rsync -aHAX --numeric-ids "$mnt/" "$WORK/rootfs/"
  "$ENGINE" umount "$ctr" >/dev/null 2>&1 || true
else
  echo "podman mount 不可用，改用 export（不保留 SELinux 标签，live 以 permissive 启动）"
  SELINUX_OK=0
  "$ENGINE" export "$ctr" | tar -x -C "$WORK/rootfs" --numeric-owner
fi
"$ENGINE" rm -f "$ctr" >/dev/null 2>&1 || true
fi

# bootc 的 to-filesystem（并存安装）会检查 /usr/lib/ostree/prepare-root.conf，
# 该文件不属于任何 rpm，只存在于系统镜像里，这里补进 live 根
if [[ $MINLIVE == 1 && ! -f $WORK/rootfs/usr/lib/ostree/prepare-root.conf ]]; then
  mkdir -p "$WORK/rootfs/usr/lib/ostree"
  "$ENGINE" run --rm "$IMAGE" cat /usr/lib/ostree/prepare-root.conf \
    > "$WORK/rootfs/usr/lib/ostree/prepare-root.conf"
  echo "已补入 ostree/prepare-root.conf"
fi

# 4. 安装载荷：ISO 直接从根镜像读，不再导出 oci-archive
log "4/8 准备安装载荷"
if [[ $OUTPUT == iso ]]; then
  PAYLOAD_SIZE=0
  for f in root.img.zst esp.tar.zst boot.tar.zst; do
    [[ -s $IMAGES_DIR/$f ]] || { echo "缺少 $IMAGES_DIR/$f，先运行 build-root-image.sh" >&2; exit 1; }
  done
  # 载荷必须来自本次指定的镜像。曾经出现过 IMAGES_DIR 里是旧载荷、IMAGE 是新镜像，
  # 结果把 7.3.5 的内核打进了标称 7.3.4 的包，真机黑屏。这里硬对内核版本。
  want_kernel=$(podman run --rm "$IMAGE" rpm -q kernel --qf '%{VERSION}-%{RELEASE}.%{ARCH}\n' 2>/dev/null | head -1)
  have_kernel=$(zstd -dc "$IMAGES_DIR/boot.tar.zst" 2>/dev/null | tar -t 2>/dev/null \
    | grep -oE 'vmlinuz-[0-9][^/]*' | head -1 | sed 's/^vmlinuz-//')
  if [[ -z $want_kernel ]]; then
    echo "读不到镜像 $IMAGE 的内核版本（镜像不存在或 podman 不可用）" >&2
    exit 1
  fi
  if [[ -z $have_kernel ]]; then
    echo "载荷 $IMAGES_DIR/boot.tar.zst 里没有内核，先跑 build/build-root-image.sh" >&2
    exit 1
  fi
  if [[ $want_kernel != "$have_kernel" ]]; then
    echo "载荷内核 $have_kernel 与镜像内核 $want_kernel 不一致：先跑 build/build-root-image.sh 重新生成载荷" >&2
    exit 1
  fi
  # 载荷指纹：images/payload.json 记录这批文件由哪个镜像构建。镜像重建过、载荷没重跑时，
  # 内核版本可能相同（都是 7.3.4），只有镜像 ID 能识破，否则会把旧界面打进新包。
  # 用 ID 而不是 digest：载荷用 rootful podman 构建、镜像用 rootless 构建，两边的
  # `.Digest` 表示不同，`.Id`（config 摘要）才是同一个。
  if [[ -f $IMAGES_DIR/payload.json ]]; then
    payload_id=$(sed -n 's/.*"image_id": *"\([^"]*\)".*/\1/p' "$IMAGES_DIR/payload.json")
    want_id=$(podman image inspect --format '{{.Id}}' "$IMAGE" 2>/dev/null || echo unknown)
    if [[ -n $payload_id && $payload_id != unknown && $want_id != unknown && $payload_id != "$want_id" ]]; then
      echo "载荷来自镜像 $payload_id，与 $IMAGE（$want_id）不一致：先跑 build/build-root-image.sh 重新生成载荷" >&2
      exit 1
    fi
  fi
  echo "内核 $have_kernel（与镜像一致）"
  echo "根镜像 $(du -h "$IMAGES_DIR/root.img.zst" | cut -f1)，ESP 包 $(du -h "$IMAGES_DIR/esp.tar.zst" | cut -f1)"
elif [[ $REUSE == 1 && -s $WORK/payload.tar ]]; then
  echo "复用已有 payload"
else
"$ENGINE" save --format oci-archive -o "$WORK/payload.tar" "$IMAGE" >/dev/null
fi
if [[ $OUTPUT != iso ]]; then
  PAYLOAD_SIZE=$(stat -c %s "$WORK/payload.tar")
  echo "载荷 $(numfmt --to=iec "$PAYLOAD_SIZE")"
fi

# 5. 注入 live 专用文件
log "5/8 注入安装器与 live 单元"
install -m 0755 "$INSTALLER" "$WORK/rootfs/usr/bin/aos-installer"
install -m 0755 "$INSTALLER_GUI" "$WORK/rootfs/usr/bin/aos-installer-gui"
cat > "$WORK/rootfs/usr/bin/aos-installer-launch" <<'EOF'
#!/bin/sh
# 内核命令行带 aos.disk= 时走无人值守 TUI（批量部署 / 自动化测试）
if grep -q "aos\.disk=" /proc/cmdline 2>/dev/null; then
    exec /usr/bin/aos-installer
fi
# 先尝试图形安装器；GUI 返回 3 表示图形后端不可用，回退到 TUI
echo "aos-installer-launch: try gui" >> /dev/ttyS0 2>/dev/null
/usr/bin/aos-installer-gui
rc=$?
echo "aos-installer-launch: gui rc=$rc" >> /dev/ttyS0 2>/dev/null
if [ "$rc" -eq 3 ]; then
    exec /usr/bin/aos-installer
fi
exit "$rc"
EOF
chmod 0755 "$WORK/rootfs/usr/bin/aos-installer-launch"
mkdir -p "$WORK/rootfs/var/lib/aos" "$WORK/rootfs/etc/systemd/system/multi-user.target.wants"

# live 上不跑桌面与首启建号
for unit in greetd.service aos-firstboot.service tailscaled.service; do
  rm -f "$WORK/rootfs/etc/systemd/system/multi-user.target.wants/$unit"
done
rm -f "$WORK/rootfs/etc/systemd/system/display-manager.service" 2>/dev/null || true

cat > "$WORK/rootfs/etc/systemd/system/aos-installer.service" <<'EOF'
[Unit]
Description=AOS Installer (live)
After=systemd-udev-settle.service local-fs.target
Wants=systemd-udev-settle.service
Conflicts=getty@tty1.service
Before=getty@tty1.service
Requires=dev-tty1.device

[Service]
Type=simple
# bootc 1.17 的 install 子命令要求“在容器内”运行，live 中用标记文件满足检查
ExecStartPre=-/usr/bin/touch /run/.containerenv
# ISO 模式下根镜像在只读启动介质上，不在 live 根里
Environment=AOS_IMAGE_DIR=/run/initramfs/live/images
ExecStart=/usr/bin/aos-installer-launch
StandardInput=tty
StandardOutput=tty
TTYPath=/dev/tty1
TTYReset=yes
TTYVHangup=yes
Environment=TERM=linux
Restart=no

[Install]
WantedBy=multi-user.target
EOF
ln -sf /etc/systemd/system/aos-installer.service \
  "$WORK/rootfs/etc/systemd/system/multi-user.target.wants/aos-installer.service"
# live 环境里 bootc 的引导器更新服务没有 ESP，屏蔽掉以免报错噪音
ln -sf /dev/null "$WORK/rootfs/etc/systemd/system/bootloader-update.service"
# 图形安装器通过 libseat 拿输入设备，没有 seatd 时窗口能画出来但收不到键盘/鼠标
mkdir -p "$WORK/rootfs/etc/systemd/system/multi-user.target.wants"
ln -sf /usr/lib/systemd/system/seatd.service \
  "$WORK/rootfs/etc/systemd/system/multi-user.target.wants/seatd.service"

# 6. 内核与 initramfs
log "6/8 生成 initramfs"
KVER=$(basename "$(ls -d "$WORK/rootfs"/usr/lib/modules/* | head -1)")
echo "内核版本 $KVER"
mkdir -p "$WORK/out"
if [[ $MINLIVE == 1 ]]; then
  # 最小根的 dracut 必须在根内运行，内核模块与内核版本才对得上
  DRACUT_ADD='dm dmsquash-live'
  "$ENGINE" run --rm --privileged -v "$WORK/rootfs:/mnt:z" "$BASE_IMAGE" bash -c "
    set -e
    mount -t proc proc /mnt/proc
    mount --rbind /sys /mnt/sys
    mount --rbind /dev /mnt/dev
    chroot /mnt dracut --no-hostonly --force --kver $KVER --add '$DRACUT_ADD' /boot/initrd.img
  "
else
  "$ENGINE" run --rm --privileged -v "$WORK/out:/out:z" "$IMAGE" \
    dracut --no-hostonly --force --kver "$KVER" --add "dm dmsquash-live" /out/initrd.img
fi
mkdir -p "$WORK/rootfs/boot"
cp "$WORK/rootfs/usr/lib/modules/$KVER/vmlinuz" "$WORK/rootfs/boot/vmlinuz"
if [[ $MINLIVE == 1 ]]; then
  :
else
  cp "$WORK/out/initrd.img" "$WORK/rootfs/boot/initrd.img"
fi

# 7. grub EFI 引导器
log "7/8 构建 grub EFI"
mkdir -p "$WORK/grub"
# live 根来自容器存储，SELinux 标签不是目标策略标签，强制 permissive 启动；
# 安装后的系统由写入的预装镜像自带标签，不受影响。
EXTRA=" enforcing=0"
# 测试用：往内核命令行追加 aos.* 参数即可无人值守
AUTO_CMDLINE=${AUTO_CMDLINE:-}
if [[ $OUTPUT == iso ]]; then
  cat > "$WORK/grub/grub.cfg" <<EOF
set timeout=2
set default=0
search --no-floppy --label $LABEL --set=root
menuentry 'AOS Installer' {
    linux /live/vmlinuz root=live:CDLABEL=$LABEL rd.live.image rd.live.overlay.overlayfs=1 rw quiet loglevel=3 console=tty0 console=ttyS0,115200${EXTRA} ${AUTO_CMDLINE}
    initrd /live/initrd.img
}
EOF
else
  cat > "$WORK/grub/grub.cfg" <<EOF
set timeout=2
set default=0
search --no-floppy --label $LABEL --set=root
menuentry 'AOS Installer' {
    linux /boot/vmlinuz root=LABEL=$LABEL rw quiet loglevel=3 console=tty0 console=ttyS0,115200${EXTRA} ${AUTO_CMDLINE}
    initrd /boot/initrd.img
}
EOF
fi
"$ENGINE" run --rm -v "$WORK/grub:/grub:z" "$GRUB_IMAGE" bash -c '
  set -e
  dnf -y install grub2-efi-x64 grub2-efi-x64-modules grub2-tools-extra >/dev/null 2>&1 || \
    dnf -y --disablerepo='*updates*' install grub2-efi-x64 grub2-efi-x64-modules grub2-tools-extra >/dev/null
  grub2-mkstandalone -O x86_64-efi -o /grub/BOOTX64.EFI \
    --modules="part_gpt part_msdos ext2 iso9660 normal linux search search_label configfile echo" \
    --locales="" --fonts="" "boot/grub/grub.cfg=/grub/grub.cfg"
' >/dev/null

# 8. 组装介质
if [[ $OUTPUT == iso ]]; then
  log "8/8 组装 ISO（squashfs + El Torito UEFI）"
  ISO_ROOT=$WORK/iso
  rm -rf "$ISO_ROOT"
  mkdir -p "$ISO_ROOT/LiveOS" "$ISO_ROOT/live" "$ISO_ROOT/images" "$ISO_ROOT/EFI/BOOT"
  mksquashfs "$WORK/rootfs" "$ISO_ROOT/LiveOS/squashfs.img" \
    -noappend -comp zstd -Xcompression-level 15 -no-progress -all-root >/dev/null
  cp "$WORK/rootfs/boot/vmlinuz" "$ISO_ROOT/live/vmlinuz"
  cp "$WORK/rootfs/boot/initrd.img" "$ISO_ROOT/live/initrd.img"
  cp "$IMAGES_DIR/root.img.zst" "$IMAGES_DIR/esp.tar.zst" "$IMAGES_DIR/boot.tar.zst" "$ISO_ROOT/images/"
  ( cd "$IMAGES_DIR" && sha256sum root.img.zst esp.tar.zst boot.tar.zst > "$ISO_ROOT/images/SHA256SUMS" )
  cp "$WORK/grub/BOOTX64.EFI" "$ISO_ROOT/EFI/BOOT/"

  # UEFI 固件需要一个可挂载的 FAT El Torito 镜像，而不是裸 EFI 文件
  EFI_IMG=$ISO_ROOT/images/efiboot.img
  rm -f "$EFI_IMG"
  truncate -s 16M "$EFI_IMG"
  mkfs.vfat -F 16 -n AOSEFI "$EFI_IMG" >/dev/null
  mmd -i "$EFI_IMG" ::/EFI ::/EFI/BOOT
  mcopy -i "$EFI_IMG" "$WORK/grub/BOOTX64.EFI" ::/EFI/BOOT/BOOTX64.EFI

  ISO=$OUT/$ISO_NAME
  rm -f "$ISO"
  xorriso -as mkisofs -R -J -joliet-long -l -iso-level 3 -volid "$LABEL" \
    -eltorito-alt-boot -e images/efiboot.img -no-emul-boot \
    -isohybrid-gpt-basdat \
    -o "$ISO" "$ISO_ROOT" >/dev/null

  echo "安装 ISO：$ISO"
  ( cd "$OUT" && sha256sum "$ISO_NAME" > "$ISO_NAME.sha256" )
  write_release
  ls -lh "$ISO"
  exit 0
fi

log "8/8 组装安装镜像"
ROOTFS_SIZE=$(du -sb "$WORK/rootfs" | awk '{print $1}')
# ext4 元数据与保留块约需 10%；bootc 安装时还要把 oci-archive 解包到 /var/tmp，
# 因此预留两份载荷空间再加 3G 余量，避免解包时 no space left。
TOTAL=$((ROOTFS_SIZE * 11 / 10 + PAYLOAD_SIZE * 2 + 3 * 1024 * 1024 * 1024))
IMG_MIB=$(( (TOTAL + 1024 * 1024 - 1) / (1024 * 1024) ))
IMG="$OUT/$IMG_NAME"
rm -f "$IMG"
truncate -s "${IMG_MIB}M" "$IMG"

sgdisk --clear \
  --new=1:0:+512M --typecode=1:EF00 --change-name=1:AOSESP \
  --new=2:0:0 --typecode=2:8300 --change-name=2:AOSLIVE \
  "$IMG" >/dev/null

LOOP=$(losetup -fP --show "$IMG")
cleanup() {
  umount "$WORK/esp" 2>/dev/null || true
  umount "$WORK/mnt" 2>/dev/null || true
  losetup -d "$LOOP" 2>/dev/null || true
}
trap cleanup EXIT

mkfs.vfat -F 32 -n AOSESP "${LOOP}p1" >/dev/null
mkfs.ext4 -q -F -L "$LABEL" -m 1 "${LOOP}p2"

mkdir -p "$WORK/mnt" "$WORK/esp"
mount "${LOOP}p2" "$WORK/mnt"
rsync -aHAX --numeric-ids "$WORK/rootfs/" "$WORK/mnt/"
install -m 0644 "$WORK/payload.tar" "$WORK/mnt/var/lib/aos/payload.tar"
mount "${LOOP}p1" "$WORK/esp"
mkdir -p "$WORK/esp/EFI/BOOT"
cp "$WORK/grub/BOOTX64.EFI" "$WORK/esp/EFI/BOOT/"
sync
umount "$WORK/esp"
umount "$WORK/mnt"
losetup -d "$LOOP"
trap - EXIT

echo "安装镜像：$IMG（$((IMG_MIB / 1024)) GiB）"
sgdisk -p "$IMG" | tail -5

( cd "$OUT" && sha256sum "$IMG_NAME" > "$IMG_NAME.sha256" )
write_release

if [[ $COMPRESS == 1 ]]; then
  log "压缩（xz，可分发给 Etcher/Rufus）"
  xz -T0 -6 -f -k "$IMG"
  ( cd "$OUT" && sha256sum "$IMG.xz" >> "$IMG_NAME.sha256" )
fi

ls -lh "$OUT"
