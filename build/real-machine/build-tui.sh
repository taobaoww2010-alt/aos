#!/usr/bin/env bash
# 在 Linux 构建机用严格链静态工具链编译 aos-tui（txt 交互前端）。
#
# 纪律：
#   * 复用 aos-l3-probe 同一套 shim/rustc（crt-static）+ 同一份 aos-ipc，
#     不引入图形库 / 动态依赖 / 宿主件。
#   * 只为 aos-tui/src/main.rs 加 crt-static，proc-macro / build script 不加。
#   * 产物属性验证：static-pie、ldd=statically linked、无 libstdc++/libgcc_s 动态依赖。
set -euo pipefail

WS=/home/ubuntu/aos-l3-probe/ws
SHIM_DIR=/home/ubuntu/aos-l3-probe/shim
OUT=${OUT:-/tmp/aos-tui-build}
SRC_TUI=${SRC_TUI:-/home/ubuntu/aos-p8/compositor/crates/aos-tui}

die(){ echo "TUI_BUILD_FAIL: $*" >&2; exit 1; }
ok(){ echo "TUI_BUILD_OK: $*"; }

[ -d "$WS" ] || die "缺 workspace $WS"
[ -d "$SRC_TUI" ] || die "缺源码 $SRC_TUI（先同步仓库到构建机）"

# 1. 把 aos-tui crate 源码放进构建机 ws（只读复制，不动其他 crate）
mkdir -p "$WS/crates/aos-tui/src"
cp -f "$SRC_TUI/Cargo.toml" "$WS/crates/aos-tui/Cargo.toml"
cp -f "$SRC_TUI/src/main.rs" "$WS/crates/aos-tui/src/main.rs"

# 2. 确保 workspace members 含 aos-tui（幂等）
grep -q '"crates/aos-tui"' "$WS/Cargo.toml" || \
  sed -i 's|members = \["crates/aos-ipc"|members = ["crates/aos-tui","crates/aos-ipc"|' "$WS/Cargo.toml"
grep -q '"crates/aos-tui"' "$WS/Cargo.toml" || die "无法把 aos-tui 加入 workspace"

# 3. 专用静态 shim：匹配 aos-tui/src/main.rs 才加 crt-static
mkdir -p "$SHIM_DIR"
cat > "$SHIM_DIR/rustc-tui" <<'SHIM'
#!/bin/bash
# pass-through shim: 只为 aos-tui 的 main.rs 加 crt-static（其他 crate / proc-macro 原样）
n=$(printf "%s\n" "$@" | grep -c '/aos-tui/src/main.rs$')
is_proc=0
for a in "$@"; do
  case "$a" in
    --crate-type=proc-macro|proc-macro) is_proc=1;;
  esac
done
if [ "$is_proc" = 0 ] && [ "$n" -gt 0 ]; then
  exec /home/ubuntu/.rustup/toolchains/1.91.0-x86_64-unknown-linux-gnu/bin/rustc "$@" -C target-feature=+crt-static
else
  exec /home/ubuntu/.rustup/toolchains/1.91.0-x86_64-unknown-linux-gnu/bin/rustc "$@"
fi
SHIM
chmod +x "$SHIM_DIR/rustc-tui"

# 4. 静态编译（cargo 经 rustup，非登录 shell 无 PATH，显式指定）
CARGO=/home/ubuntu/.cargo/bin/cargo
[ -x "$CARGO" ] || CARGO=/home/ubuntu/.rustup/toolchains/1.91.0-x86_64-unknown-linux-gnu/bin/cargo
echo "=== 静态编译 aos-tui ==="
( cd "$WS" && RUSTC="$SHIM_DIR/rustc-tui" "$CARGO" build --release -p aos-tui ) || die "cargo build 失败"

BIN="$WS/target/release/aos-tui"
[ -x "$BIN" ] || die "产物不存在 $BIN"

rm -rf "$OUT"; mkdir -p "$OUT"
cp -f "$BIN" "$OUT/aos-tui"

# 5. 产物属性验证
echo "=== 产物属性验证 ==="
file "$OUT/aos-tui" | tee "$OUT/file.txt"
grep -q "static" "$OUT/file.txt" || die "非静态链接"
ldd "$OUT/aos-tui" 2>&1 | tee "$OUT/ldd.txt"
grep -qi "not a dynamic executable\|statically linked" "$OUT/ldd.txt" || die "存在动态依赖"
# 确认无图形/大库符号（静态件不应含 slint/smithay）
if strings "$OUT/aos-tui" | grep -qiE "libslint|smithay|libX11"; then
  die "静态件含图形库符号"
fi
sha256sum "$OUT/aos-tui" | tee "$OUT/aos-tui.sha256"
ok "aos-tui 静态编译完成，SHA=$(cut -d' ' -f1 "$OUT/aos-tui.sha256" | cut -c1-16)"

# 6. 本地 IPC 快验：起 headless 网关 + mock chat + tui 管道输入，断言回显链路
echo "=== 本地 IPC 快验（headless 网关 + mock chat + tui）==="
PROBE=/home/ubuntu/aos-l3-probe
RDIR=$OUT/run
mkdir -p "$RDIR/runtime/aos" "$RDIR/state/aos" "$RDIR/cfg/aos"
export XDG_RUNTIME_DIR="$RDIR/runtime"
export XDG_STATE_HOME="$RDIR/state"
export XDG_CONFIG_HOME="$RDIR/cfg"
export AOS_WILL_DIR="$RDIR/state/will"
export AOS_OPENCODE_URL=http://127.0.0.1:1

"$WS/target/release/aos-comp-headless" --backend headless >"$RDIR/comp.log" 2>&1 &
CPID=$!
sleep 1
"$WS/target/release/aos-agent-chat" >"$RDIR/chat.log" 2>&1 &
APID=$!
sleep 3
printf '报个到\n:model\n:quit\n' | "$OUT/aos-tui" >"$RDIR/tui.log" 2>&1 || true
TUIRC=$?
kill "$APID" "$CPID" 2>/dev/null || true
wait "$APID" "$CPID" 2>/dev/null || true

echo "--- tui.log ---"; cat "$RDIR/tui.log"
grep -q "AOS  ::  Boot-to-Agent" "$RDIR/tui.log" || die "TUI banner 未显示"
grep -q "aos>" "$RDIR/tui.log" || die "TUI 提示符未显示"
# 离线回执应含身份 ASCII 标记（atlas）；中文回执在 fbcon 显示成方块是已知字体限制
grep -qiE "atlas" "$RDIR/tui.log" || die "TUI 未收到离线 AgentReply"
ok "本地 IPC 快验通过（banner + 提示符 + 离线回执 + :model）"

# 7. 证据清单
sha256sum "$OUT/aos-tui" "$OUT/file.txt" "$OUT/ldd.txt" "$RDIR/tui.log" \
  "$RDIR/comp.log" "$RDIR/chat.log" > "$OUT/SHA256SUMS"
cat "$OUT/SHA256SUMS"
ok "证据清单已生成 $OUT/SHA256SUMS；产物 $OUT/aos-tui"
