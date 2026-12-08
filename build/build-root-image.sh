#!/bin/bash
# 构建 Omarchy 式安装载荷：预装好的根分区镜像 + ESP 文件包
#
# 安装器不再在目标机上跑 bootc 拉镜像，而是把这里产出的根文件系统镜像
# 直接写进目标分区（zstd 解压 + dd），再重生成文件系统 UUID、扩容、
# 装引导项。系统仍是真正的 bootc/ostree 部署，升级与回滚能力不变。
#
# 产物（默认 build/output/installer/images/）：
#   root.img.zst   根分区 btrfs 镜像（约 9 GiB 解压后，zstd 压缩）
#   boot.tar.zst   独立 /boot 内容（内核/initramfs/BLS/grub），安装时放到未加密 boot 分区
#   esp.tar.zst    ESP 文件包（shim/grub/BLS 引导文件）
#   SHA256SUMS
#
# 需要 rootful podman；bootc 在容器内运行，读宿主容器存储里的 AOS 镜像。
# 用法（构建服务器上）：
#   sudo IMAGE=127.0.0.1:5000/aos/os:1.1 ./build/build-root-image.sh

set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
IMAGE=${IMAGE:-127.0.0.1:5000/aos/os:1.1}
OUT=${OUT:-$ROOT/build/output/installer/images}
WORK=${WORK:-/var/tmp/aos-root-image}
ENGINE=${ENGINE:-podman}
# 根分区容量：镜像内已装好全部软件，目标机只扩容不缩容
ROOT_SIZE=${ROOT_SIZE:-9G}
TARGET_IMGREF=${TARGET_IMGREF:-localhost/aos-os:1.1}
ZSTD_LEVEL=${ZSTD_LEVEL:-12}

if [[ $EUID -ne 0 ]]; then
  echo "请用 root 运行：sudo $0" >&2
  exit 1
fi

mkdir -p "$OUT" "$WORK"
LOOP=""
MNT="$WORK/mnt"

cleanup() {
  set +e
  # 只卸载自己建的挂载点，绝不用 umount -R：宿主的 /dev、/sys 是 shared 挂载，
  # 递归卸载会把 /dev/pts、/dev/shm、/sys/fs/cgroup 一起带走。
  umount -l "$MNT"/ostree/deploy/*/deploy/*.0/dev 2>/dev/null
  umount -l "$MNT"/ostree/deploy/*/deploy/*.0/sys 2>/dev/null
  umount "$MNT"/ostree/deploy/*/deploy/*.0/proc 2>/dev/null
  umount "$MNT"/ostree/deploy/*/deploy/*.0/boot 2>/dev/null
  umount "$MNT/boot" 2>/dev/null
  umount "$MNT" 2>/dev/null
  [[ -n $LOOP ]] && losetup -d "$LOOP" 2>/dev/null
  set -e
}
trap cleanup EXIT

rm -rf "$WORK/disk.raw" "$WORK/root.img" "$WORK/esp.tar"
truncate -s 16G "$WORK/disk.raw"
LOOP=$(losetup -fP --show "$WORK/disk.raw")
echo "== 1/5 bootc 安装参考系统到 $LOOP（$ROOT_SIZE）=="
"$ENGINE" run --rm --privileged --pid=host \
  --security-opt label=type:unconfined_t \
  -v /dev:/dev -v /run/udev:/run/udev \
  -v /var/lib/containers/storage:/var/lib/containers/storage \
  "$IMAGE" \
  bootc install to-disk --wipe --filesystem btrfs --generic-image \
    --root-size "$ROOT_SIZE" \
    --source-imgref "containers-storage:$IMAGE" \
    --target-transport containers-storage \
    --target-imgref "$TARGET_IMGREF" \
    --skip-fetch-check \
    "$LOOP"

echo "== 2/5 定位根分区与 ESP =="
mapfile -t parts < <(lsblk -b -ln -o NAME,SIZE,TYPE "$LOOP" | awk '$3=="part" {print $1" "$2}')
root_part=""; esp_part=""; best=0
for entry in "${parts[@]}"; do
  name=${entry%% *}; size=${entry##* }
  dev="/dev/$name"
  fstype=$(blkid -s TYPE -o value "$dev" 2>/dev/null || true)
  if [[ $fstype == vfat ]]; then
    esp_part=$dev
  elif (( size > best )); then
    best=$size; root_part=$dev
  fi
done
[[ -n $root_part && -n $esp_part ]] || { echo "找不到根分区/ESP：${parts[*]}" >&2; exit 1; }
echo "根分区 $root_part，ESP $esp_part"

echo "== 3/5 导出根文件系统镜像与 /boot =="
mkdir -p "$MNT"
mount "$root_part" "$MNT"
if command -v btrfstune >/dev/null; then
  fs_uuid=$(blkid -s UUID -o value "$root_part")
  echo "根文件系统 UUID $fs_uuid"
fi
# 预先把 crypt 模块编进 initramfs：安装时不必在目标机上重建（那会很慢），
# 且默认 LUKS 安装能在开机时解开根分区。
#
# ostree 根分区顶层只有 boot/ 与 ostree/，真正的系统根在 deployment 里；
# 必须 chroot 到 deployment，并把顶层 boot 绑到它的 /boot 上。
DEPLOY=$(ls -d "$MNT"/ostree/deploy/*/deploy/*.0 2>/dev/null | head -1)
[[ -n $DEPLOY ]] || { echo "找不到 ostree deployment" >&2; exit 1; }
for fw in adlp_dmc.bin.xz adlp_guc_70.bin.xz; do
  [[ -f $DEPLOY/usr/lib/firmware/i915/$fw ]] || {
    echo "根镜像缺少 Intel GPU 固件 i915/$fw（检查 intel-gpu-firmware 包）" >&2
    exit 1
  }
done
KVER=$(basename "$(ls -d "$DEPLOY"/usr/lib/modules/* | head -1)")
INITRD=$(awk '/^initrd /{print $2; exit}' "$MNT"/boot/loader/entries/*.conf)
echo "为内核 $KVER 重建 initramfs（$INITRD，含 crypt），deployment $DEPLOY"
# ostree 的 /root -> var/roothome，该目录首次启动才创建；dracut 的
# ssh-client 模块会 inst_dir /root/.ssh，先建好避免 "installing '/root'" 失败。
mkdir -p "$DEPLOY/var/roothome"
mkdir -p "$DEPLOY/boot"
mount --bind "$MNT/boot" "$DEPLOY/boot"
mount -t proc proc "$DEPLOY/proc"
mount --rbind /sys "$DEPLOY/sys"
mount --rbind /dev "$DEPLOY/dev"
# host 的 /dev、/sys 是 shared 挂载，复制过来后改为 slave，否则卸载会 EBUSY
mount --make-rslave "$DEPLOY/sys"
mount --make-rslave "$DEPLOY/dev"
# initramfs 用 gzip 压缩：镜像里 zstd 与其 libzstd 版本偶尔不同步（1.5.7 vs 1.6.0），
# dracut 走 zstd 会直接失败；gzip 体积略大但对启动无影响。
chroot "$DEPLOY" dracut --force --no-hostonly --compress gzip --add crypt --kver "$KVER" "/boot$INITRD"
umount -R -l "$DEPLOY/dev" 2>/dev/null || true
umount -R -l "$DEPLOY/sys" 2>/dev/null || true
umount "$DEPLOY/proc" 2>/dev/null || true
umount "$DEPLOY/boot" 2>/dev/null || true
# 安装后 /boot 是独立未加密分区，GRUB 不需要先解锁根就能读内核
tar -C "$MNT/boot" --exclude=./efi -cf "$WORK/boot.tar" .
echo "boot.tar $(du -h "$WORK/boot.tar" | cut -f1)"
umount "$MNT"
# 分区大小即文件系统大小；后段全是未写入的零块，zstd 会压得很小
dd if="$root_part" of="$WORK/root.img" bs=8M iflag=fullblock status=none
echo "root.img $(du -h "$WORK/root.img" | cut -f1)"

echo "== 4/5 导出 ESP 文件 =="
mount -o ro "$esp_part" "$MNT"
tar -C "$MNT" -cf "$WORK/esp.tar" .
umount "$MNT"

echo "== 5/5 压缩 =="
zstd -T0 -"$ZSTD_LEVEL" -f --no-progress "$WORK/root.img" -o "$OUT/root.img.zst"
zstd -T0 -19 -f --no-progress "$WORK/esp.tar" -o "$OUT/esp.tar.zst"
zstd -T0 -19 -f --no-progress "$WORK/boot.tar" -o "$OUT/boot.tar.zst"
( cd "$OUT" && sha256sum root.img.zst esp.tar.zst boot.tar.zst > SHA256SUMS )
# 载荷指纹：记录这批文件是从哪个镜像构建的。build-installer.sh 出 ISO 前会比对
# 镜像 digest，防止拿旧载荷打新标（曾经把 7.3.5 的内核打进标称 7.3.4 的包）。
cat > "$OUT/payload.json" <<EOF
{
  "image": "$IMAGE",
  "image_id": "$(podman image inspect --format '{{.Id}}' "$IMAGE" 2>/dev/null || echo unknown)",
  "image_digest": "$(podman image inspect --format '{{.Digest}}' "$IMAGE" 2>/dev/null || echo unknown)",
  "kernel": "$KVER",
  "built_at": "$(date -Is)"
}
EOF
cat "$OUT/payload.json"
ls -lh "$OUT"
