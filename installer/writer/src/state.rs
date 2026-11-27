use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

#[derive(Default)]
pub struct Progress {
    pub stage: String,
    pub detail: String,
    pub percent: u8,
    pub finished: bool,
    pub error: Option<String>,
    pub log: Vec<String>,
}

pub type Shared = Arc<Mutex<Progress>>;

static START: OnceLock<Instant> = OnceLock::new();

pub fn log_path() -> PathBuf {
    static P: OnceLock<PathBuf> = OnceLock::new();
    P.get_or_init(|| std::env::temp_dir().join("aos-install.log"))
        .clone()
}

fn stamp() -> String {
    let start = START.get_or_init(Instant::now);
    format!("[{:>8.1}s]", start.elapsed().as_secs_f64())
}

/// 追加一行到日志文件；文件写入失败时静默忽略，不影响安装流程。
pub fn raw(line: impl AsRef<str>) {
    let line = line.as_ref();
    if let Ok(mut f) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path())
    {
        for l in line.lines() {
            let _ = writeln!(f, "{} {}", stamp(), l);
        }
    }
}

/// 启动时清空旧日志并写入环境信息。
pub fn init() {
    let _ = START.set(Instant::now());
    let _ = std::fs::remove_file(log_path());
    raw("==== AOS Windows 安装向导 ====");
    raw(format!(
        "时间戳 {}  程序 {}  系统 {} {}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    raw(format!("日志文件：{}", log_path().display()));
}

pub fn stage(shared: &Shared, stage: &str, percent: u8) {
    if let Ok(mut p) = shared.lock() {
        p.stage = stage.to_string();
        p.percent = percent;
        p.log.push(format!("[{percent:>3}%] {stage}"));
        if p.log.len() > 300 {
            p.log.remove(0);
        }
    }
    raw(format!("[{percent:>3}%] {stage}"));
}

pub fn detail(shared: &Shared, detail: impl Into<String>) {
    let detail = detail.into();
    raw(format!("  · {detail}"));
    if let Ok(mut p) = shared.lock() {
        p.detail = detail;
    }
}

pub fn log(shared: &Shared, line: impl Into<String>) {
    let line = line.into();
    raw(format!("  · {line}"));
    if let Ok(mut p) = shared.lock() {
        p.log.push(line);
        if p.log.len() > 300 {
            p.log.remove(0);
        }
    }
}

pub fn finish(shared: &Shared) {
    if let Ok(mut p) = shared.lock() {
        p.finished = true;
        p.percent = 100;
    }
    raw("完成");
}

pub fn fail(shared: &Shared, err: impl Into<String>) {
    let err = err.into();
    raw(format!("错误：{err}"));
    raw(format!("日志文件：{}", log_path().display()));
    if let Ok(mut p) = shared.lock() {
        p.log.push(format!("错误：{err}"));
        p.log.push(format!("日志文件：{}", log_path().display()));
        p.error = Some(err);
        p.finished = true;
    }
}
