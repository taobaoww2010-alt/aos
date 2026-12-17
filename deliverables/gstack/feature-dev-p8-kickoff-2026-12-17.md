# AOS P8 开局交付报告 — 内核侧 BPF 落地 + 两条自举链可行性摸底

**日期**：2026-12-17
**场景**：全流程交付（可行性评审 → 代码实现 → 决策收口）
**参与成员**：排障手（gstack-investigator，D1 链摸底）+ 产品官（gstack-product-reviewer，D3 链评审）+ CEO（team-lead，内核侧实现与汇编）

---

## 📌 TL;DR（执行摘要）

- **整体结论**：🟡 有条件通过——老道拍板的 D1=B / D3=B / D2=A **技术上全部可行、无许可证或源码可得性硬阻断**，但真实成本被大幅低估，且三链共享前置需要统筹。
- **本轮实际代码落地**：内核侧 BPF 配方源头已改（`config.min` + `verify-config.sh`），冻结 bundle 零改动；产物与运行时验证诚实标 DEFERRED。
- **关键发现**：D1=B 需新增 8–9 棵源码树（12–25 人天），D3=B 需 4 树+1 包（12–18 人天）；两链在 **Python / CMake / OpenSSL** 上重叠。D2=A 不是"零新增源码顺手就有"——P5 的 systemd 实际是 `ENABLE_BOOTLOADER=false`，需重编打开。
- **下一步**：先做两个低成本高信息量的 spike（GCC 15.2.0 编带 BPF 后端 clang；严格链自编 CPython/iasl），过关再全推；在投入前需老道确认"接受新增 Python+CMake 两棵大树"这一决策门。

---

## 🎯 核心结论卡片

| 项目 | 内容 |
|------|------|
| Go / No-Go | 🟡 条件 Go（技术可行，成本与决策门需老道再确认） |
| 严重度分布 | 🔴 0 / 🟠 3（成本量大头/链中链前置/决策门未确认）/ 🟡 4 / 🟢 3 |
| 关键行动项 | 6 条（见第 4 节） |
| 建议负责人 | 老道拍板 D0 决策门；工程侧按 spike → 底层库 → 构建链顺序推进 |

---

## 1. 各成员核心结论

### 🔧 排障手（gstack-investigator）— D1=B clang/LLVM 链摸底
- **核心判断**：D1=B 技术上**无硬阻断**——全链皆 FLOSS、可从源码自举、无二进制 blob、无自举悖论。GCC 15.2.0 满足 LLVM 官方宿主门槛（最低 GCC 7.4），用它引导 clang 是标准动作，不破坏"完全自编"。
- **关键建议**：先做阶段 1 PoC（2–4 人天）验证"GCC 15.2.0 能否编出带 BPF 后端的 clang"，过关则技术风险清零，否则止损回 D1=A。独立发现架构师原报告 v6.18 `BPF_SYSCALL` 引用漏了 `select PAGE_POOL if NET`（已更正）。
- **规模现实**：新增约 8–9 棵树（Python 3.8+/CMake≥3.31/LLVM 三棵大树），约 12–25 人天，Debug 全量 15–20GB；bpftool 硬依赖 OpenSSL(libcrypto) 是架构师漏项。报告：`deliverables/research/p8-d1-bootstrap-preflight-2026-12-17.md`（498 行，15 条一手 URL）。

### 🎨 产品官（gstack-product-reviewer）— D3=B EDK2 链评审
- **核心判断**：D3=B **无许可证/源码可得性硬阻断**，可做但贵（12–18 人天）。关键一手实证：OpenSSL pin `8cf17aa…` = 3.5.7（Apache-2.0），且 `OvmfTlsLibs.dsc.inc` 逐字显示**即便关 TLS，标准 OVMF X64 仍强制编入 OpensslLibCrypto.inf**——老道坚持全链自举有工程依据。
- **关键建议**：NASM 只需 C 编译器+make（tarball 绕开 perl/autoconf）、iasl 需 bison+flex+m4、CPython 核心只需 C 编译器——这三件严格链 `sources.lock` 已锁，是最大利好。先做 S2 时间盒 spike（CPython/NASM/iasl 首次自编是最大风险），失败要如实上报成本上修，绝不默默退回 D3=A。
- **报告**：`deliverables/research/p8-d3-edk2-bootstrap-preflight-2026-12-17.md`（477 行，99 条一手 URL）。

### 👔 CEO（team-lead）— 内核侧实现 + 独立核验
- **核心判断**：内核侧 `BPF_SYSCALL=y` + `CGROUP_BPF=y` 是无论 D1 选 A/B 都必需的无争议前置，已落配方源头。一手核验解除了规划报告两处【未证实】（v6.18 的 `CGROUP_BPF`/`BPF_SYSCALL` 原文）。
- **三条独立纠错**（写入本报告，已同步成员）：
  1. **D2=A 不是零成本**：P5 的 systemd 编译日志逐字显示 `Skipping bootctl.1 because ENABLE_BOOTLOADER is false`、`efi=false` —— systemd-boot 并未编入，需重编打开；真实前置是 Python 链的 `pyelftools`，不是 gnu-efi。
  2. **gnu-efi 不需要**：一手 `src/boot/efi/meson.build` 显示 systemd-boot 自带全部 EFI 源码，用 `-ffreestanding -nostdlib -static-pie` + `elf2efi.py`（纯 Python）自编，无外部 gnu-efi 依赖。
  3. **CMake≥3.31 交叉验证**：确为 LLVM 官方当前页数值，但属主线门槛，钉 LLVM 稳定版可更低——最终结论标注为"取决于所选 LLVM 版本"。

---

## 2. 综合审查发现（去重合并后按严重度排序）

| # | 严重度 | 类别 | 位置 | 问题描述 | 建议 | 来源成员 |
|---|--------|------|------|---------|------|---------|
| 1 | 🟠 | 成本 | D1=B 链 | 新增 8–9 棵源码树、12–25 人天，远超架构师原估；LLVM/Clang + CMake + Python 三棵大树 | 先做阶段 1 clang PoC，过关再投；否则止损回 D1=A | 排障手 |
| 2 | 🟠 | 前置耦合 | D1/D2/D3 三链 | Python 3.8+ / CMake / OpenSSL 被多链共享，逐链各做会重复劳动、版本可能分叉 | 统一建"共享工具链层"，一次自编多处复用，统一 pin | CEO（汇编） |
| 3 | 🟠 | 决策门 | D0 | 老道虽拍板 B 路线，但"接受新增 Python+CMake 两棵大树"未显式确认为硬约束例外 | 开工前请老道再确认一次；不接受则 D1 回 A | 排障手 + CEO |
| 4 | 🟡 | 前置缺口 | sources.lock | 缺 zlib/openssl/libffi/pyelftools 的 pin；cp 完整模块与 systemd-boot 都要 | S1 阶段逐项补 pin + SHA256 | 产品官 |
| 5 | 🟡 | 事实纠正 | D2=A | P5 systemd 未编 systemd-boot（ENABLE_BOOTLOADER=false），非"顺手就有" | 重编 systemd 开 `-Dbootloader=enabled -Defi=true` | CEO |
| 6 | 🟡 | 许可边界 | H5 | LGPL-2.1 systemd-boot 静态 EFI 产物的重分发合规未确认 | 发布前法务确认自用/发布边界 | 产品官 |
| 7 | 🟡 | blob 风险 | OVMF 可选特性 | iPXE 预编译驱动、Intel E1000 专有 .EFI 是潜在 blob | 关闭 PXE / E1000_ENABLE，用树内 VirtioNetDxe | 产品官 |
| 8 | 🟢 | 已完成 | config.min | 内核侧 BPF 配方已落地，冻结产物未动 | 保持；待构建机重编 | CEO |
| 9 | 🟢 | 已核验 | gnu-efi | systemd-boot 不需要外部 gnu-efi | 无需纳入该依赖 | CEO |
| 10 | 🟢 | 规模现实 | LLVM | Debug 15–20GB，Release 显著更小 | 走 Release + `-DLLVM_TARGETS_TO_BUILD=BPF` | 排障手 |

---

## ✅ 行动清单

| # | 行动 | 负责方 | 紧急度 | 期望完成 |
|---|------|--------|--------|---------|
| 1 | 老道确认 D0 决策门：接受 Python+CMake 两棵大树进严格链（或 D1 退回 A） | 老道 | **P0** | 开工前 |
| 2 | 阶段 1 clang PoC：用严格链 GCC 15.2.0 编出带 BPF 后端的 clang（`clang -target bpf` 成功） | 工程侧 | **P0** | 2–4 人天 |
| 3 | S2 spike：严格链自编 CPython + NASM + iasl（复用已锁 bison/flex/m4），验证非宿主件 | 工程侧 | **P0** | 时间盒 3 天，失败即上报成本上修 |
| 4 | 统一"共享工具链层"：一次性纳入 Python/pyelftools/OpenSSL/zlib/libelf 并统一 pin，供 D1/D2/D3 复用 | 工程侧 | P1 | 在 spike 2/3 通过后 |
| 5 | 构建机重编内核（新 config.min）+ 更新 bundle/SHA256SUMS + QEMU 验证 `/sys/kernel/btf/vmlinux` 与 bpf 挂载 | 工程侧（需 Linux 构建机） | P1 | 本机 macOS 不可做，DEFERRED |
| 6 | 发布前解决 H5（LGPL systemd-boot 合规）+ 14 submodule 逐 pin 固定 SHA256 | 工程侧 + 法务 | P2 | 固件集成完成前 |

---

## ⚠️ 待完善 / 已知局限

- **本轮零产物验证**：本机是 macOS，无内核源码树、无 QEMU、无 EDK2；内核 Kconfig 只到"配方"层，`bzImage` 与运行时 BPF 门全部 DEFERRED，未写成 PASS。
- **两份可行性报告是【推断】级估算**：12–25 / 12–18 人天为专家基于一手依赖门的工程判断，未经实际构建校准；两个 spike 的目的正是校准这个数字。
- **未证实项**：systemd BPF 骨架是否强制 CO-RE（pahole + `CONFIG_DEBUG_INFO_BTF=y`）；CPython 最小 stdlib 对 zlib 的隐性依赖；ACPICA tarball 是否随附预生成 parser；14 submodule 逐个 blob 穷尽扫描未做。
- **成本口径**：D1 与 D3 分开估算，两链共享 Python/OpenSSL，合并总成本低于两数相加；本报告不给出简单相加的误导数字。
- **成员协作**：D1 排障手与 D3 产品官均已完成并结案，汇编由 CEO 收口；两人待命中。

---

## 📚 成员产出索引

- gstack-investigator（排障手）原始产出：`deliverables/research/p8-d1-bootstrap-preflight-2026-12-17.md`（498 行）
- gstack-product-reviewer（产品官）原始产出：`deliverables/research/p8-d3-edk2-bootstrap-preflight-2026-12-17.md`（477 行）
- CEO 内核侧实现：`build/packages/linux/config.min`、`build/packages/linux/verify-config.sh`、决策记录 `deliverables/research/p8-bpf-capability-decision.md`
- 前序：`deliverables/research/p8-plan-2026-12-16.md`（P8 规划，4 决策出处）

---

> 本报告由软件工坊 AI 协作生成，关键决策请由工程负责人复核。所有技术结论附官方一手 URL，未实测项明确标注状态，不冒充 PASS。
