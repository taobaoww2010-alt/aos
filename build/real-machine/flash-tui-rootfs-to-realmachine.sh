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
#   包 F 门卫说明（2026-12-24 已随新 tar 启用）：
#     aos-tui 新增 :caps/:grant/:release 命令 + aos-agent-chat 新增 NL 能力查询/授权/释放
#     （Route::Capability → /usr/bin/aos-caps status|grant|release，状态目录 /var/lib/aos/goal）；
#     不新增 rootfs 路径，双清单仍为 38 项 + 4 项。TAR_SHA 对应包 F 重打 tar。
#   包 G 门卫说明（2026-12-24 已随新 tar 启用；tty1 升级为图形桌面 aos-desktop）：
#     usr/bin/aos-desktop（static-pie）+ usr/lib/systemd/system/aos-desktop@.service
#     （ExecStart=/usr/bin/aos-desktop、printk 压制）；AOS_TUI_NETWORK_PATHS 38→40 项；
#     aos-tui@.service 保留作回退但不 enable，multi-user.target.wants 启用
#     aos-desktop@tty1.service。TAR_SHA 对应包 G 重打 tar。
#   包 G2 门卫说明（2026-12-24 已随新 tar 启用；aos-desktop v2 "MÖBIUS" 立体莫比斯环桌面）：
#     仅替换 usr/bin/aos-desktop（v2：3D 莫比斯环 + Result/Knowledge 双视图居中面板 +
#     输入行 :knowledge/:caps/:mind/:result/:chat/:home/:help/:quit + notify.jsonl 追加）；
#     不新增 rootfs 路径，双清单仍为 40 项 + 4 项。TAR_SHA 对应包 G2 重打 tar。
#   包 G2b 门卫说明（2026-12-24 已随新 tar 启用；aos-desktop v2 "MÖBIUS" 粒子莫比斯环版）：
#     仅替换 usr/bin/aos-desktop（莫比斯环改为纯粒子渲染：约 4,920 颗星尘粒子，无任何线条；
#     节点按深度叠在粒子之上；视图/命令/状态行契约不变）；不新增 rootfs 路径，
#     双清单仍为 40 项 + 4 项。TAR_SHA 对应包 G2b 重打 tar。
#   包 G2c 门卫说明（连续自转，已合入包 G3 的 usr/bin/aos-desktop）：
#     莫比斯粒子环按真实时间连续自转（`rot_yaw` 弧度，不再 1° 量化）；`--dump` 新增 `--rot DEG`。
#   包 G3 门卫说明（2026-12-24 已随新 tar 启用；aos-desktop v2.2 "WORLD" 世界地图 + 全球知识粒子流）：
#     仅替换 usr/bin/aos-desktop（点阵世界地图背景：Natural Earth 1:110m land 公有领域数据离线栅格化
#     内嵌 `world_data.rs`，钢青/蓝灰点阵 + 热点格，仍 0 amber，仅示意性陆地轮廓、不表示国界、
#     无国界/地名/城市文字上屏；37 个全球知识枢纽（五大洲各 ≥4，按大洲周期均匀错开发射，
#     静帧同时在飞 10–18 条）向旋转中的莫比斯环节点发射粒子流：亮头（3×3 亮心+hot+微 halo；
#     2560 为 5×5）+ 14 颗沿尾线性渐隐（0.75→0.10）尾珠，沿弧线飞行、目标避开中央面板，
#     无连续线段；到达时节点 0.45s 微光；`--dump` 新增 `--t SEC` 动画时刻，
#     `--rot`+`--t` 固定输出逐字节可复现；状态行字段不变）。
#     不新增 rootfs 路径，双清单仍为 40 项 + 4 项。TAR_SHA 对应包 G3 重打 tar（观感调优版）。
# 在真机上以 aos 用户执行（内部 sudo），全程不自动重启。
set -euo pipefail
[ "${AOS_REALMACHINE_FLASH_CONFIRM:-}" = YES ] || { echo "REFUSE: need AOS_REALMACHINE_FLASH_CONFIRM=YES" >&2; exit 1; }

IN=/var/home/aos/aos-incoming/strict-tui/rootfs-tui.tar
# 2026-12-24 包 G3 slim 版（inject-tui-network.sh 已剔除 /usr/include、/usr/share/{doc,i18n,man,locale}、/usr/lib{64}/**/*.a）：
# 90,388,480 B（含包 A–G3：goald 权限/重试死信/轮转/优先级 + 严格链 core WillRollback 及
# cap.grant.*/cap.release.*/notify.delivery.* 白名单 + 身体遥测 + aos-recipe 事务回滚 +
# aos-caps 能力租约 + aos-notify-d 出箱投递 + TUI/NL 能力与授权入口 + aos-desktop v2.2
# "WORLD" 图形桌面（fbdev 直写 + evdev 键盘，aos-desktop@tty1 替代 tty1 ASCII TUI；
# 包 G3 重打 tar 仅替换 usr/bin/aos-desktop 为世界地图 + 知识粒子流 + 连续自转粒子环版（观感调优）：
# 2,807,688 B sha256 cd88566a…d431e；
# 包 G2b 粒子环二进制 2,732,376 B sha256 3efb249d…b5287，tar 90,306,560 B；包 G2c tar 90,327,040 B；
# 包 G2 线条款二进制 2,733,768 B sha256 01ad20d8…4061；旧包 G tar 90,511,360 B；
# 更旧版含构建残留 128,778,240 B）。
TAR_SHA=c06a7e1339a1be7766dfdb1d81a17772d693a0cfe1e7aac77c037f1cdd8acc8a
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
[ -d "$ROOT" ] || die "当前 strict rootfs 不存在: $ROOT（旧栈可能未把 p7 挂到 /boot：查 findmnt /boot，必要时 sudo mount /dev/nvme0n1p7 /boot）"
[ -x "$ROOT/sbin/init" ] || die "当前 rootfs 缺 sbin/init（状态异常，停止）"
[ ! -L "$BACKUP" ] || die "备份路径是符号链接，拒绝删除: $BACKUP"
# p7 只有 974M：写盘峰值 = 当前 rootfs 备份副本（cp -a，可能已含 360M Q3_K_M 模型 ≈ 224M）
#                      + staging 解包（≈ tar 体积）+ 切换后模型落盘（通常由旧 rootfs 释放抵消）。
# 旧 BACKUP（.pre-tui-wifi）会在 [1/6] 先被删除以腾空间，因此空间门卫必须把它计入可用量；
# 计入门卫前不删目录（若计入后仍不足则直接 die，不破坏现状与旧回退）。
USE_KB=$(( MODEL_BYTES / 1024 ))
IN_KB=$(( ($(su_run stat -c %s "$IN") + 1023) / 1024 ))
UNPACK_KB=$(( IN_KB + 16384 ))          # tar 未压缩，解包 ≈ tar 体积 + 16M 余量
ROOT_KB=$(su_run du -sk "$ROOT" | awk '{print $1}')   # 当前 rootfs 实际占用（含 /aos/models）
COPY_KB=$(( ROOT_KB > USE_KB ? ROOT_KB : USE_KB ))    # 峰值备份副本 / 切换后模型副本二者取大
SAFETY_KB=16384                          # 留 16M 余量避免写满 p7
NEED_KB=$(( UNPACK_KB + COPY_KB + SAFETY_KB ))
AVAIL_KB=$(df -Pk /boot | awk 'NR==2{print $4}')
BACKUP_KB=0
if [ -d "$BACKUP" ]; then
  BACKUP_KB=$(su_run du -sk "$BACKUP" | awk '{print $1}')
fi
EFF_AVAIL_KB=$(( AVAIL_KB + BACKUP_KB ))
[ "$EFF_AVAIL_KB" -ge "$NEED_KB" ] || die "p7 /boot 可用空间不足：需 ${NEED_KB}KB（备份副本 ${COPY_KB}K + 解包 ${UNPACK_KB}K + 余量 ${SAFETY_KB}K），当前可用 ${AVAIL_KB}K，可回收旧 BACKUP ${BACKUP_KB}K，合计 ${EFF_AVAIL_KB}K；请先清理 p7 其它旧备份"
ok "空间门卫：可用 ${AVAIL_KB}K + 可回收旧 BACKUP ${BACKUP_KB}K = ${EFF_AVAIL_KB}K ≥ 需 ${NEED_KB}K（备份副本 ${COPY_KB}K + 解包 ${UNPACK_KB}K + 余量 ${SAFETY_KB}K）"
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
# 修正 /root 与密钥属主（tar 由非 root 打包，/root 可能是 uid1000；dropbear 要求密钥文件属主 root 或本人）
# 并修正 /etc 关键文件属主。失败即中止，绝不能切换一个无法密钥登录的 rootfs。
if [ -d "$STAGE/root" ]; then
  su_run chown root:root "$STAGE/root"
  su_run chmod 700 "$STAGE/root"
  if [ -d "$STAGE/root/.ssh" ]; then
    su_run chown -R root:root "$STAGE/root/.ssh"
    su_run chmod 700 "$STAGE/root/.ssh"
    if [ -f "$STAGE/root/.ssh/authorized_keys" ]; then
      su_run chmod 600 "$STAGE/root/.ssh/authorized_keys"
    fi
  fi
fi
for f in etc/shadow etc/passwd etc/group etc/gshadow; do
  if [ -f "$STAGE/$f" ]; then su_run chown root:root "$STAGE/$f"; fi
done
[ -x "$STAGE/sbin/init" ] || die "新 rootfs 缺 sbin/init"
[ -x "$STAGE/usr/bin/aos-tui" ] || die "新 rootfs 缺 aos-tui"
# 包 G：图形桌面（fbdev + evdev；tty1 默认界面，aos-tui 保留作 ASCII 回退）
[ -x "$STAGE/usr/bin/aos-desktop" ] || die "新 rootfs 缺 aos-desktop"
[ -f "$STAGE/usr/lib/systemd/system/aos-desktop@.service" ] || die "新 rootfs 缺 aos-desktop@.service"
grep -q '^ExecStart=/usr/bin/aos-desktop' "$STAGE/usr/lib/systemd/system/aos-desktop@.service" || die "aos-desktop@.service ExecStart 不符"
grep -q 'echo 3 > /proc/sys/kernel/printk' "$STAGE/usr/lib/systemd/system/aos-desktop@.service" || die "aos-desktop@.service 未压制内核 console 日志"
[ -L "$STAGE/etc/systemd/system/multi-user.target.wants/aos-desktop@tty1.service" ] || die "aos-desktop@tty1.service 未 enable"
[ ! -e "$STAGE/etc/systemd/system/multi-user.target.wants/aos-tui@tty1.service" ] || die "aos-tui@tty1.service 仍被 enable（应仅启用 aos-desktop@tty1）"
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
# 注意：上面已把 staging 内 etc/shadow 修正为 root:root 600，必须用 su_run 读（aos 直接 grep 会权限不够）
su_run grep -q '^root:\$6\$' "$STAGE/etc/shadow" || die "root 密码哈希未设置"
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
[ "$(wc -l < "$STAGE/AOS_TUI_NETWORK_PATHS.txt")" = 40 ] || die "AOS_TUI_NETWORK_PATHS 非 40 项"
# 清单 SHA 自校（网络/TUI 清单 40 项 + 严格链推理清单 4 项）
( cd "$STAGE" && su_run sha256sum -c AOS_TUI_NETWORK_MANIFEST.txt ) || die "新 rootfs 清单 SHA 校验失败（AOS_TUI_NETWORK_MANIFEST）"
( cd "$STAGE" && su_run sha256sum -c AOS_STRICT_INFERENCE_MANIFEST.txt ) || die "新 rootfs 清单 SHA 校验失败（AOS_STRICT_INFERENCE_MANIFEST）"
ok "新 rootfs 解包 + 双清单自校通过（含 aos-tui/aos-desktop + 固件 + 本机严格链推理）"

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
echo "--- TUI + 桌面 + 推理件 ---"
su_run ls -la "$ROOT/usr/bin/aos-tui" "$ROOT/usr/bin/aos-desktop" "$ROOT/usr/bin/aos-strict-inference" \
  "$ROOT/usr/lib/systemd/system/aos-tui@.service" \
  "$ROOT/usr/lib/systemd/system/aos-desktop@.service" \
  "$ROOT/etc/systemd/system/multi-user.target.wants/aos-desktop@tty1.service" \
  "$ROOT/usr/lib/systemd/system/aos-inference.service" \
  "$ROOT/etc/aos/opencode-engine.json" \
  "$ROOT/etc/aos/inference/model-manifest.json" \
  "$ROOT/aos/models/$MODEL_FILE"
echo "TUI_FLASH_DONE"
echo "回退：重启回旧栈后，sudo rm -rf $ROOT && sudo mv $BACKUP $ROOT && sudo efibootmgr -n 0004（或直接 BootNext 回落）"
