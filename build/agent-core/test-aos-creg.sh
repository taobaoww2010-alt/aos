#!/usr/bin/env bash
# test-aos-creg.sh — 包 G6 aos-creg 功能单测（本机/构建机双跑）
# 用法：bash build/agent-core/test-aos-creg.sh [BIN]
# BIN 默认 /tmp/aos-creg-test-bin/aos-creg（先用任意 gcc/clang 编出来）
set -u
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
BIN=${1:-/tmp/aos-creg-test-bin/aos-creg}
WORK=$(mktemp -d /tmp/aos-creg-test.XXXXXX)
PASS=0; FAIL=0
# 打印凭据纪律：本测试只碰 /tmp，不涉及真机/口令。

if [ ! -x "$BIN" ]; then
  mkdir -p "$(dirname "$BIN")"
  CC=${CC:-cc}
  ( cd "$HERE" && "$CC" -std=gnu17 -O2 -Wall -Wextra -Wno-format-truncation \
      -Wno-macro-redefined aos-creg.c -o "$BIN" ) || { echo "CREG_TEST_FAIL: cannot build $BIN"; exit 1; }
fi

say(){ echo "CREG_TEST: $*"; }
ok(){ echo "CREG_TEST_OK: $*"; PASS=$((PASS+1)); }
bad(){ echo "CREG_TEST_FAIL: $*"; FAIL=$((FAIL+1)); }
expect_rc(){ # expect_rc <want> <desc> <cmd...>
  local want=$1 desc=$2; shift 2
  "$@" >"$WORK/out.log" 2>&1; local rc=$?
  if [ "$rc" = "$want" ]; then ok "$desc (rc=$rc)"; else bad "$desc 期望 rc=$want 实际 rc=$rc"; cat "$WORK/out.log"; fi
}
# cregrc <want> <desc> <creg args...>
cregrc(){
  local want=$1 desc=$2; shift 2
  creg "$@" >"$WORK/out.log" 2>&1; local rc=$?
  if [ "$rc" = "$want" ]; then ok "$desc (rc=$rc)"; else bad "$desc 期望 rc=$want 实际 rc=$rc"; cat "$WORK/out.log"; fi
}
grep_out(){ # grep_out <pattern> <desc>
  if grep -q "$1" "$WORK/out.log"; then ok "$2"; else bad "$2 未命中: $1"; cat "$WORK/out.log"; fi
}

STATE=$WORK/state
GOAL=$WORK/goal
# 函数式调用：--core-sock 传空串 = 单测不写账本
creg(){ "$BIN" --state-dir "$STATE" --goal-dir "$GOAL" --core-sock "" "$@"; }
CREG_STR="\"$BIN\" --state-dir \"$STATE\" --goal-dir \"$GOAL\" --core-sock \"\""

SHASUM=$(command -v sha256sum || command -v shasum)
TARFMT=""
if tar --help 2>/dev/null | grep -q 'format'; then TARFMT="--format=ustar"; fi

# make_bundle <dir> <name> <tamper:0|1|2(tamper file after listing)> [version]
make_bundle(){
  local d=$1 name=$2 tamper=$3 ver=${4:-1.0}
  rm -rf "$d"; mkdir -p "$d/bin"
  cat > "$d/cap.json" <<EOF
{"name":"$name","kind":"exec","version":"$ver","detail":"loopback echo probe","bin":"bin/demo-echo","exec_prefix":"$d/bin/"}
EOF
  cat > "$d/bin/demo-echo" <<'EOF'
#!/bin/sh
echo "DEMO_ECHO_OK args=$*"
EOF
  chmod 755 "$d/bin/demo-echo"
  ( cd "$d" && find . -type f ! -name CAPS.sha256 ! -name cap.json | sed 's|^\./||' | while read -r f; do
      printf '%s  %s\n' "$("$SHASUM" "$d/$f" | awk '{print $1}')" "$f"
    done
    printf '%s  cap.json\n' "$("$SHASUM" "$d/cap.json" | awk '{print $1}')" ) > "$d/CAPS.sha256"
  [ "$tamper" = "1" ] && sed -i.bak '1s/./9/' "$d/CAPS.sha256" 2>/dev/null || true
  if [ "$tamper" = "2" ]; then
    echo "evil-extras" > "$d/EXTRA.not-in-list"
  fi
  local extras=""
  [ "$tamper" = "2" ] && extras="EXTRA.not-in-list"
  ( cd "$d" && tar $TARFMT -cf "$WORK/${name}-cap.tar" cap.json CAPS.sha256 bin $extras )
}

# T1 正常安装 + list
make_bundle "$WORK/b1" "demo.echo" 0
cregrc 0 "T1a install 正常包" install "$WORK/demo.echo-cap.tar" --reason "t1"
grep_out "CREG_INSTALL_OK name=demo.echo version=1.0 kind=exec" "T1b install 输出字段"
expect_rc 0 "T1c list 含 enabled" sh -c "$CREG_STR list | grep 'state=enabled name=demo.echo version=1.0'"
[ -d "$STATE/caps.d/demo.echo/bin" ] && ok "T1d 产物落盘" || bad "T1d 产物未落盘"

# T2 坏 sha 拒装（fail-closed）
make_bundle "$WORK/b2" "demo.echo" 1
cregrc 1 "T2a 坏 sha 拒装" install "$WORK/demo.echo-cap.tar" --reason "t2"
grep_out "CREG_FAIL" "T2b 输出 CREG_FAIL"
[ ! -d "$STATE/caps.d/.staging/install."* ] 2>/dev/null && ok "T2c staging 已清理" || {
  ls -d "$STATE/caps.d/.staging/"install.* 2>/dev/null | grep -q . && bad "T2c staging 残留" || ok "T2c staging 已清理"; }

# T3 清单外文件拒装
make_bundle "$WORK/b3" "demo.echo" 2
cregrc 1 "T3 清单外文件拒装" install "$WORK/demo.echo-cap.tar" --reason "t3"

# T4 内建名撞车拒装
make_bundle "$WORK/b4" "net.fetch" 0
cregrc 1 "T4 内建名拒装" install "$WORK/net.fetch-cap.tar" --reason "t4"

# T5 tar 路径逃逸拒装（python 构造 ../../evil）
python3 - "$WORK/escape.tar" <<'EOF'
import sys, tarfile, io
tf = tarfile.open(sys.argv[1], "w", format=tarfile.USTAR_FORMAT)
data = b"evil"
ti = tarfile.TarInfo("../../evil.txt"); ti.size = len(data)
tf.addfile(ti, io.BytesIO(data))
tf.close()
EOF
cregrc 1 "T5 tar 逃逸拒装" install "$WORK/escape.tar" --reason "t5"

# T6 符号链接成员拒装
python3 - "$WORK/symlink.tar" <<'EOF'
import sys, tarfile
tf = tarfile.open(sys.argv[1], "w", format=tarfile.USTAR_FORMAT)
ti = tarfile.TarInfo("link.bin"); ti.type = tarfile.SYMTYPE; ti.linkname = "/etc/passwd"
tf.addfile(ti)
tf.close()
EOF
cregrc 1 "T6 符号链接拒装" install "$WORK/symlink.tar" --reason "t6"

# T7 覆盖安装（同名旧状态备份 + 新包生效）
make_bundle "$WORK/b7" "demo.echo" 0 "2.0"
mv "$WORK/demo.echo-cap.tar" "$WORK/demo.echo-v2-cap.tar"
cregrc 0 "T7a 覆盖安装 v2" install "$WORK/demo.echo-v2-cap.tar" --reason "t7"
grep_out "CREG_INSTALL_OK name=demo.echo version=2.0" "T7b v2 生效"

# T8 disable 自动释放租约（fail-closed）
GOALCAPS=$GOAL/caps; mkdir -p "$GOALCAPS"
L="$GOALCAPS/leases.jsonl"
printf 'cap\tdemo.echo\trule\trule-1\tactor\troot\tgranted\t1700000000\n' > "$L"
printf 'cap\tnet.fetch\trule\trule-2\tactor\troot\tgranted\t1700000000\n' >> "$L"
cregrc 0 "T8a disable" disable demo.echo --reason "t8"
grep_out "CREG_DISABLE_OK name=demo.echo released=1" "T8b 只释放目标能力租约"
grep -q 'cap\tdemo.echo' "$L" && bad "T8c leases 仍含 demo.echo" || ok "T8c leases 已剔除 demo.echo"
grep -q 'cap\tnet.fetch' "$L" && ok "T8d 其他租约保留" || bad "T8d 其他租约被误删"
grep -q '"op":"auto-release"' "$GOALCAPS/grants.jsonl" && ok "T8e grants 记 auto-release" || bad "T8e grants 缺 auto-release"
expect_rc 0 "T8f list 显示 disabled" sh -c "$CREG_STR list | grep 'state=disabled name=demo.echo'"

# T9 enable 回来 + verify 三层（含 manifest）
cregrc 0 "T9a enable" enable demo.echo --reason "t9"
cat > "$GOALCAPS/manifest.jsonl" <<'EOF'
{"name":"demo.echo","kind":"exec","source":"aos-creg","available":1,"detail":"v2.0 sha=deadbeefdeadbeef"}
EOF
cregrc 0 "T9b verify 三层全过" verify demo.echo
grep_out "CREG_VERIFY name=demo.echo ok=1 layers=3 version=2.0" "T9c verify 输出"

# T10 manifest 失配 → verify ok=0 rc=2
sed -i.bak 's/"available":1/"available":0/' "$GOALCAPS/manifest.jsonl"
cregrc 2 "T10a verify manifest 失配 rc=2" verify demo.echo
grep_out "ok=0 reason=manifest-mismatch" "T10b verify 指出失配"
sed -i.bak 's/"available":0/"available":1/' "$GOALCAPS/manifest.jsonl"

# T11 remove（从 enabled）+ 释租
printf 'cap\tdemo.echo\trule\trule-3\tactor\troot\tgranted\t1700000001\n' >> "$L"
cregrc 0 "T11a remove" remove demo.echo --reason "t11"
grep_out "CREG_REMOVE_OK name=demo.echo released=1" "T11b remove 释租"
[ ! -e "$STATE/caps.d/demo.echo" ] && ok "T11c 目录已删" || bad "T11c 目录残留"
expect_rc 0 "T11d list 空" sh -c "$CREG_STR list | grep 'CREG_LIST_SUMMARY enabled=0 disabled=0'"

# T12 跨重启持久（模拟：state 目录还在，重装同包仍可用）
cregrc 0 "T12 重装持久" install "$WORK/demo.echo-v2-cap.tar" --reason "t12"
expect_rc 0 "T12b list 仍 enabled" sh -c "$CREG_STR list | grep 'state=enabled name=demo.echo'"

echo "CREG_TEST_SUMMARY pass=$PASS fail=$FAIL workdir=$WORK"
[ "$FAIL" = "0" ] && echo "CREG_TEST_RESULT: OK" || echo "CREG_TEST_RESULT: FAIL"
exit "$FAIL"
