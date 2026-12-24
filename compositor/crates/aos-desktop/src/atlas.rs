//! 内嵌字形图集（`assets/atlas.bin`，随仓库提交，编译期 `include_bytes!`）。
//!
//! 生成器：`build/real-machine/gen-desktop-font-atlas.py`（构建机 Pillow + DejaVuSansMono）。
//! 运行期不读任何系统字体文件、不引入字体引擎；严格链 rootfs 无需新增字体依赖。

/// 由 `gen-desktop-font-atlas.py` 生成的二进制图集（ASCII 32..=126，3 档字号）
pub const ATLAS_BIN: &[u8] = include_bytes!("../assets/atlas.bin");
