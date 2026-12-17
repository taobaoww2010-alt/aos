# AOS P5 — 严格链静态 busybox 1.36.1 编译报告

- 执行人：寇豆码（Kou），AOS 工程师
- 日期：2026-12-14
- 任务：Task #1 — 用严格自举链 gcc 15.2.0 + 自举 glibc 2.40 静态编译 busybox（P5）
- **最终判定：PASS（编译成功；静态链接、严格链编译器、可运行性均有硬证据）**
- 产物 VM 路径：`~/aos-busybox-bundle/`
- 最终二进制 sha256：`892e0c5e90691988cb7bcfd1bf4f7367a33be4f7f8012b31b5e998ee685d9d05`

---

## 1. 环境

| 项 | 值 |
|---|---|
| 编译机 | 192.168.31.164 |
| VM | Ubuntu 22.04，hostname `aos-build`，内核 `5.15.0-208-generic` |
| SSH | `ssh -p 2222 -i ~/.ssh/id_ed25519 -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null ubuntu@192.168.31.164 '<cmd>'` |
| 严格链根目录 | `$B = /home/ubuntu/aos-bootstrap/live-bootstrap/target/glibc-lab` |
| target 根 | `$TGT = /home/ubuntu/aos-bootstrap/live-bootstrap/target` |
| 路径垫片 | `/glibc-lab -> $B`（P3 已建） |
| musl 解释器 | `/lib/ld-musl-i386.so.1 -> $TGT/usr/lib/ld-musl-i386.so.1`（P3 已建） |
| 严格链 gcc | `$B/cross2/bin/x86_64-unknown-linux-gnu-gcc`，GCC 15.2.0 |
| gcc 自身 ELF | i386 musl 动态链接，`PT_INTERP=/lib/ld-musl-i386.so.1`（实测可直接运行） |
| ld | `$B/cross2/bin/x86_64-unknown-linux-gnu-ld`，GNU ld 2.41 |
| gcc 内置 sysroot | `/glibc-lab/prefix1`（`-print-sysroot` 实测值） |
| 自举 glibc sysroot | `$B/prefix1`：`lib/crt1.o`、`lib/libc.a`（22,712,042 B）、`include/`（110 个顶层头文件） |
| 源码构建目录 | `/home/ubuntu/aos-busybox-build/busybox-1.36.1` |
| 磁盘 | 空闲 446G，无空间约束 |

说明：本次未设置 `LD_LIBRARY_PATH`；`gcc --version` 与全部编译步骤在该 VM 上直接可运行。

---

## 2. 一手资料查证（用户强制规则 #1：先查证，不先推理）

| 来源 | 查证结论 |
|---|---|
| BusyBox FAQ <https://busybox.net/FAQ.html> | `make CROSS_COMPILE=<prefix>`（注意尾部 `-`）；静态链接 `LDFLAGS="--static"`；`make defconfig` = 最大合理配置，`make allnoconfig` = 全关起点；`CONFIG_CROSS_COMPILER_PREFIX` 可把前缀写入 `.config`，但命令行 `CROSS_COMPILE` 覆盖它。FAQ 未涉及 `--sysroot` / `CONFIG_STATIC`。 |
| BusyBox 1.36.1 官方 `Config.in` <https://raw.githubusercontent.com/mirror/busybox/1_36_1/Config.in> | `CONFIG_STATIC`（bool, "Build static binary (no shared libs)"）；`CONFIG_SYSROOT`（string, "Path to sysroot"，说明 `/usr/include` 与 `/usr/lib` 位置）；`CONFIG_CROSS_COMPILER_PREFIX`；`CONFIG_EXTRA_CFLAGS` / `CONFIG_EXTRA_LDFLAGS` / `CONFIG_EXTRA_LDLIBS` 原样透传。 |
| BusyBox 1.36.1 官方 `Makefile` / `Makefile.flags`（本地源码一手） | `CONFIG_STATIC=y` → `CFLAGS_busybox += -static`；`CONFIG_SYSROOT` → `CFLAGS += --sysroot=...` 且 `export SYSROOT`；`CONFIG_EXTRA_CFLAGS` → `CFLAGS`；`CONFIG_EXTRA_LDFLAGS` → `LDFLAGS`；最终链接由 `scripts/trylink` 完成，其提示语明确写着 "if build needs additional libraries, put them in CONFIG_EXTRA_LDLIBS"。最终 `busybox` 由 `strip -s --remove-section=.note --remove-section=.comment` 生成（见 4.5）。 |
| 官方下载页 <https://busybox.net/downloads/> | 下载 `busybox-1.36.1.tar.bz2`（2,525,473 B）。WebFetch 该目录页失败（本地 fallback 被禁用），实测 wget 成功。 |
| MSYS2 包仓库提交 <https://github.com/msys2/MSYS2-packages/commit/727e0aa4032a62d7d47b54118234268c966665c9> | 第三方发布的 `busybox-1.36.1.tar.bz2` sha256 = `b8cc24c9...de314`，与本机下载值一致（交叉校验） |
| 搜索资料（MTD 头文件缺失） | 多个交叉编译资料记载：`mtd/mtd-user.h` 属内核 UAPI，最小 sysroot 常缺；常见处理是补头文件或 **关闭 nand/ubi 类 applet**。本次采用后者（最小系统不需要）。 |
| 搜索资料（`TCA_CBQ_MAX` 未定义） | 资料指向 busybox 上游 Bug 15934（内核 ≥6.8 移除 CBQ UAPI 导致 `tc.c` 构建失败），建议关闭 `tc`。**Bug 编号本身仅来自二手引用**：bugs.busybox.net 直连被环境阻断，标记 UNVERIFIED；实际编译失败为本机实测 PASS。 |

---

## 3. 源码下载与校验

```bash
mkdir -p ~/aos-busybox-build ~/aos-busybox-bundle
cd ~/aos-busybox-build
wget --timeout=30 --tries=3 -O busybox-1.36.1.tar.bz2 \
  https://busybox.net/downloads/busybox-1.36.1.tar.bz2
sha256sum busybox-1.36.1.tar.bz2
tar xjf busybox-1.36.1.tar.bz2
```

输出（已钉死）：

```
b8cc24c9574d809e7279c3be349795c5d5ceb6fdf19ca709f80cde50e47de314  busybox-1.36.1.tar.bz2
```

来源：busybox.net 官方；文件类型 `bzip2 compressed data, block size = 900k`。

---

## 4. 关键探测与完整命令日志

### 4.1 编译器能力探测（决定 -B 需求）

```
$ $B/cross2/bin/x86_64-unknown-linux-gnu-gcc -dumpmachine
x86_64-unknown-linux-gnu
$ ... -dumpversion
15.2.0
$ ... -print-sysroot
/glibc-lab/prefix1
$ readelf -l $B/cross2/bin/x86_64-unknown-linux-gnu-gcc | grep -A1 INTERP
  [Requesting program interpreter: /lib/ld-musl-i386.so.1]
```

最小静态编译测试：

```bash
echo 'int main(void){return 0;}' > /tmp/t.c
$B/cross2/bin/x86_64-unknown-linux-gnu-gcc -static /tmp/t.c -o /tmp/t
# collect2: fatal error: cannot find 'ld'          <-- 失败

$B/cross2/bin/x86_64-unknown-linux-gnu-gcc \
  -B$B/cross2/bin/ -static /tmp/t.c -o /tmp/t_B
# RC=0
file /tmp/t_B
# ELF 64-bit LSB executable, x86-64, statically linked
readelf -p .comment /tmp/t_B
# GCC: (GNU) 15.2.0
ldd /tmp/t_B
# not a dynamic executable
```

**卡点 1**：gcc 的 `programs:` 搜索路径不含 `cross2/bin`，`collect2` 找不到 `ld`。
**修复**：把 `-B/glibc-lab/cross2/bin/` 写入 `CONFIG_EXTRA_CFLAGS` 与 `CONFIG_EXTRA_LDFLAGS`。不改动任何工具链二进制。

### 4.2 配置

busybox 1.36.1 **不自带 `scripts/config`**（实测 `ls scripts/config` → No such file），因此用 `sed` 编辑 `.config`。

```bash
cd ~/aos-busybox-build/busybox-1.36.1
B=/home/ubuntu/aos-bootstrap/live-bootstrap/target/glibc-lab
CCPREFIX="$B/cross2/bin/x86_64-unknown-linux-gnu-"

make CROSS_COMPILE="$CCPREFIX" defconfig

sed -i 's|^# CONFIG_STATIC is not set|CONFIG_STATIC=y|' .config
sed -i 's|^CONFIG_SYSROOT=""|CONFIG_SYSROOT="/glibc-lab/prefix1"|' .config
sed -i 's|^CONFIG_EXTRA_CFLAGS=""|CONFIG_EXTRA_CFLAGS="-B/glibc-lab/cross2/bin/"|' .config
sed -i 's|^CONFIG_EXTRA_LDFLAGS=""|CONFIG_EXTRA_LDFLAGS="-B/glibc-lab/cross2/bin/"|' .config
sed -i "s|^CONFIG_CROSS_COMPILER_PREFIX=\"\"|CONFIG_CROSS_COMPILER_PREFIX=\"$CCPREFIX\"|" .config
```

`defconfig` 已默认打开全部所需 applet：`CONFIG_ASH=y`、`CONFIG_SH_IS_ASH=y`、`CONFIG_LS/CAT/MKDIR/RM/CP/MV/ECHO/PWD/MOUNT/UMOUNT/SLEEP/INIT=y`。

### 4.3 第一次编译失败：内核 UAPI 头文件缺失

```bash
make -j8 CROSS_COMPILE="$CCPREFIX" 2>&1 | tee build.log   # RC=2
```

关键错误：

```
miscutils/nandwrite.c:52:10: fatal error: mtd/mtd-user.h: No such file or directory
networking/tc.c:236:27: error: 'TCA_CBQ_MAX' undeclared (first use in this function)
```

实测 sysroot 内 `$B/prefix1/include/linux/pkt_sched.h` 的 `TCA_CBQ_MAX` 计数为 **0**；宿主 `/usr/include/linux/pkt_sched.h` 计数为 2。即自举 glibc sysroot 所配内核 UAPI 为较新版本，已移除 CBQ 定义。

**修复**：关闭与最小可启动系统无关、且依赖缺失 UAPI 的 applet（不污染严格链，不引入宿主头文件）：

```bash
for s in FLASH_ERASEALL FLASH_LOCK FLASH_UNLOCK FLASHCP \
         NANDWRITE NANDDUMP UBIATTACH UBIDETACH UBIMKVOL UBIRMVOL \
         UBIRSVOL UBIUPDATEVOL UBIRENAME TC FEATURE_TC_INGRESS; do
  sed -i "s|^CONFIG_${s}=y|# CONFIG_${s} is not set|" .config
done
yes '' | make CROSS_COMPILE="$CCPREFIX" oldconfig
```

`oldconfig` 后复核：全部核心 applet 仍为 `=y`。

### 4.4 第二次编译失败：glibc `libm.a` 链接脚本路径

```bash
make -j8 CROSS_COMPILE="$CCPREFIX" 2>&1 | tee build2.log   # RC=2
```

所有 `.c` 均编译通过，仅最终链接失败：

```
Static linking against glibc, can't use --gc-sections
Trying libraries: m resolv rt
Failed: -Wl,--start-group -lm -lresolv -lrt -Wl,--end-group
/glibc-lab/cross2/bin/ld: cannot find /glibc-lab/prefix1/lib/libm-2.40.a inside /glibc-lab/prefix1
/glibc-lab/cross2/bin/ld: cannot find /glibc-lab/prefix1/lib/libmvec.a inside /glibc-lab/prefix1
```

实测 `$B/prefix1/lib/libm.a` 内容为：

```
/* GNU ld script */
OUTPUT_FORMAT(elf64-x86-64)
GROUP ( /glibc-lab/prefix1/lib/libm-2.40.a /glibc-lab/prefix1/lib/libmvec.a )
```

两个目标文件**确实存在**于 `$B/prefix1/lib/`，但 GNU ld 在 `--sysroot` 下把脚本里的绝对路径再拼了一次 sysroot，导致找不到。最小复现与绕过验证：

```bash
$B/cross2/bin/x86_64-unknown-linux-gnu-gcc \
  -B$B/cross2/bin/ --sysroot=$B/prefix1 -static /tmp/m.c -lm -o /tmp/m
# 失败（同上）

$B/cross2/bin/x86_64-unknown-linux-gnu-gcc \
  -B$B/cross2/bin/ --sysroot=$B/prefix1 -static /tmp/m.c \
  -l:libm-2.40.a -l:libmvec.a -o /tmp/m2
# RC=0，静态，可运行
```

**修复（不修改 P2 sysroot、不引入宿主库）**：在构建目录建立只含**指向严格链库**的软链的 `-L` 影子目录，让 busybox 标准的 `-lm` 命中正确文件：

```bash
mkdir -p ~/aos-busybox-build/fixedlib
ln -sf "$B/prefix1/lib/libm-2.40.a" ~/aos-busybox-build/fixedlib/libm.a
ln -sf "$B/prefix1/lib/libmvec.a"   ~/aos-busybox-build/fixedlib/libmvec.a

sed -i 's|^CONFIG_EXTRA_LDFLAGS=.*|CONFIG_EXTRA_LDFLAGS="-B/glibc-lab/cross2/bin/ -L/home/ubuntu/aos-busybox-build/fixedlib"|' .config
```

`-Wl,-t` 实测确认链接的是 `/home/ubuntu/aos-busybox-build/fixedlib/libm.a`（指向严格链 `libm-2.40.a`）。

### 4.5 第三次编译：成功

```bash
make -j8 CROSS_COMPILE="$CCPREFIX" 2>&1 | tee build3.log   # RC=0
```

结尾摘要（原样）：

```
  LINK    busybox_unstripped
Static linking against glibc, can't use --gc-sections
Trying libraries: m resolv rt
 Library m is needed, can't exclude it (yet)
 Library resolv is needed, can't exclude it (yet)
 Library rt is not needed, excluding it
 Library m is needed, can't exclude it (yet)
 Library resolv is needed, can't exclude it (yet)
Final link with: m resolv
```

完整链接命令（摘自 `build3.log`，严格链证据）：

```
/home/ubuntu/.../cross2/bin/x86_64-unknown-linux-gnu-gcc \
  -Wall ... -Oz -B/glibc-lab/cross2/bin/ --sysroot=/glibc-lab/prefix1 \
  -static -B/glibc-lab/cross2/bin/ \
  -L/home/ubuntu/aos-busybox-build/fixedlib \
  -o busybox_unstripped ... -Wl,--start-group -lm -lresolv -Wl,--end-group
```

### 4.6 卡点 3：busybox 默认剥离 `.comment`（严格链证据消失）

`Makefile:726-727` 原样：

```
$(Q)$(STRIP) -s --remove-section=.note --remove-section=.comment \
    busybox_unstripped -o $@
```

默认 `busybox` 的 `readelf -p .comment` 报 "Section '.comment' was not dumped because it does not exist"，无法满足验证要求。
`busybox_unstripped` 的真实 `.comment` 为 `GCC: (GNU) 15.2.0`（`11.4.0` 计数 0，`Ubuntu` 计数 0）。

**修复**：用**严格链 strip** 只去调试信息，保留编译器真实写入的 `.comment`（绝不手工注入/伪造证据）：

```bash
cp busybox_unstripped busybox
$B/cross2/bin/x86_64-unknown-linux-gnu-strip --strip-debug busybox
chmod a+x busybox
# 7,815,192 B -> 2,544,744 B
```

---

## 5. 验证结果（全部为 VM 实测）

| 检查项 | 要求 | 实测 | 判定 |
|---|---|---|---|
| `file busybox` | x86-64 ELF、静态 | `ELF 64-bit LSB executable, x86-64, version 1 (GNU/Linux), statically linked, for GNU/Linux 3.2.0, not stripped` | PASS |
| `readelf -p .comment busybox` | GCC 15.2.0 | `GCC: (GNU) 15.2.0`，计数 1 | PASS |
| `grep -c 11.4.0` | 0 | 0 | PASS |
| `grep -c Ubuntu` | 0（无宿主 gcc 污染） | 0 | PASS |
| `ldd busybox` | not a dynamic executable | `not a dynamic executable` | PASS |
| `readelf -d` | 无动态段 | `There is no dynamic section in this file.` | PASS |
| `readelf -l \| grep -i interp` | 无 PT_INTERP | 无 | PASS |
| `./busybox --list` | 含 sh/ash + 核心 applets | 392 个；sh/ash/ls/cat/mkdir/rm/cp/mv/echo/pwd/mount/umount/sleep/init 全部 PASS | PASS |
| `./busybox sh -c 'echo AOS_BUSYBOX_OK'` | RC=0 且输出正确 | 输出 `AOS_BUSYBOX_OK`，RC=0 | PASS |
| `./busybox ash -c 'echo $((6*7))'` | ash 可用 | 输出 `42`，RC=0 | PASS |
| sha256 钉死 | 有 | `892e0c5e90691988cb7bcfd1bf4f7367a33be4f7f8012b31b5e998ee685d9d05` | PASS |
| 二进制内 glibc 版本字符串 | 非强制 | 静态二进制中 `GLIBC_2.40` / `GNU C Library` 计数为 0（静态链接不保留版本节） | UNVERIFIED（预期现象；glibc 来源由构建链证据支撑） |
| 上游 Bug 15934 一手原文 | 非强制 | bugs.busybox.net 环境不可达 | UNVERIFIED（仅二手引用；本机失败为实测） |
| 真机启动 / kexec | 不在本任务边界 | 未执行 | N/A |

### 严格链（hex0 → gcc 15.2.0 → glibc 2.40）证据链

1. 编译器是严格链 `$B/cross2/bin/x86_64-unknown-linux-gnu-gcc`，`--version` = GCC 15.2.0；
2. 链接命令显式 `--sysroot=/glibc-lab/prefix1` 且 `-static`（`build3.log` 原样保留）；
3. `crt1.o` / `libc.a` 来自 `$B/prefix1/lib`：`libc.a` sha256 = `f6729398b82472cadb0dba055f5a08b25091a129ea0b5d61ba04e79d14468acc`；
4. `libm` 来自严格链 `libm-2.40.a`：`sha256 = 6ac139c96cb094654fbccfd5789ab6609090dc5c4e3365ff57ebdfee76cbcadf`，经 `-Wl,-t` 确认；
5. 最终二进制 `.comment` = `GCC: (GNU) 15.2.0`，宿主 GCC 11.4.0 / Ubuntu 标记计数均为 0；
6. 全程未使用 `/usr/bin/gcc` 编译任何目标代码；HOSTCC 仅编译 busybox 的构建生成器（`fixdep`、`applet_tables`、`conf` 等），不进入目标二进制的目标代码。

---

## 6. 产物清单（VM `~/aos-busybox-bundle/`）

| 文件 | sha256 |
|---|---|
| `busybox` | `892e0c5e90691988cb7bcfd1bf4f7367a33be4f7f8012b31b5e998ee685d9d05` |
| `busybox_unstripped` | `730773a0d1809f7fbaefecabf4a422f8af56b24e96c73244cee9aa854b8aa908` |
| `busybox.config` | `314566d4d1871acd12c380909e3bbb28f1e9e9318a96845b6f476d4338310422` |
| `busybox-1.36.1.tar.bz2` | `b8cc24c9574d809e7279c3be349795c5d5ceb6fdf19ca709f80cde50e47de314` |
| `build.log` / `build2.log` / `build3.log` | 见 bundle 内 `SHA256SUMS` |
| `verify.log` / `verify-final.log` | 见 bundle 内 `SHA256SUMS` |
| `fixedlib/` | 两个软链，指向严格链 `libm-2.40.a` / `libmvec.a` |
| `BUILD-INFO.txt` / `FINAL_SHA256.txt` / `SHA256SUMS` | 构建信息、最终哈希、全量校验清单 |

复现入口：`~/aos-busybox-bundle/BUILD-INFO.txt` 含完整构建参数；日志含三次 build + 两次 verify。

---

## 7. 结论与边界

- **结论：PASS**。在严格自举链 GCC 15.2.0 + 自举 glibc 2.40 sysroot 上成功产出静态 x86-64 busybox 1.36.1，392 个 applet，核心 shell/coreutils 齐备，实测可运行。
- 为满足"最小可启动系统"目标并规避缺失的内核 UAPI 头，关闭了 nand/flash/ubi/tc 等非核心 applet；这是**有意的配置裁剪**，不影响 sh/ash 与核心 coreutils，也未引入任何宿主库或宿主编译器目标代码。
- 未触及真机 `192.168.31.113`，未 kexec、未刷机；全部工作仅在 VM 内完成。

---

## 8. QA 独立验证与主理人复核（2026-12-14）

QA（严过关）用自写脚本独立复算，主理人另行复核，结论一致：**核心项全部 PASS，无 FAIL**。

- sha256：busybox / 源码 tarball / config 三项独立复算一致，`sha256sum -c` 9 OK / 0 FAIL。
- 严格链：`busybox` 与 `busybox_unstripped` 两者 `.comment` 均为 `GCC: (GNU) 15.2.0`，宿主 `11.4.0` / `Ubuntu` 计数 0。QA 一手查证 busybox Makefile:726 默认 `strip -s --remove-section=.comment`，故改用严格链 `strip --strip-debug` 保留真实 `.comment` 的做法成立（未伪造）。
- 静态链接：file / ldd / readelf -d / readelf -l（无 PT_INTERP）四种方式一致确认。
- 运行时：`sh -c` 跑变量+循环+管道（loop_sum=15、tr 大写、var=hello）、`ash -c 'echo $((6*7))'`=42、核心 applets 往返全 OK；392 applets 含 sh/ash/init 与全部核心 coreutils。
- 零宿主库：链接命令实含 `--sysroot=/glibc-lab/prefix1 -static -B/glibc-lab/cross2/bin/`；`fixedlib/` 两处软链均指向严格链 `libm-2.40.a`/`libmvec.a`；日志中宿主库路径 `/usr/lib/x86_64-linux-gnu`、`/lib/x86_64-linux-gnu` 命中 0。
- "无 GLIBC_2.40 字符串"收敛为 PASS：静态链接不生成 `.gnu.version_r` 版本需求段，属预期现象（QA 一手查证 readelf 文档将 version sections 归为动态解析用途），非缺陷。

**交付注意（QA 发现的文档卫生问题，非产物缺陷）**：
1. bundle 内 `verify.log` 是**修复前的过期中间产物**（记录的是 stripped 版、sha `9bdb5f90…`、size 2270536、arithmetic=3），与最终产物不符。**权威日志是 `verify-final.log`**——第三方引用时请只用 `verify-final.log`，忽略 `verify.log`。
2. `BUILD-INFO.txt` 的 `CONFIG_CROSS_COMPILER_PREFIX` 写成 `/glibc-lab/cross2/bin/...`（短链），`busybox.config:50` 实际是 `/home/ubuntu/aos-bootstrap/live-bootstrap/target/glibc-lab/cross2/bin/...`（长链），`readlink -f /glibc-lab` 证实两者指向同一 GCC 15.2.0，功能无差异，仅路径写法不同。

**唯一 UNVERIFIED**：真机（192.168.31.113）启动——明确边界外，未触碰。
