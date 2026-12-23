# 严格链真机 SSH + 网络现场实证（2026-12-23）

## 结论：真机严格链 SSH 可登录、Wi-Fi/DNS/外网全通，NET_PROBE_OK 已落盘

用户 2026-12-23 重启进严格链（第七次写盘产物，仅补 `/etc/dropbear`）。本次通过真机严格链 SSH 直接登录并读运行时，坐实以下事实；并顺带发现并修复了「DNS 解析不生效 + 探针死锁」两个残留缺陷。

## 一、SSH 登录实证（真机运行时）
- `ssh root@192.0.2.102`（密码（见安全交接渠道））登录成功，`id -u=0`，hostname `aos-base`，kernel `6.18.67`。
- `/proc/cmdline`：`initrd=\EFI\aos-strict\initrd-v3.cpio rw root=/dev/nvme0n1p7 aosroot=aos-strict-rootfs` → 确认运行的是严格链。
- `/etc/dropbear/dropbear_ed25519_host_key` 于首次连接（00:36）自动生成，权限 600，root:root；进程 `/usr/sbin/dropbear -F -R -p 22` 正常。
- 印证第七次写盘「补 `/etc/dropbear` 目录」为 SSH 握手即断的唯一根因；本地 known_hosts 有旧 ECDSA key 冲突，用临时 known_hosts 登录即可（新主机密钥 ED25519 指纹 `SHA256:0Pk9BI5PrsV2Ch97DmkP3YwnTNyWNeQZUmwsZZl1FPU`）。

## 二、现场发现的两个残留缺陷（及修复）
1. **DNS 解析不生效**：`/etc/nsswitch.conf` 的 `hosts: files` 缺 `dns`，导致即使 `/etc/resolv.conf` 有 `nameserver 192.0.2.1`，`getent`/`ping` 域名也不做 DNS 查询。
   - 修复：注入脚本在 `nsswitch.conf` 补 `hosts: files dns`，并纳入清单（21 项）。
   - 实证：`getent hosts www.baidu.com` 返回 A/AAAA，`ping www.baidu.com` 2/2 通（0% 丢包）。
2. **探针死锁**：`wpa_supplicant@.service` 的 `Restart=always` 在首次启动失败（网卡未就绪，status=255）后 2 秒重启，systemd 清理该 unit cgroup 时 SIGKILL 掉 `ExecStartPost` 派生的后台探针（trap 来不及执行），`/run/aos-net-probe.lock` 目录残留；后续探针被 `mkdir "$LOCK" || exit 0` 永久挡住，日志停在 `=== aos-net-probe start ===` 一行。
   - 修复：锁目录内记录 PID，持有者已死（`kill -0` 失败）则自动清锁接管（自恢复）。
   - 实证：清残留锁后实跑新探针，`net-probe.log` 完整输出网关/DNS/外网/域名 ping 并以 `NET_PROBE_OK` 结尾，锁正常释放（NO_LOCK）。

## 三、网络连通性实证（探针 NET_PROBE_OK）
- 无线接口 `wlp0s20f3`：`192.0.2.102/24`，默认路由 `via 192.0.2.1`。
- `/etc/resolv.conf`：`nameserver 192.0.2.1`（DHCP 租约下发）。
- ping 网关 `192.0.2.1`：2/2，0% 丢包。
- ping 外网 `223.5.5.5`：2/2，0% 丢包。
- `getent hosts www.baidu.com`：解析成功。
- ping `www.baidu.com`：2/2，0% 丢包。
- 结论行：`NET_PROBE_OK`。

## 四、产物与一致性
- 配方：`build/real-machine/inject-tui-network.sh`（nsswitch dns + PID 自恢复锁 + 清单 21 项）。
- 门禁：`verify-tui-network-qemu.sh`、`flash-tui-rootfs-to-realmachine.sh` 均加 nsswitch/dns 与自恢复锁断言；`TAR_SHA=1de4dea0f9734012c97b8303c208488c05549e19279cfe1174511151ef56f867`。
- QEMU 全链验证 `RC=0`：`TUI_NET_VERIFY_OK` 全绿、清单 SHA 自校通过、`PYDRIVER kernel=True banner=True prompt=True`。
- 真机 p7 上 `/usr/bin/aos-net-probe.sh`、`/etc/nsswitch.conf` 与清单 SHA 逐字节一致（`cff14093…` / `5a7db240…`），清单 21/21。
- 因真机当前 SSH 可达、rootfs rw，本次直接在真机严格链上同步了新探针/nsswitch/清单，运行时与 p7 持久一致，无需再次重启；新 tar `1de4dea0…` 供后续从旧栈刷盘使用。

## 边界
- 本次为「重启后一次性固化」：真机当前严格链已全绿；新 tar 的 QEMU 全链已全绿。若从旧栈按新 tar 重新写盘，上述修复一并生效。
