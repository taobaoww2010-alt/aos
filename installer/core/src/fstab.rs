//! 已安装系统的 /etc/fstab 生成（写入 ostree deployment 的 /etc）。
//! 根分区不在 fstab——由内核命令行 root= 挂载（ostree 布局）。

/// boot_uuid: AOSBOOT 分区文件系统 UUID；esp_uuid: ESP 分区 UUID；
/// os: ostree 部署名（如 "aos"，从 TARGET/ostree/deploy 目录探测）。
pub fn render(boot_uuid: &str, esp_uuid: &str, os: &str) -> String {
    format!(
        "/dev/disk/by-uuid/{boot_uuid}  /boot      ext4  defaults                    0 2\n\
         /dev/disk/by-uuid/{esp_uuid}   /boot/efi  vfat  defaults,uid=0,gid=0,fmask=0077,dmask=0077,showexec,utf8 0 2\n\
         /ostree/deploy/{os}/var        /var       none  bind                        0 0\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_entries() {
        let s = render("B1", "E1", "aos");
        assert!(s.contains("/dev/disk/by-uuid/B1  /boot"));
        assert!(s.contains("/dev/disk/by-uuid/E1   /boot/efi"));
        assert!(s.contains("/ostree/deploy/aos/var        /var"));
        assert!(!s.contains(" / ext"));
    }
}
