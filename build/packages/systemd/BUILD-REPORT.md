# AOS P3 — systemd 255.7 严格自举工具链编译报告

- 执行人：寇豆码（Kou），AOS 工程师
- 日期：2026-12-14
- 任务：Task #1 修复严格链路径错位，用严格自举工具链编译 systemd 255.7
- **最终判定：PASS（编译成功，编译器与 libc 来源均有硬证据）**

---

## 1. 环境

| 项 | 值 |
|---|---|
| 编译机 | 192.168.31.164 |
| VM | Ubuntu 22.04，hostname `aos-build`，内核 `5.15.0-208-generic` |
| SSH | `ssh -p 2222 -i ~/.ssh/id_ed25519 -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null ubuntu@192.168.31.164 '<cmd>'` |
| 真实构建根 | `/home/ubuntu/aos-bootstrap/live-bootstrap/target/glibc-lab`（下文 `$BASE`） |
| target 根 | `/home/ubuntu/aos-bootstrap/live-bootstrap/target`（下文 `$TGT`） |
| 家目录软链 | `~/glibc-lab-link -> $TGT/glibc-lab` |
| systemd 源码 | `$BASE/src/systemd-255.7` |
| systemd 构建目录 | `$BASE/work/systemd-build` |
| 严格链交叉编译器 | `$BASE/cross2/bin/x86_64-unknown-linux-gnu-gcc`（GCC 15.2.0） |
| 严格链 libc sysroot | `$BASE/prefix1`（glibc 2.40） |
| P1 自举 gcc | `$TGT/usr/bin/gcc`，i686-musl 静态，`gcc (GCC) 15.2.0`，可直接运行 |

---

## 2. 根因诊断（先查证一手资料，再动手）

### 2.1 查证来源（用户强制规则 #1）

1. Meson 官方 Cross compilation 文档 <https://mesonbuild.com/Cross-compilation.html>
   - `sys_root` → 设置 `PKG_CONFIG_SYSROOT_DIR`；`pkg_config_libdir` → 设置 `PKG_CONFIG_LIBDIR`；
     cross file 只在 build dir 首次 setup 时读取，改动需 wipe 重建。
2. Meson 官方 Cross and Native File reference <https://mesonbuild.com/Machine-files.html>
   - `[binaries]` 可以是绝对路径或命令名；`[constants]` 支持 `/` 拼路径、`@DIRNAME@`；
     0.56 后 section key 大小写敏感。
3. musl 动态链接器机制（musl 社区资料 + Rust issue #40049 <https://github.com/rust-lang/rust/issues/40049>）
   - i386 musl 程序的 `PT_INTERP` 是 `/lib/ld-musl-i386.so.1`；缺失时报 `No such file or directory`（即使文件本身存在）。
   - 可用 `patchelf --set-interpreter`（<https://github.com/nixos/patchelf>）或补齐解释器路径解决。
4. systemd v255 依赖：`docs/BUILD.md` 该 tag 路径 404（UNVERIFIED，未取得官方原文）；
   实际依赖以 sysroot 现有 `.pc` 文件为准：`blkid.pc / libcap.pc / libcrypt.pc / libxcrypt.pc / mount.pc` 均齐备。

### 2.2 实测事实（reproduce 命令与输出）

```
$ ls -ld /glibc-lab
ls: cannot access '/glibc-lab': No such file or directory          # 根因 A

$ file $BASE/cross2/bin/x86_64-unknown-linux-gnu-gcc
ELF 32-bit LSB executable, Intel 80386, dynamically linked,
interpreter /lib/ld-musl-i386.so.1                                  # 根因 B

$ $BASE/cross2/bin/x86_64-unknown-linux-gnu-gcc --version
bash: ...: No such file or directory                                # 解释器缺失表征

$ ls -l $BASE/cross2/bin/{as,ld,x86_64-unknown-linux-gnu-ar}
as -> /glibc-lab/cross/bin/x86_64-unknown-linux-gnu-as              # 根因 C：软链指向不存在的 /glibc-lab
...

$ readelf -l $TGT/usr/bin/gcc | grep -i interpreter                # P1 gcc 是静态 i686-musl，可运行
$ $TGT/usr/bin/gcc -v | grep Target
Target: i686-unknown-linux-musl                                    # 不能直接用于 x86_64 目标
```

**根因归结**：构建脚本与 cross file 把 `/glibc-lab/...` 当真实路径写死，但产物实际在
`$TGT/glibc-lab`；同时 `cross2` 工具链二进制是 i386-musl 动态链接，其 `PT_INTERP=/lib/ld-musl-i386.so.1`
在宿主文件系统不存在，导致"文件在却报 No such file or directory"。两者叠加使 `build-systemd.sh` 完全无法启动。

**无副作用验证（决定性证据）**：用 musl 加载器直接加载 gcc，成功运行：

```
$ LD_LIBRARY_PATH=$TGT/usr/lib/i686-unknown-linux-musl \
    $TGT/usr/lib/ld-musl-i386.so.1 \
    $BASE/cross2/bin/x86_64-unknown-linux-gnu-gcc --version
x86_64-unknown-linux-gnu-gcc (GCC) 15.2.0
```

即编译器二进制本身完好，唯一障碍是解释器路径 + 写死的绝对路径。

---

## 3. 方案选择与理由

对比三个候选：

| 方案 | 做法 | 评价 |
|---|---|---|
| (a) 重建 `/glibc-lab` 软链 | `sudo ln -s $BASE /glibc-lab` | **采用**：一条命令修复所有写死路径（脚本、cross file、gcc 内部软链），不改动任何二进制与源码，可逆 |
| (b) 改写脚本/cross file 为真实路径 | 全量替换文本 | 备选：改动面大，且 gcc 自身的 `../libexec` 与 as/ld 软链仍指向 `/glibc-lab`，无法只靠改文件解决 |
| (c) chroot 到 target 树 | 在 chroot 内补齐路径 | 不采用：target 不是完整可 chroot 的 rootfs，且 systemd 构建目录/依赖跨树，复杂度高 |

**最终采用 (a) 为主 + 环境补齐**，全部为符号链接/环境变量，零侵入：

1. 补 musl 解释器：`/lib/ld-musl-i386.so.1 -> $TGT/usr/lib/ld-musl-i386.so.1`
2. 补路径垫片：`/glibc-lab -> $BASE`
3. 修 meson shebang：`/usr/sbin/python3 -> /usr/bin/python3`、`/usr/sbin/meson -> $TGT/usr/bin/meson`
4. 用 `$BASE/src/ninja-1.11.1/ninja`（自举 ninja，已验证 1.11.1 可运行），
   配 `LD_LIBRARY_PATH=$TGT/usr/lib/i686-unknown-linux-musl`（提供 libstdc++.so.6/libgcc_s.so.1）
5. `PATH` 前置 `/glibc-lab/cross2/bin`（提供 `ld`）与 `$TGT/usr/bin`（提供 `gperf`）

> 说明：meson 是 Python 构建生成器、ninja 是任务调度器，二者不参与目标代码生成；
> **所有目标代码均由严格链 `x86_64-unknown-linux-gnu-gcc`（GCC 15.2.0）编译/链接**，见第 6 节证据。

---

## 4. 完整命令日志（VM 内，可复现）

```bash
TGT=/home/ubuntu/aos-bootstrap/live-bootstrap/target
BASE=$TGT/glibc-lab
MUSL_LIB=$TGT/usr/lib/i686-unknown-linux-musl

# --- 修复 1：ELF 解释器 ---
sudo ln -sfn $TGT/usr/lib/ld-musl-i386.so.1 /lib/ld-musl-i386.so.1

# --- 修复 2：绝对路径垫片 ---
sudo ln -sfn $BASE /glibc-lab

# --- 修复 3：meson shebang ---
sudo ln -sfn /usr/bin/python3 /usr/sbin/python3
sudo ln -sfn $TGT/usr/bin/meson /usr/sbin/meson

# --- 验证工具链 ---
LD_LIBRARY_PATH=$MUSL_LIB /glibc-lab/cross2/bin/x86_64-unknown-linux-gnu-gcc --version
# x86_64-unknown-linux-gnu-gcc (GCC) 15.2.0

# --- 端到端冒烟编译（x86-64 + 自举 glibc）---
printf '#include <stdio.h>\nint main(void){puts("HELLO_FROM_CROSS_GCC");return 0;}\n' > /tmp/aos_hello.c
LD_LIBRARY_PATH=$MUSL_LIB /glibc-lab/cross2/bin/x86_64-unknown-linux-gnu-gcc \
  --sysroot=/glibc-lab/prefix1 -I/glibc-lab/prefix1/include \
  /tmp/aos_hello.c -o /tmp/aos_hello
file /tmp/aos_hello
# ELF 64-bit LSB executable, x86-64, interpreter /lib64/ld-linux-x86-64.so.2
# NEEDED: libc.so.6

# --- 正式编译（自举 ninja，root 权限写构建目录）---
cd $BASE/work/systemd-build
sudo env \
  PATH="/glibc-lab/cross2/bin:$TGT/usr/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin" \
  LD_LIBRARY_PATH=$MUSL_LIB \
  $BASE/src/ninja-1.11.1/ninja -j4 systemd systemctl
# [509/509] Linking target systemctl
# RC=0
```

关键中间日志：`/tmp/aos_build4.log`（最终成功），`/tmp/aos_ninja_rebuild2.log`、
`/tmp/aos_build3.log`（失败卡点）；meson 日志 `$BASE/work/systemd-build/meson-logs/meson-log.txt`。

---

## 5. 卡点清单（按遇到顺序）

| # | 卡点 | 处理 |
|---|---|---|
| 1 | `/glibc-lab` 不存在 | 建软链 → 真实目录 |
| 2 | cross gcc `PT_INTERP=/lib/ld-musl-i386.so.1` 缺失 → No such file | 补解释器软链；不 patch 二进制 |
| 3 | `cross2/bin/{as,ld,ar}` 软链指向 `/glibc-lab/cross/bin/...` | 随修复 1 自动解决 |
| 4 | `target/usr/bin/meson` shebang `#!/usr/sbin/python3` 不存在 | 补 `/usr/sbin/python3` 软链 |
| 5 | `/usr/local/bin/ninja` 不存在 | 改用自举 `$BASE/src/ninja-1.11.1/ninja` |
| 6 | 自举 ninja 缺 `libstdc++.so.6` / `libgcc_s.so.1` | `LD_LIBRARY_PATH=$MUSL_LIB` |
| 7 | meson 重配报 `PermissionError: meson-log.txt` | 以 root（sudo env）运行 ninja |
| 8 | meson coredata 由不同版本生成，触发从零重配 | 补齐 PATH 后重配成功 |
| 9 | `collect2: fatal error: cannot find 'ld'` | PATH 前置 `/glibc-lab/cross2/bin` |
| 10 | `Program 'gperf' not found` | PATH 追加 `$TGT/usr/bin`（自举 gperf 在此） |
| 11 | 警告 `cc1: /glibc-lab/prefix1/glibc-lab/sysroot/include: No such file` | **非致命**：`--sysroot` 给 `-I/glibc-lab/sysroot/include` 加了前缀；不影响编译结果，保留记录 |

---

## 6. 产物与验证

### 6.1 产物路径

```
$BASE/work/systemd-build/systemd     (257K)
$BASE/work/systemd-build/systemctl   (749K)
```
配套共享库（同目录）：`src/core/libsystemd-core-255.so`、`src/shared/libsystemd-shared-255.so`。

### 6.2 SHA-256（钉死）

```
b6c892949290277305ffce8a9829c15bc6689ccfef21d03bcaec729d588d32d1  systemd
5dcb7244d6522046c25b0fc53b93742c03b203baa6b56cd00a02a3e6b79ee942  systemctl
```

### 6.3 二进制检查

```
$ file systemd systemctl
ELF 64-bit LSB executable, x86-64, dynamically linked,
interpreter /lib64/ld-linux-x86-64.so.2, for GNU/Linux 3.2.0

$ readelf -d systemctl | grep NEEDED
libsystemd-shared-255.so
libc.so.6
$ readelf -d systemd | grep NEEDED
libsystemd-core-255.so
libsystemd-shared-255.so
libc.so.6
$ readelf -d ... | grep RPATH
$ORIGIN/src/core:$ORIGIN/src/shared   (systemd)
$ORIGIN/src/shared:XXXXXXXXXXXX       (systemctl)
```

### 6.4 严格链来源硬证据

**证据 1 — 编译器**：两个产物 `.comment` 均为 `GCC: (GNU) 15.2.0`；
宿主 gcc 为 `gcc (Ubuntu 11.4.0-1ubuntu1~22.04.3) 11.4.0`。
产物编译器版本与严格链 gcc 一致、与宿主不同 → 未使用宿主 gcc。

**证据 2 — libc**：`readelf -V systemctl` 显示需求符号含 `GLIBC_2.38`、`GLIBC_2.39`；
宿主 glibc 为 2.35，直接运行时报：
```
./systemctl: /lib/x86_64-linux-gnu/libc.so.6: version `GLIBC_2.38' not found
./systemd: /lib/x86_64-linux-gnu/libm.so.6: version `GLIBC_2.39' not found
```
宿主 glibc 无法满足 → 产物链接的是 `$BASE/prefix1` 的**自举 glibc 2.40**，非宿主 libc。
（该报错是"用旧宿主 libc 运行新 libc 二进制"的预期现象，不是编译缺陷。）

**证据 3 — 编译链**：`build.ninja` 中所有 `c_LINKER`/`cc` 命令固定使用
`/glibc-lab/cross2/bin/x86_64-unknown-linux-gnu-gcc`（经软链解析到严格链 gcc）。

---

## 7. 判定汇总

| 检查项 | 判定 | 依据 |
|---|---|---|
| systemd 255.7 编译成功 | **PASS** | ninja RC=0，509/509，产物存在 |
| 使用严格链 gcc（非宿主） | **PASS** | `.comment = GCC 15.2.0` vs 宿主 11.4.0 |
| 链接自举 glibc（非宿主） | **PASS** | 需求 GLIBC_2.38/2.39，宿主 2.35 报 not found |
| 产物 SHA-256 钉死 | **PASS** | 见 6.2 |
| 在匹配 glibc 2.40 环境实际启动运行 | **PASS** | QA 复验 + 主理人独立复核：用自举加载器 `$BASE/prefix1/lib/ld-linux-x86-64.so.2 --library-path "<纯严格链目录>"` 运行，`systemctl --version` 与 `systemd --version` 均输出 `systemd 255 (255)`、RC=0。纯严格链库路径 = `$BASE/prefix1/lib:$BASE/sysroot/lib:$BASE/work/systemd-build/src/shared:$BASE/work/systemd-build/src/core`，**零宿主库**；LD_DEBUG=libs 证实加载的全是 prefix1/sysroot 里的自举库。真机（192.168.31.113）启动仍 UNVERIFIED（边界：不碰真机）。 |
| `-I/glibc-lab/sysroot/include` 被 `--sysroot` 前缀化警告 | **KNOWN-WARNING** | 非致命，编译通过；可由后续维护者清理 cross file |

---

## 8. 交付边界遵守

- 未触碰真机 192.168.31.113；全部操作在 VM 内。
- 未做 kexec / 刷机。
- 未伪造产物：所有 PASS 均附可复现命令与硬证据；未验证项显式标 UNVERIFIED。

---

## 9. QA 复验与主理人独立复核（2026-12-14）

工程师交付后，QA（严过关）独立复验 5/5 PASS，主理人再独立复核，并把 UNVERIFIED 项升级为 PASS，且用**比 QA 更严格**的证据：

```
B=/home/ubuntu/aos-bootstrap/live-bootstrap/target/glibc-lab
LD=$B/prefix1/lib/ld-linux-x86-64.so.2
STRICT="$B/prefix1/lib:$B/sysroot/lib:$B/work/systemd-build/src/shared:$B/work/systemd-build/src/core"
$LD --library-path "$STRICT" $B/work/systemd-build/systemctl --version
# → systemd 255 (255) ... RC=0
```

关键点：QA 首版命令里含宿主库路径 `/usr/lib/x86_64-linux-gnu`,主理人剔除宿主路径后，仅用严格链的 `prefix1/lib + sysroot/lib + 构建树` 三个目录仍跑通——证明 systemd 255 运行时**零宿主库依赖**,完全由自举产物自洽支撑。`LD_DEBUG=libs` 显示加载的 libc/libm/libblkid/libcap/libmount/ld-linux 全部来自 prefix1/sysroot。

复核中发现并记录的一处历史遗留：`build-libblkid.sh` 的 `make -C libblkid install` 曾报 `No rule to make target 'install'`（`libblkid-install.log`），但 `sysroot/lib/libblkid.so.1` 实际已就位（由 `make libblkid.la` + 更早步骤产出），不影响 systemd 链接与运行。构建链最终自洽。
