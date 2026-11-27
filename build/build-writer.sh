#!/bin/bash
# 交叉编译 Windows 免 U 盘安装向导：build/output/writer/aos-install.exe
#
# 在 Linux 构建机上用 rust + mingw 交叉编译（x86_64-pc-windows-gnu）。
# 用法：
#   ./build/build-writer.sh
#   IMAGE=quay.io/fedora/fedora:44 ./build/build-writer.sh

set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
OUT=${OUT:-$ROOT/build/output/writer}
WORK=${WORK:-/var/tmp/aos-writer}
IMAGE=${IMAGE:-quay.io/fedora/fedora:44}
ENGINE=${ENGINE:-podman}

mkdir -p "$OUT" "$WORK/cargo"

"$ENGINE" run --rm \
  -v "$ROOT/installer/writer:/src:z" -v "$OUT:/out:z" -v "$WORK/cargo:/tmp/cargo:z" \
  -w /src "$IMAGE" bash -c '
    set -e
    dnf -y install cargo rust mingw64-gcc rust-std-static-x86_64-pc-windows-gnu >/dev/null 2>&1 \
      || dnf -y --disablerepo='*updates*' install cargo rust mingw64-gcc rust-std-static-x86_64-pc-windows-gnu >/dev/null
    export CARGO_HOME=/tmp/cargo
    cargo build --release --target x86_64-pc-windows-gnu --target-dir /tmp/ct
    cp /tmp/ct/x86_64-pc-windows-gnu/release/aos-install.exe /out/
  '

ls -lh "$OUT"
( cd "$OUT" && sha256sum aos-install.exe > aos-install.exe.sha256 && cat aos-install.exe.sha256 )
