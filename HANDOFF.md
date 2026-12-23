# AOS 交接说明：如何拿到代码并继续开发

> ⚠️ **先读 [`PROGRESS-REPORT.md`](PROGRESS-REPORT.md)** —— 它是截至 2026-12-23 的权威研发进度报告与接手入口（含真机完整落地、真实推理后端接入、严格链推理引擎配方与本地离线实证；**T01–T05 已于 2026-12-23 全部闭环：T03 本机化 + T04 QEMU 7.2 门禁 + T05 真机去宿主实证**；剩余 p7 余量与凭据轮换见其 §7）。本文档保留 2026-12-22 及之前的详细状态表与开发环境说明，作为纵深参考。
>
> 面向接手本项目的工程师。最后更新：2026-12-22 · 版本 v2.1.0 · 当前开发分支 `workbuddy/p8-strict-chain-bootstrap-da10b7a7`（基于 `p8/strict-chain-bootstrap`）
> 目标：让一个全新的人，**只凭本报告 + 仓库**，就能拿到正确的代码、知道现在到哪了、知道下一步做什么。

---

## 1. 拿到代码（3 步，最重要）

### 1.1 克隆仓库
```sh
git clone https://github.com/taobaoww2010-alt/aos.git
cd aos
```
仓库是**公开的**，不需要任何凭据即可 clone。

### 1.2 切到正确的分支 —— 千万别停在 main
```sh
git fetch origin
git checkout workbuddy/p8-strict-chain-bootstrap-da10b7a7
git pull origin workbuddy/p8-strict-chain-bootstrap-da10b7a7
```
**为什么**：P8 的长期集成分支是 `p8/strict-chain-bootstrap`；当前 WorkBuddy 开发分支
`workbuddy/p8-strict-chain-bootstrap-da10b7a7` 基于它，包含 2026-12-20 的 A1–A7 推进。
`main` 停在旧提交 `04813c4`，**没有本轮任何工作**。默认 clone 会落在 `main`——如果你在 main 上开发，等于从旧地基重新开始。
核对：`git rev-parse --short HEAD` 应显示本分支最新提交，不是 `04813c4`。

### 1.3 版本基点
- `VERSION` = `2.1.0`，tag `v2.1.0` 指向发布提交 `c51c07d`。
- 当前分支 HEAD 在 `v2.1.0` 之后又有若干文档提交（产品计划、交接说明），属正常。

---

## 2. 现在项目到哪了（诚实状态，别当成都已跑通）

工作区/HEAD 状态以 `git status` 与 `git log -1` 为准；本轮 A1–A7 改动提交前应看到新脚本与证据目录。被 `.gitignore` 忽略的构建产物（内核 bundle、busybox、target 缓存）是资产，不是垃圾，不要删。

| 阶段 | 状态 | 一句话 |
|---|---|---|
| P1 信任根 / P2 glibc / P3 systemd / P5 地基归一 | ✅ 已完成 | hex0→gcc 全链、glibc pass1/2、systemd 255 已自编验收 |
| P4 安装器 / P6 网络 / P7 Agent 核心 / P8 | 🔄 进行中 | 代码/配方落地，但真机、运行时、完整产物未闭环 |
| P7 可移植性门 CI | ✅ 已上线 | GitHub Actions 每次 push 自动跑 host 门（nm 白名单 + 协议向量 + 账本迁移）；**CI 绿 ≠ 严格链绿** |
| P8 内核 BPF | ✅ 构建机重编 + QEMU 门已过 | 新内核 `.config`/IKCONFIG 含 BPF 配置；3/3 冷启无回归，guest 内 bpffs/cgroup2 可挂载；**BTF 未开、systemd bpf-framework 未验** |
| B 网络闭环（QEMU） | ✅ 构建机 3/3 实跑通过 | `NETWORK_RECOVERY_PASS: 3 round(s)`：DHCP+DNS+ping 网关通 → QMP 断链 ping 失败 → 恢复链路重 DHCP+ping 恢复；**QEMU user-mode NAT，非真机/Wi-Fi；wpa_supplicant 用户态未实编** |
| P8 S1 摄入与预检 | ✅ 构建机已过 | `FETCH_SOURCES=YES`（10/10）、LLVM 验签 GPG Good signature、`PIN_APPLY_OK`、`S2_SPIKE_READY=YES` |
| spike-A（clang BPF PoC） | ✅ 构建机已过 | `CLANG_BPF_POC_PASS`：严格链 GCC 15.2 编出 clang 23.1.8 并支持 `-target bpf`；**PoC 产物未进 sysroot3** |
| spike-B（CPython/NASM/iasl） | ✅ 构建机已过 | `SPIKE_B_OK`：三件均由 cross2 GCC 15.2 编出，`.comment` 已验证；build python 仅作生成器 |
| D1 正式链（clang/bpftool） | ✅ 构建机已过 | `D1_FORMAL_PASS` + `D1_BPF_TOOLS_PASS`：CMake + clang 23.1.8 + libelf/libbpf/bpftool v7.7.0 全严格链；**产物未并入 sysroot3** |
| D3 BaseTools 首件 | ✅ 构建机已过 | `D3_BASETOOLS_VERIFY_OK`：12 个 BaseTools C 工具 12/12 pass3 loader、`.comment`=15.2.0；libuuid 未进交付 ELF（仅正控验证）|
| D3 OVMF 首编门 | ✅ 构建机已过（构建门） | `D3_OVMF_BUILD_OK` + `D3_OVMF_VERIFY_OK`：严格链首编 `OvmfPkgX64.dsc`，A2..A14 全过，1929 C `.obj` 纯度 + 55 NASM 豁免；后续 A1 已将同一份产物并入 sysroot3 |
| D3 UEFI 冷启门（G3） | ✅ 构建机已过（QEMU 运行时门） | `D3_UEFI_COLDBOOT_OK`：QEMU 从加电冷启严格链 OVMF + 自编 Shell.efi 到 UEFI Shell，串口实证 BDS→Shell→FS0:→AOS 标记；**cpuhp override 绕过宿主 QEMU 6.2 bug；内核/systemd-boot/A-B/真机未验** |
| S6 boot counting 状态机门 | ✅ QEMU 运行时已过（核心机制，非完整双 slot） | `S6_PROBE_OK` + `S6_BOOTCOUNT_OK`：严格链 sd-boot 读 BLS 引导内核到 Agent（marker `aos.sdboot.probe=1` 证明命令行来自 BLS）；boot counting `aos-b+3.conf → +2-1 → +0-3`，坏 initrd 候选变 bad 后自动回落 good 条目（稳定 3 轮 `aos.slot=a`）。证据 `build/p8-formal/evidence/2026-12-20/s6-boot-counting/`。**仅核心状态机：单盘+双 BLS 非双 rootfs、无 GPT 三分区、无 guest 自动 bless、非真机** |
| S6 bless 成功去后缀门（good 半环） | ✅ QEMU 运行时已过（boot counting 完整状态机补齐） | `S6_BLESS_OK`：把严格链 bless 工具链（systemd-bless-boot / generator / shared lib，全来自 S5c build）注入 P5 rootfs 副本，真 FAT ESP 上 `aos-b+3.conf` 经 sd-boot 减计数 `+2-1` → guest 启动成功 → boot-complete.target → `systemd-bless-boot --path=/boot good` → 串口 `Marked boot as 'good'` + ESP 条目变 `aos-b.conf`（去后缀=good）。bootctl status 运行态识别 `BOOTX64.EFI (systemd-boot 255)` + 默认条目 `aos-b.conf`。证据 `build/p8-formal/evidence/2026-12-20/s6-bless/`。**与阶段一（BLS 引导）、阶段二（失败回落）合起来覆盖 boot counting 完整状态机（indeterminate→good / indeterminate→bad→good）。仍单 rootfs(marker)+真 FAT ESP、非双 rootfs slot、非 GPT 三分区、非真机** |
| S6 真 GPT 双 slot A/B 完整门 | ✅ QEMU 运行时已过（S6 剩余边界补齐） | `S6_AB_OK`：GPT 磁盘 `vda1=slot A(v1) / vda2=slot B(v2 升级写入)` 两份独立 rootfs，ESP 上放增强 initramfs（`/init` case 仅加 `root=/dev/vda2|vda3`，不动 bundle 基线）。场景1 升级写 inactive slot B → 启动成功 `root=/dev/vda2` + `L3_GUEST_VERIFY_OK`；场景2 把 slot B 写坏（坏 initrd）→ 计数 `aos-b+3→+1-2→+0-3` → 回落 good slot A `root=/dev/vda1`。证据 `build/p8-formal/evidence/2026-12-20/s6-ab/`（15 项 SHA256SUMS 全自校 OK）。**边界：非真机；失败注入为坏 initrd 路径非真实 rootfs 物理损坏；两 slot 共用同一内核（ESP 单一 bzImage.efi）** |
| P6 Wi-Fi 关联门（QEMU） | ✅ QEMU 运行时已过（guest 内真实 WPA2-PSK） | `WIFI_ASSOC_OK`：不动 bzImage 基线，增量编严格链 `mac80211_hwsim.ko`（cross2 GCC 15.2.0，`make syncconfig`+`M=drivers/net/wireless/virtual`）注入 guest modules；重编 wpa_supplicant 2.12.2 加 `CONFIG_AP=y`（严格链 libnl+工具链）注入 guest。guest 内 `modprobe mac80211_hwsim radios=2` 得 wlan0/wlan1，同机起 AP(wlan0,ssid=aos-p8-wifi,WPA-PSK/RSN/CCMP)+STA(wlan1)，`wpa_cli status` 实证 `wpa_state=COMPLETED`+ssid 正确。两件 `.comment`=GCC 15.2.0。证据 `build/p8-formal/evidence/2026-12-20/p6-wifi-assoc/`（13 项 SHA256SUMS 全自校 OK）。**边界：非真机（hwsim 虚拟 radio）；AP+STA 同 guest；数据面 ping 100% loss（同机 hwsim 帧不经 802.11 空口可靠桥接，非严格链组件问题，核心判据是四次握手 COMPLETED，IP 数据由 virtio-net 门覆盖）；未验 EAP/SAE/DHCP** |
| A1 OVMF 并入 sysroot3 | ✅ 构建机已过（交付口径 + 冷启复用） | `D3_OVMF_SYSROOT3_MERGE_OK`：把与证据清单和冷启门 PROVENANCE 三向一致的严格链 OVMF 产物并入 `/glibc-lab/sysroot3/usr/share/aos/firmware/`，再用 sysroot3 交付路径复用 `d3-uefi-coldboot.sh` 冷启到 UEFI Shell；幂等实证。证据 `build/p8-formal/evidence/2026-12-20/ovmf-sysroot3-merge/`。**边界**：仍是固件/UEFI Shell 门，非内核/真机 |
| A4 真实 rootfs 损坏回落门 | ✅ QEMU 运行时已过（真实写入损坏） | `S6_AB_REAL_CORRUPT_OK`：GPT 双 slot 场景把 inactive slot B 的 ext4 superblock magic `53ef → 0000` 真写坏，boot counting `+3 → +2-1 → +1-2 → +0-3 → bad`，第 4 轮回落 good slot A。证据 `build/p8-formal/evidence/2026-12-20/s6-ab-real-corrupt/`。**边界**：非真机、非物理坏道 |
| A3 两 slot 独立内核版本门 | ✅ QEMU 运行时已过（双内核切换） | `S6_AB_INDEPENDENT_KERNEL_OK`：slot A 用 base 内核（构建戳 `Mon Dec 14 03:29:00`），slot B 用严格链 BPF 内核（构建戳 `Thu Dec 17 11:33:48`），BLS 分别指向 `/bzImage-a.efi` 与 `/bzImage-b.efi`；升级写入后启 B，写坏后回落 A 且内核版本串正确。证据 `build/p8-formal/evidence/2026-12-20/s6-ab-independent-kernel/`。**边界**：非真机 |
| A2 换模型后端真实响应门 | ✅ 宿主级已过（HTTP 推理后端切换） | `L3_MODEL_SWAP_BACKEND_OK`：两个行为不同的 opencode-compatible HTTP mock 后端（marker `A-Local/Model-A` vs `B-Local/Model-B`）通过 IPC 产生不同 AgentReply，换 B 后 mind 的 identity/theme 快照不变，证明知识属于 OS、跨后端持久。证据 `build/p8-formal/evidence/2026-12-20/l3-model-swap/`。**边界**：换 HTTP 推理后端与身份，不是换本地权重；仓库无本地权重文件/推理引擎 |
| A5 Wi-Fi SAE/DHCP 能力门 | ✅ QEMU 能力门已过（诚实边界） | `WIFI_SAE_CAP_OK`：严格链重编 `wpa_supplicant-ap-sae`（`CONFIG_SAE=y` + OpenSSL 严格链，`.comment`=GCC 15.2.0），guest 内 `key_mgmt=SAE` 配置解析成功、wpa 进程在 hwsim 存活、udhcpd 启动。证据 `build/p8-formal/evidence/2026-12-20/p6-wifi-sae-dhcp/`。**边界**：同机 hwsim 下 SAE 四次握手 `COMPLETED` 与 DHCP lease 未达成，未伪装 PASS；真 SAE AP 需 hostapd/真机 |
| A6 BTF/CO-RE + systemd bpf-framework | ✅ 决策记录已落（默认 A=不做） | `deliverables/research/p8-btf-core-bpf-framework-decision-2026-12-20.md` + 一手证据 `build/p8-formal/evidence/2026-12-20/a6-btf-core-decision/`：内核无 `CONFIG_DEBUG_INFO_BTF`/`.BTF`，无严格链 pahole；systemd 源码有 3 个 `.bpf.c`（`src/core/bpf/`，纠正旧记录）但 S5c 构建 `bpf-framework=disabled`、`BPF_FRAMEWORK=0`。**状态**：NOT_CONFIGURED / NOT_COVERED；启动需用户决策门（8–15 人天） |
| A7 P7 可移植收口 | ✅ 本地 + 构建机证据已过（ESP32 runtime 仍 UNVERIFIED） | `P7_PORTABILITY_CLOSEOUT_OK`：host/strict 两端均 `CONFORMANCE_PASS vectors=12` + `NM_WHITELIST_PASS`，共用同一份 `proto_v1.txt`（SHA `cdb080fe…`）；严格链 `.comment`=GCC 15.2.0。`port_freertos.c` 补缺失头与 `task_spawn` 参数/函数指针错误，桩头 `clang -fsyntax-only -Werror` 得 `FREERTOS_SOURCE_SYNTAX_OK`；CI 分支触发补上当前工作分支。证据 `build/agent-core/evidence/2026-12-20/p7-portability-closeout/`。**边界**：无 ESP32 工具链/idf.py/QEMU，runtime 仍 UNVERIFIED；CI 只跑 host mock |
| 严格链 rootfs txt 界面 + 联网配置（2026-12-22） | ✅ 构建机 + QEMU 全绿（QEMU 级，非真机） | 用户"真机联网 + txt 界面"诉求（选"严格链补联网和 TUI"）。新增 `compositor/crates/aos-tui`（纯文本交互前端，复用 aos-ipc，静态 Rust 件 SHA `191a3e84…`，复用 aos-l3-probe 的 crt-static shim）；`inject-tui-network.sh` 注入 3 静态件 + `aos-agent-runtime.service`（常驻 headless 网关+chat）+ `aos-tui@.service`（按 %I 绑 tty，真机 tty1）+ `wpa_supplicant@.service` + Wi-Fi 配置（SSID 803 + wlan DHCP + regulatory.db 带签名）；`verify-tui-network-qemu.sh` 复刻真机 NVMe p7 子目录 + fbcon 内核冷启，串口铁证 TUI banner（`AOS · 开机即 Agent`）+ 模型身份 + `aos>` 提示符，清单 10 项 SHA 自校。证据 `build/real-machine/evidence/2026-12-21/tui-network-qemu/`。**D4 + 写盘（用户授权"接受固件例外 + 现在写盘"）**：4 件 AX211 明文固件（SO/TY 89 + pnvm，从真机 linux-firmware 解压，内核未开 FW_LOADER_COMPRESS）纳入，`AOS_D4_FIRMWARE_EXCEPTION.txt` 标注非自编译件（第 1 铁律有限例外）；`flash-tui-rootfs-to-realmachine.sh` 已写盘真机 p7 子目录、旧版备份 `.pre-tui`、清单 14/14、BootNext=0002，内核/ESP/BLS/BootOrder/Windows 未动。**边界**：QEMU 级非真机；真机已写盘但未重启，tty1 交互界面与 Wi-Fi 关联/DHCP 待现场确认；输入链路分两段验证（本地 IPC 快验覆盖键盘→AgentPrompt→AgentReply，QEMU 只断言 banner/提示符）；regdb 早期告警需真机复核；模型后端离线 mock |
| 显示修复版 TUI 写回真机（2026-12-22） | ✅ 写盘 + 独立读回全绿（屏幕效果待拍屏） | 用户首版拍屏反馈中文方块 + 日志刷屏：fbcon 固定 PSF 点阵字体无 CJK 是硬限制，改 `aos-tui` UI 全 ASCII + 启动 ANSI 清屏 + `ascii_reply()` 显示层转写（新 SHA `1abaa60a…`），agent 日志改 `/var/log/aos/*.log` + `RUST_LOG=warn`，L3 guest drop-in 去掉 `tee /dev/console` 只写 `/run/aos-l3/result.txt`；QEMU 全绿。真机回旧栈后传修复版 tar `4e204e1b…` + 脚本 `44d0b1a4…`，执行写盘：清单 16/16、原子切换、旧版备份 `.pre-tui-display`（原始 `.pre-tui` 保留）、BootNext=0002、ESP 内核 `22a7f35e`/initrd-v3/BLS/BootOrder/Windows/分区表未动、未自动重启；独立读回确认 TUI SHA/banner 字符串/日志分流/TTYPath/固件/regdb 全对。证据 `build/real-machine/evidence/2026-12-22/tui-display-flash/`。**现场验证**：用户再次重启拍屏确认 ASCII banner 完整、无中文方块、`Model: aos-local/Bonsai-2-27B [ready]` + `aos>` 提示符可见，真机显示修复生效。**残余 + 下一步**：banner 后仍刷两行内核 printk（i915 `drm_WARN_ON ... greatest stack depth` + `pci ... deferred probe pending: snd_hda_intel`），已构建机修复（TUI unit 加 `ExecStartPre` 写 `/proc/sys/kernel/printk` 首值为 3，查证 kernel.org：无独立 `console_loglevel` 文件；`dmesg` 环形缓冲区不受影响），QEMU 全绿，新 tar `310ccee…` + 写盘脚本 `57dee850…`（备份 `.pre-tui-loglevel`），**真机待写盘**（拍屏时仍在严格链、SSH 不通）。证据 `build/real-machine/evidence/2026-12-22/tui-loglevel-quiet/`。**已写盘真机（2026-12-22）**：用户回旧栈后传 tar `310ccee…` + 脚本 `57dee850…`，写盘全绿（清单 16/16、备份 `.pre-tui-loglevel`、BootNext=0002、未自动重启）；独立读回确认 unit 含 printk 压制、ESP 内核/initrd/sd-boot/BLS 未动。**环境发现**：本次旧栈 `/boot` 为 p8 btrfs 子卷、p7 未自动挂载，手动挂 p7→/boot + 重挂 p1→/boot/efi 后数据完好（fsck.vfat 279 文件）；严格链下次启动由 initrd 自行挂载，不依赖旧栈挂载点。证据 `build/real-machine/evidence/2026-12-22/tui-loglevel-flash/`。**待用户重启拍屏确认内核日志消失**；回退：回旧栈后 `rm -rf /boot/aos-strict-rootfs && mv /boot/aos-strict-rootfs.pre-tui-loglevel /boot/aos-strict-rootfs`（更早版本在 `.pre-tui-display`、`.pre-tui`） |
| 账本跨 QEMU 真冷启持久门（2026-12-21） | ✅ 构建机 QEMU 全绿（核心命题补环） | `AOS_LEDGER_PERSIST_COLDBOOT` / `PERSIST_QEMU_OK`（6/6 断言）：扩展 `aos-tools` 加 `willget`/`willpatch`（cross2 GCC 15.2.0，SHA `5ec3a916…`），注入 P7 登录镜像副本（原始 `strict-agent.raw` 只读不动），两轮**真冷启**（非 snapshot、非进程重启）：轮1 willpatch 写 `theme.package=Tokyo Night` gen0→gen1 + ledger-verify PASS + 完整 systemd 正常关机 rc=0；轮2 同一镜像再冷启 willget 读到 **gen1/Tokyo Night（非 gen0 初始值）** + ledger-verify PASS + 正常关机 rc=0。镜像 SHA prep 后 `df687c2d` → 轮后 `3f9b5656` 字节变化=账本真落磁盘。**区别**：既有 `proto_v1.txt` 的 `restart` 只是进程重启（daemon.stop/start）；L3 四门 phase 用 `/run` tmpfs（故意验证设计）。本门首次覆盖"账本跨机器重启持久"。证据 `build/agent-core/evidence/2026-12-21/ledger-persist-coldboot/`（SHA 自校）。**边界**：QEMU 级非真机；真机严格链跑 L3 验证 unit（state 在 tmpfs），产品级持久账本未在真机严格链部署；只断言意志账本，知识层 `mind/current.json` 由同一 `knowledge_state_dir()` 口径覆盖但未单独断言；换模型身份不变此前已验未重复 |
| D2 systemd-boot 重编门（S5c） | ✅ 构建机已过（构建门） | `D2_SYSTEMD_BOOT_BUILD_OK`：同一份 systemd-255.7 树**新 build dir** 重编 `-Defi=true -Dbootloader=enabled`（pyelftools 0.33 严格链 distfile 作 build tool，不引入 gnu-efi）。产物 `systemd-bootx64.efi`（SHA `75a4ddfa…`）PE32+ EFI application x86-64、无 `DT_NEEDED`、25 次 cross2 GCC 15.2.0 编译 0 次宿主 gcc、bootctl 经 sysroot3 loader 识别 `systemd 255`。证据 `build/p8-formal/evidence/2026-12-20/systemd-boot/`。**仅构建门：未写 ESP、未做 sd-boot 冷启、未验 A/B、非真机；未 install（sysroot3 与 p5-systemd 未动）** |
| 全链冷启门（G4） | ✅ QEMU 冷启贯通（固件→内核→systemd→Agent） | `FULLCHAIN_OK`：UEFI 从 ESP 加载 bzImage.efi（内核 EFI stub，CONFIG_EFI_STUB）→ Linux 6.18.67（GCC 15.2.0 严格链）→ initramfs switch_root → systemd 255 → Login Prompts → Agent L3 四门 + 换模型身份强门串口 `L3_GUEST_VERIFY_OK`。证据 `build/p8-formal/evidence/2026-12-19/fullchain-coldboot/`；**仍非真机、非真·换模型权重、A-B/SecureBoot 运行时未验** |
| 真机只读盘点（2026-12-21） | ✅ 硬件/数据面已做实（严格链 G1–G8 仍 BLOCKED） | 真机 `aos@192.0.2.113` 上线 SSH 可达。证据 `build/real-machine/evidence/2026-12-21/baseline-oldstack/`（`AOS_REALMACHINE_BASELINE_OK`）。**已做实**：当前引导旧栈 AOS 1.1（kernel 7.2.15 / systemd 259 / GRUB 2.12 / ostree，非严格链）；G6 硬件 GPU `8086:46aa`+i915+DSI-1、Wi-Fi `8086:51f0`=AX211+iwlwifi；真机 Wi-Fi 数据面（DHCP `192.0.2.113/24`、ping 网关/构建机 0% 丢包，原 P6 真机边界坐实）；BTF/bpffs/cgroup2 运行时；6.18.67 bundle 三份暂存于 `/var/home/aos/aos-incoming/`（builder@builder 编译，未引导）。**BLOCKED**：严格链 G1–G8（当前栈≠严格链、bundle 未进 ESP、GRUB 无 boot counting）；切换需写盘/改启动顺序/真机重启，属高风险授权门，本轮未做。决策文档 `deliverables/research/real-machine-strict-chain-authorization-gate-2026-12-21.md` |
| 真机严格链落盘（写盘阶段） | ✅ 已落盘（引导仍 UNVERIFIED） | 用户授权"立即执行落盘"后，2026-12-21 对 `aos@192.0.2.113` 完成写盘：ESP(p1) 新增 `/EFI/aos-strict/`（sd-boot 75a4ddfa + bzImage ac155380 + initrd-v2 22784b90 + BLS `root=/dev/nvme0n1p7 aosroot=aos-strict-rootfs`）、/boot(p7) 新增子目录 `/boot/aos-strict-rootfs/`（113M L3 rootfs）、efibootmgr 新增 Boot0002 + BootNext=0002（一次性），BootOrder 恢复基线、Windows Boot0003 与分区表未动。踩坑：`efibootmgr -c` 把 `/dev/nvme0n1p1` 削成 `/dev/nvme0n1p` 失败，改 `lsblk -no PKNAME` 修入脚本；`-c` 自动插 BootOrder 首位已用 `-o` 恢复。**未重启验证**：下次重启一次性引导严格链，看到 L3_GUEST_VERIFY_OK/uname 6.18.67 前沿用 UNVERIFIED。证据 `build/real-machine/evidence/2026-12-21/flash/`。回退见该目录 RESULTS.txt |
| 真机严格链首次引导失败 → 诊断版落盘（2026-12-21） | 🔄 诊断已落盘、待用户重启回读 | 用户重启引导严格链 → 报告"死机"→ 物理回落 GRUB 旧栈。查证根因方向：严格链内核 `CONFIG_DRM_FBDEV_EMULATION`/`CONFIG_FB`/`CONFIG_DRM_SIMPLEDRM` 全 not set、BLS 无 `console=`、真机无串口/无有线网、rootfs 无 sshd/无 iwlwifi 固件 → 无法区分"黑屏假死"vs"真 hang"。做诊断版 initrd-v3（SHA 5223bef1，两个埋点 initrd_mounted/before_switchroot）+ rootfs-v2（两个 systemd marker：systemd_reached/l3_reached），写 `/boot/AOS_STRICT_DIAG.txt`；QEMU 复刻真机形态全绿（四阶段落盘带 dmesg、不破坏启动链）。用户授权后 2026-12-21 落盘诊断版：ESP 新增 initrd-v3 并改 BLS 指向、rootfs 原子切换（旧版留 `.pre-diag`）、BootNext=0002、BootOrder/Windows/GRUB 未动。证据 `build/real-machine/evidence/2026-12-21/boot-diag/` + `diag-flash/`。**下一步：用户重启→等 2-3 分钟→回旧栈→读诊断文件定位 hang 点；真机严格链门仍 UNVERIFIED** |
| 真机严格链诊断结果（2026-12-21） | ✅ 定位完成：启动成功 + 黑屏假死（非 hang） | 诊断版 initrd-v3 埋点回读 `AOS_STRICT_DIAG.txt`：四阶段全到（initrd_mounted 1.66s → before_switchroot 1.66s → systemd_reached 1.83s → l3_reached 18.63s），内核 6.18.67 GCC 15.2.0 完整启动，无 panic/OOM/Call Trace。用户两次报"死机/卡 HUAWEI logo"实为**黑屏假死**：严格链内核 DRM_FBDEV_EMULATION/FB/SIMPLEDRM 全 not set、本次 dmesg 无任何 i915/DRM/fbdev/console 初始化 → 内核接管后屏幕不刷新，停在固件 logo。Secure Boot 已排除（disabled/Setup Mode）。`l3_reached` 依赖 aos-l3-guest.service 成功完成，证明 L3 service 真机跑完；但 L3_GUEST_VERIFY_OK 走 journal/console 未落盘，真机未直接读到该字样，stdout 铁证仍以 QEMU fullchain-coldboot 为准。引导状态回退安全（BootCurrent 0004 旧栈、BootOrder/Windows 未动）。证据 `build/real-machine/evidence/2026-12-21/diag-result/`。**下一步分叉**：A 补 framebuffer console 重编内核让真机可见（高风险门）；B 接受 headless Agent 定位、以"启动成功"收口 |
| 方案 A：fbcon 内核真机写盘 + 可见性验证（2026-12-21） | ✅ 真机屏幕可见 + L3 真机跑通（照片铁证） | 用户选 A 后全速推进：新内核 `22a7f35e`（带 fbcon）写入真机 ESP(p1) `/EFI/aos-strict/bzImage.efi`，旧内核 `ac155380` 备份为 `bzImage.efi.pre-fbcon`；initrd-v3（带诊断埋点）与 BLS 不变；BootNext=0002 一次性，BootOrder/Windows/GRUB/分区表/rootfs 未动；清空历史诊断文件。证据 `build/real-machine/evidence/2026-12-21/fbcon-flash/`。**待用户重启验证**：屏幕应不再停 HUAWEI logo（efifb 绑定 GOP），且诊断文件 dmesg 段应出现 efifb/fbcon 行；真机「可见 console」门保持 UNVERIFIED 直到确认。回退：覆盖回 .pre-fbcon 或 BootNext 自动回落 0004。**验证结果**：用户重启后拍屏，屏幕不再停 HUAWEI logo，输出完整 systemd 日志 + L3 四门/换模型验证（`AOS_L3_BEGIN: G-L3-2`、`AOS L3 ready - A2B generation-3 themes-nord`、`AOS L3 model swap - c1-a12b = alt-provider/trial-7b`、`AOS_L3_ALL: ... - agent`），fbcon 生效、L3 真机跑通。证据 `build/real-machine/evidence/2026-12-21/fbcon-verify/`（照片 SHA 291c47c9…）。**边界**：拍照时真机仍在严格链运行故 SSH 不可达（rootfs 无 sshd/ucode，非死机）；未拍到早期 efifb dmesg 行（由 QEMU A/B 对照建立）；G1–G8 字面 PASS 仍以 QEMU fullchain-coldboot stdout 为准 |
| 方案 A：fbcon 内核重编 + QEMU A/B 验证（2026-12-21） | ✅ 构建机全绿（真机写盘待授权） | 为修复真机黑屏假死，在部署内核 ac155380 精确基线（config 8b3176f4 + 华为 DSI 补丁 7a20633b + cross2 GCC 15.2）上仅加 5 行 fbdev console（FB/FB_CORE/FB_EFI/FB_IOMEM_HELPERS/FRAMEBUFFER_CONSOLE），重编新 bzImage SHA `22a7f35e`（严格链 GCC 15.2/binutils 2.41 保留、补丁 reverse dry-run clean）。QEMU OVMF GOP + sd-boot 路径 A/B 对照：新内核 `efifb: framebuffer 1024x768x32` + `Console: switching to colour frame buffer device 128x48`（fbcon 绑定成功）；旧内核 ac155380 同环境无 efifb/fbcon 行（复现黑屏根因）。证据 `build/real-machine/evidence/2026-12-21/fbcon-kernel/`。**真机写盘（替换 ESP bzImage.efi）+ 重启验证属高风险授权门，未做**；原内核保留可一键回退 |
| 真机落盘形态预演（p7 子目录） | ✅ 构建机 QEMU 全绿（零真机风险） | `P7SUB_OK`：把 bc888a3 的 NVMe 预演从「p1 分区根」升级为真机将采用的「p7 分区 + 子目录 `/aos-strict-rootfs/`」形态（真机无空闲分区，/boot p7 有 766M）。**发现并修复一个会导致真机起不来的 bug**：BusyBox `switch_root` 不能直接切到挂载点下的子目录（`mount --move` 返回 EINVAL → kernel panic），修复为 `mount --bind` 把子目录提升为独立挂载点（新 initrd SHA `22784b90…`）。修复后 QEMU 冷启 `nvme0n1p7 → /aos-strict-rootfs/ → L3_GUEST_VERIFY_OK`（四门+换模型身份强门全过）。证据 `build/real-machine/evidence/2026-12-21/p7-subdir-preflight/`。**写盘/改启动顺序/重启仍未执行，属不可逆授权门** |
| 证据 | ✅ 已落库 | `build/p8-spike/evidence/2026-12-17/`、`build/p8-formal/evidence/2026-12-17/`（D1）、`build/p8-formal/evidence/2026-12-18/`（BaseTools + `ovmf/` 首编门 + `uefi-coldboot/` 冷启门）、`build/p8-formal/evidence/2026-12-19/l3-runtime-verify/`（L3 四门宿主级 harness）、`build/minimal-vm/evidence/2026-12-19/`（B 网络闭环 QEMU 门）、`build/p8-formal/evidence/2026-12-20/`（S5c/S6/Wi-Fi/A1–A6 全部新门）、`build/agent-core/evidence/2026-12-20/`（A7 host/strict/收口证据）、`build/agent-core/evidence/2026-12-21/ledger-persist-coldboot/`（账本跨 QEMU 真冷启持久门）、`build/real-machine/evidence/2026-12-21/`（真机只读盘点 + preflight + p7-subdir-preflight + boot-diag + diag-flash + diag-result + fbcon-kernel + fbcon-flash + fbcon-verify）|
| L3 缺陷 D-L3-A 修复 | ✅ 已落库（`e101088`） | `aos-comp` `poll_headless` 补 AgentPrompt/AgentStatus/AgentReply/CopilotState/AgentStep 转发放行 + 回归单测；修复前探针 0 事件 → 修复后 AgentReply 可观测 |
| agent L3 四门（G-L3-1..4）+ G-L3-2 换模型身份强门 | ✅ 镜像内 QEMU 冷启通过（静态 ELF，运行时证据） | 三个静态 ELF（aos-comp-headless / aos-agent-chat / aos-l3-probe，均 static-pie 无图形库）装进严格链 P7 rootfs，QEMU disk 冷启由 systemd unit 在 guest 内跑四门，串口 `L3_GUEST_VERIFY_OK`。G-L3-2 已升级为强形式：headless 网关补 `AgentModel`/`AgentModelQuery` 转发（同 D-L3-A 类修复），探针 phase1 记录模型身份 A（fallback `aos-local/Bonsai-2-27B`），phase3 写不同 `provider/model`（`alt-provider/Trial-7B`）重启 chat，串口实证身份 A→B 真变了、知识 theme=nord generation 3 与身份 atlas 不变（证明知识属 OS 跨模型持久）。证据 `build/p8-formal/evidence/2026-12-19/l3-runtime-verify/guest/RESULTS.md` + `serial.log`；仍是离线身份切换、非真·换模型权重、真机未验 |

**关键纪律：配方 ≠ 产物 ≠ 运行时。** 改了配置不等于内核支持，写了脚本不等于编译成功。spike 过的是**可行性 PoC**，不是严格链交付物；内核 BPF 已推进到产物 + QEMU 运行时（bpffs/cgroup2），但 systemd bpf-framework、BTF、固件、A/B、真机仍不得写成 PASS。

---

## 3. 快速找到该读什么（按序）

| 想了解 | 读这个文件 |
|---|---|
| 项目目标、地基约束、现状表 | `README.md` |
| 版本变更历史 | `CHANGELOG.md` |
| **产品设计方案**（三层目标、功能矩阵、冲突取舍） | `deliverables/gstack/product-design-v2.1.0-2026-12-17.md` |
| **开发计划**（阶段分解、成本、风险、未验项） | `deliverables/gstack/development-plan-v2.1.0-2026-12-17.md` |
| 上面两份的汇编摘要 | `deliverables/gstack/feature-dev-product-plan-v2.1.0-2026-12-17.md` |
| spike 工具链怎么跑 | `build/p8-spike/README.md` |
| 内核 BPF 产物与 QEMU 门证据（含边界与失败纠正） | `build/minimal-vm/evidence/2026-12-17/RESULTS.md` |
| P8 四线（BPF/UEFI/A-B/真机）规划 | `deliverables/research/p8-plan-2026-12-16.md` |
| DeskDive 安全门控/桌面后端机制参考（只借鉴，不引入依赖） | `deliverables/research/deskdive-mechanism-reference-2026-12-19.md` |
| 长篇写作智能体三层设计参考（模型可换/状态不换，对照 AOS L3；只借鉴，不引入依赖） | `deliverables/research/longform-writing-agent-reference-2026-12-19.md` |
| BTF/CO-RE + systemd bpf-framework 决策（默认 A=不做，含一手查证） | `deliverables/research/p8-btf-core-bpf-framework-decision-2026-12-20.md` |

> ⚠️ 旧文档 `deliverables/software-company/aos-product-design-plan-2026-12-09.md`、`aos-engineering-plan-2026-12-09.md` 是 bootc 旧地基 + 旧目标下的产物，**只作背景，不要沿用其结论**。

---

## 4. 开发环境：本机能做什么、不能做什么

### 4.1 本机（macOS）只能做
只读查证、脚本语法检查、fail-closed 行为验证。**不能**编译任何严格链产物——本机没有 pass3 sysroot（`/glibc-lab/sysroot3`）、cross2 工具链、docker、nasm、QEMU、内核源码树。
纪律禁止用宿主 `/opt/homebrew` 的 gcc/iasl/python 冒充严格链产物。

### 4.2 真正的编译在 Linux 构建机
所有 spike 和内核重编**必须**在 Linux 构建机执行。构建机地址属于部署信息，**不入库**。
```sh
REMOTE=aos-builder DEST=aos-p8 ./build/sync-to-builder.sh
```

**接手前必须确认两件事**（2026-12-17 实测，曾造成误判）：

1. **SSH 别名必须带对端口和用户**。本机 `~/.ssh/config` 里 `Host 192.0.2.164` 被映射成另一个用户且未写构建端口，直接 `REMOTE=user@192.0.2.164` 会走错端口/用户。建议向项目负责人索取一个专用别名配置，形如：
   ```sshconfig
   Host aos-builder
       HostName <构建机地址>
       Port <构建机端口>
       User <构建机用户>
       IdentityFile ~/.ssh/id_ed25519
       IdentitiesOnly yes
   ```
   然后只传 `REMOTE=aos-builder`。`sync-to-builder.sh` 直接把 `REMOTE` 交给 `rsync`，**不接受 `-p` / `-i` 参数**，所以不要把 `ssh -p ...` 塞进 `REMOTE`。
2. **不要同步到旧目录 `DEST=aos`**。`sync-to-builder.sh` 带 `--delete`；旧目录里有本地不存在的构建产物（例如整个 `strict-rootfs/`，属 P5/P6 验收资产）。对该目录 dry-run 会删掉约 1.1 万个文件。用**新目录**（如 `DEST=aos-p8`）跑 spike，保留旧产物。若确实要覆盖旧目录，先备份并逐项核对删除清单。

另注意：`sync-to-builder.sh` 会显式同步被 git 忽略的 `reference/` 目录（`--include reference/`），clone 下来的仓库可能没有它，需确认来源。

**构建机环境自检**（读到就说明门已通）：
```sh
ssh aos-builder 'hostname; ls -d /glibc-lab/sysroot3 /glibc-lab/cross2/bin; \
  ls /glibc-lab/cross2/bin/x86_64-unknown-linux-gnu-{gcc,nm,readelf,strip,ld,ar,ranlib}; \
  df -h /glibc-lab; ls ~/aos-bootstrap/live-bootstrap/distfiles | wc -l'
```
要求：`sysroot3/usr/lib/ld-linux-x86-64.so.2` 可执行、cross2 七个前缀工具齐全、可用空间 ≥25 GiB（实测远大于此）、distfiles 中 S1 的 10 个 tarball 全部存在且 SHA256 与 `PINS-TO-APPLY.md` 一致。缺任一就停在摄入门，不用宿主件替代。

---

## 5. 下一步该做什么（按顺序，不可跳步）

两个门都已在 2026-12-17 解除：

1. **决策门 S0**：用户回「授权」= 写 SSH 别名 + S0 签批；接受 CPython + CMake + LLVM 进入严格链，D1=B / D3=B / D2=A / D4=A 维持。
2. **构建机门**：`aos-builder` 可用，pass3 sysroot、cross2、distfiles、磁盘空间均就位；因原 15 GiB VM 在 LLVM 编译中崩溃，现以 **6 GiB / 8 vCPU** 运行，后续构建请把 `JOBS` 降到 3–4。

已完成的固定顺序（详见 `build/p8-spike/evidence/2026-12-17/RESULTS.md`）：
```
sync-to-builder.sh → fetch-sources.sh → apply-pins.sh → LLVM 验签
  → preflight.sh（S2_SPIKE_READY=YES）
  → clang-poc.sh（CLANG_BPF_POC_PASS）
  → build-tools.sh（SPIKE_B_OK）
```
**注意**：`sync-to-builder.sh` 带 `--delete`，会把远端 `sources.lock` 覆盖回本地 45 行版本；**最后一次同步之后必须重跑 `apply-pins.sh`**，否则预检会假 FAIL。

现在该做的不是重跑 spike，而是把 PoC 结论推进到正式链：
- ~~D1=B：正式 clang 自举~~ **已完成**：`build/p8-formal/d1-bootstrap.sh` 得 `D1_FORMAL_PASS`（带 TLS CMake + clang 23.1.8 + 内置头），`d1-bpf-tools.sh` 得 `D1_BPF_TOOLS_PASS`（libelf + libbpf + bpftool v7.7.0，无宿主库）。产物在 `/glibc-lab/p8-formal/prefix`，**未并入 sysroot3**。
- ~~D3=B 首件~~ **已完成**：`build/p8-formal/d3-basetools.sh` 得 `D3_BASETOOLS_VERIFY_OK`——从 pinned edk2-stable202611 + brotli + util-linux 自编 12 个 BaseTools C 工具，12/12 PT_INTERP=pass3 loader、`.comment`=15.2.0、无宿主库、libuuid 正控实跑通过。证据 `build/p8-formal/evidence/2026-12-18/`，协作决议 `deliverables/gstack/feature-dev-d3-basetools-2026-12-18.md`。libuuid 未进交付 ELF（仅正控验证可用）。
- ~~D3 OVMF 二阶段~~ **首编门已完成**：`build/p8-formal/d3-ovmf.sh` 得 `D3_OVMF_BUILD_OK` + `D3_OVMF_VERIFY_OK`（A2..A14 全过、RC=0）——严格链 cross2 GCC 15.2.0 + sysroot3 首编 `OvmfPkgX64.dsc`（`-t GCC`），1929 个 C `.obj` 的 `.comment`=15.2.0、55 个 NASM 汇编 `.obj` 按 GNUmakefile 规则豁免，6 个 dsc 真实宏显式 FALSE、无 iPXE/UefiPxeBcDxe/E1000 blob。证据 `build/p8-formal/evidence/2026-12-18/ovmf/`（含 `RESULTS.md` 与纠错记录），契约 `OVMF-GATE-SPEC.md`。脚本新增 `v` 阶段可对已有产物独立重跑 verify（免重编）。**构建门已完成；A1 已把同一份 OVMF 并入 sysroot3 并复用冷启门**。14 submodule 仅核 OpenSSL 一项、iasl/NASM 固件链/ESP32 仍未验证；systemd-boot 与 A/B 已由 S6 QEMU 门补齐。
- ~~UEFI 冷启门~~ **已完成（用户拍板"先 A"）**：`build/p8-formal/d3-uefi-coldboot.sh` 得 `D3_UEFI_COLDBOOT_OK`——QEMU 6.2 TCG 把严格链 OVMF_CODE/VARS + 同链自编 Shell.efi（BOOTX64.EFI）从加电冷启到 UEFI Shell，串口实证 `BdsDxe loading/starting` → `UEFI Interactive Shell v2.2 / EDK II / UEFI v2.70` → `FS0:` → `startup.nsh` 输出 `AOS_UEFI_COLD_BOOT_SHELL_OK`，无 deadloop。排错用 RIP 采样+栈回溯+addr2line 定位到 `PlatformCpuCountBugCheck`（tianocore bug 4250，宿主 QEMU 6.2 拓扑触发，固件正确主动挂起），按源码官方开关加 `-fw_cfg ...X-Cpuhp-Bugcheck-Override,string=yes` + `q35,smm=on` + pflash 分离后通过。证据 `build/p8-formal/evidence/2026-12-18/uefi-coldboot/`。**边界**：cpuhp override 是宿主 bug 绕过；SecureBoot/真机未验；内核引导/systemd-boot/A-B 已由后续门补齐。
- 用户已拍板冷启门后**转 B（网络闭环 / agent 主体闭环）**；systemd-boot → A/B → 真机为后续候选，非当前路径。
- **B 线 · agent 主体闭环**：L3 四门已从宿主 harness 升级为**镜像内 QEMU 冷启运行时证据**，G-L3-2 已补成**换模型身份强门**——① ✅ aos-comp 拆出 headless-only 静态二进制（去 smithay/图形库，static-pie），D-L3-A 修复抽到单一副本；② ✅ 静态 Rust 探针 `aos-l3-probe`（复用 aos-ipc，无 Python）随两个静态 ELF 装进严格链 P7 rootfs，systemd unit 在 guest 内跑四门，串口 `L3_GUEST_VERIFY_OK`（证据 `guest/RESULTS.md` + `serial.log`）；③ ✅ headless 网关补 `AgentModel`/`AgentModelQuery` 转发（同 D-L3-A 类修复）+ 单测，探针 phase1 记模型身份 A、phase3 换 `provider/model` 配置重启 chat 验证 A→B 真变了、知识/身份不变（串口 `G-L3-2a/b/c`）；④ 显示后端回归在构建机 cargo check 通过、零警告；⑤ ✅ 全链冷启（固件→内核→systemd→登录→Agent）已在 QEMU 贯通（`FULLCHAIN_OK`）。下一步（按序，2026-12-20 更新）：
- **需用户（我做不了）**：① ~~真机窗口~~ 真机已上线（`aos@192.0.2.113`），只读盘点已完成；~~严格链 G1–G8 写盘授权~~ 用户已授权并完成 ESP/rootfs 写盘 + fbcon 内核 + 首版 TUI + 显示修复版 TUI（证据见上表）；~~首次重启拍屏~~ 已完成：ASCII banner + `aos>` 提示符、无方块已坐实（仅残余两行内核 printk）。**当前现场动作：再重启真机一次（BootNext=0002 一次性），进严格链；① 屏幕确认 TUI；② 严格链 dropbear SSH 已注入（`:22`，root 密码（见安全交接渠道），unit `-F -R`，已 enable，QEMU `SSH_LISTEN_OK` 实证），重启后可直接 `ssh root@<严格链IP>`（若 SSH 可达）；③ 回旧栈后读 `/boot/aos-strict-rootfs/var/log/aos/net-probe.log` 确认 `NET_PROBE_OK`（ping 网关/223.5.5.5/DNS/外网）。已坐实：屏幕内核日志行消失；严格链 Wi-Fi 关联+DHCP+DNS（`wpa_state=COMPLETED`、`192.0.2.102`、`nameserver 192.0.2.1`，证据 `2026-12-22/tui-wifi-flash/NET-PROBE.log`）；探针改用 `ip` + 原子锁并第五次写盘；dropbear SSH 第六次写盘（`2026-12-22/strict-ssh-dropbear/`，清单 20/20、读回全绿）。已坐实：屏幕内核日志行消失；严格链 Wi-Fi 关联+DHCP+DNS（`wpa_state=COMPLETED`、`192.0.2.102`、`nameserver 192.0.2.1`，证据 `2026-12-22/tui-wifi-flash/NET-PROBE.log`）；探针因 rootfs 无 `ifconfig`/`route` 未跑 ping，已改用 `ip` + 原子锁并第五次写盘（`2026-12-22/tui-wifi-probe-fix/`，清单 18/18、读回全绿）**（严格链 Wi-Fi 三根因已修复并第四次写盘：`Name=wl*`、udev 规则 + 显式 enable `wpa_supplicant@wlp0s20f3`、`aos-net-probe.sh` 等 DHCP 后刷新 resolv.conf；证据 `build/real-machine/evidence/2026-12-22/tui-wifi-flash/`，清单 18/18、独立读回全绿）；strict rootfs 无 sshd 故 SSH 不通属预期，回旧栈后再落证。② ~~D4 决策~~ 用户已选"接受固件例外"，4 件 AX211 明文固件纳入并标注；③ D1 决策：systemd 用户态 bpf-framework 是否投入 8–15 人天（默认 A=不做，一手查证见 A6 决策记录）；④ 真·换本地权重（仓库无权重文件/推理引擎，当前 A2 只换 HTTP 后端）。高风险授权门背景仍见 `deliverables/research/real-machine-strict-chain-authorization-gate-2026-12-21.md`。
- **我能全速推进的已完成项（不需用户）**：S5c systemd-boot 严格链重编（`D2_SYSTEMD_BOOT_BUILD_OK`）；S6 全线完成（核心门 + bless + GPT 双 slot + 真实 rootfs 损坏回落 + 两 slot 独立内核）；P6 Wi-Fi WPA2-PSK 关联（`WIFI_ASSOC_OK`）+ SAE/DHCP 诚实能力门（`WIFI_SAE_CAP_OK`）；A1 OVMF 并入 sysroot3；A2 换 HTTP 后端真实响应差异门；A6 BTF/CO-RE 决策记录；A7 P7 可移植收口（`P7_PORTABILITY_CLOSEOUT_OK`）。所有证据目录见上表与 `evidence/2026-12-20/`。
- **剩余边界（不得写成 PASS）**：~~真机写盘/改启动顺序~~（已授权完成，但屏幕效果待拍屏）、真机 bless 的 efivars 持久化、真机 AX211 关联/DHCP 数据面与跨机真实 AP、SAE 四次握手 COMPLETED/真实 DHCP 数据面、ESP32 runtime、BTF/CO-RE、systemd bpf-framework、物理坏道、真权重。**内核 BPF syscall/cgroup2 + bpffs/cgroup2 运行时门已通过**（`build/minimal-vm/evidence/2026-12-17/RESULTS.md`）；BTF/CO-RE 与 systemd bpf-framework 按 A6 决策默认不做，不得用 spike PASS 顶替。

---

## 6. 铁律（违反会让结果作废）

1. **完全开源可控 + 自主完整编译发布**是地基，最高优先级；任何"用现成二进制拼装"的方案都违背项目根本目标。
2. **配方 ≠ 产物 ≠ 运行时**，三者不能互相替代宣称完成。**CI 绿 ≠ 严格链绿 ≠ 真机绿**：`.github/workflows/agent-core-ci.yml` 只跑 host mock 门，strict 门必须在 Linux 构建机手工 `./build.sh strict`。
3. **hash pin 必须来自官方**，不估算、不猜；缺精确来源就写"待获取"，不塞进 lock 充数。
4. **fail-closed**：预检不过就停，不强行开跑，不用宿主件冒充严格链产物。
5. **多终端是"同一主体，不同身体"**：核心用可移植 C；x86/ARM 跑 Linux 全量，ESP32 跑最小身体。**不要**试图给 ESP32 刷同一镜像、跑 systemd。
6. **网络 > 文本界面 > 图形桌面**：先把网络打通，GUI 不是验收前置。
7. **LLM 只是逻辑单元**，不是 agent 本身；知识/状态/意志账本属于 OS 且跨模型持久。

---

## 7. 一句话总结给接手人

> 从公开仓库 clone → checkout `workbuddy/p8-strict-chain-bootstrap-da10b7a7`（不是 main）→ 读 `CHANGELOG.md` 和第 3 节的产品/开发计划 → 向项目负责人要构建机 REMOTE。S0 已签批；严格链 D1/D3、S5c/S6、P6 Wi-Fi、L3 四门、A1–A7 可推进项均已落证据；下一步只剩真机窗口、D4 固件 blob、D1 bpf-framework 投入、真权重等用户决策门，不再重跑 spike。
