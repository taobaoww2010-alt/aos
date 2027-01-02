#!/usr/bin/env bash
# 在构建机把一个严格链 rootfs 副本改造成"联网 + txt 交互界面"版：
#   1) 注入 aos-tui（静态）+ 常驻 agent runtime（aos-comp-headless + aos-agent-chat）
#   2) 注入 tty1 autologin getty → 登录后直接进 aos-tui（framebuffer console 可见）
#   3) 注入 Wi-Fi 配置：wpa_supplicant.conf(SSID 803) + networkd wlan + regulatory.db
#   4) AX211 固件 ucode（D4 决策：用户已授权"接受固件例外"）注入：
#      从真机 linux-firmware 拷来、解压为明文（严格链内核 CONFIG_FW_LOADER_COMPRESS
#      not set，不能加载 .xz）。这是闭源 blob 例外，明确标注非严格链自编译件。
#   5) 严格链本机推理：注入 aos-strict-inference ELF、aos-inference.service、
#      /etc/aos/opencode-engine.json（127.0.0.1:4096）、
#      /etc/aos/inference/model-manifest.json；agent-runtime 默认 URL 同为本机；
#      AOS_STRICT_INFERENCE_MANIFEST.txt 自校。全链零宿主地址 192.0.2.160。
#   6) 包 E 严格链能力/通知：aos-caps + aos-notify-d + aos-notify-d.service
#      （AOS_TUI_NETWORK_PATHS 38 项 + 严格链 4 项；VISION §9 第 2/3/4/6 步）。
#   7) 包 G 严格链图形桌面：aos-desktop + aos-desktop@.service（tty1 由 ASCII TUI
#      升级为 fbdev 直写 + evdev 键盘桌面；aos-tui@.service 仍安装但不再 enable，
#      enable aos-desktop@tty1；AOS_TUI_NETWORK_PATHS 38→40 项，严格链清单仍 4 项）。
#      包 H2.5d（2027-01-01）：aos-desktop 改为动态链接（NEEDED ⊆ glibc 系 + libgcc_s.so.1），
#      并新增 usr/lib/libgcc_s.so.1（严格链 gcc15.2.0 补建 shared libgcc，见 build-libgcc-shared.sh）。
#   8) 包 H1 联网阅读「查一下并讲清楚」最小闭环：aos-net（纯 libc，GCC 15.2.0 严格链 ELF，
#      fetch/read 的能力门卫 + will 账本审计；CJK 字模已内嵌进 aos-desktop 的 atlas.bin）。
#      AOS_TUI_NETWORK_PATHS 40→41 项（+usr/bin/aos-net），严格链清单仍 4 项不变。
#   9) 包 H1.5「查一下 · 接着看」：aos-net 换新件（resolve 自然语言→URL / gzip+deflate 解压 / GBK 转码 /
#      链接提取）并注入 /etc/aos/net.conf（搜索模板配置，root:root 0644，默认只含注释、无生效行 →
#      `:ask` 报 no-search-endpoint；运维写一行 search_endpoint=http://…?q={q} 即启用，aos-net 每次启动现读）。
#      AOS_TUI_NETWORK_PATHS 41→42 项（+etc/aos/net.conf，位于 etc/aos/inference/model-manifest.json 之后），
#      严格链清单仍 4 项不变；不新增单位/服务/可执行路径。
#  10) 包 H2「连上真站」HTTPS 最小闭环：aos-net 换新件（strict-chain 静态 OpenSSL 3.5.10；https 强制
#      TLS 校验、无 --insecure、无明文回退；CA 优先级 --cacert > AOS_NET_CAFILE > 系统库）并注入
#      系统 CA bundle /etc/ssl/certs/ca-certificates.crt（167431 B / 112 张，root:root 0644，
#      源文件 build/real-machine/ca-certificates.crt 入库并校验 sha/大小/张数）。
#      AOS_TUI_NETWORK_PATHS 42→43 项（+etc/ssl/certs/ca-certificates.crt，位于 etc/aos/net.conf 之后），
#      严格链清单仍 4 项不变；不新增单位/服务/可执行路径（aos-tls-fixture / h2-certs 仅测试件，不进 rootfs）。
#
#  11) 包 G6「能力热插拔」：aos-creg（能力注册表全生命周期 install/enable/disable/remove/verify，
#      纯 libc 严格链；状态根 /var/lib/aos/caps，目录即事务单元，rename 原子提交；禁用/卸载自动释放
#      授权租约 fail-closed；全部变更经 aos-core 写 will 账本 cap.registry.*）。能力包自包含
#      cap.json + CAPS.sha256 + 产物，配方=产物=运行时三层校验。EXPECTED_PATHS 44→45（+usr/bin/aos-creg）。
#
#  12) 包 G5「目标执行器」：aos-plan（多步计划 new/run/status/list/cancel/rollback，纯 libc 严格链；
#      plan 文件 tab 严格格式 + 4 类步骤 + verify 谓词 + skill-direct 租约核对/账本记账）；aos-core
#      白名单扩 plan.*；aos-agent-chat 多步确定性解析 + 桌面 plan 视图行。EXPECTED_PATHS 45→46
#      （+usr/bin/aos-plan，位于 usr/bin/aos-creg 之后）。
#
# 0) 注入前裁剪构建残留（/usr/include、/usr/share/{doc,i18n,man,locale}、/usr/lib{64}/**/*.a，
#    约 43MiB；SLIM_ROOTFS=NO 可跳过，2026-12-23 起默认开启）。
# 输入是 rootfs 目录（不是真机），全程在构建机，零真机风险。
# 模型 GGUF 不进 rootfs tar（由 flash 脚本单份落 p7 /boot/aos/models/）。
# 用法：ROOTFS=/tmp/aos-realmachine-l3-rootfs TUI=/tmp/aos-tui-build/aos-tui \
#       REGDB=/path/regulatory.db FWDIR=/tmp/aos-tui-fw ./inject-tui-network.sh
set -euo pipefail

ROOTFS=${ROOTFS:-/tmp/aos-realmachine-l3-rootfs}
TUI=${TUI:-/tmp/aos-tui-build/aos-tui}
DESKTOP_BIN=${DESKTOP_BIN:-/tmp/aos-desktop-build/aos-desktop}   # 包 G：严格链图形桌面（build/real-machine/build-desktop.sh；包 H2.5d 起为动态链接 glibc+libgcc_s）
LIBGCC_S_BIN=${LIBGCC_S_BIN:-/tmp/libgcc-shared-out/libgcc_s.so.1}   # 包 H2.5d：严格链 gcc15.2.0 补建 shared libgcc（build-libgcc-shared.sh，build/host=prefix1 同源）
PROBE_WS=/home/ubuntu/aos-l3-probe/ws
REGDB=${REGDB:-/lib/firmware/regulatory.db}
FWDIR=${FWDIR:-/tmp/aos-tui-fw}   # 明文 ucode/pnvm（从真机固件解压）
SSID=${AOS_WIFI_SSID:-803}
WIFI_DNS=${AOS_WIFI_DNS:-192.0.2.1}   # DHCP 下发的 DNS 网关（真机填实际网关；仓库默认用文档占位段）
PSK=${AOS_WIFI_PSK:-CHANGE-ME-WIFI-PSK}
INJECT_FW=${INJECT_FW:-YES}        # D4 已授权"接受固件例外"，默认注入
DROPBEAR_BIN=${DROPBEAR_BIN:-/tmp/dropbear-build/dropbear}   # 严格链自编 dropbear（build/network-strict/build-dropbear-strict.sh）
AOS_TOOLS_BIN=${AOS_TOOLS_BIN:-/tmp/aos-tools-extended/aos-tools}   # 严格链扩展版 aos-tools（含 willget/willpatch，build/agent-core/build-tools-extended.sh）
AOS_SSH_AUTHKEY=${AOS_SSH_AUTHKEY:-}   # 可选：root authorized_keys 公钥文件（本地路径）
SCRIPT_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
STRICT_DIR="$SCRIPT_DIR/strict-inference"
# shellcheck source=strict-inference/pins.env
source "$STRICT_DIR/pins.env"
STRICT_BIN=${STRICT_BIN:-/tmp/aos-strict-inference-out/aos-strict-inference}   # 严格链交叉编译单二进制
GOALD_BIN=${GOALD_BIN:-/tmp/aos-goald-out/aos-goald}   # 主动目标守护（build/agent-core/build-goald.sh，严格链 GCC 15.2.0）
DISTILL_BIN=${DISTILL_BIN:-/tmp/aos-distill-out/aos-distill}   # 经验归纳/失效修正（build/agent-core/build-distill.sh，严格链 GCC 15.2.0）
BODY_SIM_BIN=${BODY_SIM_BIN:-/tmp/aos-body-out/aos-body-sim}   # ESP32 最小身体宿主同源仿真板（build/agent-core/build-body.sh，严格链 GCC 15.2.0）
BODY_BRIDGE_BIN=${BODY_BRIDGE_BIN:-/tmp/aos-body-out/aos-body-bridge}   # 身体遥测桥（同上）
RECIPE_BIN=${RECIPE_BIN:-/tmp/aos-recipe-out/aos-recipe}   # 配方事务应用器/自动回滚（build/agent-core/build-recipe.sh，严格链 GCC 15.2.0）
CAPS_BIN=${CAPS_BIN:-/tmp/aos-caps-out/aos-caps}   # 包 E：能力发现/授权租约（build/agent-core/build-caps.sh，严格链 GCC 15.2.0）
CREG_BIN=${CREG_BIN:-/tmp/aos-creg-out/aos-creg}   # 包 G6：能力注册表热插拔（build/agent-core/build-creg.sh，严格链 GCC 15.2.0）
PLAN_BIN=${PLAN_BIN:-/tmp/aos-plan-out/aos-plan}   # 包 G5：多步计划执行器（build/agent-core/build-plan.sh，严格链 GCC 15.2.0）
NOTIFY_D_BIN=${NOTIFY_D_BIN:-/tmp/aos-notify-d-out/aos-notify-d}   # 包 E：通知投递守护（build/agent-core/build-notify-d.sh，严格链 GCC 15.2.0）
CORE_BIN=${CORE_BIN:-/tmp/aos-core-out/aos-core}   # 可选：严格链 aos-core（build/agent-core/build.sh strict；含 goal.*/cap.*/notify.delivery.*/net.*/web.* 账本白名单）
NET_BIN=${NET_BIN:-/tmp/aos-net-out/aos-net}   # 包 H1：网页抓取/转文本 aos-net（build/agent-core/build-net.sh，严格链 GCC 15.2.0）
# root 密码设为 <见安全交接渠道>（与旧栈一致；sha512crypt 哈希，salt=REDACTED）
AOS_ROOT_PWHASH=${AOS_ROOT_PWHASH:-'$6$REDACTED$REDACTED'}

die(){ echo "INJECT_FAIL: $*" >&2; exit 1; }
ok(){ echo "INJECT_OK: $*"; }

[ -d "$ROOTFS" ] || die "缺 rootfs $ROOTFS"
[ -x "$TUI" ] || die "缺 aos-tui $TUI"
[ -x "$DESKTOP_BIN" ] || die "缺 aos-desktop $DESKTOP_BIN（先跑 build/real-machine/build-desktop.sh）"
[ -x "$PROBE_WS/target/release/aos-comp-headless" ] || die "缺 aos-comp-headless"
[ -x "$PROBE_WS/target/release/aos-agent-chat" ] || die "缺 aos-agent-chat"
[ -f "$REGDB" ] || die "缺 regulatory.db $REGDB"
[ -x "$AOS_TOOLS_BIN" ] || die "缺扩展版 aos-tools $AOS_TOOLS_BIN"
[ -x "$STRICT_BIN" ] || die "缺严格链推理 ELF ${STRICT_BIN}（先跑 build/real-machine/build-strict-inference.sh）"
[ -f "$STRICT_DIR/aos-inference.service" ] || die "缺 $STRICT_DIR/aos-inference.service"
[ -x "$GOALD_BIN" ] || die "缺 aos-goald ${GOALD_BIN}（先跑 build/agent-core/build-goald.sh）"
[ -x "$DISTILL_BIN" ] || die "缺 aos-distill ${DISTILL_BIN}（先跑 build/agent-core/build-distill.sh）"
[ -x "$BODY_SIM_BIN" ] || die "缺 aos-body-sim ${BODY_SIM_BIN}（先跑 build/agent-core/build-body.sh）"
[ -x "$BODY_BRIDGE_BIN" ] || die "缺 aos-body-bridge ${BODY_BRIDGE_BIN}（先跑 build/agent-core/build-body.sh）"
[ -x "$RECIPE_BIN" ] || die "缺 aos-recipe ${RECIPE_BIN}（先跑 build/agent-core/build-recipe.sh）"
[ -x "$CAPS_BIN" ] || die "缺 aos-caps ${CAPS_BIN}（先跑 build/agent-core/build-caps.sh）"
[ -x "$CREG_BIN" ] || die "缺 aos-creg ${CREG_BIN}（先跑 build/agent-core/build-creg.sh）"
[ -x "$PLAN_BIN" ] || die "缺 aos-plan ${PLAN_BIN}（先跑 build/agent-core/build-plan.sh）"
[ -x "$NOTIFY_D_BIN" ] || die "缺 aos-notify-d ${NOTIFY_D_BIN}（先跑 build/agent-core/build-notify-d.sh）"
[ -x "$NET_BIN" ] || die "缺 aos-net ${NET_BIN}（先跑 build/agent-core/build-net.sh）"

# 幂等：重复执行先清掉上次注入的件
for f in \
  usr/bin/aos-tui usr/bin/aos-desktop usr/bin/aos-comp-headless usr/bin/aos-agent-chat \
  usr/bin/aos-strict-inference \
  usr/lib/systemd/system/aos-inference.service \
  usr/bin/aos-goald \
  usr/lib/systemd/system/aos-goald.service \
  usr/bin/aos-distill \
  usr/lib/systemd/system/aos-distill.service \
  usr/lib/systemd/system/aos-distill.timer \
  usr/bin/aos-body-sim \
  usr/bin/aos-body-bridge \
  usr/lib/systemd/system/aos-body.service \
  usr/bin/aos-recipe \
  usr/bin/aos-caps \
  usr/bin/aos-creg \
  usr/bin/aos-plan \
  usr/bin/aos-net \
  usr/bin/aos-notify-d \
  usr/lib/libgcc_s.so.1 \
  usr/lib/systemd/system/aos-notify-d.service \
  etc/aos/opencode-engine.json etc/aos/inference/model-manifest.json etc/aos/net.conf \
  etc/ssl/certs/ca-certificates.crt \
  usr/bin/aos-net-probe.sh \
  usr/lib/systemd/system/aos-tui@.service \
  usr/lib/systemd/system/aos-desktop@.service \
  etc/systemd/system/multi-user.target.wants/aos-tui@tty1.service \
  etc/systemd/system/multi-user.target.wants/aos-desktop@tty1.service \
  usr/lib/systemd/system/aos-agent-runtime.service \
  usr/lib/systemd/system/wpa_supplicant@.service \
  usr/sbin/dropbear \
  usr/lib/systemd/system/dropbear.service \
  usr/bin/aos-tools \
  etc/systemd/system/getty@tty1.service.d/override.conf \
  etc/systemd/system/aos-l3-guest.service.d/override.conf \
  etc/wpa_supplicant/wpa_supplicant.conf \
  etc/systemd/network/25-wlan.network \
  etc/udev/rules.d/70-aos-wifi.rules \
  usr/lib/firmware/regulatory.db \
  usr/lib/firmware/regulatory.db.p7s \
  usr/lib/firmware/iwlwifi-so-a0-gf-a0-89.ucode \
  usr/lib/firmware/iwlwifi-ty-a0-gf-a0-89.ucode \
  usr/lib/firmware/iwlwifi-so-a0-gf-a0.pnvm \
  usr/lib/firmware/iwlwifi-ty-a0-gf-a0.pnvm \
  usr/lib/firmware/AOS_D4_FIRMWARE_EXCEPTION.txt \
  AOS_TUI_NETWORK_PATHS.txt AOS_TUI_NETWORK_MANIFEST.txt \
  AOS_STRICT_INFERENCE_MANIFEST.txt; do
  rm -f "$ROOTFS/$f" 2>/dev/null || true
done

# 构造残留裁剪（2026-12-23 真机 p7 就地清理对齐）：基础 rootfs 带编译器头文件/文档/静态库，
# 运行期用不到却占 ~43MiB；在注入前统一剔除，避免下次重建 tar 又带回。可用 SLIM_ROOTFS=NO 跳过。
SLIM_ROOTFS=${SLIM_ROOTFS:-YES}
if [ "$SLIM_ROOTFS" = YES ]; then
  echo "=== 0/7 裁剪构建残留（/usr/include、/usr/share/{doc,i18n,man,locale}、/usr/lib{64}/**/*.a）==="
  rm -rf "$ROOTFS/usr/include" "$ROOTFS/usr/share/doc" "$ROOTFS/usr/share/i18n" \
         "$ROOTFS/usr/share/man" "$ROOTFS/usr/share/locale"
  find "$ROOTFS/usr/lib" "$ROOTFS/usr/lib64" -type f -name '*.a' -delete 2>/dev/null || true
  for d in usr/include usr/share/doc usr/share/i18n usr/share/man usr/share/locale; do
    [ ! -e "$ROOTFS/$d" ] || die "裁剪残留未清除: $d"
  done
  [ -z "$(find "$ROOTFS/usr/lib" "$ROOTFS/usr/lib64" -type f -name '*.a' -print -quit 2>/dev/null)" ] || die "裁剪残留未清除: usr/lib(64)/**/*.a"
  ok "构建残留已剔除（与真机 p7 清理项一致）"
else
  echo "=== 0/7 跳过构建残留裁剪（SLIM_ROOTFS=$SLIM_ROOTFS）==="
fi

echo "=== 1/4 注入静态二进制 ==="
install -m 0755 "$TUI" "$ROOTFS/usr/bin/aos-tui"
# 包 G：图形桌面（static-pie，fbdev 直写 + evdev 键盘；替代 tty1 的 ASCII TUI）
install -m 0755 "$DESKTOP_BIN" "$ROOTFS/usr/bin/aos-desktop"
# 包 H2.5d：严格链 shared libgcc（动态桌面运行时依赖；rootfs 原无 libgcc_s.so.1）
[ -f "$LIBGCC_S_BIN" ] || die "缺 libgcc_s.so.1 $LIBGCC_S_BIN（先跑 build-libgcc-shared.sh）"
install -m 0755 "$LIBGCC_S_BIN" "$ROOTFS/usr/lib/libgcc_s.so.1"
install -m 0755 "$PROBE_WS/target/release/aos-comp-headless" "$ROOTFS/usr/bin/aos-comp-headless"
install -m 0755 "$PROBE_WS/target/release/aos-agent-chat" "$ROOTFS/usr/bin/aos-agent-chat"
# 扩展版 aos-tools（含 willget/willpatch，让产品级意志账本可在真机读写/校验）
install -m 0755 "$AOS_TOOLS_BIN" "$ROOTFS/usr/bin/aos-tools"
readelf -p .comment "$AOS_TOOLS_BIN" | grep -q "15.2.0" || die "aos-tools 非 GCC 15.2.0 严格链产物"
for f in aos-tui aos-comp-headless aos-agent-chat; do
  file "$ROOTFS/usr/bin/$f" | grep -q static || die "$f 非静态件"
done
# 包 H2.5d：aos-desktop 改为动态链接（NEEDED ⊆ glibc 系 + libgcc_s.so.1；禁 libstdc++）
NEEDED_DESK=$(readelf -d "$DESKTOP_BIN" 2>/dev/null | grep '(NEEDED)' | sed -E 's/.*\[([^]]+)\].*/\1/' | sort -u || true)
[ -n "$NEEDED_DESK" ] || die "aos-desktop 无 NEEDED（疑似静态件，与本包动态目标不符）"
for lib in $NEEDED_DESK; do
  case "$lib" in
    libc.so.6|libm.so.6|libdl.so.2|libpthread.so.0|libgcc_s.so.1|ld-linux-x86-64.so.2) ;;
    libstdc++.so.6) die "aos-desktop NEEDED 含 libstdc++（禁止 C++ 运行时）" ;;
    *) die "aos-desktop NEEDED 含非白名单库: $lib" ;;
  esac
done
ok "aos-desktop 为动态件（NEEDED: $NEEDED_DESK）+ 三个静态件已注入（aos-tui + headless + chat）"

# 严格链本机推理 ELF（动态依赖仅 glibc 系列；.comment 必须 15.2.0；非静态件但自编）
file "$STRICT_BIN" | grep -q 'ELF 64-bit' || die "aos-strict-inference 非 ELF64"
readelf -p .comment "$STRICT_BIN" | grep -q "15.2.0" || die "aos-strict-inference 非 GCC 15.2.0 严格链产物"
NEEDED_INF=$(readelf -d "$STRICT_BIN" 2>/dev/null | grep '(NEEDED)' | sed -E 's/.*\[([^]]+)\].*/\1/' | sort -u || true)
for lib in $NEEDED_INF; do
  case "$lib" in
    libc.so.6|libm.so.6|libpthread.so.0|libdl.so.2|librt.so.1|ld-linux-x86-64.so.2) ;;
    *) die "aos-strict-inference NEEDED 含非白名单库: $lib" ;;
  esac
done
install -m 0755 "$STRICT_BIN" "$ROOTFS/usr/bin/aos-strict-inference"
STRICT_BIN_SHA=$(sha256sum "$STRICT_BIN" | awk '{print $1}')
ok "aos-strict-inference 已注入（sha256=${STRICT_BIN_SHA:0:16}…）"

# 主动目标守护 aos-goald（纯 libc，GCC 15.2.0 严格链 ELF；NEEDED 仅 glibc 系列）
file "$GOALD_BIN" | grep -q 'ELF 64-bit' || die "aos-goald 非 ELF64"
readelf -p .comment "$GOALD_BIN" | grep -q "15.2.0" || die "aos-goald 非 GCC 15.2.0 严格链产物"
NEEDED_GOALD=$(readelf -d "$GOALD_BIN" 2>/dev/null | grep '(NEEDED)' | sed -E 's/.*\[([^]]+)\].*/\1/' | sort -u || true)
for lib in $NEEDED_GOALD; do
  case "$lib" in
    libc.so.6|libm.so.6|libpthread.so.0|libdl.so.2|librt.so.1|ld-linux-x86-64.so.2) ;;
    *) die "aos-goald NEEDED 含非白名单库: $lib" ;;
  esac
done
install -m 0755 "$GOALD_BIN" "$ROOTFS/usr/bin/aos-goald"
GOALD_BIN_SHA=$(sha256sum "$GOALD_BIN" | awk '{print $1}')
ok "aos-goald 已注入（sha256=${GOALD_BIN_SHA:0:16}…）"

# 经验归纳/失效修正 aos-distill（纯 libc，GCC 15.2.0 严格链 ELF；NEEDED 仅 glibc 系列）
file "$DISTILL_BIN" | grep -q 'ELF 64-bit' || die "aos-distill 非 ELF64"
readelf -p .comment "$DISTILL_BIN" | grep -q "15.2.0" || die "aos-distill 非 GCC 15.2.0 严格链产物"
NEEDED_DISTILL=$(readelf -d "$DISTILL_BIN" 2>/dev/null | grep '(NEEDED)' | sed -E 's/.*\[([^]]+)\].*/\1/' | sort -u || true)
for lib in $NEEDED_DISTILL; do
  case "$lib" in
    libc.so.6|libm.so.6|libpthread.so.0|libdl.so.2|librt.so.1|ld-linux-x86-64.so.2) ;;
    *) die "aos-distill NEEDED 含非白名单库: $lib" ;;
  esac
done
install -m 0755 "$DISTILL_BIN" "$ROOTFS/usr/bin/aos-distill"
DISTILL_BIN_SHA=$(sha256sum "$DISTILL_BIN" | awk '{print $1}')
ok "aos-distill 已注入（sha256=${DISTILL_BIN_SHA:0:16}…）"

# ESP32 最小身体：宿主同源仿真板 + 遥测桥（纯 libc，GCC 15.2.0 严格链 ELF）
for pair in "BODY_SIM:$BODY_SIM_BIN:aos-body-sim" "BODY_BRIDGE:$BODY_BRIDGE_BIN:aos-body-bridge"; do
  tag=${pair%%:*}; rest=${pair#*:}; bin=${rest%:*}; name=${rest##*:}
  [ -x "$bin" ] || die "缺 $bin"
  file "$bin" | grep -q 'ELF 64-bit' || die "$name 非 ELF64"
  readelf -p .comment "$bin" | grep -q "15.2.0" || die "$name 非 GCC 15.2.0 严格链产物"
  NEEDED_BODY=$(readelf -d "$bin" 2>/dev/null | grep '(NEEDED)' | sed -E 's/.*\[([^]]+)\].*/\1/' | sort -u || true)
  for lib in $NEEDED_BODY; do
    case "$lib" in
      libc.so.6|libm.so.6|libpthread.so.0|libdl.so.2|librt.so.1|ld-linux-x86-64.so.2) ;;
      *) die "$name NEEDED 含非白名单库: $lib" ;;
    esac
  done
  install -m 0755 "$bin" "$ROOTFS/usr/bin/$name"
  BODY_SHA=$(sha256sum "$bin" | awk '{print $1}')
  ok "$name 已注入（sha256=${BODY_SHA:0:16}…）"
done

# 配方事务应用器 aos-recipe（改配方→生效→验证→失败自动回滚；纯 libc 严格链 ELF）
file "$RECIPE_BIN" | grep -q 'ELF 64-bit' || die "aos-recipe 非 ELF64"
readelf -p .comment "$RECIPE_BIN" | grep -q "15.2.0" || die "aos-recipe 非 GCC 15.2.0 严格链产物"
NEEDED_RECIPE=$(readelf -d "$RECIPE_BIN" 2>/dev/null | grep '(NEEDED)' | sed -E 's/.*\[([^]]+)\].*/\1/' | sort -u || true)
for lib in $NEEDED_RECIPE; do
  case "$lib" in
    libc.so.6|libm.so.6|libpthread.so.0|libdl.so.2|librt.so.1|ld-linux-x86-64.so.2) ;;
    *) die "aos-recipe NEEDED 含非白名单库: $lib" ;;
  esac
done
install -m 0755 "$RECIPE_BIN" "$ROOTFS/usr/bin/aos-recipe"
RECIPE_BIN_SHA=$(sha256sum "$RECIPE_BIN" | awk '{print $1}')
ok "aos-recipe 已注入（sha256=${RECIPE_BIN_SHA:0:16}…）"

# 包 E：能力发现/授权租约（aos-caps）+ 通知投递守护（aos-notify-d）
# 均为纯 libc、GCC 15.2.0 严格链 ELF；NEEDED 仅 glibc 白名单
for pair in "CAPS:$CAPS_BIN:aos-caps" "NOTIFY_D:$NOTIFY_D_BIN:aos-notify-d" "CREG:$CREG_BIN:aos-creg"; do
  tag=${pair%%:*}; rest=${pair#*:}; bin=${rest%:*}; name=${rest##*:}
  [ -x "$bin" ] || die "缺 $bin"
  file "$bin" | grep -q 'ELF 64-bit' || die "$name 非 ELF64"
  readelf -p .comment "$bin" | grep -q "15.2.0" || die "$name 非 GCC 15.2.0 严格链产物"
  NEEDED_E=$(readelf -d "$bin" 2>/dev/null | grep '(NEEDED)' | sed -E 's/.*\[([^]]+)\].*/\1/' | sort -u || true)
  for lib in $NEEDED_E; do
    case "$lib" in
      libc.so.6|libm.so.6|libpthread.so.0|libdl.so.2|librt.so.1|ld-linux-x86-64.so.2) ;;
      *) die "$name NEEDED 含非白名单库: $lib" ;;
    esac
  done
  install -m 0755 "$bin" "$ROOTFS/usr/bin/$name"
  E_SHA=$(sha256sum "$bin" | awk '{print $1}')
  ok "$name 已注入（sha256=${E_SHA:0:16}…）"
done

# 包 G5：aos-plan（多步计划执行器；纯 libc，GCC 15.2.0 严格链 ELF）
file "$PLAN_BIN" | grep -q 'ELF 64-bit' || die "aos-plan 非 ELF64"
readelf -p .comment "$PLAN_BIN" | grep -q "15.2.0" || die "aos-plan 非 GCC 15.2.0 严格链产物"
for lib in $(readelf -d "$PLAN_BIN" 2>/dev/null | grep '(NEEDED)' | sed -E 's/.*\[([^]]+)\].*/\1/'); do
  [ "$lib" = "libc.so.6" ] || die "aos-plan NEEDED 含非白名单库: $lib"
done
install -m 0755 "$PLAN_BIN" "$ROOTFS/usr/bin/aos-plan"
PLAN_BIN_SHA=$(sha256sum "$PLAN_BIN" | awk '{print $1}')
ok "aos-plan 已注入（sha256=${PLAN_BIN_SHA:0:16}…；4 类步骤/verify 谓词/断点续跑/回滚）"

# 包 H1：aos-net（fetch/read 能力门卫 + will 账本审计；纯 libc，GCC 15.2.0 严格链 ELF）
file "$NET_BIN" | grep -q 'ELF 64-bit' || die "aos-net 非 ELF64"
readelf -p .comment "$NET_BIN" | grep -q "15.2.0" || die "aos-net 非 GCC 15.2.0 严格链产物"
NEEDED_NET=$(readelf -d "$NET_BIN" 2>/dev/null | grep '(NEEDED)' | sed -E 's/.*\[([^]]+)\].*/\1/' | sort -u || true)
for lib in $NEEDED_NET; do
  case "$lib" in
    libc.so.6|libm.so.6|libpthread.so.0|libdl.so.2|librt.so.1|ld-linux-x86-64.so.2) ;;
    *) die "aos-net NEEDED 含非白名单库: $lib" ;;
  esac
done
install -m 0755 "$NET_BIN" "$ROOTFS/usr/bin/aos-net"
NET_BIN_SHA=$(sha256sum "$NET_BIN" | awk '{print $1}')
ok "aos-net 已注入（sha256=${NET_BIN_SHA:0:16}…）"

# 包 H1.5：搜索模板配置 /etc/aos/net.conf（0644；打包时 chown root:root；仓库内只含注释、无生效行）
NET_CONF_SRC="$SCRIPT_DIR/net.conf"
[ -f "$NET_CONF_SRC" ] || die "缺搜索模板配置 $NET_CONF_SRC"
mkdir -p "$ROOTFS/etc/aos"
install -m 0644 "$NET_CONF_SRC" "$ROOTFS/etc/aos/net.conf"
chmod 0644 "$ROOTFS/etc/aos/net.conf"
NET_CONF_SHA=$(sha256sum "$ROOTFS/etc/aos/net.conf" | awk '{print $1}')
ok "net.conf 已注入 /etc/aos/net.conf（0644，sha256=${NET_CONF_SHA:0:16}…；默认无生效行）"

# 包 H2：系统 CA bundle（/etc/ssl/certs/ca-certificates.crt，root:root 0644；aos-net https 的默认信任库）
# 源文件 build/real-machine/ca-certificates.crt 入库（Debian ca-certificates 汇总），注入前先校验 sha/大小/张数。
CA_BUNDLE_SRC="$SCRIPT_DIR/ca-certificates.crt"
[ -f "$CA_BUNDLE_SRC" ] || die "缺 CA bundle 源文件 $CA_BUNDLE_SRC（应入库于 build/real-machine/ca-certificates.crt）"
CA_EXPECT_SHA=abdbee3fd02dfed3e85f784a4cab55791a6138f9af932ab87b4233e82aca3f44
CA_SRC_SHA=$(sha256sum "$CA_BUNDLE_SRC" | awk '{print $1}')
[ "$CA_SRC_SHA" = "$CA_EXPECT_SHA" ] || die "CA bundle 源 sha256 不符: got $CA_SRC_SHA"
[ "$(stat -c %s "$CA_BUNDLE_SRC")" = 167431 ] || die "CA bundle 源大小不符: $(stat -c %s "$CA_BUNDLE_SRC")（应 167431 B）"
CA_SRC_N=$(grep -c '^-----BEGIN CERTIFICATE-----$' "$CA_BUNDLE_SRC" || true)
[ "$CA_SRC_N" = 112 ] || die "CA bundle 源证书张数不符: $CA_SRC_N（应 112）"
mkdir -p "$ROOTFS/etc/ssl/certs"
install -m 0644 "$CA_BUNDLE_SRC" "$ROOTFS/etc/ssl/certs/ca-certificates.crt"
chmod 0644 "$ROOTFS/etc/ssl/certs/ca-certificates.crt"
CA_DST_SHA=$(sha256sum "$ROOTFS/etc/ssl/certs/ca-certificates.crt" | awk '{print $1}')
[ "$CA_DST_SHA" = "$CA_EXPECT_SHA" ] || die "CA bundle 落盘 sha256 不符: $CA_DST_SHA"
[ "$(stat -c %s "$ROOTFS/etc/ssl/certs/ca-certificates.crt")" = 167431 ] || die "CA bundle 落盘大小不符"
[ "$(stat -c %a "$ROOTFS/etc/ssl/certs/ca-certificates.crt")" = 644 ] || die "CA bundle 落盘权限应为 0644"
ok "CA bundle 已注入 /etc/ssl/certs/ca-certificates.crt（0644，167431 B / 112 张，sha256=${CA_DST_SHA:0:16}…）"

# 可选：严格链 aos-core（will 账本 goal.* 审计命名空间）。未设置 CORE_BIN 时保留 rootfs 内既有件。
if [ -n "$CORE_BIN" ] && [ -x "$CORE_BIN" ]; then
  file "$CORE_BIN" | grep -q 'ELF 64-bit' || die "aos-core 非 ELF64"
  readelf -p .comment "$CORE_BIN" | grep -q "15.2.0" || die "aos-core 非 GCC 15.2.0 严格链产物"
  install -m 0755 "$CORE_BIN" "$ROOTFS/usr/bin/aos-core"
  CORE_BIN_SHA=$(sha256sum "$CORE_BIN" | awk '{print $1}')
  ok "aos-core 已注入（sha256=${CORE_BIN_SHA:0:16}…）"
elif [ -n "$CORE_BIN" ]; then
  die "缺 aos-core ${CORE_BIN}（先跑 build/agent-core/build.sh strict）"
fi

echo "=== 2/4 注入 systemd unit ==="
# 常驻 agent runtime：headless 网关 + chat（离线 mock 后端，知识/身份仍在）。
# 环境变量与 L3 guest 一致，IPC socket 由 aos-ipc::default_socket_path() 算出
# $XDG_RUNTIME_DIR/aos/ipc.sock = /run/aos/aos/ipc.sock（NDJSON；勿与
# /run/aos/aos-core.sock 的 C 账本 TAB 协议混淆）。
cat > "$ROOTFS/usr/lib/systemd/system/aos-agent-runtime.service" <<'UNIT'
[Unit]
Description=AOS Agent runtime (headless IPC gateway + chat backend)
After=network.target aos-inference.service aos-core.service
Wants=aos-inference.service aos-core.service
Before=aos-tui@tty1.service

[Service]
Type=simple
Environment=XDG_RUNTIME_DIR=/run/aos
Environment=XDG_STATE_HOME=/var/lib/aos/agent
Environment=XDG_CONFIG_HOME=/etc/aos
# 权威账本只有一本：aos-core 写 /var/lib/aos/{will.jsonl,state.toml}（v2 哈希链）。
# 旧配置 AOS_WILL_DIR=/var/lib/aos/will 是影子空目录：headless 投影 generation=0/theme=""，
# agent-chat 的 WillPatch 也写到影子目录，永远到不了 aos-core → 换主题/回滚全不生效。
# 现改为与 core 同目录只读兜底，并显式声明 core socket（WillPatch/WillRollback 经它落账）。
Environment=AOS_WILL_DIR=/var/lib/aos
Environment=AOS_KNOWLEDGE_DIR=/var/lib/aos
Environment=AOS_CORE_SOCKET=/run/aos/aos-core.sock
Environment=AOS_OPENCODE_URL=http://127.0.0.1:4096
# 日志写文件，不占 framebuffer console（真机屏幕要与 TUI 交互，不能被日志刷屏）
Environment=RUST_LOG=warn
ExecStartPre=/usr/bin/mkdir -p /run/aos /var/lib/aos/agent /var/log/aos
# 先起 headless 网关，再起 chat；输出重定向到日志文件而非 /dev/console。
# 缺陷修复（2027-01-02 上线前全检）：`wait $CPID $APID` 带多个 pid 时等全部、只返最后一个 rc，
# Type=simple 只跟踪 MainPID=sh → 单个子进程死掉 unit 仍 active 且 Restart 不触发。
# 改为 sh 主动监控，任一子进程退出即 exit 1，由 Restart=always 整对重启（KillMode 默认清残留）。
ExecStart=/bin/sh -c '/usr/bin/aos-comp-headless --backend headless >>/var/log/aos/comp.log 2>&1 & CPID=$!; /usr/bin/aos-agent-chat >>/var/log/aos/chat.log 2>&1 & APID=$!; while kill -0 $CPID 2>/dev/null && kill -0 $APID 2>/dev/null; do sleep 1; done; exit 1'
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

# 包 G：图形桌面（fbdev 直写 + evdev 键盘）。仍保留上面的 aos-tui@.service 作
# ASCII 回退（不 enable），tty1 默认启用 aos-desktop@tty1.service。
cat > "$ROOTFS/usr/lib/systemd/system/aos-desktop@.service" <<'UNIT'
[Unit]
Description=AOS desktop GUI on %I (fbdev + evdev)
After=aos-agent-runtime.service
Wants=aos-agent-runtime.service
Conflicts=getty@tty1.service serial-getty@.service aos-tui@tty1.service aos-console.service

[Service]
Type=simple
Environment=XDG_RUNTIME_DIR=/run/aos
ExecStartPre=/usr/bin/mkdir -p /run/aos
# 与 TUI 同口径：降 console_loglevel 到 3，压掉 i915/snd_hda 内核 printk 刷屏
# （不写 /proc/sys/kernel/console_loglevel——该文件不存在；printk 首值才是 console_loglevel）。
ExecStartPre=/bin/sh -c 'echo 3 > /proc/sys/kernel/printk || true'
ExecStart=/usr/bin/aos-desktop
Restart=always
RestartSec=2
TTYPath=/dev/%I
UtmpIdentifier=tty%I

[Install]
WantedBy=multi-user.target
UNIT

mkdir -p "$ROOTFS/etc/systemd/system/getty@tty1.service.d"
cat > "$ROOTFS/etc/systemd/system/getty@tty1.service.d/override.conf" <<'UNIT'
[Unit]
# 让 getty@tty1 与交互界面互斥（默认 aos-desktop@tty1；ASCII 回退 aos-tui@tty1）
Conflicts=aos-tui@tty1.service
Conflicts=aos-desktop@tty1.service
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

# 严格链本机推理服务（单二进制，仅监听 127.0.0.1:4096；配方原样注入）
install -m 0644 "$STRICT_DIR/aos-inference.service" \
  "$ROOTFS/usr/lib/systemd/system/aos-inference.service"
ok "aos-inference.service 已注入"

# 主动目标守护 unit（规则/事件/冷却状态落 /var/lib/aos/goal，跨重启）
cat > "$ROOTFS/usr/lib/systemd/system/aos-goald.service" <<'UNIT'
[Unit]
Description=AOS proactive goal daemon (persistent sensor watches -> actions)
After=local-fs.target
Before=aos-agent-runtime.service
Wants=local-fs.target

[Service]
Type=simple
ExecStart=/usr/bin/aos-goald --state-dir /var/lib/aos/goal daemon --interval 5
Restart=always
RestartSec=2
StandardOutput=journal
StandardError=journal

[Install]
WantedBy=multi-user.target
UNIT
ok "aos-goald.service 已注入"

# 包 E：通知投递守护（读 notify.jsonl / notify-lan.json → delivery.jsonl + will 账本）
cat > "$ROOTFS/usr/lib/systemd/system/aos-notify-d.service" <<'UNIT'
[Unit]
Description=AOS notification delivery daemon (phone-lan / local outbox -> delivery ledger)
After=aos-goald.service
Wants=aos-goald.service

[Service]
Type=simple
# 让 notify.delivery.* 审计行经 aos-core 写入 will 账本（不写 state.toml）
Environment=AOS_CAPS_CORE_SOCKET=/run/aos/aos-core.sock
ExecStart=/usr/bin/aos-notify-d --daemon
Restart=always
RestartSec=2
StandardOutput=journal
StandardError=journal

[Install]
WantedBy=multi-user.target
UNIT
ok "aos-notify-d.service 已注入"

# 经验归纳/失效修正：oneshot 服务 + 15s 周期 timer（读 will 账本 → mind/skills-drafts）
cat > "$ROOTFS/usr/lib/systemd/system/aos-distill.service" <<'UNIT'
[Unit]
Description=AOS knowledge distill (will ledger -> experiences / skill drafts / invalidation)
Documentation=file:///AOS_TUI_NETWORK_MANIFEST.txt
After=aos-core.service local-fs.target
Wants=local-fs.target
[Service]
Type=oneshot
ExecStart=/usr/bin/aos-distill --state-dir /var/lib/aos --apply
StandardOutput=journal
StandardError=journal
[Install]
WantedBy=multi-user.target
UNIT
cat > "$ROOTFS/usr/lib/systemd/system/aos-distill.timer" <<'UNIT'
[Unit]
Description=AOS knowledge distill timer (periodic sediment + invalidation)
[Timer]
OnBootSec=25s
OnUnitActiveSec=15s
AccuracySec=5s
Unit=aos-distill.service
[Install]
WantedBy=timers.target
UNIT
ok "aos-distill.service + aos-distill.timer 已注入"

# ESP32 最小身体遥测服务：同源固件宿主仿真板 | 遥测桥 → /run/aos/body（body_temp_c/body_hum_pct）
# 采样周期来自配方 /var/lib/aos/recipe/body.env（aos-recipe apply 事务写入；缺省 1000ms）
cat > "$ROOTFS/usr/lib/systemd/system/aos-body.service" <<'UNIT'
[Unit]
Description=AOS minimal body telemetry (ESP32 firmware source host-sim board + bridge -> /run/aos/body; period recipe -> /var/lib/aos/recipe)
After=local-fs.target

[Service]
Type=simple
Environment=AOS_BODY_PERIOD_MS=1000
EnvironmentFile=-/var/lib/aos/recipe/body.env
ExecStart=/bin/sh -c 'exec /usr/bin/aos-body-sim --period-ms "${AOS_BODY_PERIOD_MS}" | /usr/bin/aos-body-bridge --out /run/aos/body'
Restart=on-failure
RestartSec=2

[Install]
WantedBy=multi-user.target
UNIT
ok "aos-body.service 已注入"

# wpa_supplicant 实例服务（网络接口由 %i 指定，如 wlp0s20f3）
# 真机拍屏后查证：旧栈无线接口名为 wlp0s20f3（不是 wlan0），且原配置
# 没有任何 udev 规则/systemd enable 去自动拉起 wpa_supplicant@<ifname>，
# 导致严格链里 wpa_supplicant 从未启动、networkd 也匹配不到接口。
cat > "$ROOTFS/usr/lib/systemd/system/wpa_supplicant@.service" <<'UNIT'
[Unit]
Description=WPA supplicant on %I
After=network-pre.target
Before=network.target

[Service]
Type=simple
RuntimeDirectory=wpa_supplicant
ExecStart=/usr/sbin/wpa_supplicant -i %I -c /etc/wpa_supplicant/wpa_supplicant.conf -D nl80211
# 关联/DHCP 诊断探针：后台跑，日志落 /var/log/aos/net-probe.log（持久在 rootfs）
# 用 ExecStartPost 而不是独立 service，避免多一行 systemd 状态刷屏
ExecStartPost=/bin/sh -c '/usr/bin/aos-net-probe.sh >/dev/null 2>&1 &'
Restart=always
RestartSec=2

[Install]
WantedBy=multi-user.target
UNIT

# 网络探针脚本：等无线接口出现 → 等 wpa 关联 → 等 DHCP → 记录状态并 ping
# 注意：严格链 rootfs 的 BusyBox 未编入 ifconfig/route（真机实测 not found），
# 统一用 /usr/bin/ip（busybox applet）+ getent。
cat > "$ROOTFS/usr/bin/aos-net-probe.sh" <<'PROBE'
#!/bin/sh
# AOS 严格链网络探针：诊断结果写 /var/log/aos/net-probe.log（rootfs 持久）
LOG=/var/log/aos/net-probe.log
mkdir -p /var/log/aos
# wpa unit Restart=always 会重跑 ExecStartPost；systemd 重启 service 时会 SIGKILL
# 上一轮 ExecStartPost 派生的后台探针（trap 来不及执行），导致锁目录残留、
# 后续探针被永久挡住。锁目录内记录 PID，若持有者已死则自动接管（自恢复）。
LOCK=/run/aos-net-probe.lock
if [ -d "$LOCK" ]; then
  OLDPID=$(cat "$LOCK/pid" 2>/dev/null)
  if [ -n "$OLDPID" ] && kill -0 "$OLDPID" 2>/dev/null; then
    exit 0
  fi
  rm -rf "$LOCK" 2>/dev/null || true
fi
mkdir "$LOCK" 2>/dev/null || exit 0
echo $$ > "$LOCK/pid"
trap 'rm -rf "$LOCK" 2>/dev/null' EXIT
exec >>"$LOG" 2>&1
echo "=== aos-net-probe start $(date -u '+%Y-%m-%dT%H:%M:%SZ') ==="

IF=""
i=0
while [ $i -lt 30 ]; do
  for d in /sys/class/net/wl*; do
    [ -e "$d" ] && IF="${d##*/}" && break
  done
  [ -n "$IF" ] && break
  sleep 1
  i=$((i+1))
done
echo "iface=$IF"
if [ -z "$IF" ]; then
  echo "NO_WLAN_IFACE"
  echo "--- dmesg iwlwifi ---"
  dmesg | grep -iE "iwlwifi|iwlmvm|cfg80211|firmware" | tail -30
  echo "=== aos-net-probe end ==="
  exit 0
fi

i=0
while [ $i -lt 60 ]; do
  wpa_cli -i "$IF" status 2>/dev/null | grep -q "wpa_state=COMPLETED" && break
  sleep 1
  i=$((i+1))
done
echo "--- wpa_cli status ---"
wpa_cli -i "$IF" status
echo "--- wpa_cli scan_results (head) ---"
wpa_cli -i "$IF" scan_results | head -10
echo "--- ip addr ---"
ip -4 addr show
echo "--- ip route ---"
ip route show
echo "--- dmesg iwlwifi ---"
dmesg | grep -iE "iwlwifi|iwlmvm|cfg80211|regulatory|firmware" | tail -40

i=0
while [ $i -lt 30 ]; do
  ip -4 addr show dev "$IF" 2>/dev/null | grep -q "inet " && break
  sleep 1
  i=$((i+1))
done
echo "--- final ip addr $IF ---"
ip -4 addr show dev "$IF"
# DHCP 租约可能晚于开机一次性 aos-resolvconf；拿到地址后主动刷新 resolv.conf
/usr/bin/aos-resolvconf 2>/dev/null || true
echo "--- resolv.conf ---"
cat /etc/resolv.conf
GW=$(ip route show default 2>/dev/null | awk '{for(i=1;i<=NF;i++) if($i=="via"){print $(i+1); exit}}')
echo "gateway=$GW"
OK=1
if [ -n "$GW" ]; then
  echo "--- ping gateway $GW ---"
  ping -c 2 -W 2 "$GW"; [ $? -eq 0 ] || OK=0
else
  echo "NO_GATEWAY"
  OK=0
fi
echo "--- ping 223.5.5.5 ---"
ping -c 2 -W 2 223.5.5.5; [ $? -eq 0 ] || OK=0
echo "--- getent hosts www.baidu.com ---"
getent hosts www.baidu.com || OK=0
echo "--- ping www.baidu.com ---"
# 强制 IPv4：严格链的 IPv6 默认路由来自 RA（expires 0sec，不稳定），
# DNS 返回 AAAA 时双栈 ping 偶发 "Network is unreachable" 造成假阴性；
# IPv4 数据面才是本机已验证的稳定通路。
ping -4 -c 2 -W 2 www.baidu.com || OK=0
if [ "$OK" = 1 ]; then
  echo "NET_PROBE_OK"
else
  echo "NET_PROBE_FAIL"
fi
echo "=== aos-net-probe end ==="
PROBE
chmod 0755 "$ROOTFS/usr/bin/aos-net-probe.sh"

# 基础 rootfs 的 /etc/nsswitch.conf 中 hosts 只有 files（无 dns），
# 导致 getent/ping 域名根本不走 DNS 解析；补上 dns 使 DHCP 下发的 nameserver 生效。
if [ -f "$ROOTFS/etc/nsswitch.conf" ]; then
  sed -i 's/^hosts:[[:space:]]*files$/hosts: files dns/' "$ROOTFS/etc/nsswitch.conf"
fi

# udev 规则：无线接口一出现就自动拉起 wpa_supplicant@<ifname>.service
mkdir -p "$ROOTFS/etc/udev/rules.d"
cat > "$ROOTFS/etc/udev/rules.d/70-aos-wifi.rules" <<'RULE'
# AOS: 无线接口出现时自动启动 wpa_supplicant@<ifname>.service
SUBSYSTEM=="net", ACTION=="add", KERNEL=="wl*", TAG+="systemd", ENV{SYSTEMD_WANTS}+="wpa_supplicant@%k.service"
RULE

mkdir -p "$ROOTFS/etc/systemd/system/multi-user.target.wants"
ln -sf /usr/lib/systemd/system/aos-agent-runtime.service \
  "$ROOTFS/etc/systemd/system/multi-user.target.wants/aos-agent-runtime.service"
# 包 G：tty1 默认启用图形桌面；aos-tui@.service 仅保留作 ASCII 回退，不 enable
ln -sf /usr/lib/systemd/system/aos-desktop@.service \
  "$ROOTFS/etc/systemd/system/multi-user.target.wants/aos-desktop@tty1.service"
# 兜底：真机 AX211 接口名确定是 wlp0s20f3（与旧栈一致），显式 enable 一份；
# 若接口名不同，udev 规则仍会按实际名字拉起。同一 unit 由 systemd 去重。
ln -sf /usr/lib/systemd/system/wpa_supplicant@.service \
  "$ROOTFS/etc/systemd/system/multi-user.target.wants/wpa_supplicant@wlp0s20f3.service"
ln -sf /usr/lib/systemd/system/aos-inference.service \
  "$ROOTFS/etc/systemd/system/multi-user.target.wants/aos-inference.service"
ln -sf /usr/lib/systemd/system/aos-goald.service \
  "$ROOTFS/etc/systemd/system/multi-user.target.wants/aos-goald.service"
ln -sf /usr/lib/systemd/system/aos-distill.service \
  "$ROOTFS/etc/systemd/system/multi-user.target.wants/aos-distill.service"
mkdir -p "$ROOTFS/etc/systemd/system/timers.target.wants"
ln -sf /usr/lib/systemd/system/aos-distill.timer \
  "$ROOTFS/etc/systemd/system/timers.target.wants/aos-distill.timer"
ln -sf /usr/lib/systemd/system/aos-body.service \
  "$ROOTFS/etc/systemd/system/multi-user.target.wants/aos-body.service"
ln -sf /usr/lib/systemd/system/aos-notify-d.service \
  "$ROOTFS/etc/systemd/system/multi-user.target.wants/aos-notify-d.service"
ok "systemd unit 已注入并 enable（agent-runtime + aos-desktop@tty1 + wpa_supplicant@wlp0s20f3 + aos-inference + aos-goald + aos-notify-d + aos-distill.timer + aos-body；aos-tui@.service 保留未 enable）"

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
# 真机旧栈接口名是 wlp0s20f3；原来的 Name=wlan* 匹配不到 → 拿不到 DHCP
cat > "$ROOTFS/etc/systemd/network/25-wlan.network" <<EOF
[Match]
Name=wl*

[Network]
DHCP=yes
DNS=${WIFI_DNS}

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
ok "Wi-Fi 配置已注入（SSID=${SSID}；regulatory.db + 签名已放）"

echo "=== 4/4 注入 AX211 固件（D4 例外：闭源 blob，非严格链自编译件）==="
FW_MANIFEST=""
if [ "$INJECT_FW" = "YES" ]; then
  for fw in iwlwifi-so-a0-gf-a0-89.ucode iwlwifi-ty-a0-gf-a0-89.ucode \
            iwlwifi-so-a0-gf-a0.pnvm iwlwifi-ty-a0-gf-a0.pnvm; do
    [ -f "$FWDIR/$fw" ] || die "缺固件 $FWDIR/${fw}（先用 xz -d 解压真机 linux-firmware）"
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

echo "=== 5/5 注入 dropbear SSH 服务端（严格链自编）==="
[ -x "$DROPBEAR_BIN" ] || die "缺 dropbear ${DROPBEAR_BIN}（先跑 build/network-strict/build-dropbear-strict.sh）"
readelf -p .comment "$DROPBEAR_BIN" 2>/dev/null | grep -q "15.2.0" || die "dropbear 非严格链 GCC 15.2.0 产物"
install -Dm755 "$DROPBEAR_BIN" "$ROOTFS/usr/sbin/dropbear"
# -R 首次连接时延迟生成 ed25519/rsa 主机密钥到 /etc/dropbear/；
# 缺此目录会导致 signkey_generate 失败 → 子进程在 KEXDH_REPLY 阶段 dropbear_exit，
# 客户端只看到 "Connection closed"（--disable-syslog 下错误只写 stderr，串口不可见）。
install -d -m700 "$ROOTFS/etc/dropbear"
cat > "$ROOTFS/usr/lib/systemd/system/dropbear.service" <<'UNIT'
[Unit]
Description=Dropbear SSH server (strict chain)
After=network-pre.target

[Service]
Type=simple
# 注意：dropbear 2026.95 用 --disable-syslog 编译时 -E（log to stderr）被 #ifndef DISABLE_SYSLOG
# 编译掉，传 -E 会 "Invalid option -E" 直接退出（systemd Type=simple 仍报 Started，误导）。
ExecStart=/usr/sbin/dropbear -F -R -p 22
Restart=always
RestartSec=2

[Install]
WantedBy=multi-user.target
UNIT
mkdir -p "$ROOTFS/etc/systemd/system/multi-user.target.wants"
ln -sf /usr/lib/systemd/system/dropbear.service \
  "$ROOTFS/etc/systemd/system/multi-user.target.wants/dropbear.service"
# root 密码设为 <见安全交接渠道>（与旧栈一致；sha512crypt），仅用于开发机内网登录
if grep -q '^root:' "$ROOTFS/etc/shadow"; then
  sed -i "s|^root:[^:]*:|root:$AOS_ROOT_PWHASH:|" "$ROOTFS/etc/shadow"
else
  die "rootfs 缺 /etc/shadow，无法设 root 密码"
fi
chmod 600 "$ROOTFS/etc/shadow"
if [ -n "$AOS_SSH_AUTHKEY" ] && [ -f "$AOS_SSH_AUTHKEY" ]; then
  mkdir -p "$ROOTFS/root/.ssh"
  chmod 700 "$ROOTFS/root/.ssh"
  install -m 600 "$AOS_SSH_AUTHKEY" "$ROOTFS/root/.ssh/authorized_keys"
  ok "root authorized_keys 已注入"
fi
ok "dropbear SSH 已注入（:22，root 密码（见安全交接渠道），-R 首次启动自生成主机密钥）"

echo "=== 6/6 注入严格链推理配置（仅本机回环 ${LISTEN_ADDR}:${LISTEN_PORT}）==="
mkdir -p "$ROOTFS/etc/aos/inference"
python3 - "$ROOTFS$ENGINE_CONFIG_INSTALL_PATH" "$PROVIDER_ID" "$MODEL_DEFAULT_ID" \
  "http://${LISTEN_ADDR}:${LISTEN_PORT}/v1" <<'PY'
import json, sys
path, provider, model, base_url = sys.argv[1:5]
doc = {
    "$schema": "https://opencode.ai/config.json",
    "model": f"{provider}/{model}",
    "provider": {
        provider: {
            "name": "aos-strict",
            "npm": "@ai-sdk/openai-compatible",
            "options": {"baseURL": base_url},
            "models": {model: {"id": model, "tool_call": True}},
        }
    },
}
with open(path, "w", encoding="utf-8") as f:
    json.dump(doc, f, ensure_ascii=False, indent=2)
    f.write("\n")
PY
ORIGIN="$(printf '%s (%s) via %s GGUF' "$MODEL_BASE_MODEL" "$MODEL_LICENSE" "${MODEL_HF_REPO%%/*}")"
python3 - "$ROOTFS$MANIFEST_INSTALL_PATH" "$PROVIDER_ID" "$MODEL_DEFAULT_ID" \
  "$MODEL_INSTALL_DIR/$MODEL_FILE" "$MODEL_BYTES" "$MODEL_SHA256" "$STRICT_BIN_SHA" \
  "$LLAMA_COMMIT" "$MODEL_LICENSE" "$ORIGIN" <<'PY'
import json, sys
(path, provider, model_id, model_path, model_bytes, model_sha, bin_sha,
 llama_commit, license_, origin) = sys.argv[1:11]
doc = {
    "schema": 1,
    "provider_id": provider,
    "model_id": model_id,
    "model_path": model_path,
    "model_bytes": int(model_bytes),
    "model_sha256": model_sha,
    "binary_sha256": bin_sha,
    "llama_commit": llama_commit,
    "license": license_,
    "origin": origin,
}
with open(path, "w", encoding="utf-8") as f:
    json.dump(doc, f, ensure_ascii=False, indent=2)
    f.write("\n")
PY
ok "opencode-engine.json（model=${PROVIDER_ID}/${MODEL_DEFAULT_ID} baseURL=http://${LISTEN_ADDR}:${LISTEN_PORT}/v1）与 model-manifest.json 已注入"

echo "=== 7/7 生成注入清单（相对路径，rootfs 内任意位置可校验）==="
{
  echo "usr/bin/aos-tui"
  echo "usr/bin/aos-desktop"
  echo "usr/bin/aos-comp-headless"
  echo "usr/bin/aos-agent-chat"
  echo "usr/bin/aos-net-probe.sh"
  echo "usr/lib/systemd/system/aos-agent-runtime.service"
  echo "usr/lib/systemd/system/aos-tui@.service"
  echo "usr/lib/systemd/system/aos-desktop@.service"
  echo "usr/lib/systemd/system/wpa_supplicant@.service"
  echo "usr/sbin/dropbear"
  echo "usr/lib/systemd/system/dropbear.service"
  echo "usr/bin/aos-tools"
  echo "usr/bin/aos-strict-inference"
  echo "usr/lib/systemd/system/aos-inference.service"
  echo "usr/bin/aos-goald"
  echo "usr/lib/systemd/system/aos-goald.service"
  echo "usr/bin/aos-distill"
  echo "usr/lib/systemd/system/aos-distill.service"
  echo "usr/lib/systemd/system/aos-distill.timer"
  echo "usr/bin/aos-body-sim"
  echo "usr/bin/aos-body-bridge"
  echo "usr/bin/aos-recipe"
  echo "usr/lib/systemd/system/aos-body.service"
  echo "usr/bin/aos-caps"
  echo "usr/bin/aos-creg"
  echo "usr/bin/aos-plan"
  echo "usr/bin/aos-net"
  echo "usr/bin/aos-notify-d"
  echo "usr/lib/systemd/system/aos-notify-d.service"
  echo "etc/aos/opencode-engine.json"
  echo "etc/aos/inference/model-manifest.json"
  echo "etc/aos/net.conf"
  echo "etc/ssl/certs/ca-certificates.crt"
  echo "usr/lib/libgcc_s.so.1"
  echo "etc/systemd/system/getty@tty1.service.d/override.conf"
  echo "etc/systemd/system/aos-l3-guest.service.d/override.conf"
  echo "etc/wpa_supplicant/wpa_supplicant.conf"
  echo "etc/nsswitch.conf"
  echo "etc/systemd/network/25-wlan.network"
  echo "etc/udev/rules.d/70-aos-wifi.rules"
  echo "usr/lib/firmware/regulatory.db"
  echo "usr/lib/firmware/regulatory.db.p7s"
  [ -n "$FW_MANIFEST" ] && printf '%s\n' "$FW_MANIFEST"
} > "$ROOTFS/AOS_TUI_NETWORK_PATHS.txt"
# 清单项数门卫：原 35 项 + 包 E 2 个 ELF + 1 个 unit + 包 G aos-desktop ELF + unit + 包 H1 aos-net ELF
# + 包 H1.5 etc/aos/net.conf（配置，位于 model-manifest.json 之后）
# + 包 H2 etc/ssl/certs/ca-certificates.crt（配置，位于 net.conf 之后）
# + 包 H2.5d usr/lib/libgcc_s.so.1（严格链 shared libgcc，位于 CA 之后）= 44 项
# + 包 G6 usr/bin/aos-creg = 45 项 / 包 G5 usr/bin/aos-plan = 46 项（INJECT_FW=NO 时少 4 个固件项）
EXPECTED_PATHS=46
[ "$INJECT_FW" = YES ] || EXPECTED_PATHS=$((EXPECTED_PATHS - 4))
ACTUAL_PATHS=$(wc -l < "$ROOTFS/AOS_TUI_NETWORK_PATHS.txt")
[ "$ACTUAL_PATHS" -eq "$EXPECTED_PATHS" ] || die "AOS_TUI_NETWORK_PATHS 项数不符: got $ACTUAL_PATHS expected $EXPECTED_PATHS"
( cd "$ROOTFS" && sha256sum $(cat AOS_TUI_NETWORK_PATHS.txt) ) > "$ROOTFS/AOS_TUI_NETWORK_MANIFEST.txt"
# 严格链推理清单：ELF + unit + 引擎配置 + 运行时模型清单（模型本体在 p7 /aos/models，由写盘门卫校验）
INF_STRICT_FILES="usr/bin/aos-strict-inference usr/lib/systemd/system/aos-inference.service etc/aos/opencode-engine.json etc/aos/inference/model-manifest.json"
( cd "$ROOTFS" && sha256sum $INF_STRICT_FILES ) > "$ROOTFS/AOS_STRICT_INFERENCE_MANIFEST.txt"
cat "$ROOTFS/AOS_TUI_NETWORK_MANIFEST.txt"
cat "$ROOTFS/AOS_STRICT_INFERENCE_MANIFEST.txt"
# 全链零宿主残留门卫（严格链文件/配置不得出现宿主推理地址）
if grep -rIn '192\.0\.2\.160' \
    "$ROOTFS/etc/aos" \
    "$ROOTFS/usr/lib/systemd/system/aos-agent-runtime.service" \
    "$ROOTFS/usr/lib/systemd/system/aos-inference.service"; then
  die "严格链配置/单元仍含宿主地址 192.0.2.160"
fi
# 包 G 注入终检：aos-desktop 可执行 + 桌面 unit 与 tty1 启用位正确（TUI 保留但未 enable）
[ -x "$ROOTFS/usr/bin/aos-desktop" ] || die "aos-desktop 未注入或不可执行"
[ -f "$ROOTFS/usr/lib/systemd/system/aos-desktop@.service" ] || die "缺 aos-desktop@.service"
[ -L "$ROOTFS/etc/systemd/system/multi-user.target.wants/aos-desktop@tty1.service" ] || die "aos-desktop@tty1.service 未 enable"
[ ! -e "$ROOTFS/etc/systemd/system/multi-user.target.wants/aos-tui@tty1.service" ] || die "aos-tui@tty1.service 仍被 enable（应仅保留 aos-desktop@tty1）"
# 包 H1 注入终检：aos-net 已落盘且可执行（桌面 :read / TUI :read 的能力门卫）
[ -x "$ROOTFS/usr/bin/aos-net" ] || die "aos-net 未注入或不可执行"
# 包 G5 注入终检：aos-plan 已落盘且可执行
[ -x "$ROOTFS/usr/bin/aos-plan" ] || die "aos-plan 未注入或不可执行"
# 包 H2 注入终检：CA bundle 落盘且非空 / aos-net 为含 TLS 的新件（静态 OpenSSL 3.5.10；NEEDED 仅 libc）
[ -f "$ROOTFS/etc/ssl/certs/ca-certificates.crt" ] && [ -s "$ROOTFS/etc/ssl/certs/ca-certificates.crt" ] || die "CA bundle 未落盘"
[ "$(sha256sum "$ROOTFS/etc/ssl/certs/ca-certificates.crt" | awk '{print $1}')" = "$CA_EXPECT_SHA" ] || die "CA bundle 落盘 sha 不符"
grep -q 'OpenSSL 3.5.10' "$ROOTFS/usr/bin/aos-net" || die "aos-net 不含 OpenSSL 3.5.10（不是包 H2 的 https 新件）"
ok "注入完成（清单为相对路径 46 项（含 aos-plan）；严格链零宿主地址 192.0.2.160；tty1 启用 aos-desktop@tty1；CA bundle + aos-net(TLS/OpenSSL 3.5.10) + 动态桌面 libgcc_s 已就位）"
