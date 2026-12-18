# AOS P8 D3 首件推进决议：EDK2 BaseTools 严格链自编

**日期**：2026-12-18
**场景**：全流程交付（产品评审 → 供应链审计 + 调查 + 验收门设计 → 执行）
**参与成员**：产品官 + 安全卫士 + 排障手 + 质量门神

---

## 📌 TL;DR（执行摘要）
- 整体结论：🟡 条件 Go —— 前置齐备、脚本已按四份结论加固，进入实编执行；首轮 INTERP 断言预期为红，是门在逼构建侧修正，不算失败。
- 阻塞项数量：0 硬阻塞；1 项待验证（LDFLAGS 合并后 `__dynamic-linker` 是否真进 ELF）。
- 下一步：干净全量重建（新 `AOS_D3_WORK`）→ verify → 证据归档 → 提交。

---

## 🎯 核心结论卡片

| 项目 | 内容 |
|------|------|
| Go / No-Go | 🟡 条件 Go（先证 BaseTools 首件，不碰 OVMF.fd） |
| 严重度分布 | 🔴 3 / 🟠 3 / 🟡 4（均为脚本加固项，已修） |
| 关键行动项 | 6 条（见行动清单） |
| 建议负责人 | 主理人统一执行；四成员分守评审/审计/调查/验收 |

---

## 1. 各成员核心结论

### 🔍 产品官（gstack-product-reviewer）
- 核心判断：**条件 Go**。BaseTools→OVMF 两步拆分符合"先证地基纯度、再产固件"，与 D1 同构。
- 关键建议：绝不能把 `D3_BASETOOLS_VERIFY_OK` 当 D3 PASS；脚本"不产 OVMF.fd、不写 P8 验收 PASS"守住纪律。进 OVMF 前须逐条满足 6 项边界（证据齐全、14 submodule 逐 pin、NASM/iasl 转正、build-python 覆盖 stdlib、关 E1000/SecureBoot/PXE、构建机执行）。

### 🛡️ 安全卫士（gstack-security-officer）
- 核心判断：D3 继承 D1 的宿主库混装失败模式，原 verify 门会放行，等于洗白污染。
- 关键建议：8 条 fail-closed 断言 + 第 11 步证据归档级自校。最高优先：全量 ldd 无宿主库、INTERP==pass3 loader、五件生成器落点、libuuid.a 静态件纯度。`INTERP` 首轮为红是正确行为，不得放宽白名单掩盖。

### 🔧 排障手（gstack-investigator）
- 核心判断：前置三包 SHA256、build-python、wrap、cross2 全部齐备；构建机已有旧 D3 产物（12 工具，`.comment`=15.2.0）但无 verify 标记，疑为旧旗标产物。
- 关键发现：① 脚本 `PYTHON_COMMAND` 未 export，靠环境隐式注入不自洽；② header.makefile 硬编码 `-Wall -Werror`，旧 .o 按时间戳不重编会假绿；③ `CROSS_LIB_UUID` 只加 `-L` 不加 `-luuid`，"无动态 libuuid"是平凡通过。建议：先 verify 旧树判门 → 补 export → 空目录全量重建 → 重验。

### ✅ 质量门神（gstack-qa-lead）
- 核心判断：D3_*_OK 阶段标记一律不算 PASS；PASS 必须是 11 条合取判据的独立实测。
- 关键建议：可执行文件退出码受控 + 固定 banner（拒绝 `|| true`+非空）；`INTERP==pass3 loader`（不放行 `/lib64`）；生成器溯源；交付目录恰好 12 ELF；SHA256SUMS 走 coreutils（common.sh 的 python3 缺 `_hashlib`）；provenance 无条件落盘；证据归档到 `evidence/2026-12-18/` 并自校。

---

## 2. 综合审查发现（去重合并，按严重度）

| # | 严重度 | 类别 | 位置 | 问题描述 | 处置 | 来源 |
|---|--------|------|------|---------|------|------|
| 1 | 🔴 | 供应链 | verify:205-208 | 解释器白名单放行宿主 `/lib64/ld-linux`，会洗白 D1 式宿主库污染 | 改为硬断言 `INTERP==$STRICT_LD` | 安全官+QA |
| 2 | 🔴 | 供应链 | preflight:77 | 生成器只查 nasm，bison/flex/m4/python3 回落宿主会洗白 | 五件全部 `command -v` 落 $LAB | 安全官+QA |
| 3 | 🔴 | 验收完整性 | verify:185-188 | `|| true`+非空判断，loader 报错文本也算通过 | 退出码受控 + banner 正则 + rc≥128 拒绝 | QA+安全官 |
| 4 | 🟠 | 链接策略 | build:159 | 命令行 `LDFLAGS=` 覆盖 header 的 `+=`，`--dynamic-linker/-rpath` 未落地 | STRICT_LDFLAGS 合并进命令行 LDFLAGS | 安全官+QA |
| 5 | 🟠 | 供应链 | verify:83 | libuuid.a 复用不验纯度，宿主静态件链入查不到 | 逐成员 .o `.comment` + SHA256 | 安全官 |
| 6 | 🟠 | 可复现性 | build | `PYTHON_COMMAND` 未 export，靠环境隐式注入 | export PYTHON_COMMAND | 排障手 |
| 7 | 🟡 | 交付边界 | verify:174 | 被验物在源码树，交付物在 prefix，二者不一致 | 拷 12 工具进 `$PREFIX/bin` 再验 | QA |
| 8 | 🟡 | 纯度 | verify:196 | `.comment` 只挡 Ubuntu，裸 11.4.0 会漏 | 双向断言含 15.2.0 且无宿主标记 | 安全官+QA |
| 9 | 🟡 | 方法论 | verify:ldd | 宿主 ldd 验自定义 INTERP 视角不准 | 主判据改 `$STRICT_LD --list` | QA |
| 10 | 🟡 | 完整性 | verify:226 | provenance 受开关控制可静默跳过 | 无条件落盘 + 归档级 SHA256SUMS | 安全官+QA |
| 11 | 🟡 | 脚本正确性 | dispatch | usage 接受 libuuid 但执行 case 漏 libuuid 分支，静默 RC=0 | 补 `libuuid)` 分支 | 主理人执行中发现 |

---

## ✅ 行动清单

| # | 行动 | 负责方 | 紧急度 | 状态 |
|---|------|--------|--------|------|
| 1 | 修脚本 11 项（LDFLAGS 合并/export/dispatch/交付根/验收门） | 主理人 | P0 | ✅ 已完成 |
| 2 | 干净全量重建（新 AOS_D3_WORK，避免旧 .o 假绿） | 主理人 | P0 | 🔄 进行中 |
| 3 | verify：11 条判据全绿（INTERP 首轮红则修构建再跑） | 主理人 | P0 | ⏳ |
| 4 | 证据归档 `evidence/2026-12-18/` + RESULTS.md + 归档级 SHA256SUMS | 主理人 | P1 | ⏳ |
| 5 | 提交推送 `p8/strict-chain-bootstrap` | 主理人 | P1 | ⏳ |
| 6 | 进 OVMF 二阶段前逐条清产品官的 6 项边界 | 后续门 | P1 | ⏳ |

---

## ⚠️ 已知局限（PASS 不代表）
OVMF.fd、14 个 submodule（本轮仅钉 brotli gitlink）、iasl/NASM 转正、UEFI 冷启/systemd-boot、A/B、真机绿、并入 sysroot3 —— 全部未验证。`CI 绿 ≠ QEMU 绿 ≠ 严格链绿 ≠ 真机绿`。

---

## 📚 成员产出索引
- gstack-product-reviewer：条件 Go + 6 项进 OVMF 边界 + No-Go 触发项
- gstack-security-officer：8 条 fail-closed 断言 + 第 11 步归档级自校
- gstack-investigator：前置齐备判定 + 旧产物发现 + PYTHON_COMMAND/-Werror/uuid 三坑
- gstack-qa-lead：11 条 PASS 合取判据 + 验收门 v3 + 4 条回改项

---

> 本报告由软件工坊 AI 协作生成，关键决策请由工程负责人复核。
