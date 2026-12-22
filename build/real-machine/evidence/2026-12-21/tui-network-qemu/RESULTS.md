# 严格链 rootfs：联网配置 + txt 交互界面（QEMU 门）— 2026-12-22

## 结论（先读）

用户诉求"真机联网 + txt 界面"，选择的方向是"严格链补联网和 TUI"。构建机 + QEMU 完成联网配置 + TUI，D4 固件授权后写盘到真机。用户重启拍屏确认 TUI 起来了，但发现两处显示瑕疵（中文方块 + 日志刷屏）——本轮修复并在 QEMU 验证通过，随后已写回真机（见 `2026-12-22/tui-display-flash/`）。

## 显示修复（2026-12-22，基于真机拍屏反馈）

真机照片确认 TUI 启动成功（banner + `aos>` 提示符 + L3 跑完，无 panic），但：
- **中文/边框字符变方块**：查证确认 fbcon 用固定 PSF 点阵字体（PSF2 最多 256 字形），无 CJK 字形，UTF-8 解码正确但字形缺失 → 显示方块。**fbcon 无法显示中文是硬限制**。
- **日志刷屏**：L3 guest 的 `tee /dev/console` + agent-chat 的 `RUST_LOG` 日志刷到 console，与 TUI 抢同一个 tty（L3 跑 30s+ 比 TUI 慢），把交互界面淹没。

修复（QEMU 全绿验证）：
1. `aos-tui` UI 文案全 ASCII（banner/help/状态/提示符），启动发 ANSI `\x1b[2J\x1b[H` 清屏冲掉开机日志；新增 `ascii_reply()` 把 Agent 回执里的常见中文短语转写为 ASCII、其余非 ASCII 折叠为 `.`（仅显示层，账本/知识层数据不变）。
2. `aos-agent-runtime.service`：comp-headless/chat 输出从 `/dev/console` 改到 `/var/log/aos/{comp,chat}.log`，加 `RUST_LOG=warn`。
3. L3 guest 用 drop-in（`aos-l3-guest.service.d/override.conf`）把 `tee /dev/console` 改为只写 `/run/aos-l3/result.txt`。
4. 新 TUI SHA `1abaa60a…`（旧 `191a3e84…`）；QEMU 串口验证 ASCII banner + 提示符可见、agent WARN 刷屏 0 条、L3 输出不刷屏、日志分流配置就位。

**已办（2026-12-22）**：用户重启回旧栈后，修复版已写回真机并完成独立读回（TUI SHA `1abaa60a…`、清单 16/16、日志分流/TtyPath/drop-in 正确、BootNext=0002）。证据 `build/real-machine/evidence/2026-12-22/tui-display-flash/`。**仍待**：用户重启拍屏确认 ASCII 无方块/无日志刷屏，以及 Wi-Fi 关联/DHCP 数据面。

| 项 | 状态 | 一句话 |
|---|---|---|
| txt 交互界面（aos-tui） | ✅ 构建 + QEMU 全绿 | 静态 Rust 件，绑 tty1（真机）/ ttyS0（QEMU），读键盘 → IPC AgentPrompt → AgentReply 打印 |
| 联网配置（wpa/networkd/regdb） | ✅ 注入 + QEMU 清单自校 | SSID 803 + wlan DHCP + regulatory.db(带签名)，Wi-Fi 软件栈本就是严格链 GCC 15.2.0 |
| 真机 rootfs 写盘（TUI 版） | ✅ 已落盘（引导待重启验证） | 用户授权"接受固件例外 + 现在写盘"；`/boot/aos-strict-rootfs/` 换成 TUI 版（含 aos-tui + 固件），旧版备份 `.pre-tui`；清单 14/14 自校；BootNext=0002，BootOrder/Windows/GRUB/分区表未动 |
| AX211 固件（D4 例外） | ✅ 用户授权纳入 | 4 件明文 ucode/pnvm（SO/TY 89 + pnvm）从真机 linux-firmware 解压注入；内核未开 `CONFIG_FW_LOADER_COMPRESS`，故解压为明文；标注 `AOS_D4_FIRMWARE_EXCEPTION.txt` 诚实记录非自编译件 |
| Wi-Fi 数据面（真机 AX211 关联+DHCP） | 🟡 待重启验证 | 固件+配置已就位，但真机严格链尚未重启；关联/DHCP 数据面需重启后现场确认 |
| 真机屏幕 txt 界面（tty1） | 🟡 待重启验证 | BootNext=0002 已设，需用户重启后拍屏确认 `aos>` 交互界面 |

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
- **D4 固件例外已授权**：用户明确选"接受固件例外"，把 Intel 闭源 ucode 作为硬件初始化微码例外纳入（像 Fedora 那样），已在 rootfs 放 `AOS_D4_FIRMWARE_EXCEPTION.txt` 诚实标注非严格链自编译件。这是对第 1 铁律的有限例外，需在项目文档长期记录。
- **真机写盘已完成但未重启**：rootfs 已换、BootNext=0002 已设，但重启后 tty1 交互界面与 Wi-Fi 关联**尚未现场确认**，不得写成 PASS。

## 真机写盘（2026-12-22，用户授权）

`flash-tui-rootfs-to-realmachine.sh`（门卫 `AOS_REALMACHINE_FLASH_CONFIRM=YES`）在真机执行全绿：
- 前置：tar SHA `402574ac…` 一致、BootCurrent=0004 旧栈、当前 rootfs 有 sbin/init。
- 备份当前 rootfs → `/boot/aos-strict-rootfs.pre-tui`（一键回退）。
- 解包 TUI rootfs 到 staging，清单 14/14 SHA 自校通过（含 aos-tui + 4 件固件）。
- 原子切换：`/boot/aos-strict-rootfs/` → TUI 版；`aos-tui` SHA `191a3e84…`、固件 `fb3025e8…` 与构建机一致。
- ESP 内核 `22a7f35e`（fbcon）、initrd-v3 `5223bef1`、BLS **未动**；BootNext=0002 一次性；
  BootOrder=`0004,0001,0003,2001,2002,2003,0000`、Windows Boot0003、GRUB 0004、分区表**未动**。
- 状态存证 `REALMACHINE-FLASH-STATE.txt`。**未自动重启**——重启时机与拍屏验证留给用户。

回退：重启回旧栈后 `sudo rm -rf /boot/aos-strict-rootfs && sudo mv /boot/aos-strict-rootfs.pre-tui /boot/aos-strict-rootfs`；
BootNext 一次性自动回落 0004。

## 复现

```sh
# 构建机
cd /home/ubuntu/aos-p8
bash build/real-machine/build-tui.sh
sudo -n cp -a /tmp/aos-realmachine-l3-rootfs /tmp/aos-realmachine-l3-rootfs-tui
ROOTFS=/tmp/aos-realmachine-l3-rootfs-tui TUI=/tmp/aos-tui-build/aos-tui \
  REGDB=/tmp/aos-tui-regdb/regulatory.db bash build/real-machine/inject-tui-network.sh
bash build/real-machine/verify-tui-network-qemu.sh

# 真机写盘（高风险授权门，需现场确认，不自动重启）
# 构建机打包：sudo -n tar -cf aos-rootfs-tui.tar -C /tmp/aos-realmachine-l3-rootfs-tui .
# 传到真机 /var/home/aos/aos-incoming/strict-tui/，核对 SHA 后：
AOS_REALMACHINE_FLASH_CONFIRM=YES bash build/real-machine/flash-tui-rootfs-to-realmachine.sh
```

## 关键 SHA
- aos-tui（静态，显示修复版 ASCII）：`1abaa60a05618532deed51e02e347ba7ccd8a8a43cf115f625624f1a0f1dc527`（旧版 `191a3e84…`）
- 首版 aos-tui：`191a3e84…`（真机已写盘过，2026-12-22 已被显示修复版替换并备份到 `.pre-tui-display`）
- regulatory.db：`7e236caecd939c8ec98be4870bf30422f28ffef2565a38aaaa2d9ddabd0c2641`
- AX211 固件（明文，D4 例外）：SO 89 `fb3025e8…` / TY 89 `ecea9a00…` / SO pnvm `1597d11a…` / TY pnvm `9ec7f361…`
- rootfs tar（首版写盘件）：`402574ac0c2f19f781f9cefe0f637af97dc67e672b13531457a8d3a6e0a17902`
- rootfs tar（显示修复版，2026-12-22 写盘件）：`4e204e1bfd9bc932314bec1198080dee5861d41b2ca57bd0a9ba1e46b25e301e`
- initrd-v2（QEMU bind-mount 修复）：`22784b9044dfaa1380465dc112be051db1c63faddbc8f7b5fc04b4cc64a40359`
