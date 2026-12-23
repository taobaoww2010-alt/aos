#!/usr/bin/env bash
# 在 Linux 构建机用 cross2 严格链编译扩展版 aos-tools（新增 willget/willpatch），
# 并做本地 IPC 快速验证：起 aos-core daemon → willpatch → willget → ledger-verify。
# 严格链纪律：只用 cross2 GCC 15.2.0 + sysroot-p6，不引入宿主件。
set -euo pipefail
LAB=/glibc-lab
SYSROOT=$LAB/sysroot-p6
SRC=/home/ubuntu/aos/build/agent-core
WORK=/tmp/aos-tools-extended
CC=$LAB/cross2/bin/x86_64-unknown-linux-gnu-gcc
NM=$LAB/cross2/bin/x86_64-unknown-linux-gnu-nm
READELF=$LAB/cross2/bin/x86_64-unknown-linux-gnu-readelf

die(){ echo "TOOLS_EXT_FAIL: $*" >&2; exit 1; }
ok(){ echo "TOOLS_EXT_OK: $*"; }

for f in "$CC" "$NM" "$READELF" "$SRC/aos-tools.c" "$SRC/aos_core.c" "$SRC/port_linux.c"; do
    [ -f "$f" ] || die "缺前置: $f"
done
rm -rf "$WORK"; mkdir -p "$WORK"
export PATH="$LAB/cross2/bin:$PATH"
CFLAGS="-std=gnu17 -O2 -fno-stack-protector -D_FORTIFY_SOURCE=0 -ffile-prefix-map=$LAB=/aos-strict -B$LAB/cross2/bin/"
LDFLAGS="--sysroot=$SYSROOT -Wl,-rpath-link,$SYSROOT/usr/lib"

echo "[1/5] 严格链编译 aos-tools（扩展版）"
"$CC" $CFLAGS --sysroot="$SYSROOT" -I"$SYSROOT/usr/include" \
    -c "$SRC/aos-tools.c" -o "$WORK/aos-tools.o"
"$CC" $CFLAGS $LDFLAGS "$WORK/aos-tools.o" -o "$WORK/aos-tools"

echo "[2/5] 严格链编译 aos-core + port_linux（验证用 daemon）"
"$CC" $CFLAGS --sysroot="$SYSROOT" -I"$SYSROOT/usr/include" \
    -c "$SRC/aos_core.c" -o "$WORK/aos_core.o"
"$CC" $CFLAGS --sysroot="$SYSROOT" -I"$SYSROOT/usr/include" \
    -c "$SRC/port_linux.c" -o "$WORK/port_linux.o"
"$CC" $CFLAGS $LDFLAGS "$WORK/aos_core.o" "$WORK/port_linux.o" \
    -o "$WORK/aos-core" -lpthread

echo "[3/5] 产物属性验证"
"$READELF" -p .comment "$WORK/aos-tools" | grep -q "15.2.0" || die ".comment 非 GCC 15.2.0"
"$NM" -u "$WORK/aos-tools.o" > "$WORK/nm-tools.txt"
ok "aos-tools .comment=GCC 15.2.0，SHA=$(sha256sum "$WORK/aos-tools" | cut -c1-16)"

echo "[4/5] 本地 IPC 快速验证（willpatch → willget → ledger-verify）"
SOCK=$WORK/aos.sock
STATE=$WORK/state
mkdir -p "$STATE"
"$WORK/aos-core" --socket "$SOCK" --state-dir "$STATE" >"$WORK/daemon.log" 2>&1 &
DPID=$!
trap 'kill $DPID 2>/dev/null || true' EXIT
for i in $(seq 1 40); do [ -S "$SOCK" ] && break; sleep 0.1; done
[ -S "$SOCK" ] || die "daemon socket 未就绪"

"$WORK/aos-tools" ping "$SOCK" | tee "$WORK/ping.log"
"$WORK/aos-tools" willget "$SOCK" | tee "$WORK/willget-before.log"
"$WORK/aos-tools" willpatch "$SOCK" 7 agent theme.package "Tokyo Night" "tools-ext-test" | tee "$WORK/willpatch.log"
grep -q 'WILLPATCH_PASS Event|WillApplied|7|1|' "$WORK/willpatch.log" || die "willpatch 未成功"
"$WORK/aos-tools" willget "$SOCK" | tee "$WORK/willget-after.log"
grep -q 'Event|WillSnapshot|1|theme.package|Tokyo Night' "$WORK/willget-after.log" || die "willget 未读到持久值"
# 包 D：Theme 二次修改（gen2 Nord）→ WillRollback 回 gen1 → state.toml 真恢复 Tokyo Night
"$WORK/aos-tools" willpatch "$SOCK" 8 agent theme.package "Nord" "tools-ext-second" | tee "$WORK/willpatch2.log"
grep -q 'WILLPATCH_PASS Event|WillApplied|8|1|2|' "$WORK/willpatch2.log" || die "第二次 willpatch 未成功"
"$WORK/aos-tools" willrollback "$SOCK" 9 1 | tee "$WORK/willrollback.log"
grep -q 'WILLROLLBACK_PASS Event|WillApplied|9|1|3|' "$WORK/willrollback.log" || die "willrollback 未成功"
"$WORK/aos-tools" willget "$SOCK" | tee "$WORK/willget-rollback.log"
grep -q 'Event|WillSnapshot|3|theme.package|Tokyo Night' "$WORK/willget-rollback.log" || die "回滚后 willget 未恢复 Tokyo Night"
grep -q 'theme.package = "Tokyo Night"' "$STATE/state.toml" || die "回滚后 state.toml 未恢复"
grep -q '"reason":"rollback to generation 1"' "$STATE/will.jsonl" || die "账本缺 rollback 行"
if "$WORK/aos-tools" willrollback "$SOCK" 10 999 >/dev/null 2>&1; then die "越界 generation 应被拒绝"; fi
"$WORK/aos-tools" ledger-verify "$STATE" | tee "$WORK/ledger.log"
grep -q 'LEDGER_VERIFY_PASS entries=3' "$WORK/ledger.log" || die "ledger-verify 失败（回滚后应为 3 条）"
kill $DPID 2>/dev/null || true
trap - EXIT
ok "本地 IPC 四命令全过（willpatch/willget/willrollback/ledger-verify）"

echo "[5/5] 生成证据清单"
sha256sum "$WORK/aos-tools" "$WORK/aos-tools.o" "$WORK/nm-tools.txt" \
    "$WORK/ping.log" "$WORK/willget-before.log" "$WORK/willpatch.log" \
    "$WORK/willget-after.log" "$WORK/willpatch2.log" "$WORK/willrollback.log" \
    "$WORK/willget-rollback.log" "$WORK/ledger.log" > "$WORK/SHA256SUMS"
cat "$WORK/SHA256SUMS"
ok "本地验证完成，产物在 $WORK/aos-tools"
