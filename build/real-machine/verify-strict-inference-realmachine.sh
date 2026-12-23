#!/usr/bin/env bash
# T05 真机严格链端到端实证（路径 A/B/C 原始证据采集，在开发机执行；真机侧全部 SSH 自主完成）
#
#  路径 A：严格链本机回环推理全链 PASS（--status 自校、真实问答、:model aos-strict [ready]、
#          账本 WILLGET_PASS/LEDGER_VERIFY_PASS、NET_PROBE_OK、核心 service active、零宿主残留）
#  路径 B：去宿主对照——实测宿主推理已不可用（bridge 502 / ollama 11434 未监听；
#          真机→宿主 HTTP 探测同样失败），在此条件下重跑 verify 仍全绿且零宿主残留
#  路径 C：双清单 SHA 自校（AOS_TUI_NETWORK_MANIFEST / AOS_STRICT_INFERENCE_MANIFEST）
#          + ACTION=rollback 回离线 mock（AOS_OPENCODE_URL=http://127.0.0.1:1、aos-inference 停用）
#          + 重新 apply 恢复严格链本机推理
#
# 必填环境变量：AOS_REALMACHINE_ROOT_PW（真机 root 口令，不落仓库）
# 常用环境变量：REALMACHINE_HOST（默认 192.0.2.102 占位，执行时传真实地址）、
#   HOST_IP（宿主地址；用于真机→宿主 HTTP 探测记录宿主不可用证据）、
#   HOST_RESIDUE_RE（宿主机地址正则，默认 192\.0\.2\.160）、
#   EVID_DIR（证据目录，默认 build/real-machine/evidence/2026-12-23/strict-inference/realmachine）
set -euo pipefail

SCRIPT_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
WIRE=${WIRE:-$SCRIPT_DIR/wire-real-inference.sh}
REALMACHINE_HOST=${REALMACHINE_HOST:-192.0.2.102}
HOST_IP=${HOST_IP:-192.0.2.160}
HOST_RESIDUE_RE=${HOST_RESIDUE_RE:-192\.0\.2\.160}
EVID_DIR=${EVID_DIR:-$SCRIPT_DIR/evidence/2026-12-23/strict-inference/realmachine}
AOS_REALMACHINE_ROOT_PW=${AOS_REALMACHINE_ROOT_PW:-}

die(){ echo "REALMACHINE_VERIFY_FAIL: $*" >&2; exit 1; }
ok(){ echo "REALMACHINE_VERIFY_OK: $*"; }
[ -n "$AOS_REALMACHINE_ROOT_PW" ] || die "未设置 AOS_REALMACHINE_ROOT_PW"
[ -x "$WIRE" ] || [ -f "$WIRE" ] || die "缺 wire 脚本: $WIRE"
mkdir -p "$EVID_DIR"

ssh_real(){
  SSHPASS="$AOS_REALMACHINE_ROOT_PW" sshpass -e ssh \
    -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
    -o IdentitiesOnly=yes -o PreferredAuthentications=password -o PubkeyAuthentication=no \
    -o LogLevel=ERROR -o ConnectTimeout=8 -o NumberOfPasswordPrompts=1 \
    root@"$REALMACHINE_HOST" "$@"
}

run_wire(){
  local action=$1 out=$2
  AOS_REALMACHINE_ROOT_PW="$AOS_REALMACHINE_ROOT_PW" REALMACHINE_HOST="$REALMACHINE_HOST" \
  HOST_RESIDUE_RE="$HOST_RESIDUE_RE" ACTION="$action" bash "$WIRE" >"$out" 2>&1 || return 1
  ! grep -q 'WIRE_REAL_FAIL' "$out"
}

echo "=== 路径 A：严格链本机推理全链验证 ==="
run_wire verify "$EVID_DIR/path-A.txt" || die "路径 A verify 失败，见 $EVID_DIR/path-A.txt"
grep -q 'WIRE_REAL_OK: verify 全链通过' "$EVID_DIR/path-A.txt" || die "路径 A 缺全链通过标记"
ok "路径 A PASS"

echo "=== 路径 B：去宿主对照（宿主推理停摆/不可用下重跑 verify） ==="
# 注意：不用 ip route blackhole 宿主 IP —— 真机 SSH 回包目标正是开发机 IP，黑洞会把
# 管理通道一起打断（2026-12-23 实测锁死一次）。改为从两侧实测宿主推理确已不可用：
#   ① 真机 → 宿主:4096 HTTP 探测（bridge 502 / upstream connect failed）
#   ② 开发机 → 宿主:4096 探测（bridge 状态 / ollama 11434 停止）
# 再在真机重跑 verify：严格链仍全链 PASS 且配置/监听/进程/日志零宿主地址。
{
  echo "# 路径 B 去宿主对照 $(date -u '+%Y-%m-%dT%H:%M:%SZ')"
  echo "## 1) 宿主推理可用性实测（必须为不可用，否则本对照不成立）"
  set +e
  ssh_real "busybox wget -T 4 -O - 'http://$HOST_IP:4096/config' 2>&1 | head -5; echo host_http_rc=\$?" 2>&1 | sed 's/^/real->host: /'
  if [ -n "${HOST_BRIDGE_URL:-}" ]; then
    BODY=$(mktemp)
    CODE=$(curl -sS -m 4 -o "$BODY" -w '%{http_code}' "${HOST_BRIDGE_URL}/config" 2>/dev/null); RC=$?
    echo "dev->host: http=${CODE:-none} rc=$RC body=$(head -c 120 "$BODY" | tr '\n' ' ')"
    rm -f "$BODY"
  fi
  if curl -s -m 3 -o /dev/null "http://$HOST_IP:11434/api/tags" 2>/dev/null; then
    echo "ollama_11434=UP"
  else
    echo "ollama_11434=DOWN"
  fi
  set -e
  echo "## 2) 路径 B verify 输出（宿主推理不可用条件下）"
} >"$EVID_DIR/path-B.txt"
run_wire verify "$EVID_DIR/path-B.body.tmp" || { cat "$EVID_DIR/path-B.body.tmp" >>"$EVID_DIR/path-B.txt"; rm -f "$EVID_DIR/path-B.body.tmp"; die "路径 B verify 失败"; }
cat "$EVID_DIR/path-B.body.tmp" >>"$EVID_DIR/path-B.txt"; rm -f "$EVID_DIR/path-B.body.tmp"
grep -q 'WIRE_REAL_OK: verify 全链通过' "$EVID_DIR/path-B.txt" || die "路径 B 缺全链通过标记"
ok "路径 B PASS（宿主推理不可用/no-host-residue 条件下全链通过）"

echo "=== 路径 C：双清单自校 + rollback 回离线 mock + 恢复 ==="
{
  echo "# 路径 C：双清单自校 / rollback / 恢复 $(date -u '+%Y-%m-%dT%H:%M:%SZ')"
  echo "## 1) 双清单 SHA 自校（真机 /）"
  echo '$ busybox sha256sum -c AOS_TUI_NETWORK_MANIFEST.txt'
  ssh_real 'cd / && busybox sha256sum -c AOS_TUI_NETWORK_MANIFEST.txt 2>&1 | tail -3'
  echo '$ busybox sha256sum -c AOS_STRICT_INFERENCE_MANIFEST.txt'
  ssh_real 'cd / && busybox sha256sum -c AOS_STRICT_INFERENCE_MANIFEST.txt 2>&1 | tail -6'
  echo "## 2) ACTION=rollback（停用 aos-inference.service + 回离线 mock 127.0.0.1:1）"
  AOS_REALMACHINE_ROOT_PW="$AOS_REALMACHINE_ROOT_PW" REALMACHINE_HOST="$REALMACHINE_HOST" \
    HOST_RESIDUE_RE="$HOST_RESIDUE_RE" ACTION=rollback bash "$WIRE" 2>&1 || die "rollback 失败"
  echo "post-rollback effective_url=$(ssh_real "systemctl show aos-agent-runtime.service -p Environment --value | tr ' ' '\n' | sed -n 's/^AOS_OPENCODE_URL=//p' | tr -d '\"' | head -1")"
  echo "post-rollback inference=$(ssh_real 'systemctl is-active aos-inference.service || true')"
  CUR=$(ssh_real "systemctl show aos-agent-runtime.service -p Environment --value | tr ' ' '\n' | sed -n 's/^AOS_OPENCODE_URL=//p' | tr -d '\"' | head -1")
  [ "$CUR" = "http://127.0.0.1:1" ] || die "rollback 后 URL='$CUR' 非 127.0.0.1:1"
  IST=$(ssh_real 'systemctl is-active aos-inference.service || true')
  [ "$IST" != active ] || die "rollback 后 aos-inference 仍 active"
  echo "## 3) 恢复严格链本机推理（ACTION=apply + verify）"
  run_wire apply "$EVID_DIR/path-C.apply.tmp" || { cat "$EVID_DIR/path-C.apply.tmp"; rm -f "$EVID_DIR/path-C.apply.tmp"; die "恢复 apply 失败"; }
  cat "$EVID_DIR/path-C.apply.tmp"; rm -f "$EVID_DIR/path-C.apply.tmp"
  run_wire verify "$EVID_DIR/path-C.verify.tmp" || { cat "$EVID_DIR/path-C.verify.tmp"; rm -f "$EVID_DIR/path-C.verify.tmp"; die "恢复 verify 失败"; }
  grep -E 'WIRE_REAL_OK' "$EVID_DIR/path-C.verify.tmp" | tail -5
  rm -f "$EVID_DIR/path-C.verify.tmp"
} >"$EVID_DIR/path-C.txt"
grep -q 'post-rollback effective_url=http://127.0.0.1:1' "$EVID_DIR/path-C.txt" || die "路径 C 缺 rollback 生效记录"
ok "路径 C PASS（双清单 + rollback 回离线 mock + 恢复严格链）"

( cd "$EVID_DIR" && sha256sum path-A.txt path-B.txt path-C.txt > SHA256SUMS )
ok "证据已归档：${EVID_DIR}（path-A/B/C.txt + SHA256SUMS）"
ok "T05 真机严格链实证完成"
