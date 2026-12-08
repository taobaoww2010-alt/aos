# AOS 代码审查 + 真机安装故障排查报告

**日期**：2026-12-03
**场景**：代码审查 + 调试复盘（真机安装故障排查）
**参与成员**：产品官（gstack-product-reviewer）+ 排障手（gstack-investigator）
**仓库**：`/path/to/Documents/aos` · HEAD `7ae48b0`（2026-11-27）

---

## 📌 TL;DR（执行摘要）

- **整体结论**：🔴 **No-Go（真机现状）／🟡 条件 Go（代码质量）** —— 代码本身质量高、历史教训编码充分、94 项测试通过，但**真机反复复现"已修复"问题的根因是修复根本没有进入版本库**：v2 安装器全部未跟踪、固件修复只在未暂存工作区，任何干净检出或 CI 构建都会回到旧码。
- **阻塞项数量**：2 个 P0（GRUB rescue 兜底缺失、v2 代码未入库）。
- **环境限制**：本机到 `<lan-host>/24` 实验网段整段不可达，本次无法远程取证；所有真机结论均为静态分析，需恢复内网后现场确认。
- **下一步**：先提交 v2 代码 + 补 rescue 菜单，再恢复内网、统一 tag 重建镜像并真机复测；不要把显示链路问题误判为安装失败。

---

## 🎯 核心结论卡片

| 项目 | 内容 |
|------|------|
| Go / No-Go | 🔴 No-Go（当前真机安装链路）；代码审查为 🟡 条件 Go |
| 严重度分布 | 🔴 0 / 🟠 2 / 🟡 5 / 🟢 1（去重合并后） |
| 关键行动项 | 7 条（2×P0、3×P1、2×P2） |
| 建议负责人 | 工程负责人（入库/发布）+ 真机现场工程师（复测） |
| 远程取证 | 不可用（实验网段不可达），需先恢复路由/VPN |

---

## 1. 各成员核心结论

### 🔍 产品官（代码审查）
- **核心判断**：代码质量高，历史 18 条失败几乎都有对应实现与单测，Installer 94 项测试全通过；但存在两个高优先缺口——**GRUB rescue/safe-graphics 兜底整体缺失**（叠加 nomodeset 移除后，KMS 黑屏机型无自救路径），以及**核心交付物（v2 安装器、staging 脚本、固件修复）未纳入版本控制**。
- **关键建议**：放行前补齐 rescue 菜单 + 断言，并把全部 v2 文件与 `intel-gpu-firmware` 提交入库；另修 efibootmgr 启动项去重、hostname 校验、多 BLS 条目校验。
- Overall：**条件 Go**。

### 🔧 排障手（真机安装故障排查）
- **核心判断**：整段 `<lan-host>/24` 不可达（构建机 .164、真机 .102/.220 全部 ICMP/TCP 不通，公网正常），无法远程取证。静态分析确认首要根因是**"源码已修、真机仍跑旧码"**——HEAD 停留在 11-27，v2 代码全是 `??`，固件修复未暂存；这与档案里反复出现的模式一致。次要因素为 tag 漂移（2.0 / 1.1 / 0.1 多套并存）和该 SKU 显示链路的独立阻塞。
- **关键建议**：恢复内网路由后，先只读核对构建机 staging 哈希与真机 ESP 日志，再以 `VERSION=2.0` 统一 tag 重建镜像并做端到端验收。

> 两位成员独立得出的结论在"修复未入库"这一点上互相印证——这是本次最高置信度的根因。

---

## 2. 综合审查发现（去重合并，按严重度排序）

| # | 严重度 | 类别 | 位置 | 问题描述 | 建议 | 来源 |
|---|--------|------|------|---------|------|------|
| 1 | 🟠 | 发布/回归 | `installer/`、`specs/installer-v2/`、`build/build-staging.sh`、`test-installer-v2.sh` 均 `??`；`os/packages/base.list:69` | v2 全部代码与固件修复未入库，HEAD 仍是 11-27 旧提交；clean checkout / CI / 新克隆只会拿到归档的 v1 + 无 `intel-gpu-firmware` 的 base.list → 真机复现 failures #5 黑屏。这是真机反复复现"已修复"问题的首要根因。 | 上线前 commit 全部 v2 文件与 base.list；`build-installer.sh` 加"base.list 含 intel-gpu-firmware" preflight | 双方共同确认 |
| 2 | 🟠 | 兜底缺失／回归风险 | `installer/core/src/grub.rs:40-58` `boot_menu_cfg()` | v2 主菜单只有 blscfg + Firmware Setup，无 aos-rescue.cfg / safe-graphics(nomodeset) / text 自救项；全仓搜这些关键字只在文档（known-issues #10、external-display/tasks.md）命中，os/ 与 installer/ 代码零命中，`installer/setup/systemd/` 只有 aos-setup.service，**HEAD 的 v1 engine.rs 同样没有**。叠加 bls.rs:21 与 HEAD 已移除 nomodeset，华为 ADL-P(8086:46AA) 这类 KMS 黑屏机型（known-issues #8）无兜底路径。**双重定性**：若真机当前有该菜单（来自某个旧构建），按当前源码重建反而会丢掉它——是回归风险，而不只是"一直缺失"。 | 补两条 rescue 项，移植 `aos-bootmenu.timer` 到 os/rootfs，`verify.rs` 加断言；#8 机型真机复测前视为硬缺口。重建前后都核对真机 GRUB 菜单，确认兜底不会丢失 | 产品官 + 排障手交叉确认 |
| 3 | 🟡 | 一致性 | tag 体系 | VERSION=2.0、build-staging.sh 默认 `aos/os:1.1`、known-issues #10 锁 1.1、external-display rebase 到 `0.1-20261128b`；多套 tag 并存存在装错版本风险（产品官核查构建脚本未见 tag 漂移证据，风险在文档/分发层） | 以 VERSION 为唯一权威 tag 重建 os 与 staging，内网分发目录同步 | 排障手 |
| 4 | 🟡 | 启动项 | `installer/setup/src/engine.rs:1004-1030` | 每次 `efibootmgr -c -L AOS` 不去重，重入/重装累积同名 Boot####（v1 known-issues #9 第 3 条回归） | 建项前删同名旧项，仅保留一个 + BootNext | 产品官 |
| 5 | 🟡 | 安全/健壮性 | `core/src/model.rs:61`、`firstboot.rs:68-72` | hostname 仅非空校验即拼进 `Cmd::sh("echo {hostname} > ...")`，元字符可注入；username 有白名单而 hostname 无 | 加 RFC1123 白名单，或改 `Cmd::new` 直接写文件不经 shell | 产品官 |
| 6 | 🟡 | 校验覆盖 | `core/src/verify.rs:49` | 只断言 `entries.first()`，多部署/rescue 场景下第二条带 nomodeset 或错 root 不会被拦（known-issues #7 的坑） | 遍历全部 BLS 条目校验 | 产品官 |
| 7 | 🟢 | 推测（非定论） | `compositor/.../drm.rs:375-387` | pending 500ms 超时可能误判慢速外接屏 flip 丢事件，重复 `reset_buffer_ages` | 阈值按刷新率动态化 + 加计数后确认 | 产品官 |
| 8 | 🟡 | 显示链路（独立阻塞） | known-issues #3/#8 | 该 SKU KMS 下 i915 已绑定但 DSI `flip_done` 超时，nomodeset 下 simpledrm 无 KMS、外接屏无信号；与安装链路是两个问题 | 与安装链路分开验证；固件修复针对 DMC/GuC wedged，#8 是 pipe state mismatch，勿混为一谈 | 排障手 |

---

## ✅ 行动清单

| # | 行动 | 负责方 | 紧急度 | 期望完成 |
|---|------|--------|--------|---------|
| 1 | 提交全部 v2 安装器代码、`specs/installer-v2/`、build 脚本与 `os/packages/base.list:69` 的 `intel-gpu-firmware` 入库，加 base.list preflight 断言 | 工程负责人 | P0 | 立即 |
| 2 | `installer/core/src/grub.rs::boot_menu_cfg()` 补 rescue/safe-graphics/text 菜单，移植 `aos-bootmenu.timer`，`verify.rs` 加断言；重建前后核对真机 GRUB 菜单，防止兜底被新构建带走 | 安装器负责人 | P0 | rescue 机型复测前 |
| 3 | 恢复本机到 `<lan-host>/24` 的路由/VPN，然后只读核对构建机 `dist/staging/staging.json` 的 built_at/哈希与真机 ESP 上的 `aos-boot-report.txt`、`aos-install.log` | 现场工程师 | P1 | 复测前 |
| 4 | 以 `VERSION=2.0` 为唯一 tag 重建 os 与 staging，跑 `sudo bash build/test-installer-v2.sh all`，确认 `adlp_dmc.bin.xz`/`adlp_guc_70.bin.xz` 断言通过，再更新内网分发目录 | 构建机负责人 | P1 | 复测前 |
| 5 | 修 efibootmgr 启动项去重（建项前删同名旧项） | 安装器负责人 | P1 | 下一版 |
| 6 | hostname 白名单校验 / 改 Cmd::new 写文件；verify.rs 遍历全部 BLS 条目 | 安装器负责人 | P2 | 下一版 |
| 7 | 真机复测时把"安装成功"与"显示正常"分开判定；若 #1/#4 证明固件已在且哈希匹配，则根因 1 证伪，转查 known-issues #8 与 failures #7 NVRAM 静默失败 | 现场工程师 | P2 | 复测时 |

---

## ⚠️ 待完善 / 已知局限

- 本次无法连接构建机与真机，**所有"真机仍跑旧镜像"的判断是基于 git 状态与档案的高置信推断，非现场证实**；需按行动 #3 取证后确认或证伪。
- 合成器 `cargo check` 因宿主缺 `libseat`/`pkg-config` 未跑通，非代码问题；需在构建机补依赖后再跑一次静态检查。
- rescue 菜单（aos-rescue.cfg / aos-bootmenu.timer / safe-graphics）由两位成员交叉确认：**源码层零实现**，仅文档提及。其"真机当前是否存在"需现场读 GRUB 配置确认——存在则属回归风险，不存在则属长期缺失，两者都要求补实现。
- 报告刻意不包含任何口令/凭据；`DEVELOPMENT.md` 第 2 章含明文凭据，公开仓库前必须替换为占位符。

---

## 📚 成员产出索引

- **gstack-product-reviewer（产品官）**：直接读文件系统（v2 installer 全未跟踪）+ 工作区 + HEAD，用 review skill 7 专家清单驱动；验证 installer 94 项测试通过；产出 6 条问题（2 高 / 3 中 / 1 低）+ Overall 条件 Go + 亮点清单。
- **gstack-investigator（排障手）**：ICMP/TCP 可达性探测（实验网段全不通、公网通）；静态根因分析 Top 3 + 受限于无网络的结论边界 + 5 步只读取证/重建/复测流程。

---

> 本报告由软件工坊 AI 协作生成，关键决策（尤其是入库、重建镜像与真机重启）请由工程负责人复核后执行。
