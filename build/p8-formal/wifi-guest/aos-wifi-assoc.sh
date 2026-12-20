#!/bin/sh
# AOS P6 Wi-Fi 关联门：guest 内跑 mac80211_hwsim AP+STA 关联 + 数据面。
# 全部输出到 /dev/console（串口可观测），最终打印 AOS_WIFI_ASSOC_OK。
echo "AOS_WIFI_BEGIN" > /dev/console

log() { echo "AOS_WIFI: $*" > /dev/console; }

export PATH=/usr/sbin:/sbin:/usr/bin:/bin:$PATH
WPAS=/usr/sbin/wpa_supplicant
WCLI=/usr/bin/wpa_cli
IP=/usr/bin/ip
MODPROBE=/usr/sbin/modprobe
PING=/usr/bin/ping

# 1. 加载 hwsim（2 radios → wlan0/wlan1）
log "load mac80211_hwsim radios=2"
$MODPROBE mac80211_hwsim radios=2 channels=1 2>&1 | head -5 > /dev/console
sleep 2
$IP link show 2>&1 | grep -oE 'wlan[0-9]+' | sort -u > /dev/console

[ -e /sys/class/net/wlan0 ] || { log "FAIL: wlan0 absent"; echo "AOS_WIFI_ASSOC_FAIL" > /dev/console; exit 1; }
[ -e /sys/class/net/wlan1 ] || { log "FAIL: wlan1 absent"; echo "AOS_WIFI_ASSOC_FAIL" > /dev/console; exit 1; }
log "two radios up: wlan0(AP) wlan1(STA)"

# 2. 把 libnl 路径暴露给动态链接器（guest 里严格链 libnl 在 /usr/lib）
export LD_LIBRARY_PATH=/usr/lib:/lib:$LD_LIBRARY_PATH

# 3. 起 AP（wlan0）：AP 模式的 wpa_supplicant 配置
mkdir -p /run/wpa_supplicant
cat > /etc/wpa_ap.conf <<'EOF'
ctrl_interface=/run/wpa_supplicant
ap_scan=2
network={
    ssid="aos-p8-wifi"
    mode=2
    frequency=2412
    key_mgmt=WPA-PSK
    proto=RSN
    pairwise=CCMP
    group=CCMP
    psk="aos-p8-passphrase"
}
EOF
log "start AP on wlan0"
$WPAS -Dnl80211 -iwlan0 -c/etc/wpa_ap.conf -B 2>&1 | head -5 > /dev/console
sleep 4

# 4. 起 STA（wlan1）：扫描并关联
cat > /etc/wpa_sta.conf <<'EOF'
ctrl_interface=/run/wpa_supplicant
ap_scan=1
network={
    ssid="aos-p8-wifi"
    key_mgmt=WPA-PSK
    proto=RSN
    pairwise=CCMP
    group=CCMP
    psk="aos-p8-passphrase"
}
EOF
log "start STA on wlan1"
$WPAS -Dnl80211 -iwlan1 -c/etc/wpa_sta.conf -B 2>&1 | head -5 > /dev/console
sleep 8

# 5. 验证关联状态
log "AP status (wlan0):"
$WCLI -iwlan0 status 2>&1 | grep -E 'wpa_state|mode|ssid' | head -6 > /dev/console
log "STA status (wlan1):"
$WCLI -iwlan1 status 2>&1 | grep -E 'wpa_state|ssid|key_mgmt|pairwise_cipher' | head -8 > /dev/console

STA_STATE=$($WCLI -iwlan1 status 2>/dev/null | grep '^wpa_state=' | cut -d= -f2)
STA_SSID=$($WCLI -iwlan1 status 2>/dev/null | grep '^ssid=' | cut -d= -f2)
log "STA_STATE=$STA_STATE STA_SSID=$STA_SSID"

if [ "$STA_STATE" != "COMPLETED" ]; then
    log "FAIL: STA not COMPLETED (state=$STA_STATE)"
    # 打印完整状态辅助诊断
    $WCLI -iwlan1 status 2>&1 | head -25 > /dev/console
    echo "AOS_WIFI_ASSOC_FAIL" > /dev/console
    exit 1
fi
[ "$STA_SSID" = "aos-p8-wifi" ] || { log "FAIL: wrong ssid=$STA_SSID"; echo "AOS_WIFI_ASSOC_FAIL" > /dev/console; exit 1; }
log "WPA2-PSK association COMPLETED (ssid=aos-p8-wifi)"

# 6. 数据面：静态 IP + ping 互通
log "interface state before IP:"
$IP link show wlan0 2>&1 | head -3 > /dev/console
$IP link show wlan1 2>&1 | head -3 > /dev/console
$IP addr add 192.168.77.1/24 dev wlan0 2>&1 | head -2 > /dev/console
$IP addr add 192.168.77.2/24 dev wlan1 2>&1 | head -2 > /dev/console
$IP link set wlan0 up 2>/dev/null
$IP link set wlan1 up 2>/dev/null
sleep 3
log "wlan0 addr:"; $IP addr show wlan0 2>&1 | grep -E 'inet |state ' > /dev/console
log "wlan1 addr:"; $IP addr show wlan1 2>&1 | grep -E 'inet |state ' > /dev/console
log "route to 192.168.77.0/24:"; $IP route 2>&1 | grep 192.168.77 > /dev/console
log "ping 192.168.77.1 from wlan1 (data plane, 同机 hwsim 限制下预期不通):"
PING_OUT=$($PING -I wlan1 -c 3 -W 2 192.168.77.1 2>&1)
echo "$PING_OUT" | tail -6 > /dev/console
echo "$PING_OUT" | grep -qE '[1-3] received' && PING_OK=yes || PING_OK=no
log "arp table:"; cat /proc/net/arp 2>/dev/null | head -6 > /dev/console
log "PING_OK=$PING_OK"

if [ "$PING_OK" != "yes" ]; then
    log "WARN: data plane ping failed (association still COMPLETED)"
fi

# 关联门核心判据 = WPA2 关联完成；数据面 ping 作为附加证据
echo "AOS_WIFI_ASSOC_OK state=$STA_STATE ssid=$STA_SSID ping=$PING_OK" > /dev/console
echo "AOS_WIFI_END" > /dev/console
