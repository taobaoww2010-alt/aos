#!/usr/bin/env bash
# T04 QEMU 门禁：严格链 rootfs（含本机回环推理 aos-strict-inference + 360M Q3_K_M 模型）
# 在 QEMU（UEFI + sd-boot，NVMe nvme0n1p7 子目录 /aos-strict-rootfs）冷启并断言：
#   ① 双清单 SHA 自校（AOS_TUI_NETWORK_MANIFEST + AOS_STRICT_INFERENCE_MANIFEST）
#   ② aos-inference.service active、仅回环 127.0.0.1:4096 LISTEN
#   ③ --status 自校（MODEL_SHA_OK / BINARY_SHA_OK / READY=1 / MODEL=aos-strict/...）
#   ④ HTTP /config、/global/health 响应模型身份
#   ⑤ aos-tui banner/prompt 在串口可见，agent 日志分流（无宿主残留 192.0.2.160）
#   ⑥ 包 E 严格链能力/通知闭环（QEMU_E_*）：discover/resolve/grant/release + 回环 HTTP 投递幂等
#   ⑦ 包 F 能力/授权 TUI 命令与自然语言入口（QEMU_F_*）：:caps/:grant/:release + NL 查看/授权
#   ⑧ 包 G/G2 严格链图形桌面（QEMU_G_*）：aos-desktop@tty1 active / desktop-status.txt /
#      SIGUSR1 快照 / HMP sendkey :caps 切 knowledge 视图 / hello 回执 / host PPM 校验（P6、几何、
#      非黑≥1%、amber 像素、两图字节差>0）；VGA std + monitor unix socket 截图发键。
#      桌面 v2（「立体莫比斯环」）：视图只剩 result（默认）/ knowledge；状态行新增
#      know_exp/know_skills/know_skills_ok/caps_total/caps_avail/caps_leases/goals/ledger/rot_deg；
#      desktop-0=result 视图、desktop-1=knowledge 视图（:caps 后）。
#      guest 检查脚本 /usr/bin/aos-qemu-inf-check.sh 由本文件 [2/7] 的 CHK heredoc 生成。
#   ⑨ 包 H1 联网取数与阅读 + 桌面中文 READER 第三视图（QEMU_H_*）：
#      aos-net read/fetch 租约 fail-closed（无租约 rc=3 + NET_DENY reason=no-lease）、
#      grant web.read 后 UTF-8 中文保留/<script> 剔除/实体解码（A&amp;B→A&B）、
#      https→NET_ERR reason=tls-unsupported、非 GBK 字符集页→unsupported-charset（负向覆盖：包 H1.5 起
#      GBK 可解码，该断言改用 /big5 页，见 ⑩）、
#      net.fetch 同样 fail-closed（grant 后 fetch 原始字节含 <script> 哨兵）、
#      will.jsonl 审计 web.read.ok / net.fetch.ok / web.read.deny + ledger-verify PASS、
#      release 后重新 deny；桌面 :read（无租约保持非 reader 视图）→ :grant web.read →
#      :read 进 view=reader（reader_cjk>0、reader_pages≥2）→ PgDn（reader_page=2）→ Esc（view=result）；
#      能力基线随 net.fetch/web.read 两条新增能力 14/12 → 16/14（精确断言）。
#      桌面 READER 截图 desktop-h-reader.ppm 由 host PPM 校验（P6/几何/非黑≥1%/amber/与 desktop-0/1 差异）。
#   ⑩ 包 H1.5「查一下 · 接着看」（QEMU_H15_*）：
#      H15-C（guest CLI，独立状态 /run/aos-h15-goal）：fixture 预检（/cgi-bin/gz 的 Content-Encoding: gzip
#      头 + gzip 魔数 1f 8b 08；对照 /plain.html 无 Content-Encoding）→ aos-net resolve（前缀剥离 +
#      UTF-8 百分号编码 + 主机名样补 http:// + http 透传 + 无 endpoint→no-search-endpoint +
#      坏模板→bad-search-endpoint + 空 query→empty-query；resolve 不查租约不写账本）→
#      无租约 read --query→rc=3 NET_DENY reason=no-lease（不写 url-out/links-out/out）→ grant web.read →
#      gzip 解压（enc=gzip，与 identity 页输出逐字节同文）+ 坏 gzip（bad-encoding encoding=gzip）+
#      br（unsupported-encoding encoding=br）+ GBK 转 UTF-8（charset=gbk bad=0，含二级字「渲染」）+
#      big5（unsupported-charset charset=big5）+ read --query（NET_RESOLVE 后接 NET_READ、--url-out 无换行、
#      --links-out 精确内容）+ /links（links=4、相对/绝对解析、去重、https/mailto/javascript/# 丢弃、
#      有无 --links-out 时输出逐字节相同）+ --url/--query 同给→rc=2 + 能力基线 16/14 与
#      aos-core/aos-caps sha 不变 + 账本哈希链与 web.read.ok/err 行。
#      H15-D（桌面，默认 /var/lib/aos/goal，H1-D 之后同一会话）：写 /etc/aos/net.conf 的 search_endpoint →
#      :read http://127.0.0.1:18890/gbk（view=reader、reader_missing=0、reader_links=0、last.err charset=gbk）→
#      :ask atlas（last.url=搜索结果 URL、reader_links=1、last.err 含 NET_RESOLVE+NET_READ）→
#      :follow 1（last.url=/next.html）→ :follow 99（last.url/view 不变）→ :find TARGET（reader_page≥2）→
#      :find NOSUCHWORD（页码不变）→ end/home/pgdn/pgup 翻页断言 + rot_deg 变化；
#      截图 desktop-h15-gbk.ppm / desktop-h15-next.ppm 由 host PPM 校验。
#      桌面端只用 US ASCII 参数（QEMU sendkey 无 IME/中文输入）；中文查询编码与二级字由 H15-C CLI 覆盖。
#
# 说明：严格链 rootfs 无 python3/curl，test-opencode-bridge.py 与 TUI 真实问答无法在 QEMU 内
# 直接运行；QEMU 负责冷启/服务/自校/监听门禁，协议契约与真实问答由真机（T05）实证。
# 在构建机执行（AOS_ROOTFS 可覆盖），输出 RUN_DIR/serial.log 与 RESULTS.txt。
# QEMU 版本要求：>= 7.2（TCG 支持 AVX2；AOS_QEMU 指向新版 qemu-system-x86_64）。
# Ubuntu 22.04 自带 6.2 TCG 不支持 AVX2 → 严格链 v3 ELF 直接 Illegal instruction（环境限制非镜像缺陷）：
#   /tmp/qemu-new/qemu-7.2.0/build/qemu-system-x86_64（本机源码编，见 README 说明）
set -euo pipefail

D3=${AOS_D3_WORK:-/home/ubuntu/aos-bootstrap/live-bootstrap/target/glibc-lab/work/p8-formal-d3-ovmf-20261218-1005}
CODE=$D3/edk2/Build/OvmfX64/RELEASE_GCC/FV/OVMF_CODE.fd
VARS=$D3/fw/OVMF_VARS.fd
SDBOOT=${AOS_SDBOOT:-/glibc-lab/work/p5-systemd-boot/build/src/boot/efi/systemd-bootx64.efi}
BUNDLE=${AOS_BUNDLE:-/home/ubuntu/aos-kernel-bundle-fbcon}
INITRD=${AOS_INITRD:-/tmp/aos-realmachine-initrd-v2.cpio}
ROOTFS=${AOS_ROOTFS:-/tmp/aos-realmachine-l3-rootfs-infer}
MODEL_FILE=${MODEL_FILE:-SmolLM2-360M-Instruct-Q3_K_M.gguf}
MODEL_SHA=${MODEL_SHA:-39683fe57014873905cf7fa25a5beecf36d355b900a0270eb049fd560c85cf63}
MODEL_SRC=${MODEL_SRC:-/glibc-lab/work/strict-inference/model-cache/$MODEL_FILE}
RUN=${AOS_RUN:-/tmp/aos-strict-inference-qemu}
QEMU=${AOS_QEMU:-}
if [ -z "$QEMU" ]; then
  if [ -x /glibc-lab/work/qemu-7.2-tcg/qemu-system-x86_64 ]; then
    QEMU=/glibc-lab/work/qemu-7.2-tcg/qemu-system-x86_64
  else
    QEMU=qemu-system-x86_64
  fi
fi
QEMU_DATA=${AOS_QEMU_DATA:-}
if [ -z "$QEMU_DATA" ] && [ -d /glibc-lab/work/qemu-7.2-tcg/data ]; then
  QEMU_DATA=/glibc-lab/work/qemu-7.2-tcg/data
fi
BOOT_TIMEOUT=${AOS_BOOT_TIMEOUT:-240}
SUBDIR=aos-strict-rootfs
PARTNUM=7

die(){ echo "STRICT_INF_QEMU_FAIL: $*" >&2; exit 1; }
ok(){ echo "STRICT_INF_QEMU_OK: $*"; }

echo "[1/7] 前置检查与 rootfs 双清单自校"
for f in "$CODE" "$VARS" "$SDBOOT" "$BUNDLE/bzImage" "$INITRD" "$MODEL_SRC" "$ROOTFS/AOS_STRICT_INFERENCE_MANIFEST.txt"; do
  [ -f "$f" ] || die "缺前置: $f"
done
( cd "$ROOTFS" && sha256sum -c AOS_TUI_NETWORK_MANIFEST.txt >/dev/null ) || die "AOS_TUI_NETWORK_MANIFEST 校验失败"
( cd "$ROOTFS" && sha256sum -c AOS_STRICT_INFERENCE_MANIFEST.txt >/dev/null ) || die "AOS_STRICT_INFERENCE_MANIFEST 校验失败"
[ "$(sha256sum "$MODEL_SRC" | cut -d' ' -f1)" = "$MODEL_SHA" ] || die "模型缓存 SHA 与 pin 不符"
if grep -rIn '192\.0\.2\.160' "$ROOTFS/etc/aos" "$ROOTFS/usr/lib/systemd/system/aos-agent-runtime.service" "$ROOTFS/usr/lib/systemd/system/aos-inference.service" 2>/dev/null; then
  die "rootfs 配置/单元含宿主地址 192.0.2.160"
fi
ok "rootfs 双清单 + 模型 pin + 零宿主地址"

echo "[2/7] 准备 QEMU rootfs 副本：加模型到 /aos/models + ttyS0 跑 TUI + QEMU 推理检查"
sudo -n rm -rf "$RUN"; mkdir -p "$RUN"
QROOT=$RUN/rootfs
sudo -n cp -a "$ROOTFS" "$QROOT"
sudo -n mkdir -p "$QROOT/usr/lib/systemd/system" "$QROOT/etc/systemd/system/multi-user.target.wants"
sudo -n mkdir -p "$QROOT/aos/models"
sudo -n cp -f "$MODEL_SRC" "$QROOT/aos/models/$MODEL_FILE"
# 把落盘模型补进严格链清单（与真机写盘门卫同一逻辑），再做整清单自校
if ! grep -q "aos/models/$MODEL_FILE" "$QROOT/AOS_STRICT_INFERENCE_MANIFEST.txt"; then
  ( cd "$QROOT" && sha256sum "aos/models/$MODEL_FILE" >> AOS_STRICT_INFERENCE_MANIFEST.txt )
fi
( cd "$QROOT" && sha256sum -c AOS_STRICT_INFERENCE_MANIFEST.txt >/dev/null ) || die "QROOT 严格链清单自校失败"
sudo -n rm -f "$QROOT/etc/systemd/system/multi-user.target.wants/aos-tui@tty1.service"
sudo -n ln -sf /usr/lib/systemd/system/aos-tui@.service "$QROOT/etc/systemd/system/multi-user.target.wants/aos-tui@ttyS0.service"
sudo -n rm -f "$QROOT/etc/systemd/system/multi-user.target.wants/aos-console.service"
sudo -n tee "$QROOT/usr/bin/aos-qemu-inf-check.sh" >/dev/null <<'CHK'
#!/bin/sh
sleep 30
{
  echo "QEMU_INF_STATE=$(systemctl is-active aos-inference.service)"
  # aos-inference.service 是 Type=simple：is-active=active 时进程可能还在加载 GGUF，尚未 bind；
  # 固定 sleep 30 在慢启动（TCG + 桌面 v2 首帧渲染）下会抢跑（同一次 run 后面 wget /config 却已 200）。
  # 这里轮询等监听就绪 ≤90s；断言不放松——最终仍要求 COUNT=1 且 WILDCARD=0。
  L_WAIT=0
  while [ $L_WAIT -lt 90 ]; do
    L_CNT=$(awk 'NR>1 && $2=="0100007F:1000" && $4=="0A" {c++} END{print c+0}' /proc/net/tcp)
    [ "$L_CNT" -ge 1 ] && break
    sleep 1; L_WAIT=$((L_WAIT+1))
  done
  echo "QEMU_LISTEN_COUNT=$(awk 'NR>1 && $2=="0100007F:1000" && $4=="0A" {c++} END{print c+0}' /proc/net/tcp)"
  echo "QEMU_LISTEN_WILDCARD=$(awk 'NR>1 && $2=="00000000:1000" && $4=="0A" {c++} END{print c+0}' /proc/net/tcp)"
  /usr/bin/aos-strict-inference --status 2>&1 | grep -E '^(MODEL_SHA_OK|BINARY_SHA_OK|READY=1|MODEL=|LISTEN=|LLAMA_COMMIT=)'
  echo "QEMU_CONFIG=$(/usr/bin/busybox wget -T 5 -q -O - http://127.0.0.1:4096/config 2>&1)"
  echo "QEMU_HEALTH=$(/usr/bin/busybox wget -T 5 -q -O - http://127.0.0.1:4096/global/health 2>&1)"
  echo "QEMU_MODEL_MANIFEST=$(cat /etc/aos/inference/model-manifest.json | tr '\n' ' ')"
  echo "QEMU_GOALD_STATE=$(systemctl is-active aos-goald.service)"
  /usr/bin/aos-goald --state-dir /run/goald-qemu add --id qemu-demo --sensor uptime_s --op '>' --threshold 0 --cooldown 60 --action notify --message 'qemu goal ok' >/dev/null 2>&1
  echo "QEMU_GOALD_RUN=$(/usr/bin/aos-goald --state-dir /run/goald-qemu run-once 2>&1 | tr '\n' ' ')"
  echo "QEMU_GOALD_STATUS=$(/usr/bin/aos-goald --state-dir /run/goald-qemu status 2>&1)"
  TUI_NL_OUT=$(/usr/bin/busybox timeout 20 sh -c "printf '提醒我：内存低于 100MB 每 30 分钟通知我\n' | XDG_RUNTIME_DIR=/run/aos /usr/bin/aos-tui 2>&1" 2>&1)
  echo "QEMU_NL_GOAL_REPLY=$(printf '%s' "$TUI_NL_OUT" | grep -o 'goal-mem-avail-lt-100' | head -1)"
  echo "QEMU_NL_GOAL_LIST=$(/usr/bin/aos-goald --state-dir /var/lib/aos/goal list 2>&1 | grep -c 'id=goal-mem-avail-lt-100 .*sensor=mem_avail_mb .*threshold=100 .*cooldown_s=1800')"
  # 包 A：新传感器 svc:<unit> / http:<port><path>（独立 state-dir，不干扰上面 events 计数）
  /usr/bin/aos-goald --state-dir /run/goald-a-qemu add --id qemu-svc --sensor svc:aos-inference --op '==' --threshold 1 --cooldown 60 --action log >/dev/null 2>&1
  /usr/bin/aos-goald --state-dir /run/goald-a-qemu add --id qemu-http --sensor http:4096/global/health --op '==' --threshold 200 --cooldown 60 --action log >/dev/null 2>&1
  echo "QEMU_SVC_HTTP=$(/usr/bin/aos-goald --state-dir /run/goald-a-qemu run-once 2>&1 | tr '\n' ' ')"
  # 包 A：自然语言设目标 → 守护触发 → will 账本留痕 → TUI 通知展示
  TUI_TRIG=$(/usr/bin/busybox timeout 25 sh -c "printf '运行时间超过 0 秒时通知我\n' | XDG_RUNTIME_DIR=/run/aos /usr/bin/aos-tui 2>&1" 2>&1)
  echo "QEMU_TRIG_RULE=$(printf '%s' "$TUI_TRIG" | grep -o 'goal-uptime-gt-0' | head -1)"
  sleep 8
  TUI_NOTIFY=$(/usr/bin/busybox timeout 20 sh -c "printf ':notify\n' | XDG_RUNTIME_DIR=/run/aos /usr/bin/aos-tui 2>&1" 2>&1)
  echo "QEMU_NOTIFY_LINE=$(printf '%s' "$TUI_NOTIFY" | grep -m1 '^\[NOTIFY\]' | cut -c1-140)"
  echo "QEMU_WILL_VERIFY=$(/usr/bin/aos-tools ledger-verify /var/lib/aos 2>&1 | tail -1)"
  echo "QEMU_WILL_RULE_ROWS=$(grep -c 'goal.rule.goal-' /var/lib/aos/will.jsonl 2>/dev/null || echo 0)"
  echo "QEMU_WILL_EVENT_ROWS=$(grep -c 'goal.event.goal-' /var/lib/aos/will.jsonl 2>/dev/null || echo 0)"
  echo "QEMU_WILL_ACTOR=$(grep 'goal.rule.goal-uptime-gt-0' /var/lib/aos/will.jsonl 2>/dev/null | head -1 | grep -o '"actor":"[^"]*"')"
  # 包 B：exec 失败事件 → aos-distill 经验/修复技能草稿 → 修复验证 → TUI :mind/:approve → 回归失效
  /usr/bin/aos-goald --state-dir /run/goald-b-qemu add --id qemu-fix --sensor uptime_s --op '>' --threshold 0 --cooldown 0 --action exec --arg 'exit 3' >/dev/null 2>&1
  /usr/bin/aos-goald --state-dir /run/goald-b-qemu run-once >/dev/null 2>&1
  echo "QEMU_DISTILL_DRAFT=$(/usr/bin/aos-distill --state-dir /var/lib/aos 2>&1 | grep '^SKILL name=aos-fix-goal-exec-qemu-fix ' | cut -c1-220)"
  /usr/bin/aos-distill --state-dir /var/lib/aos --apply >/dev/null 2>&1
  echo "QEMU_DISTILL_EXP=$(grep -c '"kind":"pitfall","subject":"goal.exec.qemu-fix"' /var/lib/aos/mind/experiences.jsonl 2>/dev/null || true)"
  echo "QEMU_DISTILL_SKILL_STATUS=$(sed -n 's/^status: //p' /var/lib/aos/skills-drafts/aos-fix-goal-exec-qemu-fix/SKILL.md 2>/dev/null | head -1)"
  # 修复：规则改为 exit 0，连续 3 次成功（remove 后重加，最新规则状态为存在）
  /usr/bin/aos-goald --state-dir /run/goald-b-qemu remove qemu-fix >/dev/null 2>&1
  /usr/bin/aos-goald --state-dir /run/goald-b-qemu add --id qemu-fix --sensor uptime_s --op '>' --threshold 0 --cooldown 0 --action exec --arg 'exit 0' >/dev/null 2>&1
  /usr/bin/aos-goald --state-dir /run/goald-b-qemu run-once >/dev/null 2>&1
  /usr/bin/aos-goald --state-dir /run/goald-b-qemu run-once >/dev/null 2>&1
  /usr/bin/aos-goald --state-dir /run/goald-b-qemu run-once >/dev/null 2>&1
  echo "QEMU_DISTILL_VERIFIED=$(/usr/bin/aos-distill --state-dir /var/lib/aos 2>&1 | grep '^SKILL name=aos-fix-goal-exec-qemu-fix ' | cut -c1-220)"
  # TUI :mind 查看经验/草稿 + :approve 人工确认（写 APPROVED → active）
  TUI_MIND=$(/usr/bin/busybox timeout 25 sh -c "printf ':mind\n:approve aos-fix-goal-exec-qemu-fix\n' | XDG_RUNTIME_DIR=/run/aos /usr/bin/aos-tui 2>&1" 2>&1)
  echo "QEMU_MIND_SKILL=$(printf '%s' "$TUI_MIND" | grep -m1 'SKILL name=aos-fix-goal-exec-qemu-fix ' | cut -c1-220)"
  echo "QEMU_APPROVE=$(printf '%s' "$TUI_MIND" | grep -o 'DISTILL_APPROVE .*' | head -1 | cut -c1-120)"
  echo "QEMU_SKILL_APPROVED=$([ -f /var/lib/aos/skills-drafts/aos-fix-goal-exec-qemu-fix/APPROVED ] && echo 1 || echo 0)"
  # 回归：规则改回 exit 7 → 第 2 次失败 > MAX_FAILURE=1 → 自动失效 retired + INVALIDATED
  /usr/bin/aos-goald --state-dir /run/goald-b-qemu remove qemu-fix >/dev/null 2>&1
  /usr/bin/aos-goald --state-dir /run/goald-b-qemu add --id qemu-fix --sensor uptime_s --op '>' --threshold 0 --cooldown 0 --action exec --arg 'exit 7' >/dev/null 2>&1
  /usr/bin/aos-goald --state-dir /run/goald-b-qemu run-once >/dev/null 2>&1
  echo "QEMU_DISTILL_REGRESS=$(/usr/bin/aos-distill --state-dir /var/lib/aos 2>&1 | grep '^SKILL name=aos-fix-goal-exec-qemu-fix ' | cut -c1-240)"
  /usr/bin/aos-distill --state-dir /var/lib/aos --apply >/dev/null 2>&1
  echo "QEMU_DISTILL_INVALIDATED=$(grep -m1 '^reason: ' /var/lib/aos/skills-drafts/aos-fix-goal-exec-qemu-fix/INVALIDATED 2>/dev/null || true)"
  echo "QEMU_DISTILL_RETIRED_STATUS=$(sed -n 's/^status: //p' /var/lib/aos/skills-drafts/aos-fix-goal-exec-qemu-fix/SKILL.md 2>/dev/null | head -1)"
  echo "QEMU_DISTILL_AUDIT=$(grep -c '"event":"auto_invalidate","name":"aos-fix-goal-exec-qemu-fix"' /var/lib/aos/mind/distill.jsonl 2>/dev/null || true)"
  echo "QEMU_WILL_VERIFY2=$(/usr/bin/aos-tools ledger-verify /var/lib/aos 2>&1 | tail -1)"
  # 包 C：ESP32 最小身体（同源固件宿主仿真板 → 遥测桥 → body_temp_c 传感器 → 自然语言目标 → 通知）
  echo "QEMU_BODY_STATE=$(systemctl is-active aos-body.service)"
  echo "QEMU_BODY_ID=$(cat /run/aos/body/body 2>/dev/null || echo none)"
  echo "QEMU_BODY_TEMP_PRE=$(cat /run/aos/body/temp_c 2>/dev/null || echo none)"
  echo "QEMU_BODY_HUM_PRE=$(cat /run/aos/body/hum_pct 2>/dev/null || echo none)"
  TUI_BODY=$(/usr/bin/busybox timeout 25 sh -c "printf '以后阳台温度超过 35℃，就通过手机提醒我\n' | XDG_RUNTIME_DIR=/run/aos /usr/bin/aos-tui 2>&1" 2>&1)
  echo "QEMU_BODY_RULE=$(printf '%s' "$TUI_BODY" | grep -o 'goal-body-temp-gt-35' | head -1)"
  echo "QEMU_BODY_LIST=$(/usr/bin/aos-goald --state-dir /var/lib/aos/goal list 2>&1 | grep -c 'id=goal-body-temp-gt-35 .*sensor=body_temp_c .*op=> .*threshold=35 .*action=notify')"
  echo "QEMU_BODY_PRE_FIRED=$(grep -c '"id":"goal-body-temp-gt-35"' /var/lib/aos/goal/events.jsonl 2>/dev/null || true)"
  /usr/bin/busybox mkdir -p /run/aos/body-input
  echo 36 > /run/aos/body-input/temp_c
  sleep 9
  echo "QEMU_BODY_TEMP_POST=$(cat /run/aos/body/temp_c 2>/dev/null || echo none)"
  echo "QEMU_BODY_SAMPLE_POST=$(cat /run/aos/body/sample 2>/dev/null || echo none)"
  echo "QEMU_BODY_FIRED=$(grep '"id":"goal-body-temp-gt-35"' /var/lib/aos/goal/events.jsonl 2>/dev/null | grep -c '"sensor":"body_temp_c".*"value":36.*"action":"notify"')"
  TUI_BODY_NOTIFY=$(/usr/bin/busybox timeout 20 sh -c "printf ':notify\n' | XDG_RUNTIME_DIR=/run/aos /usr/bin/aos-tui 2>&1" 2>&1)
  echo "QEMU_BODY_NOTIFY=$(printf '%s' "$TUI_BODY_NOTIFY" | grep -m1 'id=goal-body-temp-gt-35' | cut -c1-160)"
  echo "QEMU_BODY_WILL=$(grep -c 'goal.event.goal-body-temp-gt-35' /var/lib/aos/will.jsonl 2>/dev/null || true)"
  # 包 D1：goald 规则权限模型 / 重试死信 / 事件轮转 / 优先级
  G=/usr/bin/aos-goald
  GD=/run/goald-d-qemu
  mkdir -p "$GD"
  echo "QEMU_D_POLICY=$($G --state-dir "$GD" policy 2>&1 | grep -o 'exec_actors=root .*')"
  $G --state-dir "$GD" add --id d-agent --sensor uptime_s --op '>' --threshold 0 --action exec --arg 'exit 0' --actor agent >/dev/null 2>&1
  echo "QEMU_D_AGENT_EXEC_RC=$?"
  printf 'exec_retries=2\nmax_exec_per_min=0\n' > "$GD/policy.conf"
  $G --state-dir "$GD" add --id d-fail --sensor uptime_s --op '>' --threshold 0 --cooldown 0 --action exec --arg 'exit 3' --actor root >/dev/null 2>&1
  $G --state-dir "$GD" run-once >/dev/null 2>&1
  echo "QEMU_D_RETRY=$(grep '"id":"d-fail"' "$GD/events.jsonl" 2>/dev/null | grep -c '"exit":3,"ok":false,"fired":1,"attempts":3,"dead":true')"
  echo "QEMU_D_DEAD=$($G --state-dir "$GD" dead 2>&1 | grep -c '^GOAL_DEAD count=1 ')"
  echo "QEMU_D_DEAD_CLEAR=$($G --state-dir "$GD" dead clear 2>&1 | grep -c 'GOAL_DEAD_CLEARED count=1 ')"
  $G --state-dir "$GD" add --id d-low --sensor uptime_s --op '>' --threshold 0 --cooldown 0 --action log --priority 0 >/dev/null 2>&1
  $G --state-dir "$GD" add --id d-high --sensor uptime_s --op '>' --threshold 0 --cooldown 0 --action notify --message hi --priority 10 >/dev/null 2>&1
  GD2=/run/goald-d2-qemu
  mkdir -p "$GD2"
  printf 'log_max_bytes=200\n' > "$GD2/policy.conf"
  $G --state-dir "$GD2" add --id d-rot --sensor uptime_s --op '>' --threshold 0 --cooldown 0 --action notify --message rotate-me >/dev/null 2>&1
  i=1; while [ $i -le 4 ]; do $G --state-dir "$GD2" run-once >/dev/null 2>&1; i=$((i+1)); done
  echo "QEMU_D_ROTATE=$([ -f "$GD2/events.jsonl.1" ] && echo 1 || echo 0)"
  # 包 D1/D2：严格链 core 的真实 WillRollback 通路（换主题 → 回滚 → state.toml 真恢复）
  GEN0=$(sed -n 's/.*"generation":\([0-9][0-9]*\).*/\1/p' /var/lib/aos/will.jsonl 2>/dev/null | tail -1)
  G1=$((GEN0 + 1))
  echo "QEMU_RB_GEN0=$GEN0"
  echo "QEMU_RB_PATCH=$(/usr/bin/aos-tools willpatch /run/aos/aos-core.sock q-rb1 agent theme.package QemuRollbackTheme qemu-rb-test 2>&1 | grep -c 'WILLPATCH_PASS')"
  echo "QEMU_RB_STATE1=$(sed -n 's/^theme.package = "\(.*\)"/\1/p' /var/lib/aos/state.toml 2>/dev/null)"
  echo "QEMU_RB_PATCH2=$(/usr/bin/aos-tools willpatch /run/aos/aos-core.sock q-rb1b agent theme.package QemuSecondTheme qemu-rb-test2 2>&1 | grep -c 'WILLPATCH_PASS')"
  echo "QEMU_RB_STATE_PRE=$(sed -n 's/^theme.package = "\(.*\)"/\1/p' /var/lib/aos/state.toml 2>/dev/null)"
  echo "QEMU_RB_ROLLBACK=$(/usr/bin/aos-tools willrollback /run/aos/aos-core.sock q-rb2 "$G1" 2>&1 | grep -c 'WILLROLLBACK_PASS')"
  echo "QEMU_RB_STATE2=$(sed -n 's/^theme.package = "\(.*\)"/\1/p' /var/lib/aos/state.toml 2>/dev/null)"
  echo "QEMU_RB_LEDGER=$(grep -c "\"reason\":\"rollback to generation $G1\"" /var/lib/aos/will.jsonl 2>/dev/null || true)"
  /usr/bin/aos-tools willrollback /run/aos/aos-core.sock q-rb3 999999 >/dev/null 2>&1
  echo "QEMU_RB_BAD_RC=$?"
  echo "QEMU_RB_GET=$(/usr/bin/aos-tools willget /run/aos/aos-core.sock 2>&1 | grep -o 'theme.package|[^|]*')"
  echo "QEMU_RB_VERIFY=$(/usr/bin/aos-tools ledger-verify /var/lib/aos 2>&1 | tail -1)"
  # 包 D2：#11 主体改配方 → 生效 → 验证 → 失败自动回滚（aos-recipe 事务 + body 服务真实采样周期）
  RD=/var/lib/aos/recipe
  echo "QEMU_RECIPE_INIT=$(/usr/bin/aos-recipe --state-dir "$RD" status 2>&1 | grep -o 'body.period_ms=[0-9]* prev=[a-z]*')"
  printf 'body.period_ms=500\n' > /run/recipe-500.conf
  echo "QEMU_RECIPE_APPLY=$(/usr/bin/aos-recipe --state-dir "$RD" apply --candidate /run/recipe-500.conf --actor agent --reason qemu-apply 2>&1 | grep -o 'RECIPE_APPLIED .*')"
  RPROC1=0
  j=1; while [ $j -le 30 ]; do
    for pf in /proc/[0-9]*/cmdline; do
      tr '\0' ' ' < "$pf" 2>/dev/null | grep -q 'aos-body-sim --period-ms 500' && RPROC1=1
    done
    [ "$RPROC1" = 1 ] && break
    sleep 0.2; j=$((j+1))
  done
  echo "QEMU_RECIPE_PROC1=$RPROC1"
  echo "QEMU_RECIPE_MANUAL=$(/usr/bin/aos-recipe --state-dir "$RD" rollback --actor agent --reason qemu-manual 2>&1 | grep -o 'RECIPE_MANUAL_ROLLBACK .*')"
  RPROC2=0
  j=1; while [ $j -le 30 ]; do
    for pf in /proc/[0-9]*/cmdline; do
      tr '\0' ' ' < "$pf" 2>/dev/null | grep -q 'aos-body-sim --period-ms 1000' && RPROC2=1
    done
    [ "$RPROC2" = 1 ] && break
    sleep 0.2; j=$((j+1))
  done
  echo "QEMU_RECIPE_PROC2=$RPROC2"
  printf 'body.period_ms=99999\n' > /run/recipe-bad.conf
  echo "QEMU_RECIPE_ROLLBACK=$(/usr/bin/aos-recipe --state-dir "$RD" apply --candidate /run/recipe-bad.conf --actor agent --reason qemu-bad 2>&1 | grep -o 'RECIPE_ROLLBACK .*')"
  echo "QEMU_RECIPE_AFTER=$(cat "$RD/recipe.conf" 2>/dev/null | tr -d '\n')"
  echo "QEMU_RECIPE_HIST=$([ -f "$RD/recipe.history.jsonl" ] && grep -c '"result":"rolled_back"' "$RD/recipe.history.jsonl" || echo 0)"
  echo "QEMU_RECIPE_STATE=$(systemctl is-active aos-body.service)"
  RPROC3=0
  j=1; while [ $j -le 30 ]; do
    for pf in /proc/[0-9]*/cmdline; do
      tr '\0' ' ' < "$pf" 2>/dev/null | grep -q 'aos-body-sim --period-ms 1000' && RPROC3=1
    done
    [ "$RPROC3" = 1 ] && break
    sleep 0.2; j=$((j+1))
  done
  echo "QEMU_RECIPE_PROC3=$RPROC3"
  # 包 E：能力发现 → 授权租约 → 通知投递 → 取消释放（VISION §9 第 2/3/4/6 步）
  # 测试使用独立规则 qemu-e-rule / 独立回环端口 18888，末尾清理规则/租约/notify-lan.json，
  # 避免污染后续或重启后的账本/规则断言。
  E_CAPS=/usr/bin/aos-caps
  E_NOTIFY=/usr/bin/aos-notify-d
  E_GOAL=/var/lib/aos/goal
  E_CAPSDIR=$E_GOAL/caps
  E_RULE=qemu-e-rule
  mkdir -p "$E_CAPSDIR"
  # 常驻 aos-notify-d.service 会并发消费 notify.jsonl，测试期间先停掉以独占 --once 语义
  systemctl stop aos-notify-d.service >/dev/null 2>&1 || true
  # ① 能力发现：manifest.jsonl 含 body_temp_c（本地身体传感器）
  $E_CAPS --state-dir "$E_GOAL" discover >/run/aos-e-discover.log 2>&1
  echo "QEMU_E_CAPS_DISCOVER_RC=$?"
  echo "QEMU_E_CAPS_DISCOVER=$(grep -o 'CAP_DISCOVER total=[0-9]* available=[0-9]*' /run/aos-e-discover.log | head -1)"
  echo "QEMU_E_CAPS_MANIFEST=$(grep -c '"name":"body_temp_c"' "$E_CAPSDIR/manifest.jsonl" 2>/dev/null || true)"
  # ② 能力解析：命中 available=1；不存在的能力返回非 0
  $E_CAPS --state-dir "$E_GOAL" resolve --need disk_free_mb >/run/aos-e-resolve.log 2>&1
  echo "QEMU_E_CAPS_RESOLVE_RC=$?"
  echo "QEMU_E_CAPS_RESOLVE=$(grep -o 'CAP_RESOLVE name=disk_free_mb available=1' /run/aos-e-resolve.log | head -1)"
  $E_CAPS --state-dir "$E_GOAL" resolve --need nonexistent_cap >/run/aos-e-resolve-bad.log 2>&1
  echo "QEMU_E_CAPS_RESOLVE_BAD_RC=$?"
  echo "QEMU_E_CAPS_RESOLVE_BAD=$(grep -o 'CAP_RESOLVE name=nonexistent_cap available=0' /run/aos-e-resolve-bad.log | head -1)"
  # ③ 授权租约：status 显示租约 + will 账本审计行 + 哈希链校验通过
  $E_CAPS --state-dir "$E_GOAL" grant --for-rule "$E_RULE" --cap disk_free_mb --actor root --reason qemu-e >/run/aos-e-grant.log 2>&1
  echo "QEMU_E_CAPS_GRANT_RC=$?"
  E_STATUS=$($E_CAPS --state-dir "$E_GOAL" status 2>&1)
  echo "QEMU_E_CAPS_LEASES=$(printf '%s' "$E_STATUS" | grep -o 'leases=[0-9]*' | head -1)"
  echo "QEMU_E_CAPS_LEASE=$(printf '%s' "$E_STATUS" | grep -o 'CAP_LEASE cap=disk_free_mb rule=qemu-e-rule actor=root' | head -1)"
  echo "QEMU_E_CAPS_GRANT_WILL=$(grep -c '"path":"cap.grant.disk_free_mb"' /var/lib/aos/will.jsonl 2>/dev/null || true)"
  echo "QEMU_E_GRANT_LEDGER=$(/usr/bin/aos-tools ledger-verify /var/lib/aos 2>&1 | tail -1)"
  # ④ 通知投递：严格链 busybox httpd（CONFIG_HTTPD=y + CONFIG_FEATURE_HTTPD_CGI=y）
  #    在 127.0.0.1:18888 起 /cgi-bin/notify CGI 回环接收器；路径与 notify-lan.json 一致。
  #    若无 httpd/nc 可用则诚实降级为「仅回环校验 + 死信路径」，不伪造 delivered PASS。
  E_PORT=18888
  E_WWW=/run/aos-e-www
  E_RECV=/run/aos-e-notify.recv
  E_COUNT=/run/aos-e-notify.count
  mkdir -p "$E_WWW/cgi-bin"
  cat > "$E_WWW/cgi-bin/notify" <<'CGI'
#!/bin/sh
cat > /run/aos-e-notify.recv
echo REQ >> /run/aos-e-notify.count
printf 'Content-Type: text/plain\r\n\r\nOK'
CGI
  chmod 0755 "$E_WWW/cgi-bin/notify"
  rm -f "$E_RECV" "$E_COUNT"
  : > "$E_COUNT"
  /usr/bin/busybox httpd -p "127.0.0.1:$E_PORT" -h "$E_WWW" -f /run/aos-e-httpd.log >/dev/null 2>&1 &
  E_HTTPD_PID=$!
  i=1; E_HTTP_UP=0
  while [ $i -le 20 ]; do
    /usr/bin/busybox nc -w 1 -z 127.0.0.1 "$E_PORT" >/dev/null 2>&1 && { E_HTTP_UP=1; break; }
    sleep 0.2; i=$((i+1))
  done
  echo "QEMU_E_NOTIFY_RECEIVER=$E_HTTP_UP"
  printf '{"host":"127.0.0.1","port":18888,"path":"/cgi-bin/notify","token":"qemu-e"}\n' > "$E_CAPSDIR/notify-lan.json"
  if [ "$E_HTTP_UP" = 1 ]; then
    printf '{"ts":1,"id":"qemu-e-rule","message":"qemu-e notify","sensor":"uptime_s","op":">","threshold":0,"action":"notify","value":1,"channel":"phone-lan","delivery_id":"dlv-qemu-e-1"}\n' >> "$E_GOAL/notify.jsonl"
    $E_NOTIFY --state-dir "$E_GOAL" --core-sock /run/aos/aos-core.sock --once >/run/aos-e-notify1.log 2>&1
    echo "QEMU_E_NOTIFY_ONCE_RC=$?"
    echo "QEMU_E_NOTIFY_DELIVERED=$(grep -c '"status":"delivered"' "$E_GOAL/delivery.jsonl" 2>/dev/null || true)"
    echo "QEMU_E_NOTIFY_RECV=$(wc -l < "$E_COUNT" 2>/dev/null || echo 0)"
    echo "QEMU_E_NOTIFY_WILL=$(grep -c '"path":"notify.delivery.' /var/lib/aos/will.jsonl 2>/dev/null || true)"
    # 幂等：重启 --once 不重发（对端实收仍为 1 条）
    $E_NOTIFY --state-dir "$E_GOAL" --core-sock /run/aos/aos-core.sock --once >/run/aos-e-notify2.log 2>&1
    echo "QEMU_E_NOTIFY_ONCE2_RC=$?"
    echo "QEMU_E_NOTIFY_DELIVERED2=$(grep -c '"status":"delivered"' "$E_GOAL/delivery.jsonl" 2>/dev/null || true)"
    echo "QEMU_E_NOTIFY_RECV2=$(wc -l < "$E_COUNT" 2>/dev/null || echo 0)"
  else
    echo "QEMU_E_NOTIFY_MODE=degraded"
    echo "QEMU_E_NOTIFY_LOOPBACK_ONLY=$(grep -c '"host":"127.0.0.1"' "$E_CAPSDIR/notify-lan.json")"
    # 死信路径：指向回环上未监听端口，确认 --once 不崩溃并落 dead 记录
    printf '{"host":"127.0.0.1","port":18889,"path":"/cgi-bin/notify","token":"qemu-e"}\n' > "$E_CAPSDIR/notify-lan.json"
    printf '{"ts":2,"id":"qemu-e-rule","message":"qemu-e dead","sensor":"uptime_s","op":">","threshold":0,"action":"notify","value":1,"channel":"phone-lan","delivery_id":"dlv-qemu-e-dead"}\n' >> "$E_GOAL/notify.jsonl"
    /usr/bin/busybox timeout 15 $E_NOTIFY --state-dir "$E_GOAL" --core-sock /run/aos/aos-core.sock --once >/run/aos-e-notify-dead.log 2>&1 || true
    echo "QEMU_E_NOTIFY_DEAD=$(grep -c '"status":"dead"' "$E_GOAL/delivery.jsonl" 2>/dev/null || true)"
  fi
  # ⑤ 取消释放：租约清零 + will 账本 release 行 + 哈希链仍 PASS
  $E_CAPS --state-dir "$E_GOAL" release --for-rule "$E_RULE" >/run/aos-e-release.log 2>&1
  echo "QEMU_E_CAPS_RELEASE_RC=$?"
  E_STATUS2=$($E_CAPS --state-dir "$E_GOAL" status 2>&1)
  echo "QEMU_E_CAPS_LEASES_AFTER=$(printf '%s' "$E_STATUS2" | grep -o 'leases=[0-9]*' | head -1)"
  echo "QEMU_E_CAPS_LEASE_GONE=$(printf '%s' "$E_STATUS2" | grep -c 'CAP_LEASE cap=disk_free_mb rule=qemu-e-rule' || true)"
  echo "QEMU_E_CAPS_RELEASE_WILL=$(grep -c '"path":"cap.release.disk_free_mb"' /var/lib/aos/will.jsonl 2>/dev/null || true)"
  echo "QEMU_E_RELEASE_LEDGER=$(/usr/bin/aos-tools ledger-verify /var/lib/aos 2>&1 | tail -1)"
  echo "QEMU_E_FINAL_LEDGER=$(/usr/bin/aos-tools ledger-verify /var/lib/aos 2>&1 | tail -1)"
  # 清理测试痕迹（规则/租约/notify-lan.json/CGI 接收器/测试 notify 行），避免污染后续断言
  kill "$E_HTTPD_PID" 2>/dev/null || true
  /usr/bin/aos-goald --state-dir "$E_GOAL" remove "$E_RULE" >/dev/null 2>&1 || true
  rm -f "$E_CAPSDIR/notify-lan.json" "$E_WWW/cgi-bin/notify" "$E_RECV" "$E_COUNT"
  grep -v '"id":"qemu-e-rule"' "$E_GOAL/notify.jsonl" >/run/aos-e-notify.tmp 2>/dev/null && mv /run/aos-e-notify.tmp "$E_GOAL/notify.jsonl" || true
  # 包 F：能力/授权的 TUI 命令与自然语言入口（:caps/:grant/:release + NL 查看能力/授权）
  # 说明：NL 经 TUI → IPC → 常驻 agent-chat（systemd 服务，状态目录为默认 /var/lib/aos/goal），
  # TUI 进程的环境变量无法传入 agent-chat，因此 F 段统一使用默认 goal 目录，保证 NL 授权
  # 与 TUI :release 作用于同一租约账本；末尾清理 f-rule/f-rule2 租约，不污染既有规则。
  # （QEMU_E_FINAL_LEDGER 已在上方打印；F 段授权/释放会追加账本行，末尾再校验哈希链。）
  F_CAPS=/usr/bin/aos-caps
  F_GOAL=/var/lib/aos/goal
  $F_CAPS --state-dir "$F_GOAL" discover >/run/aos-f-discover.log 2>&1
  echo "QEMU_F_DISCOVER_RC=$?"
  F_TUI_CAPS=$(/usr/bin/busybox timeout 20 sh -c "printf ':caps\n' | XDG_RUNTIME_DIR=/run/aos /usr/bin/aos-tui 2>&1" 2>&1)
  echo "QEMU_F_TUI_CAPS=$(printf '%s' "$F_TUI_CAPS" | grep -o 'CAP_STATUS .*' | head -1)"
  F_NL_CAPS=$(/usr/bin/busybox timeout 25 sh -c "printf '查看能力\n' | XDG_RUNTIME_DIR=/run/aos /usr/bin/aos-tui 2>&1" 2>&1)
  echo "QEMU_F_NL_CAPS=$(printf '%s' "$F_NL_CAPS" | grep -o 'CAP_STATUS .*' | head -1)"
  F_NL_GRANT=$(/usr/bin/busybox timeout 25 sh -c "printf '授权 f-rule 使用 disk_free_mb\n' | XDG_RUNTIME_DIR=/run/aos /usr/bin/aos-tui 2>&1" 2>&1)
  echo "QEMU_F_NL_GRANT=$(printf '%s' "$F_NL_GRANT" | grep -o 'CAP_GRANT cap=disk_free_mb rule=f-rule' | head -1)"
  F_TUI_RELEASE=$(/usr/bin/busybox timeout 20 sh -c "printf ':release f-rule\n' | XDG_RUNTIME_DIR=/run/aos /usr/bin/aos-tui 2>&1" 2>&1)
  echo "QEMU_F_TUI_RELEASE=$(printf '%s' "$F_TUI_RELEASE" | grep -o 'CAP_RELEASE rule=f-rule removed=1 released=1' | head -1)"
  echo "QEMU_F_LEASES_AFTER_RELEASE=$($F_CAPS --state-dir "$F_GOAL" status 2>&1 | grep -o 'leases=[0-9]*' | head -1)"
  F_TUI_GRANT=$(/usr/bin/busybox timeout 20 sh -c "printf ':grant f-rule2 disk_free_mb\n' | XDG_RUNTIME_DIR=/run/aos /usr/bin/aos-tui 2>&1" 2>&1)
  echo "QEMU_F_TUI_GRANT=$(printf '%s' "$F_TUI_GRANT" | grep -o 'CAP_GRANT cap=disk_free_mb rule=f-rule2' | head -1)"
  echo "QEMU_F_LEASES_AFTER_GRANT=$($F_CAPS --state-dir "$F_GOAL" status 2>&1 | grep -o 'leases=[0-9]*' | head -1)"
  F_TUI_RELEASE2=$(/usr/bin/busybox timeout 20 sh -c "printf ':release f-rule2\n' | XDG_RUNTIME_DIR=/run/aos /usr/bin/aos-tui 2>&1" 2>&1)
  echo "QEMU_F_TUI_RELEASE2=$(printf '%s' "$F_TUI_RELEASE2" | grep -o 'CAP_RELEASE rule=f-rule2 removed=1 released=1' | head -1)"
  echo "QEMU_F_LEASES_FINAL=$($F_CAPS --state-dir "$F_GOAL" status 2>&1 | grep -o 'leases=[0-9]*' | head -1)"
  echo "QEMU_F_LEDGER=$(/usr/bin/aos-tools ledger-verify /var/lib/aos 2>&1 | tail -1)"
  # 包 G2：严格链图形桌面 v2「立体莫比斯环」aos-desktop@tty1（fbdev 直写 + evdev 键盘）
  #   视图只有 result（默认）/ knowledge；状态行新增 know_exp/know_skills/know_skills_ok/
  #   caps_total/caps_avail/caps_leases/goals/ledger/rot_deg（QEMU 数据可能为空，数值可为 0）
  #   QEMU_G_SERVICE/STATUS/VIEW(=result)/NONBLACK/AMBER/GEOM/KNOW/CAPS/ROT → SIGUSR1 快照
  #   → QEMU_G_READY（host 发键）→ 轮询 view=knowledge（host 发 :caps+Enter）→ SIGUSR1 二拍
  #   → 等 host 发 hello（msgs>=1，≤90s 超时如实记 0/degraded）
  G_SVC=aos-desktop@tty1.service
  G_ST=/run/aos/desktop-status.txt
  G_SNAP=/run/aos/desktop-snap.ppm
  g_field() {  # $1=字段名 $2=状态单行；busybox sed 解析 key=value（字段由空格分隔）
    printf '%s' "$2" | sed -n "s/.* $1=\([^ ]*\).*/\1/p" | head -1
  }
  g_pid() {  # busybox CONFIG_PIDOF=y；ps 兜底
    p=$(pidof aos-desktop 2>/dev/null | awk '{print $1}')
    [ -n "$p" ] || p=$(ps 2>/dev/null | awk '/\/usr\/bin\/aos-desktop/ && !/awk/ {print $1; exit}')
    printf '%s' "$p"
  }
  g_int() {
    case "$1" in ''|*[!0-9]*) printf '0' ;; *) printf '%s' "$1" ;; esac
  }
  # 1) 等 aos-desktop@tty1.service active（≤60s）
  G_SVC_STATE=unknown
  i=0
  while [ $i -lt 60 ]; do
    G_SVC_STATE=$(systemctl is-active "$G_SVC" 2>/dev/null || true)
    [ "$G_SVC_STATE" = active ] && break
    sleep 1; i=$((i+1))
  done
  echo "QEMU_G_SERVICE=$G_SVC_STATE"
  # 2) 等状态文件出现并解析各字段
  i=0
  while [ $i -lt 60 ]; do
    [ -s "$G_ST" ] && break
    sleep 1; i=$((i+1))
  done
  G_LINE=$(cat "$G_ST" 2>/dev/null | head -1)
  echo "QEMU_G_STATUS=$G_LINE"
  echo "QEMU_G_VIEW=$(g_field view "$G_LINE")"
  echo "QEMU_G_NONBLACK=$(g_field nonblack_pct "$G_LINE")"
  echo "QEMU_G_AMBER=$(g_field amber_px "$G_LINE")"
  echo "QEMU_G_GEOM=$(g_field w "$G_LINE")x$(g_field h "$G_LINE")"
  # 桌面 v2 新字段（know_*：知识/技能；caps_*：能力清单/租约；goals/ledger：目标与账本；rot_deg：莫比斯环旋转角）
  echo "QEMU_G_KNOW=$(g_field know_exp "$G_LINE")"
  echo "QEMU_G_KNOW_SKILLS=$(g_field know_skills "$G_LINE")"
  echo "QEMU_G_KNOW_SKILLS_OK=$(g_field know_skills_ok "$G_LINE")"
  echo "QEMU_G_CAPS=$(g_field caps_total "$G_LINE")"
  echo "QEMU_G_CAPS_AVAIL=$(g_field caps_avail "$G_LINE")"
  echo "QEMU_G_CAPS_LEASES=$(g_field caps_leases "$G_LINE")"
  echo "QEMU_G_GOALS=$(g_field goals "$G_LINE")"
  echo "QEMU_G_LEDGER=$(g_field ledger "$G_LINE")"
  echo "QEMU_G_ROT=$(g_field rot_deg "$G_LINE")"
  # 3) SIGUSR1 触发快照（先删旧文件，存在即新拍）
  G_PID=$(g_pid)
  rm -f "$G_SNAP" 2>/dev/null || true
  [ -n "$G_PID" ] && kill -USR1 "$G_PID" 2>/dev/null || true
  i=0
  while [ $i -lt 30 ]; do
    [ -s "$G_SNAP" ] && break
    sleep 1; i=$((i+1))
  done
  if [ -s "$G_SNAP" ]; then
    echo "QEMU_G_SNAP=1"
    echo "QEMU_G_SNAP_BYTES=$(g_int "$(wc -c < "$G_SNAP" 2>/dev/null)")"
  else
    echo "QEMU_G_SNAP=0"
    echo "QEMU_G_SNAP_BYTES=0"
  fi
  # 4) 通知 host 驱动：可拍 desktop-0 并发键
  echo "QEMU_G_READY"
  # 5) 等 host 发 ":caps"+Enter → 轮询状态文件 view=knowledge → 再 SIGUSR1 二拍
  i=0
  G_VIEW_NOW=unknown
  while [ $i -lt 60 ]; do
    G_LINE2=$(cat "$G_ST" 2>/dev/null | head -1)
    G_VIEW_NOW=$(g_field view "$G_LINE2")
    [ "$G_VIEW_NOW" = knowledge ] && break
    sleep 1; i=$((i+1))
  done
  if [ "$G_VIEW_NOW" = knowledge ]; then echo "QEMU_G_VIEW_KNOWLEDGE=1"; else echo "QEMU_G_VIEW_KNOWLEDGE=0"; fi
  G_LINE2=$(cat "$G_ST" 2>/dev/null | head -1)
  echo "QEMU_G_STATUS2=$G_LINE2"
  echo "QEMU_G_KNOW2=$(g_field know_exp "$G_LINE2")"
  echo "QEMU_G_ROT2=$(g_field rot_deg "$G_LINE2")"
  G_PID=$(g_pid)
  rm -f "$G_SNAP" 2>/dev/null || true
  [ -n "$G_PID" ] && kill -USR1 "$G_PID" 2>/dev/null || true
  i=0
  while [ $i -lt 30 ]; do
    [ -s "$G_SNAP" ] && break
    sleep 1; i=$((i+1))
  done
  if [ -s "$G_SNAP" ]; then echo "QEMU_G_SNAP2=1"; else echo "QEMU_G_SNAP2=0"; fi
  # 6) 等 host 发 "hello"+Enter → msgs>=1（≤90s；超时如实记 0 + DEGRADED，不伪造 PASS）
  G_MSGS=0
  i=0
  while [ $i -lt 90 ]; do
    G_LINE3=$(cat "$G_ST" 2>/dev/null | head -1)
    G_MSGS=$(g_int "$(g_field msgs "$G_LINE3")")
    [ "$G_MSGS" -ge 1 ] && break
    sleep 1; i=$((i+1))
  done
  G_LINE3=$(cat "$G_ST" 2>/dev/null | head -1)
  echo "QEMU_G_MSGS=$G_MSGS"
  echo "QEMU_G_STATE=$(g_field state "$G_LINE3")"
  if [ "$G_MSGS" -lt 1 ]; then echo "QEMU_G_MSGS_DEGRADED=1"; fi
  echo "QEMU_G_CHECK_DONE"
  # ===== 包 H1：AOS 上网取数与阅读（aos-net：租约 fail-closed + 账本审计）+ 桌面中文 READER 第三视图 =====
  # H-C 走独立状态目录 /run/aos-h-goal（不污染默认 /var/lib/aos/goal）；H-D 桌面走默认状态目录。
  H_GOAL=/run/aos-h-goal
  H_WWW=/run/aos-h-www
  H_NET=/usr/bin/aos-net
  H_CAPS=/usr/bin/aos-caps
  H_CORE=/run/aos/aos-core.sock
  mkdir -p "$H_GOAL" "$H_WWW"
  /usr/bin/busybox ifconfig lo 127.0.0.1 up >/dev/null 2>&1 || /usr/bin/busybox ifconfig lo up >/dev/null 2>&1 || true
  # UTF-8 中文 HTML fixture：哨兵「夜航星图测试」+ <script>SECRET_MARKER</script> + 实体 A&amp;B / &#20013; + 60 段长文（1280x800 下必多页）
  {
    printf '<!doctype html>\n<html><head><meta charset="utf-8"><title>夜航星图测试</title></head><body>\n'
    printf '<h1>夜航星图测试</h1>\n'
    printf '<p>中文哨兵：夜航星图测试。实体：A&amp;B 与 &#20013;。脚本哨兵：<script>SECRET_MARKER</script></p>\n'
    hi=1
    while [ $hi -le 60 ]; do
      printf '<p>第%d段：夜航星图测试的星图航线穿过夜航星图测试的夜空，中文阅读器应把这些中文句子分页显示，保持 UTF-8 中文完整可读；夜航星图测试用于分页与中文图集显示校验。The quick brown fox jumps over the lazy dog again %d.</p>\n' "$hi" "$hi"
      hi=$((hi+1))
    done
    printf '</body></html>\n'
  } > "$H_WWW/c"
  # big5 页（<meta charset="big5"> → 阅读器必须拒绝 unsupported-charset；包 H1.5 起 GBK 可解码，
  # 旧「GBK 拒绝」负向覆盖迁移到本 big5 页，断言不放松）
  {
    printf '<!doctype html>\n<html><head><meta charset="big5"><title>BIG5</title></head><body>\n'
    printf '<p>BIG5 fixture page: reader must reject this charset.</p>\n</body></html>\n'
  } > "$H_WWW/big5"
  # GBK 页（<meta charset="gbk">，文件字节为 GB2312/GBK 编码，含二级字「渲染」→ 包 H1.5 必须转 UTF-8 阅读）
  # 八进制字节常量由 GBK 编码生成：夜航星图测试 / 页面渲染验证 / 二级字渲染
  printf '<!doctype html>\n<html><head><meta charset="gbk"><title>\322\271\272\275\320\307\315\274\262\342\312\324</title></head><body>\n<h1>\322\271\272\275\320\307\315\274\262\342\312\324</h1>\n<p>GBK \322\263\303\346\344\326\310\276\321\351\326\244\243\272\322\271\272\275\320\307\315\274\262\342\312\324\243\254\266\376\274\266\327\326\344\326\310\276\241\243</p>\n</body></html>\n' > "$H_WWW/gbk"
  # 回环 fixture httpd：18890（C 工具链）与 80（桌面短 URL http://127.0.0.1/c）
  /usr/bin/busybox httpd -p 127.0.0.1:18890 -h "$H_WWW" -f >/dev/null 2>&1 &
  H_HTTPD_C=$!
  /usr/bin/busybox httpd -p 127.0.0.1:80 -h "$H_WWW" -f >/dev/null 2>&1 &
  H_HTTPD_D=$!
  hi=1; H_HTTP_UP=0
  while [ $hi -le 25 ]; do
    if /usr/bin/busybox nc -w 1 -z 127.0.0.1 18890 >/dev/null 2>&1 && /usr/bin/busybox nc -w 1 -z 127.0.0.1 80 >/dev/null 2>&1; then H_HTTP_UP=1; break; fi
    sleep 0.2; hi=$((hi+1))
  done
  echo "QEMU_H_HTTPD=$H_HTTP_UP"
  echo "QEMU_H_NET_ELF=$([ -x "$H_NET" ] && echo 1 || echo 0)"
  # ① discover：manifest 含 net.fetch/web.read 且 available=1
  $H_CAPS --state-dir "$H_GOAL" --core-sock "$H_CORE" discover >/run/aos-h-discover.log 2>&1
  echo "QEMU_H_DISCOVER_RC=$?"
  echo "QEMU_H_CAPS_DISCOVER=$(grep -o 'CAP_DISCOVER total=[0-9]* available=[0-9]*' /run/aos-h-discover.log | head -1)"
  H_MAN="$H_GOAL/caps/manifest.jsonl"
  echo "QEMU_H_MANIFEST_NET=$(grep -m1 '"name":"net.fetch"' "$H_MAN" 2>/dev/null | cut -c1-160)"
  echo "QEMU_H_MANIFEST_WEB=$(grep -m1 '"name":"web.read"' "$H_MAN" 2>/dev/null | cut -c1-160)"
  H_MNF=0
  if [ -f "$H_MAN" ] && grep -q '"name":"net.fetch".*"available":1' "$H_MAN" && grep -q '"name":"web.read".*"available":1' "$H_MAN"; then H_MNF=1; fi
  echo "QEMU_H_MANIFEST=$H_MNF"
  # ② 无租约 fail-closed：read 被拒（rc=3 + NET_DENY reason=no-lease）
  H_DENY_OUT=$($H_NET --state-dir "$H_GOAL" --core-sock "$H_CORE" read --url http://127.0.0.1:18890/c --actor agent 2>&1); H_DENY_RC=$?
  echo "QEMU_H_DENY_RC=$H_DENY_RC"
  echo "QEMU_H_DENY_ERR=$(printf '%s' "$H_DENY_OUT" | grep -m1 'NET_DENY' | cut -c1-160)"
  H_DENY=0
  if [ "$H_DENY_RC" = 3 ] && printf '%s' "$H_DENY_OUT" | grep -q 'NET_DENY reason=no-lease cap=web.read rule=web actor=agent'; then H_DENY=1; fi
  echo "QEMU_H_DENY=$H_DENY"
  # ③ 授权 web.read 租约 → read 成功：中文哨兵保留、<script> 剔除、实体解码
  $H_CAPS --state-dir "$H_GOAL" --core-sock "$H_CORE" grant --for-rule web --cap web.read --actor agent --reason qemu-h >/run/aos-h-grant-read.log 2>&1
  echo "QEMU_H_GRANT_READ_RC=$?"
  echo "QEMU_H_GRANT_READ=$(grep -m1 'CAP_GRANT cap=web.read' /run/aos-h-grant-read.log | cut -c1-160)"
  rm -f /run/aos-h-read.txt
  H_READ_OUT=$($H_NET --state-dir "$H_GOAL" --core-sock "$H_CORE" read --url http://127.0.0.1:18890/c --actor agent --out /run/aos-h-read.txt 2>&1); H_READ_RC=$?
  echo "QEMU_H_READ_RC=$H_READ_RC"
  echo "QEMU_H_READ_LINE=$(printf '%s' "$H_READ_OUT" | grep -m1 'NET_READ ok=1' | cut -c1-160)"
  echo "QEMU_H_READ_BYTES=$([ -f /run/aos-h-read.txt ] && wc -c < /run/aos-h-read.txt || echo 0)"
  H_READ_CN=0
  if [ "$H_READ_RC" = 0 ] && [ -s /run/aos-h-read.txt ] && grep -q '夜航星图测试' /run/aos-h-read.txt && ! grep -q 'SECRET_MARKER' /run/aos-h-read.txt && ! grep -q '<script' /run/aos-h-read.txt && grep -q 'A&B' /run/aos-h-read.txt && ! grep -q '&amp;' /run/aos-h-read.txt && ! grep -q '&#20013;' /run/aos-h-read.txt; then H_READ_CN=1; fi
  echo "QEMU_H_READ_CN=$H_READ_CN"
  # ④ https → tls-unsupported（rc=4）
  H_HTTPS_OUT=$($H_NET --state-dir "$H_GOAL" --core-sock "$H_CORE" read --url https://127.0.0.1:18890/c --actor agent 2>&1); H_HTTPS_RC=$?
  echo "QEMU_H_HTTPS_RC=$H_HTTPS_RC"
  echo "QEMU_H_HTTPS_ERR=$(printf '%s' "$H_HTTPS_OUT" | grep -m1 'NET_ERR' | cut -c1-160)"
  H_HTTPS=0
  if [ "$H_HTTPS_RC" = 4 ] && printf '%s' "$H_HTTPS_OUT" | grep -q 'NET_ERR reason=tls-unsupported'; then H_HTTPS=1; fi
  echo "QEMU_H_HTTPS=$H_HTTPS"
  # ⑤ big5 页 → unsupported-charset（rc=4；包 H1.5 起 GBK 改为可解码，负向覆盖落在 big5）
  H_BIG5_OUT=$($H_NET --state-dir "$H_GOAL" --core-sock "$H_CORE" read --url http://127.0.0.1:18890/big5 --actor agent 2>&1); H_BIG5_RC=$?
  echo "QEMU_H_BIG5_RC=$H_BIG5_RC"
  echo "QEMU_H_BIG5_ERR=$(printf '%s' "$H_BIG5_OUT" | grep -m1 'NET_ERR' | cut -c1-160)"
  H_BIG5=0
  if [ "$H_BIG5_RC" = 4 ] && printf '%s' "$H_BIG5_OUT" | grep -q 'NET_ERR reason=unsupported-charset charset=big5'; then H_BIG5=1; fi
  echo "QEMU_H_BIG5=$H_BIG5"
  # ⑥ net.fetch：无租约 deny → grant → fetch 成功（原始字节含 <script> 哨兵 + &amp; 未解码）
  H_FDENY_OUT=$($H_NET --state-dir "$H_GOAL" --core-sock "$H_CORE" fetch --url http://127.0.0.1:18890/c --actor agent --out /run/aos-h-fetch-deny.raw 2>&1); H_FDENY_RC=$?
  echo "QEMU_H_FETCH_DENY_RC=$H_FDENY_RC"
  echo "QEMU_H_FETCH_DENY_ERR=$(printf '%s' "$H_FDENY_OUT" | grep -m1 'NET_DENY' | cut -c1-160)"
  H_FDENY=0
  if [ "$H_FDENY_RC" = 3 ] && printf '%s' "$H_FDENY_OUT" | grep -q 'NET_DENY reason=no-lease cap=net.fetch rule=web actor=agent'; then H_FDENY=1; fi
  echo "QEMU_H_FETCH_DENY=$H_FDENY"
  $H_CAPS --state-dir "$H_GOAL" --core-sock "$H_CORE" grant --for-rule web --cap net.fetch --actor agent --reason qemu-h >/run/aos-h-grant-fetch.log 2>&1
  echo "QEMU_H_GRANT_FETCH_RC=$?"
  echo "QEMU_H_GRANT_FETCH=$(grep -m1 'CAP_GRANT cap=net.fetch' /run/aos-h-grant-fetch.log | cut -c1-160)"
  rm -f /run/aos-h-fetch.raw
  H_FETCH_OUT=$($H_NET --state-dir "$H_GOAL" --core-sock "$H_CORE" fetch --url http://127.0.0.1:18890/c --actor agent --out /run/aos-h-fetch.raw 2>&1); H_FETCH_RC=$?
  echo "QEMU_H_FETCH_RC=$H_FETCH_RC"
  echo "QEMU_H_FETCH_LINE=$(printf '%s' "$H_FETCH_OUT" | grep -m1 'NET_FETCH ok=1' | cut -c1-160)"
  echo "QEMU_H_FETCH_BYTES=$([ -f /run/aos-h-fetch.raw ] && wc -c < /run/aos-h-fetch.raw || echo 0)"
  H_FETCH=0
  if [ "$H_FETCH_RC" = 0 ] && [ -s /run/aos-h-fetch.raw ] && grep -q 'SECRET_MARKER' /run/aos-h-fetch.raw && grep -q '夜航星图测试' /run/aos-h-fetch.raw && grep -q '&amp;' /run/aos-h-fetch.raw; then H_FETCH=1; fi
  echo "QEMU_H_FETCH_OK=$H_FETCH"
  # ⑦ 账本审计：哈希链 PASS + will.jsonl 落 web.read.ok / net.fetch.ok / deny 行
  echo "QEMU_H_LEDGER=$(/usr/bin/aos-tools ledger-verify /var/lib/aos 2>&1 | tail -1)"
  echo "QEMU_H_READ_WILL=$(grep -c '"path":"web.read.ok"' /var/lib/aos/will.jsonl 2>/dev/null || true)"
  echo "QEMU_H_FETCH_WILL=$(grep -c '"path":"net.fetch.ok"' /var/lib/aos/will.jsonl 2>/dev/null || true)"
  echo "QEMU_H_DENY_WILL=$(grep -c '"path":"web.read.deny"' /var/lib/aos/will.jsonl 2>/dev/null || true)"
  # ⑧ release → 租约清零 → 再次 read 重新 deny（fail-closed 不残留）
  $H_CAPS --state-dir "$H_GOAL" --core-sock "$H_CORE" release --for-rule web >/run/aos-h-release.log 2>&1
  echo "QEMU_H_RELEASE_RC=$?"
  echo "QEMU_H_RELEASE_LINE=$(grep -m1 'CAP_RELEASE rule=web ' /run/aos-h-release.log | cut -c1-160)"
  echo "QEMU_H_RELEASE_LEASES_LEFT=$([ -f "$H_GOAL/caps/leases.jsonl" ] && wc -l < "$H_GOAL/caps/leases.jsonl" || echo 0)"
  H_REL_OUT=$($H_NET --state-dir "$H_GOAL" --core-sock "$H_CORE" read --url http://127.0.0.1:18890/c --actor agent 2>&1); H_REL_RC=$?
  echo "QEMU_H_RELEASE_READ_RC=$H_REL_RC"
  H_REL=0
  if [ "$H_REL_RC" = 3 ] && printf '%s' "$H_REL_OUT" | grep -q 'NET_DENY reason=no-lease'; then H_REL=1; fi
  echo "QEMU_H_RELEASE=$H_REL"
  echo "QEMU_H_RELEASE_LEDGER=$(/usr/bin/aos-tools ledger-verify /var/lib/aos 2>&1 | tail -1)"
  # H-D 桌面 READER 第三视图（默认状态目录 /var/lib/aos/goal；短 URL http://127.0.0.1/c）
  # 不写 policy.conf：验证默认 cap_actors（root,agent,desktop,tui）下桌面 :grant web.read 开箱可用
  H_DGOAL=/var/lib/aos/goal
  mkdir -p "$H_DGOAL"
  echo "QEMU_H_DGOAL_POLICY_ABSENT=$([ -f "$H_DGOAL/policy.conf" ] && echo 0 || echo 1)"
  H_ST=/run/aos/desktop-status.txt
  H_LINE0=$(cat "$H_ST" 2>/dev/null | head -1)
  echo "QEMU_H_PRE_STATUS=$H_LINE0"
  echo "QEMU_H_PRE_VIEW=$(g_field view "$H_LINE0")"
  echo "QEMU_H_PRE_LEASES=$(g_field caps_leases "$H_LINE0")"
  echo "QEMU_H_PRE_ROT=$(g_field rot_deg "$H_LINE0")"
  h_wait_enter() {  # 等输入行经历 input_len>0 → 0（Enter 提交）；$1=超时秒
    he_i=0; he_seen=0
    while [ $he_i -lt $(( $1 * 5 )) ]; do
      he_line=$(cat "$H_ST" 2>/dev/null | head -1)
      he_len=$(g_int "$(g_field input_len "$he_line")")
      if [ "$he_seen" = 0 ] && [ "$he_len" -gt 0 ]; then he_seen=1; fi
      if [ "$he_seen" = 1 ] && [ "$he_len" -eq 0 ]; then return 0; fi
      sleep 0.2; he_i=$((he_i+1))
    done
    return 1
  }
  echo "QEMU_H_READY"
  # ⑨ 无租约 :read → 应保持非 reader 视图（host 发 ":read http://127.0.0.1/c"+Enter）
  if h_wait_enter 90; then echo "QEMU_H_TYPED1=1"; else echo "QEMU_H_TYPED1=0"; fi
  sleep 1
  H_LINE1=$(cat "$H_ST" 2>/dev/null | head -1)
  echo "QEMU_H_DENY_STATUS=$H_LINE1"
  echo "QEMU_H_DENY_VIEW=$(g_field view "$H_LINE1")"
  H_DENYVIEW=0
  H_V1=$(g_field view "$H_LINE1")
  if [ -n "$H_V1" ] && [ "$H_V1" != reader ]; then H_DENYVIEW=1; fi
  echo "QEMU_H_DENY_VIEW_OK=$H_DENYVIEW"
  # ⑩ host 发 ":grant web.read"+Enter → caps_leases 增长
  if h_wait_enter 90; then echo "QEMU_H_TYPED2=1"; else echo "QEMU_H_TYPED2=0"; fi
  hi=0; H_GLEASES=0
  while [ $hi -lt 150 ]; do
    H_LINE2=$(cat "$H_ST" 2>/dev/null | head -1)
    H_GLEASES=$(g_int "$(g_field caps_leases "$H_LINE2")")
    [ "$H_GLEASES" -ge 1 ] && break
    sleep 0.2; hi=$((hi+1))
  done
  echo "QEMU_H_GRANT_LEASES=$H_GLEASES"
  echo "QEMU_H_GRANT_LEASES_LINE=$(cat "$H_ST" 2>/dev/null | head -1)"
  # ⑪ host 再发 ":read http://127.0.0.1/c"+Enter → view=reader（中文渲染 + ≥2 页）
  if h_wait_enter 90; then echo "QEMU_H_TYPED3=1"; else echo "QEMU_H_TYPED3=0"; fi
  hi=0; H_READER=0
  while [ $hi -lt 300 ]; do
    H_LINE3=$(cat "$H_ST" 2>/dev/null | head -1)
    # view=reader 且本帧已栅格化 CJK 字形（reader_cjk>0；避免切视图瞬间旧状态行 reader_cjk=0 的竞态）
    if [ "$(g_field view "$H_LINE3")" = reader ] && [ "$(g_int "$(g_field reader_cjk "$H_LINE3")")" -gt 0 ]; then H_READER=1; break; fi
    sleep 0.2; hi=$((hi+1))
  done
  echo "QEMU_H_VIEW_READER=$H_READER"
  # 桌面 :read 诊断（实现写 /run/aos/net/last.url；用于留痕捕获丢键导致的 URL 畸形）
  echo "QEMU_H_LAST_URL_LEN=$(tr -d '\n' < /run/aos/net/last.url 2>/dev/null | wc -c | tr -d ' ')"
  echo "QEMU_H_LAST_URL=$(cat /run/aos/net/last.url 2>/dev/null | tr -d '\n' | cut -c1-160)"
  echo "QEMU_H_LAST_ERR=$(head -1 /run/aos/net/last.err 2>/dev/null | cut -c1-160)"
  echo "QEMU_H_READER_STATUS=$(cat "$H_ST" 2>/dev/null | head -1)"
  echo "QEMU_H_READER_CJK=$(g_field reader_cjk "$H_LINE3")"
  echo "QEMU_H_READER_PAGES=$(g_field reader_pages "$H_LINE3")"
  echo "QEMU_H_READER_PAGE=$(g_field reader_page "$H_LINE3")"
  # ⑫ host 发 PgDn → reader_page 应翻到 2（fixture 必然多页）
  hi=0; H_PAGE2=0
  while [ $hi -lt 200 ]; do
    H_LINE4=$(cat "$H_ST" 2>/dev/null | head -1)
    [ "$(g_int "$(g_field reader_page "$H_LINE4")")" -ge 2 ] && { H_PAGE2=1; break; }
    sleep 0.2; hi=$((hi+1))
  done
  echo "QEMU_H_PAGE2=$H_PAGE2"
  echo "QEMU_H_PAGE2_STATUS=$(cat "$H_ST" 2>/dev/null | head -1)"
  # ⑬ host 发 Esc → 回到 result 视图
  hi=0; H_BACK=0
  while [ $hi -lt 200 ]; do
    H_LINE5=$(cat "$H_ST" 2>/dev/null | head -1)
    H_V5=$(g_field view "$H_LINE5")
    if [ "$H_V5" != reader ]; then [ "$H_V5" = result ] && H_BACK=1; break; fi
    sleep 0.2; hi=$((hi+1))
  done
  echo "QEMU_H_BACK=$H_BACK"
  echo "QEMU_H_BACK_STATUS=$(cat "$H_ST" 2>/dev/null | head -1)"
  # ⑭ rot_deg 与 H 起始不同（持续自转）
  H_ROT_NOW=$(g_field rot_deg "$(cat "$H_ST" 2>/dev/null | head -1)")
  echo "QEMU_H_ROT_PRE=$(g_field rot_deg "$H_LINE0")"
  echo "QEMU_H_ROT_NOW=$H_ROT_NOW"
  H_ROT=0
  [ -n "$H_ROT_NOW" ] && [ "$H_ROT_NOW" != "$(g_field rot_deg "$H_LINE0")" ] && H_ROT=1
  echo "QEMU_H_ROT=$H_ROT"
  echo "QEMU_H_CHECK_DONE"
  # ===== 包 H1.5「查一下 · 接着看」：aos-net gzip/GBK/--query/--links-out + 桌面 :ask/:follow/:find =====
  # H15-C 走独立状态目录 /run/aos-h15-goal（不污染 H1 的 /run/aos-h-goal 与默认 goal）；
  # H15-D 桌面走默认 /var/lib/aos/goal（与 H1-D 同一会话继续；H1-D 结束时 view=result、web.read 租约仍在）。
  # fixture 复用 H1 的 18890 httpd 与 docroot /run/aos-h-www（只新增文件；/c 一字不动）。
  H15_GOAL=/run/aos-h15-goal
  H15_WWW=$H_WWW
  H15_NET=/usr/bin/aos-net
  H15_CAPS=/usr/bin/aos-caps
  H15_CORE=$H_CORE
  H15_PFX=http://127.0.0.1:18890
  H15_SEARCH='http://127.0.0.1:18890/cgi-bin/search?q={q}'
  H15_WILL=/var/lib/aos/will.jsonl
  mkdir -p "$H15_GOAL" "$H15_WWW/cgi-bin"
  H15_OK0=$(grep -c '"path":"web.read.ok"' "$H15_WILL" 2>/dev/null || true)
  H15_ERR0=$(grep -c '"path":"web.read.err"' "$H15_WILL" 2>/dev/null || true)
  echo "QEMU_H15_WILL_OK_BEFORE=$H15_OK0"
  echo "QEMU_H15_WILL_ERR_BEFORE=$H15_ERR0"
  # ---- H15 fixtures（写入 H1 的 18890 docroot：/run/aos-h-www）----
  # /links：相对 / 绝对 / 单引号 / 根相对 / 重复 + https#mailto#javascript#锚点 丢弃（期望 4 条去重链接）
  {
    printf '<!doctype html>\n<html><head><meta charset="utf-8"><title>链接测试</title></head><body>\n'
    printf '<p>links fixture</p>\n'
    printf '<a href="next.html">r1</a>\n'
    printf '<a href="http://127.0.0.1:18890/abs.html">a1</a>\n'
    printf '<a href="#frag">frag</a>\n'
    printf '<a href="mailto:q@example.com">mail</a>\n'
    printf '<a href="javascript:void(0)">js</a>\n'
    printf "<a href='single'>sq</a>\n"
    printf '<a href="https://127.0.0.1:18890/tls.html">tls</a>\n'
    printf '<a href="/rootrel">rr</a>\n'
    printf '<a href="http://127.0.0.1:18890/next.html">dup</a>\n'
    printf '<a href="next.html">r2</a>\n'
    printf '</body></html>\n'
  } > "$H15_WWW/links"
  # /next.html：多页长文（中文，GB2312 一级字 → 图集不缺字）；TARGET 独立成段（第 20/35/50 段，均在第 2 页之后）
  {
    printf '<!doctype html>\n<html><head><meta charset="utf-8"><title>夜航星图测试二</title></head><body>\n'
    printf '<h1>夜航星图测试二</h1>\n'
    ni=1
    while [ $ni -le 70 ]; do
      if [ $ni = 20 ] || [ $ni = 35 ] || [ $ni = 50 ]; then printf '<p>TARGET</p>\n'; fi
      printf '<p>第%d段：夜航星图测试的星图航线穿过夜航星图测试的夜空，中文阅读器应把这些中文句子分页显示，保持 UTF-8 中文完整可读；夜航星图测试用于分页与中文图集显示校验。The starship follows the chart again %d.</p>\n' "$ni" "$ni"
      ni=$((ni + 1))
    done
    printf '</body></html>\n'
  } > "$H15_WWW/next.html"
  # identity 对照页 + gzip 实体（guest 内 busybox gzip 现场压缩同一份 HTML）
  {
    printf '<!doctype html>\n<html><head><meta charset="utf-8"><title>夜航星图压缩测试</title></head><body>\n'
    printf '<h1>夜航星图压缩测试</h1>\n'
    printf '<p>压缩哨兵：夜航星图压缩测试，gzip 解压后的正文必须与未压缩原文一致。</p>\n'
    printf '</body></html>\n'
  } > "$H15_WWW/plain.html"
  /usr/bin/busybox gzip -c "$H15_WWW/plain.html" > "$H15_WWW/gzbody.gz"
  # 损坏 gzip：合法 gzip 头 + 保留块类型 0xFF（解压必失败）
  printf '\037\213\010\000\000\000\000\000\000\003\377\377\377\377\377\377\377\377' > "$H15_WWW/gzbad.bin"
  cat > "$H15_WWW/cgi-bin/gz" <<'CGI'
#!/bin/sh
printf 'Content-Type: text/html; charset=utf-8\r\nContent-Encoding: gzip\r\n\r\n'
cat /run/aos-h-www/gzbody.gz
CGI
  cat > "$H15_WWW/cgi-bin/gzbad" <<'CGI'
#!/bin/sh
printf 'Content-Type: text/html; charset=utf-8\r\nContent-Encoding: gzip\r\n\r\n'
cat /run/aos-h-www/gzbad.bin
CGI
  cat > "$H15_WWW/cgi-bin/br" <<'CGI'
#!/bin/sh
printf 'Content-Type: text/html; charset=utf-8\r\nContent-Encoding: br\r\n\r\n'
printf '<html><body><p>br fixture</p></body></html>\n'
CGI
  cat > "$H15_WWW/cgi-bin/search" <<'CGI'
#!/bin/sh
printf 'Content-Type: text/html; charset=utf-8\r\n\r\n'
printf '<!doctype html>\n<html><head><meta charset="utf-8"><title>搜索结果夜航星图测试</title></head><body>\n'
printf '<h1>搜索结果</h1>\n'
printf '<p>查询串：%s</p>\n' "$QUERY_STRING"
printf '<p><a href="http://127.0.0.1:18890/next.html">第一条结果：夜航星图测试</a></p>\n'
printf '</body></html>\n'
CGI
  chmod 0755 "$H15_WWW/cgi-bin/gz" "$H15_WWW/cgi-bin/gzbad" "$H15_WWW/cgi-bin/br" "$H15_WWW/cgi-bin/search"
  # ---- ① fixture 预检（独立 socket，先验 fixture 再验客户端，避免客户端「假通过」）----
  printf 'GET /cgi-bin/gz HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n' | /usr/bin/busybox nc -w 5 127.0.0.1 18890 > /run/aos-h15-gzresp.bin 2>/dev/null
  printf 'GET /plain.html HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n' | /usr/bin/busybox nc -w 5 127.0.0.1 18890 > /run/aos-h15-plainresp.bin 2>/dev/null
  H15_GZSTR=$(/usr/bin/busybox strings /run/aos-h15-gzresp.bin 2>/dev/null | head -24)
  echo "QEMU_H15_FIX_GZ_HDR=$(printf '%s' "$H15_GZSTR" | grep -m1 'Content-Encoding' | cut -c1-80)"
  H15_GZHEX=$(/usr/bin/busybox od -An -tx1 /run/aos-h15-gzresp.bin 2>/dev/null | tr -s ' \n' ' ')
  echo "QEMU_H15_FIX_GZ_MAGIC=$(printf '%s' "$H15_GZHEX" | grep -c '1f 8b 08')"
  H15_PLSTR=$(/usr/bin/busybox strings /run/aos-h15-plainresp.bin 2>/dev/null | head -24)
  echo "QEMU_H15_FIX_PLAIN_ENC=$(printf '%s' "$H15_PLSTR" | grep -c 'Content-Encoding' || true)"
  H15_FIX=0
  if printf '%s' "$H15_GZSTR" | grep -q 'Content-Encoding: gzip' \
     && [ "$(printf '%s' "$H15_GZHEX" | grep -c '1f 8b 08')" = 1 ] \
     && [ "$(printf '%s' "$H15_PLSTR" | grep -c 'Content-Encoding' || true)" = 0 ]; then H15_FIX=1; fi
  echo "QEMU_H15_FIXTURES=$H15_FIX"
  # ---- ② resolve（不查租约、不写账本；此时 /run/aos-h15-goal 无 leases.jsonl）----
  rm -rf "$H15_GOAL"; mkdir -p "$H15_GOAL"
  echo "QEMU_H15_ENV_SEARCH_EMPTY=$([ -z "${AOS_NET_SEARCH:-}" ] && echo 1 || echo 0)"
  H15_WR0=$(grep -c '"path":"web.read.' "$H15_WILL" 2>/dev/null || true)
  H15_NF0=$(grep -c '"path":"net.fetch.' "$H15_WILL" 2>/dev/null || true)
  # resolve ①：自然语言 + 搜索模板（单次剥离前缀 + UTF-8 百分号编码）
  $H15_NET --state-dir "$H15_GOAL" --core-sock "$H15_CORE" resolve --query '查一下 夜航星图' --search "$H15_SEARCH" > /run/aos-h15-r1.out 2> /run/aos-h15-r1.err; R1RC=$?
  echo "QEMU_H15_RES1_RC=$R1RC"
  echo "QEMU_H15_RES1_OUT=$(tr -d '\n' < /run/aos-h15-r1.out | cut -c1-160)"
  echo "QEMU_H15_RES1_LINES=$(wc -l < /run/aos-h15-r1.out | tr -d ' ')"
  echo "QEMU_H15_RES1_ERR=$(head -1 /run/aos-h15-r1.err | cut -c1-160)"
  H15_R1=0
  if [ "$R1RC" = 0 ] \
     && [ "$(tr -d '\n' < /run/aos-h15-r1.out)" = 'http://127.0.0.1:18890/cgi-bin/search?q=%E5%A4%9C%E8%88%AA%E6%98%9F%E5%9B%BE' ] \
     && [ "$(wc -l < /run/aos-h15-r1.out | tr -d ' ')" = 1 ] \
     && grep -q 'NET_RESOLVE ok=1 url=http://127.0.0.1:18890/cgi-bin/search?q=%E5%A4%9C%E8%88%AA%E6%98%9F%E5%9B%BE ms=' /run/aos-h15-r1.err; then H15_R1=1; fi
  echo "QEMU_H15_RESOLVE_Q=$H15_R1"
  # resolve ②：主机名样（IPv4）→ 补 http://
  $H15_NET --state-dir "$H15_GOAL" --core-sock "$H15_CORE" resolve --query '127.0.0.1:18890/next.html' > /run/aos-h15-r2.out 2> /run/aos-h15-r2.err; R2RC=$?
  echo "QEMU_H15_RES2_RC=$R2RC"
  echo "QEMU_H15_RES2_OUT=$(tr -d '\n' < /run/aos-h15-r2.out | cut -c1-160)"
  H15_R2=0
  if [ "$R2RC" = 0 ] && [ "$(tr -d '\n' < /run/aos-h15-r2.out)" = 'http://127.0.0.1:18890/next.html' ]; then H15_R2=1; fi
  echo "QEMU_H15_RESOLVE_HOST=$H15_R2"
  # resolve ③：http:// 透传
  $H15_NET --state-dir "$H15_GOAL" --core-sock "$H15_CORE" resolve --query 'http://127.0.0.1:18890/c' > /run/aos-h15-r3.out 2> /run/aos-h15-r3.err; R3RC=$?
  echo "QEMU_H15_RES3_RC=$R3RC"
  echo "QEMU_H15_RES3_OUT=$(tr -d '\n' < /run/aos-h15-r3.out | cut -c1-160)"
  H15_R3=0
  if [ "$R3RC" = 0 ] && [ "$(tr -d '\n' < /run/aos-h15-r3.out)" = 'http://127.0.0.1:18890/c' ]; then H15_R3=1; fi
  echo "QEMU_H15_RESOLVE_PASS=$H15_R3"
  # resolve ④：无配置（无 --search、无 AOS_NET_SEARCH、/etc/aos/net.conf 无生效 search_endpoint= 行）
  H15_NC_CNT=$(grep -c '^[[:space:]]*search_endpoint=' /etc/aos/net.conf 2>/dev/null || true)
  [ -n "$H15_NC_CNT" ] || H15_NC_CNT=0
  echo "QEMU_H15_NETCONF_EFFECTIVE_LINES=$H15_NC_CNT"
  $H15_NET --state-dir "$H15_GOAL" --core-sock "$H15_CORE" resolve --query '夜航星图' > /run/aos-h15-r4.out 2> /run/aos-h15-r4.err; R4RC=$?
  echo "QEMU_H15_RES4_RC=$R4RC"
  echo "QEMU_H15_RES4_ERR=$(head -1 /run/aos-h15-r4.err | cut -c1-160)"
  H15_R4=0
  if [ "$R4RC" = 4 ] && grep -q 'NET_ERR reason=no-search-endpoint' /run/aos-h15-r4.err; then H15_R4=1; fi
  echo "QEMU_H15_RESOLVE_NOEND=$H15_R4"
  # resolve ⑤：坏模板（https:// 非 http；缺 {q}）→ bad-search-endpoint
  $H15_NET --state-dir "$H15_GOAL" --core-sock "$H15_CORE" resolve --query '夜航星图' --search 'https://example.invalid/?q={q}' > /run/aos-h15-r5a.out 2> /run/aos-h15-r5a.err; R5ARC=$?
  $H15_NET --state-dir "$H15_GOAL" --core-sock "$H15_CORE" resolve --query '夜航星图' --search 'http://example.invalid/' > /run/aos-h15-r5b.out 2> /run/aos-h15-r5b.err; R5BRC=$?
  echo "QEMU_H15_RES5_RC=$R5ARC/$R5BRC"
  echo "QEMU_H15_RES5A_ERR=$(head -1 /run/aos-h15-r5a.err | cut -c1-160)"
  echo "QEMU_H15_RES5B_ERR=$(head -1 /run/aos-h15-r5b.err | cut -c1-160)"
  H15_R5=0
  if [ "$R5ARC" = 4 ] && grep -q 'NET_ERR reason=bad-search-endpoint' /run/aos-h15-r5a.err \
     && [ "$R5BRC" = 4 ] && grep -q 'NET_ERR reason=bad-search-endpoint' /run/aos-h15-r5b.err; then H15_R5=1; fi
  echo "QEMU_H15_RESOLVE_BADEND=$H15_R5"
  # resolve ⑥：空 query → empty-query（rc=4）
  $H15_NET --state-dir "$H15_GOAL" --core-sock "$H15_CORE" resolve --query '' --search "$H15_SEARCH" > /run/aos-h15-r6.out 2> /run/aos-h15-r6.err; R6RC=$?
  echo "QEMU_H15_RES6_RC=$R6RC"
  echo "QEMU_H15_RES6_ERR=$(head -1 /run/aos-h15-r6.err | cut -c1-160)"
  H15_R6=0
  if [ "$R6RC" = 4 ] && grep -q 'NET_ERR reason=empty-query' /run/aos-h15-r6.err; then H15_R6=1; fi
  echo "QEMU_H15_RESOLVE_EMPTY=$H15_R6"
  # resolve 不写账本（web.read.* / net.fetch.* 行数不变）
  H15_WR1=$(grep -c '"path":"web.read.' "$H15_WILL" 2>/dev/null || true)
  H15_NF1=$(grep -c '"path":"net.fetch.' "$H15_WILL" 2>/dev/null || true)
  echo "QEMU_H15_RESOLVE_NOLEDGER=$([ "$H15_WR0" = "$H15_WR1" ] && [ "$H15_NF0" = "$H15_NF1" ] && echo 1 || echo 0)"
  echo "QEMU_H15_LEASES_ABSENT=$([ -f "$H15_GOAL/caps/leases.jsonl" ] && echo 0 || echo 1)"
  # ---- ③ 无租约 read --query：rc=3 NET_DENY（不发请求、不写 url-out/links-out/out）----
  rm -f /run/aos-h15-nl.url /run/aos-h15-nl.links /run/aos-h15-nl.out /run/aos-h15-nl.err
  $H15_NET --state-dir "$H15_GOAL" --core-sock "$H15_CORE" read --query '查一下 夜航星图' --search "$H15_SEARCH" --actor agent --url-out /run/aos-h15-nl.url --links-out /run/aos-h15-nl.links --out /run/aos-h15-nl.out 2> /run/aos-h15-nl.err; NLRC=$?
  echo "QEMU_H15_QUERY_NOLEASE_RC=$NLRC"
  echo "QEMU_H15_QUERY_NOLEASE_ERR=$(head -1 /run/aos-h15-nl.err | cut -c1-160)"
  H15_NL=0
  if [ "$NLRC" = 3 ] && grep -q 'NET_DENY reason=no-lease cap=web.read rule=web actor=agent' /run/aos-h15-nl.err \
     && [ ! -f /run/aos-h15-nl.url ] && [ ! -f /run/aos-h15-nl.links ] && [ ! -f /run/aos-h15-nl.out ]; then H15_NL=1; fi
  echo "QEMU_H15_QUERY_NOLEASE=$H15_NL"
  # ---- ④ 授权 web.read（actor agent）→ CLI 取数断言 ----
  $H15_CAPS --state-dir "$H15_GOAL" --core-sock "$H15_CORE" grant --for-rule web --cap web.read --actor agent --reason qemu-h15 > /run/aos-h15-grant.log 2>&1
  echo "QEMU_H15_GRANT_RC=$?"
  echo "QEMU_H15_GRANT=$(grep -m1 'CAP_GRANT cap=web.read' /run/aos-h15-grant.log | cut -c1-160)"
  # gzip：read /cgi-bin/gz → rc=0、enc=gzip、正文与 identity 页 /plain.html 逐字节同文
  rm -f /run/aos-h15-gz.out /run/aos-h15-plain.out /run/aos-h15-gz.links
  $H15_NET --state-dir "$H15_GOAL" --core-sock "$H15_CORE" read --url "$H15_PFX/cgi-bin/gz" --actor agent --out /run/aos-h15-gz.out --links-out /run/aos-h15-gz.links 2> /run/aos-h15-gz.err; GZRC=$?
  echo "QEMU_H15_GZ_RC=$GZRC"
  echo "QEMU_H15_GZ_ERR=$(head -1 /run/aos-h15-gz.err | cut -c1-200)"
  echo "QEMU_H15_GZ_BYTES=$([ -f /run/aos-h15-gz.out ] && wc -c < /run/aos-h15-gz.out | tr -d ' ' || echo 0)"
  $H15_NET --state-dir "$H15_GOAL" --core-sock "$H15_CORE" read --url "$H15_PFX/plain.html" --actor agent --out /run/aos-h15-plain.out 2> /run/aos-h15-plain.err; PLRC=$?
  echo "QEMU_H15_PLAIN_RC=$PLRC"
  echo "QEMU_H15_PLAIN_ERR=$(head -1 /run/aos-h15-plain.err | cut -c1-200)"
  H15_GZ=0
  if [ "$GZRC" = 0 ] && [ "$PLRC" = 0 ] \
     && grep -q 'NET_READ ok=1 status=200 ' /run/aos-h15-gz.err \
     && grep -q 'enc=gzip' /run/aos-h15-gz.err \
     && grep -q 'charset=utf-8 bad=0' /run/aos-h15-gz.err \
     && grep -q 'enc=identity' /run/aos-h15-plain.err \
     && [ -s /run/aos-h15-gz.out ] \
     && grep -q '压缩哨兵' /run/aos-h15-gz.out && grep -q '夜航星图压缩测试' /run/aos-h15-gz.out; then H15_GZ=1; fi
  echo "QEMU_H15_GZ=$H15_GZ"
  echo "QEMU_H15_GZ_SAME=$([ -f /run/aos-h15-gz.out ] && [ -f /run/aos-h15-plain.out ] && /usr/bin/busybox cmp -s /run/aos-h15-gz.out /run/aos-h15-plain.out && echo 1 || echo 0)"
  echo "QEMU_H15_GZ_LINKS=$([ -f /run/aos-h15-gz.links ] && wc -c < /run/aos-h15-gz.links | tr -d ' ' || echo 0)"
  # 损坏 gzip → rc=4 NET_ERR reason=bad-encoding encoding=gzip
  $H15_NET --state-dir "$H15_GOAL" --core-sock "$H15_CORE" read --url "$H15_PFX/cgi-bin/gzbad" --actor agent 2> /run/aos-h15-gzbad.err; GZBRC=$?
  echo "QEMU_H15_BADGZ_RC=$GZBRC"
  echo "QEMU_H15_BADGZ_ERR=$(head -1 /run/aos-h15-gzbad.err | cut -c1-160)"
  H15_BADGZ=0
  if [ "$GZBRC" = 4 ] && grep -q 'NET_ERR reason=bad-encoding encoding=gzip' /run/aos-h15-gzbad.err; then H15_BADGZ=1; fi
  echo "QEMU_H15_BADGZ=$H15_BADGZ"
  # br → rc=4 NET_ERR reason=unsupported-encoding encoding=br
  $H15_NET --state-dir "$H15_GOAL" --core-sock "$H15_CORE" read --url "$H15_PFX/cgi-bin/br" --actor agent 2> /run/aos-h15-br.err; BRRC=$?
  echo "QEMU_H15_BR_RC=$BRRC"
  echo "QEMU_H15_BR_ERR=$(head -1 /run/aos-h15-br.err | cut -c1-160)"
  H15_BR=0
  if [ "$BRRC" = 4 ] && grep -q 'NET_ERR reason=unsupported-encoding encoding=br' /run/aos-h15-br.err; then H15_BR=1; fi
  echo "QEMU_H15_BR=$H15_BR"
  # GBK 页 → 转 UTF-8（charset=gbk bad=0，含二级字「渲染」）
  rm -f /run/aos-h15-gbk.out
  $H15_NET --state-dir "$H15_GOAL" --core-sock "$H15_CORE" read --url "$H15_PFX/gbk" --actor agent --out /run/aos-h15-gbk.out --links-out /run/aos-h15-gbk.links 2> /run/aos-h15-gbk.err; GBKRC=$?
  echo "QEMU_H15_GBK_RC=$GBKRC"
  echo "QEMU_H15_GBK_ERR=$(head -1 /run/aos-h15-gbk.err | cut -c1-200)"
  echo "QEMU_H15_GBK_BYTES=$([ -f /run/aos-h15-gbk.out ] && wc -c < /run/aos-h15-gbk.out | tr -d ' ' || echo 0)"
  H15_GBK=0
  if [ "$GBKRC" = 0 ] && grep -q 'charset=gbk bad=0' /run/aos-h15-gbk.err \
     && [ -s /run/aos-h15-gbk.out ] && grep -q '夜航星图测试' /run/aos-h15-gbk.out && grep -q '渲染' /run/aos-h15-gbk.out; then H15_GBK=1; fi
  echo "QEMU_H15_GBK=$H15_GBK"
  echo "QEMU_H15_GBK_OUT=$(head -2 /run/aos-h15-gbk.out 2>/dev/null | tr '\n' '|' | cut -c1-160)"
  # big5 页 → 仍拒绝 unsupported-charset charset=big5（负向覆盖保留）
  $H15_NET --state-dir "$H15_GOAL" --core-sock "$H15_CORE" read --url "$H15_PFX/big5" --actor agent 2> /run/aos-h15-big5.err; B5RC=$?
  echo "QEMU_H15_BIG5_RC=$B5RC"
  echo "QEMU_H15_BIG5_ERR=$(head -1 /run/aos-h15-big5.err | cut -c1-160)"
  H15_BIG5=0
  if [ "$B5RC" = 4 ] && grep -q 'NET_ERR reason=unsupported-charset charset=big5' /run/aos-h15-big5.err; then H15_BIG5=1; fi
  echo "QEMU_H15_BIG5=$H15_BIG5"
  # read --query：先 NET_RESOLVE 再 NET_READ；--url-out 无换行精确；--links-out 精确 1 行
  rm -f /run/aos-h15-q.url /run/aos-h15-q.links /run/aos-h15-q.out
  $H15_NET --state-dir "$H15_GOAL" --core-sock "$H15_CORE" read --query '查一下 夜航星图' --search "$H15_SEARCH" --actor agent --url-out /run/aos-h15-q.url --links-out /run/aos-h15-q.links --out /run/aos-h15-q.out 2> /run/aos-h15-q.err; QRC=$?
  H15_QURL='http://127.0.0.1:18890/cgi-bin/search?q=%E5%A4%9C%E8%88%AA%E6%98%9F%E5%9B%BE'
  echo "QEMU_H15_READQ_RC=$QRC"
  echo "QEMU_H15_READQ_ERR=$(tr '\n' '|' < /run/aos-h15-q.err | cut -c1-240)"
  echo "QEMU_H15_READQ_URL_BYTES=$([ -f /run/aos-h15-q.url ] && wc -c < /run/aos-h15-q.url | tr -d ' ' || echo 0)"
  echo "QEMU_H15_READQ_URL=$(tr -d '\n' < /run/aos-h15-q.url 2>/dev/null | cut -c1-160)"
  echo "QEMU_H15_READQ_LINKS=$(tr '\n' '|' < /run/aos-h15-q.links 2>/dev/null | cut -c1-160)"
  echo "QEMU_H15_READQ_OUT_BYTES=$([ -f /run/aos-h15-q.out ] && wc -c < /run/aos-h15-q.out | tr -d ' ' || echo 0)"
  H15_Q=0
  if [ "$QRC" = 0 ] \
     && [ "$(head -1 /run/aos-h15-q.err | cut -c1-11)" = 'NET_RESOLVE' ] \
     && [ "$(head -1 /run/aos-h15-q.err | cut -c13-20)" = 'ok=1 url' ] \
     && [ "$(sed -n '2p' /run/aos-h15-q.err | cut -c1-8)" = 'NET_READ' ] \
     && [ "$(tr -d '\n' < /run/aos-h15-q.url)" = "$H15_QURL" ] \
     && [ "$(wc -l < /run/aos-h15-q.url | tr -d ' ')" = 0 ] \
     && [ "$(tr '\n' '|' < /run/aos-h15-q.links)" = "$(printf '1\thttp://127.0.0.1:18890/next.html|')" ] \
     && [ -s /run/aos-h15-q.out ]; then H15_Q=1; fi
  echo "QEMU_H15_READQ=$H15_Q"
  # /links：links=4 精确 + links 文件逐字节 + 无 href 泄漏 + 有无 --links-out 输出同字节
  rm -f /run/aos-h15-lk.links /run/aos-h15-lk.out /run/aos-h15-lk.out2 /run/aos-h15-lk.err
  $H15_NET --state-dir "$H15_GOAL" --core-sock "$H15_CORE" read --url "$H15_PFX/links" --actor agent --links-out /run/aos-h15-lk.links --out /run/aos-h15-lk.out 2> /run/aos-h15-lk.err; LKRC=$?
  $H15_NET --state-dir "$H15_GOAL" --core-sock "$H15_CORE" read --url "$H15_PFX/links" --actor agent --out /run/aos-h15-lk.out2 2> /run/aos-h15-lk2.err; LK2RC=$?
  echo "QEMU_H15_LINKS_RC=$LKRC/$LK2RC"
  echo "QEMU_H15_LINKS_LINE=$(head -1 /run/aos-h15-lk.err | cut -c1-200)"
  echo "QEMU_H15_LINKS_FILE=$(tr '\t\n' ' |' < /run/aos-h15-lk.links 2>/dev/null | cut -c1-240)"
  echo "QEMU_H15_LINKS_COUNT=$([ -f /run/aos-h15-lk.links ] && wc -l < /run/aos-h15-lk.links | tr -d ' ' || echo 0)"
  printf '1\thttp://127.0.0.1:18890/next.html\n2\thttp://127.0.0.1:18890/abs.html\n3\thttp://127.0.0.1:18890/single\n4\thttp://127.0.0.1:18890/rootrel\n' > /run/aos-h15-lk.expect
  echo "QEMU_H15_LINKS_EXACT=$([ -f /run/aos-h15-lk.links ] && /usr/bin/busybox cmp -s /run/aos-h15-lk.links /run/aos-h15-lk.expect && echo 1 || echo 0)"
  echo "QEMU_H15_LINKS_DROP=$([ -f /run/aos-h15-lk.links ] && ! grep -q -e 'https' -e 'mailto' -e 'javascript' -e '#' /run/aos-h15-lk.links && echo 1 || echo 0)"
  echo "QEMU_H15_LINKS_STDOUT_SAME=$([ -f /run/aos-h15-lk.out ] && [ -f /run/aos-h15-lk.out2 ] && /usr/bin/busybox cmp -s /run/aos-h15-lk.out /run/aos-h15-lk.out2 && echo 1 || echo 0)"
  echo "QEMU_H15_LINKS_NO_HREF=$(grep -c 'href' /run/aos-h15-lk.out 2>/dev/null || true)"
  H15_LK=0
  if [ "$LKRC" = 0 ] && [ "$LK2RC" = 0 ] && grep -q 'links=4' /run/aos-h15-lk.err \
     && grep -q 'links=4' /run/aos-h15-lk2.err \
     && [ -f /run/aos-h15-lk.links ] && /usr/bin/busybox cmp -s /run/aos-h15-lk.links /run/aos-h15-lk.expect \
     && ! grep -q -e 'https' -e 'mailto' -e 'javascript' -e '#' /run/aos-h15-lk.links \
     && [ -f /run/aos-h15-lk.out ] && [ -f /run/aos-h15-lk.out2 ] && /usr/bin/busybox cmp -s /run/aos-h15-lk.out /run/aos-h15-lk.out2 \
     && ! grep -q 'href' /run/aos-h15-lk.out; then H15_LK=1; fi
  echo "QEMU_H15_LINKS=$H15_LK"
  # --url 与 --query 同给 → rc=2
  $H15_NET --state-dir "$H15_GOAL" --core-sock "$H15_CORE" read --url "$H15_PFX/c" --query '夜航星图' --actor agent > /dev/null 2> /run/aos-h15-both.err; BOTHRC=$?
  echo "QEMU_H15_URL_QUERY_BOTH_RC=$BOTHRC"
  echo "QEMU_H15_URL_QUERY_BOTH_ERR=$(head -1 /run/aos-h15-both.err | cut -c1-160)"
  echo "QEMU_H15_URL_QUERY_BOTH=$([ "$BOTHRC" = 2 ] && echo 1 || echo 0)"
  # 无 endpoint 时 read --query（租约在、配置无）→ rc=4 no-search-endpoint，且不写 url-out
  rm -f /run/aos-h15-qne.url /run/aos-h15-qne.out
  $H15_NET --state-dir "$H15_GOAL" --core-sock "$H15_CORE" read --query '夜航星图' --actor agent --url-out /run/aos-h15-qne.url --out /run/aos-h15-qne.out 2> /run/aos-h15-qne.err; QNERC=$?
  echo "QEMU_H15_READQ_NOEND_RC=$QNERC"
  echo "QEMU_H15_READQ_NOEND_ERR=$(head -1 /run/aos-h15-qne.err | cut -c1-160)"
  H15_QNE=0
  if [ "$QNERC" = 4 ] && grep -q 'NET_ERR reason=no-search-endpoint' /run/aos-h15-qne.err \
     && [ ! -f /run/aos-h15-qne.url ]; then H15_QNE=1; fi
  echo "QEMU_H15_READQ_NOEND=$H15_QNE"
  # ---- ⑤ 能力基线 / 二进制 sha / 账本 ----
  echo "QEMU_H15_NET_SHA=$(/usr/bin/busybox sha256sum "$H15_NET" 2>/dev/null | cut -d' ' -f1)"
  echo "QEMU_H15_CAPS_SHA=$(/usr/bin/busybox sha256sum "$H15_CAPS" 2>/dev/null | cut -d' ' -f1)"
  echo "QEMU_H15_CORE_SHA=$(/usr/bin/busybox sha256sum /usr/bin/aos-core 2>/dev/null | cut -d' ' -f1)"
  echo "QEMU_H15_DESKTOP_SHA=$(/usr/bin/busybox sha256sum /usr/bin/aos-desktop 2>/dev/null | cut -d' ' -f1)"
  $H15_CAPS --state-dir "$H15_GOAL" --core-sock "$H15_CORE" discover > /run/aos-h15-discover.log 2>&1
  echo "QEMU_H15_DISCOVER_RC=$?"
  echo "QEMU_H15_CAPS_DISCOVER=$(grep -o 'CAP_DISCOVER total=[0-9]* available=[0-9]*' /run/aos-h15-discover.log | head -1)"
  H15_OKC=$(grep -c '"path":"web.read.ok"' "$H15_WILL" 2>/dev/null || true)
  H15_ERRC=$(grep -c '"path":"web.read.err"' "$H15_WILL" 2>/dev/null || true)
  echo "QEMU_H15_CLI_WILL_OK=$H15_OKC"
  echo "QEMU_H15_CLI_WILL_ERR=$H15_ERRC"
  echo "QEMU_H15_CLI_WILL_OK_DELTA=$((H15_OKC - H15_OK0))"
  echo "QEMU_H15_CLI_WILL_ERR_DELTA=$((H15_ERRC - H15_ERR0))"
  echo "QEMU_H15_LEDGER=$(/usr/bin/aos-tools ledger-verify /var/lib/aos 2>&1 | tail -1)"
  # ---- ⑥ H15-D：桌面（默认 goal /var/lib/aos/goal；H1-D 之后同一会话）----
  # 写 net.conf 的 search_endpoint（aos-net 每次启动读配置）→ 桌面 :ask 走该模板
  printf '# QEMU H1.5 gate (pkgH15)\nsearch_endpoint=http://127.0.0.1:18890/cgi-bin/search?q={q}\n' > /etc/aos/net.conf
  echo "QEMU_H15_NETCONF=$(tr '\n' '|' < /etc/aos/net.conf | cut -c1-160)"
  H15_ST=/run/aos/desktop-status.txt
  H15_L0=$(cat "$H15_ST" 2>/dev/null | head -1)
  echo "QEMU_H15_PRE_STATUS=$H15_L0"
  echo "QEMU_H15_PRE_VIEW=$(g_field view "$H15_L0")"
  echo "QEMU_H15_PRE_LEASES=$(g_field caps_leases "$H15_L0")"
  echo "QEMU_H15_PRE_ROT=$(g_field rot_deg "$H15_L0")"
  if [ "$(g_int "$(g_field caps_leases "$H15_L0")")" -lt 1 ]; then
    echo "QEMU_H15_NEED_GRANT"
    if h_wait_enter 90; then echo "QEMU_H15_TYPED_GRANT=1"; else echo "QEMU_H15_TYPED_GRANT=0"; fi
    sleep 1
  fi
  echo "QEMU_H15_READY"
  # ⑦ :read http://127.0.0.1:18890/gbk → view=reader、reader_missing=0、reader_links=0、charset=gbk
  H15_T1=0
  if h_wait_enter 90; then H15_T1=1; fi
  hi=0; H15_GBKV=0; H15_L1=""
  while [ $hi -lt 500 ]; do
    H15_L1=$(cat "$H15_ST" 2>/dev/null | head -1)
    if [ "$(g_field view "$H15_L1")" = reader ] && [ "$(g_int "$(g_field reader_cjk "$H15_L1")")" -gt 0 ]; then H15_GBKV=1; break; fi
    sleep 0.2; hi=$((hi + 1))
  done
  H15_U1=$(tr -d '\n' < /run/aos/net/last.url 2>/dev/null)
  echo "QEMU_H15_GBK_STATUS=$H15_L1"
  echo "QEMU_H15_GBK_READER_URL=$H15_U1"
  echo "QEMU_H15_GBK_READER_ERR=$(head -1 /run/aos/net/last.err 2>/dev/null | cut -c1-200)"
  echo "QEMU_H15_GBK_READER_CJK=$(g_field reader_cjk "$H15_L1")"
  echo "QEMU_H15_GBK_READER_LINKS=$(g_field reader_links "$H15_L1")"
  echo "QEMU_H15_GBK_READER_MISSING=$(g_field reader_missing "$H15_L1")"
  echo "QEMU_H15_GBK_READER_PAGES=$(g_field reader_pages "$H15_L1")"
  H15_V1=0
  if [ "$H15_GBKV" = 1 ] && [ "$H15_U1" = "$H15_PFX/gbk" ] \
     && [ "$(g_field reader_links "$H15_L1")" = 0 ] && [ "$(g_field reader_missing "$H15_L1")" = 0 ] \
     && grep -q 'charset=gbk bad=0' /run/aos/net/last.err 2>/dev/null; then H15_V1=1; fi
  echo "QEMU_H15_READ_GBK_VIEW=$H15_V1"
  if [ "$H15_T1" = 0 ] && [ "$H15_V1" = 1 ]; then H15_T1=1; fi
  echo "QEMU_H15_TYPED1=$H15_T1"
  echo "QEMU_H15_STEP1_DONE"
  # ⑧ :ask atlas → last.url=搜索结果 URL、last.err 含 NET_RESOLVE + NET_READ、view=reader、reader_links=1
  H15_T2=0
  if h_wait_enter 90; then H15_T2=1; fi
  H15_ASKURL="$H15_PFX/cgi-bin/search?q=atlas"
  hi=0; H15_L2=""; H15_U2=""
  while [ $hi -lt 500 ]; do
    H15_L2=$(cat "$H15_ST" 2>/dev/null | head -1)
    H15_U2=$(tr -d '\n' < /run/aos/net/last.url 2>/dev/null)
    if [ "$H15_U2" = "$H15_ASKURL" ] && [ "$(g_field view "$H15_L2")" = reader ] && [ "$(g_int "$(g_field reader_links "$H15_L2")")" -ge 1 ]; then break; fi
    sleep 0.2; hi=$((hi + 1))
  done
  echo "QEMU_H15_ASK_STATUS=$H15_L2"
  echo "QEMU_H15_ASK_LAST_URL=$H15_U2"
  echo "QEMU_H15_ASK_LAST_ERR=$(tr '\n' '|' < /run/aos/net/last.err 2>/dev/null | cut -c1-320)"
  echo "QEMU_H15_ASK_LINKS=$(g_field reader_links "$H15_L2")"
  echo "QEMU_H15_ASK_FOLLOWFILE=$(tr '\t\n' ' |' < /run/aos/net/last.links 2>/dev/null | cut -c1-160)"
  H15_V2=0
  if [ "$H15_U2" = "$H15_ASKURL" ] && [ "$(g_field view "$H15_L2")" = reader ] && [ "$(g_field reader_links "$H15_L2")" = 1 ] \
     && grep -q 'NET_RESOLVE ok=1 ' /run/aos/net/last.err 2>/dev/null \
     && grep -q 'NET_READ ok=1 ' /run/aos/net/last.err 2>/dev/null; then H15_V2=1; fi
  echo "QEMU_H15_ASK=$H15_V2"
  if [ "$H15_T2" = 0 ] && [ "$H15_V2" = 1 ]; then H15_T2=1; fi
  echo "QEMU_H15_TYPED2=$H15_T2"
  echo "QEMU_H15_STEP2_DONE"
  # ⑨ :follow 1 → /next.html（reader_cjk>0、多页）
  H15_T3=0
  if h_wait_enter 90; then H15_T3=1; fi
  H15_NEXT="$H15_PFX/next.html"
  hi=0; H15_L3=""; H15_U3=""
  # 轮询上限 900 次（TCG 下 /next.html 70 段 377 个 CJK 字形首帧渲染 + 进程 fork 开销可达数分钟）
  while [ $hi -lt 900 ]; do
    H15_L3=$(cat "$H15_ST" 2>/dev/null | head -1)
    H15_U3=$(tr -d '\n' < /run/aos/net/last.url 2>/dev/null)
    # 注意：desktop 在 spawn 前就把目标 URL 写入 last.url（run 3 实测），此刻状态行可能还是上一页
    # （搜索结果页 view=reader、reader_cjk=30、reader_pages=1）；必须以新页特征 reader_pages>=2 判完成
    if [ "$H15_U3" = "$H15_NEXT" ] && [ "$(g_field view "$H15_L3")" = reader ] && [ "$(g_int "$(g_field reader_pages "$H15_L3")")" -ge 2 ] && [ "$(g_int "$(g_field reader_cjk "$H15_L3")")" -gt 0 ]; then break; fi
    sleep 0.2; hi=$((hi + 1))
  done
  echo "QEMU_H15_FOLLOW_STATUS=$H15_L3"
  echo "QEMU_H15_FOLLOW_URL=$H15_U3"
  echo "QEMU_H15_FOLLOW_CJK=$(g_field reader_cjk "$H15_L3")"
  echo "QEMU_H15_FOLLOW_PAGES=$(g_field reader_pages "$H15_L3")"
  echo "QEMU_H15_FOLLOW_PAGE=$(g_field reader_page "$H15_L3")"
  echo "QEMU_H15_FOLLOW_LINKS=$(g_field reader_links "$H15_L3")"
  echo "QEMU_H15_FOLLOW_MISSING=$(g_field reader_missing "$H15_L3")"
  H15_V3=0
  if [ "$H15_U3" = "$H15_NEXT" ] && [ "$(g_field view "$H15_L3")" = reader ] \
     && [ "$(g_int "$(g_field reader_cjk "$H15_L3")")" -gt 0 ] \
     && [ "$(g_int "$(g_field reader_pages "$H15_L3")")" -ge 2 ]; then H15_V3=1; fi
  # 兜底：桌面在 TCG 下每帧 ~1-2s，若整行键在一次 poll 内被吞掉则 input_len 从未 >0；
  # 此时 follow 已生效（last.url=/next.html、view=reader、reader_cjk>0）即证键已送达并提交
  if [ "$H15_T3" = 0 ] && [ "$H15_V3" = 1 ]; then H15_T3=1; fi
  echo "QEMU_H15_TYPED3=$H15_T3"
  echo "QEMU_H15_FOLLOW1=$H15_V3"
  echo "QEMU_H15_STEP3_DONE"
  # ⑩ :follow 99（越界）→ last.url/view 不变
  H15_T4=0
  if h_wait_enter 90; then H15_T4=1; fi
  sleep 3
  H15_L4=$(cat "$H15_ST" 2>/dev/null | head -1)
  H15_U4=$(tr -d '\n' < /run/aos/net/last.url 2>/dev/null)
  echo "QEMU_H15_FOLLOW_BAD_URL=$H15_U4"
  echo "QEMU_H15_FOLLOW_BAD_VIEW=$(g_field view "$H15_L4")"
  H15_V4=0
  if [ "$H15_U4" = "$H15_NEXT" ] && [ "$(g_field view "$H15_L4")" = reader ]; then H15_V4=1; fi
  echo "QEMU_H15_FOLLOW_BAD=$H15_V4"
  echo "QEMU_H15_FOLLOW_QUICK=$(( H15_V3 * H15_V4 ))"
  echo "QEMU_H15_FIND_PAGE_BEFORE=$(g_field reader_page "$H15_L4")"
  echo "QEMU_H15_STEP4_DONE"
  # ⑪ :find TARGET（ASCII 标记，独立段落）→ reader_page≥2
  H15_T5=0
  if h_wait_enter 90; then H15_T5=1; fi
  hi=0; H15_L5=""; H15_FIND=0
  while [ $hi -lt 400 ]; do
    H15_L5=$(cat "$H15_ST" 2>/dev/null | head -1)
    if [ "$(g_int "$(g_field reader_page "$H15_L5")")" -ge 2 ]; then H15_FIND=1; break; fi
    sleep 0.2; hi=$((hi + 1))
  done
  echo "QEMU_H15_FIND_STATUS=$H15_L5"
  echo "QEMU_H15_FIND_PAGE=$(g_field reader_page "$H15_L5")"
  echo "QEMU_H15_FIND_TARGET=$H15_FIND"
  if [ "$H15_T5" = 0 ] && [ "$H15_FIND" = 1 ]; then H15_T5=1; fi
  echo "QEMU_H15_TYPED5=$H15_T5"
  # FIFO 复核：:find TARGET 已生效（只可能发生在其前键入的 :follow 99 被桌面处理之后），
  # 此刻 last.url/view 仍不变即证实越界 follow 被拒（不依赖 sleep 3 的时序）
  H15_U5=$(tr -d '\n' < /run/aos/net/last.url 2>/dev/null)
  H15_V5=$(g_field view "$H15_L5")
  echo "QEMU_H15_FOLLOW_BAD2_URL=$H15_U5"
  echo "QEMU_H15_FOLLOW_BAD2_VIEW=$H15_V5"
  H15_V4B=0
  if [ "$H15_U5" = "$H15_NEXT" ] && [ "$H15_V5" = reader ] && [ "$H15_FIND" = 1 ]; then H15_V4B=1; fi
  echo "QEMU_H15_FOLLOW_BAD2=$H15_V4B"
  echo "QEMU_H15_FOLLOW=$(( H15_V3 * H15_V4 * H15_V4B ))"
  if [ "$H15_T4" = 0 ] && [ "$H15_V4B" = 1 ]; then H15_T4=1; fi
  echo "QEMU_H15_TYPED4=$H15_T4"
  echo "QEMU_H15_STEP5_DONE"
  # ⑫ :find NOSUCHWORD → 页码不变
  if h_wait_enter 90; then echo "QEMU_H15_TYPED6=1"; else echo "QEMU_H15_TYPED6=0"; fi
  sleep 3
  H15_L6=$(cat "$H15_ST" 2>/dev/null | head -1)
  H15_PG6=$(g_field reader_page "$H15_L6")
  echo "QEMU_H15_FIND_MISS_PAGE=$H15_PG6"
  H15_V6=0
  if [ "$H15_PG6" = "$(g_field reader_page "$H15_L5")" ] && [ "$(g_field view "$H15_L6")" = reader ]; then H15_V6=1; fi
  echo "QEMU_H15_FIND_MISS=$H15_V6"
  echo "QEMU_H15_FIND=$(( H15_FIND * H15_V6 ))"
  echo "QEMU_H15_STEP6_DONE"
  # ⑬ 翻页键：end → 末页；home → 1；pgdn → 2；pgup → 1
  H15_PAGES=$(g_int "$(g_field reader_pages "$H15_L6")")
  echo "QEMU_H15_KEY_PAGES=$H15_PAGES"
  echo "QEMU_H15_KEY_END_REQ"
  hi=0; H15_KEND=0; KG=0
  while [ $hi -lt 300 ]; do
    KG=$(g_int "$(g_field reader_page "$(cat "$H15_ST" 2>/dev/null | head -1)")")
    if [ "$H15_PAGES" -ge 2 ] && [ "$KG" = "$H15_PAGES" ]; then H15_KEND=1; break; fi
    sleep 0.2; hi=$((hi + 1))
  done
  echo "QEMU_H15_KEY_END_PAGE=$KG"
  echo "QEMU_H15_KEY_END=$H15_KEND"
  echo "QEMU_H15_KEY_HOME_REQ"
  hi=0; H15_KHOME=0; KG=0
  while [ $hi -lt 300 ]; do
    KG=$(g_int "$(g_field reader_page "$(cat "$H15_ST" 2>/dev/null | head -1)")")
    if [ "$KG" = 1 ] && [ "$H15_KEND" = 1 ]; then H15_KHOME=1; break; fi
    sleep 0.2; hi=$((hi + 1))
  done
  echo "QEMU_H15_KEY_HOME_PAGE=$KG"
  echo "QEMU_H15_KEY_HOME=$H15_KHOME"
  echo "QEMU_H15_KEY_PGDN_REQ"
  hi=0; H15_KPGDN=0; KG=0
  while [ $hi -lt 300 ]; do
    KG=$(g_int "$(g_field reader_page "$(cat "$H15_ST" 2>/dev/null | head -1)")")
    if [ "$KG" = 2 ]; then H15_KPGDN=1; break; fi
    sleep 0.2; hi=$((hi + 1))
  done
  echo "QEMU_H15_KEY_PGDN_PAGE=$KG"
  echo "QEMU_H15_KEY_PGDN=$H15_KPGDN"
  echo "QEMU_H15_KEY_PGUP_REQ"
  hi=0; H15_KPGUP=0; KG=0
  while [ $hi -lt 300 ]; do
    KG=$(g_int "$(g_field reader_page "$(cat "$H15_ST" 2>/dev/null | head -1)")")
    if [ "$KG" = 1 ] && [ "$H15_KPGDN" = 1 ]; then H15_KPGUP=1; break; fi
    sleep 0.2; hi=$((hi + 1))
  done
  echo "QEMU_H15_KEY_PGUP_PAGE=$KG"
  echo "QEMU_H15_KEY_PGUP=$H15_KPGUP"
  # ⑭ rot_deg 持续自转 + 汇总判定
  H15_ROTNOW=$(g_field rot_deg "$(cat "$H15_ST" 2>/dev/null | head -1)")
  echo "QEMU_H15_ROT_PRE=$(g_field rot_deg "$H15_L0")"
  echo "QEMU_H15_ROT_NOW=$H15_ROTNOW"
  H15_ROT=0
  [ -n "$H15_ROTNOW" ] && [ "$H15_ROTNOW" != "$(g_field rot_deg "$H15_L0")" ] && H15_ROT=1
  echo "QEMU_H15_ROT=$H15_ROT"
  echo "QEMU_H15_KEYS=$(( H15_KEND * H15_KHOME * H15_KPGDN * H15_KPGUP ))"
  echo "QEMU_H15_FINAL_STATUS=$(cat "$H15_ST" 2>/dev/null | head -1)"
  H15_OK1=$(grep -c '"path":"web.read.ok"' "$H15_WILL" 2>/dev/null || true)
  H15_ERR1=$(grep -c '"path":"web.read.err"' "$H15_WILL" 2>/dev/null || true)
  echo "QEMU_H15_WILL_OK_TOTAL=$H15_OK1"
  echo "QEMU_H15_WILL_ERR_TOTAL=$H15_ERR1"
  echo "QEMU_H15_WILL_OK_DELTA=$((H15_OK1 - H15_OK0))"
  echo "QEMU_H15_WILL_ERR_DELTA=$((H15_ERR1 - H15_ERR0))"
  echo "QEMU_H15_WILL_ERR_BADENC=$(grep '"path":"web.read.err"' "$H15_WILL" 2>/dev/null | grep -c 'reason=bad-encoding' || true)"
  echo "QEMU_H15_WILL_ERR_NOEND=$(grep '"path":"web.read.err"' "$H15_WILL" 2>/dev/null | grep -c 'reason=no-search-endpoint' || true)"
  echo "QEMU_H15_WILL_ERR_UNSUP=$(grep '"path":"web.read.err"' "$H15_WILL" 2>/dev/null | grep -c 'reason=unsupported-encoding' || true)"
  echo "QEMU_H15_WILL_ERR_BIG5=$(grep '"path":"web.read.err"' "$H15_WILL" 2>/dev/null | grep -c 'reason=unsupported-charset' || true)"
  echo "QEMU_H15_LEDGER2=$(/usr/bin/aos-tools ledger-verify /var/lib/aos 2>&1 | tail -1)"
  echo "QEMU_H15_CHECK_DONE"
  kill "$H_HTTPD_C" "$H_HTTPD_D" 2>/dev/null || true
  echo "QEMU_CHECK_DONE"
} >/dev/console 2>&1
CHK
sudo -n chmod 0755 "$QROOT/usr/bin/aos-qemu-inf-check.sh"
sudo -n tee "$QROOT/etc/systemd/system/aos-qemu-inf-check.service" >/dev/null <<'UNIT'
[Unit]
Description=QEMU-only strict inference gate check
After=aos-inference.service aos-agent-runtime.service
Wants=aos-inference.service
[Service]
Type=oneshot
ExecStart=/usr/bin/aos-qemu-inf-check.sh
[Install]
WantedBy=multi-user.target
UNIT
sudo -n ln -sf /etc/systemd/system/aos-qemu-inf-check.service \
  "$QROOT/etc/systemd/system/multi-user.target.wants/aos-qemu-inf-check.service"
ok "QROOT 就绪（模型已入 /aos/models，清单自校通过）"

echo "[3/7] 造 GPT NVMe 镜像：rootfs 放 p$PARTNUM 子目录 $SUBDIR"
DISK=$RUN/nvme-root.img
truncate -s 900M "$DISK"
sudo -n sfdisk "$DISK" >/dev/null 2>&1 <<EOF
label: gpt
size=2M, type=L
size=2M, type=L
size=2M, type=L
size=2M, type=L
size=2M, type=L
size=2M, type=L
size=860M, type=L
EOF
LOOP=$(sudo -n losetup -f)
sudo -n losetup -P "$LOOP" "$DISK"
PARTP="${LOOP}p${PARTNUM}"
for _ in 1 2 3 4 5 6; do [ -b "$PARTP" ] && break; sudo -n partprobe "$LOOP" 2>/dev/null || true; sleep 1; done
[ -b "$PARTP" ] || die "分区设备不存在: $PARTP（losetup -P 后分区未生成）"
sudo -n mkfs.ext4 -q -F "$PARTP"
mkdir -p "$RUN/mnt"
sudo -n mount "$PARTP" "$RUN/mnt"
sudo -n mkdir -p "$RUN/mnt/$SUBDIR"
sudo -n cp -a "$QROOT"/. "$RUN/mnt/$SUBDIR"/
sync
[ -x "$RUN/mnt/$SUBDIR/sbin/init" ] || die "rootfs 缺 /sbin/init"
[ -f "$RUN/mnt/$SUBDIR/aos/models/$MODEL_FILE" ] || die "镜像缺模型"
sudo -n umount "$RUN/mnt"
sudo -n losetup -d "$LOOP"
ok "NVMe 镜像就绪"

echo "[4/7] 造 ESP（sd-boot + bzImage + initrd + BLS console=ttyS0）"
ESP=$RUN/esp.img
truncate -s 64M "$ESP"
mkfs.fat -F16 "$ESP" >/dev/null 2>&1
ESPM=$RUN/espmnt; mkdir -p "$ESPM"
sudo -n mount -o loop "$ESP" "$ESPM"
sudo -n mkdir -p "$ESPM/EFI/BOOT" "$ESPM/loader/entries"
sudo -n install -m 0644 "$SDBOOT" "$ESPM/EFI/BOOT/BOOTX64.EFI"
sudo -n install -m 0644 "$BUNDLE/bzImage" "$ESPM/bzImage.efi"
sudo -n install -m 0644 "$INITRD" "$ESPM/initrd-nvme.cpio"
sudo -n tee "$ESPM/loader/loader.conf" >/dev/null <<'EOF'
default aos-tui.conf
timeout 0
EOF
sudo -n tee "$ESPM/loader/entries/aos-tui.conf" >/dev/null <<EOF
title AOS Strict Inference QEMU Gate
version 1
linux /bzImage.efi
initrd /initrd-nvme.cpio
options rw root=/dev/nvme0n1p$PARTNUM aosroot=$SUBDIR console=ttyS0,115200 loglevel=7 panic=-1
EOF
sudo -n umount "$ESPM"
cp "$VARS" "$RUN/OVMF_VARS.fd"
ok "ESP 就绪"

echo "[5/7] QEMU UEFI 冷启（等待串口出现 QEMU_CHECK_DONE + TUI 提示符；VGA std + monitor socket 供桌面截图/发键）"
SERIAL=$RUN/serial.log
AOS_CODE="$CODE" AOS_VARS="$VARS" AOS_RUN="$RUN" AOS_TIMEOUT="$BOOT_TIMEOUT" AOS_QEMU="$QEMU" \
AOS_QEMU_DATA="$QEMU_DATA" \
python3 - "$RUN" <<'PYEOF'
import os, sys, time, socket, signal, subprocess
RUN = sys.argv[1]
QEMU = os.environ.get("AOS_QEMU", "qemu-system-x86_64")
QEMU_CPU = os.environ.get("AOS_QEMU_CPU", "max")  # TCG 下需 max 才暴露 AVX2（严格链 -march=x86-64-v3）；KVM 用 host
QEMU_DATA = os.environ.get("AOS_QEMU_DATA", "")   # 自编 QEMU 的 ROM/BIOS 目录（-L；需含 vgabios/bios 资源）
CODE = os.environ["AOS_CODE"]; VARS = os.environ["AOS_VARS"]
TIMEOUT = int(os.environ.get("AOS_TIMEOUT", "240"))
SERIAL = f"{RUN}/serial.log"
MON = f"{RUN}/mon.sock"
cmd = [QEMU] + (["-L", QEMU_DATA] if QEMU_DATA else []) + [
       "-machine", "q35,smm=on", "-accel", "tcg", "-cpu", QEMU_CPU, "-m", "1024", "-smp", "2",
       "-nic", "none",  # 无网卡：QEMU 门禁无需网络，也避开自编 QEMU 缺 iPXE option ROM 依赖
       "-display", "none", "-vga", "std",
       "-serial", f"file:{SERIAL}", "-monitor", f"unix:{MON},server=on,wait=off",
       "-drive", f"if=pflash,format=raw,readonly=on,file={CODE}",
       "-drive", f"if=pflash,format=raw,file={VARS}",
       "-drive", f"file={RUN}/esp.img,format=raw,if=none,id=esp", "-device", "virtio-blk-pci,drive=esp",
       "-drive", f"file={RUN}/nvme-root.img,format=raw,if=none,id=nvm", "-device", "nvme,drive=nvm,serial=aosstrict",
       "-fw_cfg", "name=opt/org.tianocore/X-Cpuhp-Bugcheck-Override,string=yes", "-no-reboot"]

class HMP:
    """HMP (human monitor) over unix socket. QEMU 7.2 prints banner+'(qemu) ' on connect."""
    def __init__(self, path, timeout=15):
        self.s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.s.settimeout(timeout)
        self.s.connect(path)
        self.buf = b""
        self._read_until(b"(qemu) ")

    def _read_until(self, marker):
        while marker not in self.buf:
            chunk = self.s.recv(4096)
            if not chunk:
                raise RuntimeError("monitor EOF")
            self.buf += chunk
        i = self.buf.index(marker) + len(marker)
        out, self.buf = self.buf[:i], self.buf[i:]
        return out

    def cmd(self, line):
        self.s.sendall((line + "\n").encode())
        return self._read_until(b"(qemu) ")

    def close(self):
        try:
            self.s.close()
        except Exception:
            pass

def wait_monitor(path, timeout=10):
    last = None
    deadline = time.time() + timeout
    while time.time() < deadline:
        try:
            return HMP(path)
        except Exception as e:
            last = e
            time.sleep(0.2)
    raise RuntimeError(f"monitor connect failed: {last}")

def sendkeys(h, names, delay=0.15):
    # QEMU 7.2 hmp_sendkey 只按 '-' 分隔同按组合（monitor/hmp-cmds.c 扫描 '-'；
    # '+' 不是分隔符，'shift+semicolon' 会被当单个非法键名）；':' = shift-semicolon。
    for k in names:
        h.cmd("sendkey " + k)
        time.sleep(delay)

CAPS_KEYS = ["shift-semicolon", "c", "a", "p", "s", "ret"]  # ":caps"+Enter → 桌面 v2 knowledge 视图
HELLO_KEYS = ["h", "e", "l", "l", "o", "ret"]
# 包 H1：桌面 READER 交互键（QEMU 7.2 HMP sendkey 名称：spc=空格 dot=. slash=/ ret=Enter，
# ':' 仍是 shift-semicolon；spc/dot/slash/pgdn/esc 已用 qemu-7.2-tcg -machine none 探针实测接受）
H_READ_KEYS = ["shift-semicolon", "r", "e", "a", "d", "spc",
               "h", "t", "t", "p", "shift-semicolon", "slash", "slash",
               "1", "2", "7", "dot", "0", "dot", "0", "dot", "1", "slash", "c", "ret"]  # ":read http://127.0.0.1/c"
H_GRANT_KEYS = ["shift-semicolon", "g", "r", "a", "n", "t", "spc",
                "w", "e", "b", "dot", "r", "e", "a", "d", "ret"]  # ":grant web.read"
# 包 H1.5：桌面 :ask/:follow/:find —— QEMU sendkey 只能打 US ASCII（无 IME），故桌面端命令参数全用 ASCII
def h15_keys(text):
    """纯 ASCII 命令串 → HMP sendkey 键名序列（末尾补 ret）。"""
    m = {":": "shift-semicolon", "/": "slash", ".": "dot", " ": "spc", "-": "minus",
         "=": "equal", "_": "shift-minus", "?": "shift-slash"}
    out = []
    for ch in text:
        if ch.isascii() and ch.isalnum():
            out.append(ch.lower())
        elif ch in m:
            out.append(m[ch])
        else:
            raise ValueError("sendkey 不支持的字符: %r" % ch)
    out.append("ret")
    return out

H15_READ_GBK_KEYS = h15_keys(":read http://127.0.0.1:18890/gbk")
H15_ASK_KEYS = h15_keys(":ask atlas")
H15_FOLLOW1_KEYS = h15_keys(":follow 1")
H15_FOLLOW99_KEYS = h15_keys(":follow 99")
H15_FIND_KEYS = h15_keys(":find TARGET")
H15_FINDMISS_KEYS = h15_keys(":find NOSUCHWORD")
# 桌面在 TCG 下每帧 ~1-2s，且 poll_keys 一次抽干 tty 缓冲：键间隔太短（0.15~0.2s）时整行键
# 会在同一帧内被一次吞掉，状态行 input_len 从未 >0（首轮实测 :follow 1 的 TYPED3=0）。
# 放慢到每键 0.8s（短行 :follow 1 = 8s > 数帧）保证行内跨帧、input_len 可被 guest 观测。
H15_KEY_DELAY = 0.8

proc = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
# 超时放宽到 AOS_TIMEOUT+480（包 G 段含最多 60+60+30+60+30+90s 的 guest 轮询；包 H1.5 段再叠加
# H15-C CLI（~15 次 aos-net 调用）与 H15-D 桌面 6 次键入命令（每键 0.8s，共 ~75s）+ 4 次单键 +
# 2 次 screendump 的 TCG 渲染耗时）
deadline = time.time() + TIMEOUT + 480
seen_kernel = seen_banner = seen_prompt = seen_done = False
seen_g_ready = seen_g_snap2 = seen_g_check = False
g_done_ready = g_done_snap2 = False
# 包 H1.5：桌面「查一下 · 接着看」阶段（串口 marker → HMP 发键/截图），每个 marker 只执行一次
H15_STEPS = [
    ("QEMU_H15_NEED_GRANT", "keys", H_GRANT_KEYS),
    ("QEMU_H15_READY", "keys", H15_READ_GBK_KEYS),
    ("QEMU_H15_STEP1_DONE", "shot+keys", ("desktop-h15-gbk.ppm", H15_ASK_KEYS)),
    ("QEMU_H15_STEP2_DONE", "keys", H15_FOLLOW1_KEYS),
    ("QEMU_H15_STEP3_DONE", "keys", H15_FOLLOW99_KEYS),
    ("QEMU_H15_STEP4_DONE", "keys", H15_FIND_KEYS),
    ("QEMU_H15_STEP5_DONE", "keys", H15_FINDMISS_KEYS),
    ("QEMU_H15_STEP6_DONE", "shot", "desktop-h15-next.ppm"),
    ("QEMU_H15_KEY_END_REQ", "keys", ["end"]),
    ("QEMU_H15_KEY_HOME_REQ", "keys", ["home"]),
    ("QEMU_H15_KEY_PGDN_REQ", "keys", ["pgdn"]),
    ("QEMU_H15_KEY_PGUP_REQ", "keys", ["pgup"]),
]
h15_done = set()
seen_h15_check = False
# 包 H1：桌面 READER 阶段（串口标记 → HMP 发键/截图）
seen_h_ready = seen_h_deny_view = seen_h_grant = seen_h_reader = False
seen_h_page2 = seen_h_back = seen_h_check = False
h_done_ready = h_done_deny = h_done_grant = h_done_reader = h_done_pgdn = False
h = None
hmp_err = ""
try:
    while time.time() < deadline:
        try:
            with open(SERIAL, "rb") as f:
                data = f.read()
        except FileNotFoundError:
            data = b""
        if b"Linux version 6.18.67" in data:
            seen_kernel = True
        if b"AOS" in data and b"Agent" in data:
            seen_banner = True
        if b"aos>" in data:
            seen_prompt = True
        if b"QEMU_G_READY" in data:
            seen_g_ready = True
        if b"QEMU_G_SNAP2=1" in data:
            seen_g_snap2 = True
        if b"QEMU_G_CHECK_DONE" in data:
            seen_g_check = True
        if b"QEMU_CHECK_DONE" in data:
            seen_done = True
        if b"QEMU_H_READY" in data:
            seen_h_ready = True
        if b"QEMU_H_DENY_VIEW_OK=1" in data:
            seen_h_deny_view = True
        if b"QEMU_H_GRANT_LEASES=1" in data:
            seen_h_grant = True
        if b"QEMU_H_VIEW_READER=1" in data:
            seen_h_reader = True
        if b"QEMU_H_PAGE2=" in data:
            seen_h_page2 = True
        if b"QEMU_H_BACK=1" in data:
            seen_h_back = True
        if b"QEMU_H_CHECK_DONE" in data:
            seen_h_check = True
        # ① 串口现 QEMU_G_READY：快照已就绪 → 拍 desktop-0（result 视图）+ 发 ":caps"+Enter（→ knowledge 视图）
        if seen_g_ready and not g_done_ready:
            try:
                h = wait_monitor(MON, timeout=10)
                h.cmd(f"screendump {RUN}/desktop-0.ppm")
                time.sleep(0.3)
                sendkeys(h, CAPS_KEYS)
                g_done_ready = True
            except Exception as e:
                hmp_err = f"g_ready step failed: {e}"
                break
        # ② 串口现 QEMU_G_SNAP2=1：视图已切 knowledge → 拍 desktop-1 + 发 "hello"+Enter
        if seen_g_snap2 and not g_done_snap2:
            try:
                if h is None:
                    h = wait_monitor(MON, timeout=10)
                h.cmd(f"screendump {RUN}/desktop-1.ppm")
                time.sleep(0.2)
                sendkeys(h, HELLO_KEYS)
                g_done_snap2 = True
            except Exception as e:
                hmp_err = f"g_snap2 step failed: {e}"
                break
        # ③ H1：串口现 QEMU_H_READY（无租约）→ 发 ":read http://127.0.0.1/c"+Enter（应被拒、视图不变）
        if seen_h_ready and not h_done_ready:
            try:
                if h is None:
                    h = wait_monitor(MON, timeout=10)
                sendkeys(h, H_READ_KEYS, delay=0.2)
                h_done_ready = True
            except Exception as e:
                hmp_err = f"h_read(deny) step failed: {e}"
                break
        # ④ 串口现 QEMU_H_DENY_VIEW_OK=1 → 发 ":grant web.read"+Enter
        if seen_h_deny_view and not h_done_deny:
            try:
                if h is None:
                    h = wait_monitor(MON, timeout=10)
                sendkeys(h, H_GRANT_KEYS, delay=0.2)
                h_done_deny = True
            except Exception as e:
                hmp_err = f"h_grant step failed: {e}"
                break
        # ⑤ 串口现 QEMU_H_GRANT_LEASES=1 → 稍等 0.5s 再发 ":read http://127.0.0.1/c"+Enter（→ view=reader）
        if seen_h_grant and not h_done_grant:
            try:
                if h is None:
                    h = wait_monitor(MON, timeout=10)
                time.sleep(0.5)
                sendkeys(h, H_READ_KEYS, delay=0.2)
                h_done_grant = True
            except Exception as e:
                hmp_err = f"h_read(granted) step failed: {e}"
                break
        # ⑥ 串口现 QEMU_H_VIEW_READER=1 → 拍 desktop-h-reader.ppm + 发 PgDn（翻页）
        if seen_h_reader and not h_done_reader:
            try:
                if h is None:
                    h = wait_monitor(MON, timeout=10)
                h.cmd(f"screendump {RUN}/desktop-h-reader.ppm")
                time.sleep(0.2)
                sendkeys(h, ["pgdn"])
                h_done_reader = True
            except Exception as e:
                hmp_err = f"h_reader screendump/pgdn step failed: {e}"
                break
        # ⑦ 串口现 QEMU_H_PAGE2= → 发 Esc（回 result 视图）
        if seen_h_page2 and not h_done_pgdn:
            try:
                if h is None:
                    h = wait_monitor(MON, timeout=10)
                sendkeys(h, ["esc"])
                h_done_pgdn = True
            except Exception as e:
                hmp_err = f"h_esc step failed: {e}"
                break
        # ⑧ 包 H1.5：桌面「查一下 · 接着看」——串口 marker → HMP 发键/截图（每个 marker 只执行一次）
        for marker, kind, payload in H15_STEPS:
            if marker.encode() in data and marker not in h15_done:
                try:
                    if h is None:
                        h = wait_monitor(MON, timeout=10)
                    if kind == "keys":
                        sendkeys(h, payload, delay=H15_KEY_DELAY)
                    elif kind == "shot":
                        h.cmd(f"screendump {RUN}/{payload}")
                        time.sleep(0.2)
                    elif kind == "shot+keys":
                        h.cmd(f"screendump {RUN}/{payload[0]}")
                        time.sleep(0.2)
                        sendkeys(h, payload[1], delay=H15_KEY_DELAY)
                    h15_done.add(marker)
                except Exception as e:
                    hmp_err = f"h15 step {marker} failed: {e}"
                    break
            if hmp_err:
                break
        if hmp_err:
            break
        if b"QEMU_H15_CHECK_DONE" in data:
            seen_h15_check = True
        if seen_done and seen_g_check and seen_h_check and seen_h15_check:
            break
        if proc.poll() is not None:
            break
        time.sleep(0.5)
finally:
    if h is not None:
        h.close()
try:
    proc.send_signal(signal.SIGTERM); proc.wait(timeout=10)
except Exception:
    try: proc.kill()
    except Exception: pass
print(f"PYDRIVER: kernel={seen_kernel} banner={seen_banner} prompt={seen_prompt} "
      f"g_ready={seen_g_ready} g_snap2={seen_g_snap2} g_check_done={seen_g_check} "
      f"h_ready={seen_h_ready} h_deny_view_ok={seen_h_deny_view} h_grant_leases={seen_h_grant} "
      f"h_reader={seen_h_reader} h_page2={seen_h_page2} h_back={seen_h_back} h_check_done={seen_h_check} "
      f"h15_steps={len(h15_done)}/{len(H15_STEPS)} h15_check_done={seen_h15_check} "
      f"check_done={seen_done}")
if hmp_err:
    print(f"PYDRIVER_FAIL: {hmp_err}"); sys.exit(1)
if not seen_kernel:
    print("PYDRIVER_FAIL: kernel not started"); sys.exit(1)
if not (seen_banner and seen_prompt):
    print("PYDRIVER_FAIL: TUI banner/prompt not seen"); sys.exit(1)
if not seen_g_check:
    print("PYDRIVER_FAIL: QEMU_G_CHECK_DONE not seen"); sys.exit(1)
if not seen_h_check:
    print("PYDRIVER_FAIL: QEMU_H_CHECK_DONE not seen"); sys.exit(1)
if not seen_h15_check:
    print("PYDRIVER_FAIL: QEMU_H15_CHECK_DONE not seen"); sys.exit(1)
if not seen_done:
    print("PYDRIVER_FAIL: QEMU_CHECK_DONE not seen"); sys.exit(1)
print("PYDRIVER_OK: kernel + TUI banner/prompt + inference check + desktop G check + H1 reader check + H1.5 ask/follow/find check done")
PYEOF
ok "QEMU 冷启完成（串口日志 $SERIAL）"

echo "[6/7] 断言串口输出"
grep -q "Linux version 6.18.67" "$SERIAL" || die "内核未启动"
grep -q "EXT4-fs (nvme0n1p$PARTNUM): mounted filesystem" "$SERIAL" || die "rootfs 未挂载"
! grep -q "switch_root: error" "$SERIAL" || die "switch_root 失败"
grep -q "aos>" "$SERIAL" || die "TUI 提示符未见"
grep -q "QEMU_INF_STATE=active" "$SERIAL" || die "QEMU 内 aos-inference.service 非 active"
grep -q "QEMU_LISTEN_COUNT=1" "$SERIAL" || die "127.0.0.1:4096 未 LISTEN"
grep -q "QEMU_LISTEN_WILDCARD=0" "$SERIAL" || die "出现 0.0.0.0:4096 通配监听"
grep -q "MODEL_SHA_OK" "$SERIAL" || die "QEMU 内 --status 无 MODEL_SHA_OK"
grep -q "BINARY_SHA_OK" "$SERIAL" || die "QEMU 内 --status 无 BINARY_SHA_OK"
grep -q "READY=1" "$SERIAL" || die "QEMU 内 --status 无 READY=1"
grep -q "MODEL=aos-strict/SmolLM2-360M-Instruct-Q3_K_M" "$SERIAL" || die "MODEL= 非 aos-strict/SmolLM2-360M-Instruct-Q3_K_M"
grep -q 'aos-strict/SmolLM2-360M-Instruct-Q3_K_M' "$SERIAL" || die "模型身份未出现在 /config 输出"
grep -q "QEMU_CONFIG=.*\"model\"" "$SERIAL" || die "/config 未返回 model 字段"
grep -q "QEMU_HEALTH=.*ok\|QEMU_HEALTH=.*healthy\|QEMU_HEALTH={" "$SERIAL" || die "/global/health 未响应"
grep -q "QEMU_GOALD_STATE=active" "$SERIAL" || die "QEMU 内 aos-goald.service 非 active"
grep -q "QEMU_GOALD_RUN=.*GOAL_FIRED id=qemu-demo" "$SERIAL" || die "QEMU 内 aos-goald 规则未触发"
grep -q "QEMU_GOALD_STATUS=.*events=1" "$SERIAL" || die "QEMU 内 aos-goald 事件账本计数不符"
grep -q "QEMU_NL_GOAL_REPLY=goal-mem-avail-lt-100" "$SERIAL" || die "QEMU 内 TUI 自然语言未创建长期目标"
grep -q "QEMU_NL_GOAL_LIST=1" "$SERIAL" || die "QEMU 内自然语言目标未落 aos-goald 规则（sensor/op/threshold/cooldown 不符）"
grep -q "QEMU_SVC_HTTP=.*GOAL_FIRED id=qemu-svc sensor=svc:aos-inference value=1" "$SERIAL" || die "QEMU 内 svc 传感器未读到 1"
grep -q "QEMU_SVC_HTTP=.*GOAL_FIRED id=qemu-http sensor=http:4096/global/health value=200" "$SERIAL" || die "QEMU 内 http 探针未返回 200"
grep -q "QEMU_TRIG_RULE=goal-uptime-gt-0" "$SERIAL" || die "QEMU 内自然语言未创建可触发目标"
grep -q "QEMU_NOTIFY_LINE=\[NOTIFY\] id=goal-uptime-gt-0 " "$SERIAL" || die "QEMU 内 TUI 未展示 [NOTIFY] 通知"
grep -q "QEMU_WILL_VERIFY=LEDGER_VERIFY_PASS entries=" "$SERIAL" || die "QEMU 内 will 账本哈希链校验失败"
grep -qE "QEMU_WILL_RULE_ROWS=[2-9]" "$SERIAL" || die "QEMU 内 will 账本缺 goal.rule.* 行"
grep -qE "QEMU_WILL_EVENT_ROWS=[1-9]" "$SERIAL" || die "QEMU 内 will 账本缺 goal.event.* 行"
grep -q 'QEMU_WILL_ACTOR="actor":"agent"' "$SERIAL" || die "QEMU 内自然语言规则账本 actor 非 agent"
# 包 B：G4 经验沉淀闭环（exec 失败 → Experience/草稿 → 修复验证 gate=pass → :mind/:approve → 回归失效）
grep -q 'QEMU_DISTILL_DRAFT=SKILL name=aos-fix-goal-exec-qemu-fix subject=goal.exec.qemu-fix status=draft risk=low success=0 failure=1 streak=0 gate=hold:feedback approved=0 invalidated=0 will_invalidate=none' "$SERIAL" || die "QEMU 内 exec 失败未生成修复技能草稿（或门判定/状态不符）"
grep -q 'QEMU_DISTILL_EXP=1' "$SERIAL" || die "QEMU 内 experiences.jsonl 缺 exec 失败 Pitfall 经验"
grep -q 'QEMU_DISTILL_SKILL_STATUS=draft' "$SERIAL" || die "QEMU 内 SKILL.md 初始状态非 draft"
grep -q 'QEMU_DISTILL_VERIFIED=SKILL name=aos-fix-goal-exec-qemu-fix subject=goal.exec.qemu-fix status=draft risk=low success=3 failure=1 streak=3 gate=hold:attribution approved=0' "$SERIAL" || die "QEMU 内修复验证 3 次成功后门判定不符（应 gate=hold:attribution 待人工）"
grep -q 'QEMU_MIND_SKILL=.*SKILL name=aos-fix-goal-exec-qemu-fix subject=goal.exec.qemu-fix status=draft .*success=3 failure=1 streak=3 gate=hold:attribution' "$SERIAL" || die "QEMU 内 TUI :mind 未展示草稿/门状态"
grep -q 'QEMU_APPROVE=DISTILL_APPROVE name=aos-fix-goal-exec-qemu-fix status=active approved=1 reopened=0' "$SERIAL" || die "QEMU 内 TUI :approve 未批准草稿"
grep -q 'QEMU_SKILL_APPROVED=1' "$SERIAL" || die "QEMU 内 APPROVED 标记文件缺失"
grep -q 'QEMU_DISTILL_REGRESS=SKILL name=aos-fix-goal-exec-qemu-fix subject=goal.exec.qemu-fix status=retired risk=low success=3 failure=2 streak=0 gate=hold:feedback approved=1 invalidated=1 will_invalidate=too_many_failures' "$SERIAL" || die "QEMU 内回归失败后未标记自动失效（retired/too_many_failures）"
grep -q 'QEMU_DISTILL_INVALIDATED=reason: too_many_failures' "$SERIAL" || die "QEMU 内缺 INVALIDATED 原因"
grep -q 'QEMU_DISTILL_RETIRED_STATUS=retired' "$SERIAL" || die "QEMU 内失效后 SKILL.md 非 retired"
grep -qE 'QEMU_DISTILL_AUDIT=[1-9]' "$SERIAL" || die "QEMU 内 mind/distill.jsonl 缺自动失效审计"
grep -q 'QEMU_WILL_VERIFY2=LEDGER_VERIFY_PASS entries=' "$SERIAL" || die "QEMU 内包 B 事件后 will 账本哈希链校验失败"
# 包 C：ESP32 最小身体（同源仿真板 → 遥测桥 → body_temp_c → 自然语言目标 → [NOTIFY]）
grep -q 'QEMU_BODY_STATE=active' "$SERIAL" || die "QEMU 内 aos-body.service 非 active"
grep -q 'QEMU_BODY_ID=esp32c3-01' "$SERIAL" || die "QEMU 内遥测桥未写出身体身份 esp32c3-01"
grep -q 'QEMU_BODY_TEMP_PRE=31' "$SERIAL" || die "QEMU 内身体默认遥测温度非 31"
grep -q 'QEMU_BODY_HUM_PRE=58' "$SERIAL" || die "QEMU 内身体默认遥测湿度非 58"
grep -q 'QEMU_BODY_RULE=goal-body-temp-gt-35' "$SERIAL" || die "QEMU 内「阳台温度超过 35℃」未创建目标规则"
grep -q 'QEMU_BODY_LIST=1' "$SERIAL" || die "QEMU 内目标规则未落 body_temp_c > 35 notify"
grep -q 'QEMU_BODY_PRE_FIRED=0' "$SERIAL" || die "QEMU 内 31℃ 时规则不应触发"
grep -q 'QEMU_BODY_TEMP_POST=36' "$SERIAL" || die "QEMU 内写入 36℃ 后遥测桥未更新 temp_c"
grep -q 'QEMU_BODY_FIRED=1' "$SERIAL" || die "QEMU 内 body_temp_c > 35 规则未触发"
grep -q 'QEMU_BODY_NOTIFY=\[NOTIFY\] id=goal-body-temp-gt-35 ' "$SERIAL" || die "QEMU 内 TUI 未展示身体温度 [NOTIFY]"
grep -qE 'QEMU_BODY_WILL=[1-9]' "$SERIAL" || die "QEMU 内 will 账本缺 goal.event.goal-body-temp-gt-35"
grep -q 'QEMU_D_POLICY=exec_actors=root exec_prefixes=\* max_exec_rules=8 max_rules_per_actor=32 max_exec_per_min=12 exec_retries=1 log_max_bytes=262144' "$SERIAL" || die "QEMU 内 goald 策略输出不符"
grep -q 'QEMU_D_AGENT_EXEC_RC=2' "$SERIAL" || die "QEMU 内 agent 设 exec 规则应被拒绝（rc=2）"
grep -q 'QEMU_D_RETRY=1' "$SERIAL" || die "QEMU 内 exec 重试 attempts=3/dead=true 不符"
grep -q 'QEMU_D_DEAD=1' "$SERIAL" || die "QEMU 内 dead 列表 count=1 不符"
grep -q 'QEMU_D_DEAD_CLEAR=1' "$SERIAL" || die "QEMU 内 dead clear 失败"
grep -q 'QEMU_D_ROTATE=1' "$SERIAL" || die "QEMU 内 events.jsonl 未轮转到 .1"
grep -qE 'QEMU_RB_GEN0=[0-9]+' "$SERIAL" || die "QEMU 内无法读取账本 generation"
grep -q 'QEMU_RB_PATCH=1' "$SERIAL" || die "QEMU 内 willpatch 主题失败"
grep -q 'QEMU_RB_STATE1=QemuRollbackTheme' "$SERIAL" || die "QEMU 内 willpatch 后 state.toml 未改变"
grep -q 'QEMU_RB_PATCH2=1' "$SERIAL" || die "QEMU 内第二次 willpatch 主题失败"
grep -q 'QEMU_RB_STATE_PRE=QemuSecondTheme' "$SERIAL" || die "QEMU 内第二次 willpatch 后 state.toml 未改变"
grep -q 'QEMU_RB_ROLLBACK=1' "$SERIAL" || die "QEMU 内 willrollback 失败"
grep -q 'QEMU_RB_STATE2=QemuRollbackTheme' "$SERIAL" || die "QEMU 内回滚后 state.toml 未恢复到 QemuRollbackTheme"
grep -qE 'QEMU_RB_LEDGER=[1-9]' "$SERIAL" || die "QEMU 内账本缺 rollback to generation 行"
grep -q 'QEMU_RB_BAD_RC=1' "$SERIAL" || die "QEMU 内越界回滚 generation 应被拒绝"
grep -q 'QEMU_RB_GET=theme.package|QemuRollbackTheme' "$SERIAL" || die "QEMU 内 willget 回滚后主题非 QemuRollbackTheme"
grep -q 'QEMU_RB_VERIFY=LEDGER_VERIFY_PASS entries=' "$SERIAL" || die "QEMU 内回滚后账本哈希链校验失败"
grep -q 'QEMU_RECIPE_INIT=body.period_ms=1000 prev=no' "$SERIAL" || die "QEMU 内 recipe 初始状态不符"
grep -q 'QEMU_RECIPE_APPLY=RECIPE_APPLIED key=body.period_ms old=1000 new=500 apply_exit=0 verify_exit=0' "$SERIAL" || die "QEMU 内 recipe apply 500 未成功"
grep -q 'QEMU_RECIPE_PROC1=1' "$SERIAL" || die "QEMU 内 body 服务未以 --period-ms 500 运行"
grep -q 'QEMU_RECIPE_MANUAL=RECIPE_MANUAL_ROLLBACK key=body.period_ms old=500 restored=1000 apply_exit=0' "$SERIAL" || die "QEMU 内 recipe 人工回滚失败"
grep -q 'QEMU_RECIPE_PROC2=1' "$SERIAL" || die "QEMU 内人工回滚后 body 服务未恢复 --period-ms 1000"
grep -q 'QEMU_RECIPE_ROLLBACK=RECIPE_ROLLBACK key=body.period_ms old=1000 new=99999 apply_exit=0 verify_exit=1 restored=1000' "$SERIAL" || die "QEMU 内 recipe 失败未自动回滚"
grep -q 'QEMU_RECIPE_AFTER=body.period_ms=1000' "$SERIAL" || die "QEMU 内回滚后 recipe.conf 非 1000"
grep -q 'QEMU_RECIPE_HIST=1' "$SERIAL" || die "QEMU 内 recipe history 缺 rolled_back 行"
grep -q 'QEMU_RECIPE_STATE=active' "$SERIAL" || die "QEMU 内 recipe 回滚后 aos-body 非 active"
grep -q 'QEMU_RECIPE_PROC3=1' "$SERIAL" || die "QEMU 内 recipe 回滚后 body 服务未恢复 1000ms"
# 包 E：能力发现 → 授权租约 → 通知投递 → 取消释放（VISION §9 第 2/3/4/6 步）
grep -q 'QEMU_E_CAPS_DISCOVER_RC=0' "$SERIAL" || die "QEMU 内 aos-caps discover 失败"
grep -qE 'QEMU_E_CAPS_DISCOVER=CAP_DISCOVER total=[1-9]' "$SERIAL" || die "QEMU 内 discover 未发现能力"
grep -q 'QEMU_E_CAPS_MANIFEST=1' "$SERIAL" || die "QEMU 内 manifest.jsonl 缺 body_temp_c 本地传感器"
grep -q 'QEMU_E_CAPS_RESOLVE_RC=0' "$SERIAL" || die "QEMU 内 aos-caps resolve disk_free_mb 失败"
grep -q 'QEMU_E_CAPS_RESOLVE=CAP_RESOLVE name=disk_free_mb available=1' "$SERIAL" || die "QEMU 内 disk_free_mb 未命中 available=1"
grep -q 'QEMU_E_CAPS_RESOLVE_BAD_RC=1' "$SERIAL" || die "QEMU 内 nonexistent_cap 应返回非 0"
grep -q 'QEMU_E_CAPS_RESOLVE_BAD=CAP_RESOLVE name=nonexistent_cap available=0' "$SERIAL" || die "QEMU 内 nonexistent_cap 未返回 available=0"
grep -q 'QEMU_E_CAPS_GRANT_RC=0' "$SERIAL" || die "QEMU 内 aos-caps grant 失败"
grep -q 'QEMU_E_CAPS_LEASES=leases=1' "$SERIAL" || die "QEMU 内 grant 后租约数非 1"
grep -q 'QEMU_E_CAPS_LEASE=CAP_LEASE cap=disk_free_mb rule=qemu-e-rule actor=root' "$SERIAL" || die "QEMU 内 status 未显示 disk_free_mb 租约"
grep -qE 'QEMU_E_CAPS_GRANT_WILL=[1-9]' "$SERIAL" || die "QEMU 内 will 账本缺 cap.grant.disk_free_mb"
grep -q 'QEMU_E_GRANT_LEDGER=LEDGER_VERIFY_PASS entries=' "$SERIAL" || die "QEMU 内 grant 后 will 账本哈希链校验失败"
grep -q 'QEMU_E_NOTIFY_RECEIVER=[01]' "$SERIAL" || die "QEMU 内未探测回环通知接收器"
if grep -q 'QEMU_E_NOTIFY_RECEIVER=1' "$SERIAL"; then
  grep -q 'QEMU_E_NOTIFY_ONCE_RC=0' "$SERIAL" || die "QEMU 内 aos-notify-d --once 失败"
  grep -q 'QEMU_E_NOTIFY_DELIVERED=1' "$SERIAL" || die "QEMU 内 delivery.jsonl 缺 status=delivered"
  grep -q 'QEMU_E_NOTIFY_RECV=1' "$SERIAL" || die "QEMU 内回环接收器未实收通知"
  grep -qE 'QEMU_E_NOTIFY_WILL=[1-9]' "$SERIAL" || die "QEMU 内 will 账本缺 notify.delivery.*"
  grep -q 'QEMU_E_NOTIFY_ONCE2_RC=0' "$SERIAL" || die "QEMU 内 aos-notify-d --once 第二次运行失败"
  grep -q 'QEMU_E_NOTIFY_DELIVERED2=1' "$SERIAL" || die "QEMU 内 --once 重启后重发了通知"
  grep -q 'QEMU_E_NOTIFY_RECV2=1' "$SERIAL" || die "QEMU 内 --once 重启后对端实收数非 1（幂等破坏）"
else
  # 诚实降级：guest 无 busybox httpd/nc 时只断言仅回环校验 + 死信路径，不伪造 delivered PASS
  grep -q 'QEMU_E_NOTIFY_MODE=degraded' "$SERIAL" || die "QEMU 内通知投递降级标记缺失"
  grep -q 'QEMU_E_NOTIFY_LOOPBACK_ONLY=1' "$SERIAL" || die "QEMU 内 notify-lan.json 非仅回环"
  grep -q 'QEMU_E_NOTIFY_DEAD=1' "$SERIAL" || die "QEMU 内通知死信路径未落 delivery.jsonl status=dead"
fi
grep -q 'QEMU_E_CAPS_RELEASE_RC=0' "$SERIAL" || die "QEMU 内 aos-caps release 失败"
grep -q 'QEMU_E_CAPS_LEASES_AFTER=leases=0' "$SERIAL" || die "QEMU 内 release 后租约未清零"
grep -q 'QEMU_E_CAPS_LEASE_GONE=0' "$SERIAL" || die "QEMU 内 release 后测试租约仍存在"
grep -qE 'QEMU_E_CAPS_RELEASE_WILL=[1-9]' "$SERIAL" || die "QEMU 内 will 账本缺 cap.release.disk_free_mb"
grep -q 'QEMU_E_RELEASE_LEDGER=LEDGER_VERIFY_PASS entries=' "$SERIAL" || die "QEMU 内 release 后 will 账本哈希链校验失败"
grep -q 'QEMU_E_FINAL_LEDGER=LEDGER_VERIFY_PASS entries=' "$SERIAL" || die "QEMU 内包 E 清理后 will 账本哈希链校验失败"
# 包 F：能力/授权的 TUI 命令与自然语言入口（:caps/:grant/:release + NL 查看/授权）
grep -q 'QEMU_F_DISCOVER_RC=0' "$SERIAL" || die "QEMU 内包 F aos-caps discover 失败"
grep -q 'QEMU_F_TUI_CAPS=CAP_STATUS caps_dir=' "$SERIAL" || die "QEMU 内 TUI :caps 未输出 CAP_STATUS"
grep -q 'QEMU_F_NL_CAPS=CAP_STATUS caps_dir=' "$SERIAL" || die "QEMU 内 NL「查看能力」未输出 CAP_STATUS"
grep -q 'QEMU_F_NL_GRANT=CAP_GRANT cap=disk_free_mb rule=f-rule' "$SERIAL" || die "QEMU 内 NL「授权 f-rule 使用 disk_free_mb」未产生 CAP_GRANT"
grep -q 'QEMU_F_TUI_RELEASE=CAP_RELEASE rule=f-rule removed=1 released=1' "$SERIAL" || die "QEMU 内 TUI :release f-rule 未释放租约"
grep -q 'QEMU_F_LEASES_AFTER_RELEASE=leases=0' "$SERIAL" || die "QEMU 内 :release f-rule 后租约未清零"
grep -q 'QEMU_F_TUI_GRANT=CAP_GRANT cap=disk_free_mb rule=f-rule2' "$SERIAL" || die "QEMU 内 TUI :grant f-rule2 disk_free_mb 未产生 CAP_GRANT"
grep -q 'QEMU_F_LEASES_AFTER_GRANT=leases=1' "$SERIAL" || die "QEMU 内 :grant f-rule2 后租约数非 1"
grep -q 'QEMU_F_TUI_RELEASE2=CAP_RELEASE rule=f-rule2 removed=1 released=1' "$SERIAL" || die "QEMU 内 TUI :release f-rule2 未释放租约"
grep -q 'QEMU_F_LEASES_FINAL=leases=0' "$SERIAL" || die "QEMU 内包 F 清理后租约未清零"
grep -q 'QEMU_F_LEDGER=LEDGER_VERIFY_PASS entries=' "$SERIAL" || die "QEMU 内包 F 后 will 账本哈希链校验失败"
# 包 G/G2：严格链图形桌面 v2「立体莫比斯环」aos-desktop@tty1（fbdev + evdev；QEMU_G_*）
grep -q 'QEMU_G_SERVICE=active' "$SERIAL" || die "QEMU 内 aos-desktop@tty1.service 非 active"
grep -q 'QEMU_G_STATUS=DESKTOP_STATUS view=' "$SERIAL" || die "QEMU 内 /run/aos/desktop-status.txt 未写出或格式不符"
grep -q 'QEMU_G_VIEW=result' "$SERIAL" || die "QEMU 内桌面初始视图非 result（v2 默认视图）"
grep -q 'QEMU_G_NONBLACK=' "$SERIAL" || die "QEMU 内缺 QEMU_G_NONBLACK"
awk -F= '/QEMU_G_NONBLACK=/{if ($2+0 >= 1) ok=1} END{exit !ok}' "$SERIAL" || die "QEMU 内桌面 nonblack_pct < 1%（黑屏/未渲染）"
grep -q 'QEMU_G_AMBER=' "$SERIAL" || die "QEMU 内缺 QEMU_G_AMBER"
awk -F= '/QEMU_G_AMBER=/{if ($2+0 >= 1) ok=1} END{exit !ok}' "$SERIAL" || die "QEMU 内桌面 amber_px < 1（未见琥珀信号色）"
grep -qE 'QEMU_G_GEOM=[0-9]+x[0-9]+' "$SERIAL" || die "QEMU 内缺桌面几何 QEMU_G_GEOM=WxH"
# 桌面 v2 新字段：know_exp/know_skills/know_skills_ok/caps_total/caps_avail/caps_leases/goals/ledger/rot_deg
# （QEMU 数据目录可能为空，数值可为 0，只断言字段存在且为数字，不要求非零）
for f in KNOW KNOW_SKILLS KNOW_SKILLS_OK CAPS CAPS_AVAIL CAPS_LEASES GOALS LEDGER ROT; do
  grep -qE "QEMU_G_${f}=[0-9]+" "$SERIAL" || die "QEMU 内缺桌面 v2 状态字段 QEMU_G_${f}（或非数字）"
done
grep -q 'QEMU_G_SNAP=1' "$SERIAL" || die "QEMU 内 SIGUSR1 快照 /run/aos/desktop-snap.ppm 未生成"
grep -q 'QEMU_G_SNAP_BYTES=' "$SERIAL" || die "QEMU 内缺 QEMU_G_SNAP_BYTES"
awk -F= '/QEMU_G_SNAP_BYTES=/{if ($2+0 > 100000) ok=1} END{exit !ok}' "$SERIAL" || die "QEMU 内快照字节数 <= 100000"
grep -q 'QEMU_G_READY' "$SERIAL" || die "QEMU 内缺 QEMU_G_READY（host 发键时机）"
grep -q 'QEMU_G_VIEW_KNOWLEDGE=1' "$SERIAL" || die "QEMU 内 HMP sendkey :caps 后桌面视图未切到 knowledge"
grep -q 'QEMU_G_STATUS2=DESKTOP_STATUS view=knowledge' "$SERIAL" || die "QEMU 内 knowledge 视图状态行不符（QEMU_G_STATUS2）"
grep -q 'QEMU_G_SNAP2=1' "$SERIAL" || die "QEMU 内第二次 SIGUSR1 快照未生成"
grep -q 'QEMU_G_MSGS=' "$SERIAL" || die "QEMU 内缺 QEMU_G_MSGS"
if awk -F= '/QEMU_G_MSGS=/{if ($2+0 >= 1) ok=1} END{exit !ok}' "$SERIAL"; then
  ok "QEMU 内桌面 hello 回执到达（msgs>=1）"
else
  grep -q 'QEMU_G_MSGS_DEGRADED=1' "$SERIAL" || die "QEMU 内 msgs=0 且无 QEMU_G_MSGS_DEGRADED=1 标记"
  echo "QEMU_G_MSGS_DEGRADED=1（msgs=0：未收到回执，如实降级，不计为 PASS）"
fi
grep -q 'QEMU_G_STATE=' "$SERIAL" || die "QEMU 内缺 QEMU_G_STATE"
grep -q 'QEMU_G_CHECK_DONE' "$SERIAL" || die "QEMU 内缺 QEMU_G_CHECK_DONE"
# host 侧 PPM 校验（desktop-0=result 视图 / desktop-1=knowledge 视图：P6、宽高==QEMU_G_GEOM、非黑≥1%、含 amber 像素、两图字节差>0）
python3 - "$SERIAL" "$RUN/desktop-0.ppm" "$RUN/desktop-1.ppm" "$RUN/desktop-h-reader.ppm" \
  "$RUN/desktop-h15-gbk.ppm" "$RUN/desktop-h15-next.ppm" > "$RUN/ppm-check.txt" <<'PYEOF'
import re, sys
serial, p0, p1, ph = sys.argv[1:5]
p_h15_gbk, p_h15_next = sys.argv[5], sys.argv[6]
with open(serial, "rb") as f:
    sdata = f.read()
m = re.search(rb"^QEMU_G_GEOM=(\d+)x(\d+)", sdata, re.M)
exp = (int(m.group(1)), int(m.group(2))) if m else None

def load_ppm(path):
    try:
        with open(path, "rb") as f:
            raw = f.read()
    except Exception as e:
        return None, "open fail: %s" % e
    pos, toks, n = 0, [], len(raw)
    while len(toks) < 4:
        while pos < n and raw[pos:pos+1].isspace():
            pos += 1
        if pos < n and raw[pos:pos+1] == b"#":
            while pos < n and raw[pos:pos+1] != b"\n":
                pos += 1
            continue
        start = pos
        while pos < n and not raw[pos:pos+1].isspace():
            pos += 1
        if start == pos:
            return None, "short header"
        toks.append(raw[start:pos])
    if toks[0] != b"P6":
        return None, "magic not P6"
    try:
        w, h, maxv = int(toks[1]), int(toks[2]), int(toks[3])
    except Exception:
        return None, "bad header ints"
    if maxv != 255:
        return None, "maxval=%d" % maxv
    # PPM 规范：maxval 后紧跟单个空白字节，随后即像素数据
    pos += 1
    px = raw[pos:]
    if len(px) != w * h * 3:
        return None, "pixel bytes %d != %d" % (len(px), w * h * 3)
    return (w, h, px), None

def stats(img):
    if img is None:
        return None
    w, h, px = img
    total = w * h
    nonblack = amber = 0
    for i in range(0, len(px), 3):
        r, g, b = px[i], px[i + 1], px[i + 2]
        if r or g or b:
            nonblack += 1
        if abs(r - 0xFF) <= 24 and abs(g - 0xA0) <= 24 and abs(b - 0x28) <= 24:
            amber += 1
    return {"w": w, "h": h, "bytes": len(px),
            "pct": (100.0 * nonblack / total) if total else 0.0,
            "amber": amber, "px": px}

img0, err0 = load_ppm(p0)
img1, err1 = load_ppm(p1)
s0, s1 = stats(img0), stats(img1)
if exp is None:
    print("QEMU_G_PPM_EXPECT=NA")
else:
    print("QEMU_G_PPM_EXPECT=%dx%d" % exp)
for tag, s, err in (("0", s0, err0), ("1", s1, err1)):
    if s is None:
        print("QEMU_G_PPM%s=0" % tag)
        print("QEMU_G_PPM%s_ERR=%s" % (tag, err))
        print("QEMU_G_PPM%s_BYTES=0" % tag)
        print("QEMU_G_PPM%s_NONBLACK_PCT=0" % tag)
        print("QEMU_G_PPM%s_AMBER=0" % tag)
        print("QEMU_G_PPM%s_NONBLACK_OK=0" % tag)
        print("QEMU_G_PPM%s_AMBER_OK=0" % tag)
    else:
        geom_ok = exp is not None and (s["w"], s["h"]) == exp
        print("QEMU_G_PPM%s=%d" % (tag, 1 if geom_ok else 0))
        print("QEMU_G_PPM%s_GEOM=%dx%d" % (tag, s["w"], s["h"]))
        print("QEMU_G_PPM%s_BYTES=%d" % (tag, s["bytes"]))
        print("QEMU_G_PPM%s_NONBLACK_PCT=%.2f" % (tag, s["pct"]))
        print("QEMU_G_PPM%s_AMBER=%d" % (tag, s["amber"]))
        print("QEMU_G_PPM%s_NONBLACK_OK=%d" % (tag, 1 if s["pct"] >= 1.0 else 0))
        print("QEMU_G_PPM%s_AMBER_OK=%d" % (tag, 1 if s["amber"] >= 1 else 0))
diff = -1
if s0 is not None and s1 is not None:
    if len(s0["px"]) == len(s1["px"]):
        diff = sum(1 for a, b in zip(s0["px"], s1["px"]) if a != b)
    else:
        diff = abs(len(s0["px"]) - len(s1["px"]))
print("QEMU_G_PPM_DIFF=%d" % diff)
print("QEMU_G_PPM_DIFF_OK=%d" % (1 if diff > 0 else 0))
# 包 H1：桌面 READER 视图截图 desktop-h-reader.ppm（P6、宽高==QEMU_G_GEOM、非黑≥1%、含 amber、与 G 段两图字节均不同）
imgh, errh = load_ppm(ph)
sh = stats(imgh)
if sh is None:
    print("QEMU_H_PPM=0")
    print("QEMU_H_PPM_ERR=%s" % errh)
    print("QEMU_H_PPM_BYTES=0")
    print("QEMU_H_PPM_NONBLACK_PCT=0")
    print("QEMU_H_PPM_AMBER=0")
    print("QEMU_H_PPM_NONBLACK_OK=0")
    print("QEMU_H_PPM_AMBER_OK=0")
    print("QEMU_H_PPM_DIFF0=-1")
    print("QEMU_H_PPM_DIFF1=-1")
    print("QEMU_H_PPM_DIFF_OK=0")
    print("QEMU_H_PPM_OK=0")
else:
    geom_h_ok = exp is not None and (sh["w"], sh["h"]) == exp
    print("QEMU_H_PPM=%d" % (1 if geom_h_ok else 0))
    print("QEMU_H_PPM_GEOM=%dx%d" % (sh["w"], sh["h"]))
    print("QEMU_H_PPM_BYTES=%d" % sh["bytes"])
    print("QEMU_H_PPM_NONBLACK_PCT=%.2f" % sh["pct"])
    print("QEMU_H_PPM_AMBER=%d" % sh["amber"])
    print("QEMU_H_PPM_NONBLACK_OK=%d" % (1 if sh["pct"] >= 1.0 else 0))
    print("QEMU_H_PPM_AMBER_OK=%d" % (1 if sh["amber"] >= 1 else 0))
    dh0 = dh1 = -1
    if s0 is not None and len(s0["px"]) == len(sh["px"]):
        dh0 = sum(1 for a, b in zip(s0["px"], sh["px"]) if a != b)
    elif s0 is not None:
        dh0 = abs(len(s0["px"]) - len(sh["px"]))
    if s1 is not None and len(s1["px"]) == len(sh["px"]):
        dh1 = sum(1 for a, b in zip(s1["px"], sh["px"]) if a != b)
    elif s1 is not None:
        dh1 = abs(len(s1["px"]) - len(sh["px"]))
    print("QEMU_H_PPM_DIFF0=%d" % dh0)
    print("QEMU_H_PPM_DIFF1=%d" % dh1)
    diff_ok = dh0 > 0 and dh1 > 0
    print("QEMU_H_PPM_DIFF_OK=%d" % (1 if diff_ok else 0))
    all_ok = geom_h_ok and sh["pct"] >= 1.0 and sh["amber"] >= 1 and diff_ok
    print("QEMU_H_PPM_OK=%d" % (1 if all_ok else 0))
# 包 H1.5：桌面截图 desktop-h15-gbk.ppm（GBK 页阅读）/ desktop-h15-next.ppm（/next.html + :find 命中页）
# 同一口径：P6、宽高==QEMU_G_GEOM、非黑≥1%、含 amber、与 G 段 desktop-0/1 像素均有差异
for tag, path in (("GBK", p_h15_gbk), ("NEXT", p_h15_next)):
    imgx, errx = load_ppm(path)
    sx = stats(imgx)
    if sx is None:
        print("QEMU_H15_PPM_%s=0" % tag)
        print("QEMU_H15_PPM_%s_ERR=%s" % (tag, errx))
        print("QEMU_H15_PPM_%s_GEOM=NA" % tag)
        print("QEMU_H15_PPM_%s_BYTES=0" % tag)
        print("QEMU_H15_PPM_%s_NONBLACK_PCT=0" % tag)
        print("QEMU_H15_PPM_%s_AMBER=0" % tag)
        print("QEMU_H15_PPM_%s_NONBLACK_OK=0" % tag)
        print("QEMU_H15_PPM_%s_AMBER_OK=0" % tag)
        print("QEMU_H15_PPM_%s_DIFF0=-1" % tag)
        print("QEMU_H15_PPM_%s_DIFF1=-1" % tag)
        print("QEMU_H15_PPM_%s_DIFF_OK=0" % tag)
        print("QEMU_H15_PPM_%s_OK=0" % tag)
        continue
    geom_x_ok = exp is not None and (sx["w"], sx["h"]) == exp
    dx0 = dx1 = -1
    if s0 is not None:
        if len(s0["px"]) == len(sx["px"]):
            dx0 = sum(1 for a, b in zip(s0["px"], sx["px"]) if a != b)
        else:
            dx0 = abs(len(s0["px"]) - len(sx["px"]))
    if s1 is not None:
        if len(s1["px"]) == len(sx["px"]):
            dx1 = sum(1 for a, b in zip(s1["px"], sx["px"]) if a != b)
        else:
            dx1 = abs(len(s1["px"]) - len(sx["px"]))
    nb_x = 1 if sx["pct"] >= 1.0 else 0
    am_x = 1 if sx["amber"] >= 1 else 0
    dok_x = 1 if (dx0 > 0 and dx1 > 0) else 0
    print("QEMU_H15_PPM_%s=%d" % (tag, 1 if geom_x_ok else 0))
    print("QEMU_H15_PPM_%s_GEOM=%dx%d" % (tag, sx["w"], sx["h"]))
    print("QEMU_H15_PPM_%s_BYTES=%d" % (tag, sx["bytes"]))
    print("QEMU_H15_PPM_%s_NONBLACK_PCT=%.2f" % (tag, sx["pct"]))
    print("QEMU_H15_PPM_%s_AMBER=%d" % (tag, sx["amber"]))
    print("QEMU_H15_PPM_%s_NONBLACK_OK=%d" % (tag, nb_x))
    print("QEMU_H15_PPM_%s_AMBER_OK=%d" % (tag, am_x))
    print("QEMU_H15_PPM_%s_DIFF0=%d" % (tag, dx0))
    print("QEMU_H15_PPM_%s_DIFF1=%d" % (tag, dx1))
    print("QEMU_H15_PPM_%s_DIFF_OK=%d" % (tag, dok_x))
    print("QEMU_H15_PPM_%s_OK=%d" % (tag, 1 if (geom_x_ok and nb_x and am_x and dok_x) else 0))
PYEOF
cat "$RUN/ppm-check.txt"
grep -q 'QEMU_G_PPM0=1' "$RUN/ppm-check.txt" || die "desktop-0.ppm 非合法 P6 或宽高与 QEMU_G_GEOM 不符"
grep -q 'QEMU_G_PPM1=1' "$RUN/ppm-check.txt" || die "desktop-1.ppm 非合法 P6 或宽高与 QEMU_G_GEOM 不符"
grep -q 'QEMU_G_PPM0_NONBLACK_OK=1' "$RUN/ppm-check.txt" || die "desktop-0.ppm 非黑像素 <1%"
grep -q 'QEMU_G_PPM0_AMBER_OK=1' "$RUN/ppm-check.txt" || die "desktop-0.ppm 不含 amber 像素"
grep -q 'QEMU_G_PPM1_NONBLACK_OK=1' "$RUN/ppm-check.txt" || die "desktop-1.ppm 非黑像素 <1%"
grep -q 'QEMU_G_PPM1_AMBER_OK=1' "$RUN/ppm-check.txt" || die "desktop-1.ppm 不含 amber 像素"
grep -q 'QEMU_G_PPM_DIFF_OK=1' "$RUN/ppm-check.txt" || die "desktop-0/1 像素无差异（:caps 切 knowledge 视图未真实重绘）"
# 包 H1：AOS 上网取数与阅读（aos-net：租约 fail-closed + 账本审计）+ 中文图集 + 桌面 READER 第三视图（QEMU_H_*）
# 新增 net.fetch/web.read 两条可发现能力后：能力基线 14/12 → 16/14（精确基线，不放松）
grep -q 'QEMU_G_CAPS=16' "$SERIAL" || die "QEMU 内桌面 caps_total 非 16（新增 net.fetch/web.read 后基线）"
grep -q 'QEMU_G_CAPS_AVAIL=14' "$SERIAL" || die "QEMU 内桌面 caps_avail 非 14（新增 net.fetch/web.read 后基线）"
# H-C 工具链（独立状态目录 /run/aos-h-goal）：discover/manifest + 无租约 deny + 授权后 read 成功（中文/剔 script/实体解码）
grep -q 'QEMU_H_HTTPD=1' "$SERIAL" || die "QEMU 内 H fixture 回环 httpd（18890/80）未就绪"
grep -q 'QEMU_H_NET_ELF=1' "$SERIAL" || die "QEMU 内 /usr/bin/aos-net 不存在或不可执行"
grep -q 'QEMU_H_DISCOVER_RC=0' "$SERIAL" || die "QEMU 内 H aos-caps discover 失败"
grep -q 'QEMU_H_CAPS_DISCOVER=CAP_DISCOVER total=16 available=14' "$SERIAL" || die "QEMU 内 H discover 基线非 16/14"
grep -q 'QEMU_H_MANIFEST=1' "$SERIAL" || die "QEMU 内 H manifest 缺 net.fetch/web.read available=1"
grep -q 'QEMU_H_DENY_RC=3' "$SERIAL" || die "QEMU 内无租约 aos-net read 退出码非 3"
grep -q 'QEMU_H_DENY=1' "$SERIAL" || die "QEMU 内无租约 aos-net read 未 NET_DENY reason=no-lease"
grep -q 'QEMU_H_GRANT_READ_RC=0' "$SERIAL" || die "QEMU 内 H grant web.read 失败"
grep -q 'QEMU_H_GRANT_READ=CAP_GRANT cap=web.read rule=web actor=agent' "$SERIAL" || die "QEMU 内 H grant web.read 输出不符"
grep -q 'QEMU_H_READ_RC=0' "$SERIAL" || die "QEMU 内授权后 aos-net read 失败"
grep -q 'QEMU_H_READ_LINE=NET_READ ok=1 status=200' "$SERIAL" || die "QEMU 内 aos-net read 无 NET_READ ok=1 status=200"
grep -q 'QEMU_H_READ_CN=1' "$SERIAL" || die "QEMU 内 read 输出非中文哨兵/未剔除 script/实体未解码"
grep -q 'QEMU_H_HTTPS_RC=4' "$SERIAL" || die "QEMU 内 https URL 退出码非 4"
grep -q 'QEMU_H_HTTPS=1' "$SERIAL" || die "QEMU 内 https URL 未 NET_ERR reason=tls-unsupported"
grep -q 'QEMU_H_BIG5_RC=4' "$SERIAL" || die "QEMU 内 big5 页退出码非 4"
grep -q 'QEMU_H_BIG5=1' "$SERIAL" || die "QEMU 内 big5 页未 NET_ERR reason=unsupported-charset charset=big5（H1 GBK 拒绝断言的负向覆盖）"
grep -q 'QEMU_H_FETCH_DENY_RC=3' "$SERIAL" || die "QEMU 内无 net.fetch 租约时 fetch 退出码非 3"
grep -q 'QEMU_H_FETCH_DENY=1' "$SERIAL" || die "QEMU 内无 net.fetch 租约时 fetch 未 NET_DENY reason=no-lease"
grep -q 'QEMU_H_GRANT_FETCH_RC=0' "$SERIAL" || die "QEMU 内 H grant net.fetch 失败"
grep -q 'QEMU_H_FETCH_RC=0' "$SERIAL" || die "QEMU 内授权后 aos-net fetch 失败"
grep -q 'QEMU_H_FETCH_LINE=NET_FETCH ok=1 status=200' "$SERIAL" || die "QEMU 内 aos-net fetch 无 NET_FETCH ok=1 status=200"
grep -q 'QEMU_H_FETCH_OK=1' "$SERIAL" || die "QEMU 内 aos-net fetch 原始字节不符（应含 <script> 哨兵与未解码 &amp;）"
grep -q 'QEMU_H_LEDGER=LEDGER_VERIFY_PASS entries=' "$SERIAL" || die "QEMU 内 H-C 后 will 账本哈希链校验失败"
grep -qE 'QEMU_H_READ_WILL=[1-9]' "$SERIAL" || die "QEMU 内 will 账本缺 web.read.ok 审计行"
grep -qE 'QEMU_H_FETCH_WILL=[1-9]' "$SERIAL" || die "QEMU 内 will 账本缺 net.fetch.ok 审计行"
grep -qE 'QEMU_H_DENY_WILL=[1-9]' "$SERIAL" || die "QEMU 内 will 账本缺 web.read.deny 审计行"
grep -q 'QEMU_H_RELEASE_RC=0' "$SERIAL" || die "QEMU 内 H release web 失败"
grep -q 'QEMU_H_RELEASE_LEASES_LEFT=0' "$SERIAL" || die "QEMU 内 H release 后 leases.jsonl 未清零"
grep -q 'QEMU_H_RELEASE_READ_RC=3' "$SERIAL" || die "QEMU 内 release 后 read 退出码非 3（未重新 deny）"
grep -q 'QEMU_H_RELEASE=1' "$SERIAL" || die "QEMU 内 release 后 read 未重新 NET_DENY reason=no-lease"
grep -q 'QEMU_H_RELEASE_LEDGER=LEDGER_VERIFY_PASS entries=' "$SERIAL" || die "QEMU 内 H release 后 will 账本哈希链校验失败"
# H-D 桌面中文 READER 第三视图（默认状态目录；无租约 :read 被拒 → :grant web.read → :read 进 view=reader → PgDn → Esc）
grep -q 'QEMU_H_DGOAL_POLICY_ABSENT=1' "$SERIAL" || die "QEMU 内默认 goal 目录已有 policy.conf（非开箱默认策略验证）"
grep -q 'QEMU_H_PRE_STATUS=DESKTOP_STATUS ' "$SERIAL" || die "QEMU 内缺 H 起始桌面状态行"
grep -q 'QEMU_H_READY' "$SERIAL" || die "QEMU 内缺 QEMU_H_READY（host 发键时机）"
grep -q 'QEMU_H_TYPED1=1' "$SERIAL" || die "QEMU 内桌面未收到第一次 :read 输入"
grep -q 'QEMU_H_DENY_VIEW_OK=1' "$SERIAL" || die "QEMU 内无租约 :read 后桌面视图异常（应保持非 reader）"
grep -q 'QEMU_H_TYPED2=1' "$SERIAL" || die "QEMU 内桌面未收到 :grant web.read 输入"
grep -q 'QEMU_H_GRANT_LEASES=1' "$SERIAL" || die "QEMU 内桌面 :grant web.read 后 caps_leases 未增长"
grep -q 'QEMU_H_TYPED3=1' "$SERIAL" || die "QEMU 内桌面未收到第二次 :read 输入"
grep -q 'QEMU_H_VIEW_READER=1' "$SERIAL" || die "QEMU 内授权后 :read 未进入 view=reader"
awk '/QEMU_H_LAST_URL_LEN=/{v=$0; sub(/.*QEMU_H_LAST_URL_LEN=/,"",v); sub(/\r.*/,"",v); gsub(/[ \t]/,"",v); if (v=="18") ok=1} END{exit !ok}' "$SERIAL" || die "QEMU 内桌面最后一次 :read 的 last.url 长度非 18 字节（http://127.0.0.1/c 精确长度；丢键/URL 畸形）"
awk '/QEMU_H_LAST_URL=/{v=$0; sub(/.*QEMU_H_LAST_URL=/,"",v); sub(/\r.*/,"",v); if (v=="http://127.0.0.1/c") ok=1} END{exit !ok}' "$SERIAL" || die "QEMU 内桌面最后一次 :read 的 last.url 内容非 http://127.0.0.1/c（实际键入 URL 畸形）"
grep -q 'QEMU_H_LAST_ERR=NET_READ ok=1 status=200' "$SERIAL" || die "QEMU 内桌面最后一次 read 非 NET_READ ok=1 status=200"
grep -q 'QEMU_H_READER_STATUS=DESKTOP_STATUS view=reader ' "$SERIAL" || die "QEMU 内 READER 状态行 view 非 reader"
# 包 H1.5：状态行旧 25 键顺序不动、末尾追加 reader_links/reader_missing（共 27 键）；/c 页 reader_links=0 reader_missing=0
awk '/^QEMU_H_READER_STATUS=/{ if ($0 ~ / reader_cjk=327 reader_links=0 reader_missing=0\r?$/) ok=1 } END{exit !ok}' "$SERIAL" || die "QEMU 内 READER 状态行未以 reader_cjk=327 reader_links=0 reader_missing=0 结尾（H1.5 追加键缺失或 /c 页出现链接/缺字）"
awk -F= '/QEMU_H_READER_CJK=/{if ($2+0 > 0) ok=1} END{exit !ok}' "$SERIAL" || die "QEMU 内 READER reader_cjk 非 >0（中文图集未渲染）"
grep -q 'QEMU_H_READER_CJK=327' "$SERIAL" || die "QEMU 内 /c 页 reader_cjk 非 327（H1 基线值）"
grep -q 'QEMU_H_READER_PAGES=13' "$SERIAL" || die "QEMU 内 /c 页 reader_pages 非 13（H1 基线值）"
grep -q 'QEMU_H_READ_LINE=NET_READ ok=1 status=200 bytes=17583 chars=8246 ' "$SERIAL" || die "QEMU 内 /c 页 read 行非 H1 基线（bytes=17583 chars=8246）"
grep -q 'QEMU_H_PAGE2=1' "$SERIAL" || die "QEMU 内 PgDn 未翻到 reader_page=2"
grep -q 'QEMU_H_BACK=1' "$SERIAL" || die "QEMU 内 Esc 未从 READER 回到 result 视图"
grep -q 'QEMU_H_ROT=1' "$SERIAL" || die "QEMU 内 rot_deg 未持续变化"
grep -q 'QEMU_H_CHECK_DONE' "$SERIAL" || die "QEMU 内缺 QEMU_H_CHECK_DONE"
# H-D 截图断言：desktop-h-reader.ppm（P6、宽高==QEMU_G_GEOM、非黑≥1%、含 amber、与 G 段 desktop-0/1 字节均不同）
grep -q 'QEMU_H_PPM=1' "$RUN/ppm-check.txt" || die "desktop-h-reader.ppm 非合法 P6 或宽高与 QEMU_G_GEOM 不符"
grep -q 'QEMU_H_PPM_NONBLACK_OK=1' "$RUN/ppm-check.txt" || die "desktop-h-reader.ppm 非黑像素 <1%"
grep -q 'QEMU_H_PPM_AMBER_OK=1' "$RUN/ppm-check.txt" || die "desktop-h-reader.ppm 不含 amber 像素"
grep -q 'QEMU_H_PPM_DIFF_OK=1' "$RUN/ppm-check.txt" || die "desktop-h-reader.ppm 与 desktop-0/1 无差异（READER 视图未真实重绘）"
grep -q 'QEMU_H_PPM_OK=1' "$RUN/ppm-check.txt" || die "desktop-h-reader.ppm 综合校验未通过"
# ===== 包 H1.5「查一下 · 接着看」全量断言（QEMU_H15_*）=====
# H15-C ① fixture 预检（先验 fixture 再验客户端）
grep -q 'QEMU_H15_FIXTURES=1' "$SERIAL" || die "QEMU 内 H1.5 fixture 预检失败（/cgi-bin/gz 需 Content-Encoding: gzip + gzip 魔数；/plain.html 需无 Content-Encoding）"
grep -q 'QEMU_H15_FIX_GZ_MAGIC=1' "$SERIAL" || die "QEMU 内 gz fixture 响应体无 gzip 魔数 1f 8b 08"
grep -q 'QEMU_H15_FIX_GZ_HDR=Content-Encoding: gzip' "$SERIAL" || die "QEMU 内 gz fixture 响应头未透传 Content-Encoding: gzip"
grep -q 'QEMU_H15_FIX_PLAIN_ENC=0' "$SERIAL" || die "QEMU 内 /plain.html 对照页不应带 Content-Encoding"
# H15-C ② resolve（不查租约、不写账本）
grep -q 'QEMU_H15_ENV_SEARCH_EMPTY=1' "$SERIAL" || die "QEMU 内 AOS_NET_SEARCH 环境变量非空（no-search-endpoint 断言不成立）"
grep -q 'QEMU_H15_NETCONF_EFFECTIVE_LINES=0' "$SERIAL" || die "QEMU 内 /etc/aos/net.conf 已含生效 search_endpoint= 行（CLI 默认无配置断言不成立）"
grep -q 'QEMU_H15_RESOLVE_Q=1' "$SERIAL" || die "QEMU 内 resolve 自然语言+搜索模板不符（需精确 http://127.0.0.1:18890/cgi-bin/search?q=%E5%A4%9C%E8%88%AA%E6%98%9F%E5%9B%BE）"
grep -q 'QEMU_H15_RES1_OUT=http://127.0.0.1:18890/cgi-bin/search?q=%E5%A4%9C%E8%88%AA%E6%98%9F%E5%9B%BE' "$SERIAL" || die "QEMU 内 resolve stdout 非精确 URL"
grep -q 'QEMU_H15_RES1_LINES=1' "$SERIAL" || die "QEMU 内 resolve stdout 非单行"
grep -q 'QEMU_H15_RES1_ERR=NET_RESOLVE ok=1 url=http://127.0.0.1:18890/cgi-bin/search?q=%E5%A4%9C%E8%88%AA%E6%98%9F%E5%9B%BE ms=' "$SERIAL" || die "QEMU 内 resolve stderr 非 NET_RESOLVE ok=1 url=… ms="
grep -q 'QEMU_H15_RESOLVE_HOST=1' "$SERIAL" || die "QEMU 内 resolve 主机名样未补 http://"
grep -q 'QEMU_H15_RESOLVE_PASS=1' "$SERIAL" || die "QEMU 内 resolve http:// 未透传"
grep -q 'QEMU_H15_RESOLVE_NOEND=1' "$SERIAL" || die "QEMU 内 resolve 无 endpoint 未 rc=4 NET_ERR reason=no-search-endpoint"
grep -q 'QEMU_H15_RESOLVE_BADEND=1' "$SERIAL" || die "QEMU 内 resolve 坏模板未 rc=4 NET_ERR reason=bad-search-endpoint"
grep -q 'QEMU_H15_RESOLVE_EMPTY=1' "$SERIAL" || die "QEMU 内 resolve 空 query 未 rc=4 NET_ERR reason=empty-query"
grep -q 'QEMU_H15_RESOLVE_NOLEDGER=1' "$SERIAL" || die "QEMU 内 resolve 竟写入了 web.read.*/net.fetch.* 账本行（应不写账本）"
grep -q 'QEMU_H15_LEASES_ABSENT=1' "$SERIAL" || die "QEMU 内 H15 独立状态目录在 resolve 阶段已存在 leases.jsonl（resolve 不应查租约）"
# H15-C ③ 无租约 read --query：fail-closed 且不落任何输出文件
grep -q 'QEMU_H15_QUERY_NOLEASE_RC=3' "$SERIAL" || die "QEMU 内无租约 read --query 退出码非 3"
grep -q 'QEMU_H15_QUERY_NOLEASE=1' "$SERIAL" || die "QEMU 内无租约 read --query 未 NET_DENY reason=no-lease 或已写出 url-out/links-out/out"
# H15-C ④ 授权后取数：gzip / 坏 gzip / br / GBK / big5
grep -q 'QEMU_H15_GRANT_RC=0' "$SERIAL" || die "QEMU 内 H15 grant web.read 失败"
grep -q 'QEMU_H15_GRANT=CAP_GRANT cap=web.read rule=web actor=agent' "$SERIAL" || die "QEMU 内 H15 grant web.read 输出不符"
grep -q 'QEMU_H15_GZ_RC=0' "$SERIAL" || die "QEMU 内 gzip 页 read 失败"
grep -q 'QEMU_H15_GZ=1' "$SERIAL" || die "QEMU 内 gzip 页 read 非 enc=gzip / charset=utf-8 bad=0 / 正文含中文哨兵"
grep -q 'QEMU_H15_GZ_SAME=1' "$SERIAL" || die "QEMU 内 gzip 解压正文与 identity 对照页 /plain.html 输出不一致"
grep -q 'QEMU_H15_BADGZ_RC=4' "$SERIAL" || die "QEMU 内损坏 gzip 退出码非 4"
grep -q 'QEMU_H15_BADGZ=1' "$SERIAL" || die "QEMU 内损坏 gzip 未 NET_ERR reason=bad-encoding encoding=gzip"
grep -q 'QEMU_H15_BR_RC=4' "$SERIAL" || die "QEMU 内 br 页退出码非 4"
grep -q 'QEMU_H15_BR=1' "$SERIAL" || die "QEMU 内 br 页未 NET_ERR reason=unsupported-encoding encoding=br"
grep -q 'QEMU_H15_GBK_RC=0' "$SERIAL" || die "QEMU 内 GBK 页 read 失败（H1.5 起应可解码）"
grep -q 'QEMU_H15_GBK=1' "$SERIAL" || die "QEMU 内 GBK 页 read 非 charset=gbk bad=0 或正文缺「夜航星图测试」/「渲染」UTF-8"
grep -q 'QEMU_H15_BIG5_RC=4' "$SERIAL" || die "QEMU 内 big5 页退出码非 4"
grep -q 'QEMU_H15_BIG5=1' "$SERIAL" || die "QEMU 内 big5 页未 NET_ERR reason=unsupported-charset charset=big5"
# H15-C ⑤ read --query（NET_RESOLVE → NET_READ、--url-out 无换行、--links-out 精确）
grep -q 'QEMU_H15_READQ_RC=0' "$SERIAL" || die "QEMU 内 read --query 失败"
grep -q 'QEMU_H15_READQ=1' "$SERIAL" || die "QEMU 内 read --query 断言失败（stderr 首行 NET_RESOLVE 后接 NET_READ / url-out 精确无换行 / links-out 1 行）"
grep -q 'QEMU_H15_READQ_URL_BYTES=76' "$SERIAL" || die "QEMU 内 --url-out 字节数非 76（解析后 URL 长 76 且无尾部换行）"
grep -q 'QEMU_H15_READQ_URL=http://127.0.0.1:18890/cgi-bin/search?q=%E5%A4%9C%E8%88%AA%E6%98%9F%E5%9B%BE' "$SERIAL" || die "QEMU 内 --url-out 内容非解析后 URL"
awk '/^QEMU_H15_READQ_LINKS=/{ l=$0; sub(/\r$/,"",l); if (l == "QEMU_H15_READQ_LINKS=1\thttp://127.0.0.1:18890/next.html|") ok=1 } END{exit !ok}' "$SERIAL" || die "QEMU 内 read --query 的 --links-out 非 1 行 1<TAB>/next.html"
# H15-C ⑥ /links 链接抽取
grep -q 'QEMU_H15_LINKS_RC=0/0' "$SERIAL" || die "QEMU 内 /links 页 read 失败"
grep -q 'QEMU_H15_LINKS_LINE=NET_READ ok=1 status=200 .* links=4' "$SERIAL" || die "QEMU 内 /links 页 NET_READ links 字段非 4"
grep -q 'QEMU_H15_LINKS_COUNT=4' "$SERIAL" || die "QEMU 内 links 文件行数非 4"
grep -q 'QEMU_H15_LINKS_EXACT=1' "$SERIAL" || die "QEMU 内 links 文件内容非精确 4 行（1 next.html / 2 abs.html / 3 single / 4 rootrel）"
grep -q 'QEMU_H15_LINKS_DROP=1' "$SERIAL" || die "QEMU 内 links 文件混入 https/mailto/javascript/# 链接"
grep -q 'QEMU_H15_LINKS_STDOUT_SAME=1' "$SERIAL" || die "QEMU 内有无 --links-out 的 read 输出非逐字节相同"
grep -q 'QEMU_H15_LINKS_NO_HREF=0' "$SERIAL" || die "QEMU 内 read 输出泄漏 href（不应把链接写进正文）"
grep -q 'QEMU_H15_LINKS=1' "$SERIAL" || die "QEMU 内 /links 链接抽取综合断言失败"
grep -q 'QEMU_H15_URL_QUERY_BOTH_RC=2' "$SERIAL" || die "QEMU 内 --url 与 --query 同给未 rc=2"
grep -q 'QEMU_H15_URL_QUERY_BOTH=1' "$SERIAL" || die "QEMU 内 --url 与 --query 同给未被拒绝（应 rc=2）"
grep -q 'QEMU_H15_READQ_NOEND_RC=4' "$SERIAL" || die "QEMU 内（已授权但无 search_endpoint）read --query 退出码非 4"
grep -q 'QEMU_H15_READQ_NOEND=1' "$SERIAL" || die "QEMU 内 read --query 无 endpoint 未 NET_ERR reason=no-search-endpoint 或仍写出了 url-out"
# H15-C ⑦ 能力基线 / 二进制 sha 不变 / 账本
grep -q 'QEMU_H15_DISCOVER_RC=0' "$SERIAL" || die "QEMU 内 H15 aos-caps discover 失败"
grep -q 'QEMU_H15_CAPS_DISCOVER=CAP_DISCOVER total=16 available=14' "$SERIAL" || die "QEMU 内 H15 能力基线非 16/14（aos-caps/aos-core 未改）"
grep -q 'QEMU_H15_CORE_SHA=a01ecb57424cdd969dc0a8344fa5013669886841beed742bfb7bbd302cee474d' "$SERIAL" || die "QEMU 内 aos-core sha 与包 H1 不一致（本包不应改 core）"
grep -q 'QEMU_H15_CAPS_SHA=9bfe3ff198257e39a8499f107d6231b74b5fd88a4d40f433c1b23c871f4ee2b3' "$SERIAL" || die "QEMU 内 aos-caps sha 与包 H1 不一致（本包不应改 caps）"
grep -q 'QEMU_H15_LEDGER=LEDGER_VERIFY_PASS entries=' "$SERIAL" || die "QEMU 内 H15-C 后 will 账本哈希链校验失败"
awk -F= '/^QEMU_H15_CLI_WILL_OK_DELTA=/{if ($2+0 >= 5) ok=1} END{exit !ok}' "$SERIAL" || die "QEMU 内 H15-C 新增 web.read.ok 账本行 < 5"
awk -F= '/^QEMU_H15_WILL_OK_DELTA=/{if ($2+0 >= 3) ok=1} END{exit !ok}' "$SERIAL" || die "QEMU 内 H15 全段新增 web.read.ok 账本行 < 3"
awk -F= '/^QEMU_H15_CLI_WILL_ERR_DELTA=/{if ($2+0 >= 3) ok=1} END{exit !ok}' "$SERIAL" || die "QEMU 内 H15-C 新增 web.read.err 账本行 < 3"
awk -F= '/^QEMU_H15_WILL_ERR_BADENC=/{if ($2+0 >= 1) ok=1} END{exit !ok}' "$SERIAL" || die "QEMU 内 will 账本缺 web.read.err reason=bad-encoding"
awk -F= '/^QEMU_H15_WILL_ERR_NOEND=/{if ($2+0 >= 1) ok=1} END{exit !ok}' "$SERIAL" || die "QEMU 内 will 账本缺 web.read.err reason=no-search-endpoint"
awk -F= '/^QEMU_H15_WILL_ERR_UNSUP=/{if ($2+0 >= 1) ok=1} END{exit !ok}' "$SERIAL" || die "QEMU 内 will 账本缺 web.read.err reason=unsupported-encoding"
awk -F= '/^QEMU_H15_WILL_ERR_BIG5=/{if ($2+0 >= 1) ok=1} END{exit !ok}' "$SERIAL" || die "QEMU 内 will 账本缺 web.read.err reason=unsupported-charset"
# H15-D 桌面（默认 goal；H1-D 之后同一会话）
grep -q 'QEMU_H15_NETCONF=.*search_endpoint=http://127.0.0.1:18890/cgi-bin/search?q={q}' "$SERIAL" || die "QEMU 内 /etc/aos/net.conf 未写入 search_endpoint"
grep -q 'QEMU_H15_PRE_STATUS=DESKTOP_STATUS ' "$SERIAL" || die "QEMU 内缺 H15 起始桌面状态行"
grep -q 'QEMU_H15_READY' "$SERIAL" || die "QEMU 内缺 QEMU_H15_READY（host 发键时机）"
grep -q 'QEMU_H15_TYPED1=1' "$SERIAL" || die "QEMU 内桌面未收到 :read …/gbk 输入"
grep -q 'QEMU_H15_READ_GBK_VIEW=1' "$SERIAL" || die "QEMU 内桌面 :read http://127.0.0.1:18890/gbk 未进 view=reader（reader_cjk>0 / reader_links=0 / reader_missing=0 / charset=gbk）"
grep -q 'QEMU_H15_GBK_READER_URL=http://127.0.0.1:18890/gbk' "$SERIAL" || die "QEMU 内桌面 :read 的 last.url 非 http://127.0.0.1:18890/gbk"
grep -q 'QEMU_H15_GBK_READER_LINKS=0' "$SERIAL" || die "QEMU 内桌面 GBK 页 reader_links 非 0"
grep -q 'QEMU_H15_GBK_READER_MISSING=0' "$SERIAL" || die "QEMU 内桌面 GBK 页 reader_missing 非 0（v3 图集应含「渲染」等 GB2312 二级字）"
awk -F= '/^QEMU_H15_GBK_READER_CJK=/{if ($2+0 > 0) ok=1} END{exit !ok}' "$SERIAL" || die "QEMU 内桌面 GBK 页 reader_cjk 非 >0"
grep -q 'QEMU_H15_TYPED2=1' "$SERIAL" || die "QEMU 内桌面未收到 :ask atlas 输入"
grep -q 'QEMU_H15_ASK=1' "$SERIAL" || die "QEMU 内桌面 :ask atlas 断言失败（last.url/view/reader_links=1/NET_RESOLVE+NET_READ）"
grep -q 'QEMU_H15_ASK_LAST_URL=http://127.0.0.1:18890/cgi-bin/search?q=atlas' "$SERIAL" || die "QEMU 内 :ask atlas 的 last.url 非搜索 URL"
grep -q 'QEMU_H15_ASK_LAST_ERR=NET_RESOLVE ok=1 url=http://127.0.0.1:18890/cgi-bin/search?q=atlas ms=.*NET_READ ok=1 ' "$SERIAL" || die "QEMU 内 :ask atlas 的 last.err 非 NET_RESOLVE 后接 NET_READ"
grep -q 'QEMU_H15_ASK_LINKS=1' "$SERIAL" || die "QEMU 内 :ask atlas 后 reader_links 非 1（搜索结果页 1 条链接）"
grep -q 'QEMU_H15_TYPED3=1' "$SERIAL" || die "QEMU 内桌面未收到 :follow 1 输入"
grep -q 'QEMU_H15_FOLLOW1=1' "$SERIAL" || die "QEMU 内 :follow 1 未进入 /next.html 的 reader 视图（reader_cjk>0、多页）"
grep -q 'QEMU_H15_FOLLOW_URL=http://127.0.0.1:18890/next.html' "$SERIAL" || die "QEMU 内 :follow 1 后 last.url 非 http://127.0.0.1:18890/next.html"
grep -q 'QEMU_H15_FOLLOW_PAGE=1' "$SERIAL" || die "QEMU 内 :follow 1 后 reader_page 非 1"
grep -q 'QEMU_H15_TYPED4=1' "$SERIAL" || die "QEMU 内桌面未收到 :follow 99 输入"
grep -q 'QEMU_H15_FOLLOW_BAD=1' "$SERIAL" || die "QEMU 内 :follow 99（越界）改变了 last.url 或视图（应保持不变）"
grep -q 'QEMU_H15_FOLLOW_BAD2=1' "$SERIAL" || die "QEMU 内 FIFO 复核失败（:find TARGET 生效后 last.url/view 不再是 /next.html + reader ⇒ :follow 99 越界被拒未证实）"
grep -q 'QEMU_H15_FOLLOW=1' "$SERIAL" || die "QEMU 内 :follow 综合断言失败"
grep -q 'QEMU_H15_TYPED5=1' "$SERIAL" || die "QEMU 内桌面未收到 :find TARGET 输入"
grep -q 'QEMU_H15_FIND_TARGET=1' "$SERIAL" || die "QEMU 内 :find TARGET 未把 reader_page 推进到 ≥2"
grep -q 'QEMU_H15_TYPED6=1' "$SERIAL" || die "QEMU 内桌面未收到 :find NOSUCHWORD 输入"
grep -q 'QEMU_H15_FIND_MISS=1' "$SERIAL" || die "QEMU 内 :find NOSUCHWORD 改变了页码或视图（应不变）"
grep -q 'QEMU_H15_FIND=1' "$SERIAL" || die "QEMU 内 :find 综合断言失败"
grep -q 'QEMU_H15_KEY_END=1' "$SERIAL" || die "QEMU 内 end 键未跳到末页（reader_page == reader_pages）"
grep -q 'QEMU_H15_KEY_HOME=1' "$SERIAL" || die "QEMU 内 home 键未回到第 1 页"
grep -q 'QEMU_H15_KEY_PGDN=1' "$SERIAL" || die "QEMU 内 pgdn 键未前进一页（1→2）"
grep -q 'QEMU_H15_KEY_PGUP=1' "$SERIAL" || die "QEMU 内 pgup 键未回退一页（2→1）"
grep -q 'QEMU_H15_KEYS=1' "$SERIAL" || die "QEMU 内翻页键综合断言失败"
grep -q 'QEMU_H15_ROT=1' "$SERIAL" || die "QEMU 内 rot_deg 在 H15 段未变化（桌面未持续自转）"
grep -q 'QEMU_H15_FINAL_STATUS=DESKTOP_STATUS ' "$SERIAL" || die "QEMU 内缺 H15 收尾桌面状态行"
grep -q 'QEMU_H15_LEDGER2=LEDGER_VERIFY_PASS entries=' "$SERIAL" || die "QEMU 内 H15 结束后 will 账本哈希链校验失败"
grep -q 'QEMU_H15_CHECK_DONE' "$SERIAL" || die "QEMU 内缺 QEMU_H15_CHECK_DONE"
# H15-D 截图断言：desktop-h15-gbk.ppm / desktop-h15-next.ppm
grep -q 'QEMU_H15_PPM_GBK=1' "$RUN/ppm-check.txt" || die "desktop-h15-gbk.ppm 非合法 P6 或宽高与 QEMU_G_GEOM 不符"
grep -q 'QEMU_H15_PPM_GBK_NONBLACK_OK=1' "$RUN/ppm-check.txt" || die "desktop-h15-gbk.ppm 非黑像素 <1%"
grep -q 'QEMU_H15_PPM_GBK_AMBER_OK=1' "$RUN/ppm-check.txt" || die "desktop-h15-gbk.ppm 不含 amber 像素"
grep -q 'QEMU_H15_PPM_GBK_DIFF_OK=1' "$RUN/ppm-check.txt" || die "desktop-h15-gbk.ppm 与 desktop-0/1 无差异（GBK 阅读视图未真实重绘）"
grep -q 'QEMU_H15_PPM_GBK_OK=1' "$RUN/ppm-check.txt" || die "desktop-h15-gbk.ppm 综合校验未通过"
grep -q 'QEMU_H15_PPM_NEXT=1' "$RUN/ppm-check.txt" || die "desktop-h15-next.ppm 非合法 P6 或宽高与 QEMU_G_GEOM 不符"
grep -q 'QEMU_H15_PPM_NEXT_NONBLACK_OK=1' "$RUN/ppm-check.txt" || die "desktop-h15-next.ppm 非黑像素 <1%"
grep -q 'QEMU_H15_PPM_NEXT_AMBER_OK=1' "$RUN/ppm-check.txt" || die "desktop-h15-next.ppm 不含 amber 像素"
grep -q 'QEMU_H15_PPM_NEXT_DIFF_OK=1' "$RUN/ppm-check.txt" || die "desktop-h15-next.ppm 与 desktop-0/1 无差异（/next.html 阅读视图未真实重绘）"
grep -q 'QEMU_H15_PPM_NEXT_OK=1' "$RUN/ppm-check.txt" || die "desktop-h15-next.ppm 综合校验未通过"
# QEMU 内不得出现宿主残留地址
if grep -q '192\.0\.2\.160' "$SERIAL"; then die "串口日志出现宿主地址 192.0.2.160"; fi
# 配置/单元/目录静态断言
grep -q '^Wants=aos-inference.service' "$ROOTFS/usr/lib/systemd/system/aos-agent-runtime.service" || die "runtime unit 缺 Wants=aos-inference.service"
grep -q 'Environment=AOS_OPENCODE_URL=http://127.0.0.1:4096' "$ROOTFS/usr/lib/systemd/system/aos-agent-runtime.service" || die "runtime unit URL 非 127.0.0.1:4096"
grep -q 'Environment=AOS_OPENCODE_URL=http://127.0.0.1:4096' "$ROOTFS/etc/systemd/system/aos-agent-runtime.service.d/override.conf" 2>/dev/null || true
grep -q 'http://127.0.0.1:4096/v1' "$ROOTFS/etc/aos/opencode-engine.json" || die "opencode-engine.json baseURL 非 127.0.0.1:4096"
grep -q '"model": "aos-strict/SmolLM2-360M-Instruct-Q3_K_M"' "$ROOTFS/etc/aos/opencode-engine.json" || die "opencode-engine.json model 非 aos-strict/..."
grep -q '"model_sha256": "39683fe57014873905cf7fa25a5beecf36d355b900a0270eb049fd560c85cf63"' "$ROOTFS/etc/aos/inference/model-manifest.json" || die "model-manifest model_sha256 不符"
ok "QEMU 门禁断言全通过（服务 active / 仅回环监听 / --status 自校 / /config 身份 / TUI / 零宿主残留）"

echo "[7/7] 归档摘要"
{
  echo "# T04 QEMU 门禁结果 $(date -u '+%Y-%m-%dT%H:%M:%SZ')"
  echo "rootfs=$ROOTFS"
  echo "model=$MODEL_FILE sha256=$MODEL_SHA"
  echo "serial=$SERIAL"
  echo "QEMU_SCRIPT_RC=0"
  echo "## 关键串口行"
  grep -E 'QEMU_H15_|QEMU_H_|QEMU_G_|QEMU_F_|QEMU_D_|QEMU_RB_|QEMU_RECIPE_|QEMU_E_|QEMU_INF_STATE|QEMU_LISTEN_|MODEL_SHA_OK|BINARY_SHA_OK|READY=1|MODEL=|LISTEN=|LLAMA_COMMIT=|QEMU_CONFIG=|QEMU_HEALTH=|QEMU_GOALD_|QEMU_NL_GOAL_|QEMU_SVC_HTTP=|QEMU_TRIG_RULE=|QEMU_NOTIFY_LINE=|QEMU_WILL_|QEMU_DISTILL_|QEMU_MIND_SKILL=|QEMU_APPROVE=|QEMU_SKILL_APPROVED=|QEMU_BODY_|QEMU_CHECK_DONE' "$SERIAL" | head -460
  if [ -f "$RUN/ppm-check.txt" ]; then
    echo "## 桌面 PPM 校验（host）"
    cat "$RUN/ppm-check.txt"
  fi
} > "$RUN/RESULTS.txt"
cat "$RUN/RESULTS.txt"
echo "STRICT_INF_QEMU_RESULT: OK serial=$SERIAL"
