//! 安装末尾的引导断言（spec §3-C：断言失败即终止安装）。
//! 纯文件系统检查，输入为 boot/ESP 挂载点。

use std::path::Path;

use crate::grub;

#[derive(Debug, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

impl Check {
    fn pass(name: &str) -> Self {
        Self { name: name.into(), ok: true, detail: String::new() }
    }
    fn fail(name: &str, detail: impl Into<String>) -> Self {
        Self { name: name.into(), ok: false, detail: detail.into() }
    }
}

/// 对 boot 分区（含 loader/entries 与 ostree 内核文件）和 ESP 挂载点做完整性断言。
pub fn boot_assertions(
    boot_mnt: &Path,
    esp_mnt: &Path,
    root_uuid: &str,
    luks_uuid: Option<&str>,
) -> Vec<Check> {
    let mut checks = Vec::new();

    // 1. BLS 条目存在
    let entries_dir = boot_mnt.join("loader/entries");
    let entries: Vec<_> = std::fs::read_dir(&entries_dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter(|e| e.path().extension().map(|x| x == "conf").unwrap_or(false))
                .collect()
        })
        .unwrap_or_default();
    checks.push(if entries.is_empty() {
        Check::fail("bls-entries", format!("{} 下无 .conf 条目", entries_dir.display()))
    } else {
        Check::pass("bls-entries")
    });

    // 2. options 行内容 + 内核/initrd 文件存在（遍历全部条目：多部署/rescue 场景下
    //    只查 first 会漏掉第二条带 nomodeset 或错 root 的条目，known-issues #7）。
    let mut bls_ok = true;
    let mut bls_detail = String::new();
    for entry in &entries {
        let text = std::fs::read_to_string(entry.path()).unwrap_or_default();
        let options = text
            .lines()
            .find_map(|l| l.strip_prefix("options "))
            .unwrap_or("");
        let name = entry.path().file_name().map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "?".into());
        if !options.contains(&format!("root=UUID={root_uuid}")) {
            bls_ok = false;
            bls_detail.push_str(&format!("[{name}] 缺少 root=UUID={root_uuid}; "));
        }
        match luks_uuid {
            Some(u) if !options.contains(&format!("rd.luks.uuid={u}")) => {
                bls_ok = false;
                bls_detail.push_str(&format!("[{name}] 缺少 rd.luks.uuid={u}; "));
            }
            None if options.contains("rd.luks.uuid=") => {
                bls_ok = false;
                bls_detail.push_str(&format!("[{name}] 非加密安装残留 rd.luks.uuid; "));
            }
            _ => {}
        }
        if options.contains("nomodeset") {
            bls_ok = false;
            bls_detail.push_str(&format!("[{name}] options 含 nomodeset; "));
        }
        for key in ["linux", "initrd"] {
            if let Some(path) = text.lines().find_map(|l| l.strip_prefix(&format!("{key} "))) {
                let rel = path.trim().trim_start_matches('/');
                if !boot_mnt.join(rel).exists() {
                    bls_ok = false;
                    bls_detail.push_str(&format!("[{name}] {key} 文件缺失: {path}; "));
                }
            } else {
                bls_ok = false;
                bls_detail.push_str(&format!("[{name}] BLS 缺少 {key} 行; "));
            }
        }
    }
    checks.push(if bls_ok {
        Check::pass("bls-options-kernel")
    } else {
        Check::fail("bls-options-kernel", bls_detail)
    });

    // 3. 主菜单文件 + 必须 source rescue 兜底
    let menu = boot_mnt.join(grub::boot_menu_path());
    let menu_ok = menu.exists();
    let menu_src = if menu_ok { std::fs::read_to_string(&menu).unwrap_or_default() } else { String::new() };
    checks.push(if menu_ok && menu_src.contains(&format!("source ($root)/{}", grub::RESCUE_CFG_REL)) {
        Check::pass("boot-menu")
    } else if menu_ok {
        Check::fail("boot-menu", format!("{} 未 source rescue 兜底菜单", menu.display()))
    } else {
        Check::fail("boot-menu", format!("{} 不存在", menu.display()))
    });

    // 3b. rescue 兜底菜单（KMS 黑屏机型的唯一自救路径，P0 回归防护）
    let rescue = boot_mnt.join(grub::RESCUE_CFG_REL);
    let rescue_src = std::fs::read_to_string(&rescue).unwrap_or_default();
    let rescue_ok = rescue.exists()
        && rescue_src.contains("safe graphics")
        && rescue_src.contains("text console")
        && rescue_src.matches("nomodeset").count() >= 2;
    checks.push(if rescue_ok {
        Check::pass("rescue-menu")
    } else {
        Check::fail("rescue-menu", format!("{} 缺失或不完整（需 safe-graphics + text 两条 nomodeset 项）", rescue.display()))
    });

    // 4. ESP 引导壳（fallback 路径优先）。
    //    注意：grub.cfg 三路径的存在性与内容断言在引导接管之后
    //    （[`takeover_assertions`]）——接管前 ESP 上是暂存 cfg，检查存在性无意义。
    let p = esp_mnt.join("EFI/BOOT/BOOTX64.EFI");
    checks.push(if p.exists() { Check::pass("esp-bootx64") } else { Check::fail("esp-bootx64", p.display().to_string()) });

    checks
}

/// 引导接管后的断言：ESP 三路径 grub.cfg 均已改写为指向 AOSBOOT 的引导壳。
/// 输入为接管应写入的内容（esp_shell_cfg() 产物），逐文件核对存在且含关键行。
pub fn takeover_assertions(esp_mnt: &Path, shell_cfg: &str) -> Vec<Check> {
    grub::esp_cfg_targets()
        .iter()
        .map(|t| {
            let p = esp_mnt.join(t);
            match std::fs::read_to_string(&p) {
                Ok(text) if text.contains(shell_cfg) => Check::pass(t),
                Ok(_) => Check::fail(t, format!("{} 内容未指向 AOSBOOT", p.display())),
                Err(e) => Check::fail(t, format!("{} 读取失败: {e}", p.display())),
            }
        })
        .collect()
}

/// 任一断言失败即安装失败
pub fn all_ok(checks: &[Check]) -> bool {
    checks.iter().all(|c| c.ok)
}

pub fn failures(checks: &[Check]) -> Vec<&Check> {
    checks.iter().filter(|c| !c.ok).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn fixture(encrypted: bool) -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
        let td = tempfile::tempdir().unwrap();
        let boot = td.path().join("boot");
        let esp = td.path().join("esp");
        fs::create_dir_all(boot.join("loader/entries")).unwrap();
        fs::create_dir_all(boot.join("ostree/deploy/aos")).unwrap();
        fs::create_dir_all(boot.join("grub2")).unwrap();
        fs::create_dir_all(esp.join("EFI/BOOT")).unwrap();
        fs::create_dir_all(esp.join("EFI/fedora")).unwrap();
        fs::write(boot.join("ostree/deploy/aos/vmlinuz-6.17"), b"k").unwrap();
        fs::write(boot.join("ostree/deploy/aos/initramfs-6.17.img"), b"i").unwrap();
        fs::write(boot.join("grub2/aos.cfg"), grub::boot_menu_cfg()).unwrap();
        fs::write(
            boot.join(grub::RESCUE_CFG_REL),
            grub::rescue_cfg(
                "/ostree/deploy/aos/vmlinuz-6.17",
                "/ostree/deploy/aos/initramfs-6.17.img",
                "root=UUID=R1",
            ),
        )
        .unwrap();
        fs::write(esp.join("EFI/BOOT/BOOTX64.EFI"), b"s").unwrap();
        fs::write(esp.join("EFI/BOOT/grub.cfg"), "x").unwrap();
        fs::write(esp.join("EFI/fedora/grub.cfg"), "x").unwrap();
        let luks = if encrypted { " rd.luks.uuid=L1" } else { "" };
        fs::write(
            boot.join("loader/entries/aos-6.17.conf"),
            format!("title=AOS\nlinux /ostree/deploy/aos/vmlinuz-6.17\ninitrd /ostree/deploy/aos/initramfs-6.17.img\noptions ostree=/x root=UUID=R1{luks}\n"),
        )
        .unwrap();
        (td, boot, esp)
    }

    #[test]
    fn encrypted_passes() {
        let (_td, boot, esp) = fixture(true);
        let c = boot_assertions(&boot, &esp, "R1", Some("L1"));
        assert!(all_ok(&c), "{c:?}");
    }

    #[test]
    fn detects_missing_luks_uuid() {
        let (_td, boot, esp) = fixture(false);
        let c = boot_assertions(&boot, &esp, "R1", Some("L1"));
        assert!(!all_ok(&c));
        assert!(failures(&c).iter().any(|f| f.name == "bls-options-kernel"));
    }

    #[test]
    fn detects_missing_esp_file() {
        let (_td, boot, esp) = fixture(true);
        fs::remove_file(esp.join("EFI/BOOT/BOOTX64.EFI")).unwrap();
        let c = boot_assertions(&boot, &esp, "R1", Some("L1"));
        assert!(failures(&c).iter().any(|f| f.name == "esp-bootx64"));
    }

    #[test]
    fn detects_nomodeset() {
        let (_td, boot, esp) = fixture(true);
        let p = boot.join("loader/entries/aos-6.17.conf");
        let t = fs::read_to_string(&p).unwrap().replace("root=UUID=R1", "nomodeset root=UUID=R1");
        fs::write(&p, t).unwrap();
        let c = boot_assertions(&boot, &esp, "R1", Some("L1"));
        assert!(failures(&c).iter().any(|f| f.name == "bls-options-kernel"));
    }

    #[test]
    fn detects_missing_rescue_menu() {
        let (_td, boot, esp) = fixture(true);
        fs::remove_file(boot.join(grub::RESCUE_CFG_REL)).unwrap();
        let c = boot_assertions(&boot, &esp, "R1", Some("L1"));
        assert!(failures(&c).iter().any(|f| f.name == "rescue-menu"));
    }

    #[test]
    fn detects_second_bls_entry_with_nomodeset() {
        let (_td, boot, esp) = fixture(true);
        // 第二条部署条目带 nomodeset，first 正常——旧实现只查 first 会漏掉。
        fs::write(
            boot.join("loader/entries/aos-6.18.conf"),
            "title=AOS2\nlinux /ostree/deploy/aos/vmlinuz-6.17\ninitrd /ostree/deploy/aos/initramfs-6.17.img\noptions ostree=/y root=UUID=R1 rd.luks.uuid=L1 nomodeset\n",
        )
        .unwrap();
        let c = boot_assertions(&boot, &esp, "R1", Some("L1"));
        assert!(failures(&c).iter().any(|f| f.name == "bls-options-kernel"));
    }

    #[test]
    fn takeover_checks_cfg_content() {
        let (_td, _boot, esp) = fixture(true);
        let shell = grub::esp_shell_cfg();
        // 接管前（仍是暂存 cfg 内容）→ 失败
        let c = takeover_assertions(&esp, &shell);
        assert!(!all_ok(&c));
        // 接管写入后 → 通过
        for t in grub::esp_cfg_targets() {
            let p = esp.join(t);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, &shell).unwrap();
        }
        assert!(all_ok(&takeover_assertions(&esp, &shell)));
    }
}
