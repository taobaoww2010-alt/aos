# v7「智能体真融合」QEMU 门禁证据（2027-01-02）

## PROVENANCE

- 基线 HEAD：`c3cab98`（本目录与本轮源码/脚本改动同一提交入库；`git show --stat HEAD` 应含本目录）
- 执行机：构建机 `ubuntu@192.168.31.164:2222`（QEMU 7.2 TCG，`-cpu max,-adx`）
- 门禁脚本：`build/real-machine/verify-strict-inference-qemu.sh`（本轮更新 pin 后）
- 命令：
  `cd /home/ubuntu/aos-p8 && AOS_ROOTFS=/tmp/aos-realmachine-l3-rootfs bash build/real-machine/verify-strict-inference-qemu.sh > /tmp/v7d-qemu.log 2>&1`
- 退出码：`rc=0`；末行：`STRICT_INF_QEMU_RESULT: OK serial=/tmp/aos-strict-inference-qemu/serial.log`
- 原始日志：同目录 `qemu-v7d.log`（39,298 B）

## 被验产物（rootfs / tar pins）

| 项 | 值 |
|---|---|
| rootfs tar | `/tmp/aos-rootfs-tui-infer-pkgG5.tar` |
| tar 字节 | 101,171,200 |
| tar 成员 | 1297 |
| tar sha256 | `7dc87cbf2bb270e11dc1c2b06dca6fc6ea93f46fb6b3adcc311ccb24e17b4c7d` |
| `usr/bin/aos-comp-headless` | `a42192e6953bb3ef3b20d4f3c3f15bf1e66d4ff02919ddcc919f158ca5aa620d`（3,960,264 B） |
| `usr/bin/aos-agent-chat` | `830607154f8632a59d2935abc4fff93e9186be02755103aec79cec70398e2735`（5,098,696 B） |
| `usr/bin/aos-desktop` | `d35b43763d30be2174411039a48e05c2b2afbcfbef98b066bdd3f6c92d487b5a`（5,987,320 B） |
| `usr/bin/aos-strict-inference` | `e29d7edd5fd2d4b80fd044e49f9f61e4f9925cb96a701d447cff50513154ca30`（8,741,360 B） |
| `usr/lib/systemd/system/aos-agent-runtime.service` | `2968709b604faa8a4ea42bffd45c9ca1e7e6bced21258150bf71bb89ac000034` |
| `etc/aos/opencode-engine.json` | `2b941ef7d8e02c6f2c9ef0e1283b9423fa0c7ab40e459ffc99f2964c29f00568` |
| `etc/aos/inference/model-manifest.json` | `e274483836572d58223b201125464e31acfd933fa2e406a49fb8b8be0fd50f66` |
| 模型 `Qwen3-0.6B-Q3_K_M.gguf` | 347,127,488 B / `30bb9f9222cf58c076277879881a24e7127a10be32076d76d8c70f8defc01f5d` |
| 双清单 | TUI 46 行 + 严格链 4 行；rootfs 内 `sha256sum -c` 全 OK |

## 抽取自串口日志的关键断言（见 `qemu-v7d.log`）

- `H2_TAR_BYTES=101171200`
- `H2_TAR_SHA=7dc87cbf2bb270e11dc1c2b06dca6fc6ea93f46fb6b3adcc311ccb24e17b4c7d`
- `QEMU_H2_PKG_TAR_OK=1`
- `QEMU_INF_STATE=active`
- `MODEL=aos-strict/Qwen3-0.6B-Q3_K_M`
- `QEMU_G5H_UNIT_SHA=2968709b604faa8a4ea42bffd45c9ca1e7e6bced21258150bf71bb89ac000034`
- `QEMU_G5H_UNIT_MONITOR=1`（ExecStart 含 `while kill -0` 监控）
- `QEMU_G5H_UNIT_WAIT=0`（ExecStart 不含 `wait $CPID $APID`）
- `H2_CERTS_FILES=15` / `H2_NETWORK_PATHS_LINES=46` / `H2_NETWORK_MANIFEST_LINES=46` / `H2_STRICT_MANIFEST_LINES=4`
- `STRICT_INF_QEMU_RESULT: OK`

## 边界（未由本门禁覆盖）

- QEMU 内不跑真实 LLM 推理（脚本 line 354/383 旧注释仍在：agent-chat 的 SSE 引擎路径不在本门禁断言内，历史原因）；
  LLM 链路、DirectSkill/DirectAnswer 的实机行为由 `../real-machine-v7-fusion/RESULTS.md` 在真机上实测。
- 同一根因在本轮修复过程中共重跑三次门禁（tar 链 `f0e0afa1…` → `a417c880…` → `7dc87cbf…`，前两次为加入
  「内存字段去前缀」「内置主题能力直达」后重打 tar 的中间版本，最终以本目录 `7dc87cbf…` 为准）。
