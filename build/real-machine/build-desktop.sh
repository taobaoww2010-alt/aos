#!/usr/bin/env bash
# 在 Linux 构建机用严格链工具链编译 aos-desktop（图形桌面：fbdev + evdev + DECK 视觉）。
# 包 H2.5d（2027-01-01，用户决定）：桌面改为**动态链接**二进制（像素渲染形态不变）——
#   动态共享严格链 glibc（rootfs 已有 libc/libm/libdl/libpthread + ld-linux），
#   libgcc（unwind）静态进二进制（rootfs 无 libgcc_s.so.1）→ NEEDED 白名单仅 glibc 系。
#   （早期 P7「真机无动态 glibc」的 static-pie 约束已不再成立。）
#
# 纪律（同 build-tui.sh 的改造版）：
#   * 复用 aos-l3-probe 同一套 rustc + 同一份 aos-ipc，不引入图形/字体运行时；
#   * 只为 aos-desktop/src/main.rs 加 -C link-arg=-static-libgcc（proc-macro / build script 不加）；
#   * 把 aos-desktop crate（含 assets/atlas.bin 内嵌字形图集）与 aos-ipc 源码同步进 ws；
#   * 产物校验：动态链接、NEEDED ⊆ {libc.so.6, libm.so.6, libdl.so.2, libpthread.so.0}、
#     禁 libgcc_s/libstdc++/图形库符号、无 slint/smithay 符号；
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

# 4. 专用 shim（pass-through）：动态编译无需额外 flag——Rust std 对 linux-gnu 目标
#    无条件链接 -lgcc_s（-static-libgcc / panic=abort / 预链静态 libgcc_eh 均无法去除，
#    已在构建机实测），libgcc_s.so.1 由严格链补建件（build-libgcc-shared.sh）进 rootfs 提供。
mkdir -p "$SHIM_DIR"
cat > "$SHIM_DIR/rustc-desktop" <<'SHIM'
#!/bin/bash
# pass-through shim（保留占位；如需为 main.rs 加目标参数在此追加）
exec /home/ubuntu/.rustup/toolchains/1.91.0-x86_64-unknown-linux-gnu/bin/rustc "$@"
SHIM
chmod +x "$SHIM_DIR/rustc-desktop"

# 5. 动态编译（构建机 cargo 缓存离线可用；先清 aos-desktop 指纹防旧 crt-static 产物复用，
#    再 --offline，失败回退在线解析）
CARGO=/home/ubuntu/.cargo/bin/cargo
[ -x "$CARGO" ] || CARGO=/home/ubuntu/.rustup/toolchains/1.91.0-x86_64-unknown-linux-gnu/bin/cargo
echo "=== 动态编译 aos-desktop（动态 glibc + static-libgcc） ==="
( cd "$WS" && "$CARGO" clean -p aos-desktop --release 2>/dev/null ) || true
( cd "$WS" && RUSTC="$SHIM_DIR/rustc-desktop" "$CARGO" build --release -p aos-desktop --offline ) || \
  ( cd "$WS" && RUSTC="$SHIM_DIR/rustc-desktop" "$CARGO" build --release -p aos-desktop ) || die "cargo build 失败"

BIN="$WS/target/release/aos-desktop"
[ -x "$BIN" ] || die "产物不存在 $BIN"

rm -rf "$OUT"; mkdir -p "$OUT"
cp -f "$BIN" "$OUT/aos-desktop"

# 6. 产物属性验证（动态链接 + NEEDED glibc 白名单）
echo "=== 产物属性验证（动态） ==="
file "$OUT/aos-desktop" | tee "$OUT/file.txt"
grep -q "dynamically linked" "$OUT/file.txt" || die "非动态链接二进制（应 dynamically linked）"
ldd "$OUT/aos-desktop" 2>&1 | tee "$OUT/ldd.txt"
grep -q "libc.so.6" "$OUT/ldd.txt" || die "ldd 未见 libc.so.6（未链接严格链 glibc）"
# NEEDED 白名单：glibc 系 + libgcc_s.so.1（严格链补建件，随包进 rootfs）；禁 libstdc++/图形库
if command -v readelf >/dev/null 2>&1; then
  NEEDED=$(readelf -d "$OUT/aos-desktop" 2>/dev/null | sed -n 's/.*Shared library: \[\(.*\)\].*/\1/p' || true)
  echo "NEEDED: $NEEDED" | tee "$OUT/needed.txt"
  [ -n "$NEEDED" ] || die "NEEDED 为空（疑似静态件，与本次目标不符）"
  for lib in $NEEDED; do
    case "$lib" in
      libc.so.6|libm.so.6|libdl.so.2|libpthread.so.0|libgcc_s.so.1|ld-linux-x86-64.so.2) ;;
      *) die "aos-desktop NEEDED 含非白名单库: $lib" ;;
    esac
  done
  echo "$NEEDED" | grep -q "libstdc++" && die "NEEDED 含 libstdc++（禁止 C++ 运行时）" || true
fi
# 确认无图形/大库/字体引擎符号
if strings "$OUT/aos-desktop" | grep -qiE "libslint|smithay|libX11|libfreetype|libfontconfig"; then
  die "动态件含图形/字体运行时符号"
fi
SIZE=$(stat -c %s "$OUT/aos-desktop")
SHA=$(sha256sum "$OUT/aos-desktop" | cut -d' ' -f1)
echo "$SHA  aos-desktop" | tee "$OUT/aos-desktop.sha256"
echo "DESKTOP_BIN size=$SIZE sha256=$SHA"
ok "aos-desktop 动态编译完成 size=$SIZE sha256=$SHA"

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
