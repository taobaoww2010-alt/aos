#!/usr/bin/env python3
"""把 Natural Earth 1:110m land (GeoJSON) 栅格化成静态陆地掩膜，生成 Rust 常量源文件。

数据源：Natural Earth 1:110m land（公有领域），仅示意性陆地轮廓，不表示国界、不标注任何国家/地名。
用法（在仓库根执行，或任意目录用 --out 指定输出）：
    python3 build/real-machine/gen-world-mask.py \
        --in /tmp/ne_110m_land.geojson \
        --out compositor/crates/aos-desktop/src/world_data.rs

栅格：等距圆柱（equirectangular）360×142，经度 -180..180（向西→东），纬度 +84..-58（北→南）；
每格取格心经纬度做偶奇（even-odd）点在多边形内判定（多边形含孔洞时扣除孔洞）。
输出：RLE（游程长度, 0/1 陆地） + 游程起始前缀和数组（二分查找 O(log n)），并打印统计与探针自检。
"""
import argparse
import json
import sys

MASK_W = 720
MASK_H = 284
LAT_TOP = 84.0
LAT_BOTTOM = -58.0

# 探针：(名称, 经度, 纬度, 期望是否陆地)
PROBES = [
    ("Beijing", 116.4, 39.9, True),
    ("London", -0.13, 51.51, True),
    ("New York", -74.01, 40.71, True),
    ("Sydney", 151.21, -33.87, True),
    ("Taiwan (central)", 120.98, 23.7, True),
    ("Hainan", 109.8, 19.2, True),
    ("Pacific (mid)", -150.0, 0.0, False),
    ("Atlantic (mid)", -30.0, 25.0, False),
]


def _in_ring(x, y, ring):
    inside = False
    n = len(ring)
    j = n - 1
    for i in range(n):
        xi, yi = ring[i][0], ring[i][1]
        xj, yj = ring[j][0], ring[j][1]
        if (yi > y) != (yj > y) and x < (xj - xi) * (y - yi) / (yj - yi) + xi:
            inside = not inside
        j = i
    return inside


def _load_polys(path):
    g = json.load(open(path, encoding="utf-8"))
    polys = []
    for f in g["features"]:
        gm = f["geometry"]
        if gm["type"] == "Polygon":
            polys.append(gm["coordinates"])
        elif gm["type"] == "MultiPolygon":
            polys.extend(gm["coordinates"])
        else:
            raise SystemExit(f"unsupported geometry type: {gm['type']}")
    return polys


def _bbox(poly):
    xs = [pt[0] for pt in poly[0]]
    ys = [pt[1] for pt in poly[0]]
    return (min(xs), min(ys), max(xs), max(ys))


def _prepare(polys):
    # 每个多边形附带外环 bbox，栅格化时先做 bbox 预筛（只对 bbox 命中的点做点在多边形内判定）
    return [(_bbox(poly), poly) for poly in polys]


def _land(prepared, lon, lat):
    for (x0, y0, x1, y1), poly in prepared:
        if lon < x0 or lon > x1 or lat < y0 or lat > y1:
            continue
        if _in_ring(lon, lat, poly[0]) and not any(_in_ring(lon, lat, h) for h in poly[1:]):
            return True
    return False


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--in", dest="inp", default="/tmp/ne_110m_land.geojson")
    ap.add_argument(
        "--out",
        default="compositor/crates/aos-desktop/src/world_data.rs",
    )
    args = ap.parse_args()

    polys = _prepare(_load_polys(args.inp))

    runs = []  # [(len, val)]
    cur = 0
    land = 0
    for r in range(MASK_H):
        lat = LAT_TOP - (r + 0.5) * (LAT_TOP - LAT_BOTTOM) / MASK_H
        for c in range(MASK_W):
            lon = -180.0 + (c + 0.5) * 360.0 / MASK_W
            v = 1 if _land(polys, lon, lat) else 0
            land += v
            if runs and runs[-1][1] == v:
                runs[-1][0] += 1
            else:
                runs.append([1, v])
    # 合并尾部/头部的 0 游程不必要（线性序列即可）
    total = MASK_W * MASK_H
    assert sum(n for n, _ in runs) == total

    # 探针自检（按格心规则允许与精确点略有差异：只在明显陆地/海洋处断言）
    def cell_val(lon, lat):
        c = int((lon + 180.0) / 360.0 * MASK_W)
        r = int((LAT_TOP - lat) / (LAT_TOP - LAT_BOTTOM) * MASK_H)
        idx = r * MASK_W + c
        acc = 0
        for n, v in runs:
            acc += n
            if idx < acc:
                return v
        return 0

    for name, lon, lat, want in PROBES:
        got = bool(cell_val(lon, lat))
        print(f"PROBE {name:18s} lon={lon:7.2f} lat={lat:6.2f} -> {'land' if got else 'water'} expect={'land' if want else 'water'} {'OK' if got == want else 'MISMATCH'}")
        if got != want:
            raise SystemExit(f"probe mismatch: {name}")

    starts = []
    acc = 0
    for n, _ in runs:
        starts.append(acc)
        acc += n
    assert len(runs) <= 65535 and max(n for n, _ in runs) <= 65535

    lines = []
    lines.append("//! 世界陆地掩膜数据（自动生成，请勿手改）：`build/real-machine/gen-world-mask.py`")
    lines.append("//!")
    lines.append("//! 数据源：Natural Earth 1:110m land（公有领域），仅示意性陆地轮廓，不表示国界。")
    lines.append("//! 栅格：等距圆柱 720×284（0.5°；经度 -180..180，纬度 +84..-58），1=陆地 0=海洋；")
    lines.append("//! RLE = (游程长度, 值)，RUN_START = 每条游程在栅格中的起始下标（升序，供二分查找）。")
    lines.append("")
    lines.append(f"pub const MASK_W: usize = {MASK_W};")
    lines.append(f"pub const MASK_H: usize = {MASK_H};")
    lines.append(f"pub const LAT_TOP: f32 = {LAT_TOP};")
    lines.append(f"pub const LAT_BOTTOM: f32 = {LAT_BOTTOM};")
    lines.append("")
    lines.append("#[allow(dead_code)]")
    lines.append(f"pub const RUN_COUNT: usize = {len(runs)};")
    lines.append("")
    # RLE: 游程长度用 u16，值用 u8
    lines.append("#[rustfmt::skip]")
    lines.append(f"pub const RLE: &[(u16, u8)] = &[")
    for i in range(0, len(runs), 10):
        chunk = ", ".join(f"({n}, {v})" for n, v in runs[i : i + 10])
        lines.append(f"    {chunk},")
    lines.append("];")
    lines.append("")
    lines.append("#[rustfmt::skip]")
    lines.append("pub const RUN_START: &[u32] = &[")
    for i in range(0, len(starts), 16):
        chunk = ", ".join(str(s) for s in starts[i : i + 16])
        lines.append(f"    {chunk},")
    lines.append("];")
    lines.append("")
    lines.append("/// 栅格单元 (cx, cy) 是否为陆地：cx∈[0,MASK_W) 西→东，cy∈[0,MASK_H) 北→南。")
    lines.append("#[inline]")
    lines.append("pub fn land_cell(cx: usize, cy: usize) -> bool {")
    lines.append("    if cx >= MASK_W || cy >= MASK_H {")
    lines.append("        return false;")
    lines.append("    }")
    lines.append("    let idx = (cy * MASK_W + cx) as u32;")
    lines.append("    let i = RUN_START.partition_point(|&s| s <= idx);")
    lines.append("    if i == 0 {")
    lines.append("        return false;")
    lines.append("    }")
    lines.append("    RLE[i - 1].1 == 1")
    lines.append("}")
    lines.append("")
    lines.append("/// 经纬度（度）是否落在陆地栅格内（越界视为海洋）。")
    lines.append("#[inline]")
    lines.append("pub fn is_land(lon: f32, lat: f32) -> bool {")
    lines.append("    if lat > LAT_TOP || lat < LAT_BOTTOM {")
    lines.append("        return false;")
    lines.append("    }")
    lines.append("    let cx = (((lon + 180.0) / 360.0) * MASK_W as f32).floor();")
    lines.append("    let cy = (((LAT_TOP - lat) / (LAT_TOP - LAT_BOTTOM)) * MASK_H as f32).floor();")
    lines.append("    if cx < 0.0 || cy < 0.0 {")
    lines.append("        return false;")
    lines.append("    }")
    lines.append("    land_cell(cx as usize, cy as usize)")
    lines.append("}")
    lines.append("")

    with open(args.out, "w", encoding="utf-8") as f:
        f.write("\n".join(lines))

    print(f"WROTE {args.out} mask={MASK_W}x{MASK_H} land={land}/{total} ({100.0*land/total:.1f}%) runs={len(runs)}")
    print(f"RLE_SOURCE_SIZE {len(open(args.out, encoding='utf-8').read())} bytes")


if __name__ == "__main__":
    sys.exit(main())
