# AOS 产品设计与开发计划 v2.1.0（汇编收口）

**日期**：2026-12-17
**场景**：全流程交付（产品设计方案 → 开发计划 → 汇编），从 `main` 切 `p8/strict-chain-bootstrap` 新分支独立产出
**参与成员**：产品评审员（gstack-product-reviewer）+ 调查员（gstack-investigator），主理人（gstack-lead）汇编
**分支/版本**：`p8/strict-chain-bootstrap` @ v2.1.0（`VERSION=2.1.0`）

---

## 📌 TL;DR（执行摘要）

- **整体结论**：🟡 有条件通过 —— 产品设计方案与开发计划均已产出、事实底座一致、一手查证充分；但进入实编前卡在**两个必须由老道拍板/提供的门**。
- **阻塞项**：2 个 —— ① 无 `REMOTE=user@host` 构建机（唯一硬阻塞，S1 之后全部 DEFERRED）；② S0 决策门（接受 CPython+CMake+LLVM 新树进严格链、D1=B/D3=B/D2=A/D4=A 四决策复核）。
- **下一步**：老道给构建机地址 + 拍板 S0 → 按固定顺序 `sync → fetch → apply-pins → LLVM 验签 → preflight → 两个 spike` 推到成本实测。
- **产品侧分水岭**：L3「OS 即 Agent」（知识跨模型持久、关模型身份仍在）是相对 Omarchy 的真正差异点，不能做成聊天副驾。

> **⚠️ 代号消歧（读全文前必看）**：两份成员产出都用了 `S0–S4/S9`，但**同名不同义**——
> **产品阶段**（产品方案 §8，按版本节奏）：S0 地基收口 2.1.0 / S1 神经优先 2.2 / S2 可塑 2.3 / S3 器官 2.4 / S4 多终端 3.0；
> **工程工作包**（开发计划 §2，与仓库 `p8-s1-pin-*` / `S2_SPIKE_READY` 同源）：S0 决策门 / S1 pin 落库 / S2 spike / S3 共享工具链 / S4 内核 BPF 重编 / S5 EDK2+systemd-boot / S6 A-B / S7 网络 / S8 真机准入 / S9 多终端。
> 唯一映射见开发计划 §1.1（已落盘）。本汇编中「阻塞项 S1」等指工程代号；「产品 S1 神经优先」指产品代号。两套代号**不合并、不互指**。

---

## 🎯 核心结论卡片

| 项目 | 内容 |
|------|------|
| Go / No-Go | 🟡 条件 Go（设计层 Go；实编层 No-Go 直至 REMOTE + S0） |
| 严重度分布 | 🔴 2（构建机缺失、S0 未拍板）/ 🟠 3（开源⊥Omarchy 冲突、D1/D3 成本未校准、真机窗口未开）/ 🟡 4 / 🟢 若干已验证项 |
| 关键行动项 | 7 条（见行动清单） |
| 建议负责人 | 老道（拍板门）+ 构建机执行（工程侧） |
| 一手核验 | Omarchy 官网/Doctrine/AI 手册/4.6；LLVM CMakeLists；systemd elf2efi.py；Espressif QEMU（访问日期均 2026-12-17） |

---

## 1. 各成员核心结论

### 🔍 产品评审员（产品设计方案，374 行）

- **核心判断**：产品定位为「从 256B 文本种子起、自己逐阶段编译发布的 Linux + 持续系统级 agent 主体」，身体-神经-界面模型落进 A/B/C 三档功能矩阵；L3「OS 即 Agent」是相对 Omarchy 的真正分水岭。
- **关键建议**：对齐 Omarchy 的**机制与体验，不对齐其闭源依赖**；地基默认优先，例外必须老道显式签批。列 7 项待拍板（含 3 项高优先：Python+CMake+LLVM 新树、D3 全链 12–18 人天、AX211 blob）。

### 🔧 调查员（开发计划，299 行）

- **核心判断**：P1–P5 已完成、P6–P8 进行中但无假 PASS；S0–S9 阶段依赖固定，成本 D1 12–25 / D3 12–18 / T-ESP 5–9 人天均为【推断】待 spike 校准，且三链共享 Python/OpenSSL/zlib 不能简单相加。
- **关键建议**：唯一硬阻塞是构建机 `REMOTE`；拿到后按不可跳步顺序执行，spike 失败如实上修成本，绝不默默退回 A 口径。

---

## 2. 综合审查发现（去重合并，按严重度排序）

| # | 严重度 | 类别 | 位置 | 问题描述 | 建议 | 来源成员 |
|---|--------|------|------|---------|------|---------|
| 1 | 🔴 | 阻塞 | 开发计划 §7.1/§11 | 本机 macOS 无 pass3 sysroot/cross2/docker/nasm/QEMU/内核源码树，无 `REMOTE` 进不了 S1 之后 | 老道提供 `REMOTE=user@host`，走 `sync-to-builder.sh` | 调查员 |
| 2 | 🔴 | 决策门 | 产品方案 §6.2 / 计划 S0 | S0 未拍板：是否接受两棵大树进严格链 + 四决策复核 | 老道显式签批；不接受则 D1 回 A、S3/S4 的 D1 分支注销 | 双方 |
| 3 | 🟠 | 目标冲突 | 产品方案 §6 | 完全开源可控 ⊥ Omarchy 全功能对齐（20+ 商业 agent 订阅、本地闭源权重、Chrome/Proton/NVIDIA blob、Windows VM、中国版商业服务） | 对齐机制体验、不对齐闭源依赖；地基优先、例外显式签批 | 产品评审员 |
| 4 | 🟠 | 成本 | 计划 §5 | D1 12–25、D3 12–18 人天未实编校准，且共享层摊薄不能相加 | 两个 spike（clang-poc / build-tools）先校准，失败如实上报上修 | 调查员 |
| 5 | 🟠 | 真机窗口 | 计划 §7.2 | G1–G8 静态门 + 4 项用户授权未满足，MateBook E 无串口 | 本版只出准入清单，不开窗口；kexec 保持死路 | 调查员 |
| 6 | 🟡 | 事实口径 | 双方 | 「配方≠产物≠运行时」：冻结 bundle `config-6.18.67` 仍 `# CONFIG_BPF_SYSCALL is not set`，`sources.lock` 新链 pin=0 | 重编内核 + 更新 bundle/SHA256SUMS + QEMU 门后才写 PASS | 调查员 |
| 7 | 🟡 | 一手纠错 | 计划 §0 V1/V2 | LLVM 23 只需 CMake 3.20（非 3.31）；systemd-boot 真门是 pyelftools 非 gnu-efi | 以一手为准，钉 CMake 3.31.12 是前瞻 LLVM 24 | 调查员 |
| 8 | 🟡 | 多终端 | 双方 | ESP32 QEMU Wi-Fi/BT ❌、无 C6；Xtensa 依赖不透明 overlay 不满足地基边界 | T3 用 ESP32-C3 + FreeRTOS 最小身体，Wi-Fi 不进全链口径 | 双方 |
| 9 | 🟡 | 知识归属 | 产品方案 §5.4 | LLM 只是逻辑单元，知识须属 OS 跨模型持久 | 验收加「关模型身份仍在/换模型知识不变」判据 | 产品评审员 |

---

## ✅ 行动清单

| # | 行动 | 负责方 | 紧急度 | 出口判据 |
|---|------|--------|--------|---------|
| 1 | 提供构建机 `REMOTE=user@host` | 老道 | **P0** | 能跑 `sync-to-builder.sh`，`/glibc-lab/sysroot3` + cross2 就位 |
| 2 | S0 拍板：接受 CPython 3.11.18 + CMake 3.31.12 + LLVM 23.1.8 进严格链；确认 D1=B/D3=B/D2=A/D4=A | 老道 | **P0** | 决策签批文件存在；不接受则 D1 回 A |
| 3 | 摄入 + 落库 + 验签 + 预检 | 工程侧（构建机） | P0 | `fetch-sources.sh`→`apply-pins.sh`→LLVM 验签→`preflight.sh` 得 `S2_SPIKE_READY=YES` |
| 4 | 跑两个 spike（clang-poc / build-tools） | 工程侧（构建机） | P0 | `clang -target bpf` 成功；三工具来自严格链目录；失败如实上报上修 |
| 5 | 内核 BPF 重编 + bundle 固化（可与 spike 并行） | 工程侧（构建机） | P1 | 4 断言过 + 3/3 冷启无回归 + BTF/bpf 挂载 |
| 6 | 产品冲突取舍签批（7 项，含 AX211 blob、本地模型白名单、全对齐定义） | 老道 | P1 | 逐条书面结论，未签批项默认地基优先 |
| 7 | EDK2 全链 + systemd-boot + A/B + 网络四层收口 | 工程侧（构建机） | P1 | 见开发计划 S5/S6/S7 出口判据；真机只出准入清单 |

---

## ⚠️ 待完善 / 已知局限

- **实编层全部 DEFERRED**：本机 macOS 无法执行任何新链编译；两份计划的成本、出口判据均为【推断】或【一手可行性】，未经实编验证。
- **产品冲突未拍板**：完全开源 ⊥ Omarchy 全对齐是真实矛盾，本套方案给出取舍建议但不替老道决策。
- **未验证项清单（U1–U14）**：含 systemd-boot 实际编出、EDK2 submodule blob 扫描、LGPL 合规、CO-RE 前置、ESP32 riscv32 严格链等，全部禁写 PASS。
- **失败口径已锁定**：spike 不过即如实上报成本上修，绝不默默退回 D1=A / D3=A；这是 D3=B 明确否决的欺骗口径。
- **三链成本不可相加**：Python/OpenSSL/zlib 共享层摊薄，合并成本低于 D1/D3 单独估算之和，不给出误导性单一数字。

---

## 📚 成员产出索引

- **gstack-product-reviewer（产品评审员）**：`deliverables/gstack/product-design-v2.1.0-2026-12-17.md`（374 行，11 节：定位 / 三层目标 / 用户画像 / A-B-C 功能矩阵 / OS-as-Agent 体验 / 冲突矩阵 / 多终端 / 版本节奏 / 范围冻结 / 待拍板 / 结论 + 一手资料索引）。一手抓取 Omarchy 官网、Doctrine 十条、AI 手册、4.6 发布说明。
- **gstack-investigator（调查员）**：`deliverables/gstack/development-plan-v2.1.0-2026-12-17.md`（320 行，13 节：一手核验 V1–V3 / P1–P8 三态基线 / **§1.1 阶段代号消歧与范围冻结对齐** / S0–S9 阶段分解 / 任务表 / 共享工具链层 / 成本估算 / 多终端路径 / 瓶颈 / 验收口径 / 风险 R1–R12 / 未验项 U1–U14 / 下一步 / 资料索引）。一手复核 LLVM、systemd、Espressif 三条。§1.1 声明：v2.1.0 本版只做地基收口 + 网络四层 + D1/D3 低成本 spike；S3/S5/S6/S8/S9 为条件性工作包，**不构成 2.1.0 完成态**。
- **汇编收口（本文件）**：`deliverables/gstack/feature-dev-product-plan-v2.1.0-2026-12-17.md`。

---

> 本报告由软件工坊 AI 协作生成，两份成员产出共用同一事实底座（README / CHANGELOG / P8 研究 / MEMORY.md）：产品方案回答「为什么」，开发计划回答「怎么建、何时验、谁拍板」。关键决策（S0、冲突取舍、真机授权）请由工程负责人复核签批。
