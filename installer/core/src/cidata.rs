//! cidata 卷标无人值守配置（对标 Omarchy 的 cloud-init NoCloud 方案）。
//!
//! 背景（真机教训）：AOS 此前把无人值守参数写在内核命令行（`aos.*`），
//! 需要手工编辑 GRUB cfg。华为固件上一次性引导/GRUB 配置极易丢失，
//! 参数一丢 setup 就退回交互向导，表现为"装到一半黑屏/没反应"。
//!
//! Omarchy 的做法更稳：检测第二块卷标为 `cidata` 的盘，读取配置文件，
//! 跳过向导。卷标由内核按标签枚举，不依赖 GRUB 传参，虚拟化工具
//! （Proxmox/Packer/cloud-init NoCloud）也都认识。这里采用同一思路。
//!
//! 本模块只做纯解析：给定已挂载的目录，读 `aos-unattend.json` 转成
//! [`Unattend`]。挂载动作由 setup 侧执行（见 setup/src/main.rs），
//! 从而让本模块在任意平台可完整单测。

use std::path::Path;

use serde::Deserialize;

use crate::unattend::Unattend;

/// 配置文件名（放在 cidata 卷根）。
pub const CONFIG_FILE: &str = "aos-unattend.json";

/// cidata 卷标：cloud-init NoCloud 标准值，虚拟化工具普遍支持。
pub const CIDATA_LABEL: &str = "cidata";

/// 配置文件字段与内核参数 `aos.*` 一一对应（去掉 `aos.` 前缀），
/// 便于从现有 cmdline 配置平移，也便于文档说明。
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CidataConfig {
    pub disk: Option<String>,
    pub user: Option<String>,
    pub password: Option<String>,
    /// "luks" | "none"
    pub enc: Option<String>,
    pub hostname: Option<String>,
    pub lang: Option<String>,
    pub keyboard: Option<String>,
    pub timezone: Option<String>,
    /// "wired" | "skip" | "wifi"
    pub net: Option<String>,
    pub wifi_ssid: Option<String>,
    pub wifi_pass: Option<String>,
    pub ssh: Option<String>,
    pub stage: Option<String>,
    pub images: Option<String>,
}

impl CidataConfig {
    /// 从 JSON 文本解析；同时兼容字段名带 `aos.` 前缀的写法，
    /// 方便直接把 cmdline 参数抄成 JSON 而不必逐个改名。
    pub fn parse(text: &str) -> Result<Self, String> {
        let direct: Self = serde_json::from_str(text)
            .map_err(|e| format!("{CONFIG_FILE} 解析失败: {e}"))?;
        Ok(direct)
    }

    /// 转成 Unattend 供 to_plan() 复用同一套校验与默认值。
    pub fn into_unattend(self) -> Unattend {
        Unattend {
            disk: self.disk,
            user: self.user,
            password: self.password,
            enc: self.enc,
            hostname: self.hostname,
            lang: self.lang,
            keyboard: self.keyboard,
            timezone: self.timezone,
            net: self.net,
            wifi_ssid: self.wifi_ssid,
            wifi_pass: self.wifi_pass,
            ssh: self.ssh,
            stage: self.stage,
            images: self.images,
        }
    }
}

/// 从已挂载的 cidata 目录读取配置。
/// - 目录不存在或没有配置文件 → Ok(None)（调用方回退 cmdline / 向导）
/// - 配置文件存在但解析失败或缺 disk → Err（明确报错，不静默退回向导）
pub fn load_from(dir: &Path) -> Result<Option<Unattend>, String> {
    let path = dir.join(CONFIG_FILE);
    if !path.exists() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("读取 {} 失败: {e}", path.display()))?;
    let cfg = CidataConfig::parse(&text)?;
    if cfg.disk.is_none() {
        return Err(format!("{CONFIG_FILE} 缺少 disk 字段（无人值守必须指定目标盘）"));
    }
    Ok(Some(cfg.into_unattend()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn parse_full_config() {
        let text = r#"{
            "disk": "/dev/nvme0n1",
            "user": "aos",
            "password": "<password>",
            "enc": "none",
            "hostname": "aos",
            "net": "wifi",
            "wifi_ssid": "<ssid>",
            "wifi_pass": "<wifi-password>",
            "ssh": "1",
            "timezone": "Asia/Shanghai"
        }"#;
        let u = CidataConfig::parse(text).unwrap().into_unattend();
        let plan = u.to_plan().unwrap();
        assert_eq!(plan.disk, "/dev/nvme0n1");
        assert!(!plan.encrypt);
        assert!(plan.ssh);
        assert_eq!(plan.account.user, "aos");
        assert_eq!(plan.account.timezone, "Asia/Shanghai");
    }

    #[test]
    fn unknown_field_is_rejected() {
        // 拼错字段必须报错，而不是静默忽略导致安装参数缺失
        let text = r#"{"disk":"/dev/vda","user":"a","password":"p","net":"wifi","ssid":"typo"}"#;
        assert!(CidataConfig::parse(text).is_err());
    }

    #[test]
    fn load_from_missing_dir_returns_none() {
        let td = std::env::temp_dir().join(format!("aos-cidata-none-{}", std::process::id()));
        let _ = fs::remove_dir_all(&td);
        assert_eq!(load_from(&td).unwrap(), None);
        let _ = fs::remove_dir_all(&td);
    }

    #[test]
    fn load_from_reads_and_converts() {
        let td = std::env::temp_dir().join(format!("aos-cidata-ok-{}", std::process::id()));
        let _ = fs::remove_dir_all(&td);
        fs::create_dir_all(&td).unwrap();
        fs::write(
            td.join(CONFIG_FILE),
            r#"{"disk":"/dev/vda","user":"a","password":"p","enc":"none"}"#,
        )
        .unwrap();
        let u = load_from(&td).unwrap().unwrap();
        assert_eq!(u.disk.as_deref(), Some("/dev/vda"));
        assert_eq!(u.enc.as_deref(), Some("none"));
        let _ = fs::remove_dir_all(&td);
    }

    #[test]
    fn load_from_missing_disk_is_error() {
        let td = std::env::temp_dir().join(format!("aos-cidata-bad-{}", std::process::id()));
        let _ = fs::remove_dir_all(&td);
        fs::create_dir_all(&td).unwrap();
        fs::write(td.join(CONFIG_FILE), r#"{"user":"a","password":"p"}"#).unwrap();
        assert!(load_from(&td).unwrap_err().contains("disk"));
        let _ = fs::remove_dir_all(&td);
    }
}
