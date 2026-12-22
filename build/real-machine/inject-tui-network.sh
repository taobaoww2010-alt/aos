#!/usr/bin/env bash
# 在构建机把一个严格链 rootfs 副本改造成"联网 + txt 交互界面"版：
#   1) 注入 aos-tui（静态）+ 常驻 agent runtime（aos-comp-headless + aos-agent-chat）
#   2) 注入 tty1 autologin getty → 登录后直接进 aos-tui（framebuffer console 可见）
#   3) 注入 Wi-Fi 配置：wpa_supplicant.conf(SSID 803) + networkd wlan + regulatory.db
#   4) AX211 固件 ucode（D4 决策：用户已授权"接受固件例外"）注入：
#      从真机 linux-firmware 拷来、解压为明文（严格链内核 CONFIG_FW_LOADER_COMPRESS
#      not set，不能加载 .xz）。这是闭源 blob 例外，明确标注非严格链自编译件。
#
# 输入是 rootfs 目录（不是真机），全程在构建机，零真机风险。
# 用法：ROOTFS=/tmp/aos-realmachine-l3-rootfs TUI=/tmp/aos-tui-build/aos-tui \
#       REGDB=/path/regulatory.db FWDIR=/tmp/aos-tui-fw ./inject-tui-network.sh
set -euo pipefail

ROOTFS=${ROOTFS:-/tmp/aos-realmachine-l3-rootfs}
TUI=${TUI:-/tmp/aos-tui-build/aos-tui}
PROBE_WS=/home/ubuntu/aos-l3-probe/ws
REGDB=${REGDB:-/lib/firmware/regulatory.db}
FWDIR=${FWDIR:-/tmp/aos-tui-fw}   # 明文 ucode/pnvm（从真机固件解压）
SSID=${AOS_WIFI_SSID:-803}
PSK=${AOS_WIFI_PSK:-CHANGE-ME-WIFI-PSK}
INJECT_FW=${INJECT_FW:-YES}        # D4 已授权"接受固件例外"，默认注入

die(){ echo "INJECT_FAIL: $*" >&2; exit 1; }
ok(){ echo "INJECT_OK: $*"; }

[ -d "$ROOTFS" ] || die "缺 rootfs $ROOTFS"
[ -x "$TUI" ] || die "缺 aos-tui $TUI"
[ -x "$PROBE_WS/target/release/aos-comp-headless" ] || die "缺 aos-comp-headless"
[ -x "$PROBE_WS/target/release/aos-agent-chat" ] || die "缺 aos-agent-chat"
[ -f "$REGDB" ] || die "缺 regulatory.db $REGDB"

# 幂等：重复执行先清掉上次注入的件
for f in \
  usr/bin/aos-tui usr/bin/aos-comp-headless usr/bin/aos-agent-chat \
  usr/lib/systemd/system/aos-tui@.service \
  usr/lib/systemd/system/aos-agent-runtime.service \
  usr/lib/systemd/system/wpa_supplicant@.service \
  etc/systemd/system/getty@tty1.service.d/override.conf \
  etc/systemd/system/aos-l3-guest.service.d/override.conf \
  etc/wpa_supplicant/wpa_supplicant.conf \
  etc/systemd/network/25-wlan.network \
  usr/lib/firmware/regulatory.db \
  usr/lib/firmware/regulatory.db.p7s \
  usr/lib/firmware/iwlwifi-so-a0-gf-a0-89.ucode \
  usr/lib/firmware/iwlwifi-ty-a0-gf-a0-89.ucode \
  usr/lib/firmware/iwlwifi-so-a0-gf-a0.pnvm \
  usr/lib/firmware/iwlwifi-ty-a0-gf-a0.pnvm \
  usr/lib/firmware/AOS_D4_FIRMWARE_EXCEPTION.txt \
  AOS_TUI_NETWORK_PATHS.txt AOS_TUI_NETWORK_MANIFEST.txt; do
  rm -f "$ROOTFS/$f" 2>/dev/null || true
done

echo "=== 1/4 注入静态二进制 ==="
install -m 0755 "$TUI" "$ROOTFS/usr/bin/aos-tui"
install -m 0755 "$PROBE_WS/target/release/aos-comp-headless" "$ROOTFS/usr/bin/aos-comp-headless"
install -m 0755 "$PROBE_WS/target/release/aos-agent-chat" "$ROOTFS/usr/bin/aos-agent-chat"
for f in aos-tui aos-comp-headless aos-agent-chat; do
  file "$ROOTFS/usr/bin/$f" | grep -q static || die "$f 非静态件"
done
ok "三个静态件已注入"

echo "=== 2/4 注入 systemd unit ==="
# 常驻 agent runtime：headless 网关 + chat（离线 mock 后端，知识/身份仍在）。
# 环境变量与 L3 guest 一致，保证 IPC socket 路径 /run/aos/ipc.sock 对 TUI 可见。
cat > "$ROOTFS/usr/lib/systemd/system/aos-agent-runtime.service" <<'UNIT'
[Unit]
Description=AOS Agent runtime (headless IPC gateway + chat backend)
After=network.target
Before=aos-tui@tty1.service

[Service]
Type=simple
Environment=XDG_RUNTIME_DIR=/run/aos
Environment=XDG_STATE_HOME=/var/lib/aos/agent
Environment=XDG_CONFIG_HOME=/etc/aos
Environment=AOS_WILL_DIR=/var/lib/aos/will
Environment=AOS_OPENCODE_URL=http://127.0.0.1:1
# 日志写文件，不占 framebuffer console（真机屏幕要与 TUI 交互，不能被日志刷屏）
Environment=RUST_LOG=warn
ExecStartPre=/usr/bin/mkdir -p /run/aos /var/lib/aos/agent /var/lib/aos/will /var/log/aos
# 先起 headless 网关，再起 chat；输出重定向到日志文件而非 /dev/console
ExecStart=/bin/sh -c '/usr/bin/aos-comp-headless --backend headless >>/var/log/aos/comp.log 2>&1 & CPID=$!; /usr/bin/aos-agent-chat >>/var/log/aos/chat.log 2>&1 & APID=$!; wait $CPID $APID'
Restart=always
RestartSec=2

[Install]
WantedBy=multi-user.target
UNIT

# TUI：绑 tty1，autologin root 后直接进 aos-tui（framebuffer console 可见）
cat > "$ROOTFS/usr/lib/systemd/system/aos-tui@.service" <<'UNIT'
[Unit]
Description=AOS txt UI on %I (framebuffer console)
After=aos-agent-runtime.service
Requires=aos-agent-runtime.service
Conflicts=serial-getty@.service
Conflicts=aos-console.service

[Service]
Type=idle
Environment=TERM=linux
Environment=XDG_RUNTIME_DIR=/run/aos
ExecStartPre=/usr/bin/mkdir -p /run/aos
# 真机拍屏发现 i915 drm_WARN_ON / snd_hda deferred probe 等内核 printk
# 在 TUI 清屏之后仍刷到 framebuffer console。降 console_loglevel 到 3(KERN_ERR)，
# 只压 console 输出；dmesg 环形缓冲区不受影响，诊断仍可事后读取。
# 查证（kernel.org printk-basics）：console_loglevel 没有独立 sysctl 文件，
# 它是 /proc/sys/kernel/printk 四个值里的第一个，echo N 只改第一个值。
# 用 || true 兜底：sysctl 不可写也不能拖垮 TUI（否则 unit 反复重启、prompt 出不来）。
ExecStartPre=/bin/sh -c 'echo 3 > /proc/sys/kernel/printk || true'
ExecStart=/usr/bin/aos-tui
Restart=always
RestartSec=1
StandardInput=tty
StandardOutput=tty
StandardError=tty
TTYPath=/dev/%I
TTYReset=yes
TTYVHangup=yes
TTYVTDisallocate=no
UtmpIdentifier=tty%I

[Install]
WantedBy=multi-user.target
UNIT

mkdir -p "$ROOTFS/etc/systemd/system/getty@tty1.service.d"
cat > "$ROOTFS/etc/systemd/system/getty@tty1.service.d/override.conf" <<'UNIT'
[Unit]
# 让 getty@tty1 与 aos-tui@tty1 互斥；实际交互界面由 aos-tui 提供
Conflicts=aos-tui@tty1.service
UNIT

# L3 验证 unit 默认把结果 tee 到 /dev/console，会刷屏（L3 跑得比 TUI 慢，
# 30s+ 的输出与交互界面混在一起）。用 drop-in 去掉 console，只写文件。
mkdir -p "$ROOTFS/etc/systemd/system/aos-l3-guest.service.d"
cat > "$ROOTFS/etc/systemd/system/aos-l3-guest.service.d/override.conf" <<'UNIT'
[Service]
# 覆盖原 ExecStart（ExecStart= 先清空，再写新值）；L3 结果只落文件，不占屏幕
ExecStart=
ExecStart=/bin/sh -c "/usr/bin/aos-l3-guest-run.sh >/run/aos-l3/result.txt 2>&1"
UNIT
ok "L3 guest console 输出已分流到文件（drop-in）"

# enable：符号链接
# wpa_supplicant 实例服务（网络接口由 %i 指定，如 wlan0）
cat > "$ROOTFS/usr/lib/systemd/system/wpa_supplicant@.service" <<'UNIT'
[Unit]
Description=WPA supplicant on %I
After=network-pre.target
Before=network.target

[Service]
Type=simple
ExecStart=/usr/sbin/wpa_supplicant -i %I -c /etc/wpa_supplicant/wpa_supplicant.conf -D nl80211
Restart=always
RestartSec=2

[Install]
WantedBy=multi-user.target
UNIT

mkdir -p "$ROOTFS/etc/systemd/system/multi-user.target.wants"
ln -sf /usr/lib/systemd/system/aos-agent-runtime.service \
  "$ROOTFS/etc/systemd/system/multi-user.target.wants/aos-agent-runtime.service"
ln -sf /usr/lib/systemd/system/aos-tui@.service \
  "$ROOTFS/etc/systemd/system/multi-user.target.wants/aos-tui@tty1.service"
# wpa_supplicant 由 udev/networkd 在 wlan 出现时按需拉起；QEMU 验证用 hwsim 显式 enable
ok "systemd unit 已注入并 enable（agent-runtime + tui@tty1 + wpa_supplicant@）"

echo "=== 3/4 注入 Wi-Fi 配置 ==="
mkdir -p "$ROOTFS/etc/wpa_supplicant" "$ROOTFS/etc/systemd/network" "$ROOTFS/usr/lib/firmware"
cat > "$ROOTFS/etc/wpa_supplicant/wpa_supplicant.conf" <<EOF
ctrl_interface=/run/wpa_supplicant
update_config=1
country=CN

network={
    ssid="$SSID"
    psk="$PSK"
    key_mgmt=WPA-PSK
}
EOF
chmod 600 "$ROOTFS/etc/wpa_supplicant/wpa_supplicant.conf"
cat > "$ROOTFS/etc/systemd/network/25-wlan.network" <<'EOF'
[Match]
Name=wlan*

[Network]
DHCP=yes
DNS=192.0.2.1

[DHCP]
RouteMetric=100
EOF
install -m 0644 "$REGDB" "$ROOTFS/usr/lib/firmware/regulatory.db"
# cfg80211 REQUIRE_SIGNED_REGDB=y：必须带签名，否则 regulatory.db 被拒
if [ -f "$REGDB.p7s" ]; then
  install -m 0644 "$REGDB.p7s" "$ROOTFS/usr/lib/firmware/regulatory.db.p7s"
else
  echo "WARN: 缺 $REGDB.p7s（CONFIG_CFG80211_REQUIRE_SIGNED_REGDB=y 下 regdb 可能被拒）"
fi
ok "Wi-Fi 配置已注入（SSID=$SSID；regulatory.db + 签名已放）"

echo "=== 4/4 注入 AX211 固件（D4 例外：闭源 blob，非严格链自编译件）==="
FW_MANIFEST=""
if [ "$INJECT_FW" = "YES" ]; then
  for fw in iwlwifi-so-a0-gf-a0-89.ucode iwlwifi-ty-a0-gf-a0-89.ucode \
            iwlwifi-so-a0-gf-a0.pnvm iwlwifi-ty-a0-gf-a0.pnvm; do
    [ -f "$FWDIR/$fw" ] || die "缺固件 $FWDIR/$fw（先用 xz -d 解压真机 linux-firmware）"
    install -m 0644 "$FWDIR/$fw" "$ROOTFS/usr/lib/firmware/$fw"
    echo "  [闭源固件] $fw $(sha256sum "$FWDIR/$fw" | cut -c1-16)"
  done
  # D4 例外标注文件：诚实记录这些件不是严格链编译产物
  cat > "$ROOTFS/usr/lib/firmware/AOS_D4_FIRMWARE_EXCEPTION.txt" <<'EOF'
AOS D4 固件例外声明（2026-12-22，用户授权"接受固件例外"）
下列 Intel AX211 无线固件是闭源二进制 blob，来自 linux-firmware（真机
Fedora 20261124 包），由 xz 解压为明文（严格链内核未开 CONFIG_FW_LOADER_COMPRESS，
无法加载 .xz）。它们不是 AOS 严格链自编译产物，是对"完全开源可控"第 1 铁律的
有限例外，仅用于硬件初始化微码。用户已明确授权纳入。
  iwlwifi-so-a0-gf-a0-89.ucode  (SO 平台，真机 dmesg loaded version 89)
  iwlwifi-ty-a0-gf-a0-89.ucode  (TY 平台，按硬件 subsystem 选用)
  iwlwifi-so-a0-gf-a0.pnvm
  iwlwifi-ty-a0-gf-a0.pnvm
EOF
  FW_MANIFEST="usr/lib/firmware/iwlwifi-so-a0-gf-a0-89.ucode
usr/lib/firmware/iwlwifi-ty-a0-gf-a0-89.ucode
usr/lib/firmware/iwlwifi-so-a0-gf-a0.pnvm
usr/lib/firmware/iwlwifi-ty-a0-gf-a0.pnvm"
  ok "AX211 固件已注入（D4 例外，4 件明文 ucode/pnvm）"
else
  ok "INJECT_FW=NO，跳过固件（D4 未放行，真机 Wi-Fi 将不可用）"
fi

echo "=== 5/4 生成注入清单（相对路径，rootfs 内任意位置可校验）==="
{
  echo "usr/bin/aos-tui"
  echo "usr/bin/aos-comp-headless"
  echo "usr/bin/aos-agent-chat"
  echo "usr/lib/systemd/system/aos-agent-runtime.service"
  echo "usr/lib/systemd/system/aos-tui@.service"
  echo "usr/lib/systemd/system/wpa_supplicant@.service"
  echo "etc/systemd/system/getty@tty1.service.d/override.conf"
  echo "etc/systemd/system/aos-l3-guest.service.d/override.conf"
  echo "etc/wpa_supplicant/wpa_supplicant.conf"
  echo "etc/systemd/network/25-wlan.network"
  echo "usr/lib/firmware/regulatory.db"
  echo "usr/lib/firmware/regulatory.db.p7s"
  [ -n "$FW_MANIFEST" ] && printf '%s\n' "$FW_MANIFEST"
} > "$ROOTFS/AOS_TUI_NETWORK_PATHS.txt"
( cd "$ROOTFS" && sha256sum $(cat AOS_TUI_NETWORK_PATHS.txt) ) > "$ROOTFS/AOS_TUI_NETWORK_MANIFEST.txt"
cat "$ROOTFS/AOS_TUI_NETWORK_MANIFEST.txt"
ok "注入完成（清单为相对路径）"
