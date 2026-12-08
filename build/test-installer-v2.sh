#!/bin/bash
# AOS 安装引导 v2：QEMU + OVMF 无人值守端到端验收（P5，164 构建机上运行）
#
# 用途：验证「winboot 等价注入 → 首启 setup 自动安装 → 磁盘引导 LUKS 解锁 →
#   greetd 就绪」全链路，含事后离线断言与故障注入重入用例。
#   winboot 等价注入 = 脚本在宿主上直接建末尾 AOSSTAGE 分区、解压写入
#   aos-stage.img、按 core::grub 布局投放 shim/grubx64/grub.cfg（不需要 Windows）。
#
# 输入：
#   dist/staging/{aos-stage.img.zst, staging.json, grub.cfg}  （build-staging.sh 产物）
#   build/output/installer/images/{esp.tar.zst, root.img.zst} （引导壳与根大小基准）
#
# 用法（164 上，root）：
#   sudo bash build/test-installer-v2.sh all        # 全流程（含故障注入）
#   sudo bash build/test-installer-v2.sh prepare    # 只做测试盘 + winboot 等价注入
#   sudo bash build/test-installer-v2.sh install    # 引导暂存跑 setup（装完自动重启退出）
#   sudo bash build/test-installer-v2.sh boot       # 磁盘引导：LUKS 解锁 → greetd 就绪
#   sudo bash build/test-installer-v2.sh verify     # 离线断言分区/BLS/fstab/首启/ESP/Windows
#   sudo bash build/test-installer-v2.sh fault      # 故障注入：载荷展开中断 → 重入续跑
#   SKIP_BUILD=1 sudo -E bash build/test-installer-v2.sh all   # 复用已有 dist/staging 产物
#
# 依赖（164）：qemu-system-x86_64、qemu-img、qemu-nbd + nbd 内核模块、OVMF（4M 版）、
#   parted、mkfs.vfat/mkfs.ext4、zstd、tar、cryptsetup、python3、sha256sum、dd。
#
# 前置：P2 的 aos-setup 须已实现无人值守执行序列（本脚本按 spec §4.2 与
#   core::unattend 参数集断言；setup 为占位实现时相关用例如实报 FAIL）。

set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)

# ---- 164 环境路径/工具假设（待主线程在 164 核对）----
STAGING_DIR=${STAGING_DIR:-$ROOT/dist/staging}                  # build-staging.sh 输出
IMAGES=${IMAGES:-$ROOT/build/output/installer/images}           # 载荷三件套目录
QEMU=${QEMU:-qemu-system-x86_64}
OVMF_CODE=${OVMF_CODE:-/usr/share/OVMF/OVMF_CODE_4M.fd}         # test-bootstrap.sh 同款
OVMF_VARS_SEED=${OVMF_VARS_SEED:-/usr/share/OVMF/OVMF_VARS_4M.fd}
NBD=${NBD:-/dev/nbd0}
W=${W:-/var/tmp/aos-installer-v2-test}

DISK=$W/disk.qcow2
VARS=$W/OVMF_VARS.fd
MNT=$W/mnt
DISK_SIZE=${DISK_SIZE:-64G}          # 64G：ESP + 8G“Windows” + gap + 暂存
MEM=${MEM:-4096}
SMP=${SMP:-2}
# 等待策略：每轮上限 5 分钟，到点即中止并出报告（不静默空等）。
# 600s 而非 300s：实测安装 8-10 分钟，硬砍到 300s 会每轮误判失败。
INSTALL_TIMEOUT=${INSTALL_TIMEOUT:-600}
BOOT_TIMEOUT=${BOOT_TIMEOUT:-300}
FAULT_AFTER=${FAULT_AFTER:-120}      # 故障注入：等待载荷展开标记的上限秒数

# 无人值守参数集：对齐 core::unattend::Unattend（注意 ssh 取值为 1/true，非 on）
AOS_USER=${AOS_USER:-amy}
AOS_PASS=${AOS_PASS:-<test-password>}     # 账户口令 = LUKS 解锁口令（core::model 校验逻辑）
CMDLINE=${CMDLINE:-"aos.disk=/dev/vda aos.user=$AOS_USER aos.password=$AOS_PASS aos.enc=luks aos.net=skip aos.ssh=1"}
# setup 进度日志中“载荷展开”阶段的匹配串（P2 落地后按其日志微调）
UNPACK_RE=${UNPACK_RE:-'展开根文件系统|root\.img|unpack'}
# 首启就绪匹配：greetd 拉起 / 登录提示（boot 阶段串口匹配）
READY_RE=${READY_RE:-'greetd|Welcome to AOS|login:'}
# LUKS 解锁提示匹配（dracut/systemd-cryptsetup 提示语）
PASSPHRASE_RE=${PASSPHRASE_RE:-'passphrase|password for|口令'}

SKIP_BUILD=${SKIP_BUILD:-0}

# ---- 结果汇总 ----
RESULTS=()
pass() { RESULTS+=("PASS  $1"); echo "  [PASS] $1"; }
fail() { RESULTS+=("FAIL  $1"); echo "  [FAIL] $1"; }
warn() { RESULTS+=("WARN  $1"); echo "  [WARN] $1"; }
summary() {
  echo; echo "======== 验收汇总 ========"
  printf '%s\n' "${RESULTS[@]}"
  local nf=0; for r in "${RESULTS[@]}"; do [[ $r == FAIL* ]] && nf=$((nf+1)); done
  echo "-------------------------"
  echo "共 ${#RESULTS[@]} 项，FAIL $nf 项"
  [[ $nf -eq 0 ]] || exit 1
}

log() { echo "== $* =="; }
need_root() { [[ $EUID -eq 0 ]] || { echo "请用 root 运行：sudo $0 $*" >&2; exit 1; }; }

need_tools() {
  local miss=0
  for t in "$QEMU" qemu-img qemu-nbd parted mkfs.vfat mkfs.ext4 zstd tar cryptsetup python3 sha256sum sfdisk; do
    command -v "$t" >/dev/null 2>&1 || { echo "缺少依赖：$t" >&2; miss=1; }
  done
  [[ -r $OVMF_CODE && -r $OVMF_VARS_SEED ]] || { echo "缺少 OVMF：$OVMF_CODE / $OVMF_VARS_SEED（待核对）" >&2; exit 1; }
  [[ $miss -eq 0 ]] || exit 1
}

# ---- nbd 挂接 qcow2（宿主侧分区操作统一走 nbd，不依赖 libguestfs）----
NBD_UP=0
nbd_connect() {
  modprobe nbd max_part=16 2>/dev/null || true
  qemu-nbd -d "$NBD" 2>/dev/null || true   # 清掉上轮可能残留的连接
  qemu-nbd -c "$NBD" -f qcow2 "$DISK"
  NBD_UP=1
  # 只等容量生效——空盘此时没有分区节点，等 p1 会必然超时
  local nbdfs sz=0
  nbdfs=/sys/block/$(basename "$NBD")/size
  for _ in $(seq 1 40); do
    sz=$(cat "$nbdfs" 2>/dev/null || echo 0)
    [[ ${sz:-0} -gt 0 ]] && break
    sleep 0.5
  done
  [[ ${sz:-0} -gt 0 ]] || { echo "nbd 容量未生效：$NBD" >&2; exit 1; }
  partprobe "$NBD" 2>/dev/null || true
  udevadm settle --timeout=20 || true
}
# 分区节点出现等待（建区/重连后使用）
wait_part() {  # $1=分区节点 $2=描述
  for _ in $(seq 1 40); do [[ -b "$1" ]] && return 0; sleep 0.5; done
  echo "分区节点未出现：$1（$2）" >&2
  exit 1
}
nbd_disconnect() {
  [[ $NBD_UP -eq 1 ]] || return 0
  qemu-nbd -d "$NBD" 2>/dev/null || true
  # qemu-nbd -d 是异步的：返回后 qemu-nbd 进程仍可能短暂持有 qcow2 写锁，
  # 紧接着启动 QEMU 会报 Failed to get "write" lock（fault 重入踩过）。
  # 必须等该进程真正退出再继续。
  local i
  for i in $(seq 1 60); do
    pgrep -f "qemu-nbd.*${DISK}" >/dev/null 2>&1 || break
    sleep 0.25
  done
  NBD_UP=0
}
cleanup() {
  set +e
  for m in "$MNT/esp" "$MNT/win" "$MNT/root" "$MNT/boot" "$MNT/luks"; do umount "$m" 2>/dev/null; done
  cryptsetup close aos-verify 2>/dev/null
  nbd_disconnect
  set -e
}
trap cleanup EXIT

# 读 sfdisk json，按分区名输出 "设备 起始字节 大小字节"（对齐 core::partition 的判定源）
# 真实结构：{"partitiontable":{"partitions":[{"node":...,"start":...,"size":...}]}}
part_by_name() {
  sfdisk --json "$NBD" 2>/dev/null | python3 -c '
import json,sys
want=sys.argv[1].upper()
d=json.load(sys.stdin)
for p in (d.get("partitiontable") or {}).get("partitions", []):
    if (p.get("name") or "").upper()==want:
        print(p["node"], p["start"]*512, p["size"]*512); break
' "$1" || true
}

# Windows EFI 目录内容快照：同时校验文件集合与每个文件的 SHA256。
windows_esp_snapshot() {
  ( cd "$MNT/esp" && find EFI/Microsoft -type f -print0 | sort -z | xargs -0 -r sha256sum )
}

# ---- 0. 产物就绪 ----
ensure_staging() {
  if [[ $SKIP_BUILD == 1 ]]; then
    log "SKIP_BUILD=1，复用 $STAGING_DIR"
  else
    log "构建暂存包（build-staging.sh）"
    DIST="$STAGING_DIR" IMAGES_DIR="$IMAGES" bash "$ROOT/build/build-staging.sh"
  fi
  for f in aos-stage.img.zst staging.json grub.cfg SHA256SUMS; do
    [[ -s $STAGING_DIR/$f ]] || { echo "缺少 $STAGING_DIR/$f（先跑 build/build-staging.sh）" >&2; exit 1; }
  done
  ( cd "$STAGING_DIR" && sha256sum -c SHA256SUMS >/dev/null ) || { echo "暂存包 SHA256SUMS 校验失败" >&2; exit 1; }
  STAGE_BYTES=$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["stage_img_bytes"])' "$STAGING_DIR/staging.json")
  ROOT_MIN_BYTES=$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["root_min_bytes"])' "$STAGING_DIR/staging.json")
  log "暂存包就绪：stage=${STAGE_BYTES} root_min=${ROOT_MIN_BYTES}"
}

# ---- 1. 造测试盘 + winboot 等价注入 ----
prepare() {
  log "prepare：创建 ${DISK_SIZE} qcow2（ESP + MS 数据分区 + 末尾 gap/AOSSTAGE）"
  nbd_disconnect
  rm -rf "$W"
  mkdir -p "$MNT/esp" "$MNT/win" "$MNT/root" "$MNT/boot" "$MNT/stage" "$W/esp"
  qemu-img create -f qcow2 "$DISK" "$DISK_SIZE" >/dev/null
  nbd_connect

  parted -s "$NBD" mklabel gpt
  parted -s "$NBD" mkpart ESP fat32 1MiB 513MiB
  parted -s "$NBD" set 1 esp on
  # MS 数据分区模拟 Windows（parted 3.4 无 type 子命令，类型 GUID 用 sgdisk 设）
  parted -s "$NBD" mkpart "Windows" 513MiB 8513MiB
  sgdisk --typecode=2:ebd0a0a2-b87e-4cbb-8320-87d02ee9b956 "$NBD" >/dev/null
  # 暂存分区置于磁盘末尾（core::partition 设计：删暂存后根可直接向右扩容）
  local disk_mib stage_mb stage_start
  # qemu-nbd 持有写锁时 qemu-img 打不开镜像，容量直接问 nbd 块设备
  disk_mib=$(( $(blockdev --getsize64 "$NBD") / 1048576 ))
  stage_mb=$(( (STAGE_BYTES + 256*1024*1024 + 1048575) / 1048576 ))
  stage_start=$(( disk_mib - stage_mb - 2 ))   # 末尾留 2MiB 给备份 GPT
  parted -s "$NBD" mkpart AOSSTAGE ext4 "${stage_start}MiB" 100%
  partprobe "$NBD" 2>/dev/null || true
  udevadm settle --timeout=20 || true
  wait_part "${NBD}p1" ESP
  wait_part "${NBD}p2" WINDATA
  wait_part "${NBD}p3" AOSSTAGE
  parted -s "$NBD" unit MiB print

  mkfs.vfat -F32 -n ESP "${NBD}p1" >/dev/null
  mkfs.vfat -F32 -n WINDATA "${NBD}p2" >/dev/null

  # “Windows”数据分区内容与指纹（安装后必须原样保留）
  mount "${NBD}p2" "$MNT/win"
  mkdir -p "$MNT/win/Windows"
  echo "mock windows install $(date -Is)" > "$MNT/win/Windows/setupmark.txt"
  sync; umount "$MNT/win"
  dd if="${NBD}p2" bs=8M status=none | sha256sum | awk '{print $1}' > "$W/win.sha256"

  # ruzstd 等价：zstd 解压直写暂存分区（镜像自带 ext4 + LABEL=AOSSTAGE，无需预格式化）
  log "注入暂存镜像到末尾分区（${stage_mb}MiB）"
  zstd -dc "$STAGING_DIR/aos-stage.img.zst" | dd of="${NBD}p3" bs=8M status=none conv=notrunc

  # ESP 引导链：按 core::grub 布局（esp_efi_files + esp_cfg_targets）
  zstd -dc "$IMAGES/esp.tar.zst" | tar -x -C "$W/esp"
  mount "${NBD}p1" "$MNT/esp"
  mkdir -p "$MNT/esp/EFI/BOOT" "$MNT/esp/EFI/fedora" "$MNT/esp/EFI/aos" "$MNT/esp/EFI/Microsoft/Boot"
  cp "$W/esp/EFI/fedora/shimx64.efi" "$MNT/esp/EFI/BOOT/BOOTX64.EFI"
  cp "$W/esp/EFI/fedora/shimx64.efi" "$MNT/esp/EFI/fedora/shimx64.efi"
  cp "$W/esp/EFI/fedora/grubx64.efi" "$MNT/esp/EFI/BOOT/grubx64.efi"
  cp "$W/esp/EFI/fedora/grubx64.efi" "$MNT/esp/EFI/fedora/grubx64.efi"
  # Windows 启动壳（模拟 BCD/bootmgfw，安装全程禁止触碰）
  printf 'MOCK-WINDOWS-BOOTMGR' > "$MNT/esp/EFI/Microsoft/Boot/bootmgfw.efi"
  # 暂存 grub.cfg：模板来自 core::grub::staging_cfg（build-staging.sh 导出），
  # 测试侧仅在 linux 行追加无人值守 aos.* 参数，不改模板本体
  sed -E "s|^([[:space:]]*linux /live/vmlinuz.*)$|\1 ${CMDLINE}|" \
    "$STAGING_DIR/grub.cfg" > "$W/grub.cfg"
  grep -q "aos\.disk=" "$W/grub.cfg" || { echo "grub.cfg 注入无人值守参数失败" >&2; exit 1; }
  cp "$W/grub.cfg" "$MNT/esp/EFI/BOOT/grub.cfg"
  cp "$W/grub.cfg" "$MNT/esp/EFI/fedora/grub.cfg"
  cp "$W/grub.cfg" "$MNT/esp/EFI/aos/grub.cfg"
  windows_esp_snapshot > "$W/windows-esp.sha256"
  sync; umount "$MNT/esp"

  mkdir -p "$MNT/stage"
  mount "${NBD}p3" "$MNT/stage"
  for fw in adlp_dmc.bin.xz adlp_guc_70.bin.xz; do
    [[ -f $MNT/stage/usr/lib/firmware/i915/$fw ]] || {
      echo "暂存镜像缺少 Intel GPU 固件 i915/$fw" >&2
      exit 1
    }
  done
  # 安全回归：载荷里故意放入伪造 Windows 引导器。若 setup 仍整包解到 ESP，
  # bootmgfw.efi 必被覆盖；正确实现只解到 /run，再按白名单复制。
  log "向测试载荷注入伪造 Windows 引导器（验证 Microsoft 目录字节级不变）"
  mkdir -p "$W/esp-poison/EFI/Microsoft/Boot"
  printf 'AOS-MUST-NOT-OVERWRITE-WINDOWS-BOOTMGR' > "$W/esp-poison/EFI/Microsoft/Boot/bootmgfw.efi"
  zstd -dc "$MNT/stage/images/esp.tar.zst" > "$W/esp-poison.tar"
  tar -rf "$W/esp-poison.tar" -C "$W/esp-poison" EFI/Microsoft/Boot/bootmgfw.efi
  zstd -q -f -12 --no-progress "$W/esp-poison.tar" -o "$MNT/stage/images/esp.tar.zst"
  ( cd "$MNT/stage/images" && sha256sum root.img.zst boot.tar.zst esp.tar.zst > SHA256SUMS )
  python3 - "$MNT/stage/images/staging.json" <<'PY'
import hashlib, json, pathlib, sys
p = pathlib.Path(sys.argv[1])
data = json.loads(p.read_text())
esp = p.parent / "esp.tar.zst"
for item in data["files"]:
    if item["name"] == "esp.tar.zst":
        item["sha256"] = hashlib.sha256(esp.read_bytes()).hexdigest()
        item["size"] = esp.stat().st_size
p.write_text(json.dumps(data, indent=2) + "\n")
PY

  # 可选：把本机新编的 aos-setup + unit 注入暂存根（AOS_SETUP_BIN 指向二进制）。
  # 放在 prepare 内部，保证 fault 用例重建盘后同样带上当前二进制。
  if [[ -n ${AOS_SETUP_BIN:-} ]]; then
    [[ -x $AOS_SETUP_BIN ]] || { echo "AOS_SETUP_BIN 不可执行：$AOS_SETUP_BIN" >&2; exit 1; }
    install -m 0755 "$AOS_SETUP_BIN" "$MNT/stage/usr/bin/aos-setup"
    cp -f "$ROOT/installer/setup/systemd/aos-setup.service" "$MNT/stage/etc/systemd/system/aos-setup.service"
    echo "已注入 aos-setup：$AOS_SETUP_BIN"
  fi
  sync; umount "$MNT/stage"
  nbd_disconnect

  cp "$OVMF_VARS_SEED" "$VARS"
  # 记录根镜像解压大小，供“根分区已扩容”断言
  zstd -l -z --no-headers "$IMAGES/root.img.zst" 2>/dev/null | awk '{print $1}' > "$W/root_raw" \
    || zstd -dc "$IMAGES/root.img.zst" | wc -c > "$W/root_raw"
  log "prepare 完成：$DISK"
}

# ---- QEMU 启动器：OVMF fallback 路径引导，串口落盘，-no-reboot 捕获安装后重启 ----
qemu_run() {  # $1=串口日志 $2=qmp socket
  local serial=$1 qmp=$2 extra=()
  [[ -e /dev/kvm ]] && extra=(-enable-kvm -cpu host)
  timeout "${QEMU_TIMEOUT:-1200}" "$QEMU" \
    -machine q35 -m "$MEM" -smp "$SMP" "${extra[@]}" \
    -drive if=pflash,format=raw,readonly=on,file="$OVMF_CODE" \
    -drive if=pflash,format=raw,file="$VARS" \
    -drive file="$DISK",format=qcow2,if=none,id=d0 -device virtio-blk-pci,drive=d0 \
    -netdev user,id=n0 -device virtio-net-pci,netdev=n0 \
    -display none -monitor none -serial "file:$serial" \
    -qmp "unix:$qmp,server,nowait" -no-reboot &
  local qpid=$!
  # 快速失败看护：串口一出现 INSTALL_FAILED 立即终止，不空等超时（rc=3）
  while kill -0 "$qpid" 2>/dev/null; do
    if grep -aq "INSTALL_FAILED" "$serial" 2>/dev/null; then
      kill "$qpid" 2>/dev/null; wait "$qpid" 2>/dev/null || true
      return 3
    fi
    sleep 5
  done
  wait "$qpid"
}


qemu_args_json() {  # boot 阶段 python 运行器用的同参数组（串口走 unix socket 双向通信）
  python3 -c '
import json,os
extra=["-enable-kvm","-cpu","host"] if os.path.exists("/dev/kvm") else []
args=[os.environ["QEMU"],"-machine","q35","-m",os.environ["MEM"],"-smp",os.environ["SMP"],*extra,
 "-drive","if=pflash,format=raw,readonly=on,file="+os.environ["OVMF_CODE"],
 "-drive","if=pflash,format=raw,file="+os.environ["VARS"],
 "-drive","file="+os.environ["DISK"]+",format=qcow2,if=none,id=d0",
 "-device","virtio-blk-pci,drive=d0",
 "-netdev","user,id=n0","-device","virtio-net-pci,netdev=n0",
 "-display","none","-monitor","none",
 # -serial stdio 经管道读取在实测中读不到任何字节；chardev socket 稳定且可写回口令
 "-chardev","socket,id=ser0,path="+os.environ["SER"]+",server=on,wait=off",
 "-serial","chardev:ser0",
 "-qmp","unix:"+os.environ["QMP"]+",server,nowait","-no-reboot"]
print(json.dumps(args))
'
}

# ---- 2. 安装阶段：引导暂存内核，setup 无人值守执行，完成后重启（-no-reboot 退出）----
install_phase() {
  log "install：OVMF 引导暂存 setup（串口 $W/console-install.log）"
  local rc=0
  qemu_run "$W/console-install.log" "$W/qmp-install" || rc=$?
  # -no-reboot 下 setup 发起 reboot 会让 qemu 以非 0 退出；超时（124）视为未完成
  if [[ $rc -eq 124 ]]; then
    fail "安装阶段超时未完成（rc=124）"
    return 1
  fi
  if [[ $rc -eq 3 ]]; then
    fail "安装过程报错已中止（串口见 INSTALL_FAILED）"
    grep -a "✗ \|INSTALL_FAILED" "$W/console-install.log" | tail -4
    return 1
  fi
  if grep -Eiq 'reboot|Shutting down|Broadcast halt' "$W/console-install.log"; then
    pass "安装阶段完成并触发自动重启"
  else
    fail "安装阶段未观察到重启迹象（rc=$rc，查 $W/console-install.log）"
    return 1
  fi
}

# ---- 3. 首启阶段：磁盘引导 → LUKS 解锁（串口喂口令）→ greetd 就绪 ----
# 测试专用：给已安装系统的 BLS 追加 serial console。产品默认不写（笔记本无串口，
# 会把 /dev/console 指到不存在的 ttyS0，真机就没法在屏幕上输入解锁口令）。
# 这里 console=ttyS0 放最后使 /dev/console 落到串口，自动化才能喂口令。
prepare_boot_cmdline() {
  nbd_connect
  local boot_part boot_mnt=$MNT/boot
  boot_part=$(part_by_name AOSBOOT | awk '{print $1}')
  [[ -n $boot_part ]] || { nbd_disconnect; fail "未找到 AOSBOOT 分区"; return 1; }
  mkdir -p "$boot_mnt"
  mount "$boot_part" "$boot_mnt"
  local f
  for f in "$boot_mnt"/loader/entries/*.conf; do
    [[ -f $f ]] || continue
    sed -i -E '/^options /{/console=ttyS0/!s/$/ console=ttyS0,115200/}' "$f"
  done
  sync; umount "$boot_mnt"; nbd_disconnect
}

boot_phase() {
  log "boot：磁盘引导已装系统，等待 LUKS 解锁与 greetd（串口 $W/console-boot.log）"
  prepare_boot_cmdline || return 1
  cat > "$W/boot_runner.py" <<'PY'
# 串口走 unix socket 与 QEMU 双向通信：匹配 LUKS 提示自动喂解锁口令，
# 匹配就绪标记后经 QMP 关机。（-serial stdio 经管道实测读不到字节，故改 socket）
import json, os, re, socket, subprocess, sys, time

args = json.loads(sys.argv[1])
log_path = os.environ["BOOT_LOG"]
ser_path = os.environ["SER"]
qmp_path = os.environ["QMP"]
pass_re = re.compile(os.environ["PASSPHRASE_RE"].encode(), re.I)
ready_re = re.compile(os.environ["READY_RE"].encode(), re.I)
luks_pass = os.environ["AOS_PASS"].encode()
deadline = time.time() + float(os.environ.get("BOOT_TIMEOUT", "600"))

p = subprocess.Popen(args)
log = open(log_path, "wb", buffering=0)

sock = None
while time.time() < deadline and p.poll() is None:
    try:
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        s.settimeout(1.0)
        s.connect(ser_path)
        sock = s
        break
    except OSError:
        try:
            s.close()
        except Exception:
            pass
        time.sleep(0.5)

buf = b""
answered, last_answer = 0, 0.0
ready = False
while sock is not None and time.time() < deadline and p.poll() is None:
    try:
        chunk = sock.recv(4096)
    except socket.timeout:
        continue
    except OSError:
        break
    if not chunk:
        break
    log.write(chunk)
    buf = (buf + chunk)[-4096:]
    if ready_re.search(buf):
        ready = True
        break
    if pass_re.search(buf) and answered < 5 and time.time() - last_answer > 5:
        try:
            sock.sendall(luks_pass + b"\n")
        except OSError:
            break
        answered += 1
        last_answer = time.time()
        buf = b""
if sock is not None:
    sock.close()
rc = 0 if ready else 1
if ready:
    # QMP 优雅关机，落盘已安装系统的 journal/分区，便于 verify 断言
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    try:
        s.settimeout(10)
        s.connect(qmp_path)
        s.sendall(b'{"execute":"qmp_capabilities"}\n'); time.sleep(0.3)
        s.sendall(b'{"execute":"system_powerdown"}\n'); time.sleep(1)
    except OSError:
        pass
    finally:
        s.close()
    try:
        p.wait(timeout=60)
    except subprocess.TimeoutExpired:
        p.kill()
else:
    p.kill()
print(f"boot_runner: ready={ready} answered={answered} rc={rc}", file=sys.stderr)
sys.exit(rc)
PY
  local rc=0 qargs
  # qemu_args_json 从环境读参数：必须先导出，否则 KeyError 输出空串，
  # boot_runner 侧 json.loads("") 直接 JSONDecodeError（曾踩过）
  export QEMU MEM SMP OVMF_CODE VARS DISK QMP="$W/qmp-boot" SER="$W/serial-boot.sock"
  rm -f "$QMP" "$SER"
  qargs=$(qemu_args_json)
  [[ -n $qargs ]] || { fail "构造 QEMU 参数失败（qemu_args_json 无输出）"; return 1; }
  BOOT_LOG="$W/console-boot.log" PASSPHRASE_RE="$PASSPHRASE_RE" READY_RE="$READY_RE" \
  AOS_PASS="$AOS_PASS" BOOT_TIMEOUT="$BOOT_TIMEOUT" \
    python3 "$W/boot_runner.py" "$qargs" || rc=$?
  if [[ $rc -eq 0 ]]; then
    pass "首启：磁盘引导 → LUKS 解锁 → greetd 就绪（串口匹配）"
  else
    fail "首启未达 greetd 就绪（查 $W/console-boot.log）"
    return 1
  fi
}

# ---- 4. 离线断言 ----
verify_offline() {
  log "verify：离线挂载检查分区/BLS/fstab/首启/ESP/Windows"
  nbd_connect

  # 4.1 暂存分区已删除（按分区名 + 文件系统标签双重确认；lsblk 直读设备，不吃 blkid 缓存）
  if [[ -n $(part_by_name AOSSTAGE) ]] || lsblk -lnpo LABEL "$NBD" | grep -qx AOSSTAGE; then
    fail "暂存分区 AOSSTAGE 仍存在（setup 未清理）"
  else
    pass "暂存分区已删除"
  fi

  local bootroot rootline
  bootroot=$(part_by_name AOSBOOT); rootline=$(part_by_name AOSROOT)
  if [[ -z $bootroot || -z $rootline ]]; then
    fail "缺少 AOSBOOT/AOSROOT 分区：'$bootroot' '$rootline'"
    nbd_disconnect; return 1
  fi
  pass "AOSBOOT/AOSROOT 分区就位"

  # 4.2 根分区扩容：分区大小 ≥ root.img 解压实测大小（吸收暂存空间的证据）
  local root_bytes root_raw
  root_bytes=$(echo "$rootline" | awk '{print $3}')
  root_raw=$(cat "$W/root_raw" 2>/dev/null || echo 0)
  if (( root_raw > 0 && root_bytes >= root_raw )); then
    pass "AOSROOT 已扩容（${root_bytes} ≥ root.img 解压 ${root_raw}）"
  else
    fail "AOSROOT 未扩容（分区 ${root_bytes}，root.img 解压 ${root_raw}）"
  fi

  # 4.3 LUKS 容器 + 解锁
  local root_dev
  root_dev=$(echo "$rootline" | awk '{print $1}')
  if [[ $(blkid -s TYPE -o value "$root_dev") == crypto_LUKS ]]; then
    pass "AOSROOT 为 LUKS 容器（aos.enc=luks 生效）"
  else
    fail "AOSROOT 不是 LUKS：$(blkid "$root_dev")"
    nbd_disconnect; return 1
  fi
  printf '%s' "$AOS_PASS" | cryptsetup open "$root_dev" aos-verify --key-file=- \
    || { fail "LUKS 口令解锁失败（离线 cryptsetup）"; nbd_disconnect; return 1; }
  mount /dev/mapper/aos-verify "$MNT/root" || { fail "挂载根文件系统失败"; nbd_disconnect; return 1; }
  local boot_dev
  boot_dev=$(echo "$bootroot" | awk '{print $1}')
  mount "$boot_dev" "$MNT/boot" || { fail "挂载 AOSBOOT 失败"; nbd_disconnect; return 1; }

  # 4.4 BLS：rd.luks.uuid + root=UUID + 无 nomodeset + /ostree 内核路径
  local bls
  bls=$(ls "$MNT/boot"/loader/entries/*.conf 2>/dev/null | head -1)
  if [[ -z $bls ]]; then
    fail "AOSBOOT 无 BLS 条目"
  else
    local opts
    opts=$(grep '^options ' "$bls")
    if grep -q 'rd\.luks\.uuid=' <<<"$opts" && grep -q 'root=UUID=' <<<"$opts"; then
      pass "BLS 含 rd.luks.uuid 与 root=UUID"
    else
      fail "BLS options 缺 rd.luks.uuid/root=UUID: $opts"
    fi
    if grep -q 'nomodeset' <<<"$opts"; then
      fail "BLS 残留 nomodeset"
    else
      pass "BLS 无 nomodeset"
    fi
    if grep -E '^(linux|initrd) /ostree/' "$bls" >/dev/null; then
      pass "BLS 内核路径为 /ostree（无 /boot 前缀）"
    else
      fail "BLS 内核路径异常：$(grep -E '^(linux|initrd) ' "$bls")"
    fi
  fi

  # 4.5 fstab：写入 deployment /etc，含 /boot、/boot/efi、/var bind
  local dep
  dep=$(ls -d "$MNT/root"/ostree/deploy/*/deploy/*.0 2>/dev/null | head -1)
  if [[ -n $dep && -f $dep/etc/fstab ]] && \
     grep -q ' /boot ' "$dep/etc/fstab" && grep -q ' /boot/efi ' "$dep/etc/fstab" && \
     grep -q ' /var .*bind' "$dep/etc/fstab"; then
    pass "fstab 落位 deployment /etc（/boot、/boot/efi、/var bind）"
  else
    fail "fstab 缺失或条目不全（$dep/etc/fstab）"
  fi

  # 4.6 firstboot.done 清理状态在 verify_preboot 里断言：
  # aos-firstboot 首启会消费 owner.conf 并重建 firstboot.done，boot 之后再查必然不符。

  # 4.7 ESP：fallback 可引导 + 引导接管（暂存 cfg 已替换）+ Windows 启动壳保留
  mount "${NBD}p1" "$MNT/esp"
  if [[ -s $MNT/esp/EFI/BOOT/BOOTX64.EFI ]]; then
    pass "ESP 存在 fallback \\EFI\\BOOT\\BOOTX64.EFI"
  else
    fail "ESP 缺 BOOTX64.EFI"
  fi
  if grep -rq 'AOSSTAGE' "$MNT/esp/EFI/BOOT/grub.cfg" 2>/dev/null; then
    fail "ESP grub.cfg 仍指向暂存（setup 未替换引导接管）"
  else
    pass "ESP grub.cfg 已切换为正式引导"
  fi
  if [[ -f $MNT/esp/EFI/Microsoft/Boot/bootmgfw.efi ]]; then
    pass "Windows 启动壳（bootmgfw.efi）保留"
  else
    fail "Windows 启动壳被删除"
  fi
  if diff -u "$W/windows-esp.sha256" <(windows_esp_snapshot) > "$W/windows-esp.diff"; then
    pass "Windows EFI 目录文件集合与内容字节级不变"
  else
    fail "Windows EFI 目录被修改或新增文件：$(cat "$W/windows-esp.diff")"
  fi
  if find "$MNT/esp/EFI/Microsoft" -type f \( -iname 'grub*' -o -iname 'shim*' -o -iname 'mmx64.efi' \) | grep -q .; then
    fail "Microsoft 引导目录混入 AOS 文件"
  else
    pass "Microsoft 引导目录无 AOS 文件污染"
  fi

  # 4.8 Windows 数据分区未被破坏
  local win_now
  win_now=$(dd if="${NBD}p2" bs=8M status=none | sha256sum | awk '{print $1}')
  if [[ $win_now == $(cat "$W/win.sha256") ]]; then
    pass "Windows 数据分区字节级完好"
  else
    fail "Windows 数据分区被改动"
  fi

  umount "$MNT/esp" "$MNT/boot" "$MNT/root"
  cryptsetup close aos-verify
  nbd_disconnect
}

# ---- 4b. 首启前断言：owner.conf 已写、firstboot.done 已清 ----
# 必须紧跟 install 执行：aos-firstboot 首启时消费 owner.conf（建 owner 账号）
# 并重建 firstboot.done，boot 之后这两项状态已合法反转。
verify_preboot() {
  log "verify-preboot：owner.conf / firstboot.done（首启前状态）"
  nbd_connect
  cryptsetup open --key-file <(printf '%s' "$AOS_PASS") "${NBD}p5" aos-verify 2>/dev/null \
    || cryptsetup open --key-file <(printf '%s' "$AOS_PASS") "$(part_by_name AOSROOT | awk '{print $1}')" aos-verify
  mkdir -p "$MNT/root"
  mount /dev/mapper/aos-verify "$MNT/root"
  local dep
  dep=$(ls -d "$MNT/root"/ostree/deploy/*/deploy/*.0 2>/dev/null | head -1)
  if [[ -n $dep && -f $dep/etc/aos/owner.conf ]] && \
     grep -q "AOS_OWNER_USER='$AOS_USER'" "$dep/etc/aos/owner.conf"; then
    pass "owner.conf 落位且用户为 $AOS_USER"
  else
    fail "owner.conf 缺失或用户不符"
  fi
  if ls "$MNT/root"/ostree/deploy/*/var/lib/aos/firstboot.done >/dev/null 2>&1; then
    fail "firstboot.done 未清理（首启会回退演示账号）"
  else
    pass "firstboot.done 已清理"
  fi
  umount "$MNT/root"; cryptsetup close aos-verify; nbd_disconnect
}

# ---- 5. 故障注入：载荷展开阶段 kill → 重启重入 setup 续跑 ----
fault_case() {
  log "fault：载荷展开中断注入"
  prepare   # 全新盘，避免与 happy path 状态耦合

  local serial=$W/console-fault.log qmp=$W/qmp-fault rc=0
  local extra=()
  [[ -e /dev/kvm ]] && extra=(-enable-kvm -cpu host)
  "$QEMU" -machine q35 -m "$MEM" -smp "$SMP" "${extra[@]}" \
    -drive if=pflash,format=raw,readonly=on,file="$OVMF_CODE" \
    -drive if=pflash,format=raw,file="$VARS" \
    -drive file="$DISK",format=qcow2,if=none,id=d0 -device virtio-blk-pci,drive=d0 \
    -netdev user,id=n0 -device virtio-net-pci,netdev=n0 \
    -display none -monitor none -serial "file:$serial" \
    -qmp "unix:$qmp,server,nowait" -no-reboot &
  local pid=$!
  # 等到载荷展开标记出现（或 FAULT_AFTER 秒兜底）后强杀
  local waited=0 hit=0
  while (( waited < FAULT_AFTER )) && kill -0 "$pid" 2>/dev/null; do
    if grep -Eqi "$UNPACK_RE" "$serial" 2>/dev/null; then hit=1; break; fi
    sleep 2; waited=$((waited+2))
  done
  kill -9 "$pid" 2>/dev/null || true
  wait "$pid" 2>/dev/null || true
  # 等 QEMU 真正退出并释放 qcow2 写锁：否则紧接着的重入 install 会因
  # "Failed to get write lock" 直接起不来（曾踩过，锁释放有短暂延迟）
  local gone=0
  for _ in $(seq 1 40); do
    kill -0 "$pid" 2>/dev/null || { gone=1; break; }
    sleep 0.5
  done
  [[ $gone -eq 1 ]] || { fail "中断注入：QEMU 未能退出（磁盘锁未释放）"; return 1; }
  sleep 2
  if [[ $hit -eq 1 ]]; then
    log "在载荷展开阶段注入中断"
  else
    warn "未捕获展开标记（P2 日志格式待对齐），按 ${FAULT_AFTER}s 兜底中断"
  fi

  # 中断后暂存分区必须仍在（可重入的前提），Windows 启动壳必须完好
  nbd_connect
  if [[ -n $(part_by_name AOSSTAGE) ]]; then
    pass "中断后暂存分区保留（可重入前提）"
  else
    fail "中断后暂存分区丢失"
  fi
  mount "${NBD}p1" "$MNT/esp"
  if [[ -f $MNT/esp/EFI/Microsoft/Boot/bootmgfw.efi ]]; then
    pass "中断后 Windows 启动壳完好"
  else
    fail "中断后 Windows 启动壳丢失"
  fi
  if diff -u "$W/windows-esp.sha256" <(windows_esp_snapshot) > "$W/windows-esp-fault.diff"; then
    pass "中断后 Windows EFI 目录字节级不变"
  else
    fail "中断后 Windows EFI 目录被修改：$(cat "$W/windows-esp-fault.diff")"
  fi
  sync; umount "$MNT/esp"; nbd_disconnect

  # 重启应重入 setup 并续跑完成
  install_phase || { fail "故障注入：重启未能完成安装"; return 1; }
  verify_preboot   # 首启前状态（owner.conf / firstboot.done）
  cp "$OVMF_VARS_SEED" "$VARS"   # 重入用干净 OVMF 变量，排除前轮干扰
  boot_phase || { fail "故障注入：重入后首启失败"; return 1; }
  pass "故障注入：中断后重启重入 setup 并跑完全程"

  # 事后仍要过完整离线断言（含 Windows 分区完好）
  verify_offline
}

case "${1:-all}" in
  prepare) need_root "$@"; need_tools; ensure_staging; prepare ;;
  install) need_root "$@"; need_tools; install_phase ;;
  boot)    need_root "$@"; need_tools; boot_phase ;;
  verify)  need_root "$@"; need_tools; verify_offline; summary ;;
  verify-preboot) need_root "$@"; need_tools; verify_preboot; summary ;;
  fault)   need_root "$@"; need_tools; ensure_staging; fault_case; summary ;;
  all)
    need_root "$@"; need_tools; ensure_staging
    prepare
    install_phase || { summary; exit 1; }
    verify_preboot          # 首启会反转 owner.conf/firstboot.done，必须在 boot 前查
    boot_phase    || { summary; exit 1; }
    verify_offline
    fault_case
    summary ;;
  *) echo "用法：sudo $0 {prepare|install|boot|verify|fault|all}" >&2; exit 2 ;;
esac
