//! 安装载荷（root.img.zst / boot.tar.zst / esp.tar.zst）的校验与展开。
//! 载荷由 build/build-root-image.sh 产出，setup 端只消费。

use crate::cmd::Cmd;

pub const ROOT_IMG: &str = "root.img.zst";
pub const BOOT_TAR: &str = "boot.tar.zst";
pub const ESP_TAR: &str = "esp.tar.zst";
pub const SUMS: &str = "SHA256SUMS";

/// 载荷目录内的固定成员
pub fn files() -> [&'static str; 3] {
    [ROOT_IMG, BOOT_TAR, ESP_TAR]
}

/// 校验 SHA256SUMS（载荷目录内自带）。
pub fn verify_cmd(images_dir: &str) -> Cmd {
    Cmd::sh(
        format!("cd {images_dir} && sha256sum -c {SUMS}"),
        "校验载荷 SHA256",
    )
}

/// 根镜像直写目标设备（LUKS mapper 或裸分区）。
/// 进度由调用方按 pv/dd stderr 采集；此处保持 v1 验证过的 bs=8M。
pub fn unpack_root_cmd(images_dir: &str, write_dev: &str) -> Cmd {
    Cmd::pipeline(
        &[
            &["zstd", "-dc", &format!("{images_dir}/{ROOT_IMG}")],
            &["dd", &format!("of={write_dev}"), "bs=8M", "status=none"],
        ],
        "展开根文件系统镜像",
    )
}

/// /boot 载荷解到 AOSBOOT 分区挂载点（含内核/initramfs/BLS 原始条目）。
pub fn unpack_boot_cmd(images_dir: &str, boot_mnt: &str) -> Cmd {
    Cmd::pipeline(
        &[
            &["zstd", "-dc", &format!("{images_dir}/{BOOT_TAR}")],
            &["tar", "-C", boot_mnt, "-xf", "-"],
        ],
        "展开 /boot 载荷",
    )
}

/// ESP 载荷解到 /run 下的临时目录，绝不能直接展开到 Windows ESP。
/// 后续只按 grub::esp_efi_files 白名单复制，避免载荷条目覆盖 EFI/Microsoft。
pub fn unpack_esp_cmd(images_dir: &str, payload_dir: &str) -> Cmd {
    Cmd::pipeline(
        &[
            &["zstd", "-dc", &format!("{images_dir}/{ESP_TAR}")],
            &["tar", "-C", payload_dir, "-xf", "-"],
        ],
        "展开 ESP 引导包",
    )
}

/// 单文件 sha256（winboot 端对下载文件复核）。
pub fn sha256_cmd(path: &str) -> Cmd {
    Cmd::new(&["sha256sum", path], format!("sha256 {path}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpack_root_pipeline() {
        let c = unpack_root_cmd("/images", "/dev/mapper/aosroot");
        assert!(c.argv[2].contains("zstd -dc /images/root.img.zst"));
        assert!(c.argv[2].contains("dd"));
        assert!(c.argv[2].contains("of=/dev/mapper/aosroot"));
    }

    #[test]
    fn verify_and_unpack() {
        assert!(verify_cmd("/images").argv[2].contains("sha256sum -c SHA256SUMS"));
        assert!(unpack_boot_cmd("/i", "/mnt/boot").argv[2].contains("tar -C /mnt/boot -xf -"));
        let esp = unpack_esp_cmd("/i", "/run/aos-setup/esp-payload");
        assert!(esp.argv[2].contains("esp.tar.zst"));
        assert!(esp.argv[2].contains("-C /run/aos-setup/esp-payload"));
        assert!(!esp.argv[2].contains("-C /mnt/esp"));
    }
}
