# 严格链 Wi-Fi 探针修复版写盘 — 2026-12-22

## 背景（上一轮现场结论）

上一轮（`tui-wifi-flash/`）写盘后真机重启进严格链，探针日志（`../tui-wifi-flash/NET-PROBE.log`）已证实 **Wi-Fi 关联与 DHCP 都成功**：

- `iface=wlp0s20f3`，`wpa_state=COMPLETED`，`ssid=803`，`freq=5200`，`key_mgmt=WPA2-PSK`
- `ip_address=192.0.2.102`，`/etc/resolv.conf` → `nameserver 192.0.2.1`（DHCP DNS 已由 `aos-resolvconf` 刷新）

但探针脚本用了严格链 rootfs 里不存在的 `ifconfig`/`route`（BusyBox 未编入，日志 `ifconfig: not found` / `route: not found`），导致 DHCP 等待循环空转、`gateway=` 为空、ping 段从未执行，拿不到数据面铁证。另 `wpa_supplicant@.service` 的 `Restart=always` 触发过一次重启，`ExecStartPost` 跑了两次探针（日志里两条 start 一条 end）。

## 修复

- `aos-net-probe.sh` 全部改用 rootfs 真实存在的工具：`ip -4 addr show` / `ip route show`（BusyBox applet）、`ping`（BusyBox）、`getent hosts`。
- 新增 `/run/aos-net-probe.lock`（`mkdir` 原子锁 + `trap rmdir`），避免 wpa 重启重跑 `ExecStartPost` 时两个探针并发写日志。
- 探针输出最终判定行 `NET_PROBE_OK` / `NET_PROBE_FAIL`，覆盖：ping 网关、ping `223.5.5.5`、`getent hosts www.baidu.com`、ping `www.baidu.com`。
- 写盘脚本加门卫：探针必须含 `ip -4 addr show` 且不得再出现 `ifconfig` / `route -n`。
- QEMU 验证脚本加同样静态断言（`NET_PROBE_OK`、锁、无 ifconfig/route）。

## 构建机 + QEMU 结果

- 注入清单 18/18 SHA 自校通过；`aos-net-probe.sh` SHA `f9e33e75…`。
- QEMU 冷启门全绿：`PYDRIVER_OK: kernel + TUI banner/prompt seen`，新增 Wi-Fi 探针断言通过（`QEMU-VERIFY.raw`）。
- 新 tar：`bd2b9e89366d97a7a64e20adb84336eb4ed792646d96dacb016b0a07996fbcd4`（构建机、本地、真机 staging 一致）。

## 真机写盘事实（独立读回）

| 项 | 结果 |
|---|---|
| 写盘脚本 | `4a9bc3b35abbd1691921b931e4e72a9705a8f41efd7c953d698b139ebf86d1d0`（本地与真机一致） |
| rootfs 切换 | 原子切换完成；旧版备份 `/boot/aos-strict-rootfs.pre-tui-wifi`（即上一轮 wifi 版）；`.pre-tui` 与 `-pre-diag` 保留 |
| aos-tui | `1abaa60a…`（未变） |
| aos-net-probe.sh | `f9e33e75…`；含 `ip -4 addr show`、`ip route show default`、`NET_PROBE_OK`、`aos-net-probe.lock`；无 `ifconfig`/`route -n` |
| 清单 | 18/18 成功 |
| 引导 | `BootNext=0002`；`BootCurrent=0004`；`BootOrder=0004,0001,0003,2001,2002,2003,0000` 未动 |
| ESP 未动 | 内核 `22a7f35e…`、initrd-v3 `5223bef1…`、sd-boot `75a4ddfa…`、BLS 未改 |
| 重启 | **未自动重启** |

原始输出：`INJECT.raw`、`QEMU-VERIFY.raw`、`FLASH.raw`、`REALMACHINE-READBACK.raw`。

## 边界

- 严格链 Wi-Fi 关联 + DHCP 已由上一轮 `NET-PROBE.log` 现场坐实；**ping/外网/DNS 数据面仍待本次重启后读新 `/var/log/aos/net-probe.log` 的 `NET_PROBE_OK` 确认**，不得提前写成 PASS。
- TUI 的 `aos>` 是 Agent 交互界面不是 shell，用户输入 `ping ...` 会发给 Agent（引擎未运行回离线兜底），不能用来验网。

## 回退

```sh
sudo rm -rf /boot/aos-strict-rootfs
sudo mv /boot/aos-strict-rootfs.pre-tui-wifi /boot/aos-strict-rootfs
sudo efibootmgr -n 0004
```
