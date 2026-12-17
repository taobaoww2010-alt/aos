# AOS P6 — 严格链网络闭环（network-strict）

P6 在 P5「地基归一」之上补齐网络用户态，全部新增内容只在本目录与 VM 的
`/glibc-lab/sysroot-p6`、`/glibc-lab/work/p6-*` 中生成。已验收的
`build/strict-base/`、`build/minimal-vm/`、`build/systemd-rootfs/` 全部只读，
真机 / kexec / 刷盘不在本阶段范围内。

## 构建顺序（VM 上 `~/aos/build/network-strict/`）

```sh
bash build-systemd-networkd.sh          # T1：新 build dir，networkd=true、resolve=false
bash build-wpa-strict.sh                # T2：libnl 3.2.25 + wpa 2.12.2，严格链 m4/bison/flex
python3 build-network-image.py \
  --sysroot /glibc-lab/sysroot-p6 \
  --busybox /home/ubuntu/aos-busybox-bundle/busybox \
  --modules /home/ubuntu/aos-kernel-bundle-strict/modules \
  --bundle /home/ubuntu/aos-minimal-bundle-v4 \
  --rootfs /home/ubuntu/aos/strict-network-rootfs \
  --output /home/ubuntu/aos/strict-network.raw \
  --kernel-release 6.18.67 \
  --evidence evidence/$(date -u +%F)/t3-image
python3 network-smoke.py \
  --bundle /home/ubuntu/aos-minimal-bundle-v4 \
  --disk /home/ubuntu/aos/strict-network.raw \
  --rootfs /home/ubuntu/aos/strict-network-rootfs \
  --evidence evidence/$(date -u +%F)/network-smoke --runs 3
python3 -m unittest tests.test_network_strict
```

重入：`build-systemd-networkd.sh --resume`、`build-wpa-strict.sh --verify-only`。
两者都会重新跑断言，不跳过校验。

## 边界与取舍

1. **systemd**：meson 参数只把 P5 的 `-Dnetworkd=false` 改成
   `-Dnetworkd=true`；`-Dresolve=false`、`-Dnss-resolve=disabled` 保持不变，
   不引入 openssl/gnutls。BPF 仍是 `DEFERRED / UNVERIFIED`，内核未重编。
2. **`ip` / `ping` / DNS helper**：`/usr/bin/ip`、`/usr/bin/ping`、
   `/usr/bin/ping6` 是已 pin 的静态 BusyBox 1.36.1 applet；
   `/usr/bin/aos-resolvconf` 是由严格链 BusyBox applet 组成的**身体层**工具，
   只把 `/run/systemd/netif/leases/*` 里的 `DNS=` 写入 `/etc/resolv.conf`，
   不承载任何 agent 逻辑。unit 的 `ExecStart` 全是绝对路径二进制入口。
3. **wpa**：`CONFIG_TLS=internal`、`CONFIG_WPA_CLI_EDIT=y`；libnl 3.2.25 缺
   `NLA_S8` 的兼容做法是编译期
   `-DNLA_S8=NLA_U8 -Dnla_get_s8=nla_get_u8 -Dnla_put_s8=nla_put_u8`，
   源码未改，已写进    provenance；配置采用最小集而非 defconfig，SAE/DPP/企业 EAP 与 Linux
   MACsec 因内部 LibTomMath / libnl 3.2.25 缺少所需原语而关闭，nl80211
   数据路径不受影响。
   m4/bison/flex 全部来自 P5 严格链 build，通过 pass3 loader
   包装调用，不是宿主 `/usr/bin` 的版本，也不进镜像。
4. **登录身份**：P5 已验证 agetty→BusyBox login→shell 与 `id -un` = root；
   基于密码的 `/etc/shadow` 登录仍为 `UNVERIFIED / P7`，P6 不声称已验证。
5. **networkctl 等价字段**：P5 矩阵保留 `-Ddbus=disabled`，`networkctl` 没有
   system bus 可用，networkd 也不注册 D-Bus 对象。验收器记录该事实，改用
   networkd 自身的 `/run/systemd/netif/links/<ifindex>` 中
   `OPER_STATE=routable` / `IPV4_ADDRESS_STATE=routable` 作为等价 routable
   字段。为让接口名保持 `eth0`，QEMU append 加
   `net.ifnames=0 biosdevname=0`；这只改验收器命令行，不改镜像。
6. **证据边界**：QEMU `snapshot=on`，基础盘 SHA before/after 必须一致；
   只使用 QMP `set_link aosnet off/on`，不碰真机。
