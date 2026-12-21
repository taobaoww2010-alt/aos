# AOS 账本跨 QEMU 真冷启持久门 — RESULTS

日期：2026-12-21
状态：**PASS（6/6 断言）** — `AOS_LEDGER_PERSIST_COLDBOOT`
判定：`PERSIST_QEMU_OK`

## 1. 这一门验证什么（与既有门的区别）

AOS 核心命题：**知识/身份/意志账本属于 OS，跨模型、跨重启持久**（对照
长篇小说智能体参考的"模型可换、状态不换"）。此前证据的边界：

| 既有门 | 验证级别 | 边界 |
|---|---|---|
| `conformance.py` 的 `restart` 向量（`proto_v1.txt`） | **进程重启**：daemon.stop()/start()，同一 state-dir | 不是机器重启，不碰 systemd/磁盘/关机事务 |
| L3 四门 phase1/2/3（QEMU + 真机照片） | 同一启动内跨 chat 重启 / 换模型 | state 在 `/run/aos-l3/*`（tmpfs），重启即丢，是**故意的验证设计** |
| **本门（ledger-persist-coldboot）** | **QEMU 真冷启 ×2**：完整开机→登录→写账本→systemd 正常关机→再开机→读回 | 首次覆盖"账本跨机器重启持久" |

这是 AOS 核心命题里"跨重启持久"第一次在冷启级别被实测。

## 2. 做法（严格链纪律）

- **扩展 aos-tools**（`build/agent-core/aos-tools.c`）：在既有 `cmd_ping` 的
  Unix socket 协议基础上新增 `willget` / `willpatch` 两命令，复用同一协议
  帧（tab 分隔、换行结尾）。cross2 GCC 15.2.0 严格链编译，`.comment`=15.2.0，
  SHA `5ec3a91689…`（证据 `aos-tools-extended` + `nm-tools.txt`）。
- **本地 IPC 快验**：起 aos-core daemon → willget(gen0/default) → willpatch
  → willget(gen1/Tokyo Night) → ledger-verify PASS（证据 `tools-build.SHA256SUMS`）。
- **镜像准备**（`persist-prep-image.sh`）：复制 P7 登录镜像 `strict-agent.raw`
  （原始只读，不动）→ losetup 挂载 ext4 → 注入扩展 aos-tools → 清空
  `/var/lib/aos` 账本 → 卸载。prep 后镜像 SHA `df687c2d0c…`（`prep-image.sha256`）。
  `aos-core.service` 本就用 `StateDirectory=aos` → `/var/lib/aos`（持久目录，
  非 tmpfs），`User=aostest`。
- **两轮真冷启**（`persist-run-qemu.py`，pexpect 驱动）：
  - 轮1：QEMU 冷启 → root 登录（无密码）→ willget(gen0/default) → willpatch
    写 `theme.package=Tokyo Night` → willget(gen1/Tokyo Night) → ledger-verify
    PASS → `systemctl poweroff --no-block`，完整 systemd 关机事务，QEMU rc=0。
  - 轮2：**同一 raw 镜像文件**（非 snapshot/overlay）再冷启 → root 登录 →
    willget → 读到 **gen1/Tokyo Night**（非 gen0/default）→ ledger-verify PASS →
    正常关机 rc=0。
  - 不用 QMP system_powerdown/quit 绕开关机事务（沿用 T4 门纪律）。

## 3. 断言结果（6/6 PASS）

| 断言 | 结果 |
|---|---|
| 轮1 willpatch 成功（WillApplied ok=1） | PASS |
| 轮1 willget 读到写入值（gen1/Tokyo Night） | PASS |
| 轮1 ledger-verify PASS | PASS |
| 轮2 willget 读到持久值（gen1/Tokyo Night） | PASS |
| 轮2 非 gen0 初始值（未丢失） | PASS |
| 轮2 ledger-verify PASS | PASS |

## 4. 物理层铁证（磁盘真被写了）

- prep 后镜像 SHA：`df687c2d0cac94d4c2ceb6edc0823ec77902f85eb013a94c21c5cbc1a01e73f8`
- 两轮关机后镜像 SHA：`3f9b5656e7969d6ec4adaabb2cfac2f37450a8202caaf8e5c22cbcbf31f7d557`
- 镜像字节发生变化 → 账本确实落到了持久磁盘，而非 tmpfs/内存。
  若账本在 `/run`，两轮关机后镜像 SHA 不会变。

## 5. 诚实边界（不得写成 PASS 的部分）

- 这是 **QEMU 级**冷启持久，非真机：真机严格链 rootfs 跑的是 L3 验证专用
  unit（state 在 `/run` tmpfs），产品级持久账本形态尚未在真机严格链上部署。
- 只验证了意志账本（`will.jsonl` / `state.toml` / generation）跨冷启持久；
  知识层 `mind/current.json` 的跨冷启持久由同一 `knowledge_state_dir()`
  口径覆盖，但本门未单独断言其内容。
- 换模型身份不变（G-L3-2 强门）此前已在 QEMU + 真机照片验证；本门聚焦
  "跨重启持久"补环，未重复跑换模型流程。
- 真机写盘/改启动顺序/重启仍是用户授权门，本门全程 QEMU，零真机风险。

## 6. 证据清单

- `RESULT.txt` — 门判定（VERDICT=PASS）
- `round1.serial.log` — 轮1 串口全文（写账本 + 关机事务）
- `round2.serial.log` — 轮2 串口全文（读回持久值 + 关机事务）
- `aos-tools-extended` — 严格链扩展版 aos-tools 二进制（SHA `5ec3a91689…`）
- `nm-tools.txt` — aos-tools.o 未定义符号
- `prep-image.sha256` — prep 后镜像 SHA
- `tools-build.SHA256SUMS` — 扩展工具本地 IPC 快验证据清单
- `EVIDENCE.SHA256SUMS` — 本目录自校验
