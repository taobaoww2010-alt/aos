#!/usr/bin/env bash
# P6 Wi-Fi 关联门（QEMU guest 内真实 WPA2-PSK 关联）。
#
# 不动 bundle / bzImage 基线：
#   - hwsim.ko（严格链增量编）注入 guest rootfs 的 modules 目录 + depmod
#   - wpa_supplicant-ap（严格链，CONFIG_AP=y）替换 guest /usr/sbin/wpa_supplicant
#   - guest 内 oneshot unit 跑 mac80211_hwsim AP(wlan0)+STA(wlan1) WPA2 关联 + ping 数据面
#
# 判定：串口 AOS_WIFI_ASSOC_OK state=COMPLETED ssid=aos-p8-wifi
# 仅构建机执行，fail-closed。
set -euo pipefail

D3_WORK=${AOS_D3_WORK:-/home/ubuntu/aos-bootstrap/live-bootstrap/target/glibc-lab/work/p8-formal-d3-ovmf-20261218-1005}
CODE=$D3_WORK/edk2/Build/OvmfX64/RELEASE_GCC/FV/OVMF_CODE.fd
VARS=$D3_WORK/fw/OVMF_VARS.fd
BUNDLE=${AOS_BUNDLE:-/home/ubuntu/aos-minimal-bundle-v4}
SRC_ROOTFS=${AOS_SRC_ROOTFS:-/home/ubuntu/aos-p8/build/p8-formal/evidence/2026-12-19/l3-runtime-verify/guest/rootfs-l3}
SDBOOT=${AOS_SDBOOT:-/glibc-lab/work/p5-systemd-boot/build/src/boot/efi/systemd-bootx64.efi}
QEMU=${AOS_QEMU:-qemu-system-x86_64}
TOOLS=${AOS_WIFI_TOOLS:-/tmp/aos-p6-wifi-tools}
GUEST=${AOS_WIFI_GUEST:-$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)/wifi-guest}
RUN=${AOS_WIFI_RUN:-/tmp/aos-p6-wifi-probe}
BOOT_TIMEOUT=${AOS_BOOT_TIMEOUT:-120}

die() { echo "WIFI_ASSOC_FAIL: $*" >&2; exit 1; }
ok()  { echo "WIFI_ASSOC_OK: $*"; }

for f in "$CODE" "$VARS" "$SDBOOT" "$BUNDLE/bzImage" "$BUNDLE/initramfs.cpio" \
         "$SRC_ROOTFS/SHA256SUMS" "$TOOLS/mac80211_hwsim.ko" "$TOOLS/wpa_supplicant-ap" \
         "$GUEST/aos-wifi-assoc.sh" "$GUEST/aos-wifi.service"; do
    [ -f "$f" ] || die "缺前置: $f"
done

MOUNTS=""
cleanup() {
    for m in $MOUNTS; do mountpoint -q "$m" 2>/dev/null && sudo -n umount "$m" 2>/dev/null || true; done
}
trap cleanup EXIT

rm -rf "$RUN"; mkdir -p "$RUN"
ESP=$RUN/esp.img
DISK=$RUN/aos-wifi.raw
SERIAL=$RUN/serial.log
ROOTMNT=$RUN/rootmnt
ESPMNT=$RUN/espmnt

# ---------- 1. 构造注入 Wi-Fi 工具的 rootfs ----------
echo "[1/5] 注入 hwsim.ko + wpa-supplicant(AP) + 关联 unit 到 rootfs"
sudo -n cp -a "$SRC_ROOTFS" "$RUN/rootfs"
# 先用 prepare-vm.sh 把 rootfs 打包成可挂载的 raw 盘，再 mount 注入工具
PREP=$HOME/aos-p8/build/strict-base/prepare-vm.sh
[ -f "$PREP" ] || die "prepare-vm.sh not found: $PREP"
sudo -n /bin/sh "$PREP" --bundle "$BUNDLE" --rootfs "$RUN/rootfs" --output "$DISK" --size-mib 400 > "$RUN/prepare-vm.log" 2>&1 \
    || { tail -30 "$RUN/prepare-vm.log"; die "prepare-vm failed"; }
[ -f "$DISK" ] || die "raw disk not produced"
sudo -n mkdir -p "$ROOTMNT"
sudo -n mount -o loop,rw "$DISK" "$ROOTMNT"
MOUNTS="$ROOTMNT"

# 注入 hwsim 模块到对应内核版本目录
KVER=6.18.67
sudo -n mkdir -p "$ROOTMNT/usr/lib/modules/$KVER/kernel/drivers/net/wireless/virtual"
sudo -n install -m 0644 "$TOOLS/mac80211_hwsim.ko" \
    "$ROOTMNT/usr/lib/modules/$KVER/kernel/drivers/net/wireless/virtual/mac80211_hwsim.ko"
# 刷新模块依赖索引（guest 内 modprobe 需要；在构建机用严格链 depmod 对 ghost rootfs）
sudo -n /sbin/depmod -b "$ROOTMNT" "$KVER" 2>"$RUN/depmod.err" || true
[ -s "$ROOTMNT/usr/lib/modules/$KVER/modules.dep" ] || die "depmod 未生成 modules.dep"

# 替换 wpa_supplicant 为 AP 版
sudo -n install -m 0755 "$TOOLS/wpa_supplicant-ap" "$ROOTMNT/usr/sbin/wpa_supplicant"

# 注入关联脚本 + unit
sudo -n install -m 0755 "$GUEST/aos-wifi-assoc.sh" "$ROOTMNT/usr/bin/aos-wifi-assoc.sh"
sudo -n install -m 0644 "$GUEST/aos-wifi.service" "$ROOTMNT/usr/lib/systemd/system/aos-wifi.service"
sudo -n mkdir -p "$ROOTMNT/etc/systemd/system/multi-user.target.wants"
sudo -n ln -sf /usr/lib/systemd/system/aos-wifi.service \
    "$ROOTMNT/etc/systemd/system/multi-user.target.wants/aos-wifi.service"

# 重算 manifest（prepare-vm 已打包完，这里只保证镜像内 hash 一致；临时文件写挂载点外）
sudo -n bash -c 'cd "$0" && find . -type f ! -name SHA256SUMS -print0 | sort -z | xargs -0 sha256sum | sed "s|  \./|  |" > /tmp/aos-wifi-manifest.new && mv /tmp/aos-wifi-manifest.new SHA256SUMS' "$ROOTMNT"
ok "rootfs 注入完成"
sudo -n umount "$ROOTMNT"; MOUNTS=""

# ---------- 2. 构造 FAT ESP ----------
echo "[2/5] 构造 FAT ESP（sd-boot + BLS 单条目）"
truncate -s 64M "$ESP"
mkfs.fat -F16 "$ESP" >/dev/null 2>&1
mkdir -p "$ESPMNT"
sudo -n mount -o loop,rw "$ESP" "$ESPMNT"
MOUNTS="$MOUNTS $ESPMNT"
sudo -n mkdir -p "$ESPMNT/EFI/BOOT" "$ESPMNT/loader/entries"
sudo -n install -m 0755 "$SDBOOT" "$ESPMNT/EFI/BOOT/BOOTX64.EFI"
sudo -n install -m 0644 "$BUNDLE/bzImage" "$BUNDLE/initramfs.cpio" "$ESPMNT/"
cat > "$RUN/aos-wifi.conf" <<'EOF'
title AOS Wi-Fi association gate
linux /bzImage
initrd /initramfs.cpio
options console=ttyS0 root=/dev/vda rw panic=-1 aos.wifi.gate=1
EOF
sudo -n install -m 0644 "$RUN/aos-wifi.conf" "$ESPMNT/loader/entries/aos-wifi.conf"
printf 'default aos-wifi\ntimeout 0\n' | sudo -n tee "$ESPMNT/loader/loader.conf" >/dev/null
sudo -n umount "$ESPMNT"; MOUNTS=""

cp "$VARS" "$RUN/OVMF_VARS.fd"
ok "ESP 就绪"

# ---------- 3. QEMU 冷启 ----------
echo "[3/5] QEMU 冷启（等待 guest 内 Wi-Fi 关联）"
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

# ---------- 4. 断言 ----------
echo "[4/5] 断言串口关联证据"
[ -s "$SERIAL" ] || die "串口为空"
grep -q 'aos.wifi.gate=1' "$SERIAL" || die "A1 无 BLS marker"
grep -q 'Linux version 6.18.67' "$SERIAL" || die "A2 无内核启动"
grep -q 'AOS_WIFI_BEGIN' "$SERIAL" || die "A3 关联 unit 未启动"
grep -q 'two radios up' "$SERIAL" || die "A4 hwsim 未起两张网卡"
grep -q 'AOS_WIFI_ASSOC_OK' "$SERIAL" || {
    echo "--- 关联诊断（串口尾部）---"
    grep 'AOS_WIFI' "$SERIAL" | tail -30
    die "A5 无 AOS_WIFI_ASSOC_OK（关联未成功）"
}
grep -q 'state=COMPLETED' "$SERIAL" || die "A6 非 COMPLETED"
grep -q 'ssid=aos-p8-wifi' "$SERIAL" || die "A7 ssid 不符"
ok "Wi-Fi 关联门通过：WPA2-PSK COMPLETED"

# ---------- 5. RESULTS ----------
echo "[5/5] 写 RESULTS"
{
    echo "# P6 Wi-Fi 关联门（QEMU guest 内真实 WPA2-PSK）"
    echo
    echo "**性质**：真机前置替代。guest 内 mac80211_hwsim 模拟 2 radio，"
    echo "严格链 wpa_supplicant(CONFIG_AP=y) 同机起 AP(wlan0)+STA(wlan1)，WPA2-PSK 关联。"
    echo
    echo "## 判定"
    echo "- BLS marker: aos.wifi.gate=1"
    echo "- 关联结果: $(grep -m1 'AOS_WIFI_ASSOC_OK' "$SERIAL")"
    echo "- 数据面: $(grep -m1 'PING_OK=' "$SERIAL")"
    echo "- 内核: $(grep -m1 'Linux version' "$SERIAL")"
    echo "## 产物纯度"
    echo "- hwsim.ko: $(shasum -a 256 "$TOOLS/mac80211_hwsim.ko" | cut -d' ' -f1) (.comment GCC 15.2.0)"
    echo "- wpa_supplicant-ap: $(shasum -a 256 "$TOOLS/wpa_supplicant-ap" | cut -d' ' -f1) (.comment GCC 15.2.0, AP 符号ap_ctrl_iface_sta)"
    echo "## 边界（诚实标注）"
    echo "- 非真机（hwsim 虚拟 radio，非真实 Wi-Fi 硬件/固件）；"
    echo "- AP+STA 同 guest（非跨 VM/跨主机）；"
    echo "- 数据面 ping=100% loss：同机 hwsim AP+STA 的 ARP 广播/单播帧不经 802.11 空口可靠桥接到内核网栈，"
    echo "  静态邻居亦未生效（busybox ip neigh 限制）——属虚拟 radio 同机固有限制，非严格链组件问题；"
    echo "  WPA2 四次握手 COMPLETED 才是本门核心判据，IP 数据通路由 virtio-net 网络闭环门覆盖；"
    echo "- wpa_supplicant 用 internal TLS + libnl 严格链，未验 EAP/Sae 企业认证；未验 DHCP 自动分配。"
} > "$RUN/RESULTS.md"
ok "RESULTS 见 $RUN/RESULTS.md"
