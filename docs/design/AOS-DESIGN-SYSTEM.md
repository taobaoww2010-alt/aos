# AOS Design System — 视觉契约

> 自研 Linux 整机 AOS 的统一设计源文件。令牌唯一来源：`compositor/crates/aos-shell-kit/ui/theme.slint`。
> 可预览活样板：`docs/design/aos-design-system.html`（单文件、自包含 CSS、2560×1600 画布自适应）。

适用范围：Slint Shell（HUD / launcher / control / notifyd / agent-panel / shell-bar）、文档与设计稿。
本文件只定义契约，不替代各界面已有的 Rust 数据契约。

---

## 1. 六条硬规则

1. **令牌唯一来源**：颜色 / 字体 / 尺寸只引用 `Theme.*`，界面代码零硬编码色值、零演示稿绝对像素；按 `root.width / root.height` 比例推导，2560×1600 与 1366×768 双验。
2. **真实数据优先**：拿不到即不渲染；行缺失显示 `N/A`，列表空显示 `:: 暂无记录`。禁止写死 `M13`、`CASA-5G`、`212 GB` 等演示值。
3. **Agent 状态一等公民**：六态用「色 + 图标 + 文案」三重编码，状态变化写入可追溯轨迹。
4. **可控性可视**：授权 / 暂停 / 接管 / 回滚（交还）有固定锚点；危险项二次确认。
5. **密度与键盘优先**：固定分区 + 比例三栏；键位角标 `↑↓ ↵ ESC` 常驻；1px 线 + 角标代替装饰。
6. **组件复用与语义一致**：CornerBrackets / Meter / LevelBar / GridBackdrop 跨界面复用；`danger` 全局只表示危险 / 拒绝 / 异常。

---

## 2. 令牌清单

### 2.1 颜色（CSS 变量 ↔ Slint Theme 属性）

默认值取自 `theme.slint` 内置 deep-field 回落色板；主题包广播后 `in-out` 属性会被覆盖，`out` 属性恒定。

| Slint 属性 | CSS 变量 | 默认值 | 可变 | 用途 |
|---|---|---|---|---|
| `Theme.bg` | `--bg` | `#05080b` | 是 | 画布底 |
| `Theme.panel` | `--panel` | `#0a1015` | 是 | 面板底 |
| `Theme.panel-raised` | `--panel-raised` | `#101a21` | 是 | 抬升面 |
| `Theme.fg` | `--fg` | `#d7e3e9` | 是 | 主文字 |
| `Theme.muted` | `--muted` | `#6b808d` | 是 | 次要文字 |
| `Theme.faint` | `--faint` | `#182229` | 是 | 空槽 / 内框 |
| `Theme.border` | `--border` | `#202e36` | 是 | 1px 描边 |
| `Theme.accent` | `--accent` | `#ffa028` | 是 | 主题强调（选中态、按钮、Meter） |
| `Theme.accent-strong` | `--accent-strong` | `#ffc07a` | 是 | 强强调 |
| `Theme.accent-dim` | `--accent-dim` | `#4a3316` | 是 | 弱强调 |
| `Theme.grid` | `--grid` | `#0f171d` | 是 | 网格线 |
| `Theme.inverse` | `--inverse` | `#05080b` | 是 | 反相底 |
| `Theme.danger` | `--danger` | `#ff4d3d` | 是 | 危险 / 拒绝 / 异常 |
| `Theme.success` | `--success` | `#3fd2c7` | 是 | 成功 |
| `Theme.warning` | `--warning` | `#ffb648` | 是 | 等待 / 警告 |
| `Theme.accent-alt` | `--accent-alt` | `#3fd2c7` | 是 | 第二强调 |
| **`Theme.signal`** | `--signal` | `#ffa028` | **否（out）** | Agent 活动唯一主强调 |
| **`Theme.signal-quiet`** | `--signal-quiet` | `#4a3316` | **否（out）** | 信号弱态 |
| **`Theme.data-cyan`** | `--data-cyan` | `#3fd2c7` | **否（out）** | 跨主题数据色 |
| `Theme.ghost` | `--ghost` | `#3d4f5a` | 否（out） | 极弱文字 |
| `Theme.line-hot` | `--line-hot` | `#6b4a1f` | 否（out） | 悬停描边 |
| `Theme.hull` | `--hull` | `#0a1015` | 否（out） | 结构底 |

派生透明度不新增色值：Slint 用 `Theme.x.with-alpha(a)`；HTML 样板用 `:root` 中的 `rgba()` 派生变量（如 `--accent-a08`），仅作展示层。

### 2.2 品牌信号色 vs 主题强调色（冲突消解）

**已发现问题**：`theme.slint` 默认 `accent = #ffa028`（DECK-01/02 深空底方向），而默认主题包 `themes/tokyo-night.toml` 的 `accent = #7dcfff`。二者口径不同，不是 bug，而是两层语义。

| 语义 | 令牌 | 是否随主题 | 使用范围 |
|---|---|---|---|
| 品牌信号色 | `signal` / `signal-quiet` | 否（out 属性，恒 `#ffa028`） | Agent 活动指示、六态中的执行/观察、键位角标、活动面板角标、DECK-02 琥珀 |
| 主题强调色 | `accent` / `accent-strong` / `accent-dim` | 是（in-out，主题包注入） | 主题化的选中态、主按钮、Meter 填充、普通强调 |

- DECK-02 稿中的琥珀是 **signal 语义**，不是 accent；换主题时 Agent 编码必须保持可扫读。
- 不要在 Agent 状态、键位提示上用 `accent`，否则切到 tokyo-night（蓝）会丢失「琥珀 = Agent 活动」的心智模型。
- `spec.md §2` 的 `success(=cyan)` 只在 deep-field 回落色板成立；需要跨主题恒定的青色时用 `data-cyan`，不要用 `success`。
- `theme-name` 由合成器经 IPC 下发；主题切换只改 `in-out` 色，不改 `out` 信号色。

### 2.3 字体与尺寸

| Slint | CSS 变量 | 值 / 规则 |
|---|---|---|
| `Theme.mono` / `Theme.data` | `--mono` | `IBM Plex Mono`（fallback `DejaVu Sans Mono`）：数据、英文、标签、键位 |
| `Theme.ui` / `Theme.display` | `--ui` / `--display` | `Noto Sans CJK SC`：中文正文、标题 |
| `Theme.bar-height` | `--bar-height` | `44px`；顶栏 / 底栏高度基准 |
| `Theme.padding` | `--padding` | `12px`；面板内边距基数 |
| `Theme.hairline` | `--hairline` | `1px`；所有分割线、描边 |
| `Theme.radius` / `radius-sm` | `--radius` | `0px`；零圆角，切角用方角 + CornerBrackets |
| `Theme.bracket-arm` | `--bracket-arm` | `12px`；四角 L 形角标臂长 |
| `Theme.grid-cell` | `--grid-cell` | `40px`；GridBackdrop 单元 |
| `Theme.gap` | `--gap` | `8px`；间距基数（4px / 8px 倍数） |
| `Theme.text-display/title/body/meta` | `--text-*` | `16 / 13 / 10 / 7px` 阶梯 |
| `Theme.notice-width / margin / spacing / pad` | `--notice-*` | `320 / 20 / 8 / 10px`；通知卡片 |
| `Theme.chip-width / chip-height` | `--chip-*` | `24 / 20px` |

**自适应**：设计稿画布 2560×1600，HTML 样板用 `transform: scale(min(innerWidth/2560, innerHeight/1600))`，1366×768 时约 `0.48`。产品界面不得照搬稿里的绝对像素，一律用比例：
- 启动器面板 `min(root.width*0.86, 1560px)` × `min(root.height*0.84, 980px)`；三列 `272px / flex / 320px` 随面板等比缩放。
- 系统台右坞 `min(root.width*0.40, 980px)`，距右/上/下 `60px`（同样随根尺寸推导）。
- 通知卡片固定 `Theme.notice-width`，靠右 `Theme.notice-margin`。

---

## 3. 组件 API 与使用规则

| 组件 | 来源 | 关键属性 | 使用规则 |
|---|---|---|---|
| `CornerBrackets` | `aos-shell-kit/ui/theme.slint` | `arm = Theme.bracket-arm`, `thickness = Theme.hairline`, `line-color = Theme.accent` | 仅活动 / 选中面板使用；四角 L 形，8 条 1px 线段；不叠加发光 |
| `GridBackdrop` | 同上 | `columns=16`, `rows=12`, `cell = Theme.grid-cell`, `line-color = Theme.grid` | 环境层；`clip: true`；不做径向渐隐 |
| `Scanlines` | 同上 | `count=120`, `step=4px`, `strength=0.05`, `line-color = Theme.accent` | 极淡 CRT 质感；低性能设备可关 |
| `PanelFrame` | 同上 | `line-color = Theme.border` | 1px 方角描边；不使用圆角 |
| `PanelHeader` | 同上 | `section`, `title` | 左 `PANEL` 小标签 + 右名称 + 底部 1px 分割线；等宽字 |
| `Meter` | 同上 | `value: float (0..1)`, `fill = Theme.accent` | 高度 4px；空槽 `Theme.faint`；预算耗尽时 `fill` 改 `danger` |
| `Sparkline` | 同上 | `values: [float]`, `line-color = Theme.accent` | 固定 24 格柱状；无数据时整块不渲染 |
| `LevelBar` | `aos-control/ui/control.slint` | `value: int (0..100)`, `fill = Theme.accent`, `callback set(int)` | 20 格，每格 5；点击设值；目标迁入 shell-kit 复用 |

**组合模式（非新增组件）**：
- **任务卡**：状态 chip + `task.id` + `task.title` + 三字段（BUDGET / PERMISSIONS / OBSERVE）+ 三动作（暂停 / 我来 / 交还）。值为空时显示 `::`，不写死任务名。
- **设置 chip**：`ask` → `warning`；`read-only` → `data-cyan`；`deny` → `danger`；`observe=on` → `signal`，`off` → `muted`；`budget=0` 显示「不限」。
- **通知卡片**：宽 `Theme.notice-width`；左侧 3px 强调条（普通 `accent`，`actions` 为空且 `count > 1` 时 `warning`）；首行 glyph + APP + ×N + 时间 + 关闭；动作按钮首个为 `accent` 主按钮。无数据字段（优先级 / 路径等）不渲染。
- **键位角标**：`↑↓` 选择、`↵` 执行、`ESC` 关闭、`⇥` 切换；固定在分区底栏，键名用 `signal`，说明用 `muted`。

---

## 4. Agent 六态编码

字段来源：`compositor/spec.md §28.2` 的 `CopilotState { mode, task, detail }`，`mode ∈ idle / observe / busy / waiting / paused / manual / error`。状态唯一来源是 `aos-agent-chat` 上报，合成器缓存广播。

| mode | 中文 / EN | 图标 | 主色 token | 语义 | 触发 |
|---|---|---|---|---|---|
| `idle` | 空闲 / IDLE | `○` | `data-cyan` | 无任务、观察关闭 | 默认 |
| `observe` | 观察 / OBSERVE | `◎` | `signal` | 观察开启、无执行 | `observe=true` 且无任务 |
| `busy` | 执行中 / RUNNING | `▶` | `signal` | 会话忙、步骤执行 | `session.status busy` |
| `waiting` | 待授权 / APPROVAL | `△` | `warning` | 等待用户批准权限 | 引擎授权请求 |
| `paused` | 已暂停 / PAUSED | `‖` | `muted` | 任务已 abort | `AgentControl pause` |
| `manual` | 你接管 / MANUAL | `■` | `fg`（chip 描边 `fg`） | 人工接管，Agent 不执行 | `AgentControl takeover` |

异常态 `error` 用 `danger` + `!` + 「错误 / ERROR」，不占六态；`danger` 仍只表达危险 / 拒绝 / 异常。

**可追溯**：每次 mode 变化记录 `ts / from → to / actor / task.id / permission`，在状态轨迹区展示；列表为空时整行渲染 `:: 暂无记录`。顶栏状态点 + 文案与侧坞任务卡必须同色同图标。

**已知实现差异（1.2 对齐项）**：
- `aos-shell-bar/ui/bar.slint` 的状态文案三元链缺少 `observe` 分支，会落到「空闲」；需补「观察 / OBSERVE」。
- 该文件状态点当前为 `idle ? data-cyan : signal`，`paused` 未按契约用 `muted`；`manual` 的 chip 描边应按约定用 `fg`。
- `LevelBar` 目前定义在 `aos-control/ui/control.slint`；跨界面复用前迁到 shell-kit，1.2 可保持局部定义。

---

## 5. 危险项二次确认

适用：接管 `takeover`、拒绝 `deny`、回滚 / 丢弃状态、会话重启 / 关机，以及任何 `danger` 语义动作。

1. 入口常驻：任务卡动作区 / 系统台会话区，不藏在二级菜单。
2. 首次点击只弹确认，不执行；确认卡必须回显四要素：**动作 · 目标 · 后果 · 预算影响**，缺字段显示 `::`，不得推断。
3. 视觉：1px `danger` 描边 + 3px 左侧 `danger` 条 + `danger` 文案；取消按钮为 ghost，确认按钮为 danger；键位 `↵ 确认 / ESC 取消`，ESC 默认取消。
4. 确认后状态必须可追溯（写轨迹），失败回执用 `danger` 文案，不用 warning 顶替。

---

## 6. 真实数据与空态

- 字段有值才渲染；值为空显示 `::`，整块无数据显示 `:: 暂无记录`，个别字段缺失显示 `N/A`。
- 示例字段形态：`task.id / task.title / task.state`、`CopilotState.mode / task / detail`、`CopilotSettings.observe / permissions / budget`、`AgentUsage.tokens / cost`。
- 设计系统文档可为说明组件接口使用「示意比例」（如 Meter `value`），但**产品界面不得出现任何演示假值**；`docs/design/aos-deck-v3.html` 中的 DECK-02 / M13 / SIGNAL 98 等仅作历史稿参考，范围外。

---

## 7. Slint 降级映射（Slint 1.18）

| 设计稿效果 | 降级实现 | 令牌 |
|---|---|---|
| `clip-path` 切角面板 | 方角 `PanelFrame` + `CornerBrackets` | `border` / `accent` |
| `conic-gradient` 音量环 | 双层同心描边圆 + 等分刻度块，进度用底部 `Meter` | `border` / `accent` |
| `::before / ::after` 角标 | `CornerBrackets` 组件 | `hairline` / `accent` |
| `mask-image` 网格渐隐 | `GridBackdrop` 淡线，不做径向遮罩 | `grid` |
| 背景压暗的假桌面 | 真实桌面 + 半透明遮罩 `Theme.bg.with-alpha(0.72~0.86)` | `bg` |

所有替代方案 **不引入新颜色**；中文用 `Theme.ui`，数据 / 英文用 `Theme.mono`。

---

## 8. 验收清单

1. `docs/design/aos-design-system.html` 浏览器直接打开：2560×1600 画布完整、窗口缩放跟随、无外部依赖。
2. 真机 2560×1600 与 1366×768 各看一次：无溢出、无固定像素错位、Agent 状态可扫读。
3. 代码审查：`grep` 界面源码中不得出现硬编码色值或 M13 / CASA-5G / 212 GB 等演示值。
4. Slint 语法闸门：`/tmp/slintcheck` 用 `slint-build 1.18` 编译 `theme.slint` 及三块 UI，零 error。
5. 主题切换：deep-field ↔ tokyo-night 切换后，`signal` 仍为 `#ffa028`、Agent 六态编码不变。

---

## 9. 相关文件

- 令牌唯一来源：`compositor/crates/aos-shell-kit/ui/theme.slint`
- 主题包：`themes/*.toml`（`[dark] / [light] / [terminal]`）
- 视觉基线：`specs/deck-ui-v3/spec.md §2`、`docs/design/aos-deck-v3.html`
- IPC 契约：`compositor/spec.md §28`
- 活样板：`docs/design/aos-design-system.html`
