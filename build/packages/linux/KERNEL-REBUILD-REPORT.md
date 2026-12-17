# AOS 内核重编报告（Task #3：网络配置 + i915 DSI 点亮补丁）

> 工程师：寇豆码（Kou） · 执行时间：2026-12-11 · 编译机：192.168.31.164（tomlee）
>
> **产物位置**：编译机 `~/aos-kernel-bundle/`（34M）；构建树 `~/aos-kernel-build/`
>
> **⚠️ 地基声明**：本产物由 164 的 **Ubuntu 宿主 GCC 11.4.0** 编译，属「164 宿主 gcc 编译产物」，
> **不是「严格自举链 VM 产物」**。内核本就独立自包含编译（不像用户态依赖自举 glibc），
> 用 164 gcc 可接受；但严格链 VM 恢复后应按同一 config.min + 同一 i915 补丁重编替换。
> 对外不得声称本包为严格链产物。

## 0. 边界与红线遵守

- ✅ 未重启目标机 192.168.31.102（仍运行 Windows 11）；未改 BCD/启动项；未向目标机写任何文件。
- ✅ 全部编译打包在 164 用户目录完成；flex/bison 复用 Task#1 解包工具，未污染系统目录。
- ✅ 未修改现有 `build-kernel.sh`/`gen-config.sh`/`verify-config.sh`/`config.min`（按同逻辑手工在 164 执行）。
- ❌ 未做真机验收（未刷入、未验证启动/Wi-Fi/屏幕点亮）。

## 1. 版本与官方校验

| 项 | 值 |
|---|---|
| 内核版本 | linux-6.18.67 (longterm) |
| 源码 URL | `https://cdn.kernel.org/pub/linux/kernel/v6.x/linux-6.18.67.tar.xz`（实际走清华 TUNA 镜像，同一 tarball） |
| 本地 sha256 | `5101aecb9198c8153f6915b5f5186333b8e5f01b7f19ae465f39c14dc3a0a54c` |
| kernel.org sha256sums.asc | `5101aecb...a0a54c  linux-6.18.67.tar.xz` —— **完全一致** |
| tarball 完整性 | `xz -t` = OK；下载大小 155,533,868 字节 |
| 编译器 | gcc 11.4.0 / make 4.3 / flex 2.6.4 / bison 3.8.2；libssl-dev 已装 |

## 2. 实际执行命令（按序）

```sh
# 0) 传辅助文件（tar over ssh）
cd build && tar -czf - -C packages/linux config.min verify-config.sh \
  -C build/i915/patches/v6.18 0001-...-v6.18.patch \
  | ssh tomlee@192.168.31.164 'tar -xzf - -C ~/aos-kernel-build/aux'

# 1) 下载源码 + 官方校验清单
cd ~/aos-kernel-build/src
curl -fsSL https://mirrors.tuna.tsinghua.edu.cn/kernel/v6.x/linux-6.18.67.tar.xz -o linux-6.18.67.tar.xz
curl -fsSL https://cdn.kernel.org/pub/linux/kernel/v6.x/sha256sums.asc -o sha256sums.asc
sha256sum linux-6.18.67.tar.xz     # = 5101aecb...，与官方一致
xz -t linux-6.18.67.tar.xz && tar -xJf linux-6.18.67.tar.xz

# 2) 打 i915 DSI 补丁（dry-run + 正式）
cd ~/aos-kernel-build/src/linux-6.18.67
patch -p1 --dry-run < ~/aos-kernel-build/aux/0001-drm-i915-dsi-...-v6.18.patch
patch -p1 < ~/aos-kernel-build/aux/0001-drm-i915-dsi-...-v6.18.patch
# 5 文件全 patch，0 fail/skip/reject，无 .rej/.orig

# 3) 生成 .config（复用 Task#1 的 flex/bison，BISON_PKGDATADIR 指向解包 share）
export PATH="$HOME/aos-net-bundle/tools/root/usr/bin:$PATH"
export BISON_PKGDATADIR="$HOME/aos-net-bundle/tools/root/usr/share/bison"
make -s defconfig
scripts/kconfig/merge_config.sh -m .config ~/aos-kernel-build/aux/config.min
make -s olddefconfig
bash ~/aos-kernel-build/aux/verify-config.sh .config      # 全部通过

# 4) 编译
START=$(date +%s); make -j16 bzImage modules; END=$(date +%s)   # 159s
# 结果: 0 warning / 0 error, bzImage 12M, 25 个 .ko

# 5) 验证
scripts/extract-ikconfig arch/x86/boot/bzImage | grep -E '^CONFIG_...='
bash aux/verify-config.sh --ikconfig arch/x86/boot/bzImage
modinfo drivers/net/wireless/intel/iwlwifi/iwlwifi.ko | grep vermagic
strings drivers/gpu/drm/i915/i915.ko | grep -c 'Huawei DRR-WXX'   # = 11

# 6) 组装 bundle + SHA256SUMS + README.txt
mkdir -p ~/aos-kernel-bundle/{modules/wifi,modules/i915}
cp arch/x86/boot/bzImage ~/aos-kernel-bundle/bzImage
cp System.map ~/aos-kernel-bundle/System.map
cp .config ~/aos-kernel-bundle/config-6.18.67
cp aux/*.patch ~/aos-kernel-bundle/i915-dsi-v6.18.patch
# 模块闭包复制（modinfo depends 递归）
(find . -type f ! -name SHA256SUMS ! -name README.txt | sort) | xargs sha256sum > SHA256SUMS
```

## 2. i915 补丁应用结果

- 补丁：`build/i915/patches/v6.18/0001-drm-i915-dsi-preserve-firmware-display-state-on-Huaw-v6.18.patch`
  - 15879 字节，sha256 = `7a20633b2a032a2ae80cf3d110f6705c0e03da2d9adc811d6534a0bbd0cc13c0`
- 应用方式：`patch -p1`，dry-run 与正式均成功。
- 结果：5 个文件全部 patch 成功，**零 reject / 零 skip**，无 `.rej`/`.orig` 残留。
  - 改动文件：icl_dsi.c / intel_display.c / intel_dpll_mgr.c / intel_dsi_dcs_backlight.c / intel_vdsc.c
- **hunk 数口径说明（QA 同步确认）**：补丁头部文字写「17 hunks」是统计笔误；实际
  `grep -c '^@@'` = **18**（icl_dsi.c 13 + intel_dsi_dcs_backlight.c 2 + intel_vdsc.c 1 +
  intel_dpll_mgr.c 1 + intel_display.c 1）。头部偏移清单漏列 intel_dsi_dcs_backlight.c 的 1 个 hunk。
  验收判据按「实际 18 hunk 全部应用、零 reject/skip」为准，不硬编码 17。
- 日志锚点：`strings i915.ko | grep -c 'Huawei DRR-WXX'` = **11**（与 12/8 那次一致）。

## 3. 配置生成与断言输出

生成链：`make defconfig` → `scripts/kconfig/merge_config.sh -m .config config.min` → `make olddefconfig`
（.defconfig 1733 个 CONFIG_ 行）。merge 时 MAC80211/IWLWIFI/IKCONFIG/BLK_DEV_INITRD/DRM/DRM_I915
按 config.min 重定义，符合预期。

`verify-config.sh .config` 输出（29/29 全 ok，摘录关键项）：

```
ok    CONFIG_NET=y
ok    CONFIG_CFG80211=y
ok    CONFIG_MAC80211=m
ok    CONFIG_FW_LOADER=y
ok    CONFIG_IWLWIFI=m
ok    CONFIG_IWLMVM=m
ok    CONFIG_IWLDVM 未设置
ok    CONFIG_EXTRA_FIRMWARE=""
ok    CONFIG_IKCONFIG=y / CONFIG_IKCONFIG_PROC=y
ok    CONFIG_DRM=m / CONFIG_DRM_I915=m
ok    CONFIG_DRM_XE 未设置        # 8086:46aa 由 i915 绑定
ok    CONFIG_VIRTIO*_y / CONFIG_EXT4_FS=y
ok    CONFIG_BLK_DEV_INITRD 未设置 # 无 initramfs
配置断言全部通过
```

`verify-config.sh --ikconfig bzImage` 反查同样全部通过（配置可自证）。

## 4. 编译与验证结果

- 编译命令：`make -j16 bzImage modules`，gcc 11.4.0，**耗时 2 分 39 秒（159s）**，
  build.log 中 **0 warning / 0 error**。
- bzImage 12M，System.map 6.8M，全树 25 个 .ko（bundle 只收 Wi-Fi+i915 闭包共 12 个）。
- `scripts/extract-ikconfig bzImage` 反查关键 CONFIG 全部存在（CFG80211/MAC80211/IWLWIFI/
  IWLMVM/FW_LOADER/IKCONFIG/EXTRA_FIRMWARE="" 等）。
- `modinfo` vermagic：iwlwifi / iwlmvm / mac80211 / i915 均为 `6.18.67 SMP preempt mod_unload`。
- `cfg80211` 为 `=y` 内建（config.min 要求），无 cfg80211.ko 文件——非遗漏。

## 5. 产物清单（~/aos-kernel-bundle/，34M）

```
bzImage                        (sha256 6ab63497…，12M)
System.map                     (edb7ee77…)
config-6.18.67                 (2cca0689…)
i915-dsi-v6.18.patch           (7a20633b…，留档不安装)
modules/wifi/  iwlwifi.ko iwlmvm.ko mac80211.ko libarc4.ko        (4)
modules/i915/  i915.ko drm.ko drm_kms_helper.ko drm_display_helper.ko
               drm_buddy.ko ttm.ko zlib_deflate.ko i2c-algo-bit.ko (8)
SHA256SUMS                     (16 项，sha256sum -c 全部 OK)
README.txt                     (含"非严格链 VM 产物"醒目声明、安装路径、边界)
```

目标机安装路径：bzImage→EFI/`/boot`；System.map/config→`/boot`；modules→`/lib/modules/6.18.67/`
（安装后 `depmod -a 6.18.67`）。

## 6. 遗留问题 / 需主理人拍板

1. **未刷入真机、未做启动/Wi-Fi/屏幕点亮验收**——涉及写目标机与可能重启，按红线留给主理人单独执行。
2. 目标机 `/lib/firmware` 需具备：iwlwifi ucode（在 aos-net-bundle，另任务）与 i915 HuC/GuC/DMC；
   本内核包不含固件。i915 固件缺失时降级基本显示，不影响 DSI 面板点亮补丁逻辑。
3. EFI 启动项/内核命令行由主理人处理（本任务未碰 BCD）。
4. 严格链 VM 恢复后需用同一 config.min + 同一补丁重编最终二进制替换本包。
5. 补丁头部「17 hunks」笔误已在 QA 侧同步，建议主理人后续订正源码树文档为 18（本任务未改现有文件）。

---

## 7. v2 重编（2026-12-12：补真机引导能力 NVMe + btrfs + initrd）

> **背景**：12-12 真机 AOS 上线后实测发现：真机磁盘为 NVMe、根为 btrfs 子卷（ostree/composefs，靠 initramfs 搭建），
> 而 v1 的 `config.min` 只编了 virtio-blk + ext4、且 `BLK_DEV_INITRD` 未设 —— v1 bzImage 在真机上会挂不上根、
> 内核 panic。经用户拍板「修 config.min 重编内核」，执行本次 v2 重编。

### 7.1 改了什么（地基配置变更，已落本地仓库）
- `build/packages/linux/config.min`：
  - `CONFIG_BLK_DEV_INITRD=y`（原为未设）——允许 initramfs，ostree 根必需；
  - `CONFIG_BLK_DEV_NVME=y`（Kconfig: tristate, depends PCI && BLOCK, select NVME_CORE）；
  - `CONFIG_BTRFS_FS=y`（Kconfig: tristate, select CRC32/CRYPTO/RAID6_PQ/...）；
  - 均设 `y` 内建，确保挂根前识别设备/文件系统；保留 v1 全部网络/i915/无固件内嵌硬约束。
- `build/packages/linux/verify-config.sh`：`BLK_DEV_INITRD` 由 `expect_unset` 改为 `expect y`，新增 NVMe/btrfs 断言。
- 一手依据：kernel.org v6.18 `drivers/nvme/host/Kconfig` 与 `fs/btrfs/Kconfig` 原文；真机 `findmnt` 根为 btrfs + overlay(composefs)。

### 7.2 重编结果（164，gcc 11.4 过渡产物，非严格链）
- 流程：新 config.min 经 gen-config.sh 重生成 `.config`（defconfig + merge + olddefconfig）；i915 补丁仍在树里（反向 dry-run rc=0、5 文件），未重打；`make -j16 bzImage modules`。
- 耗时 1 分 32 秒，rc=0，0 warning / 0 real error（grep 匹配到的 2 处是 `error.o`/`error_private.o` 文件名）。
- bzImage 13M；反查关键项全对：`BLK_DEV_INITRD=y`/`BLK_DEV_NVME=y`/`NVME_CORE=y`/`BTRFS_FS=y`/`EXT4_FS=y`/`DRM_I915=m`/`IWLWIFI=m`/`IKCONFIG_PROC=y`，`DRM_XE` 0 行、`EXTRA_FIRMWARE=""`。
- verify-config 全过；i915 锚点 `Huawei DRR-WXX` 仍为 11（补丁完整）。

### 7.3 v2 bundle（`~/aos-kernel-bundle-v2/`，与 v1 并存不覆盖）
- 内容同 v1 布局：bzImage / System.map / config-6.18.67 / i915-dsi-v6.18.patch / modules/{wifi,i915} 共 12 个 .ko / SHA256SUMS（16 项）。
- SHA256SUMS 在 164 上 `sha256sum -c`：16 OK / 0 FAIL。
- 完整模块树另做 `make INSTALL_MOD_PATH=~/aos-kernel-build/initramfs-work modules_install`（24 个 .ko，17M），
  供 dracut 用 `--kver 6.18.67 --kmoddir <tree>` 造带 ostree 模块的 initramfs。

### 7.4 仍未做 / 边界
- **未 kexec、未刷入、未改 GRUB、未重启真机**。v2 bundle 与完整模块树已传真机 `~/aos-incoming/` 暂存。
- 引导真机还需：在真机（有 dracut + ostree 模块 + libcomposefs）用 `--kver 6.18.67 --kmoddir <6.18.67 模块树> --add ostree` 造 initramfs，
  再 kexec 或加 GRUB 项；kexec 失败需物理重启恢复 —— 该瞬间须主理人单独确认。
- v2 仍是 164 宿主 gcc 11.4 过渡产物，非严格链；严格链 VM 恢复后用同一 config.min + 补丁重编替换。

IS_PASS: YES（补丁零 reject、配置断言全过、extract-ikconfig 反查到位、vermagic 正确、锚点 11）。
