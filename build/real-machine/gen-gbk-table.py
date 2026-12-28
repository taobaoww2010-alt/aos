#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""生成 aos-net 的 GB2312/GBK → Unicode 码表头文件（包 H15：网页 GBK 转码）。

输出：build/agent-core/aos-gbk-table.h
    static const unsigned short gb2312_ucs[87 * 94];
    gb2312_ucs[(lead - 0xA1) * 94 + (trail - 0xA1)] = ord(ch)  （lead 0xA1..0xF7 × trail 0xA1..0xFE）
    未用/不可解码码位为 0。

覆盖：符号区 682 + 一级汉字 3755 + 二级汉字 3008 = 7445 个非零项（脚本自检并打印计数）。
GBK 扩展区（如 镕 0xE8 0x9A 等 GB2312 之外的 GBK 双字节）不在表内，
aos-net 运行期对这些码位输出 U+FFFD 并计入 bad。

可重放：
  python3 build/real-machine/gen-gbk-table.py [--out PATH]
只依赖 Python 标准库的 `gb2312` 编解码器（脚本自检 7445 项）。
"""
import argparse
import hashlib
import os
import sys

LEAD_MIN, LEAD_MAX = 0xA1, 0xF7   # 87 行
TRAIL_MIN, TRAIL_MAX = 0xA1, 0xFE  # 94 列
DEFAULT_OUT = os.path.join(
    os.path.dirname(os.path.abspath(__file__)),
    "..", "agent-core", "aos-gbk-table.h",
)

HEADER = """\
/*
 * aos-gbk-table.h — GB2312/GBK → Unicode 码表（包 H15）
 *
 * 由 build/real-machine/gen-gbk-table.py 生成，请勿手改。
 *   gb2312_ucs[(lead - 0xA1) * 94 + (trail - 0xA1)] = Unicode 码点（未用为 0）
 *   lead 0xA1..0xF7（87）× trail 0xA1..0xFE（94）
 * 覆盖 GB2312 符号区 682 + 一级汉字 3755 + 二级汉字 3008 = 7445 个非零项。
 * GBK 扩展区（GB2312 之外的双字节）不在表内 → aos-net 输出 U+FFFD。
 */
#ifndef AOS_GBK_TABLE_H
#define AOS_GBK_TABLE_H

#define GB2312_LEAD_MIN  0xA1
#define GB2312_LEAD_MAX  0xF7
#define GB2312_TRAIL_MIN 0xA1
#define GB2312_TRAIL_MAX 0xFE
#define GB2312_LEADS     87
#define GB2312_TRAILS    94

static const unsigned short gb2312_ucs[GB2312_LEADS * GB2312_TRAILS] = {
"""


def build_table():
    """返回 (87*94 的码点列表, 非零项个数)。"""
    table = []
    for lead in range(LEAD_MIN, LEAD_MAX + 1):
        for trail in range(TRAIL_MIN, TRAIL_MAX + 1):
            try:
                ch = bytes([lead, trail]).decode("gb2312")
            except UnicodeDecodeError:
                ch = ""
            if len(ch) == 1:
                table.append(ord(ch))
            else:
                table.append(0)
    return table, sum(1 for v in table if v)


def render(table):
    out = [HEADER]
    for lead in range(LEAD_MIN, LEAD_MAX + 1):
        row = table[(lead - LEAD_MIN) * 94:(lead - LEAD_MIN + 1) * 94]
        body = ", ".join("0x%04X" % v for v in row)
        out.append("    /* lead 0x%02X */ %s,\n" % (lead, body))
    out.append("};\n\n#endif /* AOS_GBK_TABLE_H */\n")
    return "".join(out)


def main():
    ap = argparse.ArgumentParser(description="生成 aos-gbk-table.h（GB2312 → Unicode 码表）")
    ap.add_argument("--out", default=DEFAULT_OUT, help=f"输出路径（默认 {DEFAULT_OUT}）")
    args = ap.parse_args()
    table, nonzero = build_table()
    if nonzero != 7445:
        sys.stderr.write("GBK_TABLE_FAIL: 非零项 %d != 7445\n" % nonzero)
        return 1
    text = render(table)
    out_path = os.path.abspath(args.out)
    os.makedirs(os.path.dirname(out_path), exist_ok=True)
    tmp = out_path + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        f.write(text)
    os.replace(tmp, out_path)
    sha = hashlib.sha256(text.encode("utf-8")).hexdigest()
    print("GBK_TABLE_OK out=%s entries=%d nonzero=%d bytes=%d sha256=%s" % (
        out_path, len(table), nonzero, len(text.encode("utf-8")), sha))
    return 0


if __name__ == "__main__":
    sys.exit(main())
