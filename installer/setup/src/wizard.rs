//! 向导共享状态机：TUI 与 GUI 复用同一套草稿、默认值、校验与计划构造。
//!
//! 本模块不含任何界面代码、不直接触碰系统（磁盘信息一律经 [`SystemProbe`] 注入），
//! 因此可以在 macOS 上完整单测。安装决策本身仍归 aos-installer-core，这里只收集输入。
//!
//! 注意（core API 缺口）：[`InstallPlan`] 没有独立的 LUKS 口令字段，
//! 开启加密时 LUKS 口令即账户口令（与 v1 行为一致）。

use aos_installer_core::model::{is_valid_username, Account, InstallMode, InstallPlan, Network};

use crate::probe::{DiskEntry, SystemProbe};

/// 语言：(显示名, locale)
pub const LANGS: [(&str, &str); 2] = [("简体中文", "zh_CN.UTF-8"), ("English", "en_US.UTF-8")];
pub const KEYBOARDS: [&str; 8] = ["us", "gb", "de", "fr", "es", "jp", "kr", "ru"];
pub const TIMEZONES: [&str; 8] = [
    "Asia/Shanghai",
    "Asia/Tokyo",
    "Asia/Singapore",
    "Europe/Berlin",
    "Europe/London",
    "America/New_York",
    "America/Los_Angeles",
    "UTC",
];

/// 向导步骤（spec §4.2 交互流程）
pub const TABS: [&str; 6] = ["地区", "磁盘", "加密", "账户", "网络", "确认"];

/// 行交互类型（TUI/GUI 共用）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    /// 左右键循环选择
    Cycle,
    /// 文本输入
    Text,
    /// 口令输入（掩码）
    Secret,
    /// 开关
    Toggle,
    /// 只读展示
    Static,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub label: String,
    pub value: String,
    pub kind: RowKind,
}

/// 文本输入字段映射（(tab,row) → 草稿字段）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    User,
    Password,
    Hostname,
    Ssid,
    Wpass,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetChoice {
    Wired,
    Wifi,
    Skip,
}

impl NetChoice {
    pub fn label(self) -> &'static str {
        match self {
            NetChoice::Wired => "有线 — DHCP 自动获取",
            NetChoice::Wifi => "Wi-Fi — 输入名称与口令",
            NetChoice::Skip => "跳过 — 装完再连",
        }
    }
    pub fn idx(self) -> usize {
        match self {
            NetChoice::Wired => 0,
            NetChoice::Wifi => 1,
            NetChoice::Skip => 2,
        }
    }
    pub fn from_idx(i: usize) -> Self {
        match i % 3 {
            0 => NetChoice::Wired,
            1 => NetChoice::Wifi,
            _ => NetChoice::Skip,
        }
    }
}

/// 循环索引：支持负步长
pub fn cycle_idx(cur: usize, len: usize, delta: i32) -> usize {
    ((cur as i32 + delta).rem_euclid(len as i32)) as usize
}

/// 向导草稿。字段全部公开，由界面直接编辑；校验集中在 [`Wizard::validate`]。
pub struct Wizard {
    pub lang: usize,
    pub keyboard: usize,
    pub tz: usize,
    pub disks: Vec<DiskEntry>,
    pub disk: usize,
    pub encrypt: bool,
    pub user: String,
    pub password: String,
    pub hostname: String,
    pub net: NetChoice,
    pub ssid: String,
    pub wpass: String,
    pub ssh: bool,
    pub images_dir: String,
}

impl Wizard {
    /// 从系统探针取默认值：目标盘 = 暂存分区所在物理盘（v2 Alongside 只装这块盘）；
    /// 网络按有无网卡选择；加密默认开。
    pub fn new(probe: &dyn SystemProbe) -> Self {
        let disks = probe.list_disks().unwrap_or_default();
        let stage_parent = probe.stage_device().and_then(|s| probe.parent_disk(&s));
        let disk = disks
            .iter()
            .position(|d| Some(&d.path) == stage_parent.as_ref())
            .unwrap_or(0);
        let net = if probe.has_wired() {
            NetChoice::Wired
        } else if probe.has_wireless() {
            NetChoice::Wifi
        } else {
            NetChoice::Skip
        };
        Self {
            lang: 0,
            keyboard: 0,
            tz: 0,
            disks,
            disk,
            encrypt: true,
            user: "aos".into(),
            password: String::new(),
            hostname: "aos".into(),
            net,
            ssid: String::new(),
            wpass: String::new(),
            ssh: true,
            images_dir: "/images".into(),
        }
    }

    pub fn lang_code(&self) -> &'static str {
        LANGS[self.lang].1
    }
    pub fn keyboard_name(&self) -> &'static str {
        KEYBOARDS[self.keyboard]
    }
    pub fn timezone_name(&self) -> &'static str {
        TIMEZONES[self.tz]
    }
    pub fn selected_disk(&self) -> Option<&DiskEntry> {
        self.disks.get(self.disk)
    }

    pub fn disk_desc(&self) -> String {
        match self.selected_disk() {
            Some(d) => format!(
                "{}  {:.0} GiB  {}{}",
                d.path,
                d.size as f64 / (1u64 << 30) as f64,
                d.model,
                if d.removable { "  [USB]" } else { "" }
            ),
            None => "未找到可用磁盘".into(),
        }
    }

    pub fn network(&self) -> Network {
        match self.net {
            NetChoice::Wired => Network::Wired,
            NetChoice::Skip => Network::Skip,
            NetChoice::Wifi => Network::Wifi { ssid: self.ssid.trim().to_string(), password: self.wpass.clone() },
        }
    }

    /// 提交文本字段（用户名/主机名/SSID 去首尾空白；口令原样保留）
    pub fn set_field(&mut self, f: Field, v: String) {
        match f {
            Field::User => self.user = v.trim().to_string(),
            Field::Password => self.password = v,
            Field::Hostname => self.hostname = v.trim().to_string(),
            Field::Ssid => self.ssid = v.trim().to_string(),
            Field::Wpass => self.wpass = v,
        }
    }

    /// (tab,row) → 文本字段
    pub fn field_at(&self, tab: usize, row: usize) -> Option<Field> {
        let rows = self.tab_rows(tab, &[]);
        match rows.get(row)?.label.as_str() {
            "用户名" => Some(Field::User),
            "账户口令" => Some(Field::Password),
            "主机名" => Some(Field::Hostname),
            "Wi-Fi 名称" => Some(Field::Ssid),
            "Wi-Fi 口令" => Some(Field::Wpass),
            _ => None,
        }
    }

    /// 当前字段现值（进入编辑态时预填）
    pub fn field_value(&self, f: Field) -> String {
        match f {
            Field::User => self.user.clone(),
            Field::Password => self.password.clone(),
            Field::Hostname => self.hostname.clone(),
            Field::Ssid => self.ssid.clone(),
            Field::Wpass => self.wpass.clone(),
        }
    }

    /// 左右键/按钮循环：按行标签分发，界面无需了解字段细节
    pub fn cycle(&mut self, tab: usize, row: usize, delta: i32) {
        let rows = self.tab_rows(tab, &[]);
        let Some(r) = rows.get(row) else { return };
        match r.label.as_str() {
            "语言" => self.lang = cycle_idx(self.lang, LANGS.len(), delta),
            "键盘" => self.keyboard = cycle_idx(self.keyboard, KEYBOARDS.len(), delta),
            "时区" => self.tz = cycle_idx(self.tz, TIMEZONES.len(), delta),
            "目标磁盘" => {
                if !self.disks.is_empty() {
                    self.disk = cycle_idx(self.disk, self.disks.len(), delta);
                }
            }
            "磁盘加密" => self.encrypt = !self.encrypt,
            "网络" => self.net = NetChoice::from_idx(cycle_idx(self.net.idx(), 3, delta)),
            "远程 SSH" => self.ssh = !self.ssh,
            _ => {}
        }
    }

    /// 某一步的表单行。extra 为界面补充的只读行（磁盘简图、提示等）。
    pub fn tab_rows(&self, tab: usize, extra: &[String]) -> Vec<Row> {
        let static_rows = |lines: &[String]| {
            lines.iter().map(|l| Row { label: String::new(), value: l.clone(), kind: RowKind::Static }).collect::<Vec<_>>()
        };
        match tab {
            0 => vec![
                Row { label: "语言".into(), value: LANGS[self.lang].0.into(), kind: RowKind::Cycle },
                Row { label: "键盘".into(), value: KEYBOARDS[self.keyboard].into(), kind: RowKind::Cycle },
                Row { label: "时区".into(), value: TIMEZONES[self.tz].into(), kind: RowKind::Cycle },
            ],
            1 => {
                let mut v = vec![Row { label: "目标磁盘".into(), value: self.disk_desc(), kind: RowKind::Cycle }];
                v.extend(static_rows(extra));
                v
            }
            2 => {
                let mut v = vec![Row {
                    label: "磁盘加密".into(),
                    value: if self.encrypt { "开启 — LUKS2（口令 = 账户口令）" } else { "关闭" }.into(),
                    kind: RowKind::Cycle,
                }];
                v.extend(static_rows(extra));
                v
            }
            3 => vec![
                Row { label: "用户名".into(), value: self.user.clone(), kind: RowKind::Text },
                Row {
                    label: "账户口令".into(),
                    value: if self.password.is_empty() { "（未设置）".into() } else { "••••••".into() },
                    kind: RowKind::Secret,
                },
                Row { label: "主机名".into(), value: self.hostname.clone(), kind: RowKind::Text },
            ],
            4 => {
                let mut v = vec![Row { label: "网络".into(), value: self.net.label().into(), kind: RowKind::Cycle }];
                if self.net == NetChoice::Wifi {
                    v.push(Row { label: "Wi-Fi 名称".into(), value: self.ssid.clone(), kind: RowKind::Text });
                    v.push(Row {
                        label: "Wi-Fi 口令".into(),
                        value: if self.wpass.is_empty() { "（开放网络）".into() } else { "••••••".into() },
                        kind: RowKind::Secret,
                    });
                }
                v.push(Row {
                    label: "远程 SSH".into(),
                    value: if self.ssh { "启用" } else { "禁用" }.into(),
                    kind: RowKind::Toggle,
                });
                v
            }
            _ => Vec::new(),
        }
    }

    /// 提交前校验（界面层策略比 core 更严：加密时口令 ≥ 8 位）
    pub fn validate(&self) -> Vec<String> {
        let mut errs = Vec::new();
        if self.disks.is_empty() {
            errs.push("未找到可用磁盘".into());
        }
        if !is_valid_username(&self.user) {
            errs.push(format!("非法用户名: {}（需小写字母/下划线开头）", self.user));
        }
        if self.password.is_empty() {
            errs.push("账户口令不能为空".into());
        } else if self.encrypt && self.password.chars().count() < 8 {
            errs.push("加密口令（同账户口令）至少 8 位".into());
        }
        if self.hostname.trim().is_empty() || self.hostname.contains(' ') || self.hostname.len() > 64 {
            errs.push(format!("非法主机名: {}", self.hostname));
        }
        if self.net == NetChoice::Wifi && self.ssid.trim().is_empty() {
            errs.push("Wi-Fi 名称不能为空".into());
        }
        errs
    }

    /// 产出最终安装计划（v2 暂存环境固定 Alongside）
    pub fn build_plan(&self, stage_dev: Option<String>) -> Result<InstallPlan, String> {
        let errs = self.validate();
        if !errs.is_empty() {
            return Err(errs.join("；"));
        }
        let disk = self.selected_disk().ok_or("未选择目标磁盘")?.path.clone();
        let plan = InstallPlan {
            disk,
            mode: InstallMode::Alongside,
            encrypt: self.encrypt,
            account: Account {
                user: self.user.clone(),
                password: self.password.clone(),
                hostname: self.hostname.clone(),
                lang: self.lang_code().to_string(),
                keyboard: self.keyboard_name().to_string(),
                timezone: self.timezone_name().to_string(),
            },
            network: self.network(),
            ssh: self.ssh,
            stage_part: stage_dev,
            images_dir: self.images_dir.clone(),
        };
        plan.validate().map_err(|e| e.join("；"))?;
        Ok(plan)
    }

    pub fn summary_lines(&self) -> Vec<(String, String)> {
        vec![
            ("语言 / 键盘 / 时区".into(), format!("{} / {} / {}", LANGS[self.lang].0, self.keyboard_name(), self.timezone_name())),
            ("目标磁盘".into(), self.disk_desc()),
            ("安装模式".into(), "并存安装（保留 Windows）".into()),
            ("磁盘加密".into(), if self.encrypt { "LUKS2（口令 = 账户口令）" } else { "关闭" }.into()),
            ("账户".into(), format!("{} ****", self.user)),
            ("主机名".into(), self.hostname.clone()),
            ("网络".into(), match self.net {
                NetChoice::Wifi => format!("Wi-Fi {}", self.ssid),
                other => other.label().to_string(),
            }),
            ("远程 SSH".into(), if self.ssh { "启用" } else { "禁用" }.into()),
            ("载荷目录".into(), self.images_dir.clone()),
        ]
    }

    /// 摘要整段文本（日志/串口用；界面逐行渲染走 summary_lines）
    #[allow(dead_code)]
    pub fn summary_text(&self) -> String {
        self.summary_lines().iter().map(|(k, v)| format!("{k}：{v}\n")).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::FakeProbe;
    use aos_installer_core::partition::{DiskInfo, PartInfo, ESP_GUID, NAME_STAGE};

    fn disk() -> DiskInfo {
        DiskInfo {
            path: "/dev/vda".into(),
            size: 100 << 30,
            parts: vec![
                PartInfo { num: 1, start: 2048, size: 1_048_576, name: "EFI".into(), type_guid: ESP_GUID.into(), fstype: Some("vfat".into()) },
                PartInfo { num: 5, start: 60_000_000, size: 14_000_000, name: NAME_STAGE.into(), type_guid: "0fc63daf-8483-4772-8e79-3d69d8477de4".into(), fstype: Some("ext4".into()) },
            ],
        }
    }

    fn wizard() -> Wizard {
        Wizard::new(&FakeProbe::new(disk(), "/dev/vda5"))
    }

    #[test]
    fn defaults_from_probe() {
        let w = wizard();
        // 默认目标盘 = 暂存分区所在盘
        assert_eq!(w.selected_disk().unwrap().path, "/dev/vda");
        assert!(w.encrypt);
        // FakeProbe 无网卡 → 跳过网络
        assert_eq!(w.net, NetChoice::Skip);
        assert_eq!(w.lang_code(), "zh_CN.UTF-8");
        assert_eq!(w.keyboard_name(), "us");
        assert_eq!(w.timezone_name(), "Asia/Shanghai");
    }

    #[test]
    fn build_plan_fields() {
        let mut w = wizard();
        w.password = "long-enough-pw".into();
        w.net = NetChoice::Wifi;
        w.ssid = "home".into();
        w.wpass = "wifiPW".into();
        let p = w.build_plan(Some("/dev/vda5".into())).expect("应通过校验");
        assert_eq!(p.disk, "/dev/vda");
        assert_eq!(p.mode, InstallMode::Alongside);
        assert!(p.encrypt);
        assert_eq!(p.stage_part.as_deref(), Some("/dev/vda5"));
        assert_eq!(p.images_dir, "/images");
        assert_eq!(p.network, Network::Wifi { ssid: "home".into(), password: "wifiPW".into() });
        assert!(p.ssh);
    }

    #[test]
    fn validate_catches_bad_input() {
        let mut w = wizard();
        // 空口令
        assert!(w.validate().iter().any(|e| e.contains("口令")));
        // 加密 + 短口令
        w.password = "abc".into();
        assert!(w.validate().iter().any(|e| e.contains("8 位")));
        // 关加密后短口令可过
        w.encrypt = false;
        assert!(w.validate().is_empty(), "{:?}", w.validate());
        // 非法用户名
        w.user = "Amy".into();
        assert!(w.validate().iter().any(|e| e.contains("用户名")));
        // Wi-Fi 缺名称
        w.user = "amy".into();
        w.encrypt = true;
        w.password = "abcdefgh".into();
        w.net = NetChoice::Wifi;
        assert!(w.validate().iter().any(|e| e.contains("Wi-Fi")));
        assert!(w.build_plan(None).is_err());
    }

    #[test]
    fn cycle_dispatches_by_row_label() {
        let mut w = wizard();
        w.cycle(0, 0, 1);
        assert_eq!(w.lang, 1);
        w.cycle(0, 0, 1);
        assert_eq!(w.lang, 0); // 环绕
        w.cycle(2, 0, 1);
        assert!(!w.encrypt);
        // 默认无网卡 → Skip；Skip +1 → Wired → Wifi
        w.cycle(4, 0, 1);
        assert_eq!(w.net, NetChoice::Wired);
        w.cycle(4, 0, 1);
        assert_eq!(w.net, NetChoice::Wifi);
        // Wi-Fi 下多出行：SSH 行索引变为 3
        let rows = w.tab_rows(4, &[]);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[3].label, "远程 SSH");
        w.cycle(4, 3, 1);
        assert!(!w.ssh);
        w.cycle(4, 0, 1);
        assert_eq!(w.net, NetChoice::Skip);
        assert_eq!(w.tab_rows(4, &[]).len(), 2);
    }

    #[test]
    fn field_mapping_and_set() {
        let mut w = wizard();
        assert_eq!(w.field_at(3, 0), Some(Field::User));
        assert_eq!(w.field_at(3, 1), Some(Field::Password));
        assert_eq!(w.field_at(3, 2), Some(Field::Hostname));
        assert_eq!(w.field_at(0, 0), None);
        w.set_field(Field::User, "  amy  ".into());
        assert_eq!(w.user, "amy");
        w.set_field(Field::Password, "p w ".into());
        assert_eq!(w.password, "p w "); // 口令不去空格
        assert_eq!(w.field_value(Field::User), "amy");
    }

    #[test]
    fn summary_contains_key_decisions() {
        let mut w = wizard();
        w.password = "abcdefgh".into();
        let s = w.summary_text();
        assert!(s.contains("LUKS2"));
        assert!(s.contains("/dev/vda"));
        assert!(s.contains("并存安装"));
        assert!(s.contains("amy") || s.contains("aos"));
        let lines = w.summary_lines();
        assert_eq!(lines.len(), 9);
    }

    #[test]
    fn tab_rows_static_extra() {
        let w = wizard();
        let rows = w.tab_rows(1, &["map line1".into(), "map line2".into()]);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1].kind, RowKind::Static);
        assert_eq!(rows[1].value, "map line1");
    }
}
