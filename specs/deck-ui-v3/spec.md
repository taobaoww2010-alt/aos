# DECK-02 v3：启动器 / 系统台 / 通讯三块界面补全

## 1. 目标

按 `docs/design/aos-{launcher,control,notify}-v3.html` 把三块仍为旧样式的界面重做成 DECK-02 视觉，
然后才重新打包镜像与安装器。设计稿画布 2560×1600，实现必须按屏幕比例自适应，不写死像素。

已确认的三条决策（用户 2026-11-28）：

| 决策 | 结论 |
|---|---|
| 控制中心结构 | 去掉 7 个页签，改成 v3 右侧纵向长坞（单列滚动），功能分区堆叠 |
| 演示数据 | 只显示真实数据；拿不到的项直接不渲染，不写死 `M13`、`CASA-5G`、`212 GB` 之类假值 |
| 启动器范围 | 「全部 / 工作 / 创作 / 系统 / 最近」做成真实筛选（解析 `.desktop` 的 `Categories` + 记录最近启动） |

## 2. 视觉基线与 Slint 能力边界

设计稿的以下效果在 Slint 1.18 中不可直接实现，统一用既有语言替代，不引入新颜色：

| 设计稿 | 实现 |
|---|---|
| `clip-path` 切角面板 | 方角面板 + `CornerBrackets`（与已完成的 HUD 一致） |
| `conic-gradient` 音量环 | 双层同心描边圆 + 等分刻度块，进度用底部 `Meter` 表达 |
| `::before/::after` 角标 | `CornerBrackets` 组件 |
| `mask-image` 网格渐隐 | `GridBackdrop`（淡线，不做径向遮罩） |
| 背景压暗的假桌面 | 真实桌面透过半透明遮罩（启动器/系统台遮罩 `Theme.bg.with-alpha(0.72~0.86)`） |

颜色只用 `theme.slint` 的令牌：`Theme.bg / panel / panel-raised / fg / muted / faint / border / accent /
accent-strong / accent-dim / ghost / line-hot / success(=cyan) / warning / danger`。
字体：中文 `Theme.ui`，数据/英文 `Theme.mono`。

## 3. 启动器

### 3.1 文件

- `compositor/crates/aos-launcher/ui/launcher.slint`（重写）
- `compositor/crates/aos-launcher/src/desktop.rs`（加 `Categories`）
- `compositor/crates/aos-launcher/src/main.rs`（范围筛选、最近启动、存储用量）
- `compositor/crates/aos-launcher/Cargo.toml`（加 `chrono`、`libc`，均为 workspace 依赖）

### 3.2 Slint 接口

```slint
export struct AppItem { name: string, detail: string, glyph: string, badge: string }
export struct RecentItem { time: string, name: string, detail: string, kind: string }

export component Launcher inherits Window {
    in property <string> query;
    in property <[AppItem]> items;        // 当前页 9 条
    in property <int> selected;           // 页内下标
    in property <int> total;              // 当前范围过滤后总数
    in property <int> scope: 0;           // 0 全部 1 工作 2 创作 3 系统 4 最近
    in property <int> count-all / count-work / count-create / count-system / count-recent;
    in property <[RecentItem]> recents;
    in property <string> storage-used / storage-total;   // "212 GB"
    in property <float> storage-ratio;
    in property <bool> storage-visible;
}
```

### 3.3 布局（比例，全部由 `root.width/height` 推导）

- 遮罩：全屏 `Theme.bg.with-alpha(0.78)`。
- 面板：`w = min(root.width*0.86, 1560px)`，`h = min(root.height*0.84, 980px)`，居中。
- 面板内：标题 72px → 主体（伸展）→ 底栏 52px。
- 主体三列：
  - 左 272px：`范围 / SCOPE` 5 行（序号+中文名+计数，选中行左侧 2px 琥珀竖条 + 琥珀底色渐变），
    底部 `本地存储 / STORAGE`（`storage-visible` 时显示 `Meter` + 已用/总量）。
  - 中：搜索框 64px（`›` + 输入/占位 + `⌘K`、`↵ 执行` 角标），`全部模块 / ALL MODULES` 分节头，
    3×3 磁贴网格（`for row in 3 : HorizontalLayout{ for col in 3 }`，`index = row*3+col`，
    越界槽 `visible: false`）。磁贴：左上六边形底 `glyph`，右上 `badge`，底部中文名 + `detail`；
    选中磁贴：琥珀描边 + `CornerBrackets` + 右下 `↵ 进入`。
  - 右 320px：`最近 / RECENT` 列表（时间 / 名称 / detail / kind），空态显示 `:: 暂无记录`。
- 底栏：`[↑↓] 选择  [⇥] 切换范围  [↵] 启动  [ESC] 关闭`，右侧 `N MODULES · M RECENT`。

### 3.4 Rust

- `desktop.rs`：`AppEntry` 增加 `categories: Vec<String>`，解析 `Categories=` 并按 `;` 切分；
  新增 `pub enum Scope { All, Work, Create, System, Recent }` 与 `pub fn in_scope(&self, scope: Scope) -> bool`，
  归类规则（freedesktop 主分类）：
  - 工作：`Development;Office;Network;` 等
  - 创作：`Graphics;AudioVideo;Audio;Video;Photography;`
  - 系统：`System;Settings;Utility;`
  - 其余归「全部」；「最近」= 最近启动记录中的应用名集合。
- `main.rs`：
  - `MAX_VISIBLE = 9`；新增 `scope: Scope`，`refilter()` 先按 scope 再按 query 过滤；
  - `scope_counts()` 生成 5 个计数（最近按名字交集）；
  - 每个条目生成 `glyph`（按主分类映射：`◇` 智能体/开发、`▤` 文件/办公、`◍` 网络/浏览器、`◈` 媒体、`⌾` 系统设置、`✦` 其它）与 `badge`（主分类英文缩写，如 `DEV`/`NET`/`SYS`，无分类为空）；
  - 最近启动：`~/.cache/aos/launcher-recent.tsv`（`epoch \t name \t detail`，最多 12 条），
    启动成功时插到表头并落盘；启动器打开时读入，`time` 用 `chrono::Local` 格式化为 `%H:%M`；
  - 存储：`libc::statvfs("/")` 算已用/总量，格式化成 `GB`（与 `aos-hud/src/sysinfo.rs::disk_usage` 同源算法）；
  - 按键：`Tab`/`Shift+Tab` 前后切范围，`Left/Right` 同上，`Up/Down` 加减选中，其余不变；
    `render()` 输出 §3.2 全部属性。
- 单测：分类解析、scope 过滤、最近列表去重与截断。

## 4. 系统台（控制中心）

### 4.1 文件

- `compositor/crates/aos-control/ui/control.slint`（重写，**保留全部现有属性与回调名**）
- `compositor/crates/aos-control/src/main.rs`（只删数字键 1–7 切页签的分支，行号约 756–765）

### 4.2 布局

右侧长坞：`w = min(root.width*0.40, 980px)`，`h = root.height - 120px`，右/上/下 60px 边距。
`Flickable` 纵向滚动，分区顺序（缺数据的整块不渲染）：

1. 标题 88px：`⌾` + `系统台 / CONTROL` + 真实 `status` 徽章 + 右侧 `关闭`。
2. `音量 / OUTPUT`（`audio-available`）：左侧 180px 同心圆（双描边 + 24 段刻度 + 中心 `volume%` + `MUTE` 胶囊），
   右侧 `LevelBar`（20 格）+ `-5/+5/静音/麦克风` 按钮。
3. `亮度 / BRIGHTNESS`（`brightness-available`）：百分比 + `LevelBar` + `-5/+5/25/50/100`。
4. `连接 / UPLINK` 磁贴 2×2：无线（ssid/band/ip + 开关/扫描/断开）、以太网、蓝牙（适配器/设备数 + 开关/扫描）、
   Tailscale（状态/ip/peers/exit node + 连接/断开/出口/接收），其后接 `可用网络` 与 `已发现设备` 真实列表（沿用 `WifiRow`/`BtRow`）。
5. `环境 / TELEMETRY`：电池（`battery-present` 时百分比 + 充放电 + 进度条）、电源模式（三档按钮，选中态取 `power-profile`）。
6. `安全 / SECURITY`：SSH 开关、firewalld 状态、免密 sudo 状态（含 `sudo-until`）。
7. `会话 / SESSION` 快捷动作 4 列：锁定 / 注销 / 挂起 / 重启 / 关机（危险项二次确认提示沿用现有文案）。
8. 底栏：`会话` 入口 + `SYSTEM NOMINAL`（改为真实 `status`）+ 关闭。

Wi-Fi 密码输入改为网络分区内联块（不再整屏弹层）；Wi-Fi 分享二维码保持居中弹层（`qr-visible`）但换 v3 面板样式。

### 4.3 行为保持

- `tab` 属性与 `NavItem` 组件删除；`main.rs` 中 `ui.set_tab(...)`（数字键 1–7）删除，其余 IPC/回调/渲染不动。
- 所有现有属性、回调名、`WifiRow`/`BtRow` 结构保持，Rust 侧零改动（除上述删除）。

## 5. 通讯（通知）

设计稿的 COMMS 长坞需要「通知中心」开关（合成器侧新入口 + 历史面板），本次不做，保持右上角卡片栈形态；
只把卡片按 v3 卡片结构重绘：

- `compositor/crates/aos-notifyd/ui/notifyd.slint`（重写 `Card`、`ActionButton`）
- `compositor/crates/aos-notifyd/src/main.rs`（`card_height()` 与新卡片高度公式对齐）

卡片结构（宽 340）：左侧 3px 强调条（普通 `Theme.accent`，`Notice.actions` 为空且 `count > 1` 时 `Theme.warning`）→
首行 `glyph` + `APP` 名 + `×N` + `时间` + 关闭 `×` → 标题（`Theme.fg` 14px 中文）→ 正文（`Theme.muted` 12px 折行）→
动作按钮（v3 按钮：透明底、1px 描边、首个动作为 `accent` 主按钮）。
不做「优先级/路径/在文件夹中显示」等无数据字段。

## 6. 验证

1. 本地 Slint 语法闸门：`/tmp/slintcheck`（`slint-build 1.18`，离线）逐个编译
   `aos-shell-kit/ui/theme.slint`、`aos-launcher/ui/launcher.slint`、`aos-control/ui/control.slint`、
   `aos-notifyd/ui/notifyd.slint`，必须零 error（已证明该 harness 可跑）。
2. 164 恢复后：`./build/sync-to-builder.sh` → 容器内 `cargo build -p aos-launcher -p aos-control -p aos-notifyd`
   → `cargo test -p aos-launcher`（新增分类/范围/最近列表测试）。
3. 视觉验收：装机后真机 `Super` 开启动器、`Super+C` 系统台、触发一条 `notify-send` 看卡片；
   分辨率 2560×1600 与 1366×768 各看一次，确认无溢出、无固定像素错位。
4. 通过后才进入打包：`~/build-inst.sh`、`build/build-writer.sh`、`SKIP_SHELL_BUILD=0 build-image.sh`（需 164 sudo 密码）。

## 7. 范围外

- 通知中心长坞 / 免打扰面板（需要合成器新增入口与历史渲染，另开 spec）。
- 设计稿中的 `DECK-02`、`M13`、`SIGNAL 98`、构建失败条、工作区 01–05 等演示性元素。
- 安装器与合成器行为改动（本轮只动三块 UI 与启动器数据）。
