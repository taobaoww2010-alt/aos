# AOS P6 实测报告 — 严格链网络闭环

日期：2026-12-15（UTC）。VM：`ssh -p 2222 ubuntu@192.168.31.164`，
QEMU 6.2 TCG，无 KVM；所有引导均 `snapshot=on`。基础盘 SHA-256 前后一致。

## 结论

T1（networkd 重编）、T2（wpa/libnl 严格链自编）、T3（网络闭环 + DNS + 验收）
全部完成；五组门 3/3 通过，`AOS_P6_SMOKE_RESULT=PASS`，
`IS_PASS: YES`（BPF 与密码认证除外，见下）。

`G-BPF: DEFERRED / UNVERIFIED —— 内核未开 CONFIG_BPF_SYSCALL/CGROUP_BPF，
systemd 以 -Dbpf-framework=disabled 构建；本轮不作为 PASS，另行排期重编内核后补验`。

基于密码的 `/etc/shadow` 登录为 `UNVERIFIED / P7`：agetty 使用
`--autologin root`，本轮验证的是 agetty→BusyBox login→shell 与
`id -un` = root，不声称密码认证已验证。

## 与要求的等价替换（已披露，不伪装）

1. `networkctl status eth0` 无法在本配置运行：P5 meson 矩阵保留
   `-Ddbus=disabled`，networkctl 需要 system bus，networkd 也不注册 D-Bus
   对象。验收器记录该事实，并改用 networkd 自己维护的权威字段
   `/run/systemd/netif/links/<ifindex>` 中的
   `OPER_STATE=routable` / `IPV4_ADDRESS_STATE=routable`，这是 team-lead
   允许的“等价 routable 字段”。ifindex 由同一条 `ip -4 -o addr show eth0`
   推导，不靠猜文件名。
2. 内核 udev 默认会把 virtio NIC 改名为 `enp0s2`。QEMU append 增加
   `net.ifnames=0 biosdevname=0`，使接口保持 `eth0` 并命中
   `10-eth-dhcp.network`。这只改验收器命令行，不改镜像或内核。
3. libnl 3.2.25 缺 `NLA_S8`，采用纯编译期别名
   `-DNLA_S8=NLA_U8 -Dnla_get_s8=nla_get_u8 -Dnla_put_s8=nla_put_u8`；
   源码未改，已写入 T2 provenance。wpa 采用最小配置而非 defconfig：
   SAE/DPP/企业 EAP 与 Linux MACsec 因内部 LibTomMath / libnl 3.2.25 缺少
   所需原语而关闭，nl80211 数据路径不受影响。

## T1 — systemd-networkd 重编

* 新 build dir `/glibc-lab/work/p6-systemd`，新 sysroot `/glibc-lab/sysroot-p6`；
  P5 的 `work/p5-systemd` 与 `sysroot3` 未原地改动。
* meson 参数与 P5 完全一致，唯一变化 `-Dnetworkd=false → -Dnetworkd=true`；
  `-Dresolve=false` 与 `-Dnss-resolve=disabled` 保持。
* 产物：`systemd-networkd` `e282ae8f578eb1a3…`、`networkctl` `110bc8b697e568a9…`、
  `systemd-networkd-wait-online` `7d09420daeb8207f…`；
  PT_INTERP 为 `/lib64/ld-linux-x86-64.so.2`，RUNPATH 仅为 `/usr/lib/systemd`，
  无 lab 路径，`.comment` 为 GCC 15.2.0。units 与 wait-online 均齐全。
* 证据：`evidence/2026-12-15/t1-systemd/`。

## T2 — 严格链 libnl + wpa_supplicant

* 上游 tarball sha 与钉值一致：libnl `8beb7590…`、wpa `69355cba…`；
  未解 Ubuntu deb，未用 GCC 11 过渡产物。
* m4 1.4.19 / bison 3.8.2 / flex 2.6.4 来自 P5 严格链 build，
  通过 pass3 loader 包装调用，宿主 PATH 不提供这三个工具。
* `wpa_supplicant` `640e4a6af7e6416b…`、`wpa_cli` `f4cfb5d87d05a3b2…`；
  `.comment` = GCC 15.2.0；NEEDED 解析到 `/usr/lib/libnl-3.so.200` 与
  `/usr/lib/libnl-genl-3.so.200`。
* 证据：`evidence/2026-12-15/t2-wpa/`。

## T3 — 镜像与验收

* rootfs：458 个 ELF、3164 个文件写入 provenance/SHA256SUMS；
  merged-usr 四条 symlink、`/sbin/init` 普通文件、`/var/lib/aos` root:root 0750。
* `/usr/bin/ip`、`/usr/bin/ping`、`/usr/bin/ping6` 是 BusyBox 1.36.1 applet；
  `/usr/bin/aos-resolvconf` 仅用 BusyBox applet 从 lease 生成 resolv.conf，
  由 `.service` + `.path` 触发，unit 的 ExecStart 全是绝对路径二进制入口。
* 镜像 `/home/ubuntu/aos/strict-network.raw`，
  SHA-256 `793f4ca232155e36ed0c11cd4839d3fc900c80c1373278b976e3057f0882c0bb`；
  UUID `87cdbdc0-24c3-4a8a-ba42-424ffea7f2f3`。
* 证据：`evidence/2026-12-15/t3-image/`、`evidence/2026-12-15/network-smoke/`。

## 五组门实测（3/3）

| 门 | 关键实测输出 | 结果 |
|---|---|---|
| N1 | `systemctl is-active systemd-networkd` = `active` ×3；networkd 状态 `OPER_STATE=routable` + `IPV4_ADDRESS_STATE=routable`；`ip -4 -o addr show eth0` 含 `10.0.2.15` ×3 | PASS ×3 |
| N2 | `/etc/resolv.conf` = `nameserver 10.0.2.3`；lease `DNS=10.0.2.3`；helper provider = BusyBox applets，无 resolved | PASS ×3 |
| N3 | 网关 `ping -c1 10.0.2.2` rc 序列 `[0, 1, 0]` ×3；link off 时串口 `id -un` 仍返回 `root`；link on 后重新 routable 且 ping rc=0 | PASS ×3 |
| N4 | `wpa_cli -v` = `wpa_cli v2.12.2`；`readelf -p .comment` = GCC 15.2.0；NEEDED = `['libnl-genl-3.so.200', 'libnl-3.so.200']`，均解析到 `/usr/lib` | PASS ×3 |
| N5 | P5 回归：`is-system-running` = `running`、`--failed` 空、`journalctl -b` = 520/520/519、`/tmp` tmpfs；关机四段递增（如 `[60846, 60942, 61032, 62376]`）且 kernel `Power down`；基础盘 before/after 均为 `793f4ca2…` | PASS ×3 |

`AOS_P6_SMOKE_RESULT=PASS (3/3 runs, base image unchanged: True)`。
静态测试 19 项通过；四份证据目录的 `sha256sum -c SHA256SUMS` 在 VM 与本地均 OK。

## 源文件 SHA-256（除本报告自身）

```
b99d45ea29afe84a98e9f9db74a72b766b523aa21be449e72d4aaa07402a55cf  README.md
76a53c67b684d6bf178de69f3aa883cae57da6d2c4dda45a0ee4ab41ba660f86  build-network-image.py
66a248241975c349d4cb8313625f46157cc92c5b5f1630172680a633d36b88b4  build-systemd-networkd.sh
15d05215d9dc10e0dc02cbbc045aa1cbb55f2123ba0cb8d9cf851679df88d149  build-wpa-strict.sh
fa867ec957f3b9c2759c0d60b525055ed4c29f4ab2d9be48df520cf0976101ad  meson-cross-p6.txt
e10825567b9ef33c3f062a80fdcdbb42f8d26462200fb0a9ec2edac56e319be9  network-smoke.py
869342d041fd89058c637f3a71719f29f9c2497836383d4f3e76e77368a37a45  pins/sources.lock
58d4cbdd948c3d55b80da16da5031b0d40023add7c050f71289d033559231ef0  tests/test_network_strict.py
6dec75f2b5dd29cde2e43406f6b93c3d4b29c1d2878a9de10843bd7c00645978  units/10-eth-dhcp.network
7f063653be99e8337360350712230206697f6ba54f2cb9efc57c05e526e95cd8  units/wpa_supplicant.conf
9c491f639b2d3c9368a8c3d78bb1a395d09e735407c0a1ee72f0ef55e3f92137  units/wpa_supplicant@.service
```

## 全局一致性审查

跨脚本构建路径、sysroot 隔离、unit 引用、provenance 闭包与证据清单已整体复核：
`IS_PASS: YES`（BPF = DEFERRED / UNVERIFIED，密码登录 = UNVERIFIED / P7）。
