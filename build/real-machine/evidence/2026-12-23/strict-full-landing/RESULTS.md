# 严格链真机完整落地（2026-12-23）

## 结论：真机严格链从「能启动/能联网/能 SSH」推进到「产品级 Agent 运行时 + 持久账本 + TUI 交互 + 开机自动联网」全链闭环

用户授权「用这台机器进行完整落地，不用再手动重启」。本次全程通过真机严格链 root SSH（`root@192.0.2.102`，密码（见安全交接渠道））自主完成，含两次自主重启（一次性 `BootNext=0002`，不改 BootOrder/Windows/分区表），无需用户动手。

## 一、闭环的四个核心命题

### 1. 产品级持久账本真机部署 + 跨真机重启持久（此前仅 QEMU 级）
- 把扩展版 `aos-tools`（`5ec3a916…`，GCC 15.2.0 严格链，含 `willget`/`willpatch`）替换进真机 `/usr/bin/aos-tools`，并入注入配方、清单（22 项）、QEMU 门禁与写盘门禁。
- 真机实测：`willpatch` 写 `theme.package=Tokyo Night`（gen1）→ `willget` 读回 → `LEDGER_VERIFY_PASS entries=1`，落盘 `/var/lib/aos/will.jsonl` + `state.toml`（p7 rootfs 持久目录，非 tmpfs）。
- 自主重启一次后：`willget` 仍读回 `gen1/Tokyo Night`、`LEDGER_VERIFY_PASS entries=1`、will.jsonl 哈希不变。
- 再写 gen2 `Nord` 并第二次自主重启：`willget` 读回 `gen2/Nord`、`LEDGER_VERIFY_PASS entries=2`（2 条账本行）。**账本跨真机重启持久坐实，多代累积正确。**

### 2. TUI 输入链路真机端到端（此前仅本地 IPC 快验 + QEMU banner/prompt）
- 真机管道模式跑 `aos-tui`：`报个到` → IPC `AgentPrompt` → `AgentReply` → `ascii_reply` 显示 `:: I am atlas (AOS . agent): engine not running...`；`:model` 返回 `aos-local/Bonsai-2-27B [ready]`。
- 进程链：`aos-core`(state-dir `/var/lib/aos`) + `aos-comp-headless --backend headless` + `aos-agent-chat` + `aos-tui` 全在跑；身份/知识/账本走 IPC，与显示后端解耦。
- 边界：`AOS_OPENCODE_URL=http://127.0.0.1:1` 为离线 mock（仓库无本地权重/推理引擎），Agent 回执为离线文案，非真实 LLM 推理；此为本轮既定边界（A2 换后端门已在宿主机级验过）。

### 3. 开机自动联网一次成型 + 探针假阴性修复
- 首次自主重启时开机自动探针报 `NET_PROBE_FAIL`：网关/223.5.5.5/DNS/域名首包全通，但 `ping www.baidu.com` 第二包 `Network is unreachable`。根因：严格链 IPv6 默认路由来自 RA（`expires 0sec` 不稳定），而 DNS 返回 AAAA 记录，双栈 ping 偶发打到 IPv6 报 unreachable。
- 修复：探针域名 ping 强制 `-4`（`ping -4 -c 2 -W 2 www.baidu.com`，BusyBox 1.36.1 支持），与严格链已验证的 IPv4 数据面口径一致；`ping -4` 真机 2/2 通 0% 丢包。
- 第二次自主重启后，开机自动探针无人工干预稳定输出 `NET_PROBE_OK`（网关 `192.0.2.1`、外网 `223.5.5.5`、DNS `192.0.2.1`、`getent` + `ping -4 www.baidu.com` 全通 0% 丢包），锁正常释放（NO_LOCK）。

### 4. 配方 / 产物 / 运行时一致性
- 真机 p7 上 `aos-tools`（`5ec3a916…`）、`aos-net-probe.sh`（`95976acb…`）、`/etc/nsswitch.conf`（`5a7db240…` hosts: files dns）与构建机产物逐字节一致；清单 22/22 校验失败 0。
- 写盘脚本 `TAR_SHA=3239510b…`（清单 22 项）供后续从旧栈刷盘使用，新 tar 主 QEMU 全链 `RC=0` 全绿。

## 二、本轮资产
- 配方：`build/real-machine/inject-tui-network.sh`（并入扩展版 aos-tools、探针 `ping -4`、nsswitch dns、PID 自恢复锁；清单 22 项）。
- 门禁：`verify-tui-network-qemu.sh`、`flash-tui-rootfs-to-realmachine.sh` 均加 aos-tools 扩展版与 `ping -4` 断言。
- 证据：`REALMACHINE-LIVE.raw`（真机运行时全量）、`MANIFEST-CHECK.raw`（22/22）、`QEMU-VERIFY.raw`、`TAR.SHA256`。

## 三、诚实边界（仍未闭环）
- **真实 LLM 推理后端未接**：`AOS_OPENCODE_URL=http://127.0.0.1:1`，chat 为离线 mock；仓库无本地权重/推理引擎，真机对话为离线回执，非真实推理。
- **tty1 物理键盘输入未真人按键拍屏**：本轮用管道模式坐实同一份 `aos-tui` 二进制的 IPC 输入→AgentReply 全链路，tty1 绑定与 banner/prompt 已此前拍屏确认；未做真人物理按键的第二次拍屏。
- **图形桌面（Wayland/aos-comp GUI）未部署到真机**：本轮优先级为「网络 > 文本界面 > 图形桌面」，GUI 非验收前置。
- **G1–G8 完整字面 PASS** 仍以 QEMU fullchain-coldboot stdout 为准；真机严格链是「开机即 Agent + 持久账本 + 联网 + SSH + TUI」的完整落地，而非字面 G1–G8 全项。
