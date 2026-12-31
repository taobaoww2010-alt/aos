#!/usr/bin/env bash
# aos-net 功能/严格链测试（包 H1：联网取数 net.fetch + 网页阅读 web.read；包 H15：resolve / 解压 / GBK / 链接；
# 包 H2：HTTPS/TLS 强制校验 / --cacert / AOS_NET_CAFILE / TLS 失败 slug / scheme= 字段）。
# 覆盖：fail-closed 租约（deny rc=3）、grant 后 fetch/read ok、UTF-8 中文正文抽取、
#       script/style/注释剔除、实体解码、302 跟跳（含 3 跳边界/相对 Location/循环拒绝）、
#       https 无租约 deny、https read/fetch 成功（IP SAN + DNS/SNI）、AOS_NET_CAFILE/--cacert 优先级、
#       不可信 CA(verify=20)/主机名不符(62)/过期(10)/握手失败/CA 缺失空文件/降级拒绝 tls-downgrade、
#       http→https 升级与 https→https 重定向、RSA 叶证、aos-tls-fixture、账本 scheme=https、
#       gzip/deflate 解压与损坏拒绝、charset=gbk（头 + meta + 7445 码位 golden）、
#       chunked 拒绝、404/畸形响应、--max-bytes 截断 truncated=1、user:pass@ 拒绝、URL 超长、
#       connect-failed、resolve（前缀剥离/URL 透传/主机名/模板优先级/坏模板/空查询）、
#       read --query（NET_RESOLVE 先行/--url-out）、<a href> 链接提取（--links-out/重定向基/去重/64 上限）、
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
TLS_SRV_PID=""
FIX_SRV_PID=""
cleanup(){ for p in "$SRV_PID" "$CORE_PID" "$TLS_SRV_PID" "$FIX_SRV_PID"; do [ -n "$p" ] && kill "$p" 2>/dev/null || true; done; wait 2>/dev/null || true; rm -rf "$W"; }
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
unset AOS_NET_SEARCH || true
unset AOS_NET_CAFILE || true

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
import socket, sys, threading, time, os, struct, zlib
import gzip as gz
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

def gzip_flags(data):
    co = zlib.compressobj(9, zlib.DEFLATED, -15)
    raw = co.compress(data) + co.flush()
    h = (b"\x1f\x8b\x08\x1e\x00\x00\x00\x00\x00\xff" + b"\x04\x00ABCD" +
         b"page.html\x00" + b"cmt\x00" + b"\x12\x34")
    return h + raw + struct.pack("<II", zlib.crc32(data) & 0xffffffff, len(data) & 0xffffffff)

def gb_chars():
    out = []
    for l in range(0xA1, 0xF8):
        for t in range(0xA1, 0xFF):
            try:
                ch = bytes([l, t]).decode("gb2312")
            except UnicodeDecodeError:
                continue
            if len(ch) == 1:
                out.append(ch)
    return "".join(out)
GB_ALL = gb_chars()
if len(GB_ALL) != 7445:
    raise SystemExit("gb2312 golden count %d != 7445" % len(GB_ALL))
GBALLPAGE = b"<html><body><p>" + GB_ALL.encode("gb2312") + b"</p></body></html>"
GBKPAGE = ("<html><head><title>渲染测试</title></head><body>"
           "<p>渲染 中文 页面 GBK 正常。</p></body></html>").encode("gbk")
GBKMETAPAGE = ("<html><head><meta charset=\"gbk\"></head><body>"
               "<p>渲染 中文</p></body></html>").encode("gbk")
GBKEXTPAGE = "<html><body><p>AB镕CD</p></body></html>".encode("gbk")
LINKPAGE = (
    '<html><head><title>链接</title></head><body>'
    '<a href="rel.html">1</a>'
    '<a href="/abs.html">2</a>'
    '<a href="http://other.test/p?x=1&amp;y=2">3</a>'
    '<a href="//proto.test/q">4</a>'
    '<a href="../up.html">5</a>'
    '<a href="?q=1">6</a>'
    '<a href="#frag">f</a>'
    '<a href="javascript:void(0)">j</a>'
    '<a href="mailto:a@b.c">m</a>'
    '<a href="https://secure.test/s">s</a>'
    '<a href="rel.html">dup</a>'
    "<a href='single.html'>s2</a>"
    '<a href=unquoted.html>u2</a>'
    '<a name="anchor">no href</a>'
    '<A HREF="Upper.html">up</A>'
    '<a href = " spaced.html ">sp</a>'
    '<a href="tel:+123">t</a>'
    '<a href="data:text/plain,x">d</a>'
    '<a href="">empty</a>'
    '</body></html>'
).encode("utf-8")
FINALPAGE = (b'<html><body><p>final</p>'
             b'<a href="child.html">c</a>'
             b'<a href="../up2.html">u</a>'
             b'<a href="/root.html">r</a>'
             b'<a href="https://x.test/y">s</a>'
             b'</body></html>')
MANYPAGE = ("<html><body>" + "".join('<a href="/m%d">x</a>' % i for i in range(70)) +
            "</body></html>").encode("utf-8")
NOLINKPAGE = b"<html><body><p>no links here</p></body></html>"
SEARCHPAGE = ("<html><head><title>搜索结果</title></head><body>"
              "<p>夜航星图 结果页</p></body></html>").encode("utf-8")
FDICT_FLG = [f for f in range(256) if (f & 0x20) and ((0x78 << 8 | f) % 31 == 0)][0]

def route(path):
    if path.startswith("/page.html") or path.startswith("/rel"):
        return resp(200, "OK", [("Content-Type", "text/html; charset=utf-8")], PAGE)
    if path.startswith("/redir"):
        return resp(302, "Found", [("Location", "/page.html")], b"")
    if path.startswith("/hops3"):
        return resp(302, "Found", [("Location", "/hops2")], b"")
    if path.startswith("/hops2"):
        return resp(302, "Found", [("Location", "/hops1")], b"")
    if path.startswith("/hops1"):
        return resp(302, "Found", [("Location", "/page.html")], b"")
    if path.startswith("/loop"):
        return resp(302, "Found", [("Location", "/loop")], b"")
    if path.startswith("/https-redir") or path.startswith("/tls-up"):
        tp = open(os.path.join(os.path.dirname(portfile), "tlsport")).read().strip()
        return resp(302, "Found", [("Location", "https://127.0.0.1:%s/tls/ok" % tp)], b"")
    if path.startswith("/tls/ok-http"):
        return resp(200, "OK", [("Content-Type", "text/html; charset=utf-8")],
                    b"<html><body><p>FINAL_HTTP_OK</p></body></html>")
    # --- gzip（包 H15） ---
    if path.startswith("/gzpage"):
        return resp(200, "OK", [("Content-Type", "text/html; charset=utf-8"),
                                ("Content-Encoding", "gzip")], gz.compress(PAGE))
    if path.startswith("/gzmult"):
        return resp(200, "OK", [("Content-Type", "text/plain"), ("Content-Encoding", "gzip")],
                    gz.compress(b"Hello ") + gz.compress(b"World\n"))
    if path.startswith("/gzflags"):
        return resp(200, "OK", [("Content-Type", "text/plain"), ("Content-Encoding", "x-gzip")],
                    gzip_flags(b"flags-ok\n"))
    if path.startswith("/gzbadcrc"):
        b = bytearray(gz.compress(PAGE)); b[-8] ^= 0xFF
        return resp(200, "OK", [("Content-Type", "text/html"), ("Content-Encoding", "gzip")], bytes(b))
    if path.startswith("/gzbadisize"):
        b = bytearray(gz.compress(PAGE)); b[-1] ^= 0x01
        return resp(200, "OK", [("Content-Type", "text/html"), ("Content-Encoding", "gzip")], bytes(b))
    if path.startswith("/gztrunc"):
        return resp(200, "OK", [("Content-Type", "text/html"), ("Content-Encoding", "gzip")],
                    gz.compress(PAGE)[:-12])
    if path.startswith("/gzbig"):
        return resp(200, "OK", [("Content-Type", "text/plain"), ("Content-Encoding", "gzip")],
                    gz.compress(b"A" * 2500000))
    # --- deflate（zlib 封装） ---
    if path.startswith("/zlibraw"):
        co = zlib.compressobj(9, zlib.DEFLATED, -15)
        raw = co.compress(PAGE) + co.flush()
        return resp(200, "OK", [("Content-Type", "text/html"), ("Content-Encoding", "deflate")], raw)
    if path.startswith("/zlibbadadler"):
        b = bytearray(zlib.compress(b"adler-body")); b[-1] ^= 0x01
        return resp(200, "OK", [("Content-Type", "text/plain"), ("Content-Encoding", "deflate")], bytes(b))
    if path.startswith("/zlibfdict"):
        return resp(200, "OK", [("Content-Type", "text/plain"), ("Content-Encoding", "deflate")],
                    bytes([0x78, FDICT_FLG]) + b"\x00\x00\x00\x00")
    if path.startswith("/zlib"):
        return resp(200, "OK", [("Content-Type", "text/html; charset=utf-8"),
                                ("Content-Encoding", "deflate")], zlib.compress(PAGE))
    # --- 其它编码 ---
    if path.startswith("/br"):
        return resp(200, "OK", [("Content-Type", "text/plain"), ("Content-Encoding", "br")], b"br-bytes")
    if path.startswith("/encmix"):
        return resp(200, "OK", [("Content-Type", "text/plain"), ("Content-Encoding", "gzip, br")], b"mix")
    if path.startswith("/identity"):
        return resp(200, "OK", [("Content-Type", "text/plain"), ("Content-Encoding", "identity")], b"plain-identity")
    # --- GBK / charset ---
    if path.startswith("/gbk2"):
        return resp(200, "OK", [("Content-Type", "text/html; charset=GB2312")], GBKPAGE)
    if path.startswith("/gbkmeta"):
        return resp(200, "OK", [("Content-Type", "text/html")], GBKMETAPAGE)
    if path.startswith("/gbkext"):
        return resp(200, "OK", [("Content-Type", "text/html; charset=gbk")], GBKEXTPAGE)
    if path.startswith("/gbkall"):
        return resp(200, "OK", [("Content-Type", "text/html; charset=gb2312")], GBALLPAGE)
    if path.startswith("/gbk"):
        return resp(200, "OK", [("Content-Type", "text/html; charset=GBK")], "<html><body>中文</body></html>".encode("gbk"))
    if path.startswith("/gbz"):
        return resp(200, "OK", [("Content-Type", "text/html; charset=gb2312"),
                                ("Content-Encoding", "gzip")], gz.compress(GBKPAGE))
    if path.startswith("/gb18030"):
        return resp(200, "OK", [("Content-Type", "text/html; charset=gb18030")], b"<html><body>abc</body></html>")
    if path.startswith("/big5"):
        return resp(200, "OK", [("Content-Type", "text/html; charset=big5")], b"<html><body>abc</body></html>")
    # --- 链接（包 H15） ---
    if path.startswith("/links/go"):
        return resp(302, "Found", [("Location", "/sub/dir/final.html")], b"")
    if path.startswith("/sub/dir/final.html"):
        return resp(200, "OK", [("Content-Type", "text/html; charset=utf-8")], FINALPAGE)
    if path.startswith("/links/"):
        return resp(200, "OK", [("Content-Type", "text/html; charset=utf-8")], LINKPAGE)
    if path.startswith("/many"):
        return resp(200, "OK", [("Content-Type", "text/html; charset=utf-8")], MANYPAGE)
    if path.startswith("/nolinks"):
        return resp(200, "OK", [("Content-Type", "text/html; charset=utf-8")], NOLINKPAGE)
    if path.startswith("/search"):
        return resp(200, "OK", [("Content-Type", "text/html; charset=utf-8")], SEARCHPAGE)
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
            if data[:2] == b"\x16\x03":
                break
        if data[:2] == b"\x16\x03":
            # 包 H2：对明文 http 端口发 TLS ClientHello → 立即回明文 400（客户端应 tls-handshake-failed）
            c.sendall(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            return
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

# 包 H2：本地 TLS fixture（python3 ssl；已入库测试证书 h2-certs；4 张叶证各一个只绑 127.0.0.1 的监听）
CERTDIR="$SRC/h2-certs"
[ -f "$CERTDIR/ca.pem" ] && [ -f "$CERTDIR/other-ca.pem" ] && [ -f "$CERTDIR/leaf-ok.key" ] || fail "缺 h2-certs 测试证书: $CERTDIR"
cat > "$W/tlsfixture.py" <<'PYEOF'
import os, socket, ssl, sys, threading, time
certdir, portfile, sni_log, httpport = sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4])
OKPAGE = ("<html><head><meta charset=\"utf-8\"><title>TLS \u6807\u9898</title></head>"
          "<body><p>HTTPS \u6b63\u6587 ok</p></body></html>").encode("utf-8")
FINAL = b"<html><body><p>TLS_FINAL_OK</p></body></html>"
def resp(status, reason, headers, body):
    h = "HTTP/1.1 %d %s\r\n" % (status, reason)
    for k, v in headers:
        h += "%s: %s\r\n" % (k, v)
    if not any(k.lower() == "content-length" for k, _ in headers):
        h += "Content-Length: %d\r\n" % len(body)
    h += "Connection: close\r\n\r\n"
    return h.encode("latin1") + body
def route(path, okport):
    if path.startswith("/tls/final"):
        return resp(200, "OK", [("Content-Type", "text/html; charset=utf-8")], FINAL)
    if path.startswith("/tls/redir-https"):
        return resp(302, "Found", [("Location", "https://127.0.0.1:%d/tls/final" % okport)], b"")
    if path.startswith("/tls/redir-relative"):
        return resp(302, "Found", [("Location", "/tls/final")], b"")
    if path.startswith("/tls/proto-rel"):
        return resp(302, "Found", [("Location", "//127.0.0.1:%d/tls/final" % okport)], b"")
    if path.startswith("/tls/down"):
        return resp(302, "Found", [("Location", "http://127.0.0.1:%d/tls/ok-http" % httpport)], b"")
    return resp(200, "OK", [("Content-Type", "text/html; charset=utf-8")], OKPAGE)
def sni_cb(sslobj, server_name, ctx):
    with open(sni_log, "a") as f:
        f.write((server_name if server_name else "-") + "\n")
    return None
def mk(cert, key):
    s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    s.bind(("127.0.0.1", 0))
    s.listen(16)
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    ctx.minimum_version = ssl.TLSVersion.TLSv1_2
    ctx.load_cert_chain(os.path.join(certdir, cert), os.path.join(certdir, key))
    ctx.sni_callback = sni_cb
    return s, ctx
L = {}
for name, cert, key in [("ok", "leaf-ok.pem", "leaf-ok.key"),
                        ("wronghost", "leaf-wronghost.pem", "leaf-wronghost.key"),
                        ("expired", "leaf-expired.pem", "leaf-expired.key"),
                        ("rsa", "leaf-ok-rsa.pem", "leaf-ok-rsa.key")]:
    s, ctx = mk(cert, key)
    L[name] = (s, ctx, s.getsockname()[1])
OKPORT = L["ok"][2]
def serve(name):
    s, ctx, _ = L[name]
    while True:
        try:
            c, _ = s.accept()
        except Exception:
            break
        try:
            c.settimeout(5)
            tls = ctx.wrap_socket(c, server_side=True)
            data = b""
            while b"\r\n\r\n" not in data and len(data) < 65536:
                ch = tls.recv(4096)
                if not ch:
                    break
                data += ch
            line = data.split(b"\r\n", 1)[0].decode("latin1") if data else ""
            parts = line.split(" ")
            path = parts[1] if len(parts) > 1 else "/"
            tls.sendall(route(path, OKPORT))
            try: tls.shutdown(socket.SHUT_RDWR)
            except Exception: pass
            tls.close()
        except Exception:
            try: c.close()
            except Exception: pass
for name in L:
    threading.Thread(target=serve, args=(name,), daemon=True).start()
tmp = portfile + ".tmp"
with open(tmp, "w") as f:
    f.write("%d %d %d %d\n" % (L["ok"][2], L["wronghost"][2], L["expired"][2], L["rsa"][2]))
os.replace(tmp, portfile)
while True:
    time.sleep(3600)
PYEOF
python3 "$W/tlsfixture.py" "$CERTDIR" "$W/tlsports" "$W/sni.log" "$PORT" > "$W/tlsfixture.out" 2>&1 &
TLS_SRV_PID=$!
for i in $(seq 1 100); do [ -s "$W/tlsports" ] && break; sleep 0.05; done
[ -s "$W/tlsports" ] || fail "TLS fixture 未监听: $(cat "$W/tlsfixture.out")"
read -r T_OK T_WH T_EXP T_RSA < "$W/tlsports"
printf '%s\n' "$T_OK" > "$W/tlsport"
ok "fixture 监听 127.0.0.1:$PORT（HTTP）+ TLS fixture ok=$T_OK wronghost=$T_WH expired=$T_EXP rsa=$T_RSA（aos-core 已监听）"

D=$W/goal
mkdir -p "$D/caps"
export AOS_NET_BIN="$BIN"
export AOS_NET_LEDGER=1
AOS_NET="$BIN --state-dir $D --core-sock $W/core.sock"
CAPS="$CAPS_BIN --state-dir $D --core-sock $W/core.sock"

# try <cmd...>：stdout → $W/try.out，stderr → $W/try.err，RC = 退出码
try(){ set +e; "$@" > "$W/try.out" 2> "$W/try.err"; RC=$?; set -e; }

if [ -e /etc/aos/net.conf ]; then HAVE_ETC_CONF=1; else HAVE_ETC_CONF=0; fi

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
# 无租约的 read --query：仍先 NET_DENY（不解析/不联网/不写 url-out）
try $AOS_NET read --query "夜航星图" --search "$BASE/search?q={q}" --url-out "$W/deny.url" --actor agent --rule web
[ "$RC" = 3 ] || fail "无租约 read --query 应 rc=3: rc=$RC $(cat "$W/try.err")"
grep -q '^NET_DENY reason=no-lease cap=web.read rule=web actor=agent$' "$W/try.err" || fail "read --query deny 行不符: $(cat "$W/try.err")"
[ ! -e "$W/deny.url" ] || fail "无租约不得写 --url-out"
sleep 0.3
grep -q '"path":"net.fetch.deny"' "$W/core-state/will.jsonl" || fail "will 账本缺 net.fetch.deny"
grep -q '"path":"web.read.deny"' "$W/core-state/will.jsonl" || fail "will 账本缺 web.read.deny"
grep -q 'reason=no-lease' "$W/core-state/will.jsonl" || fail "deny 账本值缺 reason=no-lease"
ok "discover(total=16) + 无租约 fail-closed（rc=3 / NET_DENY / will 账本 deny；--query 同样不越权）"

# 2) 只 grant web.read：read 可用、fetch 仍 deny（能力隔离）
$CAPS grant --for-rule web --cap web.read --actor agent --reason h1-test | grep -q '^CAP_GRANT cap=web.read rule=web actor=agent ' || fail "grant web.read 失败"
set +e
ERR=$($AOS_NET fetch --url "$BASE/plain" --actor agent --rule web 2>&1 >/dev/null); RC=$?
set -e
[ "$RC" = 3 ] && echo "$ERR" | grep -q 'cap=net.fetch' || fail "仅 web.read 租约时 fetch 仍应 deny: rc=$RC $ERR"
$AOS_NET read --url "$BASE/page.html" --actor agent --rule web > "$W/read.out" 2>"$W/read.err" || fail "read rc!=0: $(cat "$W/read.err")"
grep -q '^NET_READ ok=1 status=200 bytes=.* chars=.* truncated=0 title_bytes=21 ' "$W/read.err" || fail "NET_READ stderr 不符: $(cat "$W/read.err")"
grep -q ' host=127.0.0.1 enc=identity charset=utf-8 bad=0 links=0 scheme=http$' "$W/read.err" || fail "NET_READ stderr 缺 host/enc/charset/bad/links: $(cat "$W/read.err")"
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
ok "read：中文 UTF-8 正文 + 标题 + 实体解码 + script/style/注释剔除"

# 请求行与请求头契约（包 H15：必须发 Accept-Encoding: gzip）
grep -q $'^GET /page.html HTTP/1.0\r$' "$W/requests.log" || fail "请求行不是 GET /page.html HTTP/1.0: $(head -3 "$W/requests.log" | cat -v)"
grep -q $'^Host: 127.0.0.1:'"$PORT"$'\r$' "$W/requests.log" || fail "Host 头不符: $(head -8 "$W/requests.log" | cat -v)"
grep -q $'^Accept-Encoding: gzip\r$' "$W/requests.log" || fail "请求头应含 Accept-Encoding: gzip"
grep -q 'User-Agent: aos/1.0' "$W/requests.log" || fail "缺 User-Agent: aos/1.0"
grep -q 'Connection: close' "$W/requests.log" || fail "缺 Connection: close"
ok "请求头契约（GET HTTP/1.0 / Host / UA / Accept-Encoding: gzip / Connection: close）"

# 3) grant net.fetch：fetch 原始字节（--out 与 stdout）
$CAPS grant --for-rule web --cap net.fetch --actor agent --reason h1-test | grep -q '^CAP_GRANT cap=net.fetch rule=web actor=agent ' || fail "grant net.fetch 失败"
ERR=$($AOS_NET fetch --url "$BASE/bin" --actor agent --rule web --out "$W/bin.out" 2>&1 >/dev/null); RC=$?
[ "$RC" = 0 ] || fail "fetch --out rc=$RC: $ERR"
echo "$ERR" | grep -q '^NET_FETCH ok=1 status=200 bytes=6 truncated=0 ms=[0-9]* enc=identity scheme=http$' || fail "NET_FETCH stderr 不符: $ERR"
python3 - "$W/bin.out" <<'PYX' || fail "fetch --out 字节不符"
import sys
assert open(sys.argv[1],'rb').read() == b'\x00\x01\x02ABC'
PYX
$AOS_NET fetch --url "$BASE/plain" --actor agent --rule web > "$W/plain.out" 2>"$W/plain.err" || fail "fetch stdout 失败: $(cat "$W/plain.err")"
python3 - "$W/plain.out" <<'PYX' || fail "fetch stdout 字节不符"
import sys
assert open(sys.argv[1],'rb').read() == b'hello plain\nsecond line\n'
PYX
ok "fetch：原始字节（stdout 与 --out）+ NET_FETCH ok=1 enc=identity"

# 4) 重定向：302 跟跳 / 3 跳边界 / 循环拒绝 / http→https 升级允许（包 H2；旧 H1 为 tls-unsupported 拒绝）
$AOS_NET read --url "$BASE/redir" --actor agent --rule web > "$W/r1.out" 2>/dev/null || fail "302 跟跳失败"
grep -q '中文标题' "$W/r1.out" || fail "302 跟跳后未取到目标页"
$AOS_NET fetch --url "$BASE/hops3" --actor agent --rule web > "$W/r3.out" 2>/dev/null || fail "3 跳应允许"
grep -q '中文标题' "$W/r3.out" || fail "3 跳后内容不符"
set +e
ERR=$($AOS_NET fetch --url "$BASE/loop" --actor agent --rule web 2>&1 >/dev/null); RC=$?
set -e
[ "$RC" = 4 ] && echo "$ERR" | grep -q '^NET_ERR reason=redirect-loop ' || fail "循环重定向应 redirect-loop rc=4: rc=$RC $ERR"
# 包 H2：http→https 升级允许（明文 demo 站 302 到 https://127.0.0.1:<T_OK>/tls/ok；需 --cacert 信任测试 CA）
$AOS_NET --cacert "$CERTDIR/ca.pem" read --url "$BASE/https-redir" --actor agent --rule web > "$W/up.out" 2> "$W/up.err" || fail "http→https 升级应允许: $(cat "$W/up.err")"
grep -q 'HTTPS 正文 ok' "$W/up.out" || fail "http→https 升级后正文不符: $(cat "$W/up.out")"
grep -q '^NET_READ ok=1 status=200 bytes=[0-9]* chars=[0-9]* truncated=0 title_bytes=10 ms=[0-9]* host=127.0.0.1 enc=identity charset=utf-8 bad=0 links=0 scheme=https$' "$W/up.err" || fail "http→https 升级后 NET_READ 应为 scheme=https: $(cat "$W/up.err")"
ok "重定向（302 跟跳 / 3 跳边界 / 循环 redirect-loop / http→https 升级允许且 scheme=https）"

# 5) 错误路径：https 打明文端口（包 H2：TLS 握手失败，旧 H1 为 tls-unsupported）/ br 编码 / chunked / 不支持 charset(big5, gb18030) / 404 / 畸形 / user:pass@ / URL 超长 / connect-failed / timeout
expect_err() { # url cmd... ; sets RC/ERR
  local url=$1; shift
  set +e
  ERR=$($AOS_NET "$@" --url "$url" --actor agent --rule web 2>&1 >/dev/null); RC=$?
  set -e
}
expect_err "https://127.0.0.1:$PORT/page.html" fetch
[ "$RC" = 4 ] && echo "$ERR" | grep -q '^NET_ERR reason=tls-handshake-failed host=127.0.0.1 port='"$PORT"' ms=[0-9]* scheme=https$' || fail "https 打明文端口应 tls-handshake-failed scheme=https: rc=$RC $ERR"
[ ! -s "$W/try.out" ] || fail "tls-handshake-failed 时 stdout 应为空"
expect_err "$BASE/br" fetch
[ "$RC" = 4 ] && echo "$ERR" | grep -q '^NET_ERR reason=unsupported-encoding encoding=br ' || fail "Content-Encoding: br 应 unsupported-encoding encoding=br: rc=$RC $ERR"
expect_err "$BASE/br" read
[ "$RC" = 4 ] && echo "$ERR" | grep -q '^NET_ERR reason=unsupported-encoding encoding=br ' || fail "read br 应 unsupported-encoding: rc=$RC $ERR"
expect_err "$BASE/identity" fetch
# identity 编码接受
ERR=$($AOS_NET fetch --url "$BASE/identity" --actor agent --rule web 2>&1 >"$W/id.out"); RC=$?
[ "$RC" = 0 ] && grep -q '^plain-identity$' "$W/id.out" || fail "Content-Encoding: identity 应接受: rc=$RC $ERR"
echo "$ERR" | grep -q ' enc=identity scheme=http$' || fail "identity 应 enc=identity: $ERR"
expect_err "$BASE/chunked" fetch
[ "$RC" = 4 ] && echo "$ERR" | grep -q '^NET_ERR reason=unsupported-chunked ' || fail "chunked 应 unsupported-chunked: rc=$RC $ERR"
expect_err "$BASE/gb18030" read
[ "$RC" = 4 ] && echo "$ERR" | grep -q '^NET_ERR reason=unsupported-charset charset=gb18030 ' || fail "charset=gb18030 应 unsupported-charset charset=gb18030: rc=$RC $ERR"
expect_err "$BASE/big5" read
[ "$RC" = 4 ] && echo "$ERR" | grep -q '^NET_ERR reason=unsupported-charset charset=big5 ' || fail "charset=big5 应 unsupported-charset charset=big5: rc=$RC $ERR"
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
ok "错误路径（https 打明文端口→tls-handshake-failed / unsupported-encoding(br) / unsupported-chunked / unsupported-charset(gb18030,big5) / bad-response(404) / bad-url / connect-failed / timeout）"

# 5b) gzip / deflate 解压（包 H15）
$AOS_NET read --url "$BASE/page.html" --actor agent --rule web > "$W/page.ref" 2>/dev/null || fail "基线 read 失败"
$AOS_NET read --url "$BASE/gzpage" --actor agent --rule web > "$W/gzpage.out" 2> "$W/gzpage.err" || fail "gzip read 失败: $(cat "$W/gzpage.err")"
cmp -s "$W/page.ref" "$W/gzpage.out" || fail "gzip 解压后 read stdout 应与 identity 逐字节相同"
grep -q " enc=gzip charset=utf-8 bad=0 links=0 scheme=http$" "$W/gzpage.err" || fail "gzpage stderr 不符: $(cat "$W/gzpage.err")"
# bytes= 为解压后实体长度（PAGE 原长）
PAGELEN=$(python3 - "$W/gzpage.err" <<'PYX'
import re,sys
s=open(sys.argv[1]).read()
print(re.search(r'bytes=(\d+)', s).group(1))
PYX
)
[ "$PAGELEN" -gt 200 ] || fail "gzpage bytes 应为解压后长度: $PAGELEN"
$AOS_NET fetch --url "$BASE/gzpage" --actor agent --rule web > "$W/gzpage.raw" 2> "$W/gzpage.fetch.err" || fail "gzip fetch 失败"
python3 - "$W/gzpage.raw" <<'PYX' || fail "gzip fetch 输出应为原始页字节（解压后、不做 charset 转码）"
import sys
b=open(sys.argv[1],'rb').read()
assert b'<meta charset="utf-8">' in b and b'\xe4\xbd\xa0\xe5\xa5\xbd' in b, b[:80]
PYX
grep -q '^NET_FETCH ok=1 status=200 bytes=[0-9]* truncated=0 ms=[0-9]* enc=gzip scheme=http$' "$W/gzpage.fetch.err" || fail "NET_FETCH gzip 行不符: $(cat "$W/gzpage.fetch.err")"
# 多成员串联 + gzip 可选头（FEXTRA/FNAME/FCOMMENT/FHCRC）
$AOS_NET fetch --url "$BASE/gzmult" --actor agent --rule web > "$W/gzmult.out" 2>/dev/null || fail "多成员 gzip 失败"
python3 - "$W/gzmult.out" <<'PYX' || fail "多成员 gzip 拼接不符"
import sys
assert open(sys.argv[1],'rb').read() == b"Hello World\n"
PYX
$AOS_NET fetch --url "$BASE/gzflags" --actor agent --rule web > "$W/gzflags.out" 2> "$W/gzflags.err" || fail "gzip flags 失败: $(cat "$W/gzflags.err")"
python3 - "$W/gzflags.out" <<'PYX' || fail "gzip flags 解压不符"
import sys
assert open(sys.argv[1],'rb').read() == b"flags-ok\n"
PYX
grep -q ' enc=gzip scheme=http$' "$W/gzflags.err" || fail "x-gzip 应归一为 enc=gzip: $(cat "$W/gzflags.err")"
for p in gzbadcrc gzbadisize gztrunc; do
  try $AOS_NET fetch --url "$BASE/$p" --actor agent --rule web
  [ "$RC" = 4 ] || fail "$p fetch 应 rc=4: rc=$RC $(cat "$W/try.err")"
  grep -q '^NET_ERR reason=bad-encoding encoding=gzip ' "$W/try.err" || fail "$p fetch 应 bad-encoding encoding=gzip: $(cat "$W/try.err")"
  [ ! -s "$W/try.out" ] || fail "$p fetch 失败时 stdout 应为空"
  try $AOS_NET read --url "$BASE/$p" --actor agent --rule web
  [ "$RC" = 4 ] || fail "$p read 应 rc=4: rc=$RC $(cat "$W/try.err")"
  grep -q '^NET_ERR reason=bad-encoding encoding=gzip ' "$W/try.err" || fail "$p read 应 bad-encoding encoding=gzip: $(cat "$W/try.err")"
  [ ! -s "$W/try.out" ] || fail "$p read 失败时 stdout 应为空"
done
# deflate = 仅 zlib 封装
$AOS_NET read --url "$BASE/zlib" --actor agent --rule web > "$W/zlib.out" 2> "$W/zlib.err" || fail "deflate(zlib) read 失败: $(cat "$W/zlib.err")"
cmp -s "$W/page.ref" "$W/zlib.out" || fail "deflate 解压后 read stdout 应与 identity 逐字节相同"
grep -q " enc=deflate charset=utf-8 bad=0 links=0 scheme=http$" "$W/zlib.err" || fail "zlib read stderr 不符: $(cat "$W/zlib.err")"
$AOS_NET fetch --url "$BASE/zlib" --actor agent --rule web > "$W/zlib.raw" 2> "$W/zlib.fetch.err" || fail "deflate fetch 失败"
grep -q '^NET_FETCH ok=1 status=200 bytes=[0-9]* truncated=0 ms=[0-9]* enc=deflate scheme=http$' "$W/zlib.fetch.err" || fail "NET_FETCH deflate 行不符: $(cat "$W/zlib.fetch.err")"
for p in zlibraw zlibbadadler zlibfdict; do
  try $AOS_NET fetch --url "$BASE/$p" --actor agent --rule web
  [ "$RC" = 4 ] || fail "$p fetch 应 rc=4: rc=$RC $(cat "$W/try.err")"
  grep -q '^NET_ERR reason=bad-encoding encoding=deflate ' "$W/try.err" || fail "$p 应 bad-encoding encoding=deflate: $(cat "$W/try.err")"
  [ ! -s "$W/try.out" ] || fail "$p 失败时 stdout 应为空"
done
# 逗号多值 Content-Encoding → unsupported-encoding
try $AOS_NET fetch --url "$BASE/encmix" --actor agent --rule web
[ "$RC" = 4 ] && grep -q '^NET_ERR reason=unsupported-encoding encoding=' "$W/try.err" || fail "多值 Content-Encoding 应 unsupported-encoding: rc=$RC $(cat "$W/try.err")"
# gzip 放大到 > --max-bytes：触顶即停 truncated=1 rc=0（不爆内存）
$AOS_NET fetch --url "$BASE/gzbig" --actor agent --rule web --max-bytes 1048576 > "$W/gzbig.out" 2> "$W/gzbig.err" || fail "gzbig fetch 失败: $(cat "$W/gzbig.err")"
[ "$(wc -c < "$W/gzbig.out" | tr -d ' ')" = 1048576 ] || fail "gzbig fetch 截断字节数不符: $(wc -c < "$W/gzbig.out")"
grep -q '^NET_FETCH ok=1 status=200 bytes=1048576 truncated=1 ms=[0-9]* enc=gzip scheme=http$' "$W/gzbig.err" || fail "gzbig fetch stderr 不符: $(cat "$W/gzbig.err")"
$AOS_NET read --url "$BASE/gzbig" --actor agent --rule web --max-bytes 1048576 > "$W/gzbigr.out" 2> "$W/gzbigr.err" || fail "gzbig read 失败: $(cat "$W/gzbigr.err")"
grep -q '^NET_READ ok=1 status=200 bytes=1048576 chars=1048576 truncated=1 ' "$W/gzbigr.err" || fail "gzbig read stderr 不符: $(cat "$W/gzbigr.err")"
grep -q ' enc=gzip charset=utf-8 bad=0 links=0 scheme=http$' "$W/gzbigr.err" || fail "gzbig read enc 不符: $(cat "$W/gzbigr.err")"
ok "gzip/deflate：正常解压逐字节一致（enc=gzip/deflate）+ 多成员/可选头 + 坏 CRC/ISIZE/截尾/裸 deflate/FDICT/adler → bad-encoding + br → unsupported-encoding + 放大截断 truncated=1"

# 5c) GBK/GB2312 → UTF-8（包 H15）
# 旧路径改向：charset=GBK 现在成功（原 H1 为 unsupported-charset）
$AOS_NET read --url "$BASE/gbk" --actor agent --rule web > "$W/gbk.out" 2> "$W/gbk.err" || fail "charset=GBK 应成功: $(cat "$W/gbk.err")"
grep -q ' charset=gbk bad=0 links=0 scheme=http$' "$W/gbk.err" || fail "charset=gb2312(GBK) stderr 不符: $(cat "$W/gbk.err")"
grep -q '中文' "$W/gbk.out" || fail "charset=GBK 正文应含中文: $(cat "$W/gbk.out")"
$AOS_NET read --url "$BASE/gbk2" --actor agent --rule web > "$W/gbk2.out" 2> "$W/gbk2.err" || fail "gbk2 read 失败: $(cat "$W/gbk2.err")"
grep -q ' charset=gbk bad=0 links=0 scheme=http$' "$W/gbk2.err" || fail "gbk2 stderr 不符: $(cat "$W/gbk2.err")"
python3 - "$W/gbk2.out" <<'PYX' || fail "gbk2 二级字「渲染」转码不符"
import sys
s=open(sys.argv[1],'rb').read().decode('utf-8')
assert s.startswith('渲染测试\n\n'), repr(s[:30])
for w in ('渲染 中文 页面 GBK 正常。',):
    assert w in s, s
print("GBK2_OK")
PYX
# meta charset="gbk"
$AOS_NET read --url "$BASE/gbkmeta" --actor agent --rule web > "$W/gbkmeta.out" 2> "$W/gbkmeta.err" || fail "meta gbk read 失败: $(cat "$W/gbkmeta.err")"
grep -q ' charset=gbk bad=0 links=0 scheme=http$' "$W/gbkmeta.err" || fail "meta gbk stderr 不符: $(cat "$W/gbkmeta.err")"
grep -q '渲染 中文' "$W/gbkmeta.out" || fail "meta gbk 正文应含「渲染 中文」: $(cat "$W/gbkmeta.out")"
# GBK 扩展码（镕 0xE946，非 GB2312）→ U+FFFD + bad≥1 rc=0
$AOS_NET read --url "$BASE/gbkext" --actor agent --rule web > "$W/gbkext.out" 2> "$W/gbkext.err" || fail "gbk 扩展字节应仍 rc=0: $(cat "$W/gbkext.err")"
grep -q ' charset=gbk bad=1 links=0 scheme=http$' "$W/gbkext.err" || fail "gbkext 应 bad=1: $(cat "$W/gbkext.err")"
python3 - "$W/gbkext.out" <<'PYX' || fail "gbk 扩展字节应替换为 U+FFFD"
import sys
s=open(sys.argv[1],'rb').read().decode('utf-8')
assert s.strip() == 'AB\ufffdCD', repr(s)
PYX
# fetch 不做 charset 转码：原始 GBK 字节
$AOS_NET fetch --url "$BASE/gbk2" --actor agent --rule web > "$W/gbk2.raw" 2>/dev/null || fail "gbk2 fetch 失败"
python3 - "$W/gbk2.raw" <<'PYX' || fail "fetch 应输出原始 GBK 字节（不转码）"
import sys
b=open(sys.argv[1],'rb').read()
assert b'<title>' in b and '渲染'.encode('gbk') in b, b[:100]
PYX
# gzip + gbk 叠加
$AOS_NET read --url "$BASE/gbz" --actor agent --rule web > "$W/gbz.out" 2> "$W/gbz.err" || fail "gzip+gbk read 失败: $(cat "$W/gbz.err")"
grep -q ' enc=gzip charset=gbk bad=0 links=0 scheme=http$' "$W/gbz.err" || fail "gzip+gbk stderr 不符: $(cat "$W/gbz.err")"
grep -q '渲染 中文' "$W/gbz.out" || fail "gzip+gbk 正文不符: $(cat "$W/gbz.out")"
# 7445 码位 golden（全 GB2312：符号区 682 + 一级 3755 + 二级 3008）
$AOS_NET read --url "$BASE/gbkall" --actor agent --rule web > "$W/gbkall.out" 2> "$W/gbkall.err" || fail "gbkall read 失败: $(cat "$W/gbkall.err")"
grep -q ' charset=gbk bad=0 ' "$W/gbkall.err" || fail "gbkall 应 charset=gbk bad=0: $(cat "$W/gbkall.err")"
grep -q ' chars=7445 ' "$W/gbkall.err" || fail "gbkall 应 chars=7445: $(cat "$W/gbkall.err")"
python3 - "$W/gbkall.out" <<'PYX' || fail "7445 码位 golden 不一致"
import sys
exp=[]
for l in range(0xA1,0xF8):
    for t in range(0xA1,0xFF):
        try: ch=bytes([l,t]).decode('gb2312')
        except UnicodeDecodeError: continue
        if len(ch)==1: exp.append(ch)
exp=''.join(exp)
assert len(exp)==7445, len(exp)
got=open(sys.argv[1],'rb').read().decode('utf-8')
assert got==exp, (len(got), len(exp), got[:40], exp[:40])
print("GBK_GOLDEN_OK 7445")
PYX
ok "GBK：charset=gb2312/GBK 与 <meta charset=gbk> → charset=gbk bad=0（含二级字渲染）+ 扩展字节 U+FFFD bad=1 + gzip+gbk + 7445 码位 golden + gb18030/big5 unsupported-charset"

# 5d) 链接提取（仅 read；--links-out；按最终响应 URL 解析；去重；上限 64）
$AOS_NET read --url "$BASE/links/page.html" --actor agent --rule web > "$W/lk_none.out" 2> "$W/lk_none.err" || fail "links read 失败: $(cat "$W/lk_none.err")"
grep -q ' links=10 scheme=http$' "$W/lk_none.err" || fail "links 页应 links=10: $(cat "$W/lk_none.err")"
[ ! -e "$W/lk_absent.links" ] || fail "未给 --links-out 不应落盘"
$AOS_NET read --url "$BASE/links/page.html" --actor agent --rule web --links-out "$W/lk.links" > "$W/lk_yes.out" 2> "$W/lk_yes.err" || fail "links --links-out read 失败: $(cat "$W/lk_yes.err")"
cmp -s "$W/lk_none.out" "$W/lk_yes.out" || fail "有/无 --links-out 的 stdout 应逐字节相同"
grep -q ' links=10 scheme=http$' "$W/lk_yes.err" || fail "links --links-out stderr 不符: $(cat "$W/lk_yes.err")"
python3 - "$W/lk.links" "$PORT" <<'PYX' || fail "links 文件内容不符"
import sys
got=open(sys.argv[1],'rb').read()
port=sys.argv[2]
b="http://127.0.0.1:%s" % port
exp=[b+"/links/rel.html", b+"/abs.html", "http://other.test/p?x=1&y=2", "http://proto.test/q",
     b+"/links/../up.html", b+"/links/?q=1", b+"/links/single.html", b+"/links/unquoted.html",
     b+"/links/Upper.html", b+"/links/spaced.html"]
want="".join("%d\t%s\n" % (i+1, u) for i,u in enumerate(exp)).encode()
assert got == want, (got, want)
print("LINKS_OK")
PYX
# 重定向后的最终 URL 作为基
$AOS_NET read --url "$BASE/links/go" --actor agent --rule web --links-out "$W/lk_redir.links" > "$W/lk_redir.out" 2> "$W/lk_redir.err" || fail "links 重定向 read 失败: $(cat "$W/lk_redir.err")"
grep -q ' links=3 scheme=http$' "$W/lk_redir.err" || fail "重定向后 links 应 3: $(cat "$W/lk_redir.err")"
python3 - "$W/lk_redir.links" "$PORT" <<'PYX' || fail "重定向基解析不符"
import sys
got=open(sys.argv[1],'rb').read()
b="http://127.0.0.1:%s" % sys.argv[2]
exp=[b+"/sub/dir/child.html", b+"/sub/dir/../up2.html", b+"/root.html"]
want="".join("%d\t%s\n" % (i+1, u) for i,u in enumerate(exp)).encode()
assert got == want, (got, want)
PYX
# 无链接 → links=0 且文件为 0 字节
$AOS_NET read --url "$BASE/nolinks" --actor agent --rule web --links-out "$W/lk_empty.links" > /dev/null 2> "$W/lk_empty.err" || fail "nolinks read 失败"
grep -q ' links=0 scheme=http$' "$W/lk_empty.err" || fail "nolinks 应 links=0: $(cat "$W/lk_empty.err")"
[ -f "$W/lk_empty.links" ] && [ ! -s "$W/lk_empty.links" ] || fail "0 链接应写空文件"
# 70 条 → 截 64
$AOS_NET read --url "$BASE/many" --actor agent --rule web --links-out "$W/lk_many.links" > /dev/null 2> "$W/lk_many.err" || fail "many read 失败"
grep -q ' links=64 scheme=http$' "$W/lk_many.err" || fail "many 应 links=64: $(cat "$W/lk_many.err")"
python3 - "$W/lk_many.links" "$PORT" <<'PYX' || fail "65+ 条应截 64 且内容正确"
import sys
lines=open(sys.argv[1],'rb').read().decode().splitlines()
assert len(lines)==64, len(lines)
b="http://127.0.0.1:%s" % sys.argv[2]
assert lines[0]=="1\t%s/m0" % b, lines[0]
assert lines[63]=="64\t%s/m63" % b, lines[63]
PYX
ok "links：相对/绝对/协议相对/../?q + #/javascript/mailto/https/tel/data/空 丢弃 + 实体解码 + 去重保首 + 文档序 + 重定向基 + 64 上限 + stdout 不变"

# 5e) resolve（确定性 NL→URL）与 read --query
TPL='http://s.test/search?q={q}'
Q_ENC='%E5%A4%9C%E8%88%AA%E6%98%9F%E5%9B%BE'
Q_URL="http://s.test/search?q=$Q_ENC"
res_is() { # expected_url query...
  local want=$1; shift
  try "$BIN" --state-dir "$W/empty-state" --core-sock "$W/nope.sock" resolve --search "$TPL" --query "$1"
  [ "$RC" = 0 ] || { echo "resolve rc=$RC want=0 q=[$1] err=$(cat "$W/try.err")" >&2; fail "resolve 应 rc=0: [$1]"; }
  local got; got=$(head -1 "$W/try.out")
  [ "$got" = "$want" ] || fail "resolve([$1]) 期望 [$want] 实际 [$got]"
  grep -q "^NET_RESOLVE ok=1 url=$want ms=[0-9]*$" "$W/try.err" || fail "NET_RESOLVE 行不符([$1]): $(cat "$W/try.err")"
  [ "$(wc -l < "$W/try.out" | tr -d ' ')" = 1 ] || fail "resolve stdout 应为单行 URL"
}
# 前缀剥离（单次、最长优先）
for q in "夜航星图" "查一下 夜航星图" "帮我查一下 夜航星图" "帮我查下夜航星图" "帮我查 夜航星图" "查下 夜航星图" "查一查 夜航星图" \
         "搜索一下 夜航星图" "搜索 夜航星图" "搜一下夜航星图" "搜一搜 夜航星图" "看看 夜航星图" "看一下 夜航星图" \
         "什么是夜航星图" "介绍一下夜航星图" "告诉我 夜航星图" "搜索一下 夜航星图？" "查一下夜航星图。" "夜航星图！" "夜航星图？" \
         "  查一下   夜航星图   " "什么是 夜航星图?"; do
  res_is "$Q_URL" "$q"
done
# 单次剥离：只剥一个前缀（"查一下查一下 X" 剩下 "查一下 X" → 仍作为查询文本编码）
try "$BIN" resolve --search "$TPL" --query "查一下 查一下 X"
[ "$RC" = 0 ] || fail "双重前缀应 rc=0"
[ "$(head -1 "$W/try.out")" = "http://s.test/search?q=%E6%9F%A5%E4%B8%80%E4%B8%8B%20X" ] || fail "前缀应只剥一次: $(cat "$W/try.out")"
# URL 透传 / 主机名 → http://
res_is "http://example.com/a?b=1" "http://example.com/a?b=1"
res_is "https://example.com/x" "https://example.com/x"
res_is "http://example.com/p" "查一下 http://example.com/p"
res_is "http://example.com/x" "example.com/x"
res_is "http://example.com/" "example.com/"
res_is "http://sub.example.co.uk" "sub.example.co.uk"
res_is "http://127.0.0.1:8080/a?b=1" "127.0.0.1:8080/a?b=1"
try "$BIN" resolve --search "$TPL" --query "a.b"
[ "$(head -1 "$W/try.out")" = "http://s.test/search?q=a.b" ] || fail "单字母 TLD 不应当主机名: $(cat "$W/try.out")"
try "$BIN" resolve --search "$TPL" --query "example.123"
[ "$(head -1 "$W/try.out")" = "http://s.test/search?q=example.123" ] || fail "数字 TLD 不应当主机名: $(cat "$W/try.out")"
try "$BIN" resolve --search "$TPL" --query "localhost"
[ "$(head -1 "$W/try.out")" = "http://s.test/search?q=localhost" ] || fail "单 label 不应当主机名: $(cat "$W/try.out")"
# 百分号编码：仅 A-Za-z0-9-._~ 原样；空格 %20；+ → %2B；/ → %2F；UTF-8 大写十六进制
try "$BIN" resolve --search "$TPL" --query "a b+c/中文~-_.!"
[ "$(head -1 "$W/try.out")" = "http://s.test/search?q=a%20b%2Bc%2F%E4%B8%AD%E6%96%87~-_.%21" ] || fail "百分号编码不符: $(cat "$W/try.out")"
# {q} 全部出现处替换
try "$BIN" resolve --search 'http://s.test/x?q={q}&r={q}' --query "夜航星图"
[ "$(head -1 "$W/try.out")" = "http://s.test/x?q=$Q_ENC&r=$Q_ENC" ] || fail "{q} 多处替换不符: $(cat "$W/try.out")"
# 包 H2：https 模板允许（仍要求含 {q}）；NET_RESOLVE 行不变（无 scheme=）；https 坏模板 → bad-search-endpoint scheme=https
try "$BIN" resolve --search 'https://s.test/search?q={q}' --query "夜航星图"
[ "$RC" = 0 ] || fail "https 模板应 rc=0: rc=$RC $(cat "$W/try.err")"
[ "$(head -1 "$W/try.out")" = "https://s.test/search?q=$Q_ENC" ] || fail "https 模板结果不符: $(cat "$W/try.out")"
grep -q "^NET_RESOLVE ok=1 url=https://s.test/search?q=$Q_ENC ms=[0-9]*$" "$W/try.err" || fail "https 模板 NET_RESOLVE 行不符: $(cat "$W/try.err")"
try "$BIN" resolve --search 'https://s.test/?q=1' --query "夜航星图"
[ "$RC" = 4 ] && grep -q '^NET_ERR reason=bad-search-endpoint host=- status=0 bytes=0 ms=[0-9]* scheme=https$' "$W/try.err" || fail "https 坏模板应 bad-search-endpoint scheme=https: rc=$RC $(cat "$W/try.err")"
[ ! -s "$W/try.out" ] || fail "https 坏模板时 stdout 应为空"
# 模板优先级：--search > AOS_NET_SEARCH > /etc/aos/net.conf
try env AOS_NET_SEARCH='http://env.test/?q={q}' "$BIN" resolve --search "$TPL" --query "夜航星图"
[ "$(head -1 "$W/try.out")" = "$Q_URL" ] || fail "--search 应压过 AOS_NET_SEARCH: $(cat "$W/try.out")"
try env AOS_NET_SEARCH='http://env.test/?q={q}' "$BIN" resolve --query "夜航星图"
[ "$(head -1 "$W/try.out")" = "http://env.test/?q=$Q_ENC" ] || fail "AOS_NET_SEARCH 应生效: $(cat "$W/try.out")"
# 无模板 → no-search-endpoint；坏模板 → bad-search-endpoint；空 → empty-query
if [ "$HAVE_ETC_CONF" = 0 ]; then
  try "$BIN" resolve --query "夜航星图"
  [ "$RC" = 4 ] || fail "无配置应 rc=4: rc=$RC $(cat "$W/try.err")"
  grep -q '^NET_ERR reason=no-search-endpoint ' "$W/try.err" || fail "无配置应 no-search-endpoint: $(cat "$W/try.err")"
  [ ! -s "$W/try.out" ] || fail "no-search-endpoint 时 stdout 应为空"
else
  echo "NET_TEST_NOTE: /etc/aos/net.conf 存在，跳过 no-search-endpoint 用例"
fi
for badtpl in 'ftp://s.test/?q={q}' 'http://s.test/?q=1' 'http://s.test/{Q}' 'http://s.test/?q={q}'"$(python3 -c 'print("a"*4100)')"; do
  try "$BIN" resolve --search "$badtpl" --query "夜航星图"
  [ "$RC" = 4 ] || fail "坏模板应 rc=4: [$badtpl]: rc=$RC $(cat "$W/try.err")"
  grep -q '^NET_ERR reason=bad-search-endpoint ' "$W/try.err" || fail "坏模板应 bad-search-endpoint: [$badtpl] $(cat "$W/try.err")"
  [ ! -s "$W/try.out" ] || fail "bad-search-endpoint 时 stdout 应为空"
done
# 结果 URL > 4096 → bad-url
try "$BIN" resolve --search "$TPL" --query "$(python3 -c 'print("a"*4100)')"
[ "$RC" = 4 ] && grep -q '^NET_ERR reason=bad-url ' "$W/try.err" || fail "超长结果应 bad-url: rc=$RC $(cat "$W/try.err")"
# 空查询（含只剥出空白/纯标点）
for eq in "" "   " "？" "??" "查一下" " 查一下 ？ " "什么是？"; do
  try "$BIN" resolve --search "$TPL" --query "$eq"
  [ "$RC" = 4 ] || fail "空查询应 rc=4: [$eq] rc=$RC"
  grep -q '^NET_ERR reason=empty-query ' "$W/try.err" || fail "空查询应 empty-query: [$eq] $(cat "$W/try.err")"
  [ ! -s "$W/try.out" ] || fail "empty-query 时 stdout 应为空"
done
# resolve 缺 --query → usage rc=2
try "$BIN" resolve --search "$TPL"
[ "$RC" = 2 ] || fail "resolve 缺 --query 应 rc=2: rc=$RC"
# resolve 不查租约、不写账本
LEDGER_LINES=$(wc -l < "$W/core-state/will.jsonl")
try "$BIN" --state-dir "$W/empty-state" --core-sock "$W/core.sock" resolve --search "$TPL" --query "查一下 夜航星图"
[ "$RC" = 0 ] || fail "resolve 不应要求租约: rc=$RC $(cat "$W/try.err")"
sleep 0.2
[ "$(wc -l < "$W/core-state/will.jsonl")" = "$LEDGER_LINES" ] || fail "resolve 不应写账本"

# read --query：stderr 先 NET_RESOLVE 再 NET_READ；--url-out 无尾部换行且=解析 URL；--links-out 可用
$AOS_NET read --query "查一下 夜航星图" --search "$BASE/search?q={q}" --actor agent --rule web \
  --url-out "$W/q.url" --links-out "$W/q.links" > "$W/q.out" 2> "$W/q.err" || fail "read --query 失败: $(cat "$W/q.err")"
[ "$(wc -l < "$W/q.err" | tr -d ' ')" = 2 ] || fail "read --query stderr 应为 2 行: $(cat "$W/q.err")"
QEXP="http://127.0.0.1:$PORT/search?q=$Q_ENC"
sed -n 1p "$W/q.err" | grep -q "^NET_RESOLVE ok=1 url=$QEXP ms=[0-9]*$" || fail "read --query 首行应 NET_RESOLVE: $(cat "$W/q.err")"
sed -n 2p "$W/q.err" | grep -q '^NET_READ ok=1 status=200 .* enc=identity charset=utf-8 bad=0 links=0 scheme=http$' || fail "read --query 次行应 NET_READ: $(cat "$W/q.err")"
grep -q '夜航星图 结果页' "$W/q.out" || fail "read --query 取数内容不符: $(cat "$W/q.out")"
python3 - "$W/q.url" "$QEXP" <<'PYX' || fail "--url-out 内容/无尾部换行不符"
import sys
b=open(sys.argv[1],'rb').read()
assert b==sys.argv[2].encode(), (b, sys.argv[2])
assert not b.endswith(b"\n")
PYX
[ -f "$W/q.links" ] && [ ! -s "$W/q.links" ] || fail "read --query 应写 links 文件（此页 0 链接 → 空）"
# ENV 模板
ERR=$(AOS_NET_SEARCH="$BASE/search?q={q}" $AOS_NET read --query "什么是夜航星图" --actor agent --rule web 2>&1 >"$W/qenv.out") || fail "read --query(env) 失败: $ERR"
echo "$ERR" | sed -n 1p | grep -q "^NET_RESOLVE ok=1 url=$QEXP ms=[0-9]*$" || fail "env 模板 NET_RESOLVE 不符: $ERR"
grep -q '夜航星图 结果页' "$W/qenv.out" || fail "env 模板内容不符"
# read --query 无配置：no-search-endpoint 且 fixture 无新请求
if [ "$HAVE_ETC_CONF" = 0 ]; then
  REQ_BEFORE=$(wc -l < "$W/requests.log")
  try $AOS_NET read --query "夜航星图" --actor agent --rule web --url-out "$W/nc.url"
  [ "$RC" = 4 ] || fail "read --query 无配置应 rc=4: rc=$RC $(cat "$W/try.err")"
  grep -q '^NET_ERR reason=no-search-endpoint ' "$W/try.err" || fail "read --query 无配置应 no-search-endpoint: $(cat "$W/try.err")"
  [ ! -e "$W/nc.url" ] || fail "no-search-endpoint 不应写 --url-out"
  [ ! -s "$W/try.out" ] || fail "no-search-endpoint 时 stdout 应为空"
  sleep 0.2
  [ "$(wc -l < "$W/requests.log")" = "$REQ_BEFORE" ] || fail "no-search-endpoint 不应发出任何网络请求"
fi
# read --query 错误 slug 审计：empty-query / bad-search-endpoint
try $AOS_NET read --query "查一下" --actor agent --rule web
[ "$RC" = 4 ] && grep -q '^NET_ERR reason=empty-query ' "$W/try.err" || fail "read --query 空查询应 empty-query: rc=$RC $(cat "$W/try.err")"
try $AOS_NET read --query "夜航星图" --search 'http://x/?q=1' --actor agent --rule web
[ "$RC" = 4 ] && grep -q '^NET_ERR reason=bad-search-endpoint ' "$W/try.err" || fail "read --query 坏模板应 bad-search-endpoint: rc=$RC $(cat "$W/try.err")"
# read --url + --query 同给 → usage rc=2
try $AOS_NET read --url "$BASE/page.html" --query "夜航星图" --search "$TPL" --actor agent --rule web
[ "$RC" = 2 ] || fail "read --url + --query 应 rc=2: rc=$RC $(cat "$W/try.err")"
ok "resolve（前缀剥离/URL 透传/主机名/编码/模板优先级/坏模板/空查询/无租约）+ read --query（NET_RESOLVE→NET_READ、--url-out 无换行、no-search-endpoint 零请求、--url+--query rc=2）"

# 5f) HTTPS/TLS（包 H2）：强制校验、CA 来源优先级、verify 码（20 / 10 / 62 DNS / 64 IP）、降级拒绝、scheme=、resolve https 模板
HTTPS="https://127.0.0.1:$T_OK"
CA="$CERTDIR/ca.pem"
OCA="$CERTDIR/other-ca.pem"

# https 无租约 fail-closed（空 state-dir：无 leases.jsonl）
set +e
ERR=$($BIN --state-dir "$W/empty-state" --core-sock "$W/nope.sock" --cacert "$CA" read --url "$HTTPS/tls/ok" --actor agent --rule web 2>&1 >/dev/null); RC=$?
set -e
[ "$RC" = 3 ] && echo "$ERR" | grep -q '^NET_DENY reason=no-lease cap=web.read rule=web actor=agent$' || fail "https 无租约应 rc=3/NET_DENY: rc=$RC $ERR"
# https read 成功：--cacert 放子命令后也吃下；IP SAN 127.0.0.1 校验通过；标题/正文抽取与 scheme=https
try $AOS_NET read --cacert "$CA" --url "$HTTPS/tls/ok" --actor agent --rule web
[ "$RC" = 0 ] || fail "https read 失败: $(cat "$W/try.err")"
[ "$(head -1 "$W/try.out")" = "TLS 标题" ] || fail "https read 标题不符: $(head -1 "$W/try.out")"
[ "$(sed -n 2p "$W/try.out")" = "" ] || fail "https read 标题后应为空行: $(cat "$W/try.out")"
[ "$(sed -n 3p "$W/try.out")" = "HTTPS 正文 ok" ] || fail "https read 正文不符: $(cat "$W/try.out")"
grep -q '^NET_READ ok=1 status=200 bytes=[0-9]* chars=[0-9]* truncated=0 title_bytes=10 ms=[0-9]* host=127.0.0.1 enc=identity charset=utf-8 bad=0 links=0 scheme=https$' "$W/try.err" || fail "https read NET_READ 行不符: $(cat "$W/try.err")"
ok "https 无租约 deny(rc=3) + https read 成功（IP SAN 127.0.0.1 / --cacert 放子命令后 / NET_READ scheme=https / 标题与正文）"

# https fetch 成功
try $AOS_NET --cacert "$CA" fetch --url "$HTTPS/tls/ok" --actor agent --rule web
[ "$RC" = 0 ] && grep -q 'HTTPS 正文 ok' "$W/try.out" || fail "https fetch 失败: rc=$RC $(cat "$W/try.err")"
grep -q '^NET_FETCH ok=1 status=200 bytes=[0-9]* truncated=0 ms=[0-9]* enc=identity scheme=https$' "$W/try.err" || fail "https fetch NET_FETCH 行不符: $(cat "$W/try.err")"
ok "https fetch 成功（NET_FETCH ok=1 enc=identity scheme=https）"

# CA 来源优先级：--cacert > env AOS_NET_CAFILE > 默认；env 单独生效；env=other-ca → verify=20
try env AOS_NET_CAFILE="$CA" $AOS_NET read --url "$HTTPS/tls/ok" --actor agent --rule web
[ "$RC" = 0 ] || fail "AOS_NET_CAFILE 应生效: $(cat "$W/try.err")"
grep -q '^NET_READ ok=1 status=200 .* links=0 scheme=https$' "$W/try.err" || fail "AOS_NET_CAFILE 生效时 NET_READ 行不符: $(cat "$W/try.err")"
try env AOS_NET_CAFILE="$OCA" $AOS_NET --cacert "$CA" read --url "$HTTPS/tls/ok" --actor agent --rule web
[ "$RC" = 0 ] || fail "--cacert 应优先于 env AOS_NET_CAFILE: rc=$RC $(cat "$W/try.err")"
try env AOS_NET_CAFILE="$OCA" $AOS_NET read --url "$HTTPS/tls/ok" --actor agent --rule web
[ "$RC" = 4 ] || fail "env AOS_NET_CAFILE=other-ca 应 rc=4: rc=$RC $(cat "$W/try.err")"
grep -q '^NET_ERR reason=tls-verify-failed detail=verify=20 host=127.0.0.1 ms=[0-9]* scheme=https$' "$W/try.err" || fail "AOS_NET_CAFILE=other-ca 应 verify=20 scheme=https: $(cat "$W/try.err")"
[ ! -s "$W/try.out" ] || fail "verify=20 时 stdout 应为空"
ok "CA 优先级（AOS_NET_CAFILE 生效 / --cacert 压过 env / env=other-ca → tls-verify-failed detail=verify=20 scheme=https）"

# verify=62（DNS 主机名不符：localhost 打 leaf-wronghost，其 SAN 仅 DNS:other.test → set1_host 路径）
try $AOS_NET --cacert "$CA" read --url "https://localhost:$T_WH/tls/ok" --actor agent --rule web
[ "$RC" = 4 ] || fail "localhost 打 leaf-wronghost 应 rc=4: rc=$RC $(cat "$W/try.err")"
grep -q '^NET_ERR reason=tls-verify-failed detail=verify=62 host=localhost ms=[0-9]* scheme=https$' "$W/try.err" || fail "DNS 主机名不符应 verify=62: $(cat "$W/try.err")"
[ ! -s "$W/try.out" ] || fail "verify=62 时 stdout 应为空"
# verify=64（IP 字面量不符：127.0.0.1 打 leaf-wronghost → set1_ip_asc 路径）
try $AOS_NET --cacert "$CA" read --url "https://127.0.0.1:$T_WH/tls/ok" --actor agent --rule web
[ "$RC" = 4 ] || fail "127.0.0.1 打 leaf-wronghost 应 rc=4: rc=$RC $(cat "$W/try.err")"
grep -q '^NET_ERR reason=tls-verify-failed detail=verify=64 host=127.0.0.1 ms=[0-9]* scheme=https$' "$W/try.err" || fail "IP 字面量不符应 verify=64: $(cat "$W/try.err")"
[ ! -s "$W/try.out" ] || fail "verify=64 时 stdout 应为空"
# verify=10（过期）
try $AOS_NET --cacert "$CA" read --url "https://127.0.0.1:$T_EXP/tls/ok" --actor agent --rule web
[ "$RC" = 4 ] || fail "leaf-expired 应 rc=4: rc=$RC $(cat "$W/try.err")"
grep -q '^NET_ERR reason=tls-verify-failed detail=verify=10 host=127.0.0.1 ms=[0-9]* scheme=https$' "$W/try.err" || fail "过期证应 verify=10: $(cat "$W/try.err")"
[ ! -s "$W/try.out" ] || fail "verify=10 时 stdout 应为空"
ok "verify 码：62 DNS 主机名不符（localhost）/ 64 IP 字面量不符（127.0.0.1）/ 10 过期（均 rc=4、scheme=https、stdout 空）"

# verify=20 的其它来源：--cacert other-ca / CA 文件缺失 / 空 CA 文件 / 默认系统 CA（不含测试根）
try $AOS_NET --cacert "$OCA" read --url "$HTTPS/tls/ok" --actor agent --rule web
[ "$RC" = 4 ] && grep -q '^NET_ERR reason=tls-verify-failed detail=verify=20 host=127.0.0.1 ms=[0-9]* scheme=https$' "$W/try.err" || fail "--cacert other-ca 应 verify=20: rc=$RC $(cat "$W/try.err")"
try $AOS_NET --cacert "$W/no-such-ca.pem" read --url "$HTTPS/tls/ok" --actor agent --rule web
[ "$RC" = 4 ] && grep -q '^NET_ERR reason=tls-verify-failed detail=verify=20 host=127.0.0.1 ms=[0-9]* scheme=https$' "$W/try.err" || fail "CA 缺失应 verify=20（fail-closed）: rc=$RC $(cat "$W/try.err")"
: > "$W/empty-ca.pem"
try $AOS_NET --cacert "$W/empty-ca.pem" read --url "$HTTPS/tls/ok" --actor agent --rule web
[ "$RC" = 4 ] && grep -q '^NET_ERR reason=tls-verify-failed detail=verify=20 host=127.0.0.1 ms=[0-9]* scheme=https$' "$W/try.err" || fail "空 CA 应 verify=20（fail-closed）: rc=$RC $(cat "$W/try.err")"
try $AOS_NET read --url "$HTTPS/tls/ok" --actor agent --rule web
[ "$RC" = 4 ] && grep -q '^NET_ERR reason=tls-verify-failed detail=verify=20 host=127.0.0.1 ms=[0-9]* scheme=https$' "$W/try.err" || fail "默认 CA（不含测试根）应 verify=20: rc=$RC $(cat "$W/try.err")"
ok "verify=20 变体：--cacert other-ca / CA 缺失 / 空 CA / 默认系统 CA → tls-verify-failed detail=verify=20（fail-closed，无明文回退）"

# RSA 叶证成功 + DNS 名（localhost）+ SNI
try $AOS_NET --cacert "$CA" read --url "https://127.0.0.1:$T_RSA/tls/ok" --actor agent --rule web
[ "$RC" = 0 ] || fail "RSA 叶证 read 失败: $(cat "$W/try.err")"
grep -q '^NET_READ ok=1 status=200 .* links=0 scheme=https$' "$W/try.err" || fail "RSA 叶证 NET_READ 行不符: $(cat "$W/try.err")"
grep -q 'HTTPS 正文 ok' "$W/try.out" || fail "RSA 叶证 read 正文不符"
try $AOS_NET --cacert "$CA" read --url "https://localhost:$T_OK/tls/ok" --actor agent --rule web
[ "$RC" = 0 ] || fail "DNS 名 localhost read 失败: $(cat "$W/try.err")"
grep -q '^NET_READ ok=1 status=200 .* host=localhost enc=.* links=0 scheme=https$' "$W/try.err" || fail "localhost NET_READ 行不符: $(cat "$W/try.err")"
sleep 0.2
grep -qx 'localhost' "$W/sni.log" || fail "TLS 应发送 SNI=localhost: $(cat "$W/sni.log")"
ok "RSA 叶证成功 + DNS 名 localhost 成功（SNI=localhost 已发、host=localhost、scheme=https）"

# 重定向：https→https（绝对 / 相对 / 协议相对）跟跳；https→http 降级拒绝 tls-downgrade
for rp in redir-https redir-relative proto-rel; do
  try $AOS_NET --cacert "$CA" read --url "$HTTPS/tls/$rp" --actor agent --rule web
  [ "$RC" = 0 ] || fail "https→https $rp 跟跳失败: $(cat "$W/try.err")"
  grep -qx 'TLS_FINAL_OK' "$W/try.out" || fail "https→https $rp 正文不符: $(cat "$W/try.out")"
  grep -q '^NET_READ ok=1 status=200 .* links=0 scheme=https$' "$W/try.err" || fail "https→https $rp NET_READ 行不符: $(cat "$W/try.err")"
done
try $AOS_NET --cacert "$CA" read --url "$HTTPS/tls/down" --actor agent --rule web
[ "$RC" = 4 ] || fail "https→http 降级应 rc=4: rc=$RC $(cat "$W/try.err")"
grep -q '^NET_ERR reason=tls-downgrade .* scheme=https$' "$W/try.err" || fail "https→http 降级应 tls-downgrade scheme=https: $(cat "$W/try.err")"
[ ! -s "$W/try.out" ] || fail "tls-downgrade 时 stdout 应为空"
ok "https 重定向：https→https（绝对/相对/协议相对）跟跳 + https→http 降级拒绝 tls-downgrade（rc=4 / scheme=https）"

# read --query + https 模板：NET_RESOLVE 首行（不变，无 scheme=）→ NET_READ scheme=https + --url-out
try $AOS_NET --cacert "$CA" read --query "夜航星图" --search "https://127.0.0.1:$T_OK/search?q={q}" \
  --actor agent --rule web --url-out "$W/qhttps.url"
[ "$RC" = 0 ] || fail "https read --query 失败: $(cat "$W/try.err")"
[ "$(wc -l < "$W/try.err" | tr -d ' ')" = 2 ] || fail "https read --query stderr 应为 2 行: $(cat "$W/try.err")"
sed -n 1p "$W/try.err" | grep -q "^NET_RESOLVE ok=1 url=$HTTPS/search?q=$Q_ENC ms=[0-9]*$" || fail "https read --query 首行应 NET_RESOLVE（无 scheme=）: $(cat "$W/try.err")"
sed -n 2p "$W/try.err" | grep -q '^NET_READ ok=1 status=200 .* links=0 scheme=https$' || fail "https read --query 次行应 NET_READ scheme=https: $(cat "$W/try.err")"
grep -q 'HTTPS 正文 ok' "$W/try.out" || fail "https read --query 正文不符: $(cat "$W/try.out")"
[ "$(cat "$W/qhttps.url")" = "$HTTPS/search?q=$Q_ENC" ] || fail "https --url-out 不符: $(cat "$W/qhttps.url")"
ok "https read --query：NET_RESOLVE（不变）→ NET_READ scheme=https + --url-out + 正文"

# 账本审计带 scheme=https（ok/err 行尾；resolve 失败错误行也带）
sleep 0.3
grep -q '"new":"actor=agent rule=web host=127.0.0.1 status=200 bytes=[0-9]* truncated=0 ms=[0-9]* scheme=https"' "$W/core-state/will.jsonl" || fail "账本 ok 行缺 scheme=https"
grep -q '"path":"web.read.err".*reason=tls-verify-failed scheme=https' "$W/core-state/will.jsonl" || fail "账本 err 行缺 reason=tls-verify-failed scheme=https"
grep -q '"path":"web.read.err".*reason=tls-downgrade scheme=https' "$W/core-state/will.jsonl" || fail "账本 err 行缺 reason=tls-downgrade scheme=https"
grep -q '"path":"net.fetch.err".*reason=tls-handshake-failed scheme=https' "$W/core-state/will.jsonl" || fail "账本 err 行缺 reason=tls-handshake-failed scheme=https（net.fetch.err）"
ok "账本审计带 scheme=https（ok 行 / web.read.err: tls-verify-failed、tls-downgrade / net.fetch.err: tls-handshake-failed）"

# 原生 TLS fixture（aos-tls-fixture，静态 OpenSSL 3.5.10 严格链构建；与 QEMU 门禁同款二进制）
TLSFIX=${TLS_FIXTURE_BIN:-/tmp/aos-tls-fixture-out/aos-tls-fixture}
[ -x "$TLSFIX" ] || fail "缺 aos-tls-fixture: $TLSFIX（先跑 build/agent-core/build-tls-fixture.sh）"
TLSFIX_W=$(WRAP_BIN "$TLSFIX" tlsfix)
FIXPORT=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1]); s.close()')
printf '%s' '<html><head><title>原生 fixture</title></head><body><p>FIXTURE_BODY_OK 中文</p></body></html>' > "$W/fixbody.html"
"$TLSFIX_W" --port "$FIXPORT" --cert "$CERTDIR/leaf-ok.pem" --key "$CERTDIR/leaf-ok.key" --body "$W/fixbody.html" \
  > "$W/tlsfix.out" 2> "$W/tlsfix.err" &
FIX_SRV_PID=$!
for i in $(seq 1 100); do grep -q "^TLS_FIXTURE_READY port=$FIXPORT$" "$W/tlsfix.out" 2>/dev/null && break; sleep 0.05; done
grep -q "^TLS_FIXTURE_READY port=$FIXPORT$" "$W/tlsfix.out" || fail "aos-tls-fixture 未就绪: $(cat "$W/tlsfix.err")"
# 任意路径都返回 --body 原文；同端口连续多次连接（顺序 accept）
for fp in /c "/search?q=atlas"; do
  try $AOS_NET --cacert "$CA" fetch --url "https://127.0.0.1:$FIXPORT$fp" --actor agent --rule web
  [ "$RC" = 0 ] || fail "aos-tls-fixture $fp fetch 失败: $(cat "$W/try.err")"
  cmp -s "$W/try.out" "$W/fixbody.html" || fail "aos-tls-fixture 应原样返回 --body（$fp）"
  grep -q '^NET_FETCH ok=1 status=200 bytes=[0-9]* truncated=0 ms=[0-9]* enc=identity scheme=https$' "$W/try.err" || fail "aos-tls-fixture NET_FETCH 行不符: $(cat "$W/try.err")"
done
# 响应头契约（python ssl 直连）：HTTP/1.1 200、Content-Type: text/html; charset=utf-8、Content-Length、Connection: close、body 逐字节
python3 - "$CERTDIR/ca.pem" "$FIXPORT" "$W/fixbody.html" <<'PYX' || fail "aos-tls-fixture 响应头/响应体不符"
import socket, ssl, sys
ca, port, bodyf = sys.argv[1], int(sys.argv[2]), sys.argv[3]
want = open(bodyf, "rb").read()
ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
ctx.load_verify_locations(ca)
with socket.create_connection(("127.0.0.1", port), timeout=5) as raw:
    with ctx.wrap_socket(raw, server_hostname="127.0.0.1") as tls:
        tls.sendall(b"GET /some/arbitrary/path?q=1 HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n")
        data = b""
        while True:
            ch = tls.recv(4096)
            if not ch:
                break
            data += ch
head, sep, body = data.partition(b"\r\n\r\n")
assert sep == b"\r\n\r\n", data[:120]
lines = head.decode("latin1").split("\r\n")
assert lines[0] == "HTTP/1.1 200 OK", lines[0]
hdrs = {}
for ln in lines[1:]:
    k, _, v = ln.partition(":")
    hdrs[k.strip().lower()] = v.strip()
assert hdrs.get("content-type") == "text/html; charset=utf-8", hdrs
assert hdrs.get("content-length") == str(len(want)), hdrs
assert hdrs.get("connection", "").lower() == "close", hdrs
assert body == want, (len(body), len(want))
print("FIXTURE_HTTP_OK")
PYX
# 明文客户端打 TLS 端口 → fixture 记 TLS_FIXTURE_HANDSHAKE_FAILED 但不退出；随后仍可正常服务
python3 - "$FIXPORT" <<'PYX'
import socket, sys
s = socket.create_connection(("127.0.0.1", int(sys.argv[1])), timeout=3)
s.sendall(b"GET /plain-on-tls HTTP/1.0\r\nHost: x\r\n\r\n")
try: s.recv(64)
except Exception: pass
s.close()
PYX
for i in $(seq 1 40); do grep -q 'TLS_FIXTURE_HANDSHAKE_FAILED' "$W/tlsfix.err" 2>/dev/null && break; sleep 0.05; done
grep -q 'TLS_FIXTURE_HANDSHAKE_FAILED' "$W/tlsfix.err" || fail "明文打 TLS 端口应记 TLS_FIXTURE_HANDSHAKE_FAILED: $(cat "$W/tlsfix.err")"
try $AOS_NET --cacert "$CA" fetch --url "https://127.0.0.1:$FIXPORT/after-handshake-failure" --actor agent --rule web
[ "$RC" = 0 ] && cmp -s "$W/try.out" "$W/fixbody.html" || fail "aos-tls-fixture 握手失败后应继续服务: $(cat "$W/try.err")"
# 错 CA 打原生 fixture → verify=20（校验失败不是握手失败）
try $AOS_NET --cacert "$OCA" fetch --url "https://127.0.0.1:$FIXPORT/c" --actor agent --rule web
[ "$RC" = 4 ] && grep -q '^NET_ERR reason=tls-verify-failed detail=verify=20 host=127.0.0.1 ms=[0-9]* scheme=https$' "$W/try.err" || fail "aos-tls-fixture 错 CA 应 verify=20: rc=$RC $(cat "$W/try.err")"
kill "$FIX_SRV_PID" 2>/dev/null || true
wait "$FIX_SRV_PID" 2>/dev/null || true
FIX_SRV_PID=""
ok "aos-tls-fixture：TLS_FIXTURE_READY / 任意路径返回 --body / 同端口多次连接 / Content-Type text/html; charset=utf-8 / 握手失败继续 / 错 CA verify=20"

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
grep -q 'reason=tls-handshake-failed' "$W/core-state/will.jsonl" || fail "err 账本值缺 reason=tls-handshake-failed"
grep -q 'reason=tls-verify-failed scheme=https' "$W/core-state/will.jsonl" || fail "err 账本值缺 reason=tls-verify-failed scheme=https"
grep -q 'reason=tls-downgrade scheme=https' "$W/core-state/will.jsonl" || fail "err 账本值缺 reason=tls-downgrade scheme=https"
grep -q '"new":"actor=agent rule=web host=127.0.0.1 status=200 bytes=[0-9]* truncated=0 ms=[0-9]* scheme=https"' "$W/core-state/will.jsonl" || fail "ok 账本值缺 scheme=https"
grep -q 'reason=bad-encoding' "$W/core-state/will.jsonl" || fail "err 账本值缺 reason=bad-encoding"
grep -q 'reason=empty-query' "$W/core-state/will.jsonl" || fail "err 账本值缺 reason=empty-query"
if [ "$HAVE_ETC_CONF" = 0 ]; then
  grep -q 'reason=no-search-endpoint' "$W/core-state/will.jsonl" || fail "err 账本值缺 reason=no-search-endpoint"
fi
grep -q 'reason=bad-search-endpoint' "$W/core-state/will.jsonl" || fail "err 账本值缺 reason=bad-search-endpoint"
grep -q 'TOPSECRET' "$W/core-state/will.jsonl" && fail "账本不得含 URL query"
grep -q '夜航星图' "$W/core-state/will.jsonl" && fail "账本不得含查询原文"
python3 - "$W/core-state/will.jsonl" <<'PYX' || fail "账本行 schema/长度不符"
import json, sys
rows=[json.loads(l) for l in open(sys.argv[1]) if l.strip()]
seen={}
for r in rows:
    if r.get("path","").startswith(("net.fetch.","web.read.")):
        seen.setdefault(r["path"], r)
        assert r.get("schema_version")==2, r
        assert len(r["new"].encode()) < 256, (r["path"], len(r["new"].encode()))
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
ok "will 账本（net.fetch.ok/err + web.read.ok/err + deny；无 query、无查询原文；bad-encoding/empty-query/no-search-endpoint/tls-verify-failed/tls-downgrade/tls-handshake-failed 审计；ok/err 行带 scheme=；AOS_NET_LEDGER=0；ledger=off 不阻塞）"

# 9) release 后重新 fail-closed；rule 不匹配也 deny；resolve 不需要租约
$CAPS release --for-rule web | grep -q '^CAP_RELEASE rule=web removed=2 ' || fail "release 应移除 2 条租约"
set +e
ERR=$($AOS_NET read --url "$BASE/page.html" --actor agent --rule web 2>&1 >/dev/null); RC=$?
set -e
[ "$RC" = 3 ] || fail "release 后 read 应 deny rc=3: rc=$RC $ERR"
# release 后 read --query 仍 deny 且不写 url-out
try $AOS_NET read --query "夜航星图" --search "$BASE/search?q={q}" --url-out "$W/deny2.url" --actor agent --rule web
[ "$RC" = 3 ] && grep -q '^NET_DENY reason=no-lease cap=web.read ' "$W/try.err" || fail "release 后 read --query 应 deny: rc=$RC $(cat "$W/try.err")"
[ ! -e "$W/deny2.url" ] || fail "deny 时不得写 --url-out"
# resolve 无租约仍工作
try "$BIN" --state-dir "$D" --core-sock "$W/core.sock" resolve --search "$TPL" --query "查一下 夜航星图"
[ "$RC" = 0 ] && [ "$(head -1 "$W/try.out")" = "$Q_URL" ] || fail "resolve 应不依赖租约: rc=$RC"
# 错误规则（有租约但 rule 不同）也 deny
$CAPS grant --for-rule other --cap web.read --actor agent --reason h1-test >/dev/null
set +e
ERR=$($AOS_NET read --url "$BASE/page.html" --actor agent --rule web 2>&1 >/dev/null); RC=$?
set -e
[ "$RC" = 3 ] && echo "$ERR" | grep -q 'rule=web' || fail "rule 不匹配应 deny: rc=$RC $ERR"
ok "release 后 fail-closed（read/read --query）+ resolve 无需租约 + rule 严格匹配"

echo "NET_TEST_RESULT: PASS"
