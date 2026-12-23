# L3 runtime 四门验证结果（2026-12-19，宿主级 harness）

**性质**：B 线 L3 四门（G-L3-1..4）在「headless aos-comp + sysroot-p7 glibc loader + 宿主图形库 + 离线模型」harness 上的运行时验证。
**不是** QEMU/镜像内验收，**不是** P8 验收通过；aos-comp 为动态 ELF（宿主图形库），不能进严格链镜像。

## 结论

| 门 | 内容 | 结果（harness） | 证据 |
|---|---|---|---|
| G-L3-1 | 知识直达（投影 + 查询不经模型） | ✅ | `run-fixed/p2.out` = 当前 theme=dracula（generation 2）; comp.log 投影 gen1 nord / gen2 dracula |
| G-L3-2 | 换 endpoint 知识不变（弱形式） | ✅ | `run-fixed/p5.out`（AOS_OPENCODE_URL=127.0.0.1:2 重启 agent-chat 后）= 当前 theme=nord（generation 3），与 p4 一致 |
| G-L3-3 | 关模型身份在场（offline_reply） | ✅ | `run-fixed/p1.out` AgentReply 含 identity atlas / AOS 系统 agent |
| G-L3-4 | 一句话改系统可回滚 | ✅ | `run-fixed/p3.out` 回滚回执 + 已生效 generation 3；will.jsonl 3 条（含 system rollback）；p4 确认 nord gen3 |

## D-L3-A 回归（A/B）

- 修复前 aos-comp（e5f05e4 源码 ipc_bridge.rs sha256 `e05368380ad8ff9a7f68aa78b2a4b8c14f3d852867748ae942cbaba0d5ef32b8`）：同一探针 0 事件（AgentPrompt 被 `poll_headless` 的 `_ => {}` 丢弃）。
- 修复后 aos-comp（aa9b6d9，sha256 `67ec616c3909e6fb7c7c6aca82d458eac5de9d0ab86e36184223a7664e4fd399`）：AgentReply/AgentStatus/CopilotState 均到。
- A/B: PASS (修复前 sha256=53dedff54d0caae5d5e103243c834650e6512f6cfe0cfb6f75870521f88a408c 事件=0；修复后 sha256=67ec616c3909e6fb7c7c6aca82d458eac5de9d0ab86e36184223a7664e4fd399 事件>0)

## 边界与降级（必须连同结论阅读）

- harness 栈：aos-comp（宿主 cargo 1.91.0 编、动态、依赖宿主 libgbm/libseat/libinput/libxkbcommon/libwayland-server）+ aos-agent-chat（static-pie）。sysroot-p7 只提供 loader 与 libgcc_s；sysroot3/p7 无上述图形库，故 **不** 在 QEMU/镜像内。
- 模型恒离线（127.0.0.1:1 / :2）；G-L3-2 为「换 endpoint 同一 state 目录 mind 不变」的弱形式，不涉及真实模型权重。
- 复跑：构建机执行 `build/p8-formal/evidence/2026-12-19/l3-runtime-verify/l3-runtime-verify.sh --skip-build`（详见 PROVENANCE.txt）。

## 原始日志

- `logs/run-fixed/comp.log`、`chat.log`、`chat2.log`、`p1.out`..`p5.out`、`state/aos/mind/current.json`、`will/will.jsonl`
- A/B：`logs/run-fixed/ab/`（修复前 0 事件）
