---
name: aos-theme
description: 为 AOS 创建或修改主题（Theme 色板、明暗变体、切换与持久化），覆盖顶栏、启动器、通知、控制中心与 Agent 面板。
---

# AOS 主题技能

## 何时使用

用户要新增一套配色、调整现有 tron 风格、修改字体/圆角/间距，或让主题在
重启后保持。

## 主题在哪里

- 唯一色板：`compositor/crates/aos-shell-kit/ui/theme.slint` 的 `export global Theme`。
- 各 Shell 组件只引用 `Theme.bg`、`Theme.accent`、`Theme.padding` 等令牌，
  **不要**在组件里写死颜色。
- 明暗两套值：`dark ? <深色> : <浅色>`，`dark` 由合成器通过 IPC `ThemeChanged` 下发。

## 步骤

1. 在 `Theme` 中增加或调整令牌（颜色、字号、间距、圆角）。
2. 检查所有引用点：顶栏、启动器、通知、锁屏、控制中心、Agent 面板、HUD、菜单。
3. 主题切换：
   - 快捷键：`Super+Shift+D`
   - IPC：`Request::ToggleTheme` → `Event::ThemeChanged { dark }`
   - 持久化：合成器写 `$XDG_STATE_HOME/aos/theme`，新订阅进程立即收到当前值
4. 需要多套命名的主题包时，先设计 `theme.toml`（颜色/字体/尺寸）并保持
   `Theme` 为运行时唯一入口，避免组件直接读文件。
5. 终端、壁纸等外部组件通过 `aos-theme` CLI 或生成配置文件联动，不在 Slint 内嵌。

## 约束

- 对比度：正文与背景至少 4.5:1；状态色（危险/警告）不要只靠颜色区分。
- 不引入字体文件依赖，优先使用镜像内已有的 Adwaita Mono / DejaVu Sans Mono。
- 明暗切换必须在所有 Shell 进程即时生效，无需重启。

## 验收

- 浅色与深色各截一张灰度 VM 全屏图，保存到 `build/output/`。
- 注销重登后主题保持；新拉起的启动器、通知、Agent 面板颜色一致。
- `cargo fmt` / `clippy -D warnings` / `test` 通过（theme.slint 改动也要重新构建相关 crate）。
