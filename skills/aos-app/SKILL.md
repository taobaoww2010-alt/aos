---
name: aos-app
description: 在 AOS 中创建应用（Slint Shell 组件或普通 Wayland/桌面应用），包含 crate 结构、IPC 接入、打包与灰度验收步骤。
---

# AOS 应用技能

## 何时使用

用户要在 AOS 里新增一个应用、把一个现有程序接入桌面，或把脚本包装成可启动的应用时。

## 先判断形态

- **普通应用**：Chromium、Nautilus、mpv 这类独立 Wayland 客户端。只需要安装包、
  `.desktop` 文件、图标和 `xdg-mime` 默认关联。
- **Shell 组件**：需要贴着屏幕边缘、常驻、和合成器交换状态的界面（顶栏、面板、HUD）。
  这类组件是独立进程，用 `aos-shell-kit` 输出到 layer surface，**不得**依赖 Smithay。

## 普通应用

1. 在 `os/packages/*.list` 增加包名（构建机需已缓存）。
2. 提供 `/usr/share/applications/<name>.desktop`，`Exec` 用绝对路径或 PATH 中的命令。
3. 需要默认打开某类文件时，改 `os/rootfs/etc/xdg/mimeapps.list`。
4. 在 `os/rootfs/etc/aos/menu.toml` 的 INSTALL 组加一条 `command = [...]`。

## Shell 组件（Slint）

1. 复制 `compositor/crates/aos-launcher` 的骨架：`Cargo.toml`、`build.rs`、`src/main.rs`、`ui/*.slint`。
2. 实现 `aos_shell_kit::app::ShellApp`：
   - `namespace()` 用唯一名字（如 `aos-notes`）
   - `layer()` 选 `Top`（常驻）或 `Overlay`（按需）
   - `exclusive_zone()` 返回占位高度，overlay 用 `-1`
   - `on_event` 处理 `Key` / `Tick` / `Packets`
3. 与合成器只通过 `aos-ipc` 交互；需要新的语义动作时先在
   `compositor/crates/aos-ipc/src/proto.rs` 增加 `Event` / `Request` 并写往返测试。
4. 在 `compositor/Cargo.toml` 注册成员，在 `build/build-shell.sh` 的 `BINARIES` 与
   `os/Containerfile` 的软链列表中加入二进制名。
5. 常驻进程增加 `os/rootfs/usr/lib/systemd/user/aos-<name>.service`，
   `PartOf` / `WantedBy` 挂到 `aos-shell.target`。
6. 快捷键在 `compositor/crates/aos-comp/src/keybindings.rs` 增加 `Action` 与解析分支，
   并在 `launch.rs` 实现拉起/关闭。

## 约束

- 不新增未缓存的 Rust 依赖；构建机离线使用 `cargo --offline`。
- 用户可见文案中文，代码标识符英文。
- 所有 IPC 新消息必须补 `proto.rs` 单元测试。

## 验收

- 164：`cargo fmt --all`、`cargo clippy --workspace --all-targets -- -D warnings`、
  `cargo test --workspace`、`./build/build-shell.sh`
- 灰度 VM：热部署二进制，VNC 截图保存到 `build/output/`，并记录 journal 关键日志。
