# AOS P8 · D1=B 路线工程可行性摸底（只读研究）— 2026-12-17

## 0. 边界与口径

- 本文是**只读预检（preflight）**：未改任何源码/产物/VM/真机，未联网安装任何包。一手原文通过 `curl` 抓取到 `/tmp` 后只读核验，抓取对象均为官方上游（GitHub raw、LLVM.org、kernel.org mirror、sourceware.org、cmake.org）。
- 背景：老道已拍板 D1=B——不满足于只开内核 BPF 两项，要连 systemd `bpf-framework`（`-Dbpf-framework=enabled`）一起上，以换取 `DeviceAllow=` / `IPAddressDeny=` / `SocketBindAllow=/Deny=` 单元级沙箱。代价是要在严格链内自建 `libbpf≥1.0 + clang≥10 + bpftool + llvm-strip` 整条新链。本文回答：**这条链能否 100% 从源码自举，代价是什么。**
- 标记约定（沿用 P8 规划报告）：
  - 【仓库事实】本机 `/Users/amyyu12/Documents/aos` 内可直接核验的文件内容，附路径。
  - 【事实+URL】官方仓库/文档一手资料，附 URL 与逐字引用。
  - 【推断】基于一手事实的工程判断，非已验证结论。
  - 【未证实】目标资料被反爬/404/条件缺失，未取得一手原文，已附尝试 URL。
- 前置说明：架构师报告 `p8-plan-2026-12-16.md` 第 2.3 节已列出版本门，但其结论（D1=A）已被否决。本文是其【未证实】项的补证与 D1=B 路线的可行性摸底，不重复已证内容。

---

## 1. 结论速览

**总判定：D1=B 在"完全开源可控"口径下【技术上不存在硬阻断】——全链皆为 FLOSS、可从源码构建、无二进制 blob 强制依赖；GCC 15.2.0 满足 LLVM 官方宿主门槛。但它不是"加一两个包"，而是【可解但昂贵】：至少新增 8 类源码树（其中 CMake + Python + LLVM/Clang 是三棵大型自举树），磁盘与编译时间量级跃升，预计 12–25 人天。**

| 组件 | 版本门（systemd v255 要求） | 严格链现状 | 自举可行性 | 许可证（一手） |
|---|---|---|---|---|
| **libbpf** | clang 路径 `≥0.1.0` / gcc 路径 `≥1.0.0`；最新 release **v1.8.0**（master 1.9.0-dev） | 无 | ✅ 可自举，宿主 GCC 即可编 | `BSD-2-Clause OR LGPL-2.1-only` |
| **libelf (elfutils)** | libbpf 内部依赖，必须 | 无 | ✅ 可自举 | 库 `LGPLv3+`（elfutils NEWS 官方） |
| **zlib** | libbpf/bpftool 链接 `-lz`，LLVM `≥1.2.3.4` | 无 | ✅ 可自举 | zlib license |
| **libcrypto (OpenSSL)** | bpftool `LIBS` 含 `-lcrypto` | 无（严格链无 OpenSSL） | ✅ 可自举 | Apache-2.0 |
| **clang** | `≥10.0.0`（或作为宿主 CC 复用） | 无 | ✅ 可自举；须用宿主 C++ 编译器引导 | `Apache-2.0 WITH LLVM-exception` |
| **llvm-strip** | `≥10.0.0` | 无 | ✅ 随 LLVM 树产出 | 同上 |
| **bpftool** | gcc 路径 `≥7.0.0`；clang 路径先 `≥5.13.0`、回退 `≥5.6.0` | 无 | ✅ 内核树 `tools/bpf/bpftool` 内建 | `GPL-2.0-only OR BSD-2-Clause` |
| **CMake** | LLVM `≥3.31.0`（新前置） | 无 | ✅ 可自举（但需 ccache/自举） | BSD-3-Clause |
| **Python** | LLVM `≥3.8` + PyYAML `≥5.1`（新前置） | 无 | ✅ 可自举（又一棵树） | PSF-2.0 / PyYAML MIT |
| **Ninja / GNU Make** | LLVM 构建生成器 | Ninja 仅日志，无工具 | ✅ 可自举 | Apache-2.0 / GPL |
| **内核 BPF** | `BPF_SYSCALL=y` + `CGROUP_BPF=y` | `BPF_SYSCALL` 未开 | ✅ 纯 Kconfig | GPL-2.0 |

**一句话给老道**：能上，但 D1=B 的真实成本不是"BPF 两项配置"，而是"把 clang/LLVM 这头大象+CMake+Python 一起请进严格链"。若目标只是单元级沙箱且时间/磁盘敏感，请重新审视 D1=A；若坚持完全自主的 BPF 沙箱，则按第 6 节顺序分阶段实施，且**第一阶段应先做"用 GCC 15.2.0 bootstrap clang"的最小可行验证**，再决定是否全量推进。

---

## 2. 逐项一手查证

### 2.1 systemd v255 `bpf-framework` 完整依赖链

【事实+URL】`meson_options.txt`（https://raw.githubusercontent.com/systemd/systemd/v255/meson_options.txt ）第 513–516 行逐字：

```meson
option('bpf-compiler', type : 'combo', choices : ['clang', 'gcc'],
    description: 'compiler used to build BPF programs')
option('bpf-framework', type : 'feature', deprecated : { 'true' : 'enabled', 'false' : 'disabled' },
    description: 'build BPF programs from source code in restricted C')
```

- `bpf-compiler` 是 `combo` 且**未写死默认值**（上游默认取 `choices` 首项 `clang`）；AOS 现网 `build/strict-base/systemd-options.txt:120-121` 显示 `bpf-framework = disabled` / `bpf-compiler = disabled`（该选项在旧配置里被显式关掉）。
- 注意一个**反直觉点**（逐字证据）：`bpf-compiler=gcc` 对 libbpf 的要求**更严**（`≥1.0.0`），而 `clang` 路径只要 `≥0.1.0`。原因见 2.1.3——gcc 路径用 `bpftool gen object` 做 strip，需要新 bpftool 与新 libbpf。

#### 2.1.1 libbpf 版本门

【事实+URL】`meson.build`（https://raw.githubusercontent.com/systemd/systemd/v255/meson.build ）第 1043–1051 行逐字：

```meson
bpf_framework = get_option('bpf-framework')
bpf_compiler = get_option('bpf-compiler')
libbpf = dependency('libbpf',
                    required : bpf_framework,
                    version : bpf_compiler == 'gcc' ? '>= 1.0.0' : '>= 0.1.0')
conf.set10('HAVE_LIBBPF', libbpf.found())

if not libbpf.found()
        conf.set10('BPF_FRAMEWORK', false)
```

#### 2.1.2 编译器门：clang 与 bpf-gcc

【事实+URL】同上 `meson.build` 第 1059–1085 行逐字：

```meson
        if bpf_compiler == 'clang'
                # Support 'versioned' clang/llvm-strip binaries, as seen on Debian/Ubuntu
                # (like clang-10/llvm-strip-10)
                if meson.is_cross_build() or cc.get_id() != 'clang' or cc.cmd_array()[0].contains('afl-clang') or cc.cmd_array()[0].contains('hfuzz-clang')
                        r = find_program('clang',
                                         required : bpf_framework,
                                         version : '>= 10.0.0')
                        clang_found = r.found()
                        if clang_found
                                clang = r.full_path()
                        endif
                else
                        clang_found = true
                        clang = cc.cmd_array()
                endif

                if clang_found
                        # Check if 'clang -target bpf' is supported.
                        clang_supports_bpf = run_command(clang, '-target', 'bpf', '--print-supported-cpus', check : false).returncode() == 0
                endif
        elif bpf_compiler == 'gcc'
                bpf_gcc = find_program('bpf-gcc',
                                       'bpf-none-gcc',
                                       required : true,
                                       version : '>= 13.1.0')
                bpf_gcc_found = bpf_gcc.found()
        endif
```

关键判定：
- clang 门是 `≥10.0.0`，且**必须支持 `clang -target bpf`**（这是 BPF 后端，不是普通 clang）。
- **gcc 路径要的是 `bpf-gcc`/`bpf-none-gcc ≥13.1.0`**，这不是普通宿主 GCC——它是 GCC BPF 后端工具链，主流发行版几乎没有现成包。【仓库事实】严格链里的 GCC 15.2.0 是 C/C++ 宿主编译器，**不能**直接充当 `bpf-gcc`；若走 gcc 路径还需另建 GCC BPF 后端。【推断】因此 D1=B 应走 clang 路径，避开 bpf-gcc。
- 值得注意：若宿主 C 编译器本身就是 clang（`cc.get_id() == 'clang'`），meson 会**复用宿主 clang**（`clang = cc.cmd_array()`）而不再单独 `find_program`——这对"全链自举后用 clang 重编 systemd"是利好，可形成闭环。

#### 2.1.3 bpftool 与 llvm-strip 门

【事实+URL】同上 `meson.build` 第 1087–1123 行逐字：

```meson
        if clang_supports_bpf or bpf_gcc_found
                # Debian installs this in /usr/sbin/ which is not in $PATH.
                # We check for 'bpftool' first, honouring $PATH, and in /usr/sbin/ for Debian.
                # We use 'bpftool gen object' subcommand for bpftool strip, it was added by d80b2fcbe0a023619e0fc73112f2a02c2662f6ab (v5.13).
                bpftool = find_program('bpftool',
                                       '/usr/sbin/bpftool',
                                       required : bpf_framework.enabled() and bpf_compiler == 'gcc',
                                       version : bpf_compiler == 'gcc' ? '>= 7.0.0' : '>= 5.13.0')

                if bpftool.found()
                        bpftool_strip = true
                        deps_found = true
                elif bpf_compiler == 'clang'
                        # We require the 'bpftool gen skeleton' subcommand, it was added by 985ead416df39d6fe8e89580cc1db6aa273e0175 (v5.6).
                        bpftool = find_program('bpftool',
                                               '/usr/sbin/bpftool',
                                               required : bpf_framework,
                                               version : '>= 5.6.0')
                endif

                # We use `llvm-strip` as a fallback if `bpftool gen object` strip support is not available.
                if not bpftool_strip and bpftool.found() and clang_supports_bpf
                        if not meson.is_cross_build()
                                llvm_strip_bin = run_command(clang, '--print-prog-name', 'llvm-strip',
                                                             check : true).stdout().strip()
                        else
                                llvm_strip_bin = 'llvm-strip'
                        endif
                        llvm_strip = find_program(llvm_strip_bin,
                                                  required : bpf_framework,
                                                  version : '>= 10.0.0')
                        deps_found = llvm_strip.found()
                endif
        endif

        # Can build BPF program from source code in restricted C
        conf.set10('BPF_FRAMEWORK', deps_found)
```

关键判定：
- `BPF_FRAMEWORK` 最终由 `deps_found` 决定，而 `deps_found=true` 只需满足：`libbpf 存在` **且** `clang 支持 BPF` **且** `bpftool 找到（≥5.6.0）`。`llvm-strip` 是**回退项**（当 bpftool 无 `gen object` strip 时）。
- 所以**最小依赖集**（clang 路径）是：`libbpf≥0.1.0 + clang≥10(含 BPF 后端) + bpftool≥5.6.0`。llvm-strip 随 LLVM 树白送，成本可忽略。
- 版本门汇总（逐字）：`clang ≥10.0.0`、`bpf-gcc/bpf-none-gcc ≥13.1.0`、`bpftool ≥7.0.0(gcc)/≥5.13.0/≥5.6.0(clang)`、`llvm-strip ≥10.0.0`。与架构师报告第 2.3 节一致，此处为一手复核。

---

### 2.2 libbpf 源码构建依赖、最新版本与许可证

【事实+URL】libbpf 官方 README（https://raw.githubusercontent.com/libbpf/libbpf/master/README.md ）"Building libbpf" 段逐字：

> `libelf is an internal dependency of libbpf and thus it is required to link against and must be installed on the system for applications to work.`
> `pkg-config is used by default to find libelf, and the program called can be overridden with PKG_CONFIG.`
> `If using pkg-config at build time is not desired, it can be disabled by setting NO_PKG_CONFIG=1 when calling make.`

【事实+URL】同 README "Package dependencies of libbpf" 段逐字（第 165–167 行）：

```
Package dependencies of libbpf, package names may vary across distros:
  - zlib
  - libelf
```

【事实+URL】libbpf `src/Makefile`（https://raw.githubusercontent.com/libbpf/libbpf/master/src/Makefile ）逐字（第 11–14、45–53、27 行）：

```make
LIBBPF_MAJOR_VERSION := 1
LIBBPF_MINOR_VERSION := 9
LIBBPF_PATCH_VERSION := 0
LIBBPF_VERSION := $(LIBBPF_MAJOR_VERSION).$(LIBBPF_MINOR_VERSION).$(LIBBPF_PATCH_VERSION)
...
$(call allow-override,CC,$(CROSS_COMPILE)cc)
...
ifeq ($(shell command -v $(PKG_CONFIG) 2> /dev/null),)
NO_PKG_CONFIG := 1
endif
ifdef NO_PKG_CONFIG
	ALL_LDFLAGS += -lelf -lz
else
	ALL_CFLAGS += $(shell $(PKG_CONFIG) --cflags libelf zlib)
	ALL_LDFLAGS += $(shell $(PKG_CONFIG) --libs libelf zlib)
endif
```

关键判定：
- **依赖 = libelf + zlib + (可选 pkg-config)**。用 `NO_PKG_CONFIG=1` 可完全绕开 pkg-config，直接 `-lelf -lz`。【推断】严格链可用 `NO_PKG_CONFIG=1` + 手工 `CFLAGS/LDFLAGS` 指向自编 libelf/zlib，避免引入 pkg-config 这棵新树。
- **CC 可覆盖**（`allow-override,CC`），可用 AOS 自己的 GCC 15.2.0 编译，**无自举悖论**。
- **版本**：master `src/Makefile` 声明 `1.9.0`（开发中）。GitHub Releases API（https://api.github.com/repos/libbpf/libbpf/releases/latest ）一手返回：`"tag_name": "v1.8.0"`, `"name": "libbpf v1.8.0"`, `"published_at": "2026-10-05T18:24:40Z"`。**真实最新稳定版 = v1.8.0**（满足 systemd gcc 路径 `≥1.0.0` 与 clang 路径 `≥0.1.0`）。【推断】钉版本应钉 v1.8.0 tag，而非 master。
- **权威源码同源性**：README 第 19–24 行说明 libbpf 权威源在内核树 `tools/lib/bpf`，GitHub 是同步镜像。这与 bpftool 内建的那份 libbpf（见 2.4）是同一份代码，可复用一份源码树。
- **CO-RE 附加依赖（若启用）**：README 第 107–112 行要求 `pahole 1.16+`（dwarves 包）+ 内核 `CONFIG_DEBUG_INFO_BTF=y`。【推断】systemd 的 BPF 程序是否用 CO-RE 需另查其 `src/bpf/` 源码；【未证实】本轮未逐文件确认 systemd v255 是否强制 CO-RE（已尝试 URL：https://github.com/systemd/systemd/tree/v255/src/bpf ，未逐文件抓取）。若强制，则 pahole/dwarves + `CONFIG_DEBUG_INFO_BTF=y` 加入链。

【事实+URL】许可证——README 末尾逐字（第 183–189 行）：

```
License
=======
This work is dual-licensed under BSD 2-clause license and GNU LGPL v2.1 license.
You can choose between one of them if you use this work.
`SPDX-License-Identifier: BSD-2-Clause OR LGPL-2.1`
```

仓库根目录一手文件列表（https://api.github.com/repos/libbpf/libbpf/contents/ ）确认存在 `LICENSE.BSD-2-Clause` 与 `LICENSE.LGPL-2.1-only`。**判定：可择 BSD-2-Clause（更宽松，推荐）规避 LGPL 动态链接义务。**

---

### 2.3 LLVM / clang 源码自举依赖

【事实+URL】LLVM 官方 Getting Started（https://llvm.org/docs/GettingStarted.html ）"Host C++ Toolchain, both Compiler and Standard Library" 段逐字：

> `LLVM is very demanding of the host C++ compiler, and as such tends to expose bugs in the compiler. ... As such, we require a modern host C++ toolchain, both compiler and standard library, in order to build LLVM.`
> `To enforce this language version, we check the most popular host toolchains for specific minimum versions in our build systems: Clang 5.0 / Apple Clang 10.0 / GCC 7.4 / Visual Studio 2019 16.8. Anything older than these toolchains may work, but will require forcing the build system with a special option and is not really a supported host platform.`

【事实+URL】同页 bootstrap 段逐字：

> `this guide suggests just using libstdc++ and a modern GCC as the initial host in a bootstrap, and then using Clang (and potentially libc++).`
> `When you build Clang, you will need to give it access to a modern C++ standard library in order to use it as your new host in part of a bootstrap. ... either build (and install) libc++ along with Clang and then use it with the -stdlib=libc++ compile and link flag, or install Clang into the same prefix ... as GCC. Clang will look within its own prefix for libstdc++ and use it if found.`

关键判定（直接回答老道的三个问题）：
1. **是否必须宿主 C++ 编译器引导？——是，官方明确要求。** LLVM 必须用"现代宿主 C++ 工具链（编译器+标准库）"引导；官方推荐路径就是"先用 GCC，再用 clang 自举"。
2. **能否用 GCC 15.2.0 编 clang？——能，且远超门槛。** 官方宿主最低 GCC 7.4，AOS 已有 GCC 15.2.0（满足）；标准库用现成 libstdc++ 即可（官方推荐做法）。**无自举悖论：GCC 是本严格链已验证产物。**
3. **cmake/ninja 是否新前置？——是，两者都是。** 见下方软件表。

【事实+URL】同页 "Requirements → Software" 表逐字（原文表格文本）：

```
Package   Version        Notes
CMake     >=3.31.0       Makefile/workspace generator
python    >=3.8          Build system support, automated testing, misc utilities
zlib      >=1.2.3.4      Compression library
GNU Make  3.79, 3.79.1   Makefile/build processor
PyYAML    >=5.1          Header generator
```

【事实+URL】同页构建命令逐字：

```
cd llvm-project
cmake -S llvm -B build -G <generator> [options]
Some common build system generators are:
Ninja — for generating Ninja build files. Most llvm developers use Ninja.
Unix Makefiles — for generating make-compatible parallel makefiles.
-DLLVM_ENABLE_PROJECTS='...' — ... Can include any of: clang, clang-tools-extra, lldb, lld, polly ...
```

【事实+URL】同页磁盘/时间量级逐字：

> `Debug builds require a lot of time and disk space. An LLVM-only build will need about 1-3 GB of space. A full build of LLVM and Clang will need around 15-20 GB of disk space. ... The Release build requires considerably less space.`

关键判定：
- 新增前置链：`CMake≥3.31.0`（新树）+ `python≥3.8`（新树）+ `PyYAML≥5.1`（Python 包）+ `zlib`（与 libbpf 共用）+ Ninja 或 GNU Make（生成器）。**这是 D1=B 成本的大头，比 clang 本身还麻烦。**
- 规模：Debug 全量 15–20 GB；Release 显著更小。【推断】AOS 应走 Release + `-DLLVM_ENABLE_PROJECTS=clang` + `-DLLVM_TARGETS_TO_BUILD=BPF`（或 X86+BPF），只产 clang/llvm-strip/llvm-config，把体积压到最低。
- 自举闭环：严格链内 clang 编出后，可用它重编 systemd（meson 会自动复用宿主 clang），达成"整机由我们编译"的硬约束。

【事实+URL】许可证——LLVM `LICENSE.TXT`（https://raw.githubusercontent.com/llvm/llvm-project/main/llvm/LICENSE.TXT ）逐字首行：

> `The LLVM Project is under the Apache License v2.0 with LLVM Exceptions:`

**判定：`Apache-2.0 WITH LLVM-exception`，与内核 GPL 组件分离构建/分发即可，无许可证冲突。**

---

### 2.4 bpftool 是否真在内核树、构建依赖

【事实+URL】内核 v6.18 `tools/bpf/bpftool/Makefile`（https://raw.githubusercontent.com/torvalds/linux/v6.18/tools/bpf/bpftool/Makefile ，HTTP 200 实测）逐字关键行：

```make
BPF_DIR = $(srctree)/tools/lib/bpf                      # 第10行：内建 libbpf
LIBBPF := $(LIBBPF_OUTPUT)libbpf.a
...
LIBS = $(LIBBPF) -lelf -lz -lcrypto                      # 第133行
LIBS_BOOTSTRAP = $(LIBBPF_BOOTSTRAP) -lelf -lz -lcrypto  # 第134行
ifeq ($(feature-libelf-zstd),1)
LIBS += -lzstd
endif
ifeq ($(feature-libcap), 1)
CFLAGS += -DUSE_LIBCAP
LIBS += -lcap
endif
...
FEATURE_TESTS := clang-bpf-co-re                          # 第100行
FEATURE_TESTS += llvm
FEATURE_TESTS += libcap
FEATURE_TESTS += libbfd
```

skeleton 生成段逐字（第 225–235 行）：

```make
$(OUTPUT)%.bpf.o: skeleton/%.bpf.c $(OUTPUT)vmlinux.h $(LIBBPF_BOOTSTRAP)
	$(QUIET_CLANG)$(CLANG) ... --target=bpf -c $< -o $@
	$(Q)$(LLVM_STRIP) -g $@
$(OUTPUT)%.skel.h: $(OUTPUT)%.bpf.o $(BPFTOOL_BOOTSTRAP)
	$(QUIET_GEN)$(BPFTOOL_BOOTSTRAP) gen skeleton $< > $@
```

bootstrap 段逐字（第 47–50、250 行）：

```make
$(LIBBPF_BOOTSTRAP): ... 
	$(Q)$(MAKE) -C $(BPF_DIR) ... ARCH= CROSS_COMPILE= CC="$(HOSTCC)" LD="$(HOSTLD)" AR="$(HOSTAR)" $@ install_headers
$(BPFTOOL_BOOTSTRAP): ...
	$(QUIET_LINK)$(HOSTCC) ... -o $@
```

关键判定：
- **确认 bpftool 在内核树 `tools/bpf/bpftool/`**，且**自带 libbpf 子目录**（`tools/lib/bpf`）——一份内核源码树即可同时产出 libbpf 与 bpftool，与 2.2 的 GitHub libbpf 同源。
- **构建依赖**：`libbpf + libelf(-lelf) + zlib(-lz) + libcrypto(-lcrypto)` 是硬性的；`libcap`、`libbfd/binutils`、`LLVM`、`zstd` 是可选 feature（可关）。【推断】严格链需额外纳入 OpenSSL(libcrypto)——这是架构师报告未提及的新依赖。
- **需要 clang BPF + llvm-strip**：若编 skeleton（`BUILD_BPF_SKELS=1`），需 `$(CLANG) --target=bpf` 与 `$(LLVM_STRIP)`；`FEATURE_TESTS` 含 `clang-bpf-co-re`。【推断】bpftool 与 systemd 共用同一条 clang/LLVM 链，边际成本低。
- **自举友好**：bpftool 用 `HOSTCC` 先编 bootstrap 版（第 250 行），再用 bootstrap 版生成 skeleton——可用宿主 GCC 引导，**无自举悖论**。
- **许可证**：Makefile 第 1 行逐字 `SPDX-License-Identifier: (GPL-2.0-only OR BSD-2-Clause)`。注意最终二进制若含 GPL-only 部分则按 GPL-2.0 分发；作为工具链使用不污染被构建的 systemd（非链接关系）。

---

### 2.5 内核侧 BPF Kconfig（独立核实 v6.18）

【事实+URL】Linux v6.18 `kernel/bpf/Kconfig`（https://raw.githubusercontent.com/torvalds/linux/v6.18/kernel/bpf/Kconfig ）逐字：

```kconfig
config BPF_SYSCALL
	bool "Enable bpf() system call"
	select BPF
	select IRQ_WORK
	select NEED_TASKS_RCU
	select TASKS_TRACE_RCU
	select BINARY_PRINTF
	select NET_SOCK_MSG if NET
	select NET_XGRESS if NET
	select PAGE_POOL if NET
	default n
```

【事实+URL】Linux v6.18 `init/Kconfig`（https://raw.githubusercontent.com/torvalds/linux/v6.18/init/Kconfig ）逐字：

```kconfig
config CGROUP_BPF
	bool "Support for eBPF programs attached to cgroups"
	depends on BPF_SYSCALL
	select SOCK_CGROUP_DATA
```

- **修正前报告**：架构师报告第 2.2 节引用的 v6.18 `BPF_SYSCALL` 漏了 `select PAGE_POOL if NET`；本文独立核实补上（v6.18 比其引用的 v6.18 片段更新）。
- 【仓库事实】当前 `config-6.18.67`：`CONFIG_BPF=y`、`# CONFIG_BPF_SYSCALL is not set`、`# CONFIG_BPF_JIT is not set`、`CONFIG_CGROUPS=y`、`CONFIG_CGROUP_DEVICE=y`、`CONFIG_SOCK_CGROUP_DATA=y`、`# CONFIG_NET_CLS_BPF is not set`。
- 判定：`BPF_SYSCALL=y` + `CGROUP_BPF=y` 是**纯 Kconfig 改动**，`SOCK_CGROUP_DATA` 已满足，不引入树外源码。（此部分与正在进行的任务 #3 内核侧落地一致，本文不重复实施。）

---

## 3. 自举可行性判定（核心问题）

> 在"完全开源可控 + 自主完整编译发布"约束下，这条链能否 100% 从源码自举？

**结论：能。无二进制 blob 强制依赖，无自举悖论，全部组件许可证均为 FLOSS。**

逐项论证：

| 疑虑 | 判定 | 一手依据 |
|---|---|---|
| clang 必须宿主 C++ 引导，是否破坏"完全自编"？ | **不破坏**。GCC 15.2.0 是本严格链产物，官方要求最低 GCC 7.4，用它引导 clang 是"自己编自己链"的标准动作 | 2.3 LLVM 官方 bootstrap 段 |
| 有无二进制 blob？ | **无**。libbpf/clang/LLVM/bpftool/CMake/Python 均有完整源码；bpftool 内建 libbpf 源码；CO-RE 的 pahole 也是源码 | 2.2/2.3/2.4 |
| 许可证是否可全部兼容"开源可控"？ | **是**。可选最宽松组合：libbpf 取 BSD-2-Clause、bpftool 工具用途、LLVM Apache-2.0+exception、CMake BSD-3、zlib/elfutils(LGPL 仅链接不分发时不影响核心) | 第 5 节清单 |
| 是否有"先有鸡还是先有蛋"的闭环？ | **无闭环**。GCC→clang 是单向引导；clang 编出后又能反向重编 systemd，形成正闭环 | 2.1.2 复用宿主 clang 段 |
| 是否引入 GPL 污染内核之外的用户态？ | **无**。LLVM Apache、libbpf 双许可可选 BSD，bpftool 是独立工具非链接进 systemd | 第 5 节 |

**但必须诚实标注三个"规模现实"**：
1. **CMake + Python 是双重新前置**：LLVM 构建既要 CMake≥3.31 又要 Python≥3.8+PyYAML。【推断】若严格链此前无 Python（【仓库事实】`build/packages/` 仅 busybox/linux/systemd 三包，无 Python），则要先自编 Python 3.8+，再自编 CMake，才能编 clang——这是"链中链"。
2. **磁盘与时间跃升**：Release 全量仍以 GB 计（Debug 15–20GB），编译时间以小时计。CI/构建机需评估。
3. **[未证实] CO-RE 链**：systemd BPF 是否强制 `pahole`+`CONFIG_DEBUG_INFO_BTF=y`，本轮未逐文件确认（见 2.2）。

---

## 4. 硬阻断 vs 可解项清单

### 4.1 硬阻断（照目前条件根本走不通）

**技术层面：无。** 但以下属于"若不接受新增源码树则不可行"的**边界条件**，若老道把"不得引入任何新源码树"当硬约束，则它们升级为硬阻断：

| # | 潜在阻断 | 触发条件 | 性质 |
|---|---|---|---|
| B1 | Python 3.8+ 不在严格链，LLVM 构建强制依赖 | 若拒绝新增 Python 源码树 | 【推断】条件性阻断；可接受则降为可解项 |
| B2 | CMake≥3.31 不在严格链，LLVM 构建强制依赖 | 若拒绝新增 CMake 源码树 | 同上 |
| B3 | `bpf-gcc≥13.1.0` 主流无现成源码包 | 若选 gcc 路径 | 【事实+URL】2.1.2；**改用 clang 路径即消除** |
| B4 | 内核 `CONFIG_DEBUG_INFO_BTF`/pahole 链 | 若 systemd 强制 CO-RE 且拒绝 dwarves | 【未证实】待确认 |

**特别否定一个误判**：不能把"用宿主 GCC 引导 clang"当成硬阻断。GCC 15.2.0 是严格链自有产物，官方允许且推荐；这不是引入外部二进制。

### 4.2 可解项（需新增源码树 / 人力）

| 项 | 新增源码树 | 相对工作量【推断】 | 备注 |
|---|---|---|---|
| 内核 BPF Kconfig | 无 | 0.5 人天 | 任务 #3 已在做 |
| zlib | 1 棵（小） | 0.5 人天 | libbpf/bpftool/LLVM 共用 |
| elfutils/libelf | 1 棵（中） | 1–2 人天 | 注意 LGPLv3+ 许可证 |
| OpenSSL(libcrypto) | 1 棵（中） | 1–2 人天 | 架构师报告漏项，bpftool 需要 |
| libbpf（v1.8.0） | 0–1 棵 | 0.5 人天 | 可复用内核树 `tools/lib/bpf` |
| bpftool | 0 棵 | 0.5 人天 | 内核树内，随内核构建 |
| **Python 3.8+** | 1 棵（大） | 2–4 人天 | 链中链，最关键新增 |
| **CMake≥3.31** | 1 棵（大） | 2–4 人天 | 自举需已有可运行 cmake 或用 bootstrap |
| **LLVM/Clang（Release, 仅 clang）** | 1 棵（超大 monorepo） | 4–8 人天 | 含 disk/时间成本；llvm-strip 白送 |
| systemd 重编（`bpf-framework=enabled`） | 0 棵 | 1 人天 | 复用宿主 clang 闭环 |
| CO-RE/pahole（若需） | 1 棵（中） | 1–2 人天 | 【未证实】 |
| **合计** | **约 8–9 棵新源码树** | **约 12–25 人天** | vs D1=A 的 0.5 人天 |

---

## 5. 各组件许可证（一手）

| 组件 | SPDX / 许可证 | 一手来源 |
|---|---|---|
| libbpf | `BSD-2-Clause OR LGPL-2.1-only`（可择 BSD） | README 第 186–189 行 + 仓库根 `LICENSE.BSD-2-Clause`/`LICENSE.LGPL-2.1-only` |
| LLVM/Clang/llvm-strip | `Apache-2.0 WITH LLVM-exception` | `llvm/LICENSE.TXT` 首行 |
| bpftool | `GPL-2.0-only OR BSD-2-Clause` | Makefile 第 1 行 SPDX |
| 内核 | `GPL-2.0`（BPF Kconfig 属内核树） | 内核树惯例 |
| elfutils/libelf | 库 `LGPLv3+`、独立程序 `GPLv3+` | elfutils NEWS 官方逐字："The license is now GPLv2/LGPLv3+ for the libraries and GPLv3+ for stand-alone programs." |
| zlib | zlib license | `madler/zlib` LICENSE 逐字 "provided 'as-is'" |
| CMake | BSD-3-Clause | cmake.org/licensing 官方："BSD 3-clause License." |
| Ninja | Apache-2.0 | `ninja-build/ninja` COPYING |
| Python | PSF-2.0 | 官方（本轮未逐字抓取，广泛已知） |
| PyYAML | MIT | 官方（本轮未逐字抓取，广泛已知） |
| OpenSSL | Apache-2.0（v3） | 官方（本轮未逐字抓取） |

【推断】许可证角度**不存在阻断**：全部为 OSI 认可的宽松/弱 copyleft 许可，彼此无冲突；可选 BSD/Apache 组合把 copyleft 义务降到最低。elfutils 的 LGPLv3+ 仅在分发动态链接的 libelf 时触发相应义务，作为构建时被链接的库、且可静态链接进严格链产物，[需法务确认分发口径]。

---

## 6. 建议的实施顺序（若老道坚持 D1=B）

按依赖拓扑分层，先易后难、先验证自举闭环再全量投入：

```
阶段0（决策门，1–2 人天）
  └─ 明确接受新增 Python+CMake 两棵大树；标记 elfutils LGPLv3+/OpenSSL 许可证例外口径
     ⚠️ 若不接受新增源码树 → 回到 D1=A

阶段1（自举可行性 PoC，2–4 人天）★最关键，先做
  └─ 用严格链 GCC 15.2.0 + 宿主 libstdc++ 编一个最小 clang（仅 BPF target, Release）
     验证：clang --version、clang -target bpf --print-supported-cpus 成功
     → 若失败，立即止损，不必推进后续

阶段2（底层库，3–5 人天）
  zlib → elfutils(libelf) → OpenSSL(libcrypto)  [可并行]

阶段3（构建系统链中链，4–8 人天）
  Python 3.8+ → PyYAML → CMake≥3.31 → Ninja/确认 GNU Make

阶段4（BPF 工具链，1–2 人天）
  内核树 tools/lib/bpf(libbpf v1.8.0) + tools/bpf/bpftool 编出 bpftool + llvm-strip

阶段5（内核侧，0.5 人天，与任务 #3 合流）
  CONFIG_BPF_SYSCALL=y + CONFIG_CGROUP_BPF=y；BPF_JIT 保持 off
  [若 CO-RE] CONFIG_DEBUG_INFO_BTF=y + pahole

阶段6（systemd 重编与验收，1–2 人天）
  -Dbpf-framework=enabled -Dbpf-compiler=clang
  验收：DeviceAllow=/IPAddressDeny=/SocketBind* 单元行为实测；QEMU 内 BPF 挂载成功
```

**给老道的止损建议**：阶段 1 是低成本高信息量的 PoC——**先花 2–4 人天验证"GCC 15.2.0 能否编出带 BPF 后端的 clang"**。这一关过了，D1=B 的技术风险基本清零；过不了，则不必投入后续 10+ 人天。这比一上来就全量推进更稳。

---

## 7. 未证实事项

1. 【未证实】systemd v255 的 BPF 骨架是否强制 CO-RE（需 pahole + `CONFIG_DEBUG_INFO_BTF=y`）。已尝试 URL：`https://github.com/systemd/systemd/tree/v255/src/bpf`（未逐文件抓取）。建议阶段 1 后补查。
2. 【未证实】AOS 严格链是否已有可运行 Python（用于自举 CMake）。`build/packages/` 仅 busybox/linux/systemd 三包，但宿主构建环境 Python 状态未查（不属项目文件）。
3. 【未证实】elfutils 具体版本的 libelf 与 libbpf v1.8.0 的 API 兼容性（libbpf 对 libelf 版本无硬性下限声明，但老 elfutils 可能缺 `elf_getphdrnum` 等接口）。建议阶段 2 实测。

---

## 8. 一手资料清单（全部为官方上游）

1. systemd v255 `meson_options.txt`（bpf-framework/bpf-compiler 选项定义）：https://raw.githubusercontent.com/systemd/systemd/v255/meson_options.txt
2. systemd v255 `meson.build`（libbpf/clang/bpftool/llvm-strip 完整依赖链与版本门，第 1043–1123 行）：https://raw.githubusercontent.com/systemd/systemd/v255/meson.build
3. libbpf 官方 README（构建依赖、许可证、CO-RE/pahole）：https://raw.githubusercontent.com/libbpf/libbpf/master/README.md
4. libbpf `src/Makefile`（版本 1.9.0、`-lelf -lz`、CC 可覆盖）：https://raw.githubusercontent.com/libbpf/libbpf/master/src/Makefile
5. libbpf GitHub Releases API（最新稳定版 v1.8.0，2026-10-05）：https://api.github.com/repos/libbpf/libbpf/releases/latest
6. libbpf 仓库根目录文件列表（许可证文件名佐证）：https://api.github.com/repos/libbpf/libbpf/contents/
7. LLVM 官方 Getting Started（宿主 C++ 工具链最低版本、bootstrap、软件依赖表、磁盘量级、构建命令）：https://llvm.org/docs/GettingStarted.html
8. LLVM `LICENSE.TXT`（Apache-2.0 WITH LLVM-exception）：https://raw.githubusercontent.com/llvm/llvm-project/main/llvm/LICENSE.TXT
9. Linux v6.18 `tools/bpf/bpftool/Makefile`（bpftool 在树内、内建 libbpf、`-lelf -lz -lcrypto`、skeleton/bootstrap）：https://raw.githubusercontent.com/torvalds/linux/v6.18/tools/bpf/bpftool/Makefile
10. Linux v6.18 `kernel/bpf/Kconfig`（BPF_SYSCALL 定义与 select 链）：https://raw.githubusercontent.com/torvalds/linux/v6.18/kernel/bpf/Kconfig
11. Linux v6.18 `init/Kconfig`（CGROUP_BPF 定义）：https://raw.githubusercontent.com/torvalds/linux/v6.18/init/Kconfig
12. elfutils 官方 NEWS（libelf=LGPLv3+ 许可证说明）：https://sourceware.org/git/?p=elfutils.git;a=blob_plain;f=NEWS;hb=HEAD
13. zlib LICENSE：https://raw.githubusercontent.com/madler/zlib/master/LICENSE
14. CMake 官方许可证页（BSD-3-Clause）：https://cmake.org/licensing/
15. Ninja COPYING（Apache-2.0）：https://raw.githubusercontent.com/ninja-build/ninja/master/COPYING

（完）
