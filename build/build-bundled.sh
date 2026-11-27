#!/bin/bash
# 生成自带 ISO 的 Windows 安装包：build/output/writer/aos-install-full.exe
#
# 先把 ISO 追加到 EXE 末尾，再写 24 字节尾部（AOSISO01 + 偏移 + 长度）。
# 运行时向导会把镜像释放到被压缩卷的 aos-iso-cache，跳过下载。
#
# 用法：sudo ./build/build-bundled.sh

set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
OUT=${OUT:-$ROOT/build/output/writer}
ISO=${ISO:-$ROOT/build/output/installer/aos-1.1.iso}
EXE=$OUT/aos-install.exe
FULL=$OUT/aos-install-full.exe

[[ -f $ISO ]] || { echo "缺少 ISO：$ISO" >&2; exit 1; }

# ISO 变了就必须同步写盘器内置的镜像校验常量，否则打包后运行时会报
# 「安装包内镜像大小异常」。
size=$(stat -c%s "$ISO")
sha=$(sha256sum "$ISO" | awk '{print $1}')
sed -i -E "s|^pub const ISO_SIZE: u64 = .*|pub const ISO_SIZE: u64 = ${size};|" "$ROOT/installer/writer/src/download.rs"
sed -i -E "s|^pub const ISO_SHA: &str = \".*\";|pub const ISO_SHA: \&str = \"${sha}\";|" "$ROOT/installer/writer/src/download.rs"

bash "$ROOT/build/build-writer.sh"

off=$(stat -c%s "$EXE")

{
  cat "$EXE"
  cat "$ISO"
  python3 -c 'import sys,struct; sys.stdout.buffer.write(b"AOSISO01"+struct.pack("<QQ", int(sys.argv[1]), int(sys.argv[2])))' "$off" "$size"
} > "$FULL"

echo "镜像偏移=$off 镜像大小=$size"
ls -lh "$FULL"
( cd "$OUT" && sha256sum aos-install-full.exe > aos-install-full.exe.sha256 && cat aos-install-full.exe.sha256 )
