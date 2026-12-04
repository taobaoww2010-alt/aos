//! 无人值守参数：解析内核命令行 /proc/cmdline 中的 aos.* 参数（兼容 v1 参数集）。
//! 用于 QEMU 自动化验收与批量部署。

use crate::model::{Account, InstallMode, InstallPlan, Network};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unattend {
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

impl Unattend {
    pub fn parse(cmdline: &str) -> Self {
        let mut u = Self::default();
        for tok in cmdline.split_whitespace() {
            let Some((k, v)) = tok.split_once('=') else { continue };
            match k {
                "aos.disk" => u.disk = Some(v.into()),
                "aos.user" => u.user = Some(v.into()),
                "aos.password" => u.password = Some(v.into()),
                "aos.enc" => u.enc = Some(v.into()),
                "aos.hostname" => u.hostname = Some(v.into()),
                "aos.lang" => u.lang = Some(v.into()),
                "aos.keyboard" => u.keyboard = Some(v.into()),
                "aos.timezone" => u.timezone = Some(v.into()),
                "aos.net" => u.net = Some(v.into()),
                "aos.wifi_ssid" => u.wifi_ssid = Some(v.into()),
                "aos.wifi_pass" => u.wifi_pass = Some(v.into()),
                "aos.ssh" => u.ssh = Some(v.into()),
                "aos.stage" => u.stage = Some(v.into()),
                "aos.images" => u.images = Some(v.into()),
                _ => {}
            }
        }
        u
    }

    pub fn read_proc() -> Result<Option<Self>, String> {
        match std::fs::read_to_string("/proc/cmdline") {
            Ok(s) => {
                let u = Self::parse(&s);
                Ok(if u.disk.is_some() { Some(u) } else { None })
            }
            Err(_) => Ok(None),
        }
    }

    /// 转换为完整安装计划；缺必填项时报错（无人值守不做交互回退）。
    pub fn to_plan(&self) -> Result<InstallPlan, String> {
        let disk = self.disk.clone().ok_or("缺少 aos.disk")?;
        let user = self.user.clone().ok_or("缺少 aos.user")?;
        let password = self.password.clone().ok_or("缺少 aos.password")?;
        let encrypt = match self.enc.as_deref().unwrap_or("luks") {
            "luks" => true,
            "none" => false,
            other => return Err(format!("aos.enc 取值非法: {other}")),
        };
        let network = match self.net.as_deref().unwrap_or("skip") {
            "wired" => Network::Wired,
            "skip" => Network::Skip,
            "wifi" => Network::Wifi {
                ssid: self.wifi_ssid.clone().ok_or("aos.net=wifi 需要 aos.wifi_ssid")?,
                password: self.wifi_pass.clone().unwrap_or_default(),
            },
            other => return Err(format!("aos.net 取值非法: {other}")),
        };
        let plan = InstallPlan {
            disk,
            // 无人值守默认并存模式；整盘需显式 aos.mode
            mode: InstallMode::Alongside,
            encrypt,
            account: Account {
                user,
                password,
                hostname: self.hostname.clone().unwrap_or_else(|| "aos".into()),
                lang: self.lang.clone().unwrap_or_else(|| "zh_CN.UTF-8".into()),
                keyboard: self.keyboard.clone().unwrap_or_else(|| "us".into()),
                timezone: self.timezone.clone().unwrap_or_else(|| "Asia/Shanghai".into()),
            },
            network,
            ssh: self.ssh.as_deref() == Some("1") || self.ssh.as_deref() == Some("true"),
            stage_part: self.stage.clone(),
            images_dir: self.images.clone().unwrap_or_else(|| "/images".into()),
        };
        plan.validate().map_err(|e| e.join("; "))?;
        Ok(plan)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_all_params() {
        let u = Unattend::parse(
            "quiet loglevel=7 aos.disk=/dev/vda aos.user=amy aos.password=s3cret aos.enc=none \
             aos.net=wifi aos.wifi_ssid=home aos.wifi_pass=wifiPW aos.ssh=1 aos.stage=/dev/vda5 \
             aos.images=/mnt/stage/images aos.hostname=lab",
        );
        assert_eq!(u.disk.as_deref(), Some("/dev/vda"));
        assert_eq!(u.enc.as_deref(), Some("none"));
        let p = u.to_plan().unwrap();
        assert!(!p.encrypt);
        assert!(p.ssh);
        assert_eq!(p.network, Network::Wifi { ssid: "home".into(), password: "wifiPW".into() });
        assert_eq!(p.stage_part.as_deref(), Some("/dev/vda5"));
    }

    #[test]
    fn missing_required_errors() {
        let u = Unattend::parse("aos.disk=/dev/vda");
        assert!(u.to_plan().unwrap_err().contains("aos.user"));
    }

    #[test]
    fn defaults() {
        let u = Unattend::parse("aos.disk=/dev/vda aos.user=a aos.password=p");
        let p = u.to_plan().unwrap();
        assert!(p.encrypt);
        assert_eq!(p.network, Network::Skip);
        assert_eq!(p.images_dir, "/images");
    }

    #[test]
    fn invalid_enc_value() {
        let u = Unattend::parse("aos.disk=/dev/vda aos.user=a aos.password=p aos.enc=tpm");
        assert!(u.to_plan().unwrap_err().contains("aos.enc"));
    }
}
