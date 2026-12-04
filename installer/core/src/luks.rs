//! LUKS2 全盘加密命令构造。参数组合来自 v1 已验证实现。

use crate::cmd::Cmd;

pub const MAPPER: &str = "aosroot";

/// luksFormat：口令经 stdin 传入（--key-file -），调用方负责去除尾部换行。
pub fn format_cmd(dev: &str, password: &str) -> Cmd {
    Cmd::new(
        &[
            "cryptsetup",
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
            dev,
        ],
        format!("LUKS2 格式化 {dev}"),
    )
    .with_stdin(Cmd::password_stdin(password))
}

pub fn open_cmd(dev: &str, password: &str) -> Cmd {
    Cmd::new(
        &["cryptsetup", "open", "--key-file", "-", dev, MAPPER],
        format!("解锁 {dev} → /dev/mapper/{MAPPER}"),
    )
    .with_stdin(Cmd::password_stdin(password))
}

/// 读取 LUKS UUID（写入 BLS 的 rd.luks.uuid）
pub fn uuid_cmd(dev: &str) -> Cmd {
    Cmd::new(&["cryptsetup", "luksUUID", dev], "读取 LUKS UUID")
}

pub fn close_cmd() -> Cmd {
    Cmd::new(&["cryptsetup", "close", MAPPER], "关闭映射")
}

/// 非加密模式直接格式化 btrfs
pub fn mkfs_btrfs_plain(dev: &str) -> Cmd {
    Cmd::new(
        &["mkfs.btrfs", "-f", "-L", crate::partition::NAME_ROOT, dev],
        format!("mkfs.btrfs {dev}"),
    )
}

/// 加密模式：在 LUKS 容器上格式化 btrfs
pub fn mkfs_btrfs_mapper() -> Cmd {
    Cmd::new(
        &["mkfs.btrfs", "-f", "-L", crate::partition::NAME_ROOT, &format!("/dev/mapper/{MAPPER}")],
        "在 LUKS 容器上创建 btrfs",
    )
}

/// 根文件系统 UUID（BLS root=UUID= 用）。btrfs 用 btrfstune -u 重新生成。
pub fn fs_uuid_cmd(dev: &str) -> Cmd {
    Cmd::new(&["blkid", "-s", "UUID", "-o", "value", dev], "读取文件系统 UUID")
}

pub fn regen_fs_uuid_cmd(dev: &str) -> Cmd {
    Cmd::new(&["btrfstune", "-f", "-u", dev], "重新生成 btrfs UUID（载荷镜像自带旧 UUID）")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_argv_exact() {
        let c = format_cmd("/dev/vda4", "secret\n");
        let s = c.argv.join(" ");
        assert!(s.contains("--type luks2"));
        assert!(s.contains("--pbkdf pbkdf2"));
        assert!(s.contains("aes-xts-plain64"));
        assert!(s.contains("--key-size 512"));
        assert!(s.contains("--key-file -"));
        // 口令不带尾部换行（v1 教训）
        assert_eq!(c.stdin.as_deref().unwrap(), b"secret");
    }

    #[test]
    fn open_and_uuid() {
        assert_eq!(open_cmd("/dev/vda4", "s").argv.join(" "), "cryptsetup open --key-file - /dev/vda4 aosroot");
        assert_eq!(uuid_cmd("/dev/vda4").argv.join(" "), "cryptsetup luksUUID /dev/vda4");
    }
}
