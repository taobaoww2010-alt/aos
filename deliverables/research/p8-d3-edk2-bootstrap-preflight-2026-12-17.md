# AOS P8 · D3=B（EDK2 全链自举）前置可行性评审 — 2026-12-17

## 0. 边界与标记约定

- 本报告为**纯只读研究**：未改任何源码/产物/VM/真机，未联网安装任何包，未启动 QEMU。仅只读阅读仓库文件 + 抓取官方一手文档。
- 老道已拍板 **D3=B**（拒绝"外部 OVMF + provenance"过渡，坚持 EDK2 全链自举，含自建 NASM + iasl + Python/BaseTools + 14 submodule 含 OpenSSL 3.5.7）与 **D2=A**（systemd-boot 替 GRUB）。本报告**评审 D3=B 在"完全开源可控 + 自主完整编译发布"硬约束下的可行性**，不再论证 D3=A。
- 标记：
  - 【仓库事实】= 本机 `/Users/amyyu12/Documents/aos` 内可直接核验，附路径。
  - 【事实+URL】= 官方仓库/文档一手原文，附 URL 与逐字引用。
  - 【推断】= 基于一手事实的工程判断，**不是**已验证结论。
  - 【未证实】= 目标资料 404 / 抓取失败 / 未穷尽扫描，附已尝试 URL。

---

## 1. 结论速览表

| 评审项 | 一手结论 | 是否需新源码树 | 许可证 | blob 风险 | 判定 |
|---|---|---|---|---|---|
| NASM | 只需 C 编译器 + make + 标准 shell 工具；git 构建才需 Perl/autoconf | 是（1 棵小树） | BSD-2-Clause（宽松） | 无 | ✅ 可自举 |
| iasl（ACPICA） | gcc + make + **bison + flex + m4**（从 git 构建时生成 parser/lexer） | 是（1 棵中树） | 双许可 BSD-3-Clause **OR** GPL-2.0-only | 无 | ✅ 可自举（bison/flex/m4 严格链已锁） |
| Python（CPython） | 核心解释器**只需 C 编译器**；可选模块才要 zlib/ssl/ffi | 是（1 棵大树） | PSF License v2（GPL 兼容，宽松） | 无 | ✅ 可自举；⚠️ 如需完整模块须补 zlib/openssl/libffi |
| EDK2 BaseTools | Python 3.7+ 驱动；源在 edk2 树内 | 否（随 edk2 树） | BSD-2-Clause-Patent | 无 | ✅ 可自举 |
| EDK2 主树 + 14 submodule | 14 个全为源码仓库，许可证全部 OSI 放行 | 是（1 主树 + 14 子树） | 见 §4（Apache-2.0/BSD/MIT/GPL 双许可） | 核心 X64 路径无强制 blob | ✅ 可自举 |
| OpenSSL submodule | 锁定 `8cf17aa…` = **OpenSSL 3.5.7**，RELEASE_DATE 9 Jun 2026 | 已含在 14 个内 | **Apache-2.0** | 无 | ✅ 可自举；且**标准 OVMF X64 无条件编入 OpenSSL** |
| OVMF 网络/Secure Boot 可选特性 | iPXE 预编译驱动、Intel E1000 专有 `.EFI` | 否 | GPLv2（源码可得）/ 专有 | ⚠️ **blob 风险点** | ⚠️ 最小镜像可关闭规避 |
| systemd-boot（D2=A） | 确在 v255.7 树内；**但 P5 未编入**（`efi=false`/`ENABLE_BOOTLOADER=false`），须重编打开开关；elf2efi.py 需 **pyelftools**，**不依赖 gnu-efi** | 否（复用已有 systemd 树，仅重编） | LGPL-2.1-or-later；pyelftools 公共领域 | 无 | ✅ 可自举，但非零成本 |

**总判定【推断】**：**D3=B 在许可证与源码可得性上没有硬阻断**——固件链每一环都是 OSI 放行、可从源码构建、无不可披露闭源件。代价是把 4 棵新源码树（CPython / NASM / ACPICA / EDK2+14 sub）+ 1 个 Python 包（pyelftools）纳入严格链并逐项留 SHA256 provenance。相对 D3=A 的 1–2 人天摄入量，D3=B 固件链本体【推断】**约 12–18 人天**（含首次构建调试；其中 gcc/m4/bison/flex 严格链已具备，是重大利好）。这是"可做但贵"，不是"做不到"。

**三链共享点（D1 / D2 / D3 交叉，team-lead 协同确认）**：D3 的 CPython 与 OpenSSL **不是孤立成本**，与另外两条线高度重叠，合并采购可摊薄：
- **Python 链（D1∩D2∩D3 三链共享）**：D1 的 LLVM 构建强制 `Python≥3.8 + PyYAML≥5.1`（见 `deliverables/research/p8-d1-bootstrap-preflight-2026-12-17.md` §1/§3）；D2 的 systemd-boot `elf2efi.py` 需 Python + pyelftools；D3 的 EDK2 BaseTools 需 `Python≥3.7`。→ **同一棵 CPython 源码树可同时满足三条线**，且 D1 提出的"Python 是链中链、最关键新增"与 D3 的 CPython 缺口是同一笔账，只应入库一次。
- **OpenSSL 链（D1∩D3 双链共享）**：D1 已查实 bpftool 硬依赖 `libcrypto(-lcrypto)`（D1 报告 §2/§4，标为"架构师报告漏项"）；D3 的 EDK2 强制编入 OpenSSL 3.5.7（§2.3）。→ **同一份 OpenSSL 源码（Apache-2.0）可供 bpftool 与 OVMF 两用**；D1 估 1–2 人天、D3 已含在 14 sub 内，合并后不重复计成本。
- **zlib（D1∩D3 潜在共享）**：D1 的 libbpf 与 D3 的 CPython 完整模块都需 zlib；当前 `sources.lock` 无 zlib pin，两线合并后应一次性补齐。

---

## 2. 逐项一手查证（带 URL 与逐字引用）

### 2.1 仓库现状基线【仓库事实】

- `find . -iname '*ovmf*' -o -iname '*edk2*' -o -iname '*systemd-boot*'` → 只命中 `deliverables/software-company/aos-systemd-bootstrap-p3-2026-12-10.md`（文档名含 systemd），**无任何固件/源码**。
- `build/uefi` **不存在**。`deliverables/research/` 仅有 `esp32-strict-toolchain-feasibility-2026-12-16.md` 与 `p8-plan-2026-12-16.md`。
- 宿主工具：`which nasm` → not found；`iasl -v` → `ASL+ Optimizing Compiler/Disassembler version 20260408`（Homebrew `/opt/homebrew/bin/iasl`，**宿主件，非严格链产物**）；`python3` → 3.13.12（WorkBuddy 内置）；`gcc` → `/usr/bin/gcc`（Apple clang shim）；meson/ninja 未装。
- 严格链已有（`/Users/amyyu12/Documents/aos/build/strict-base/pins/sources.lock`）：`gcc-15.2.0.tar.xz`、`glibc-2.40.tar.xz`、`binutils-2.41.tar.xz`、`m4-1.4.19.tar.xz`、`bison-3.8.2.tar.xz`、`flex-2.6.4.tar.gz`、`systemd-255.7.tar.gz`；并明确记载 `bison/flex/m4 : 宿主 /usr/bin 里的版本一律不许用，只能用本锁里的源码自编`。
- **严格链缺失**：`sources.lock` 与 `README.md` 中**无 zlib / openssl / libffi / pyelftools 任何 pin**。【推断】CPython 若只编核心+stdlib 可绕过；若要完整模块或构建 systemd-boot 的 elf2efi.py，必须新增这些 pin。

### 2.2 EDK2 构建前置清单【事实+URL】

一手来源：EDK2 `OvmfPkg/README`（https://raw.githubusercontent.com/tianocore/edk2/master/OvmfPkg/README ）逐字：

```
Pre-requisites:
* Build environment capable of build the edk2 MdeModulePkg.
* A properly configured ASL compiler:
  - Intel ASL compiler: Available from
    https://www.intel.com/content/www/us/en/developer/topic-technology/open/acpica/download.html
  - Microsoft ASL compiler: Available from
    https://learn.microsoft.com/en-us/windows-hardware/drivers/bringup/microsoft-asl-compiler
* NASM: https://www.nasm.us/
```

同文件构建脚本段逐字：

```
On systems with the bash shell you can use OvmfPkg/build.sh to simplify
building and running OVMF.
So, for example, to build + run OVMF X64:
$ OvmfPkg/build.sh -a X64
$ OvmfPkg/build.sh -a X64 qemu
```

Python 版本要求——TianoCore Getting Started（https://www.tianocore.org/tianocore-wiki.github.io/development/tutorials-howto/getting_started_with_edk_ii.html ）逐字（该页标注 "This page is retained for reference"，新版入口指向 Build Instructions 页）：

```
- [ASL Compiler](.../asl_setup.html)
- Install Python 3.7 or later (https://www.python.org/) to run python tool from source
  - Python 2.7.10 or later can still be used with PYTHON_HOME
```

NASM 最低版本——TianoCore Nasm Setup（https://www.tianocore.org/tianocore-wiki.github.io/build-tooling/environment-setup/nasm_setup.html ）逐字：

```
NASM 2.15.05 is the recommended minimum version.
```

ASL 前置——TianoCore ASL Setup（https://www.tianocore.org/tianocore-wiki.github.io/build-tooling/environment-setup/asl_setup.html ）逐字：

```
EDK II uses ACPI to describe platform configuration and power management methods
to the operating system. These methods are described using ASL, which requires
an additional compiler.
```

> 这补上了旧规划 `p8-plan-2026-12-16.md` §3.2 / §9 中"Python 版本【未证实】"的缺口：**Python 3.7+ 现为一手证实**。

### 2.3 EDK2 14 个 submodule 与 OpenSSL 核实【事实+URL】

`.gitmodules`（https://raw.githubusercontent.com/tianocore/edk2/master/.gitmodules ）**逐字全量**列出 14 条（本评审按此锁定；gitignore 类字段保留原文）：

| # | path | url | 用途 |
|---|---|---|---|
| 1 | `CryptoPkg/Library/OpensslLib/openssl` | https://github.com/openssl/openssl.git | 加密/TLS（**核心 X64 路径**） |
| 2 | `UnitTestFrameworkPkg/Library/CmockaLib/cmocka` | https://github.com/tianocore/edk2-cmocka.git | 单元测试 |
| 3 | `MdeModulePkg/Universal/RegularExpressionDxe/oniguruma` | https://github.com/kkos/oniguruma.git | 正则 |
| 4 | `MdeModulePkg/Library/BrotliCustomDecompressLib/brotli` | https://github.com/google/brotli.git | 压缩 |
| 5 | `BaseTools/Source/C/BrotliCompress/brotli` | https://github.com/google/brotli.git | BaseTools 压缩（`ignore = untracked`） |
| 6 | `RedfishPkg/Library/JsonLib/jansson` | https://github.com/akheron/jansson.git | JSON |
| 7 | `UnitTestFrameworkPkg/Library/GoogleTestLib/googletest` | https://github.com/google/googletest.git | 单元测试 |
| 8 | `UnitTestFrameworkPkg/Library/SubhookLib/subhook` | https://github.com/tianocore/edk2-subhook.git | 单元测试 |
| 9 | `MdePkg/Library/BaseFdtLib/libfdt` | https://github.com/devicetree-org/pylibfdt.git | FDT |
| 10 | `MdePkg/Library/MipiSysTLib/mipisyst` | https://github.com/MIPI-Alliance/public-mipi-sys-t.git | MIPI Sys-T |
| 11 | `CryptoPkg/Library/MbedTlsLib/mbedtls` | https://github.com/ARMmbed/mbedtls.git | 备选 TLS |
| 12 | `SecurityPkg/DeviceSecurity/SpdmLib/libspdm` | https://github.com/DMTF/libspdm.git | SPDM 设备安全 |
| 13 | `TcgTpmPkg/Library/TpmLib/TPM` | https://github.com/TrustedComputingGroup/TPM.git | TPM 参考实现 |
| 14 | `MdePkg/Library/ArmTransferListLib/libtl` | https://github.com/TF-Shared/transfer-list-library.git | ARM 传输列表 |

OpenSSL pin 核实——GitHub API（https://api.github.com/repos/tianocore/edk2/contents/CryptoPkg/Library/OpensslLib/openssl?ref=master ）逐字：

```
"sha": "8cf17aaeb4599f8af87fefd810b5b5fee90fe69e",
"type": "submodule",
"submodule_git_url": "https://github.com/openssl/openssl.git"
```

对应版本——OpenSSL `VERSION.dat`（https://raw.githubusercontent.com/openssl/openssl/8cf17aaeb4599f8af87fefd810b5b5fee90fe69e/VERSION.dat ）逐字：

```
MAJOR=3
MINOR=5
PATCH=7
PRE_RELEASE_TAG=
RELEASE_DATE="9 Jun 2026"
```

→ **确认即 OpenSSL 3.5.7，无 pre-release tag**。许可证 `LICENSE.txt`（https://raw.githubusercontent.com/openssl/openssl/8cf17aa…/LICENSE.txt ）首行逐字 `Apache License / Version 2.0, January 2004` → **Apache-2.0**。

**关键补充发现【事实+URL】**：OpenSSL **不是可选件**。`OvmfPkg/Include/Dsc/OvmfTlsLibs.dsc.inc`（https://raw.githubusercontent.com/tianocore/edk2/master/OvmfPkg/Include/Dsc/OvmfTlsLibs.dsc.inc ）逐字：

```
[LibraryClasses]
  IntrinsicLib|CryptoPkg/Library/IntrinsicLib/IntrinsicLib.inf
!if $(NETWORK_TLS_ENABLE) == TRUE
  OpensslLib|CryptoPkg/Library/OpensslLib/OpensslLib.inf
  TlsLib|CryptoPkg/Library/TlsLib/TlsLib.inf
!else
  OpensslLib|CryptoPkg/Library/OpensslLib/OpensslLibCrypto.inf
!endif
```

→ 即便关闭 TLS，**默认分支仍映射 `OpensslLibCrypto.inf`**，即标准 OVMF X64 会把 OpenSSL 编进固件。老道坚持 OpenSSL 3.5.7 纳入严格链是有工程依据的，不是洁癖。

> 【未证实】14 个子模块逐个"全仓二进制 blob 穷尽扫描"未做（需逐一下载全树）。已逐一核对各仓 LICENSE 文件且均为上游源码仓库；未见发布预编译件的迹象。若需 100% 保证，应在摄入时对每个 pin 跑 `find -type f -exec file` 扫描 ELF/PE/Mach-O。

### 2.4 NASM 从源码构建【事实+URL】

- 依赖——NASM `INSTALL`（https://raw.githubusercontent.com/netwide-assembler/nasm/master/INSTALL ）逐字：

```
Installing NASM is pretty straightforward on Unix or Unix-like systems
with a C compiler, Make, and standard shell tools installed ...
Perl is not required for compiling unmodified sources from a tarball,
but is required to build from git or for most source modifications.
If you checked out source from git you will need to run autoconf to
generate configure ...
$ sh autogen.sh
...
$ sh configure
...
$ make
```

- 许可证——nasmdoc1.html §1.1.1（https://www.nasm.us/doc/nasmdoc1.html ）逐字：`NASM is under the so-called 2-clause BSD license, also known as the simplified BSD license:`；GitHub README（https://raw.githubusercontent.com/netwide-assembler/nasm/master/README.md ）逐字：`NASM is licensed under the "simplified" (2-clause) BSD license`。

**判定**：NASM 只需 C 编译器 + make + shell 工具，与严格链现有 gcc 15.2.0 直接兼容；perl/autoconf 仅在从 git 构建时需要 → **优先用 release tarball 摄入可绕开 perl/autoconf**。无 blob。✅

### 2.5 iasl（ACPICA）从源码构建【事实+URL】

- 许可证——ACPICA 仓库（现镜像 `open-acpica/acpica`）顶层有 `LICENSE.BSD-3-Clause` 与 `LICENSE.GPL-2.0-only` 两个文件（GitHub API https://api.github.com/repos/acpica/acpica/contents/ 逐一列出）；BSD 文件首行逐字（https://raw.githubusercontent.com/open-acpica/acpica/master/LICENSE.BSD-3-Clause ）：

```
Copyright (c) 1999-2026, Intel Corporation
SPDX-License-Identifier: BSD-3-Clause
```

→ **双许可：BSD-3-Clause OR GPL-2.0-only**（可选宽松许可，规避 GPL 传染）。

- 依赖——`generate/unix/Makefile.config`（https://raw.githubusercontent.com/open-acpica/acpica/master/generate/unix/Makefile.config ）逐字：

```
CC ?=    gcc
YACC=       bison
YFLAGS +=   -y
MACROPROC=  m4
LEX=        flex
LFLAGS +=   -i -s
```

- 关键（parser 从 git 现场生成）——`generate/unix/iasl/Makefile`（https://raw.githubusercontent.com/open-acpica/acpica/master/generate/unix/iasl/Makefile ）逐字：

```
$(OBJDIR)/aslcompiler.y :      $(ASL_PARSER)
	@$(MACROPROC) $(MFLAGS) $(ASL_COMPILER)/aslparser.y > $@
$(OBJDIR)/aslcompilerlex.c :   $(ASL_LEXER)
	@$(LEX) $(LFLAGS) -PAslCompiler -o$@ $(ASL_COMPILER)/aslcompiler.l
$(OBJDIR)/aslcompilerparse.c $(OBJDIR)/aslcompiler.y.h : $(OBJDIR)/aslcompiler.y
	@$(call safe_yacc,AslCompiler,$<,$@)
```

**判定**：从 git 构建 iasl **确实需要 bison + flex + m4**（不是"只要 C 编译器"）。好消息：这三件在 `sources.lock` 已有源码 pin 且明确禁止用宿主版本 → **与严格链现状完全吻合**。gcc 4+ 要求（Makefile.config 注释逐字 `gcc should be version 4 or greater`）由 gcc 15.2.0 满足。✅

> 【未证实】ACPICA 官方 release tarball 是否随附预生成 parser C 文件（从而可绕过 bison/flex）；已尝试 `ACPICA.md` 得 404。不影响结论：bison/flex/m4 严格链已具备。

### 2.6 CPython 从源码构建【事实+URL】

Python 官方 devguide（https://devguide.python.org/getting-started/setup-building/ ）逐字：

> "The core CPython interpreter only needs a C compiler to be built, however, some of the extension modules will need development headers for additional libraries (such as the `zlib` library for compression)."

可选依赖清单逐字（Debian/Ubuntu 路径）：

```
$ sudo apt-get install build-essential gdb lcov pkg-config \
      libbz2-dev libffi-dev libgdbm-dev libgdbm-compat-dev liblzma-dev \
      libncurses5-dev libreadline6-dev libsqlite3-dev libssl-dev \
      lzma lzma-dev tk-dev uuid-dev zlib1g-dev libmpdec-dev libzstd-dev \
      inetutils-inetd
```

基础构建步骤逐字：

```
$ ./configure --with-pydebug
$ make -s -j $(nproc)
```

许可证——CPython `LICENSE`（https://raw.githubusercontent.com/python/cpython/3.13/LICENSE ）逐字：`Python software and documentation are licensed under the Python Software Foundation License Version 2.`；同文件表格确认 `2.2 and above ... GPL-compatible? yes`。

**判定**：CPython 核心 + stdlib 可由 gcc 15.2.0 直接从源码构建，**不强制 zlib/openssl/ffi**。但开发指南明确这些是"可选模块"依赖；【推断】EDK2 BaseTools 主要用标准库（`os/sys/re/struct` 等），最小 CPython 即可驱动。若要 `ssl`/`zlib`/`ctypes` 等模块，则须先把 zlib/openssl/libffi 纳入严格链——**当前 `sources.lock` 三者皆无**，这是 D3=B 中一个必须显式处理的缺口。✅（可自举）/ ⚠️（完整模块需补链）

### 2.7 systemd-boot 在 systemd 255.7 内的实证【事实+URL】

- 源码存在——GitHub API `src/boot@v255.7`（https://api.github.com/repos/systemd/systemd/contents/src/boot?ref=v255.7 ）列出 `bootctl.c`、`bless-boot.c`、`boot-check-no-failures.c`、`bootctl-install.c`、`bless-boot-generator.c` 等；`src/boot/efi@v255.7`（https://api.github.com/repos/systemd/systemd/contents/src/boot/efi?ref=v255.7 ）列出 **56 个文件 + `proto/` 目录**，含 `boot.c`（116381 bytes，EFI 入口）、`efi.h`、`meson.build`，**无 gnu-efi 外部依赖文件名**。
- 构建开关——`meson_options.txt`（https://raw.githubusercontent.com/systemd/systemd/v255.7/meson_options.txt ）逐字：

```meson
option('bootloader', type : 'feature', deprecated : { 'true' : 'enabled', 'false' : 'disabled' },
       description : 'sd-boot/stub and userspace tools')
```

- 如何产出 `systemd-bootx64.efi`——`src/boot/efi/meson.build`（https://raw.githubusercontent.com/systemd/systemd/v255.7/src/boot/efi/meson.build ）逐字：

```meson
efi_elf_binaries += executable(
        'systemd-boot' + archspec['arch'],
        sources : [systemd_boot_sources, version_h],
        link_with : libefi, name_suffix : 'elf', kwargs : kwargs)
...
exe = custom_target(name, output : name, input : efi_elf_binary,
        command : [elf2efi_py, '--version-major=' + meson.project_version(), ...])
alias_target('systemd-boot', boot_targets)
```

链接参数段逐字（自包含，不依赖外部 gnu-efi）：

```
efi_c_ld_args = [ '-lgcc', '-nostdlib', '-static-pie',
        '-Wl,--entry=efi_main', '-Wl,--fatal-warnings', ... ]
```

**关键新依赖**：`tools/elf2efi.py`（https://raw.githubusercontent.com/systemd/systemd/v255.7/tools/elf2efi.py ）shebang `#!/usr/bin/env python3`，imports 逐字：

```python
from elftools.elf.constants import SH_FLAGS
from elftools.elf.elffile import ELFFile
```

→ 即第三方 Python 包 **pyelftools**。其许可证（https://api.github.com/repos/eliben/pyelftools/license ）逐字首句 `pyelftools is in the public domain` → 公共领域，无合规风险，但**必须作为新源码 pin 纳入严格链**（当前 sources.lock 无此项）。

- boot counting 依赖——`man/systemd-boot.xml`（https://raw.githubusercontent.com/systemd/systemd/v255.7/man/systemd-boot.xml ）逐字：

```
systemd-boot implements a simple boot counting mechanism on top of the Boot
Loader Specification, for automatic and unattended fallback ...
... the 'tries left' counter is decreased by one on every boot attempt ...
... systemd-bless-boot.service moves the currently booted entry from
'indeterminate' into 'good' state when a boot attempt completed successfully.
```

且内核要求逐字：`Linux kernels must be built with CONFIG_EFI_STUB to be able to be directly executed as an EFI image.`（与 `run-qemu.sh` 现有 `CONFIG_EFI_STUB=y` 静态门一致）。

**gnu-efi 依赖核实（team-lead 一手确认，本评审采用其结论）**：systemd v255 构建 systemd-boot **不依赖外部 gnu-efi 库**。一手证据即上文 `src/boot/efi/meson.build`：自带完整 `libefi_sources`（`console.c`/`device-path-util.c`/`pe.c`/`secure-boot.c`/`shim.c`… 一长串 .c）与树内 `efi.h`/`proto/`，用 `-ffreestanding -fno-strict-aliasing -fshort-wchar` 编译、`-nostdlib -static-pie -Wl,--entry=efi_main` 链接（meson 逐字：`Linker does not support -static-pie.` 为硬错误门），最终由 `elf2efi.py` 把 ELF 转 PE/COFF `.efi`。**真实构建门是 pyelftools（python3 `elftools` 模块）+ `-Defi=true` + 链接器支持 `-static-pie`，不是 gnu-efi。** → D2=A 的源码前置落在 **Python 链**（与 D1 LLVM、D3 EDK2 BaseTools 共享），无需新增 gnu-efi 源码树。

**【仓库事实】关键修正：P5 严格链当前并未编出 systemd-boot/bootctl，D2=A 不是"零新增顺手就有"**。team-lead 核验 P5 构建产物，两处一手证据（本评审已复核）：
- `build/strict-base/evidence/2026-12-15/artifacts/meson-setup.log` 逐字：
  ```
  Message: Skipping bootctl.1 because ENABLE_BOOTLOADER is false
  Message: Skipping systemd-boot.7 because ENABLE_BOOTLOADER is false
  Message: Skipping systemd-bless-boot.service.8 because ENABLE_BOOTLOADER is false
  Message: Skipping systemd-stub.7 because ENABLE_BOOTLOADER is false
  ```
- `build/strict-base/systemd-options.txt:116` 逐字：`efi                    = false`

→ 结论：同一份 systemd-255.7 源码树虽已在严格链，但 P5 以 `efi=false` + bootloader 关闭编译。D2=A 必须**重编 systemd，打开 `-Dbootloader=true -Defi=true`**，才能让 `src/boot/efi/` 产出 `systemd-bootx64.efi` 并启用 boot counting。这是"重编开关 + 补 pyelftools pin"的增量成本，不是新源码树成本。✅（可自举，但非零成本）

**判定（修正后）**：D2=A 零新增编译型源码树、不依赖 gnu-efi，但 **①须重编 systemd 打开 `-Dbootloader=true -Defi=true`（P5 现为关）**，**②新增 1 个 Python 依赖 pyelftools**（把 ELF 转 EFI），**③依赖链接器支持 `-static-pie`**。boot counting 是 systemd-boot 内建机制 + 树内 `bless-boot.c`/`boot-check-no-failures.c`，无需额外服务源码。✅

> 此结论确认并细化了旧规划 §4 的【未证实】项：`systemd-bless-boot.service` 对应源码 `bless-boot.c` **确在 v255.7 树内**，A/B 的 bless 可复用现成 unit，不必自写；但 P5 当前未编译它（见上方 meson-setup.log 逐字），需随 systemd 重编一并打开。

---

## 3. 自举可行性判定（D3=B）

### 3.1 严格链视角的完整依赖闭包

```
gcc 15.2.0（已有）─┬─→ NASM（新，C+make）
                   ├─→ ACPICA/iasl（新，+ bison/flex/m4 已有）
                   ├─→ CPython 3.x（新；ssl/zlib/ffi 视模块需求补）
                   │      └─→ pyelftools（新，公共领域）─→ systemd-boot EFI（复用 systemd 树）
                   └─→ EDK2 主树 + 14 submodule（新）
                              └─→ OpenSSL 3.5.7（Apache-2.0，强制编入 X64）
```

### 3.2 判定

1. **许可证层面：无硬阻断**。固件链涉及许可证 = BSD-2-Clause / BSD-3-Clause / BSD-2-Clause-Patent / MIT / Apache-2.0 / PSF-v2 / LGPL-2.1 / GPL-2.0（可选双许可宽松侧）。全部 OSI 放行，且**没有一项强制要求披露自身源码给第三方**（LGPL 用于 systemd-boot 静态产物需注意：LGPL-2.1 对静态链接有重分发条款，但 AOS 是整机自有发布、non-OSI 兼容边界内自用，需法务确认是否触发——标【未证实】，见 §5）。
2. **源码可得性层面：无硬阻断**。所有组件可从官方 git/tarball 获取并固定 SHA256；gcc/m4/bison/flex 严格链已具备，消除了最难的引导型依赖。
3. **工程层面：重但可控**。相比 D3=A 摄入 1–2 人天，D3=B 需逐项纳入 4 树 + 1 包、处理 CPython 模块依赖、EDK2 首次构建调试（BaseTools 编译、submodule 初始化、.dsc 配置）、systemd-boot 交叉编译。【推断】固件链本体 **12–18 人天**，A/B 与 evidence 另计（与 D3=A 相同）。
4. **口径纯度：D3=B 比 D3=A 更符合硬约束**。D3=A 的"外部固件不算严格链产物"是明确让步；D3=B 使固件首次成为可复现的严格链产物，直接支撑"自主完整编译发布"。

---

## 4. 许可证与 blob 风险清单

### 4.1 14 submodule 许可证逐一（全部【事实+URL】，经各仓 LICENSE 文件/GitHub license API 核实）

| # | 组件 | 许可证 | 来源 URL |
|---|---|---|---|
| 1 | openssl 3.5.7 | **Apache-2.0** | https://raw.githubusercontent.com/openssl/openssl/8cf17aa…/LICENSE.txt |
| 2 | edk2-cmocka | BSD-2-Clause-Patent（GitHub `NOASSERTION`，文件内 `SPDX-License-Identifier: BSD-2-Clause-Patent`） | https://api.github.com/repos/tianocore/edk2-cmocka/license |
| 3 | oniguruma | BSD-2-Clause 变体（"Oniguruma LICENSE"，2 条 BSD 条件） | https://api.github.com/repos/kkos/oniguruma/license |
| 4 | brotli（MdeModulePkg） | MIT | https://api.github.com/repos/google/brotli/license |
| 5 | brotli（BaseTools） | MIT（同上仓库） | 同上 |
| 6 | jansson | MIT（含 dtoa.c 例外，仍宽松） | https://api.github.com/repos/akheron/jansson/license |
| 7 | googletest | BSD-3-Clause | https://api.github.com/repos/google/googletest/license |
| 8 | edk2-subhook | BSD-2-Clause | https://api.github.com/repos/tianocore/edk2-subhook/license |
| 9 | pylibfdt（libfdt） | 双许可 BSD-2-Clause **OR** GPL-2.0（仓内 `BSD-2-Clause` 与 `GPL` 两文件并存） | https://api.github.com/repos/devicetree-org/pylibfdt/contents/ |
| 10 | mipisyst | BSD-3-Clause | https://api.github.com/repos/MIPI-Alliance/public-mipi-sys-t/license |
| 11 | mbedtls | 双许可 **Apache-2.0 OR GPL-2.0-or-later** | https://api.github.com/repos/ARMmbed/mbedtls/contents/LICENSE |
| 12 | libspdm | BSD-3-Clause | https://api.github.com/repos/DMTF/libspdm/license |
| 13 | TPM（TCG） | BSD 2 条许可（GitHub `NOASSERTION`，正文为 BSD License） | https://api.github.com/repos/TrustedComputingGroup/TPM/license |
| 14 | libtl（transfer-list） | 双许可 MIT **OR** GPL-2.0-or-later | https://api.github.com/repos/TF-Shared/transfer-list-library/license |

**汇总**：4 个含 GPL 选项的组件（#9/#11/#14 + ACPICA）**均可取宽松侧**（BSD/MIT/Apache），不产生 GPL 传染。全部宽松或可选宽松 → **与"完全开源可控"口径一致**。

### 4.2 blob / 闭源风险点（逐字来源 OvmfPkg/README，https://raw.githubusercontent.com/tianocore/edk2/master/OvmfPkg/README ）

| 风险点 | 一手原文 | 是否强制 | 规避方式 |
|---|---|---|---|
| iPXE NIC 预编译驱动 | `The qemu source distribution contains prebuilt binaries of these drivers (and of course allows one to rebuild them from source as well).` | 否（仅网络/PXE 场景） | 最小镜像不开 `NETWORK_HTTP_BOOT_ENABLE` / 不依赖 PXE；或从 iPXE 源码重建（GPLv2） |
| Intel E1000 专有驱动 | `Intel's proprietary E1000 NIC driver can be embedded ... Copy the E3522X2.EFI driver binary ... Add "-D E1000_ENABLE"` | 否（仅 `-D E1000_ENABLE`） | **禁止**加 `E1000_ENABLE`；用树内 `OvmfPkg/VirtioNetDxe` |
| Secure Boot 默认密钥 | `By default, OVMF is not shipped with any SecureBoot keys installed.` | 否 | 本轮不开 `SECURE_BOOT_ENABLE`（与旧规划一致） |
| edk2-non-osi 仓 | Getting Started 提到 `Content that is not released under an accepted open source license can be found at https://github.com/tianocore/edk2-non-osi` | **否**（不在 14 submodule 内，不在构建路径） | 不引入该仓；provenance 记录中显式声明未使用 |

**结论**：核心 OVMF X64 冷启路径**无强制二进制 blob**，所有风险点均为可选特性且可关闭/可源码重建。这修正了旧规划 §3.2 中"iPXE 预编译二进制"给人的"固件链含 blob"印象——它只在网络启动场景相关。

---

## 5. 硬阻断与可解项

### 5.1 硬阻断（必须解决才能维持"完全开源可控"口径）

**一手证据层面：未发现许可证或源码可得性的硬阻断。** 以下几项是"若不满足则口径破裂"的前置条件，列为硬门槛（非已发生的问题）：

| # | 硬门槛 | 依据 | 状态 |
|---|---|---|---|
| H1 | CPython 若需 ssl/zlib/ffi 模块，必须先把 zlib/openssl/libffi 以源码 pin 纳入严格链 | devguide 可选依赖清单 + sources.lock 无这三项 | ⚠️ 未纳入；最小 CPython 可暂缓 |
| H2 | systemd-boot 构建必须把 pyelftools 纳入严格链，**并重编 systemd 打开 `-Dbootloader=true -Defi=true`**（P5 现为 `efi=false`/bootloader false，未编出该 EFI） | elf2efi.py `from elftools... import` + sources.lock 无此项 + meson-setup.log/systemd-options.txt 逐字 | ⚠️ 均未纳入/未打开 |
| H3 | 14 submodule 必须逐 pin 固定 SHA256，禁止 `--recursive` 拉取浮动 HEAD | D3=B 定义 + 现有 sources.lock 纪律 | ⚠️ 待建 |
| H4 | 宿主机 iasl/NASM/Python 一律不得混入构建（与 bison/flex/m4 同纪律） | sources.lock 注释逐字 | ⚠️ 待明确写入 |
| H5 | LGPL-2.1（systemd-boot）静态 EFI 产物的重分发合规 | meson.build SPDX `LGPL-2.1-or-later` | 【未证实】需法务确认自用/发布边界 |

### 5.2 可解项（有明确一手方案）

1. **iasl 的 bison/flex/m4 依赖** → 严格链已 pin 源码，直接复用（§2.5）。
2. **NASM 的 perl/autoconf** → 用 release tarball 而非 git checkout，绕开（§2.4）。
3. **CPython 模块依赖** → 最小构建只编 stdlib；需要时按 devguide 逐项补 zlib/openssl/libffi 源码 pin（§2.6）。
4. **OpenSSL 3.5.7** → Apache-2.0，从 pin `8cf17aa…` 源码构建；作为 OVMF 强制依赖正面纳入，不做例外声明（§2.3）。
5. **iPXE / E1000 blob** → 关闭网络启动 / `E1000_ENABLE`，或 iPXE 从源码重建（§4.2）。
6. **boot counting bless** → 复用树内 `bless-boot.c` / `boot-check-no-failures.c`，不自写 unit（§2.7）。
7. **systemd-boot 重编开关** → 同一份 systemd-255.7 源码树用 `-Dbootloader=true -Defi=true` 重编（P5 现为 `efi=false`），不引入 gnu-efi（自带 `libefi_sources` + elf2efi.py，§2.7）。

---

## 6. 与 D2=A（systemd-boot）组合的最小实施顺序【推断】

按"先建工具、后编固件、再接引导、最后回滚与固化证据"的依赖顺序，每步给出可验收门：

| 步骤 | 动作 | 源文件/产物 | 依赖 | 验收门 |
|---|---|---|---|---|
| S1 | 锁定并摄入工具链源码：CPython、NASM、ACPICA、pyelftools（追加到 `sources.lock`，逐项 SHA256） | `build/strict-base/pins/sources.lock` | 无 | 每个新源有 pin 且 `sha256sum -c` PASS；无宿主件混入 |
| S2 | 用 gcc 15.2.0 自编 CPython（最小 stdlib）+ NASM + iasl（复用已锁 bison/flex/m4） | `build/strict-chain/tools/`（新建） | S1 | `nasm -v`、`iasl -v`、`python3 -V` 均来自严格链构建目录，非 `/opt/homebrew` / 宿主 |
| S3 | 初始化 EDK2 + 14 submodule 到固定 commit（OpenSSL=`8cf17aa…`），编 BaseTools | `build/uefi/edk2/`（新建）、submodule pins | S2 | `git submodule status` 全部匹配 pin；`make -C BaseTools` 成功 |
| S4 | 构建 OVMF X64（关闭 E1000/PXE/SecureBoot）产出 OVMF.fd | `build/uefi/firmware/`（新建） | S3 | `OvmfPkg/build.sh -a X64` 退出 0；固件内无 E3522X2/E1000 blob 痕迹 |
| S5 | 用 `-Dbootloader=true -Defi=true` **重编**同一 systemd 255.7 树（P5 现为 `efi=false`，未编入）产出 `systemd-bootx64.efi`；elf2efi.py 用严格链 pyelftools；不引入 gnu-efi | `build/strict-base/`（复用 systemd 源，新 build dir 避免污染 P5 产物） | S2 | meson 不再打印 `Skipping systemd-boot.7 ...`；产物 PE/COFF 头有效；`bootctl` 识别；LGPL 合规记录（H5） |
| S6 | ESP 布局改造：GRUB → systemd-bootx64.efi + BLS `.conf`；保留 `CONFIG_EFI_STUB=y` 门 | `prepare-disk.sh`、`run-qemu.sh` | S4,S5 | `--mode uefi` 3/3 冷启，串口含 `AOS_UEFI_PASS_THROUGH=yes` |
| S7 | A/B + boot counting：GPT 3 分区 + `aos-a.conf` / `aos-b+3.conf`，复用树内 bless unit | `prepare-disk.sh`、A/B 脚本 | S6 | 3 次失败自动回落；成功 bless 去 `+N`；active slot hash 不变 |
| S8 | 证据固化 + 决策记录 | `build/minimal-vm/evidence/…/uefi/`、`deliverables/` | S7 | 3 份串口日志 + manifest；provenance 记录固件为严格链产物（非 external pass-through）；H1–H5 逐条签账 |

**依赖图**：S1 → S2 → S3 → S4 → S6 → S7 → S8；S5 与 S3/S4 可并行（都依赖 S2），在 S6 汇合。

**优先级提示（产品判断）**：S2 是整条链的关键路径与最大风险点（CPython/NASM/iasl 首次自编）。建议**先做一个 S2 的时间盒 spike**——若 3 天内无法稳定产出严格链 CPython + iasl，则应回到老道面前如实上报"D3=B 成本上修"，而不是默默降级为 D3=A（口径欺骗）。

---

## 7. 全局否决条件（本评审新增）

- 出现"为省事用宿主 `/usr/bin/gcc` 之外的宿主 iasl/NASM/Python/pyelftools 混入固件构建" → 停，违反 H4。
- 出现"14 submodule 用浮动 HEAD 或漏 pin OpenSSL 版本" → 停，固件不可复现。
- 出现"为网络启动引入 `E1000_ENABLE` 或未记录 provenance 的 iPXE 预编译 blob" → 停，违反硬约束。
- 出现"LGPL systemd-boot 合规未经确认就宣称完全开源可控" → 停，先解决 H5。
- 若 S2 spike 失败却以"固件暂不算严格链产物"写入文档 → 停，这正是 D3=B 明确否决的口径。

---

## 8. 未证实 / 需后续实测

1. 【未证实】LGPL-2.1 systemd-boot 静态 EFI 产物在本项目发布模式下的合规边界（H5）。已尝试 URL：`meson.build` SPDX 头（已得），法务判定需团队外部确认。
2. 【未证实】ACPICA release tarball 是否随附预生成 parser C（可绕过 bison/flex）。已尝试：`ACPICA.md` → 404。不影响结论。
3. 【未证实】EDK2 BaseTools 是否绝对只需 Python stdlib（无第三方包）。已尝试：`BaseTools/README` → 404；`build.py` 内无 pip 依赖声明，仅标准库调用。推断为"是"，待 S3 实测确认。
4. 【未证实】14 submodule 逐个全仓二进制 blob 穷尽扫描（§2.3 注）。摄入时应补 `file` 扫描。
5. 【未证实】CPython 最小 stdlib 构建对 zlib 的隐性依赖（部分 stdlib 模块如 `zipfile`/`gzip` 需 zlib）。若 BaseTools 触及此类模块须补 H1。

---

## 9. 一手资料 URL 全清单

**EDK2 / TianoCore**
- OvmfPkg/README（前置、构建、Secure Boot、iPXE/E1000 blob）：https://raw.githubusercontent.com/tianocore/edk2/master/OvmfPkg/README
- .gitmodules（14 submodule）：https://raw.githubusercontent.com/tianocore/edk2/master/.gitmodules
- OvmfTlsLibs.dsc.inc（OpenSSL 强制编入）：https://raw.githubusercontent.com/tianocore/edk2/master/OvmfPkg/Include/Dsc/OvmfTlsLibs.dsc.inc
- OvmfPkgX64.dsc（构建路径分析）：https://raw.githubusercontent.com/tianocore/edk2/master/OvmfPkg/OvmfPkgX64.dsc
- BaseTools build.py（Python 版本检查）：https://raw.githubusercontent.com/tianocore/edk2/master/BaseTools/Source/Python/build/build.py
- Getting Started（Python 3.7+）：https://www.tianocore.org/tianocore-wiki.github.io/development/tutorials-howto/getting_started_with_edk_ii.html
- Build Instructions：https://www.tianocore.org/tianocore-wiki.github.io/build-tooling/build-workflows/build_instructions.html
- Nasm Setup（2.15.05 推荐）：https://www.tianocore.org/tianocore-wiki.github.io/build-tooling/environment-setup/nasm_setup.html
- ASL Setup：https://www.tianocore.org/tianocore-wiki.github.io/build-tooling/environment-setup/asl_setup.html

**OpenSSL**
- submodule pin（GitHub API）：https://api.github.com/repos/tianocore/edk2/contents/CryptoPkg/Library/OpensslLib/openssl?ref=master
- VERSION.dat（3.5.7）：https://raw.githubusercontent.com/openssl/openssl/8cf17aaeb4599f8af87fefd810b5b5fee90fe69e/VERSION.dat
- LICENSE.txt（Apache-2.0）：https://raw.githubusercontent.com/openssl/openssl/8cf17aaeb4599f8af87fefd810b5b5fee90fe69e/LICENSE.txt

**14 submodule 许可证**
- cmocka：https://api.github.com/repos/tianocore/edk2-cmocka/license
- oniguruma：https://api.github.com/repos/kkos/oniguruma/license
- brotli：https://api.github.com/repos/google/brotli/license
- jansson：https://api.github.com/repos/akheron/jansson/license
- googletest：https://api.github.com/repos/google/googletest/license
- subhook：https://api.github.com/repos/tianocore/edk2-subhook/license
- pylibfdt/libfdt：https://api.github.com/repos/devicetree-org/pylibfdt/contents/
- mipisyst：https://api.github.com/repos/MIPI-Alliance/public-mipi-sys-t/license
- mbedtls：https://api.github.com/repos/ARMmbed/mbedtls/contents/LICENSE
- libspdm：https://api.github.com/repos/DMTF/libspdm/license
- TPM：https://api.github.com/repos/TrustedComputingGroup/TPM/license
- libtl：https://api.github.com/repos/TF-Shared/transfer-list-library/license

**NASM / ACPICA**
- NASM INSTALL：https://raw.githubusercontent.com/netwide-assembler/nasm/master/INSTALL
- NASM README（许可）：https://raw.githubusercontent.com/netwide-assembler/nasm/master/README.md
- NASM 文档 §1.1.1：https://www.nasm.us/doc/nasmdoc1.html
- ACPICA 仓库顶层文件列表：https://api.github.com/repos/acpica/acpica/contents/
- ACPICA LICENSE.BSD-3-Clause：https://raw.githubusercontent.com/open-acpica/acpica/master/LICENSE.BSD-3-Clause
- ACPICA Makefile.config：https://raw.githubusercontent.com/open-acpica/acpica/master/generate/unix/Makefile.config
- ACPICA iasl/Makefile（parser 生成规则）：https://raw.githubusercontent.com/open-acpica/acpica/master/generate/unix/iasl/Makefile

**CPython**
- devguide 从源码构建（依赖清单）：https://devguide.python.org/getting-started/setup-building/
- CPython 3.13 LICENSE：https://raw.githubusercontent.com/python/cpython/3.13/LICENSE

**systemd-boot（D2=A）**
- src/boot@v255.7：https://api.github.com/repos/systemd/systemd/contents/src/boot?ref=v255.7
- src/boot/efi@v255.7：https://api.github.com/repos/systemd/systemd/contents/src/boot/efi?ref=v255.7
- meson_options.txt（bootloader 开关）：https://raw.githubusercontent.com/systemd/systemd/v255.7/meson_options.txt
- src/boot/efi/meson.build（EFI 构建）：https://raw.githubusercontent.com/systemd/systemd/v255.7/src/boot/efi/meson.build
- tools/elf2efi.py（pyelftools 依赖）：https://raw.githubusercontent.com/systemd/systemd/v255.7/tools/elf2efi.py
- man/systemd-boot.xml（boot counting）：https://raw.githubusercontent.com/systemd/systemd/v255.7/man/systemd-boot.xml
- pyelftools LICENSE（公共领域）：https://api.github.com/repos/eliben/pyelftools/license

**仓库内事实**
- `/Users/amyyu12/Documents/aos/build/strict-base/pins/sources.lock`
- `/Users/amyyu12/Documents/aos/build/strict-base/README.md`
- `/Users/amyyu12/Documents/aos/build/strict-base/evidence/2026-12-15/artifacts/meson-setup.log`（`Skipping systemd-boot.7 ... ENABLE_BOOTLOADER is false` 逐字，D2=A 未编入证据）
- `/Users/amyyu12/Documents/aos/build/strict-base/systemd-options.txt`（:116 `efi = false`，D2=A 未编入证据）
- `/Users/amyyu12/Documents/aos/build/minimal-vm/run-qemu.sh`
- `/Users/amyyu12/Documents/aos/build/minimal-vm/prepare-disk.sh`
- `/Users/amyyu12/Documents/aos/deliverables/research/p8-plan-2026-12-16.md`（前序规划，本报告避免重复其 D3=A 分析）
- `/Users/amyyu12/Documents/aos/deliverables/research/p8-d1-bootstrap-preflight-2026-12-17.md`（D1 摸底；§1/§3 OpenSSL-libcrypto 与 Python/CMake/PyYAML 依赖，用于三链共享点呼应）

（完）
