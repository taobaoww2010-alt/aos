//! BLS 引导条目改写。boot.tar.zst 自带正确条目，安装时只做 UUID 替换与安全过滤。
//!
//! 硬性规则（spec §3-C）：
//! - 加密安装必须显式含 `rd.luks.uuid`，否则 dracut 等待超时；
//! - 必须过滤 `nomodeset`（否则已装系统永久 simpledrm）；
//! - linux/initrd 路径不得带多余 `/boot` 前缀（v1 华为教训）。

use crate::cmd::Cmd;

pub struct BlsPatch<'a> {
    /// 新根文件系统 UUID（btrfstune -u 之后 blkid 读到的值）
    pub root_uuid: &'a str,
    /// 加密安装时的 LUKS UUID；非加密为 None（同时剥离已有的 rd.luks.uuid）
    pub luks_uuid: Option<&'a str>,
}

/// 仅处理 options 行内容（不含行首 "options"）。
pub fn sanitize_options(line: &str, p: &BlsPatch) -> String {
    let mut kept: Vec<String> = Vec::new();
    for tok in line.split_whitespace() {
        if tok == "nomodeset" || tok == "rhgb" {
            continue;
        }
        if tok.starts_with("root=") || tok.starts_with("rd.luks.uuid=") {
            continue;
        }
        kept.push(tok.to_string());
    }
    kept.push(format!("root=UUID={}", p.root_uuid));
    if let Some(u) = p.luks_uuid {
        kept.push(format!("rd.luks.uuid={u}"));
    }
    kept.join(" ")
}

/// 改写单个 BLS 文件内容。
pub fn patch_conf(text: &str, p: &BlsPatch) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("options ") {
            out.push_str("options ");
            out.push_str(&sanitize_options(rest, p));
            out.push('\n');
        } else if let Some(rest) = line.strip_prefix("linux ").or_else(|| line.strip_prefix("initrd ")) {
            let prefix = if line.starts_with("linux ") { "linux " } else { "initrd " };
            out.push_str(prefix);
            out.push_str(&fix_kernel_path(rest.trim()));
            out.push('\n');
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// 去掉误加的 /boot 前缀；相对路径补前导 /。
pub fn fix_kernel_path(path: &str) -> String {
    let mut p = path.to_string();
    if p.starts_with("/boot/ostree/") {
        p = p["/boot".len()..].to_string();
    } else if p.starts_with("/boot/") {
        p = p["/boot".len()..].to_string();
    } else if !p.starts_with('/') {
        p = format!("/{p}");
    }
    p
}

/// 枚举 boot 分区挂载点下的 BLS 条目
pub fn entries_dir(boot_mnt: &str) -> String {
    format!("{boot_mnt}/loader/entries")
}

pub fn list_entries_cmd(boot_mnt: &str) -> Cmd {
    Cmd::new(&["ls", &entries_dir(boot_mnt)], "列出 BLS 条目")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patch<'a>(root: &'a str, luks: Option<&'a str>) -> BlsPatch<'a> {
        BlsPatch { root_uuid: root, luks_uuid: luks }
    }

    #[test]
    fn encrypted_entry() {
        let src = "options ostree=/ostree/boot.1/aos/abc root=UUID=old rd.luks.uuid=stale nomodeset quiet\n";
        let out = patch_conf(src, &patch("newroot", Some("luks123")));
        assert_eq!(
            out.trim(),
            "options ostree=/ostree/boot.1/aos/abc quiet root=UUID=newroot rd.luks.uuid=luks123"
        );
    }

    #[test]
    fn plain_strips_luks_uuid() {
        let src = "options root=UUID=x rd.luks.uuid=y rhgb\n";
        let out = patch_conf(src, &patch("z", None));
        assert!(!out.contains("rd.luks.uuid") && !out.contains("rhgb"));
        assert!(out.contains("root=UUID=z"));
    }

    #[test]
    fn boot_prefix_removed() {
        assert_eq!(fix_kernel_path("/boot/ostree/2026/vmlinuz-x"), "/ostree/2026/vmlinuz-x");
        assert_eq!(fix_kernel_path("/ostree/2026/vmlinuz-x"), "/ostree/2026/vmlinuz-x");
        assert_eq!(fix_kernel_path("vmlinuz-x"), "/vmlinuz-x");
    }

    #[test]
    fn full_entry() {
        let src = "\
title=AOS (6.17)
version=6.17
linux /boot/ostree/deploy/aos/vmlinuz-6.17
initrd ostree/deploy/aos/initramfs-6.17.img
options root=UUID=111 ostree=/ostree/boot.1/aos/222 nomodeset
";
        let out = patch_conf(src, &patch("999", Some("L1")));
        assert!(out.contains("linux /ostree/deploy/aos/vmlinuz-6.17"));
        assert!(out.contains("initrd /ostree/deploy/aos/initramfs-6.17.img"));
        assert!(out.contains("rd.luks.uuid=L1") && !out.contains("nomodeset"));
        assert!(out.contains("title=AOS (6.17)"));
    }
}
