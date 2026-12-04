//! 磁盘规划纯逻辑（跨平台可单测）：
//! - 物理盘模型复用 core::partition（DiskInfo/PartInfo），Windows 侧只负责采集；
//! - 暂存分区置于磁盘末尾、前面留未分配 gap（与 core::DiskInfo::gap_before_stage /
//!   plan_absorb_stage 语义对齐：setup 删掉暂存分区后 AOSROOT 直接向右扩容）；
//! - 各卷可压缩量与缺口计算（spec §3-B：优先未分配空间，不足时压缩可用卷）；
//! - diskpart 脚本生成：建暂存分区（NTFS 标签 AOSSTAGE）、残留清理（先过
//!   core::partition::assert_deletable 类型校验，防误删 Recovery）。

use serde::Deserialize;

use aos_installer_core::model::StagingManifest;
use aos_installer_core::partition::{assert_deletable, DiskInfo, PartInfo, MS_DATA_GUID, SECTOR};

/// 1 MiB 对齐（512 字节扇区 × 2048）
pub const ALIGN: u64 = 2048;
/// GPT 备份头占用磁盘末尾的扇区数
pub const BACKUP_GPT_SECTORS: u64 = 33;
/// GPT 首个可用扇区
pub const FIRST_LBA: u64 = 2048;

/// 物理盘（Windows 编号 + core 分区模型）
#[derive(Clone, Debug)]
pub struct WinDisk {
    pub number: u32,
    pub model: String,
    /// 是否为运行中的 Windows 所在盘（UI 警示、EraseDisk 禁选）
    pub is_system: bool,
    pub info: DiskInfo,
}

/// 一个可压缩卷的容量画像（来自 Get-PartitionSupportedSize）
#[derive(Clone, Debug, Deserialize)]
pub struct VolumeCap {
    pub letter: char,
    pub part_num: u32,
    pub size_bytes: u64,
    /// 压缩下限（卷内已用数据 + 不可移动簇）
    pub min_bytes: u64,
}

impl VolumeCap {
    pub fn compressible(&self) -> u64 {
        self.size_bytes.saturating_sub(self.min_bytes)
    }
}

/// 末尾暂存分区规划结果（扇区号，end 取不含）
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StagePlan {
    /// 暂存分区起始扇区
    pub stage_start: u64,
    /// 暂存分区结束扇区（不含）
    pub stage_end: u64,
    /// 暂存分区之前的未分配 gap（setup 在此建 AOSBOOT/AOSROOT）
    pub gap: (u64, u64),
    /// 需要压缩的卷：盘符 → 压缩字节数
    pub shrink: Vec<(char, u64)>,
    /// 规划落选/选定的空闲区（未压缩前），便于日志追溯
    pub region: (u64, u64),
    /// 缺口（字节）。>0 表示空间不足，feasible=false
    pub shortfall_bytes: u64,
    pub feasible: bool,
}

impl StagePlan {
    pub fn stage_sectors(&self) -> u64 {
        self.stage_end - self.stage_start
    }
    pub fn stage_bytes(&self) -> u64 {
        self.stage_sectors() * SECTOR
    }
    pub fn gap_bytes(&self) -> u64 {
        self.gap.1.saturating_sub(self.gap.0) * SECTOR
    }
}

pub fn align_down(sect: u64) -> u64 {
    sect / ALIGN * ALIGN
}

pub fn align_up(sect: u64) -> u64 {
    (sect + ALIGN - 1) / ALIGN * ALIGN
}

/// 磁盘末尾扣除备份 GPT 后的可用终止扇区（不含）
pub fn usable_end(disk: &DiskInfo) -> u64 {
    (disk.size / SECTOR).saturating_sub(BACKUP_GPT_SECTORS)
}

/// 枚举盘上未分配区间 [(start, end)]，按位置升序。
/// AOS 残留分区（执行时会先删除）按空闲处理；
/// 边界 1MiB 对齐取整不影响正确性（gap 消费方 core::plan_create_boot_root 内部还会再做对齐）。
pub fn free_regions(disk: &DiskInfo) -> Vec<(u64, u64)> {
    let mut ps: Vec<&PartInfo> = disk.parts.iter().filter(|p| !p.is_aos()).collect();
    ps.sort_by_key(|p| p.start);
    let mut out = Vec::new();
    let mut cur = FIRST_LBA;
    for p in ps {
        let s = p.start.max(FIRST_LBA);
        if s > cur {
            out.push((cur, s));
        }
        cur = cur.max(p.end());
    }
    let end = usable_end(disk);
    if end > cur {
        out.push((cur, end));
    }
    out
}

/// 磁盘末尾未分配字节（与 core::DiskInfo::tail_free 同口径）
pub fn tail_free_bytes(disk: &DiskInfo) -> u64 {
    let last = disk.parts.iter().map(|p| p.end()).max().unwrap_or(FIRST_LBA);
    usable_end(disk).saturating_sub(last.max(FIRST_LBA)) * SECTOR
}

/// 核心规划：在磁盘（或压缩后腾出的）最右可用区末尾放 AOSSTAGE，前面留 gap。
///
/// 策略（spec §3-B）：
/// 1. 候选区 = 现有空闲区 ∪ 各分区右缘的「虚拟区」（压缩该分区即可在其右缘造出空间，
///    覆盖 [C][Recovery] 紧贴、尾部无空闲的真实布局）；
/// 2. 从右往左：能直接容纳「暂存 + gap(boot+root_min)」→ 免压缩；
///    否则压缩紧邻候选区左侧的可压缩卷（其分区 end == 候选区 start）把区撑大；
/// 3. 都不行 → feasible=false，shortfall_bytes 给出缺口，UI 明确展示。
pub fn plan_stage(disk: &DiskInfo, vols: &[VolumeCap], m: &StagingManifest) -> StagePlan {
    let stage_sect = align_up(m.stage_img_bytes.div_ceil(SECTOR)).max(ALIGN);
    let gap_need_sect = align_up(m.boot_bytes.saturating_add(m.root_min_bytes).div_ceil(SECTOR));
    let total_need = stage_sect + gap_need_sect;

    // 候选区（升序）：空闲区 + 分区右缘虚拟区（AOS 残留除外，已按空闲计）
    let mut cands = free_regions(disk);
    let end_usable = usable_end(disk);
    for p in disk.parts.iter().filter(|p| !p.is_aos()) {
        let e = p.end();
        if e > FIRST_LBA && e < end_usable && !cands.iter().any(|&(rs, _)| rs == e) {
            cands.push((e, e));
        }
    }
    cands.sort();

    let mut best: Option<((u64, u64), Vec<(char, u64)>)> = None;
    for &(rs, re) in cands.iter().rev() {
        let base = re - rs;
        if base >= total_need {
            best = Some(((rs, re), Vec::new()));
            break;
        }
        // 压缩紧邻候选区左侧的卷（优先 C 盘）
        let mut left: Vec<&VolumeCap> = vols
            .iter()
            .filter(|v| disk.parts.iter().any(|p| p.num == v.part_num && p.end() == rs) && v.compressible() > 0)
            .collect();
        left.sort_by_key(|v| v.letter != 'C');
        if let Some(v) = left.first() {
            // diskpart shrink 以 MiB 为单位，压缩量必须向上取整到 MiB 才够
            let extra = align_up(total_need - base);
            if extra * SECTOR <= v.compressible() {
                best = Some(((rs, re), vec![(v.letter, extra * SECTOR)]));
                break;
            }
        }
    }

    match best {
        Some((region, shrink)) => {
            let stage_end = align_down(region.1);
            let stage_start = align_down(stage_end.saturating_sub(stage_sect));
            // 压缩会把空闲区左边界向左推 shrink（腾出的空间并入 gap）
            let shrink_sect: u64 = shrink.iter().map(|(_, b)| b / SECTOR).sum();
            let gap_start = region.0.saturating_sub(shrink_sect);
            let feasible = stage_start > gap_start && stage_end >= stage_start + stage_sect;
            StagePlan {
                stage_start,
                stage_end,
                gap: (gap_start, stage_start),
                shrink,
                region,
                shortfall_bytes: 0,
                feasible,
            }
        }
        None => {
            // 缺口 = 需求 − 各候选区最大可得（含紧邻左卷的可压缩量）
            let avail = cands
                .iter()
                .map(|&(rs, re)| {
                    let mut a = re - rs;
                    if let Some(v) = vols
                        .iter()
                        .find(|v| disk.parts.iter().any(|p| p.num == v.part_num && p.end() == rs))
                    {
                        a += v.compressible() / SECTOR;
                    }
                    a
                })
                .max()
                .unwrap_or(0);
            StagePlan {
                stage_start: 0,
                stage_end: 0,
                gap: (0, 0),
                shrink: Vec::new(),
                region: cands.last().copied().unwrap_or((FIRST_LBA, FIRST_LBA)),
                shortfall_bytes: total_need.saturating_sub(avail) * SECTOR,
                feasible: false,
            }
        }
    }
}

/// 旧 AOS 残留清理 diskpart 脚本。
/// nums 由调用方给出（通常是 disk.aos_leftovers()）；每个分区先过
/// core::partition::assert_deletable —— Recovery / 非 AOS 分区直接报错拒绝生成脚本。
pub fn diskpart_delete(disk_number: u32, disk: &DiskInfo, nums: &[u32]) -> Result<String, String> {
    let mut s = format!("select disk {disk_number}\n");
    let mut n = 0usize;
    for num in nums {
        let p = disk
            .parts
            .iter()
            .find(|p| p.num == *num)
            .ok_or_else(|| format!("分区 {num} 不存在，拒绝生成删除脚本"))?;
        assert_deletable(p)?;
        s.push_str(&format!("select partition {num}\ndelete partition override\n"));
        n += 1;
    }
    if n == 0 {
        return Ok(String::new());
    }
    Ok(s)
}

/// 便捷入口：清理全部 AOS 残留（AOSSTAGE/AOSBOOT/旧 AOSLIVE 等）。
pub fn diskpart_clean_leftovers(disk_number: u32, disk: &DiskInfo) -> Result<String, String> {
    let nums: Vec<u32> = disk.aos_leftovers().iter().map(|p| p.num).collect();
    diskpart_delete(disk_number, disk, &nums)
}

/// 建暂存分区 diskpart 脚本。
/// 分区类型用微软数据 GUID 并格式化为 NTFS 标签 AOSSTAGE——这一步只是让 Windows
/// 短暂识别该卷（便于锁卷/脱载）；随后 winboot 把 aos-stage.img 的 ext4 镜像
/// 原样直写覆盖整个分区，镜像自带 AOSSTAGE 标签供 GRUB/dracut 按 LABEL 挂载。
/// offset/size 用 MiB（扇区已 1MiB 对齐，换算无损）。
pub fn diskpart_create_stage(disk_number: u32, plan: &StagePlan) -> String {
    format!(
        "select disk {disk_number}\n\
         create partition primary id={MS_DATA_GUID} offset={} size={}\n\
         format fs=ntfs label=AOSSTAGE quick\n",
        plan.stage_start * SECTOR / (1 << 20),
        plan.stage_sectors() * SECTOR / (1 << 20),
    )
}

/// 压缩卷 diskpart 脚本（diskpart shrink 以 MiB 为单位）。
pub fn diskpart_shrink(letter: char, bytes: u64) -> String {
    format!("select volume {letter}\nshrink desired={}\n", bytes / (1 << 20))
}

/// 汇总执行用的完整 diskpart 脚本（清理 → 压缩 → 建暂存区）。
pub fn diskpart_script(disk_number: u32, disk: &DiskInfo, plan: &StagePlan) -> Result<String, String> {
    let mut s = String::new();
    let clean = diskpart_clean_leftovers(disk_number, disk)?;
    s.push_str(&clean);
    for (letter, bytes) in &plan.shrink {
        s.push_str(&diskpart_shrink(*letter, *bytes));
    }
    if plan.feasible {
        s.push_str(&diskpart_create_stage(disk_number, plan));
    }
    Ok(s)
}

/// 分区变更 diff（执行前全量展示，spec §7 风险5 / §4.1 步骤5）。
pub fn render_diff(disk: &DiskInfo, vols: &[VolumeCap], plan: &StagePlan, m: &StagingManifest) -> String {
    let gib = |sect: u64| format!("{:.1}", sect as f64 * SECTOR as f64 / (1u64 << 30) as f64);
    let gibs = |bytes: u64| format!("{:.1}", bytes as f64 / (1u64 << 30) as f64);
    let mut s = String::new();
    s.push_str(&format!("目标盘: {}\n", disk.path));
    for p in disk.parts.iter().filter(|p| p.is_aos()) {
        s.push_str(&format!(
            "- 删除分区 {}（{}，{} GiB，AOS 残留）\n",
            p.num,
            p.name,
            gib(p.size)
        ));
    }
    for (letter, bytes) in &plan.shrink {
        let after = vols
            .iter()
            .find(|v| v.letter == *letter)
            .map(|v| v.size_bytes - *bytes)
            .unwrap_or(0);
        s.push_str(&format!(
            "- 压缩 {letter} 盘 {:.1} GiB（{gibs_before} → {gibs_after} GiB）\n",
            *bytes as f64 / (1u64 << 30) as f64,
            gibs_before = gibs(after + *bytes),
            gibs_after = gibs(after)
        ));
    }
    if plan.feasible {
        s.push_str(&format!(
            "+ 新建暂存分区 AOSSTAGE：扇区 {}..{}（{} GiB，磁盘末尾，NTFS 标签占位后由 ext4 镜像覆盖）\n",
            plan.stage_start,
            plan.stage_end,
            gib(plan.stage_sectors())
        ));
        s.push_str(&format!(
            "+ 保留未分配 gap：扇区 {}..{}（{} GiB）→ setup 在此建 AOSBOOT（{} GiB）+ AOSROOT（≥{} GiB）\n",
            plan.gap.0,
            plan.gap.1,
            gib(plan.gap.1 - plan.gap.0),
            gibs(m.boot_bytes),
            gibs(m.root_min_bytes),
        ));
        s.push_str("（不改动 Windows 数据 / Recovery 分区内容；不触碰 BCD）\n");
    } else {
        s.push_str(&format!(
            "! 空间不足：还缺 {:.1} GiB。请清理磁盘后重试。\n",
            plan.shortfall_bytes as f64 / (1u64 << 30) as f64
        ));
    }
    s
}

/// 无人值守/跨平台逻辑壳用的磁盘 JSON 模型（macOS 上验证规划逻辑）。
#[cfg_attr(windows, allow(dead_code))]
#[derive(Deserialize)]
pub struct DiskJson {
    pub size: u64,
    #[serde(default)]
    pub parts: Vec<PartJson>,
}

#[cfg_attr(windows, allow(dead_code))]
#[derive(Deserialize)]
pub struct PartJson {
    pub num: u32,
    pub start: u64,
    pub size: u64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub type_guid: String,
    #[serde(default)]
    pub fstype: Option<String>,
}

#[cfg_attr(windows, allow(dead_code))]
pub fn disk_from_json(path: &str, json: &str) -> Result<DiskInfo, String> {
    let d: DiskJson = serde_json::from_str(json).map_err(|e| format!("disk json 解析失败: {e}"))?;
    Ok(DiskInfo {
        path: path.to_string(),
        size: d.size,
        parts: d
            .parts
            .into_iter()
            .map(|p| PartInfo {
                num: p.num,
                start: p.start,
                size: p.size,
                name: p.name,
                type_guid: p.type_guid,
                fstype: p.fstype,
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(num: u32, start: u64, size: u64, name: &str, guid: &str) -> PartInfo {
        PartInfo { num, start, size, name: name.into(), type_guid: guid.into(), fstype: None }
    }

    fn manifest() -> StagingManifest {
        StagingManifest {
            version: "2".into(),
            kernel: "6.x".into(),
            stage_img_bytes: 7 << 30,
            stage_img_sha256: "aa".into(),
            root_min_bytes: 20 << 30,
            boot_bytes: 1 << 30,
            files: vec![],
            built_at: "now".into(),
        }
    }

    /// 500GiB 盘：ESP + C 到 400GiB，尾部 100GiB 未分配
    fn disk_tail() -> DiskInfo {
        let gib_s = |g: u64| g << 21; // GiB → 扇区
        DiskInfo {
            path: "\\\\.\\PhysicalDrive0".into(),
            size: 500 << 30,
            parts: vec![
                part(1, 2048, gib_s(1), "EFI system partition", "c12a7328-f81f-11d2-ba4b-00a0c93ec93b"),
                part(2, gib_s(1), gib_s(399), "Basic data", MS_DATA_GUID),
            ],
        }
    }

    #[test]
    fn tail_placement_aligned() {
        let d = disk_tail();
        let m = manifest();
        let p = plan_stage(&d, &[], &m);
        assert!(p.feasible);
        assert_eq!(p.stage_start % ALIGN, 0);
        assert_eq!(p.stage_end % ALIGN, 0);
        // 末尾：紧贴可用区上界（扣除备份 GPT），且不越过
        assert!(p.stage_end <= usable_end(&d));
        assert!(usable_end(&d) - p.stage_end < ALIGN);
        // 容量够装镜像
        assert!(p.stage_bytes() >= m.stage_img_bytes);
        // gap 能装下 boot + root_min
        assert!(p.gap_bytes() >= m.boot_bytes + m.root_min_bytes);
        // gap 在暂存分区之前，且不与既有分区重叠
        assert_eq!(p.gap.1, p.stage_start);
        assert!(p.gap.0 >= d.parts[1].end());
        assert!(p.shrink.is_empty());
    }

    #[test]
    fn gap_matches_core_semantics() {
        // 把规划出的暂存分区插回 DiskInfo，core::gap_before_stage 必须给出同一 gap
        let d = disk_tail();
        let m = manifest();
        let p = plan_stage(&d, &[], &m);
        let mut d2 = d.clone();
        d2.parts.push(part(3, p.stage_start, p.stage_sectors(), "AOSSTAGE", MS_DATA_GUID));
        let (gs, ge) = d2.gap_before_stage(3).expect("core 应识别出 gap");
        assert_eq!((gs, ge), (p.gap.0, p.gap.1));
    }

    #[test]
    fn shrink_when_tail_blocked_by_recovery() {
        // C 盘右侧只剩 Recovery 顶着的布局：压缩 C 才能腾出暂存+gap
        let gib_s = |g: u64| g << 21;
        let d = DiskInfo {
            path: "x".into(),
            size: 240 << 30,
            parts: vec![
                part(1, 2048, gib_s(1), "", "c12a7328-f81f-11d2-ba4b-00a0c93ec93b"),
                part(2, gib_s(1), gib_s(200), "Basic data", MS_DATA_GUID),
                part(3, gib_s(201), gib_s(20), "Recovery", aos_installer_core::partition::MS_RECOVERY_GUID),
            ],
        };
        let vols = vec![VolumeCap { letter: 'C', part_num: 2, size_bytes: 200 << 30, min_bytes: 60 << 30 }];
        let p = plan_stage(&d, &vols, &manifest());
        assert!(p.feasible, "应通过压缩 C 盘成立");
        assert_eq!(p.shrink.len(), 1);
        assert_eq!(p.shrink[0].0, 'C');
        // 压缩量 + 候选区 ≥ 总需求（暂存 7GiB + gap 21GiB）
        let avail = (p.region.1 - p.region.0) * SECTOR + p.shrink[0].1;
        assert!(avail >= (7 + 1 + 20) << 30);
        // 暂存分区不得压到 Recovery，且容量达标
        assert!(p.stage_end <= gib_s(221));
        assert!(p.gap_bytes() >= 21 << 30);
        assert!(p.stage_bytes() >= 7 << 30);
    }

    #[test]
    fn shortfall_reported_when_not_enough() {
        let gib_s = |g: u64| g << 21;
        let d = DiskInfo {
            path: "x".into(),
            size: 120 << 30,
            parts: vec![
                part(1, 2048, gib_s(1), "", "c12a7328-f81f-11d2-ba4b-00a0c93ec93b"),
                part(2, gib_s(1), gib_s(110), "Basic data", MS_DATA_GUID),
            ],
        };
        let vols = vec![VolumeCap { letter: 'C', part_num: 2, size_bytes: 110 << 30, min_bytes: 105 << 30 }];
        let p = plan_stage(&d, &vols, &manifest());
        assert!(!p.feasible);
        assert!(p.shortfall_bytes > 0);
    }

    #[test]
    fn diskpart_create_stage_script_content() {
        let d = disk_tail();
        let p = plan_stage(&d, &[], &manifest());
        let s = diskpart_create_stage(0, &p);
        assert!(s.contains("select disk 0"));
        assert!(s.contains(&format!("create partition primary id={MS_DATA_GUID}")));
        assert!(s.contains(&format!("offset={}", p.stage_start / 2048)));
        assert!(s.contains(&format!("size={}", p.stage_sectors() / 2048)));
        assert!(s.contains("format fs=ntfs label=AOSSTAGE quick"));
    }

    #[test]
    fn diskpart_delete_rejects_recovery() {
        let gib_s = |g: u64| g << 21;
        let d = DiskInfo {
            path: "x".into(),
            size: 250 << 30,
            parts: vec![
                part(2, gib_s(1), gib_s(200), "Basic data", MS_DATA_GUID),
                part(3, gib_s(201), gib_s(20), "Recovery", aos_installer_core::partition::MS_RECOVERY_GUID),
                part(4, gib_s(221), gib_s(7), "AOSSTAGE", aos_installer_core::partition::LINUX_GUID),
            ],
        };
        // 显式要求删 Recovery → 必须拒绝
        let err = diskpart_delete(0, &d, &[3, 4]).unwrap_err();
        assert!(err.contains("Recovery"), "报错应指明 Recovery: {err}");
        // 只删 AOS 残留 → 生成脚本且不含分区 3
        let script = diskpart_clean_leftovers(0, &d).unwrap();
        assert!(script.contains("select partition 4"));
        assert!(script.contains("delete partition override"));
        assert!(!script.contains("select partition 3"));
        assert!(!script.contains("select partition 2"));
    }

    #[test]
    fn shrink_script() {
        let s = diskpart_shrink('C', 30 << 30);
        assert_eq!(s, "select volume C\nshrink desired=30720\n");
    }

    #[test]
    fn diff_lists_adds_and_removes() {
        let gib_s = |g: u64| g << 21;
        let d = DiskInfo {
            path: "\\\\.\\PhysicalDrive0".into(),
            size: 500 << 30,
            parts: vec![
                part(2, gib_s(1), gib_s(399), "Basic data", MS_DATA_GUID),
                part(5, gib_s(400), gib_s(3), "AOSBOOT", aos_installer_core::partition::LINUX_GUID),
            ],
        };
        let p = plan_stage(&d, &[], &manifest());
        let diff = render_diff(&d, &[], &p, &manifest());
        assert!(diff.contains("- 删除分区 5"));
        assert!(diff.contains("+ 新建暂存分区 AOSSTAGE"));
        assert!(diff.contains("+ 保留未分配 gap"));
        assert!(diff.contains("不触碰 BCD"));
    }

    #[test]
    fn shrink_mib_aligned_with_interior_gap() {
        // C 右缘与 Recovery 之间有 128KiB 小空隙（非 MiB 对齐）：
        // 压缩量必须向上取整到 MiB，否则 gap 不足 boot+root_min
        let d = DiskInfo {
            path: "x".into(),
            size: 240 << 30,
            parts: vec![
                part(1, 2048, 2097152, "", "c12a7328-f81f-11d2-ba4b-00a0c93ec93b"),
                part(3, 4196352, 419430400, "Basic data", MS_DATA_GUID),
                part(4, 423627008, 41943040, "Recovery", aos_installer_core::partition::MS_RECOVERY_GUID),
                part(5, 465570048, 14680064, "AOSSTAGE", aos_installer_core::partition::LINUX_GUID),
            ],
        };
        let vols = vec![VolumeCap { letter: 'C', part_num: 3, size_bytes: 419430400 * SECTOR, min_bytes: 60u64 << 30 }];
        let m = manifest();
        let p = plan_stage(&d, &vols, &m);
        assert!(p.feasible);
        for (_, bytes) in &p.shrink {
            assert_eq!(bytes % (1 << 20), 0, "压缩量必须为 MiB 整数倍（diskpart 只认 MiB）");
        }
        assert!(p.gap_bytes() >= m.boot_bytes + m.root_min_bytes);
        // 不得压到 Recovery；残留 AOSSTAGE 不算占用（先删后建）
        assert!(p.stage_end <= 423627008);
        assert_eq!(p.stage_start % ALIGN, 0);
    }

    #[test]
    fn leftover_space_counts_as_free() {
        // 尾部只有旧 AOSSTAGE 残留 + 少量空闲：删残留后应免压缩直接成立
        let gib_s = |g: u64| g << 21;
        let d = DiskInfo {
            path: "x".into(),
            size: 240 << 30,
            parts: vec![
                part(1, 2048, gib_s(1), "", "c12a7328-f81f-11d2-ba4b-00a0c93ec93b"),
                part(2, gib_s(1), gib_s(200), "Basic data", MS_DATA_GUID),
                part(5, gib_s(201), gib_s(7), "AOSSTAGE", aos_installer_core::partition::LINUX_GUID),
            ],
        };
        let p = plan_stage(&d, &[], &manifest());
        assert!(p.feasible);
        assert!(p.shrink.is_empty());
    }

    #[test]
    fn free_regions_and_tail_free() {
        let gib_s = |g: u64| g << 21;
        let d = disk_tail();
        let r = free_regions(&d);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].0, gib_s(400));
        assert_eq!(tail_free_bytes(&d), (usable_end(&d) - gib_s(400)) * SECTOR);
    }

    #[test]
    fn disk_json_roundtrip() {
        let json = r#"{"size": 107374182400, "parts": [
            {"num": 1, "start": 2048, "size": 2097152, "name": "EFI", "type_guid": "c12a7328-f81f-11d2-ba4b-00a0c93ec93b", "fstype": "vfat"},
            {"num": 2, "start": 4196352, "size": 100000000, "name": "", "type_guid": "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7", "fstype": "ntfs"}
        ]}"#;
        let d = disk_from_json("test", json).unwrap();
        assert_eq!(d.parts.len(), 2);
        assert_eq!(d.parts[1].num, 2);
        assert!(d.parts[1].is_ms_data());
    }
}
