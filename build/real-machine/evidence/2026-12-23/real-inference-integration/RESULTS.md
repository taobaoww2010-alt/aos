# 真实推理后端接入 · 真机端到端集成证据（2026-12-23）

## 目标

把 `aos-agent-chat` 从离线 mock（`AOS_OPENCODE_URL=http://127.0.0.1:1`）切到真实 LLM 推理后端，
通过真机严格链 SSH 自主完成端到端验证，不留「只查监听 / 只查 banner」式假阳性。

## 链路

```
真机 aos-tui (stdin)
  -> IPC Request::AgentPrompt -> aos-comp-headless 广播
  -> aos-agent-chat::engine (SSE GET /event, POST /session, POST /session/{id}/prompt_async)
  -> systemd drop-in AOS_OPENCODE_URL=http://192.0.2.160:4096
  -> build/real-machine/aos-opencode-bridge.py (OpenCode 协议桥接，Python 3 stdlib)
  -> 宿主 ollama http://127.0.0.1:11434/v1/chat/completions (deepseek-coder:6.7b)
  -> SSE message.part.updated -> bridge.rs::part 三条件 -> Event::AgentReply -> TUI 显示
  -> learn::remember 沉淀知识库（回答 >= 24 字符时）
```

## 集成中定位并修复的四个真实缺陷

1. **桥接 GET /session 序列化崩溃（500）**
   `prompt_async` 把 `threading.Event` 塞进 `SESSIONS[sid]["abort"]`，
   真机 `aos-agent-chat` 启动恢复会话时 `GET /session` / `GET /session/{id}` 触发
   `TypeError: Object of type Event is not JSON serializable`，陷入 SSE 重连退避循环。
   修复：`ABORT_EVENTS` 独立字典 + `_json(..., default=str)` 兜底。

2. **桥接重启后会话丢失导致真机恢复卡死**
   真机把 session id 持久在 `$XDG_STATE_HOME/aos/agent-session`（`ses_1075f0570ac24907`），
   桥接内存 `SESSIONS` 重启即空，恢复时 404，不再发新 prompt。
   修复：`SESSION_FILE` 会话表原子持久化 + `GET /session/{id}` 缺失 id 按需补建。

3. **知识库相似度命中回放，绕过 LLM（历史上造成 `.Hello from the local SSE test bridge...` 假象）**
   模块 B 自测用默认 PROMPT `"用一句话介绍你自己"` 命中临时 SSE 桥接，AOS 把结果沉淀进
   `/var/lib/aos/agent/aos/agents/atlas/knowledge.jsonl`（见 `knowledge-pollution.jsonl`）。
   `controller::classify` 按相似度检索，同一/相似 prompt 再次输入直接 `KnownAnswer` 回放，不走 LLM。
   修复：verify 临时隔离知识库（备份 → 清空 → trap 退出恢复）+ 随机化算术操作数与唯一 nonce，
   不污染产品状态，且每轮必走真实 LLM。

4. **verify 自身假阳性 / 变量展开 bug**
   - 原断言把 `[BUSY] .` 动画误当回复正文；改为跳过 busy/点号行，
     并以「知识库沉淀原文（长答）或 TUI 回执（短答）」作为真实推理证据。
   - `learn::MIN_ANSWER = 24`，纯数字短答按设计不沉淀，需允许以 TUI 回执为准。
   - 全角右括号紧接 `$nonce` 被 bash 当作变量名字符（`nonce）：unbound variable`），改 `${nonce}`。

## 最终证据

- `VERIFY-PASS-1.raw`：prompt `请计算 74+30`，TUI 返回 `.104.Python. ... . 104.`，
  知识库沉淀原文「这个问题的结果是104。如果你需要在编程环境中实现它，可以参考以下的Python代码…」，
  `:model` = `ollama/deepseek-coder:6.7b [ready]`，账本 `LEDGER_VERIFY_PASS entries=2`，
  `NET_PROBE_OK`，六核心 service 全 active。
- `VERIFY-PASS-2.raw`：prompt `请计算 55+72`，TUI 返回 `55 + 72 = 127`（短答不沉淀），
  其余全链断言同样通过。
- `BRIDGE-CONTRACT.raw`：协议一致性测试 17/17 PASS，含 3 项新增回归
  （prompt_async 后 GET /session 与 /session/{id} 可序列化、未知 id 按需补建），
  推导出真实 `AgentReply`：「我是由中国的深度求索（DeepSeek）公司开发的编程智能助手…」。
- `knowledge-pollution.jsonl` / `state-before-isolation.txt`：历史自测污染与隔离前状态留证。

## 诚实边界

- 桥接服务与 ollama 后端目前运行在**宿主侧**后台进程（`0.0.0.0:4096` / `127.0.0.1:11434`），
  真机通过 systemd drop-in 指向宿主 IP `192.0.2.160:4096`；尚未纳入严格链自编译/发布形态，
  也未配置为宿主开机自启服务。`start-aos-inference-backend.sh` 提供启停与自检入口。
- drop-in 与 `/etc/aos/opencode-engine.json` 可经 `ACTION=rollback` 一键回到离线 mock，
  不改 BootOrder / 分区表 / ESP / 内核。
