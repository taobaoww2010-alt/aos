# 包 G · 严格链图形桌面（aos-desktop）— 规格与验收（2026-12-24）

> 目标：把严格链 AOS 的 tty1 从「ASCII 文本界面（aos-tui，fbcon）」升级为**图形桌面**：
> 纯软件渲染直写 `/dev/fb0`（efifb）+ `/dev/input/event*`（evdev）键盘，**不引入** Wayland/X11/Slint 运行时、
> 不新增 rootfs 系统库、不新增字体文件依赖；数据全部来自严格链既有账本与 IPC（`aos-ipc`）。
> 视觉语言沿用 `docs/design/AOS-DESIGN-SYSTEM.md`（DECK 深空底 + 琥珀信号色 + 方角/角标/1px 线）。

## 1. 运行环境事实（已核实，2026-12-24）

- 严格链 fbcon 内核（`evidence/2026-12-21/fbcon-kernel/config-6.18.67-fbcon`）：`CONFIG_FB=y`、`CONFIG_FB_EFI=y`、
  `CONFIG_FRAMEBUFFER_CONSOLE=y`、`CONFIG_VT=y`、`CONFIG_INPUT_EVDEV=y`、`CONFIG_INPUT_KEYBOARD=y`；
  `CONFIG_DRM_I915=m`（未加载，不走 DRM/KMS 用户态）。
- 真机与 QEMU 均经 UEFI GOP → efifb 提供 `/dev/fb0`（TUI 已在该 framebuffer console 上显示）。
- 严格链静态 Rust 工具链：构建机 `/home/ubuntu/aos-l3-probe/shim/rustc`（`-C target-feature=+crt-static`，
  static-pie），`aos-ipc` 同源复用；`libc` crate 已在构建机 cargo 缓存（`libc-0.2.191`），离线可用。
- 构建机字体：`/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf`（Bitstream Vera / DejaVu 自由许可）；
  无 CJK 字体（本轮界面文案与回执显示沿用 TUI 的 ASCII 口径，中文回执按 `ascii_reply` 折叠为 `.`，诚实边界）。

## 2. 交付物

| # | 路径 | 说明 |
|---|---|---|
| 1 | `compositor/crates/aos-desktop/` | 新 crate：`Cargo.toml`、`src/{main,fb,input,font,canvas,theme,state,views,atlas}.rs`、`assets/atlas.bin`（生成物，随仓库提交）、单测 |
| 2 | `build/real-machine/gen-desktop-font-atlas.py` | 字形图集生成器（构建机运行，Pillow + DejaVuSansMono → `assets/atlas.bin`，可重放） |
| 3 | `build/real-machine/build-desktop.sh` | 构建机静态编译脚本（同 `build-tui.sh` 模式：拷贝 crate → ws → `rustc-desktop` shim → 校验 static-pie / 无动态依赖 / 打印 sha256 与字节数） |
| 4 | `build/real-machine/inject-tui-network.sh` | 注入 `usr/bin/aos-desktop` + `usr/lib/systemd/system/aos-desktop@.service`；清单 38→**40 项**（`EXPECTED_PATHS=40`）；enable `aos-desktop@tty1`，保留 `aos-tui@.service` 作回退（不 enable）；getty override 增 `Conflicts=aos-desktop@tty1.service` |
| 5 | `build/real-machine/verify-strict-inference-qemu.sh` | 门禁：VGA 显示 + QEMU monitor socket；`QEMU_G_*` 断言（见 §7） |
| 6 | `build/real-machine/flash-tui-rootfs-to-realmachine.sh` | 新 `TAR_SHA` + `aos-desktop` 可执行门卫（真机重刷仍需旧栈 0004 授权，本轮 BLOCKED 时如实标注） |
| 7 | `build/real-machine/evidence/2026-12-24/desktop/` | `packageG-{c-tests,build,tar,qemu-RESULTS,qemu-serial-excerpt}.txt` + `EVIDENCE.SHA256SUMS` |
| 8 | 文档 | `PROGRESS-REPORT.md` §4.11、`deliverables/software-company/aos-proactive-goal-2026-12-23.md` §4.12、`CHANGELOG.md`、`README.md` |

## 3. 二进制契约（aos-desktop）

- 产物：`/usr/bin/aos-desktop`，static-pie，`ldd` = not a dynamic executable，无 `libstdc++/libgcc_s`。
- 运行模式：
  - `aos-desktop`：fbdev + tty1（`KD_GRAPHICS`）+ evdev 键盘，事件循环 30fps 上限（仅状态变化/输入/1s tick 才重绘）。
  - `aos-desktop --dump <out.ppm> [--size WxH]`：无头渲染一帧（读当前状态文件）写 P6 PPM 后退出 0（`--size` 默认 `2560x1600`）；
    用于本机单测/截图与门禁。
- 环境变量（全部有默认值，便于单测/门禁隔离）：
  - `AOS_DESKTOP_FB`=`/dev/fb0`、`AOS_DESKTOP_TTY`=`/dev/tty1`、`AOS_DESKTOP_INPUT`（空=自动扫描 `/dev/input/event*` 中具备 `EV_KEY` 且含 KEY_A/KEY_ENTER 者）
  - `AOS_GOALD_STATE_DIR`=`/var/lib/aos/goal`、`AOS_STATE_DIR`=`/var/lib/aos`
  - `AOS_CAPS_BIN`=`/usr/bin/aos-caps`、`AOS_DISTILL_BIN`=`/usr/bin/aos-distill`
  - `AOS_DESKTOP_STATUS`=`/run/aos/desktop-status.txt`、`AOS_DESKTOP_SNAPSHOT`=`/run/aos/desktop-snap.ppm`
  - `XDG_RUNTIME_DIR`（IPC socket，默认 `/run/aos`）
- **状态文件**（每次状态变化/至少每 1s 原子重写，单行）：
  ```
  DESKTOP_STATUS view=<chat|alerts|goals|caps|mind|system> msgs=<n> input_len=<n> model=<provider>/<model|none> state=<idle|thinking|ready|offline> w=<W> h=<H> nonblack_pct=<0..100> amber_px=<n> snap=<0|1> t=<epoch>
  ```
  `msgs` 每收到一条 `AgentReply` 自增；`state`：无 IPC=`offline`，有 IPC 且无模型身份=`idle`，已发送待回=`thinking`，收到模型/回执后=`ready`；
  `nonblack_pct`/`amber_px` 基于最近一帧像素统计（amber = 与 `#ffa028` 每通道差 ≤ 24 的像素数）。
- **快照**：`SIGUSR1` → 将最近一帧写 P6 PPM 到 `AOS_DESKTOP_SNAPSHOT`（先写 `.tmp` 再 rename），状态文件 `snap=1`。
- **TTY 收尾**：退出/收到 SIGTERM 时恢复 `KD_TEXT`、释放 `EVIOCGRAB`；panic hook 也尽力恢复。

## 4. 输入与键位

- evdev 键盘：`EVIOCGRAB` 独占；US 键位（含 Shift 大小写与 `:`/`/`/`-`/`_` 等符号，够 `:caps`、`goal-x` 输入）；忽略按键释放与自动重复外事件。
- 键位：可打印字符入输入行；`Backspace` 删尾；`Enter` 提交；`Esc` 清空输入行（`help` 浮层打开时先关浮层）；
  `F1..F6` 切视图；`PgUp/PgDn` 滚动当前视图；`Up/Down` 输入历史；`F10` 退出（systemd 会重启，等同 `:quit`）。
- 输入行提交：本地命令 `:help` `:alerts`/`:notify` `:goals` `:caps` `:mind` `:system` `:quit`/`:q` 直接切换/退出（不调 IPC）；
  其余文本经 `aos-ipc` 发 `Request::AgentPrompt`（`Subscribe{name:"aos-desktop"}`），回执 `AgentReply` 进聊天记录。
- 布局比例：以设计稿 `2560×1600` 为基准，`k = h / 1600`，全部尺寸 `round(px * k)`；最小支持 `1024×768`（`k≈0.48`，字级降一档）。

## 5. 界面（真实数据优先，拿不到即 `N/A`/`:: none`）

令牌只用 §设计系统默认深空色板：`bg #05080b / panel #0a1015 / panel-raised #101a21 / fg #d7e3e9 / muted #6b808d /
faint #182229 / border #202e36 / accent(signal) #ffa028 / accent-strong #ffc07a / accent-dim #4a3316 / grid #0f171d /
danger #ff4d3d / success #3fd2c7 / warning #ffb648 / ghost #3d4f5a / line-hot #6b4a1f`。方角、1px 线、`CornerBrackets` 选中角标。

- **顶栏**（h≈64k）：左 `AOS // DESKTOP`（amber）+ hostname + uptime；中：`F1 AGENT | F2 ALERTS | F3 GOALS | F4 CAPS | F5 MIND | F6 SYSTEM`（活动项 amber 下划线）；右：模型徽标 `provider/model [state]` + `HH:MM:SS`。
- **主区**（左 ~72% 宽）按视图：
  - `chat`：对话流（`YOU >` / `AOS >`，按宽度折行，带时间），底部输入行 `aos>` + 光标 + 提示 `ENTER send · F1-F6 views · F10 quit`；新回执自动滚到底。
  - `alerts`：`notify.jsonl` 倒序（时间、`id`、`sensor=value op threshold`、`action`、`message`）。
  - `goals`：`rules.jsonl` 解析（id、sensor/op/threshold、cooldown、notify channel、action）。
  - `caps`：`leases.jsonl`/`grants.jsonl`（rule、cap、actor、ts）+ 清单条数。
  - `mind`：`mind/experiences.jsonl` 计数 + `skills-drafts/*/SKILL.md`（name、status、gate、success/failure）。
  - `system`：服务状态（`aos-core` `aos-agent-runtime` `aos-inference` `aos-goald` `aos-notify-d` `aos-body` `aos-desktop@tty1` `dropbear`，每 5s 刷新）、`/var/lib/aos` 磁盘余量（`statvfs`）、模型身份。
- **右坞**（~28% 宽）卡片：`AGENT STATE`（状态词+色：idle=muted / thinking=amber / ready=cyan / offline=danger）、`NOTIFICATIONS`（最近 5 条）、`GOALS`（总数 + 最近 3 条）、`LEASES`（总数 + 最近 2 条）、`KEYS`（键位提示）。
- `:help` 浮层：命令与键位说明。

## 6. 数据格式

- `notify.jsonl`：`{"id","sensor","op","value","threshold","action","message","ts",...}`（同 TUI `json_field_*` 口径，容忍缺失字段）。
- `rules.jsonl`：以 `build/agent-core/aos-goald.c` 实际写出字段为准（含包 E 的 `notify_channel`）。
- `leases.jsonl` / `grants.jsonl`：以 `build/agent-core/aos-caps.c` 实际写出字段为准。
- `mind/experiences.jsonl`、`skills-drafts/<name>/SKILL.md`（`name: / status: / gate: / success: / failure:` 行）。

## 7. 验收（门禁）

### 7.1 本机/构建机单测
- `cargo test -p aos-desktop`（构建机 ws 或本机可跑部分）：canvas 基元、文本宽度/折行、键位映射（US + Shift + F 键）、
  状态文件格式化、JSON 字段解析、`--dump` 尺寸（2560×1600 与 1024×768 各一帧，非黑像素比例 > 1%、amber_px > 0）、
  2560×1600 与 1366×768 布局无越界（渲染不 panic）。
- `build-desktop.sh` 静态编译通过并打印 sha256/字节数。

### 7.2 QEMU 7.2 门禁（`verify-strict-inference-qemu.sh`）
- 启动参数：`-display none -vga std -monitor unix:$RUN/mon.sock,server=on,wait=off`（保留 `-serial file:`、`-nic none`、`-cpu max`、OVMF）。
- guest 检查脚本（写入 QROOT）在原有检查之后追加 G 段：
  1. 等 `aos-desktop@tty1.service` active（≤60s），打印 `QEMU_G_SERVICE=<state>`；
  2. 读 `/run/aos/desktop-status.txt`：`QEMU_G_STATUS=<行>`、`QEMU_G_VIEW=chat`、`QEMU_G_NONBLACK=<pct>`、`QEMU_G_AMBER=<n>`、`QEMU_G_GEOM=<W>x<H>`；
  3. `kill -USR1 $(pidof aos-desktop)` → 等 `/run/aos/desktop-snap.ppm` 出现 → `QEMU_G_SNAP=1`、`QEMU_G_SNAP_BYTES=<n>`；
  4. 打印 `QEMU_G_READY`（host 驱动据此开始发键）；
  5. 等 host 发完键：轮询状态文件 `view=caps` → `QEMU_G_VIEW_CAPS=1`；`kill -USR1` 再拍一张 `QEMU_G_SNAP2=1`；
  6. 再发 `hello` + Enter（host 发键），等 `msgs>=1` 或 90s 超时：`QEMU_G_MSGS=<n>`、`QEMU_G_STATE=<state>`。
- host 驱动：串口出现 `QEMU_G_READY` 后经 monitor socket 发 `screendump $RUN/desktop-0.ppm`；再 `sendkey` 键入 `:caps` + `ret`（`shift+semicolon` `c` `a` `p` `s` `ret`）；等 `QEMU_G_SNAP2=1` 后 `screendump $RUN/desktop-1.ppm`；再 `sendkey` 键入 `hello` + `ret`；等 `QEMU_G_CHECK_DONE`。
- 断言（全部通过才 `STRICT_INF_QEMU_RESULT: OK`）：
  `QEMU_G_SERVICE=active`、`QEMU_G_VIEW=chat`、`QEMU_G_NONBLACK` ≥ 1、`QEMU_G_AMBER` ≥ 1、`QEMU_G_SNAP=1`、`QEMU_G_SNAP_BYTES` > 100000、`QEMU_G_VIEW_CAPS=1`、`QEMU_G_SNAP2=1`、`QEMU_G_MSGS` ≥ 1（或如实标注 degraded）、`QEMU_G_CHECK_DONE`；
  host 侧 PPM 校验：`desktop-0.ppm`/`desktop-1.ppm` 为 P6、宽高与 `QEMU_G_GEOM` 一致、非黑比例 ≥ 1%、含 amber 像素、两图字节差 > 0（视图切换真实重绘）。

### 7.3 真机
- 重刷 tar 仍需旧栈 `BootCurrent=0004`（用户重启回旧栈后由守护自动修属主并触发写盘；本轮若未完成则**如实标注 BLOCKED**）。
- 真机可用后：`aos-desktop@tty1` active、`/run/aos/desktop-status.txt` 正常、`kill -USR1` 取回 PPM 截图落证据。

## 8. 诚实边界（不得写成 PASS）

- ASCII-only 文案（无 CJK 字形；中文回执按 `ascii_reply` 折叠）；无鼠标/触控板指针（键盘驱动）；单显示器；
  静态单帧重绘（无动画/合成器/多窗口）；`fbcon` 与桌面通过 `KD_GRAPHICS` 互斥；未做长稳；
  efifb 仅 32bpp 直写（其它 bpp fail-closed 报错退出并在状态文件/日志留痕）；QEMU 的 vga std 分辨率与真机 2560×1600 不同，布局按 `k=h/1600` 自适应双验。
