#!/usr/bin/env bash
# aos-caps 功能/严格链 will 账本测试（在 Linux 构建机运行）。
# 覆盖：discover（静态/身体/通道）、resolve、grant 幂等、max_leases/cap_actors、
#       refcount release、默认 policy 的 desktop/tui actor、grant-auto、loopback/notify_lan_allow 限制、status。
set -euo pipefail
BIN=${BIN:-/tmp/aos-caps-out/aos-caps}
SRC=${SRC:-$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)}
LAB=/glibc-lab
SYSLD=$LAB/sysroot-p6/lib64/ld-linux-x86-64.so.2
LIBPATH=$LAB/sysroot-p6/lib64:$LAB/sysroot-p6/usr/lib
W=$(mktemp -d /tmp/caps-test-XXXXXX)
CORE_PID=""
trap 'if [ -n "$CORE_PID" ]; then kill "$CORE_PID" 2>/dev/null || true; wait "$CORE_PID" 2>/dev/null || true; fi; rm -rf "$W"' EXIT
fail(){ echo "CAPS_TEST_FAIL: $*" >&2; echo "--- caps state ---"; ls -la "$D/caps" 2>/dev/null || true; cat "$D/caps/manifest.jsonl" 2>/dev/null || true; exit 1; }
ok(){ echo "CAPS_TEST_OK: $*"; }
[ -x "$BIN" ] || fail "缺二进制 $BIN"
WRAP_BIN() {
  local b=$1 tag=$2
  if "$b" status --state-dir "$W/probe" >/dev/null 2>&1; then echo "$b"; return; fi
  local w=$W/$tag-wrap
  { echo '#!/bin/sh'; echo "exec $SYSLD --library-path $LIBPATH $b \"\$@\""; } > "$w"
  chmod +x "$w"; echo "$w"
}
BIN=$(WRAP_BIN "$BIN" caps)

# 构建并启动真实 aos-core（验证 cap.* 白名单与审计-only 语义）
CC=$LAB/cross2/bin/x86_64-unknown-linux-gnu-gcc
CFLAGS="-std=gnu17 -O2 -Wall -Wextra -fno-stack-protector -D_FORTIFY_SOURCE=0 -ffile-prefix-map=$LAB=/aos-strict -B$LAB/cross2/bin/ -Wno-format-truncation"
"$CC" $CFLAGS --sysroot=$LAB/sysroot-p6 -I$LAB/sysroot-p6/usr/include \
  -c "$SRC/aos_core.c" -o "$W/aos_core.o" || fail "aos_core.c 编译失败"
"$CC" $CFLAGS --sysroot=$LAB/sysroot-p6 -I$LAB/sysroot-p6/usr/include \
  -c "$SRC/port_linux.c" -o "$W/port_linux.o" || fail "port_linux.c 编译失败"
"$CC" $CFLAGS --sysroot=$LAB/sysroot-p6 -Wl,-rpath-link,$LAB/sysroot-p6/usr/lib \
  "$W/aos_core.o" "$W/port_linux.o" -o "$W/aos-core" || fail "aos-core 链接失败"
CORE_RAW=$(WRAP_BIN "$W/aos-core" core)
mkdir -p "$W/core-state"
"$CORE_RAW" --socket "$W/core.sock" --state-dir "$W/core-state" > "$W/core.log" 2>&1 &
CORE_PID=$!
for i in $(seq 1 40); do [ -S "$W/core.sock" ] && break; sleep 0.05; done
[ -S "$W/core.sock" ] || fail "aos-core 未监听: $(cat "$W/core.log")"

D=$W/goal
mkdir -p "$D/caps" "$W/body"
SOCK="$W/core.sock"
CAPS="$BIN --state-dir $D --core-sock $SOCK"
export AOS_BODY_DIR="$W/body"
export AOS_NOTIFY_D_BIN="$W/fake-notify-d"
printf '#!/bin/sh\nexit 0\n' > "$W/fake-notify-d"; chmod +x "$W/fake-notify-d"
# 包 H1：net.fetch / web.read 的可用性取决于 aos-net（AOS_NET_BIN 覆盖便于测试）
export AOS_NET_BIN="$W/fake-aos-net"

# 1) discover：静态传感器 + 身体遥测新鲜度 + notify-lan 通道
printf '99\n55\n' > "$W/body/temp_c"; printf '40\n' > "$W/body/hum_pct"
touch -d '300 seconds ago' "$W/body/temp_c" "$W/body/hum_pct"
OUT=$($CAPS discover)
echo "$OUT" | grep -q '^CAP_DISCOVER total=' || fail "discover 输出不符: $OUT"
python3 - "$D" <<'PY' || fail "manifest 初始状态不符"
import json, sys, os
rows=[json.loads(l) for l in open(os.path.join(sys.argv[1],"caps/manifest.jsonl")) if l.strip()]
by={r["name"]:r for r in rows}
for n in ("disk_free_mb","disk_used_pct","mem_avail_mb","load1_c","temp_c","procs","uptime_s","body_temp_c","body_hum_pct","notify.local","notify.phone-lan","net.fetch","web.read"):
    assert n in by, (n, by.keys())
assert len(rows)==16, len(rows)
for n in ("body_temp_c","body_hum_pct"):
    assert by[n]["available"]==0 and by[n]["source"]=="aos-body-bridge", by[n]
assert by["notify.phone-lan"]["available"]==0, by["notify.phone-lan"]
# 包 H1：aos-net 不在位时 net.fetch / web.read 不可用
for n,k in (("net.fetch","network"),("web.read","content")):
    assert by[n]["available"]==0 and by[n]["source"]=="aos-net" and by[n]["kind"]==k, by[n]
PY
touch "$W/body/temp_c" "$W/body/hum_pct"
printf '{"host":"127.0.0.1","port":18888,"path":"/notify","token":"tok"}\n' > "$D/caps/notify-lan.json"
chmod 600 "$D/caps/notify-lan.json"
$CAPS discover | grep -q '^CAP_DISCOVER total=' || fail "二次 discover 失败"
python3 - "$D" <<'PY' || fail "fresh 身体/回环通道 availability 不符"
import json, sys, os
by={r["name"]:r for l in open(os.path.join(sys.argv[1],"caps/manifest.jsonl")) if l.strip() for r in [json.loads(l)]}
assert by["body_temp_c"]["available"]==1 and by["body_temp_c"]["source"]=="aos-body-bridge", by["body_temp_c"]
assert by["body_hum_pct"]["available"]==1, by["body_hum_pct"]
assert by["notify.phone-lan"]["available"]==1 and by["notify.phone-lan"]["kind"]=="channel", by["notify.phone-lan"]
assert by["svc:aos-notify-d"]["kind"]=="service", by["svc:aos-notify-d"]
PY
# 包 H1：aos-net 就位后可发现 net.fetch / web.read（available=1）
printf '#!/bin/sh\nexit 0\n' > "$W/fake-aos-net"; chmod +x "$W/fake-aos-net"
OUT=$($CAPS discover)
echo "$OUT" | grep -q '^CAP_DISCOVER total=16 ' || fail "aos-net 就位后 discover 应为 total=16: $OUT"
python3 - "$D" <<'PYX' || fail "aos-net 就位后 net.fetch/web.read availability 不符"
import json, sys, os
by={r["name"]:r for l in open(os.path.join(sys.argv[1],"caps/manifest.jsonl")) if l.strip() for r in [json.loads(l)]}
for n,k in (("net.fetch","network"),("web.read","content")):
    assert by[n]["available"]==1 and by[n]["source"]=="aos-net" and by[n]["kind"]==k, by[n]
assert "no tls" in by["net.fetch"]["detail"], by["net.fetch"]
PYX
rm -f "$W/fake-aos-net"
ok "discover（静态传感器 / body mtime / notify.phone-lan 通道 / 包 H1 net.fetch+web.read）"

# 2) resolve
OUT=$($CAPS resolve --need disk_free_mb); RC=$?
[ "$RC" = 0 ] && echo "$OUT" | grep -q 'CAP_RESOLVE name=disk_free_mb available=1 source=' || fail "resolve disk_free_mb 失败: $OUT rc=$RC"
OUT=$($CAPS resolve --need body_temp_c); RC=$?
[ "$RC" = 0 ] && echo "$OUT" | grep -q 'available=1 source=aos-body-bridge' || fail "resolve body_temp_c 失败: $OUT"
if OUT=$($CAPS resolve --need nonexistent_cap); then RC=0; else RC=$?; fi
[ "$RC" != 0 ] && echo "$OUT" | grep -q 'CAP_RESOLVE name=nonexistent_cap available=0' || fail "resolve 未知能力应 rc!=0: $OUT rc=$RC"
ok "resolve（命中/未命中/身体桥）"

# 3) grant + 幂等 + will 账本审计-only
printf '{"id":"r1","sensor":"disk_free_mb","op":">","threshold":0,"action":"notify"}\n' > "$D/rules.jsonl"
OUT=$($CAPS grant --for-rule r1 --cap disk_free_mb --actor root --reason "test grant")
echo "$OUT" | grep -q 'CAP_GRANT cap=disk_free_mb rule=r1 actor=root refcount=1 idempotent=0' || fail "grant 失败: $OUT"
grep -q $'^cap\tdisk_free_mb\trule\tr1\tactor\troot\tgranted\t' "$D/caps/leases.jsonl" || fail "leases.jsonl 格式不符"
python3 - "$D" <<'PY' || fail "grants.jsonl 首行不符"
import json, sys, os
rows=[json.loads(l) for l in open(os.path.join(sys.argv[1],"caps/grants.jsonl")) if l.strip()]
assert len(rows)==1 and rows[0]["op"]=="grant" and rows[0]["cap"]=="disk_free_mb" and rows[0]["refcount"]==1, rows
PY
sleep 0.2
python3 - "$W/core-state" <<'PY' || fail "will 账本缺 cap.grant.disk_free_mb 或破坏 state.toml"
import json, sys, os
d=sys.argv[1]
rows=[json.loads(l) for l in open(os.path.join(d,"will.jsonl")) if l.strip()]
assert any(r.get("schema_version")==2 and r.get("path")=="cap.grant.disk_free_mb" and r.get("old")=="" for r in rows), rows
sp=os.path.join(d,"state.toml")
assert not os.path.exists(sp) or open(sp).read().strip().endswith('theme.package = "default"')
PY
OUT=$($CAPS grant --for-rule r1 --cap disk_free_mb --actor root --reason "again")
echo "$OUT" | grep -q 'refcount=1 idempotent=1' || fail "重复 grant 未幂等: $OUT"
[ "$(wc -l < "$D/caps/leases.jsonl")" = 1 ] || fail "幂等后租约数>1"
[ "$(wc -l < "$D/caps/grants.jsonl")" = 1 ] || fail "幂等后 grants 行数>1"
ok "grant 幂等 + leases/grants 格式 + will 审计-only"

# 4) refcount release（多规则共享同一能力）
$CAPS grant --for-rule r2 --cap disk_free_mb --actor agent --reason "second" | grep -q 'refcount=2' || fail "r2 grant 未使 refcount=2"
$CAPS release --for-rule r1 | grep -q 'removed=1 released=0' || fail "r1 release 不应触发释放行"
[ "$(grep -c '"op":"release"' "$D/caps/grants.jsonl")" = 0 ] || fail "refcount 未归零却写了 release"
$CAPS release --for-rule r2 | grep -q 'removed=1 released=1' || fail "r2 release 应触发释放行"
python3 - "$D" <<'PY' || fail "release 行或 leases 清空不符"
import json, sys, os
d=sys.argv[1]
rows=[json.loads(l) for l in open(os.path.join(d,"caps/grants.jsonl")) if l.strip()]
assert rows[-1]["op"]=="release" and rows[-1]["refcount"]==0 and rows[-1]["cap"]=="disk_free_mb", rows
assert open(os.path.join(d,"caps/leases.jsonl")).read().strip()==""
PY
sleep 0.2
grep -q '"path":"cap.release.disk_free_mb"' "$W/core-state/will.jsonl" || fail "will 账本缺 cap.release.disk_free_mb"
ok "refcount release（归零才写释放行 + cap.release will 审计）"

# 4b) 默认 policy（此刻无 policy.conf）：开箱允许内建界面 actor desktop/tui，未知 actor 仍拒绝
[ ! -e "$D/policy.conf" ] || fail "4b 预期此时无 policy.conf（默认值测试）"
OUT=$($CAPS grant --for-rule r-def-d --cap disk_free_mb --actor desktop --reason "desktop default")
echo "$OUT" | grep -q 'CAP_GRANT cap=disk_free_mb rule=r-def-d actor=desktop refcount=1 idempotent=0' || fail "默认 policy 下 desktop grant 失败: $OUT"
$CAPS grant --for-rule r-def-t --cap disk_free_mb --actor tui --reason "tui default" | grep -q 'CAP_GRANT cap=disk_free_mb rule=r-def-t actor=tui refcount=2 idempotent=0' || fail "默认 policy 下 tui grant 失败"
if OUT=$($CAPS grant --for-rule r-def-x --cap disk_free_mb --actor nobody --reason "unknown actor"); then RC=0; else RC=$?; fi
[ "$RC" != 0 ] && echo "$OUT" | grep -q 'CAP_DENY reason=actor-not-allowed actor=nobody' || fail "默认 policy 下未知 actor 应拒绝: $OUT"
$CAPS release --for-rule r-def-d | grep -q 'removed=1 released=0' || fail "r-def-d release 不符"
$CAPS release --for-rule r-def-t | grep -q 'removed=1 released=1' || fail "r-def-t release 不符"
ok "默认 policy（无 policy.conf）：desktop/tui 可用，未知 actor 拒绝"

# 5) policy：cap_actors / max_leases / 公网端点拒绝
printf 'cap_actors=agent\nmax_leases=1\n' > "$D/policy.conf"
if OUT=$($CAPS grant --for-rule r3 --cap disk_free_mb --actor nobody --reason "bad actor"); then RC=0; else RC=$?; fi
[ "$RC" != 0 ] && echo "$OUT" | grep -q 'actor-not-allowed' || fail "未授权 actor 应拒绝: $OUT"
$CAPS grant --for-rule r3 --cap disk_free_mb --actor agent --reason "agent ok" | grep -q 'idempotent=0' || fail "agent 应被允许"
if OUT=$($CAPS grant --for-rule r4 --cap uptime_s --actor agent --reason "over quota"); then RC=0; else RC=$?; fi
[ "$RC" != 0 ] && echo "$OUT" | grep -q 'max-leases' || fail "max_leases=1 应拒绝第二条: $OUT"
$CAPS release --for-rule r3 >/dev/null
printf '{"host":"8.8.8.8","port":18888,"path":"/notify","token":""}\n' > "$D/caps/notify-lan.json"
$CAPS discover >/dev/null
if OUT=$($CAPS resolve --need notify.phone-lan); then RC=0; else RC=$?; fi
[ "$RC" != 0 ] && echo "$OUT" | grep -q 'available=0' || fail "公网地址应被拒绝且 unavailable: $OUT"
if OUT=$($CAPS grant --for-rule r5 --cap notify.phone-lan --actor root --reason "public"); then RC=0; else RC=$?; fi
[ "$RC" != 0 ] && echo "$OUT" | grep -q 'cap-unavailable' || fail "公网端点不得授权: $OUT"
printf '{"host":"127.0.0.1","port":18888,"path":"/notify","token":"tok"}\n' > "$D/caps/notify-lan.json"
$CAPS discover >/dev/null
$CAPS resolve --need notify.phone-lan | grep -q 'available=1' || fail "回环端点应可用"
ok "policy（cap_actors / max_leases / 禁止公网端点）"

# 6) grant-auto（phone-lan 通道规则同时授权 sensor cap + notify.phone-lan）
printf 'cap_actors=root,agent\n' > "$D/policy.conf"
cat >> "$D/rules.jsonl" <<'EOF'
{"id":"r-auto","sensor":"body_temp_c","op":">","threshold":0,"action":"notify","notify_channel":"phone-lan"}
EOF
$CAPS grant-auto --for-rule r-auto --actor root | grep -q 'cap=body_temp_c rule=r-auto' || fail "grant-auto 未授权 body_temp_c"
$CAPS status | grep -q 'cap=notify.phone-lan rule=r-auto' || fail "grant-auto 未授权 notify.phone-lan"
$CAPS status | grep -q 'leases=2' || fail "status leases 应为 2"
ok "grant-auto（sensor + notify.phone-lan 双授权）"

# 7) will 账本白名单边界：非法后缀拒绝，合法 notify.delivery.* 接受
python3 - "$SOCK" <<'PY' || fail "will 白名单边界校验不符"
import socket, sys
s=socket.socket(socket.AF_UNIX, socket.SOCK_STREAM); s.connect(sys.argv[1])
s.sendall(b"WillPatch\tbad-1\troot\tcap.grant.bad/name\tx\tr\n")
resp=s.recv(512).decode(); s.close()
assert resp.startswith("Event|WillApplied|bad-1|0|") and "path not allowed" in resp, resp
s=socket.socket(socket.AF_UNIX, socket.SOCK_STREAM); s.connect(sys.argv[1])
s.sendall(b"WillPatch\tok-1\troot\tnotify.delivery.dlv-1-1\tstatus=delivered\tr\n")
resp=s.recv(512).decode(); s.close()
assert resp.startswith("Event|WillApplied|ok-1|1|"), resp
PY
ok "will 账本白名单边界（非法后缀拒绝 / notify.delivery.* 接受）"

echo "CAPS_TEST_RESULT: PASS"
