//! G5「NIGHT ATLAS」知识粒子流（极光弧）：从全球知识枢纽飞向莫比斯环上节点的「知识汇入」动态。
//!
//! - 内部常量表 [`HUBS`]：37 个全球知识枢纽（经纬度；城市名只出现在源码注释/测试里，**从不上屏**）。
//!   [`draw_streams`] 开头先在每个枢纽画一颗 2×2（大屏 3×3）的「城市光点」（青白微光 + 1px 白青亮心、
//!   随 `anim_t` 呼吸，k = 0.62 + 0.30·sin），让海岸线上有 city lights，光弧从这些点起飞。
//! - 每条流 = 一串**粒子**（一眼可见的亮彗尾极光弧，仍然全是点/小方块、无连续线段）：
//!   亮头 = 7×7 亮芯 + 四臂（到 9×9 十字）+ 中心 hot→FG 0.90 + 外圈 r=5 halo（大屏同为 7×7 + r=6 halo）；
//!   后方 [`TAIL_BEADS`]（=32）颗沿路径渐小渐隐的尾珠，`tail_k()` 后再 1.6 次幂压缩（近头 1.0 → 中段 ≈0.52
//!   → 尾端 ≈0.076，有效可见尾长 ≈140px）；沿二次 Bézier 弧线飞行，珠间距 ≈ [`BEAD_PX_FRAC`]×短边（1280 档 ≈ 8px、几何尾长 ≈256px；
//!   2560×1600 ≈ 16px、≈ 512px；1024×768 ≈ 7.7px），尺寸梯度：1280 档尾珠 i≤12 3×3、i≤22 2×2、其余 2px/1px；
//!   2560 档 i≤12 4×4、i≤22 3×3、其余 2×2。**没有任何连续线段**（相邻珠中心间距始终 > 5px、块间留空）。
//! - 起点 = 枢纽按 [`world::project_lonlat`] 的屏幕坐标；终点 = 环上某节点随自转 `yaw` 当前的屏幕投影
//!   （`mobius::node_uv(i, n)` + `mobius::project(..., yaw)`，每帧重算）；节点不足（n=0）时取环带参数点。
//! - 颜色：知识类 = 亮青 [`KNOW_COLOR`] (130,225,245)、能力类 = 亮琥珀 [`CAP_COLOR`] (255,160,40)，
//!   由目标节点类型决定；数据为空时为知识类基础流，保证画面仍有动态。
//! - 调度为确定性纯函数（按大洲分层的均匀相位 + `anim_t`，无 SystemTime / rand）：固定 `--rot` + `--t`
//!   输出逐字节可复现；任一时刻每个大洲（美洲/欧洲/非洲/亚洲/大洋洲）都有在飞流，
//!   静帧在飞并发约 20–28 条（五大洲始终都有），上限 [`MAX_INFLIGHT`]=48。
//! - 到达瞬间（`age ∈ [dur, dur+FLASH_SECS)`）由 [`draw_arrivals`] 在目标节点画一圈短促增亮的微光
//!   （半径 (6.0+4.5·fade)·scale、alpha 上限 200），让「知识到达环」的瞬间看得见。

use crate::canvas::Canvas;
use crate::mobius::{self, NodeKind};
use crate::theme::{self, Rgb};
use crate::world;

const TAU: f32 = std::f32::consts::TAU;

/// 同时在飞的流数量上限（常量导出，便于单测）
pub const MAX_INFLIGHT: usize = 48;
/// 头点之外的渐隐尾珠数（每条流共 `TAIL_BEADS + 1` 颗粒子；G5 极光弧 14 → 24 → 32，尾长 ≈ 32×珠间距）
pub const TAIL_BEADS: usize = 32;
/// 相邻粒子沿弧线的像素间距系数（按画布短边缩放：1280×800 ≈ 8.0px（尾长 ≈ 256px）、2560×1600 ≈ 16.0px（≈ 512px）、
/// 1024×768 ≈ 7.7px；仍 > 5px 留空不连线；G5 0.016 → 0.014 → 0.010）
pub const BEAD_PX_FRAC: f32 = 0.010;
/// 到达微光持续时间（秒）
pub const FLASH_SECS: f32 = 0.45;
/// 单条流飞行时长范围（秒，按枢纽 hash 取值）
pub const DUR_MIN: f32 = 2.6;
pub const DUR_MAX: f32 = 3.2;
/// 各大洲发射周期（秒，确定性常量）：美洲 / 欧洲 / 非洲 / 亚洲 / 大洋洲。
/// 同洲枢纽相位在一个周期内均匀错开 → 任一时刻每洲至少 1 条在飞；G5 返工：周期缩短到 4.2–4.8s，
/// 让全图静帧在飞约 22–28 条亮彗尾极光弧（五大洲始终都有）。
pub const REGION_PERIOD: [f32; REGION_COUNT] = [4.2, 4.4, 4.3, 4.6, 4.8];
/// 知识流亮青 / 能力流亮琥珀（亮头再向 FG 提亮）
pub const KNOW_COLOR: Rgb = [130, 225, 245];
pub const CAP_COLOR: Rgb = [255, 160, 40];

/// 地理区域（内部常量，仅用于相位分层，保证任一时刻每个大洲都有在飞的知识流；从不上屏）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
    Americas = 0,
    Europe = 1,
    Africa = 2,
    Asia = 3,
    Oceania = 4,
}

pub const REGION_COUNT: usize = 5;

/// 全球知识枢纽（内部常量，仅取经纬度用于屏幕投影；名称只作注释，不上屏）。
#[derive(Clone, Copy, Debug)]
pub struct Hub {
    pub lon: f32,
    pub lat: f32,
    pub region: Region,
}

/// 37 个全球知识枢纽，按大洲分组：美洲 9 / 欧洲 7 / 非洲 6 / 亚洲 11 / 大洋洲 4。
/// 城市名只用于内部标识（代码评审可读），任何情况下不绘制到画布上。
pub const HUBS: &[Hub] = &[
    // ===== Americas 美洲（9）=====
    Hub { lon: -74.01, lat: 40.71, region: Region::Americas },  // New York 纽约
    Hub { lon: -122.42, lat: 37.77, region: Region::Americas }, // San Francisco 旧金山
    Hub { lon: -122.33, lat: 47.61, region: Region::Americas }, // Seattle 西雅图
    Hub { lon: -118.24, lat: 34.05, region: Region::Americas }, // Los Angeles 洛杉矶
    Hub { lon: -79.38, lat: 43.65, region: Region::Americas },  // Toronto 多伦多
    Hub { lon: -99.13, lat: 19.43, region: Region::Americas },  // Mexico City 墨西哥城
    Hub { lon: -46.63, lat: -23.55, region: Region::Americas }, // Sao Paulo 圣保罗
    Hub { lon: -58.38, lat: -34.60, region: Region::Americas }, // Buenos Aires 布宜诺斯艾利斯
    Hub { lon: -77.04, lat: -12.05, region: Region::Americas }, // Lima 利马
    // ===== Europe 欧洲（7）=====
    Hub { lon: -0.13, lat: 51.51, region: Region::Europe }, // London 伦敦
    Hub { lon: 2.35, lat: 48.86, region: Region::Europe },  // Paris 巴黎
    Hub { lon: 13.40, lat: 52.52, region: Region::Europe }, // Berlin 柏林
    Hub { lon: 4.90, lat: 52.37, region: Region::Europe },  // Amsterdam 阿姆斯特丹
    Hub { lon: 18.07, lat: 59.33, region: Region::Europe }, // Stockholm 斯德哥尔摩
    Hub { lon: 37.62, lat: 55.75, region: Region::Europe }, // Moscow 莫斯科
    Hub { lon: 28.98, lat: 41.01, region: Region::Europe }, // Istanbul 伊斯坦布尔
    // ===== Africa 非洲（6）=====
    Hub { lon: 31.24, lat: 30.04, region: Region::Africa },  // Cairo 开罗
    Hub { lon: 3.38, lat: 6.52, region: Region::Africa },    // Lagos 拉各斯
    Hub { lon: 36.82, lat: -1.29, region: Region::Africa },  // Nairobi 内罗毕
    Hub { lon: 28.05, lat: -26.20, region: Region::Africa }, // Johannesburg 约翰内斯堡
    Hub { lon: -7.59, lat: 33.57, region: Region::Africa },  // Casablanca 卡萨布兰卡
    Hub { lon: 38.76, lat: 9.01, region: Region::Africa },   // Addis Ababa 亚的斯亚贝巴
    // ===== Asia 亚洲（11）=====
    Hub { lon: 116.40, lat: 39.90, region: Region::Asia }, // Beijing 北京
    Hub { lon: 121.47, lat: 31.23, region: Region::Asia }, // Shanghai 上海
    Hub { lon: 114.06, lat: 22.54, region: Region::Asia }, // Shenzhen 深圳
    Hub { lon: 114.17, lat: 22.32, region: Region::Asia }, // Hong Kong, China 香港
    Hub { lon: 104.07, lat: 30.67, region: Region::Asia }, // Chengdu 成都
    Hub { lon: 139.69, lat: 35.69, region: Region::Asia }, // Tokyo 东京
    Hub { lon: 126.98, lat: 37.57, region: Region::Asia }, // Seoul 首尔
    Hub { lon: 103.82, lat: 1.35, region: Region::Asia },  // Singapore 新加坡
    Hub { lon: 106.85, lat: -6.21, region: Region::Asia }, // Jakarta 雅加达
    Hub { lon: 72.88, lat: 19.08, region: Region::Asia },  // Mumbai 孟买
    Hub { lon: 55.27, lat: 25.20, region: Region::Asia },  // Dubai 迪拜
    // ===== Oceania 大洋洲（4）=====
    Hub { lon: 151.21, lat: -33.87, region: Region::Oceania }, // Sydney 悉尼
    Hub { lon: 144.96, lat: -37.81, region: Region::Oceania }, // Melbourne 墨尔本
    Hub { lon: 115.86, lat: -31.95, region: Region::Oceania }, // Perth 珀斯
    Hub { lon: 174.76, lat: -36.85, region: Region::Oceania }, // Auckland 奥克兰
];

/// 第 `j` 个枢纽在本大洲内的序号 `k` 与该大洲枢纽总数 `n`。
fn region_pos(j: usize) -> (usize, usize) {
    let r = HUBS[j].region;
    let mut k = 0usize;
    let mut n = 0usize;
    for (idx, h) in HUBS.iter().enumerate() {
        if h.region == r {
            if idx == j {
                k = n;
            }
            n += 1;
        }
    }
    (k, n)
}

/// 渲染一帧知识流所需的上下文（全部由 views::render 从 `UiState` 与布局派生，无全局状态）。
pub struct Field<'a> {
    pub w: usize,
    pub h: usize,
    pub ring_cx: f32,
    pub ring_cy: f32,
    pub ring_r: f32,
    /// 当前自转 yaw（弧度）：目标节点随它移动，流每帧重算终点
    pub yaw: f32,
    /// 当前节点类型序列（`mobius::node_kinds` 的输出；可为空）
    pub nodes: &'a [NodeKind],
    pub experiences: usize,
    pub skills: usize,
    pub manifest_available: usize,
    /// 动画时间（秒，`--t` / 主循环 elapsed）
    pub anim_t: f64,
    /// 中央面板矩形 (x, y, w, h)：目标节点优先选当前投影不在面板后的节点，让弧线终点可见（w=0 表示无面板）
    pub panel: (i32, i32, i32, i32),
}

#[inline]
fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

#[inline]
fn rnd(seed: u32) -> f32 {
    (hash_u32(seed) & 0x00ff_ffff) as f32 / 0x0100_0000 as f32
}

#[inline]
fn lerp_rgb(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8;
    [f(a[0], b[0]), f(a[1], b[1]), f(a[2], b[2])]
}

#[inline]
fn kind_color(kind: NodeKind) -> Rgb {
    match kind {
        NodeKind::Capability => CAP_COLOR,
        NodeKind::Knowledge => KNOW_COLOR,
    }
}

/// 一次发射（活跃区间 `[0, dur)` 为在飞，`[dur, dur+FLASH_SECS)` 为到达微光）。
struct Emission {
    age: f32,
    dur: f32,
    seed: u32,
}

/// 第 `hub` 个枢纽在 `anim_t` 时刻的当前发射（确定性；周期按大洲常量、时长按枢纽 hash、相位同洲均匀错开）。
fn emission_at(f: &Field, hub: usize) -> Option<Emission> {
    let hj = hub as u32;
    let (k, n) = region_pos(hub);
    let period = REGION_PERIOD[HUBS[hub].region as usize];
    let dur = DUR_MIN + (DUR_MAX - DUR_MIN) * rnd(hj.wrapping_mul(53).wrapping_add(11));
    // 同大洲的 n 个枢纽相位均匀铺满一个周期：任一时刻每个大洲至少 floor(n·dur_min/period) ≥ 1 条在飞
    let phase = ((k as f32 + 0.5) / n.max(1) as f32) * period;
    let tt = f.anim_t + phase as f64;
    if tt < 0.0 || period <= 0.0 {
        return None;
    }
    let cyc = (tt / period as f64).floor();
    if cyc < 0.0 {
        return None;
    }
    let age = (tt - cyc * period as f64) as f32;
    if age >= dur + FLASH_SECS {
        return None;
    }
    let cycle = cyc as u32;
    let seed = hash_u32(
        hj.wrapping_mul(0x9e37_79b9)
            ^ cycle.wrapping_mul(0x85eb_ca6b)
            ^ 0x51ed_2701,
    );
    Some(Emission { age, dur, seed })
}

/// 无节点（数据为空 / 节点数为 0）时的流类型：有可用能力则按权重混入 amber，否则全为知识 cyan。
fn fallback_kind(f: &Field, seed: u32) -> NodeKind {
    let cap = f.manifest_available.min(64);
    if cap == 0 {
        return NodeKind::Knowledge;
    }
    let know = (f.experiences.saturating_add(f.skills)).max(1);
    if (hash_u32(seed ^ 0x0bad_c0de) as usize) % (cap + know) < cap {
        NodeKind::Capability
    } else {
        NodeKind::Knowledge
    }
}

struct Target {
    x: f32,
    y: f32,
    kind: NodeKind,
}

/// 屏幕点是否落在中央面板矩形内。
#[inline]
fn in_panel(f: &Field, x: f32, y: f32) -> bool {
    let (px, py, pw, ph) = f.panel;
    pw > 0 && ph > 0 && x >= px as f32 && x < (px + pw) as f32 && y >= py as f32 && y < (py + ph) as f32
}

/// 目标：节点存在时 = 环上某节点随自转的当前屏幕投影（优先选当前不被中央面板遮挡的节点，
/// 确定性线性探测；全部被遮挡时退回 hash 选中的节点）；否则 = 环带参数点。
fn target_of(f: &Field, g: &mobius::RingGeom, seed: u32) -> Target {
    let n = f.nodes.len();
    if n > 0 {
        let base = (hash_u32(seed ^ 0x2545_f491) as usize) % n;
        let mut pick: Option<(usize, f32, f32)> = None;
        for step in 0..n {
            let cand = (base + step) % n;
            let (u, v) = mobius::node_uv(cand, n);
            let p = mobius::project(g, u, v, f.yaw);
            let x = f.ring_cx + p.sx * f.ring_r;
            let y = f.ring_cy + p.sy * f.ring_r;
            if !in_panel(f, x, y) {
                pick = Some((cand, x, y));
                break;
            }
            if pick.is_none() {
                pick = Some((cand, x, y));
            }
        }
        let (ti, x, y) = pick.unwrap_or((base, f.ring_cx, f.ring_cy));
        Target {
            x,
            y,
            kind: f.nodes[ti],
        }
    } else {
        let u = TAU * rnd(seed ^ 0x68e3_1f27);
        let v = 0.72 * (2.0 * rnd(seed ^ 0x1b87_3593) - 1.0);
        let p = mobius::project(g, u, v, f.yaw);
        Target {
            x: f.ring_cx + p.sx * f.ring_r,
            y: f.ring_cy + p.sy * f.ring_r,
            kind: fallback_kind(f, seed),
        }
    }
}

/// 三次 Bézier 弧线（起点枢纽 → 终点环上节点，控制点向上并朝环心抬升）。
struct Curve {
    p0: (f32, f32),
    p1: (f32, f32),
    p2: (f32, f32),
    p3: (f32, f32),
}

fn curve_of(f: &Field, hub: &Hub, tgt: &Target) -> Curve {
    let w = f.w as f32;
    let h = f.h as f32;
    let clx = |v: f32| v.clamp(0.0, w.max(1.0));
    let cly = |v: f32| v.clamp(0.0, h.max(1.0));
    let p0 = world::project_lonlat(hub.lon, hub.lat, f.w, f.h);
    let p0 = (clx(p0.0), cly(p0.1));
    let p3 = (clx(tgt.x), cly(tgt.y));
    let mid = ((p0.0 + p3.0) * 0.5, (p0.1 + p3.1) * 0.5);
    let dist = ((p3.0 - p0.0).powi(2) + (p3.1 - p0.1).powi(2)).sqrt();
    // 二次 Bézier 控制点 m：中点朝环心方向弯出弧高（随起终点距离缩放）+ 轻微上抬；
    // 弧线始终是简单弧（无自交/无尖点），短流（枢纽邻近目标节点）也不会打结或让尾珠挤成一团。
    let (dx, dy) = (f.ring_cx - mid.0, f.ring_cy - mid.1);
    let dn = (dx * dx + dy * dy).sqrt().max(1e-3);
    let bend = (0.34 * dist).min(0.22 * h);
    let lift = 0.13 * dist.min(0.5 * h);
    let m = (
        clx(mid.0 + dx / dn * bend),
        cly(mid.1 + dy / dn * bend - lift),
    );
    // 二次 → 三次升阶：p1 = p0 + 2/3 (m − p0)，p2 = p3 + 2/3 (m − p3)
    Curve {
        p0,
        p1: (
            p0.0 + (m.0 - p0.0) * 2.0 / 3.0,
            p0.1 + (m.1 - p0.1) * 2.0 / 3.0,
        ),
        p2: (
            p3.0 + (m.0 - p3.0) * 2.0 / 3.0,
            p3.1 + (m.1 - p3.1) * 2.0 / 3.0,
        ),
        p3,
    }
}

#[inline]
fn bez(c: &Curve, s: f32) -> (f32, f32) {
    let s = s.clamp(0.0, 1.0);
    let u = 1.0 - s;
    let b0 = u * u * u;
    let b1 = 3.0 * u * u * s;
    let b2 = 3.0 * u * s * s;
    let b3 = s * s * s;
    (
        b0 * c.p0.0 + b1 * c.p1.0 + b2 * c.p2.0 + b3 * c.p3.0,
        b0 * c.p0.1 + b1 * c.p1.1 + b2 * c.p2.1 + b3 * c.p3.1,
    )
}

/// 粒子沿弧线的目标像素间距（短边 × [`BEAD_PX_FRAC`]，下限 6px 保证珠间留空不连成线）。
#[inline]
fn bead_px_gap(f: &Field) -> f32 {
    (BEAD_PX_FRAC * f.w.min(f.h) as f32).clamp(6.0, 22.0)
}

/// Bézier 在参数 `s` 处的速度（像素 / 单位参数）：|B'(s)|。
#[inline]
fn curve_speed(cv: &Curve, s: f32) -> f32 {
    let u = 1.0 - s;
    let (a, b, c) = (u * u, 2.0 * u * s, s * s);
    let dx = 3.0
        * (a * (cv.p1.0 - cv.p0.0) + b * (cv.p2.0 - cv.p1.0) + c * (cv.p3.0 - cv.p2.0));
    let dy = 3.0
        * (a * (cv.p1.1 - cv.p0.1) + b * (cv.p2.1 - cv.p1.1) + c * (cv.p3.1 - cv.p2.1));
    (dx * dx + dy * dy).sqrt()
}

/// 第 `i` 颗粒子（i=0 头点，i≥1 尾珠）的路径参数：从 `s_head` 按弧长向回走 `i` 个
/// `bead_px_gap` 像素（用速度做一阶换算），保证相邻粒子中心间距 ≈ 固定像素数、短流也不连成线。
/// 走回超过路径起点则返回 None（不再画更远的尾珠）。
#[inline]
fn bead_s(cv: &Curve, f: &Field, s_head: f32, i: usize) -> Option<f32> {
    if i == 0 {
        return Some(s_head);
    }
    let gap = bead_px_gap(f);
    let mut s = s_head;
    for _ in 0..i {
        let p0 = bez(cv, s);
        let mut ds = (gap / curve_speed(cv, s).max(0.5)).min(0.45);
        let mut s_new = s - ds;
        if s_new < 0.0 {
            return None;
        }
        // 两次一阶修正：让「当前点→前一粒」的弦长 ≈ gap（曲率大处一阶步长会有偏差）
        for _ in 0..2 {
            let p1 = bez(cv, s_new);
            let chord = ((p1.0 - p0.0).powi(2) + (p1.1 - p0.1).powi(2)).sqrt();
            let v = curve_speed(cv, s_new).max(0.5);
            ds = (ds + (gap - chord) / v).clamp(1e-4, 0.9);
            s_new = s - ds;
            if s_new < 0.0 {
                return None;
            }
        }
        s = s_new;
    }
    Some(s)
}

/// 各大洲当前在飞流数量（仅供单测检查「任一时刻每个大洲都有流」）。
#[allow(dead_code)]
pub fn inflight_by_region(f: &Field) -> [usize; REGION_COUNT] {
    let mut out = [0usize; REGION_COUNT];
    for j in 0..HUBS.len() {
        if let Some(e) = emission_at(f, j) {
            if e.age < e.dur {
                out[HUBS[j].region as usize] += 1;
            }
        }
    }
    out
}

/// 当前在飞的流数量（上限 [`MAX_INFLIGHT`]）。
#[allow(dead_code)]
pub fn inflight_count(f: &Field) -> usize {
    let mut n = 0usize;
    for j in 0..HUBS.len() {
        if n >= MAX_INFLIGHT {
            break;
        }
        if let Some(e) = emission_at(f, j) {
            if e.age < e.dur {
                n += 1;
            }
        }
    }
    n
}

/// 尾珠亮度曲线（G5 返工）：`tt = (i-1)/(TAIL_BEADS-1)`，`k = 1.0 - 0.80·tt^1.25`
/// （近头 1.0 → 中段 ≈0.66 → 尾端 0.20）；亮度沿尾单调递减但不会两下就融进背景。
#[inline]
pub(crate) fn tail_k(i: usize) -> f32 {
    let tt = (i.saturating_sub(1) as f32 / (TAIL_BEADS as f32 - 1.0).max(1.0)).clamp(0.0, 1.0);
    (1.0 - 0.80 * tt.powf(1.25)).clamp(0.0, 1.0)
}

/// 方形 halo：以 `(xi, yi)` 为中心、Chebyshev 半径 `r` 的一圈 perimeter 像素，用 `blend` 叠加。
/// 四角较暗（`corner_a`）、四边较亮（`edge_a`），G5 返工用 110..150，给亮头一圈呼吸感而不画实体块。
#[inline]
fn halo_ring(c: &mut Canvas, xi: i32, yi: i32, r: i32, col: Rgb, corner_a: u8, edge_a: u8) {
    if r <= 0 {
        return;
    }
    for dy in -r..=r {
        for dx in -r..=r {
            let ax = dx.abs();
            let ay = dy.abs();
            if ax != r && ay != r {
                continue;
            }
            let a = if ax == r && ay == r { corner_a } else { edge_a };
            c.blend(xi + dx, yi + dy, col, a);
        }
    }
}

/// 绘制全部在飞粒子流（只画点/小方块 + blend，无线段、无 Vec 分配）。
/// 应在世界地图背景之后、莫比斯环之前调用；中央面板随后以实底覆盖。
pub fn draw_streams(c: &mut Canvas, f: &Field) {
    let g = mobius::RingGeom::new();
    let big = f.h >= 1200 || f.w >= 2000;

    // G5：枢纽城市光点（city lights）——海岸线上的小灯，极光弧从这些点起飞；随 anim_t 呼吸、确定性。
    // 2×2（大屏 3×3）青白呼吸底 + 左上 1px 白青亮心；全部只画在画布内（越界的点整体跳过）。
    for (j, hub) in HUBS.iter().enumerate() {
        let (fx, fy) = world::project_lonlat(hub.lon, hub.lat, f.w, f.h);
        let x = fx.round() as i32;
        let y = fy.round() as i32;
        let sz: i32 = if big { 3 } else { 2 };
        if x < 0 || y < 0 || x + sz > f.w as i32 || y + sz > f.h as i32 {
            continue;
        }
        let phase = rnd((j as u32).wrapping_mul(0x9e37_79b9).wrapping_add(17)) * TAU;
        let k = 0.62 + 0.30 * (f.anim_t as f32 * 1.3 + phase).sin();
        let col = lerp_rgb(theme::BG, KNOW_COLOR, k);
        let hot = lerp_rgb(col, theme::FG, 0.62);
        c.fill_rect(x, y, sz, sz, col);
        c.put(x, y, hot);
    }

    let mut drawn = 0usize;
    for j in 0..HUBS.len() {
        let Some(e) = emission_at(f, j) else {
            continue;
        };
        if e.age >= e.dur {
            continue;
        }
        if drawn >= MAX_INFLIGHT {
            break;
        }
        drawn += 1;
        let tgt = target_of(f, &g, e.seed);
        let cv = curve_of(f, &HUBS[j], &tgt);
        let col = kind_color(tgt.kind);
        let s_head = e.age / e.dur;
        // 起飞点标记：枢纽处的 1px 微光（从「这里」出发）
        {
            let (fx, fy) = cv.p0;
            c.put(fx.round() as i32, fy.round() as i32, lerp_rgb(theme::BG, col, 0.60));
        }
        // 头点（i=0）+ 渐隐尾珠（i=1..=TAIL_BEADS），沿路径按弧长向回退，珠间留空
        for i in 0..=TAIL_BEADS {
            let Some(s) = bead_s(&cv, f, s_head, i) else {
                break;
            };
            let (x, y) = bez(&cv, s);
            let xi = x.round() as i32;
            let yi = y.round() as i32;
            if i == 0 {
                // 亮头（G5 返工放大增亮）：
                //   1280/1024 档：7×7 亮芯 + 四臂（9×9 十字）+ 中心 hot→FG 0.90 + r=5 方形 halo；
                //   2560 档：仍为 7×7 亮芯 + 四臂 + r=6 方形 halo（大屏密度已足够）。
                // 全部由 put/fill_rect/blend 组成，没有任何连续线段。
                let core_hot = lerp_rgb(col, theme::FG, 0.90);
                let arm_col = lerp_rgb(col, theme::FG, 0.55);
                let halo_col = lerp_rgb(theme::BG, col, 0.78);
                if big {
                    c.fill_rect(xi - 3, yi - 3, 7, 7, col);
                    let mid = lerp_rgb(col, theme::FG, 0.30);
                    c.fill_rect(xi - 2, yi - 2, 5, 5, mid);
                    let inner = lerp_rgb(col, theme::FG, 0.55);
                    c.fill_rect(xi - 1, yi - 1, 3, 3, inner);
                    for (dx, dy) in [(-4, 0), (4, 0), (0, -4), (0, 4)] {
                        c.put(xi + dx, yi + dy, arm_col);
                    }
                    c.put(xi, yi, core_hot);
                    halo_ring(c, xi, yi, 6, halo_col, 114, 150);
                } else {
                    c.fill_rect(xi - 3, yi - 3, 7, 7, col);
                    let mid = lerp_rgb(col, theme::FG, 0.38);
                    c.fill_rect(xi - 2, yi - 2, 5, 5, mid);
                    let inner = lerp_rgb(col, theme::FG, 0.62);
                    c.fill_rect(xi - 1, yi - 1, 3, 3, inner);
                    for (dx, dy) in [(-4, 0), (4, 0), (0, -4), (0, 4)] {
                        c.put(xi + dx, yi + dy, arm_col);
                    }
                    c.put(xi, yi, core_hot);
                    halo_ring(c, xi, yi, 5, halo_col, 120, 160);
                }
            } else {
                // 尾珠：tail_k 后再做 1.6 次幂压缩（近头 1.0 → 中段 ≈0.52 → 尾端 ≈0.076），
                // 让有效可见尾长从 ~256px 收到 ~140px，弧线读作「亮头 + 短彗尾」而非满屏点线。
                let k = tail_k(i).powf(1.6);
                let c1 = lerp_rgb(theme::BG, col, k);
                let c2 = lerp_rgb(theme::BG, col, k * 0.85);
                if big {
                    // 2560×1600：i≤12 → 4×4、i≤22 → 3×3、其余 2×2
                    if i <= 12 {
                        c.fill_rect(xi - 2, yi - 2, 4, 4, c1);
                        c.put(xi + 2, yi + 2, c2);
                    } else if i <= 22 {
                        c.fill_rect(xi - 1, yi - 1, 3, 3, c1);
                        c.put(xi + 1, yi + 1, c2);
                    } else {
                        c.fill_rect(xi - 1, yi - 1, 2, 2, c1);
                        c.put(xi + 1, yi + 1, c2);
                    }
                } else if i <= 12 {
                    // 1280×800 / 1024×768：i≤12 → 3×3 亮珠
                    c.fill_rect(xi - 1, yi - 1, 3, 3, c1);
                    c.put(xi + 1, yi + 1, c2);
                } else if i <= 22 {
                    // i≤22 → 2×2（第二像素 0.85 亮度）
                    c.put(xi, yi, c1);
                    c.put(xi + 1, yi, c1);
                    c.put(xi, yi + 1, c2);
                    c.put(xi + 1, yi + 1, c2);
                } else if i <= 28 {
                    // 其余：2px 渐隐
                    c.put(xi, yi, c1);
                    c.put(xi + 1, yi, c2);
                } else {
                    c.put(xi, yi, c1);
                }
            }
        }
    }
}

/// 到达瞬间的目标节点微光：在 `age ∈ [dur, dur+FLASH_SECS)` 的流终点画一圈短促增亮的同心方形光晕。
/// 应在莫比斯环之后、中央面板之前调用。
pub fn draw_arrivals(c: &mut Canvas, f: &Field) {
    let g = mobius::RingGeom::new();
    let mut flashes = 0usize;
    for j in 0..HUBS.len() {
        let Some(e) = emission_at(f, j) else {
            continue;
        };
        let fa = e.age - e.dur;
        if fa < 0.0 || fa >= FLASH_SECS {
            continue;
        }
        if flashes >= MAX_INFLIGHT {
            break;
        }
        flashes += 1;
        let tgt = target_of(f, &g, e.seed);
        let col = kind_color(tgt.kind);
        let fade = (1.0 - fa / FLASH_SECS).clamp(0.0, 1.0);
        let xi = tgt.x.round() as i32;
        let yi = tgt.y.round() as i32;
        let scale = (f.ring_r / 832.0).clamp(0.55, 1.3);
        // G5 返工：半径 (4.5+3.5·fade) → (6.0+4.5·fade)，alpha 上限 150 → 200（「知识到达环」的瞬间看得见）
        let rad = ((6.0 + 4.5 * fade) * scale).round().clamp(4.0, 16.0) as i32;
        for r in (1..=rad).rev() {
            let d = (rad - r + 1) as f32 / rad as f32;
            let alpha = ((40.0 + 160.0 * fade) * d).clamp(6.0, 200.0) as u8;
            for dx in -r..=r {
                c.blend(xi + dx, yi - r, col, alpha);
                c.blend(xi + dx, yi + r, col, alpha);
            }
            for dy in -r + 1..r {
                c.blend(xi - r, yi + dy, col, alpha);
                c.blend(xi + r, yi + dy, col, alpha);
            }
        }
        // 中心短促高光（向 FG 提亮）
        let hot = lerp_rgb(col, theme::FG, 0.35 + 0.35 * fade);
        let core = (110.0 + 110.0 * fade).min(230.0) as u8;
        c.blend(xi, yi, hot, core);
        for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
            c.blend(xi + dx, yi + dy, hot, (core as f32 * 0.55) as u8);
        }
    }
}

// ===== 测试/调试采样辅助（不参与主渲染路径） =====

/// 当前在飞各流的头点屏幕坐标与流类型（仅供单测/调试）。
#[allow(dead_code)]
pub fn head_positions(f: &Field) -> Vec<(f32, f32, NodeKind)> {
    let g = mobius::RingGeom::new();
    let mut out = Vec::new();
    for j in 0..HUBS.len() {
        if out.len() >= MAX_INFLIGHT {
            break;
        }
        if let Some(e) = emission_at(f, j) {
            if e.age < e.dur {
                let tgt = target_of(f, &g, e.seed);
                let cv = curve_of(f, &HUBS[j], &tgt);
                let (x, y) = bez(&cv, e.age / e.dur);
                out.push((x, y, tgt.kind));
            }
        }
    }
    out
}

/// 当前在飞各流全部粒子（槽位序号, 头点/尾珠, 屏幕坐标）：仅供单测检查画布边界与珠间间隔。
#[allow(dead_code)]
pub fn bead_samples(f: &Field) -> Vec<(usize, usize, f32, f32)> {
    let g = mobius::RingGeom::new();
    let mut out = Vec::new();
    let mut slot = 0usize;
    for j in 0..HUBS.len() {
        if slot >= MAX_INFLIGHT {
            break;
        }
        let Some(e) = emission_at(f, j) else {
            continue;
        };
        if e.age >= e.dur {
            continue;
        }
        let tgt = target_of(f, &g, e.seed);
        let cv = curve_of(f, &HUBS[j], &tgt);
        let s_head = e.age / e.dur;
        for i in 0..=TAIL_BEADS {
            let Some(s) = bead_s(&cv, f, s_head, i) else {
                break;
            };
            let (x, y) = bez(&cv, s);
            out.push((slot, i, x, y));
        }
        slot += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field<'a>(
        w: usize,
        h: usize,
        nodes: &'a [NodeKind],
        anim_t: f64,
        yaw: f32,
    ) -> Field<'a> {
        let s = (h as f32 / 1600.0).min(w as f32 / 2560.0);
        Field {
            w,
            h,
            ring_cx: w as f32 / 2.0,
            ring_cy: h as f32 * 0.44,
            ring_r: 832.0 * s,
            yaw,
            nodes,
            experiences: 14,
            skills: 3,
            manifest_available: 7,
            anim_t,
            panel: (0, 0, 0, 0),
        }
    }

    fn count_non_bg(c: &Canvas) -> usize {
        let bg = theme::BG;
        c.px.chunks_exact(3)
            .filter(|p| {
                (p[0] as i32 - bg[0] as i32).abs() > 4
                    || (p[1] as i32 - bg[1] as i32).abs() > 4
                    || (p[2] as i32 - bg[2] as i32).abs() > 4
            })
            .count()
    }

    #[test]
    fn hubs_cover_continents_and_project_inside_canvas() {
        assert!(HUBS.len() >= 28, "知识枢纽应 ≥28 个，实际 {}", HUBS.len());
        let (mut min_lon, mut max_lon) = (f32::MAX, f32::MIN);
        let (mut min_lat, mut max_lat) = (f32::MAX, f32::MIN);
        for h in HUBS {
            min_lon = min_lon.min(h.lon);
            max_lon = max_lon.max(h.lon);
            min_lat = min_lat.min(h.lat);
            max_lat = max_lat.max(h.lat);
        }
        // 覆盖各大洲：西半球（< -100）到东半球（> 140），南半球（< -20）到北半球（> 50）
        assert!(min_lon < -100.0 && max_lon > 140.0, "经度覆盖不足: {min_lon}..{max_lon}");
        assert!(min_lat < -20.0 && max_lat > 50.0, "纬度覆盖不足: {min_lat}..{max_lat}");
        // 五个大洲都要有足够多的枢纽（保证相位分层后每洲任一时刻都有在飞流）
        let mut per = [0usize; REGION_COUNT];
        for h in HUBS {
            per[h.region as usize] += 1;
        }
        assert!(
            per.iter().all(|&c| c >= 4),
            "各大洲枢纽数应 ≥4（美洲/欧洲/非洲/亚洲/大洋洲）: {per:?}"
        );
        assert_eq!(REGION_PERIOD.len(), REGION_COUNT);
        assert_eq!(per.len(), REGION_COUNT);
        for (w, h) in [(1280usize, 800usize), (2560, 1600), (1024, 768)] {
            for (i, hub) in HUBS.iter().enumerate() {
                let (x, y) = world::project_lonlat(hub.lon, hub.lat, w, h);
                assert!(
                    x >= 0.0 && x <= w as f32 && y >= 0.0 && y <= h as f32,
                    "{w}x{h} 枢纽 #{i} 投影越界: ({x}, {y})"
                );
            }
        }
    }

    #[test]
    fn streams_are_deterministic_animate_with_t_and_capped() {
        let cap = mobius::node_kinds(24, 7);
        // 固定 t：逐像素一致
        let mut a = Canvas::new(1280, 800);
        let mut b = Canvas::new(1280, 800);
        draw_streams(&mut a, &field(1280, 800, &cap, 1.7, 0.3));
        draw_streams(&mut b, &field(1280, 800, &cap, 1.7, 0.3));
        assert_eq!(a.px, b.px, "同 t 同 yaw 粒子流应逐像素一致");
        // t 与 t+0.7：画面不同
        let mut c = Canvas::new(1280, 800);
        draw_streams(&mut c, &field(1280, 800, &cap, 2.4, 0.3));
        assert_ne!(a.px, c.px, "t=1.7 与 t=2.4 的粒子流画面应不同");
        assert!(count_non_bg(&a) > 200, "粒子流应绘制出可观察亮点（{}）", count_non_bg(&a));
        // 观感常量：G5 返工极光弧 = 32 颗尾珠、珠距 0.010×短边、发射周期 4.2–4.8s
        assert_eq!(TAIL_BEADS, 32);
        assert!((BEAD_PX_FRAC - 0.010).abs() < 1e-6);
        assert_eq!(REGION_PERIOD, [4.2, 4.4, 4.3, 4.6, 4.8]);
        // 珠距：1280×800 ≈ 8px、2560×1600 ≈ 16px、1024×768 ≈ 7.7px（均 > 5px，不连成线）
        for (w, h, want) in [(1280usize, 800usize, 8.0f32), (2560, 1600, 16.0), (1024, 768, 7.68)] {
            let gap = bead_px_gap(&field(w, h, &cap, 0.0, 0.0));
            assert!((gap - want).abs() < 0.05, "{w}x{h} 珠距应 ≈ {want}px（实际 {gap}）");
            assert!(gap > 5.0, "{w}x{h} 珠距应 > 5px（{gap}）");
        }
        // 尾珠亮度曲线：近头 1.0 → 中段 ≈0.66 → 尾端 0.20，沿尾单调递减
        assert!((tail_k(1) - 1.0).abs() < 1e-6, "近头尾珠应为满亮 1.0（{}）", tail_k(1));
        assert!((tail_k(17) - 0.66).abs() < 0.03, "中段尾珠亮度应 ≈0.66（实际 {}）", tail_k(17));
        assert!((tail_k(TAIL_BEADS) - 0.20).abs() < 1e-4, "尾端亮度应 ≈0.20（实际 {}）", tail_k(TAIL_BEADS));
        for i in 1..TAIL_BEADS {
            assert!(tail_k(i) > tail_k(i + 1), "尾珠亮度应沿尾单调递减（i={i}）");
        }
        // 在飞数量：20..=32（约 22–28 条；空数据 / 有数据两种；多个时刻采样）
        let empty: &[NodeKind] = &[];
        for t in [
            0.0f64, 0.37, 0.7, 1.3, 2.0, 2.7, 3.14159, 5.0, 5.5, 11.25, 42.0,
        ] {
            let f_full = field(1280, 800, &cap, t, 0.0);
            let f_empty = field(1280, 800, empty, t, 0.0);
            let n_full = inflight_count(&f_full);
            let n_empty = inflight_count(&f_empty);
            assert!(
                (20..=32).contains(&n_full),
                "t={t} 有数据在飞流数 {n_full} 应 ∈ [20, 32]"
            );
            assert!(
                (20..=32).contains(&n_empty),
                "t={t} 空数据在飞流数 {n_empty} 应 ∈ [20, 32]"
            );
            assert_eq!(n_full, n_empty, "在飞调度只依赖 anim_t，与数据无关");
            assert_eq!(n_full, inflight_count(&f_full), "在飞流数应确定");
        }
        // 静帧（t=2.0、t=5.0）在飞并发目标 G5 返工：约 22–28 条（允许 20..=32）
        for t in [2.0f64, 5.0] {
            let n = inflight_count(&field(1280, 800, &cap, t, 0.0));
            assert!((20..=32).contains(&n), "静帧 t={t} 在飞并发应 ∈ 20..=32（实际 {n}）");
        }
        // 每个大洲（美洲/欧洲/非洲/亚洲/大洋洲）在任一采样时刻都有在飞流（0..=120s，步长 0.25s）
        let mut tt = 0.0f64;
        while tt <= 120.0 {
            let reg = inflight_by_region(&field(1280, 800, &cap, tt, 0.0));
            for (r, &c) in reg.iter().enumerate() {
                assert!(c >= 1, "t={tt} 大洲 #{r} 无在飞流: {reg:?}");
            }
            tt += 0.25;
        }
        // 观感目标（G5 返工）：峰值 ≥20 条（实际约 27，明显高于 20；且 ≤ 上限）
        let max_n = (0..40)
            .map(|i| inflight_count(&field(1280, 800, &cap, i as f64 * 0.13, 0.0)))
            .max()
            .unwrap();
        assert!(
            max_n >= 20 && max_n <= MAX_INFLIGHT,
            "同时在飞流峰值应 ∈ [20, {MAX_INFLIGHT}]（实际 {max_n}）"
        );
        // 有数据（12 能力 + 12 知识均衡混合）时两种颜色的流都会出现；空数据（无 manifest）时全为知识 cyan
        let cap_bal = mobius::node_kinds(24, 12);
        let full_heads = head_positions(&field(1280, 800, &cap_bal, 0.7, 0.0));
        let colors: Vec<NodeKind> = full_heads.iter().map(|x| x.2).collect();
        // 采样多个 t 合并，确保两类都出现
        let mut saw_cap = false;
        let mut saw_know = false;
        for k in 0..40 {
            for hpos in head_positions(&field(1280, 800, &cap_bal, k as f64 * 0.11, 0.0)) {
                match hpos.2 {
                    NodeKind::Capability => saw_cap = true,
                    NodeKind::Knowledge => saw_know = true,
                }
            }
        }
        assert!(saw_cap && saw_know, "有数据时应同时出现能力(amber)与知识(cyan)流: {colors:?}");
        let mut only_cyan = true;
        for k in 0..40 {
            let mut f = field(1280, 800, empty, k as f64 * 0.11, 0.0);
            f.experiences = 0;
            f.skills = 0;
            f.manifest_available = 0;
            for hpos in head_positions(&f) {
                if hpos.2 != NodeKind::Knowledge {
                    only_cyan = false;
                }
            }
        }
        assert!(only_cyan, "空数据基础流应全为知识 cyan（数据为空也要有动态）");
    }

    #[test]
    fn streams_stay_in_canvas_and_beads_have_gaps() {
        for (w, h) in [(1280usize, 800usize), (2560, 1600)] {
            let cap = mobius::node_kinds(24, 7);
            for t in [0.7f64, 1.9, 3.3] {
                let f = field(w, h, &cap, t, 0.0);
                let beads = bead_samples(&f);
                assert!(!beads.is_empty(), "{w}x{h} t={t} 应有在飞粒子");
                // 所有粒子位置都在画布内（含 1px 圆整余量）
                for (slot, i, x, y) in &beads {
                    assert!(
                        *x >= -1.0 && *x <= w as f32 + 1.0 && *y >= -1.0 && *y <= h as f32 + 1.0,
                        "{w}x{h} t={t} 流#{slot} 珠#{i} 越界: ({x}, {y})"
                    );
                }
                // 同一条流相邻粒子（头→尾）中心间距 > 4px：珠间留空，不是连续线段
                for slot in 0..MAX_INFLIGHT {
                    let pts: Vec<(usize, f32, f32)> = beads
                        .iter()
                        .filter(|(s, _, _, _)| *s == slot)
                        .map(|(_, i, x, y)| (*i, *x, *y))
                        .collect();
                    for wnd in pts.windows(2) {
                        let d = ((wnd[0].1 - wnd[1].1).powi(2) + (wnd[0].2 - wnd[1].2).powi(2)).sqrt();
                        assert!(
                            d > 5.0,
                            "{w}x{h} t={t} 流#{slot} 珠#{}→#{} 间距过近（{d}px）→ 会连成线",
                            wnd[0].0,
                            wnd[1].0
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn streams_render_no_long_straight_runs() {
        // 只画粒子流（无环/无地图/无面板），1280×800：最长横向/纵向连续非 BG 像素段应很短（珠间有空隙）
        let cap = mobius::node_kinds(24, 7);
        let (w, h) = (1280usize, 800usize);
        let mut c = Canvas::new(w, h);
        draw_streams(&mut c, &field(w, h, &cap, 1.3, 0.0));
        let n_inflight = inflight_count(&field(w, h, &cap, 1.3, 0.0));
        assert!((20..=32).contains(&n_inflight), "1280×800 t=1.3 在飞流数应 ∈ 20..=32（实际 {n_inflight}）");
        let bg = theme::BG;
        let non_bg = |x: usize, y: usize| -> bool {
            let i = (y * w + x) * 3;
            (c.px[i] as i32 - bg[0] as i32).abs() > 4
                || (c.px[i + 1] as i32 - bg[1] as i32).abs() > 4
                || (c.px[i + 2] as i32 - bg[2] as i32).abs() > 4
        };
        let mut max_run = 0usize;
        for y in 0..h {
            let mut run = 0usize;
            for x in 0..w {
                if non_bg(x, y) {
                    run += 1;
                    max_run = max_run.max(run);
                } else {
                    run = 0;
                }
            }
        }
        let mut max_col = 0usize;
        for x in 0..w {
            let mut run = 0usize;
            for y in 0..h {
                if non_bg(x, y) {
                    run += 1;
                    max_col = max_col.max(run);
                } else {
                    run = 0;
                }
            }
        }
        println!("streams run check: max_row_run={max_run} max_col_run={max_col}");
        // 亮头 5×5 亮芯 + 四臂（+ r=4 halo）= 至少 7px 的十字跨度；但仍远短于连续线段
        assert!(max_run >= 7 && max_col >= 7, "亮头应足以看出 7×7 十字（行 {max_run} / 列 {max_col}）");
        assert!(max_run <= 16, "粒子流不应出现横向长直段（max_row_run={max_run}）");
        assert!(max_col <= 16, "粒子流不应出现竖向长直段（max_col_run={max_col}）");
    }

    #[test]
    fn g5_city_lights_mark_every_hub_and_breathe_with_t() {
        let cap = mobius::node_kinds(24, 7);
        for (w, h) in [(1280usize, 800usize), (2560, 1600)] {
            let mut a = Canvas::new(w, h);
            let mut b = Canvas::new(w, h);
            draw_streams(&mut a, &field(w, h, &cap, 0.4, 0.0));
            draw_streams(&mut b, &field(w, h, &cap, 1.9, 0.0));
            let bg = theme::BG;
            let mut lit = 0usize;
            let mut changed = 0usize;
            let mut cyan_like = 0usize;
            for hub in HUBS.iter() {
                let (fx, fy) = world::project_lonlat(hub.lon, hub.lat, w, h);
                let (x, y) = (fx.round() as i32, fy.round() as i32);
                assert!(x >= 0 && y >= 0 && x < w as i32 && y < h as i32, "枢纽投影应在画布内");
                let i = ((y as usize) * w + x as usize) * 3;
                let pa = [a.px[i], a.px[i + 1], a.px[i + 2]];
                let pb = [b.px[i], b.px[i + 1], b.px[i + 2]];
                if pa != bg {
                    lit += 1;
                    if pa[2] > pa[0] && pa[1] > pa[0] {
                        cyan_like += 1;
                    }
                }
                if pa != pb {
                    changed += 1;
                }
            }
            assert!(lit >= HUBS.len() - 5, "{w}x{h} 每个枢纽应有城市光点（{lit}/{}，个别被极光弧头点覆盖属正常）", HUBS.len());
            assert!(cyan_like >= HUBS.len() - 5, "{w}x{h} 城市光点应为青白系（{cyan_like}）");
            assert!(changed > HUBS.len() / 2, "{w}x{h} 城市光点应随 anim_t 呼吸（变化 {changed}/{}）", HUBS.len());
        }
    }

    #[test]
    fn arrivals_flash_adds_bright_pixels_deterministically() {
        let cap = mobius::node_kinds(24, 7);
        let (w, h) = (1280usize, 800usize);
        // 找一个有到达微光的时刻（flows age ∈ [dur, dur+FLASH_SECS)）
        let mut t_hit: Option<f64> = None;
        'outer: for k in 0..400 {
            let t = k as f64 * 0.05;
            let f = field(w, h, &cap, t, 0.0);
            for j in 0..HUBS.len() {
                if let Some(e) = emission_at(&f, j) {
                    if e.age >= e.dur && e.age < e.dur + FLASH_SECS {
                        t_hit = Some(t);
                        break 'outer;
                    }
                }
            }
        }
        let t = t_hit.expect("应存在到达微光的时刻");
        let f = field(w, h, &cap, t, 0.0);
        let mut base = Canvas::new(w, h);
        draw_streams(&mut base, &f);
        let mut with_a = Canvas::new(w, h);
        draw_streams(&mut with_a, &f);
        draw_arrivals(&mut with_a, &f);
        let mut with_b = Canvas::new(w, h);
        draw_streams(&mut with_b, &f);
        draw_arrivals(&mut with_b, &f);
        assert_eq!(with_a.px, with_b.px, "到达微光应确定性");
        let n0 = count_non_bg(&base);
        let n1 = count_non_bg(&with_a);
        assert!(n1 > n0, "到达微光应增加亮像素: {n1} vs {n0}");
        // 无到达时刻（取 t=0 附近确认不误画）也应确定
        let mut d0 = Canvas::new(w, h);
        draw_arrivals(&mut d0, &field(w, h, &cap, t + 10.0, 0.0));
        assert!(d0.px.iter().all(|&b| b == theme::BG[0] || b == theme::BG[1] || b == theme::BG[2]) || count_non_bg(&d0) < n1);
    }
}
