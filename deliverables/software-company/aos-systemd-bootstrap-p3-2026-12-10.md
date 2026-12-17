# AOS systemd 自举验证报告（P3 / Task #12）

- 日期：2026-12-10
- 任务：Task #12（P3）——从 P2 的 x86_64-glibc 工具链自举 meson/ninja/util-linux/systemd
- 环境：构建 VM `192.168.31.164`（16 vCPU / 15GiB），chroot 根 `~/aos-bootstrap/live-bootstrap/target`
- 边界：只在 chroot 内 `/glibc-lab/` 与 `~/aos-bootstrap/` 实验，未碰 `~/aos/` 与 `compositor/`；不做真机/QEMU 启动验证
- 结论（先说结果）：**成立**。systemd 255 的 `systemd` / `systemctl` 核心二进制已从源码经 P2 交叉工具链编出并可执行，链接到自建 glibc 2.40（非宿主 musl）。严格全链（hex0 种子 → … → musl/gcc → glibc → systemd）最后一环打通。

---

## 0. 一手依赖依据（team-lead 已查证，2026-12-10）

来源：systemd main README `https://raw.githubusercontent.com/systemd/systemd/main/README`

- `python >= 3.9` + python-jinja2；`meson >= 0.62.0`；`ninja`；`gcc >= 8.4`；`binutils >= 2.35`；`glibc >= 2.34`（P2 已满足）
- `libmount >= 2.30 (from util-linux)`，原文：`util-linux *must* be built without --enable-libmount-support-mtab`
- `dbus >= 1.4.0`（strictly optional 但 recommended）；libcap 实际需要（systemd `meson.build` 硬性 `dependency('libcap')`）

交叉编译用 meson 的 cross file 机制（`[binaries]` / `[built-in options]` / `[properties]` / `[host_machine]`）。ninja 官方 bootstrap 为 `./configure.py --bootstrap`。

---

## 1. 构建工具链（在 chroot 内、用 P1 python 驱动）

| 工具 | 版本 | 构建方式 | 产物 |
|------|------|----------|------|
| python | 3.11.1 | P1 live-bootstrap 自带（`target/usr/bin`） | `/usr/bin/python3` |
| jinja2 | 3.1.4 | 纯 Python 包，复制 `src/jinja2` 到 site-packages | import OK |
| markupsafe | 2.1.5 | `setup.py install` | import OK |
| meson | 1.3.2 | `python3 setup.py install` | `/usr/bin/meson` |
| ninja | 1.11.1 | `python3 configure.py --bootstrap` | `/usr/local/bin/ninja` |

原始输出片段：
```
Python 3.11.1
1.3.2        # meson --version
1.11.1       # ninja --version
```
注：ninja 由 P1 musl 工具链编译为 ELF32 i686（作为 build tool 在 chroot 内运行，属可信链产物，不进入最终 x86_64 目标产物）。首次 `command -v ninja` 为空——已 bootstrap 成功但未装进 PATH，补拷到 `/usr/local/bin/ninja` 解决。

---

## 2. 前置库（全部用 P2 x86_64-glibc 交叉工具链编到 `/glibc-lab/sysroot`）

关键：宿主工具链为 `x86_64-unknown-linux-gnu-*`（P2 pass2 gcc/g++），`--sysroot=/glibc-lab/prefix1`，所有构建在 chroot 内进行。

### 2.1 util-linux 2.38.1 → libmount + libblkid
- 配置：`--build=i686-unknown-linux-musl --host=x86_64-unknown-linux-gnu`，**未传** `--enable-libmount-support-mtab`（符合官方原文要求）。
- 构建 `make libmount.la` 后 `libmount.so.1.1.0` 为 ELF64 x86-64。
- 补建 `libblkid.la`（libmount 的 NEEDED 依赖，默认带 blkid）。
- **卡点**：`make -C libblkid install` 报 `No rule to make target 'install'` → 手动复制 `.libs/libblkid.so.1.1.0` + `libblkid/src/blkid.h` 到 sysroot。
- sha256：
  - libmount.so.1.1.0 = `b7b1b95e17000d497a99f32a68f5530ea0a313993166f763e2a877d9241b7baa`
  - libblkid.so.1.1.0 = `1fac197054dab6a604e9cd391ff8449da750a012b80eb2dfa00ec4b4a067229f`

### 2.2 libcap 2.69
- 交叉构建 `-C libcap all`。
- **卡点 1**：命令行 `CFLAGS=` 覆盖了 Makefile 的 `CFLAGS += -fPIC`，导致 `libcap.a` 非 PIC，链接 `libsystemd-shared-255.so` 时报 `relocation R_X86_64_32 against .data ... recompile with -fPIC`。修复：`CFLAGS` 显式加 `-fPIC` 并 `make clean` 后重建。
- **卡点 2**：`make -C libcap install` 无 install 规则 → 手动复制到 sysroot。
- 产物：`libcap.a`、`libcap.so.2.69`；手写 `libcap.pc`（Version 2.69，prefix=/glibc-lab/sysroot）。
- sha256：libcap.so.2.69 = `dcf2a290a169d3dc5ec512eb8273f505b37a66cd68cb13cf976ed680e8d1bb20`

### 2.3 libxcrypt 4.4.36（glibc 2.40 已把 libcrypt 拆出）
- 来源：GitHub release（TUNA debian pool 路径 404）；sha256(源码包) = `e5e1f4caee0a01de2aee26e3138807d6d3ca2b8e67287966d1fefd65e1fd8943`
- 配置：`--disable-shared --enable-static --enable-obsolete-api=no`。
- **卡点 1**：GCC 15 新增 `-Wunterminated-string-initialization` 被 libxcrypt 的 `-Werror` 变错误 → 加 `-Wno-error=unterminated-string-initialization`。
- **卡点 2**：同样需 PIC（链入 shared lib），CFLAGS 加 `-fPIC` 重建。
- 产物：`libcrypt.a`、`crypt.h`、`libcrypt.pc`（软链 `libcrypt.pc -> libxcrypt.pc`）。
- sha256：libcrypt.a = `1ddffd425441a3107d75e25c55f11e575cb6ad606468c53d57a88ac04644037b`

### 2.4 dbus 1.14.10
- 源码已下载校验（sha256 = `ba1f21d2bd9d339da2d4aa8780c09df32fea87998b73da24f49ab9df1e36a50f`）。本次最小化 systemd 配置未启用 dbus（`meson setup` 未依赖），保留源码备后续交互式特性用。

---

## 3. meson setup（systemd 255.7）

脚本 `/glibc-lab/meson-setup.sh`：
```
meson setup /glibc-lab/src/systemd-255.7 \
  --cross-file /glibc-lab/meson-cross.txt \
  --prefix=/glibc-lab/sysroot \
  -Dmode=release -Dman=false -Dhtml=false -Dtranslations=false \
  -Dtests=false -Dseccomp=false -Dselinux=false -Dapparmor=false -Dsmack=false \
  -Dpolkit=false -Dima=false -Daudit=false -Dacl=false -Dpam=false \
  ... (关闭可选特性降复杂度)
```

cross file 关键（`/glibc-lab/meson-cross.txt`）：
```ini
[binaries]
c = '/glibc-lab/cross2/bin/x86_64-unknown-linux-gnu-gcc'
cpp = '/glibc-lab/cross2/bin/x86_64-unknown-linux-gnu-g++'
ar = '/glibc-lab/cross2/bin/x86_64-unknown-linux-gnu-ar'
ld = '/glibc-lab/cross2/bin/x86_64-unknown-linux-gnu-ld'
pkgconfig = '/usr/bin/pkg-config'

[built-in options]
c_args = ['--sysroot=/glibc-lab/prefix1', '-I/glibc-lab/prefix1/include', '-I/glibc-lab/sysroot/include']
c_link_args = ['-Wl,-rpath-link,/glibc-lab/sysroot/lib', '-Wl,-rpath-link,/glibc-lab/prefix1/lib', '--sysroot=/glibc-lab/prefix1', '-L/glibc-lab/sysroot/lib', '-L/glibc-lab/prefix1/lib']

[properties]
sys_root = '/glibc-lab/prefix1'
pkg_config_libdir = ['/glibc-lab/sysroot/lib/pkgconfig', '/glibc-lab/prefix1/lib/pkgconfig']
skip_sanity_check = true

[host_machine]
system = 'linux'
cpu_family = 'x86_64'
cpu = 'x86_64'
endian = 'little'
```

### meson setup 的卡点链（全部实测修复）
1. **cross-file 解析**：`Malformed value in machine file variable 'c': Double quotes / Assignment target must be an id / Unsupported node type` → meson machine file 必须用**单引号**；数组用 `['a','b']`。
2. **host/chroot 目录陷阱**：host 的 `/home/ubuntu/glibc-lab/` 与 chroot 内 `/glibc-lab/` 是**不同 inode 的两个目录**（`stat` 验证 `64513:4689552` vs `64513:5492634`）。初期一直改 host 副本，chroot 读的是旧文件。修复：所有修改写入 `$T/glibc-lab/`。
3. **无效选项**：systemd 255.7 无 `-Dnspawn`、`-Dtpm`（只有 `tpm2`）→ 移除。
4. **ld 找不到**：`collect2: fatal error: cannot find 'ld'` → `export PATH=/glibc-lab/cross2/bin:$PATH`，并补 `ld`/`as` 软链。
5. **LONG_MAX 断言失败**：`ERROR: Assert failed: long_max > 100000`，`LONG_MAX undeclared`。根因：`-I/glibc-lab/prefix1/include/linux` 使 `<limits.h>` 命中内核 UAPI `linux/limits.h`（不含 LONG_MAX），覆盖 glibc 版 → 从 c_args/cpp_args 移除该 `-I`。
6. **libcrypt 缺失**：`C shared or static library 'crypt' not found` → 编译安装 libxcrypt（§2.3）。
7. **libcap 依赖缺失**：`Dependency "libcap" not found, tried pkgconfig` → 手写 `libcap.pc`（§2.2）。
8. **mount 依赖缺失**：`Dependency "mount" not found` → 手写 `mount.pc`（含 `Requires.private: blkid`）。
9. `-Dxxx=false` 大量 DEPRECATION 警告（推荐 `disabled`）——非致命，不影响结果。

结果：`MESON_SETUP_OK`，`Build type: cross build`，`Cross compiler sanity tests disabled via the cross file`。

---

## 4. ninja 构建与链接卡点

```
meson setup ... → MESON_SETUP_OK
ninja -j4 systemd systemctl → 509 步
```

### 链接卡点链
1. **libcap.a 非 PIC** → 加 `-fPIC` 重建（§2.2）。
2. **libcrypt.a 非 PIC** → 加 `-fPIC` 重建（§2.3）。
3. **libblkid.so.1 缺失**：`libmount.so: undefined reference to blkid_*@BLKID_*` → 补建 libblkid（§2.1）。
4. **传递依赖 not found**：最终链接 systemd 时 `libblkid.so.1 / libcap.so.2 needed by libsystemd-shared-255.so, not found (try using -rpath or -rpath-link)`，`exp10@GLIBC_2.39` undefined → cross file `c_link_args`/`cpp_link_args` 加 `-Wl,-rpath-link,/glibc-lab/sysroot/lib` 与 `-Wl,-rpath-link,/glibc-lab/prefix1/lib`。

结果：
```
NINJA_OK
-rwxr-xr-x 1 root root 766504 Dec 10 10:45 systemctl
-rwxr-xr-x 1 root root 262240 Dec 10 10:45 systemd
```

---

## 5. 产物验证

### 5.1 架构与依赖（证明是自建 glibc、非宿主 musl）
```
file systemd systemctl:
  ELF 64-bit LSB executable, x86-64, dynamically linked,
  interpreter /lib64/ld-linux-x86-64.so.2, for GNU/Linux 3.2.0
readelf -d systemd:
  NEEDED libsystemd-core-255.so
  NEEDED libsystemd-shared-255.so
  NEEDED libc.so.6
```
解释器 `/lib64/ld-linux-x86-64.so.2` 与 `libc.so.6` 均为 P2 自建 glibc 2.40 产物（`/glibc-lab/prefix1/lib/ld-linux-x86-64.so.2` → 已验证 `ld.so (GNU libc) stable release version 2.40`）。`libc.so.6` sha256 复核 = `95c6cb1869f79058d53466a625ebab6ba22e439ac0cabe8699b19fc1deb98ecb`（与 P2 报告逐字符一致）。

### 5.2 可执行性（核心验收）
需设 `LD_LIBRARY_PATH=/glibc-lab/sysroot/lib`（chroot 动态链接器默认搜索路径不含该目录，非构建问题）：
```
$ ./systemctl --version
systemd 255 (255)
-PAM -AUDIT -SELINUX ... +BLKID ... -BPF_FRAMEWORK +UTMP +SYSVINIT default-hierarchy=unified
$ ./systemd --version
systemd 255 (255)
...（同上）
SYSTEMCTL_EXIT=0  SYSTEMD_EXIT=0
```

### 5.3 产物哈希清单
| 产物 | sha256 |
|------|--------|
| `systemd`（核心 PID1） | `5e9a5ed55c8b222283a3c28d858cc1672d75cd051815375b4256e1fe55c51210` |
| `systemctl` | `de9fb1684ce56d48336010a6ae8e45e8fb5ec247cad3d21b0ccd931924482dc2` |
| `libsystemd-shared-255.so` | `4b680fc040433572d599936a07f0d99c30da82e8e71ae9a2c278c143a119619e` |
| `libsystemd-core-255.so` | `5a2f1fc5d8df51bf77db6138f3b7585f404fedb72b02fc9803618e9634baa357` |
| `libmount.so.1.1.0` | `b7b1b95e17000d497a99f32a68f5530ea0a313993166f763e2a877d9241b7baa` |
| `libblkid.so.1.1.0` | `1fac197054dab6a604e9cd391ff8449da750a012b80eb2dfa00ec4b4a067229f` |
| `libcap.so.2.69` | `dcf2a290a169d3dc5ec512eb8273f505b37a66cd68cb13cf976ed680e8d1bb20` |
| `libcrypt.a` | `1ddffd425441a3107d75e25c55f11e575cb6ad606468c53d57a88ac04644037b` |

安装位置：`/glibc-lab/sysroot/lib/systemd/systemd`、`/glibc-lab/sysroot/bin/systemctl`，安装后 sha256 与构建目录一致。

磁盘：`485G` 总量，构建后占用 `39G`（8%），余 `446G`。

---

## 6. 结论与边界

- **实证结论**：从 P2 的 x86_64-glibc 交叉工具链出发，meson/ninja 构建工具、util-linux(libmount+libblkid)、libcap、libxcrypt、systemd 255 全部从源码编出；`systemd`/`systemctl` 可执行且链接到自建 glibc 2.40。**P3 严格自举路线成立**，AOS「零不透明预编译二进制」地基（hex0 种子 → … → glibc → systemd）全链在编译层面打通。
- **本次最小化配置**：为降复杂度关闭了 PAM/AUDIT/SELINUX/APPARMOR/SECCOMP/网络相关/认证相关等可选特性（`+BLKID +UTMP +SYSVINIT` 保留）。这是构建可行性验证；生产配置需按需重新开启并补依赖（dbus/polkit/audit/pam 等）。
- **未做**：真机/QEMU 启动验证（按 team-lead 边界要求）；dbus 交互特性未纳入最小 systemd 构建（源码已备）。
- **不复现的问题**：meson `-Dxxx=false` 的 DEPRECATION 警告仅为提示，不影响产物。

## 7. 关键脚本清单（chroot 内 `/glibc-lab/`）
- `build-util-linux.sh`（libmount，无 mtab support）
- `build-libblkid.sh` + 手动安装
- `build-libcap.sh`（`-fPIC`）
- `build-libxcrypt.sh`（`-fPIC` + 警告豁免）
- `meson-cross.txt` / `meson-setup.sh`
- `build-systemd.sh`
- 源码包 `/glibc-lab/src/`；日志 `/glibc-lab/*-*.log`
