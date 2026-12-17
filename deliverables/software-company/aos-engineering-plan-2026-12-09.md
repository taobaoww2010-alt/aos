# AOS 研发改进计划（系统级任务分解）

> 版本 v1.0 · 2026-12-09 · 架构师 高见远（Gao）
> 适用范围：`compositor/`（30 crate）、`installer/{core,setup,winboot}`、`os/`、`build/` 全栈
> 需求输入：许清楚《产品设计计划（增量 PRD）》（`aos-product-design-plan-2026-12-09.md`）
> 架构输入：《可扩展系统架构设计与长期演进规划》（`docs/architecture/scalable-architecture.md`，ADR-001~007）
> 证据来源：`docs/known-issues.md`、`specs/installer-v2/*`、`specs/deck-ui-v3/*`、`ROADMAP.md`、`VERSION`、源码实证
> 状态：供评审。**只做研发侧分析与任务分解，不重写产品 PRD，不含代码实现。**

---

## 0. 研发基线判断（读计划前必读）

四方评审结论：**条件 Go（内测）/ No-Go（公开发布）**；QA 健康度 52/100、代码质量 6.9/10。研发侧的三个事实决定了本计划的排期逻辑：

1. **阻塞不是"功能没做"，是"行为不正确 + 证据不足"**。三阻塞（副驾替身验收、安装器真机黑屏、预算硬编码）对应的代码大多已写，缺的是真实引擎/真机复跑与权威数据源。
2. **P0-06 黑屏定性是 P0-05 的前置**——先取证再谈安装器闭环，这是唯一不可颠倒的硬串行链。
3. **发布闸门 P0-08/09/10 是"元任务"**：它决定后续每一个镜像/payload 是否可信，必须最先落地，否则所有真机验收都可能验错版本。

> 结论：**先取证 + 修闸门 → 再真机闭环 → 并行补副驾与桌面 → 最后架构解耦**。架构 ADR 的边界重构（拆服务、契约版本化）不阻塞 1.2 的用户价值交付，按原则 7 推迟到有真实消费者时投。

---

## 1. 现状约束盘点

### 1.1 硬约束（短期内不可消除，排期必须绕开）

| # | 硬约束 | 证据 | 对排期的影响 |
|---|---|---|---|
| H1 | **真机资源稀缺且需用户配合** | 只有 `<device-host>` 一台华为 MateBook E；Intel Xe / MacBook Air 2015 均"待用户配合"（installer-v2 tasks P5）；12-06 已物理重启回 Windows | 真机验收是不可压缩的串行瓶颈；必须提前预约窗口，一次上机跑完所有断言，不能"想到再测" |
| H2 | **构建机 `<builder-host>` 单点** | 所有镜像/payload/ISO 构建需在 164 执行（installer-v2 spec §5：`Cargo.lock` 纳入版本管理、构建统一在 164）；曾遇 Fedora 44 updates 元数据 404 外部故障 | 构建队列是共享资源；发布链任务需独占构建窗口，且要预留外部源故障缓冲 |
| H3 | **华为固件 NVRAM 写保护 / 过滤非 Windows 启动项** | known-issues #8、installer-v2 spec §3-C；必须靠 `\EFI\BOOT\BOOTX64.EFI` fallback 路径 | 不能靠"多试几次真机"解决；引导链必须一次设计正确（fallback 不依赖 NVRAM），否则每次失败都要重装 |
| H4 | **i915 DSI 上游缺陷未合入主线** | drm/i915 issue #12045 三组补丁截至 2026-12 全未合入；升级内核只拿到"止血"补丁，仍点不亮（known-issues #8） | "等内核升级"不是解；必须走下游按机型补丁（`muyuawa` override），且补丁随内核升级可能失效 → 长期风险 R6 |
| H5 | **不可变底座（bootc/ostree）的部署结构** | `ostree admin unlock --hotfix` 会损坏 initramfs 导致无法启动，真机只能回 Windows 重装（known-issues #8 教训） | 禁止在真机上做临时 hotfix；所有修复必须走"代码→重建镜像→重装"完整链，每次迭代成本高 |
| H6 | **SELinux Enforcing + chroot 标签缺失** | chroot 内 `ssh-keygen -A` 无标签，靠 cmdline `enforcing=0` 才可用（known-issues #11/#12）；修复单元必须随镜像分发 | 不能靠关闭 SELinux 交付；SSH 类验收必须从正常菜单（无 `enforcing=0`）启动 |
| H7 | **Secure Boot 签名链未立项** | 已装系统滚动更新后内核非 Fedora 签名无法引导（installer-v2 风险 1） | 1.2 只能接受 Secure Boot 关闭的验收环境，或仅验证 setup 阶段 Fedora 签名内核；签名策略需拍板（待明确 D8） |

### 1.2 可通过工作消除的约束（本计划的攻击面）

| # | 可消除约束 | 现状证据 | 消除手段 | 对应任务 |
|---|---|---|---|---|
| S1 | **发布闸门伪绿** | `verify-image.sh:19` 只 `cat /usr/lib/aos-release` 不比对；`VERSION=2.0` 但 `ROADMAP.md` 停 1.1、固定镜像 `aos/os:1.1`；发布目录曾漏 `esp.tar.zst` | 多源一致性真断言 + 单一版本来源 + 发布清单强制校验 | T01 |
| S2 | **12-06 黑屏未定性** | 两种可能①KMS 向导黑屏 ②i915 DSI 黑屏未区分；唯一可靠取证是回 Windows 只读挂 AOSSTAGE/AOSBOOT | 按取证清单读 `aos-setup-diag.log`/`owner.conf`/boot report | T02 |
| S3 | **setup 暂存镜像缺 GPU 固件** | 暂存镜像缺 `intel-gpu-firmware`，i915 加载 `adlp_dmc`/`adlp_guc` 失败、GPU wedged（installer-v2 tasks P5 `[~]`） | 补固件 + 构建断言，重建镜像真机复测 | T02 |
| S4 | **副驾替身验收未清零** | 验收用替身 CLI / 配置注入，非真实 OpenCode；`engine.rs` 直连 `:4096` | 真实 OpenCode 端到端复跑 10 任务 | T03 |
| S5 | **预算汇率硬编码** | `aos-agent-chat/src/main.rs:759 const USD_CNY: f64 = 7.2` | 改为可配置单一来源 + 到额拒单真机验证 | T03 |
| S6 | **read-only 白名单越权** | `main.rs:717-720` 白名单含 `webfetch`/`websearch`，与"只读自动放行"语义矛盾 | 剔除联网工具 + 明确边界单测 | T03 |
| S7 | **DECK-02 v3 无真机视觉证据** | spec/tasks 中代码 `[x]` 但"2560×1600 与 1366×768 真机截图验收" `[ ]`；DECK UI 三个 crate 均零测试 | 上机截图验收 + 点击路径回归 | T04 |
| S8 | **协议规格漂移 + 零测试** | `proto.rs` 911 行、Event@60/Request@263 两个大枚举；spec 8/8 vs 代码 47/67、109 个 String；11/28 crate 零测试，无 golden、`dep-lint.sh` 不存在 | golden 测试 + 契约版本化骨架 + dep-lint 入 CI | T05 |

### 1.3 约束如何限制任务排期（关键判断）

- **取证不可并行**：S2 必须在 H1（真机窗口）内先做，且它决定 S3 是否还要修、P0-05 能否验收 → T02 内部强串行。
- **构建窗口串行**：S1/S3 都要重建镜像，共享 H2 构建机 → T01 与 T02 的构建步骤不能同时占机，需错峰。
- **副驾与桌面可与取证并行**：T03/T04 主要改 `compositor/crates` 的独立文件域，不占 `<builder-host>`，可与 T02 取证等待期并行（但镜像打包要排队）。
- **架构重构必须后置**：拆 `aos-sysd`、契约双栈会大面积改动 `proto.rs`/`state.rs`，若在 1.2 期间动，会污染 P0 行为修复的回归基线 → T05 严格排在 T02/T03/T04 之后。

---

## 2. 需求 → 改动映射

> 改动类型：**新增** / **修改** / **验证** / **文档**。
> 性质：**B** = 行为修复（1.2 必须）；**A** = 架构重构（1.3/2.0）；**V** = 验证/证据。
> 路径均为工作区相对路径；`compositor/crates` 简写为 `CC/`。

### 2.1 P0（12 条，1.2 内测门槛）

| ID | 需求摘要 | 改动模块 / 文件（精确） | 类型 | 性质 |
|---|---|---|---|---|
| P0-01 | 真实 OpenCode 端到端闭环复跑 | `CC/aos-agent-chat/src/engine.rs`（直连 `:4096` 客户端）、`bridge.rs`（任务/步骤流/队列/会话）、`build/fetch-opencode.sh`（真实引擎版本）；10 任务脚本与日志 | 修改+验证 | B/V |
| P0-02 | 授权 allow/deny 真机复跑 | `CC/aos-agent-chat/src/main.rs`（`auto_reply`/授权路径 @671-747）、`bridge.rs`（授权卡事件）；含本地模型二次工具授权 | 验证 | V |
| P0-03 | 汇率去硬编码 | `CC/aos-agent-chat/src/main.rs:759`（`const USD_CNY: f64 = 7.2`）、`settings.rs`（预算配置项）、`CC/aos-agent-panel/src/settings.rs`；新增汇率配置单一来源文件（如 `/etc/aos/budget.conf`） | 修改+新增 | B |
| P0-04 | read-only 白名单剔除联网工具 | `CC/aos-agent-chat/src/main.rs:717-720`（`is_read_only` 白名单去 `webfetch`/`websearch`）、@890-895 单测断言 | 修改 | B |
| P0-05 | 安装器真机闭环（MateBook E 两路径 + Secure Boot） | `installer/{core,setup,winboot}/src/*`、`installer/core/src/{bls,grub,verify,firstboot}.rs`、`build/test-installer-v2.sh`；真机动作 | 验证 | V |
| P0-06 | 12-06 黑屏根因定性（前置） | `docs/known-issues.md`（结论回填）；取证目标：`aos-setup-diag.log`、`owner.conf`、AOSBOOT boot report（只读挂 AOSSTAGE/AOSBOOT） | 验证+文档 | V |
| P0-07 | 补 `intel-gpu-firmware` 修复 setup 黑屏 | `build/build-staging.sh`、`build/build-root-image.sh`、`os/Containerfile`（固件收集 + 构建断言）；`verify-image.sh` 固件段（已有，@20-23/@186-192） | 修改+验证 | B |
| P0-08 | `verify-image.sh` 版本真断言 | `build/verify-image.sh:19`（改 `cat` 为比对）；新增镜像版本/内核/载荷 digest 与 VERSION 同源断言；反例测试脚本 | 修改+新增 | B |
| P0-09 | 版本口径单一来源 | `VERSION`、`ROADMAP.md`、`build/release.sh`、`build/build-installer.sh`、`build/build-staging.sh`（固定镜像 tag / 介质文件名）；版本来源文档 | 修改+文档 | B |
| P0-10 | 发布目录清单完整 | `build/release.sh`（发布清单含 `esp.tar.zst` 等全套）、`build/build-staging.sh`（dist 终版清单）、HTTP 端点 + SHA256SUMS 校验脚本 | 修改+新增 | B |
| P0-11 | DECK-02 v3 三界面落地与真机视觉验收 | `CC/aos-launcher/{ui/launcher.slint,src/{desktop,main}.rs,Cargo.toml}`、`CC/aos-control/{ui/control.slint,src/main.rs}`、`CC/aos-notifyd/{ui/notifyd.slint,src/main.rs}`；真机截图 | 验证（代码已完成） | V |
| P0-12 | 副驾设置四项点击路径回归 | `CC/aos-shell-bar/ui/bar.slint:340`（paused 状态）、`CC/aos-agent-panel/ui/panel.slint`（observe 文案 @867-870）、`CC/aos-agent-panel/src/settings.rs`、`CC/aos-agent-chat/src/settings.rs`；真机点击截图 | 修改+验证 | B/V |

### 2.2 P1（7 条，1.3 稳健内测）

| ID | 需求摘要 | 改动模块 / 文件（精确） | 类型 | 性质 |
|---|---|---|---|---|
| P1-01 | 拆出 `aos-sysd`，先迁网络/蓝牙 | `CC/aos-comp/src/system.rs`(1307 行)、`state.rs`(952 行) → 新增 `CC/aos-sysd/`；`os/rootfs/usr/lib/systemd/user/` 新单元 | 新增+修改 | A（ADR-002） |
| P1-02 | 契约版本化 + golden + dep-lint 入 CI | `CC/aos-ipc/src/proto.rs` → 新增 `CC/aos-ipc-contract/`；`schema/*.json`、golden 样本；新建 `build/dep-lint.sh` + CI 配置 | 新增+修改 | A（ADR-001/004） |
| P1-03 | SSH SELinux relabel 首启闭环 | `os/rootfs/usr/lib/systemd/system/aos-ssh-relabel.service`（已实现，待验证）、`os/Containerfile`；`installer/core/src/firstboot.rs` 辅助保险 | 验证 | B/V |
| P1-04 | DRM 2.5h 冻结兜底挂机验证 | `CC/aos-comp/src/backend/drm.rs`（pending 500ms 超时兜底已修）；挂机脚本 + 两次截图 MD5 | 验证 | V |
| P1-05 | 账本/知识库 schema 版本 + 迁移 + 并发写 | `CC/aos-agentd/src/{store.rs,usage.rs}`（`knowledge.jsonl`/`field.json`）；新增 schema/migration 模块 | 新增+修改 | A（ADR-007） |
| P1-06 | 设备档雏形（DSI/缩放/快捷键） | 新增 device profile 配置；`CC/aos-comp/src/backend/drm.rs`、`scale.rs`；i915 quirk 收敛 | 新增 | A（ADR-006，遵守原则 7） |
| P1-07 | P0 相关零测试 crate 补测 | 11 个零测试 crate 中优先：`aos-control`、`aos-notifyd`、`aos-shell-bar`、`aos-agent-chat`、`aos-ipc` 等 | 新增 | V |

### 2.3 P2（6 条，2.0 平台化）

| ID | 需求摘要 | 改动模块 / 文件（精确） | 类型 | 性质 |
|---|---|---|---|---|
| P2-01 | Agent 引擎抽象 | 新增 `CC/aos-engine-api/`、`CC/aos-engine-opencode/`；`CC/aos-agent-chat/src/engine.rs` 迁出 | 新增+修改 | A（ADR-003） |
| P2-02 | Skill 沙箱权限 + 预算执行侧强制 | `CC/aos-skills/src/main.rs`、`CC/aos-agent-chat/src/main.rs`（权限/预算字段→执行侧强制） | 修改 | A |
| P2-03 | 插件 SDK（独立进程 + 契约 + manifest + 签名） | 新增插件 SDK crate / manifest schema / 签名工具；**前置：确认真实外部消费者（原则 7）** | 新增 | A（ADR-005） |
| P2-04 | 主题包/语言包数据化 | `CC/aos-shell-kit/src/theme.rs`、`ui/theme.slint`；`os/rootfs/usr/share/aos/themes/` | 修改 | A |
| P2-05 | 灰度升级（bootc cohort + 自动回滚） | `CC/aos-update/`、`build/nightly-snapshot.sh`、`os/` 升级单元 | 新增+修改 | A |
| P2-06 | 可观测性（离线 trace + 崩溃分析） | 新增 `CC/aos-telemetry/`；`CC/aos-crash/`；trace id 贯穿契约 | 新增 | A（ADR-004/原则 6） |

### 2.4 映射小结

- **行为修复/验证（B/V）集中在 P0**：共 12 条，全部落在 1.2，文件域集中在 `build/`、`installer/`、`aos-agent-chat`、`aos-agent-panel`、DECK 三 crate。
- **架构重构（A）集中在 P1-01/02/05/06 + P2 全部**：文件域集中在 `aos-ipc`、`aos-comp`、`aos-agentd`、`aos-agent-chat/engine.rs`，与 P0 文件域基本不重叠 → 这是可并行/可后置的物理基础。
- **注意交叉点**：`aos-agent-chat/src/main.rs` 同时承载 P0-02/03/04（行为）与 P2-02（架构），`engine.rs` 承载 P0-01（行为）与 P2-01（架构）——P0 阶段对这两个文件的修改要**克制、局部化**，避免与后续引擎抽象冲突。

---

## 3. 任务列表（按实现顺序）

> 说明：按团队交付要求给出**有序研发任务**。任务 ID 采用 `E01`~`E12`（E = Engineering），按依赖顺序排列。
> 每条含：对应需求 ID、改动文件、前置依赖、验收口径（可执行命令/真机动作）、工作量估计（人日，按 1 名工程师）。
> 依赖图见 §3.2。关键路径见 §4。

### 3.1 任务明细

#### E01 · 发布闸门可信化（版本单一来源 + 真断言 + 发布清单）
- **对应需求**：P0-08、P0-09、P0-10
- **改动文件**：`build/verify-image.sh`、`build/release.sh`、`build/build-installer.sh`、`build/build-staging.sh`、`VERSION`、`ROADMAP.md`、新增 `build/check-release-manifest.sh`、新增 `docs/versioning.md`
- **前置依赖**：无（起点）
- **验收口径**：
  - 构造反例：篡改镜像内 `/usr/lib/aos-release` 使其 ≠ `VERSION`，`./build/verify-image.sh <image>` 必须返回非零；
  - `diff <(cat VERSION) <(从镜像读版本)` 一致；内核/载荷 digest 与 `payload.json`/`SHA256SUMS` 同源断言通过；
  - `./build/check-release-manifest.sh <发布目录>` 校验 `esp.tar.zst` 等清单项齐全，`curl -I` 各 HTTP 端点 200 且 `sha256sum -c SHA256SUMS` 全 OK；
  - `VERSION` / `ROADMAP.md` / `build-*.sh` 固定镜像 tag / 介质文件名四处口径一致（写进 `docs/versioning.md`）。
- **工作量**：4 人日

#### E02 · 12-06 黑屏取证定性（P0-05 前置）
- **对应需求**：P0-06
- **改动文件**：`docs/known-issues.md`（结论回填）、新增 `docs/forensics/2026-12-06-blackscreen.md`（取证记录模板）
- **前置依赖**：无（可与 E01 并行，但需优先安排真机窗口）
- **验收口径**（真机动作，回 Windows 只读挂载）：
  - 只读挂 `AOSSTAGE`/`AOSBOOT`，读 `aos-setup-diag.log`，确认 10/11 步 `completed` 到哪一步；
  - 读 `owner.conf`（判断 `aos.*` 参数是否生效）、AOSBOOT 上 `aos-boot-report.txt`（cmdline/DRM 设备/GPU 模块/失败单元）；
  - 明确归属①（setup KMS 向导黑屏）或②（i915 DSI 黑屏 + sshd Enforcing 挂掉），在 `known-issues.md` 写结论并关闭 P0-06。
- **工作量**：1 人日（含等待真机窗口，实际执行 0.5 人日）

#### E03 · setup 固件补齐与安装器真机闭环
- **对应需求**：P0-07、P0-05
- **改动文件**：`build/build-staging.sh`、`build/build-root-image.sh`、`os/Containerfile`、`installer/core/src/{bls,grub,verify,firstboot}.rs`、`build/test-installer-v2.sh`
- **前置依赖**：E01（需可信构建/发布链）、E02（取证定性后再定修复范围）
- **验收口径**：
  - 补固件后重建镜像 `verify-image.sh` 固件段全 ok（`adlp_dmc.bin.xz`/`adlp_guc_70.bin.xz`）；
  - `<builder-host>` QEMU + OVMF：`build/test-installer-v2.sh all` happy path + fault 全绿；
  - 真机华为 MateBook E：全新盘 + 并存两路径，`fallback` 引导进桌面、不回安装器、Windows 完好；GPU 无 `wedged` / `flip_done timed out` 日志；Secure Boot 路径有结论（按 H7 环境）；
  - Intel Xe ≥1 台验证（受 H1 真机约束）。
- **工作量**：6 人日（含构建排队与真机窗口）

#### E04 · 副驾闭环真实化（真实引擎 + 授权 + 设置点击）
- **对应需求**：P0-01、P0-02、P0-12
- **改动文件**：`CC/aos-agent-chat/src/{engine,bridge,main,settings}.rs`、`CC/aos-agent-panel/{src/settings.rs,ui/panel.slint}`、`CC/aos-shell-bar/ui/bar.slint`、`build/fetch-opencode.sh`、新增真实 OpenCode 回归脚本 `tests/copilot-e2e/`
- **前置依赖**：E01（版本基线，弱依赖；文件域独立可并行）
- **验收口径**：
  - 10 个典型任务在真实 OpenCode 下成功率 ≥90%，保留日志 + 截图证据；
  - allow 任务继续 / deny 任务终止均有真机证据（含本地模型二次工具授权）；替身 CLI 验收项清零；
  - 模型/权限/观察/预算四项真机点击生效并截图（非 IPC 注入）；`bar.slint` paused 状态、`panel.slint` observe 文案修复。
- **工作量**：7 人日

#### E05 · 预算与权限安全（汇率单一来源 + 白名单边界）
- **对应需求**：P0-03、P0-04
- **改动文件**：`CC/aos-agent-chat/src/main.rs`（`USD_CNY` 去硬编码 @759、`is_read_only` 白名单 @717-720）、`CC/aos-agent-chat/src/settings.rs`、`CC/aos-agent-panel/src/settings.rs`、新增 `/etc/aos/budget.conf` 模板（`os/rootfs/etc/aos/`）
- **前置依赖**：E04（同文件域，避免并发冲突；可与 E04 合并节奏）
- **验收口径**：
  - 改配置汇率后账本按新汇率累计；到额拒单真机验证；
  - `webfetch`/`websearch` 在 read-only 下不再自动放行（单测 + 真机各一次）；白名单边界有明确定义与测试（`main.rs:890-895` 扩展）。
- **工作量**：2 人日

#### E06 · DECK-02 v3 真机视觉验收
- **对应需求**：P0-11
- **改动文件**：`CC/aos-launcher/{ui/launcher.slint,src/{desktop,main}.rs}`、`CC/aos-control/{ui/control.slint,src/main.rs}`、`CC/aos-notifyd/{ui/notifyd.slint,src/main.rs}`（代码 `[x]`，本任务做补测 + 验收）
- **前置依赖**：E01（打包需可信镜像；代码域独立可与 E02/E04 并行）
- **验收口径**：
  - `/tmp/slintcheck` 逐个编译四个 `.slint` 零 error；
  - `<builder-host>`：`cargo test -p aos-launcher`（分类/范围/最近列表测试）、`cargo build -p aos-launcher -p aos-control -p aos-notifyd`；
  - 装机后真机 `Super` / `Super+C` / `notify-send` 截图，2560×1600 与 1366×768 各一次，无溢出、无写死像素、启动器真实筛选、系统台只显真实数据。
- **工作量**：3 人日

#### E07 · 契约版本化基础（P0 收尾 + ADR-001/004）
- **对应需求**：P1-02、P1-07（部分）
- **改动文件**：新增 `CC/aos-ipc-contract/`（信封 schema + v1 适配器）、`CC/aos-ipc/src/proto.rs`（依赖改指向契约）、`schema/*.json`、golden 样本、新建 `build/dep-lint.sh` + CI 配置
- **前置依赖**：E04、E06（P0 行为稳定后再固化协议边界）
- **验收口径**：
  - `CC/aos-ipc/src/proto.rs` 全部 Event/Request 有 golden 测试且全绿（锁定当前行为，不改运行时语义）；
  - `build/dep-lint.sh` 入 CI，先固化现有 30 crate 依赖图，再阻断跨层依赖（违规构建失败）；
  - 修复 IPC 规格漂移：spec 与代码消息数对齐、`String` 类型化收敛（109 个 → 目标显著下降）。
- **工作量**：8 人日

#### E08 · 系统服务解耦（ADR-002）
- **对应需求**：P1-01
- **改动文件**：`CC/aos-comp/src/{system.rs,state.rs}` → 新增 `CC/aos-sysd/`、`os/rootfs/usr/lib/systemd/user/aos-sysd.service`、新增 `CC/aos-bus/`（订阅/背压/trace id）
- **前置依赖**：E07（契约边界先立）
- **验收口径**：
  - 杀 `aos-sysd` 桌面不中断；`aos-comp` 不再链接网络/蓝牙依赖（`cargo tree -p aos-comp | grep -E 'bluetooth|netlink'` 无输出由 dep-lint 守护）；
  - 网络/蓝牙子系统迁移后 `cargo test` 全绿，性能基线与迁移前对比无显著劣化。
- **工作量**：10 人日

#### E09 · 长稳与救援兜底闭环
- **对应需求**：P1-03、P1-04
- **改动文件**：`os/rootfs/usr/lib/systemd/system/aos-ssh-relabel.service`、`os/Containerfile`、`CC/aos-comp/src/backend/drm.rs`、新增挂机验证脚本
- **前置依赖**：E03（需重装镜像使 relabel 单元生效）
- **验收口径**：
  - 从正常菜单（无 `enforcing=0`）启动，`getenforce=Enforcing` 且 22 可连、`ls -lZ /etc/ssh/ssh_host_*_key` 为 `sshd_key_t`；
  - 挂机 >2.5h 后两次截图 MD5 不同、可正常重绘；两条救援菜单（safe graphics / text console）可用。
- **工作量**：3 人日（含挂机等待，实际动手 1 人日）

#### E10 · 数据结构演进（账本/知识库 schema + 设备档）
- **对应需求**：P1-05、P1-06
- **改动文件**：`CC/aos-agentd/src/{store.rs,usage.rs}`、新增 schema/migration 模块、新增 device profile 配置、`CC/aos-comp/src/{backend/drm.rs,scale.rs}`
- **前置依赖**：E07
- **验收口径**：
  - schema 版本迁移测试通过；并发写不丢数据；
  - 用 profile 启动第二机型（华为 MateBook E 配置化），不改核心代码；设备档抽象遵循原则 7（仅在有真实第二机型需求时落地完整适配）。
- **工作量**：7 人日

#### E11 · 平台化（引擎抽象 + Skill 沙箱 + 主题/语言 + 灰度 + 可观测）
- **对应需求**：P2-01、P2-02、P2-04、P2-05、P2-06
- **改动文件**：新增 `CC/aos-engine-api/`、`CC/aos-engine-opencode/`、`CC/aos-telemetry/`；`CC/aos-agent-chat/src/engine.rs`（迁出）、`CC/aos-skills/src/main.rs`、`CC/aos-shell-kit/src/theme.rs`、`CC/aos-update/`、`build/nightly-snapshot.sh`
- **前置依赖**：E08、E10
- **验收口径**：
  - 不改面板代码即可切换引擎 adapter；权限策略与预算在执行侧真正生效（不止字段声明）；
  - 主题/语言包随数据分发无需改代码；按 cohort 分批部署 + 触发条件自动 rollback；trace 可离线导出、崩溃报告自动生成。
- **工作量**：15 人日

#### E12 · 插件 SDK（ADR-005，条件触发）
- **对应需求**：P2-03
- **改动文件**：新增插件 SDK crate / manifest schema / 签名工具（独立进程 + 契约通信）
- **前置依赖**：E11 + **决策门**：确认存在真实外部消费者（原则 7；对应 PRD 待确认问题 3）
- **验收口径**：第三方发布一个可用面板，全程不改核心代码；独立 uid + `SO_PEERCRED` + 权限 manifest + 签名生效。
- **工作量**：10 人日（**若原则 7 判定无消费者，则本任务整体推迟，不计入 2.0**）

### 3.2 任务依赖图

```mermaid
flowchart TD
    E01[E01 发布闸门可信化<br/>P0-08/09/10 · 4d]
    E02[E02 黑屏取证定性<br/>P0-06 · 1d]
    E03[E03 固件补齐+安装器真机<br/>P0-07/05 · 6d]
    E04[E04 副驾闭环真实化<br/>P0-01/02/12 · 7d]
    E05[E05 预算与权限安全<br/>P0-03/04 · 2d]
    E06[E06 DECK v3 视觉验收<br/>P0-11 · 3d]
    E07[E07 契约版本化基础<br/>P1-02/07 · 8d]
    E08[E08 系统服务解耦<br/>P1-01 · 10d]
    E09[E09 长稳与救援兜底<br/>P1-03/04 · 3d]
    E10[E10 数据结构演进<br/>P1-05/06 · 7d]
    E11[E11 平台化<br/>P2-01/02/04/05/06 · 15d]
    E12[E12 插件 SDK 条件触发<br/>P2-03 · 10d]

    E01 --> E03
    E02 --> E03
    E01 -.弱依赖.-> E04
    E04 --> E05
    E01 -.打包排队.-> E06
    E04 --> E07
    E06 --> E07
    E07 --> E08
    E03 --> E09
    E07 --> E10
    E08 --> E11
    E10 --> E11
    E11 -->|决策门:有真实消费者| E12

    classDef p0 fill:#ffe6e6,stroke:#c00
    classDef p1 fill:#fff4e0,stroke:#d80
    classDef p2 fill:#e8f0ff,stroke:#06c
    class E01,E02,E03,E04,E05,E06 p0
    class E07,E08,E09,E10 p1
    class E11,E12 p2
```

---

## 4. 实现顺序与并行策略

### 4.1 阶段化顺序

| 阶段 | 任务 | 顺序理由 |
|---|---|---|
| **第 0 波（解锁）** | E01 ∥ E02 | 发布闸门先立，否则后续镜像不可信；黑屏取证需抢真机窗口，与 E01 并行不占构建机 |
| **第 1 波（P0 攻坚）** | E03（取证后）∥ E04 ∥ E06 | E03 占构建机 + 真机；E04/E06 改 compositor 独立文件域，不占构建机 → 与 E03 取证等待期并行 |
| **第 1 波收尾** | E05 | 与 E04 同文件域（`main.rs`），串行避免冲突，紧跟 E04 |
| **第 2 波（1.3 解耦）** | E07 → E08 ∥ E10；E09（E03 后即可） | 契约边界先立（E07）；E08/E10 文件域不同可并行；E09 只等镜像重装 |
| **第 3 波（2.0）** | E11 → E12 | 平台化能力依赖解耦完成；E12 受决策门约束 |

### 4.2 可并行（不同文件域/资源域）

- **E01 ∥ E02**：改 `build/` vs 真机取证，零文件重叠。
- **E03 ∥ E04 ∥ E06**（前提：E02 已出结论）：`installer/`+`build/` vs `aos-agent-chat`/`aos-agent-panel` vs DECK 三 crate，文件域不重叠；但 E03 独占 `<builder-host>`，E04/E06 的打包步骤要与 E03 错峰排队。
- **E08 ∥ E10**：`aos-comp`/`aos-sysd` vs `aos-agentd`/device profile，文件域不重叠。
- **E09 挂机等待期**：挂机 >2.5h 是被动等待，期间可推进 E07/E08 的编码工作。

### 4.3 必须串行（依赖链）

- **E02 → E03**：黑屏定性是安装器闭环修复范围的前置，不可颠倒。
- **E04 → E05**：同改 `aos-agent-chat/src/main.rs`，避免并发写冲突。
- **E07 → E08/E10**：协议契约边界未立就拆服务/改 schema，会失去回归基线。
- **E08/E10 → E11 → E12**：平台化建立在解耦之上；插件 SDK 还受决策门约束。

### 4.4 关键路径（Critical Path）

```
E02(1d) → E03(6d) → E09 的非等待部分 → ... 
```

细算两条候选最长链：

- **链 A（构建/真机主导）**：`E01(4d) → E03(6d) [含构建排队+真机窗口]` —— 但 E02 与 E01 并行，E03 实际受 E01/E02 中较晚者约束。
- **链 B（架构主导，最长）**：`E04(7d) → E07(8d) → E08(10d) → E11(15d) → E12(10d) = 50d`（2.0 全量）。

**结论**：
- **1.2 关键路径**：`E01(4d) → E03(6d)`，叠加 E04(7d)、E06(3d) 并行 —— 受 `<builder-host>` 构建排队和真机窗口（H1/H2）约束，**日历工期取决于真机窗口而非纯人日**，乐观估计 3 周、含真机等待 4~5 周。
- **1.3 关键路径**：`E04/E06 → E07(8d) → E08(10d) → E10(7d 并行)`，约 5~6 周。
- **2.0 关键路径**：`E08 → E11(15d) → E12(10d，条件)`，E12 可被原则 7 砍掉。

> 排期建议：把 E01/E02 放在第 1 周最优先；E03 的真机窗口提前预约；E04/E06 同周并行启动以摊薄 E03 的等待成本。

---

## 5. 里程碑与出口条件

> 对齐 PRD 第 5 节版本节奏。出口条件均为可验证判据。

### 5.1 里程碑 M-1.2（内测门槛，条件 Go / 公开发布 No-Go）

| 出口条件 | 判据 | 对应任务/指标 |
|---|---|---|
| P0 三阻塞全关闭 | 副驾替身验收清零、安装器真机两路径通过、预算/权限改配置生效 | E02/E03/E04/E05；G1/G2/G4 |
| 发布闸门可信 | 版本反例测试失败、发布清单齐全、四处口径统一 | E01；G3 |
| DECK-02 v3 视觉验收 | 两分辨率真机截图无溢出 | E06；G4 |
| QA 健康度 ≥75/100 | 由 52 提升，每个 P0 有可复现命令/真机证据 | 全 P0；G4 |
| 长稳兜底（G5 部分） | SSH Enforcing 可连、DRM 挂机通过、救援菜单可用 | E09 可延至 1.3，但 G5 是关键目标，尽量在 1.2 拿到 SSH/DRM 证据 |
| **公开发布仍 No-Go** | 不因内测达标而放行公开发行 | 产品/工程共同约束 |

### 5.2 里程碑 M-1.3（稳健内测）

| 出口条件 | 判据 | 对应任务 |
|---|---|---|
| 崩溃域隔离 | 杀 `aos-sysd` 桌面不中断、`aos-comp` 不链接网络/蓝牙依赖 | E08 |
| 协议按 topic 定向测试 | v1 golden 全绿、CI 阻断跨层依赖、规格漂移修复 | E07 |
| SSH / 长稳兜底 | Enforcing 下 SSH 可连、>2.5h 挂机通过 | E09 |
| 数据结构可演进 | schema 迁移测试通过、第二机型用 profile 启动 | E10 |
| 零测试 crate 补测 | P0 相关零测试 crate 补测、CI 全绿 | E07/P1-07 |

### 5.3 里程碑 M-2.0（平台化）

| 出口条件 | 判据 | 对应任务 |
|---|---|---|
| 换引擎不改面板 | 不修改面板代码切换 engine adapter | E11 |
| 第三方可用面板 | 第三方不接触核心代码交付一个可用面板（**前提：确认真实消费者**） | E12（条件） |
| 灰度升级自动回滚 | 按 cohort 分批 + 触发条件 rollback | E11 |
| 可观测 | trace 离线导出、崩溃报告自动生成 | E11 |
| **公开发布 Go 评审** | QA/放行标准达标并经审批人签字 | 待明确 D7 |

---

## 6. 风险与缓解（研发侧 8 条）

| # | 风险 | 概率 | 影响 | 缓解 | 触发后回退方案 |
|---|---|---|---|---|---|
| R1 | **12-06 黑屏取证失败/证据不全**（AOSSTAGE/AOSBOOT 挂载后日志缺失） | 中 | 高 | 严格按 E02 取证清单一次读全（diag log/owner.conf/boot report）；请用户回 Windows 只读挂载，绝不写挂载 | 若仍无法定性，退化为"两假设并行修复"：同时补固件(P0-07)与排查 sshd relabel 生效，并在真机加 boot report 增强后再取证 |
| R2 | **真机资源不足**（H1：只有一台华为机，Intel Xe/Mac 待配合） | 高 | 高 | 提前预约真机窗口；一次上机跑完所有断言；用 QEMU+OVMF 场景矩阵覆盖尽可能多的前置 | 真机缺失的机型只给"QEMU 通过 + 文档指引"结论，真机项保持 P0 阻塞挂起，不虚假关闭 |
| R3 | **协议双栈复杂度失控**（P1-02：spec 8/8 vs 代码 47/67、109 个 String） | 中 | 高 | golden 测试先锁定当前行为再动协议；按 topic 灰度、双栈限一个发布周期；自动化转换脚本 | 若漂移面超预期，缩小到"信封 v2 承载 + v1 原样透传"，不追求 109 个 String 全类型化 |
| R4 | **i915 DSI 补丁随内核升级失效**（H4：三补丁未入主线，v7.3 需复核 apply） | 高 | 中 | 正式编译前用真机 7.3.4 headers 复核 `git apply --check`；下游 override 模块方式；保留可启动备份内核 + SSH | 补丁失效则回退到已知可用的 v7.2 + `muyuawa` override 组合，禁止自动关屏/休眠；不外扩到主线等待 |
| R5 | **发布链伪绿未根除**（P0-08 反例覆盖不全） | 中 | 高 | E01 构造明确反例（镜像版本≠VERSION、缺 esp.tar.zst、digest 不匹配）逐一验证必须失败 | 反例未全拦截前，暂停该镜像进入真机验收；人工双人复核发布清单 |
| R6 | **构建机单点/外部源故障**（H2：Fedora 44 updates 404 曾发生） | 中 | 中 | 构建脚本加 `--disablerepo='*updates*' --skip-unavailable` 降级；构建窗口错峰；产物本地缓存 | 外部源故障时用已缓存 payload + 本地镜像继续，记录临时降级到工作区改动并事后入库 |
| R7 | **arch 重构污染 P0 回归基线**（P0 与 P1 同改 `main.rs`/`proto.rs`） | 中 | 中 | P0 阶段对交叉文件局部化修改；golden 测试先锁定；T05 严格后置 | 若 P0 未稳，冻结架构重构，优先保 1.2 出口；架构任务整体顺延一版 |
| R8 | **Secure Boot 签名链缺失阻塞真机**（H7：滚动更新内核非 Fedora 签名） | 高 | 中 | 1.2 验收限定 Secure Boot 关闭环境或仅 setup 阶段 Fedora 签名内核；签名策略立项待拍板（D8） | 若目标真机强制 Secure Boot 开启，则该真机项降级为"setup 阶段验证通过 + 文档说明签名限制"，不据此阻塞 1.2 其余出口 |

---

## 7. 验收与测试口径

### 7.1 分层验证体系

| 层级 | 手段 | 覆盖任务 | 关联成功指标 |
|---|---|---|---|
| **单测** | `cargo test`（workspace + 各 crate）、`cargo test -p aos-agent-chat`、`-p aos-launcher`、`-p aos-ipc` | E04/E05/E06/E07 | G4（QA 健康度）、G1 |
| **golden 测试** | `CC/aos-ipc-contract/` 每 topic 一组样本快照；`proto.rs` 全 Event/Request 锁定 | E07 | G4、架构度量（回归范围按 topic） |
| **契约/CI 闸门** | `build/dep-lint.sh` 阻断跨层依赖；`verify-image.sh` 多源断言 | E01/E07 | G3、G4 |
| **构建期断言** | `buildah`/`chroot` 内校验固件、软链（`-L || -e`）、SHA256SUMS 同源 | E01/E03 | G3 |
| **QEMU 场景矩阵** | `build/test-installer-v2.sh`：全新盘/双启动/空间不足压缩/Secure Boot 关闭 + 故障注入 | E03 | G2 |
| **真机清单** | 华为 MateBook E 全新盘+并存、Intel Xe；截图/SSH/MD5/救援菜单 | E02/E03/E04/E06/E09 | G1/G2/G5 |

### 7.2 阶段验收命令速查

```bash
# 发布闸门（E01）
./build/verify-image.sh <image>                       # 反例必须失败
./build/check-release-manifest.sh <release-dir>        # esp.tar.zst 等清单齐全
curl -I http://<builder-host>:8000/.../esp.tar.zst     # 200 + sha256sum -c

# 安装器 QEMU 场景矩阵（E03）
build/test-installer-v2.sh prepare && ... all          # happy path + fault 全绿

# 副驾与设置（E04/E05）
cargo test -p aos-agent-chat -p aos-agent-panel         # 授权/白名单/预算单测
# 真机：10 任务成功率脚本 + allow/deny 截图 + 四项点击截图

# DECK v3（E06）
/tmp/slintcheck <每个 .slint>                          # 零 error
cargo test -p aos-launcher && cargo build -p aos-launcher -p aos-control -p aos-notifyd

# 契约与解耦（E07/E08）
cargo test                                             # golden 全绿
build/dep-lint.sh                                      # 跨层依赖阻断
pkill aos-sysd                                         # 桌面不中断

# 长稳与救援（E09）
getenforce                                             # Enforcing
ls -lZ /etc/ssh/ssh_host_*_key                         # sshd_key_t
# 挂机 >2.5h 后两次 grim 截图 MD5 不同
```

### 7.3 与 PRD 成功指标的对应关系

| PRD 指标 | 验证任务 | 达标判据 |
|---|---|---|
| G1 副驾真实闭环 | E04 | ≥90% 任务成功率、allow/deny 证据、替身清零 |
| G2 安装器真机 | E02/E03 | MateBook E 两路径 + Xe、黑屏定性关闭、Secure Boot 有结论 |
| G3 发布闸门 | E01 | 版本反例失败、清单齐全、口径统一 |
| G4 内测达标 | 全 P0 + E07 | QA ≥75、P0 有证据、零测试 crate 补测 |
| G5 长稳兜底 | E09 | DRM 2.5h MD5 不同、SSH Enforcing、救援菜单可用 |

---

## 8. 研发侧待明确事项（需拍板的技术依赖）

> 与 PRD 第 7 节待确认问题呼应，但从研发实现角度重述（标注研发阻塞点）。

| # | 待明确事项 | 研发阻塞点 | 关联 PRD/任务 |
|---|---|---|---|
| D1 | **预算汇率权威来源**：固定配置 / 在线 API / 用户自定？默认 7.2 是否保留为初值？ | 决定 E05 配置来源与离线行为（无网时如何取值），影响账本累计口径 | PRD Q4 / E05 |
| D2 | **机型优先级与真机窗口**：1.2 先攻华为 MateBook E 还是 Intel Xe？MacBook Air 2015 是否纳入本轮？谁提供真机、何时？ | 直接决定 E02/E03 排期与 QEMU 矩阵取舍；是 R2 的前置 | PRD Q2/Q6 / E02/E03 |
| D3 | **12-06 黑屏取证执行人**：回 Windows 只读挂 AOSSTAGE/AOSBOOT 由谁执行、何时？ | E02 的硬前置，无人执行则 E03 无法启动 | PRD Q6 / E02 |
| D4 | **第三方面板/插件是否真有消费者**：若无，按原则 7 推迟 | 决定 E12 是否进入 2.0；无消费者则整体不做 | PRD Q3 / E12 |
| D5 | **i915 DSI 补丁策略**：下游 override（`muyuawa`）是否正式纳入镜像？内核升级到 7.3+ 时的复核责任人与流程？ | 决定 E03 固件/补丁打包方式与 R4 缓解落地 | known-issues #8 / E03/E10 |
| D6 | **DECK v3 通知中心长坞是否纳入**：若做需另开合成器入口 spec | 决定 E06 范围是否扩张（当前 spec 明确不做） | PRD Q5 / E06 |
| D7 | **公开发布放行标准与审批人**：QA ≥75 后 No-Go→Go 的签字人 | M-2.0 出口"公开发布 Go 评审"的责任主体 | PRD Q7 / M-2.0 |
| D8 | **Secure Boot 签名策略**：MOK / 自签 CA 是否立项？1.2 是否只接受 Secure Boot 关闭的验收环境？ | 决定 E03 真机验收环境与 H7/R8 的处理 | PRD Q8 / E03 |

---

## 附录 A：ADR 编号一致性对照

| ADR（架构文档） | 决策 | 本计划落实任务 |
|---|---|---|
| ADR-001 | 契约版本化 + 双栈迁移 | E07 |
| ADR-002 | 拆出 `aos-sysd` | E08 |
| ADR-003 | Agent 引擎抽象层 | E11 |
| ADR-004 | 保留 NDJSON，不上 protobuf | E07（信封层版本化，传输不变） |
| ADR-005 | 插件独立进程 + 契约通信 | E12（条件） |
| ADR-006 | 设备档抽象硬件差异 | E10 |
| ADR-007 | 知识库 schema 版本与迁移 | E10 |

> 架构原则 7（不为假设扩展买单）落地为 E12 的决策门：无真实外部消费者则不投插件 SDK。

## 附录 B：本计划与 PRD 需求覆盖核对

- P0：P0-01~12 → E01(08/09/10)、E02(06)、E03(05/07)、E04(01/02/12)、E05(03/04)、E06(11) ✓ 全覆盖
- P1：P1-01~07 → E08(01)、E07(02/07)、E09(03/04)、E10(05/06) ✓ 全覆盖
- P2：P2-01~06 → E11(01/02/04/05/06)、E12(03) ✓ 全覆盖
