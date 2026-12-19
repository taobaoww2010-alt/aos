# DeskDive 机制参考笔记（不引入 AOS 依赖）

> 2026-12-19 · 仓库 `github.com/lymvista/DeskDive` v0.4.0（2026-12-19 提交 `feat: DeskDive v0.4.0 (#135)`）
> 性质：**机制参考**，只借鉴设计，不作为 AOS 运行时依赖、不进严格链镜像。

## 1. 它是什么 / 为什么只做参考

DeskDive 是 Rust 写的开源桌面控制工具，定位是 OpenAI Skydive 的跨平台开源替代：让**外部 AI 模型或编码代理**观察屏幕、控制鼠标键盘、使用点击穿透 HUD，通过 MCP / CLI / TUI 接入。许可证 `MIT OR Apache-2.0`，单个 14–18 MB 二进制，支持 Linux X11/Wayland、macOS、Windows。

**与 AOS 的方向相反**：AOS 是「OS 即 Agent」——agent 是 OS 主体，知识/意志账本属于 OS 且跨模型持久；DeskDive 是「给外部 AI 装一具桌面身体」——AI 在 OS 之外，桌面是被操作对象。而且 AOS 本轮铁律是「网络 > 文本界面 > 图形桌面」，DeskDive 是纯 GUI 自动化，不是验收前置。

**不能引入为依赖**：预编译二进制、目标 GLIBC 2.39、依赖宿主图形栈，与「完全开源可控 + 自主完整编译发布」地基冲突。以下仅列可借鉴的机制。

## 2. 值得借鉴的机制（按 AOS 价值排序）

### 2.1 安全门控（高价值 → agent 交互层 / 授权边界）

| 机制 | DeskDive 做法 | 对 AOS 的启发 |
|---|---|---|
| 物理接管即停 | 用户物理移动鼠标过 deadband 或按键 → 立即暂停自动化并释放按住的输入 | AOS agent 执行系统变更（WillPatch / 启动进程）时，物理输入应可立即抢占，防止 agent 失控 |
| 即时停止 | 双击 Escape 或点 HUD Stop → 立刻结束会话 | 需要一个 OS 级「紧急停止 agent 动作」原语，先于任何 GUI |
| 本地确认门 | 危险动作暂停，等本地桌面 overlay 上点 `Confirm`；MCP 调用方和合成事件**不能**批准或绕过 | 对应 AOS 「危险操作需本地确认」：确认凭证必须来自 OS 本地主体，不能由网络/API 侧伪造 |
| HUD 排除 | 截图帧中剔除自己的悬浮 HUD | AOS 若做屏幕观察能力，自绘 UI 不应污染观察数据 |
| Fail-closed 确认 | Wayland 下物理输入来源不可验证时，确认卡片返回 `Unavailable`，不给通过 | 与 AOS 「fail-closed」纪律一致，可复用判据 |

### 2.2 桌面后端抽象（中价值 → 器官层 / 多终端）

- 四平台上统一后端：`X11` / `Wayland` / `macOS` / `Windows`。
- AOS 铁律是「同一主体，不同身体」：x86/ARM 跑 Linux 全量，ESP32 跑最小身体。DeskDive 的「统一能力接口 + 平台后端」分层方式，可作为 AOS agent 交互层跨终端抽象的参考形态（**不是**照搬其代码）。

### 2.3 MCP / CLI 工具契约（低价值 → 接口设计参考）

- 6 个 MCP 工具：`desktop_observe`、`desktop_act`、`overlay_annotate`、`session_status`、`session_resume`、`session_stop`。
- 18 个 CLI 命令支持 `--json`，便于机器消费。
- 对 AOS 的价值：若未来给 agent 加「身体能力」接口，可参考其「观察 / 动作 / 覆盖层 / 会话生命周期」的最小动词集；AOS 的动词集应落在 IPC 协议（`aos-ipc`）内，而不是外挂 MCP。

## 3. 明确不借鉴的部分

- 5 角色推理路由（Speech / Brain / Decide / Motor / Verify）：AOS 的 LLM 只是逻辑单元，知识/意志归 OS，不需要把模型切成多角色流水线。
- 远程 API / 语音实时流：与 AOS 离线优先、关模型身份仍在的判据相悖。
- 预编译二进制分发、GLIBC 2.39 目标、Homebrew / Authenticode 签名流程：与严格链地基冲突。

## 4. 一手资料

- 仓库 README v0.4.0（2026-12-19 抓取），含 DeskDive vs OpenAI Skydive 对照表、四平台延迟实测、数据边界表。
- 能力边界：DeskDive 为有授权的本机桌面自动化工具；AOS 项目只做机制研究，不引入、不打包、不在镜像内运行。

## 5. 结论

**记参考，不动主线。** 高价值项是安全门控（物理接管即停 / 本地确认门 / fail-closed 判据），建议在未来做 AOS agent 授权边界时对照；当前 B 线 L3 四门镜像内复跑不受此笔记影响，继续按原计划推进。
