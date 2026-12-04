//! 打印暂存 grub.cfg 模板到 stdout。
//!
//! 暂存 cfg 的唯一权威是 [`aos_installer_core::grub::staging_cfg`]；
//! build/build-staging.sh 通过
//!   cargo run --release -p aos-installer-core --example gen_stage_grub
//! 取模板，避免 shell 脚本里复制一份 cfg 文本造成漂移。

fn main() {
    print!("{}", aos_installer_core::grub::staging_cfg());
}
