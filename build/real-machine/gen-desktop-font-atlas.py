#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""生成 aos-desktop 的内嵌字形图集（assets/atlas.bin，包 H1 起为 v2 格式；包 H15 起为 v3 字形集）。

字体来源与许可
--------------
* ASCII 95 字形：构建机 `/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf`
  （Debian/Ubuntu 的 fonts-dejavu-core 包）。DejaVu Fonts License（Bitstream Vera 许可 + Arev 许可）。
* CJK 7445 字形：构建机 `/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc` 的
  **Noto Sans CJK SC** 面（`index=2`；Debian/Ubuntu 包 `fonts-noto-cjk`，
  `sudo apt-get install -y fonts-noto-cjk`）。SIL Open Font License 1.1（OFL-1.1）。
  许可全文与说明见 `compositor/crates/aos-desktop/assets/atlas-LICENSE.txt`。
* 本脚本只把字形栅格化为 alpha 位图并内嵌进 aos-desktop 二进制，不修改字体文件、
  不随 rootfs 分发 TTF/TTC。运行期 aos-desktop 不读任何系统字体文件、不引入字体引擎。

字形集
------
* ASCII 32..=126（95 个），4 档字号：14 / 18 / 26 / 40 px，**8bpp** alpha（保持 v1 质量）。
* CJK 7445 个：GB2312 符号区（0xA1A1..0xA9FE 有效码位，682 个）+ 一级汉字
  （0xB0A1..0xD7F9 有效码位，3755 个）+ 二级汉字（0xD8A1..0xF7FE 有效码位，3008 个），
  去重并按 Unicode 码点升序 = 7,445（包 H15 起覆盖二级汉字，如「渲」「染」）；2 档字号 18 / 26 px，
  **4bpp** alpha（每像素 4 bit，值 v∈0..15 映射到 v*17）。
  两档 CJK 各自作为独立的 face（bpp=4，px=18/26），与同 px 的 ASCII face 共用档位：
  Rust 侧 `face_index_of_px(px)` 仍返回同 px 的 ASCII face，`glyph(face, ch)` 在该 face
  未命中时回退到同 px 的其它 face（CJK）。这样 ≤4.6 MB（预计 ~4.1 MB）且 ASCII 保持 8bpp。

界面按屏幕高度选档（views.rs::pick_faces）：
    h >= 1400（2560×1600 真机 14 寸 OLED ≈2x 缩放）→ label 18 / body 26 / hero 40
    h <  1400（1024×768 等）                         → label 14 / body 18 / hero 26
中文正文在 18/26 档有真实字形；14/40 档无 CJK 字形时绘制空心方框 tofu。

二进制格式 v2（小端；Rust 侧 src/font.rs 解析）
-----------------------------------------------
  magic[8]      = b"AOSFNT02"
  u32           n_faces
  for each face:
    u32 px, u32 bpp, i32 ascent, i32 descent, i32 line_height, u32 first_cp, u32 glyph_count
    for each glyph (按 cp 升序):
      u32 cp, i32 w, i32 h, i32 advance, i32 bearing_x, i32 bearing_y, u32 offset, u32 length
  u32           blob_len
  u8[blob_len]  alpha 位图：
                  bpp=8 → 每字形 w*h 字节（0=透明 255=不透明）
                  bpp=4 → 每字形 ceil(w*h/2) 字节（高 4 bit 在前；像素值 v∈0..15 → v*17）

可重放：
  sudo apt-get install -y fonts-noto-cjk
  python3 build/real-machine/gen-desktop-font-atlas.py \
      [--font PATH] [--cjk-font PATH] [--cjk-index 2] [--out PATH]
依赖：Pillow（构建机已装 12.3.0）。
"""
import argparse
import hashlib
import os
import struct
import sys

MAGIC = b"AOSFNT02"
SIZES_ASCII = [14, 18, 26, 40]
SIZES_CJK = [18, 26]
FIRST_CP = 32
LAST_CP = 126
DEFAULT_FONT = "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"
DEFAULT_CJK_FONT = "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"
DEFAULT_CJK_INDEX = 2  # Noto Sans CJK SC
DEFAULT_OUT = os.path.join(
    os.path.dirname(os.path.abspath(__file__)),
    "..", "..", "compositor", "crates", "aos-desktop", "assets", "atlas.bin",
)


def gb2312_codepoints():
    """GB2312 符号区（0xA1A1..0xA9FE）+ 一级汉字（0xB0A1..0xD7F9）+ 二级汉字（0xD8A1..0xF7FE）
    有效码位去重、升序（682 + 3755 + 3008 = 7445）。"""
    cps = set()
    for lead in list(range(0xA1, 0xAA)) + list(range(0xB0, 0xF8)):
        for trail in range(0xA1, 0xFF):
            try:
                ch = bytes([lead, trail]).decode("gb2312")
            except UnicodeDecodeError:
                continue
            for c in ch:
                cp = ord(c)
                if FIRST_CP <= cp <= LAST_CP:
                    continue
                cps.add(cp)
    return sorted(cps)


def pack_4bpp(alpha_bytes: bytes) -> bytes:
    """8-bit alpha → 4-bit（v = round(a*15/255)），高 4 bit 在前，奇数末像素低 4 bit 补 0。"""
    out = bytearray()
    n = len(alpha_bytes)
    for i in range(0, n, 2):
        hi = (alpha_bytes[i] * 15 + 127) // 255
        lo = (alpha_bytes[i + 1] * 15 + 127) // 255 if i + 1 < n else 0
        out.append((hi << 4) | lo)
    return bytes(out)


def build(font_path: str, cjk_font_path: str, cjk_index: int, out_path: str) -> None:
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
    if not os.path.isfile(cjk_font_path):
        sys.stderr.write(
            f"缺 CJK 字体文件: {cjk_font_path}（先 `sudo apt-get install -y fonts-noto-cjk`）\n"
        )
        raise SystemExit(2)

    blob = bytearray()
    faces = []  # (px, bpp, ascent, descent, line_height, first_cp, glyphs)

    def raster_ch(ch, font, px, line_height):
        advance = int(round(font.getlength(ch)))
        if ch == " ":
            return (0, 0, advance, 0, 0, b"")
        x0, y0, x1, y1 = font.getbbox(ch)
        w = max(0, int(x1 - x0))
        h = max(0, int(y1 - y0))
        if w == 0 or h == 0:
            return (0, 0, advance, int(x0), int(y0), b"")
        img = Image.new("L", (w, h), 0)
        draw = ImageDraw.Draw(img)
        draw.text((-x0, -y0), ch, font=font, fill=255)
        by = int(y0)
        # 行盒约束：字形底部不出 line_height（CJK 字形比 ASCII line_height 略高）
        if by + h > line_height:
            by = line_height - h
        if by < 0:
            by = 0
        return (w, h, advance, int(x0), by, img.tobytes())

    # 1) ASCII 四档（bpp=8）
    ascii_faces = {}
    for px in SIZES_ASCII:
        font = ImageFont.truetype(font_path, px)
        ascent, descent = font.getmetrics()
        line_height = int(ascent + descent)
        glyphs = []
        for cp in range(FIRST_CP, LAST_CP + 1):
            ch = chr(cp)
            w, h, advance, bx, by, data = raster_ch(ch, font, px, line_height)
            if w > 0 and h > 0:
                off = len(blob)
                blob.extend(data)
                glyphs.append((cp, w, h, advance, bx, by, off, len(data)))
            else:
                glyphs.append((cp, 0, 0, advance, bx, by, 0, 0))
        ascii_faces[px] = (px, 8, ascent, descent, line_height, FIRST_CP, glyphs)

    # 2) CJK 两档（bpp=4）：GB2312 符号区 + 一级汉字，码点升序
    cjk_cps = gb2312_codepoints()
    cjk_faces = {}
    for px in SIZES_CJK:
        font = ImageFont.truetype(cjk_font_path, px, index=cjk_index)
        line_height = ascii_faces[px][4]
        glyphs = []
        for cp in cjk_cps:
            ch = chr(cp)
            w, h, advance, bx, by, data = raster_ch(ch, font, px, line_height)
            if w > 0 and h > 0:
                packed = pack_4bpp(data)
                off = len(blob)
                blob.extend(packed)
                glyphs.append((cp, w, h, advance, bx, by, off, len(packed)))
            else:
                glyphs.append((cp, 0, 0, advance, bx, by, 0, 0))
        cjk_faces[px] = (px, 4, ascii_faces[px][2], ascii_faces[px][3], line_height,
                         glyphs[0][0], glyphs)

    # face 顺序：px 升序；同 px 时 ASCII face 在前（face_index_of_px 仍命中 ASCII 档）
    for px in SIZES_ASCII:
        faces.append(ascii_faces[px])
        if px in cjk_faces:
            faces.append(cjk_faces[px])

    out = bytearray()
    out.extend(MAGIC)
    out.extend(struct.pack("<I", len(faces)))
    for px, bpp, ascent, descent, line_height, first_cp, glyphs in faces:
        # px(I) bpp(I) ascent(i) descent(i) line_height(i) first_cp(I) glyph_count(I)
        out.extend(struct.pack("<IIiiiII", px, bpp, ascent, descent, line_height,
                               first_cp, len(glyphs)))
        last_cp = -1
        for cp, w, h, advance, bx, by, off, ln in glyphs:
            if cp <= last_cp:
                raise SystemExit(f"glyphs 未按 cp 升序: {cp} <= {last_cp}")
            last_cp = cp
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
    face_desc = ",".join(f"{f[0]}px/{f[1]}bpp/{len(f[6])}g" for f in faces)
    print(f"ATLAS_OK out={out_path} bytes={len(out)} sha256={sha} "
          f"faces=[{face_desc}] cjk_cps={len(cjk_cps)}")


def main() -> None:
    ap = argparse.ArgumentParser(
        description="生成 aos-desktop 字形图集 v3（DejaVuSansMono ASCII + Noto Sans CJK SC → atlas.bin）"
    )
    ap.add_argument("--font", default=DEFAULT_FONT, help=f"ASCII TTF 路径（默认 {DEFAULT_FONT}）")
    ap.add_argument("--cjk-font", default=DEFAULT_CJK_FONT,
                    help=f"CJK TTC 路径（默认 {DEFAULT_CJK_FONT}）")
    ap.add_argument("--cjk-index", type=int, default=DEFAULT_CJK_INDEX,
                    help="CJK TTC 内的 face index（SC=2）")
    ap.add_argument("--out", default=DEFAULT_OUT, help="输出 atlas.bin 路径")
    args = ap.parse_args()
    build(args.font, args.cjk_font, args.cjk_index, args.out)


if __name__ == "__main__":
    main()
