#!/bin/sh
# 真机 H2「连上真站」验证脚本（严格链 root 执行）
# 资产：/tmp/aosh2/{aos-tls-fixture,certs/,body.html,www/}（全在 tmpfs，重启即清；不入 rootfs）
# 临时修改：/etc/hosts 追加 127.0.0.1 localhost aos.test other.test（原不存在，结束后删除）
# 状态：/run/aos-h2-rm-goal（租约+账本走真实 /run/aos/aos-core.sock → /var/lib/aos/will.jsonl）
set -u
D=/tmp/aosh2
CD=$D/certs
WWW=$D/www
G=/run/aos-h2-rm-goal
GD=/run/aos-h2-rm-deny
C=/run/aos/aos-core.sock
NET=/usr/bin/aos-net
CAPS=/usr/bin/aos-caps
TOOLS=/usr/bin/aos-tools
FIX=$D/aos-tls-fixture
BODY=$D/body.html
SENT='夜航星图 HTTPS 测试'
TOKEN='NIGHTCHART-HTTPS-OK'
WILL=/var/lib/aos/will.jsonl
OUT=/run/aos-h2-rm-out
mkdir -p "$OUT"
unset AOS_NET_CAFILE AOS_NET_SEARCH 2>/dev/null || true
PIDS=""
HOSTS_ADDED=0
cleanup() {
  for p in $PIDS; do kill "$p" 2>/dev/null || true; done
  [ "$HOSTS_ADDED" = 1 ] && rm -f /etc/hosts
}
trap cleanup EXIT INT TERM

echo "RM_H2_BEGIN"
echo "RM_H2_CERT_FILES=$(ls $CD 2>/dev/null | wc -l | tr -d ' ')"
echo "RM_H2_BODY_CJK=$(grep -c "$SENT" $BODY 2>/dev/null || true)"
echo "RM_H2_SYS_CAFILE_BYTES=$(wc -c < /etc/ssl/certs/ca-certificates.crt 2>/dev/null | tr -d ' ')"
echo "RM_H2_SYS_CAFILE_PEM=$(grep -c '^-----BEGIN CERTIFICATE-----$' /etc/ssl/certs/ca-certificates.crt 2>/dev/null || true)"

# /etc/hosts（用于 DNS 名正例 aos.test 与主机名不符 localhost）
if [ ! -e /etc/hosts ]; then
  printf '127.0.0.1 localhost aos.test other.test\n' > /etc/hosts
  HOSTS_ADDED=1
fi
# 备份/追加其它主机名
if [ "$HOSTS_ADDED" = 0 ]; then
  cp /etc/hosts "$OUT/hosts.bak"
  printf '127.0.0.1 localhost aos.test other.test\n' >> /etc/hosts
fi
echo "RM_H2_HOSTS=$(tr '\n' '|' < /etc/hosts)"

# ① 4 个回环 TLS fixture + 1 个明文 busybox httpd（握手失败用）
$FIX --port 18443 --cert "$CD/leaf-ok.pem" --key "$CD/leaf-ok.key" --body "$BODY" > "$OUT/fix-18443.log" 2>&1 &
PIDS="$PIDS $!"
$FIX --port 18444 --cert "$CD/leaf-wronghost.pem" --key "$CD/leaf-wronghost.key" --body "$BODY" > "$OUT/fix-18444.log" 2>&1 &
PIDS="$PIDS $!"
$FIX --port 18445 --cert "$CD/leaf-expired.pem" --key "$CD/leaf-expired.key" --body "$BODY" > "$OUT/fix-18445.log" 2>&1 &
PIDS="$PIDS $!"
$FIX --port 18446 --cert "$CD/leaf-ok-rsa.pem" --key "$CD/leaf-ok-rsa.key" --body "$BODY" > "$OUT/fix-18446.log" 2>&1 &
PIDS="$PIDS $!"
busybox httpd -f -p 18890 -h "$WWW" > "$OUT/httpd.log" 2>&1 &
PIDS="$PIDS $!"
UP=0
i=0
while [ $i -lt 60 ]; do
  UPC=0
  for p in 18443 18444 18445 18446 18890; do
    busybox nc -w 1 -z 127.0.0.1 "$p" >/dev/null 2>&1 && UPC=$((UPC + 1))
  done
  UP=$UPC
  [ "$UPC" = 5 ] && break
  sleep 0.25; i=$((i + 1))
done
echo "RM_H2_FIX_PORTS_UP=$UP"
echo "RM_H2_FIX_READY_LINES=$(cat "$OUT"/fix-18443.log "$OUT"/fix-18444.log "$OUT"/fix-18445.log "$OUT"/fix-18446.log 2>/dev/null | grep -c TLS_FIXTURE_READY || true)"

rm -rf "$G" "$GD"; mkdir -p "$G" "$GD"

# ② https 无租约 → rc=3 NET_DENY no-lease
DENY_OUT=$($NET --state-dir "$GD" --core-sock "$C" read --url https://127.0.0.1:18443/c --cacert "$CD/ca.pem" --actor agent 2>&1); DENY_RC=$?
echo "RM_H2_DENY_RC=$DENY_RC"
echo "RM_H2_DENY_ERR=$(printf '%s' "$DENY_OUT" | grep -m1 NET_DENY | cut -c1-160)"
DENY=0
if [ "$DENY_RC" = 3 ] && printf '%s' "$DENY_OUT" | grep -q 'NET_DENY reason=no-lease cap=web.read rule=web actor=agent'; then DENY=1; fi
echo "RM_H2_DENY=$DENY"

# ③ 授权 web.read + net.fetch（actor agent，走真实 core socket 审计）
$CAPS --state-dir "$G" --core-sock "$C" grant --for-rule web --cap web.read --actor agent --reason rm-h2 > "$OUT/grant-read.log" 2>&1
GR_RC=$?
$CAPS --state-dir "$G" --core-sock "$C" grant --for-rule web --cap net.fetch --actor agent --reason rm-h2 > "$OUT/grant-fetch.log" 2>&1
GF_RC=$?
echo "RM_H2_GRANT_READ_RC=$GR_RC $(grep -m1 CAP_GRANT "$OUT/grant-read.log" | cut -c1-120)"
echo "RM_H2_GRANT_FETCH_RC=$GF_RC $(grep -m1 CAP_GRANT "$OUT/grant-fetch.log" | cut -c1-120)"

# ④ https + --cacert ca.pem → 成功 / scheme=https / 哨兵
OUTP=$OUT/ok.out
$NET --state-dir "$G" --core-sock "$C" read --url https://127.0.0.1:18443/c --cacert "$CD/ca.pem" --actor agent --out "$OUTP" > "$OUT/ok.log" 2>&1; RC=$?
echo "RM_H2_READ_RC=$RC"
echo "RM_H2_READ_LINE=$(grep -m1 -E 'NET_READ ok=1|NET_ERR' "$OUT/ok.log" | cut -c1-200)"
echo "RM_H2_READ_BYTES=$(wc -c < "$OUTP" 2>/dev/null | tr -d ' ' || echo 0)"
OK=0
if [ "$RC" = 0 ] && grep -q 'NET_READ ok=1' "$OUT/ok.log" && grep -q 'scheme=https' "$OUT/ok.log" \
   && grep -q "$SENT" "$OUTP" && grep -q "$TOKEN" "$OUTP"; then OK=1; fi
echo "RM_H2_READ_HTTPS=$OK"

# ⑤ 默认系统 CA（不带 --cacert）读测试 fixture → 测试 CA 不在系统 bundle，应 verify=20
$NET --state-dir "$G" --core-sock "$C" read --url https://127.0.0.1:18443/c --actor agent > "$OUT/sysdeny.log" 2>&1; RC=$?
SCODE=$(sed -n 's/.*detail=verify=\([0-9][0-9]*\).*/\1/p' "$OUT/sysdeny.log" | head -1); [ -n "$SCODE" ] || SCODE=none
echo "RM_H2_SYS_CA_DENY_RC=$RC CODE=$SCODE LINE=$(grep -m1 NET_ERR "$OUT/sysdeny.log" | cut -c1-160)"
SYS=0
if [ "$RC" = 4 ] && [ "$SCODE" = 20 ] && grep -q 'NET_ERR reason=tls-verify-failed detail=verify=20' "$OUT/sysdeny.log"; then SYS=1; fi
echo "RM_H2_SYS_CA_FAILCLOSED=$SYS"

# ⑥ RSA 叶证
$NET --state-dir "$G" --core-sock "$C" read --url https://127.0.0.1:18446/c --cacert "$CD/ca.pem" --actor agent --out "$OUT/rsa.out" > "$OUT/rsa.log" 2>&1; RC=$?
RSA=0
if [ "$RC" = 0 ] && grep -q 'NET_READ ok=1' "$OUT/rsa.log" && grep -q 'scheme=https' "$OUT/rsa.log" && grep -q "$SENT" "$OUT/rsa.out"; then RSA=1; fi
echo "RM_H2_RSA_RC=$RC CERT_RSA_OK=$RSA LINE=$(grep -m1 -E 'NET_READ ok=1|NET_ERR' "$OUT/rsa.log" | cut -c1-180)"

# ⑦ 校验码：不可信 CA / 主机名不符（DNS）/ IP 字面量不符 / 过期
$NET --state-dir "$G" --core-sock "$C" read --url https://127.0.0.1:18443/c --cacert "$CD/other-ca.pem" --actor agent > "$OUT/v20.log" 2>&1; RC=$?
C20=$(sed -n 's/.*detail=verify=\([0-9][0-9]*\).*/\1/p' "$OUT/v20.log" | head -1)
V20=0; [ "$RC" = 4 ] && [ "$C20" = 20 ] && grep -q 'NET_ERR reason=tls-verify-failed detail=verify=20' "$OUT/v20.log" && V20=1
echo "RM_H2_V20_RC=$RC CODE=$C20 OK=$V20 LINE=$(grep -m1 NET_ERR "$OUT/v20.log" | cut -c1-160)"

$NET --state-dir "$G" --core-sock "$C" read --url https://localhost:18444/c --cacert "$CD/ca.pem" --actor agent > "$OUT/v62.log" 2>&1; RC=$?
C62=$(sed -n 's/.*detail=verify=\([0-9][0-9]*\).*/\1/p' "$OUT/v62.log" | head -1)
V62=0; [ "$RC" = 4 ] && [ "$C62" = 62 ] && grep -q 'NET_ERR reason=tls-verify-failed detail=verify=62' "$OUT/v62.log" && V62=1
echo "RM_H2_V62_RC=$RC CODE=$C62 OK=$V62 LINE=$(grep -m1 NET_ERR "$OUT/v62.log" | cut -c1-160)"

$NET --state-dir "$G" --core-sock "$C" read --url https://127.0.0.1:18444/c --cacert "$CD/ca.pem" --actor agent > "$OUT/v64.log" 2>&1; RC=$?
C64=$(sed -n 's/.*detail=verify=\([0-9][0-9]*\).*/\1/p' "$OUT/v64.log" | head -1)
V64=0; [ "$RC" = 4 ] && [ "$C64" = 64 ] && grep -q 'NET_ERR reason=tls-verify-failed detail=verify=64' "$OUT/v64.log" && V64=1
echo "RM_H2_V64_RC=$RC CODE=$C64 OK=$V64 LINE=$(grep -m1 NET_ERR "$OUT/v64.log" | cut -c1-160)"

$NET --state-dir "$G" --core-sock "$C" read --url https://127.0.0.1:18445/c --cacert "$CD/ca.pem" --actor agent > "$OUT/v10.log" 2>&1; RC=$?
C10=$(sed -n 's/.*detail=verify=\([0-9][0-9]*\).*/\1/p' "$OUT/v10.log" | head -1)
V10=0; [ "$RC" = 4 ] && [ "$C10" = 10 ] && grep -q 'NET_ERR reason=tls-verify-failed detail=verify=10' "$OUT/v10.log" && V10=1
echo "RM_H2_V10_RC=$RC CODE=$C10 OK=$V10 LINE=$(grep -m1 NET_ERR "$OUT/v10.log" | cut -c1-160)"
echo "RM_H2_VERIFY_CODES=$C20,$C62,$C10"

# DNS 名正例 aos.test（在 leaf-ok DNS SAN 内）
$NET --state-dir "$G" --core-sock "$C" read --url https://aos.test:18443/c --cacert "$CD/ca.pem" --actor agent --out "$OUT/dns.out" > "$OUT/dns.log" 2>&1; RC=$?
DNS=0
if [ "$RC" = 0 ] && grep -q 'NET_READ ok=1' "$OUT/dns.log" && grep -q 'scheme=https' "$OUT/dns.log" && grep -q "$SENT" "$OUT/dns.out"; then DNS=1; fi
echo "RM_H2_DNS_RC=$RC CERT_DNS_OK=$DNS LINE=$(grep -m1 -E 'NET_READ ok=1|NET_ERR' "$OUT/dns.log" | cut -c1-180)"

# ⑧ 明文端口（busybox httpd 18890）+ https → tls-handshake-failed
$NET --state-dir "$G" --core-sock "$C" read --url https://127.0.0.1:18890/c --cacert "$CD/ca.pem" --actor agent > "$OUT/hs.log" 2>&1; RC=$?
HS=0; [ "$RC" = 4 ] && grep -q 'NET_ERR reason=tls-handshake-failed' "$OUT/hs.log" && HS=1
echo "RM_H2_HS_RC=$RC HS_FAIL=$HS LINE=$(grep -m1 -E 'NET_ERR|NET_READ' "$OUT/hs.log" | cut -c1-160)"

# fetch：明文失败 + https 成功
$NET --state-dir "$G" --core-sock "$C" fetch --url https://127.0.0.1:18890/c --cacert "$CD/ca.pem" --actor agent > "$OUT/fhs.log" 2>&1; RC=$?
FHS=0; [ "$RC" = 4 ] && grep -q 'NET_ERR reason=tls-handshake-failed' "$OUT/fhs.log" && FHS=1
echo "RM_H2_FETCH_HS_RC=$RC FETCH_HS_FAIL=$FHS LINE=$(grep -m1 -E 'NET_ERR|NET_FETCH' "$OUT/fhs.log" | cut -c1-160)"

$NET --state-dir "$G" --core-sock "$C" fetch --url https://127.0.0.1:18443/c --cacert "$CD/ca.pem" --actor agent --out "$OUT/fetch.raw" > "$OUT/fok.log" 2>&1; RC=$?
FOK=0
if [ "$RC" = 0 ] && grep -q 'NET_FETCH ok=1' "$OUT/fok.log" && grep -q 'scheme=https' "$OUT/fok.log" \
   && [ -s "$OUT/fetch.raw" ] && grep -q "$SENT" "$OUT/fetch.raw" && grep -q "$TOKEN" "$OUT/fetch.raw"; then FOK=1; fi
echo "RM_H2_FETCH_OK_RC=$RC FETCH_HTTPS=$FOK BYTES=$(wc -c < "$OUT/fetch.raw" 2>/dev/null | tr -d ' ' || echo 0) LINE=$(grep -m1 -E 'NET_FETCH ok=1|NET_ERR' "$OUT/fok.log" | cut -c1-180)"

# ⑨ 缺 CA 文件 → fail-closed
$NET --state-dir "$G" --core-sock "$C" read --url https://127.0.0.1:18443/c --cacert /run/nonexistent --actor agent > "$OUT/noca.log" 2>&1; RC=$?
NOCA=0; [ "$RC" = 4 ] && grep -q 'NET_ERR reason=tls-verify-failed' "$OUT/noca.log" && NOCA=1
echo "RM_H2_NOCA_RC=$RC NO_CA_FAILCLOSED=$NOCA LINE=$(grep -m1 -E 'NET_ERR|NET_READ' "$OUT/noca.log" | cut -c1-160)"

# ⑩ AOS_NET_CAFILE 环境变量正例（不传 --cacert）
AOS_NET_CAFILE="$CD/ca.pem" $NET --state-dir "$G" --core-sock "$C" read --url https://127.0.0.1:18443/c --actor agent --out "$OUT/envca.out" > "$OUT/envca.log" 2>&1; RC=$?
ENVCA=0
if [ "$RC" = 0 ] && grep -q 'NET_READ ok=1' "$OUT/envca.log" && grep -q 'scheme=https' "$OUT/envca.log" && grep -q "$SENT" "$OUT/envca.out"; then ENVCA=1; fi
echo "RM_H2_ENVCA_RC=$RC ENV_CA_OK=$ENVCA LINE=$(grep -m1 -E 'NET_READ ok=1|NET_ERR' "$OUT/envca.log" | cut -c1-180)"

# ⑪ resolve https 模板
$NET --state-dir "$G" --core-sock "$C" resolve --query atlas --search 'https://aos.test:18443/search?q={q}' > "$OUT/res.out" 2> "$OUT/res.err"; RC=$?
RES=0
if [ "$RC" = 0 ] && [ "$(tr -d '\n' < "$OUT/res.out")" = 'https://aos.test:18443/search?q=atlas' ] \
   && grep -q 'NET_RESOLVE ok=1 url=https://aos.test:18443/search?q=atlas' "$OUT/res.err"; then RES=1; fi
echo "RM_H2_RESOLVE_RC=$RC RESOLVE_HTTPS=$RES OUT=$(tr -d '\n' < "$OUT/res.out" | cut -c1-120)"

# ⑫ 真实站点（系统 CA bundle；真机走 Wi-Fi 出网）——取 3 个代表站，含 gzip 与 identity
REAL_OK=0
for U in https://www.qq.com/ https://www.163.com/ https://www.ifeng.com/; do
  N=$(echo "$U" | sed 's#[^a-z]##g')
  busybox timeout 20 $NET --state-dir "$G" --core-sock "$C" read --url "$U" --actor agent --out "$OUT/real-$N.out" > "$OUT/real-$N.log" 2>&1; RC=$?
  CH=$(sed -n 's/.*chars=\([0-9]*\).*/\1/p' "$OUT/real-$N.log" | head -1)
  echo "RM_H2_REAL $U rc=$RC bytes=$(wc -c < "$OUT/real-$N.out" 2>/dev/null | tr -d ' ') chars=${CH:-none}"
  echo "RM_H2_REAL_LINE $(grep -m1 -E 'NET_READ ok=1|NET_ERR' "$OUT/real-$N.log" | cut -c1-200)"
  if [ "$RC" = 0 ] && grep -q 'NET_READ ok=1' "$OUT/real-$N.log" && grep -q 'scheme=https' "$OUT/real-$N.log" \
     && [ -s "$OUT/real-$N.out" ] && [ "${CH:-0}" -gt 0 ] 2>/dev/null; then REAL_OK=$((REAL_OK + 1)); fi
done
echo "RM_H2_REAL_SITES_OK=$REAL_OK"

# ⑬ 账本：哈希链 + scheme=https 审计行
WOK=$(grep '"path":"web.read.ok"' "$WILL" 2>/dev/null | grep -c 'scheme=https' || true)
WERRV=$(grep '"path":"web.read.err"' "$WILL" 2>/dev/null | grep -c 'tls-verify-failed' || true)
WERRH=$(grep '"path":"web.read.err"' "$WILL" 2>/dev/null | grep -c 'tls-handshake-failed' || true)
WFOK=$(grep '"path":"net.fetch.ok"' "$WILL" 2>/dev/null | grep -c 'scheme=https' || true)
WFERRH=$(grep '"path":"net.fetch.err"' "$WILL" 2>/dev/null | grep -c 'tls-handshake-failed' || true)
echo "RM_H2_LEDGER=$($TOOLS ledger-verify /var/lib/aos 2>&1 | tail -1)"
echo "RM_H2_WILL_OK_SCHEME=$WOK ERR_VERIFY=$WERRV ERR_HS=$WERRH FETCH_OK_SCHEME=$WFOK FETCH_ERR_HS=$WFERRH"

# ⑭ 能力基线 16 / 可用 14（aos-core/aos-caps 未改）
$CAPS --state-dir "$G" --core-sock "$C" discover > "$OUT/discover.log" 2>&1; RC=$?
echo "RM_H2_DISCOVER_RC=$RC"
echo "RM_H2_CAPS_DISCOVER=$(grep -o 'CAP_DISCOVER total=[0-9]* available=[0-9]*' "$OUT/discover.log" | head -1)"
echo "RM_H2_CORE_SHA=$(busybox sha256sum /usr/bin/aos-core | cut -d' ' -f1)"
echo "RM_H2_CAPS_SHA=$(busybox sha256sum /usr/bin/aos-caps | cut -d' ' -f1)"
echo "RM_H2_NET_SHA=$(busybox sha256sum /usr/bin/aos-net | cut -d' ' -f1)"

# ⑮ TUI（管道模式）：:grant + :ask atlas（https 模板 + AOS_NET_CAFILE）/ :read https 真实站点
TUI=/usr/bin/aos-tui
TUI_ENV="XDG_RUNTIME_DIR=/run/aos AOS_GOALD_STATE_DIR=$G AOS_NET_CAFILE=$CD/ca.pem AOS_NET_SEARCH=https://aos.test:18443/search?q={q}"
printf ':ask atlas\n:quit\n' | env $TUI_ENV busybox timeout 30 $TUI > "$OUT/tui-ask.log" 2>&1; TRC=$?
TASK=0
if grep -q "$SENT" "$OUT/tui-ask.log" && grep -q "$TOKEN" "$OUT/tui-ask.log"; then TASK=1; fi
echo "RM_H2_TUI_ASK_RC=$TRC TUI_ASK_HTTPS=$TASK SENT_CNT=$(grep -c "$SENT" "$OUT/tui-ask.log" || true)"
echo "RM_H2_TUI_ASK_LINE=$(grep -m1 "$SENT" "$OUT/tui-ask.log" | cut -c1-120)"

printf ':read https://www.qq.com/\n:quit\n' | env XDG_RUNTIME_DIR=/run/aos AOS_GOALD_STATE_DIR=$G busybox timeout 30 $TUI > "$OUT/tui-read.log" 2>&1; TRC=$?
TREAD=0
TRBYTES=$(wc -c < "$OUT/tui-read.log" 2>/dev/null | tr -d ' ' || echo 0)
if [ "$TRC" = 0 ] && grep -q '腾讯网' "$OUT/tui-read.log" && [ "$TRBYTES" -gt 500 ]; then TREAD=1; fi
echo "RM_H2_TUI_READ_RC=$TRC TUI_READ_REAL_HTTPS=$TREAD BYTES=$TRBYTES"
echo "RM_H2_TUI_READ_LINE=$(grep -m1 '腾讯网' "$OUT/tui-read.log" | cut -c1-120)"

# 摘要
FAIL=0
for v in DENY OK SYS RSA V20 V62 V64 V10 DNS HS FHS FOK NOCA ENVCA RES TASK TREAD; do
  eval "x=\$$v"
  [ "$x" = 1 ] || FAIL=$((FAIL + 1))
done
[ "$REAL_OK" -ge 3 ] || FAIL=$((FAIL + 1))
case "$($TOOLS ledger-verify /var/lib/aos 2>&1 | tail -1)" in LEDGER_VERIFY_PASS*) ;; *) FAIL=$((FAIL + 1)) ;; esac
echo "RM_H2_SUMMARY FAILS=$FAIL"
echo "RM_H2_DONE"
