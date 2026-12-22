# AOS 变更日志

本文件记录 AOS 的版本变更。版本号语义：`主版本.次版本.修订号`；
次版本号递增表示新增里程碑阶段，主版本号保留给地基级重写完成。

---

## [未发布] — 2026-12-21（真机严格链跑通 + 账本跨冷启持久；G1–G8 完整字面仍以 QEMU stdout 为准）

**主题**：真机 `aos@192.0.2.113` 上线，完成只读盘点；坐实 G6 硬件身份、真机 Wi-Fi 数据面、BTF 运行时与 6.18.67 bundle 暂存；严格链刷盘/改启动顺序作为高风险授权门，未获授权不执行。随后真机严格链写盘→诊断黑屏假死→fbcon 内核重编→真机屏幕可见 + L3 跑通（见下半节）；并补上账本跨 QEMU 真冷启持久门。

- **账本跨 QEMU 真冷启持久门（核心命题补环）**：新增 `build/agent-core/aos-tools.c` 的 `willget`/`willpatch` 命令（cross2 GCC 15.2.0，`.comment`=15.2.0，SHA `5ec3a916…`），`build/agent-core/build-tools-extended.sh`（严格链编译 + 本地 IPC 快验）、`persist-prep-image.sh`（镜像副本注入 + 账本清空）、`persist-run-qemu.py`（pexpect 两轮冷启 + poweroff）。得 `AOS_LEDGER_PERSIST_COLDBOOT`（6/6 断言 PASS）：轮1 willpatch 写 gen1/Tokyo Night + ledger-verify PASS + 正常关机；轮2 同一镜像再冷启读到 gen1/Tokyo Night（非 gen0）+ ledger-verify PASS；镜像 SHA prep `df687c2d` → 轮后 `3f9b5656` 字节变化=账本真落磁盘。**区别**：既有 `proto_v1.txt` 的 `restart` 只是进程重启，L3 四门用 `/run` tmpfs（故意设计）；本门首次覆盖"账本跨机器重启持久"。证据 `build/agent-core/evidence/2026-12-21/ledger-persist-coldboot/`（SHA 自校）。**边界**：QEMU 级非真机；真机严格链跑 L3 验证 unit（state 在 tmpfs），产品级持久账本未在真机部署；只断言意志账本，知识层由同一口径覆盖未单独断言。
- **真机只读盘点**：新增 `build/real-machine/evidence/2026-12-21/baseline-oldstack/`（`REALMACHINE-RAW.txt` + `RESULTS.txt` + `EVIDENCE.SHA256SUMS`，`shasum -c` 通过），得 `AOS_REALMACHINE_BASELINE_OK`。SSH 用 `PubkeyAuthentication=no` + 密码认证（本地多密钥触发 "Too many authentication failures"）。
- **已做实（不刷盘）**：G6 硬件侧 GPU `8086:46aa` + i915 + `card1-DSI-1` 内屏、Wi-Fi `8086:51f0` = Intel AX211 160MHz + `iwlwifi` 固件 `so-a0-gf-a0-89.ucode`；**真机 Wi-Fi 数据面**（SSID `803` 关联、DHCP `192.0.2.113/24`、`proto dhcp` 默认路由、ping 网关与构建机 0% 丢包）——坐实此前 QEMU hwsim 拿不到的真机 DHCP 租约与数据面；旧栈 BTF（`/sys/kernel/btf/vmlinux`）+ bpffs + cgroup2 + systemd 259 `+BPF_FRAMEWORK +BTF`；Agent 栈 20+ 二进制在位。
- **关键发现 · 暂存 bundle**：`/var/home/aos/aos-incoming/aos-kernel-bundle{,-v2,-v3}/bzImage` 为 `6.18.67 (builder@builder)` #1/#2/#3，含 i915 DSI patch、AX211 固件、wpa 2.12.2、initramfs；当前**未引导**（真机仍跑 7.2.15 旧栈）。配置 `CONFIG_EFI_STUB=y/IWLWIFI=m/DRM_I915=m`。**边界**：由 builder@builder 编译，须与构建机严格链产物对账 `.comment`/SHA 后方可认作严格链交付，不凭文件名误判。
- **核心诚实边界**：真机当前引导栈 = AOS 1.1 旧栈（kernel 7.2.15 / systemd 259 / GRUB 2.12 / ostree），**不是 P8 严格链产物**（6.18.67 严格链 / systemd 255 / systemd-boot / GPT A/B）。真机在线 ≠ 真机绿。严格链 G1–G8 保持 `BLOCKED / UNVERIFIED`。
- **高风险授权门（未执行）**：写盘（NVMe p1/p7/p8，真机双系统含 Windows NTFS）、改启动顺序/引导器（systemd-boot + NVRAM BootOrder + BLS）、真机重启——MateBook E 无串口、G8 诊断通道未坐实，起不来只能物理恢复。本轮一律不碰。决策文档 `deliverables/research/real-machine-strict-chain-authorization-gate-2026-12-21.md`。
- **文档**：`HANDOFF.md` 状态表加真机只读盘点行、更新"需用户"段（真机已上线但严格链刷盘需授权）。

---

## [未发布] — 2026-12-22（严格链 rootfs 补 txt 交互界面 + 联网配置，QEMU 门 green）

**主题**：按用户"真机联网 + txt 界面"诉求（选"严格链补联网和 TUI"方向），在构建机 + QEMU 零真机风险下，给严格链 rootfs 补上可交互文本前端和 Wi-Fi 配置；随后用户授权"接受固件例外 + 现在写盘"，首次写盘真机，拍屏发现显示瑕疵后修复并在 QEMU 全绿验证，再把修复版写回真机。

- **aos-tui（新增 crate `compositor/crates/aos-tui`）**：纯文本交互前端，复用 aos-ipc（NDJSON over Unix socket），读键盘一行 → 发 `AgentPrompt` → 收 `AgentReply` 打印；支持 `:help`/`:model`/`:quit`。严格链静态编译（复用 aos-l3-probe 的 `shim/rustc` crt-static），产物 static-pie、`ldd=statically linked`、无 slint/smithay/X11 符号，SHA `191a3e84…`。本地 IPC 快验（headless 网关 + mock chat + 管道输入）banner + 提示符 + 离线回执（atlas）+ `:model` 身份全过。
- **rootfs 注入（`build/real-machine/inject-tui-network.sh`）**：注入 3 个静态件 + `aos-agent-runtime.service`（常驻 headless 网关 + chat）+ `aos-tui@.service`（按 %I 绑 tty，真机 tty1）+ `wpa_supplicant@.service`；Wi-Fi 配置 SSID 803（PSK 从真机旧栈读）+ `25-wlan.network`（DHCP）+ `regulatory.db`+`.p7s` 签名（`CONFIG_CFG80211_REQUIRE_SIGNED_REGDB=y`）。清单 10 项 SHA 自校全 OK。修正两个 bug：`TTYPath=/dev/tty%I` → `/dev/%I`（%I 已含 tty 前缀）；TUI 连接 IPC 加 30s 重试（等 agent-runtime 起来）。
- **QEMU 冷启门（`verify-tui-network-qemu.sh`）**：复刻真机 NVMe nvme0n1p7 子目录 + sd-boot + fbcon 内核 + 补丁版 initrd-v2（22784b90）。串口铁证：内核 6.18.67、`EXT4-fs(nvme0n1p7)` 挂载无 switch_root 错、`Started AOS Agent runtime` + `Started AOS txt UI`、TUI banner（`AOS · 开机即 Agent`）+ `模型身份 aos-local/Bonsai-2-27B` + `aos>` 提示符。证据 `build/real-machine/evidence/2026-12-21/tui-network-qemu/`（RESULTS.md + serial.log 639 行 + BUILD-EVIDENCE.raw + INJECTION-MANIFEST.txt，SHA 自校）。
- **真机写盘（用户授权"接受固件例外 + 现在写盘"）**：`flash-tui-rootfs-to-realmachine.sh`（门卫）把 TUI rootfs 写到真机 `/boot/aos-strict-rootfs/`（NVMe p7 子目录），旧版备份 `.pre-tui`；清单 14/14 自校；aos-tui SHA `191a3e84…`、固件 `fb3025e8…` 与构建机一致；BootNext=0002 一次性，ESP 内核/initrd/BLS/BootOrder/Windows/GRUB/分区表未动。
- **AX211 固件（D4 例外）**：用户明确选"接受固件例外"——把 Intel 闭源 ucode 作为硬件初始化微码纳入（像 Fedora）。4 件明文固件（SO/TY 89 + pnvm）从真机 linux-firmware 解压（严格链内核未开 `CONFIG_FW_LOADER_COMPRESS`，不能加载 .xz）；`AOS_D4_FIRMWARE_EXCEPTION.txt` 诚实标注非严格链自编译件。这是对第 1 铁律"完全开源可控"的有限例外。
- **诚实边界**：QEMU 级非真机；输入链路分两段验证（本地 IPC 快验覆盖键盘→AgentPrompt→AgentReply，QEMU 只断言 banner/提示符可见，无头串口无法注入键盘）；真机已写盘但**未重启**——tty1 交互界面与 Wi-Fi 关联/DHCP 数据面待现场确认，不得写成 PASS；regdb 早期告警 `cfg80211: failed to load regulatory.db`（initrd 阶段路径未就绪，rootfs 内已就位，真机需复核）；模型后端离线 mock（非真实推理）。
- **真机首版拍屏反馈 → 显示修复**：用户重启拍屏确认 TUI 启动（banner + `aos>` + L3 跑完、无 panic），但中文/边框字符在 fbcon 固定 PSF 点阵字体下变方块（PSF2 最多 256 字形，无 CJK，属硬限制），且 L3 guest `tee /dev/console` 与 agent-chat 日志刷屏抢 tty。修复：`aos-tui` UI 全 ASCII（banner/help/状态/提示符）+ 启动 ANSI 清屏 + `ascii_reply()` 只对显示层转写回执（账本/知识层数据不变，新 SHA `1abaa60a…`）；`aos-agent-runtime.service` 输出改到 `/var/log/aos/{comp,chat}.log` + `RUST_LOG=warn`；L3 guest drop-in 去掉 `/dev/console` 只写 `/run/aos-l3/result.txt`。QEMU 全绿（ASCII banner/提示符可见、agent WARN 刷屏 0 条、L3 不刷屏）。
- **显示修复版写回真机（2026-12-22）**：用户回旧栈后，把修复版 tar（SHA `4e204e1b…`）传到真机、最新脚本 `44d0b1a4…` 校验后执行 `flash-tui-rootfs-to-realmachine.sh`（门卫 `AOS_REALMACHINE_FLASH_CONFIRM=YES`）。全绿：清单 16/16 自校、原子切换 rootfs、旧版备份到 `.pre-tui-display`（原始 `.pre-tui` 保留不动）、BootNext=0002、ESP 内核 `22a7f35e`/initrd-v3/BLS/BootOrder/Windows/分区表未动、**未自动重启**。独立读回确认 TUI SHA `1abaa60a…`、ASCII banner 字符串、日志分流/TtyPath/drop-in 正确、16 项清单、固件与 regdb SHA 一致。证据 `build/real-machine/evidence/2026-12-22/tui-display-flash/`（FLASH LOG + 独立 readback，SHA 自校）。**现场验证**：用户再次重启拍屏确认 ASCII banner 完整、无中文方块、`Model: aos-local/Bonsai-2-27B [ready]` + `aos>` 提示符可见，显示修复在真机生效。**残余**：banner 后仍刷两行内核 printk（i915 `drm_WARN_ON ... greatest stack depth` + `pci 0000:00:1f.3 deferred probe pending: snd_hda_intel`），见下条。
- **内核 printk 刷屏修复（2026-12-22，构建机 + QEMU 全绿，真机待写盘）**：查证 kernel.org `printk-basics` 确认 `console_loglevel` 是 `/proc/sys/kernel/printk` 四值中的第一个、无独立 sysctl 文件；`aos-tui@.service` 加 `ExecStartPre=/bin/sh -c 'echo 3 > /proc/sys/kernel/printk || true'`，只压 console 输出、`dmesg` 环形缓冲区不受影响（诊断仍可读），`|| true` 防止 sysctl 不可写拖垮 TUI。踩坑：第一版误写 `/proc/sys/kernel/console_loglevel`（不存在）导致 QEMU 里 unit 反复重启、prompt 不出，修正路径后 QEMU 冷启全绿（banner + 提示符 + 无 sysctl 报错 + 无 agent/L3 刷屏）。新 tar `310ccee…`、写盘脚本 `57dee850…`（备份 `.pre-tui-loglevel`，保留前两级备份）。证据 `build/real-machine/evidence/2026-12-22/tui-loglevel-quiet/`（SHA 自校）。**边界**：真机尚未写盘（拍屏时仍在严格链运行、SSH 不通），待用户回旧栈后写入；Wi-Fi 数据面仍待现场确认。
- **内核 printk 压制版写回真机（2026-12-22）**：用户回旧栈后传新 tar `310ccee…` + 脚本 `57dee850…`，执行写盘全绿：清单 16/16、原子切换、旧版备份 `.pre-tui-loglevel`（保留 `.pre-tui` / `.pre-tui-display`）、BootNext=0002、未自动重启。独立读回确认 TUI unit 含 `ExecStartPre=/bin/sh -c 'echo 3 > /proc/sys/kernel/printk || true'`、TUI SHA `1abaa60a…`、ESP 内核 `22a7f35e`/initrd-v3 `5223bef1`/sd-boot `75a4ddfa`/BLS 未动。**环境发现（旧栈）**：本次回旧栈后 `/boot` 为 p8 btrfs 子卷、p7 未自动挂载（initramfs 挂过但 ostree switch-root 后未带过来），手动挂 p7 到 `/boot` 并重挂 p1 到 `/boot/efi` 后 strict rootfs 与 ESP 全部完好（fsck.vfat 279 文件）；严格链下次启动由 initrd 自行挂载，不依赖旧栈挂载点。证据 `build/real-machine/evidence/2026-12-22/tui-loglevel-flash/`（SHA 自校）。**边界**：写盘正确 ≠ 屏幕效果已验，内核日志是否消失仍待用户重启拍屏确认；Wi-Fi 数据面待确认。

---

## [未发布] — 2026-12-20（2.1.0 之后，分支 `workbuddy/p8-strict-chain-bootstrap-da10b7a7`，基于 `p8/strict-chain-bootstrap`）

**主题**：S5c/S6/P6 剩余虚拟机门全部收口，OVMF 并入 sysroot3，L3 换后端、A6 决策与 A7 可移植收口落证据；真机/固件/真权重/ bpf-framework 保持诚实边界。

- **A1 · OVMF 并入 sysroot3 交付口径**：新增 `build/p8-formal/d3-ovmf-sysroot3-merge.sh`，把与证据清单和冷启门 PROVENANCE 三向一致的严格链 OVMF 产物并入 `/glibc-lab/sysroot3/usr/share/aos/firmware/`；`d3-uefi-coldboot.sh` 增加环境变量覆盖固件来源并修复证据目录过早 tee 的问题。得 `D3_OVMF_SYSROOT3_MERGE_OK`，并用 sysroot3 路径复用冷启门通过。证据 `build/p8-formal/evidence/2026-12-20/ovmf-sysroot3-merge/`。
- **A4 · 真实 rootfs 写入损坏回落门**：新增 `build/p8-formal/s6-ab-real-corrupt-probe.sh`，把 inactive slot B 的 ext4 superblock magic `53ef → 0000` 真写坏，boot counting `+3 → +2-1 → +1-2 → +0-3 → bad`，第 4 轮回落 good slot A。得 `S6_AB_REAL_CORRUPT_OK`，证据 `build/p8-formal/evidence/2026-12-20/s6-ab-real-corrupt/`。**边界**：非真机、非物理坏道。
- **A3 · 两 slot 独立内核版本门**：新增 `build/p8-formal/s6-ab-independent-kernel-probe.sh`，slot A 使用 base 内核、slot B 使用严格链 BPF 内核，BLS 分别指向 `/bzImage-a.efi` / `/bzImage-b.efi`；升级写入后启 B，写坏后回落 A 且构建戳分别命中。得 `S6_AB_INDEPENDENT_KERNEL_OK`，证据 `build/p8-formal/evidence/2026-12-20/s6-ab-independent-kernel/`。修复 `strings | grep -qF` 在 `pipefail` 下的 SIGPIPE 假失败与 `grep -m1F` 参数顺序错误。
- **A2 · 换模型后端真实响应差异门**：新增 `l3-model-backend-mock.py`（opencode-compatible HTTP/SSE）+ `l3-model-swap-harness.sh`，两个行为不同的后端通过 IPC 产生不同 AgentReply，换 B 后 mind 的 identity/theme 不变。得 `L3_MODEL_SWAP_BACKEND_OK`，证据 `build/p8-formal/evidence/2026-12-20/l3-model-swap/`。诊断并修复 learn 缓存导致的问题命中直达路由（换 B 前删 `knowledge.jsonl`、保留 `mind/current.json`）。**边界**：换 HTTP 后端，不是换本地权重。
- **A5 · Wi-Fi SAE/DHCP 诚实能力门**：`p6-wifi-build-tools.sh` 支持 `AOS_WPA_EXTRA_CONFIG` / `AOS_WPA_EXTRA_CFLAGS`，用严格链 OpenSSL 编出 `wpa_supplicant-ap-sae`；新增 guest 脚本与 `p6-wifi-sae-dhcp-probe.sh`。得 `WIFI_SAE_CAP_OK`：SAE 编译、`key_mgmt=SAE` 解析、wpa 进程存活、udhcpd 启动；证据 `build/p8-formal/evidence/2026-12-20/p6-wifi-sae-dhcp/`。**边界**：同机 hwsim 下 SAE 四次握手 COMPLETED 与 DHCP lease 未达成，未伪装 PASS。
- **A6 · BTF/CO-RE + systemd bpf-framework 决策记录**：新增 `deliverables/research/p8-btf-core-bpf-framework-decision-2026-12-20.md` 与一手证据 `build/p8-formal/evidence/2026-12-20/a6-btf-core-decision/`。实测内核无 `CONFIG_DEBUG_INFO_BTF`/`.BTF`、无严格链 pahole；systemd 源码有 3 个 `.bpf.c`（`src/core/bpf/`，纠正旧记录），但 S5c 构建 `bpf-framework=disabled`、`BPF_FRAMEWORK=0`。默认决策 A=不做；若启动需用户决策门（8–15 人天）。
- **A7 · P7 可移植收口**：修复 `port_freertos.c` 缺失 `esp_log.h`/`sys/time.h`/`netinet/in.h`/`arpa/inet.h` 与 `task_spawn` 丢弃参数、错误强转函数指针的问题；新增 `p7-portability-closeout.sh`，host/strict 两端重新跑通同向量与 nm 白名单，桩头 `clang -fsyntax-only -Werror` 得 `FREERTOS_SOURCE_SYNTAX_OK`。得 `P7_PORTABILITY_CLOSEOUT_OK`，证据 `build/agent-core/evidence/2026-12-20/`。CI 分支触发补上当前工作分支。**边界**：ESP32 runtime 仍 UNVERIFIED，CI 只跑 host mock。
- **文档**：`HANDOFF.md` 更新为当前分支与 A1–A7 状态表；`CHANGELOG.md` 本条汇总；`build/agent-core/README.md` / `RUNTIME-REPORT.md` 同步 A7 边界与源码清单。

- 构建机：`aos-builder`（新 SSH 别名），代码同步到远端 `aos-p8`，未覆盖旧 `aos`。
- 摄入门：`FETCH_SOURCES=YES`（10/10 SHA256 一致）；OpenSSL 3.5.10 补齐；LLVM `.jsonl`/`.sig` 验签通过（GPG Good signature + attestation subject digest 匹配）；`PIN_APPLY_OK`（`sources.lock` 45→55 行）；`S2_SPIKE_READY=YES`。
- **spike-A：`CLANG_BPF_POC_PASS`**。严格链 GCC 15.2 自编 CMake 3.31.12 + clang 23.1.8，并验证 `-target bpf`。耗时 2h10m59s（`JOBS=3`，VM 6 GiB / 8 vCPU）。PoC 产物留在 `/glibc-lab/work`，**未进 sysroot3**。
- **spike-B：`SPIKE_B_OK`**。CPython 3.11.18 + NASM 2.16.03 + iasl 20260930 全部由 cross2 GCC 15.2 编出，`.comment` 验证通过；build python 仅作生成器。耗时 6m15s。
- 实编修复并推送：`f023925`（loader/rpath、头文件注入、OpenSSL、IPv6、安装根与 smoke）、`4cb481c`（CMake/LLVM 路径）。
- 证据入库：`build/p8-spike/evidence/2026-12-17/`（日志、`RESULTS.md`、`SHA256SUMS`）。
- 环境记录：原 15 GiB VM 在 LLVM 编译中崩溃，已以 6 GiB / 8 vCPU 重启；`sync-to-builder.sh --delete` 会覆盖远端 `sources.lock`，最终同步后必须重跑 `apply-pins.sh`。
- **S4 内核 BPF 重编与产物化**：严格链 GCC 15.2 重编 linux-6.18.67，`BUILD_RC=0`（1427 秒）；`.config` 与 `bzImage` IKCONFIG 均通过 BPF 断言；`vmlinux`/模块 `.comment` 无宿主 gcc 11.4.0 污染，i915 锚点 11。新增 `build/packages/linux/package-bundle.sh` 固化 bundle，`aos-kernel-bundle-strict.tar.xz` SHA256 `ae4b8eba1e72d047ddec850ef3b8f6ef39e8f373c762186ea5c9cd29ba025eb0`。
- **QEMU 验收门**：用新内核 + P5 静态 busybox 重建最小 VM bundle，`smoke-test.py --mode direct-kernel --boots 3` 得 `SMOKE_PASS`（3/3 冷启，每轮 10 项断言全过，P5 无回归）。新增 `build/minimal-vm/bpf-runtime-check.py`，guest 内实测 `unprivileged_bpf_disabled=2`（`BPF_UNPRIV_DEFAULT_OFF=y` 的官方默认值）、bpffs 与 cgroup2 均可挂载，得 `BPF_RUNTIME_PASS`。证据入库 `build/minimal-vm/evidence/2026-12-17/`（含首次断言纠错日志、`RESULTS.md`、`SHA256SUMS`）。
- 纠错：首次 BPF 门把 `unprivileged_bpf_disabled=2` 误判为失败、并把命令回显中的 `BTF_PRESENT` 子串误判为存在；查 kernel.org `sysctl/kernel.rst` 后按配置推导期望值，并改为独立行匹配。内核未开 `CONFIG_DEBUG_INFO_BTF`，BTF/CO-RE 明确记为 `NOT_CONFIGURED_NOT_COVERED`。

- **D1 正式链产物通过**：`build/p8-formal/` 从 pinned 源码自编 zlib 1.4 + OpenSSL 3.5.10 + 带 TLS 的 CMake 3.31.12 + clang/llvm-strip 23.1.8（含 clang 内置头）+ elfutils 0.197 libelf + 内核树 libbpf/bpftool v7.7.0，全部由 cross2 GCC 15.2 编出、绑定 pass3 loader。`D1_FORMAL_PASS` + `D1_BPF_TOOLS_PASS`：clang 产出真 eBPF ELF，bpftool `.comment` 纯度与 `ldd` 无宿主库断言全过（首轮链接到宿主 libelf/libz 的结果已作废重编）。证据 `build/p8-formal/evidence/2026-12-17/`。提交 `606ee15`、`33ed4b1`。
- D1 实编纠错：OpenSSL 双前缀、`lib64` 落点、`-isystem /usr/include` 注入、`clang-resource-headers`/`llvm-objcopy` 组件坑、elfutils demangler、m4 wrapper、`VMLINUX_BTF=`、SHA256SUMS 空格文件名；全部写回脚本并加 fail-closed 断言。
- **D3 首件（BaseTools）通过**：`build/p8-formal/d3-basetools.sh` 从 pinned edk2-stable202611 + brotli gitlink + util-linux 2.38.1 用 cross2 GCC 15.2 编出 12 个 BaseTools C 工具（GenFv/GenFw/GenFfs/VfrCompile/...），`D3_BASETOOLS_OK` + `D3_BASETOOLS_VERIFY_OK`（15 条断言全绿）。12/12 PT_INTERP == pass3 loader，`.comment`=15.2.0 双向纯，依赖解析无宿主库，生成器溯源、libuuid 正控（pass3 实跑产出合法 UUID）、SHA256SUMS 全绿。全新目录 + `JOBS=1` 串行，无陈旧 .o。证据 `build/p8-formal/evidence/2026-12-18/`。软件工坊团队协作决议 `deliverables/gstack/feature-dev-d3-basetools-2026-12-18.md`。
- D3 实编纠错（三类"命令行变量覆盖 makefile 赋值"坑）：① F3 命令行 `LDFLAGS=` 吃掉 header 的 `LDFLAGS += $(EXTRA_LDFLAGS)`，11 工具丢 loader pin（实证旧产物 10/12 宿主 loader），改为把 STRICT_LDFLAGS 并入 EXTRA_LDFLAGS 后 12/12 全 pass3；② 命令行 `TOOL_INCLUDE=` 覆盖 VfrCompile 的 `-I Pccts/h` 与 BrotliCompress 的 `-I ./brotli/c/include`，改用 `EXTRA_OPTFLAGS` 纯追加；③ 依赖解析断言误伤严格链 libc、共享 prefix 下"恰好 12 文件"断言假红，均已修。更正事实：VfrCompile 用树内 Pccts antlr/dlg，非宿主 bison/flex。**libuuid 未进交付 ELF**（BaseTools 全树无 uuid_* 调用，仅正控验证可用）。

- **D3 OVMF 二阶段首编门通过（构建门，非交付验收）**：`build/p8-formal/d3-ovmf.sh` 从 pinned edk2-stable202611 + OpenSSL 3.5.7 gitlink 用 cross2 GCC 15.2.0 + sysroot3（`-t GCC`）首编 `OvmfPkgX64.dsc`，`D3_OVMF_BUILD_OK` + `D3_OVMF_VERIFY_OK`（A2/A3/A4/A5/A6/A8/A9/A10/A11/A12/A13/A14 全过，RC=0）。1929 个 C `.obj` 的 `.comment`=15.2.0 双向纯，55 个 NASM `.obj` 逐个按 GNUmakefile `$(NASM)` 规则豁免（含无 `.comment` 负控）；6 个 dsc 真实宏显式 FALSE、无 iPXE/UefiPxeBcDxe/E1000 blob；OVMF.fd SHA256 `2601020e…`。证据 `build/p8-formal/evidence/2026-12-18/ovmf/`，契约 `OVMF-GATE-SPEC.md`。
- D3 OVMF 实编纠错（均写回脚本与规格）：① A14 证据源错误——EDK2 `-D` 是配置宏，只参与 dsc/fdf 展开，**不进 build.log/AutoGen.h/编译命令行**，改从 `BuildOptions/gCommandLineDefines` 取证（实测 8 个宏在 build.log 命中全 0）；② 宏名错误——旧传 `NETWORK_PXE_ENABLE`/`TLS_ENABLE`/`HTTP_BOOT_ENABLE` 是 dsc 不存在的名字（EDK2 照记进 BuildOptions 但不使用 = 假绿），真实宏 `NETWORK_PXE_BOOT_ENABLE`/`NETWORK_ISCSI_ENABLE` 默认 TRUE 从未关掉，改真实名并显式 FALSE；③ A14 产物层裸 `pxe` 子串误判压缩 FV 随机字节 `]pxe`（偏移 0x12e79f），改匹配已知模块/特征名（UefiPxeBcDxe/iPXE/E3522X2.EFI/E1000）+ Build 目录无对应驱动；④ A13 证据清单时序 bug——清单早于 A13/A14 vok 与 PASS 写入，归档后 `sha256sum -c` 报 verify.log FAILED，改在全部断言与 PASS 后统一生成自校；⑤ 新增 `v` 阶段支持对已有产物独立重跑 verify（免重编 3 分钟固件）。

- **D3 UEFI 冷启门通过（G3，用户拍板"先 A"后执行）**：新增 `build/p8-formal/d3-uefi-coldboot.sh`，在构建机用 QEMU 6.2 TCG 把严格链自编的 `OVMF_CODE.fd`/`OVMF_VARS.fd` 配合同链自编的 `Shell.efi`（作 `EFI/BOOT/BOOTX64.EFI`）从加电冷启到 UEFI Shell，得 `D3_UEFI_COLDBOOT_OK`（RC=0）。串口实证完整引导链：`BdsDxe: loading/starting Boot0002` → `UEFI Interactive Shell v2.2 / EDK II / UEFI v2.70` → `FS0:` 映射 → `startup.nsh` 执行 `ver` + `echo AOS_UEFI_COLD_BOOT_SHELL_OK`，无 CpuDeadLoop/ASSERT 痕迹。证据 `build/p8-formal/evidence/2026-12-18/uefi-coldboot/`（含 `RESULTS.md`、串口日志、PROVENANCE、SHA256SUMS，全自校 OK）。
- 冷启门排错（从卡死到通过，全程 RIP 采样+栈回溯+addr2line+objdump 定位，非猜）：RIP 锁死 `0x83d0d2` → `Ovmf.map` 定落 PlatformPei → objdump 见 `CpuDeadLoop` 循环 → 栈返回地址 `0x847706` → addr2line 命中 `PlatformInitLib/Platform.c:533 PlatformCpuCountBugCheck`。根因是 QEMU 6.2 CPU hotplug 拓扑触发 tianocore bug 4250，固件按设计主动挂起（**宿主 QEMU bug，非固件缺陷**）；按源码 `:492` 给出的官方开关加 `-fw_cfg name=opt/org.tianocore/X-Cpuhp-Bugcheck-Override,string=yes` + `q35,smm=on` + pflash 分离，一次通过。**边界**：只证明确链 OVMF 能冷启到 Shell；内核/systemd-boot/A-B/SecureBoot 运行时/真机未验，cpuhp override 是已知宿主 bug 绕过。

- **B 线 · 缺陷 D-L3-A 修复（aos-comp headless 后端不转发 Agent 事件）**：`ipc_bridge.rs::poll_headless` 此前只处理 Subscribe/WillGet/WillPatch/WillSnapshot/WillRollback，`AgentPrompt` 等被 `_ => {}` 静默丢弃（显示后端 `poll()` 才有转发），导致断模型时 agent-chat 收不到提示词、`offline_reply` 永远无法经 IPC 观测（G-L3-3 直接卡死）。补 5 个转发放行（AgentPrompt/AgentStatus/AgentReply/CopilotState/AgentStep，与 `poll()` 同义）+ 回归单测 `headless_forwards_agent_prompt_and_reply_events`。提交 `88a999a`。
- **L3 runtime 四门验证证据入库（宿主级 harness，非 QEMU/镜像内）**：`build/p8-formal/evidence/2026-12-19/l3-runtime-verify/`。一次可重复脚本 `l3-runtime-verify.sh`（+ `l3-sock-probe.py`）跑通并在构建机实跑：G-L3-1 知识直达（WillPatch nord→dracula，问「当前主题是什么」不经模型得 `当前 theme=dracula（generation 2）`）、G-L3-2 换 endpoint（127.0.0.1:1→:2）重启 agent-chat 后答案与 mind 不变（弱形式）、G-L3-3 离线 `offline_reply` 含 `atlas`/`AOS 系统 agent`、G-L3-4「回滚到第 1 代」→ system 账本条目 → gen3 nord。A/B 回归：修复前 aos-comp（`4c1f254` 源码 `ipc_bridge.rs` sha256 `e0536838…`）同一探针 0 事件；修复后 `67ec616c…` AgentReply/AgentStatus/CopilotState 均到。**边界**：aos-comp 为宿主 cargo 动态 ELF、依赖宿主 libgbm/libseat/libinput/libxkbcommon/libwayland-server，sysroot3/p7 无这些库 → 只能作宿主级 harness，**不能进严格链镜像/QEMU，不是 P8 验收通过**；模型恒离线，G-L3-2 为弱形式。

- **B 线 · G-L3-2 升级为换模型身份强门（镜像内 QEMU，静态 ELF）**：此前 G-L3-2 只换 `AOS_OPENCODE_URL`（引擎地址），而模型身份 `provider/model` 来自 `opencode-engine.json`，两 URL 都离线 → `AgentModel` 身份未变，仅证明"知识跨进程重启不变"。本轮做实：① headless 网关 `ipc_bridge_headless.rs` 补 `Request::AgentModel`/`AgentModelQuery` 转发（同 D-L3-A 类 headless 丢事件修复）+ 单测 `headless_forwards_model_identity_events`，使镜像内可观测模型身份；② `aos-l3-probe` 新增 phase1 记录身份 A、phase3 验证身份切换 + 知识/身份不变；③ guest 脚本 phase3 写不同 `provider/model`（`aos-local/Bonsai-2-27B` → `alt-provider/Trial-7B`）重启 chat。构建机重编三个 static-pie ELF、重建 L3 rootfs 镜像，QEMU 实跑串口 `G-L3-2a 模型身份切换 A→B` / `G-L3-2b 知识不变` / `G-L3-2c 身份在场` + `L3_GUEST_VERIFY_OK`；全链冷启门复用新镜像复跑 `FULLCHAIN_OK`。证据 `guest/RESULTS.md`+`serial.log`、`fullchain-coldboot/RESULTS.md`+`fullchain-serial.log`。**边界**：仍是离线身份切换、非真·换模型权重、真机未验。

- **D2=A / S5c · systemd-boot 严格链重编构建门通过**：新增 `build/p8-formal/d2-systemd-boot.sh`，同一份 `systemd-255.7` 源码树**新 build dir**（`/glibc-lab/work/p5-systemd-boot`，不动 `p5-systemd`、不 install、不触碰 sysroot3）重编，meson 从 `-Defi=false` 改为 `-Defi=true -Dbootloader=enabled`（pyelftools 0.33 严格链 distfile 经 PYTHONPATH 供 elf2efi.py、不进镜像；不引入 gnu-efi）。构建机实跑得 `D2_SYSTEMD_BOOT_BUILD_OK`：meson `bootloader : enabled` 无 `Skipping systemd-boot.7`；产物 `systemd-bootx64.efi`（SHA `75a4ddfa…`）PE32+ EFI application x86-64、PE sig @0x40、无 `DT_NEEDED`；25 次 cross2 GCC 15.2.0 编译 0 次宿主 gcc、`--sysroot=/glibc-lab/sysroot3`；bootctl 经 sysroot3 loader 识别 `systemd 255`、编译串 `-BPF_FRAMEWORK`。证据 `build/p8-formal/evidence/2026-12-20/systemd-boot/`（RESULTS.md + PROVENANCE + 8 项证据 SHA256SUMS 全自校 OK）。一手查证 CO-RE 不强制（全树仅 `restrict-fs.bpf.c` 一个 bpf C 且 `bpf-framework=disabled`），本轮不预建 pahole/BTF。**边界**：仅构建门，未写 ESP、未做 sd-boot 冷启、`bootctl status` 运行态/A-B 回滚/真机均未验；下一项 S6（ESP 接入 + A/B QEMU 门）纯构建机+QEMU 可推进，真机 P6/准入需用户窗口授权。
- **S6 · boot counting 状态机门通过（QEMU 运行时，核心机制非完整双 slot）**：用户问"能不能用虚拟机"后决定 Wi-Fi 门暂缓、继续 S6。新增 `build/p8-formal/s6-sdboot-probe.sh` + `s6-bootcount-probe.sh`，构建机 QEMU 6.2 TCG 实跑：① 阶段一 `S6_PROBE_OK`——严格链 `systemd-bootx64.efi` 作 ESP 的 BOOTX64.EFI，读 BLS `aos.conf`（linux/initrd/options）引导内核，用 BLS options 注入 marker `aos.sdboot.probe=1` 证明命令行来自 sd-boot（sd-boot 在 TCG 下静默引导、banner 不到串口），全链到 Agent `L3_GUEST_OK`；② 阶段二 `S6_BOOTCOUNT_OK`——good 条目 `aos-a.conf` + 候选 `aos-b+3.conf`（坏 initrd），round1 `Error preparing initrd: Not found` 启动失败、计数 `+3→+1-2`，round2 到 `+0-3`（bad）后 sd-boot 自动回落 good 条目（marker `aos.slot=a`），round3-5 稳定在 slot A。证据 `build/p8-formal/evidence/2026-12-20/s6-boot-counting/`（15 项 SHA256SUMS 全自校 OK）。一手查证 UAPI BLS boot counting 语义（tries-left/tries-done 文件名编码）+ systemd-bless-boot 靠 `LoaderBootCountPath` EFI 变量。**边界**：仅核心状态机——单 ext4 盘+双 BLS（非双 rootfs）、无 GPT 三分区、无 guest 自动 bless（bless 二进制未进 rootfs）、无 bootctl status 运行态、非真机；下一步完整双 slot 需补 bless+generator 进 rootfs、GPT 双 slot、升级写 inactive slot，且重建 initramfs 改 root 识别需谨慎（动 bundle 基线）。
- **S6 · bless 成功去后缀门通过（QEMU 运行时，boot counting good 半环补齐）**：新增 `build/p8-formal/s6-bless-probe.sh`，构建机 QEMU 6.2 TCG 实跑得 `S6_BLESS_OK`。此前 S6 只验证了失败回落（bad 半环），缺"成功标 good 去后缀"这半环。本轮：① 把严格链 S5c 编出的 bless 工具链（`systemd-bless-boot` + generator + 同版 `libsystemd-shared-255.so`）注入 P5 rootfs 副本（不 install、不动 bundle/initramfs/sysroot3 基线）；② 真 FAT 镜像作 ESP（保证 rename 语义真实，QEMU `fat:rw:` 不做），BLS 条目 `aos-b+3.conf`（正常 rootfs + marker=b）；③ sd-boot 读带计数条目减计数 `+3→+2-1` → guest 启动成功 → boot-complete.target → `systemd-bless-boot --path=/boot good` → 串口实证 `Marked boot as 'good'`、ESP 条目变 `aos-b.conf`（去后缀=good）；④ bootctl status 运行态识别 `BOOTX64.EFI (systemd-boot 255)` + 默认条目 `aos-b.conf`。证据 `build/p8-formal/evidence/2026-12-20/s6-bless/`（14 项 SHA256SUMS 全自校 OK）。**AOS 特有改造（一手查证后按源码修）**： bless/generator 的 RPATH=`$ORIGIN/src/shared` 需在各自目录放同版 shared lib（否则 generator exit 127）；initramfs 用 BusyBox PID1，switch_root 后 systemd 未挂 efivarfs → bless.service `ExecStartPre` 自挂（诊断证实 `LoaderBootCountPath` EFI 变量本就存在）；systemd 255 bless 不支持 `--esp-path`、用 `--path=/boot`；generator 因 efivarfs 未挂载跳过 → 静态拉入 `basic.target.wants`。**边界**：与阶段一（BLS 引导）、阶段二（失败回落）合起来覆盖 boot counting 完整状态机（indeterminate→good / indeterminate→bad→good）；仍单 rootfs(marker)+真 FAT ESP、非双 rootfs slot、非 GPT 三分区、非真机；bootctl 在裸盘 IDE ESP 上报 "not partitioned/Not booted with EFI" 为探测限制，不影响 bless 去后缀实证。
- **S6 · 真 GPT 双 slot A/B 完整门通过（QEMU 运行时，S6 剩余边界补齐）**：新增 `build/p8-formal/s6-ab-probe.sh`，构建机 QEMU 6.2 TCG 实跑得 `S6_AB_OK`。此前 S6 各门是单盘 marker 区分，本轮做真双 rootfs + GPT 分区 + 升级写 inactive。**不动 bundle 基线**：在原 initramfs 基础上只改 `/init` 的 case 加 `root=/dev/vda2|vda3`（diff 仅 1 行），作增强 initrd 放 ESP、由 BLS `initrd=` 指向；bundle 原 initramfs.cpio 不变。GPT virtio 盘 `vda1=slot A(v1) / vda2=slot B(v2 升级写入)` 两份独立 rootfs（各 400MiB ext4，用 prepare-vm.sh 打包），ESP 独立 FAT 镜像（IDE sda）+ sd-boot + 双 BLS 条目。场景1：升级写 inactive slot B（改 `/etc/aos-release` 版本 v2）→ 启动 `root=/dev/vda2` + `aos.slot=b` + `L3_GUEST_VERIFY_OK`；场景2：slot B 候选写坏（坏 initrd）→ 计数 `aos-b+3→+1-2→+0-3` → 回落 good slot A `root=/dev/vda1` + `aos.slot=a`。证据 `build/p8-formal/evidence/2026-12-20/s6-ab/`（15 项 SHA256SUMS 全自校 OK）。排错：GPT 分区起点被 sgdisk 按 1MiB 对齐调整（手写 dd seek 错位）→ 改读 `--info` 实际起点 dd；分区 200M 装不下 400M ext4 → 分区扩到 819200 sectors；manifest 生成把 `SHA256SUMS.new` 自身算进去 → 临时清单写 rootfs 目录外；3 轮 QEMU 每轮等满 180s 超时 → 缩到 2 轮 + 45s（marker 前 30s 已输出）。**边界**：非真机；失败注入为坏 initrd 路径、非真实 rootfs 物理写入损坏；两 slot 共用同一内核（ESP 单一 bzImage.efi）、非每 slot 独立内核版本；bless 成功去后缀见 `s6-bless` 证据。至此 S6（ESP+sd-boot+BLS+boot counting 完整状态机+GPT 双 slot+升级写 inactive+回落）全线在 QEMU 通过。
- **P6 · Wi-Fi 关联门通过（QEMU guest 内真实 WPA2-PSK）**：用户"真机跳过、虚拟机弄好再调试"后全速推进，把此前因"需真机窗口"暂缓的 Wi-Fi 门改用 QEMU `mac80211_hwsim` 完全模拟。新增 `build/p8-formal/p6-wifi-build-tools.sh` + `p6-wifi-assoc-probe.sh`，得 `WIFI_ASSOC_OK`。**不动 bzImage/内核基线**：① 增量编严格链 `mac80211_hwsim.ko`（内核源码树 `CONFIG_MAC80211_HWSIM=m` + `make syncconfig` + `make M=drivers/net/wireless/virtual`，cross2 GCC 15.2.0，编完还原 .config/auto.conf/autoconf.h 为 HWSIM not set）；② 重编 wpa_supplicant 2.12.2 加 `CONFIG_AP=y`（复用 P6 严格链 libnl 3.2.25 + m4/bison/flex + cross2，显式 `CC=aos-gcc` wrapper 注入 `-DNLA_S8=NLA_U8`），未引入 hostapd 新源码（复用 wpa tarball 自带 `src/ap`）。两件 `.comment`=GCC 15.2.0、无宿主库。guest 内 `modprobe mac80211_hwsim radios=2` → wlan0/wlan1，同机起 AP(wlan0, ssid=aos-p8-wifi, WPA-PSK/RSN/CCMP)+STA(wlan1)，`wpa_cli status` 实证 `wpa_state=COMPLETED` + ssid 正确。证据 `build/p8-formal/evidence/2026-12-20/p6-wifi-assoc/`（13 项 SHA256SUMS 全自校 OK）。排错链（一手诊断）：kbuild 增量须 `syncconfig` 非 `olddefconfig`（后者"配置无变化"不重写 header）；wpa Makefile 默认 `CC=gcc` 绕过宏 → 显式传 CC 才编过；guest PATH 不含 sbin → 工具全改绝对路径。**边界**：非真机（hwsim 虚拟 radio）；AP+STA 同 guest；数据面 ping 100% loss（同机 hwsim ARP/单播帧不经 802.11 空口可靠桥接、busybox ip neigh 静态项亦无效，属虚拟 radio 同机固有限制非严格链组件问题——核心判据是四次握手 COMPLETED，IP 数据通路由 virtio-net 网络闭环门覆盖）；未验 EAP/SAE 企业认证、DHCP 自动分配、真机 AX211 固件（D4 决策未决）。
- **B 线 · 网络闭环门实跑通过（QEMU virtio-net）**：`build/minimal-vm/network-recovery-test.py` 此前只有代码、从未在构建机实跑（无任何 `NETWORK_RECOVERY_PASS` 记录）。本轮首次实跑，`NETWORK_RECOVERY_PASS: 3 round(s), direct-kernel`，RC=0。每轮完整闭环：初始 DHCP（`10.0.2.15`/router `10.0.2.2`）+ DNS（`10.0.2.3`）+ ping 网关通（`64 bytes from`，`AOS_PING_RC=0`）→ QMP `set_link aosnet off` 断链 → ping 失败（`AOS_PING_RC=1`）→ `set_link on` → 重新 DHCP + ping 恢复。控制面 QMP JSON transcript + 串口独立 `AOS_PING_RC` 标记（随机 nonce 分段防回显假绿）双重取证。bundle `~/aos-minimal-bundle-bpf` sha256 实跑全绿。证据 `build/minimal-vm/evidence/2026-12-19/`（RESULTS.md + 3×serial + 3×qmp + 运行输出 + bundle sha256，全自校 OK）。**边界**：`direct-kernel` 绕过 UEFI；QEMU user-mode NAT 非真机网卡；真机 Wi-Fi（AX211/AX201）/iwlwifi 固件 blob/`wpa_supplicant` WPA 关联/`build-network-userland.sh`（从未实编）/systemd-networkd 均未验；ping 网关通 ≠ 外网/DNS 解析实测；agent 融合网络按用户要求晚点再议。

- **设计参考 · 长篇写作智能体三层设计对照（只借鉴，不引入依赖）**：学习抖音「小九学AI」50 万字小说智能体视频 + 腾讯云 2026-12-18 技术拆解，产出 `deliverables/research/longform-writing-agent-reference-2026-12-19.md`。核心命题「模型决定单章写多好，流程与记忆决定第 80 章还认不认得第 5 章的人」与 AOS G-L3-2 强门同构。逐条对照 AOS 现有机制（模型可换/状态不换、知识直达、规则切片、账本不压锚点、失败不静默换模型），标出 C1（identity 未进 LLM 兜底 context，gap）、C2（context 装配完整性断言）、C3（失败重试账本对齐，待模型上线）。**C2 已补**：`controller.rs` 测试模块新增 `context_assembly_includes_all_loaded_blocks`（mind 4 字段 + 2 skill + 2 experience 全块断言，对应案例坑 6「卡在磁盘却没装进提示词」），本机 `cargo test --release -p aos-agent-chat` 45/45 过。**构建机快照纪律实证**：测试改动同步到构建机重编后 agent-chat SHA 从 `5acb904a…` 变 `f42df304…`（rustc 把源文件内容纳入 BuildID，连 `#[cfg(test)]` 块也计入），已还原运行时源码、恢复证据 SHA，L3/全链证据链保持有效。不改运行时代码、不新增镜像内门。

**边界（2026-12-20 更新）**：PoC 不是严格链交付物；D3 BaseTools/OVMF 严格链构建门已通过且 OVMF 已按 A1 并入 sysroot3，UEFI 冷启门（G3）已在 QEMU 通过但非真机；14 submodule 仅核 OpenSSL 一项，iasl/NASM 固件链/ESP32 未验证；systemd-boot/A-B 已在 S6 QEMU 门通过（含真实 rootfs 损坏与独立内核），但非真机；BTF/CO-RE、systemd bpf-framework、单元级 BPF 沙箱按 A6 默认不做；L3 四门已有镜像内 QEMU 证据，A2 只证明换 HTTP 后端而非换本地权重；P6 Wi-Fi 已有 WPA2-PSK 关联门与 SAE 诚实能力门，但 SAE 握手 COMPLETED/DHCP 租约/真机 AX211 未达成；网络闭环仅 QEMU virtio-net 门通过；ESP32 runtime 仍 UNVERIFIED。`CI 绿 ≠ QEMU 绿 ≠ 严格链绿 ≠ 真机绿`。

---

## [2.1.0] — 2026-12-17

**主题**：P8 严格自举链开局 —— 内核 BPF 能力配方 + D1/D3 双链可行性摸底 + 可复现的源码摄入到 spike 验证链。

**发布信息**

| 项 | 值 |
|---|---|
| 仓库 | https://github.com/taobaoww2010-alt/aos |
| 分支 | `p8/strict-chain-bootstrap`（从 `main` @ `10ccdaa` 切出，独立于此前开发） |
| 发布 commit | `39b12c7` |
| 版本 tag | `v2.1.0`（annotated，指向 `39b12c7`） |
| PR（未创建，按需） | https://github.com/taobaoww2010-alt/aos/pull/new/p8/strict-chain-bootstrap |

### 新增

- **内核 BPF 配置配方**（仅配方源头，未改冻结产物）
  - `build/packages/linux/config.min` 新增 `CONFIG_BPF_SYSCALL=y`、`CONFIG_CGROUP_BPF=y`、
    `CONFIG_BPF_JIT=n`、`CONFIG_BPF_UNPRIV_DEFAULT_OFF=y`，附 Linux v6.18 Kconfig 一手依据。
  - `build/packages/linux/verify-config.sh` 增加对应 4 条静态断言。
  - **边界**：`aos-kernel-bundle-strict/` 冻结产物零改动；未重编内核，运行时 BPF 未验证。

- **P8 可行性研究（一手查证，均标注置信度与未验项）**
  - `deliverables/research/p8-bpf-capability-decision.md`：否掉「`CGROUP_DEVICE=y`=设备沙箱」「开 BPF_SYSCALL=单元沙箱可用」「改 config.min=内核已支持」三种错误口径。
  - `deliverables/research/p8-d1-bootstrap-preflight-2026-12-17.md`：clang/LLVM 自举链，无硬阻断，新增 8–9 棵源码树、估计 12–25 人天，`bpftool` 硬依赖 OpenSSL。
  - `deliverables/research/p8-d3-edk2-bootstrap-preflight-2026-12-17.md`：EDK2/OVMF 全链自举，无许可证硬阻断，估计 12–18 人天，OVMF X64 强制编入 OpenSSL 3.5.7。
  - `deliverables/research/p8-s1-pin-sources-2026-12-17.md`：首轮 7 类源码真实 SHA256 与一手出处。
  - `deliverables/research/p8-s1-pin-llvm-cmake-2026-12-17.md`：LLVM/CMake 补钉；LLVM 23.1.8 官方无 SHA-256 清单，pin 取自 GitHub attestation subject digest。
  - `deliverables/gstack/feature-dev-p8-kickoff-2026-12-17.md`：团队协作收口报告。

- **P8 spike 工具链**（`build/p8-spike/`，本机 macOS 验证 fail-closed，实际执行待构建机）
  - `fetch-sources.sh`：从 `PINS-TO-APPLY.md` 解析 pin+URL，下载 10 个 tarball 并逐字节 SHA256 校验，断点续传，缺精确 URL 即拒绝「同构猜测」。
  - `apply-pins.sh`：幂等落库，冲突 fail-closed，两阶段不半改 lock。
  - `preflight.sh`：预检门，双向验证（缺件→NO；9 类齐全→YES）。
  - `clang-poc.sh`（spike-A）：严格链 GCC 引导 CMake + 编出带 BPF 后端的 clang 可行性验证。
  - `build-tools.sh`（spike-B）：交叉自编最小 CPython + NASM + iasl 可行性验证。
  - `PINS-TO-APPLY.md` / `README.md`：pin 备料单一真相源与完整流程说明。
  - 完整构建机顺序：`fetch-sources.sh` → `apply-pins.sh` → LLVM 验签 → `preflight.sh` → 两个 spike。

### 变更

- `VERSION`：`2.0` → `2.1.0`。

### 未验证 / 明确边界（不得当作 PASS）

- 内核 bundle 冻结产物未改、未重编；运行时 BPF、systemd bpf-framework 未验证。
- 两个 spike 仅在本机验证 fail-closed；真实编译需在 Linux 构建机（需 `REMOTE=user@host`）。
- 本机未改 `build/strict-base/pins/sources.lock`；落库动作留构建机。
- UEFI 冷启、A/B 回滚、真机、ESP32 runtime 全部未验证。
- LLVM 摄入时需在构建机补做 attestation/GPG 验签。
