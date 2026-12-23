#!/usr/bin/env bash
# 真机写盘：把注入了 aos-tui + 联网配置 + AX211 固件 + 严格链本机推理的 rootfs 换到
# /boot/aos-strict-rootfs（NVMe p7 子目录），并把 pinned 模型单份落到该 rootfs 的
# /aos/models/<pinned>.gguf（严格链运行期视角 /aos/models；与 rootfs 同一 p7 分区，
# 不进 rootfs tar，避免 3–4x 备份放大）。
#
# 安全边界（与 fbcon 写盘同款）：
#   - 旧 rootfs 备份为 /boot/aos-strict-rootfs.pre-tui-wifi（一键回退）
#     保留 .pre-tui / .pre-tui-display / .pre-tui-loglevel 不动，
#     回退链：.pre-tui → .pre-tui-display → .pre-tui-loglevel → .pre-tui-wifi → 当前
#   - 不动 ESP 内核/initrd/BLS/GRUB(0004)/Windows(0003)/BootOrder/分区表
#   - BootNext=0002 一次性，失败自动回落旧栈
#   - 门卫：AOS_REALMACHINE_FLASH_CONFIRM=YES；tar SHA；模型 SHA/字节数；
#     双清单自校（AOS_TUI_NETWORK_MANIFEST + AOS_STRICT_INFERENCE_MANIFEST）；
#     严格链零宿主地址 192.0.2.160
#   包 E 门卫说明（2026-12-23 已随新 tar 启用）：
#     usr/bin/aos-caps、usr/bin/aos-notify-d、usr/lib/systemd/system/aos-notify-d.service
#     （ExecStart=/usr/bin/aos-notify-d --daemon，After=aos-goald.service，Restart=always，
#     multi-user.target.wants 已 enable）；aos-core 白名单扩 cap.grant.* / cap.release.* /
#     notify.delivery.*；AOS_TUI_NETWORK_PATHS 由 35 项增至 38 项，
#     严格链推理清单仍为 4 项。TAR_SHA 对应包 E 重打 tar。
# 在真机上以 aos 用户执行（内部 sudo），全程不自动重启。
set -euo pipefail
[ "${AOS_REALMACHINE_FLASH_CONFIRM:-}" = YES ] || { echo "REFUSE: need AOS_REALMACHINE_FLASH_CONFIRM=YES" >&2; exit 1; }

IN=/var/home/aos/aos-incoming/strict-tui/rootfs-tui.tar
# 2026-12-23 slim 版（inject-tui-network.sh 已剔除 /usr/include、/usr/share/{doc,i18n,man,locale}、/usr/lib{64}/**/*.a）：
# 87,562,240 B（含包 A/B/C/D/E：goald 权限/重试死信/轮转/优先级 + 严格链 core WillRollback 及
# cap.grant.*/cap.release.*/notify.delivery.* 白名单 + 身体遥测 + aos-recipe 事务回滚 +
# aos-caps 能力租约 + aos-notify-d 出箱投递；旧版含构建残留 128,778,240 B）。
TAR_SHA=0ecaeac89673124ecf8eeeaf0c83c8eb5435993cf3ea4dd07e6f16af34a3a8ab
ROOT=/boot/aos-strict-rootfs
BACKUP=/boot/aos-strict-rootfs.pre-tui-wifi
STAGE=/boot/.aos-strict-rootfs.tui-new
# 模型入参（默认取当前 pin：SmolLM2-360M-Instruct-Q3_K_M，Apache-2.0）
MODEL_FILE=${MODEL_FILE:-SmolLM2-360M-Instruct-Q3_K_M.gguf}
MODEL_SHA=${MODEL_SHA:-39683fe57014873905cf7fa25a5beecf36d355b900a0270eb049fd560c85cf63}
MODEL_BYTES=${MODEL_BYTES:-234686880}
MODEL_SRC=${MODEL_SRC:-/var/home/aos/aos-incoming/strict-tui/$MODEL_FILE}
SUDO_PW="${AOS_SUDO_PW:?set AOS_SUDO_PW}"
su_run(){ echo "$SUDO_PW" | sudo -S -p "" "$@"; }

die(){ echo "TUI_FLASH_FAIL: $*" >&2; exit 1; }
ok(){ echo "TUI_FLASH_OK: $*"; }

echo "[0/6] 前置校验"
[ -f "$IN" ] || die "rootfs tar 未传到真机: $IN"
[ "$(su_run sha256sum "$IN" | cut -d' ' -f1)" = "$TAR_SHA" ] || die "rootfs tar SHA 不符"
[ -f "$MODEL_SRC" ] || die "模型文件未传到真机: $MODEL_SRC"
[ "$(su_run sha256sum "$MODEL_SRC" | cut -d' ' -f1)" = "$MODEL_SHA" ] || die "模型 SHA 不符: $MODEL_SRC"
MSIZE=$(su_run stat -c %s "$MODEL_SRC" 2>/dev/null || echo 0)
[ "$MSIZE" = "$MODEL_BYTES" ] || die "模型字节数不符: got $MSIZE expected $MODEL_BYTES"
[ -d "$ROOT" ] || die "当前 strict rootfs 不存在: $ROOT"
[ -x "$ROOT/sbin/init" ] || die "当前 rootfs 缺 sbin/init（状态异常，停止）"
# p7 只有 974M，多个备份并存 + 模型（360M Q3_K_M ≈ 224M）时会被占满导致 tar 解包失败
USE_KB=$(( MODEL_BYTES / 1024 ))
NEED_KB=$(( 204800 + USE_KB ))
AVAIL_KB=$(df -Pk /boot | awk 'NR==2{print $4}')
[ "$AVAIL_KB" -ge "$NEED_KB" ] || die "p7 /boot 可用空间不足 ${NEED_KB}KB（rootfs 解包 200M + 模型 ${USE_KB}K；当前 ${AVAIL_KB}KB），请先清理旧备份"
# 确认当前引导栈是旧栈（不允许在严格链运行时写自己的 rootfs）
CUR=$(su_run efibootmgr 2>/dev/null | grep -oP 'BootCurrent: \K[0-9A-F]+' || true)
[ "$CUR" = "0004" ] || die "BootCurrent=$CUR 非旧栈 0004（可能在严格链运行时，停止）"
ok "SHA 一致（tar+模型）、当前旧栈 0004、rootfs 就位"

echo "[1/6] 备份当前 rootfs → $BACKUP"
su_run rm -rf "$BACKUP"
su_run cp -a "$ROOT" "$BACKUP"
[ -x "$BACKUP/sbin/init" ] || die "备份失败"
ok "备份完成：$BACKUP"

echo "[2/6] 解包新 rootfs 到 staging"
su_run rm -rf "$STAGE"
su_run mkdir -p "$STAGE"
su_run tar -xf "$IN" -C "$STAGE"
[ -x "$STAGE/sbin/init" ] || die "新 rootfs 缺 sbin/init"
[ -x "$STAGE/usr/bin/aos-tui" ] || die "新 rootfs 缺 aos-tui"
[ -f "$STAGE/usr/lib/firmware/iwlwifi-so-a0-gf-a0-89.ucode" ] || die "新 rootfs 缺 AX211 固件"
grep -q 'echo 3 > /proc/sys/kernel/printk' "$STAGE/usr/lib/systemd/system/aos-tui@.service" || die "新 rootfs 未压制内核 console 日志"
# Wi-Fi 修复门卫（接口名匹配 + udev 自动拉起 + 探针）
grep -q '^Name=wl\*' "$STAGE/etc/systemd/network/25-wlan.network" || die "25-wlan.network 未匹配 wl*"
grep -q 'DHCP=yes' "$STAGE/etc/systemd/network/25-wlan.network" || die "25-wlan.network 缺 DHCP=yes"
grep -q 'SYSTEMD_WANTS.*wpa_supplicant@%k.service' "$STAGE/etc/udev/rules.d/70-aos-wifi.rules" || die "缺 Wi-Fi udev 自动拉起规则"
[ -x "$STAGE/usr/bin/aos-net-probe.sh" ] || die "缺网络探针脚本"
[ -L "$STAGE/etc/systemd/system/multi-user.target.wants/wpa_supplicant@wlp0s20f3.service" ] || die "wpa_supplicant@wlp0s20f3 未 enable"
grep -q 'RuntimeDirectory=wpa_supplicant' "$STAGE/usr/lib/systemd/system/wpa_supplicant@.service" || die "wpa unit 缺 RuntimeDirectory"
grep -q 'aos-net-probe.sh' "$STAGE/usr/lib/systemd/system/wpa_supplicant@.service" || die "wpa unit 缺探针钩子"
grep -q 'ip -4 addr show' "$STAGE/usr/bin/aos-net-probe.sh" || die "探针未用 ip（rootfs 无 ifconfig/route）"
! grep -qE '^[^#]*(ifconfig|route -n)' "$STAGE/usr/bin/aos-net-probe.sh" || die "探针仍调用不存在的 ifconfig/route"
grep -q 'kill -0 "\$OLDPID"' "$STAGE/usr/bin/aos-net-probe.sh" || die "探针缺 PID 自恢复锁"
grep -q 'ping -4 -c 2 -W 2 www.baidu.com' "$STAGE/usr/bin/aos-net-probe.sh" || die "探针域名 ping 未强制 IPv4"
grep -q '^hosts:.*dns' "$STAGE/etc/nsswitch.conf" || die "nsswitch.conf hosts 缺 dns（域名解析不生效）"
[ -x "$STAGE/usr/bin/aos-tools" ] || die "缺 aos-tools"
grep -aq 'WillSnapshot' "$STAGE/usr/bin/aos-tools" || die "aos-tools 非扩展版（缺 willget/willpatch）"
# 严格链 SSH（dropbear）门卫：二进制/unit/enable/root 哈希/无 -E
[ -x "$STAGE/usr/sbin/dropbear" ] || die "新 rootfs 缺 dropbear"
[ -d "$STAGE/etc/dropbear" ] || die "新 rootfs 缺 /etc/dropbear 目录（-R 生成主机密钥失败，SSH 握手即断）"
grep -q 'ExecStart=/usr/sbin/dropbear -F -R -p 22' "$STAGE/usr/lib/systemd/system/dropbear.service" || die "dropbear unit ExecStart 不符"
! grep -q 'dropbear -F -E' "$STAGE/usr/lib/systemd/system/dropbear.service" || die "dropbear unit 仍带 -E"
[ -L "$STAGE/etc/systemd/system/multi-user.target.wants/dropbear.service" ] || die "dropbear 未 enable"
grep -q '^root:\$6\$' "$STAGE/etc/shadow" || die "root 密码哈希未设置"
# 严格链本机推理门卫（ELF + service + 本机配置 + 运行时清单 + 双清单）
[ -x "$STAGE/usr/bin/aos-strict-inference" ] || die "新 rootfs 缺 aos-strict-inference"
[ -f "$STAGE/usr/lib/systemd/system/aos-inference.service" ] || die "新 rootfs 缺 aos-inference.service"
[ -L "$STAGE/etc/systemd/system/multi-user.target.wants/aos-inference.service" ] || die "aos-inference.service 未 enable"
grep -q 'Before=aos-agent-runtime.service' "$STAGE/usr/lib/systemd/system/aos-inference.service" || die "aos-inference.service 缺 Before=aos-agent-runtime.service"
grep -q 'Restart=always' "$STAGE/usr/lib/systemd/system/aos-inference.service" || die "aos-inference.service 缺 Restart=always"
grep -q 'Environment=AOS_OPENCODE_URL=http://127.0.0.1:4096' "$STAGE/usr/lib/systemd/system/aos-agent-runtime.service" || die "agent-runtime 默认 URL 非本机 127.0.0.1:4096"
grep -q '^Wants=aos-inference.service' "$STAGE/usr/lib/systemd/system/aos-agent-runtime.service" || die "agent-runtime 缺 Wants=aos-inference.service"
grep -q '^After=.*aos-inference.service' "$STAGE/usr/lib/systemd/system/aos-agent-runtime.service" || die "agent-runtime 缺 After=aos-inference.service"
# 主动目标守护门卫（aos-goald + unit + enable）
[ -x "$STAGE/usr/bin/aos-goald" ] || die "新 rootfs 缺 aos-goald"
[ -f "$STAGE/usr/lib/systemd/system/aos-goald.service" ] || die "新 rootfs 缺 aos-goald.service"
# 包 C/D 门卫：身体遥测 + 配方事务工具 + 严格链 core WillRollback + body unit 读配方 env
[ -x "$STAGE/usr/bin/aos-body-sim" ] || die "新 rootfs 缺 aos-body-sim"
[ -x "$STAGE/usr/bin/aos-body-bridge" ] || die "新 rootfs 缺 aos-body-bridge"
[ -x "$STAGE/usr/bin/aos-recipe" ] || die "新 rootfs 缺 aos-recipe"
grep -q 'aos-body-sim --period-ms' "$STAGE/usr/lib/systemd/system/aos-body.service" || die "aos-body.service 未接身体仿真板"
grep -q 'EnvironmentFile=-/var/lib/aos/recipe/body.env' "$STAGE/usr/lib/systemd/system/aos-body.service" || die "aos-body.service 未接配方 env"
grep -aq 'WillRollback' "$STAGE/usr/bin/aos-core" || die "aos-core 缺 WillRollback"
grep -aq 'WillRollback' "$STAGE/usr/bin/aos-tools" || die "aos-tools 缺 willrollback"
grep -q '^ExecStart=/usr/bin/aos-goald --state-dir /var/lib/aos/goal daemon' "$STAGE/usr/lib/systemd/system/aos-goald.service" || die "aos-goald.service ExecStart 不含持久状态目录"
[ -L "$STAGE/etc/systemd/system/multi-user.target.wants/aos-goald.service" ] || die "aos-goald.service 未 enable"
[ -f "$STAGE/etc/aos/inference/model-manifest.json" ] || die "缺 /etc/aos/inference/model-manifest.json"
grep -q "\"model_id\": \"${MODEL_FILE%.gguf}\"" "$STAGE/etc/aos/inference/model-manifest.json" || die "model-manifest model_id 非 $MODEL_FILE"
grep -q "\"model_path\": \"/aos/models/${MODEL_FILE}\"" "$STAGE/etc/aos/inference/model-manifest.json" || die "model-manifest model_path 非 /aos/models/$MODEL_FILE"
grep -q "\"model_sha256\": \"${MODEL_SHA}\"" "$STAGE/etc/aos/inference/model-manifest.json" || die "model-manifest model_sha256 与 MODEL_SHA 不符"
grep -q "\"model_bytes\": ${MODEL_BYTES}" "$STAGE/etc/aos/inference/model-manifest.json" || die "model-manifest model_bytes 与 MODEL_BYTES 不符"
STAGE_BIN_SHA=$(cd "$STAGE" && sha256sum usr/bin/aos-strict-inference | cut -d' ' -f1)
grep -q "\"binary_sha256\": \"${STAGE_BIN_SHA}\"" "$STAGE/etc/aos/inference/model-manifest.json" || die "model-manifest binary_sha256 与 rootfs 内 ELF 不符"
grep -q '"model": "aos-strict/' "$STAGE/etc/aos/opencode-engine.json" || die "opencode-engine.json model 非 aos-strict/*"
grep -q 'http://127.0.0.1:4096/v1' "$STAGE/etc/aos/opencode-engine.json" || die "opencode-engine.json baseURL 非本机 127.0.0.1:4096/v1"
if grep -rIn '192\.0\.2\.160' "$STAGE/etc/aos" "$STAGE/usr/lib/systemd/system/aos-agent-runtime.service" "$STAGE/usr/lib/systemd/system/aos-inference.service" 2>/dev/null; then
  die "新 rootfs 仍含宿主地址 192.0.2.160"
fi
# 包 E 可执行门卫：能力发现/授权租约（aos-caps）+ 出箱通知投递（aos-notify-d）+ unit/enable + core 白名单
[ -x "$STAGE/usr/bin/aos-caps" ] || die "新 rootfs 缺 aos-caps"
[ -x "$STAGE/usr/bin/aos-notify-d" ] || die "新 rootfs 缺 aos-notify-d"
[ -f "$STAGE/usr/lib/systemd/system/aos-notify-d.service" ] || die "新 rootfs 缺 aos-notify-d.service"
grep -q '^ExecStart=/usr/bin/aos-notify-d --daemon' "$STAGE/usr/lib/systemd/system/aos-notify-d.service" || die "aos-notify-d.service ExecStart 不符"
grep -q '^After=aos-goald.service' "$STAGE/usr/lib/systemd/system/aos-notify-d.service" || die "aos-notify-d.service 缺 After=aos-goald.service"
grep -q '^Restart=always' "$STAGE/usr/lib/systemd/system/aos-notify-d.service" || die "aos-notify-d.service 缺 Restart=always"
[ -L "$STAGE/etc/systemd/system/multi-user.target.wants/aos-notify-d.service" ] || die "aos-notify-d.service 未 enable"
grep -aq 'cap.grant.' "$STAGE/usr/bin/aos-core" || die "aos-core 缺 cap.grant.* 白名单"
grep -aq 'cap.release.' "$STAGE/usr/bin/aos-core" || die "aos-core 缺 cap.release.* 白名单"
grep -aq 'notify.delivery.' "$STAGE/usr/bin/aos-core" || die "aos-core 缺 notify.delivery.* 白名单"
[ "$(wc -l < "$STAGE/AOS_TUI_NETWORK_PATHS.txt")" = 38 ] || die "AOS_TUI_NETWORK_PATHS 非 38 项"
# 清单 SHA 自校（网络/TUI 清单 38 项 + 严格链推理清单 4 项）
( cd "$STAGE" && su_run sha256sum -c AOS_TUI_NETWORK_MANIFEST.txt ) || die "新 rootfs 清单 SHA 校验失败（AOS_TUI_NETWORK_MANIFEST）"
( cd "$STAGE" && su_run sha256sum -c AOS_STRICT_INFERENCE_MANIFEST.txt ) || die "新 rootfs 清单 SHA 校验失败（AOS_STRICT_INFERENCE_MANIFEST）"
ok "新 rootfs 解包 + 双清单自校通过（含 aos-tui + 固件 + 本机严格链推理）"

echo "[3/6] 原子切换 rootfs + 模型单份落 /aos/models"
# 先把旧的挪走（保留 BACKUP），再把 staging 移到 ROOT
su_run mv "$ROOT" "$ROOT.pre-swap-old"
if su_run mv "$STAGE" "$ROOT"; then
  su_run rm -rf "$ROOT.pre-swap-old"
else
  # 回滚
  su_run mv "$ROOT.pre-swap-old" "$ROOT"
  die "切换失败，已回滚"
fi
[ -x "$ROOT/usr/bin/aos-tui" ] || die "切换后 aos-tui 缺失"
# 模型单份落盘（不进 rootfs tar；临时名校验通过后原子改名）
su_run mkdir -p "$ROOT/aos/models"
su_run cp -f "$MODEL_SRC" "$ROOT/aos/models/$MODEL_FILE.tmp"
[ "$(su_run sha256sum "$ROOT/aos/models/$MODEL_FILE.tmp" | cut -d' ' -f1)" = "$MODEL_SHA" ] \
  || { su_run rm -f "$ROOT/aos/models/$MODEL_FILE.tmp"; die "落盘模型 SHA 校验失败（已清理临时文件）"; }
su_run mv -f "$ROOT/aos/models/$MODEL_FILE.tmp" "$ROOT/aos/models/$MODEL_FILE"
[ "$(su_run sha256sum "$ROOT/aos/models/$MODEL_FILE" | cut -d' ' -f1)" = "$MODEL_SHA" ] || die "落盘模型 SHA 复核失败"
[ "$(su_run stat -c %s "$ROOT/aos/models/$MODEL_FILE")" = "$MODEL_BYTES" ] || die "落盘模型字节数不符"
ok "rootfs 已切换为 TUI+本机推理版；模型单份已落 $ROOT/aos/models/${MODEL_FILE}（SHA 校验通过）"

echo "[4/6] 确认系统 unit 未受影响（ESP 内核/initrd/BLS 不动）"
su_run sha256sum /boot/efi/EFI/aos-strict/bzImage.efi /boot/efi/EFI/aos-strict/initrd-v3.cpio 2>/dev/null || true
echo "--- BLS ---"
su_run cat /boot/efi/loader/entries/aos-strict.conf 2>/dev/null || true

echo "[5/6] 设 BootNext=0002（一次性，不改 BootOrder/Windows）"
su_run efibootmgr -n 0002 | tee /tmp/aos-tui-bootnext.txt
grep -q 'BootNext: 0002' /tmp/aos-tui-bootnext.txt || die "BootNext 未设"
ok "BootNext=0002"

echo "[6/6] 最终状态"
su_run efibootmgr | grep -E '^BootNext|^BootCurrent|^BootOrder|^Boot0002|^Boot0003|^Boot0004'
echo "--- rootfs ---"
su_run ls -ld "$ROOT" "$BACKUP"
echo "--- TUI + 推理件 ---"
su_run ls -la "$ROOT/usr/bin/aos-tui" "$ROOT/usr/bin/aos-strict-inference" \
  "$ROOT/usr/lib/systemd/system/aos-tui@.service" \
  "$ROOT/usr/lib/systemd/system/aos-inference.service" \
  "$ROOT/etc/aos/opencode-engine.json" \
  "$ROOT/etc/aos/inference/model-manifest.json" \
  "$ROOT/aos/models/$MODEL_FILE"
echo "TUI_FLASH_DONE"
echo "回退：重启回旧栈后，sudo rm -rf $ROOT && sudo mv $BACKUP $ROOT && sudo efibootmgr -n 0004（或直接 BootNext 回落）"
