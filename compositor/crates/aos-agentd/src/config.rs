//! `agents.json` 配置
//!
//! 结构：全局轮询基准间隔 + 一组智能体。每个智能体有自己的性格四轴
//! （兴趣 / 信任 / 节奏 / 风险）、关注话题与资讯源。
//!
//! 默认路径 `$XDG_CONFIG_HOME/aos/agents.json`，回退 `~/.config/aos/agents.json`；
//! 用户配置不存在时读镜像内置的 `/etc/aos/agents.json`；两者都没有才生成示例配置。

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::Deserialize;

/// 默认轮询基准间隔（秒）
const DEFAULT_POLL_SECONDS: u64 = 300;

#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    /// 轮询基准间隔，实际间隔再按每个智能体的 `rhythm` 缩放
    #[serde(default = "default_poll_seconds")]
    pub poll_seconds: u64,
    #[serde(default)]
    pub agents: Vec<AgentConfig>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AgentConfig {
    /// 稳定的机器标识，用作状态目录名
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub personality: Personality,
    /// 关注话题，命中越多相关性越高
    #[serde(default)]
    pub topics: Vec<String>,
    #[serde(default)]
    pub sources: Vec<SourceConfig>,
}

/// 性格四轴，全部归一化到 0..1
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(default)]
pub struct Personality {
    /// 兴趣：越高越愿意接收低相关资讯
    pub interest: f32,
    /// 信任：越高对来源信任度要求越严
    pub trust: f32,
    /// 节奏：越高轮询越频繁
    pub rhythm: f32,
    /// 风险：越高越容忍低信任来源与冲突
    pub risk: f32,
}

impl Default for Personality {
    fn default() -> Self {
        Self {
            interest: 0.5,
            trust: 0.5,
            rhythm: 0.5,
            risk: 0.2,
        }
    }
}

impl Personality {
    /// 把外部配置里的数值夹到 0..1，避免手写配置越界
    pub fn normalized(self) -> Self {
        Self {
            interest: self.interest.clamp(0.0, 1.0),
            trust: self.trust.clamp(0.0, 1.0),
            rhythm: self.rhythm.clamp(0.0, 1.0),
            risk: self.risk.clamp(0.0, 1.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    File,
    Http,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SourceConfig {
    pub name: String,
    /// 不写时按 `path` 是否为空推断
    #[serde(default)]
    pub kind: Option<SourceKind>,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub url: String,
    /// 来源信任度，0..1
    #[serde(default = "default_source_trust")]
    pub trust: f32,
}

impl SourceConfig {
    pub fn resolved_kind(&self) -> SourceKind {
        self.kind.unwrap_or(if self.path.trim().is_empty() {
            SourceKind::Http
        } else {
            SourceKind::File
        })
    }
}

fn default_poll_seconds() -> u64 {
    DEFAULT_POLL_SECONDS
}

fn default_source_trust() -> f32 {
    0.5
}

/// 默认配置路径
pub fn default_path() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME") {
        if !dir.is_empty() {
            return Ok(PathBuf::from(dir).join("aos").join("agents.json"));
        }
    }
    let home = std::env::var_os("HOME").context("HOME 未设置，无法定位配置目录")?;
    Ok(PathBuf::from(home)
        .join(".config")
        .join("aos")
        .join("agents.json"))
}

/// 镜像内置配置，用户配置不存在时使用
pub fn system_path() -> &'static Path {
    Path::new("/etc/aos/agents.json")
}

/// 选出实际使用的配置文件：用户配置 → 镜像内置 → 生成的示例
pub fn resolve(user_path: &Path, system_path: &Path) -> Result<PathBuf> {
    if user_path.exists() {
        return Ok(user_path.to_path_buf());
    }
    if system_path.exists() {
        tracing::info!(path = %system_path.display(), "用户配置不存在，使用镜像内置配置");
        return Ok(system_path.to_path_buf());
    }
    write_example(user_path)?;
    Ok(user_path.to_path_buf())
}

/// 读取配置
///
/// `allow_system_fallback` 仅对默认路径生效；显式 `--config` 不静默回退到镜像内置配置。
pub fn load_or_create(path: &Path, allow_system_fallback: bool) -> Result<Config> {
    let path = if allow_system_fallback {
        resolve(path, system_path())?
    } else {
        if !path.exists() {
            write_example(path)?;
        }
        path.to_path_buf()
    };
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("读取配置失败：{}", path.display()))?;
    let config: Config =
        serde_json::from_str(&text).with_context(|| format!("解析配置失败：{}", path.display()))?;
    config.validate()?;
    Ok(config)
}

impl Config {
    fn validate(&self) -> Result<()> {
        if self.poll_seconds == 0 {
            bail!("poll_seconds 必须大于 0");
        }
        for agent in &self.agents {
            if agent.id.is_empty()
                || !agent
                    .id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            {
                bail!("智能体 id 只能包含字母、数字、- 和 _：{:?}", agent.id);
            }
            if agent.id == "field" {
                bail!("智能体 id 不能是保留名 field");
            }
            for source in &agent.sources {
                if source.name.trim().is_empty() {
                    bail!("智能体 {} 存在没有 name 的资讯源", agent.id);
                }
                match source.resolved_kind() {
                    SourceKind::File if source.path.trim().is_empty() => {
                        bail!("智能体 {} 的 file 源 {} 缺少 path", agent.id, source.name);
                    }
                    SourceKind::Http if source.url.trim().is_empty() => {
                        bail!("智能体 {} 的 http 源 {} 缺少 url", agent.id, source.name);
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }
}

fn write_example(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("创建配置目录失败：{}", parent.display()))?;
    }
    std::fs::write(path, EXAMPLE)
        .with_context(|| format!("写入示例配置失败：{}", path.display()))?;
    tracing::info!(path = %path.display(), "已生成示例配置");
    Ok(())
}

const EXAMPLE: &str = r#"{
  "poll_seconds": 300,
  "agents": [
    {
      "id": "atlas",
      "name": "ATLAS",
      "role": "orchestrator",
      "personality": { "interest": 0.8, "trust": 0.6, "rhythm": 0.7, "risk": 0.3 },
      "topics": ["系统", "kernel", "wayland", "rust"],
      "sources": [
        { "name": "local-notes", "kind": "file", "path": "/etc/aos/agents/notes.txt", "trust": 0.9 }
      ]
    },
    {
      "id": "scout",
      "name": "SCOUT",
      "role": "researcher",
      "personality": { "interest": 0.4, "trust": 0.9, "rhythm": 0.5, "risk": 0.1 },
      "topics": ["安全", "漏洞", "cve", "供应链"],
      "sources": [
        { "name": "feeds", "kind": "http", "url": "https://example.com/security.xml", "trust": 0.8 }
      ]
    },
    {
      "id": "maker",
      "name": "MAKER",
      "role": "builder",
      "personality": { "interest": 0.6, "trust": 0.5, "rhythm": 0.4, "risk": 0.5 },
      "topics": ["工具", "编译", "性能", "设计"],
      "sources": [
        { "name": "local-notes", "kind": "file", "path": "/etc/aos/agents/notes.txt", "trust": 0.6 }
      ]
    }
  ]
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Config {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn 解析最小配置并补默认值() {
        let config = parse(r#"{"agents":[{"id":"a","name":"A"}]}"#);
        assert_eq!(config.poll_seconds, DEFAULT_POLL_SECONDS);
        let agent = &config.agents[0];
        assert_eq!(agent.personality.interest, 0.5);
        assert!(agent.sources.is_empty());
        config.validate().unwrap();
    }

    #[test]
    fn 资讯源类型可推断() {
        let config = parse(
            r#"{"agents":[{"id":"a","name":"A","sources":[
                {"name":"f","path":"/tmp/x"},
                {"name":"h","url":"http://x"}
            ]}]}"#,
        );
        assert_eq!(
            config.agents[0].sources[0].resolved_kind(),
            SourceKind::File
        );
        assert_eq!(
            config.agents[0].sources[1].resolved_kind(),
            SourceKind::Http
        );
        config.validate().unwrap();
    }

    #[test]
    fn 拒绝非法_id_与缺字段的源() {
        let bad_id = parse(r#"{"agents":[{"id":"a/b","name":"A"}]}"#);
        assert!(bad_id.validate().is_err());

        let missing_path =
            parse(r#"{"agents":[{"id":"a","name":"A","sources":[{"name":"f","kind":"file"}]}]}"#);
        assert!(missing_path.validate().is_err());

        let missing_url =
            parse(r#"{"agents":[{"id":"a","name":"A","sources":[{"name":"h","kind":"http"}]}]}"#);
        assert!(missing_url.validate().is_err());
    }

    #[test]
    fn 性格数值被夹到单位区间() {
        let p = Personality {
            interest: 2.0,
            trust: -1.0,
            rhythm: 0.5,
            risk: 9.0,
        }
        .normalized();
        assert_eq!(p.interest, 1.0);
        assert_eq!(p.trust, 0.0);
        assert_eq!(p.risk, 1.0);
    }

    #[test]
    fn 配置优先级_用户_内置_示例() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("aos-agentd-config-{}-{nanos}", std::process::id()));
        let user = dir.join("user.json");
        let system = dir.join("system.json");

        // 都没有 → 生成示例到用户路径
        let resolved = resolve(&user, &system).unwrap();
        assert_eq!(resolved, user);
        assert!(user.exists());

        // 用户缺失、内置存在 → 用内置
        std::fs::write(&system, "{}").unwrap();
        let resolved = resolve(&dir.join("missing.json"), &system).unwrap();
        assert_eq!(resolved, system);

        // 用户存在 → 用户优先
        std::fs::write(&user, "{}").unwrap();
        let resolved = resolve(&user, &system).unwrap();
        assert_eq!(resolved, user);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
