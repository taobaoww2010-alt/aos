# 严格链 rootfs：联网配置 + txt 交互界面（QEMU 门）— 2026-12-22

## 结论（先读）

用户诉求"真机联网 + txt 界面"，选择的方向是"严格链补联网和 TUI"。本轮在**构建机 + QEMU 零真机风险**完成两件事；真机写盘与闭源固件属授权门，未做。

| 项 | 状态 | 一句话 |
|---|---|---|
| txt 交互界面（aos-tui） | ✅ 构建 + QEMU 全绿 | 静态 Rust 件，绑 tty1（真机）/ ttyS0（QEMU），读键盘 → IPC AgentPrompt → AgentReply 打印 |
| 联网配置（wpa/networkd/regdb） | ✅ 注入 + QEMU 清单自校 | SSID 803 + wlan DHCP + regulatory.db(带签名)，Wi-Fi 软件栈本就是严格链 GCC 15.2.0 |
| Wi-Fi 数据面（真机 AX211 关联+DHCP） | 🔴 未做：缺固件 blob（D4 决策门） | AX211 无开源固件，需 Intel 闭源 `iwlwifi-ty-a0-gf-a0-*.ucode`，与"完全开源可控"地基冲突 |
| 真机写盘 + 重启 | 🔴 未做：高风险授权门 | 未碰真机任何分区 / NVRAM / rootfs |

## 做了什么

### 1. aos-tui：纯文本交互前端（新增 crate）
- 复用 aos-ipc（NDJSON over Unix socket），无新依赖、无图形库、无 Python。
- 读键盘一行 → `AgentPrompt` → 收 `AgentReply` → 打印；支持 `:help` / `:model` / `:quit`。
- 严格链静态编译：复用 aos-l3-probe 的 `shim/rustc`（crt-static），产物 `static-pie`、
  `ldd=statically linked`、无 slint/smithay/X11 符号。SHA `191a3e84…`。
- 本地 IPC 快验（headless 网关 + mock chat + 管道输入）：banner + 提示符 + 离线回执
  （"我是 atlas，AOS 系统 agent"）+ `:model` 身份全过。详见 `BUILD-EVIDENCE.raw`。

### 2. 注入 strict rootfs 副本（`/tmp/aos-realmachine-l3-rootfs-tui`）
- 3 个静态件：aos-tui + aos-comp-headless + aos-agent-chat。
- systemd unit：`aos-agent-runtime.service`（常驻 headless 网关 + chat）、
  `aos-tui@.service`（按 %I 绑 tty，真机 tty1）、`wpa_supplicant@.service`。
- 交互界面逻辑：开机 autologin 后直接进 aos-tui，framebuffer console 可见（延续 fbcon 修复）。
- Wi-Fi 配置：`wpa_supplicant.conf`（SSID 803，PSK 从真机旧栈读取）、
  `25-wlan.network`（DHCP + DNS 192.0.2.1）、`regulatory.db` + `.p7s` 签名
  （cfg80211 配了 `CONFIG_CFG80211_REQUIRE_SIGNED_REGDB=y`，必须带签名）。
- 注入清单 10 项 SHA 自校全 OK，见 `INJECTION-MANIFEST.txt`。

### 3. QEMU 冷启验证（复刻真机精确形态）
- NVMe `nvme0n1p7` 子目录 `/aos-strict-rootfs/` + sd-boot + fbcon 内核 + 补丁版 initrd-v2
  （SHA `22784b90`，bind-mount 修复，否则子目录 switch_root EINVAL）。
- 串口铁证（639 行 `serial.log`）：
  - `Linux version 6.18.67` 内核启动；
  - `EXT4-fs (nvme0n1p7): mounted` + 无 `switch_root: error`；
  - `Started AOS Agent runtime` + `Started AOS txt UI`；
  - TUI banner：`AOS · 开机即 Agent` / `知识属于 OS，模型可换，状态不换`；
  - `模型身份：aos-local/Bonsai-2-27B [ready]`、`输入 :help 查看命令`、`aos>` 提示符。

## 诚实边界（不得写成 PASS）

- **QEMU 级，非真机**：交互界面在 QEMU 串口可见；真机 framebuffer（tty1）需写盘 + 重启后拍屏确认。
- **输入链路分两段验证**：键盘→AgentPrompt→AgentReply 由 build-tui.sh 本地 IPC 快验覆盖（管道输入）；
  QEMU 只断言 TUI banner/提示符可见（无头 QEMU 的 `-serial file:` 无法注入键盘）。两段合起来证明链路，但未在同一真机会话里端到端打字。
- **Wi-Fi 数据面未验**：strict rootfs 缺 AX211 固件 blob，QEMU 无 hwsim 关联步骤。旧栈 Wi-Fi（SSID 803、
  psk、DHCP 192.0.2.113、ping 0% 丢包）是真机旧栈数据面，不能冒充严格链门。
- **regdb 有一处非致命告警**：QEMU 早期 `cfg80211: failed to load regulatory.db`（initrd 阶段固件路径未就绪），
  systemd 起来后 rootfs 内 `/usr/lib/firmware/regulatory.db` 已就位；真机关联时需复核该告警是否消失。
- **模型后端是离线 mock**：`AOS_OPENCODE_URL=http://127.0.0.1:1`，AgentReply 是离线身份回执（atlas），
  非真实推理。这与 L3 门既有边界一致（无本地权重/推理引擎）。
- **D4 固件决策未拍板**：AX211 无开源固件；把闭源 blob 纳入严格链交付物会违背项目第 1 铁律（完全开源可控），需用户明确取舍。

## 复现

```sh
# 构建机
cd /home/ubuntu/aos-p8
bash build/real-machine/build-tui.sh
sudo -n cp -a /tmp/aos-realmachine-l3-rootfs /tmp/aos-realmachine-l3-rootfs-tui
ROOTFS=/tmp/aos-realmachine-l3-rootfs-tui TUI=/tmp/aos-tui-build/aos-tui \
  REGDB=/tmp/aos-tui-regdb/regulatory.db bash build/real-machine/inject-tui-network.sh
bash build/real-machine/verify-tui-network-qemu.sh
```

## 关键 SHA
- aos-tui（静态）：`191a3e84afa35873a9274f95c210d1fd62dee392d748584231b862a7e22ec67e`
- regulatory.db：`7e236caecd939c8ec98be4870bf30422f28ffef2565a38aaaa2d9ddabd0c2641`
- initrd-v2（bind-mount 修复）：`22784b9044dfaa1380465dc112be051db1c63faddbc8f7b5fc04b4cc64a40359`
