# AOS 新内核包静态验收清单（~/aos-kernel-bundle/ · linux-6.18.67）

> ## ⚠️ 状态声明（先读这一段）
>
> **本清单尚未执行、内核包刚在编译机 164 上开始编译、未验证任何产物。**
>
> 下方每一项都是**待执行的只读判据**，不是验收结论。任何命令没在 164 上实际跑过并留存原始输出之前，
> 一律记为 **UNVERIFIED（未验证）**，严禁写成 PASS；`build/network/VERIFY-KERNEL.md` 与记录表
> 在真机执行前保持全空结论。

## 1. 范围与前置变量

- **执行位置**：编译机 164（`192.168.31.164`，SSH `ubuntu`）。以下所有命令**只在 164 上执行**。
- **只读原则**：本清单只做读取/校验。`patch` 必须带 `--dry-run`，不得对源码树做实际改动；不得重新编译、不得覆盖产物、不得重启任何机器。
- **不碰目标机**：本轮**一律不碰 192.168.31.102** —— 不重启、不改启动项、不写任何文件、不入 AOS 系统。
- **静态 ≠ 动态**：静态验收通过只说明产物自洽，**不等于真机点亮屏幕，也不等于真机 Wi-Fi 联网成功**。
- **变量**（在 164 上按实际路径设置后再复制命令；`REPO` 不要猜）：

```sh
REPO=/home/ubuntu/aos                       # <<< 按 164 上 AOS 仓库实际路径修改这一行
WORK=$HOME/aos-kernel-build                 # 工程师实测的构建根；build-kernel.sh 默认是 $HOME/kernel-build，务必先确认
SRC=$WORK/src
KDIR=$SRC/linux-6.18.67
BUNDLE=$HOME/aos-kernel-bundle
PATCH=$REPO/build/i915/patches/v6.18/0001-drm-i915-dsi-preserve-firmware-display-state-on-Huaw-v6.18.patch
VERIFY=$REPO/build/packages/linux/verify-config.sh
```

- **路径提醒**：工程师 164 上的实际构建树是 `~/aos-kernel-build/src/linux-6.18.67`，
  **不是** `build-kernel.sh` 脚本里默认的 `$HOME/kernel-build`。执行前先 `ls -d "$KDIR"`，路径取错会导致 K1/K2/K4 全部误判。
- **产物预期**：`$BUNDLE/{bzImage,System.map,.config,SHA256SUMS,README.txt}`、
  `$BUNDLE/modules/{iwlwifi,iwlmvm,cfg80211,mac80211,i915}.ko`，
  以及 `$BUNDLE/i915-dsi-v6.18.patch`（工程师确认 bundle 内含该补丁副本，sha256 与仓库版本一致）。缺件按 K7 处理。

**执行顺序**：K1 → K2 → K3 → K4 → K5 → K6 → K7；前置项失败先修，不带着未决 FAIL 往下跑。

---

## K1 源码 tarball 的 sha256 与 kernel.org 官方清单一致

- **检查命令**（在 164）：

```sh
T=linux-6.18.67.tar.xz
test -s "$SRC/sha256sums.asc" && echo '官方清单存在'
sha256sum "$SRC/$T"
awk -v t="$T" '$2==t{print $1}' "$SRC/sha256sums.asc" | head -n 1
```

- **PASS 判据**：`sha256sums.asc` 非空且含 `linux-6.18.67.tar.xz` 条目，两个值都是 64 位 hex 且**完全相同**。
- **失败时下一步**：tarball 来源不可信，删除 `$SRC/$T` 与 `$SRC/sha256sums.asc` 后重新下载官方文件再比对。
  注意 `build/packages/linux/build-kernel.sh` 在拿不到官方清单时**只是告警并继续编译**，它打印的"本地 sha256"不能当官方比对通过；
  若 kernel.org 暂时不可达，本项记 UNVERIFIED，**不要写 PASS**。

## K2 i915 DSI 补丁全部 hunk 应用成功、无 reject / skip

- **检查命令**（在 164）：

```sh
cd "$KDIR"
sha256sum "$PATCH"                                    # 身份核对：见下方期望值
echo "补丁文件 hunk 数: $(grep -c '^@@' "$PATCH")"
find "$KDIR" \( -name '*.rej' -o -name '*.orig' \) -print
patch -p1 --dry-run --fuzz=0 -R < "$PATCH"
```

- **PASS 判据**：
  1. 补丁文件身份：`sha256sum` = `7a20633b2a032a2ae80cf3d110f6705c0e03da2d9adc811d6534a0bbd0cc13c0`，大小 15879 字节（工程师已在 164 实测，本地仓库文件同值）；
  2. `find` **无任何输出**（源码树里没有 `.rej` / `.orig`）；
  3. 反向 dry-run 退出码 0，输出为 **5 行** `checking file ...`（对应 5 个改动文件），**没有** `FAILED` / `Skipping patch` / fuzz 提示；
  4. hunk 数以**补丁文件实际 `grep -c '^@@'` 的结果**为准：**18** 个（icl_dsi.c 13 / intel_dsi_dcs_backlight.c 2 / intel_vdsc.c 1 / intel_dpll_mgr.c 1 / intel_display.c 1）。
- **重要判读提醒（已与工程师核对）**：GNU `patch` 成功时**按文件打印一行，不逐 hunk 打印**，
  所以应用日志是 5 行 `patching file ...`、dry-run 是 5 行 `checking file ...`，**不要期待看到 18 条逐 hunk 成功行，更不要把"只有 5 行"当成漏打补丁**。
  工程师实测 `patch-apply.log` 中 fail/skip/reject 计数均为 0，全树无 `.rej` / `.orig`；这才是"全部干净应用"的正确表现。
  工程师另在 164 的 `~/aos-kernel-build/src/linux-6.18.67` 对 `patch -R -p1 --dry-run` 做过预检：rc=0、5 行 `checking file`、FAILED/Skipping/fuzz 命中 0、全树 `.rej`/`.orig` 0，日志留在 `~/aos-kernel-build/reverse-dryrun.log`。
  该预检是工程师自测记录，**本清单记录表仍由执行者按自己粘贴的原始输出填写，不因转述而自动写 PASS**。
- **备注（已知记录不一致）**：补丁头部说明与 `build/i915/build-i915-v6.18.sh` 第 35 行写「17 hunks」，
  是统计笔误（头部偏移清单漏记了 intel_dsi_dcs_backlight.c 的第 2 个 hunk）。已与工程师确认按 18 计，**不硬编码 17**。
- **失败时下一步**：`sha256sum` 不符 → 164 上的补丁不是仓库版本，重新传输后再验；有 `.rej` → 源码树被污染，从 K1 校验过的干净 tarball 重新解压，按 `build-i915-v6.18.sh` 顺序重新打补丁；
  反向 dry-run 有 `FAILED` → 部分 hunk 没进去，该 `i915.ko` 不可交付；提示 "previously applied" → 检查是否重复打补丁。
  **切勿去掉 `--dry-run` 去"修"源码树** —— 静态验收阶段不修改编译机状态。

## K3 `.config` 断言全部通过

- **检查命令**（在 164）：

```sh
bash "$VERIFY" "$BUNDLE/.config"
grep -E '^CONFIG_(CFG80211|MAC80211|IWLWIFI|IWLMVM|FW_LOADER|EXTRA_FIRMWARE|DRM_I915|DRM_XE)=' "$BUNDLE/.config"
```

- **PASS 判据**：
  - `verify-config.sh` 输出 `配置断言全部通过` 且退出码 0（注意它用 `bash` 调用也兼容）；
  - 关键项精确为：`CONFIG_CFG80211=y`、`CONFIG_MAC80211=m`、`CONFIG_IWLWIFI=m`、`CONFIG_IWLMVM=m`、`CONFIG_FW_LOADER=y`、`CONFIG_EXTRA_FIRMWARE=""`、`CONFIG_DRM_I915=m`；
  - **`CONFIG_DRM_XE` 完全没有赋值行**（`grep` 对 XE 无输出）；固件不内嵌，`EXTRA_FIRMWARE` 必须为空串。
- **失败时下一步**：用 `sh "$REPO/build/packages/linux/gen-config.sh" "$KDIR"` 从 `config.min` 重新生成 `.config` 并 `make olddefconfig`，逐项按 `verify-config.sh` 的 FAIL 输出修 `config.min` 后重编；
  若 XE 仍为 `m/y`，查 `config.min` 的 `# CONFIG_DRM_XE is not set` 是否被别处覆盖（MateBook E 的 8086:46aa 会被 xe 抢占）。

## K4 `scripts/extract-ikconfig` 从 bzImage 反查到同样的关键 CONFIG

- **检查命令**（在 164，**必须 cd 到内核源码树根**）：

```sh
cd "$KDIR"
scripts/extract-ikconfig "$BUNDLE/bzImage" | grep -E '^CONFIG_(CFG80211|MAC80211|IWLWIFI|IWLMVM|FW_LOADER|EXTRA_FIRMWARE|DRM_I915|IKCONFIG_PROC)='
scripts/extract-ikconfig "$BUNDLE/bzImage" | grep -E '^CONFIG_DRM_XE=' || echo 'CONFIG_DRM_XE 未设 (OK)'
```

- **PASS 判据**：反查有输出；上面各值与 **K3 完全一致**；XE 一行无输出（显示 `(OK)`）。
- **失败时下一步**：
  - 反查为空 → 内核没编 `CONFIG_IKCONFIG=y` / `CONFIG_IKCONFIG_PROC=y`，按 K3 重编；
  - 反查值与 `.config` 不一致 → **bzImage 不是这份 `.config` 编译出来的**，整包不可信，重新出包；
  - 不能只信 `.config` 文件，必须以 bzImage 内嵌的配置为准。

## K5 `modinfo` 的 vermagic 为 6.18.67

- **检查命令**（在 164）：

```sh
modinfo "$BUNDLE/modules/iwlwifi.ko" | grep '^vermagic:'
modinfo "$BUNDLE/modules/i915.ko" | grep '^vermagic:'
# 可选，顺带核对其余三个模块：
for m in iwlmvm cfg80211 mac80211; do modinfo "$BUNDLE/modules/$m.ko" | grep '^vermagic:'; done
```

- **PASS 判据**：`iwlwifi.ko` 与 `i915.ko` 的 vermagic **首字段严格等于 `6.18.67`**，两行彼此一致；
  若设置了 `CONFIG_LOCALVERSION`，后缀必须与 bzImage 内配置一致；不得拿编译机自身 `uname -r` 作比较（编译机不是 6.18.67）。
- **失败时下一步**：vermagic 不符 → 模块与内核不同源，从 K1 校验过的同一棵源码树重编 modules 并重打包；
  `modinfo` 报错 → `.ko` 损坏或架构不对（应为 x86_64），重新提取产物。

## K6 `i915.ko` 的 DSI 日志锚点计数为 11

- **检查命令**（在 164）：

```sh
strings "$BUNDLE/modules/i915.ko" | grep -c 'Huawei DRR-WXX'
```

- **PASS 判据**：输出**恰好 11**（与 12/8 那次一致；这 11 条锚点覆盖补丁涉及的 5 个文件的 DSI/DPLL/背光/DSC 日志）。
- **失败时下一步**：`< 11` → 补丁未完整编入模块，回 K2 查 hunk 与 `.rej`；`0` → 拿错模块或补丁根本没打；`> 11` → 源码树有额外改动，比对补丁来源后再判定。
  注意：这只是**编译产物里的文本锚点**，证明补丁进了二进制，**不等于真机屏幕点亮**。

## K7 `SHA256SUMS` 每项校验 OK

- **检查命令**（在 164）：

```sh
cd "$BUNDLE"
sha256sum -c SHA256SUMS
```

- **PASS 判据**：每个条目均为 `OK`，**无 `FAILED`、无 `WARNING`、无找不到文件**；条目数 ≥ 9，且至少覆盖
  `bzImage`、`System.map`、`.config`、`modules/iwlwifi.ko`、`modules/iwlmvm.ko`、`modules/cfg80211.ko`、`modules/mac80211.ko`、`modules/i915.ko`、
  `i915-dsi-v6.18.patch`（bundle 内补丁副本，应与 K2 的 sha256 同值）。
- **失败时下一步**：任一 `FAILED` → 产物在打包/传输中损坏或清单过期，在产物最终定稿后**重新生成** `SHA256SUMS` 再校验；
  缺项 → 先把缺失的关键产物补进清单，再重校。不要为让校验通过而删掉条目。

---

## 验收记录表（2026-12-12 实测填写）

> **执行位置变更说明**：原清单设计为"只在 164 执行、不碰目标机"。2026-12-12 用户明确授权刷入、AOS 真机上线后，
> 用户改选"先做真机静态验收"。K3–K7 遂在 **AOS 真机 `192.168.31.113`** 上对暂存于
> `/var/home/aos/aos-incoming/aos-kernel-bundle/` 的包**只读执行**（未写系统、未改启动、未重启）；
> 传输前另在 164 对同源包做过 sha256 基线校验（全 OK），AOS 侧 `sha256sum -c` 亦全"成功"，证明传输无损。
> K1/K2 需内核源码树，真机无源码树，仍按 164 已记录结论转述（工程师实测），非本次真机执行。

| 编号 | 检查项 | 实测原始输出（摘要） | 结论 | 执行位置 / 备注 |
|---|---|---|---|---|
| K1 | tarball sha256 vs kernel.org | `5101aecb…a0a54c`，与官方清单一致（工程师实测） | PASS（164 转述） | 真机无 tarball，未在本次重跑 |
| K2 | i915 DSI 补丁无 reject/skip | sha256 `7a20633b…d0cc13c0`，18 hunk，反向 dry-run rc=0、5 行 checking、无 .rej/.orig（工程师实测） | PASS（164 转述） | 真机无源码树，无法做 dry-run |
| K3 | `.config` 断言全过 | 29 项全 `ok` + "配置断言全部通过"，`K3_RC=0` | PASS | AOS 真机；含 EXTRA_FIRMWARE="" / XE 未设 / BLK_DEV_INITRD 未设 |
| K4 | extract-ikconfig 反查 bzImage | 反查 5452 行，关键 CONFIG 与 K3 一致；`DRM_XE` 0 行、`BLK_DEV_INITRD` 0 行 | PASS | AOS 真机；脚本取自 164 源码树 |
| K5 | modinfo vermagic | iwlwifi/iwlmvm/i915 均 `6.18.67 SMP preempt mod_unload` | PASS | AOS 真机；modinfo 可用 |
| K6 | i915 锚点计数 = 11 | `grep -a -o "Huawei DRR-WXX" i915.ko \| wc -l` = **11** | PASS | AOS 真机；`strings` 缺失，改用 grep -a |
| K7 | SHA256SUMS 全部 OK | AOS 侧 `sha256sum -c`：16 项"成功"、0"失败"（中文 locale） | PASS | AOS 真机；内核包 16 项 |

**最终判定**：真机静态验收 K3–K7 全部 PASS；K1/K2 依据 164 工程师实测记录为 PASS。**7 项全 PASS，新内核包静态验收通过。**
边界不变：静态通过 ≠ 真机点亮/联网通过；本次未刷入、未改启动、未重启，所有动态验收仍 UNVERIFIED。

### 补充（2026-12-12，用户选 kexec 后发现，操作已叫停）
**静态验收通过 ≠ 内核能引导这台真机。** kexec/刷入前必须先看这条，否则会让机器 panic 需物理恢复：

- 真机磁盘为 **NVMe**（`nvme0n1`），根文件系统为 **btrfs** 子卷（`/dev/nvme0n1p8`，`findmnt` 确认），且是 ostree/composefs 根、靠 initramfs 搭建。
- 从本包 `bzImage` 反查（`extract-ikconfig`）确认：`CONFIG_BLK_DEV_NVME` **未设**、`CONFIG_BTRFS_FS` **未设**（无输出）、`CONFIG_BLK_DEV_INITRD is not set`。已编入的只有 `VIRTIO_BLK=y`、`EXT4_FS=y`。
- 即本内核按 **VM（virtio-blk + ext4）** 配置编译，从未纳入真机 NVMe 盘 + btrfs 根 + initramfs。用它 kexec 或改 GRUB 引导真机，会在挂载根设备阶段失败并 panic。
- 根因是 `build/packages/linux/config.min` 的定位偏差：网络/headless 硬约束满足，但"VM 可启动性"不等于"真机可引导"，此前报告未区分二者。
- 若要让内核支持真机引导，需先改 `config.min` 补 `CONFIG_BLK_DEV_NVME=y` + `CONFIG_BTRFS_FS=y` + `CONFIG_BLK_DEV_INITRD=y`，重编内核，并用 dracut 生成带 ostree 根的 initramfs；这属于地基变更，另行决策，不在本静态验收范围。

---

## 边界声明（必须连同结果一起转述）

1. **静态验收通过 ≠ 真机点亮 / 联网通过**。K1–K7 只证明源码可信、补丁完整、配置自洽、模块与内核同源、产物未被篡改。
2. **真机那部分仍由 `build/network/VERIFY-WIFI.md` 与 `verify-wifi.sh` 覆盖**：内核/驱动是否真的绑上 AX211、
   wpa_cli 能否 `COMPLETED`、DHCP/连通性/DNS 是否通，全部要**重启进 AOS 后由主理人执行**。
3. **本轮一律不碰目标机 192.168.31.102**：不 SSH 登录、不重启、不改启动项、不写文件、不改网络配置、不启停服务。
4. 任何把新内核包刷入 AOS 分区 6/7 的动作都属于写目标机，**须主理人单独授权**，本清单不包含也不暗示授权。
