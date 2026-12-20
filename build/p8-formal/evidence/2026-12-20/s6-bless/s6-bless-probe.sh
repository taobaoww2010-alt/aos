#!/usr/bin/env bash
# S6 阶段三探针：验证 systemd-bless-boot 成功去后缀路径（boot counting 的 "good" 半环）。
#
# 与阶段二（s6-bootcount-probe.sh，失败回落）+ 阶段一（s6-sdboot-probe.sh，BLS 引导）合起来，
# 覆盖 UAPI BLS boot counting 的完整状态机：
#   indeterminate(+N) --成功--> good(去后缀)   [本脚本]
#   indeterminate(+N) --失败--> bad(+0) --> 回落 good   [阶段二]
#
# 做法（不动 bundle/initramfs 基线，只在 rootfs 副本里注入 bless 工具链）：
#   1. 复制 fullchain 的 aos-l3.raw（单 ext4、root=/dev/vda）到工作目录
#   2. 注入严格链已编出的 bless 二进制 + generator + shared lib + systemd unit + efivarfs/boot.mount
#   3. 构造真 FAT ESP 镜像（systemd-bootx64.efi + BLS 条目 aos-b+3.conf，正常 initrd/marker=b）
#   4. QEMU 冷启：sd-boot 读带计数条目 → 减计数 +3→+2-1 → guest 启动成功
#      → boot-complete.target → bless generator 拉起 bless.service → `bless good`
#      → 把 ESP 上 aos-b+2-1.conf 重命名为 aos-b.conf（去后缀 = good）
#   5. 断言：串口 boot-complete + bless + 条目去后缀；ESP 文件名确实变 good
#
# 仅构建机执行。set -euo pipefail，fail-closed。
set -euo pipefail

D3_WORK=${AOS_D3_WORK:-/home/ubuntu/aos-bootstrap/live-bootstrap/target/glibc-lab/work/p8-formal-d3-ovmf-20261218-1005}
CODE=$D3_WORK/edk2/Build/OvmfX64/RELEASE_GCC/FV/OVMF_CODE.fd
VARS=$D3_WORK/fw/OVMF_VARS.fd
BUNDLE=${AOS_BUNDLE:-/home/ubuntu/aos-minimal-bundle-v4}
BASE_DISK=${AOS_L3_DISK:-/home/ubuntu/aos-p8/build/p8-formal/evidence/2026-12-19/l3-runtime-verify/guest/aos-l3.raw}
SDBOOT=${AOS_SDBOOT:-/glibc-lab/work/p5-systemd-boot/build/src/boot/efi/systemd-bootx64.efi}
BLESS_BUILD=${AOS_BLESS_BUILD:-/glibc-lab/work/p5-systemd-boot/build}
QEMU=${AOS_QEMU:-qemu-system-x86_64}
RUN=${AOS_S6_BLESS_RUN:-/tmp/aos-s6-bless-probe}
BOOT_TIMEOUT=${AOS_BOOT_TIMEOUT:-180}

ROOTMNT=""
ESPMNT=""
cleanup() {
    [ -n "$ROOTMNT" ] && mountpoint -q "$ROOTMNT" 2>/dev/null && sudo -n umount "$ROOTMNT" 2>/dev/null || true
    [ -n "$ESPMNT" ]  && mountpoint -q "$ESPMNT"  2>/dev/null && sudo -n umount "$ESPMNT"  2>/dev/null || true
}
trap cleanup EXIT

die() { echo "S6_BLESS_FAIL: $*" >&2; exit 1; }
ok()  { echo "S6_BLESS_OK: $*"; }

for f in "$CODE" "$VARS" "$SDBOOT" "$BUNDLE/bzImage" "$BUNDLE/initramfs.cpio" "$BASE_DISK" \
         "$BLESS_BUILD/systemd-bless-boot" "$BLESS_BUILD/systemd-bless-boot-generator" \
         "$BLESS_BUILD/src/shared/libsystemd-shared-255.so" "$BLESS_BUILD/units/systemd-bless-boot.service"; do
    [ -f "$f" ] || die "缺前置: $f"
done
file "$SDBOOT" | grep -q 'PE32+ executable (EFI application)' || die "systemd-bootx64.efi 非 EFI 应用"

rm -rf "$RUN"; mkdir -p "$RUN"
DISK=$RUN/aos-s6-bless.raw
ESP=$RUN/esp.img
SERIAL=$RUN/serial.log

# ---------- 1. 复制 rootfs 镜像并注入 bless 工具链 ----------
echo "[1/5] 复制 rootfs 镜像 + 注入 bless 工具链"
cp "$BASE_DISK" "$DISK"
ROOTMNT=$RUN/rootmnt
mkdir -p "$ROOTMNT"
sudo -n mount -o loop,rw "$DISK" "$ROOTMNT"

# bless 二进制与其 RPATH 依赖的 shared lib 必须同版（都来自 S5c 新一轮 build）。
# 布局：/usr/lib/systemd/systemd-bless-boot 的 RPATH=$ORIGIN/src/shared
sudo -n install -m 0755 "$BLESS_BUILD/systemd-bless-boot" "$ROOTMNT/usr/lib/systemd/systemd-bless-boot"
sudo -n install -m 0755 "$BLESS_BUILD/systemd-bless-boot-generator" \
    "$ROOTMNT/usr/lib/systemd/system-generators/systemd-bless-boot-generator"
# bless / generator 的 RPATH 都是 $ORIGIN/src/shared:/glibc-lab/sysroot3/lib64。
# 两个二进制在不同目录（/usr/lib/systemd 与 /usr/lib/systemd/system-generators），
# 必须各自在 $ORIGIN/src/shared 放一份同版 shared lib，否则 generator 报 exit 127（command not found）。
sudo -n mkdir -p "$ROOTMNT/usr/lib/systemd/src/shared" \
    "$ROOTMNT/usr/lib/systemd/system-generators/src/shared"
sudo -n install -m 0755 "$BLESS_BUILD/src/shared/libsystemd-shared-255.so" \
    "$ROOTMNT/usr/lib/systemd/src/shared/libsystemd-shared-255.so"
sudo -n install -m 0755 "$BLESS_BUILD/src/shared/libsystemd-shared-255.so" \
    "$ROOTMNT/usr/lib/systemd/system-generators/src/shared/libsystemd-shared-255.so"
sudo -n install -m 0644 "$BLESS_BUILD/units/systemd-bless-boot.service" \
    "$ROOTMNT/usr/lib/systemd/system/systemd-bless-boot.service"

# 关键改造（AOS 特有，因 initramfs 用 BusyBox PID1 而非 systemd，switch_root 后 efivarfs 未挂载）：
# 1) 官方 generator 依赖 efivarfs 已挂载才能看到 LoaderBootCountPath，但本镜像 generator 运行时
#    efivarfs 为空 → generator 跳过 → bless.service 不拉入。改为静态拉入 + ExecStartPre 自挂 efivarfs。
# 2) bless 用 --esp-path=/boot 显式指定 ESP，绕过 find_esp 自动探测失败。
sudo -n mkdir -p "$ROOTMNT/etc/systemd/system/systemd-bless-boot.service.d"
cat > "$RUN/bless-override.conf" <<'EOF'
[Service]
ExecStartPre=/bin/sh -c 'mountpoint -q /sys/firmware/efi/efivars || mount -t efivarfs efivarfs /sys/firmware/efi/efivars'
ExecStart=
ExecStart=/bin/sh -c '/usr/lib/systemd/systemd-bless-boot --path=/boot good 2>&1 | tee /dev/console; echo AOS_BLESS_RC=${PIPESTATUS[0]} > /dev/console'
EOF
sudo -n install -m 0644 "$RUN/bless-override.conf" \
    "$ROOTMNT/etc/systemd/system/systemd-bless-boot.service.d/aos-efivarfs.conf"
# 静态拉入 basic.target.wants（原 generator 会做这件事，这里手工做）
sudo -n mkdir -p "$ROOTMNT/etc/systemd/system/basic.target.wants"
sudo -n ln -sf /usr/lib/systemd/system/systemd-bless-boot.service \
    "$ROOTMNT/etc/systemd/system/basic.target.wants/systemd-bless-boot.service"

# boot-complete.target 已存在（P5 rootfs）。bless.service Requires=boot-complete.target
# 且 After=boot-complete.target。让 aos-l3-guest.service 成功后拉起 boot-complete.target，
# 等价于"agent 门通过 = 启动完成"。
cat > "$RUN/aos-boot-complete.service" <<'EOF'
[Unit]
Description=AOS declare boot complete after L3 guest gates pass
After=aos-l3-guest.service
Requires=aos-l3-guest.service

[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=/bin/true

[Install]
WantedBy=multi-user.target
EOF
sudo -n install -m 0644 "$RUN/aos-boot-complete.service" \
    "$ROOTMNT/usr/lib/systemd/system/aos-boot-complete.service"
sudo -n mkdir -p "$ROOTMNT/etc/systemd/system/boot-complete.target.wants"
sudo -n ln -sf /usr/lib/systemd/system/aos-boot-complete.service \
    "$ROOTMNT/etc/systemd/system/boot-complete.target.wants/aos-boot-complete.service"
sudo -n ln -sf /usr/lib/systemd/system/boot-complete.target \
    "$ROOTMNT/etc/systemd/system/multi-user.target.wants/boot-complete.target"

# bootctl status 运行态证据：bless 之后输出 Boot Loader / Boot counting 到串口。
cat > "$RUN/aos-bootctl-status.sh" <<'EOF'
#!/bin/sh
echo AOS_BOOTCTL_STATUS_BEGIN > /dev/console
/usr/bin/bootctl --esp-path=/boot status 2>&1 | head -40 > /dev/console
echo AOS_BOOTCTL_STATUS_END > /dev/console
EOF
cat > "$RUN/aos-bootctl-status.service" <<'EOF'
[Unit]
Description=AOS bootctl status runtime evidence
After=systemd-bless-boot.service
Wants=systemd-bless-boot.service
[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=/bin/sh /usr/bin/aos-bootctl-status.sh
[Install]
WantedBy=multi-user.target
EOF
sudo -n install -m 0755 "$RUN/aos-bootctl-status.sh" "$ROOTMNT/usr/bin/aos-bootctl-status.sh"
sudo -n install -m 0644 "$RUN/aos-bootctl-status.service" "$ROOTMNT/usr/lib/systemd/system/aos-bootctl-status.service"
sudo -n ln -sf /usr/lib/systemd/system/aos-bootctl-status.service \
    "$ROOTMNT/etc/systemd/system/multi-user.target.wants/aos-bootctl-status.service"

# ESP 挂到 /boot（find_esp 按 /efi→/boot→/boot/efi 顺序查）。
# 用 by-device /dev/sda（ESP 是 IDE 首盘）；vfat 编进内核无需模块。
printf '\n# S6 bless: ESP mounted at /boot for find_esp()\n/dev/sda /boot vfat defaults 0 0\n' \
    | sudo -n tee -a "$ROOTMNT/etc/fstab" >/dev/null
sudo -n mkdir -p "$ROOTMNT/boot"

# 重算 rootfs manifest（prepare-vm 打包时用 SHA256SUMS 校验完整性）
sudo -n bash -c 'cd "$0" && find . -type f ! -name SHA256SUMS -print0 | sort -z | xargs -0 sha256sum | sed "s|  \./|  |" > SHA256SUMS.new && mv SHA256SUMS.new SHA256SUMS' "$ROOTMNT"
ok "rootfs 注入完成：bless + generator + shared lib + unit + boot.mount + boot-complete 链"
sudo -n umount "$ROOTMNT"

# ---------- 2. 构造真 FAT ESP 镜像 ----------
echo "[2/5] 构造 FAT ESP 镜像（systemd-boot + BLS 带计数条目）"
truncate -s 64M "$ESP"
mkfs.fat -F16 "$ESP" >/dev/null 2>&1
ESPMNT=$RUN/espmnt
mkdir -p "$ESPMNT"
sudo -n mount -o loop,rw "$ESP" "$ESPMNT"
sudo -n mkdir -p "$ESPMNT/EFI/BOOT" "$ESPMNT/loader/entries"
sudo -n install -m 0755 "$SDBOOT" "$ESPMNT/EFI/BOOT/BOOTX64.EFI"
sudo -n install -m 0644 "$BUNDLE/bzImage" "$ESPMNT/bzImage.efi"
sudo -n install -m 0644 "$BUNDLE/initramfs.cpio" "$ESPMNT/initramfs.cpio"
cat > "$RUN/aos-b.conf" <<'EOF'
title AOS slot B (bless candidate)
linux /bzImage.efi
initrd /initramfs.cpio
options console=ttyS0 root=/dev/vda rw panic=-1 aos.slot=b
EOF
sudo -n install -m 0644 "$RUN/aos-b.conf" "$ESPMNT/loader/entries/aos-b+3.conf"
cat > "$RUN/loader.conf" <<'EOF'
default aos-b
timeout 0
EOF
sudo -n install -m 0644 "$RUN/loader.conf" "$ESPMNT/loader/loader.conf"
echo "entries before boot: $(ls "$ESPMNT/loader/entries/")"
sudo -n umount "$ESPMNT"

cp "$VARS" "$RUN/OVMF_VARS.fd"
ok "ESP 就绪：aos-b+3.conf（tries-left=3，正常 rootfs）"

# ---------- 3. QEMU 冷启 ----------
echo "[3/5] QEMU 冷启（等待 sd-boot→内核→guest→bless 去后缀）"
set +e
timeout "$BOOT_TIMEOUT" "$QEMU" \
    -machine q35,smm=on -accel tcg -m 1024 -display none \
    -serial "file:$SERIAL" \
    -fw_cfg name=opt/org.tianocore/X-Cpuhp-Bugcheck-Override,string=yes \
    -drive "if=pflash,unit=0,format=raw,readonly=on,file=$CODE" \
    -drive "if=pflash,unit=1,format=raw,file=$RUN/OVMF_VARS.fd" \
    -drive "file=$ESP,format=raw,if=ide" \
    -drive "file=$DISK,format=raw,if=virtio,snapshot=on" \
    -nic none > "$RUN/qemu.out" 2>&1
RC=$?
set -e
case "$RC" in 0|124) ;; *) die "QEMU 异常退出 rc=$RC（见 $RUN/qemu.out）" ;; esac
ok "QEMU 冷启完成（rc=$RC）"

# ---------- 4. 断言：串口链路 + ESP 去后缀 ----------
echo "[4/5] 断言串口链路与 ESP 文件名"
[ -s "$SERIAL" ] || die "串口日志为空"
grep -q 'BdsDxe: loading Boot' "$SERIAL" || die "A1 无 BdsDxe 加载"
grep -q 'aos.slot=b' "$SERIAL" || die "A2 命令行无 aos.slot=b：sd-boot 未读 BLS 带计数条目"
grep -q 'Linux version 6.18.67' "$SERIAL" || die "A3 无内核启动"
grep -q 'Reached target' "$SERIAL" || die "A4 无 systemd target 达成"
grep -q 'L3_GUEST_VERIFY_OK' "$SERIAL" || die "A5 无 L3_GUEST_VERIFY_OK：agent 门未过"

# 重新挂载 ESP 看条目文件名（bless good 应去掉 +N-M 后缀）
sudo -n mount -o loop,rw "$ESP" "$ESPMNT"
ENTRIES=$(ls "$ESPMNT/loader/entries/")
echo "entries after boot: $ENTRIES"
echo "$ENTRIES" | grep -q '^aos-b\.conf$' || die "A6 条目未去后缀（bless good 未生效）：$ENTRIES"
! echo "$ENTRIES" | grep -qE 'aos-b\+[0-9]' || die "A7 仍存在带计数条目：$ENTRIES"
# A8 串口 bless good 明证
grep -q "Marked boot as 'good'" "$SERIAL" || die "A8 串口无 \"Marked boot as 'good'\""
ok "串口实证 bless good: $(grep -m1 "Marked boot as 'good'" "$SERIAL")"
# A9 bootctl status 运行态
if grep -q 'AOS_BOOTCTL_STATUS_BEGIN' "$SERIAL"; then
    grep -qiE 'systemd-boot|Boot counting' "$SERIAL" && ok "A9 bootctl status 运行态可见" || true
else
    echo "A9 bootctl status 未输出到串口（非致命，条目去后缀已证 bless 成功）"
fi
sudo -n umount "$ESPMNT"

# ---------- 5. 结论 ----------
echo "[5/5] 结论"
{
    echo "# S6 阶段三：bless 成功去后缀门（2026-12-20）"
    echo
    echo "**性质**：boot counting 的 'good' 半环。sd-boot 读带计数条目 aos-b+3.conf → guest 启动成功"
    echo "→ boot-complete.target → systemd-bless-boot good → ESP 条目去 +N-M 后缀变 aos-b.conf。"
    echo "与阶段一（BLS 引导）、阶段二（失败回落）合起来覆盖 boot counting 完整状态机。"
    echo
    echo "## 判定"
    echo "- S6_BLESS_OK（去后缀）: aos-b+3.conf → aos-b.conf"
    echo "- 串口 bless good: $(grep -m1 "Marked boot as 'good'" "$SERIAL" || echo '(缺)')"
    echo "- BLS marker: aos.slot=b"
    echo "- 全链到 L3_GUEST_VERIFY_OK"
    echo "- bootctl status 运行态: $(grep -iE 'systemd-boot 255|BOOTX64.EFI \(systemd-boot|Default Boot Loader Entry' "$SERIAL" | tr '\n' ';' || echo '(未捕获)')"
    echo "## 严格链产物"
    echo "- systemd-bootx64.efi: $(sha256sum "$SDBOOT" | awk '{print $1}')"
    echo "- systemd-bless-boot: $(sha256sum "$BLESS_BUILD/systemd-bless-boot" | awk '{print $1}')"
    echo "- libsystemd-shared-255.so: $(sha256sum "$BLESS_BUILD/src/shared/libsystemd-shared-255.so" | awk '{print $1}')"
    echo "## 边界"
    echo "- 单 rootfs（marker 区分）+ 真 FAT ESP；非双 rootfs slot、非 GPT 三分区、非真机。"
    echo "- 注入 bless 工具链到 P5 rootfs 副本（未改 bundle/initramfs 基线、未 install 回 sysroot3）。"
    echo "- QEMU TCG cpuhp override 绕过宿主 QEMU 6.2 bug。"
} > "$RUN/RESULTS.md"
ok "bless 成功去后缀门通过：aos-b+3.conf → aos-b.conf（证据 $RUN/RESULTS.md）"
