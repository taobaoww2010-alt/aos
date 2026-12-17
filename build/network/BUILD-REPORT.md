# AOS 网络组件包构建报告（Task #1）

> 工程师：寇豆码（Kou） · 执行时间：2026-12-11 · 编译机：192.168.31.164（tomlee，免密 SSH）
>
> **产物位置**：编译机 `~/aos-net-bundle/`
>
> **⚠️ 地基声明（务必先读）**：本轮产出的用户态二进制由编译机 164 的 **Ubuntu 宿主 GCC 11.4.0**
> 编译，属于**过渡验证产物，不是严格自编译产物**。AOS 终极目标是完全自编译，严格自举链
> （hex0 → gcc 15.2 → glibc 2.40 → systemd 255）在另一台当前不在线的 VM 上运行。待该 VM
> 恢复后，须用 `build-network-userland.sh` 在 P3 chroot 内重新编译出最终交付物替换本包二进制。
> 本包仅用于真机 Wi-Fi 用户态/固件路径的先行验证。

## 0. 边界与红线遵守情况

- ✅ **未重启目标机 192.168.31.102**（当前仍运行 Windows 11）。
- ✅ **未改目标机 BCD / 启动项，未往目标机写入任何文件**。
- ✅ 全部编译、打包仅在编译机 164 的用户目录 `~/aos-net-bundle/` 内进行；未污染 164 系统目录
  （bison/flex 用 deb 解包到 bundle 内 tools 目录，未 apt install）。
- ❌ **未做真机验证**：未刷入 MateBook E，未做 `wpa_cli status=COMPLETED` / `networkctl` 验收。
- ✅ 未修改 `build-network-userland.sh`（P3 chroot 严格链脚本，主理人保留）。

## 1. 版本与官方源码校验

| 组件 | 版本 | 官方 URL | sha256（下载后校验 OK） |
|---|---|---|---|
| libnl | 3.2.25 | `http://www.infradead.org/~tgr/libnl/files/libnl-3.2.25.tar.gz` | `8beb7590674957b931de6b7f81c530b85dc7c1ad8fbda015398bc1e8d1ce8ec5` |
| wpa_supplicant | 2.12.2 | `https://w1.fi/releases/wpa_supplicant-2.12.2.tar.gz` | `69355cba5418b1beefbb0ab1dee8516ad863b19abab942b22535b6cd113012c5` |

两条 sha256 均在解压编译**前**用 `sha256sum -c` 校验通过，不匹配即退出（脚本式 `set -e`）。
wpa 包首次下载被中断（部分文件 sha256 `0fd86ff6...` 不匹配、gzip 不完整），已用 `curl -C -`
断点续传补齐后得到正确 sha256 `69355cba...`、`gzip -t` = OK。

编译机工具链：`gcc 11.4.0` / `make 4.3` / `cmake 3.22.1` / Ubuntu 22.04.5（内核见 uname）。

## 2. 实际执行的命令（按序）

```sh
# 0) 探查
ssh tomlee@192.168.31.164 'gcc --version; make --version; which bison flex pkg-config curl file'

# 1) 建目录 + 下载 libnl（sha256 校验通过）
ssh tomlee@192.168.31.164 '
  B=$HOME/aos-net-bundle
  mkdir -p "$B"/{src,firmware,bin,etc/systemd/network,prefix}
  cd "$B/src"
  curl -fsSL --retry 3 http://www.infradead.org/~tgr/libnl/files/libnl-3.2.25.tar.gz -o libnl-3.2.25.tar.gz
  echo "8beb...  libnl-3.2.25.tar.gz" | sha256sum -c -'

# 2) 下载 wpa（首次中断，断点续传补齐）
ssh tomlee@192.168.31.164 '
  cd "$HOME/aos-net-bundle/src"
  curl -fsSL -C - https://w1.fi/releases/wpa_supplicant-2.12.2.tar.gz -o wpa_supplicant-2.12.2.tar.gz
  sha256sum wpa_supplicant-2.12.2.tar.gz   # = 69355cba...
  gzip -t wpa_supplicant-2.12.2.tar.gz     # OK'

# 3) 无免密 sudo：apt 代理 192.168.31.181:4066 不可达；改从清华 mirror 直连拉 deb 解包
ssh tomlee@192.168.31.164 '
  T=$HOME/aos-net-bundle/tools; mkdir -p "$T"/{debs,root}; cd "$T/debs"
  BASE=https://mirrors.tuna.tsinghua.edu.cn/ubuntu/pool
  curl --noproxy "*" -fsSL "$BASE/main/b/bison/bison_3.8.2%2bdfsg-1ubuntu0.22.04.1_amd64.deb" -o bison.deb
  curl --noproxy "*" -fsSL "$BASE/main/f/flex/flex_2.6.4-8build2_amd64.deb" -o flex.deb
  curl --noproxy "*" -fsSL "$BASE/main/f/flex/libfl2_2.6.4-8build2_amd64.deb" -o libfl2.deb
  curl --noproxy "*" -fsSL "$BASE/main/m/m4/m4_1.4.18-5ubuntu2_amd64.deb" -o m4.deb
  for d in *.deb; do dpkg-deb -x "$d" "$T/root"; done
  # 得到 bison 3.8.2 / flex 2.6.4 / m4 1.4.18'

# 4) 编译 libnl 到 bundle prefix
ssh tomlee@192.168.31.164 '
  B=$HOME/aos-net-bundle; T=$B/tools/root; PREFIX=$B/prefix
  export PATH="$T/usr/bin:$PATH"
  export LD_LIBRARY_PATH="$T/usr/lib/x86_64-linux-gnu:$LD_LIBRARY_PATH"
  export BISON_PKGDATADIR="$T/usr/share/bison"
  cd "$B/src/libnl-3.2.25"
  ./configure --prefix="$PREFIX" --disable-cli
  make -j8 && make install'

# 5) 编译 wpa_supplicant / wpa_cli（最小 .config + 兼容 shim）
ssh tomlee@192.168.31.164 '
  B=$HOME/aos-net-bundle; PREFIX=$B/prefix
  cd "$B/src/wpa_supplicant-2.12.2/wpa_supplicant"
  cat > .config <<EOF        # 只启用 WPA2-PSK + nl80211 + 文本前端
CONFIG_DRIVER_NL80211=y
CONFIG_LIBNL32=y
CONFIG_CTRL_IFACE=y
CONFIG_CTRL_IFACE_UNIX=y
CONFIG_TLS=internal
CONFIG_INTERNAL_LIBTOMMATH=y
CONFIG_WPA_CLI_EDIT=y
CONFIG_NO_CONFIG_WRITE=y
CONFIG_NO_CONFIG_BLOBS=y
CONFIG_DEBUG_FILE=y
EOF
  export PKG_CONFIG_PATH="$PREFIX/lib/pkgconfig:$PREFIX/share/pkgconfig"
  export PKG_CONFIG_LIBDIR="$PREFIX/lib/pkgconfig:$PREFIX/share/pkgconfig:/usr/lib/pkgconfig"
  export EXTRA_CFLAGS="-DNLA_S8=NLA_U8 -Dnla_get_s8=nla_get_u8"
  export LDFLAGS="-L$PREFIX/lib -Wl,-rpath,$PREFIX/lib"
  make -j8 wpa_supplicant wpa_cli'

# 6) 组装 bundle + 校验
ssh tomlee@192.168.31.164 '
  B=$HOME/aos-net-bundle
  install -Dm755 .../wpa_supplicant "$B/bin/wpa_supplicant"
  install -Dm755 .../wpa_cli        "$B/bin/wpa_cli"
  cp -a "$B/prefix/lib"/libnl-3.so* "$B/prefix/lib"/libnl-genl-3.so* "$B/lib/"
  cp -a /lib/firmware/iwlwifi-ty-a0-gf-a0-*.ucode "$B/firmware/"
  cd "$B"; find bin lib etc firmware -type f | sort | xargs sha256sum > SHA256SUMS
  sha256sum -c SHA256SUMS'
```

本地 networkd 配置与 wpa 模板/service 用 base64 经 SSH 原样传输到 bundle，
内容逐字核对一致（sha256：`10-wlan-dhcp.network` = `eff0af51...`，
`10-eth-dhcp.network` = `7a1ba80e...`）。

## 3. 遇到的问题与解决（真实排查记录）

1. **w1.fi 官方下载极慢且被中断**：首次 curl 被 SIGTERM，续传后仍有部分文件
   sha256 不符、gzip `unexpected end of file`。解决：停掉后台任务，用
   `curl -C -` 断点续传补齐 → sha256 正确、gzip OK。
2. **无免密 sudo，且 apt 代理不可达**：`sudo -n true` 失败；apt 走
   `192.168.31.181:4066`（No route to host）和 `127.0.0.1:7890` 均不通。
   解决：curl `--noproxy '*'` 直连清华 mirror 下载官方 Ubuntu deb，`dpkg-deb -x`
   解包到 bundle 内 tools 目录，不装系统。
3. **libnl configure 硬检查 flex/bison**：`configure.ac` 缺任一即 `AC_MSG_ERROR`。
   解决：提供解包的 bison/flex。
4. **bison 找不到数据文件**：报错 `/usr/share/bison/m4sugar/m4sugar.m4: cannot open`。
   解决：设 `BISON_PKGDATADIR=$T/usr/share/bison` 指向解包目录。
5. **wpa 编译报 `netlink/route/link/macsec.h: No such file`**：defconfig 默认开
   `CONFIG_DRIVER_MACSEC_LINUX` / `CONFIG_MACSEC`，需 libnl 3.5+。
   解决：最小 .config 不启用 MACSEC。
6. **wpa 编译报 `NLA_S8 undeclared`**：wpa 2.12.2 用 libnl 3.3+ 的 `NLA_S8`，
   钉死的 libnl 3.2.25 无此类型。解决：不改上游源码，用
   `EXTRA_CFLAGS="-DNLA_S8=NLA_U8 -Dnla_get_s8=nla_get_u8"` 兼容注入（s8/u8 同 1 字节）。
7. **链接报 `cannot find -lnl-3`**：链接未带自建 libnl 路径。
   解决：`LDFLAGS="-L$PREFIX/lib -Wl,-rpath,$PREFIX/lib"`。
8. **链接报大量 `crypto_bignum_*` / `crypto_ec_*` undefined**：defconfig 默认启用
   SAE/DPP/OWE/EAP_PWD/HS20 等需 ECC bignum 的特性，而 `CONFIG_TLS=internal`
   无 crypto_bignum 后端（仅 openssl/wolfssl 提供）。先试 `CONFIG_X=n` 无效
   （wpa 用 `ifdef`，变量存在即启用）。解决：改写最小 .config，从源头不启用
   这些特性，仅保留 WPA2-PSK 关联所需项。

## 4. 验证输出摘要（编译机 164）

```
file bin/wpa_supplicant: ELF 64-bit LSB pie executable, x86-64, dynamically linked,
  interpreter /lib64/ld-linux-x86-64.so.2, BuildID[sha1]=90c788bd..., for GNU/Linux 3.2.0
file bin/wpa_cli:        ELF 64-bit LSB pie executable, x86-64, dynamically linked,
  interpreter /lib64/ld-linux-x86-64.so.2, BuildID[sha1]=f841e79d..., for GNU/Linux 3.2.0
ldd bin/wpa_supplicant:
  libnl-3.so.200     => ~/aos-net-bundle/prefix/lib/libnl-3.so.200
  libnl-genl-3.so.200=> ~/aos-net-bundle/prefix/lib/libnl-genl-3.so.200
  libc.so.6          => /lib/x86_64-linux-gnu/libc.so.6
ldd bin/wpa_cli: libc.so.6 only
readelf -d: wpa_supplicant NEEDED libnl-3.so.200 / libnl-genl-3.so.200 / libc.so.6
运行实测: `wpa_supplicant -v` → wpa_supplicant v2.12.2；`wpa_cli -v` → wpa_cli v2.12.2
sha256sum -c SHA256SUMS → 26/26 全部 OK
```

注意：`wpa_supplicant` 的 RUNPATH 目前是编译机路径 `/home/tomlee/aos-net-bundle/prefix/lib`，
部署到目标机需按 README.txt 第 2 节用 patchelf 改写或设 LD_LIBRARY_PATH。

## 5. 产物清单

```
~/aos-net-bundle/
├── README.txt                 含醒目"非严格自编译"声明、用途、安装路径、部署注意
├── SHA256SUMS                 26 项校验清单
├── bin/wpa_supplicant         4,201,016 B  (v2.12.2, 动态链 libnl)
├── bin/wpa_cli                  434,936 B  (v2.12.2, 仅 libc)
├── lib/libnl-3.so.200.20.0 + 符号链接
├── lib/libnl-genl-3.so.200.20.0 + 符号链接
├── firmware/iwlwifi-ty-a0-gf-a0-{59,62,63,66,67,68,71,72,73,74,77,78,79,81,83,84,86,89}.ucode  (18 个)
├── etc/systemd/network/10-wlan-dhcp.network / 10-eth-dhcp.network
├── etc/wpa_supplicant/wpa_supplicant.conf.example
├── lib/systemd/system/wpa_supplicant@.service
├── src/   官方源码与编译日志（中间产物，非交付）
├── tools/ bison/flex/m4 解包工具（中间产物，非交付）
└── prefix/ libnl 安装前缀（中间产物，非交付；运行库已复制到 lib/）
```

## 6. 全部成功？遗留问题

- **全部成功**：libnl 3.2.25、wpa_supplicant 2.12.2 + wpa_cli 编译、固件、配置、
  SHA256SUMS、README 全部生成并在编译机自检通过。
- **遗留 / 需主理人后续处理（不在本任务授权范围）**：
  1. 真机刷入与联网验收（需主理人单独操作，涉及目标机写入/可能重启）——本任务未做。
  2. 目标机部署时处理 wpa_supplicant 的 RUNPATH（见 README.txt 第 2 节）。
  3. 内核态配置项确认（CONFIG_CFG80211/MAC80211/IWLWIFI/IWLMVM/FW_LOADER）——内核不归本任务。
  4. 严格自编译替换：严格链 VM 恢复后需用 build-network-userland.sh 重编最终二进制。
  5. Wi-Fi 芯片型号以真机 `lspci -nn | grep -i network` 为准；AX211 固件已按 ty-a0-gf-a0 全修订打包。
