# 包 E 全流程交付报告：能力发现与授权租约 + 通知出箱投递

**日期**：2026-12-23
**场景**：全流程交付（产品评审 → 代码与门禁实现 → QA 独立验证）
**参与成员**：产品评审员（gstack-product-reviewer）+ 调查员（gstack-investigator）+ QA 与发布（gstack-qa-lead）；实现由 C 侧、集成与文档三名工程师并行完成，主理人编排与汇编
**分支**：`workbuddy/p8-strict-chain-bootstrap-da10b7a7`（基线 `ff632a1`）

---

## 📌 TL;DR（执行摘要）
- 整体结论：🟡 **条件 Go** —— 包 E 工程侧全链门禁通过，真机增量实证因缺少 root 凭据阻塞，未伪造 PASS。
- 阻塞项数量：1（真机增量验证 `BLOCKED: 缺少 AOS_REALMACHINE_ROOT_PW`）；另有 1 项既授权门（真机 p7 全量重刷待用户授权）。
- 交付内容：新增严格链 `aos-caps` / `aos-notify-d`，扩展 `aos_core.c` 审计白名单与 `aos-goald` 联动；清单 35→38 项；QEMU 7.2 门禁 26 项 `QEMU_E_*` 全通过、RV32 不回归、证据 SHA 自校 5/5。
- 下一步：通过安全渠道提供真机 root 口令后执行增量部署与闭环实证，随后统一提交推送并同步工作区记忆。

---

## 🎯 核心结论卡片

| 项目 | 内容 |
|------|------|
| Go / No-Go | 🟡 条件 Go（工程门禁 🟢；真机 🟠 BLOCKED） |
| 严重度分布 | 🔴 0 / 🟠 1 / 🟡 2 / 🟢 4 |
| 关键行动项 | 4 条 |
| 建议负责人 | 工程负责人（凭据提供 + 真机放行）+ 主理人（提交推送） |

---

## 1. 各成员核心结论

### 🔍 产品评审员（范围与架构评审）
- 核心判断：给出**条件 Go**，将包 E 锁定为 VISION §9 第 2/3/4/6 步 + G6/G8 的最小可实测纵切：复用 goald/will/notify/recipe，补「能力发现→授权获取→租约使用→通知投递→取消释放」机制，而非一次性推送脚本。
- 关键建议：先锁白名单与 manifest 契约和账本断言；notify 出箱化要幂等、死信优先；`policy.conf` 增 `cap_actors` / `notify_channels` 但不放宽 exec；明确禁止把受控回环 LAN 通道称作真实手机闭环。

### 🔧 调查员（构建与验证通路）
- 核心判断：构建机 `aos-builder`（SSH 别名，2222 端口）与真机 `192.0.2.102:22` 均可达，初测超时仅为瞬时；严格链编译、注入清单、QEMU 7.2 门禁、真机增量范式与 Rust 契约接入点均已定位到精确路径。
- 关键建议：新工具沿用 `build-{goald,distill,recipe}.sh` 的 cross2 GCC 15.2.0 + sysroot-p6 参数；同步到构建机时只 scp 改动文件，避免 `sync-to-builder.sh --delete` 冲掉并行改动；真机凭据由 `AOS_REALMACHINE_ROOT_PW` 提供且不落仓库。

### ✅ QA 与发布（独立门禁与产物链）
- 核心判断：同步 → C 单测（3 套）→ 严格链 ELF 属性 → rootfs 重打与双清单 → QEMU 7.2 门禁（26 项 `QEMU_E_*`，无 degraded）→ RV32 门禁 → flash 门卫 → 证据 SHA 自校全部 **PASS**；真机增量 **BLOCKED**。
- 关键发现（已修复）：构建机 `/tmp/aos-core-out/aos-core` 原为包 D 旧件（`d386b35d…`），不含新白名单；C 单测因自行编译 `aos_core.c` 未暴露。QA 按 build.sh strict 参数重编 `aos-core`（`9f05ce32…`，35216 B）并在注入时显式传 `CORE_BIN`，QEMU 账本断言随后全过。

---

## 2. 综合审查发现（去重合并后按严重度排序）

| # | 严重度 | 类别 | 位置 | 问题描述 | 建议 | 来源成员 |
|---|--------|------|------|---------|------|---------|
| 1 | 🟠 | 真机验证 | `build/real-machine/evidence/2026-12-23/proactive-goal/` | 本会话未提供 `AOS_REALMACHINE_ROOT_PW`，真机增量部署与闭环实证未执行，标为 BLOCKED | 经安全渠道提供凭据后按包 D 范式增量部署（备份 `.bak-pkgE`）并跑设规则→grant→回环实收→取消→release→账本校验 | QA |
| 2 | 🟡 | 产物链 | 构建机 `/tmp/aos-core-out/aos-core` | 旧件残留导致新白名单缺失，可造成镜像中 `cap.grant.*`/`notify.delivery.*` 账本写入失败 | 注入显式传 `CORE_BIN` 或构建脚本先重编 `aos-core`；已写入 `PROGRESS-REPORT.md` §8 坑清单 | QA |
| 3 | 🟡 | 授权门 | `flash-tui-rootfs-to-realmachine.sh` | 真机 p7 全量重刷需回旧栈 `BootCurrent=0004` + 用户授权；当前 `TAR_SHA=0ecaeac8…` 已就绪但未刷 | 保持写盘门卫不动，待用户明确授权后执行并全链回归，保留 `.pre-tui-wifi` | 产品评审员 + QA |
| 4 | 🟢 | 安全边界 | `aos-caps.c` / `aos-notify-d.c` | `notify-lan.json` 仅允许回环（或 policy 私网白名单），禁公网；HTTP/1.0 POST 仅接受 2xx、不执行对端返回、JSON 转义、5s 超时 | 保持现状；不得扩展为公网推送网关而无独立安全评审 | 产品评审员 + C 实现 |
| 5 | 🟢 | 向后兼容 | `aos-goald.c` / `aos_core.c` | 旧规则无 `notify_channel` 默认 `local`；`AOS_CAPS_BIN` 缺失时静默跳过；白名单仅追加审计-only 路径，不写 `state.toml`、不影响 `WillRollback` | 保持现状 | 主理人复核 |
| 6 | 🟢 | 契约同步 | `compositor/crates/aos-ipc/src/mind.rs` | 新增 `CapsManifestEntry` 与 3 项契约单测，`cargo test -p aos-ipc` 60 passed，不改现有 `Capability` 语义 | 保持现状 | 集成实现 |

---

## 交付清单（代码变更 + 测试覆盖 + 发布检查清单 + 回滚预案）

### 代码变更
- 新增：`build/agent-core/{aos-caps.c,aos-notify-d.c,aos-notify-d.service,build-caps.sh,build-notify-d.sh,test-aos-caps.sh,test-aos-notify-d.sh}`
- 修改：`build/agent-core/{aos_core.c,aos-goald.c}`、`build/real-machine/{inject-tui-network.sh,verify-strict-inference-qemu.sh,flash-tui-rootfs-to-realmachine.sh}`、`compositor/crates/aos-ipc/src/mind.rs`、4 个项目文档、5 份 QA 证据 + `EVIDENCE.SHA256SUMS`

### 严格链 ELF 审计（`.comment=15.2.0`，`NEEDED=libc.so.6`）

| ELF | 字节 | SHA256 |
|-----|------|--------|
| aos-caps | 44264 | `3346da2a79e4bbe7d02eaffe71d1232ad95869897f83c97999327fb7513cdf0e` |
| aos-notify-d | 31312 | `92ea347cfeb265e5a5c2a387d232f84b696158fcab8f7ad6d61084eac3091846` |
| aos-goald（重编） | 53848 | `4d81383c4fe750b3d4f94c8a271f7176673bd69518fab9843d7d8f9878733a5f` |
| aos-core（重编） | 35216 | `9f05ce32cac928bfd9f013ec6b9227adab5caa324bf5dddf6c78644de74f09f3` |

### 测试覆盖
- `test-aos-goald.sh` 13 组/16 项、`test-aos-caps.sh` 7 项、`test-aos-notify-d.sh` 5 项、`cargo test -p aos-ipc` 60 passed
- slim tar `0ecaeac89673124ecf8eeeaf0c83c8eb5435993cf3ea4dd07e6f16af34a3a8ab`（87,562,240 B）：双清单 38/38 + 4/4 OK、零宿主 `192.0.2.160` 残留、权限自校
- QEMU 7.2：`STRICT_INF_QEMU_RESULT: OK`，26 项 `QEMU_E_*`（discover 14/12、resolve 正/负例、grant 账本 `entries=34`、回环 HTTP CGI 实收 1 条 + 二次 `--once` 不重发、release 账本 `entries=36`）
- RV32：`BODY_RV32_RESULT: OK`（HOT_FRAMES=35，SAMPLE_MAX=37）；证据 SHA 自校 5/5 OK

### 发布检查清单
- [x] `flash-tui-rootfs-to-realmachine.sh` `TAR_SHA` 与包 E 可执行门卫已同步
- [x] `BootCurrent=0004` 旧栈写盘门卫原样保留
- [ ] 真机增量部署与全链闭环实证（待凭据）
- [ ] 统一提交并推送（代理 502 时直连 `env -u HTTPS_PROXY -u HTTP_PROXY -u https_proxy -u http_proxy git push`）

### 回滚预案
- 真机增量：旧件备份 `.bak-pkgE`；p7 回退保留 `.pre-tui-wifi`
- 全量重刷：仅旧栈 `BootCurrent=0004` 下可写，保留既有回退分支；`TAR_SHA` 与双清单 `sha256sum -c` 双重门卫
- 账本：包 E 仅追加审计行，不改 `state.toml`/`theme.package`；`WillRollback` 仍可用

---

## ✅ 行动清单

| # | 行动 | 负责方 | 紧急度 | 期望完成 |
|---|------|--------|--------|---------|
| 1 | 经安全渠道提供 `AOS_REALMACHINE_ROOT_PW`，执行包 D 范式真机增量部署（备份 `.bak-pkgE`）与闭环实证：设规则→cap grant→phone-lan 回环实收→取消→cap release→`LEDGER_VERIFY_PASS` | 工程负责人 / QA | P0 | 凭据到位后立即 |
| 2 | 统一提交包 E 全部改动并直连推送 `origin/workbuddy/p8-strict-chain-bootstrap-da10b7a7`，确认 `TAR_SHA` 与重编 `aos-core` 依赖已入提交 | 主理人 | P1 | 文档同步完成后 |
| 3 | 后续包 F 设计：真实手机推送网关（受控授权）、自然语言「能力/授权」表达、notify 失败→Experience 闭环 | 产品评审员 + 主理人 | P2 | 真机闭环后 |
| 4 | 凭据轮换（见 `SECURITY-ROTATION.md`）与真机 p7 全量重刷授权决策 | 工程负责人 | P2 | 另排窗口 |

---

## ⚠️ 待完善 / 已知局限

- 真机增量未执行（BLOCKED）；不得将 QEMU/RV32 PASS 外推为真机 PASS。
- 「手机提醒」目前是受控本机回环 HTTP 通道（127.0.0.1 + 授权私网白名单），非真实手机推送网关；真实 ESP32-C3 硅片 / ESP-IDF Wi-Fi / 物理传感器、actor 内核级隔离、多小时长稳保持 UNVERIFIED。
- 真机 p7 全量重刷待授权（旧栈 `BootCurrent=0004` + 新 `TAR_SHA=0ecaeac8…`）；当前真机仍为包 D 等价增量部署。
- 双 will 账本并存（Rust 网关 `/var/lib/aos/will` 空目录 vs 严格链 `aos-core` `/var/lib/aos/will.jsonl`）未统一。
- 凭据轮换仍未做（仓库脱敏不能替代轮换）。

---

## 📚 成员产出索引

- `gstack-product-reviewer`（产品评审员）：包 E 条件 Go 评审、最小纵切范围、组件与接口划分、风险与闭环判据、5 条行动建议
- `gstack-investigator`（调查员）：严格链构建/测试范式、注入清单与 QEMU 门禁接入点、真机增量范式、连通性诊断、Rust 契约接入点
- `gstack-qa-lead`（QA 与发布）：独立门禁 PASS / BLOCKED 判定、aos-core 旧件根因定位与修复、tar 重打、26 项 `QEMU_E_*` 门禁结果、证据 SHA 自校
- 实现工程师（非 gstack 成员）：`pkg-e-c-dev`（C 核心与单测）、`pkg-e-integrator`（清单/门禁/契约）、`pkg-e-docs`（项目文档同步）

---

> 本报告由软件工坊 AI 协作生成，关键决策请由工程负责人复核。
