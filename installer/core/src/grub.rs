//! GRUB 配置与 ESP 文件布局。
//!
//! 规则（spec §3-C）：
//! - shim（Fedora 签名）复制为 \EFI\BOOT\BOOTX64.EFI，grub.cfg 多目录双写；
//! - 暂存阶段与正式阶段各一份 cfg，setup 成功后替换接管；
//! - 绝不触碰 Windows BCD（该约束由 winboot 侧行为保证）。

use crate::cmd::Cmd;

pub const STAGE_LABEL: &str = "AOSSTAGE";
pub const BOOT_LABEL: &str = crate::partition::NAME_BOOT;

/// 暂存引导 cfg（winboot 写入 ESP，指向暂存分区上的内核与根）。
/// 暂存分区整体即 ext4 文件系统（构建期镜像直写），内核直接挂载，无 live 工具链
/// （P0 契约：root=LABEL=AOSSTAGE rw，消灭 squashfs/overlay）。
/// 不带 quiet、loglevel=7：安装过程可见（华为黑屏教训）；enforcing=0：
/// 暂存根来自镜像导出，SELinux 标签非目标策略。
pub fn staging_cfg() -> String {
    format!(
        "set timeout=3\n\
         set default=0\n\
         search --no-floppy --label {STAGE_LABEL} --set=root\n\
         menuentry 'AOS Setup' {{\n\
         \x20   linux /live/vmlinuz root=LABEL={STAGE_LABEL} rw loglevel=7 enforcing=0 console=tty0 console=ttyS0,115200\n\
         \x20   initrd /live/initrd.img\n\
         }}\n"
    )
}

/// ESP 上的引导壳：找到 AOSBOOT，转交分区内主菜单。
pub fn esp_shell_cfg() -> String {
    format!(
        "set timeout=1\n\
         search --no-floppy --label {BOOT_LABEL} --set=root\n\
         configfile ($root)/grub2/aos.cfg\n"
    )
}

/// AOSBOOT 分区上的主菜单（BLS 生成条目）。
///
/// 末尾必须 source [`RESCUE_CFG_REL`]：BLS 主条目按 KMS 启动，华为 ADL-P 这类机型
/// 一旦 i915/DSI 时序失配直接黑屏（known-issues #3/#8）。独立 rescue 文件提供
/// nomodeset / 纯文本两条自救路径，且不与 BLS 条目耦合——ostree 升级或回滚
/// 重写 loader/entries 时，兜底项始终还在。
pub fn boot_menu_cfg() -> String {
    // load_video：BLS 菜单条目体内会调用它（Fedora 默认 grub.cfg 头部定义的函数），
    // 我们的最小 cfg 若不定义，条目执行即报 can't find command 'load_video' 并停住。
    format!(
        "set timeout=3\n\
         set default=0\n\
         function load_video {{\n\
         \x20   insmod efi_gop\n\
         \x20   insmod efi_uga\n\
         \x20   insmod all_video\n\
         }}\n\
         search --no-floppy --label {BOOT_LABEL} --set=root\n\
         set blsdir=($root)/loader/entries\n\
         blscfg\n\
         menuentry 'Firmware Setup' {{\n\
         \x20   fwsetup\n\
         }}\n\
         source ($root)/{RESCUE_CFG_REL}\n"
    )
}

/// AOSBOOT 分区内 rescue 菜单相对路径。独立文件，便于开机单元按当前 BLS 重写内核路径。
pub const RESCUE_CFG_REL: &str = "grub2/aos-rescue.cfg";

/// rescue 自救菜单：safe-graphics（nomodeset → simpledrm）与纯文本控制台。
///
/// 内核/initrd/options 三个参数直接取自当前部署的 BLS 条目（path 已带前导 `/`、
/// options 已含 root=UUID 与 rd.luks.uuid），因此兜底项与主条目除 nomodeset 外
/// 完全一致——不会因为内核或 root 参数漂移而在自救时启动失败。
/// 开机时由 aos-bootmenu.timer 从当前 BLS 重写本文件，ostree 升级/回滚后仍有效。
pub fn rescue_cfg(kernel: &str, initrd: &str, bls_options: &str) -> String {
    let k = kernel.trim_start_matches('/');
    let i = initrd.trim_start_matches('/');
    format!(
        "menuentry 'AOS rescue: safe graphics (nomodeset)' {{\n\
         \x20   insmod all_video\n\
         \x20   linux ($root)/{k} {bls_options} nomodeset\n\
         \x20   initrd ($root)/{i}\n\
         }}\n\
         menuentry 'AOS rescue: text console (no desktop)' {{\n\
         \x20   insmod all_video\n\
         \x20   linux ($root)/{k} {bls_options} nomodeset systemd.unit=multi-user.target console=tty0\n\
         \x20   initrd ($root)/{i}\n\
         }}\n"
    )
}

/// ESP 文件写入计划：(esp.tar 解包后的相对源路径, ESP 相对目标路径)。
/// grub.cfg 三条目由 [`esp_cfg_targets`] 单独给出内容映射。
/// ESP 载荷先解到 /run 临时目录，因此源与目标不会相同；执行方仍须跳过
/// 自拷——`fs::copy` 自拷会先截断目标，把 EFI 文件写成 0 字节。
pub fn esp_efi_files() -> [(&'static str, &'static str); 4] {
    [
        ("EFI/fedora/shimx64.efi", "EFI/BOOT/BOOTX64.EFI"),
        ("EFI/fedora/shimx64.efi", "EFI/fedora/shimx64.efi"),
        ("EFI/fedora/grubx64.efi", "EFI/BOOT/grubx64.efi"),
        ("EFI/fedora/grubx64.efi", "EFI/fedora/grubx64.efi"),
    ]
}

/// 正式阶段 grub.cfg 必须落位的所有目录（华为固件 fallback 路径教训）。
pub fn esp_cfg_targets() -> [&'static str; 3] {
    ["EFI/BOOT/grub.cfg", "EFI/fedora/grub.cfg", "EFI/aos/grub.cfg"]
}

/// AOSBOOT 分区内主菜单文件路径
pub fn boot_menu_path() -> &'static str {
    "grub2/aos.cfg"
}

/// ESP 解包后立即“重新武装”暂存引导（写到 [`esp_cfg_targets`] 全部落位点）。
/// 必要性：esp.tar 自带 Fedora 原版 `EFI/fedora/grub.cfg`（内容是按 bootuuid 找
/// 尚未建好的 /boot），而 Fedora 的 grubx64.efi 编译期固定 `--prefix=/EFI/fedora`，
/// GRUB 只读这一份。若不立即覆盖回暂存 cfg，安装中途失败重启会进 grub> 死路，
/// 丧失设计要求的“失败即重入暂存”能力。接管步骤（takeover）随后再整体替换。
pub fn rearm_staging_cmds(esp_mnt: &str) -> Vec<Cmd> {
    let mut dirs = String::new();
    for t in esp_cfg_targets() {
        let path = format!("{esp_mnt}/{t}");
        let dir = path.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
        dirs.push_str(&format!("mkdir -p {dir}\n"));
        dirs.push_str(&format!("cat > {path} <<'AOSSTAGECFG'\n{}AOSSTAGECFG\n", staging_cfg()));
    }
    vec![Cmd::sh(dirs, "ESP 写入暂存引导（失败可重入）")]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staging_mounts_ext4_directly() {
        let s = staging_cfg();
        assert!(s.contains("root=LABEL=AOSSTAGE rw"));
        assert!(!s.contains("root=live:"));
        assert!(!s.contains("rd.live"));
        assert!(s.contains("loglevel=7"));
        assert!(!s.contains("quiet"));
        assert!(!s.contains("nomodeset"));
    }

    #[test]
    fn shell_chains_to_boot_partition() {
        let s = esp_shell_cfg();
        assert!(s.contains("search --no-floppy --label AOSBOOT"));
        assert!(s.contains("configfile ($root)/grub2/aos.cfg"));
    }

    #[test]
    fn menu_uses_blscfg() {
        let s = boot_menu_cfg();
        assert!(s.contains("blsdir=($root)/loader/entries"));
        assert!(s.contains("blscfg"));
        // BLS 条目体调用 load_video，未定义会中断引导（真机/OVMF 实测）
        assert!(s.contains("function load_video"), "必须定义 load_video 函数");
        // P0 回归防护：主菜单必须 source rescue 文件，否则重建后会丢自救项
        assert!(s.contains(&format!("source ($root)/{RESCUE_CFG_REL}")), "主菜单必须加载 rescue 兜底");
    }

    #[test]
    fn rescue_entries_are_bootable() {
        let s = rescue_cfg(
            "/ostree/deploy/aos/vmlinuz-7.3.4",
            "/ostree/deploy/aos/initramfs-7.3.4.img",
            "root=UUID=abc rd.luks.uuid=luks1 ostree=/ostree/boot.1/aos/x",
        );
        assert!(s.contains("AOS rescue: safe graphics (nomodeset)"));
        assert!(s.contains("AOS rescue: text console (no desktop)"));
        // 两条都必须 nomodeset（safe graphics 靠它落到 simpledrm）；按 linux 行计数，
        // 菜单标题里的 "(nomodeset)" 字样不算。
        let linux_nomodeset = s.lines().filter(|l| l.trim_start().starts_with("linux "))
            .filter(|l| l.contains("nomodeset")).count();
        assert_eq!(linux_nomodeset, 2, "两条自救项的 linux 行都要 nomodeset");
        // 必须沿用 BLS 的 root/luks 参数，否则加密根无法解锁
        assert!(s.contains("root=UUID=abc") && s.contains("rd.luks.uuid=luks1"));
        // 路径只保留一层 ($root)/ 前缀，不能出现双斜杠
        assert!(s.contains("($root)/ostree/deploy/aos/vmlinuz-7.3.4"));
        assert!(!s.contains("($root)//"));
    }

    #[test]
    fn esp_layout() {
        let files = esp_efi_files();
        assert_eq!(files[0], ("EFI/fedora/shimx64.efi", "EFI/BOOT/BOOTX64.EFI"));
        assert!(esp_cfg_targets().contains(&"EFI/BOOT/grub.cfg"));
        assert!(esp_cfg_targets().contains(&"EFI/fedora/grub.cfg"));
    }

    #[test]
    fn esp_write_targets_never_enter_microsoft_tree() {
        for (_, dst) in esp_efi_files().into_iter().chain(
            esp_cfg_targets().into_iter().map(|dst| ("", dst)),
        ) {
            let normalized = dst.to_ascii_lowercase().replace('\\', "/");
            assert!(!normalized.starts_with("efi/microsoft"), "禁止写 Windows 引导目录：{dst}");
            assert!(!normalized.split('/').any(|p| p == ".."), "目标路径不得越界：{dst}");
        }
    }

    #[test]
    fn rearm_covers_every_target() {
        let cmds = rearm_staging_cmds("/mnt/esp");
        assert_eq!(cmds.len(), 1);
        let script = &cmds[0].argv[2];
        for t in esp_cfg_targets() {
            assert!(script.contains(&format!("/mnt/esp/{t}")), "缺少落位点 {t}");
        }
        // 必须写回暂存 cfg 本体，而不是空文件或 Fedora 原版
        assert!(script.contains("LABEL=AOSSTAGE"));
    }
}
