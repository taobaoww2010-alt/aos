---
name: aos-plugin
description: 为 AOS Shell 创建插件进程（layer surface + aos-ipc + systemd user 单元），包含快捷键、生命周期与灰度验证步骤。
---

# AOS Shell 插件技能

## 何时使用

用户要扩展 AOS 桌面本身：新增一个常驻面板、快捷浮层、状态指示器，或把外部数据
接进顶栏 / HUD。

## 架构约束

- 一个插件 = 一个独立进程 + 一个 `aos-shell-kit` 的 `ShellApp` 实现。
- 插件不得直接依赖 Smithay；合成器不得依赖 Slint。
- 插件与合成器只通过 `aos-ipc`（NDJSON over Unix socket）交换语义消息。
- 像素、输入、surface 生命周期走 Wayland 协议，不自定义像素传输。

## 步骤

1. 新建 crate：`compositor/crates/aos-<name>/{Cargo.toml,build.rs,src/main.rs,ui/*.slint}`，
   依赖 `aos-shell-kit`、`aos-ipc`、`slint`。
2. 选择 layer 与锚点：
   - 顶栏类：`Layer::Top` + `Anchor::TOP|LEFT|RIGHT`，`exclusive_zone` 返回高度
   - 浮层类：`Layer::Overlay` + `KeyboardInteractivity::Exclusive`，失焦退出
3. 在 `on_event` 中处理 `Tick` 轮询、`Key` 键盘、`Configure` 尺寸。
4. 需要新协议消息时，改 `aos-ipc/src/proto.rs`：加 `Event` / `Request` 变体，
   在 `aos-comp/src/ipc_bridge.rs` 处理请求、广播事件，并补序列化往返测试。
5. 入口与生命周期：
   - 常驻：新增 user unit，`After=aos-comp.service`，`PartOf=aos-shell.target`
   - 按需：在 `aos-comp/src/launch.rs` 增加 toggle 函数，并在 `keybindings.rs` 注册快捷键
6. 打包：`build/build-shell.sh` 的 `BINARIES`、`os/Containerfile` 的软链循环、
   `os/rootfs/etc/aos/menu.toml`（如需要菜单入口）。
7. 主题：所有颜色从 `aos-shell-kit/ui/theme.slint` 的 `Theme` 取，不写死色值。

## 验收

- `cargo clippy --workspace --all-targets -- -D warnings` 与 `cargo test --workspace` 全绿。
- 164 灰度 VM 热部署：`/tmp/aos-<name>` + user unit drop-in，VNC 截图并抓 journal。
- 记录三类证据：进程退出/重启、IPC 日志、界面截图。
