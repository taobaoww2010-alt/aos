# AOS 内核严格链重编报告（Task #1 / P4 收官：gcc 15.2.0 重编 linux-6.18.67）

> 工程师：寇豆码（Kou） · 执行时间：2026-12-14 03:15–03:30 UTC · 编译机：192.168.31.164 VM（Ubuntu 22.04, KVM, x86_64）
>
> **结论：成功。** 本产物由严格自举链 `cross2` 的 GCC 15.2.0 + binutils 2.41 编译，
> 替换此前 164 宿主 GCC 11.4.0 的过渡产物（见同目录 `KERNEL-REBUILD-REPORT.md` v1/v2）。
>
> **产物**：VM `~/aos-kernel-bundle-strict/`（48M）→ 本地 `build/packages/linux/aos-kernel-bundle-strict/`
> 与 `aos-kernel-bundle-strict.tar.xz`（28M，sha256 `d1c9ef3c1295d9de43b9cd598e460f1ddcfcaa289ed6e72d432d40871b6c371c`）。

---

## 0. 边界与红线遵守

| 项 | 状态 |
|---|---|
| 未碰真机 192.168.31.113，未 kexec / 刷机 / 改启动项 | ✅ 遵守 |
| 全部编译打包在 VM 内完成，未污染系统目录 | ✅ 遵守 |
| 未重复打已应用的 i915 补丁 | ✅ 遵守 |
| 未伪造产物，失败项如实标 UNVERIFIED | ✅ 遵守 |
| 未做真机启动 / Wi-Fi / 屏幕点亮验收 | ❌ 未做（按红线保留给主理人） |

---

## 1. 先查证：kbuild 官方文档与源码一手依据（按用户强制规则）

在动手之前先查 kernel.org 一手资料，再下结论：

1. `https://www.kernel.org/doc/html/latest/kbuild/kbuild.html`
   - `CROSS_COMPILE`：「Specify an optional fixed part of the binutils filename. CROSS_COMPILE can be a part of the filename or the full path.」
   - `CFLAGS_KERNEL`：「Additional options for $(CC) when used to compile code that is compiled as built-in.」
   - `CFLAGS_MODULE`：「Additional module specific options to use for $(CC).」
   - `HOSTCFLAGS`：「Additional flags to be passed to $(HOSTCC) when building host programs.」
   - `LLVM`：「If this variable is set to 1, Kbuild will use Clang and LLVM utilities instead of GCC and GNU binutils.」→ 默认即 GCC + GNU binutils。
2. `https://www.kernel.org/doc/html/latest/kbuild/makefiles.html`
   - 「The programs will always be compiled utilising $(HOSTCC) passed the options specified in $(KBUILD_HOSTCFLAGS).」
   - `CC` 编译目标代码（built-in.a / vmlinux / 模块），`HOSTCC` 编译构建期 host 工具——两者职责分离。
3. 源码树顶层 `Makefile` 实测（VM 本地一手，git.kernel.org 被 Anubis 反爬拦截，故以本地源码为准）：
   ```
   452:HOSTCC = $(LLVM_PREFIX)clang$(LLVM_SUFFIX)     # LLVM 分支
   455:HOSTCC = gcc                                  # 默认宿主工具
   521:CC     = $(LLVM_PREFIX)clang$(LLVM_SUFFIX)     # LLVM 分支
   530:CC     = $(CROSS_COMPILE)gcc                   # 默认目标编译器
   531:LD     = $(CROSS_COMPILE)ld
   532:AR     = $(CROSS_COMPILE)ar
   533:NM     = $(CROSS_COMPILE)nm
   534:OBJCOPY= $(CROSS_COMPILE)objcopy
   537:STRIP  = $(CROSS_COMPILE)strip
   1138:KBUILD_CFLAGS += $(KCFLAGS)
   ```
   **结论**：用 `CROSS_COMPILE=<cross2 完整前缀>` 让 CC/LD/AR/NM/OBJCOPY 全部指向严格链；
   `HOSTCC=gcc` 编 host 工具是官方允许做法，不影响 vmlinux/.ko 的 `.comment`。
   无 `-fno-ident`（`grep -rn -- -fno-ident Makefile scripts/` 无输出），故 GCC 版本会写进 `.comment`。

### 1.1 一个踩坑与修正（先实测再定方案）

- 朴素做法 `PATH=$BASE/cross2/bin:$PATH` **会破坏 host 工具链**：
  ```
  /home/.../cross2/bin/ld: /usr/lib/gcc/x86_64-linux-gnu/11/liblto_plugin.so:
    error loading plugin: Exec format error
  collect2: error: ld returned 1 exit status
  ```
  严格链 ld（musl 环境）无法加载宿主 glibc 的 LTO 插件。
- 最终方案：**不改 PATH**，用 `KCFLAGS="-B$BASE/cross2/bin/"` 只让目标 CC 找到严格 as/ld：
  ```
  $G -B$BASE/cross2/bin/ -print-prog-name=as → /home/.../cross2/bin/as
  $G -B$BASE/cross2/bin/ -print-prog-name=ld → /home/.../cross2/bin/ld
  /usr/bin/gcc -o /tmp/hosttest2 /tmp/t.c     → HOST_OK
  ```
  冒烟测试：严格 gcc `-static` 链接返回 7（程序本身的返回值），产物为 x86-64 静态 ELF。

---

## 2. 编译器与配置同步

### 2.1 严格链工具确证

```
$ $BASE/cross2/bin/x86_64-unknown-linux-gnu-gcc --version
x86_64-unknown-linux-gnu-gcc (GCC) 15.2.0
$ $BASE/cross2/bin/x86_64-unknown-linux-gnu-ld  --version → GNU ld (GNU Binutils) 2.41
$ $BASE/cross2/bin/x86_64-unknown-linux-gnu-as  --version → GNU assembler 2.41
$ $BASE/cross2/bin/x86_64-unknown-linux-gnu-objcopy --version → 2.41
```
P1 gcc（i686-musl）不适合 x86_64 内核，未使用。

### 2.2 本地新版配置 → VM（scp 直连，先校验后使用）

```
scp -P 2222 -i ~/.ssh/id_ed25519 .../packages/linux/{config.min,verify-config.sh} \
  ubuntu@192.168.31.164:~/kernel-build/pkg/
```
VM 侧校验（覆盖 12-9 旧版）：
```
00075b0eed1c8d75c50f09fadf783a62b3905400e4b3bf17cd73509624d12efc  config.min       (4003 B)
2b8cc86c59ffb8128611e73d1c9d6ef5aeee0af6c4f960a2673f0fcbc0c9d797  verify-config.sh (3711 B)
```

---

## 3. i915 补丁状态（已应用，未重复打；哈希差异已澄清）

```
cd ~/kernel-build/src/linux-6.18.67
patch -p1 --dry-run -R < ~/kernel-build/aos-i915-v6.18.diff
# checking file icl_dsi.c / intel_display.c / intel_dpll_mgr.c /
#           intel_dsi_dcs_backlight.c / intel_vdsc.c
# 退出码 0，零 FAILED / 零 Skipping patch / 零 fuzz
find . -name '*.rej' -o -name '*.orig'   → 0 项
```

**哈希差异调查（重要）**：
- 主理人给的期望 sha256 `7a20633b2a032a2ae80cf3d110f6705c0e03da2d9adc811d6534a0bbd0cc13c0`
  = 本地 `build/i915/patches/v6.18/0001-drm-i915-dsi-preserve-firmware-display-state-on-Huaw-v6.18.patch`（15879 B），
  是带完整 git-format 头（From/Subject/移植说明）的**权威版本**。
- VM 上 `aos-i915-v6.18.diff` 是 13609 B、sha `383b0ae3e4713da2a8a66f1e43e2cbbdf81dcf7ed03cc2630b1309bb778981a2`，
  看起来不一致。实测两者**补丁体逐字节相同**：
  ```
  awk '/^--- a\//{p=1} p' /tmp/canonical-i915.patch > /tmp/canon-body.diff
  sha256sum /tmp/canon-body.diff  → 383b0ae3...  （= VM 文件）
  diff -q /tmp/canon-body.diff ~/kernel-build/aos-i915-v6.18.diff → PATCH_BODIES_IDENTICAL
  ```
  两者反向 dry-run 均 rc=0；`Huawei DRR-WXX` 锚点均为 11。
  **结论：差异仅是 git-format 前言，不是内容差异；源码树承载的是权威变更集。**
- 打包采用权威版本（15879 B / `7a20633b...`）。hunk 实际 `grep -c '^@@'` = 18（头部写 17 是既有笔误）。

---

## 4. 配置生成（干净重建，杜绝宿主 gcc 残留）

旧树里 `.config` 记录 `CONFIG_CC_VERSION_TEXT="gcc (Ubuntu 11.4.0...) 11.4.0"`，且有 12-9 的旧 `.o`，
因此**先 mrproper 全清**，再在导出严格链变量的前提下重生成配置：

```
BASE=/home/ubuntu/aos-bootstrap/live-bootstrap/target/glibc-lab
export CROSS_COMPILE=$BASE/cross2/bin/x86_64-unknown-linux-gnu-
export KCFLAGS="-B$BASE/cross2/bin/"
cd ~/kernel-build/src/linux-6.18.67
make mrproper                       # → /tmp/aos-mrproper.log，rc=0
~/kernel-build/pkg/gen-config.sh .  # defconfig → merge config.min → olddefconfig
~/kernel-build/pkg/verify-config.sh .config
```
merge 阶段按预期重定义 MAC80211/IWLWIFI/IKCONFIG/DRM/DRM_I915/NVME/BTRFS/OVERLAY/FS_VERITY/EROFS 等；
最终 1789 个 `CONFIG_` 行。清树后仅剩 9 个 host kconfig 工具 `.o`（HOSTCC 产物，不进 vmlinux）。

生成后的编译器身份（关键：配置阶段也已用严格链）：
```
CONFIG_CC_VERSION_TEXT="x86_64-unknown-linux-gnu-gcc (GCC) 15.2.0"
CONFIG_CC_IS_GCC=y
CONFIG_GCC_VERSION=150200
CONFIG_LD_VERSION=24100
CONFIG_IKCONFIG=y
```

`verify-config.sh .config`：**全部 ok，36 项断言零 FAIL**（含 8 项真机根挂载 + 8 项网络栈），末尾「配置断言全部通过」。

---

## 5. 编译

```
BASE=...; export CROSS_COMPILE=$BASE/cross2/bin/x86_64-unknown-linux-gnu-;
export KCFLAGS="-B$BASE/cross2/bin/";
cd ~/kernel-build/src/linux-6.18.67
make -j8 bzImage modules > /tmp/aos-strict-build.log 2>&1
```
`/tmp/aos-strict-build.meta`：
```
BUILD_START=2026-12-14T03:15:54Z
BUILD_RC=0
ELAPSED_SEC=816
BUILD_END=2026-12-14T03:29:30Z
```
日志 3302 行 / 121333 字节；`grep -iE "(error:|fatal error|make.*\*\*\*|undefined reference)"` **零命中**。
结尾 `Kernel: arch/x86/boot/bzImage is ready (#1)`。全程 8 并发、15Gi 内存、446G 可用磁盘。

---

## 6. 验收结果（逐项 PASS / 未验证）

| 验收项 | 判据 | 实测 | 判定 |
|---|---|---|---|
| `verify-config.sh .config` | 全绿 | 36 ok / 0 FAIL | **PASS** |
| `verify-config.sh --ikconfig bzImage` | 全绿 | 同上，末尾「配置断言全部通过」 | **PASS** |
| `extract-ikconfig bzImage` 反查 | 关键 CONFIG 全对 | GCC 15.2.0 / LD 2.41 / INITRD=y / NVME=y / BTRFS=y / OVERLAY_FS=y + REDIRECT_DIR + METACOPY / FS_VERITY=y / EROFS=y / IWLWIFI=m / IWLMVM=m / DRM_I915=m / EXTRA_FIRMWARE="" | **PASS** |
| `readelf -p .comment vmlinux` | GCC 15.2.0，无 11.4.0 | `GCC: (GNU) 15.2.0`（唯一字符串） | **PASS** |
| 模块 `.comment` 抽样 | 15.2.0 | i915.ko / iwlwifi.ko 三条均为 `GCC: (GNU) 15.2.0` | **PASS** |
| 全模块宿主 gcc 污染扫描 | 0 个 11.4.0 | `STALE_KO_COUNT=0`，共 24 个 `.ko` | **PASS** |
| vermagic | 6.18.67 SMP preempt mod_unload | i915.ko / iwlwifi.ko 均正确 | **PASS** |
| i915 锚点 | `grep -a -o "Huawei DRR-WXX" i915.ko \| wc -l` = 11 | **11** | **PASS** |
| 源码树无 `.rej`/`.orig` | 0 | 0 | **PASS** |
| `sha256sum -c SHA256SUMS` | 全 OK | 40 个条目全 OK（VM 与本地各验一次） | **PASS** |
| 真机启动 / Wi-Fi / 屏幕点亮 | 实机可引导 | 未执行（红线） | **UNVERIFIED** |
| 从 hex0 到本内核的完整链审计 | P1–P3 逐环复验 | 本任务只覆盖 P4，未重审 P1–P3 | **UNVERIFIED** |

> 说明：`nvme.ko` / `btrfs.ko` 抽样无 `.comment` 输出，是因为对应 CONFIG=`y` 内建进 vmlinux、本就不存在 `.ko` 文件
> （`extract-ikconfig` 已反查为 y），不是缺失。cfg80211 同理内建。

---

## 7. 产物清单与 sha256

本地目录：`/Users/amyyu12/Documents/aos/build/packages/linux/aos-kernel-bundle-strict/`（40 个产物 + SHA256SUMS 自身 = 41 文件 / 48M）

| 文件 | sha256 |
|---|---|
| `bzImage` (13M) | `ac155380f7894b312c7085275bdcd4ee0b35f2c96252e47326eb0b80865d5ec7` |
| `vmlinux.xz` (11M) | `c0c987b13618dd1744b7fc05a12ef19c5d5fb592c6b962ffd5bb3dd87ad18512` |
| `System.map` (7.4M) | 见 `SHA256SUMS` |
| `config-6.18.67` (145K) | `8b3176f493b535acb93f987b8428a947b2669e2fb985960185309480aa92c61e` |
| `i915-dsi-v6.18.patch` (15879B) | `7a20633b2a032a2ae80cf3d110f6705c0e03da2d9adc811d6534a0bbd0cc13c0` |
| `modules/drivers/gpu/drm/i915/i915.ko` | `8b365083f6806dff41dc945bdafdaf0d0f25e38a3c3d77f2689a3c6a68378e31` |
| `SHA256SUMS` (40 项) | `sha256sum -c` / `shasum -a 256 -c` 全 OK |
| `aos-kernel-bundle-strict.tar.xz` (28M) | `d1c9ef3c1295d9de43b9cd598e460f1ddcfcaa289ed6e72d432d40871b6c371c` |

其余内容：`config.min`、`verify-config.sh`、`BUILD-INFO.txt`、`logs/`（mrproper / genconfig / verify-config /
strict-build 全量日志 + build.meta）、`modules/`（24 个 `.ko` + `modules.order` / `modules.builtin` /
`modules.builtin.modinfo`，保留相对路径，可直接铺到 `/lib/modules/6.18.67/` 后 `depmod -a 6.18.67`）。

---

## 8. 完整命令日志（按序摘要）

```sh
# A. 接入与查证
ssh -p 2222 -i ~/.ssh/id_ed25519 ubuntu@192.168.31.164 '...'        # VM_OK, 5.15.0-208-generic
WebFetch kernel.org/doc/html/latest/kbuild/{kbuild,makefiles}.html    # CC/HOSTCC/CROSS_COMPILE 一手依据
grep -nE '^(CC|HOSTCC|LD|AR)[[:space:]]*=[^ ]' Makefile              # 530: CC=$(CROSS_COMPILE)gcc 等

# B. 配置同步
scp -P 2222 -i ~/.ssh/id_ed25519 .../packages/linux/{config.min,verify-config.sh} \
  ubuntu@192.168.31.164:~/kernel-build/pkg/
sha256sum config.min verify-config.sh                                # 00075b0e... / 2b8cc86c...

# C. 编译器与补丁
$BASE/cross2/bin/x86_64-unknown-linux-gnu-gcc --version              # GCC 15.2.0
$BASE/cross2/bin/x86_64-unknown-linux-gnu-ld --version               # GNU ld 2.41
cd ~/kernel-build/src/linux-6.18.67
patch -p1 --dry-run -R < ~/kernel-build/aos-i915-v6.18.diff          # rc=0, 5 files, 已应用
scp .../0001-drm-i915-dsi-preserve-firmware-display-state-on-Huaw-v6.18.patch \
  ubuntu@192.168.31.164:/tmp/canonical-i915.patch
sha256sum /tmp/canonical-i915.patch                                  # 7a20633b...
awk '/^--- a\//{p=1} p' /tmp/canonical-i915.patch > /tmp/canon-body.diff
diff -q /tmp/canon-body.diff ~/kernel-build/aos-i915-v6.18.diff      # PATCH_BODIES_IDENTICAL

# D. 工具链方案验证（避免污染 host 工具）
$BASE/cross2/bin/x86_64-unknown-linux-gnu-gcc -B$BASE/cross2/bin/ -print-prog-name=as   # → cross2/bin/as
PATH=$BASE/cross2/bin:$PATH /usr/bin/gcc -o /tmp/hosttest /tmp/t.c   # FAILED: LTO plugin Exec format error
/usr/bin/gcc -o /tmp/hosttest2 /tmp/t.c                              # HOST_OK（不改 PATH）

# E. 清树 + 配置
export CROSS_COMPILE=$BASE/cross2/bin/x86_64-unknown-linux-gnu-
export KCFLAGS="-B$BASE/cross2/bin/"
make mrproper
~/kernel-build/pkg/gen-config.sh .
~/kernel-build/pkg/verify-config.sh .config                          # 36 ok / 0 FAIL
grep -E '^CONFIG_(CC_VERSION_TEXT|GCC_VERSION|LD_VERSION)=' .config  # 15.2.0 / 150200 / 24100

# F. 编译
make -j8 bzImage modules > /tmp/aos-strict-build.log 2>&1            # rc=0, 816s, 0 error

# G. 验收
~/kernel-build/pkg/verify-config.sh --ikconfig arch/x86/boot/bzImage # 全绿
scripts/extract-ikconfig arch/x86/boot/bzImage | grep -E '^CONFIG_...='
readelf -p .comment vmlinux                                          # GCC: (GNU) 15.2.0
for f in $(find . -name '*.ko'); do readelf -p .comment $f | grep 11.4.0 && echo STALE; done
modinfo drivers/gpu/drm/i915/i915.ko | grep vermagic                 # 6.18.67 SMP preempt mod_unload
grep -a -o 'Huawei DRR-WXX' drivers/gpu/drm/i915/i915.ko | wc -l      # 11

# H. 打包 + 校验 + 回传
tar -cJf aos-kernel-bundle-strict.tar.xz aos-kernel-bundle-strict
sha256sum aos-kernel-bundle-strict.tar.xz                            # d1c9ef3c...
scp -P 2222 .../aos-kernel-bundle-strict.tar.xz ~/Documents/aos/build/packages/linux/
tar -xJf aos-kernel-bundle-strict.tar.xz
(cd aos-kernel-bundle-strict && shasum -a 256 -c SHA256SUMS)         # 全 OK
```

---

## 9. 卡点与遗留

1. **已解决**：VM 上补丁文件与权威版本 sha 不同 → 证明仅为 git-format 前言差异，补丁体逐字节相同；打包用权威版本。
2. **已解决**：朴素 PATH 前缀破坏宿主 gcc → 改用 `KCFLAGS=-B...`，目标/宿主工具链各自正确。
3. **已解决**：旧树含宿主 gcc 11.4 产物 → `make mrproper` 全清后重建，`.comment` 与全模块扫描证明无残留。
4. **UNVERIFIED**：真机引导、Wi-Fi、DSI 屏幕点亮未测——按红线不碰 192.168.31.113。
5. **UNVERIFIED**：本任务只证明 P4 产物由严格链生成；P1–P3 的从 hex0 起点审计未在本任务重做。
6. `HOSTCC=gcc` 11.4.0 仍用于编译 kconfig/objtool 等 host 工具（官方允许，不进 vmlinux/.ko），
   因此不应表述为「构建全程零宿主 gcc」；应表述为「内核目标代码与模块全部由严格链 GCC 15.2.0 生成」。

---

IS_PASS: YES（编译 rc=0；严格链 `.comment` 唯一；配置双通道全绿；24 模块零污染；锚点 11；SHA256 闭环完整）
