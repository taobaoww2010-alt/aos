#!/bin/bash
# AOS 安装引导 v2：构建 setup 暂存包（P4）
#
# 用途：把「setup 运行环境 + 安装载荷三件套」打成一个 ext4 文件系统镜像
#       aos-stage.img（zstd 压缩分发），winboot 用 ruzstd 流式解压直写磁盘
#       末尾的 AOSSTAGE 分区，GRUB 按 core::grub::staging_cfg 模板引导其中
#       /live/vmlinuz + /live/initrd.img，root 直接落在暂存分区上跑 aos-setup。
#
# 输入（build-root-image.sh 的产物目录，默认 build/output/installer/images/）：
#   root.img.zst / boot.tar.zst / esp.tar.zst / SHA256SUMS / payload.json
#
# 输出（默认 dist/staging/）：
#   aos-stage.img.zst  暂存 ext4 镜像（压缩）
#   staging.json       清单，字段与 core::model::StagingManifest 严格一致
#   grub.cfg           暂存 grub.cfg 模板（取自 core::grub::staging_cfg，权威）
#   SHA256SUMS         aos-stage.img.zst / staging.json / grub.cfg 的哈希
#
# 暂存镜像内布局：
#   /live/vmlinuz /live/initrd.img   暂存内核与 initramfs（内核从 root.img 注入，与载荷同源）
#   /images/                         载荷三件套 + SHA256SUMS + payload.json
#   /usr/bin/aos-setup               首启安装向导二进制
#   /etc/systemd/system/aos-setup.service  自启单元（P2 未交付时内置兜底版）
#   /sysroot /mnt/boot /mnt/esp      setup 的目标挂载点骨架
#   /usr/lib/firmware/*              linux-firmware / intel-gpu-firmware / iwlwifi / SOF 固件
#
# 大小策略（P0 契约，禁止写死）：内容实测字节 ×1.1 + 1GiB 余量，向上取整 MiB。
#
# 依赖（164 构建机）：root、podman（rootful，dnf --installroot / dracut / cargo）、
#   zstd、mkfs.ext4、losetup、rsync、du、sha256sum。
#
# 用法（构建服务器上）：
#   sudo ./build/build-staging.sh
#   sudo IMAGES_DIR=/path/to/images SETUP_BIN=/path/aos-setup ./build/build-staging.sh
#
# 注意：暂存 grub.cfg 模板以 core::grub::staging_cfg() 为唯一权威
#   （root=LABEL=AOSSTAGE rw 直接挂载 ext4 暂存分区，无 live 工具链），
#   本脚本经 gen_stage_grub 示例取模板，不复制文本。

set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)

# ---- 164 环境路径假设（待主线程在 164 核对）----
IMAGES_DIR=${IMAGES_DIR:-$ROOT/build/output/installer/images}   # build-root-image.sh 产物
DIST=${DIST:-$ROOT/dist/staging}                                # 暂存包输出目录
WORK=${WORK:-/var/tmp/aos-staging}                              # 工作目录（需要 ~30G 空间）
ENGINE=${ENGINE:-podman}
# 与 v1 相同的 Fedora 基础镜像；dnf --installroot 与 cargo 构建都用它（待核对）
BASE_IMAGE=${BASE_IMAGE:-quay.io/fedora/fedora:44}
RUST_IMAGE=${RUST_IMAGE:-quay.io/fedora/fedora:44}
CARGO_MIRROR=${CARGO_MIRROR:-https://mirrors.ustc.edu.cn/crates.io-index/}

# ---- 可调参数（均有依据，非拍脑袋写死）----
BOOT_BYTES=${BOOT_BYTES:-$((1 << 30))}      # AOSBOOT 建议大小：1GiB（P0 契约）
STAGE_MARGIN=${STAGE_MARGIN:-$((1 << 30))}  # 暂存镜像固定余量：1GiB（spec 风险#3）
ZSTD_LEVEL=${ZSTD_LEVEL:-12}                # 与 build-root-image.sh 一致
SETUP_BIN=${SETUP_BIN:-}                    # 指定则跳过 cargo 构建（复用产物）
SKIP_SETUP_BUILD=${SKIP_SETUP_BUILD:-0}     # 1=复用 WORK 里已构建的 setup 二进制

if [[ $EUID -ne 0 ]]; then
  echo "请用 root 运行：sudo $0" >&2
  exit 1
fi

log() { echo "== $* =="; }

LOOP=""        # 暂存 ext4 镜像的 loop 设备
WL_LOOP=""     # root.img 提取 wl.ko 用的临时 loop
cleanup() {
  set +e
  [[ -n $WL_LOOP ]] && losetup -d "$WL_LOOP" 2>/dev/null
  [[ -n $LOOP ]] && losetup -d "$LOOP" 2>/dev/null
  set -e
}
trap cleanup EXIT

# ---- 0. 输入校验 ----
for f in root.img.zst boot.tar.zst esp.tar.zst SHA256SUMS payload.json; do
  [[ -s $IMAGES_DIR/$f ]] || { echo "缺少 $IMAGES_DIR/$f，先运行 build/build-root-image.sh" >&2; exit 1; }
done
( cd "$IMAGES_DIR" && sha256sum -c SHA256SUMS >/dev/null ) && log "载荷 SHA256 校验通过"

# 载荷内核版本（payload.json 由 build-root-image.sh 写入）
KVER=$(sed -n 's/.*"kernel": *"\([^"]*\)".*/\1/p' "$IMAGES_DIR/payload.json")
[[ -n $KVER ]] || { echo "payload.json 里没有 kernel 字段" >&2; exit 1; }
# 暂存内核不走 dnf：7.2.15-200.fc44 是 OS 镜像内锁定的定制内核（koji 归档，dnf 已移除）
# 这个 NEVRA；步骤 5 从 root.img 直接注入整个模块树，保证与载荷内核完全同源。
VERSION=${VERSION:-$(cat "$ROOT/VERSION" 2>/dev/null || echo 0.0)}

mkdir -p "$DIST" "$WORK"
# 幂等：清掉上一轮的工作副本，产物文件整体覆盖
rm -rf "$WORK/stageroot" "$WORK/esp" "$WORK/root.img"
mkdir -p "$WORK/stageroot" "$WORK/cargo"

# ---- 1. 构建 aos-setup 二进制（对齐 v1：podman + Fedora 容器内 cargo）----
SETUP_BUILT=$WORK/aos-setup
if [[ -n $SETUP_BIN ]]; then
  [[ -x $SETUP_BIN ]] || { echo "SETUP_BIN 不可执行：$SETUP_BIN" >&2; exit 1; }
  cp -f "$SETUP_BIN" "$SETUP_BUILT"
  log "复用外部 setup 二进制 $SETUP_BIN"
elif [[ $SKIP_SETUP_BUILD == 1 && -x $SETUP_BUILT ]]; then
  log "复用已有 setup 二进制 $SETUP_BUILT"
else
  log "1/7 构建 aos-setup（cargo build --release -p aos-setup）"
  # P2 的 Slint GUI 会引入 libseat/libdrm 等系统依赖，构建包对齐 v1 清单
  "$ENGINE" run --rm -e "CARGO_MIRROR=$CARGO_MIRROR" \
    -v "$ROOT/installer:/src:z" -v "$WORK:/out:z" -v "$WORK/cargo:/tmp/cargo:z" -w /src "$RUST_IMAGE" \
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
      cargo build --release --offline -p aos-setup --target-dir /tmp/ct 2>/dev/null \
        || cargo build --release -p aos-setup --target-dir /tmp/ct >&2
      cp /tmp/ct/release/aos-setup /out/aos-setup'
  chmod 0755 "$SETUP_BUILT"
fi

# ---- 2. 取暂存 grub.cfg 模板（core::grub 权威，禁止脚本里复制文本）----
log "2/7 生成暂存 grub.cfg（cargo run --example gen_stage_grub）"
"$ENGINE" run --rm -e "CARGO_MIRROR=$CARGO_MIRROR" \
  -v "$ROOT/installer:/src:z" -v "$WORK:/out:z" -v "$WORK/cargo:/tmp/cargo:z" -w /src "$RUST_IMAGE" \
  bash -c 'set -e
    # 裸 Fedora 镜像没有 cargo（--rm 容器不继承步骤 1 的安装），core+example 只需 cargo/gcc
    dnf -y install cargo gcc >/dev/null 2>&1 || \
      dnf -y --disablerepo='*updates*' install cargo gcc >/dev/null
    export CARGO_HOME=/tmp/cargo
    if [ -n "$CARGO_MIRROR" ]; then
      mkdir -p "$CARGO_HOME"
      printf "[source.crates-io]\nreplace-with = \"mirror\"\n[source.mirror]\nregistry = \"sparse+%s\"\n" "$CARGO_MIRROR" > "$CARGO_HOME/config.toml"
    fi
    cargo run --release --offline -p aos-installer-core --example gen_stage_grub --target-dir /tmp/ct 2>/dev/null \
      || cargo run --release -p aos-installer-core --example gen_stage_grub --target-dir /tmp/ct
    ' > "$WORK/grub.cfg"
grep -q 'AOSSTAGE' "$WORK/grub.cfg" || { echo "gen_stage_grub 输出异常" >&2; cat "$WORK/grub.cfg" >&2; exit 1; }

# ---- 3. 组装暂存根（最小 systemd 根，对齐 v1 MINLIVE 思路）----
log "3/7 dnf --installroot 构建暂存最小根（内核在步骤 5 从 root.img 注入）"
# 说明：
# - 内核不从仓库安装（定制内核仓库无此 NEVRA），步骤 5 整树注入 = 载荷内核同源（spec §4.2）；
# - 直接挂载 ext4 暂存分区（root=LABEL=AOSSTAGE rw），无需 dracut-live；
#   dm/cryptsetup 供 setup 开 LUKS；
# - 分区/写盘工具集对齐 setup 执行序列（sfdisk/sgdisk/growpart/mkfs/cryptsetup/btrfs）；
# - 固件包对齐 spec §3-D 与 os/packages/base.list（AX211/SOF/Intel GPU 在独立子包里）。
"$ENGINE" run --rm -v "$WORK:/work:z" "$BASE_IMAGE" bash -c '
  set -e
  PKGS=(fedora-release systemd systemd-udev util-linux util-linux-core coreutils bash kmod \
    procps-ng grep sed diffutils which dracut zstd tar rsync openssl xz \
    gdisk parted e2fsprogs btrfs-progs dosfstools cloud-utils-growpart cryptsetup efibootmgr \
    NetworkManager NetworkManager-wifi wpa_supplicant iw \
    linux-firmware intel-gpu-firmware iwlwifi-mvm-firmware iwlbluetooth-firmware alsa-sof-firmware \
    seatd libseat libdrm libxkbcommon libinput fontconfig freetype wqy-zenhei-fonts xkeyboard-config \
    glibc-langpack-en glibc-langpack-zh tzdata kbd shadow-utils)
  # Fedora updates 元数据滚动更新窗口期，metalink 可能返回全镜像 404 的旧 repodata hash。
  # 与步骤 1/2 同样的降级：先试含 updates，失败则禁用 updates 用 base 仓库完成安装。
  dnf -y --setopt=zchunk=False --installroot=/work/stageroot --releasever=44 --use-host-config \
    --setopt=install_weak_deps=False --setopt=tsflags=nodocs \
    install "${PKGS[@]}" >/dev/null 2>&1 || \
  dnf -y --disablerepo="*updates*" --skip-unavailable --setopt=zchunk=False \
    --installroot=/work/stageroot --releasever=44 --use-host-config \
    --setopt=install_weak_deps=False --setopt=tsflags=nodocs \
    install "${PKGS[@]}" >/dev/null
  test -f /work/stageroot/usr/lib/firmware/i915/adlp_dmc.bin.xz
  test -f /work/stageroot/usr/lib/firmware/i915/adlp_guc_70.bin.xz
' >/dev/null
RS="$WORK/stageroot"
echo "暂存最小根 $(du -sh "$RS" | cut -f1)"

# ostree prepare-root.conf：setup chroot 目标为 deployment，需要宿主侧识别标签；
# 与 v1 相同，从系统镜像补这份不属于 rpm 的文件（镜像取不到则跳过，setup 端容错）
if [[ ! -f $RS/usr/lib/ostree/prepare-root.conf ]] && \
   "$ENGINE" image exists "${IMAGE:-127.0.0.1:5000/aos/os:1.1}" 2>/dev/null; then
  mkdir -p "$RS/usr/lib/ostree"
  "$ENGINE" run --rm "${IMAGE:-127.0.0.1:5000/aos/os:1.1}" cat /usr/lib/ostree/prepare-root.conf \
    > "$RS/usr/lib/ostree/prepare-root.conf" || true
fi

# ---- 4. 注入 setup 二进制 / 目录骨架 / systemd 单元 ----
log "4/7 注入 setup 与目录骨架"
install -m 0755 "$SETUP_BUILT" "$RS/usr/bin/aos-setup"
# 防回归：setup 二进制的 NEEDED 动态库必须在暂存根里都在位
# （教训：libinput 只装了构建容器 devel 包、根里缺运行时库 → setup 起动态链接器即死，
#   且错误走 unit 的 tty1 stderr，串口完全不可见）
missing=0
for l in $(readelf -d "$RS/usr/bin/aos-setup" 2>/dev/null | sed -n 's/.*Shared library: \[\(.*\)\]/\1/p'); do
  [[ -e $RS/usr/lib64/$l || -e $RS/usr/lib/$l ]] || { echo "暂存根缺库：$l（补进步骤 3 dnf 列表）" >&2; missing=1; }
done
[[ $missing -eq 0 ]] || exit 1
# 目录骨架：/live 内核、/images 载荷、setup 的目标挂载点
mkdir -p "$RS/live" "$RS/images" "$RS/sysroot" \
  "$RS/mnt/boot" "$RS/mnt/esp" "$RS/mnt/aosroot" \
  "$RS/var/log" "$RS/run" \
  "$RS/etc/systemd/system/multi-user.target.wants"

# systemd 单元：优先用 P2 交付的 installer/setup/systemd/；
# TODO(P2)：installer/setup/systemd/aos-setup.service 落地后删除下面的兜底单元。
UNITS_DELIVERED=0
if [[ -d $ROOT/installer/setup/systemd ]]; then
  shopt -s nullglob
  units=("$ROOT"/installer/setup/systemd/*.service)
  shopt -u nullglob
  if (( ${#units[@]} == 0 )); then
    echo "TODO(P2): installer/setup/systemd/ 存在但没有 .service 文件，回退内置单元" >&2
  else
    cp -f "${units[@]}" "$RS/etc/systemd/system/"
    for u in "${units[@]}"; do
      ln -sf "/etc/systemd/system/$(basename "$u")" "$RS/etc/systemd/system/multi-user.target.wants/$(basename "$u")"
    done
    UNITS_DELIVERED=1
    log "使用 installer/setup/systemd/ 交付的单元"
  fi
fi
if [[ $UNITS_DELIVERED -eq 0 ]]; then
  cat > "$RS/etc/systemd/system/aos-setup.service" <<'EOF'
[Unit]
Description=AOS Setup (stage first-boot installer)
After=systemd-udev-settle.service local-fs.target NetworkManager.service
Wants=systemd-udev-settle.service
Conflicts=getty@tty1.service
Before=getty@tty1.service

[Service]
Type=simple
# journal+console：日志同时进串口（console=ttyS0），QEMU 验收靠它抓进度与断言
StandardOutput=journal+console
StandardError=journal+console
ExecStart=/usr/bin/aos-setup
Environment=TERM=linux
Restart=no

[Install]
WantedBy=multi-user.target
EOF
  ln -sf /etc/systemd/system/aos-setup.service \
    "$RS/etc/systemd/system/multi-user.target.wants/aos-setup.service"
  echo "TODO(P2): installer/setup/systemd/ 尚未交付，此处为兜底单元；P2 落地后由其覆盖" >&2
fi
# GUI 安装器经 libseat 拿输入：起 seatd；网络配置步骤需要 NetworkManager
ln -sf /usr/lib/systemd/system/seatd.service \
  "$RS/etc/systemd/system/multi-user.target.wants/seatd.service"
ln -sf /usr/lib/systemd/system/NetworkManager.service \
  "$RS/etc/systemd/system/multi-user.target.wants/NetworkManager.service"

# ---- 5. 暂存内核注入（从 root.img 整树拷贝，含 broadcom wl）----
# 内核是 OS 镜像里的定制构建（Fedora 仓库无此 NEVRA），root.img 的
# /usr/lib/modules/$KVER 是唯一可靠来源：整树拷贝保证 vmlinuz/System.map/
# modules.dep 与载荷内核完全一致（spec §4.2 暂存内核=目标同款）；
# wl.ko（Containerfile 1.6 段为固定内核编好，extra/wl）随树带入（spec §3-D）。
log "5/7 从 root.img 注入内核模块树（kernel $KVER）"
zstd -dc "$IMAGES_DIR/root.img.zst" > "$WORK/root.img"
WL_LOOP=$(losetup -fP --show "$WORK/root.img")
WL_MNT=$WORK/wlmnt; mkdir -p "$WL_MNT"
# root.img 是 ostree deployment 布局（顶层只有 boot/ ostree/），也兼容扁平根：
# 内核树在 <部署根>/usr/lib/modules/$KVER，部署根 = 顶层 或 /ostree/deploy/*/deploy/*.0
KDIR_SRC=""
if mount -o ro "$WL_LOOP" "$WL_MNT" 2>/dev/null; then
  for d in "$WL_MNT/usr/lib/modules/$KVER" "$WL_MNT"/ostree/deploy/*/deploy/*.0/usr/lib/modules/$KVER; do
    if [[ -f $d/vmlinuz ]]; then KDIR_SRC=$d; break; fi
  done
fi
if [[ -n $KDIR_SRC ]]; then
  mkdir -p "$RS/usr/lib/modules"
  rm -rf "$RS/usr/lib/modules/$KVER"
  cp -a "$KDIR_SRC" "$RS/usr/lib/modules/"
  if [[ -f $RS/usr/lib/modules/$KVER/extra/wl/wl.ko.xz ]]; then
    echo "内核 $KVER 已注入（含 wl.ko，源：${KDIR_SRC#"$WL_MNT"}）"
  else
    echo "WARN: root.img 里没有 wl.ko（内核 $KVER），暂存环境 Wi-Fi 对 BCM4360 不可用" >&2
  fi
else
  echo "ERROR: root.img 里取不到 /usr/lib/modules/$KVER/vmlinuz（顶层与 ostree 部署均无）" >&2
  umount "$WL_MNT" 2>/dev/null || true
  losetup -d "$WL_LOOP"; WL_LOOP=""
  exit 1
fi
umount "$WL_MNT" 2>/dev/null || true
losetup -d "$WL_LOOP"; WL_LOOP=""
rm -f "$WORK/root.img"

# ---- 6. 暂存内核 initramfs + /live 布局 ----
log "6/7 dracut 生成暂存 initramfs（内核 $KVER）"
# root=LABEL=AOSSTAGE rw 直接挂载 ext4：dracut 默认 systemd/udev 即可解析 LABEL，
# 无需 dmsquash-live；dm：setup 阶段建 LUKS/映射需要 device-mapper。
# --no-hostonly 保证跨机型可引导。
"$ENGINE" run --rm --privileged -v "$RS:/mnt:z" "$BASE_IMAGE" bash -c "
  set -e
  mount -t proc proc /mnt/proc
  mount --rbind /sys /mnt/sys
  mount --rbind /dev /mnt/dev
  chroot /mnt dracut --no-hostonly --force --kver $KVER \
    --add dm /live/initrd.img
"
[[ -s $RS/live/initrd.img ]] || { echo "dracut 未产出 /live/initrd.img" >&2; exit 1; }
cp "$RS/usr/lib/modules/$KVER/vmlinuz" "$RS/live/vmlinuz"

# 载荷三件套进 /images（setup 的 InstallPlan.images_dir 默认值）
cp "$IMAGES_DIR"/root.img.zst "$IMAGES_DIR"/boot.tar.zst "$IMAGES_DIR"/esp.tar.zst \
   "$IMAGES_DIR"/SHA256SUMS "$IMAGES_DIR"/payload.json "$RS/images/"

# setup 运行期清单：内嵌副本 /images/staging.json（setup 按 {images_dir}/staging.json 读取）。
# stage_img_bytes/sha256 描述本镜像自身，此刻尚未生成→置 0/空串（setup 不使用这两个字段；
# winboot 消费 dist/staging.json 终版）。ROOT_RAW/ROOT_MIN_BYTES/FILES_JSON 后续复用。
ROOT_RAW=$(zstd -l -z --no-headers "$IMAGES_DIR/root.img.zst" 2>/dev/null | awk '{print $1}' || true)
if ! [[ ${ROOT_RAW:-} =~ ^[0-9]+$ ]] || (( ROOT_RAW == 0 )); then
  ROOT_RAW=$(zstd -dc "$IMAGES_DIR/root.img.zst" | wc -c)
fi
# 含扩容余量：解压大小 ×1.1（winboot/setup 用它规划 AOSROOT 最小空间）
ROOT_MIN_BYTES=$(( ROOT_RAW * 11 / 10 ))
FILES_JSON=""
for f in root.img.zst boot.tar.zst esp.tar.zst; do
  s=$(sha256sum "$IMAGES_DIR/$f" | awk '{print $1}')
  b=$(stat -c %s "$IMAGES_DIR/$f")
  FILES_JSON+="{\"name\":\"$f\",\"sha256\":\"$s\",\"size\":$b},"
done
FILES_JSON=${FILES_JSON%,}
cat > "$RS/images/staging.json" <<EOF
{
  "version": "$VERSION",
  "kernel": "$KVER",
  "stage_img_bytes": 0,
  "stage_img_sha256": "",
  "root_min_bytes": $ROOT_MIN_BYTES,
  "boot_bytes": $BOOT_BYTES,
  "files": [$FILES_JSON],
  "built_at": "$(date -Is)"
}
EOF

# ---- 7. 动态定大小、组装 ext4 镜像、出清单 ----
log "7/7 组装 aos-stage.img（大小实测，禁止写死）"
CONTENT_BYTES=$(du -sb "$RS" | awk '{print $1}')
# P0 契约：内容实测 + ext4 元数据 10% + 1GiB 余量，向上取整到 MiB
TOTAL=$(( CONTENT_BYTES * 11 / 10 + STAGE_MARGIN ))
IMG_MIB=$(( (TOTAL + 1024 * 1024 - 1) / (1024 * 1024) ))
IMG=$WORK/aos-stage.img
rm -f "$IMG"
truncate -s "${IMG_MIB}M" "$IMG"
# lazy_*=0：构建期把 inode 表/日志清零，首挂无后台初始化抖动，产物内容也确定
mkfs.ext4 -q -F -L AOSSTAGE -m 0 -E lazy_itable_init=0,lazy_journal_init=0 "$IMG"
LOOP=$(losetup -f --show "$IMG")
mkdir -p "$WORK/mnt"
mount "$LOOP" "$WORK/mnt"
rsync -aHAX --numeric-ids "$RS/" "$WORK/mnt/"
sync
umount "$WORK/mnt"
losetup -d "$LOOP"; LOOP=""

STAGE_SHA=$(sha256sum "$IMG" | awk '{print $1}')
zstd -T0 "-$ZSTD_LEVEL" -f --no-progress "$IMG" -o "$DIST/aos-stage.img.zst"

# staging.json 终版（winboot 消费）：字段名与 core::model::StagingManifest（serde 默认）
# 严格一致；files[] 追加压缩暂存件条目（winboot 下载校验取真实 size/sha256）。
ZST_SHA=$(sha256sum "$DIST/aos-stage.img.zst" | awk '{print $1}')
ZST_BYTES=$(stat -c %s "$DIST/aos-stage.img.zst")
ALL_FILES="$FILES_JSON,{\"name\":\"aos-stage.img.zst\",\"sha256\":\"$ZST_SHA\",\"size\":$ZST_BYTES}"
cat > "$DIST/staging.json" <<EOF
{
  "version": "$VERSION",
  "kernel": "$KVER",
  "stage_img_bytes": $(( IMG_MIB * 1024 * 1024 )),
  "stage_img_sha256": "$STAGE_SHA",
  "root_min_bytes": $ROOT_MIN_BYTES,
  "boot_bytes": $BOOT_BYTES,
  "files": [$ALL_FILES],
  "built_at": "$(date -Is)"
}
EOF
cp "$WORK/grub.cfg" "$DIST/grub.cfg"
( cd "$DIST" && sha256sum aos-stage.img.zst staging.json grub.cfg > SHA256SUMS )

# 自校验：staging.json 必须能被 core::model::StagingManifest 解析（serde 字段漂移即失败）
"$ENGINE" run --rm -e "CARGO_MIRROR=$CARGO_MIRROR" \
  -v "$ROOT/installer:/src:z" -v "$DIST:/dist:ro" -v "$WORK/cargo:/tmp/cargo:z" \
  -w /src "$RUST_IMAGE" \
  bash -c 'set -e
    dnf -y install cargo gcc >/dev/null 2>&1 || \
      dnf -y --disablerepo='\''*updates*'\'' install cargo gcc >/dev/null
    export CARGO_HOME=/tmp/cargo
    if [ -n "$CARGO_MIRROR" ]; then
      mkdir -p "$CARGO_HOME"
      printf "[source.crates-io]\nreplace-with = \"mirror\"\n[source.mirror]\nregistry = \"sparse+%s\"\n" "$CARGO_MIRROR" > "$CARGO_HOME/config.toml"
    fi
    cargo run --release --offline -p aos-installer-core --example validate_staging \
      --target-dir /tmp/ct -- /dist/staging.json 2>/dev/null \
      || cargo run --release -p aos-installer-core --example validate_staging \
           --target-dir /tmp/ct -- /dist/staging.json'

log "完成"
echo "暂存镜像：$DIST/aos-stage.img.zst（img ${IMG_MIB}MiB，压缩后 $(du -h "$DIST/aos-stage.img.zst" | cut -f1)）"
cat "$DIST/staging.json"
