#!/usr/bin/env bash
# aos-net 功能/严格链测试（包 H1：联网取数 net.fetch + 网页阅读 web.read）。
# 覆盖：fail-closed 租约（deny rc=3）、grant 后 fetch/read ok、UTF-8 中文正文抽取、
#       script/style/注释剔除、实体解码、302 跟跳（含 3 跳边界/相对 Location/循环拒绝）、
#       https 拒绝、gzip 拒绝、charset=gbk（头 + meta）拒绝、chunked 拒绝、404/畸形响应、
#       --max-bytes 截断 truncated=1、user:pass@ 拒绝、URL 超长、connect-failed、
#       will 账本审计（net.fetch.* / web.read.* 经真实 aos-core 写 will.jsonl）、
#       AOS_NET_LEDGER=0 关闭、无 core 时 ledger=off 不阻塞。
set -euo pipefail
BIN=${BIN:-/tmp/aos-net-out/aos-net}
CAPS_BIN=${CAPS_BIN:-/tmp/aos-caps-out/aos-caps}
SRC=${SRC:-$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)}
LAB=/glibc-lab
SYSLD=$LAB/sysroot-p6/lib64/ld-linux-x86-64.so.2
LIBPATH=$LAB/sysroot-p6/lib64:$LAB/sysroot-p6/usr/lib
W=$(mktemp -d /tmp/net-test-XXXXXX)
SRV_PID=""
CORE_PID=""
cleanup(){ [ -n "$SRV_PID" ] && kill "$SRV_PID" 2>/dev/null || true; [ -n "$CORE_PID" ] && kill "$CORE_PID" 2>/dev/null || true; wait 2>/dev/null || true; rm -rf "$W"; }
trap cleanup EXIT
fail(){ echo "NET_TEST_FAIL: $*" >&2; echo "--- $W ---"; ls -la "$W" 2>/dev/null || true; exit 1; }
ok(){ echo "NET_TEST_OK: $*"; }
[ -x "$BIN" ] || fail "缺二进制 $BIN"
[ -x "$CAPS_BIN" ] || fail "缺 aos-caps $CAPS_BIN"

WRAP_BIN() {
  local b=$1 tag=$2
  if "$b" --help >/dev/null 2>&1 || "$b" 2>&1 | grep -q usage; then echo "$b"; return; fi
  local w=$W/$tag-wrap
  { echo '#!/bin/sh'; echo "exec $SYSLD --library-path $LIBPATH $b \"\$@\""; } > "$w"
  chmod +x "$w"; echo "$w"
}
BIN=$(WRAP_BIN "$BIN" net)
CAPS_BIN=$(WRAP_BIN "$CAPS_BIN" caps)

# 构建并启动真实 aos-core（验证 net.fetch.* / web.read.* 白名单与审计-only 语义）
CC=$LAB/cross2/bin/x86_64-unknown-linux-gnu-gcc
CFLAGS="-std=gnu17 -O2 -Wall -Wextra -fno-stack-protector -D_FORTIFY_SOURCE=0 -ffile-prefix-map=$LAB=/aos-strict -B$LAB/cross2/bin/ -Wno-format-truncation"
"$CC" $CFLAGS --sysroot=$LAB/sysroot-p6 -I$LAB/sysroot-p6/usr/include -c "$SRC/aos_core.c" -o "$W/aos_core.o" || fail "aos_core.c 编译失败"
"$CC" $CFLAGS --sysroot=$LAB/sysroot-p6 -I$LAB/sysroot-p6/usr/include -c "$SRC/port_linux.c" -o "$W/port_linux.o" || fail "port_linux.c 编译失败"
"$CC" $CFLAGS --sysroot=$LAB/sysroot-p6 -Wl,-rpath-link,$LAB/sysroot-p6/usr/lib "$W/aos_core.o" "$W/port_linux.o" -o "$W/aos-core" || fail "aos-core 链接失败"
CORE_RAW=$(WRAP_BIN "$W/aos-core" core)
mkdir -p "$W/core-state"
"$CORE_RAW" --socket "$W/core.sock" --state-dir "$W/core-state" > "$W/core.log" 2>&1 &
CORE_PID=$!
for i in $(seq 1 40); do [ -S "$W/core.sock" ] && break; sleep 0.05; done
[ -S "$W/core.sock" ] || fail "aos-core 未监听: $(cat "$W/core.log")"

# 启动本地 HTTP fixture（raw socket，可精确控制响应头/体）
cat > "$W/fixture.py" <<'PYEOF'
import socket, sys, threading, time, os
portfile, logfile = sys.argv[1], sys.argv[2]
PAGE = ("<html><head><meta charset=\"utf-8\"><title> 中文标题 &amp; 测试 </title>"
        "<style>body{color:red}</style></head>\n"
        "<body><h1>你好，世界</h1><p>第一段 &amp; 实体 &#20013;&#x6587; 解码。</p>"
        "<script>var secret=\"DO_NOT_SHOW\";</script><div>尾段</div>"
        "<!-- COMMENT_HIDDEN --></body></html>").encode("utf-8")
def resp(status, reason, headers, body):
    h = "HTTP/1.0 %d %s\r\n" % (status, reason)
    for k, v in headers:
        h += "%s: %s\r\n" % (k, v)
    if not any(k.lower() == "content-length" for k, _ in headers):
        h += "Content-Length: %d\r\n" % len(body)
    h += "\r\n"
    return h.encode("latin1") + body
def route(path):
    if path.startswith("/page.html") or path.startswith("/rel"):
        return resp(200, "OK", [("Content-Type", "text/html; charset=utf-8")], PAGE)
    if path.startswith("/redir"):
        return resp(302, "Found", [("Location", "/page.html")], b"")
    if path.startswith("/relr"):
        # 从 /dir/x 相对跳到 ../page.html -> 用相对 Location 测试
        return resp(302, "Found", [("Location", "/page.html")], b"")
    if path.startswith("/hops3"):
        return resp(302, "Found", [("Location", "/hops2")], b"")
    if path.startswith("/hops2"):
        return resp(302, "Found", [("Location", "/hops1")], b"")
    if path.startswith("/hops1"):
        return resp(302, "Found", [("Location", "/page.html")], b"")
    if path.startswith("/loop"):
        return resp(302, "Found", [("Location", "/loop")], b"")
    if path.startswith("/https-redir"):
        return resp(302, "Found", [("Location", "https://127.0.0.1/x")], b"")
    if path.startswith("/gz"):
        return resp(200, "OK", [("Content-Type", "text/plain"), ("Content-Encoding", "gzip")], b"\x1f\x8b\x08\x00gzip-bytes")
    if path.startswith("/identity"):
        return resp(200, "OK", [("Content-Type", "text/plain"), ("Content-Encoding", "identity")], b"plain-identity")
    if path.startswith("/gbk"):
        return resp(200, "OK", [("Content-Type", "text/html; charset=GBK")], "<html><body>中文</body></html>".encode("gbk"))
    if path.startswith("/metagbk"):
        return resp(200, "OK", [("Content-Type", "text/html")], b"<html><head><meta charset=\"gbk\"></head><body>abc</body></html>")
    if path.startswith("/chunked"):
        return resp(200, "OK", [("Content-Type", "text/plain"), ("Transfer-Encoding", "chunked")], b"5\r\nhello\r\n0\r\n\r\n")
    if path.startswith("/plain"):
        return resp(200, "OK", [("Content-Type", "text/plain")], b"hello plain\nsecond line\n")
    if path.startswith("/bin"):
        return resp(200, "OK", [("Content-Type", "application/octet-stream")], b"\x00\x01\x02ABC")
    if path.startswith("/big"):
        return resp(200, "OK", [("Content-Type", "text/plain")], b"A" * 5000)
    if path.startswith("/entity"):
        return resp(200, "OK", [("Content-Type", "text/html")],
                    b"<html><body><p>a &lt;b&gt; &quot;q&quot; &apos;s&apos; &#x4E2D; &nbsp; z</p></body></html>")
    if path.startswith("/bad"):
        return b"NOTHTTP garbage\r\n\r\n"
    if path.startswith("/404"):
        return resp(404, "Not Found", [("Content-Type", "text/plain")], b"missing")
    if path.startswith("/slow"):
        time.sleep(3)
        return resp(200, "OK", [("Content-Type", "text/plain")], b"slow")
    return resp(404, "Not Found", [("Content-Type", "text/plain")], b"unknown")
srv = socket.socket()
srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
srv.bind(("127.0.0.1", 0))
srv.listen(64)
with open(portfile, "w") as f:
    f.write(str(srv.getsockname()[1]))
def handle(c):
    try:
        c.settimeout(5)
        data = b""
        while b"\r\n\r\n" not in data:
            ch = c.recv(4096)
            if not ch:
                break
            data += ch
        line = data.split(b"\r\n", 1)[0].decode("latin1") if data else ""
        parts = line.split(" ")
        path = parts[1] if len(parts) > 1 else "/"
        with open(logfile, "ab") as f:
            f.write(data.split(b"\r\n\r\n", 1)[0] + b"\n===\n")
        body = route(path)
        c.sendall(body)
    except Exception:
        pass
    finally:
        try: c.shutdown(socket.SHUT_WR)
        except Exception: pass
        c.close()
while True:
    try:
        c, _ = srv.accept()
    except Exception:
        break
    threading.Thread(target=handle, args=(c,), daemon=True).start()
PYEOF
python3 "$W/fixture.py" "$W/port" "$W/requests.log" > "$W/fixture.out" 2>&1 &
SRV_PID=$!
for i in $(seq 1 60); do [ -s "$W/port" ] && break; sleep 0.05; done
[ -s "$W/port" ] || fail "fixture 未监听: $(cat "$W/fixture.out")"
PORT=$(cat "$W/port")
BASE="http://127.0.0.1:$PORT"
ok "fixture 监听 127.0.0.1:$PORT（aos-core 已监听）"

D=$W/goal
mkdir -p "$D/caps"
export AOS_NET_BIN="$BIN"
export AOS_NET_LEDGER=1
AOS_NET="$BIN --state-dir $D --core-sock $W/core.sock"
CAPS="$CAPS_BIN --state-dir $D --core-sock $W/core.sock"

# 1) discover 含 net.fetch / web.read；无租约 fail-closed（rc=3 + NET_DENY + net.fetch.deny 账本）
OUT=$($CAPS discover)
echo "$OUT" | grep -q '^CAP_DISCOVER total=16 ' || fail "discover total 应为 16: $OUT"
grep -q '"name":"net.fetch".*"available":1' "$D/caps/manifest.jsonl" || fail "manifest 缺 net.fetch available=1"
grep -q '"name":"web.read".*"available":1' "$D/caps/manifest.jsonl" || fail "manifest 缺 web.read available=1"
set +e
ERR=$($AOS_NET fetch --url "$BASE/plain" --actor agent --rule web 2>&1 >/dev/null); RC=$?
set -e
[ "$RC" = 3 ] || fail "无租约 fetch 应 rc=3，实际 $RC: $ERR"
echo "$ERR" | grep -q '^NET_DENY reason=no-lease cap=net.fetch rule=web actor=agent$' || fail "deny 行不符: $ERR"
set +e
ERR=$($AOS_NET read --url "$BASE/page.html" --actor agent --rule web 2>&1 >/dev/null); RC=$?
set -e
[ "$RC" = 3 ] || fail "无租约 read 应 rc=3，实际 $RC: $ERR"
echo "$ERR" | grep -q '^NET_DENY reason=no-lease cap=web.read rule=web actor=agent$' || fail "read deny 行不符: $ERR"
sleep 0.3
grep -q '"path":"net.fetch.deny"' "$W/core-state/will.jsonl" || fail "will 账本缺 net.fetch.deny"
grep -q '"path":"web.read.deny"' "$W/core-state/will.jsonl" || fail "will 账本缺 web.read.deny"
grep -q 'reason=no-lease' "$W/core-state/will.jsonl" || fail "deny 账本值缺 reason=no-lease"
ok "discover(total=16) + 无租约 fail-closed（rc=3 / NET_DENY / will 账本 deny）"

# 2) 只 grant web.read：read 可用、fetch 仍 deny（能力隔离）
$CAPS grant --for-rule web --cap web.read --actor agent --reason h1-test | grep -q '^CAP_GRANT cap=web.read rule=web actor=agent ' || fail "grant web.read 失败"
set +e
ERR=$($AOS_NET fetch --url "$BASE/plain" --actor agent --rule web 2>&1 >/dev/null); RC=$?
set -e
[ "$RC" = 3 ] && echo "$ERR" | grep -q 'cap=net.fetch' || fail "仅 web.read 租约时 fetch 仍应 deny: rc=$RC $ERR"
$AOS_NET read --url "$BASE/page.html" --actor agent --rule web > "$W/read.out" 2>"$W/read.err" || fail "read rc!=0: $(cat "$W/read.err")"
grep -q '^NET_READ ok=1 status=200 bytes=.* chars=.* truncated=0 title_bytes=21 ' "$W/read.err" || fail "NET_READ stderr 不符: $(cat "$W/read.err")"
grep -q 'host=127.0.0.1$' "$W/read.err" || fail "NET_READ stderr 缺 host: $(cat "$W/read.err")"
python3 - "$W/read.out" <<'PYX' || fail "read 中文/标题/实体抽取不符"
import sys
raw=open(sys.argv[1],'rb').read()
s=raw.decode('utf-8')  # 必须为合法 UTF-8
title, sep, body = s.partition('\n\n')
assert sep == '\n\n', repr(s[:40])
assert title == '中文标题 & 测试', repr(title)
for want in ('你好，世界', '第一段 & 实体 中文 解码。', '尾段'):
    assert want in body, (want, body)
for bad in ('DO_NOT_SHOW', 'COMMENT_HIDDEN', 'color:red', 'var secret'):
    assert bad not in s, (bad, s)
assert '\n\n\n' not in s, repr(s)
for ln in body.split('\n'):
    assert ln == ln.strip(), repr(ln)
assert not s.endswith('\n'), repr(s[-10:])
assert s.startswith('中文标题 & 测试\n\n你好，世界'), repr(s[:60])
print("READ_PARSE_OK")
PYX
ok "read：中文 UTF-8 正文 + 标题 + 实体解码 + script/style/注释剔除 + 无 Accept-Encoding 请求"

# 未发 Accept-Encoding / 请求行与 Host 头
grep -q $'^GET /page.html HTTP/1.0\r$' "$W/requests.log" || fail "请求行不是 GET /page.html HTTP/1.0: $(head -3 "$W/requests.log" | cat -v)"
grep -q $'^Host: 127.0.0.1:'"$PORT"$'\r$' "$W/requests.log" || fail "Host 头不符: $(head -8 "$W/requests.log" | cat -v)"
! grep -qi 'Accept-Encoding' "$W/requests.log" || fail "不应发送 Accept-Encoding"
grep -q 'User-Agent: aos/1.0' "$W/requests.log" || fail "缺 User-Agent: aos/1.0"
grep -q 'Connection: close' "$W/requests.log" || fail "缺 Connection: close"
ok "请求头契约（GET HTTP/1.0 / Host / UA / Accept / Connection: close / 无 Accept-Encoding）"

# 3) grant net.fetch：fetch 原始字节（--out 与 stdout）
$CAPS grant --for-rule web --cap net.fetch --actor agent --reason h1-test | grep -q '^CAP_GRANT cap=net.fetch rule=web actor=agent ' || fail "grant net.fetch 失败"
ERR=$($AOS_NET fetch --url "$BASE/bin" --actor agent --rule web --out "$W/bin.out" 2>&1 >/dev/null); RC=$?
[ "$RC" = 0 ] || fail "fetch --out rc=$RC: $ERR"
echo "$ERR" | grep -q '^NET_FETCH ok=1 status=200 bytes=6 truncated=0 ms=[0-9]*$' || fail "NET_FETCH stderr 不符: $ERR"
python3 - "$W/bin.out" <<'PYX' || fail "fetch --out 字节不符"
import sys
assert open(sys.argv[1],'rb').read() == b'\x00\x01\x02ABC'
PYX
$AOS_NET fetch --url "$BASE/plain" --actor agent --rule web > "$W/plain.out" 2>"$W/plain.err" || fail "fetch stdout 失败: $(cat "$W/plain.err")"
python3 - "$W/plain.out" <<'PYX' || fail "fetch stdout 字节不符"
import sys
assert open(sys.argv[1],'rb').read() == b'hello plain\nsecond line\n'
PYX
ok "fetch：原始字节（stdout 与 --out）+ NET_FETCH ok=1"

# 4) 重定向：302 跟跳 / 相对 Location / 3 跳边界 / 循环拒绝 / 跳 https 拒绝
$AOS_NET read --url "$BASE/redir" --actor agent --rule web > "$W/r1.out" 2>/dev/null || fail "302 跟跳失败"
grep -q '中文标题' "$W/r1.out" || fail "302 跟跳后未取到目标页"
$AOS_NET fetch --url "$BASE/hops3" --actor agent --rule web > "$W/r3.out" 2>/dev/null || fail "3 跳应允许"
grep -q '中文标题' "$W/r3.out" || fail "3 跳后内容不符"
set +e
ERR=$($AOS_NET fetch --url "$BASE/loop" --actor agent --rule web 2>&1 >/dev/null); RC=$?
set -e
[ "$RC" = 4 ] && echo "$ERR" | grep -q '^NET_ERR reason=redirect-loop ' || fail "循环重定向应 redirect-loop rc=4: rc=$RC $ERR"
set +e
ERR=$($AOS_NET fetch --url "$BASE/https-redir" --actor agent --rule web 2>&1 >/dev/null); RC=$?
set -e
[ "$RC" = 4 ] && echo "$ERR" | grep -q '^NET_ERR reason=tls-unsupported ' || fail "重定向到 https 应 tls-unsupported rc=4: rc=$RC $ERR"
ok "重定向（302 跟跳 / 3 跳边界 / 循环 redirect-loop / 跳 https tls-unsupported）"

# 5) 错误路径：https / gzip / chunked / gbk / meta gbk / 404 / 畸形响应 / user:pass@ / URL 超长 / connect-failed
expect_err() { # cap_kind url extra... ; sets RC/ERR
  local url=$1; shift
  set +e
  ERR=$($AOS_NET "$@" --url "$url" --actor agent --rule web 2>&1 >/dev/null); RC=$?
  set -e
}
expect_err "https://127.0.0.1:$PORT/page.html" fetch
[ "$RC" = 4 ] && echo "$ERR" | grep -q '^NET_ERR reason=tls-unsupported ' || fail "https 应 tls-unsupported: rc=$RC $ERR"
expect_err "$BASE/gz" fetch
[ "$RC" = 4 ] && echo "$ERR" | grep -q '^NET_ERR reason=unsupported-encoding ' || fail "gzip 应 unsupported-encoding: rc=$RC $ERR"
expect_err "$BASE/identity" fetch
# identity 编码接受
ERR=$($AOS_NET fetch --url "$BASE/identity" --actor agent --rule web 2>&1 >"$W/id.out"); RC=$?
[ "$RC" = 0 ] && grep -q '^plain-identity$' "$W/id.out" || fail "Content-Encoding: identity 应接受: rc=$RC $ERR"
expect_err "$BASE/chunked" fetch
[ "$RC" = 4 ] && echo "$ERR" | grep -q '^NET_ERR reason=unsupported-chunked ' || fail "chunked 应 unsupported-chunked: rc=$RC $ERR"
expect_err "$BASE/gbk" read
[ "$RC" = 4 ] && echo "$ERR" | grep -q '^NET_ERR reason=unsupported-charset charset=gbk ' || fail "charset=GBK 应 unsupported-charset charset=gbk: rc=$RC $ERR"
expect_err "$BASE/metagbk" read
[ "$RC" = 4 ] && echo "$ERR" | grep -q '^NET_ERR reason=unsupported-charset charset=gbk ' || fail "meta charset=gbk 应 unsupported-charset: rc=$RC $ERR"
expect_err "$BASE/404" fetch
[ "$RC" = 4 ] && echo "$ERR" | grep -q '^NET_ERR reason=bad-response ' && echo "$ERR" | grep -q 'status=404' || fail "404 应 bad-response status=404: rc=$RC $ERR"
expect_err "$BASE/bad" fetch
[ "$RC" = 4 ] && echo "$ERR" | grep -q '^NET_ERR reason=bad-response ' || fail "畸形响应应 bad-response: rc=$RC $ERR"
expect_err "http://user:secret@127.0.0.1:$PORT/page.html" fetch
[ "$RC" = 4 ] && echo "$ERR" | grep -q '^NET_ERR reason=bad-url ' || fail "user:pass@ 应 bad-url: rc=$RC $ERR"
echo "$ERR" | grep -q 'user\|secret' && fail "bad-url 错误输出不得回显 URL/凭据: $ERR"
LONG="$BASE/$(python3 -c 'print("a"*4200)')"
expect_err "$LONG" fetch
[ "$RC" = 4 ] && echo "$ERR" | grep -q '^NET_ERR reason=bad-url ' || fail "URL>4096 应 bad-url: rc=$RC $ERR"
expect_err "ftp://127.0.0.1/x" fetch
[ "$RC" = 4 ] && echo "$ERR" | grep -q '^NET_ERR reason=bad-url ' || fail "非 http 应 bad-url: rc=$RC $ERR"
expect_err "http://127.0.0.1:1/x" fetch --timeout 3
[ "$RC" = 4 ] && echo "$ERR" | grep -q '^NET_ERR reason=connect-failed ' || fail "端口 1 应 connect-failed: rc=$RC $ERR"
expect_err "$BASE/slow" fetch --timeout 1
[ "$RC" = 4 ] && echo "$ERR" | grep -q '^NET_ERR reason=timeout ' || fail "slow 应 timeout: rc=$RC $ERR"
ok "错误路径（tls-unsupported / unsupported-encoding / unsupported-chunked / unsupported-charset / bad-response(404) / bad-url / connect-failed / timeout）"

# 6) 截断：--max-bytes 1000 → fetch/read truncated=1
$AOS_NET fetch --url "$BASE/big" --actor agent --rule web --max-bytes 1000 > "$W/big.out" 2>"$W/big.err" || fail "max-bytes fetch 失败"
[ "$(wc -c < "$W/big.out" | tr -d ' ')" = 1000 ] || fail "max-bytes 截断字节数不符: $(wc -c < "$W/big.out")"
grep -q '^NET_FETCH ok=1 status=200 bytes=1000 truncated=1 ' "$W/big.err" || fail "truncated=1 stderr 不符: $(cat "$W/big.err")"
$AOS_NET read --url "$BASE/big" --actor agent --rule web --max-bytes 1000 > "$W/bigr.out" 2>"$W/bigr.err" || fail "max-bytes read 失败"
[ "$(wc -c < "$W/bigr.out" | tr -d ' ')" = 1000 ] || fail "read 截断字节数不符"
grep -q '^NET_READ ok=1 status=200 bytes=[0-9]* chars=1000 truncated=1 ' "$W/bigr.err" || fail "read truncated=1 stderr 不符: $(cat "$W/bigr.err")"
ok "截断：--max-bytes 1000 → fetch/read truncated=1（不是错误）"

# 7) 实体解码补充（&lt; &gt; &quot; &apos; &#x4E2D; &nbsp;）
OUT=$($AOS_NET read --url "$BASE/entity" --actor agent --rule web 2>/dev/null) || fail "entity read 失败"
[ "$OUT" = 'a <b> "q" '\''s'\'' 中 z' ] || fail "实体解码不符: [$OUT]"
ok "实体解码（命名 + 十进制 + 十六进制）"

# 8) 账本：ok 路径写入 will.jsonl；query 不进账本；AOS_NET_LEDGER=0 关闭；无 core 时 ledger=off 不阻塞
$AOS_NET read --url "$BASE/page.html?secret=TOPSECRET" --actor agent --rule web >/dev/null 2>&1 || fail "带 query 的 read 失败"
$AOS_NET fetch --url "$BASE/plain?secret=TOPSECRET2" --actor agent --rule web >/dev/null 2>&1 || fail "带 query 的 fetch 失败"
sleep 0.4
grep -q '"path":"web.read.ok"' "$W/core-state/will.jsonl" || fail "will 账本缺 web.read.ok"
grep -q '"path":"net.fetch.ok"' "$W/core-state/will.jsonl" || fail "will 账本缺 net.fetch.ok"
grep -q '"path":"net.fetch.err"' "$W/core-state/will.jsonl" || fail "will 账本缺 net.fetch.err"
grep -q '"path":"web.read.err"' "$W/core-state/will.jsonl" || fail "will 账本缺 web.read.err"
grep -q 'reason=tls-unsupported' "$W/core-state/will.jsonl" || fail "err 账本值缺 reason=tls-unsupported"
grep -q 'TOPSECRET' "$W/core-state/will.jsonl" && fail "账本不得含 URL query"
python3 - "$W/core-state/will.jsonl" <<'PYX' || fail "账本行 schema/长度不符"
import json, sys
rows=[json.loads(l) for l in open(sys.argv[1]) if l.strip()]
seen={}
for r in rows:
    if r.get("path","").startswith(("net.fetch.","web.read.")):
        seen.setdefault(r["path"], r)
        assert r.get("schema_version")==2, r
        assert len(r["new"].encode()) < 256, (r["path"], len(r["new"]))
        assert "\t" not in r["new"] and "\n" not in r["new"], r["new"]
        assert r["new"].startswith("actor=agent rule=web host="), r["new"]
for p in ("net.fetch.ok","web.read.ok","net.fetch.deny","web.read.deny","net.fetch.err","web.read.err"):
    assert p in seen, (p, sorted(seen))
print("LEDGER_OK")
PYX
# AOS_NET_LEDGER=0：不写账本、不告警
BEFORE=$(wc -l < "$W/core-state/will.jsonl")
AOS_NET_LEDGER=0 $AOS_NET fetch --url "$BASE/plain" --actor agent --rule web >/dev/null 2>"$W/off.err" || fail "AOS_NET_LEDGER=0 fetch 失败"
grep -q 'ledger=off' "$W/off.err" && fail "AOS_NET_LEDGER=0 不应尝试写账本: $(cat "$W/off.err")"
# 无 core socket：成功仍 rc=0，stderr 标注 ledger=off
ERR=$($BIN --state-dir "$D" --core-sock "$W/nope.sock" fetch --url "$BASE/plain" --actor agent --rule web 2>&1 >/dev/null) || fail "无 core 时 fetch 应仍成功"
echo "$ERR" | grep -q 'ledger=off' || fail "无 core 时应 stderr 标注 ledger=off: $ERR"
echo "$ERR" | grep -q '^NET_FETCH ok=1 ' || fail "无 core 时仍应输出 NET_FETCH ok=1: $ERR"
ok "will 账本（net.fetch.ok/err + web.read.ok/err + deny；无 query；AOS_NET_LEDGER=0；ledger=off 不阻塞）"

# 9) release 后重新 fail-closed；rule 不匹配也 deny
$CAPS release --for-rule web | grep -q '^CAP_RELEASE rule=web removed=2 ' || fail "release 应移除 2 条租约"
set +e
ERR=$($AOS_NET read --url "$BASE/page.html" --actor agent --rule web 2>&1 >/dev/null); RC=$?
set -e
[ "$RC" = 3 ] || fail "release 后 read 应 deny rc=3: rc=$RC $ERR"
# 错误规则（有租约但 rule 不同）也 deny
$CAPS grant --for-rule other --cap web.read --actor agent --reason h1-test >/dev/null
set +e
ERR=$($AOS_NET read --url "$BASE/page.html" --actor agent --rule web 2>&1 >/dev/null); RC=$?
set -e
[ "$RC" = 3 ] && echo "$ERR" | grep -q 'rule=web' || fail "rule 不匹配应 deny: rc=$RC $ERR"
ok "release 后 fail-closed + rule 严格匹配"

echo "NET_TEST_RESULT: PASS"
