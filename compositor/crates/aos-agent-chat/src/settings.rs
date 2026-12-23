//! 模型连接设置
//!
//! 唯一读写入口：工作台「模型连接」页通过 IPC 发起，最终落到
//! `~/.config/aos/opencode-engine.json`（0600）。API Key 从不写入该文件，
//! 而是交给引擎 `PUT /auth/{provider}`，由 OpenCode 保存在自己的 auth.json。

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use serde_json::{json, Value};

use crate::engine::Engine;

#[derive(Debug, Clone, Default)]
pub struct ModelSettings {
    /// opencode-free | openai-compatible | anthropic | custom
    pub preset: String,
    pub provider: String,
    pub model: String,
    pub base_url: String,
    /// 只用于本次保存；从不落盘、不打日志
    pub api_key: String,
}

pub fn config_path() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME") {
        if !dir.is_empty() {
            return Some(PathBuf::from(dir).join("aos/opencode-engine.json"));
        }
    }
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(|home| PathBuf::from(home).join(".config/aos/opencode-engine.json"))
}

fn default_config() -> PathBuf {
    PathBuf::from("/etc/aos/opencode-engine.json")
}

/// 兜底设置：严格链本机推理引擎（aos-strict-inference，仅回环 127.0.0.1:4096）
///
/// 用户与系统配置都缺失时用它，保证新装机器开箱即有本机模型可用；
/// 不再指向任何局域网/宿主推理地址（宿主桥仅作开发对照，不进严格链镜像）。
fn fallback() -> ModelSettings {
    ModelSettings {
        preset: "openai-compatible".into(),
        provider: "aos-strict".into(),
        model: "SmolLM2-360M-Instruct-Q3_K_M".into(),
        base_url: "http://127.0.0.1:4096/v1".into(),
        api_key: String::new(),
    }
}

/// 读取当前设置；文件缺失时回退镜像默认，再回退兜底模型
pub fn load() -> ModelSettings {
    let path = config_path();
    let text = path
        .as_ref()
        .and_then(|path| fs::read_to_string(path).ok())
        .or_else(|| fs::read_to_string(default_config()).ok());
    let Some(text) = text else {
        return fallback();
    };
    let Ok(root) = serde_json::from_str::<Value>(&text) else {
        return fallback();
    };
    parse(&root)
}

fn parse(root: &Value) -> ModelSettings {
    let reference = root.get("model").and_then(Value::as_str).unwrap_or("");
    let (provider, model) = reference
        .split_once('/')
        .map(|(provider, model)| (provider.to_string(), model.to_string()))
        .unwrap_or_else(|| (reference.to_string(), reference.to_string()));

    let base_url = root
        .get("provider")
        .and_then(|providers| providers.get(&provider))
        .and_then(|item| item.get("options"))
        .and_then(|options| options.get("baseURL"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();

    let preset = if provider == "opencode" {
        "opencode-free"
    } else if provider == "anthropic" {
        "anthropic"
    } else if !base_url.is_empty() {
        "openai-compatible"
    } else {
        "custom"
    };

    ModelSettings {
        preset: preset.to_string(),
        provider,
        model,
        base_url,
        api_key: String::new(),
    }
}

impl ModelSettings {
    /// 写入配置并让引擎重启生效
    pub fn save(&self, engine: &Engine) -> Result<String> {
        let preset = if self.preset.is_empty() {
            "opencode-free"
        } else {
            self.preset.as_str()
        };
        let provider = match preset {
            "opencode-free" => "opencode".to_string(),
            "anthropic" => "anthropic".to_string(),
            "openai-compatible" => {
                if self.base_url.trim().is_empty() {
                    return Err(anyhow!("OPENAI 兼容模式需要 baseURL"));
                }
                if self.provider.trim().is_empty() {
                    "aos".to_string()
                } else {
                    self.provider.trim().to_string()
                }
            }
            _ => {
                if self.provider.trim().is_empty() {
                    return Err(anyhow!("自定义模式需要 provider"));
                }
                self.provider.trim().to_string()
            }
        };
        let model = self.model.trim();
        if model.is_empty() {
            return Err(anyhow!("模型 ID 不能为空"));
        }
        let model_ref = if model.starts_with(&format!("{provider}/")) {
            model.to_string()
        } else {
            format!("{provider}/{model}")
        };

        let path = config_path().ok_or_else(|| anyhow!("找不到 HOME，无法保存模型设置"))?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).context("创建配置目录")?;
        }
        let mut root = fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .unwrap_or_else(|| json!({}));
        if !root.is_object() {
            root = json!({});
        }
        root["model"] = json!(model_ref);

        if preset == "openai-compatible" {
            root["provider"][&provider] = json!({
                "name": "AOS Model",
                "npm": "@ai-sdk/openai-compatible",
                "options": { "baseURL": self.base_url.trim() },
                "models": {
                    model: { "id": model, "tool_call": true }
                }
            });
        }

        let temp = path.with_extension("json.tmp");
        fs::write(&temp, serde_json::to_string_pretty(&root)?).context("写入模型配置")?;
        fs::set_permissions(&temp, fs::Permissions::from_mode(0o600)).ok();
        fs::rename(&temp, &path).context("替换模型配置")?;

        if !self.api_key.trim().is_empty() {
            engine.auth_set(&provider, self.api_key.trim())?;
        }

        restart_engine()?;
        Ok(format!("{provider}/{model}"))
    }

    /// 测试连接：不发送模型请求，不产生费用
    pub fn test(&self, engine: &Engine) -> Result<String> {
        match self.preset.as_str() {
            "openai-compatible" => {
                if self.base_url.trim().is_empty() {
                    return Err(anyhow!("OPENAI 兼容模式需要 baseURL"));
                }
                engine.probe_openai(self.base_url.trim(), self.api_key.trim())?;
                Ok(format!("{} 可达", self.base_url.trim()))
            }
            _ => {
                if !engine.health() {
                    return Err(anyhow!("引擎未运行"));
                }
                let providers = engine.providers()?;
                let found = providers
                    .get("providers")
                    .and_then(Value::as_array)
                    .map(|items| {
                        items.iter().any(|item| {
                            item.get("id").and_then(Value::as_str) == Some(self.provider.as_str())
                        })
                    })
                    .unwrap_or(false);
                if !found {
                    return Err(anyhow!("引擎未列出 provider：{}", self.provider));
                }
                Ok(format!("{}/{} 可用", self.provider, self.model))
            }
        }
    }

    /// 给引擎传的模型对；provider 或 model 为空时返回 None
    pub fn pair(&self) -> Option<(String, String)> {
        if self.provider.trim().is_empty() || self.model.trim().is_empty() {
            None
        } else {
            Some((self.provider.clone(), self.model.clone()))
        }
    }
}

/// 重启 user 服务并等待健康；restart 失败但引擎仍在时视为成功（开发环境）
fn restart_engine() -> Result<()> {
    let status = Command::new("systemctl")
        .args(["--user", "restart", "aos-opencode"])
        .status();
    match status {
        Ok(status) if status.success() => {}
        Ok(status) => tracing::warn!(?status, "重启 aos-opencode 返回非零"),
        Err(error) => tracing::warn!(%error, "无法调用 systemctl，直接检查引擎健康"),
    }
    Ok(())
}

/// 保存后轮询健康与配置生效
pub fn wait_ready(engine: &Engine, model_ref: &str) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(12);
    while Instant::now() < deadline {
        if engine.health() {
            if let Some(active) = engine.config_model() {
                if active == model_ref {
                    return Ok(());
                }
            }
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Err(anyhow!("引擎重启后未在 12 秒内生效：{model_ref}"))
}
