use serde::{Deserialize, Serialize};

/// 安装模式。v2 中 winboot 只能运行在 Windows 上，因此：
/// - Alongside：目标盘即 Windows 所在盘，复用现有 ESP，只动空闲区；
/// - EraseDisk：仅限非系统盘（winboot 负责拦截系统盘选择），整盘重建。
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallMode {
    Alongside,
    EraseDisk,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub user: String,
    pub password: String,
    pub hostname: String,
    pub lang: String,
    pub keyboard: String,
    pub timezone: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum Network {
    Wired,
    Wifi { ssid: String, password: String },
    Skip,
}

/// 完整安装计划：setup 向导的最终产物，也是无人值守模式的解析目标。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct InstallPlan {
    /// 目标磁盘设备路径，如 /dev/nvme0n1
    pub disk: String,
    pub mode: InstallMode,
    /// LUKS 全盘加密。Alongside 模式允许 false（基线 B）。
    pub encrypt: bool,
    pub account: Account,
    pub network: Network,
    pub ssh: bool,
    /// 暂存分区设备路径（winboot 写入的 AOSSTAGE），EraseDisk 下为 None
    pub stage_part: Option<String>,
    /// 载荷目录（含 root.img.zst / boot.tar.zst / esp.tar.zst / SHA256SUMS）
    pub images_dir: String,
}

impl InstallPlan {
    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut errs = Vec::new();
        if !self.disk.starts_with("/dev/") {
            errs.push(format!("非法磁盘路径: {}", self.disk));
        }
        if !is_valid_username(&self.account.user) {
            errs.push(format!("非法用户名: {}", self.account.user));
        }
        if self.account.password.is_empty() {
            errs.push("账户口令不能为空".into());
        }
        if self.encrypt && self.account.password.trim_end_matches(['\n', '\r']).is_empty() {
            errs.push("LUKS 口令不能为空".into());
        }
        if self.account.hostname.is_empty() {
            errs.push("主机名不能为空".into());
        }
        if self.images_dir.is_empty() {
            errs.push("载荷目录未设置".into());
        }
        // stage_part 允许为 None：setup 运行时按 AOSSTAGE 标签自动定位暂存分区
        if errs.is_empty() {
            Ok(())
        } else {
            Err(errs)
        }
    }
}

pub fn is_valid_username(u: &str) -> bool {
    let mut chars = u.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_lowercase() || c == '_')
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-'))
        && u.len() <= 32
}

/// build-staging.sh 产出的暂存包清单（staging.json）。
/// winboot 与 setup 都以它为准，禁止在代码中硬编码大小/哈希（v1 教训）。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct StagingManifest {
    pub version: String,
    /// 载荷内核版本（Fedora 官方签名）
    pub kernel: String,
    /// 暂存 ext4 文件系统镜像 aos-stage.img 的字节数（winboot 直写分区用）
    pub stage_img_bytes: u64,
    pub stage_img_sha256: String,
    /// root.img.zst 解压后的根文件系统所需最小空间（含扩容余量）
    pub root_min_bytes: u64,
    /// AOSBOOT 分区大小建议值
    pub boot_bytes: u64,
    /// 载荷三件套，setup 端二次校验
    pub files: Vec<FileEntry>,
    pub built_at: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub sha256: String,
    pub size: u64,
}

impl StagingManifest {
    pub fn from_json(s: &str) -> Result<Self, String> {
        serde_json::from_str(s).map_err(|e| format!("staging.json 解析失败: {e}"))
    }

    /// winboot 需要在磁盘末尾切出的总空间 = 暂存分区 + AOSBOOT + 最小根分区
    pub fn required_bytes(&self) -> u64 {
        self.stage_img_bytes + self.boot_bytes + self.root_min_bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> InstallPlan {
        InstallPlan {
            disk: "/dev/vda".into(),
            mode: InstallMode::Alongside,
            encrypt: true,
            account: Account {
                user: "amy".into(),
                password: "pw".into(),
                hostname: "aos-test".into(),
                lang: "zh_CN.UTF-8".into(),
                keyboard: "us".into(),
                timezone: "Asia/Shanghai".into(),
            },
            network: Network::Skip,
            ssh: false,
            stage_part: Some("/dev/vda5".into()),
            images_dir: "/images".into(),
        }
    }

    #[test]
    fn validate_ok() {
        assert_eq!(plan().validate(), Ok(()));
    }

    #[test]
    fn validate_rejects_bad_input() {
        let mut p = plan();
        p.account.user = "1bad".into();
        p.account.password = String::new();
        let errs = p.validate().unwrap_err();
        assert!(errs.iter().any(|e| e.contains("用户名")));
        assert!(errs.iter().any(|e| e.contains("口令")));
    }

    #[test]
    fn manifest_roundtrip_and_required() {
        let m = StagingManifest {
            version: "1.2".into(),
            kernel: "6.17.5-300.fc44.x86_64".into(),
            stage_img_bytes: 7 << 30,
            stage_img_sha256: "ab".into(),
            root_min_bytes: 20 << 30,
            boot_bytes: 1 << 30,
            files: vec![FileEntry { name: "root.img.zst".into(), sha256: "cd".into(), size: 1 }],
            built_at: "2026-11-30T00:00:00+08:00".into(),
        };
        let j = serde_json::to_string(&m).unwrap();
        assert_eq!(StagingManifest::from_json(&j).unwrap(), m);
        assert_eq!(m.required_bytes(), (7 << 30) + (1 << 30) + (20 << 30));
    }

    #[test]
    fn username_rules() {
        assert!(is_valid_username("amy"));
        assert!(is_valid_username("_sys2"));
        assert!(!is_valid_username("Amy"));
        assert!(!is_valid_username("a b"));
        assert!(!is_valid_username(""));
    }
}
