# AOS 固件自控轨：coreboot / Libreboot 参考机选型与构建链

- 日期：2026-12-09
- 作者：software-engineer（AOS 研发组）
- 状态：**研究结论，未上真机**。所有硬件/固件结论都标了来源；查不到的写「未核实」，不做推断性断言。
- 关联：Task #6 ④（A/B 双槽 + 代际回滚）、Task #4（linux 6.18.67 最小 CONFIG，i915 作为模块）

---

## 0. 结论（TL;DR）

1. **推荐参考机：Lenovo ThinkPad T480（Kaby Lake-R，核显版）**。唯一同时满足「Libreboot 有正式移植 + 6.18.67 i915 明确支持其 GPU + 内屏 14" 高分 + 可上 32 GB 以上内存」的机型。内存容量是自举链的硬门槛，这一条把另外两台淘汰出主位。
2. **备选：HP EliteBook 840 G2**（Broadwell-U，最便宜、eDP 明确、可 32 GB）。**兜底：ThinkPad T440p**（Haswell，CPU 可换、最好拆、最"野"，但 16 GB 上限 + 2013 年机器）。
3. **必须说清楚的话**：这三台**没有一台是"固件自由"的**。三台都需要闭源内存初始化二进制（T480 要 Intel FSP，另两台要 `mrc.bin`），都需要闭源 CPU 微码，Intel ME 只能削减不能移除。所谓"自控"的真实含义是：**你能自己编译、自己签、自己刷、自己救砖**，而不是"没有二进制"。
4. **固件层 A/B 双槽在这三台上都放不下**（T480 flash 16 MB，CBFS 已占 9 MB）。A/B 只能在 **OS 侧**做，固件只提供「可写的持久启动选择变量」。详见 §4.1。

---

## 1. 候选机选型

### 1.1 总览

| | **A. ThinkPad T480**（推荐） | **B. HP EliteBook 840 G2** | **C. ThinkPad T440p** |
|---|---|---|---|
| 年份 / 定位 | 2018，14" 商务 | 2014，14" 商务 | 2013，14" 商务 |
| CPU | Kaby Lake-U / Kaby Lake-R（7/8 代），如 i5-8250U、i7-8650U | Broadwell-U（5 代），i5-5200U → i7-5600U | Haswell（4 代），**Socket 可换**，i5-4300M → i7-4940MX |
| 最大内存 | Libreboot 页面写 **64 GB（2×32 GB DDR4）**；Lenovo 官方口径 32 GB（2×16）——**两者冲突，未核实** | 顶栏写 16 GB（2×8），Expanded 写 **32 GB（2×16 DDR3L）**——同一页面自相矛盾，**未核实** | 16 GB（2×8 GB DDR3L） |
| 核显 / PCI ID | UHD 620 / `0x5917` | HD 5500 / `0x1616` | HD 4600 / `0x0416` |
| 6.18.67 i915 | ✅ `INTEL_KBL_GT2_IDS` | ✅ `INTEL_BDW_GT2_IDS`（含 ULT 子宏） | ✅ `INTEL_HSW_GT2_IDS` |
| 内屏接口 | eDP（**页面未明写，未核实**）；分辨率 1366×768 → 2560×1440 | **eDP**（页面明写）；1366×768 → 1920×1080 | **eDP**（coreboot 文档明写 "internal (eDP)"） |
| Flash | 1× SOIC-8 16 MB（系统固件）；另有独立 Thunderbolt flash | 2× SOIC-8：16 MB 主 + 2 MB HP Sure Start；EC 固件在 4 MB 内 | 2× SOIC-8：8 MB + 4 MB |
| 刷写方式 | **只能外部编程器**（原厂固件下内部刷写 = N） | **只能外部编程器**（原厂固件写保护）；装机后可用 `flashprog -p internal --ifd -i <region>` 分区升级 | 外部编程器；IFD 解锁后可内部刷 |
| Libreboot 难度 | Complex | Complex | Complex |
| 已知硬伤 | `thinkpad_acpi` 不加载；Thunderbolt 导致 S3 resume 失败；MX150 dGPU 不工作；smartcard/NFC 未测 | dGPU（R7 M260X）需 VBIOS blob，未测；部分机器刷后橙灯不亮，需拔 CMOS 电池；WiFi 键无效 | 主板序列号取不到；dGPU 在 Windows 下不工作；刷完可能要重插电源才能开机 |
| 适用判断 | **主参考机**：唯一能上大内存 + i915 现代 | 最便宜，适合当"第二台/救砖练习机" | 最"野"，CPU 可换，但 16 GB 是死限 |

### 1.2 GPU ↔ 6.18.67 i915 逐项核对（证据到 file:line）

内核树：VM `~/kernel-build/src/linux-6.18.67`（Task #4 编译用的同一棵树）。

| 机型 | 设备 ID | `include/drm/intel/pciids.h` | `drivers/gpu/drm/i915/i915_pci.c` |
|---|---|---|---|
| T480 | `0x5917`（Mobile GT2） | `:437`，属 `INTEL_KBL_GT2_IDS`（宏起始 `:433`） | `:837` `INTEL_KBL_GT2_IDS(INTEL_VGA_DEVICE, &kbl_gt2_info)` |
| 840 G2 | `0x1616`（GT2 ULT） | `:292`，属 `INTEL_BDW_ULT_GT2_IDS`（`:291`），被 `INTEL_BDW_GT2_IDS`（`:298`）展开包含 | `:826` `INTEL_BDW_GT2_IDS(..., &bdw_gt2_info)` |
| T440p | `0x0416`（GT2 mobile） | `:226`，属 `INTEL_HSW_GT2_IDS`（宏起始 `:222`） | `:822` `INTEL_HSW_GT2_IDS(..., &hsw_gt2_info)` |

结论：三台 GPU 都在 6.18.67 的 i915 PCI 表里，**开箱即用，不需要 `i915.force_probe=`**。Task #4 产出的 `i915.ko`（9,042,232 B，22 个模块里最大）就是这三台的显示驱动。

### 1.3 内屏：为什么这三台不涉及 DSI 风险

- 三台内屏都是 **eDP**，走 DDI 通道，和 DSI 无关。
- 6.18.67 的 DSI 是硬门控的：`intel_ddi.c:5056-5058` `assert_has_icl_dsi()` 只放行 `alderlake_p || tigerlake || DISPLAY_VER==11`；`icl_dsi.c:371,392` 处理 ADL-S/P，`:467,580` 处理 JSL/EHL；`i915_pci.c:861` 为 `INTEL_ADLP_IDS`、`:862` 为 `INTEL_ADLN_IDS`——**ADL-N 复用 adl_p_info，但门控里没有 `alderlake_n`**。
- 推论（对 AOS 有直接价值）：**ADL-N 平板/二合一的内屏 DSI 在 6.18.67 上拿不到 `icl_dsi_init`**，只能走 eDP。MateBook E 那类 ADL-P + OLED eDP 机器在门控内，但**其固件（Boot Guard + FSP）不可能自控**，详见 §3。

---

## 2. 固件构建链

### 2.1 两条路径

| | 路径 1：Libreboot（`lbmk`）**推荐** | 路径 2：直接 coreboot |
|---|---|---|
| 干什么 | 拉 coreboot + payload，打 Libreboot 的补丁集（含 deblob、deguard、H8/MEC EC 驱动、CFR 选项菜单） | 自己 `git clone` coreboot，自己写 board config |
| 优点 | 一条命令出 ROM；板级细节已调好；有社区验证过的 target | 完全掌控；能自己加 A/B、加 vboot、改 CBFS 布局 |
| 缺点 | 版本跟上游有偏移；改板级行为要学 `lbmk` 的 config 机制 | 板级调参全靠自己；T480 的 EC/Thunderbolt 细节坑很多 |
| 建议 | **先用路径 1 把机器跑起来并备份原厂 dump**，再考虑路径 2 做定制 | 第二阶段 |

### 2.2 命令与依赖（官方文档口径）

```bash
# 依赖（Libreboot 自带分发行版脚本，支持 Debian/Ubuntu/Fedora/Arch/Void）
./mk dependencies ubuntu          # 或 ./mk dependencies debian / fedora41 / arch

# 列出可用 target
./mk -b coreboot list

# 构建（T480 官方 target 名，来自 libreboot.org/docs/install/t480.html）
./mk -b coreboot lenovo_thinkpad_t480_16mb
# HP 840 G2（同一 ROM 兼容 720/740/750/820/840/850 G2、ZBook 14/15u G2）
./mk -b coreboot hp_elitebook_820g2_12mb

# 多线程
export XBMK_THREADS=16
```

- `lbmk` 会自动构建 payload（SeaBIOS / GRUB / EDK2 / U-Boot）和交叉工具链，**不需要**手工 `make crossgcc`。
- 前置：`git config --global user.name/user.email` 必须设好（`lbmk` 大量用 git 下载+打补丁）；系统时间必须准（HTTPS 握手会失败）。
- **不要**在 eCryptfs 上跑（文件名长度限制）；LUKS 没问题。
- 构建机要求见 `libreboot.org/docs/maintain/#system-requirements`（本文未核实具体数字）。

### 2.3 刷写链路（这是真正的风险点）

```
原厂固件 ──外部编程器──> 备份 dump（两份，必须校验）
        └─> me_cleaner / deguard / ifdtool / nvmutil 预处理
        └─> flashprog -p serprog:dev=/dev/ttyACM0,spispeed=16M -w ...
```

- 工具：`flashprog`（Libreboot 维护的 flashrom 分支）、Raspberry Pi Pico 跑 `serprog`，或 CH341A。
- T480 特殊坑（原文）：`ifdtool` 改 MAC 必须带 `--platform sklkbl`，否则 IFD 处理错；刷之前**必须断开内置电池**；要 UART 就别升到最新 Lenovo 固件，用 `n24ur39w`。
- HP G2 特殊坑（原文）：必须先擦 2 MB Sure Start 芯片，否则 EC 会从备份里把机器变砖；刷 16 MB 镜像时要 `dd` 补 4 MB 零且**不要碰** 4 MB EC 区。
- **release ROM 必须插入厂商 blob 才能刷**，否则「result in a bricked machine」（Libreboot 原文）。

### 2.4 一次性成本（粗估，未核实价格）

编程器：Pi Pico 跑 `serprog`（最便宜）或 CH341A + SOIC-8 测试夹（三台都不用焊）。时间：首次拆机 + 双份 dump + 校验 + 刷写约半天到一天，之后迭代只走内部刷写。

---

## 3. 不可自控清单（诚实版）

### 3.1 表格

| 部件 | 能否自控 | 依据 |
|---|---|---|
| **Intel ME** | ❌ 不可移除，只能削减 | `me_cleaner` README：「can be neither disabled nor reimplemented, as it is tightly integrated in the boot process and is signed」 |
| **Intel Boot Guard** | ❌ 熔丝已烧 | T480 靠 `deguard` 关闭——这是**绕过**，不是"自由"；关闭后 ME 的验证链失效，属于非官方状态 |
| **Intel FSP（T480/KBL）** | ❌ 闭源二进制 | `coreboot@main:src/soc/intel/skylake/Kconfig`：`select HAVE_INTEL_FSP_REPO`、`FSP_FD_PATH default "3rdparty/fsp/KabylakeFspBinPkg/Fsp.fd"` |
| **`mrc.bin`（T440p/840 G2）** | ❌ 闭源二进制，缺了不启动 | `src/northbridge/intel/broadwell/Kconfig`：`HAVE_MRC`「Note: Without this binary coreboot will not work」；Haswell 见 `doc.coreboot.org/northbridge/intel/haswell/mrc.bin.html`：「All Haswell boards supported by coreboot currently require a proprietary blob」 |
| **CPU 微码** | ❌ 闭源，必须打进 CBFS | `src/soc/intel/skylake/Kconfig`：`select SUPPORT_CPU_UCODE_IN_CBFS` |
| **EC 固件** | ❌ 闭源，独立于 BIOS 更新 | T480 `MEC1653`；HP G2 `SMSC MEC1324`「in main boot flash」；T440p `EC_LENOVO_H8` |
| **VBT（显示时序表）** | ❌ 从原厂固件提取的二进制 | `sklkbl_thinkpad/Kconfig`：`select INTEL_GMA_HAVE_VBT`；libgfxinit 是自由代码，但读的是 VBT 数据 |
| **Thunderbolt 固件** | ❌ 独立 flash，闭源 | T480 有单独 TB flash，`flashprog` 刷错会报尺寸不符 |
| **HP Sure Start** | ❌ 私有 2 MB flash | 必须擦除，否则变砖 |
| **TPM 固件** | ❌ 闭源（HP G2 为 SLB 9660） | 升级到 TPM 2.0 与原厂 ROM 不兼容 |
| **面板 EDID / SSD 固件 / 电池 BMS** | ❌ | 行业通例，本文未逐项核实 |

### 3.2 ME 的真实边界（直接引原文，不美化）

- Gen 2（Nehalem–Broadwell，ME 6–10）：删到只剩 `ROMP` + `BUP`，体积 1.5 MB → ~90 KB。
- Gen 3（Skylake 起，ME ≥ 11）：只剩 `rbe` + `kernel` + `syslib` + `bup`，2 MB → ~300 KB。
- 「On some boards the OEM firmware fails to boot without a valid Intel ME firmware」——即**削减本身有变砖风险**。

**给主理人的一句话**：AOS 的固件自控度应该表述为「**可自行编译、自行签、自行刷、自行救砖的固件栈**」，而不是「自由固件」。写 PRD/对外材料时不要用后者。

---

## 4. 与 AOS 的接口

### 4.1 A/B 双槽（Task #6 ④）——先说结论

**固件层 A/B 在这三台上都做不到**：

- T480：flash 16 MB，`sklkbl_thinkpad/Kconfig` 里 `CBFS_SIZE default 0x900000`（9 MB）→ 两份 BIOS region 需 18 MB > 16 MB。
- 840 G2 / T440p：容量更小或相当，且要留 ME/GBE/EC region。

所以 A/B 只能落在 **OS 侧**，固件要做的事只有一件：**提供一个掉电不丢、且不依赖 rootfs 的「下次启动选哪个槽」的存储**。三条可选接口：

| 方案 | 固件要求 | 掉 rootfs 后还能回滚吗 | 评价 |
|---|---|---|---|
| **EDK2 payload + SMMSTORE**（推荐） | `PAYLOAD_EDK2` + `SMMSTORE`，变量存在 flash NVRAM | ✅ 能 | `sklkbl_thinkpad/Kconfig` 已有 `select DRIVERS_OPTION_CFR_ENABLED if PAYLOAD_EDK2 && SMMSTORE`，说明该组合是这块板的一等公民。AOS 用 `BootNext`/`BootOrder` 写「下一槽 + 尝试计数」 |
| SeaBIOS payload + ESP 内 `grub.cfg` | 无 | ❌ 不能（rootfs/ESP 坏了就一起坏） | 最省事但最脆 |
| 裸机自研：在 flash 里划一个 `AOSBOOT` region | 自己改 FMAP + 写 flash 驱动 | ✅ 能 | 最彻底，但要自己处理 flash 写保护/掉电原子性，**不建议第一阶段做** |

配套建议：
- 内核 cmdline 带 `aos.slot=a|b`、`aos.generation=N`；回滚判据用现有的 `WillStore::generation`（Task #3 已实现），即「generation 单调递增 + 启动成功才提交」。
- 固件升级本身**不做** A/B，改为「单槽 + 可恢复的 USB 救砖路径」：`flashprog -p internal --ifd -i bios -w`（HP 页面给的四条命令就是模板），出问题用外部编程器 + 之前的 dump 还原。

### 4.2 其他接口点

1. **GPU 后端**：三台都是 i915 + eDP，AOS 的 `aos-comp` 走 DRM/KMS 即可；Task #4 的 `CONFIG_DRM_I915=m` 直接适用，不需要改固件。
2. **休眠/唤醒**：`sklkbl_thinkpad/Kconfig` 有 `select HAVE_ACPI_RESUME`，S3 可用；但 T480 的 Thunderbolt 会让 S3 resume 失败（Libreboot 原文），**参考机上要在固件里禁用 TB**。
3. **TPM**：`select MAINBOARD_HAS_TPM2` + `MEMORY_MAPPED_TPM`，可做 measured boot——但 TPM 固件闭源，只能当"增强"不能当"信任根"。
4. **串口调试**：`sklkbl_thinkpad/Kconfig` 里 `CONSOLE_SERIAL default n`；EHCI debug 可用（T440p 文档明写右侧非充电 USB2 口）。做固件调试时建议先开 `CONSOLE_SERIAL`。
5. **救砖兜底**：三台都是 SOIC-8 可夹，**不需要焊接**，这是选它们而不是 WSON-8 机型（如 X200S/T400S）的关键理由。

---

## 5. 风险与「未核实」清单

| # | 事项 | 状态 |
|---|---|---|
| 1 | T480 内屏是否 eDP（Libreboot 页面只给分辨率区间，未写 eDP/LVDS）；T480 内存 32 GB（Lenovo）vs 64 GB（Libreboot）；HP 840 G2 内存 16 GB vs 32 GB（同页自相矛盾） | **全部未核实**。选型按 32 GB 保守估算，买机器前必须实测 |
| 2 | Libreboot 当前 release tag / coreboot 基线版本 | **未核实**（doc.coreboot.org 页脚显示 `26.09-986-ga0a65a88f04`，Libreboot 侧未锁定） |
| 3 | 三台二手价格与成色 | **未核实** |
| 4 | T480 上 `aos-comp`（Smithay + DRM）实跑帧率 | **未验证**——只有 i915 模块编译通过的证据，没有真机 KMS 输出 |
| 5 | 削减 ME 后 T480 是否稳定（libreboot 已做过，但个体差异） | 依赖 Libreboot 的验证，**我方未独立验证** |
| 6 | 840 G2 刷后橙灯不亮的触发条件 | Libreboot 原文即「not yet confirmed scientifically」 |

---

## 6. 建议（给主理人的决策项）

1. **买 1 台 T480 核显版 + 1 台 HP 840 G2**。T480 做主参考机，HP 当"第二台/救砖练习机"（便宜、拆机简单、eDP 明确）。T440p 先不买——16 GB 内存对自举链是硬约束。
2. **先做"备份 + 刷 + 救砖"演练，再谈 AOS 移植**。第一次刷写必须在有第二台可用机器的前提下做。
3. **对外表述统一为「可自行编译/签名的固件栈」，不写「自由固件」**（§3.2）。
4. **A/B 双槽按 §4.1 的 EDK2 + SMMSTORE 方案设计**，固件层不做 A/B。这条要在 Task #6 的方案里明确写死，否则后面会返工。
5. 需要主理人拍板的两件事：**(a)** 是否接受"必须买二手 + 必须外部编程器"这个前置成本；**(b)** 参考机是"验证 AOS 能跑"还是"验证 AOS 能自举"——后者对内存要求高一个量级，可能要直接上 64 GB 配置（届时需先核实 §5 #1）。

---

## 参考来源（官方文档）

- Libreboot：安装总表 <https://libreboot.org/docs/install/> ／ T480 <https://libreboot.org/docs/install/t480.html> ／ HP 720-850 G2 <https://libreboot.org/docs/install/hp820g2.html>
- Libreboot 构建 <https://libreboot.org/docs/build/> ／ 维护手册（系统要求）<https://libreboot.org/docs/maintain/>
- coreboot：T440p <https://doc.coreboot.org/mainboard/lenovo/t440p.html> ／ Haswell `mrc.bin` <https://doc.coreboot.org/northbridge/intel/haswell/mrc.bin.html> ／ 主板树 <https://github.com/coreboot/coreboot/tree/main/src/mainboard>
- me_cleaner <https://github.com/corna/me_cleaner>
- 本仓库内核树证据：`include/drm/intel/pciids.h`、`drivers/gpu/drm/i915/i915_pci.c`、`drivers/gpu/drm/i915/display/intel_ddi.c`、`.../icl_dsi.c`（linux-6.18.67）
