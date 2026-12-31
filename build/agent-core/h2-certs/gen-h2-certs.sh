#!/usr/bin/env bash
# 生成包 H2 TLS 测试证书（**test-only, never reuse**；仅用于 host 单测 / QEMU 门禁，不进 rootfs tar）。
# 用宿主 openssl CLI；强制 OPENSSL_CONF=/dev/null（不被宿主 openssl.cnf 的扩展/默认项污染）；
# 需 OpenSSL >= 3.4（req/x509 支持 -not_before/-not_after；构建机可用 /glibc-lab/p8-formal/prefix/bin/openssl）。
# 用法：OPENSSL=/path/to/openssl bash gen-h2-certs.sh [OUT_DIR]   （默认本脚本所在目录）
set -euo pipefail
OPENSSL=${OPENSSL:-openssl}
export OPENSSL_CONF=/dev/null
OUT=${1:-$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)}
TMP=$(mktemp -d /tmp/h2-certs-XXXXXX)
trap 'rm -rf "$TMP"' EXIT
die(){ echo "H2_CERTS_FAIL: $*" >&2; exit 1; }
ok(){ echo "H2_CERTS_OK: $*"; }

"$OPENSSL" req -help 2>&1 | grep -q -- '-not_before' || die "OpenSSL 不支持 req -not_before（需 >= 3.4）"
"$OPENSSL" x509 -help 2>&1 | grep -q -- '-not_before' || die "OpenSSL 不支持 x509 -not_before（需 >= 3.4）"
mkdir -p "$OUT"

WIN_FROM=20260101000000Z
WIN_TO=20460101000000Z
EXP_FROM=20200101000000Z
EXP_TO=20210101000000Z

gen_ec_key(){
  "$OPENSSL" genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out "$1" 2>/dev/null
  chmod 600 "$1"
}

gen_ca(){ # <name> <CN label>
  local name=$1 label=$2
  gen_ec_key "$OUT/$name.key"
  "$OPENSSL" req -x509 -new -key "$OUT/$name.key" -sha256 -days 7300 \
    -subj "/CN=AOS H2 Test Root CA $label (test-only never reuse)" \
    -addext "basicConstraints=critical,CA:TRUE" \
    -addext "keyUsage=critical,keyCertSign,cRLSign" \
    -addext "subjectKeyIdentifier=hash" \
    -not_before "$WIN_FROM" -not_after "$WIN_TO" \
    -out "$OUT/$name.pem" 2>/dev/null
}

gen_leaf(){ # <name> <ec|rsa> <SAN list> <not_before> <not_after> <CN>
  local name=$1 kind=$2 san=$3 nb=$4 na=$5 cn=$6
  case "$kind" in
    ec) gen_ec_key "$OUT/$name.key" ;;
    rsa) "$OPENSSL" genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 -out "$OUT/$name.key" 2>/dev/null; chmod 600 "$OUT/$name.key" ;;
    *) die "未知 key 类型: $kind" ;;
  esac
  "$OPENSSL" req -new -key "$OUT/$name.key" -subj "/CN=$cn (test-only never reuse)" -out "$TMP/$name.csr" 2>/dev/null
  cat > "$TMP/$name.ext" <<EOF
basicConstraints=critical,CA:FALSE
keyUsage=critical,digitalSignature,keyEncipherment
extendedKeyUsage=serverAuth
subjectAltName=$san
subjectKeyIdentifier=hash
authorityKeyIdentifier=keyid,issuer
EOF
  "$OPENSSL" x509 -req -in "$TMP/$name.csr" -sha256 \
    -CA "$OUT/ca.pem" -CAkey "$OUT/ca.key" -CAserial "$TMP/ca.srl" -CAcreateserial \
    -extfile "$TMP/$name.ext" \
    -not_before "$nb" -not_after "$na" \
    -out "$OUT/$name.pem" 2>/dev/null
}

# 两套自签根（同一时间窗）：ca.pem 正常；other-ca.pem 用于「客户端信错 CA → verify=20」
gen_ca ca "A"
gen_ca other-ca "B"

# 叶证（均由 ca.pem 签发，EC P-256 除 leaf-ok-rsa）
gen_leaf leaf-ok          ec  "DNS:aos.test,DNS:localhost,IP:127.0.0.1" "$WIN_FROM" "$WIN_TO" "aos.test"
# leaf-wronghost：SAN 仅 DNS:other.test → 客户端用 DNS 名（如 localhost）打它得 verify=62，用 IP 127.0.0.1 打它得 verify=64
gen_leaf leaf-wronghost   ec  "DNS:other.test"                         "$WIN_FROM" "$WIN_TO" "other.test"
gen_leaf leaf-expired     ec  "DNS:aos.test,DNS:localhost,IP:127.0.0.1" "$EXP_FROM" "$EXP_TO" "aos.test"
gen_leaf leaf-ok-rsa      rsa "DNS:aos.test,DNS:localhost,IP:127.0.0.1" "$WIN_FROM" "$WIN_TO" "aos.test"

# 自检（证明生成物语义符合门禁预期；-no_check_time 仅用于过期证的结构校验）
"$OPENSSL" verify -CAfile "$OUT/ca.pem" "$OUT/leaf-ok.pem" >/dev/null 2>&1 || die "leaf-ok 未被 ca.pem 验过"
"$OPENSSL" verify -CAfile "$OUT/ca.pem" -verify_ip 127.0.0.1 "$OUT/leaf-ok.pem" >/dev/null 2>&1 || die "leaf-ok 缺 IP SAN 127.0.0.1"
"$OPENSSL" verify -CAfile "$OUT/ca.pem" -verify_hostname localhost "$OUT/leaf-ok.pem" >/dev/null 2>&1 || die "leaf-ok 缺 DNS SAN localhost"
"$OPENSSL" verify -CAfile "$OUT/ca.pem" -verify_hostname aos.test "$OUT/leaf-ok.pem" >/dev/null 2>&1 || die "leaf-ok 缺 DNS SAN aos.test"
if "$OPENSSL" verify -CAfile "$OUT/ca.pem" -verify_hostname localhost "$OUT/leaf-wronghost.pem" >/dev/null 2>&1; then
  die "leaf-wronghost 不应匹配 localhost"
fi
"$OPENSSL" verify -CAfile "$OUT/ca.pem" -no_check_time "$OUT/leaf-expired.pem" >/dev/null 2>&1 || die "leaf-expired 结构/签发链不符"
if "$OPENSSL" verify -CAfile "$OUT/ca.pem" "$OUT/leaf-expired.pem" >/dev/null 2>&1; then
  die "leaf-expired 未过期（应验不过）"
fi
if "$OPENSSL" verify -CAfile "$OUT/other-ca.pem" "$OUT/leaf-ok.pem" >/dev/null 2>&1; then
  die "leaf-ok 不应被 other-ca.pem 验过"
fi
"$OPENSSL" verify -CAfile "$OUT/ca.pem" -verify_ip 127.0.0.1 "$OUT/leaf-ok-rsa.pem" >/dev/null 2>&1 || die "leaf-ok-rsa 不被 ca.pem 验过"

# SHA256SUMS：目录内除自身外全部文件（按名排序）
( cd "$OUT" && find . -maxdepth 1 -type f ! -name SHA256SUMS -printf '%P\n' | LC_ALL=C sort | xargs sha256sum > SHA256SUMS )
N=$(wc -l < "$OUT/SHA256SUMS" | tr -d ' ')
ok "h2-certs 生成完成 OUT=$OUT files=$N SHA256SUMS_SHA=$(sha256sum "$OUT/SHA256SUMS" | cut -d' ' -f1)"
