#!/usr/bin/env bash
# aos-notify-d 出箱投递测试（在 Linux 构建机运行，对端为 127.0.0.1 python3 HTTP 服务）。
# 覆盖：notify.jsonl 新字段 + goald/caps 联动、投递成功、重试成功/重试耗尽死信、
#       重启幂等、local 通道忽略、仅回环/私网白名单限制、will 账本审计。
set -euo pipefail
BIN=${BIN:-/tmp/aos-notify-d-out/aos-notify-d}
CAPS_BIN=${CAPS_BIN:-/tmp/aos-caps-out/aos-caps}
GOALD_BIN=${GOALD_BIN:-/tmp/aos-goald-out/aos-goald}
SRC=${SRC:-$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)}
LAB=/glibc-lab
SYSLD=$LAB/sysroot-p6/lib64/ld-linux-x86-64.so.2
LIBPATH=$LAB/sysroot-p6/lib64:$LAB/sysroot-p6/usr/lib
W=$(mktemp -d /tmp/notify-d-test-XXXXXX)
SPID=""; CORE_PID=""
trap 'for p in "$SPID" "$CORE_PID"; do if [ -n "$p" ]; then kill "$p" 2>/dev/null || true; wait "$p" 2>/dev/null || true; fi; done; rm -rf "$W"' EXIT
fail(){ echo "NOTIFY_D_TEST_FAIL: $*" >&2; echo "--- state ---"; ls -la "$D" "$D/caps" 2>/dev/null || true; cat "$D/notify.jsonl" "$D/delivery.jsonl" "$D/dead.jsonl" 2>/dev/null || true; exit 1; }
ok(){ echo "NOTIFY_D_TEST_OK: $*"; }
for f in "$BIN" "$CAPS_BIN" "$GOALD_BIN"; do [ -x "$f" ] || fail "缺二进制 $f"; done
WRAP_BIN() {
  local b=$1 tag=$2
  if "$b" status --state-dir "$W/probe" >/dev/null 2>&1; then echo "$b"; return; fi
  local w=$W/$tag-wrap
  { echo '#!/bin/sh'; echo "exec $SYSLD --library-path $LIBPATH $b \"\$@\""; } > "$w"
  chmod +x "$w"; echo "$w"
}
ND=$(WRAP_BIN "$BIN" nd)
CAPS=$(WRAP_BIN "$CAPS_BIN" caps)
GOALD=$(WRAP_BIN "$GOALD_BIN" goald)

# 本地回环 HTTP 对端：/cgi-bin/notify；按 body.rule 决定 200 / 503 前两次后 200 / 恒 500
PORT=$((21000 + (RANDOM % 15000)))
python3 - "$W" "$PORT" <<'PY' &
import json, sys, os
from http.server import BaseHTTPRequestHandler, HTTPServer
w, port = sys.argv[1], int(sys.argv[2])
state = {"r-retry": 0}
class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.0"
    def log_message(self, *a): pass
    def do_POST(self):
        n = int(self.headers.get("Content-Length", "0"))
        body = self.rfile.read(n).decode("utf-8", "replace")
        rec = {"path": self.path, "ct": self.headers.get("Content-Type"),
               "did": self.headers.get("X-AOS-Delivery-Id"),
               "token": self.headers.get("X-AOS-Token"), "body": body}
        with open(os.path.join(w, "received.jsonl"), "a") as f:
            f.write(json.dumps(rec) + "\n")
        try:
            rule = json.loads(body).get("rule", "")
        except Exception:
            rule = ""
        code = 200
        if rule == "r-retry":
            state["r-retry"] += 1
            code = 503 if state["r-retry"] < 3 else 200
        elif rule == "r-dead":
            code = 500
        self.send_response(code)
        self.send_header("Content-Type", "text/plain")
        self.send_header("Content-Length", "2")
        self.end_headers()
        self.wfile.write(b"OK" if code == 200 else b"ER")
srv = HTTPServer(("127.0.0.1", port), H)
open(os.path.join(w, "server.ready"), "w").write(str(port))
srv.serve_forever()
PY
SPID=$!
for i in $(seq 1 60); do [ -f "$W/server.ready" ] && break; sleep 0.05; done
[ -f "$W/server.ready" ] || fail "本地 HTTP 对端未就绪"

# 构建并启动真实 aos-core（验证 notify.delivery.* 白名单）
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
[ -S "$W/core.sock" ] || fail "aos-core 未监听"

D=$W/goal
mkdir -p "$D/caps"
SOCK="$W/core.sock"
export AOS_CAPS_BIN="$CAPS"
export AOS_NOTIFY_D_BIN="$BIN"
export AOS_CAPS_CORE_SOCKET="$SOCK"
printf '{"host":"127.0.0.1","port":%d,"path":"/cgi-bin/notify","token":"aos-test-tok"}\n' "$PORT" > "$D/caps/notify-lan.json"
chmod 600 "$D/caps/notify-lan.json"

# 1) goald 生成 phone-lan notify 行并联动 aos-caps 授权
"$GOALD" --state-dir "$D" --core-socket "$SOCK" add --id r-ok --sensor uptime_s --op '>' --threshold 0 \
  --cooldown 60 --action notify --notify-channel phone-lan --message 'hello "lan"' >/dev/null
"$GOALD" --state-dir "$D" --core-socket "$SOCK" run-once | grep -q 'GOAL_FIRED id=r-ok' || fail "goald 未触发 r-ok"
python3 - "$D" <<'PY' || fail "notify.jsonl 缺 channel/delivery_id 或字段非法"
import json, sys, os
rows=[json.loads(l) for l in open(os.path.join(sys.argv[1],"notify.jsonl")) if l.strip()]
assert len(rows)==1, rows
r=rows[0]
assert r["channel"]=="phone-lan" and r["delivery_id"].startswith("dlv-") and "status" not in r, r
assert r["message"]=='hello "lan"', r
PY
grep -q $'cap\tuptime_s\trule\tr-ok\t' "$D/caps/leases.jsonl" || fail "goald add 未联动授权 uptime_s"
grep -q $'cap\tnotify.phone-lan\trule\tr-ok\t' "$D/caps/leases.jsonl" || fail "goald add 未联动授权 notify.phone-lan"
ok "goald notify 新字段 + add→grant-auto 联动"

# 2) 投递成功（HTTP 200，正确头部与转义 JSON body）
"$ND" --state-dir "$D" --once --core-sock "$SOCK" | grep -q 'NOTIFY_DELIVERED .* status=delivered attempts=1 http_status=200' || fail "首次投递未成功"
python3 - "$W" "$D" <<'PY' || fail "投递请求头/body 或 delivery.jsonl 不符"
import json, sys, os
w, d = sys.argv[1], sys.argv[2]
reqs=[json.loads(l) for l in open(os.path.join(w,"received.jsonl")) if l.strip()]
assert len(reqs)==1, reqs
q=reqs[0]
assert q["path"]=="/cgi-bin/notify" and q["ct"]=="application/json" and q["token"]=="aos-test-tok", q
body=json.loads(q["body"])
notify=json.loads(open(os.path.join(d,"notify.jsonl")).read().strip())
assert body["delivery_id"]==notify["delivery_id"]==q["did"], (body, q, notify)
assert body["rule"]=="r-ok" and body["message"]=='hello "lan"' and isinstance(body["ts"], int), body
dl=[json.loads(l) for l in open(os.path.join(d,"delivery.jsonl")) if l.strip()]
assert len(dl)==1 and dl[0]["status"]=="delivered" and dl[0]["attempts"]==1 and dl[0]["http_status"]==200, dl
PY
sleep 0.2
python3 - "$D" "$W/core-state" <<'PY' || fail "will 账本缺 notify.delivery.* 行"
import json, sys, os
d=sys.argv[1]
dl=json.loads(open(os.path.join(d,"delivery.jsonl")).read().strip())
did=dl["delivery_id"]
rows=[json.loads(l) for l in open(os.path.join(sys.argv[2],"will.jsonl")) if l.strip()]
assert any(r.get("schema_version")==2 and r.get("path")=="notify.delivery."+did for r in rows), rows
PY
ok "HTTP/1.0 POST 成功 + delivery.jsonl + will 账本"

# 3) 重试 3 次成功 + 重试耗尽死信 + local 通道忽略
python3 - "$D" <<'PY' || fail "追加测试用 notify 行失败"
import json, sys, os
d=sys.argv[1]
with open(os.path.join(d,"notify.jsonl"),"a") as f:
    for i, rule in enumerate(("r-retry", "r-dead"), start=10):
        f.write(json.dumps({"ts":1760000000+i,"id":rule,"message":"line \"%s\""%rule,
                            "sensor":"uptime_s","op":">","threshold":0,"action":"notify",
                            "value":1,"channel":"phone-lan","delivery_id":"dlv-1760000000-%d"%i})+"\n")
    f.write(json.dumps({"ts":1760000012,"id":"r-local","message":"local only",
                        "sensor":"uptime_s","op":">","threshold":0,"action":"notify",
                        "value":1,"channel":"local","delivery_id":"dlv-1760000012-12"})+"\n")
PY
"$ND" --state-dir "$D" --once --core-sock "$SOCK" > "$W/round2.log" 2>&1
grep -q 'NOTIFY_DELIVERED delivery_id=dlv-1760000000-10 status=delivered attempts=3 http_status=200' "$W/round2.log" || fail "3 次重试成功失败: $(cat "$W/round2.log")"
grep -q 'NOTIFY_DEAD delivery_id=dlv-1760000000-11 status=dead attempts=3 http_status=500' "$W/round2.log" || fail "重试耗尽未 dead: $(cat "$W/round2.log")"
python3 - "$W" "$D" <<'PY' || fail "死信/本地通道/重试计数不符"
import json, sys, os
w, d = sys.argv[1], sys.argv[2]
reqs=[json.loads(l) for l in open(os.path.join(w,"received.jsonl")) if l.strip()]
assert len(reqs)==7, len(reqs)  # 1(r-ok) + 3(r-retry) + 3(r-dead)
assert sum(1 for q in reqs if q["did"]=="dlv-1760000000-10")==3
assert sum(1 for q in reqs if q["did"]=="dlv-1760000000-11")==3
assert all(q["did"]!="dlv-1760000012-12" for q in reqs), "local 通道不应投递"
dl=[json.loads(l) for l in open(os.path.join(d,"delivery.jsonl")) if l.strip()]
assert len(dl)==3 and [x["status"] for x in dl]==["delivered","delivered","dead"], dl
assert dl[2]["attempts"]==3 and dl[2]["http_status"]==500
dead=[json.loads(l) for l in open(os.path.join(d,"dead.jsonl")) if l.strip()]
assert len(dead)==1 and dead[0]["delivery_id"]=="dlv-1760000000-11" and dead[0]["attempts"]==3, dead
PY
ok "重试 3 次成功 / 重试耗尽 dead.jsonl / local 通道忽略"

# 4) 重启幂等：不再重发已 delivered/dead
BEFORE=$(wc -l < "$W/received.jsonl")
"$ND" --state-dir "$D" --once --core-sock "$SOCK" > "$W/round3.log" 2>&1
AFTER=$(wc -l < "$W/received.jsonl")
[ "$BEFORE" = "$AFTER" ] || fail "重启后重复投递: $BEFORE -> $AFTER"
[ "$(wc -l < "$D/delivery.jsonl")" = 3 ] || fail "重启后 delivery.jsonl 行数变化"
ok "重启幂等（游标 + delivery_id 去重）"

# 5) 仅回环限制：公网地址/公网 allowlist 一律拒绝且不发请求；私网需 notify_lan_allow 显式授权
printf '{"host":"8.8.8.8","port":%d,"path":"/cgi-bin/notify","token":""}\n' "$PORT" > "$D/caps/notify-lan.json"
printf 'notify_lan_allow=8.8.8.8:%d\n' "$PORT" > "$D/policy.conf"
printf '{"ts":1760000100,"id":"r-public","message":"pub","sensor":"uptime_s","op":">","threshold":0,"action":"notify","value":1,"channel":"phone-lan","delivery_id":"dlv-1760000100-100"}\n' >> "$D/notify.jsonl"
BEFORE=$(wc -l < "$W/received.jsonl")
"$ND" --state-dir "$D" --once --core-sock "$SOCK" > "$W/round4.log" 2>&1
grep -q 'NOTIFY_DEAD delivery_id=dlv-1760000100-100 status=dead attempts=3 http_status=0' "$W/round4.log" || fail "公网端点应被拒绝: $(cat "$W/round4.log")"
AFTER=$(wc -l < "$W/received.jsonl")
[ "$BEFORE" = "$AFTER" ] || fail "公网端点不得发出任何 HTTP 请求"
python3 - "$D" <<'PY' || fail "公网拒绝未入 dead.jsonl"
import json, sys, os
dead=[json.loads(l) for l in open(os.path.join(sys.argv[1],"dead.jsonl")) if l.strip()]
assert len(dead)==2 and dead[1]["delivery_id"]=="dlv-1760000100-100", dead
PY
# 显式允许的私网端点（不可达）允许连接尝试，失败后置 dead（http_status=0）
printf 'notify_lan_allow=10.255.255.1:19999\n' > "$D/policy.conf"
printf '{"host":"10.255.255.1","port":19999,"path":"/cgi-bin/notify","token":""}\n' > "$D/caps/notify-lan.json"
printf '{"ts":1760000200,"id":"r-priv","message":"priv","sensor":"uptime_s","op":">","threshold":0,"action":"notify","value":1,"channel":"phone-lan","delivery_id":"dlv-1760000200-200"}\n' >> "$D/notify.jsonl"
"$ND" --state-dir "$D" --once --core-sock "$SOCK" > "$W/round5.log" 2>&1
grep -q 'NOTIFY_DEAD delivery_id=dlv-1760000200-200 status=dead attempts=3 http_status=0' "$W/round5.log" || fail "私网白名单端点不可达应 3 次后置 dead"
sleep 0.2
python3 - "$W/core-state" <<'PY' || fail "will 账本缺 dead 投递行"
import json, sys
rows=[json.loads(l) for l in open(sys.argv[1]+"/will.jsonl") if l.strip()]
paths=[r.get("path") for r in rows]
for did in ("dlv-1760000000-11","dlv-1760000100-100","dlv-1760000200-200"):
    assert "notify.delivery."+did in paths, (did, paths)
PY
ok "仅回环/私网白名单限制（禁止公网 + 不可达死信 + will 审计）"

echo "NOTIFY_D_TEST_RESULT: PASS"
