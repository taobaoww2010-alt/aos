//! 系统磁盘信息采集。
//!
//! 采集逻辑抽成 [`SystemProbe`] trait：Linux 上走 lsblk / blkid / sfdisk --json 真实命令，
//! 单测注入 [`FakeProbe`]，保证 macOS 上也能完整测试 engine 与向导逻辑。

#[cfg(test)]
use std::cell::RefCell;
#[cfg(test)]
use std::rc::Rc;

use aos_installer_core::partition::{DiskInfo, PartInfo, ESP_GUID, NAME_BOOT, NAME_ROOT};

/// 物理盘条目（向导磁盘列表用）
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiskEntry {
    pub path: String,
    /// 字节
    pub size: u64,
    pub model: String,
    pub removable: bool,
}

pub trait SystemProbe {
    /// 列出物理盘
    fn list_disks(&self) -> Result<Vec<DiskEntry>, String>;
    /// 读取分区布局（sfdisk --json 解析结果）
    fn disk_layout(&self, disk: &str) -> Result<DiskInfo, String>;
    /// 暂存分区设备路径（AOSSTAGE 标签）——宽松版，供向导做默认值提示。
    /// 多分区时可能只返回一个，不要用于无人值守安装决策。
    fn stage_device(&self) -> Option<String>;
    /// 暂存分区设备路径——严格版：枚举全部 AOSSTAGE，多个时返回错误，refuse 猜测。
    /// 无人值守引擎必须用本方法，避免真机上双 AOSSTAGE（p6/p7）时静默选错盘。
    fn stage_device_strict(&self) -> Result<String, String> {
        self.stage_device()
            .ok_or_else(|| "未找到暂存分区（AOSSTAGE）".to_string())
    }
    /// 分区所属物理盘（/dev/vda5 → /dev/vda）
    fn parent_disk(&self, part: &str) -> Option<String>;
    /// 是否有物理有线网卡 / 无线网卡（向导网络步骤默认值用）
    fn has_wired(&self) -> bool {
        false
    }
    fn has_wireless(&self) -> bool {
        false
    }
}

/// 分区设备名拼接：/dev/vda + 5 → /dev/vda5；/dev/nvme0n1 + 2 → /dev/nvme0n1p2
pub fn part_devname(disk: &str, num: u32) -> String {
    if disk.chars().last().map(|c| c.is_ascii_digit()).unwrap_or(false) {
        format!("{disk}p{num}")
    } else {
        format!("{disk}{num}")
    }
}

/// 从设备名尾部取分区号（/dev/vda5 → 5；/dev/nvme0n1p2 → 2）。
/// 整盘名尾部数字属于盘名本身（nvme0n1 的 1、mmcblk0 的 0），返回 None。
pub fn part_num(dev: &str) -> Option<u32> {
    let tail: String = dev.chars().rev().take_while(|c| c.is_ascii_digit()).collect();
    if tail.is_empty() {
        return None;
    }
    let rest = &dev[..dev.len() - tail.len()];
    let num: u32 = tail.chars().rev().collect::<String>().parse().ok()?;
    if rest.ends_with('p') {
        return Some(num); // nvme/mmcblk 分区带 p 前缀
    }
    if rest.ends_with('n') || rest.ends_with('b') {
        return None; // 命名空间号 / 块设备号
    }
    (!rest.is_empty()).then_some(num)
}

/// 从 `lsblk -J -p -o NAME,LABEL` 的 JSON 中收集所有 LABEL=AOSSTAGE 的设备。
/// 纯函数，递归处理 lsblk 默认的树形 children，便于在任意平台单测。
#[cfg(any(target_os = "linux", test))]
fn stage_devices_from_lsblk(json: &str) -> Result<Vec<String>, String> {
    #[derive(serde::Deserialize)]
    struct Root {
        #[serde(rename = "blockdevices")]
        devs: Vec<Dev>,
    }
    #[derive(serde::Deserialize)]
    struct Dev {
        name: String,
        label: Option<String>,
        #[serde(default)]
        children: Vec<Dev>,
    }

    fn walk(devs: &[Dev], out: &mut Vec<String>) {
        for d in devs {
            if d.label.as_deref() == Some("AOSSTAGE") {
                out.push(d.name.clone());
            }
            walk(&d.children, out);
        }
    }

    let root: Root = serde_json::from_str(json).map_err(|e| format!("lsblk json 解析失败: {e}"))?;
    let mut out = Vec::new();
    walk(&root.devs, &mut out);
    Ok(out)
}

// ---------------------------------------------------------------------------
// 测试用假探针
// ---------------------------------------------------------------------------

/// 可编程的假探针：内部可变 DiskInfo，配合 engine::MockExec 的 sgdisk 模拟，
/// 能完整演练「建区后重读分区表」的可重入路径。
#[cfg(test)]
pub struct FakeProbe {
    pub disk: Rc<RefCell<DiskInfo>>,
    pub stage: Option<String>,
    pub wired: bool,
    pub wireless: bool,
}

#[cfg(test)]
impl FakeProbe {
    pub fn new(disk: DiskInfo, stage: &str) -> Self {
        Self { disk: Rc::new(RefCell::new(disk)), stage: Some(stage.into()), wired: false, wireless: false }
    }
    /// 与 MockExec 共享同一份磁盘状态
    pub fn shared(disk: Rc<RefCell<DiskInfo>>, stage: &str) -> Self {
        Self { disk, stage: Some(stage.into()), wired: false, wireless: false }
    }
}

#[cfg(test)]
impl SystemProbe for FakeProbe {
    fn list_disks(&self) -> Result<Vec<DiskEntry>, String> {
        let d = self.disk.borrow();
        Ok(vec![DiskEntry { path: d.path.clone(), size: d.size, model: "fake".into(), removable: false }])
    }
    fn disk_layout(&self, disk: &str) -> Result<DiskInfo, String> {
        let d = self.disk.borrow();
        if d.path != disk {
            return Err(format!("FakeProbe 没有磁盘 {disk}"));
        }
        Ok(d.clone())
    }
    fn stage_device(&self) -> Option<String> {
        self.stage.clone()
    }
    fn parent_disk(&self, _part: &str) -> Option<String> {
        Some(self.disk.borrow().path.clone())
    }
    fn has_wired(&self) -> bool {
        self.wired
    }
    fn has_wireless(&self) -> bool {
        self.wireless
    }
}

#[cfg(test)]
impl FakeProbe {
    /// 按名称找分区（测试断言用）
    pub fn has_part_named(cell: &Rc<RefCell<DiskInfo>>, name: &str) -> bool {
        cell.borrow().parts.iter().any(|p| p.name == name)
    }
    /// 往假磁盘上追加分区（模拟 sgdisk --new 成功后的重读结果）
    pub fn add_part(cell: &Rc<RefCell<DiskInfo>>, p: PartInfo) {
        cell.borrow_mut().parts.push(p);
    }
}

// ---------------------------------------------------------------------------
// Linux 真实实现
// ---------------------------------------------------------------------------

/// 真实系统探针：只读命令采集，不做任何写入。
#[cfg(target_os = "linux")]
pub struct LiveProbe;

#[cfg(target_os = "linux")]
fn run_capture(argv: &[&str]) -> Result<String, String> {
    let out = std::process::Command::new(argv[0])
        .args(&argv[1..])
        .output()
        .map_err(|e| format!("{} 执行失败: {e}", argv[0]))?;
    if !out.status.success() {
        return Err(format!(
            "{} 退出码 {:?}: {}",
            argv[0],
            out.status.code(),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

#[cfg(target_os = "linux")]
impl SystemProbe for LiveProbe {
    fn list_disks(&self) -> Result<Vec<DiskEntry>, String> {
        // lsblk -J：机器可读、字段稳定（v1 教训：不要用列对齐文本）
        let json = run_capture(&["lsblk", "-b", "-d", "-p", "-o", "NAME,SIZE,MODEL,RM,TYPE", "-J"])?;
        #[derive(serde::Deserialize)]
        struct Root {
            #[serde(rename = "blockdevices")]
            devs: Vec<Raw>,
        }
        #[derive(serde::Deserialize)]
        struct Raw {
            name: String,
            #[serde(default)]
            size: u64,
            #[serde(default)]
            model: Option<String>,
            #[serde(default)]
            rm: Option<bool>,
            #[serde(default)]
            #[serde(rename = "type")]
            dtype: Option<String>,
        }
        let root: Root = serde_json::from_str(&json).map_err(|e| format!("lsblk json: {e}"))?;
        Ok(root
            .devs
            .into_iter()
            .filter(|d| d.dtype.as_deref() != Some("rom") && d.size > 0)
            .map(|d| DiskEntry {
                path: d.name,
                size: d.size,
                model: d.model.unwrap_or_default().trim().to_string(),
                removable: d.rm.unwrap_or(false),
            })
            .collect())
    }

    fn disk_layout(&self, disk: &str) -> Result<DiskInfo, String> {
        let json = run_capture(&["sfdisk", "--json", disk])?;
        let mut info = DiskInfo::from_sfdisk_json(disk, &json)?;
        // sfdisk json 不含整盘大小，从 sysfs 补齐（tail_free 需要）
        if let Some(name) = disk.rsplit('/').next() {
            if let Ok(s) = std::fs::read_to_string(format!("/sys/block/{name}/size")) {
                if let Ok(sect) = s.trim().parse::<u64>() {
                    info.size = sect * aos_installer_core::partition::SECTOR;
                }
            }
        }
        Ok(info)
    }

    fn stage_device(&self) -> Option<String> {
        // read_link 给的是相对链接（如 ../../vda5），必须相对 by-label 目录解析：
        // 直接 canonicalize 会按进程工作目录（systemd 下为 /）解析而失败。
        let dir = std::path::Path::new("/dev/disk/by-label");
        let link = std::fs::read_link(dir.join("AOSSTAGE")).ok()?;
        std::fs::canonicalize(dir.join(link)).ok().map(|p| p.to_string_lossy().to_string())
    }

    fn stage_device_strict(&self) -> Result<String, String> {
        // by-label 在重复 label 下只保留一个链接（其余被 udev 改名），无法发现歧义；
        // 直接向内核枚举 LABEL，双 AOSSTAGE 时明确拒绝，绝不静默选第一个。
        let json = run_capture(&["lsblk", "-J", "-p", "-o", "NAME,LABEL"])
            .map_err(|e| format!("枚举块设备失败（无法确定暂存分区）: {e}"))?;
        let devices = stage_devices_from_lsblk(&json)?;
        match devices.len() {
            0 => Err("未找到暂存分区（LABEL=AOSSTAGE）：请确认暂存镜像已写入并重启".into()),
            1 => Ok(devices.into_iter().next().unwrap()),
            n => Err(format!(
                "发现 {n} 个 AOSSTAGE 分区（{}），无法确定使用哪一个；\
                 请删除多余分区后重试（refuse 猜测）",
                devices.join(", ")
            )),
        }
    }

    fn parent_disk(&self, part: &str) -> Option<String> {
        let name = run_capture(&["lsblk", "-no", "pkname", part]).ok()?;
        let name = name.trim().to_string();
        if name.is_empty() {
            None
        } else {
            Some(format!("/dev/{name}"))
        }
    }

    fn has_wired(&self) -> bool {
        any_net(|p| {
            std::fs::read_to_string(p.join("type")).map(|t| t.trim() == "1").unwrap_or(false)
                && p.join("device").exists()
                && !p.join("wireless").exists()
        })
    }

    fn has_wireless(&self) -> bool {
        any_net(|p| p.join("wireless").exists())
    }
}

#[cfg(target_os = "linux")]
fn any_net(f: impl Fn(&std::path::Path) -> bool) -> bool {
    std::fs::read_dir("/sys/class/net")
        .map(|entries| entries.flatten().any(|e| f(&e.path())))
        .unwrap_or(false)
}

/// 非 Linux 开发机上没有真实探针；返回空实现让代码可编译（实际不会走到）。
#[cfg(not(target_os = "linux"))]
pub struct LiveProbe;

#[cfg(not(target_os = "linux"))]
impl SystemProbe for LiveProbe {
    fn list_disks(&self) -> Result<Vec<DiskEntry>, String> {
        Err("本平台不支持磁盘采集".into())
    }
    fn disk_layout(&self, _disk: &str) -> Result<DiskInfo, String> {
        Err("本平台不支持磁盘采集".into())
    }
    fn stage_device(&self) -> Option<String> {
        None
    }
    fn parent_disk(&self, _part: &str) -> Option<String> {
        None
    }
}

/// 运行期探针工厂：引擎线程 / 向导入口统一从这里取。
pub fn default_probe() -> Box<dyn SystemProbe> {
    Box::new(LiveProbe)
}

/// 从分区布局推断 ESP：优先类型 GUID，兜底 vfat + AOS 标签
pub fn find_esp(layout: &DiskInfo) -> Option<&PartInfo> {
    layout
        .parts
        .iter()
        .find(|p| p.type_guid.to_ascii_lowercase() == ESP_GUID)
        .or_else(|| layout.parts.iter().find(|p| p.fstype.as_deref() == Some("vfat")))
}

/// 按名称找分区
pub fn find_named<'a>(layout: &'a DiskInfo, name: &str) -> Option<&'a PartInfo> {
    layout.parts.iter().find(|p| p.name.eq_ignore_ascii_case(name))
}

/// AOSBOOT / AOSROOT 便捷查找
pub fn find_boot_root(layout: &DiskInfo) -> (Option<&PartInfo>, Option<&PartInfo>) {
    (find_named(layout, NAME_BOOT), find_named(layout, NAME_ROOT))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn part_devname_rules() {
        assert_eq!(part_devname("/dev/vda", 5), "/dev/vda5");
        assert_eq!(part_devname("/dev/nvme0n1", 2), "/dev/nvme0n1p2");
        assert_eq!(part_devname("/dev/sda", 1), "/dev/sda1");
    }

    #[test]
    fn part_num_rules() {
        assert_eq!(part_num("/dev/vda5"), Some(5));
        assert_eq!(part_num("/dev/nvme0n1p12"), Some(12));
        assert_eq!(part_num("/dev/nvme0n1"), None);
    }

    #[test]
    fn esp_lookup() {
        let mut d = DiskInfo { path: "/dev/vda".into(), size: 0, parts: vec![] };
        d.parts.push(PartInfo {
            num: 1,
            start: 2048,
            size: 100,
            name: "".into(),
            type_guid: ESP_GUID.into(),
            fstype: Some("vfat".into()),
        });
        assert_eq!(find_esp(&d).unwrap().num, 1);
    }

    // lsblk -J 默认是树形：磁盘节点下挂 children 分区，label 缺失为 null。
    const LSBLK_ONE: &str = r#"{"blockdevices":[{"name":"/dev/nvme0n1","label":null,"children":[
        {"name":"/dev/nvme0n1p1","label":"SYSTEM"},
        {"name":"/dev/nvme0n1p6","label":"AOSSTAGE"},
        {"name":"/dev/nvme0n1p7","label":null}
    ]}]}"#;

    #[test]
    fn stage_detection_single() {
        let found = stage_devices_from_lsblk(LSBLK_ONE).unwrap();
        assert_eq!(found, vec!["/dev/nvme0n1p6"]);
    }

    #[test]
    fn stage_detection_refuses_ambiguous() {
        // 真机上出现过 p6/p7 同为 AOSSTAGE：必须两个都报出来，由引擎拒绝安装
        let json = r#"{"blockdevices":[{"name":"/dev/nvme0n1","label":null,"children":[
            {"name":"/dev/nvme0n1p6","label":"AOSSTAGE"},
            {"name":"/dev/nvme0n1p7","label":"AOSSTAGE"}
        ]}]}"#;
        let found = stage_devices_from_lsblk(json).unwrap();
        assert_eq!(found.len(), 2);
        assert!(found.contains(&"/dev/nvme0n1p6".to_string()));
        assert!(found.contains(&"/dev/nvme0n1p7".to_string()));
    }

    #[test]
    fn stage_detection_none_is_empty() {
        let json = r#"{"blockdevices":[{"name":"/dev/vda","label":null,"children":[
            {"name":"/dev/vda1","label":"WINDOWS"}
        ]}]}"#;
        assert!(stage_devices_from_lsblk(json).unwrap().is_empty());
    }

    #[test]
    fn stage_detection_bad_json_is_error() {
        assert!(stage_devices_from_lsblk("not json").is_err());
    }
}
