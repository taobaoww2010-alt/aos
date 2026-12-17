#!/bin/sh
# AOS 真机 Wi-Fi 只读诊断脚本（目标机：Huawei MateBook E 2023 / DRR-WXX，AX211 8086:51F0）
#
# ⚠️ 状态声明：本脚本交付时（2026-12-11）尚未在真机执行，本轮未通过任何真机测试。
#    下方每一项都是"待执行的检查 + PASS 判据"，不代表已经通过。脚本在真机跑出的
#    原始输出才是唯一证据；在此之前，所有项一律视为 UNVERIFIED（未验证）。
#
# 运行方式（AOS root shell）：
#     sh verify-wifi.sh                                  # 推荐：纯只读，不产生任何文件
#     sh verify-wifi.sh 2>&1 | tee /tmp/verify-wifi.log   # 可选：仅在获主理人授权写目标机时使用
#     脚本自身不写文件；tee 是否写日志由执行者按授权决定。
#
# 安全边界（严格遵守）：
#   - 只读：不改任何系统配置、不写 /etc、不加载/卸载内核模块、不启停网络服务、不重启；
#   - 不向目标机写入任何文件（脚本本身不创建临时文件）；
#   - set -u 但不 set -e：单项失败不中断，跑完全部项后统一汇总；
#   - POSIX /bin/sh，不依赖 bash 特性。
#
# 退出码：0 = 无 FAIL；1 = 至少一项 FAIL（WARN 不影响退出码，但需人工确认）。
# 详细判据与修复步骤见同目录 VERIFY-WIFI.md。

set -u

PASS=0
FAIL=0
WARN=0

pass() {
    PASS=$((PASS + 1))
    printf '  [PASS] %s\n' "$1"
}

fail() {
    FAIL=$((FAIL + 1))
    printf '  [FAIL] %s\n' "$1"
    [ $# -ge 2 ] && printf '         -> 下一步: %s\n' "${2:-}"
    return 0
}

warn() {
    WARN=$((WARN + 1))
    printf '  [WARN] %s\n' "$1"
    [ $# -ge 2 ] && printf '         -> 下一步: %s\n' "${2:-}"
    return 0
}

note() {
    printf '  [INFO] %s\n' "$1"
}

section() {
    printf '\n=== %s ===\n' "$1"
}

printf '======================================================================\n'
printf ' AOS 真机 Wi-Fi 只读诊断（AX211 / 8086:51F0）\n'
printf ' ⚠️ 本轮尚未执行、未通过任何真机测试；以下输出为首次真机证据。\n'
printf '======================================================================\n'

# ---------------------------------------------------------------------------
# L0 内核版本与配置来源
# ---------------------------------------------------------------------------
section 'L0 内核版本（AX211 官方最低要求 5.14+）'

KVER=$(uname -r 2>/dev/null || printf 'unknown')
note "uname -r = $KVER"

KMAJ=$(printf '%s\n' "$KVER" | cut -d. -f1)
KMIN=$(printf '%s\n' "$KVER" | cut -d. -f2)
case "$KMAJ" in
    ''|*[!0-9]*) KMAJ=0 ;;
esac
case "$KMIN" in
    ''|*[!0-9]*) KMIN=0 ;;
esac
if [ "$KMAJ" -gt 5 ] || { [ "$KMAJ" -eq 5 ] && [ "$KMIN" -ge 14 ]; }; then
    pass "内核 $KVER 满足 AX211 >= 5.14"
else
    fail "内核 $KVER 低于 AX211 最低要求 5.14" \
         '在编译机重编 linux 6.18.67（build/packages/linux），再刷入 AOS 内核分区'
fi

BOOTCFG="/boot/config-$KVER"
CFG_AVAILABLE=0
if [ -r /proc/config.gz ] && command -v gzip >/dev/null 2>&1; then
    CFG_AVAILABLE=1
    note '内核配置来源: /proc/config.gz（CONFIG_IKCONFIG_PROC）'
elif [ -r "$BOOTCFG" ]; then
    CFG_AVAILABLE=1
    note "内核配置来源: $BOOTCFG"
else
    warn '找不到 /proc/config.gz 或 /boot/config-*，配置层无法自证' \
         '重编内核时打开 CONFIG_IKCONFIG=y + CONFIG_IKCONFIG_PROC=y，或把 .config 放到 /boot/config-<uname -r>'
fi

# 只读地从当前内核配置取值，不使用临时文件。
cfg_value() {
    _name=$1
    if [ "$CFG_AVAILABLE" -eq 1 ] && [ -r /proc/config.gz ] && command -v gzip >/dev/null 2>&1; then
        gzip -cd /proc/config.gz 2>/dev/null | grep -E "^${_name}=" | tail -n 1 | cut -d= -f2-
    elif [ "$CFG_AVAILABLE" -eq 1 ] && [ -r "$BOOTCFG" ]; then
        grep -E "^${_name}=" "$BOOTCFG" 2>/dev/null | tail -n 1 | cut -d= -f2-
    fi
    return 0
}

expect_cfg_any() {
    _name=$1
    if [ "$CFG_AVAILABLE" -ne 1 ]; then
        warn "$_name 无法验证（无内核配置来源）" '先恢复 /proc/config.gz 或 /boot/config-*'
        return 0
    fi
    _val=$(cfg_value "$_name" 2>/dev/null || true)
    case "$_val" in
        y|m)
            pass "$_name=$_val（内核已启用）"
            ;;
        *)
            fail "$_name 未启用（实际 ${_val:-<未设置>}）" \
                 "在编译机 build/packages/linux/config.min 设置 $_name=m 后重编内核并刷入 AOS"
            ;;
    esac
}

expect_cfg_yes() {
    _name=$1
    if [ "$CFG_AVAILABLE" -ne 1 ]; then
        warn "$_name 无法验证（无内核配置来源）" '先恢复 /proc/config.gz 或 /boot/config-*'
        return 0
    fi
    _val=$(cfg_value "$_name" 2>/dev/null || true)
    if [ "$_val" = 'y' ]; then
        pass "$_name=y"
    else
        fail "$_name 期望 y（实际 ${_val:-<未设置>}）" \
             "在 build/packages/linux/config.min 设置 $_name=y 后重编内核并刷入 AOS"
    fi
}

# ---------------------------------------------------------------------------
# L1 内核配置 / iwlwifi 驱动
# ---------------------------------------------------------------------------
section 'L1 内核配置与驱动（CONFIG_CFG80211 / MAC80211 / IWLWIFI / IWLMVM / FW_LOADER）'

expect_cfg_yes  CONFIG_CFG80211
expect_cfg_any  CONFIG_MAC80211
expect_cfg_any  CONFIG_IWLWIFI
expect_cfg_any  CONFIG_IWLMVM
expect_cfg_yes  CONFIG_FW_LOADER

if { command -v lsmod >/dev/null 2>&1 && lsmod 2>/dev/null | grep -qi '^iwlwifi'; } \
   || grep -qi '^iwlwifi' /proc/modules 2>/dev/null; then
    pass 'iwlwifi 内核模块已加载'
else
    fail 'iwlwifi 内核模块未加载' \
         '先确认 L1 配置；内核有模块时可手工 modprobe iwlwifi（本脚本不加载）。若报模块不存在，说明 CONFIG_IWLWIFI 没编成 m'
fi

# ---------------------------------------------------------------------------
# L2 固件
# ---------------------------------------------------------------------------
section 'L2 固件（AX211: iwlwifi-ty-a0-gf-a0-*.ucode）'

FW_LIST=$(ls /lib/firmware/iwlwifi-ty-a0-gf-a0-*.ucode 2>/dev/null || true)
if [ -n "$FW_LIST" ]; then
    pass "AX211 固件存在: $(printf '%s\n' "$FW_LIST" | tr '\n' ' ')"
else
    fail 'AX211 固件缺失: /lib/firmware/ 下无 iwlwifi-ty-a0-gf-a0-*.ucode' \
         '从编译机 164 的 /lib/firmware/ 取 81/83/84/86/89 之一（dmesg 会指出 requested 版本）放入目标机 /lib/firmware/；写入目标机须主理人授权，本脚本不做'
fi

if command -v dmesg >/dev/null 2>&1; then
    DMESG_IWL=$(dmesg 2>/dev/null | grep -i 'iwlwifi' || true)
    if [ -z "$DMESG_IWL" ]; then
        warn 'dmesg 中没有任何 iwlwifi 日志' \
             '驱动可能未加载（回看 L1）；或以 root 运行 dmesg 后手工 grep -i iwlwifi'
    else
        FW_BAD=$(printf '%s\n' "$DMESG_IWL" | grep -iE 'no suitable firmware found|request_firmware failed|firmware .* failed with error' || true)
        FW_OK=$(printf '%s\n' "$DMESG_IWL" | grep -iE 'loaded firmware version|direct-loading firmware' || true)
        if [ -n "$FW_BAD" ]; then
            fail 'dmesg 出现固件加载失败特征' \
                 "最近一条: $(printf '%s\n' "$FW_BAD" | tail -n 1)"
        elif [ -n "$FW_OK" ]; then
            pass "dmesg 固件加载成功: $(printf '%s\n' "$FW_OK" | tail -n 1)"
        else
            warn 'dmesg 有 iwlwifi 日志，但无固件成功/失败特征' \
                 '人工核对: dmesg | grep -i iwlwifi'
        fi
    fi
else
    warn '系统无 dmesg 命令，跳过固件日志检查' '改用: cat /proc/kmsg 或检查 /lib/firmware 文件'
fi

# ---------------------------------------------------------------------------
# L3 wpa_cli 关联（文本界面）
# ---------------------------------------------------------------------------
section 'L3 wpa_cli 关联（wpa_state=COMPLETED）'

WLAN_IF=''
if command -v ip >/dev/null 2>&1; then
    WLAN_IF=$(ip -o link show 2>/dev/null | awk -F': ' '$2 ~ /^wl/ {print $2; exit}')
fi
if [ -z "$WLAN_IF" ]; then
    for _d in /sys/class/net/wl*; do
        [ -d "$_d" ] || continue
        WLAN_IF=$(basename "$_d")
        break
    done
fi

if [ -n "$WLAN_IF" ]; then
    pass "检测到无线接口: $WLAN_IF"
else
    fail 'ip link / sysfs 中无 wlan 接口' \
         '确认 L1 驱动已加载、L2 固件已就位；仍无接口则检查 rfkill list 与 CONFIG_RFKILL'
fi

if command -v wpa_cli >/dev/null 2>&1; then
    pass "wpa_cli 已安装: $(command -v wpa_cli)"
else
    fail 'wpa_cli 不存在' \
         '在编译机 164 执行 sh build/network/build-network-userland.sh（Task #1），再把 wpa_cli/wpa_supplicant 与 /etc/systemd/network 配置刷入 AOS rootfs；写目标机须主理人授权'
fi

if [ -n "$WLAN_IF" ] && [ -S "/run/wpa_supplicant/$WLAN_IF" ]; then
    WPA_STATE=$(wpa_cli -i "$WLAN_IF" status 2>/dev/null | awk -F= '$1=="wpa_state"{print $2; exit}')
    case "$WPA_STATE" in
        COMPLETED)
            pass "wpa_state=COMPLETED（WPA 关联完成）"
            ;;
        '')
            warn 'wpa_cli status 未返回 wpa_state' \
                 "手工查看: wpa_cli -i $WLAN_IF status"
            ;;
        *)
            fail "wpa_state=$WPA_STATE（尚未关联完成）" \
                 "用 wpa_cli -i $WLAN_IF scan / scan_results / add_network / set_network / enable_network 重新关联 SSID=803"
            ;;
    esac
elif [ -n "$WLAN_IF" ]; then
    warn "wpa_supplicant 控制套接字不存在: /run/wpa_supplicant/$WLAN_IF" \
         "wpa_supplicant 未运行；获授权后可 systemctl start wpa_supplicant@$WLAN_IF（本脚本不启停服务）"
else
    warn '跳过 wpa_cli status（无 wlan 接口）' '先解决上一项接口缺失'
fi

# ---------------------------------------------------------------------------
# L4 networkd / DHCP 与连通性终验
# ---------------------------------------------------------------------------
section 'L4 networkd / DHCP 与连通性'

if command -v networkctl >/dev/null 2>&1 && [ -n "$WLAN_IF" ]; then
    NSTATE=$(networkctl status "$WLAN_IF" 2>/dev/null | grep -E '^[[:space:]]*State:' | head -n 1 || true)
    case "$NSTATE" in
        *routable*|*configured*)
            pass "networkd 状态: ${NSTATE#*:}"
            ;;
        '')
            warn 'networkctl 无输出' \
                 '确认 systemd-networkd 在运行、/etc/systemd/network/10-wlan-dhcp.network（Type=wlan, DHCP=yes）已安装'
            ;;
        *)
            fail "networkd 状态未就绪: ${NSTATE#*:}" \
                 '检查 10-wlan-dhcp.network 的 DHCP=yes 与上游路由器 DHCP 服务'
            ;;
    esac
else
    warn 'networkctl 不可用或无 wlan 接口，跳过 networkd 状态检查' \
         '改用: ip -4 addr show 与 ip route show default 判断 DHCP 结果'
fi

if [ -n "$WLAN_IF" ] && command -v ip >/dev/null 2>&1; then
    INET4=$(ip -4 addr show dev "$WLAN_IF" 2>/dev/null | awk '/inet /{print $2; exit}')
    if [ -n "$INET4" ]; then
        pass "$WLAN_IF 已获取 IPv4: $INET4"
    else
        fail "$WLAN_IF 未获取 IPv4 地址" \
             'DHCP 未生效；确认 10-wlan-dhcp.network 已安装且 systemd-networkd 已运行（本脚本不重启服务）'
    fi
else
    warn '跳过 IPv4 地址检查（无 ip 命令或无 wlan 接口）' '手工: ip -4 addr show'
fi

DEFAULT_ROUTE=''
if command -v ip >/dev/null 2>&1; then
    DEFAULT_ROUTE=$(ip route show default 2>/dev/null | head -n 1 || true)
fi
if [ -n "$DEFAULT_ROUTE" ]; then
    pass "默认路由: $DEFAULT_ROUTE"
else
    fail '无默认路由' 'DHCP 未拿到网关；回看 networkd 与路由器 DHCP'
fi

PING_TARGET=$(printf '%s\n' "$DEFAULT_ROUTE" | awk '{print $3; exit}')
if [ -z "$PING_TARGET" ]; then
    PING_TARGET='223.5.5.5'   # 稳定公网兜底目标（阿里公共 DNS）
fi
if command -v ping >/dev/null 2>&1; then
    if ping -c 3 "$PING_TARGET" >/dev/null 2>&1; then
        pass "ping -c 3 $PING_TARGET 成功"
    else
        fail "ping -c 3 $PING_TARGET 失败" \
             '先看是否有 IP 与默认路由；再查路由器/上游链路；本轮 Windows 侧同一 SSID 可上网，问题应在 AOS 侧'
    fi
else
    warn '系统无 ping 命令，跳过连通性探测' '手工: ping -c 3 192.168.31.1'
fi

DNS_NAME='www.baidu.com'
if command -v getent >/dev/null 2>&1; then
    DNS_RESULT=$(getent hosts "$DNS_NAME" 2>/dev/null | head -n 1 || true)
    if [ -n "$DNS_RESULT" ]; then
        pass "DNS 解析 $DNS_NAME -> $DNS_RESULT"
    else
        fail "DNS 解析 $DNS_NAME 失败" \
             '检查 /etc/resolv.conf 是否有 nameserver；networkd DHCP=yes 应随租约下发 DNS；手工: cat /etc/resolv.conf'
    fi
else
    warn '系统无 getent，跳过 DNS 检查' '手工: nslookup www.baidu.com 或 ping -c 1 www.baidu.com'
fi

# ---------------------------------------------------------------------------
# 汇总
# ---------------------------------------------------------------------------
printf '\n======================================================================\n'
printf ' 汇总: PASS=%s  FAIL=%s  WARN=%s\n' "$PASS" "$FAIL" "$WARN"
if [ "$FAIL" -ne 0 ]; then
    printf ' 结论: 存在 FAIL 项，Wi-Fi 尚未验收通过。按 VERIFY-WIFI.md 对应层修复后重跑本脚本。\n'
else
    printf ' 结论: 无 FAIL 项；若仍有 WARN，需人工确认对应项后才可判定验收通过。\n'
fi
printf ' 提醒: 本脚本只读，未改配置、未加载模块、未启停服务、未重启、未写任何文件。\n'
printf '======================================================================\n'

if [ "$FAIL" -ne 0 ]; then
    exit 1
fi
exit 0
