// 安装引擎：分区 → 写入预装根镜像（zstd + dd）→ 扩容/换 UUID → 首启配置
//
// Omarchy 式布局：
//   p1 ESP(512M) + p2 /boot(2G, ext4, 不加密) + p3 根分区(默认 LUKS2/btrfs)
// 根文件系统来自 ISO 里的预装镜像，安装时直接解压写入，不在目标机拉包。
// 写入的仍是真正的 bootc/ostree 部署，升级与回滚能力不变。
//
// 所有步骤都以 root 运行在 live 环境里。输出逐行回传给 UI。

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;

use crate::disk;

/// 预装根分区镜像（zstd）；ISO 上位于 /run/initramfs/live/images
pub fn root_image() -> PathBuf {
    payload_dir().join("root.img.zst")
}

/// 独立 /boot 载荷（内核、initramfs、BLS、grub）
pub fn boot_archive() -> PathBuf {
    payload_dir().join("boot.tar.zst")
}

/// ESP 文件包（tar.zst），内含 shim / grub 引导文件
pub fn esp_archive() -> PathBuf {
    payload_dir().join("esp.tar.zst")
}

fn payload_dir() -> PathBuf {
    PathBuf::from(std::env::var("AOS_IMAGE_DIR").unwrap_or_else(|_| "/var/lib/aos".to_string()))
}

/// 挂载点（放在 /run 上，避免与 ostree 的 /mnt -> /var/mnt 符号链接纠缠）
const TARGET: &str = "/run/aos-target";
const ESP_TEMP: &str = "/run/aos-esp";
const MAPPER: &str = "aos_root";
/// 安装后系统的镜像引用（供 bootc 记录升级来源）
pub const DEFAULT_IMGREF: &str = "localhost/aos-os:1.1";

pub const STEPS: [&str; 5] = [
    "Check target disk",
    "Prepare disk and partitions",
    "Write AOS system image",
    "Apply locale and account",
    "Finish",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Encryption {
    /// 不加密
    None,
    /// LUKS2 口令解锁（默认）
    Luks,
    /// LUKS2 绑定本机 TPM2，自动解锁
    Tpm2,
}

/// 安装方式：整盘擦除，或与已有系统并存（共用现有 ESP）
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InstallMode {
    Erase,
    Alongside,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum StepState {
    Pending,
    Running,
    Ok,
    Failed,
}

pub enum EngineEvent {
    Step(usize, StepState),
    Log(String),
    /// 安装线程提前返回错误；没有这个事件，UI 会永远停在「正在安装」。
    Failed(String),
}

/// Windows 无 U 盘安装的引导信息：临时 live 分区就在目标盘上，
/// 并在 Windows 侧预留好了一段空闲空间。
#[derive(Clone, Debug)]
pub struct Bootstrap {
    /// 目标磁盘（由 AOSLIVE 分区反查）
    pub disk: String,
    /// Windows 预留的空闲扇区区间（不含临时分区）
    pub free: FreeRegion,
    pub temp_label: String,
    pub temp_partuuid: String,
}

#[derive(Clone)]
pub struct Options {
    pub disk: String,
    pub lang_zh: bool,
    pub keyboard: String,
    pub timezone: String,
    pub username: String,
    pub password: String,
    pub luks_pass: String,
    pub encryption: Encryption,
    pub mode: InstallMode,
    pub imgref: String,
    /// 指定并存安装使用的空闲区间（Windows 引导时写入）
    pub free: Option<FreeRegion>,
    /// 无 U 盘引导信息；存在时允许在 live 介质所在磁盘上并存安装
    pub bootstrap: Option<Bootstrap>,
}

pub fn install(opts: &Options, tx: Sender<EngineEvent>) -> Result<(), String> {
    let log = |line: String| {
        let _ = tx.send(EngineEvent::Log(line));
    };
    let send_step = |tx: &Sender<EngineEvent>, i: usize, s: StepState| {
        let _ = tx.send(EngineEvent::Step(i, s));
    };

    // 1. 检查磁盘
    send_step(&tx, 0, StepState::Running);
    if opts.bootstrap.is_some() && opts.mode != InstallMode::Alongside {
        return fail(&tx, 0, "无 U 盘安装只支持并存模式，不能整盘擦除".to_string());
    }
    if !fs::metadata(&opts.disk)
        .map(|m| m.file_type().is_block_device())
        .unwrap_or(false)
    {
        return fail(&tx, 0, format!("{} 不是块设备", opts.disk));
    }
    if opts.encryption == Encryption::Tpm2 {
        return fail(&tx, 0, "本版暂不支持 TPM2 自动解锁，请选择 LUKS 口令或关闭加密".to_string());
    }
    let size_gib = disk_size_gib(&opts.disk).unwrap_or(0.0);
    if size_gib < 16.0 {
        return fail(&tx, 0, format!("磁盘只有 {size_gib:.1} GiB，至少需要 16 GiB"));
    }
    let name = opts.disk.trim_start_matches("/dev/").to_string();
    let bootstrapped = opts.bootstrap.is_some();
    if !bootstrapped {
        if Some(name.clone()) == disk::live_disk_name() {
            return fail(&tx, 0, "目标磁盘是当前安装器所在的启动盘".to_string());
        }
        if !disk::mounted_partitions(&opts.disk).is_empty() {
            return fail(&tx, 0, "目标磁盘上有分区处于挂载状态".to_string());
        }
    } else {
        // 无 U 盘安装：live 介质本身就是目标盘上的临时分区，不能因此拒绝。
        let mounted = disk::mounted_partitions(&opts.disk);
        if let Some(dev) = mounted.first() {
            log(format!("Bootstrap mode: {dev} is the live media on the target disk"));
        }
    }
    let mut alongside: Option<(String, FreeRegion)> = None;
    if opts.mode == InstallMode::Alongside {
        let Some(esp) = find_esp(&opts.disk) else {
            return fail(&tx, 0, "目标磁盘上没有 EFI 系统分区（ESP），无法并存安装".to_string());
        };
        let free = match opts.free {
            Some(free) => {
                if !region_is_free(&opts.disk, free)? {
                    return fail(&tx, 0, "Windows 预留的空闲空间与现有分区重叠".to_string());
                }
                free
            }
            None => match largest_free_region(&opts.disk) {
                Ok(f) => f,
                Err(e) => return fail(&tx, 0, e),
            },
        };
        let free_gib = (free.end - free.start + 1) as f64 * 512.0 / 1024.0 / 1024.0 / 1024.0;
        if free_gib < 14.0 {
            return fail(
                &tx,
                0,
                format!("磁盘空闲空间只有 {free_gib:.1} GiB，至少需要 14 GiB"),
            );
        }
        log(format!("Alongside install: ESP {esp}, free {free_gib:.1} GiB"));
        alongside = Some((esp, free));
    }
    log(format!("Target disk {}, {size_gib:.1} GiB", opts.disk));
    send_step(&tx, 0, StepState::Ok);

    // 2. 准备磁盘与分区
    send_step(&tx, 1, StepState::Running);
    let _ = run_quiet("cryptsetup", &["close", MAPPER]);
    let _ = run_quiet("umount", &["-R", TARGET]);
    fs::create_dir_all(TARGET).map_err(|e| e.to_string())?;

    let (esp_dev, boot_dev, root_dev) = if let Some((esp, free)) = alongside.clone() {
        let (boot, root) = create_alongside_partitions(&tx, &opts.disk, free, bootstrapped)?;
        log(format!("Created AOS boot {boot}, root {root}"));
        (esp, boot, root)
    } else {
        run(&tx, "wipefs", &["-a", &opts.disk])?;
        run_with_input(
            &tx,
            "sfdisk",
            &[&opts.disk],
            "label: gpt\n\
             size=512M, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name=\"AOSESP\"\n\
             size=2G, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name=\"AOSBOOT\"\n\
             type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name=\"AOSROOT\"\n",
        )?;
        let _ = run_quiet("udevadm", &["settle"]);
        let (esp, boot, root) = partition_paths(&opts.disk)?;
        for dev in [&esp, &boot, &root] {
            wait_for_path(&tx, dev)?;
        }
        run(&tx, "mkfs.vfat", &["-F", "32", "-n", "AOSESP", &esp])?;
        (esp, boot, root)
    };

    // 默认 LUKS 全盘加密：口令复用账户口令，只问一次
    let luks_pass = if opts.encryption == Encryption::Luks {
        if opts.luks_pass.is_empty() {
            opts.password.clone()
        } else {
            opts.luks_pass.clone()
        }
    } else {
        String::new()
    };
    let mut luks_uuid: Option<String> = None;
    let write_dev = if opts.encryption == Encryption::Luks {
        log("Encrypting root partition with LUKS2 (pbkdf2)".to_string());
        run_with_input(
            &tx,
            "cryptsetup",
            &[
                "luksFormat",
                "--type",
                "luks2",
                "--pbkdf",
                "pbkdf2",
                "--cipher",
                "aes-xts-plain64",
                "--key-size",
                "512",
                "--hash",
                "sha256",
                "--batch-mode",
                "--key-file",
                "-",
                &root_dev,
            ],
            &luks_pass,
        )?;
        run_with_input(
            &tx,
            "cryptsetup",
            &["open", "--key-file", "-", &root_dev, MAPPER],
            &luks_pass,
        )?;
        let uuid = capture("cryptsetup", &["luksUUID", &root_dev])?;
        log(format!("LUKS UUID {uuid}"));
        luks_uuid = Some(uuid);
        format!("/dev/mapper/{MAPPER}")
    } else {
        root_dev.clone()
    };
    send_step(&tx, 1, StepState::Ok);

    // 3. 写入预装根镜像、准备 /boot 与 ESP
    send_step(&tx, 2, StepState::Running);
    let image = root_image();
    if !image.is_file() {
        return fail(&tx, 2, format!("根镜像缺失：{}", image.display()));
    }
    let boot_tar = boot_archive();
    if !boot_tar.is_file() {
        return fail(&tx, 2, format!("boot 载荷缺失：{}", boot_tar.display()));
    }
    let archive = esp_archive();
    if !archive.is_file() {
        return fail(&tx, 2, format!("ESP 文件包缺失：{}", archive.display()));
    }
    log(format!(
        "Writing {} ({:.1} GiB compressed) to {write_dev}",
        image.display(),
        file_gib(&image)
    ));
    let cmd = format!(
        "zstd -dc '{}' | dd of='{}' bs=8M iflag=fullblock oflag=direct conv=fsync",
        image.display(),
        write_dev
    );
    run_shell(&tx, &cmd)?;

    // 每个安装使用独立的 btrfs UUID，避免两块 AOS 盘在同一台机器上冲突
    let old_uuid = blkid_uuid(&write_dev)?;
    let new_uuid = random_uuid();
    log(format!("Regenerating filesystem UUID {old_uuid} -> {new_uuid}"));
    run(&tx, "btrfstune", &["-f", "-U", &new_uuid, &write_dev])?;

    run(&tx, "mount", &[&write_dev, TARGET])?;
    fs::create_dir_all(format!("{TARGET}/boot")).map_err(|e| e.to_string())?;
    // GRUB 2.12 读不了带 orphan_file / metadata_csum_seed 的 ext4，会报
    // "unknown filesystem" 和 no such device，因此显式关掉这两个特性。
    run(
        &tx,
        "mkfs.ext4",
        &[
            "-q",
            "-F",
            "-L",
            "AOSBOOT",
            "-O",
            "^orphan_file,^metadata_csum_seed",
            &boot_dev,
        ],
    )?;
    run(&tx, "mount", &[&boot_dev, &format!("{TARGET}/boot")])?;
    fs::create_dir_all(format!("{TARGET}/boot/efi")).map_err(|e| e.to_string())?;
    run(&tx, "mount", &[&esp_dev, &format!("{TARGET}/boot/efi")])?;

    // 内核/initramfs/BLS 放到独立 boot 分区（GRUB 不需要先解锁根）
    run_shell(
        &tx,
        &format!("zstd -dc '{}' | tar -C '{TARGET}/boot' -xf -", boot_tar.display()),
    )?;

    // ESP 文件先解到临时目录；整盘安装直接铺到 ESP，并存安装只放 EFI/aos，
    // 避免覆盖磁盘上已有系统的引导文件。
    let _ = run_quiet("umount", &[ESP_TEMP]);
    let _ = fs::remove_dir_all(ESP_TEMP);
    fs::create_dir_all(ESP_TEMP).map_err(|e| e.to_string())?;
    run_shell(
        &tx,
        &format!("zstd -dc '{}' | tar -C '{}' -xf -", archive.display(), ESP_TEMP),
    )?;
    let esp_root = format!("{TARGET}/boot/efi");
    let esp_dir = if alongside.is_some() {
        let dst = format!("{esp_root}/EFI/aos");
        let _ = fs::remove_dir_all(&dst);
        fs::create_dir_all(format!("{esp_root}/EFI")).map_err(|e| e.to_string())?;
        run(&tx, "cp", &["-a", &format!("{ESP_TEMP}/EFI/fedora"), &dst])?;
        dst
    } else {
        run(&tx, "cp", &["-a", &format!("{ESP_TEMP}/."), &esp_root])?;
        format!("{esp_root}/EFI/fedora")
    };
    let _ = fs::remove_dir_all(ESP_TEMP);

    let boot_uuid = blkid_uuid(&boot_dev)?;
    log(format!("Boot filesystem UUID {boot_uuid}"));
    let mut entries: Vec<BlsEntry> = Vec::new();
    // boot/loader 往往是指向 loader.1 的软链接，按真实路径去重，避免同一条目被处理两次
    let mut seen: Vec<PathBuf> = Vec::new();
    for dir in ["boot/loader/entries", "boot/loader.1/entries"] {
        if let Ok(rd) = fs::read_dir(format!("{TARGET}/{dir}")) {
            for entry in rd.flatten() {
                let path = entry.path();
                if path.extension().map(|e| e == "conf").unwrap_or(false) {
                    let canon = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
                    if seen.contains(&canon) {
                        continue;
                    }
                    if let Some(parsed) =
                        patch_bls(&tx, &path, &old_uuid, &new_uuid, luks_uuid.as_deref())?
                    {
                        seen.push(canon);
                        entries.push(parsed);
                    }
                }
            }
        }
    }
    let cfg = render_esp_grub_cfg(&entries, &boot_uuid);
    write_esp_grub(&esp_root, &cfg)?;
    install_esp_loader(&esp_root, &esp_dir)?;
    log(format!("Wrote ESP boot config ({} entries)", entries.len()));
    run(&tx, "btrfs", &["filesystem", "resize", "max", TARGET])?;
    send_step(&tx, 2, StepState::Ok);

    // 4. 区域、账户、解锁配置与引导项
    send_step(&tx, 3, StepState::Running);
    serial_note("step4 start");
    let esp_uuid = blkid_uuid(&esp_dev)?;
    let etc_dir = deployment_etc(&tx)?;
    let _ = fs::write(format!("{etc_dir}/machine-id"), b"");
    write_fstab(&etc_dir, &boot_uuid, &esp_uuid)?;
    prepare_var(&etc_dir, &tx);
    // 预装镜像可能带着上次首启的完成标记；新装系统必须重新跑一次首启
    if let Ok(os_dirs) = fs::read_dir(format!("{TARGET}/ostree/deploy")) {
        for os in os_dirs.flatten() {
            let _ = fs::remove_file(os.path().join("var/lib/aos/firstboot.done"));
        }
    }
    // 根分区由 initramfs 里的 crypt 模块按 rd.luks.uuid 解锁；
    // 不写 crypttab，避免 systemd 二次激活同一个 LUKS 设备。
    apply_settings(&tx, opts, &etc_dir)?;
    serial_note("step4 owner.conf written");
    if let Some(bootstrap) = &opts.bootstrap {
        write_cleanup(&tx, &etc_dir, bootstrap, &blkid_field(&esp_dev, "PARTUUID"))?;
        remove_temp_boot_entry(&tx, bootstrap);
    }
    serial_note("step4 validate start");
    validate_boot(
        &tx,
        &esp_root,
        &new_uuid,
        &entries,
        luks_uuid.as_deref(),
        &etc_dir,
    )?;
    serial_note("step4 validate done");
    let esp_part = partition_number(&esp_dev).unwrap_or(1);
    register_aos_boot(&tx, &opts.disk, esp_part)?;
    serial_note("step4 efi done");
    let _ = run_quiet("sync", &[]);
    serial_note("step4 sync done");
    let _ = run_quiet("umount", &[&format!("{TARGET}/boot/efi")]);
    let _ = run_quiet("umount", &[&format!("{TARGET}/boot")]);
    let _ = run_quiet("umount", &[TARGET]);
    if opts.encryption == Encryption::Luks {
        let _ = run_quiet("cryptsetup", &["close", MAPPER]);
    }
    send_step(&tx, 3, StepState::Ok);
    serial_note("step4 ok");

    // 5. 完成
    send_step(&tx, 4, StepState::Running);
    log("Installation finished".to_string());
    send_step(&tx, 4, StepState::Ok);
    Ok(())
}

fn fail(tx: &Sender<EngineEvent>, step: usize, msg: String) -> Result<(), String> {
    let _ = tx.send(EngineEvent::Log(format!("ERROR: {msg}")));
    let _ = tx.send(EngineEvent::Step(step, StepState::Failed));
    Err(msg)
}

fn disk_size_gib(dev: &str) -> Option<f64> {
    let name = fs::canonicalize(dev).ok()?.file_name()?.to_string_lossy().to_string();
    let s = fs::read_to_string(format!("/sys/block/{name}/size")).ok()?;
    let sectors: f64 = s.trim().parse().ok()?;
    Some(sectors * 512.0 / 1024.0 / 1024.0 / 1024.0)
}

fn file_gib(path: &Path) -> f64 {
    fs::metadata(path)
        .map(|m| m.len() as f64 / 1024.0 / 1024.0 / 1024.0)
        .unwrap_or(0.0)
}

fn random_uuid() -> String {
    let mut buf = [0u8; 16];
    if let Ok(mut f) = fs::File::open("/dev/urandom") {
        use std::io::Read;
        let _ = f.read_exact(&mut buf);
    }
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        buf[0], buf[1], buf[2], buf[3], buf[4], buf[5], buf[6], buf[7],
        buf[8], buf[9], buf[10], buf[11], buf[12], buf[13], buf[14], buf[15]
    )
}

fn blkid_uuid(dev: &str) -> Result<String, String> {
    let out = Command::new("blkid")
        .args(["-s", "UUID", "-o", "value", dev])
        .output()
        .map_err(|e| format!("调用 blkid 失败：{e}"))?;
    let uuid = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if uuid.is_empty() {
        return Err(format!("无法读取 {dev} 的 UUID"));
    }
    Ok(uuid)
}

fn capture(prog: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(prog)
        .args(args)
        .output()
        .map_err(|e| format!("调用 {prog} 失败：{e}"))?;
    if !out.status.success() {
        return Err(format!("{prog} 失败"));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// /dev/sda -> (/dev/sda1, /dev/sda2, /dev/sda3)，处理 nvme/mmcblk 的 p 分隔
fn partition_paths(disk_dev: &str) -> Result<(String, String, String), String> {
    let base = disk_dev.trim_start_matches("/dev/");
    let prefix = if base.starts_with("nvme") || base.starts_with("mmcblk") {
        format!("{base}p")
    } else {
        base.to_string()
    };
    Ok((
        format!("/dev/{prefix}1"),
        format!("/dev/{prefix}2"),
        format!("/dev/{prefix}3"),
    ))
}

fn partition_number(dev: &str) -> Option<u32> {
    let digits: String = dev
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    digits.parse().ok()
}

fn wait_for_path(tx: &Sender<EngineEvent>, dev: &str) -> Result<(), String> {
    for _ in 0..40 {
        if fs::metadata(dev).is_ok() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    let _ = tx.send(EngineEvent::Log(format!("{dev} 未出现")));
    Err(format!("分区设备 {dev} 未出现"))
}

/// 一条 BLS 解析结果；ESP 的 GRUB 菜单直接由它生成，不再依赖 bootuuid.cfg。
#[derive(Clone)]
struct BlsEntry {
    kernel: String,
    initrd: String,
    options: String,
}

/// 让解锁口令提示可见：去掉 rhgb，固定 quiet/loglevel，禁用 plymouth。
fn sanitize_options(options: &str, luks_uuid: Option<&str>) -> String {
    let mut parts: Vec<String> = options
        .split_whitespace()
        .filter(|p| *p != "rhgb" && !p.starts_with("loglevel=") && !p.starts_with("plymouth.enable="))
        .map(str::to_string)
        .collect();
    if !parts.iter().any(|p| p == "quiet") {
        parts.push("quiet".to_string());
    }
    parts.push("loglevel=3".to_string());
    parts.push("plymouth.enable=0".to_string());
    parts.push("rd.udev.log_level=3".to_string());
    if let Some(uuid) = luks_uuid {
        if !parts.iter().any(|p| p.starts_with("rd.luks.uuid=")) {
            parts.push(format!("rd.luks.uuid={uuid}"));
        }
    }
    // live 环境需要 nomodeset 才能出图（部分 Intel Xe 笔记本 KMS 不可用），
    // 把这个参数带到安装后的系统，否则首启会黑屏。
    if live_uses_nomodeset() && !parts.iter().any(|p| p == "nomodeset") {
        parts.push("nomodeset".to_string());
    }
    parts.join(" ")
}

/// live 内核命令行里是否带了 nomodeset。
fn live_uses_nomodeset() -> bool {
    fs::read_to_string("/proc/cmdline")
        .map(|c| c.split_whitespace().any(|a| a == "nomodeset"))
        .unwrap_or(false)
}

/// 改写 BLS 条目的根 UUID，并规范化加密解锁相关的命令行。
fn patch_bls(
    tx: &Sender<EngineEvent>,
    path: &Path,
    old_uuid: &str,
    new_uuid: &str,
    luks_uuid: Option<&str>,
) -> Result<Option<BlsEntry>, String> {
    let Ok(text) = fs::read_to_string(path) else { return Ok(None) };
    let mut kernel = None;
    let mut initrd = None;
    let mut options = String::new();
    let mut out = String::new();
    for line in text.lines() {
        let mut line = line.replace(old_uuid, new_uuid);
        let trimmed = line.trim_start();
        if let Some(p) = trimmed.strip_prefix("linux ") {
            kernel = Some(p.trim().to_string());
        } else if let Some(p) = trimmed.strip_prefix("options ") {
            options = sanitize_options(p.trim(), luks_uuid);
            line = format!("options {options}");
        } else if let Some(p) = trimmed.strip_prefix("initrd ") {
            initrd = Some(p.trim().to_string());
        }
        out.push_str(&line);
        out.push('\n');
    }
    fs::write(path, out).map_err(|e| format!("更新 {} 失败：{e}", path.display()))?;
    let _ = tx.send(EngineEvent::Log(format!("Updated {}", path.display())));
    Ok(match (kernel, initrd) {
        (Some(kernel), Some(initrd)) => Some(BlsEntry {
            kernel,
            initrd,
            options,
        }),
        _ => None,
    })
}

/// 把关键阶段写到串口，便于无人值守/冷启动排查（无 ttyS0 时静默忽略）。
fn serial_note(msg: &str) {
    if let Ok(mut f) = fs::OpenOptions::new().append(true).open("/dev/ttyS0") {
        let _ = writeln!(f, "AOSDBG {msg}");
    }
}

/// BLS 里的内核/initramfs 路径是相对根文件系统写的（形如 /boot/ostree/...），
/// 而 ESP 菜单把 root 指向 /boot 分区本身，所以要去掉 /boot 前缀，否则 GRUB
/// 会去 /boot/boot/ostree 找文件，内核加载失败后直接黑屏。
fn esp_path(path: &str) -> String {
    let p = path.trim();
    match p.strip_prefix("/boot") {
        Some(rest) if rest.starts_with('/') => rest.to_string(),
        _ => p.to_string(),
    }
}

/// 生成 ESP 上的 GRUB 菜单：用卷标定位 /boot，不依赖可能被写错的 UUID。
fn render_esp_grub_cfg(entries: &[BlsEntry], boot_uuid: &str) -> String {
    let mut out = String::from("set timeout=1\nset default=0\n");
    out.push_str("search --no-floppy --label AOSBOOT --set=root\n");
    out.push_str(&format!(
        "if [ -z \"$root\" ]; then search --no-floppy --fs-uuid {boot_uuid} --set=root; fi\n"
    ));
    out.push_str("set prefix=($root)/grub2\n");
    for (i, e) in entries.iter().enumerate() {
        let title = if i == 0 { "AOS" } else { "AOS (fallback)" };
        out.push_str(&format!(
            "menuentry '{title}' {{\n    linux {} {}\n    initrd {}\n}}\n",
            esp_path(&e.kernel),
            e.options,
            esp_path(&e.initrd)
        ));
    }
    out
}

/// 配置文件同时写到 shim 的固定前缀目录和自有目录。
fn write_esp_grub(esp_root: &str, cfg: &str) -> Result<(), String> {
    for dir in [format!("{esp_root}/EFI/aos"), format!("{esp_root}/EFI/fedora")] {
        fs::create_dir_all(&dir).map_err(|e| format!("创建 {dir} 失败：{e}"))?;
        let path = format!("{dir}/grub.cfg");
        fs::write(&path, cfg).map_err(|e| format!("写入 {path} 失败：{e}"))?;
    }
    Ok(())
}

/// 固件默认路径：shim → grubx64.efi → \EFI\fedora\grub.cfg。
fn install_esp_loader(esp_root: &str, src_dir: &str) -> Result<(), String> {
    let boot = format!("{esp_root}/EFI/BOOT");
    fs::create_dir_all(&boot).map_err(|e| format!("创建 {boot} 失败：{e}"))?;
    for (from, to) in [("shimx64.efi", "BOOTX64.EFI"), ("grubx64.efi", "grubx64.efi")] {
        let src = format!("{src_dir}/{from}");
        let dst = format!("{boot}/{to}");
        fs::copy(&src, &dst).map_err(|e| format!("复制 {src} → {dst} 失败：{e}"))?;
    }
    Ok(())
}

/// 安装末尾的启动断言；任何一条不成立都让安装失败，而不是留下起不来的系统。
fn validate_boot(
    tx: &Sender<EngineEvent>,
    esp_root: &str,
    root_uuid: &str,
    entries: &[BlsEntry],
    luks_uuid: Option<&str>,
    etc_dir: &str,
) -> Result<(), String> {
    let check = |ok: bool, msg: String| -> Result<(), String> {
        if ok {
            Ok(())
        } else {
            let _ = tx.send(EngineEvent::Log(format!("BOOT CHECK FAILED: {msg}")));
            Err(msg)
        }
    };
    serial_note("validate: loader");
    let loader = format!("{esp_root}/EFI/BOOT/BOOTX64.EFI");
    let grub = format!("{esp_root}/EFI/BOOT/grubx64.efi");
    for path in [&loader, &grub] {
        serial_note(&format!("validate: stat {path}"));
        let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        check(size > 0, format!("{path} 缺失或为空"))?;
    }
    serial_note("validate: cfg");
    for dir in [format!("{esp_root}/EFI/aos"), format!("{esp_root}/EFI/fedora")] {
        let path = format!("{dir}/grub.cfg");
        let text = fs::read_to_string(&path).unwrap_or_default();
        check(
            text.contains("menuentry 'AOS'") && text.contains("--label AOSBOOT"),
            format!("{path} 不是有效的 AOS 引导配置"),
        )?;
    }
    serial_note("validate: entries");
    check(!entries.is_empty(), "没有解析到任何 BLS 条目".to_string())?;
    check(
        entries.iter().all(|e| e.options.contains(&format!("root=UUID={root_uuid}"))),
        "BLS options 的 root=UUID 与本次根文件系统不一致".to_string(),
    )?;
    if let Some(uuid) = luks_uuid {
        check(
            entries
                .iter()
                .all(|e| e.options.contains(&format!("rd.luks.uuid={uuid}"))),
            "BLS options 缺少 rd.luks.uuid，首次启动无法自动解锁".to_string(),
        )?;
    }
    serial_note("validate: kernel files");
    for e in entries {
        for path in [&e.kernel, &e.initrd] {
            // 校验 GRUB 实际访问的路径（boot 分区根 + 去掉 /boot 前缀）
            let full = format!("{TARGET}/boot{}", esp_path(path));
            serial_note(&format!("validate: stat {full}"));
            let size = fs::metadata(&full).map(|m| m.len()).unwrap_or(0);
            check(size > 0, format!("{full} 缺失或为空"))?;
        }
    }
    serial_note("validate: owner");
    let owner = format!("{etc_dir}/aos/owner.conf");
    let meta = fs::metadata(&owner).map_err(|_| format!("{owner} 不存在，首启无法创建账户"))?;
    check(
        std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o777 == 0o600,
        format!("{owner} 权限不是 0600"),
    )?;
    serial_note("validate: unit");
    let unit = format!(
        "{etc_dir}/systemd/system/multi-user.target.wants/aos-firstboot.service"
    );
    check(
        fs::symlink_metadata(&unit).is_ok(),
        format!("{unit} 缺失，首启不会执行"),
    )?;
    let _ = tx.send(EngineEvent::Log("Boot check passed".to_string()));
    Ok(())
}

/// ostree 根分区顶层只有 boot/ 与 ostree/；系统真正的 /etc 在部署目录里。
fn deployment_etc(tx: &Sender<EngineEvent>) -> Result<String, String> {
    let base = Path::new(TARGET).join("ostree/deploy");
    let os_dirs =
        fs::read_dir(&base).map_err(|e| format!("读取 {} 失败：{e}", base.display()))?;
    for os in os_dirs.flatten() {
        let Ok(entries) = fs::read_dir(os.path().join("deploy")) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if entry.file_name().to_string_lossy().ends_with(".0")
                && p.join("usr").is_dir()
                && p.join("etc").is_dir()
            {
                let etc = p.join("etc");
                let _ = tx.send(EngineEvent::Log(format!(
                    "Deployment /etc: {}",
                    etc.display()
                )));
                return Ok(etc.display().to_string());
            }
        }
    }
    Err("未找到 ostree 部署的 /etc".to_string())
}

/// 写部署里的 fstab：独立 /boot 与 ESP 都按新分区 UUID 挂载。
fn write_fstab(etc: &str, boot_uuid: &str, esp_uuid: &str) -> Result<(), String> {
    let path = format!("{etc}/fstab");
    let text = fs::read_to_string(&path).unwrap_or_default();
    let boot_line = format!("UUID={boot_uuid} /boot ext4 defaults 0 2");
    let efi_line = format!("UUID={esp_uuid} /boot/efi vfat umask=0077,shortname=winnt 0 2");
    // 预装镜像的 ostree var 是普通目录，/var 在 composefs 下会落成只读的 overlay，
    // 导致 /var/home、日志都无法持久化。用 bind 把它挂到真实的 ostree var 目录。
    let var_src = Path::new(etc)
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .and_then(|p| p.file_name())
        .map(|n| format!("/ostree/deploy/{}/var", n.to_string_lossy()))
        .unwrap_or_else(|| "/ostree/deploy/default/var".to_string());
    let var_line = format!("{var_src} /var none bind 0 0");
    let mut out = String::new();
    let mut have_boot = false;
    let mut have_efi = false;
    let mut have_var = false;
    for line in text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() >= 2 {
            match fields[1] {
                "/boot" => {
                    out.push_str(&boot_line);
                    out.push('\n');
                    have_boot = true;
                    continue;
                }
                "/boot/efi" => {
                    out.push_str(&efi_line);
                    out.push('\n');
                    have_efi = true;
                    continue;
                }
                "/var" => {
                    out.push_str(&var_line);
                    out.push('\n');
                    have_var = true;
                    continue;
                }
                _ => {}
            }
        }
        if !line.trim().is_empty() {
            out.push_str(line);
            out.push('\n');
        }
    }
    if !have_var {
        out.push_str(&var_line);
        out.push('\n');
    }
    if !have_boot {
        out.push_str(&boot_line);
        out.push('\n');
    }
    if !have_efi {
        out.push_str(&efi_line);
        out.push('\n');
    }
    fs::write(&path, out).map_err(|e| format!("写入 {path} 失败：{e}"))?;
    // live 环境是 permissive，新建文件没有标签；补上 etc_t，避免装机后 enforcing 下异常
    let _ = Command::new("chcon")
        .args(["-t", "etc_t", path.as_str()])
        .status();
    Ok(())
}

/// /var bind 挂载后需要 /var/home 与持久 journal。
/// live 是 permissive，新建目录要补标签，避免装机后 enforcing 下登录异常。
fn prepare_var(etc: &str, tx: &Sender<EngineEvent>) {
    let var = match Path::new(etc)
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
    {
        Some(p) => p.join("var"),
        None => return,
    };
    for d in ["home", "roothome", "log/journal"] {
        let p = var.join(d);
        if let Err(e) = fs::create_dir_all(&p) {
            let _ = tx.send(EngineEvent::Log(format!("创建 {} 失败：{e}", p.display())));
        }
    }
    for (d, ty) in [("home", "home_root_t"), ("log/journal", "var_log_t")] {
        let p = var.join(d);
        let _ = Command::new("chcon")
            .args(["-R", "-t", ty, &p.to_string_lossy()])
            .status();
    }
    let _ = tx.send(EngineEvent::Log(format!("准备 /var：{}", var.display())));
}

// ---------- 分区工具 ----------

/// Linux filesystem 分区类型（GPT）
const LINUX_FS_GUID: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
const ESP_GUID: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";

#[derive(Clone, Copy, Debug)]
pub struct FreeRegion {
    pub start: u64,
    pub end: u64,
}

/// `sfdisk --json` 里的数字字段
fn json_num(chunk: &str, key: &str) -> Option<u64> {
    let idx = chunk.find(key)?;
    let rest = chunk[idx + key.len()..].trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse().ok()
    }
}

#[derive(Clone, Debug)]
struct PartInfo {
    num: u32,
    start: u64,
    end: u64,
    type_guid: String,
}

/// 解析 `sfdisk --json`：可用扇区范围 + 已有分区
fn gpt_layout(disk: &str) -> Result<(u64, u64, Vec<PartInfo>), String> {
    let out = Command::new("sfdisk")
        .args(["--json", disk])
        .output()
        .map_err(|e| format!("读取分区表失败：{e}"))?;
    if !out.status.success() {
        return Err(format!("{disk} 上没有可解析的 GPT 分区表"));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let first = json_num(&text, "\"firstlba\":").ok_or("分区表缺少 firstlba")?;
    let last = json_num(&text, "\"lastlba\":").ok_or("分区表缺少 lastlba")?;
    let mut parts = Vec::new();
    for chunk in text.split('{').skip(1) {
        let Some(node) = string_field(chunk, "\"node\":") else {
            continue;
        };
        let (Some(start), Some(size)) = (json_num(chunk, "\"start\":"), json_num(chunk, "\"size\":"))
        else {
            continue;
        };
        let num: u32 = node
            .chars()
            .rev()
            .take_while(|c| c.is_ascii_digit())
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<String>()
            .parse()
            .unwrap_or(0);
        parts.push(PartInfo {
            num,
            start,
            end: start + size - 1,
            type_guid: string_field(chunk, "\"type\":")
                .unwrap_or_default()
                .to_ascii_lowercase(),
        });
    }
    if last <= first {
        return Err(format!("{disk} 的分区表不可用"));
    }
    Ok((first, last, parts))
}

/// 取 JSON 里的字符串字段，例如 `"type": "C12A7328-..."` -> `C12A7328-...`
fn string_field(chunk: &str, key: &str) -> Option<String> {
    let idx = chunk.find(key)?;
    let rest = &chunk[idx + key.len()..];
    let start = rest.find('"')? + 1;
    let end = rest[start..].find('"')?;
    Some(rest[start..start + end].to_string())
}

fn find_esp(disk: &str) -> Option<String> {
    let (_, _, parts) = gpt_layout(disk).ok()?;
    for p in parts {
        if p.type_guid != ESP_GUID {
            continue;
        }
        let dev = part_dev(disk, p.num);
        let fstype = blkid_field(&dev, "TYPE");
        if fstype == "vfat" || fstype == "fat32" {
            return Some(dev);
        }
    }
    None
}

fn blkid_field(dev: &str, field: &str) -> String {
    Command::new("blkid")
        .args(["-s", field, "-o", "value", dev])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

fn part_dev(disk: &str, n: u32) -> String {
    let base = disk.trim_start_matches("/dev/");
    let prefix = if base.starts_with("nvme") || base.starts_with("mmcblk") {
        format!("{base}p")
    } else {
        base.to_string()
    };
    format!("/dev/{prefix}{n}")
}

/// 读取 Windows 引导器写在临时分区根目录的 aos-bootstrap.conf。
pub fn read_bootstrap() -> Option<Bootstrap> {
    let text = fs::read_to_string("/run/initramfs/live/aos-bootstrap.conf").ok()?;
    let mut start = None;
    let mut size = None;
    let mut label = "AOSLIVE".to_string();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches('"').trim_matches('\'');
        match key.trim() {
            "AOS_FREE_START" => start = value.parse::<u64>().ok(),
            "AOS_FREE_SIZE" => size = value.parse::<u64>().ok(),
            "AOS_TEMP_LABEL" if !value.is_empty() => label = value.to_string(),
            _ => {}
        }
    }
    let (start, size) = (start?, size?);
    if size == 0 {
        return None;
    }
    let link = format!("/dev/disk/by-label/{label}");
    let part = fs::read_link(&link)
        .ok()
        .and_then(|target| {
            target
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
        })
        .or_else(|| {
            // udev 还没建好 by-label 链接时，直接问 blkid
            let out = Command::new("blkid").args(["-L", &label]).output().ok()?;
            let dev = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if dev.is_empty() {
                return None;
            }
            Path::new(&dev)
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
        })?;
    let disk = disk::parent_block(&part);
    Some(Bootstrap {
        disk: format!("/dev/{disk}"),
        free: FreeRegion {
            start,
            end: start + size - 1,
        },
        temp_label: label,
        temp_partuuid: blkid_field(&format!("/dev/{part}"), "PARTUUID"),
    })
}

/// 校验区间落在 GPT 可用范围内，且不与任何现有分区重叠。
fn region_is_free(disk: &str, free: FreeRegion) -> Result<bool, String> {
    let (first, last, parts) = gpt_layout(disk)?;
    if free.end < free.start || free.start < first || free.end > last {
        return Ok(false);
    }
    for p in parts {
        if free.start <= p.end && free.end >= p.start {
            return Ok(false);
        }
    }
    Ok(true)
}

fn largest_free_region(disk: &str) -> Result<FreeRegion, String> {
    let (first, last, mut parts) = gpt_layout(disk)?;
    parts.sort_by_key(|p| p.start);
    let mut cursor = first;
    let mut best: Option<FreeRegion> = None;
    let mut consider = |r: FreeRegion| {
        if best
            .map(|b| r.end - r.start > b.end - b.start)
            .unwrap_or(true)
        {
            best = Some(r);
        }
    };
    for p in parts {
        if p.start > cursor {
            consider(FreeRegion {
                start: cursor,
                end: p.start - 1,
            });
        }
        cursor = cursor.max(p.end + 1);
    }
    if cursor <= last {
        consider(FreeRegion { start: cursor, end: last });
    }
    best.ok_or_else(|| format!("{disk} 上没有可用的空闲空间"))
}

/// 在空闲空间里新建 boot(2G) + root 两个分区
/// 用 BLKPG 把新增分区通知正在运行的内核。
///
/// 无 U 盘安装时 live 分区就在目标盘上并处于挂载状态，BLKRRPART 会返回 EBUSY；
/// BLKPG 只添加新分区，不影响已挂载分区。
#[cfg(target_os = "linux")]
fn add_kernel_partition(
    disk: &str,
    pno: u32,
    start_sector: u64,
    sectors: u64,
) -> Result<(), String> {
    use std::os::unix::io::AsRawFd;

    #[repr(C)]
    struct Part {
        start: i64,
        length: i64,
        pno: i32,
        devname: [libc::c_char; 64],
        volname: [libc::c_char; 64],
    }
    #[repr(C)]
    struct Arg {
        op: i32,
        flags: i32,
        datalen: i32,
        data: *mut libc::c_void,
    }
    const BLKPG: libc::c_ulong = 0x1269; // _IO(0x12, 105)
    const BLKPG_ADD_PARTITION: i32 = 1;

    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(disk)
        .map_err(|e| format!("打开 {disk} 失败：{e}"))?;
    let mut part = Part {
        start: (start_sector * 512) as i64,
        length: (sectors * 512) as i64,
        pno: pno as i32,
        devname: [0; 64],
        volname: [0; 64],
    };
    let mut arg = Arg {
        op: BLKPG_ADD_PARTITION,
        flags: 0,
        datalen: std::mem::size_of::<Part>() as i32,
        data: &mut part as *mut Part as *mut libc::c_void,
    };
    let rc = unsafe { libc::ioctl(file.as_raw_fd(), BLKPG, &mut arg) };
    if rc < 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::EEXIST) {
            return Ok(());
        }
        return Err(format!("内核添加分区 {pno} 失败：{err}"));
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn add_kernel_partition(
    _disk: &str,
    _pno: u32,
    _start_sector: u64,
    _sectors: u64,
) -> Result<(), String> {
    Err("仅支持 Linux".to_string())
}

fn create_alongside_partitions(
    tx: &Sender<EngineEvent>,
    disk: &str,
    free: FreeRegion,
    force: bool,
) -> Result<(String, String), String> {
    let (_, _, parts) = gpt_layout(disk)?;
    let first_num = parts.iter().map(|p| p.num).max().unwrap_or(0) + 1;
    let boot_sectors: u64 = 2 * 1024 * 1024 * 1024 / 512;
    if free.end - free.start + 1 <= boot_sectors + 1024 {
        return Err("空闲空间不足以同时创建 boot 与根分区".to_string());
    }
    let root_start = free.start + boot_sectors;
    let root_sectors = free.end - root_start + 1;
    let input = format!(
        "start={}, size={}, type={}, name=\"AOSBOOT\"\n\
         start={}, size={}, type={}, name=\"AOSROOT\"\n",
        free.start, boot_sectors, LINUX_FS_GUID, root_start, root_sectors, LINUX_FS_GUID
    );
    let mut args = vec!["--append"];
    if force {
        // live 介质就在同一块盘上，sfdisk 会因“有分区挂载”拒绝写表。
        // --force 允许写表，--no-reread 跳过会失败的 BLKRRPART；
        // 随后用 BLKPG 只把新增分区通知内核，已挂载的 live 分区保持不变。
        args.extend(["--force", "--no-reread"]);
    }
    args.push(disk);
    run_with_input(tx, "sfdisk", &args, &input)?;
    if force {
        add_kernel_partition(disk, first_num, free.start, boot_sectors)?;
        add_kernel_partition(disk, first_num + 1, root_start, root_sectors)?;
    }
    let _ = run_quiet("udevadm", &["settle"]);
    let boot = part_dev(disk, first_num);
    let root = part_dev(disk, first_num + 1);
    for dev in [&boot, &root] {
        for _ in 0..40 {
            if fs::metadata(dev).is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
    }
    let _ = tx.send(EngineEvent::Log(format!("Created {boot} and {root}")));
    Ok((boot, root))
}

/// 区域与账户设置。
///
/// 写两份：部署的 /etc/aos/owner.conf（不依赖 /boot 是否已挂载）和 /boot
/// 副本（诊断用）。首次启动的 aos-firstboot 应用后都会删除。
fn apply_settings(tx: &Sender<EngineEvent>, opts: &Options, etc_dir: &str) -> Result<(), String> {
    let lang = if opts.lang_zh { "zh_CN.UTF-8" } else { "en_US.UTF-8" };
    let _ = tx.send(EngineEvent::Log(format!(
        "Language {lang}, keyboard {}, timezone {}",
        opts.keyboard, opts.timezone
    )));

    let hash = password_hash(tx, &opts.password)?;
    let conf = format!(
        "AOS_LANG={lang}\nAOS_KEYBOARD={}\nAOS_TIMEZONE={}\nAOS_OWNER_USER='{}'\nAOS_OWNER_HASH='{}'\n",
        opts.keyboard, opts.timezone, opts.username, hash
    );
    let aos_dir = format!("{etc_dir}/aos");
    fs::create_dir_all(&aos_dir).map_err(|e| format!("创建 {aos_dir} 失败：{e}"))?;
    for path in [
        format!("{aos_dir}/owner.conf"),
        format!("{TARGET}/boot/aos-install.conf"),
    ] {
        fs::write(&path, &conf).map_err(|e| format!("写入 {path} 失败：{e}"))?;
        let _ = Command::new("chmod").args(["0600", path.as_str()]).status();
        // live 环境是 permissive，新建文件没有标签；补上 etc_t
        let _ = Command::new("chcon")
            .args(["-t", "etc_t", path.as_str()])
            .status();
    }
    let _ = tx.send(EngineEvent::Log(format!(
        "Wrote first-boot config {aos_dir}/owner.conf"
    )));
    Ok(())
}

const CLEANUP_UNIT: &str = "\
[Unit]
Description=AOS 无 U 盘安装清理
ConditionPathExists=/etc/aos/installer-cleanup.conf
After=local-fs.target
Before=greetd.service

[Service]
Type=oneshot
RequiresMountsFor=/boot
StandardOutput=journal+console
StandardError=journal+console
ExecStart=/usr/bin/bash /etc/aos/installer-cleanup.sh

[Install]
WantedBy=multi-user.target
";

const CLEANUP_SCRIPT: &str = r#"#!/bin/bash
# 无 U 盘安装的一次性清理：删除临时 live 分区、扩展根分区、移除临时 UEFI 项。
set -uo pipefail

CONF=/etc/aos/installer-cleanup.conf
# /var 在某些镜像里是临时挂载，/boot 也可能在 unit 启动瞬间还没挂上；
# 依次找一个真正可写的位置落日志。
LOG=""
for i in $(seq 1 20); do
    findmnt -no TARGET /boot >/dev/null 2>&1 && break
    sleep 0.5
done
for d in /boot /etc/aos /var/log; do
    [[ -d $d ]] || mkdir -p "$d" 2>/dev/null || true
    if { : >"$d/.aos-log-test"; } 2>/dev/null; then
        rm -f "$d/.aos-log-test"
        LOG=$d/aos-installer-cleanup.log
        break
    fi
done
[[ -n $LOG ]] || LOG=/dev/null
exec >>"$LOG" 2>&1
echo "=== $(date -Is) aos-installer-cleanup start ==="
echo "log=$LOG root=$(findmnt -no SOURCE /) var=$(findmnt -no SOURCE /var 2>/dev/null || echo none) boot=$(findmnt -no SOURCE /boot 2>/dev/null || echo none)"

[[ -f $CONF ]] || { echo "no $CONF, skip"; exit 0; }
# shellcheck disable=SC1090
. "$CONF"

TEMP_LABEL=${AOS_TEMP_LABEL:-AOSLIVE}
PARTUUID=${AOS_TEMP_PARTUUID:-}

TEMP_DEV=$(blkid -L "$TEMP_LABEL" 2>/dev/null || true)
if [[ -n $TEMP_DEV ]]; then
    [[ -n $PARTUUID ]] || PARTUUID=$(blkid -s PARTUUID -o value "$TEMP_DEV")
    DISK=$(lsblk -no PKNAME "$TEMP_DEV" | head -1)
    PNUM=$(cat "/sys/class/block/$(basename "$TEMP_DEV")/partition")
    echo "temp partition $TEMP_DEV on /dev/$DISK part=$PNUM partuuid=$PARTUUID"
else
    echo "temp partition labeled $TEMP_LABEL not found"
fi

# 删除 Windows 阶段创建的一次性 "AOS Installer" 项。
# 正式 "AOS" 项也指向 \EFI\BOOT\BOOTX64.EFI，所以这里绝不能按 loader 路径删。
if command -v efibootmgr >/dev/null; then
    for entry in $(efibootmgr 2>/dev/null | sed -n 's/^Boot\([0-9A-Fa-f]\{4\}\).*/\1/p'); do
        line=$(efibootmgr -v -b "$entry" 2>/dev/null || true)
        if grep -qi 'AOS Installer' <<<"$line"; then
            echo "deleting UEFI entry Boot$entry"
            efibootmgr -b "$entry" -B >/dev/null
        fi
    done
fi

# 删除临时分区
if [[ -n ${DISK:-} && -n ${PNUM:-} ]]; then
    if sfdisk --force --no-reread --delete "/dev/$DISK" "$PNUM"; then
        echo "deleted partition $PNUM"
    else
        echo "WARN: delete partition $PNUM failed"
    fi
    udevadm settle --timeout=10 || true
    partx -u "/dev/$DISK" 2>/dev/null || blockdev --rereadpt "/dev/$DISK" 2>/dev/null || true
    udevadm settle --timeout=10 || true
fi

# 扩展根分区（LUKS 时先扩展映射，再扩 btrfs）
# composefs 部署下 / 的源是 "composefs"，真实块设备挂在 /sysroot；
# 老式直接挂载时 / 就是块设备。
ROOT_DEV=""
SRC=$(findmnt -no SOURCE /sysroot 2>/dev/null || true)
if [[ -z $SRC ]]; then
    SRC=$(findmnt -no SOURCE /)
fi
SRC=$(readlink -f "$SRC")
[[ -b $SRC ]] && ROOT_DEV=$SRC
if [[ -z $ROOT_DEV ]]; then
    UUID=$(sed -n 's/.*root=UUID=\([^ ]*\).*/\1/p' /proc/cmdline)
    [[ -n $UUID ]] && ROOT_DEV=$(readlink -f "/dev/disk/by-uuid/$UUID")
fi

MAPPER=""
PART=$ROOT_DEV
if [[ $ROOT_DEV == /dev/mapper/* ]]; then
    MAPPER=$(basename "$ROOT_DEV")
    PART=$(cryptsetup status "$MAPPER" | awk '/^[[:space:]]*device:/{print $2; exit}')
    PART=$(readlink -f "$PART")
fi

if [[ -n ${PART:-} && -b $PART ]]; then
    RDISK=$(lsblk -no PKNAME "$PART" | head -1)
    RPART=$(cat "/sys/class/block/$(basename "$PART")/partition")
    echo "root $ROOT_DEV partition $PART on /dev/$RDISK part=$RPART size=$(blockdev --getsize64 "$PART")"
    # growpart 内部用 sfdisk --no-reread --force 写表，再用 partx -u 通知内核；
    # 直接调 sfdisk --resize 并不存在该选项。
    if command -v growpart >/dev/null; then
        if growpart "/dev/$RDISK" "$RPART"; then
            echo "grew partition $RPART"
        else
            echo "WARN: growpart $RPART failed"
        fi
    else
        echo "WARN: growpart not found"
    fi
    udevadm settle --timeout=10 || true
    echo "partition size after grow: $(blockdev --getsize64 "$PART")"
    if [[ -n $MAPPER ]]; then
        cryptsetup resize "$MAPPER" && echo "resized LUKS mapping"
        echo "mapper size: $(blockdev --getsize64 "/dev/mapper/$MAPPER")"
    fi
    # composefs 下 /sysroot 通常是只读挂载；优先通过同设备的可写挂载点扩展
    BTRFS_MNT=""
    BTRFS_RO=""
    for m in /etc /var /sysroot /; do
        [[ $(findmnt -no FSTYPE "$m" 2>/dev/null) == btrfs ]] || continue
        if [[ $(findmnt -no OPTIONS "$m" 2>/dev/null) == ro* ]]; then
            [[ -z $BTRFS_RO ]] && BTRFS_RO=$m
        else
            BTRFS_MNT=$m
            break
        fi
    done
    [[ -z $BTRFS_MNT ]] && BTRFS_MNT=$BTRFS_RO
    if [[ -n $BTRFS_MNT ]]; then
        btrfs filesystem resize max "$BTRFS_MNT" && echo "resized btrfs at $BTRFS_MNT"
    else
        echo "WARN: no btrfs mount found"
    fi
else
    echo "cannot resolve root device (dev=$ROOT_DEV part=$PART)"
fi

rm -f "$CONF"
sync
echo "=== $(date -Is) done ==="
"#;

/// 把清理脚本、配置和一次性 systemd 单元写进新系统的 /etc。
fn write_cleanup(
    tx: &Sender<EngineEvent>,
    etc_dir: &str,
    boot: &Bootstrap,
    esp_partuuid: &str,
) -> Result<(), String> {
    let aos_dir = format!("{etc_dir}/aos");
    fs::create_dir_all(&aos_dir).map_err(|e| format!("创建 {aos_dir} 失败：{e}"))?;
    let conf = format!(
        "AOS_TEMP_LABEL='{}'\nAOS_TEMP_PARTUUID='{}'\nAOS_ESP_PARTUUID='{}'\n",
        boot.temp_label, boot.temp_partuuid, esp_partuuid
    );
    let conf_path = format!("{aos_dir}/installer-cleanup.conf");
    fs::write(&conf_path, conf).map_err(|e| format!("写入 {conf_path} 失败：{e}"))?;
    let script_path = format!("{aos_dir}/installer-cleanup.sh");
    fs::write(&script_path, CLEANUP_SCRIPT)
        .map_err(|e| format!("写入 {script_path} 失败：{e}"))?;
    let _ = Command::new("chmod").args(["0755", &script_path]).status();

    let unit_dir = format!("{etc_dir}/systemd/system");
    fs::create_dir_all(&unit_dir).map_err(|e| format!("创建 {unit_dir} 失败：{e}"))?;
    let unit_path = format!("{unit_dir}/aos-installer-cleanup.service");
    fs::write(&unit_path, CLEANUP_UNIT)
        .map_err(|e| format!("写入 {unit_path} 失败：{e}"))?;
    let wants = format!("{unit_dir}/multi-user.target.wants");
    fs::create_dir_all(&wants).map_err(|e| format!("创建 {wants} 失败：{e}"))?;
    let link = format!("{wants}/aos-installer-cleanup.service");
    let _ = fs::remove_file(&link);
    std::os::unix::fs::symlink("../aos-installer-cleanup.service", &link)
        .map_err(|e| format!("创建 {link} 失败：{e}"))?;

    // live 是 permissive，新建文件没有标签；补上目标策略标签
    for (path, kind) in [
        (&conf_path, "etc_t"),
        (&script_path, "etc_t"),
        (&unit_path, "systemd_unit_file_t"),
    ] {
        let _ = Command::new("chcon").args(["-t", kind, path]).status();
    }
    let _ = tx.send(EngineEvent::Log(format!(
        "Wrote first-boot cleanup unit {unit_path}"
    )));
    Ok(())
}

struct EfiOut {
    ok: bool,
    stdout: String,
}

/// 固件变量操作可能卡在不可中断状态（OVMF/部分固件）。
/// 超时后 kill 但**不等待**，保证安装能继续走 \EFI\BOOT 兜底。
fn efi_run(args: &[&str], dur: std::time::Duration) -> Option<EfiOut> {
    use std::io::Read;
    use std::time::Instant;
    let mut child = Command::new("efibootmgr")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut stdout = String::new();
                if let Some(mut pipe) = child.stdout.take() {
                    let _ = pipe.read_to_string(&mut stdout);
                }
                return Some(EfiOut {
                    ok: status.success(),
                    stdout,
                });
            }
            Ok(None) if start.elapsed() >= dur => {
                let _ = child.kill();
                return None;
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(100)),
            Err(_) => return None,
        }
    }
}

fn efi_text() -> String {
    efi_run(&["-v"], std::time::Duration::from_secs(12))
        .map(|o| o.stdout)
        .unwrap_or_default()
}

/// 从 `efibootmgr` 的一行里取描述；BootOrder/BootCurrent 之类的行返回 None。
fn efi_description(line: &str) -> Option<String> {
    let rest = line.strip_prefix("Boot")?;
    if rest.len() < 6 {
        return None;
    }
    let (num, tail) = rest.split_at(4);
    if !num.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let tail = tail.trim_start_matches(['*', ' ']);
    Some(tail.split('\t').next().unwrap_or("").trim().to_string())
}

fn efi_label_count(text: &str, label: &str) -> usize {
    text.lines()
        .filter(|line| {
            efi_description(line)
                .map(|d| d.eq_ignore_ascii_case(label))
                .unwrap_or(false)
        })
        .count()
}

fn efi_find(text: &str, label: &str) -> Option<String> {
    for line in text.lines() {
        if efi_description(line)
            .map(|d| d.eq_ignore_ascii_case(label))
            .unwrap_or(false)
        {
            let rest = line.strip_prefix("Boot")?;
            return Some(rest.split_at(4).0.to_string());
        }
    }
    None
}

/// 注册 "AOS" 启动项 → BootOrder 置顶 → BootNext。
/// 与 Omarchy 相同：固件拒绝时只告警，\EFI\BOOT 兜底仍可用。
fn register_aos_boot(
    tx: &Sender<EngineEvent>,
    disk: &str,
    esp_part: u32,
) -> Result<(), String> {
    let before = efi_text();
    let windows_before = efi_label_count(&before, "Windows Boot Manager");
    let part = esp_part.to_string();
    let mut num = None;
    match efi_run(
        &[
            "-c",
            "-d",
            disk,
            "-p",
            &part,
            "-L",
            "AOS",
            "-l",
            "\\EFI\\BOOT\\BOOTX64.EFI",
        ],
        std::time::Duration::from_secs(12),
    ) {
        Some(out) => {
            if !out.ok {
                let _ = tx.send(EngineEvent::Log(
                    "efibootmgr -c 未成功写入固件".to_string(),
                ));
            }
            num = efi_find(&out.stdout, "AOS");
        }
        None => {
            let _ = tx.send(EngineEvent::Log(
                "efibootmgr 超时；继续安装，\\EFI\\BOOT 兜底仍可启动".to_string(),
            ));
        }
    }
    if num.is_none() {
        num = efi_find(&efi_text(), "AOS");
    }
    let Some(num) = num else {
        let _ = tx.send(EngineEvent::Log(
            "Warning: no AOS UEFI entry; firmware default path \\EFI\\BOOT\\BOOTX64.EFI still boots AOS"
                .to_string(),
        ));
        return Ok(());
    };

    let text = efi_text();
    let mut order: Vec<String> = Vec::new();
    if let Some(line) = text.lines().find(|l| l.starts_with("BootOrder:")) {
        for item in line.trim_start_matches("BootOrder:").split(',') {
            let item = item.trim();
            if !item.is_empty() && item != num {
                order.push(item.to_string());
            }
        }
    }
    order.insert(0, num.clone());
    let list = order.join(",");
    if !efi_run(&["-o", &list], std::time::Duration::from_secs(8))
        .map(|o| o.ok)
        .unwrap_or(false)
    {
        let _ = tx.send(EngineEvent::Log(format!("设置 BootOrder 失败：{list}")));
    }
    if !efi_run(&["--bootnext", &num], std::time::Duration::from_secs(8))
        .map(|o| o.ok)
        .unwrap_or(false)
    {
        let _ = tx.send(EngineEvent::Log(format!("设置 BootNext 失败：{num}")));
    }
    let _ = tx.send(EngineEvent::Log(format!(
        "UEFI: AOS=Boot{num}, BootOrder={list}"
    )));

    let after = efi_text();
    let windows_after = efi_label_count(&after, "Windows Boot Manager");
    if windows_after < windows_before {
        return Err("安装过程中 Windows 启动项消失，已停止以避免破坏原系统".to_string());
    }
    Ok(())
}

/// 安装完成后立即移除指向临时 live 分区的 UEFI 项，避免重启后又进入 live。
fn remove_temp_boot_entry(tx: &Sender<EngineEvent>, boot: &Bootstrap) {
    if boot.temp_partuuid.is_empty() {
        return;
    }
    let Ok(out) = Command::new("efibootmgr").arg("-v").output() else {
        return;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let uuid = boot.temp_partuuid.to_ascii_lowercase();
    let mut removed = 0;
    for line in text.lines() {
        let Some(rest) = line.strip_prefix("Boot") else {
            continue;
        };
        if rest.len() < 5 {
            continue;
        }
        let (num, _) = rest.split_at(4);
        if !num.chars().all(|c| c.is_ascii_hexdigit()) {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if !lower.contains(&uuid) && !lower.contains("aos installer") {
            continue;
        }
        if Command::new("efibootmgr")
            .args(["-b", num, "-B"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
        {
            removed += 1;
        }
    }
    if removed > 0 {
        let _ = tx.send(EngineEvent::Log(format!(
            "Removed {removed} temporary UEFI entry"
        )));
    }
}

fn password_hash(tx: &Sender<EngineEvent>, password: &str) -> Result<String, String> {
    let mut child = Command::new("openssl")
        .args(["passwd", "-6", "-stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    child
        .stdin
        .as_mut()
        .ok_or("openssl 无 stdin")?
        .write_all(format!("{password}\n").as_bytes())
        .map_err(|e| e.to_string())?;
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let hash = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let _ = tx.send(EngineEvent::Log("Password hash generated".to_string()));
    if hash.is_empty() {
        return Err("口令散列为空".to_string());
    }
    Ok(hash)
}

/// 运行命令并把输出逐行回传；命令用 bash -c 'exec "$@" 2>&1' 合并 stderr
fn run(tx: &Sender<EngineEvent>, prog: &str, args: &[&str]) -> Result<(), String> {
    let mut cmd = Command::new("bash");
    cmd.arg("-c")
        .arg("exec \"$@\" 2>&1")
        .arg("_")
        .arg(prog)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().map_err(|e| format!("启动 {prog} 失败：{e}"))?;
    if let Some(stdout) = child.stdout.take() {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let _ = tx.send(EngineEvent::Log(line));
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{prog} 退出码 {}", status.code().unwrap_or(-1)))
    }
}

fn run_shell(tx: &Sender<EngineEvent>, script: &str) -> Result<(), String> {
    let mut cmd = Command::new("bash");
    cmd.arg("-c")
        .arg(format!("{script} 2>&1"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().map_err(|e| format!("启动 shell 失败：{e}"))?;
    if let Some(stdout) = child.stdout.take() {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if !line.trim().is_empty() {
                let _ = tx.send(EngineEvent::Log(line));
            }
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("命令退出码 {}", status.code().unwrap_or(-1)))
    }
}

fn run_with_input(
    tx: &Sender<EngineEvent>,
    prog: &str,
    args: &[&str],
    input: &str,
) -> Result<(), String> {
    let mut cmd = Command::new("bash");
    cmd.arg("-c")
        .arg("exec \"$@\" 2>&1")
        .arg("_")
        .arg(prog)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().map_err(|e| format!("启动 {prog} 失败：{e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        // cryptsetup --key-file - 会把直到 EOF 的内容都当作口令（包括换行），
        // 不能额外补 \n；sfdisk 的输入本身已带行尾换行。
        stdin
            .write_all(input.as_bytes())
            .map_err(|e| e.to_string())?;
        drop(stdin);
    }
    if let Some(stdout) = child.stdout.take() {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let _ = tx.send(EngineEvent::Log(line));
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{prog} 退出码 {}", status.code().unwrap_or(-1)))
    }
}

fn run_quiet(prog: &str, args: &[&str]) -> Result<(), String> {
    let status = Command::new(prog)
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{prog} 失败"))
    }
}
