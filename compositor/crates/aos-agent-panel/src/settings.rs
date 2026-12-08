//! 副驾设置持久化
//!
//! 面板是设置的所有者：每次点击先写 `~/.config/aos/copilot.json`（0600），
//! 再把同样的值通过 IPC 广播出去；`aos-agent-chat` 按策略执行。
//! 文件缺失或损坏时回落到默认值（不观察 / 每次询问 / 每日 2 元）。

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use aos_ipc::Request;
use serde_json::{json, Value};

/// 权限策略：每次询问 / 只读自动允许 / 全部拒绝
pub const PERMISSIONS: [&str; 3] = ["ask", "read-only", "deny"];
/// 预算可调范围（元）
const BUDGET_MIN: f64 = 0.0;
const BUDGET_MAX: f64 = 50.0;
/// 默认每日预算（元）
const BUDGET_DEFAULT: f64 = 2.0;

#[derive(Debug, Clone, PartialEq)]
pub struct CopilotSettings {
    pub observe: bool,
    /// ask | read-only | deny
    pub permissions: String,
    /// 每日预算上限（元），0 表示不限
    pub budget: f64,
}

impl Default for CopilotSettings {
    fn default() -> Self {
        Self {
            observe: false,
            permissions: "ask".to_string(),
            budget: BUDGET_DEFAULT,
        }
    }
}

pub fn config_path() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME") {
        if !dir.is_empty() {
            return Some(PathBuf::from(dir).join("aos/copilot.json"));
        }
    }
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(|home| PathBuf::from(home).join(".config/aos/copilot.json"))
}

pub fn load() -> CopilotSettings {
    let Some(text) = config_path().and_then(|path| fs::read_to_string(path).ok()) else {
        return CopilotSettings::default();
    };
    let Ok(root) = serde_json::from_str::<Value>(&text) else {
        return CopilotSettings::default();
    };
    let mut settings = CopilotSettings::default();
    settings.observe = root
        .get("observe")
        .and_then(Value::as_bool)
        .unwrap_or(settings.observe);
    if let Some(permissions) = root.get("permissions").and_then(Value::as_str) {
        if PERMISSIONS.contains(&permissions) {
            settings.permissions = permissions.to_string();
        }
    }
    if let Some(budget) = root.get("budget").and_then(Value::as_f64) {
        settings.budget = clamp_budget(budget);
    }
    settings
}

impl CopilotSettings {
    /// 原子写入：临时文件写完后改名，权限 0600
    pub fn save(&self) -> std::io::Result<()> {
        let Some(path) = config_path() else {
            return Err(std::io::Error::other("找不到 HOME，无法保存副驾设置"));
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let body = json!({
            "observe": self.observe,
            "permissions": self.permissions,
            "budget": self.budget,
        });
        let temp = path.with_extension("json.tmp");
        fs::write(&temp, serde_json::to_string_pretty(&body)?)?;
        fs::set_permissions(&temp, fs::Permissions::from_mode(0o600))?;
        fs::rename(&temp, &path)
    }

    /// 广播给合成器的请求（值完全一致，避免两端状态漂移）
    pub fn request(&self) -> Request {
        Request::CopilotSettings {
            observe: self.observe,
            permissions: self.permissions.clone(),
            budget: self.budget,
        }
    }

    /// 切换权限策略（非法值忽略）
    pub fn set_permissions(&mut self, permissions: &str) {
        if PERMISSIONS.contains(&permissions) {
            self.permissions = permissions.to_string();
        }
    }

    /// 预算步进 0.5 元，夹在 0–50 之间
    pub fn bump_budget(&mut self, delta: f64) {
        self.budget = clamp_budget((self.budget + delta).max(BUDGET_MIN));
    }

    /// 面板预算文案：不限 / ¥2.00 每天
    pub fn budget_label(&self, en: bool) -> String {
        if self.budget <= 0.0 {
            return if en {
                "no cap".to_string()
            } else {
                "不限".to_string()
            };
        }
        if en {
            format!("¥{:.2}/day", self.budget)
        } else {
            format!("¥{:.2}/天", self.budget)
        }
    }

}

fn clamp_budget(budget: f64) -> f64 {
    if !budget.is_finite() {
        return BUDGET_DEFAULT;
    }
    // 保留到分，避免浮点累积出 1.9999999
    ((budget.clamp(BUDGET_MIN, BUDGET_MAX)) * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_panel_contract() {
        let settings = CopilotSettings::default();
        assert!(!settings.observe);
        assert_eq!(settings.permissions, "ask");
        assert_eq!(settings.budget, 2.0);
        assert_eq!(settings.budget_label(false), "¥2.00/天");
    }

    #[test]
    fn invalid_permissions_ignored() {
        let mut settings = CopilotSettings::default();
        settings.set_permissions("allow-everything");
        assert_eq!(settings.permissions, "ask");
        settings.set_permissions("read-only");
        assert_eq!(settings.permissions, "read-only");
    }

    #[test]
    fn budget_steps_and_clamps() {
        let mut settings = CopilotSettings::default();
        settings.bump_budget(0.5);
        assert_eq!(settings.budget, 2.5);
        settings.bump_budget(-10.0);
        assert_eq!(settings.budget, 0.0);
        assert_eq!(settings.budget_label(false), "不限");
        settings.bump_budget(100.0);
        assert_eq!(settings.budget, 50.0);
    }

    #[test]
    fn request_carries_every_field() {
        let mut settings = CopilotSettings::default();
        settings.observe = true;
        settings.set_permissions("deny");
        settings.bump_budget(3.0);
        match settings.request() {
            Request::CopilotSettings {
                observe,
                permissions,
                budget,
            } => {
                assert!(observe);
                assert_eq!(permissions, "deny");
                assert_eq!(budget, 5.0);
            }
            other => panic!("意外的请求：{other:?}"),
        }
    }
}
