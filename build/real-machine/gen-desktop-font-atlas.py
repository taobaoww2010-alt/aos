#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""生成 aos-desktop 的内嵌字形图集（assets/atlas.bin）。

字体来源与许可
--------------
* 字体文件：构建机 `/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf`（Debian/Ubuntu 的 fonts-dejavu-core 包）。
* DejaVu Fonts 派生自 Bitstream Vera Fonts，采用 **DejaVu Fonts License**（Bitstream Vera 许可 + Arev 许可，
  自由/开源，允许使用、复制、合并、发布、分发与销售；保留字体名称条款仅限制修改版沿用 "DejaVu" 名称）。
  本脚本只把字形栅格化为 8-bit alpha 位图并内嵌进 aos-desktop 二进制，不修改字体文件、不随 rootfs 分发 TTF。
* 运行期 aos-desktop 不读任何系统字体文件、不引入字体引擎（严格链 rootfs 无需新增字体依赖）。

图集用途
--------
* 仅 ASCII 32..=126（95 个字形），4 档字号：14 / 18 / 26 / 40 px。
  界面按屏幕高度选档（views.rs::pick_faces）：
    h >= 1400（2560×1600 真机 14 寸 OLED ≈2x 缩放）→ label 18 / body 26 / hero 40
    h <  1400（1024×768 等）                         → label 14 / body 18 / hero 26
* 界面文案为英文大写 ASCII；中文回执在显示层按 TUI 的 ascii_reply 同口径折叠为 `.`（诚实边界，无 CJK 字形）。

二进制格式（小端；Rust 侧 src/font.rs 解析）
-------------------------------------------
  magic[8]      = b"AOSFNT01"
  u32           n_faces
  for each face:
    u32 px, i32 ascent, i32 descent, i32 line_height, u32 first_cp, u32 glyph_count
    for each glyph (first_cp .. first_cp+glyph_count-1):
      u32 cp, i32 w, i32 h, i32 advance, i32 bearing_x, i32 bearing_y, u32 offset, u32 length
  u32           blob_len
  u8[blob_len]  alpha 位图（每字形按行优先，w*h 字节，0=透明 255=不透明）

可重放：`python3 build/real-machine/gen-desktop-font-atlas.py [--font PATH] [--out PATH]`
依赖：Pillow（`pip3 install --user pillow` 或 venv），构建机网络可用。
"""
import argparse
import hashlib
import os
import struct
import sys

MAGIC = b"AOSFNT01"
SIZES = [14, 18, 26, 40]
FIRST_CP = 32
LAST_CP = 126
DEFAULT_FONT = "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"
DEFAULT_OUT = os.path.join(
    os.path.dirname(os.path.abspath(__file__)),
    "..", "..", "compositor", "crates", "aos-desktop", "assets", "atlas.bin",
)


def build(font_path: str, out_path: str) -> None:
    try:
        from PIL import Image, ImageDraw, ImageFont
    except ImportError:
        sys.stderr.write(
            "缺少 Pillow：请先 `pip3 install --user pillow`（或 venv 内安装）\n"
        )
        raise SystemExit(2)
    if not os.path.isfile(font_path):
        sys.stderr.write(f"缺字体文件: {font_path}\n")
        raise SystemExit(2)

    blob = bytearray()
    faces = []
    for px in SIZES:
        font = ImageFont.truetype(font_path, px)
        ascent, descent = font.getmetrics()
        line_height = int(ascent + descent)
        glyphs = []
        for cp in range(FIRST_CP, LAST_CP + 1):
            ch = chr(cp)
            advance = int(round(font.getlength(ch)))
            if ch == " ":
                glyphs.append((cp, 0, 0, advance, 0, 0, 0, 0))
                continue
            # 默认 anchor "la"：x0/y0 相对 (0, ascender-top)
            x0, y0, x1, y1 = font.getbbox(ch)
            w = max(0, int(x1 - x0))
            h = max(0, int(y1 - y0))
            if w == 0 or h == 0:
                glyphs.append((cp, 0, 0, advance, int(x0), int(y0), 0, 0))
                continue
            img = Image.new("L", (w, h), 0)
            draw = ImageDraw.Draw(img)
            draw.text((-x0, -y0), ch, font=font, fill=255)
            data = img.tobytes()
            off = len(blob)
            blob.extend(data)
            glyphs.append((cp, w, h, advance, int(x0), int(y0), off, len(data)))
        faces.append((px, ascent, descent, line_height, glyphs))

    out = bytearray()
    out.extend(MAGIC)
    out.extend(struct.pack("<I", len(faces)))
    for px, ascent, descent, line_height, glyphs in faces:
        # px(I) ascent(i) descent(i) line_height(i) first_cp(I) glyph_count(I)
        out.extend(struct.pack("<IiiiII", px, ascent, descent, line_height, FIRST_CP, len(glyphs)))
        for cp, w, h, advance, bx, by, off, ln in glyphs:
            # cp(I) w(i) h(i) advance(i) bearing_x(i) bearing_y(i) offset(I) length(I)
            out.extend(struct.pack("<IiiiiiII", cp, w, h, advance, bx, by, off, ln))
    out.extend(struct.pack("<I", len(blob)))
    out.extend(blob)

    out_path = os.path.abspath(out_path)
    os.makedirs(os.path.dirname(out_path), exist_ok=True)
    tmp = out_path + ".tmp"
    with open(tmp, "wb") as f:
        f.write(out)
    os.replace(tmp, out_path)
    sha = hashlib.sha256(out).hexdigest()
    print(f"ATLAS_OK out={out_path} bytes={len(out)} sha256={sha} faces={[f[0] for f in faces]} glyphs={len(faces[0][4])}")


def main() -> None:
    ap = argparse.ArgumentParser(description="生成 aos-desktop 字形图集（DejaVuSansMono → atlas.bin）")
    ap.add_argument("--font", default=DEFAULT_FONT, help=f"TTF 字体路径（默认 {DEFAULT_FONT}）")
    ap.add_argument("--out", default=DEFAULT_OUT, help="输出 atlas.bin 路径")
    args = ap.parse_args()
    build(args.font, args.out)


if __name__ == "__main__":
    main()
