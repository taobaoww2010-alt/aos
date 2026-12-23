# 严格链推理引擎 · 本地出差离线准备实证（2026-12-23）

## 目的与边界

用户要求在本机（Apple Silicon macOS arm64）提前准备并编译程序以便出差携带。本目录记录**本地 native 诊断产物**的编译、质量门与协议一致性实证。

**诚实边界**：本机产物为 macOS Mach-O 原生二进制，仅用于本地改代码/验协议/跑质量门；**不能替代严格链 Linux ELF 结论**（GCC 15.2.0 + sysroot-p6 仍须在 `aos-builder` 上编译）。

## 版本锚与校验

| 项 | 值 |
|---|---|
| llama.cpp | `b580dc116e822c85138c7dfcfc396ec60645cb23`（MIT） |
| 135M GGUF | `SmolLM2-135M-Instruct-Q8_0.gguf`，144,811,360 B，SHA `5a1395716f7913741cc51d98581b9b1228d80987a9f7d3664106742eb06bba83` |
| 360M GGUF | `SmolLM2-360M-Instruct-Q3_K_M.gguf`，234,686,880 B，SHA `39683fe57014873905cf7fa25a5beecf36d355b900a0270eb049fd560c85cf63` |
| 本地 native 二进制 | `bin/aos-strict-inference`，SHA `9a907f872b0c5054272a7ad4be99b070ecdcf2776add176e8f467af8a198f6a9` |
| 离线清单 | `manifest-local-135m.json`、`manifest-local-360m.json` |

## 实测结果

1. **本地编译**：`build-local.sh` 39s 完成，`--status` 输出 `MODEL_SHA_OK` / `READY=1` / `LISTEN=127.0.0.1:4096` / `CTX=2048` / `THREADS=8`。
2. **配方补丁缺陷修复**：`strict-inference/llama-aos.patch` 新建文件 hunk 声明 `+1,56` 而实际 55 行，导致 `patch: malformed patch`；改为 `+1,55` 后一次性完整应用（顶层 CMakeLists、新目标、vendor/CMakeLists 三个 hunk 全部 OK）。此缺陷在严格链构建机上同样存在，修复直接惠及严格链。
3. **模型质量门**（`--quality-gate`，8 道随机算术 ≥6 正确 + 2 道代码/文本）：
   - 135M：`arith=5/8 text=2/2` → `QUALITY_GATE_FAIL`（见 `quality-gate-135m.log`）
   - 360M：三轮 `6/8`、`7/8`、`6/8`，均 `text=2/2` → 三轮全 `QUALITY_GATE_PASS`（见 `QUALITY-GATE-SUMMARY.txt`）
   - 结论：架构原默认 135M 未达标，应将默认模型切至 360M（官方 GSM8K 5-shot 7.43，Apache-2.0；需清理 p7 旧备份以保证余量）。
4. **OpenCode 协议一致性**（`test-local-protocol.sh` → `test-opencode-bridge.py --config`）：
   - 18/18 PASS，`BRIDGE_CONTRACT_OK`
   - 真实推理回答 `37 + 48 = 85`（正确）
   - `GET /config` 模型身份 `aos-strict/SmolLM2-360M-Instruct-Q3_K_M`
   - 详见 `PROTOCOL-CONTRACT.txt`。

## 未闭环（严格链侧）

- 默认模型切换（135M → 360M）在 `pins.env` / `fetch-strict-model.sh` / T03 注入链上的正式落地；
- `aos-builder` 交叉编译严格链 ELF 与 `.comment=15.2.0` / NEEDED 白名单验证；
- T04 QEMU 门禁、T05 真机去宿主对照。
