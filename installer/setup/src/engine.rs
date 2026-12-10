//! 安装执行引擎：按 spec §4.2 的执行序列编排 core 产出的 [`Cmd`]。
//!
//! 职责边界：安装决策全部在 aos-installer-core，本模块只做「执行 + 可重入状态
//! + 进度事件 + 日志环形缓冲」。
//!
//! 可重入设计（spec §4.2 硬性要求）：
//! - `/run/aos-setup/state.json` 记录计划指纹、已完成步骤与运行上下文（设备名/UUID）；
//! - 每步幂等：昂贵操作（建区、luksFormat、根镜像展开）按完成标记与设备现状跳过，
//!   运行态（mapper 解锁、挂载）在续跑时自动重建；
//! - 计划指纹变化 → 安全重来：卸载、关闭 mapper、删除已建 AOS 分区（暂存分区除外）；
//! - 暂存分区只在 finalize 步骤（引导断言全部通过后）删除；
//! - Windows 启动项任何路径都不触碰；efibootmgr 只尽力新增 AOS 项，失败仅告警。

use std::collections::VecDeque;
use std::fs;
use std::io::{Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;

use serde::{Deserialize, Serialize};

use aos_ipc::slot::{append_cmdline, boot_cmdline, SlotId, SlotStore};
use aos_installer_core::cmd::Cmd;
use aos_installer_core::model::{InstallPlan, StagingManifest};
use aos_installer_core::partition::{DiskInfo, SECTOR};
use aos_installer_core::{bls, firstboot, fstab, grub, luks, partition, payload, verify};

use crate::probe::{find_boot_root, find_esp, part_devname, part_num, SystemProbe};

// ---------------------------------------------------------------------------
// 命令执行
// ---------------------------------------------------------------------------

/// 命令执行结果（stdout 用于捕获 blkid/luksUUID 等回显）
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CmdOutput {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl CmdOutput {
    /// stdout 去首尾空白（UUID 回显带换行）
    pub fn out_trim(&self) -> String {
        String::from_utf8_lossy(&self.stdout).trim().to_string()
    }
    fn err_tail(&self) -> String {
        let s = String::from_utf8_lossy(&self.stderr).trim().to_string();
        s.chars().rev().take(400).collect::<Vec<_>>().into_iter().rev().collect()
    }
}

/// 命令执行器。真实实现走 std::process；测试注入 MockExec。
/// 不要求 Send：单测里用 Rc 假象；界面线程 spawn 时只捕获 Send 的具体实现。
pub trait Executor {
    /// 执行一条 Cmd。仅当进程无法启动时返回 Err；退出码非零通过 CmdOutput.code 表达。
    fn run(&mut self, cmd: &Cmd) -> Result<CmdOutput, String>;
}

/// 真实执行器：argv + stdin（口令等敏感输入，无尾部换行）+ 捕获输出。
pub struct ProcessExecutor;

impl Executor for ProcessExecutor {
    fn run(&mut self, cmd: &Cmd) -> Result<CmdOutput, String> {
        if cmd.argv.is_empty() {
            return Err("空命令".into());
        }
        let mut c = Command::new(&cmd.argv[0]);
        c.args(&cmd.argv[1..]);
        c.stdin(Stdio::null());
        if cmd.stdin.is_some() {
            c.stdin(Stdio::piped());
        }
        c.stdout(Stdio::piped());
        c.stderr(Stdio::piped());
        let mut child = c.spawn().map_err(|e| format!("{} 无法启动: {e}", cmd.argv[0]))?;
        if let Some(bytes) = &cmd.stdin {
            // 先写完并关闭 stdin，避免 wait_with_output 死锁
            if let Some(mut si) = child.stdin.take() {
                let _ = si.write_all(bytes);
                let _ = si.flush();
                drop(si);
            }
        }
        let out = child.wait_with_output().map_err(|e| format!("{} 等待失败: {e}", cmd.argv[0]))?;
        Ok(CmdOutput {
            code: out.status.code().unwrap_or(-1),
            stdout: out.stdout,
            stderr: out.stderr,
        })
    }
}

// ---------------------------------------------------------------------------
// 进度事件与日志
// ---------------------------------------------------------------------------

/// 引擎进度事件流（TUI/GUI/串口共用）
#[derive(Clone, Debug)]
pub enum EngineEvent {
    StepStarted { step: usize, name: &'static str },
    StepDone { step: usize, name: &'static str, skipped: bool, percent: u32 },
    StepFailed { step: usize, name: &'static str, error: String },
    Log(String),
}

/// 日志环形缓冲：满后丢最旧行，可整体导出（写文件/贴日志用）
pub struct RingLog {
    cap: usize,
    lines: VecDeque<String>,
}

impl RingLog {
    pub fn new(cap: usize) -> Self {
        Self { cap: cap.max(1), lines: VecDeque::new() }
    }
    pub fn push(&mut self, line: impl Into<String>) {
        if self.lines.len() >= self.cap {
            self.lines.pop_front();
        }
        self.lines.push_back(line.into());
    }
    #[allow(dead_code)] // 界面层/单测用
    pub fn len(&self) -> usize {
        self.lines.len()
    }
    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }
    #[allow(dead_code)]
    pub fn lines(&self) -> Vec<String> {
        self.lines.iter().cloned().collect()
    }
    /// 导出为多行文本（含换行结尾）
    #[allow(dead_code)]
    pub fn export(&self) -> String {
        let mut s = self.lines().join("\n");
        if !s.is_empty() {
            s.push('\n');
        }
        s
    }
}

// ---------------------------------------------------------------------------
// 可重入状态
// ---------------------------------------------------------------------------

/// 跨重启保留的运行上下文：设备名可重探，UUID 必须持久（已写入 BLS 的值）
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunContext {
    #[serde(default)]
    pub stage_dev: Option<String>,
    #[serde(default)]
    pub stage_num: u32,
    #[serde(default)]
    pub esp_dev: Option<String>,
    #[serde(default)]
    pub esp_num: u32,
    #[serde(default)]
    pub boot_dev: Option<String>,
    #[serde(default)]
    pub root_dev: Option<String>,
    #[serde(default)]
    pub root_num: u32,
    #[serde(default)]
    pub luks_uuid: Option<String>,
    #[serde(default)]
    pub root_uuid: Option<String>,
    #[serde(default)]
    pub boot_uuid: Option<String>,
    #[serde(default)]
    pub esp_uuid: Option<String>,
    #[serde(default)]
    pub os_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupState {
    pub version: u32,
    /// 安装计划指纹；不一致时禁止续跑，必须安全重来
    pub fingerprint: String,
    pub completed: Vec<String>,
    pub context: RunContext,
}

impl Default for SetupState {
    fn default() -> Self {
        Self { version: 1, fingerprint: String::new(), completed: Vec::new(), context: RunContext::default() }
    }
}

impl SetupState {
    pub fn load(path: &Path) -> Result<Option<Self>, String> {
        match fs::read_to_string(path) {
            Ok(s) => serde_json::from_str(&s)
                .map(Some)
                .map_err(|e| format!("state.json 解析失败: {e}")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("读取 state.json 失败: {e}")),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建 {} 失败: {e}", parent.display()))?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        // 先写临时文件再原子改名，避免掉电留下半截 JSON
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, text.as_bytes()).map_err(|e| format!("写 state.json 失败: {e}"))?;
        fs::rename(&tmp, path).map_err(|e| format!("落盘 state.json 失败: {e}"))?;
        Ok(())
    }

    pub fn done(&self, id: &str) -> bool {
        self.completed.iter().any(|s| s == id)
    }

    pub fn mark(&mut self, id: &str) {
        if !self.done(id) {
            self.completed.push(id.to_string());
        }
    }
}

/// FNV-1a 64：计划指纹只需稳定可辨，不需要密码学强度
pub fn plan_fingerprint(plan: &InstallPlan) -> String {
    let joined = format!(
        "{}|{:?}|{}|{}|{}|{}|{}",
        plan.disk,
        plan.mode,
        plan.encrypt,
        plan.account.user,
        plan.account.hostname,
        plan.images_dir,
        plan.stage_part.as_deref().unwrap_or("")
    );
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in joined.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

// ---------------------------------------------------------------------------
// 执行序列
// ---------------------------------------------------------------------------

/// spec §4.2 执行序列。id 用于 state.json，name 用于界面展示。
pub const STEPS: [(&str, &str); 11] = [
    ("partition", "创建 AOSBOOT/AOSROOT 分区"),
    ("luks", "LUKS 加密与 btrfs 根"),
    ("payload", "载荷校验与展开"),
    ("fstab", "写入 fstab"),
    ("bls", "生成 BLS 引导条目"),
    ("firstboot", "首启配置"),
    ("bootloader", "ESP 引导链落位"),
    ("verify", "引导断言"),
    ("takeover", "ESP 引导接管"),
    ("efiboot", "UEFI 启动项（尽力而为）"),
    ("finalize", "删除暂存并扩容合并"),
];

pub fn step_index(id: &str) -> usize {
    STEPS.iter().position(|(s, _)| *s == id).expect("内置步骤 id")
}

pub struct RunOptions {
    /// 可重入状态文件（spec：/run/aos-setup/state.json）
    pub state_path: PathBuf,
    /// 目标根挂载点。core::partition::plan_absorb_stage 硬编码 /mnt/aosroot，
    /// 生产环境必须使用该值；测试注入 tempdir。
    pub base: PathBuf,
    /// 全部成功后是否自动执行 systemctl reboot（无人值守用）
    pub reboot: bool,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            state_path: PathBuf::from("/run/aos-setup/state.json"),
            base: PathBuf::from("/mnt/aosroot"),
            reboot: false,
        }
    }
}

pub struct Engine {
    exec: Box<dyn Executor>,
    probe: Box<dyn SystemProbe>,
    opts: RunOptions,
    state: SetupState,
    log: RingLog,
}

impl Engine {
    pub fn new(exec: Box<dyn Executor>, probe: Box<dyn SystemProbe>, opts: RunOptions) -> Result<Self, String> {
        let state = SetupState::load(&opts.state_path)?.unwrap_or_default();
        Ok(Self { exec, probe, opts, state, log: RingLog::new(1024) })
    }

    // 以下为界面层取日志/状态预留 API（单测覆盖，bin 构建暂不调用）
    #[allow(dead_code)]
    pub fn state(&self) -> &SetupState {
        &self.state
    }

    #[allow(dead_code)]
    pub fn export_log(&self) -> String {
        self.log.export()
    }

    #[allow(dead_code)]
    pub fn log_lines(&self) -> Vec<String> {
        self.log.lines()
    }

    fn emit(&self, tx: &Sender<EngineEvent>, ev: EngineEvent) {
        let _ = tx.send(ev);
    }

    fn log_line(&mut self, tx: &Sender<EngineEvent>, line: impl Into<String>) {
        let l: String = line.into();
        self.log.push(l.clone());
        self.emit(tx, EngineEvent::Log(l));
    }

    fn percent(&self) -> u32 {
        ((self.state.completed.len() * 100) / STEPS.len()) as u32
    }

    fn boot_mnt(&self) -> PathBuf {
        self.opts.base.join("boot")
    }

    /// 把状态与日志持久化到 AOSBOOT 分区（/run 是 tmpfs，重启即失；真机排障全靠这份）。
    /// 尽力而为：boot 已挂载则直写，未挂载则临时挂载写入后卸载；任何失败都静默忽略。
    fn persist_diag(&mut self, note: &str) {
        let mut text = format!(
            "=== aos-setup diag | {note} ===\nfingerprint={}\ncompleted={:?}\ncontext={:?}\n\n",
            self.state.fingerprint, self.state.completed, self.state.context
        );
        text.push_str(&self.log.export());
        let direct = self.boot_mnt().join("aos-setup-diag.log");
        if fs::write(&direct, text.as_bytes()).is_ok() {
            return;
        }
        let Some(dev) = self.state.context.boot_dev.clone() else { return };
        let mnt = "/run/aos-setup-diag";
        let m = Cmd::sh(
            format!("mkdir -p {mnt}; mountpoint -q {mnt} || mount {dev} {mnt}"),
            "临时挂载 AOSBOOT 写诊断",
        );
        if self.exec.run(&m).map(|o| o.code == 0).unwrap_or(false) {
            let _ = fs::write(Path::new(mnt).join("aos-setup-diag.log"), text.as_bytes());
            let _ = self.exec.run(&Cmd::sh(format!("umount {mnt}"), "卸载诊断挂载"));
        }
    }

    fn esp_mnt(&self) -> PathBuf {
        self.opts.base.join("boot/efi")
    }

    fn mapper_dev(&self) -> String {
        format!("/dev/mapper/{}", luks::MAPPER)
    }

    // -- 命令辅助 ----------------------------------------------------------

    /// 必成命令：非零退出即失败
    fn run_ok(&mut self, tx: &Sender<EngineEvent>, cmd: &Cmd) -> Result<CmdOutput, String> {
        self.log_line(tx, format!("$ {}  /* {} */", display_cmd(cmd), cmd.note));
        let out = self.exec.run(cmd)?;
        if out.code != 0 {
            return Err(format!("{}（exit {}）{}", cmd.note, out.code, out.err_tail()));
        }
        Ok(out)
    }

    /// 尽力而为命令：失败仅告警，不中断序列
    fn run_best_effort(&mut self, tx: &Sender<EngineEvent>, cmd: &Cmd) -> Option<CmdOutput> {
        let _ = tx;
        self.log_line(tx, format!("$ {}  /* {} */", display_cmd(cmd), cmd.note));
        match self.exec.run(cmd) {
            Ok(out) if out.code == 0 => Some(out),
            Ok(out) => {
                self.log_line(tx, format!("警告：{} 未成功（exit {}），按尽力而为忽略", cmd.note, out.code));
                None
            }
            Err(e) => {
                self.log_line(tx, format!("警告：{} 未执行：{e}", cmd.note));
                None
            }
        }
    }

    /// 捕获 stdout 的命令（blkid / cryptsetup luksUUID / openssl passwd）
    fn capture(&mut self, tx: &Sender<EngineEvent>, cmd: &Cmd) -> Result<String, String> {
        let out = self.run_ok(tx, cmd)?;
        let v = out.out_trim();
        if v.is_empty() {
            return Err(format!("{} 无输出", cmd.note));
        }
        Ok(v)
    }

    /// 探测设备现有文件系统类型（无签名返回空串）——core 缺口，setup 侧薄封装
    fn fs_type(&mut self, dev: &str) -> String {
        let cmd = Cmd::new(&["blkid", "-o", "value", "-s", "TYPE", dev], format!("探测 {dev} 文件系统"));
        match self.exec.run(&cmd) {
            Ok(out) if out.code == 0 => out.out_trim(),
            _ => String::new(),
        }
    }

    /// /dev/mapper/aosroot 是否已激活
    fn mapper_active(&mut self) -> bool {
        let cmd = Cmd::sh(
            format!("test -e {} && echo y || echo n", self.mapper_dev()),
            "检查 LUKS 映射",
        );
        match self.exec.run(&cmd) {
            Ok(out) => out.out_trim() == "y",
            Err(_) => false,
        }
    }

    // -- 布局发现 ----------------------------------------------------------

    fn layout(&mut self, plan: &InstallPlan) -> Result<DiskInfo, String> {
        self.probe.disk_layout(&plan.disk)
    }

    /// 每轮运行前重新发现设备布局，写入上下文（UUID 只在产生它的步骤写入）
    fn discover(&mut self, plan: &InstallPlan, tx: &Sender<EngineEvent>) -> Result<(), String> {
        if plan.mode != aos_installer_core::model::InstallMode::Alongside {
            // v2 暂存分区就在目标盘上，整盘擦除会连根拔掉正在运行的 setup，明确拒绝
            return Err("v2 setup 仅支持 Alongside（暂存分区位于目标盘，整盘模式不可用）".into());
        }
        let layout = self.layout(plan)?;
        // 显式 stage（cidata/cmdline 指定）优先；否则走严格枚举：
        // 双 AOSSTAGE 时直接报错，绝不静默选错分区（真机 p6/p7 歧义教训）。
        let stage_dev = match plan.stage_part.clone() {
            Some(p) => p,
            None => self.probe.stage_device_strict()?,
        };
        let stage_num = part_num(&stage_dev).ok_or_else(|| format!("无法解析暂存分区号: {stage_dev}"))?;
        if !layout.parts.iter().any(|p| p.num == stage_num) {
            return Err(format!("磁盘 {} 上不存在分区 {stage_num}", plan.disk));
        }
        let esp = find_esp(&layout).ok_or("未找到 ESP 分区（双启动必须复用现有 ESP）")?;
        self.state.context.stage_dev = Some(stage_dev);
        self.state.context.stage_num = stage_num;
        self.state.context.esp_dev = Some(part_devname(&plan.disk, esp.num));
        self.state.context.esp_num = esp.num;
        let (boot, root) = find_boot_root(&layout);
        if let Some(b) = boot {
            self.state.context.boot_dev = Some(part_devname(&plan.disk, b.num));
        }
        if let Some(r) = root {
            self.state.context.root_dev = Some(part_devname(&plan.disk, r.num));
            self.state.context.root_num = r.num;
        }
        self.log_line(
            tx,
            format!(
                "磁盘 {}：暂存 {}，ESP {}，{}，{}",
                plan.disk,
                stage_num,
                esp.num,
                boot.map(|b| format!("AOSBOOT {}", b.num)).unwrap_or_else(|| "AOSBOOT 未建".into()),
                root.map(|r| format!("AOSROOT {}", r.num)).unwrap_or_else(|| "AOSROOT 未建".into()),
            ),
        );
        Ok(())
    }

    fn root_write_dev(&self, plan: &InstallPlan) -> String {
        if plan.encrypt {
            self.mapper_dev()
        } else {
            self.state.context.root_dev.clone().unwrap_or_default()
        }
    }

    // -- 主流程 --------------------------------------------------------------

    pub fn run(&mut self, plan: &InstallPlan, tx: &Sender<EngineEvent>) -> Result<(), String> {
        plan.validate().map_err(|e| e.join("; "))?;
        let fp = plan_fingerprint(plan);
        if !self.state.fingerprint.is_empty() && self.state.fingerprint != fp {
            self.log_line(tx, "检测到安装计划已变更，安全重来（删除已建 AOS 分区，保留暂存分区与 Windows 启动项）");
            self.reset_fresh(plan, tx)?;
        }
        self.state.fingerprint = fp;
        self.state.save(&self.opts.state_path)?;
        self.discover(plan, tx)?;
        self.persist_diag("setup 开始");

        for (i, (id, name)) in STEPS.iter().enumerate() {
            if self.state.done(id) {
                self.log_line(tx, format!("跳过已完成步骤：{name}"));
                // 续跑时仍需恢复运行态（解锁/挂载），否则后续步骤摸不到文件系统
                self.ensure_runtime(id, plan, tx)?;
                self.emit(tx, EngineEvent::StepDone { step: i, name, skipped: true, percent: self.percent() });
                continue;
            }
            self.emit(tx, EngineEvent::StepStarted { step: i, name });
            let r = self.run_step(id, plan, tx);
            match r {
                Ok(()) => {
                    self.state.mark(id);
                    self.state.save(&self.opts.state_path)?;
                    self.persist_diag(&format!("步骤完成：{name}"));
                    self.emit(tx, EngineEvent::StepDone { step: i, name, skipped: false, percent: self.percent() });
                }
                Err(e) => {
                    let _ = self.state.save(&self.opts.state_path);
                    self.log_line(tx, format!("步骤失败：{name} — {e}"));
                    self.persist_diag(&format!("步骤失败：{name} — {e}"));
                    self.emit(tx, EngineEvent::StepFailed { step: i, name, error: e.clone() });
                    return Err(format!("{name}: {e}"));
                }
            }
        }

        if self.opts.reboot {
            self.log_line(tx, "安装完成，执行重启");
            let _ = self.run_best_effort(tx, &Cmd::new(&["systemctl", "reboot"], "重启进入新系统"));
        }
        Ok(())
    }

    fn run_step(&mut self, id: &str, plan: &InstallPlan, tx: &Sender<EngineEvent>) -> Result<(), String> {
        match id {
            "partition" => self.step_partition(plan, tx),
            "luks" => self.step_luks(plan, tx),
            "payload" => self.step_payload(plan, tx),
            "fstab" => self.step_fstab(plan, tx),
            "bls" => self.step_bls(plan, tx),
            "firstboot" => self.step_firstboot(plan, tx),
            "bootloader" => self.step_bootloader(plan, tx),
            "verify" => self.step_verify(plan, tx),
            "takeover" => self.step_takeover(plan, tx),
            "efiboot" => self.step_efiboot(plan, tx),
            "finalize" => self.step_finalize(plan, tx),
            other => Err(format!("未知步骤 {other}")),
        }
    }

    /// 已完成步骤的运行态恢复：payload 之后的一切步骤都依赖挂载
    fn ensure_runtime(&mut self, id: &str, plan: &InstallPlan, tx: &Sender<EngineEvent>) -> Result<(), String> {
        let _ = tx;
        if step_index(id) >= step_index("payload") {
            self.ensure_mounts(plan)?;
        }
        Ok(())
    }

    /// 解锁 + 挂载（幂等：mountpoint 检查后跳过）
    fn ensure_mounts(&mut self, plan: &InstallPlan) -> Result<(), String> {
        let root_dev = self.state.context.root_dev.clone().ok_or("AOSROOT 分区未知")?;
        let boot_dev = self.state.context.boot_dev.clone().ok_or("AOSBOOT 分区未知")?;
        let esp_dev = self.state.context.esp_dev.clone().ok_or("ESP 分区未知")?;
        let write_dev = if plan.encrypt { self.mapper_dev() } else { root_dev.clone() };
        if plan.encrypt && !self.mapper_active() {
            let cmd = luks::open_cmd(&root_dev, &plan.account.password);
            let out = self.exec.run(&cmd)?;
            if out.code != 0 {
                return Err(format!("解锁 LUKS 失败（exit {}）{}", out.code, out.err_tail()));
            }
        }
        let base = &self.opts.base;
        fs::create_dir_all(base).map_err(|e| e.to_string())?;
        // 挂载点必须在父文件系统挂好之后再创建：/mnt/aosroot/boot 属于根、
        // /mnt/aosroot/boot/efi 属于 /boot 分区。若在挂根之前就把两个目录建在
        // 暂存根上，随后挂根会整体盖掉它们，导致 ESP 挂载报“挂载点不存在”。
        let mounts = [
            (write_dev.clone(), base.clone()),
            (boot_dev.clone(), base.join("boot")),
            (esp_dev.clone(), base.join("boot/efi")),
        ];
        for (i, (src, dst)) in mounts.iter().enumerate() {
            if i > 0 {
                fs::create_dir_all(dst)
                    .map_err(|e| format!("创建挂载点 {} 失败: {e}", dst.display()))?;
            }
            let cmd = Cmd::sh(
                format!("mountpoint -q {dst:?} || mount {src:?} {dst:?}"),
                format!("挂载 {src} → {}", dst.display()),
            );
            let out = self.exec.run(&cmd)?;
            if out.code != 0 {
                return Err(format!("挂载 {} 失败: {}", src, out.err_tail()));
            }
        }
        Ok(())
    }

    // -- 各步骤实现 ----------------------------------------------------------

    /// 1. 创建 AOSBOOT + AOSROOT（core::partition::plan_create_boot_root）
    fn step_partition(&mut self, plan: &InstallPlan, tx: &Sender<EngineEvent>) -> Result<(), String> {
        let mut layout = self.layout(plan)?;
        let (mut boot, mut root) = find_boot_root(&layout);
        if boot.is_none() != root.is_none() {
            // 半残状态（上次在两两 sgdisk 之间崩溃）：删掉残留的 AOS 分区重建
            let orphan = boot.or(root).map(|p| p.num).expect("上面判过非空");
            self.log_line(tx, format!("检测到孤立 AOS 分区 {orphan}，删除后重建"));
            for c in partition::delete_partition(&plan.disk, orphan) {
                self.run_ok(tx, &c)?;
            }
            layout = self.layout(plan)?;
            let r = find_boot_root(&layout);
            boot = r.0;
            root = r.1;
        }
        let mut created = false;
        if boot.is_none() {
            let stage_num = self.state.context.stage_num;
            let gap = self
                .layout_gap(&layout, stage_num)
                .ok_or("暂存分区之前没有足够空闲空间（winboot 预留失败？）")?;
            let manifest = load_manifest(&plan.images_dir);
            let boot_bytes = manifest.as_ref().map(|m| m.boot_bytes).unwrap_or(1 << 30);
            let need = boot_bytes + manifest.as_ref().map(|m| m.root_min_bytes).unwrap_or(0);
            let have = gap.1.saturating_sub(gap.0) * SECTOR;
            if need > 0 && have < need {
                return Err(format!(
                    "空闲空间不足：需要至少 {} 字节，仅有 {} 字节",
                    need,
                    have
                ));
            }
            for c in partition::plan_create_boot_root(&plan.disk, gap, boot_bytes) {
                self.run_ok(tx, &c)?;
            }
            layout = self.layout(plan)?;
            let r = find_boot_root(&layout);
            boot = r.0;
            root = r.1;
            if boot.is_none() || root.is_none() {
                return Err("分区创建后重读分区表仍未见 AOSBOOT/AOSROOT".into());
            }
            created = true;
        }
        let boot = boot.expect("上面保证存在");
        let root = root.expect("上面保证存在");
        self.state.context.boot_dev = Some(part_devname(&plan.disk, boot.num));
        self.state.context.root_dev = Some(part_devname(&plan.disk, root.num));
        self.state.context.root_num = root.num;
        let boot_dev = self.state.context.boot_dev.clone().unwrap();
        let root_dev = self.state.context.root_dev.clone().unwrap();
        if created {
            // 新建分区：先校验内核节点容量与 GPT 一致（错位即中止，绝不写错扇区），
            // 再清掉同起点旧 fs 的残留签名——否则 blkid 会误判「已格式化」而跳过
            // mkfs/luksFormat，旧文件系统（尺寸可能与新分区不符）直接带病续跑。
            self.check_node_size(tx, &plan.disk, &boot_dev, boot.num, boot.size * SECTOR)?;
            self.check_node_size(tx, &plan.disk, &root_dev, root.num, root.size * SECTOR)?;
            self.run_ok(tx, &partition::wipe_partition(&boot_dev))?;
            self.run_ok(tx, &partition::wipe_partition(&root_dev))?;
        }
        if self.fs_type(&boot_dev) != "ext4" {
            self.run_ok(tx, &partition::mkfs_boot(&boot_dev, boot.size * SECTOR))?;
        } else if !created && !self.fs_fits_device(&boot_dev, boot.size * SECTOR) {
            // 旧 fs 比分区大（v1 残留 / 建区时节点错位的产物）：挂载必然失败，
            // 清掉重建，并把依赖 boot 内容的步骤全部回退重做。
            self.log_line(tx, "AOSBOOT 文件系统尺寸与分区不符，重建并重放后续步骤");
            self.run_ok(tx, &partition::wipe_partition(&boot_dev))?;
            self.run_ok(tx, &partition::mkfs_boot(&boot_dev, boot.size * SECTOR))?;
            self.state.completed.retain(|s| s == "partition" || s == "luks");
            self.state.save(&self.opts.state_path)?;
        }
        Ok(())
    }

    /// ext4 文件系统尺寸（Block count × Block size）是否不超过分区大小。
    /// 无法判定（无 dumpe2fs / 测试无容量信息）时返回 true，避免误伤正常续跑。
    fn fs_fits_device(&mut self, dev: &str, size: u64) -> bool {
        if size == 0 {
            return true;
        }
        let out = match self.exec.run(&Cmd::sh(
            format!("dumpe2fs -h {dev} 2>/dev/null | grep -E '^Block (count|size):'"),
            format!("读取 {dev} ext4 尺寸"),
        )) {
            Ok(o) if o.code == 0 => o.out_trim(),
            _ => return true,
        };
        let mut blocks = 0u64;
        let mut bsize = 0u64;
        for line in out.lines() {
            if let Some(v) = line.split(':').nth(1) {
                let v: u64 = v.trim().parse().unwrap_or(0);
                if line.starts_with("Block count") {
                    blocks = v;
                } else if line.starts_with("Block size") {
                    bsize = v;
                }
            }
        }
        blocks == 0 || bsize == 0 || blocks.saturating_mul(bsize) <= size
    }

    /// 内核分区节点容量必须与 GPT 记录一致；不一致时 partx 重建节点重试，
    /// 仍不一致即报错中止（华为真机分区表错位教训：错位节点会把数据写到别的分区上）。
    fn check_node_size(
        &mut self,
        tx: &Sender<EngineEvent>,
        disk: &str,
        dev: &str,
        num: u32,
        want: u64,
    ) -> Result<(), String> {
        if want == 0 {
            return Ok(()); // 测试注入的布局无容量信息，跳过
        }
        for _ in 0..2 {
            let v: u64 = self
                .capture(tx, &partition::node_size_cmd(dev))?
                .parse()
                .map_err(|e| format!("{dev} 容量解析失败: {e}"))?;
            if v == want {
                return Ok(());
            }
            self.log_line(tx, format!("警告：{dev} 节点容量 {v} ≠ GPT {want}，重建节点后重试"));
            let _ = self.exec.run(&Cmd::sh(
                format!("partx -d {disk} -n {num} 2>/dev/null; partx -a {disk} 2>/dev/null; udevadm settle --timeout=10"),
                format!("重建 {dev} 节点"),
            ));
        }
        Err(format!("{dev} 节点容量与 GPT（{want} 字节）不一致，中止以防写入错误扇区"))
    }

    /// gap_before_stage 需要 PartInfo 精确边界；FakeProbe 场景 size 可能为 0，
    /// 此时用 tail_free 兜底不可行，直接返回 None 由调用方报错。
    fn layout_gap(&self, layout: &DiskInfo, stage_num: u32) -> Option<(u64, u64)> {
        layout.gap_before_stage(stage_num)
    }

    /// 2. LUKS（encrypt=true）或直接 btrfs（encrypt=false）
    fn step_luks(&mut self, plan: &InstallPlan, tx: &Sender<EngineEvent>) -> Result<(), String> {
        let root_dev = self.state.context.root_dev.clone().ok_or("AOSROOT 分区未知")?;
        if !plan.encrypt {
            if self.fs_type(&root_dev) != "btrfs" {
                self.run_ok(tx, &luks::mkfs_btrfs_plain(&root_dev))?;
            }
            return Ok(());
        }
        if self.fs_type(&root_dev) != "crypto_LUKS" {
            self.run_ok(tx, &luks::format_cmd(&root_dev, &plan.account.password))?;
        }
        let u = self.capture(tx, &luks::uuid_cmd(&root_dev))?;
        self.state.context.luks_uuid = Some(u);
        if !self.mapper_active() {
            self.run_ok(tx, &luks::open_cmd(&root_dev, &plan.account.password))?;
        }
        if self.fs_type(&self.mapper_dev()) != "btrfs" {
            self.run_ok(tx, &luks::mkfs_btrfs_mapper())?;
        }
        Ok(())
    }

    /// 3. 载荷三件套展开 + 挂载 + UUID 采集
    fn step_payload(&mut self, plan: &InstallPlan, tx: &Sender<EngineEvent>) -> Result<(), String> {
        let fresh = !self.state.done("payload");
        let write_dev = self.root_write_dev(plan);
        if fresh {
            self.run_ok(tx, &payload::verify_cmd(&plan.images_dir))?;
            self.run_ok(tx, &payload::unpack_root_cmd(&plan.images_dir, &write_dev))?;
            // 预装镜像自带旧 btrfs UUID，必须重新生成（core::luks 注释）
            self.run_ok(tx, &luks::regen_fs_uuid_cmd(&write_dev))?;
        }
        self.ensure_mounts(plan)?;
        self.state.context.root_uuid = Some(self.capture(tx, &luks::fs_uuid_cmd(&write_dev))?);
        let boot_dev = self.state.context.boot_dev.clone().ok_or("AOSBOOT 分区未知")?;
        let esp_dev = self.state.context.esp_dev.clone().ok_or("ESP 分区未知")?;
        self.state.context.boot_uuid = Some(self.capture(tx, &luks::fs_uuid_cmd(&boot_dev))?);
        self.state.context.esp_uuid = Some(self.capture(tx, &luks::fs_uuid_cmd(&esp_dev))?);
        if fresh {
            self.run_ok(tx, &payload::unpack_boot_cmd(&plan.images_dir, &self.boot_mnt().to_string_lossy()))?;
            // esp.tar 自带 Fedora 原版 EFI/fedora/grub.cfg（按 bootuuid 找 /boot），
            // 而 grubx64.efi 的 prefix 固定 /EFI/fedora —— 不立刻盖回暂存 cfg，
            // 中途失败重启就会掉进 grub>，丧失“失败即重入暂存”（core::grub 注释）。
            for c in grub::rearm_staging_cmds(&self.esp_mnt().to_string_lossy()) {
                self.run_ok(tx, &c)?;
            }
        }
        // 载荷解包目录必须与 ESP 分离：整包解到 Windows ESP 会让包内任何
        // EFI/Microsoft 条目先于白名单复制覆盖 bootmgfw.efi。
        let payload_dir = self.esp_payload_dir();
        if payload_dir.exists() {
            fs::remove_dir_all(&payload_dir).map_err(|e| format!("清理 ESP 载荷目录失败: {e}"))?;
        }
        fs::create_dir_all(&payload_dir).map_err(|e| format!("创建 ESP 载荷目录失败: {e}"))?;
        self.run_ok(tx, &payload::unpack_esp_cmd(&plan.images_dir, &payload_dir.to_string_lossy()))?;
        Ok(())
    }

    fn esp_payload_dir(&self) -> PathBuf {
        self.opts.state_path.parent().unwrap_or(Path::new("/run/aos-setup")).join("esp-payload")
    }

    /// 探测 ostree 部署目录：{base}/ostree/deploy/<os>/deploy/<id>.0
    fn detect_deployment(&mut self) -> Result<(String, PathBuf), String> {
        let deploy_root = self.opts.base.join("ostree/deploy");
        let os = fs::read_dir(&deploy_root)
            .map_err(|e| format!("读取 {} 失败: {e}", deploy_root.display()))?
            .filter_map(|e| e.ok())
            .map(|e| (e.file_name().to_string_lossy().to_string(), e.path()))
            .find(|(_, p)| p.is_dir())
            .map(|(n, _)| n)
            .ok_or("目标根里没有 ostree/deploy 目录（载荷展开不完整？）")?;
        let dep_base = deploy_root.join(&os).join("deploy");
        let dep = fs::read_dir(&dep_base)
            .map_err(|e| format!("读取 {} 失败: {e}", dep_base.display()))?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .find(|p| p.file_name().map(|n| n.to_string_lossy().ends_with(".0")).unwrap_or(false))
            .ok_or_else(|| format!("未找到 {dep_base:?} 下的部署目录（*.0）"))?;
        Ok((os, dep))
    }

    /// 4. fstab 写入 deployment /etc
    fn step_fstab(&mut self, _plan: &InstallPlan, tx: &Sender<EngineEvent>) -> Result<(), String> {
        let (os, dep) = self.detect_deployment()?;
        self.state.context.os_name = Some(os.clone());
        let boot_uuid = self.state.context.boot_uuid.clone().ok_or("boot UUID 未知")?;
        let esp_uuid = self.state.context.esp_uuid.clone().ok_or("ESP UUID 未知")?;
        let text = fstab::render(&boot_uuid, &esp_uuid, &os);
        let etc = dep.join("etc");
        fs::create_dir_all(&etc).map_err(|e| e.to_string())?;
        fs::write(etc.join("fstab"), text).map_err(|e| format!("写 fstab 失败: {e}"))?;
        self.log_line(tx, format!("fstab 已写入 {}", etc.join("fstab").display()));
        Ok(())
    }

    /// 5. BLS 条目改写（rd.luks.uuid、root=UUID、无 nomodeset、/boot 前缀修正）
    fn step_bls(&mut self, plan: &InstallPlan, tx: &Sender<EngineEvent>) -> Result<(), String> {
        let root_uuid = self.state.context.root_uuid.clone().ok_or("root UUID 未知")?;
        let luks_uuid = if plan.encrypt {
            Some(self.state.context.luks_uuid.clone().ok_or("LUKS UUID 未知")?)
        } else {
            None
        };
        let entries_dir = bls::entries_dir(&self.boot_mnt().to_string_lossy());
        let rd = fs::read_dir(&entries_dir).map_err(|e| format!("读取 {entries_dir} 失败: {e}"))?;
        let patch = bls::BlsPatch { root_uuid: &root_uuid, luks_uuid: luks_uuid.as_deref() };
        let mut n = 0usize;
        for e in rd.flatten() {
            let path = e.path();
            if path.extension().map(|x| x == "conf").unwrap_or(false) {
                let text = fs::read_to_string(&path).map_err(|err| err.to_string())?;
                let patched = bls::patch_conf(&text, &patch);
                // A/B 槽位参数进内核 cmdline；首次装机固定从槽位 a / generation 1 启动。
                // 追加函数幂等，重复运行不会堆叠 aos.slot / aos.generation。
                let patched = append_cmdline(&patched, &boot_cmdline(SlotId::A, 1));
                fs::write(&path, patched).map_err(|err| format!("写 {} 失败: {err}", path.display()))?;
                n += 1;
            }
        }
        if n == 0 {
            return Err(format!("{entries_dir} 下没有 BLS 条目"));
        }
        self.log_line(tx, format!("已改写 {n} 条 BLS 条目（root=UUID={root_uuid}{}，aos.slot=a aos.generation=1）",
            luks_uuid.map(|u| format!("，rd.luks.uuid={u}")).unwrap_or_default()));
        Ok(())
    }

    /// 6. 首启配置：owner.conf / firstboot.done / 主机名 / Wi-Fi / SSH
    fn step_firstboot(&mut self, plan: &InstallPlan, tx: &Sender<EngineEvent>) -> Result<(), String> {
        let (_os, dep) = self.detect_deployment()?;
        let hash = self.capture(tx, &firstboot::hash_cmd(&plan.account.password))?;
        if !hash.starts_with('$') {
            return Err(format!("口令哈希异常: {hash}"));
        }
        let etc = dep.join("etc");
        let aos_dir = etc.join("aos");
        fs::create_dir_all(&aos_dir).map_err(|e| e.to_string())?;
        fs::write(aos_dir.join("owner.conf"), firstboot::owner_conf(&plan.account, &hash))
            .map_err(|e| format!("写 owner.conf 失败: {e}"))?;
        self.log_line(tx, format!("owner.conf 已落位 {}", aos_dir.join("owner.conf").display()));

        self.run_ok(tx, &firstboot::clean_firstboot_done_cmd(&self.opts.base.to_string_lossy()))?;
        self.run_ok(tx, &firstboot::hostname_cmd(&dep.to_string_lossy(), &plan.account.hostname))?;

        if let Some((rel, content)) = firstboot::nm_connection(&plan.network) {
            let dir = etc.join("NetworkManager/system-connections");
            fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let path = dir.join(rel.rsplit('/').next().unwrap_or("aos.nmconnection"));
            fs::write(&path, content).map_err(|e| format!("写 Wi-Fi 连接文件失败: {e}"))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
            }
            self.log_line(tx, format!("Wi-Fi 连接配置已写入 {}", path.display()));
        }
        if plan.ssh {
            // chroot 进 deployment 前补挂伪文件系统：新根的 /dev /proc /sys 是空目录
            // （正式首启才由内核/ostree 挂载），否则 ssh-keygen 连 /dev/null 都打不开。
            for (opt, src, dst) in [
                ("--bind", "/dev".to_string(), dep.join("dev")),
                ("-t proc", "proc".to_string(), dep.join("proc")),
                ("-t sysfs", "sysfs".to_string(), dep.join("sys")),
            ] {
                fs::create_dir_all(&dst).map_err(|e| e.to_string())?;
                let cmd = Cmd::sh(
                    format!("mountpoint -q {:?} || mount {opt} {src:?} {:?}", dst, dst),
                    format!("chroot 预备挂载 {}", dst.display()),
                );
                let out = self.exec.run(&cmd)?;
                if out.code != 0 {
                    return Err(format!("挂载 {} 失败: {}", dst.display(), out.err_tail()));
                }
            }
            for c in firstboot::enable_ssh_cmds(&dep.to_string_lossy()) {
                self.run_ok(tx, &c)?;
            }
        } else {
            self.log_line(tx, "按用户选择跳过 SSH 启用");
        }
        Ok(())
    }

    /// 7. ESP 引导链落位 + AOSBOOT 主菜单（fallback 路径硬性要求的实现处）
    fn step_bootloader(&mut self, _plan: &InstallPlan, tx: &Sender<EngineEvent>) -> Result<(), String> {
        let boot_mnt = self.boot_mnt();
        let esp_mnt = self.esp_mnt();
        // AOSBOOT 上的主菜单（blscfg 生成条目）
        let menu_dir = boot_mnt.join(grub::boot_menu_path()).parent().expect("grub2 目录").to_path_buf();
        fs::create_dir_all(&menu_dir).map_err(|e| e.to_string())?;
        fs::write(boot_mnt.join(grub::boot_menu_path()), grub::boot_menu_cfg())
            .map_err(|e| format!("写主菜单失败: {e}"))?;
        // P0 兜底：从已改写的 BLS 条目生成 rescue 菜单（safe-graphics / 纯文本）。
        // 华为 ADL-P 这类 KMS 黑屏机型靠它在不改盘的情况下自救。
        self.write_rescue_cfg(tx)?;
        // 只从 /run 载荷目录按白名单复制；载荷绝不直接解到 Windows ESP。
        for (src, dst) in grub::esp_efi_files() {
            let s = self.esp_payload_dir().join(src);
            let d = esp_mnt.join(dst);
            let source = fs::canonicalize(&s)
                .map_err(|e| format!("ESP 载荷缺少 {src}（esp.tar 展开不完整？）: {e}"))?;
            if !source.starts_with(fs::canonicalize(&self.esp_payload_dir()).map_err(|e| e.to_string())?) {
                return Err(format!("ESP 载荷源路径越界：{src}"));
            }
            // 源与目标同一路径时绝不能 copy：fs::copy 先打开目标截断，
            // 自拷会把 shim/grubx64 变成 0 字节（UEFI 报 LoadImage: Unsupported）
            if s == d {
                continue;
            }
            if let Some(p) = d.parent() {
                fs::create_dir_all(p).map_err(|e| e.to_string())?;
            }
            fs::copy(&s, &d).map_err(|e| format!("复制 {src} 失败: {e}"))?;
        }
        // 注意：ESP 上 grub.cfg 的接管写入放在 verify 之后的 step_takeover——
        // 断言失败时 ESP 仍指向暂存分区，重启自动重入 setup（P0 可重入契约）。
        self.log_line(tx, "ESP 引导文件已就位（shim/grub + AOSBOOT 主菜单），接管待断言通过后执行");
        Ok(())
    }

    /// 从当前（已改写）的 BLS 条目生成 rescue 自救菜单。
    /// 取 loader/entries 下第一个 .conf 的 linux/initrd/options，交给 core::grub::rescue_cfg
    /// 追加 nomodeset，保证内核路径与 root/LUKS 参数和主条目一致。
    fn write_rescue_cfg(&mut self, tx: &Sender<EngineEvent>) -> Result<(), String> {
        let entries = bls::entries_dir(&self.boot_mnt().to_string_lossy());
        let rd = fs::read_dir(&entries).map_err(|e| format!("读取 {entries} 失败: {e}"))?;
        let mut kernel = None;
        let mut initrd = None;
        let mut options = None;
        for e in rd.flatten() {
            if e.path().extension().map(|x| x == "conf").unwrap_or(false) {
                let text = fs::read_to_string(e.path()).map_err(|err| err.to_string())?;
                for line in text.lines() {
                    if let Some(v) = line.strip_prefix("linux ").and_then(|s| s.split_whitespace().next()) {
                        kernel = Some(v.to_string());
                    } else if let Some(v) = line.strip_prefix("initrd ").and_then(|s| s.split_whitespace().next()) {
                        initrd = Some(v.to_string());
                    } else if let Some(v) = line.strip_prefix("options ") {
                        options = Some(v.trim().to_string());
                    }
                }
                if kernel.is_some() && initrd.is_some() && options.is_some() {
                    break;
                }
            }
        }
        let (k, i, o) = (
            kernel.ok_or("BLS 条目缺少 linux 路径，无法生成 rescue 菜单")?,
            initrd.ok_or("BLS 条目缺少 initrd 路径，无法生成 rescue 菜单")?,
            options.ok_or("BLS 条目缺少 options，无法生成 rescue 菜单")?,
        );
        let path = self.boot_mnt().join(grub::RESCUE_CFG_REL);
        fs::write(&path, grub::rescue_cfg(&k, &i, &o))
            .map_err(|e| format!("写 rescue 菜单失败: {e}"))?;
        self.log_line(tx, format!("rescue 兜底菜单已落位 {}", path.display()));
        Ok(())
    }

    /// 7b. 引导接管：断言通过后才改写 ESP 三路径 grub.cfg 指向正式系统。
    /// 此后任何失败都不再能回到暂存 setup，因此写入本身要求原子成功并 sync。
    fn step_takeover(&mut self, _plan: &InstallPlan, tx: &Sender<EngineEvent>) -> Result<(), String> {
        let esp_mnt = self.esp_mnt();
        for t in grub::esp_cfg_targets() {
            let p = esp_mnt.join(t);
            if let Some(parent) = p.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            fs::write(&p, grub::esp_shell_cfg()).map_err(|e| format!("写 {t} 失败: {e}"))?;
        }
        // 接管后内容断言：三路径 cfg 均已指向 AOSBOOT（写坏即报，暂存已不可回但系统已验证可引导）
        let checks = verify::takeover_assertions(&esp_mnt, &grub::esp_shell_cfg());
        if !verify::all_ok(&checks) {
            let bad: Vec<String> = verify::failures(&checks)
                .iter()
                .map(|c| format!("{}: {}", c.name, c.detail))
                .collect();
            return Err(format!("引导接管断言未通过：{}", bad.join("；")));
        }
        self.run_ok(tx, &Cmd::new(&["sync", "-f", &esp_mnt.to_string_lossy()], "ESP 落盘同步"))?;
        self.log_line(tx, "ESP 引导已接管：grub.cfg 三路径指向 AOSBOOT（暂存 cfg 已被替换）");
        Ok(())
    }

    /// 8. 引导断言：失败即终止（暂存分区保留，重启自动重入）
    fn step_verify(&mut self, plan: &InstallPlan, tx: &Sender<EngineEvent>) -> Result<(), String> {
        let root_uuid = self.state.context.root_uuid.clone().ok_or("root UUID 未知")?;
        let luks_uuid = if plan.encrypt { self.state.context.luks_uuid.clone() } else { None };
        let checks = verify::boot_assertions(&self.boot_mnt(), &self.esp_mnt(), &root_uuid, luks_uuid.as_deref());
        let mut bad: Vec<String> = Vec::new();
        for c in &checks {
            if c.ok {
                self.log_line(tx, format!("断言通过：{}", c.name));
            } else {
                self.log_line(tx, format!("断言失败：{} — {}", c.name, c.detail));
                bad.push(format!("{}: {}", c.name, c.detail));
            }
        }
        if !verify::all_ok(&checks) {
            return Err(format!("引导断言未通过（{} 项）：{}", bad.len(), bad.join("；")));
        }
        Ok(())
    }

    /// 9. efibootmgr 永久启动项：尽力而为；绝不删除非 AOS 启动项（Windows 保留）
    fn step_efiboot(&mut self, plan: &InstallPlan, tx: &Sender<EngineEvent>) -> Result<(), String> {
        let esp_num = self.state.context.esp_num;
        // 启动项标签带上槽位参数；真正的内核 cmdline 由 step_bls 写入 BLS options。
        // 固件本身不解析这个标签，它只是给人看的审计标记。
        let label = format!("AOS ({})", boot_cmdline(SlotId::A, 1));
        let cmd = Cmd::new(
            &[
                "efibootmgr",
                "-c",
                "-d",
                &plan.disk,
                "-p",
                &esp_num.to_string(),
                "-L",
                &label,
                "-l",
                r"\EFI\BOOT\BOOTX64.EFI",
            ],
            "创建 UEFI 启动项 AOS（指向 fallback 路径）",
        );
        match self.run_best_effort(tx, &cmd) {
            Some(out) => {
                // 从输出解析 Boot####，设置一次性 BootNext 保证本次重启进 AOS
                if let Some(num) = parse_boot_num(&out.out_trim()) {
                    let nx = Cmd::new(&["efibootmgr", "-n", &num], "设置 BootNext 指向新 AOS 项");
                    let _ = self.run_best_effort(tx, &nx);
                }
            }
            None => self.log_line(tx, "efibootmgr 不可用/被固件拒绝；fallback 路径已确保可引导（断言已过）"),
        }

        // 初始 A/B 槽位状态写进目标根的 /var/lib/aos（不是 staging 宿主机）。
        // 失败仅告警：槽位状态缺失时 agent 侧按未初始化处理，不破坏既有安装流程。
        match self.detect_deployment() {
            Ok((_os, dep)) => {
                let slot_dir = dep.join("var/lib/aos");
                match SlotStore::open(&slot_dir) {
                    Ok(mut slots) => match slots.initialize() {
                        Ok(_) => self.log_line(tx, format!("A/B 槽位初始化完成：{}", slot_dir.display())),
                        Err(e) => self.log_line(tx, format!("A/B 槽位初始化失败（不阻断安装）：{e}")),
                    },
                    Err(e) => self.log_line(tx, format!("A/B 槽位状态目录打不开（不阻断安装）：{e}")),
                }
            }
            Err(e) => self.log_line(tx, format!("A/B 槽位初始化跳过（未能定位部署目录）：{e}")),
        }
        Ok(())
    }

    /// 10. 删除暂存分区 + growpart + btrfs resize（仅在全部成功后执行）
    fn step_finalize(&mut self, plan: &InstallPlan, tx: &Sender<EngineEvent>) -> Result<(), String> {
        let stage_num = self.state.context.stage_num;
        let root_num = self.state.context.root_num;
        self.run_ok(tx, &Cmd::new(&["sync", "-f", &self.opts.base.to_string_lossy()], "落盘同步"))?;
        for c in partition::delete_partition(&plan.disk, stage_num) {
            self.run_ok(tx, &c)?;
        }
        self.log_line(tx, "暂存分区已删除（此前任何失败路径都不会走到这里）");
        for c in partition::plan_absorb_stage(&plan.disk, root_num) {
            self.run_ok(tx, &c)?;
        }
        // 卸载与关闭：尽力而为，失败不影响安装结果
        let _ = self.run_best_effort(tx, &Cmd::sh(format!("umount {:?}", self.esp_mnt()), "卸载 ESP"));
        let _ = self.run_best_effort(tx, &Cmd::sh(format!("umount {:?}", self.boot_mnt()), "卸载 /boot"));
        let _ = self.run_best_effort(tx, &Cmd::sh(format!("umount {:?}", self.opts.base), "卸载目标根"));
        if plan.encrypt {
            let _ = self.run_best_effort(tx, &luks::close_cmd());
        }
        Ok(())
    }

    // -- 安全重来 -------------------------------------------------------------

    /// 计划变更 / 用户主动重来：清运行态 + 删除已建 AOS 分区，但绝不动暂存分区。
    pub fn reset_fresh(&mut self, plan: &InstallPlan, tx: &Sender<EngineEvent>) -> Result<(), String> {
        self.teardown_mounts(plan, tx);
        let layout = self.layout(plan)?;
        let stage_num = self.state.context.stage_num;
        for p in layout.aos_leftovers() {
            if p.num == stage_num {
                continue; // 暂存分区是 setup 自身的根，只在成功后删
            }
            partition::assert_deletable(p).map_err(|e| format!("安全校验失败：{e}"))?;
            for c in partition::delete_partition(&plan.disk, p.num) {
                self.run_ok(tx, &c)?;
            }
        }
        self.state = SetupState::default();
        self.state.save(&self.opts.state_path)?;
        Ok(())
    }

    /// 用户显式「安全重来」入口（失败界面用），先发现布局再清理。
    #[allow(dead_code)] // 界面层预留：计划变更时 run() 内部已自动走 reset_fresh
    pub fn reset(&mut self, plan: &InstallPlan, tx: &Sender<EngineEvent>) -> Result<(), String> {
        plan.validate().map_err(|e| e.join("; "))?;
        self.discover(plan, tx)?;
        self.reset_fresh(plan, tx)
    }

    fn teardown_mounts(&mut self, plan: &InstallPlan, tx: &Sender<EngineEvent>) {
        let _ = self.run_best_effort(tx, &Cmd::sh(format!("umount -l {:?}", self.esp_mnt()), "卸载 ESP"));
        let _ = self.run_best_effort(tx, &Cmd::sh(format!("umount -l {:?}", self.boot_mnt()), "卸载 /boot"));
        let _ = self.run_best_effort(tx, &Cmd::sh(format!("umount -l {:?}", self.opts.base), "卸载目标根"));
        if plan.encrypt {
            let _ = self.run_best_effort(tx, &luks::close_cmd());
        }
    }
}

/// 命令展示文本：不泄露 stdin（口令）
fn display_cmd(cmd: &Cmd) -> String {
    cmd.argv.join(" ")
}

/// 从 efibootmgr 输出解析 Boot#### 的十六进制号
fn parse_boot_num(text: &str) -> Option<String> {
    let idx = text.find("Boot")?;
    let tail = &text[idx + 4..];
    let hex: String = tail.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
    if hex.len() == 4 {
        Some(hex.to_ascii_uppercase())
    } else {
        None
    }
}

/// 读取暂存包清单 staging.json（P0 契约：大小/需求不硬编码）。
/// 位置约定：{images_dir}/staging.json，兜底 /staging.json。缺失时返回 None，
/// 由调用方使用保守默认值并记日志（core API 缺口，见交付报告）。
pub fn load_manifest(images_dir: &str) -> Option<StagingManifest> {
    for p in [PathBuf::from(images_dir).join("staging.json"), PathBuf::from("/staging.json")] {
        if let Ok(text) = fs::read_to_string(&p) {
            if let Ok(m) = StagingManifest::from_json(&text) {
                return Some(m);
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::FakeProbe;
    use aos_installer_core::model::{Account, InstallMode, Network};
    use aos_installer_core::partition::{PartInfo, LINUX_GUID, MS_DATA_GUID, MS_RECOVERY_GUID, ESP_GUID};
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::mpsc::channel;

    // -- Mock 执行器：记录 argv/stdin，可编程注入输出与失败，并模拟 sgdisk 改表 --
    struct MockExec {
        calls: Rc<RefCell<Vec<(Vec<String>, Option<Vec<u8>>)>>>,
        disk: Rc<RefCell<DiskInfo>>,
        /// (argv 包含子串, 退出码, stdout)
        rules: Vec<(String, i32, String)>,
        fail_at: Option<usize>,
        n: Rc<std::cell::Cell<usize>>,
    }

    impl MockExec {
        fn new(disk: Rc<RefCell<DiskInfo>>) -> Self {
            Self {
                calls: Rc::new(RefCell::new(Vec::new())),
                disk,
                rules: Vec::new(),
                fail_at: None,
                n: Rc::new(std::cell::Cell::new(0)),
            }
        }
        fn on(mut self, contains: &str, code: i32, stdout: &str) -> Self {
            self.rules.push((contains.into(), code, stdout.into()));
            self
        }
        fn fail_at_call(mut self, i: usize) -> Self {
            self.fail_at = Some(i);
            self
        }
    }

    impl Executor for MockExec {
        fn run(&mut self, cmd: &Cmd) -> Result<CmdOutput, String> {
            let idx = self.n.get();
            self.n.set(idx + 1);
            self.calls.borrow_mut().push((cmd.argv.clone(), cmd.stdin.clone()));
            if self.fail_at == Some(idx) {
                return Ok(CmdOutput { code: 1, stdout: vec![], stderr: b"injected failure".to_vec() });
            }
            let joined = cmd.argv.join(" ");
            for (pat, code, out) in &self.rules {
                if joined.contains(pat.as_str()) {
                    return Ok(CmdOutput { code: *code, stdout: out.clone().into_bytes(), stderr: vec![] });
                }
            }
            // 模拟 tar 解包：ESP 载荷只落到命令指定的临时目录，供白名单复制步骤消费。
            if joined.contains("esp.tar.zst") {
                let dest = joined
                    .split("tar -C ")
                    .nth(1)
                    .and_then(|s| s.split(" -xf").next())
                    .map(|s| PathBuf::from(s.trim_matches(['\'', '"'])))
                    .ok_or("无法解析 Mock ESP 解包目标目录")?;
                for (src, _) in grub::esp_efi_files() {
                    let path = dest.join(src);
                    fs::create_dir_all(path.parent().expect("ESP 文件有父目录"))
                        .map_err(|e| e.to_string())?;
                    fs::write(&path, src.as_bytes()).map_err(|e| e.to_string())?;
                }
            }
            // 模拟 blockdev --getsize64：按假象磁盘当前分区表回容量（节点校验用）
            if cmd.argv.first().map(|s| s.as_str()) == Some("blockdev") {
                let dev = cmd.argv.last().cloned().unwrap_or_default();
                let digits: String = dev.chars().rev().take_while(|c| c.is_ascii_digit()).collect();
                let num: u32 = digits.chars().rev().collect::<String>().parse().unwrap_or(0);
                // PartInfo.size 是扇区，blockdev --getsize64 返回字节
                let size = self.disk.borrow().parts.iter().find(|p| p.num == num).map(|p| p.size * SECTOR).unwrap_or(0);
                return Ok(CmdOutput { code: 0, stdout: format!("{size}\n").into_bytes(), stderr: vec![] });
            }
            // 模拟 sgdisk 建区 / 删区，让「写表后重读」路径可测
            if cmd.argv.first().map(|s| s.as_str()) == Some("sgdisk") {
                let mut d = self.disk.borrow_mut();
                let next = d.parts.iter().map(|p| p.num).max().unwrap_or(0) + 1;
                let name = cmd.argv.iter().find_map(|a| a.strip_prefix("--change-name=0:")).unwrap_or("").to_string();
                let spec = cmd.argv.iter().find(|a| a.starts_with("--new=0:")).cloned().unwrap_or_default();
                let (start, end) = spec
                    .strip_prefix("--new=0:")
                    .and_then(|s| s.split_once(':'))
                    .unwrap_or(("0", "0"));
                let start: u64 = start.parse().unwrap_or(0);
                let end: u64 = end.parse().unwrap_or(0);
                d.parts.push(PartInfo {
                    num: next,
                    start,
                    size: end.saturating_sub(start),
                    name,
                    type_guid: LINUX_GUID.into(),
                    fstype: None,
                });
            } else if cmd.argv.first().map(|s| s.as_str()) == Some("sfdisk")
                && cmd.argv.iter().any(|a| a == "--delete")
            {
                let num: u32 = cmd.argv.last().and_then(|a| a.parse().ok()).unwrap_or(0);
                self.disk.borrow_mut().parts.retain(|p| p.num != num);
            }
            Ok(CmdOutput { code: 0, stdout: vec![], stderr: vec![] })
        }
    }

    fn base_disk() -> DiskInfo {
        DiskInfo {
            path: "/dev/vda".into(),
            size: 100 << 30,
            parts: vec![
                PartInfo { num: 1, start: 2048, size: 1_048_576, name: "EFI".into(), type_guid: ESP_GUID.into(), fstype: Some("vfat".into()) },
                PartInfo { num: 2, start: 2097152, size: 40_000_000, name: "BasicData".into(), type_guid: MS_DATA_GUID.into(), fstype: Some("ntfs".into()) },
                PartInfo { num: 3, start: 42_000_000, size: 100_000, name: "Recovery".into(), type_guid: MS_RECOVERY_GUID.into(), fstype: None },
                PartInfo { num: 5, start: 60_000_000, size: 14_000_000, name: "AOSSTAGE".into(), type_guid: LINUX_GUID.into(), fstype: Some("ext4".into()) },
            ],
        }
    }

    fn plan(encrypt: bool) -> InstallPlan {
        InstallPlan {
            disk: "/dev/vda".into(),
            mode: InstallMode::Alongside,
            encrypt,
            account: Account {
                user: "amy".into(),
                password: "s3cret-pass".into(),
                hostname: "aos-lab".into(),
                lang: "zh_CN.UTF-8".into(),
                keyboard: "us".into(),
                timezone: "Asia/Shanghai".into(),
            },
            network: Network::Wifi { ssid: "home".into(), password: "wifiPW".into() },
            ssh: true,
            stage_part: Some("/dev/vda5".into()),
            images_dir: "/images".into(),
        }
    }

    /// 预置「载荷已展开」的文件系统假象：BLS 条目、内核文件、ESP 载荷文件
    fn seed_payload(base: &Path) {
        let boot = base.join("boot");
        fs::create_dir_all(boot.join("loader/entries")).unwrap();
        fs::create_dir_all(boot.join("ostree/deploy/aos")).unwrap();
        fs::write(
            boot.join("loader/entries/aos-6.17.conf"),
            "title=AOS (6.17)\nversion=6.17\nlinux /boot/ostree/deploy/aos/vmlinuz-6.17\ninitrd /boot/ostree/deploy/aos/initramfs-6.17.img\noptions ostree=/ostree/boot.1/aos/abc root=UUID=old rd.luks.uuid=stale nomodeset quiet\n",
        )
        .unwrap();
        fs::write(boot.join("ostree/deploy/aos/vmlinuz-6.17"), b"k").unwrap();
        fs::write(boot.join("ostree/deploy/aos/initramfs-6.17.img"), b"i").unwrap();
        let esp = base.join("boot/efi");
        fs::create_dir_all(esp.join("EFI/fedora")).unwrap();
        fs::write(esp.join("EFI/fedora/shimx64.efi"), b"shim").unwrap();
        fs::write(esp.join("EFI/fedora/grubx64.efi"), b"grub").unwrap();
        let dep = base.join("ostree/deploy/aos/deploy/abc123.0/etc");
        fs::create_dir_all(dep.join("aos")).unwrap();
    }

    fn default_mock_exec(disk: Rc<RefCell<DiskInfo>>) -> MockExec {
        MockExec::new(disk)
            .on("cryptsetup luksUUID", 0, "luks-uuid-1\n")
            .on("blkid -s UUID -o value /dev/mapper/aosroot", 0, "ROOTUUID\n")
            .on("blkid -s UUID -o value /dev/vda6", 0, "BOOTUUID\n")
            .on("blkid -s UUID -o value /dev/vda1", 0, "ESPUUID\n")
            .on("blkid -s UUID -o value /dev/vda7", 0, "ROOTUUID\n")
            .on("openssl passwd", 0, "$6$rounds=abc$hash\n")
            .on("efibootmgr -c", 0, "Boot0005* AOS\tHD(1,GPT,...)\n")
    }

    struct Harness {
        tmp: tempfile::TempDir,
        disk: Rc<RefCell<DiskInfo>>,
        state_path: PathBuf,
        base: PathBuf,
    }

    impl Harness {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let base = tmp.path().join("root");
            fs::create_dir_all(&base).unwrap();
            seed_payload(&base);
            let disk = Rc::new(RefCell::new(base_disk()));
            let state_path = tmp.path().join("state.json");
            Self { tmp, disk, state_path, base }
        }

        fn engine(&self, exec: MockExec, reboot: bool) -> Engine {
            let probe = FakeProbe::shared(self.disk.clone(), "/dev/vda5");
            let opts = RunOptions { state_path: self.state_path.clone(), base: self.base.clone(), reboot };
            Engine::new(Box::new(exec), Box::new(probe), opts).unwrap()
        }

        fn run(&mut self, exec: MockExec, p: &InstallPlan) -> Result<(), String> {
            let (tx, _rx) = channel();
            self.engine(exec, false).run(p, &tx)
        }
    }

    fn calls_contains(calls: &[(Vec<String>, Option<Vec<u8>>)], pat: &str) -> bool {
        calls.iter().any(|(argv, _)| argv.join(" ").contains(pat))
    }

    #[test]
    fn full_success_sequence_encrypted() {
        let mut h = Harness::new();
        let exec = default_mock_exec(h.disk.clone());
        let calls = exec.calls.clone();
        let p = plan(true);
        h.run(exec, &p).expect("完整序列应成功");

        let c = calls.borrow();
        // 执行序列覆盖 spec §4.2 全部环节
        assert!(calls_contains(&c, "sgdisk") && calls_contains(&c, "AOSBOOT"));
        assert!(calls_contains(&c, "AOSROOT"));
        assert!(calls_contains(&c, "cryptsetup luksFormat"));
        assert!(calls_contains(&c, "cryptsetup open"));
        assert!(calls_contains(&c, "sha256sum -c"));
        assert!(calls_contains(&c, "zstd -dc /images/root.img.zst"));
        assert!(calls_contains(&c, "dd of=/dev/mapper/aosroot"));
        assert!(calls_contains(&c, "btrfstune"));
        assert!(calls_contains(&c, "tar -C"));
        assert!(calls_contains(&c, "ssh-keygen -A"));
        assert!(calls_contains(&c, "restorecon -RF /etc/ssh"));
        assert!(calls_contains(&c, "firewall-offline-cmd --zone=public --add-service=ssh"));
        assert!(calls_contains(&c, "efibootmgr -c"));
        assert!(calls_contains(&c, "efibootmgr -n 0005"));
        assert!(calls_contains(&c, "aos.slot=a"), "UEFI 启动项标签应标记 A/B 槽位");
        // A/B 接线：BLS cmdline 带槽位参数，初始槽位状态落在目标根的 /var/lib/aos
        let bls = fs::read_to_string(h.base.join("boot/loader/entries/aos-6.17.conf")).unwrap();
        assert!(bls.contains("aos.slot=a aos.generation=1"), "BLS 缺少槽位参数: {bls}");
        let slot = fs::read_to_string(
            h.base.join("ostree/deploy/aos/deploy/abc123.0/var/lib/aos/slot.json"),
        ).expect("装机完成应写出 slot.json");
        assert!(slot.contains("\"active\": \"a\""), "初始活动槽必须是 a: {slot}");
        assert!(calls_contains(&c, "sfdisk --force --no-reread --no-tell-kernel -N"));
        assert!(calls_contains(&c, "btrfs filesystem resize max /mnt/aosroot"));
        // 暂存分区删除（全部成功后）
        assert!(calls_contains(&c, "sfdisk --force --no-reread --delete /dev/vda 5"));
        assert!(!FakeProbe::has_part_named(&h.disk, "AOSSTAGE"), "成功后暂存分区必须删除");
        // 口令经 stdin 且无尾部换行
        let fmt = c.iter().find(|(a, _)| a.join(" ").contains("luksFormat")).unwrap();
        assert_eq!(fmt.1.as_deref().unwrap(), b"s3cret-pass");
        drop(c);

        // 状态文件：全部完成
        let st = SetupState::load(&h.state_path).unwrap().unwrap();
        assert_eq!(st.completed.len(), STEPS.len());
        assert_eq!(st.context.root_uuid.as_deref(), Some("ROOTUUID"));
        assert_eq!(st.context.luks_uuid.as_deref(), Some("luks-uuid-1"));

        // BLS 改写结果：rd.luks.uuid + root=UUID + 无 nomodeset + /boot 前缀修正
        let bls_text = fs::read_to_string(h.base.join("boot/loader/entries/aos-6.17.conf")).unwrap();
        assert!(bls_text.contains("rd.luks.uuid=luks-uuid-1"));
        assert!(bls_text.contains("root=UUID=ROOTUUID"));
        assert!(!bls_text.contains("nomodeset"));
        assert!(bls_text.contains("linux /ostree/deploy/aos/vmlinuz-6.17"));

        // fstab / owner.conf / Wi-Fi / 引导链文件
        let dep = h.base.join("ostree/deploy/aos/deploy/abc123.0");
        let fstab_text = fs::read_to_string(dep.join("etc/fstab")).unwrap();
        assert!(fstab_text.contains("/dev/disk/by-uuid/BOOTUUID  /boot"));
        assert!(fstab_text.contains("/dev/disk/by-uuid/ESPUUID   /boot/efi"));
        let owner = fs::read_to_string(dep.join("etc/aos/owner.conf")).unwrap();
        assert!(owner.contains("AOS_OWNER_USER='amy'") && owner.contains("$6$rounds=abc$hash"));
        assert!(fs::read_to_string(dep.join("etc/NetworkManager/system-connections/aos-home.nmconnection")).unwrap().contains("psk=wifiPW"));
        let esp = h.base.join("boot/efi");
        assert!(esp.join("EFI/BOOT/BOOTX64.EFI").exists());
        assert!(esp.join("EFI/BOOT/grub.cfg").exists());
        assert!(esp.join("EFI/fedora/grub.cfg").exists());
        assert!(esp.join("EFI/aos/grub.cfg").exists());
        assert!(h.base.join("boot/grub2/aos.cfg").exists());
    }

    #[test]
    fn resume_after_mid_failure() {
        let mut h = Harness::new();
        let p = plan(true);
        // 第一次：在载荷展开（root 镜像 dd 之前，规则匹配 zstd -dc /images/root.img.zst 的调用序号）注入失败。
        // 用 fail_at 精确定位：先跑一遍统计太脆，改为规则注入：让 unpack 命令失败。
        let exec1 = default_mock_exec(h.disk.clone()).on("root.img.zst", 1, "");
        let calls1 = exec1.calls.clone();
        let err = h.run(exec1, &p).expect_err("载荷展开应失败");
        assert!(err.contains("展开根文件系统镜像"), "{err}");
        let st1 = SetupState::load(&h.state_path).unwrap().unwrap();
        assert!(st1.done("partition") && st1.done("luks") && !st1.done("payload"));
        // 暂存分区必须还在（任何失败都不删）
        assert!(FakeProbe::has_part_named(&h.disk, "AOSSTAGE"));
        // Windows 分区纹丝不动
        assert!(h.disk.borrow().parts.iter().any(|p| p.name == "BasicData"));
        let c1 = calls1.borrow();
        let luks_formats = c1.iter().filter(|(a, _)| a.join(" ").contains("luksFormat")).count();
        assert_eq!(luks_formats, 1);

        // 第二次：同一状态文件续跑
        let exec2 = default_mock_exec(h.disk.clone());
        let calls2 = exec2.calls.clone();
        h.run(exec2, &p).expect("续跑应成功");
        let c2 = calls2.borrow();
        // 已完成步骤不重做：不再 luksFormat、不再建区
        assert!(!calls_contains(&c2, "luksFormat"), "luksFormat 不得重复执行");
        assert!(!calls_contains(&c2, "--change-name=0:AOSBOOT"), "分区不得重建");
        // 但载荷与后续必须补跑，暂存最终删除
        assert!(calls_contains(&c2, "root.img.zst"));
        assert!(calls_contains(&c2, "--delete /dev/vda 5"));
        assert!(!FakeProbe::has_part_named(&h.disk, "AOSSTAGE"));
        let st2 = SetupState::load(&h.state_path).unwrap().unwrap();
        assert_eq!(st2.completed.len(), STEPS.len());
    }

    #[test]
    fn plain_nonencrypted_path() {
        let mut h = Harness::new();
        let exec = default_mock_exec(h.disk.clone());
        let calls = exec.calls.clone();
        let p = plan(false);
        h.run(exec, &p).expect("非加密路径应完整走通");
        let c = calls.borrow();
        // 全程无 cryptsetup
        assert!(!calls_contains(&c, "cryptsetup"), "非加密不得触碰 cryptsetup");
        // 直接在裸分区 mkfs.btrfs + 直写
        assert!(calls_contains(&c, "mkfs.btrfs -f -L AOSROOT /dev/vda7"));
        assert!(calls_contains(&c, "dd of=/dev/vda7"));
        assert!(calls_contains(&c, "--delete /dev/vda 5"));
        drop(c);
        // BLS 无 rd.luks.uuid 残留（fixture 里故意留了 stale 值）
        let bls_text = fs::read_to_string(h.base.join("boot/loader/entries/aos-6.17.conf")).unwrap();
        assert!(!bls_text.contains("rd.luks.uuid"));
        assert!(bls_text.contains("root=UUID=ROOTUUID"));
        // 非加密时 root_uuid 从裸分区 blkid 读取
        let st = SetupState::load(&h.state_path).unwrap().unwrap();
        assert_eq!(st.context.root_uuid.as_deref(), Some("ROOTUUID"));
    }

    #[test]
    fn boot_assertion_failure_keeps_stage_and_stops() {
        let mut h = Harness::new();
        // 破坏引导链：删掉内核文件，让断言失败
        fs::remove_file(h.base.join("boot/ostree/deploy/aos/vmlinuz-6.17")).unwrap();
        let exec = default_mock_exec(h.disk.clone());
        let calls = exec.calls.clone();
        let p = plan(true);
        let err = h.run(exec, &p).expect_err("断言失败必须终止");
        assert!(err.contains("引导断言未通过"), "{err}");
        let vi = step_index("verify");
        let c = calls.borrow();
        // verify 之后的步骤一律未执行：暂存不删、不扩容、不建 NVRAM 项
        assert!(!calls_contains(&c, "--delete /dev/vda 5"));
        assert!(!calls_contains(&c, "growpart"));
        assert!(!calls_contains(&c, "efibootmgr"));
        drop(c);
        assert!(FakeProbe::has_part_named(&h.disk, "AOSSTAGE"), "断言失败后暂存分区必须保留以便重入");
        let st = SetupState::load(&h.state_path).unwrap().unwrap();
        assert!(st.done("bootloader") && !st.done("verify"));
        assert_eq!(st.completed.len(), vi);
    }

    #[test]
    fn plan_change_triggers_safe_reset() {
        let mut h = Harness::new();
        let p1 = plan(true);
        let exec = default_mock_exec(h.disk.clone());
        h.run(exec, &p1).expect("第一轮成功");
        // 人为把状态改回「只完成 partition」并换一个计划指纹场景：
        // 直接构造旧状态文件 + 新计划（用户名不同）
        let mut st = SetupState::load(&h.state_path).unwrap().unwrap();
        st.completed = vec!["partition".into()];
        st.fingerprint = plan_fingerprint(&p1);
        st.context.stage_num = 5;
        st.save(&h.state_path).unwrap();
        // 恢复假磁盘：删掉暂存分区之外的 AOS 分区被 reset 模拟——先补回 AOSBOOT/AOSROOT
        {
            let mut d = h.disk.borrow_mut();
            d.parts.push(PartInfo { num: 6, start: 44_000_000, size: 2_048_000, name: "AOSBOOT".into(), type_guid: LINUX_GUID.into(), fstype: Some("ext4".into()) });
            d.parts.push(PartInfo { num: 7, start: 46_048_000, size: 13_000_000, name: "AOSROOT".into(), type_guid: LINUX_GUID.into(), fstype: None });
            d.parts.push(PartInfo { num: 5, start: 60_000_000, size: 14_000_000, name: "AOSSTAGE".into(), type_guid: LINUX_GUID.into(), fstype: Some("ext4".into()) });
        }
        let mut p2 = plan(true);
        p2.account.user = "bob".into();
        let exec2 = default_mock_exec(h.disk.clone());
        let calls2 = exec2.calls.clone();
        h.run(exec2, &p2).expect("计划变更后应安全重来并成功");
        let c = calls2.borrow();
        // 重来：旧 AOSBOOT/AOSROOT 被删除重建，但暂存分区保留到最后
        assert!(calls_contains(&c, "--delete /dev/vda 6") || calls_contains(&c, "--delete /dev/vda 7"));
        assert!(calls_contains(&c, "luksFormat"), "重来后 LUKS 必须重新格式化");
        assert!(calls_contains(&c, "--delete /dev/vda 5"));
        assert!(!FakeProbe::has_part_named(&h.disk, "AOSSTAGE"));
        // 重建后 AOSBOOT 只有一份（重复残留被安全重来清理）
        let boot_count = h.disk.borrow().parts.iter().filter(|p| p.name == "AOSBOOT").count();
        assert_eq!(boot_count, 1, "重建后应只剩一份 AOSBOOT");
        // Windows 分区仍在
        assert!(h.disk.borrow().parts.iter().any(|p| p.name == "BasicData"));
    }

    #[test]
    fn reboot_cmd_only_when_requested() {
        let h = Harness::new();
        let p = plan(false);
        let (tx, _rx) = channel();
        let exec = default_mock_exec(h.disk.clone());
        let calls = exec.calls.clone();
        let mut e = h.engine(exec, true);
        e.run(&p, &tx).unwrap();
        assert!(calls_contains(&calls.borrow(), "systemctl reboot"));
        // 未开启时不重启
        let h2 = Harness::new();
        let (tx2, _rx2) = channel();
        let exec2 = default_mock_exec(h2.disk.clone());
        let calls2 = exec2.calls.clone();
        let mut e2 = h2.engine(exec2, false);
        e2.run(&p, &tx2).unwrap();
        assert!(!calls_contains(&calls2.borrow(), "systemctl reboot"));
    }

    #[test]
    fn ringlog_evicts_oldest_and_exports() {
        let mut r = RingLog::new(3);
        for i in 0..5 {
            r.push(format!("line{i}"));
        }
        assert_eq!(r.len(), 3);
        assert_eq!(r.lines(), vec!["line2", "line3", "line4"]);
        assert_eq!(r.export(), "line2\nline3\nline4\n");
    }

    #[test]
    fn state_roundtrip_and_fingerprint() {
        let td = tempfile::tempdir().unwrap();
        let path = td.path().join("sub/state.json");
        let mut st = SetupState::default();
        st.fingerprint = "abc".into();
        st.mark("partition");
        st.mark("partition"); // 幂等
        st.context.root_uuid = Some("U1".into());
        st.save(&path).unwrap();
        let got = SetupState::load(&path).unwrap().unwrap();
        assert_eq!(got, st);
        assert_eq!(got.completed, vec!["partition"]);
        assert!(SetupState::load(&td.path().join("none.json")).unwrap().is_none());

        let f1 = plan_fingerprint(&plan(true));
        let mut p = plan(true);
        assert_eq!(plan_fingerprint(&p), f1);
        p.encrypt = false;
        assert_ne!(plan_fingerprint(&p), f1);
    }

    #[test]
    fn parse_boot_number() {
        assert_eq!(parse_boot_num("Boot0005* AOS\tHD(1,GPT)"), Some("0005".into()));
        assert_eq!(parse_boot_num("no numbers here"), None);
    }

    #[test]
    fn erase_disk_mode_rejected() {
        let mut h = Harness::new();
        let mut p = plan(true);
        p.mode = InstallMode::EraseDisk;
        let exec = default_mock_exec(h.disk.clone());
        let err = h.run(exec, &p).expect_err("整盘模式必须被拒绝");
        assert!(err.contains("Alongside"), "{err}");
    }

    #[test]
    fn orphan_partition_healed_and_recreated() {
        let mut h = Harness::new();
        // 只建了 AOSBOOT 就崩溃的场景：重入时删除孤立分区并完整重建
        {
            let mut d = h.disk.borrow_mut();
            d.parts.push(PartInfo { num: 6, start: 44_000_000, size: 2_048_000, name: "AOSBOOT".into(), type_guid: LINUX_GUID.into(), fstype: Some("ext4".into()) });
        }
        let exec = default_mock_exec(h.disk.clone());
        let calls = exec.calls.clone();
        h.run(exec, &plan(true)).expect("孤立分区应被自动清理重建");
        let c = calls.borrow();
        assert!(calls_contains(&c, "--delete /dev/vda 6"));
        assert!(calls_contains(&c, "--change-name=0:AOSBOOT"));
        assert!(calls_contains(&c, "--change-name=0:AOSROOT"));
    }
}
