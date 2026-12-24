#!/usr/bin/env bash
# 在 Linux 构建机用严格链静态工具链编译 aos-desktop（图形桌面：fbdev + evdev + DECK 视觉）。
#
# 纪律（同 build-tui.sh）：
#   * 复用 aos-l3-probe 同一套 shim/rustc（crt-static）+ 同一份 aos-ipc，不引入图形/字体运行时；
#   * 只为 aos-desktop/src/main.rs 加 -C target-feature=+crt-static（proc-macro / build script 不加）；
#   * 把 aos-desktop crate（含 assets/atlas.bin 内嵌字形图集）与 aos-ipc 源码同步进 ws；
#   * 产物校验：static-pie、ldd=statically linked、无 libstdc++/libgcc_s 动态依赖、无 slint/smithay 符号；
#   * 打印 sha256 与字节数，产物落 $OUT/aos-desktop（默认 /tmp/aos-desktop-build）。
set -euo pipefail

WS=/home/ubuntu/aos-l3-probe/ws
SHIM_DIR=/home/ubuntu/aos-l3-probe/shim
OUT=${OUT:-/tmp/aos-desktop-build}
SRC_DESKTOP=${SRC_DESKTOP:-/home/ubuntu/aos-p8/compositor/crates/aos-desktop}
SRC_IPC=${SRC_IPC:-/home/ubuntu/aos-p8/compositor/crates/aos-ipc}

die(){ echo "DESKTOP_BUILD_FAIL: $*" >&2; exit 1; }
ok(){ echo "DESKTOP_BUILD_OK: $*"; }

[ -d "$WS" ] || die "缺 workspace $WS"
[ -d "$SRC_DESKTOP" ] || die "缺源码 $SRC_DESKTOP（先同步仓库到构建机）"
[ -f "$SRC_DESKTOP/assets/atlas.bin" ] || die "缺内嵌字形图集 $SRC_DESKTOP/assets/atlas.bin（先跑 gen-desktop-font-atlas.py）"

# 1. 同步 aos-desktop crate（含 assets/atlas.bin）到 ws
DST="$WS/crates/aos-desktop"
mkdir -p "$DST/src" "$DST/assets"
cp -f "$SRC_DESKTOP/Cargo.toml" "$DST/Cargo.toml"
cp -f "$SRC_DESKTOP/src/"*.rs "$DST/src/"
cp -f "$SRC_DESKTOP/assets/atlas.bin" "$DST/assets/atlas.bin"

# 2. 同步 aos-ipc 源码（同源协议 crate；只覆盖 Cargo.toml 与 src/*.rs，不动 ws 其它 crate）
if [ -d "$SRC_IPC" ]; then
  mkdir -p "$WS/crates/aos-ipc/src"
  cp -f "$SRC_IPC/Cargo.toml" "$WS/crates/aos-ipc/Cargo.toml"
  cp -f "$SRC_IPC/src/"*.rs "$WS/crates/aos-ipc/src/"
else
  die "缺 aos-ipc 源码 $SRC_IPC"
fi

# 3. workspace members 加 crates/aos-desktop（幂等）；确认 workspace.dependencies 有 aos-ipc + libc
grep -q '"crates/aos-desktop"' "$WS/Cargo.toml" || \
  sed -i 's|members = \["crates/aos-tui"|members = ["crates/aos-tui","crates/aos-desktop"|' "$WS/Cargo.toml"
grep -q '"crates/aos-desktop"' "$WS/Cargo.toml" || die "无法把 aos-desktop 加入 workspace members"
grep -q '^aos-ipc *= *{ *path *= *"crates/aos-ipc"' "$WS/Cargo.toml" || die "ws Cargo.toml 缺 [workspace.dependencies] aos-ipc"
grep -q '^libc *= *"0\.2"' "$WS/Cargo.toml" || die "ws Cargo.toml 缺 [workspace.dependencies] libc"

# 4. 专用静态 shim：只为 aos-desktop 的 main.rs 加 crt-static（其他 crate / proc-macro 原样）
mkdir -p "$SHIM_DIR"
cat > "$SHIM_DIR/rustc-desktop" <<'SHIM'
#!/bin/bash
# pass-through shim: 只为 aos-desktop 的 main.rs 加 crt-static（其他 crate / proc-macro 原样）
n=$(printf "%s\n" "$@" | grep -c '/aos-desktop/src/main.rs$')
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
chmod +x "$SHIM_DIR/rustc-desktop"

# 5. 静态编译（构建机 cargo 缓存离线可用；先 --offline，失败再回退在线解析）
CARGO=/home/ubuntu/.cargo/bin/cargo
[ -x "$CARGO" ] || CARGO=/home/ubuntu/.rustup/toolchains/1.91.0-x86_64-unknown-linux-gnu/bin/cargo
echo "=== 静态编译 aos-desktop ==="
( cd "$WS" && RUSTC="$SHIM_DIR/rustc-desktop" "$CARGO" build --release -p aos-desktop --offline ) || \
  ( cd "$WS" && RUSTC="$SHIM_DIR/rustc-desktop" "$CARGO" build --release -p aos-desktop ) || die "cargo build 失败"

BIN="$WS/target/release/aos-desktop"
[ -x "$BIN" ] || die "产物不存在 $BIN"

rm -rf "$OUT"; mkdir -p "$OUT"
cp -f "$BIN" "$OUT/aos-desktop"

# 6. 产物属性验证
echo "=== 产物属性验证 ==="
file "$OUT/aos-desktop" | tee "$OUT/file.txt"
grep -q "static" "$OUT/file.txt" || die "非静态链接"
ldd "$OUT/aos-desktop" 2>&1 | tee "$OUT/ldd.txt"
grep -qi "not a dynamic executable\|statically linked" "$OUT/ldd.txt" || die "存在动态依赖"
# 确认无图形/大库/字体引擎符号
if strings "$OUT/aos-desktop" | grep -qiE "libslint|smithay|libX11|libfreetype|libfontconfig"; then
  die "静态件含图形/字体运行时符号"
fi
# 确认无 libstdc++/libgcc_s 动态依赖
if command -v readelf >/dev/null 2>&1; then
  NEEDED=$(readelf -d "$OUT/aos-desktop" 2>/dev/null | sed -n 's/.*Shared library: \[\(.*\)\].*/\1/p' || true)
  [ -z "$NEEDED" ] || die "存在 NEEDED 动态依赖: $NEEDED"
fi
SIZE=$(stat -c %s "$OUT/aos-desktop")
SHA=$(sha256sum "$OUT/aos-desktop" | cut -d' ' -f1)
echo "$SHA  aos-desktop" | tee "$OUT/aos-desktop.sha256"
echo "DESKTOP_BIN size=$SIZE sha256=$SHA"
ok "aos-desktop 静态编译完成 size=$SIZE sha256=$SHA"

# 7. 无头自检：--dump 两尺寸各出一帧（只读状态目录；不存在时渲染 N/A/:: none 占位）
echo "=== 无头自检（--dump） ==="
SMOKE_ENV=(env -i PATH=/usr/bin:/bin AOS_GOALD_STATE_DIR=/nonexistent-goal AOS_STATE_DIR=/nonexistent-state)
for SZ in 2560x1600 1024x768; do
  DUMP="$OUT/smoke-$SZ.ppm"
  "${SMOKE_ENV[@]}" "$OUT/aos-desktop" --dump "$DUMP" --size "$SZ" | tee "$OUT/dump-$SZ.txt"
  grep -q "DESKTOP_DUMP .* w=${SZ%x*} h=${SZ#*x} .*nonblack_pct=[1-9]" "$OUT/dump-$SZ.txt" || die "--dump $SZ 无有效像素统计"
  grep -qE "amber_px=[1-9]" "$OUT/dump-$SZ.txt" || die "--dump $SZ 无 amber 像素"
done
ok "无头自检通过（2560x1600 与 1024x768 均输出非黑/amber 像素）"

# 8. 证据清单
sha256sum "$OUT/aos-desktop" "$OUT/file.txt" "$OUT/ldd.txt" "$OUT/smoke-2560x1600.ppm" "$OUT/smoke-1024x768.ppm" > "$OUT/SHA256SUMS"
cat "$OUT/SHA256SUMS"
ok "证据清单已生成 $OUT/SHA256SUMS；产物 $OUT/aos-desktop"
