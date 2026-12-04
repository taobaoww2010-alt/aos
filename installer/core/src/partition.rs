//! 分区模型与分区操作计划。
//!
//! 关键教训（spec §3-B/C）：
//! - 删除分区前必须校验类型/名称，防误删 Windows Recovery；
//! - 写表后必须显式重读分区表，否则 GRUB/内核看不到新分区 UUID；
//! - 删暂存分区用 `sfdisk --force --no-reread --delete` + `partx -u`（v1 已验证路径）。

use serde::Deserialize;

use crate::cmd::Cmd;

pub const SECTOR: u64 = 512;
pub const ESP_GUID: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
pub const LINUX_GUID: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
/// Microsoft Recovery GUID（含 GPT 属性中的 recovery 名称一并判定）
pub const MS_RECOVERY_GUID: &str = "de94bba4-06d1-4d40-a16a-bfd50179d6ac";
pub const MS_RECOVERY_OLD_GUID: &str = "27e7af34-b674-4cd2-a8fe-1ec572d0d917";
pub const MS_DATA_GUID: &str = "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7";

pub const NAME_ESP: &str = "AOSESP";
pub const NAME_BOOT: &str = "AOSBOOT";
pub const NAME_ROOT: &str = "AOSROOT";
pub const NAME_STAGE: &str = "AOSSTAGE";
/// v1 遗留名称，清理时同样视为 AOS 分区
pub const LEGACY_AOS_NAMES: [&str; 3] = ["AOSLIVE", "AOSDISK", "AOSOS"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartInfo {
    pub num: u32,
    /// 起始扇区
    pub start: u64,
    /// 大小区间（扇区）
    pub size: u64,
    pub name: String,
    pub type_guid: String,
    pub fstype: Option<String>,
}

impl PartInfo {
    pub fn end(&self) -> u64 {
        self.start + self.size
    }

    /// 是否属于 AOS（可安全清理的残留）
    pub fn is_aos(&self) -> bool {
        let n = self.name.to_ascii_uppercase();
        [NAME_ESP, NAME_BOOT, NAME_ROOT, NAME_STAGE].contains(&n.as_str())
            || LEGACY_AOS_NAMES.iter().any(|l| n == *l)
    }

    /// 是否 Windows Recovery——绝不允许删除
    pub fn is_recovery(&self) -> bool {
        let g = self.type_guid.to_ascii_lowercase();
        g == MS_RECOVERY_GUID
            || g == MS_RECOVERY_OLD_GUID
            || self.name.to_ascii_uppercase().contains("RECOVERY")
    }

    /// 是否微软基本数据分区（BitLocker 卷通常也是这个类型）
    pub fn is_ms_data(&self) -> bool {
        self.type_guid.to_ascii_lowercase() == MS_DATA_GUID
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiskInfo {
    pub path: String,
    /// 字节
    pub size: u64,
    pub parts: Vec<PartInfo>,
}

impl DiskInfo {
    /// 找出位于暂存分区之前的空闲区间 (start_sector, end_sector)。
    /// winboot 把暂存分区放在磁盘末尾，AOSBOOT/AOSROOT 建在它之前的未分配空间里，
    /// 这样删除暂存分区后可以直接向右扩容根分区。
    pub fn gap_before_stage(&self, stage_num: u32) -> Option<(u64, u64)> {
        let stage = self.parts.iter().find(|p| p.num == stage_num)?;
        let prev_end = self
            .parts
            .iter()
            .filter(|p| p.num != stage_num && p.end() <= stage.start)
            .map(|p| p.end())
            .max()
            .unwrap_or(2048); // GPT 首个可用扇区
        if stage.start > prev_end + 2048 {
            Some((prev_end, stage.start))
        } else {
            None
        }
    }

    /// 磁盘末尾未分配扇区数
    pub fn tail_free(&self) -> u64 {
        let last = self.parts.iter().map(|p| p.end()).max().unwrap_or(2048);
        let disk_sect = self.size / SECTOR;
        disk_sect.saturating_sub(last.max(2048)).saturating_sub(33) // 备份 GPT
    }

    /// 列出可安全删除的 AOS 残留分区
    pub fn aos_leftovers(&self) -> Vec<&PartInfo> {
        self.parts.iter().filter(|p| p.is_aos()).collect()
    }

    /// 解析 `sfdisk --json <disk>` 输出。
    ///
    /// 实测结构（util-linux 2.37+，暂存根 2.41 一致）：
    /// ```json
    /// {"partitiontable":{"label":"gpt","lastlba":N,"sectorsize":512,
    ///   "partitions":[{"node":"/dev/vda1","start":2048,"size":1048576,
    ///                  "type":"C12A7328-...","uuid":"...","name":"ESP"}]}}
    /// ```
    /// 注意：分区项用 `node`（不是 device），`type` 直接是 GPT 类型 GUID（不是类型名）；
    /// 无分区表时 `partitiontable` 为 null。文件系统类型 sfdisk 不给（需 blkid）。
    pub fn from_sfdisk_json(disk_path: &str, json: &str) -> Result<Self, String> {
        #[derive(Deserialize)]
        struct Root {
            #[serde(default)]
            partitiontable: Option<Table>,
        }
        #[derive(Deserialize)]
        struct Table {
            #[serde(default, rename = "partitions")]
            parts: Vec<Raw>,
        }
        #[derive(Deserialize)]
        struct Raw {
            #[serde(default)]
            node: Option<String>,
            #[serde(default)]
            start: u64,
            #[serde(default)]
            size: u64,
            #[serde(default)]
            name: String,
            #[serde(default)]
            #[serde(rename = "type")]
            type_guid: Option<String>,
        }
        let root: Root = serde_json::from_str(json).map_err(|e| format!("sfdisk json: {e}"))?;
        let Some(table) = root.partitiontable else {
            // 空盘/无分区表：合法，返回空布局
            return Ok(Self { path: disk_path.into(), size: 0, parts: Vec::new() });
        };
        let parts = table
            .parts
            .iter()
            .enumerate()
            .map(|(i, r)| PartInfo {
                // 分区号从 node 名尾部数字取（编号可能跳号），兜底用序号
                num: r
                    .node
                    .as_deref()
                    .map(|d| d.chars().rev().take_while(|c| c.is_ascii_digit()).collect::<String>())
                    .and_then(|s| s.chars().rev().collect::<String>().parse().ok())
                    .unwrap_or((i + 1) as u32),
                start: r.start,
                size: r.size,
                name: r.name.clone(),
                type_guid: type_to_guid(r.type_guid.as_deref()),
                fstype: None,
            })
            .collect();
        // 整盘大小由调用方从 sysfs 补齐（sfdisk json 的 lastlba 精度依赖扇区宽度）
        Ok(Self { path: disk_path.into(), size: 0, parts })
    }
}

/// 归一化 GPT 类型 GUID：sfdisk 直接给 GUID，兼容 parted 风格类型名兜底。
fn type_to_guid(t: Option<&str>) -> String {
    let t = t.unwrap_or("");
    // 36 字符且 4 个连字符 → 已是 GUID
    if t.len() == 36 && t.matches('-').count() == 4 {
        return t.to_ascii_lowercase();
    }
    match t {
        "EFI System" => ESP_GUID.into(),
        "Microsoft basic data" => MS_DATA_GUID.into(),
        "Windows recovery environment" => MS_RECOVERY_GUID.into(),
        "Linux filesystem" | "Linux data" => LINUX_GUID.into(),
        other => other.to_ascii_lowercase(),
    }
}

/// 安全校验：允许删除的分区必须是 AOS 残留，且不得是 Recovery。
pub fn assert_deletable(p: &PartInfo) -> Result<(), String> {
    if p.is_recovery() {
        return Err(format!("分区 {} 是 Recovery 分区，禁止删除", p.num));
    }
    if !p.is_aos() {
        return Err(format!("分区 {}（{}）不是 AOS 分区，禁止删除", p.num, p.name));
    }
    Ok(())
}

/// Alongside：在暂存分区之前的空闲区创建 AOSBOOT + AOSROOT（根吃掉剩余全部空间）。
/// 返回命令序列（含重读分区表）。gap 由 [`DiskInfo::gap_before_stage`] 给出。
pub fn plan_create_boot_root(disk: &str, gap: (u64, u64), boot_bytes: u64) -> Vec<Cmd> {
    let boot_sect = (boot_bytes / SECTOR).max(1);
    let (gs, ge) = gap;
    // 2MiB(2048 扇区) 对齐；注意 sgdisk 的 end 是闭区间，跨界会与后续分区重叠 1 扇区
    let boot_start = (gs + 2047) / 2048 * 2048;
    let boot_end = boot_start + boot_sect - 1;
    let root_start = (boot_end + 1 + 2047) / 2048 * 2048;
    let root_end = ge.saturating_sub(1);
    vec![
        Cmd::new(
            &[
                "sgdisk",
                &format!("--new=0:{boot_start}:{boot_end}"),
                &format!("--typecode=0:{LINUX_GUID}"),
                &format!("--change-name=0:{NAME_BOOT}"),
                disk,
            ],
            format!("创建 {NAME_BOOT} 分区（{boot_start}..{boot_end}）"),
        ),
        Cmd::new(
            &[
                "sgdisk",
                &format!("--new=0:{root_start}:{root_end}"),
                &format!("--typecode=0:{LINUX_GUID}"),
                &format!("--change-name=0:{NAME_ROOT}"),
                disk,
            ],
            format!("创建 {NAME_ROOT} 分区（{root_start}..{root_end}）"),
        ),
        reread(disk),
    ]
}

/// EraseDisk：整盘 GPT 重建脚本（sfdisk 从 stdin 读表）。
/// esp_mb=512, boot_mb=1024，root 用满剩余。
pub fn plan_full_disk(disk: &str, disk_bytes: u64, esp_mb: u64, boot_mb: u64) -> Vec<Cmd> {
    let esp_sect = esp_mb * 1024 * 1024 / SECTOR;
    let boot_sect = boot_mb * 1024 * 1024 / SECTOR;
    let esp_start = 2048u64;
    let boot_start = (esp_start + esp_sect + 2047) / 2048 * 2048;
    let root_start = (boot_start + boot_sect + 2047) / 2048 * 2048;
    let _root_end = disk_bytes / SECTOR - 33; // size=- 由 sfdisk 自动止于备份 GPT 前
    let script = format!(
        "label: gpt\n\
         start={esp_start}, size={esp_sect}, type={}, name={NAME_ESP}\n\
         start={boot_start}, size={boot_sect}, type={LINUX_GUID}, name={NAME_BOOT}\n\
         start={root_start}, size=-, type={LINUX_GUID}, name={NAME_ROOT}\n",
        ESP_GUID
    );
    vec![
        Cmd::new(&["wipefs", "-a", disk], "清除旧文件系统签名"),
        Cmd::sh(
            format!("sfdisk --force {disk}"),
            "整盘 GPT 重建",
        )
        .with_stdin(script),
        reread(disk),
    ]
}

/// 删除分区（暂存或残留）。`--no-reread --force` 是 v1 验证过的可靠组合，
/// 随后用 [`reread`] 通知内核（华为笔记本分区表错位教训）。
pub fn delete_partition(disk: &str, num: u32) -> Vec<Cmd> {
    vec![
        Cmd::new(
            &["sfdisk", "--force", "--no-reread", "--delete", disk, &num.to_string()],
            format!("删除分区 {num}"),
        ),
        reread(disk),
    ]
}

/// 通知内核分区表变更。
///
/// 必须用 `partx -u` 的 BLKPG 增量路径：安装时根分区就挂在目标盘上，
/// `BLKRRPART`（partprobe / blockdev --rereadpt）必然返回 EBUSY，
/// 只有 partx 能向内核补上新增的分区节点（v1 已验证）。
/// 容忍失败：调用方以「重读后布局是否包含预期分区」作为最终判据。
pub fn reread(disk: &str) -> Cmd {
    Cmd::sh(
        format!("partx -u {disk} 2>/dev/null || partprobe {disk} 2>/dev/null || true"),
        format!("重读 {disk} 分区表"),
    )
}

/// 格式化：boot 用 ext4（带标签），ESP 用 vfat（仅 EraseDisk 需要新建）。
/// 显式传块数（size_bytes/4096）：mkfs 默认信内核节点尺寸，而分区重建后节点
/// 可能仍映射旧范围（华为真机：v1 的 2GiB AOSBOOT 残留 → mkfs 出 2GiB 文件系统
/// 落在 1GiB 分区上，重启后必然挂载失败）。
pub fn mkfs_boot(dev: &str, size_bytes: u64) -> Cmd {
    let blocks = (size_bytes / 4096).max(1).to_string();
    Cmd::new(
        &["mkfs.ext4", "-q", "-F", "-b", "4096", "-L", NAME_BOOT, dev, &blocks],
        format!("mkfs.ext4 {dev} ({NAME_BOOT})"),
    )
}

/// 清除新建分区上的残留文件系统签名。同起点旧 fs 会骗过 blkid 的
/// 「已格式化」幂等判断（华为真机教训），wipefs -a 必须在探测之前。
pub fn wipe_partition(dev: &str) -> Cmd {
    Cmd::new(&["wipefs", "-a", dev], format!("清除 {dev} 残留签名"))
}

/// 读内核分区节点的容量（字节），用于校验节点与 GPT 一致。
pub fn node_size_cmd(dev: &str) -> Cmd {
    Cmd::new(&["blockdev", "--getsize64", dev], format!("读取 {dev} 节点容量"))
}

pub fn mkfs_esp(dev: &str) -> Cmd {
    Cmd::new(&["mkfs.vfat", "-F", "32", "-n", NAME_ESP, dev], format!("mkfs.vfat {dev} ({NAME_ESP})"))
}

/// 删除暂存分区后向右扩容根分区，再 btrfs resize 到最大。
///
/// 不用 `growpart`：它在「根分区已 LUKS 打开 + 同盘暂存分区刚删除」的场景下，
/// 内部 `pt_update` 会失败（`failed [pt_update:1] pt_update /dev/vda 5`），
/// 因为 growpart 走 sfdisk/sgdisk 的默认内核通知路径。这里直接沿用本仓库
/// 已验证的组合：`sfdisk --no-reread -N` 只改分区表（不动内核），
/// 再用 [`reread`] 的 `partx -u` 增量通知内核（BLKPG resize 对使用中的分区可用），
/// 最后 btrfs 在线扩容。
pub fn plan_absorb_stage(disk: &str, root_num: u32) -> Vec<Cmd> {
    vec![
        Cmd::sh(
            format!("echo ', +' | sfdisk --force --no-reread --no-tell-kernel -N {root_num} {disk}"),
            format!("扩容根分区 {root_num} 吞并暂存空间"),
        ),
        reread(disk),
        Cmd::new(
            &["btrfs", "filesystem", "resize", "max", "/mnt/aosroot"],
            "btrfs 扩容到分区最大",
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disk() -> DiskInfo {
        DiskInfo {
            path: "/dev/vda".into(),
            size: 100 << 30,
            parts: vec![
                PartInfo { num: 1, start: 2048, size: 100 * 2048, name: "".into(), type_guid: ESP_GUID.into(), fstype: Some("vfat".into()) },
                PartInfo { num: 2, start: 206848, size: 1_000_000_000 / SECTOR, name: "".into(), type_guid: MS_DATA_GUID.into(), fstype: Some("ntfs".into()) },
                PartInfo { num: 3, start: 2_000_000_000 / SECTOR, size: 100_000_000 / SECTOR, name: "Recovery".into(), type_guid: MS_RECOVERY_GUID.into(), fstype: None },
                PartInfo { num: 4, start: 60 << 20, size: 8 << 20, name: NAME_BOOT.into(), type_guid: LINUX_GUID.into(), fstype: Some("ext4".into()) }, // v1 残留
                PartInfo { num: 5, start: 80 << 20, size: 7u64 << 30, name: NAME_STAGE.into(), type_guid: LINUX_GUID.into(), fstype: Some("ext4".into()) },
            ],
        }
    }

    #[test]
    fn safety_checks() {
        let d = disk();
        let rec = d.parts.iter().find(|p| p.num == 3).unwrap();
        assert!(assert_deletable(rec).is_err());
        let old = d.parts.iter().find(|p| p.num == 4).unwrap();
        assert!(assert_deletable(old).is_ok());
        let win = d.parts.iter().find(|p| p.num == 2).unwrap();
        assert!(assert_deletable(win).is_err());
        assert_eq!(d.aos_leftovers().len(), 2); // 4 + 5
    }

    #[test]
    fn gap_before_stage() {
        let d = disk();
        let (gs, ge) = d.gap_before_stage(5).unwrap();
        assert_eq!(ge, 80 << 20);
        assert!(gs <= ge);
        assert!(ge - gs > 1 << 20);
    }

    #[test]
    fn boot_root_commands() {
        let cmds = plan_create_boot_root("/dev/vda", (40 << 20, 80 << 20), 1 << 30);
        assert_eq!(cmds.len(), 3);
        let s0 = cmds[0].argv.join(" ");
        assert!(s0.contains("AOSBOOT") && s0.contains("--new=0:"));
        let s1 = cmds[1].argv.join(" ");
        assert!(s1.contains("AOSROOT"));
        // 对齐检查：boot 起点 1MiB 对齐
        let start: u64 = cmds[0].argv[1].split(':').nth(1).unwrap().parse().unwrap();
        assert_eq!(start % 2048, 0);
    }

    #[test]
    fn full_disk_script() {
        let cmds = plan_full_disk("/dev/vdb", 64 << 30, 512, 1024);
        let stdin = String::from_utf8(cmds[1].stdin.clone().unwrap()).unwrap();
        assert!(stdin.starts_with("label: gpt"));
        assert!(stdin.contains(&format!("type={ESP_GUID}")));
        assert!(stdin.contains("size=-"));
        assert_eq!(cmds.len(), 3);
    }

    #[test]
    fn boot_root_partitions_do_not_overlap() {
        // sgdisk 的 end 是闭区间：AOSBOOT/AOSROOT 必须严格相邻不重叠
        let gap = (17434624u64, 120868864u64); // Windows 之后 → 暂存分区之前
        let cmds = plan_create_boot_root("/dev/vda", gap, 1 << 30);
        let boot_args = &cmds[0].argv[1];
        let root_args = &cmds[1].argv[1]; // --new=0:start:end
        let parse = |a: &str| {
            let p: Vec<u64> = a.trim_start_matches("--new=0:").split(':').map(|v| v.parse().unwrap()).collect();
            (p[0], p[1])
        };
        let (bs, be) = parse(boot_args);
        let (rs, re) = parse(root_args);
        assert_eq!(be - bs + 1, (1u64 << 30) / SECTOR, "AOSBOOT 应恰好 1GiB");
        assert!(rs > be, "AOSROOT 起点 {rs} 必须大于 AOSBOOT 终点 {be}（不得重叠）");
        assert_eq!(re, gap.1 - 1, "AOSROOT 应吃到暂存分区前最后 1 扇区");
    }

    #[test]
    fn delete_sequence() {
        let cmds = delete_partition("/dev/vda", 5);
        assert_eq!(cmds.len(), 2);
        assert!(cmds[0].argv.iter().any(|a| a == "--no-reread"));
        // 重读必须走 partx -u：BLKRRPART 在根分区挂载时必然 EBUSY
        let script = cmds[1].argv.last().cloned().unwrap_or_default();
        assert!(script.contains("partx -u /dev/vda"), "实际: {script}");
        assert!(!script.contains("blockdev --rereadpt"), "不应再用 BLKRRPART 路径: {script}");
    }

    /// fixture 取自真实 `sfdisk --json /dev/nbd0` 输出（util-linux 2.37，164 实测）
    const SFDISK_JSON: &str = r#"{
   "partitiontable": {
      "label": "gpt",
      "id": "48FF4F5B-C5ED-44F5-B6C5-BBAEB52C69C8",
      "device": "/dev/sda",
      "unit": "sectors",
      "firstlba": 34,
      "lastlba": 134217694,
      "sectorsize": 512,
      "partitions": [
         {
            "node": "/dev/sda2",
            "start": 2048,
            "size": 1048576,
            "type": "C12A7328-F81F-11D2-BA4B-00A0C93EC93B",
            "uuid": "4C02A67E-7A56-4E89-9E0A-791412B9CA17",
            "name": "ESP"
         },{
            "node": "/dev/sda3",
            "start": 1050624,
            "size": 16384000,
            "type": "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7",
            "uuid": "4B37C72F-06CF-4446-BE17-19F53EACDAB6",
            "name": "Windows"
         },{
            "node": "/dev/sda5",
            "start": 4000000,
            "size": 100000,
            "type": "DE94BBA4-06D1-4D40-A16A-BFD50179D6AC",
            "uuid": "E23D2E67-F2B9-4927-82BA-4480E1D8559B",
            "name": ""
         }
      ]
   }
}"#;

    #[test]
    fn sfdisk_json_parse() {
        let d = DiskInfo::from_sfdisk_json("/dev/sda", SFDISK_JSON).unwrap();
        assert_eq!(d.parts.len(), 3);
        assert_eq!(d.parts[0].num, 2);
        assert_eq!(d.parts[2].num, 5);
        // type 直接是 GUID，is_ms_data / is_recovery 走 GUID 判定
        assert!(d.parts[0].is_aos() == false);
        assert!(d.parts[1].is_ms_data());
        assert!(d.parts[2].is_recovery());
        // 无分区表视为空布局而非报错
        let empty = DiskInfo::from_sfdisk_json("/dev/sdb", r#"{"partitiontable": null}"#).unwrap();
        assert!(empty.parts.is_empty());
    }

    #[test]
    fn absorb_resizes_with_sfdisk() {
        let cmds = plan_absorb_stage("/dev/vda", 6);
        // 不用 growpart（其内置 pt_update 在根分区已打开时失败）
        assert!(cmds.iter().all(|c| c.argv[0] != "growpart"));
        let resize = &cmds[0].argv[2];
        assert!(resize.contains("sfdisk --force --no-reread --no-tell-kernel -N 6 /dev/vda"));
        assert!(cmds[1].argv[2].contains("partx -u /dev/vda"));
        assert!(cmds[2].argv.join(" ").contains("resize max"));
    }
}
