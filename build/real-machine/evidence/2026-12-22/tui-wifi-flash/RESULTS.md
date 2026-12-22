# Wi-Fi 修复版 TUI rootfs 真机写盘 — 2026-12-22

## 结论

严格链 Wi-Fi 三处根因（接口名匹配 `wlan*` vs 真机 `wlp0s20f3`、wpa_supplicant 从未自动拉起、resolv.conf 刷新时机）修复版已写回真机：**写盘与独立读回全绿**。真机 `/boot/aos-strict-rootfs` 现含 `Name=wl*` 的 `25-wlan.network`、udev 自动拉起规则 `70-aos-wifi.rules`、`wpa_supplicant@wlp0s20f3.service` 显式 enable、网络探针 `aos-net-probe.sh`，清单 18/18 自校通过，`BootNext=0002` 一次性。**屏幕效果（内核日志行是否消失）与严格链 Wi-Fi 关联/DHCP 数据面仍待用户重启拍屏 + 现场确认，不得写成 PASS。**

## 修复内容（对应三个根因）

| 根因 | 修复 |
|---|---|
| `25-wlan.network` 用 `Name=wlan*`，匹配不到真机接口 `wlp0s20f3` | 改 `Name=wl*`（配 `DHCP=yes`） |
| 没有任何机制拉起 `wpa_supplicant@<ifname>` | ① udev 规则 `70-aos-wifi.rules`：`SUBSYSTEM=="net", ACTION=="add", KERNEL=="wl*", TAG+="systemd", ENV{SYSTEMD_WANTS}+="wpa_supplicant@%k.service"`；② 显式 enable `multi-user.target.wants/wpa_supplicant@wlp0s20f3.service` 兜底 |
| DHCP 租约晚到，开机一次性 `aos-resolvconf` 时机不对 | `wpa_supplicant@.service` 加 `RuntimeDirectory=wpa_supplicant` + `ExecStartPost` 后台跑 `aos-net-probe.sh`：等接口 → 等 `wpa_state=COMPLETED` → 等 DHCP → 调 `/usr/bin/aos-resolvconf` 刷新 → ping 网关与 `223.5.5.5`，全程写 `/var/log/aos/net-probe.log`（rootfs 持久） |

另：AX211 固件 API 版本查证结论——严格链内核 `iwl_get_ucode_api_versions()` 取 SO MAC `ax210.c`(89) 与 GF RF `rf-gf.c`(100) 的交集 = **89**，运行时实际加载 `iwlwifi-so-a0-gf-a0-89.ucode`；`modinfo` 里的 `-100` 是 `MODULE_FIRMWARE` 元数据 bug（上游 2026-05 已确认）。注入的 89 固件正确，无需更换。

## 写盘事实（独立读回）

| 项 | 结果 |
|---|---|
| tar SHA | `ee28ace667b8979df6536bd7b425f4d9076728e1a6bad555fce1492060df5999`（构建机、本地、真机 staging 三处一致） |
| 写盘脚本 | `2f8ce35f05e9266042d22bfcd86b8f32e201b819955794a4623e3d661fc3484d`（本地与真机一致），门卫 `AOS_REALMACHINE_FLASH_CONFIRM=YES` |
| rootfs 切换 | 原子切换完成；旧版备份 `/boot/aos-strict-rootfs.pre-tui-wifi`；保留 `.pre-tui` 与 `-pre-diag` |
| aos-tui | `1abaa60a05618532deed51e02e347ba7ccd8a8a43cf115f625624f1a0f1dc527`（二进制未变，显示修复版） |
| TUI unit | 含 `ExecStartPre=/bin/sh -c 'echo 3 > /proc/sys/kernel/printk \|\| true'`（console_loglevel=3） |
| Wi-Fi 配置 | `25-wlan.network`: `Name=wl*` + `DHCP=yes`；`70-aos-wifi.rules` 含 `SYSTEMD_WANTS`；`wpa_supplicant@wlp0s20f3.service` 符号链接在位；wpa unit 含 `RuntimeDirectory=wpa_supplicant` + 探针 `ExecStartPost` |
| 探针脚本 | `/usr/bin/aos-net-probe.sh` 可执行（1673 字节） |
| 清单 | `AOS_TUI_NETWORK_PATHS.txt` 18 项，`sha256sum -c AOS_TUI_NETWORK_MANIFEST.txt` 18/18 成功 |
| 引导 | `BootNext=0002`；`BootCurrent=0004`；`BootOrder=0004,0001,0003,2001,2002,2003,0000` 未动 |
| ESP 未动 | 内核 `22a7f35e…`、initrd-v3 `5223bef1…`、sd-boot `75a4ddfa…`、BLS 未改 |
| 重启 | **未自动重启** |

原始输出：`FLASH.raw`（写盘日志）、`REALMACHINE-READBACK.raw`（独立读回）。

## 本次操作中的环境发现（已修脚本）

- p7（`/boot`）**总容量仅 974M**。多级备份并存（`.pre-tui`、`-pre-diag`、`.pre-tui-display`、`.pre-tui-loglevel`、`.pre-tui-wifi` + staging）时被占满，首次写盘在 `[2/6] tar 解包` 报 `设备上没有空间` 退出——**当时 rootfs 未被改动**（脚本在切换前退出）。
- 处置：删除半成品 staging 与两个中间备份 `.pre-tui-display`、`.pre-tui-loglevel`（内容均已被 `.pre-tui-wifi` 覆盖），保留 `.pre-tui`（首版 TUI 前）与 `-pre-diag`；释放到 298M 后重跑成功。
- 写盘脚本新增门卫：`/boot` 可用空间 `< 200M` 直接 `die`，避免再次半解包。

## 边界

- 写盘正确 ≠ 屏幕效果已验：console_loglevel=3 是否让两行内核日志消失、Wi-Fi 关联/DHCP 是否在严格链起来，均需用户重启后现场确认。
- 严格链 rootfs 无 sshd：重启进严格链后 SSH 不通属预期；回旧栈后读 `/boot/aos-strict-rootfs/var/log/aos/net-probe.log` 落证。

## 回退

用户重启回旧栈后（如严格链起不来会自动回落旧栈）：

```sh
sudo rm -rf /boot/aos-strict-rootfs
sudo mv /boot/aos-strict-rootfs.pre-tui-wifi /boot/aos-strict-rootfs
sudo efibootmgr -n 0004
```

## 现场验证（2026-12-22 重启后读回，已落 `NET-PROBE.log`）

- 严格链重启后屏幕：两行内核 printk 消失（console_loglevel=3 生效），ASCII banner + `aos>` 提示符正常。
- Wi-Fi：`iface=wlp0s20f3`、`wpa_state=COMPLETED`、`ssid=803`、`freq=5200`、`key_mgmt=WPA2-PSK`、`ip_address=192.0.2.102`、`/etc/resolv.conf` = `nameserver 192.0.2.1` —— **关联 + DHCP + DNS 租约均已生效**。
- 发现探针自身 bug：严格链 rootfs 无 `ifconfig`/`route`（BusyBox 未编入），ping 段未执行、`gateway=` 为空；另 wpa `Restart=always` 触发过一次重启导致探针跑两次。修复见 `../tui-wifi-probe-fix/`。
- 用户 TUI 里输入 `ping www.baidu.com` 被当作 Agent 提示词（`aos>` 不是 shell），引擎未运行回离线兜底，不能用于验网。
