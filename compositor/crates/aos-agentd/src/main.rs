//! AOS 智能体资讯守护进程（v0）
//!
//! 职责：定时抓取各智能体配置的资讯源，按人格筛选后把「接受」的条目
//! 追加到各自的知识库，并写出一份 UI 可读的现场快照。
//!
//! 本版本没有 UI、不接 IPC，只产出：
//! - `<state>/agents/<id>/knowledge.jsonl`：接受的知识条目
//! - `<state>/agents/field.json`：所有智能体的状态快照
//! - `<state>/agents/usage.json`：本机 Agent CLI 的安装状态与用量
//!
//! 用法：
//! ```text
//! aos-agentd [--config PATH] [--state-dir PATH] [--once]
//!            [--usage] [--install ID]
//! ```

mod config;
mod distill;
mod feed;
mod score;
mod store;
mod usage;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use tracing::{debug, info, warn};
use tracing_subscriber::EnvFilter;

use crate::config::{AgentConfig, Personality, SourceConfig, SourceKind};
use crate::score::Verdict;
use crate::store::{AgentStore, FieldAgent};

/// 主循环节拍
const TICK: Duration = Duration::from_secs(1);
/// 用量快照刷新间隔
const USAGE_INTERVAL: Duration = Duration::from_secs(60);
/// 单源单轮最多处理条目数
const MAX_ITEMS_PER_SOURCE: usize = 200;

fn main() -> Result<()> {
    init_logging();
    let args = Args::parse()?;

    if let Some(id) = &args.install {
        usage::install(id)?;
        return Ok(());
    }
    if let Some(name) = &args.approve_skill {
        // 人工确认：写下 APPROVED 标记并提升为 Active（门② 的唯一开闸方式）
        distill::approve(&args.state_dir, name)?;
        let skill = distill::promote(&args.state_dir, name)?;
        println!("已确认并提升：{}（status={:?}）", skill.name, skill.status);
        return Ok(());
    }
    if args.usage {
        let report = usage::refresh(&args.state_dir)?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    let config_path = match &args.config {
        Some(path) => path.clone(),
        None => config::default_path()?,
    };
    info!(
        config = %config_path.display(),
        state = %args.state_dir.display(),
        once = args.once,
        "aos-agentd 启动"
    );
    run(args, config_path)
}

fn init_logging() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .init();
}

struct Args {
    /// 显式 `--config`；为空时用默认路径，并允许回退到镜像内置配置
    config: Option<PathBuf>,
    state_dir: PathBuf,
    once: bool,
    /// 只输出一次本地 Agent 用量
    usage: bool,
    /// 懒安装某个 Agent CLI
    install: Option<String>,
    /// 人工确认某个 skill 草稿（写 APPROVED 并提升为 Active）
    approve_skill: Option<String>,
}

impl Args {
    fn parse() -> Result<Self> {
        let mut config = None;
        let mut state_dir = None;
        let mut once = false;
        let mut usage = false;
        let mut install = None;
        let mut approve_skill = None;
        let mut args = std::env::args().skip(1);

        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--config" => {
                    config = Some(PathBuf::from(args.next().context("--config 缺少路径参数")?));
                }
                "--state-dir" => {
                    state_dir = Some(PathBuf::from(
                        args.next().context("--state-dir 缺少路径参数")?,
                    ));
                }
                "--once" => once = true,
                "--usage" => usage = true,
                "--install" => {
                    install = Some(args.next().context("--install 缺少 Agent 标识")?);
                }
                "--approve-skill" => {
                    approve_skill = Some(args.next().context("--approve-skill 缺少 skill 名")?);
                }
                "-h" | "--help" => {
                    print_usage();
                    std::process::exit(0);
                }
                other => bail!("未知参数：{other}（--help 查看用法）"),
            }
        }

        Ok(Self {
            config,
            state_dir: state_dir.unwrap_or(default_state_dir()?),
            once,
            usage,
            install,
            approve_skill,
        })
    }
}

fn print_usage() {
    println!(
        "aos-agentd {}\n\n\
         用法：aos-agentd [--config PATH] [--state-dir PATH] [--once]\n\
         \x20      aos-agentd --usage\n\
         \x20      aos-agentd --install <{}>\n\
         \x20      aos-agentd --approve-skill <NAME>\n\n\
         \x20 --config        智能体配置（默认 $XDG_CONFIG_HOME/aos/agents.json）\n\
         \x20 --state-dir     知识库与快照目录（默认 $XDG_STATE_HOME/aos）\n\
         \x20 --once          只跑一轮摄入后退出\n\
         \x20 --usage         探测本机 Agent CLI 用量并输出 JSON（同时写 usage.json）\n\
         \x20 --install       懒安装 Agent CLI（需要联网，优先 npm，其次 mise）\n\
         \x20 --approve-skill 人工确认某个 skill 草稿（写 APPROVED 并提升为 Active）",
        env!("CARGO_PKG_VERSION"),
        usage::provider_help()
    );
}

/// 知识/心智状态目录：`$XDG_STATE_HOME/aos`，回退 `$HOME/.local/state/aos`。
///
/// 口径由 `aos_ipc::mind::knowledge_state_dir()` 统一（与 `aos-agent-chat`、
/// `aos-comp` 同一个目录）；意志账本在 `/var/lib/aos`，由 [`will_dir`] 单独解析。
fn default_state_dir() -> Result<PathBuf> {
    let dir = aos_ipc::mind::knowledge_state_dir();
    // 只在没有任何环境变量可依据时才会落到 /tmp/aos（异常环境），此处提示
    if std::env::var_os("XDG_STATE_HOME").is_none() && std::env::var_os("HOME").is_none() {
        bail!("XDG_STATE_HOME 与 HOME 都未设置，无法定位状态目录");
    }
    Ok(dir)
}

/// 运行时状态：知识库 + 本轮统计 + 下次到期时间
struct AgentRuntime {
    store: AgentStore,
    stats: Stats,
    next_due: Instant,
    /// 知识库目录；每轮重新载入，才能看到对话进程新沉淀的条目
    state_dir: std::path::PathBuf,
}

#[derive(Debug, Default)]
struct Stats {
    added: usize,
    duplicates: usize,
    quarantined: usize,
    conflicts: usize,
    last_item: String,
    last_fetch: String,
}

fn run(args: Args, config_path: PathBuf) -> Result<()> {
    let allow_system_fallback = args.config.is_none();
    let config = config::load_or_create(&config_path, allow_system_fallback)?;
    if config.agents.is_empty() {
        warn!("配置里没有智能体，仅生成空快照");
    }
    match usage::selected_agent() {
        Some(agent) => info!(agent = %agent, "首启向导选择的 Agent"),
        None => info!("首启向导尚未选择 Agent"),
    }

    let mut runtimes = Vec::with_capacity(config.agents.len());
    for agent in &config.agents {
        let store = AgentStore::load(&args.state_dir, &agent.id)?;
        let interval = poll_interval(agent.personality.normalized(), config.poll_seconds);
        info!(
            agent = %agent.id,
            sources = agent.sources.len(),
            interval_secs = interval.as_secs(),
            knowledge = store.len(),
            "智能体载入"
        );
        runtimes.push(AgentRuntime {
            store,
            stats: Stats::default(),
            next_due: Instant::now(),
            state_dir: args.state_dir.clone(),
        });
    }

    // 启动即写一次快照与用量，UI 不必等第一轮抓取
    write_snapshot(&args.state_dir, &config.agents, &runtimes)?;
    refresh_usage(&args.state_dir);

    if args.once {
        for (agent, runtime) in config.agents.iter().zip(runtimes.iter_mut()) {
            ingest_agent(agent, runtime);
        }
        write_snapshot(&args.state_dir, &config.agents, &runtimes)?;
        refresh_usage(&args.state_dir);
        refresh_distill(&args.state_dir);
        return Ok(());
    }

    let mut next_usage = Instant::now() + USAGE_INTERVAL;
    loop {
        let now = Instant::now();
        let mut dirty = false;
        for (agent, runtime) in config.agents.iter().zip(runtimes.iter_mut()) {
            if now >= runtime.next_due {
                ingest_agent(agent, runtime);
                runtime.next_due = Instant::now()
                    + poll_interval(agent.personality.normalized(), config.poll_seconds);
                dirty = true;
            }
        }
        if dirty {
            write_snapshot(&args.state_dir, &config.agents, &runtimes)?;
            refresh_distill(&args.state_dir);
        }
        if now >= next_usage {
            refresh_usage(&args.state_dir);
            next_usage = Instant::now() + USAGE_INTERVAL;
        }
        std::thread::sleep(TICK);
    }
}

/// 更新用量快照；失败只记日志，不影响资讯摄入
fn refresh_usage(state_dir: &Path) {
    match usage::refresh(state_dir) {
        Ok(report) => {
            if let Some(agent) = report.focus() {
                debug!(
                    selected = %report.selected,
                    agent = %agent.id,
                    installed = agent.installed,
                    tokens = agent.tokens,
                    "用量快照已更新"
                );
            }
        }
        Err(error) => warn!(%error, "更新用量快照失败"),
    }
}

/// 意志账本目录；生产为 `/var/lib/aos`，`AOS_WILL_DIR` 可覆盖（容器/测试）
fn will_dir() -> PathBuf {
    std::env::var_os("AOS_WILL_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(aos_ipc::will::DEFAULT_STATE_DIR))
}

/// 增量归纳：读 `will.jsonl` → 经验与 skill 草稿。
///
/// 失败只记日志，绝不影响资讯摄入（与 `refresh_usage` 同策略）。
fn refresh_distill(state_dir: &Path) {
    let ledger = will_dir().join(aos_ipc::will::LEDGER_FILE);
    let mutations = match aos_ipc::will::read_ledger(&ledger) {
        Ok(mutations) => mutations,
        Err(error) => {
            warn!(%error, path = %ledger.display(), "读取意志账本失败");
            return;
        }
    };
    if mutations.is_empty() {
        return;
    }
    let report = distill::distill_with_state(state_dir, &mutations);
    match distill::write_report(state_dir, &report) {
        Ok(()) => {
            // 四道门判定逐条落日志：HOLD 是正常结果（未过人审），不是错误
            for (skill, result) in &report.gates {
                info!(skill = %skill, gate = ?result, "skill 草稿四道门判定");
            }
            info!(
                experiences = report.experiences.len(),
                drafts = report.drafts.len(),
                "知识归纳完成"
            );
        }
        Err(error) => warn!(%error, "写入归纳结果失败"),
    }
}

/// 节奏：基础间隔 × (1.6 - rhythm)，因子限幅 0.5..1.5
fn poll_interval(personality: Personality, base_seconds: u64) -> Duration {
    let factor = (1.6 - personality.rhythm).clamp(0.5, 1.5);
    let seconds = (base_seconds as f32 * factor).round() as u64;
    Duration::from_secs(seconds.max(1))
}

/// 对一个智能体的所有来源跑一轮摄入
fn ingest_agent(agent: &AgentConfig, runtime: &mut AgentRuntime) {
    runtime.stats = Stats::default();

    // 重新读盘：对话进程会把问答沉淀进同一个 knowledge.jsonl，
    // 只在启动时载入会漏掉这些新知识，快照与星图也就不会长。
    match AgentStore::load(&runtime.state_dir, &agent.id) {
        Ok(store) => runtime.store = store,
        Err(err) => warn!(agent = %agent.id, error = %format!("{err:#}"), "重新载入知识库失败"),
    }

    for source in &agent.sources {
        let body = match fetch(source) {
            Ok(body) => body,
            Err(err) => {
                warn!(
                    agent = %agent.id,
                    source = %source.name,
                    error = %format!("{err:#}"),
                    "抓取失败，跳过该来源"
                );
                continue;
            }
        };

        let items = feed::parse(&body);
        runtime.stats.last_fetch = store::now();

        let mut accepted = 0;
        let mut duplicates = 0;
        let mut quarantined = 0;
        let mut conflicts = 0;

        for item in items.iter().take(MAX_ITEMS_PER_SOURCE) {
            match runtime.store.ingest(agent, source, item) {
                Ok(result) => match result.verdict {
                    Verdict::Accepted => {
                        accepted += 1;
                        runtime.stats.added += 1;
                        runtime.stats.last_item =
                            result.accepted_title.unwrap_or_else(|| item.title.clone());
                    }
                    Verdict::Duplicate => {
                        duplicates += 1;
                        runtime.stats.duplicates += 1;
                    }
                    Verdict::Quarantined => {
                        quarantined += 1;
                        runtime.stats.quarantined += 1;
                        debug!(title = %item.title, reason = result.reason, "资讯被隔离");
                    }
                    Verdict::Conflicted => {
                        conflicts += 1;
                        runtime.stats.conflicts += 1;
                        debug!(title = %item.title, reason = result.reason, "资讯标记冲突");
                    }
                },
                Err(err) => {
                    warn!(
                        agent = %agent.id,
                        source = %source.name,
                        error = %format!("{err:#}"),
                        "写入知识库失败，中止该来源"
                    );
                    break;
                }
            }
        }

        info!(
            agent = %agent.id,
            source = %source.name,
            parsed = items.len(),
            accepted,
            duplicates,
            quarantined,
            conflicts,
            "本轮抓取完成"
        );
    }
}

/// 抓取一个来源：本地文件直接读，HTTP 走 curl（不新增 HTTP 依赖）
fn fetch(source: &SourceConfig) -> Result<String> {
    match source.resolved_kind() {
        SourceKind::File => {
            let bytes = std::fs::read(&source.path)
                .with_context(|| format!("读取文件失败：{}", source.path))?;
            Ok(String::from_utf8_lossy(&bytes).into_owned())
        }
        SourceKind::Http => {
            let output = Command::new("curl")
                .args([
                    "-fsSL",
                    "--max-time",
                    "20",
                    "--user-agent",
                    "aos-agentd/0.1",
                    &source.url,
                ])
                .output()
                .context("启动 curl 失败（系统需要 curl）")?;
            if !output.status.success() {
                bail!(
                    "curl 退出码 {:?}：{}",
                    output.status.code(),
                    String::from_utf8_lossy(&output.stderr).trim()
                );
            }
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        }
    }
}

/// 把当前运行时状态写成 `field.json`
fn write_snapshot(
    state_dir: &Path,
    agents: &[AgentConfig],
    runtimes: &[AgentRuntime],
) -> Result<()> {
    let field: Vec<FieldAgent> = agents
        .iter()
        .zip(runtimes.iter())
        .map(|(agent, runtime)| {
            let personality = agent.personality.normalized();
            let recent = runtime.store.latest(5);
            let last_item = if runtime.stats.last_item.is_empty() {
                recent
                    .first()
                    .map(|item| item.title.clone())
                    .unwrap_or_default()
            } else {
                runtime.stats.last_item.clone()
            };
            FieldAgent {
                id: agent.id.clone(),
                name: agent.name.clone(),
                role: agent.role.clone(),
                state: agent_state(agent, runtime).to_string(),
                knowledge: runtime.store.len(),
                quarantined: runtime.stats.quarantined,
                conflicts: runtime.stats.conflicts,
                last_item,
                last_fetch: runtime.stats.last_fetch.clone(),
                interest: personality.interest,
                trust: personality.trust,
                rhythm: personality.rhythm,
                risk: personality.risk,
                recent,
            }
        })
        .collect();
    store::write_field(state_dir, &field)
}

fn agent_state(agent: &AgentConfig, runtime: &AgentRuntime) -> &'static str {
    if runtime.stats.conflicts > 0 {
        "risk"
    } else if agent.sources.is_empty() {
        "dormant"
    } else if runtime.stats.added > 0 {
        "active"
    } else {
        "idle"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Personality;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("aos-agentd-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn agent_with(path: &Path) -> AgentConfig {
        AgentConfig {
            id: "atlas".into(),
            name: "ATLAS".into(),
            role: "orchestrator".into(),
            personality: Personality {
                interest: 0.8,
                trust: 0.6,
                rhythm: 0.5,
                risk: 0.2,
            },
            topics: vec!["rust".into(), "kernel".into()],
            sources: vec![SourceConfig {
                name: "local".into(),
                kind: Some(SourceKind::File),
                path: path.to_string_lossy().into_owned(),
                url: String::new(),
                trust: 0.9,
            }],
        }
    }

    #[test]
    fn 单轮摄入并写快照() {
        let dir = temp_dir("e2e");
        let feed_path = dir.join("feed.xml");
        std::fs::write(
            &feed_path,
            r#"<rss><channel>
              <item><title>Rust 内存模型</title><link>https://example.com/a</link></item>
              <item><title>今日菜谱</title><link>https://example.com/b</link></item>
              <item><title>Rust 内存模型</title><link>https://example.com/a</link></item>
            </channel></rss>"#,
        )
        .unwrap();

        let agent = agent_with(&feed_path);
        let state = dir.join("state");
        let mut runtime = AgentRuntime {
            store: AgentStore::load(&state, &agent.id).unwrap(),
            stats: Stats::default(),
            next_due: Instant::now(),
            state_dir: state.clone(),
        };

        ingest_agent(&agent, &mut runtime);
        assert_eq!(runtime.stats.added, 1);
        assert_eq!(runtime.stats.duplicates, 1);
        assert_eq!(runtime.stats.quarantined, 1);
        assert_eq!(runtime.store.len(), 1);

        write_snapshot(
            &state,
            std::slice::from_ref(&agent),
            std::slice::from_ref(&runtime),
        )
        .unwrap();
        let field = std::fs::read_to_string(state.join("agents").join("field.json")).unwrap();
        let value: serde_json::Value = serde_json::from_str(&field).unwrap();
        assert_eq!(value["agents"][0]["knowledge"], 1);
        assert_eq!(value["agents"][0]["state"], "active");
        assert_eq!(value["agents"][0]["name"], "ATLAS");

        let knowledge =
            std::fs::read_to_string(state.join("agents").join("atlas").join("knowledge.jsonl"))
                .unwrap();
        assert_eq!(knowledge.lines().count(), 1);
        assert!(knowledge.contains("Rust 内存模型"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 轮询间隔随节奏缩放() {
        let base = 300;
        let slow = poll_interval(
            Personality {
                rhythm: 0.0,
                ..Personality::default()
            },
            base,
        );
        let fast = poll_interval(
            Personality {
                rhythm: 1.0,
                ..Personality::default()
            },
            base,
        );
        assert_eq!(slow.as_secs(), 450); // 300 * 1.5
        assert_eq!(fast.as_secs(), 180); // 300 * 0.6
    }
}
