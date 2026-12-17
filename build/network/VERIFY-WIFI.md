# AOS 真机 Wi-Fi 验收清单（Huawei MateBook E 2023 / DRR-WXX · AX211 8086:51F0）

> ## ⚠️ 状态声明（先读这一段）
>
> **本轮（2026-12-11）尚未执行、未通过任何真机测试。**
>
> 本清单交付的是**待执行的判据**，不是验收结果。文中所有 "PASS 判据" 均表示"真机上期望看到什么"，
> **不代表已经看到**。在任何一项被真机实际运行并留存原始输出之前，一律记为 **UNVERIFIED（未验证）**，
> 严禁在汇报、README、看板中写成 PASS。脚本 `verify-wifi.sh` 的输出是唯一可信证据。

## 1. 前提与边界

| 项 | 内容 |
|---|---|
| 目标机 | 192.168.31.102，Windows 11 + AOS 双系统，AOS 在 GPT 分区 6/7；当前启动 Windows；SSH 用户 `aos` |
| Wi-Fi 芯片 | Intel AX211 160MHz，PCI ID `8086:51F0`（VEN_8086&DEV_51F0，SUBSYS_00948086）—— Windows 侧实测，可直接采信 |
| Windows 侧参考基线 | SSID=`803`，链路 144.4 Mbps，IP `192.168.31.102/24`，Connectivity=Internet，MAC `4C-49-6C-61-01-BB`；驱动 22.190.0.4（仅 Windows 参考，AOS 用内核 iwlwifi） |
| AOS 内核 | 6.18.67（满足 AX211 官方 5.14+ 要求）—— 但**装机内核是 12/8 编的，很可能未开 iwlwifi、无固件、无 wpa_supplicant** |
| 本轮禁止操作 | ❌ 不重启目标机 ❌ 不改启动项 ❌ 不往目标机写任何文件 ❌ 不改目标机网络配置 ❌ 不启停服务 |
| 判据口径 | "PASS" 只能在真机跑出命令输出后填写；未跑 = UNVERIFIED；失败项记 FAIL 并附修复动作 |
| 一键诊断 | 在 AOS root shell 运行 `sh verify-wifi.sh`。脚本只读：`set -u`、无 `set -e`、无临时文件、不改配置/不加载模块/不启停服务/不重启。退出码 0=无 FAIL，1=有 FAIL。 |
| 投送边界 | 把脚本送进 AOS 本身属于"写目标机"，本轮不做；采用何种方式投送（只读介质、串口粘贴等）由主理人决定并授权。 |

**组织方式**：四层主体 —— ① 内核配置/驱动 → ② 固件 → ③ wpa_cli 关联 → ④ networkd/DHCP；
连通性（ping / DNS）作为第 ④ 层的终验子项，不单列第五层。脚本共 **18 个检查点** 与下表 18 项一一对应。

---

## 层 ① 内核配置 / 驱动

### 1.1 内核版本满足 AX211 最低要求

- **检查命令**：`uname -r`
- **PASS 判据**：主版本号 > 5，或等于 5 且次版本号 ≥ 14（AX211 官方最低 5.14+；AOS 应为 `6.18.67`）
- **失败时下一步**：在编译机按 `build/packages/linux/config.min` 重编 linux 6.18.67，再把新 vmlinuz/System.map 与 `/lib/modules/6.18.67` 刷入 AOS 内核分区；刷写方案须主理人确认，本轮不做。

### 1.2 内核配置可自证

- **检查命令**：`zcat /proc/config.gz | head` 或 `ls /boot/config-$(uname -r)`
- **PASS 判据**：`/proc/config.gz` 可读（需 `CONFIG_IKCONFIG_PROC=y`）或 `/boot/config-<uname -r>` 存在
- **失败时下一步**：重编内核时打开 `CONFIG_IKCONFIG=y` + `CONFIG_IKCONFIG_PROC=y`；否则 1.3–1.7 无法自动核验，只能拆机看 `.config`。

### 1.3–1.7 五个硬约束内核选项

| 编号 | 检查命令 | PASS 判据 | 失败时下一步 |
|---|---|---|---|
| 1.3 CFG80211 | `zcat /proc/config.gz \| grep '^CONFIG_CFG80211='` | `=y` | `config.min` 置 `CONFIG_CFG80211=y`，重编内核 |
| 1.4 MAC80211 | `zcat /proc/config.gz \| grep '^CONFIG_MAC80211='` | `=y` 或 `=m` | `config.min` 置 `CONFIG_MAC80211=m`，重编内核 |
| 1.5 IWLWIFI | `zcat /proc/config.gz \| grep '^CONFIG_IWLWIFI='` | `=y` 或 `=m`（基线为 `m`） | `config.min` 置 `CONFIG_IWLWIFI=m`，重编内核 + 装 `/lib/modules` |
| 1.6 IWLMVM | `zcat /proc/config.gz \| grep '^CONFIG_IWLMVM='` | `=y` 或 `=m`（基线为 `m`） | `config.min` 置 `CONFIG_IWLMVM=m`；v6.18 Kconfig 明确无 MVM/DVM/MLD 时 iwlwifi 不可用 |
| 1.7 FW_LOADER | `zcat /proc/config.gz \| grep '^CONFIG_FW_LOADER='` | `=y` | `config.min` 置 `CONFIG_FW_LOADER=y`，重编内核 |

> 上述基线已写在 `build/packages/linux/config.min`，并有 `build/packages/linux/verify-config.sh` 可在**编译机**对 `.config` 做静态断言；
> 真机侧仍需按本清单重新核验，因为**装机内核未必是这份配置编出来的**。

### 1.8 iwlwifi 模块已加载

- **检查命令**：`lsmod | grep iwlwifi`（或 `grep -i '^iwlwifi' /proc/modules`）
- **PASS 判据**：输出含 `iwlwifi` 行
- **失败时下一步**：确认 1.5/1.6 已编成 `m` 且 `/lib/modules/$(uname -r)` 已安装；获授权后可手工 `modprobe iwlwifi` 再复查（本脚本不会自动加载）。若报 `Module iwlwifi not found`，说明内核没编该模块，回到"前置修复路径 A"。

---

## 层 ② 固件

### 2.1 AX211 固件文件存在

- **检查命令**：`ls /lib/firmware/iwlwifi-ty-a0-gf-a0-*.ucode`
- **PASS 判据**：至少列出一个文件（编译机 164 上有 79/81/83/84/86/89 六个版本）
- **失败时下一步**：从编译机 164 取一个版本放入目标机 `/lib/firmware/`；**写入目标机须主理人明确授权**，见"前置修复路径 B"。

### 2.2 dmesg 固件加载成功 / 失败特征

- **检查命令**：`dmesg | grep -i iwlwifi`
- **PASS 判据**：出现 `loaded firmware version` 或 `direct-loading firmware iwlwifi-ty-a0-gf-a0-*.ucode`，且**没有** `no suitable firmware found` / `request_firmware failed` / `firmware ... failed with error`
- **失败时下一步**：若出现 `Direct firmware load for iwlwifi-ty-a0-gf-a0-NN.ucode failed with error -2`，按日志里出现的 `NN` 取对应固件版本（见路径 B）；若 dmesg 完全没有 iwlwifi 行，回到层 ① 查驱动加载；若只有失败串且文件确实存在，核对文件放在 `/lib/firmware/` 根目录且可读。

---

## 层 ③ wpa_cli 关联（文本界面）

### 3.1 wlan 接口存在

- **检查命令**：`ip -o link show | grep -E ': wl'`（或 `ls /sys/class/net/wl*`）
- **PASS 判据**：出现 `wlan0` / `wlp2s0` 等 `wl*` 接口且状态非 `DOWN`（建议 `UP`）
- **失败时下一步**：先过层 ① ②；仍无接口则 `rfkill list` 检查硬/软屏蔽，并确认 `CONFIG_RFKILL=y`。

### 3.2 wpa_cli 已安装

- **检查命令**：`command -v wpa_cli`（顺带 `command -v wpa_supplicant`）
- **PASS 判据**：两条命令都能解析到可执行文件路径（基线装在 `$SYSROOT/bin/`）
- **失败时下一步**：AOS 尚未刷入用户态包，见"前置修复路径 C"。

### 3.3 WPA 关联完成

- **检查命令**：`wpa_cli -i <wlan_if> status`
- **前置**：`/run/wpa_supplicant/<wlan_if>` 控制套接字存在（不存在说明 wpa_supplicant 未运行）
- **PASS 判据**：`wpa_state=COMPLETED`
- **失败时下一步**：按 `wpa_supplicant.conf.example` 交互式关联：
  `wpa_cli -i <wlan_if> scan` → `scan_results` → `add_network` → `set_network 0 ssid '"803"'` → `set_network 0 psk '"<口令>"'` → `enable_network 0` → 再查 `status`。
  若 `wpa_state=INTERFACE_DISABLED` / `INACTIVE` / `SCANNING` 等，按状态对症处理；若控制套接字不存在，需启动 `wpa_supplicant@<wlan_if>` 服务（本轮禁止启停服务，须主理人授权）。

---

## 层 ④ networkd / DHCP 与连通性终验

### 4.1 networkd 状态就绪

- **检查命令**：`networkctl status <wlan_if>`（或 `systemctl status systemd-networkd`）
- **PASS 判据**：`State: routable` 或 `configured`
- **失败时下一步**：确认 `/etc/systemd/network/10-wlan-dhcp.network` 已安装（`[Match] Type=wlan` + `[Network] DHCP=yes`）且 systemd-networkd 在运行；本轮不重启服务。

### 4.2 拿到 IPv4 地址

- **检查命令**：`ip -4 addr show dev <wlan_if>`
- **PASS 判据**：存在 `inet ` 行，拿到 `192.168.31.x/24` 段地址（**不一定是 .102，DHCP 可能分配别的地址**）
- **失败时下一步**：DHCP 未生效 → 回查 4.1 配置与路由器 DHCP 服务；可临时静态地址验证链路（改配置属写操作，须主理人授权）。

### 4.3 默认路由存在

- **检查命令**：`ip route show default`
- **PASS 判据**：有 `default via 192.168.31.1 dev <wlan_if>` 一类条目
- **失败时下一步**：DHCP 未下发网关 → 回查 4.1/4.2；网关 IP 以实际租约输出为准，不硬编码。

### 4.4 连通性（终验）

- **检查命令**：`ping -c 3 <默认网关IP>`（无网关时脚本兜底用 `223.5.5.5`）
- **PASS 判据**：3 包有回复、丢包率 0%
- **失败时下一步**：先看 4.2/4.3 是否有地址与路由；若地址路由正常仍不通，查上游链路/路由器；Windows 侧同一 SSID 已确认 Internet 可用，问题应在 AOS 侧（驱动/固件/关联/DHCP）。

### 4.5 DNS 解析

- **检查命令**：`getent hosts www.baidu.com`（无 getent 时用 `nslookup` / `ping -c 1 www.baidu.com`）
- **PASS 判据**：返回至少一条 IP 记录
- **失败时下一步**：`cat /etc/resolv.conf` 看是否有 nameserver；`DHCP=yes` 应随租约下发 DNS；若无，确认 networkd 配置里未禁用 DNS 下发。

---

## 前置修复路径（三个最可能的前置失败）

> 以下"修复"均指**在编译机 164 上操作**；任何需要写入目标机或重启的动作，
> 都必须先向主理人报告并取得明确授权，本轮一律不执行。

### 路径 A：AOS 内核没开 iwlwifi

真机确认：

```sh
zcat /proc/config.gz | grep -E '^CONFIG_(CFG80211|MAC80211|IWLWIFI|IWLMVM|FW_LOADER)='
grep -i '^iwlwifi' /proc/modules
```

修复（编译机 164）：

```sh
# config.min 已含这些硬约束；确认没有被合并步骤覆盖
grep -E 'CONFIG_(CFG80211|MAC80211|IWLWIFI|IWLMVM|FW_LOADER|IKCONFIG_PROC)=' build/packages/linux/config.min
sh build/packages/linux/gen-config.sh
sh build/packages/linux/build-kernel.sh
sh build/packages/linux/verify-config.sh <生成的.config>   # 必须全绿
```

产出 `vmlinuz-6.18.67` + `/lib/modules/6.18.67` 后才具备刷入条件；刷入 AOS 分区 6/7 的方案另报主理人。

### 路径 B：固件缺失

真机确认：

```sh
ls /lib/firmware/iwlwifi-ty-a0-gf-a0-*.ucode
dmesg | grep -i 'iwlwifi' | grep -iE 'firmware|failed'
```

修复（编译机 164 上确认可用版本，再经主理人授权投送目标机）：

```sh
ls -1 /lib/firmware/iwlwifi-ty-a0-gf-a0-*.ucode    # 164 上有 79/81/83/84/86/89
# 优先取 dmesg 里 requested 的 NN 版本；不确定时取较高的 89 或 86
# 授权后写入目标机 /lib/firmware/（本轮绝不执行）：
#   scp <builder164>:/lib/firmware/iwlwifi-ty-a0-gf-a0-89.ucode <目标机:/lib/firmware/>
```

固件是闭源硬件信任根层，运行时从 `/lib/firmware` 热插拔加载，不内嵌内核（`CONFIG_EXTRA_FIRMWARE=""`）。

### 路径 C：wpa_cli 不存在

真机确认：

```sh
command -v wpa_cli || echo 'MISSING'
ls /etc/systemd/network/10-wlan-dhcp.network
```

修复（编译机 164，对应工程师寇豆码的 Task #1）：

```sh
sh build/network/build-network-userland.sh --dry-run   # 先看步骤与 sha256
sh build/network/build-network-userland.sh             # 产出 wpa_cli / wpa_supplicant / networkd 配置 / unit
```

产出物：`$SYSROOT/bin/wpa_cli`、`$SYSROOT/bin/wpa_supplicant`、
`$SYSROOT/etc/systemd/network/10-wlan-dhcp.network`、`$SYSROOT/lib/systemd/system/wpa_supplicant@.service`。
同样需主理人授权后才能刷入 AOS rootfs。若只想先验收内核+固件层，可暂跳过层 ③ ④，
用 `ip link` / `iw dev` 确认接口与扫描能力即可。

---

## 验收记录表（真机跑完后由执行者填写；未跑保持 UNVERIFIED）

| 编号 | 检查项 | 真机原始输出（粘贴） | 结论（PASS/FAIL/WARN/UNVERIFIED） | 备注 |
|---|---|---|---|---|
| 1.1 | uname -r | | UNVERIFIED | |
| 1.2 | 内核配置来源 | | UNVERIFIED | |
| 1.3 | CONFIG_CFG80211 | | UNVERIFIED | |
| 1.4 | CONFIG_MAC80211 | | UNVERIFIED | |
| 1.5 | CONFIG_IWLWIFI | | UNVERIFIED | |
| 1.6 | CONFIG_IWLMVM | | UNVERIFIED | |
| 1.7 | CONFIG_FW_LOADER | | UNVERIFIED | |
| 1.8 | lsmod iwlwifi | | UNVERIFIED | |
| 2.1 | 固件文件 | | UNVERIFIED | |
| 2.2 | dmesg iwlwifi | | UNVERIFIED | |
| 3.1 | wlan 接口 | | UNVERIFIED | |
| 3.2 | wpa_cli 安装 | | UNVERIFIED | |
| 3.3 | wpa_state | | UNVERIFIED | |
| 4.1 | networkd 状态 | | UNVERIFIED | |
| 4.2 | IPv4 地址 | | UNVERIFIED | |
| 4.3 | 默认路由 | | UNVERIFIED | |
| 4.4 | ping | | UNVERIFIED | |
| 4.5 | DNS | | UNVERIFIED | |

**最终判定规则**：18 项全部 PASS 才可宣布"真机 Wi-Fi 验收通过"；任一 FAIL 必须记录原始输出并按对应层修复后重跑；
WARN 项须人工确认后才能升级为 PASS。任何阶段都不允许把 UNVERIFIED 写成 PASS。
