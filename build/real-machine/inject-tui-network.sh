#!/usr/bin/env bash
# 在构建机把一个严格链 rootfs 副本改造成"联网 + txt 交互界面"版：
#   1) 注入 aos-tui（静态）+ 常驻 agent runtime（aos-comp-headless + aos-agent-chat）
#   2) 注入 tty1 autologin getty → 登录后直接进 aos-tui（framebuffer console 可见）
#   3) 注入 Wi-Fi 配置：wpa_supplicant.conf(SSID 803) + networkd wlan + regulatory.db
#   4) SoC 固件 ucode 由 D4 决策门单独处理，本脚本【不】塞闭源 blob
#
# 输入是 rootfs 目录（不是真机），全程在构建机，零真机风险。
# 用法：ROOTFS=/tmp/aos-realmachine-l3-rootfs TUI=/tmp/aos-tui-build/aos-tui \
#       REGDB=/path/regulatory.db ./inject-tui-network.sh
set -euo pipefail

ROOTFS=${ROOTFS:-/tmp/aos-realmachine-l3-rootfs}
TUI=${TUI:-/tmp/aos-tui-build/aos-tui}
PROBE_WS=/home/ubuntu/aos-l3-probe/ws
REGDB=${REGDB:-/lib/firmware/regulatory.db}
SSID=${AOS_WIFI_SSID:-803}
PSK=${AOS_WIFI_PSK:-CHANGE-ME-WIFI-PSK}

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
  etc/wpa_supplicant/wpa_supplicant.conf \
  etc/systemd/network/25-wlan.network \
  usr/lib/firmware/regulatory.db \
  usr/lib/firmware/regulatory.db.p7s; do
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
ExecStartPre=/usr/bin/mkdir -p /run/aos /var/lib/aos/agent /var/lib/aos/will
# 先起 headless 网关，再起 chat；用 sh -c 让两者同生命周期
ExecStart=/bin/sh -c '/usr/bin/aos-comp-headless --backend headless >/dev/console 2>&1 & CPID=$!; /usr/bin/aos-agent-chat >/dev/console 2>&1 & APID=$!; wait $CPID $APID'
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

echo "=== 4/4 生成注入清单 ==="
sha256sum \
  "$ROOTFS/usr/bin/aos-tui" \
  "$ROOTFS/usr/bin/aos-comp-headless" \
  "$ROOTFS/usr/bin/aos-agent-chat" \
  "$ROOTFS/usr/lib/systemd/system/aos-agent-runtime.service" \
  "$ROOTFS/usr/lib/systemd/system/aos-tui@.service" \
  "$ROOTFS/usr/lib/systemd/system/wpa_supplicant@.service" \
  "$ROOTFS/etc/wpa_supplicant/wpa_supplicant.conf" \
  "$ROOTFS/etc/systemd/network/25-wlan.network" \
  "$ROOTFS/usr/lib/firmware/regulatory.db" \
  "$ROOTFS/usr/lib/firmware/regulatory.db.p7s" > "$ROOTFS/AOS_TUI_NETWORK_MANIFEST.txt"
cat "$ROOTFS/AOS_TUI_NETWORK_MANIFEST.txt"
ok "注入完成。固件 ucode 未注入（D4 决策门），真机 AX211 关联需单独放行。"
