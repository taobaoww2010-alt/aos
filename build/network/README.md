# 网络优先阶段（AOS 当前最高优先级）

本目录把网络能力接到已经跑通的 P2（glibc + pass2 gcc）和 P3（meson/ninja/systemd 255）自编译链上。**网络先于图形桌面**：桌面只是 agent 与人之间的接口，网络是 agent 的神经。

## 四层与验收口径

| 层 | 实现 | 验收 |
|---|---|---|
| 内核栈 | `../packages/linux/config.min` 的 `CONFIG_NET/INET/FW_LOADER/CFG80211/MAC80211/IWLWIFI/IWLMVM` | `verify-config.sh` 全通过 |
| 驱动固件 | `iwlwifi` 内核模块 + `/lib/firmware/iwlwifi-*.{ucode,pnvm}` | `dmesg` 无 `no suitable firmware found` |
| 用户态 | `systemd-networkd` 做 DHCP，`wpa_supplicant` 做 WPA 关联 | `networkctl` 拿到地址 |
| 文本界面 | `wpa_cli` + headless Agent 文本回执 | `wpa_cli status` = `COMPLETED` |

## 构建

在 P2/P3 的 chroot 内执行（路径变量可覆盖）：

```sh
sh build/network/build-network-userland.sh --dry-run   # 先看步骤与哈希
sh build/network/build-network-userland.sh            # 真正编译安装到 /glibc-lab/sysroot
```

脚本做三件事：

1. 用 P3 的 `/glibc-lab/meson-cross.txt` 重新 configure systemd 255.7，打开 `-Dnetworkd=true`，关闭 `-Dresolve=false`（不引入 gnutls/openssl DNS-over-TLS 依赖）和 `-Ddefault-network=false`。
2. 从官方 `infradead.org` 下载 libnl 3.2.25（wpa_supplicant nl80211 驱动依赖），sha256 钉死为 `8beb7590674957b931de6b7f81c530b85dc7c1ad8fbda015398bc1e8d1ce8ec5`。
3. 从官方 `w1.fi` 下载 wpa_supplicant 2.12.2，sha256 钉死为 `69355cba5418b1beefbb0ab1dee8516ad863b19abab942b22535b6cd113012c5`；用 `CONFIG_TLS=internal` 避开 OpenSSL，编出 `wpa_supplicant` + `wpa_cli`。

## 一手依据

- Intel 官方《Linux* 对英特尔无线适配器的支持》：AX201 最小内核 5.2+、AX211 最小内核 5.14+；"无线设备需要固件才能运行"；"如果你自己配置内核，确保固件加载已启用"。
- Linux Wireless `iwlwifi` 文档：驱动依赖 `firmware_class`，内核看 `CONFIG_FW_LOADER`；固件命令 `cp iwlwifi-*.{ucode,pnvm} /lib/firmware/`。
- Linux v6.18 `drivers/net/wireless/intel/iwlwifi/Kconfig`：`IWLWIFI depends on PCI && HAS_IOMEM && CFG80211; select FW_LOADER`，`IWLMVM depends on MAC80211`，没有 MVM/DVM/MLD 时驱动不可用。
- `systemd.network(5)`：`[Match] Type=wlan` 合法，`DHCP=` 接受 `yes/no/ipv4/ipv6`，默认 `no`。
- `w1.fi/wpa_supplicant`：官方自带文本前端 `wpa_cli`；它负责扫描、关联、WPA 握手，DHCP 交给 networkd。
- systemd v255 `meson_options.txt`：存在 `networkd` / `resolve` / `default-network` 三个 boolean 选项。

## 边界（不要写成已验证）

- 固件文件本身是闭源 blob，属于硬件信任根；我们不把它编译进内核镜像（`CONFIG_EXTRA_FIRMWARE=""`），只在运行时从 `/lib/firmware` 热插拔加载。对外不能说"完全自由固件"。
- 本目录目前是**构建入口与配置基线**；本机没有 P2/P3 chroot 和 MateBook E 真机，未在本轮实跑编译、未做真机联网验收。
- Wi-Fi 芯片型号未在真机确认，真机第一步是 `lspci -nn | grep -i network`；确认后再决定固件文件与是否需要额外驱动。
- 图形桌面（Smithay 合成器）本轮不参与验收；UI 回归等网络通后再做。
