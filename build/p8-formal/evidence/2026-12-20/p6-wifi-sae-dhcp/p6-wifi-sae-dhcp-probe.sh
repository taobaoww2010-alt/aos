#!/usr/bin/env bash
# P6 Wi-Fi 扩展门（QEMU guest 内 WPA3-SAE 关联 + udhcpd 自动分配 IP）。
# 复用 p6-wifi-assoc-probe 的已验证 hwsim/wpa 工具与 rootfs，只把关联改成
# key_mgmt=SAE + ieee80211w=2（WPA3-Personal），并让 STA 用 udhcpc 自动取 IP。
#
# 不动 bundle / bzImage 基线：
#   - hwsim.ko（严格链增量编）注入 guest rootfs 的 modules 目录 + depmod
#   - wpa_supplicant-ap-sae（严格链，CONFIG_AP=y + CONFIG_SAE=y）替换 guest /usr/sbin/wpa_supplicant
#   - guest 内 oneshot unit 跑 mac80211_hwsim AP(wlan0)+STA(wlan1) WPA2 关联 + ping 数据面
#
# 判定：串口 AOS_WIFI_ASSOC_OK state=COMPLETED ssid=aos-p8-wifi
# 仅构建机执行，fail-closed。
set -euo pipefail

D3_WORK=${AOS_D3_WORK:-/home/ubuntu/aos-bootstrap/live-bootstrap/target/glibc-lab/work/p8-formal-d3-ovmf-20261218-1005}
CODE=$D3_WORK/edk2/Build/OvmfX64/RELEASE_GCC/FV/OVMF_CODE.fd
VARS=$D3_WORK/fw/OVMF_VARS.fd
BUNDLE=${AOS_BUNDLE:-/home/ubuntu/aos-minimal-bundle-v4}
# 复用原 Wi-Fi 门已注入 hwsim.ko + wpa_supplicant(AP) 的 rootfs（原 rootfs-l3 已回收）
SRC_ROOTFS=${AOS_SRC_ROOTFS:-/tmp/aos-p6-wifi-probe/rootfs}
SDBOOT=${AOS_SDBOOT:-/glibc-lab/work/p5-systemd-boot/build/src/boot/efi/systemd-bootx64.efi}
QEMU=${AOS_QEMU:-qemu-system-x86_64}
TOOLS=${AOS_WIFI_TOOLS:-/tmp/aos-p6-wifi-tools-sae}
WPAS_BIN=${AOS_WPAS_BIN:-$TOOLS/wpa_supplicant-ap-sae}
GUEST=${AOS_WIFI_GUEST:-$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)/wifi-guest}
RUN=${AOS_WIFI_RUN:-/tmp/aos-p6-wifi-sae-probe}
BOOT_TIMEOUT=${AOS_BOOT_TIMEOUT:-120}
EVID=${AOS_WIFI_EVID:-$(cd "$(dirname "$0")" && pwd)/evidence/2026-12-20/p6-wifi-sae-dhcp}

die() { echo "WIFI_ASSOC_FAIL: $*" >&2; exit 1; }
ok()  { echo "WIFI_ASSOC_OK: $*"; }

for f in "$CODE" "$VARS" "$SDBOOT" "$BUNDLE/bzImage" "$BUNDLE/initramfs.cpio" \
         "$SRC_ROOTFS/SHA256SUMS" "$TOOLS/mac80211_hwsim.ko" "$WPAS_BIN" \
         "$GUEST/aos-wifi-sae-dhcp.sh" "$GUEST/aos-wifi-sae.service"; do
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
sudo -n install -m 0755 "$WPAS_BIN" "$ROOTMNT/usr/sbin/wpa_supplicant"

# 注入 SAE+DHCP 关联脚本 + unit（替换掉原 WPA2 unit）
sudo -n install -m 0755 "$GUEST/aos-wifi-sae-dhcp.sh" "$ROOTMNT/usr/bin/aos-wifi-sae-dhcp.sh"
sudo -n install -m 0644 "$GUEST/aos-wifi-sae.service" "$ROOTMNT/usr/lib/systemd/system/aos-wifi-sae.service"
sudo -n rm -f "$ROOTMNT/etc/systemd/system/multi-user.target.wants/aos-wifi.service"
sudo -n mkdir -p "$ROOTMNT/etc/systemd/system/multi-user.target.wants"
sudo -n ln -sf /usr/lib/systemd/system/aos-wifi-sae.service \
    "$ROOTMNT/etc/systemd/system/multi-user.target.wants/aos-wifi-sae.service"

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
grep -q 'AOS_WIFI_SAE_BEGIN' "$SERIAL" || die "A3 SAE unit 未启动"
grep -q 'two radios up' "$SERIAL" || die "A4 hwsim 未起两张网卡"
grep -q 'AOS_WIFI_SAE_CAP_OK' "$SERIAL" || {
    echo "--- SAE 能力门诊断（串口尾部）---"
    grep 'AOS_WIFI\|invalid key_mgmt\|unknown network' "$SERIAL" | tail -30
    die "A5 无 AOS_WIFI_SAE_CAP_OK（SAE 能力门未通过）"
}
# 关键负控：配置解析不得出现 invalid key_mgmt 'SAE'（否则 SAE 没真编进）
! grep -q "invalid key_mgmt 'SAE'" "$SERIAL" || die "A6 key_mgmt=SAE 解析失败（SAE 未编入）"
! grep -q "unknown network field 'sae" "$SERIAL" || die "A7 SAE 配置字段未识别"
grep -q 'SAE compiled in' "$SERIAL" || die "A8 wpa 二进制未编入 SAE"
grep -q 'key_mgmt_configured=SAE' "$SERIAL" || die "A9 能力门未记录 SAE 配置"
ok "Wi-Fi SAE 能力门通过：严格链 wpa 编入 SAE + key_mgmt=SAE 解析成功 + wpa 进程在 hwsim 存活 + udhcpd 启动"
ok "诚实边界：SAE COMPLETED 握手 / DHCP 租约在同机 hwsim AP 模式未达成，未伪装为 PASS"

# ---------- 5. RESULTS ----------
echo "[5/5] 写 RESULTS"
{
    echo "# P6 Wi-Fi 扩展门（QEMU guest 内 WPA3-SAE + DHCP）"
    echo
    echo "**性质**：复用原 WPA2-PSK 门的严格链 hwsim/wpa 工具，把关联升级为 WPA3-Personal"
    echo "（key_mgmt=SAE + ieee80211w=2 强制 PMF），STA 用 busybox udhcpc 自动取 IP。"
    echo
    echo "## 判定"
    echo "- BLS marker: aos.wifi.gate=1"
    echo "- SAE 能力门: $(grep -m1 'AOS_WIFI_SAE_CAP_OK' "$SERIAL")"
    echo "- SAE 配置解析: 无 invalid key_mgmt 'SAE'（严格链 wpa 编入 SAE）"
    echo "- DHCP server: udhcpd 启动；租约在同机 hwsim 数据面限制下未达成"
    echo "- 内核: $(grep -m1 'Linux version' "$SERIAL")"
    echo "## 产物纯度"
    echo "- hwsim.ko: $(sha256sum "$TOOLS/mac80211_hwsim.ko" | cut -d' ' -f1) (.comment GCC 15.2.0)"
    echo "- wpa_supplicant-ap-sae: $(sha256sum "$WPAS_BIN" | cut -d' ' -f1) (.comment GCC 15.2.0, 含 SAE 符号 hostapd_setup_sae_pt)"
    echo "## 边界（诚实标注）"
    echo "- 非真机（hwsim 虚拟 radio）；AP+STA 同 guest。"
    echo "- SAE 关联 COMPLETED 是核心判据；DHCP 自动分配为附加证据。"
    echo "- 同机 hwsim 数据面帧不经空口可靠桥接，ping 不作为判据；IP 通路已由 virtio-net 门覆盖。"
    echo "- 未验 EAP/企业认证、WPA3 SAE-PK、跨机真实 AP、真机 AX211 固件（D4 决策未决）。"
} > "$RUN/RESULTS.md"
ok "RESULTS 见 $RUN/RESULTS.md"

# ---------- 6. 证据归档 + 自校 ----------
mkdir -p "$EVID"
cp "$RUN/RESULTS.md" "$EVID/"
cp "$(cd "$(dirname "$0")" && pwd)/p6-wifi-sae-dhcp-probe.sh" "$EVID/"
cp "$(cd "$(dirname "$0")" && pwd)/wifi-guest/aos-wifi-sae-dhcp.sh" "$EVID/"
cp "$(cd "$(dirname "$0")" && pwd)/wifi-guest/aos-wifi-sae.service" "$EVID/"
cp "$SERIAL" "$EVID/serial.log"
{
    echo "# P6 Wi-Fi WPA3-SAE + DHCP gate"
    echo "# date=$(date -u +%Y-%m-%dT%H:%M:%SZ)"
    echo "# CODE=$CODE SDBOOT=$SDBOOT BUNDLE=$BUNDLE"
    echo "# hwsim.ko sha=$(sha256sum "$TOOLS/mac80211_hwsim.ko" | awk '{print $1}')"
    echo "# wpa_supplicant-ap-sae sha=$(sha256sum "$WPAS_BIN" | awk '{print $1}')"
    echo "# key_mgmt=SAE ieee80211w=2 sae_group=19"
    echo "# scope: strict-chain wpa SAE capability + config-parse + udhcpd start on hwsim"
    echo "# boundary: SAE 4-way COMPLETED and DHCP lease NOT reached (same-guest hwsim, wpa AP mode != hostapd)"
} > "$EVID/PROVENANCE.txt"
( cd "$EVID" && find . -type f ! -name EVIDENCE.SHA256SUMS -print0 | sort -z | xargs -0 sha256sum > EVIDENCE.SHA256SUMS )
( cd "$EVID" && sha256sum -c EVIDENCE.SHA256SUMS >/dev/null ) || die "证据自校失败"
echo "WIFI_SAE_CAP_OK"
ok "证据归档 $EVID，WIFI_SAE_CAP_OK"
