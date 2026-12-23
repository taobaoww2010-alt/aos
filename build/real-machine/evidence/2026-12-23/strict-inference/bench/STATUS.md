# 严格链推理基准与资源占用（P2-02 / P1-04，2026-12-23）

**PASS**：真机严格链（`aos-strict/SmolLM2-360M-Instruct-Q3_K_M`，360M Q3_K_M）经 SSH 隧道
（`127.0.0.1:14096 -> 真机 127.0.0.1:4096`）实测基准，全部题答正确。
脚本：`build/real-machine/bench-strict-inference.py`（Python stdlib + curl）。

## 延迟 / 吞吐（`bench.txt` / `bench.json`，1 轮 3 题）

| 题 | accept | busy | 生成完成(reply) | 单轮总时延(idle) | 回复字符 | 字符/秒 | 引擎 tokens in/out | 正确 |
|---|---|---|---|---|---|---|---|---|
| `74 + 30 = ?` | 24ms | 38ms | 388ms | **389ms** | 13 | 33.6 | 54/13 | ✅ 104 |
| `55 + 72 = ?` | 24ms | 24ms | 432ms | **432ms** | 13 | 30.1 | 54/13 | ✅ 127 |
| Python `add(a,b)` 代码 | 18ms | 19ms | 499ms | **500ms** | 31 | 62.1 | 65/31 | ✅ 代码正确 |

- 中位单轮总时延 **432ms**，最大 **500ms**；对比架构 Q3 预算（单轮 ≤30s、目标 ≤15s、首字 ≤5s）大幅达标。
- 说明：当前严格引擎为「整段生成后一次性发 finalized `message.part.updated`」，无逐 token delta；
  因此首字时延 ≈ 生成完成时延（~0.4s）；`tokens.output` 与回复字符数一致（引擎按字符计数）。

## 资源占用（`resource.txt`）

- `aos-strict-inference`：主 PID 5571，`VmRSS=498,616 kB`（约 487MiB，含 224MiB 模型映射 + 上下文），
  `VmHWM` 同；12 线程；`NRestarts=0`；累计 `CPUUsageNSec≈18.1s`。
- 进程 PID 稳定、服务 active；模型与二进制 SHA 与 manifest 一致（`39683fe5…cf63` / `996f8124…b346`）。
- p7：`796.9MiB used / 973.4MiB`（清理构建残留后），root 可用约 `105.6MiB`。
