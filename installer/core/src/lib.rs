//! AOS 安装核心：安装描述数据模型与全部安装决策的纯逻辑。
//!
//! 设计约束（specs/installer-v2/spec.md §5）：
//! - 本 crate 是安装逻辑的唯一权威，setup 与 winboot 只执行、不决策；
//! - 所有对外部系统的写操作以 [`cmd::Cmd`] 形式返回，由调用方执行，
//!   从而保证本 crate 可在任意平台完整单测。

pub mod bls;
pub mod cidata;
pub mod cmd;
pub mod firstboot;
pub mod fstab;
pub mod grub;
pub mod luks;
pub mod model;
pub mod partition;
pub mod payload;
pub mod unattend;
pub mod verify;

pub use cmd::Cmd;
pub use model::{Account, InstallMode, InstallPlan, Network, StagingManifest};
