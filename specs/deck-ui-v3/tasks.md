# DECK-02 v3 界面补全：任务清单

依据 `specs/deck-ui-v3/spec.md`。按顺序执行，每步结束跑一次 Slint 语法闸门。

## T1 启动器 UI 重写

- [x] `compositor/crates/aos-launcher/ui/launcher.slint` 重写：三列 DECK 布局（范围 272 / 主体伸展 / 最近 320），
      标题 72、底栏 52，`AppItem{glyph,badge}`、`RecentItem`、`scope`、5 个计数、存储三项。
- [x] 3×3 磁贴网格用 `for row in 3 / for col in 3` + 空槽占位（Rust 侧补满 9 条），选中态加 `CornerBrackets`。
- [x] `/tmp/slintcheck` 编译通过。

## T2 启动器数据层

- [x] `desktop.rs`：`AppEntry.categories`、`Scope` 枚举、`in_scope()`；补分类解析单测。
- [x] `main.rs`：`MAX_VISIBLE=9`、scope 过滤与计数、glyph/badge 映射、`~/.cache/aos/launcher-recent.tsv` 读写、
      `statvfs` 存储用量、Tab/Shift+Tab/Left/Right 切范围、`render()` 输出新属性。
- [x] `Cargo.toml` 加 `chrono.workspace = true`、`libc.workspace = true`。
- [x] 补单测：scope 过滤、最近列表去重/截断（13 个测试全部通过）。

## T3 系统台 UI 重写

- [x] `compositor/crates/aos-control/ui/control.slint` 重写为右侧长坞 + `Flickable`；
      分区：音量 / 亮度 / 连接（无线·以太网·蓝牙·Tailscale + 网络列表）/ 环境 / 安全 / 会话 / 底栏。
- [x] 保留全部属性与回调名、`WifiRow`/`BtRow`；Wi-Fi 密码块内联；二维码弹层换 v3 样式。
- [x] `compositor/crates/aos-control/src/main.rs` 删除数字键 1–7 切页签分支与 `set_tab`。
- [x] `/tmp/slintcheck` 编译通过。

## T4 通知卡片重绘

- [x] `compositor/crates/aos-notifyd/ui/notifyd.slint`：`Card`/`ActionButton` 改 v3 卡片结构（强调条、首行、标题、正文、主/次按钮）。
- [x] `compositor/crates/aos-notifyd/src/main.rs`：`card_height()` 与新公式对齐（62 + 正文 34 + 动作 34）。
- [x] `/tmp/slintcheck` 编译通过。

## T5 构建机验证（164 已上线）

- [x] `rsync` 同步 `aos-launcher` / `aos-control` / `aos-notifyd` / `aos-shell-kit`
- [x] `cargo check -p aos-launcher -p aos-control -p aos-notifyd` 无 error
- [x] `cargo test -p aos-launcher`：13 passed
- [x] `build-image.sh` 产出 `aos-os:0.1-20261128c`，镜像内三个二进制 md5 与 `build/shell/` 一致
- [x] `podman push` 到 `127.0.0.1:5000/aos/os:0.1-20261128c`
- [ ] 真机/截图验收：2560×1600 与 1366×768 各一次（需装到真机后做）

## T6 打包（rootful podman）

- [x] `sudo IMAGE=127.0.0.1:5000/aos/os:0.1-20261128c ROOT_SIZE=13G ./build/build-root-image.sh`
      （9G 会让 btrfs metadata 耗尽 → `ENOSPC` → 强制只读，已改 13G）
- [x] `sudo IMAGE=...:0.1-20261128c ./build/build-installer.sh` → `build/output/installer/aos-1.1.iso`（3.9G，
      sha256 `d3bedfefd3b166391c400b6f2308c1a96e683387abbc6e9b9862ea0127b5f473`）
- [x] 内嵌 `images/{root,esp,boot}` 校验通过；镜像内 `PasswordAuthentication yes`、`aos-remote.service` 存在、sshd enabled
- [x] 164 上 `python3 -m http.server 8000` 提供 `http://<builder-host>:8000/aos-1.1.iso` 供 Windows 拉取
- [ ] Windows `<windows-host>` 写盘 → 并存安装（先删 nvme0n1p7/p8）→ 验证 SSH/VNC 与外接屏与三块新界面
