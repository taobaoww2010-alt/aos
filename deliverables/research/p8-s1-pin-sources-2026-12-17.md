# P8-S1 新链源码 pin 一手查证报告

- 日期：2026-12-17
- 范围：为 D1(BPF clang/LLVM)、D2(systemd-boot)、D3(EDK2 固件) 三条新链补齐 `sources.lock` 所需的源码树
- 纪律：**纯只读查证**。未修改仓库任何文件（含 `sources.lock`），未联网安装任何包。所有 SHA256 均为官方一手发布值或从官方 tarball 本地实算后交叉核对，无编造/估算。
- 取证方式：用 `curl` 抓取官方页面/API 到 `/tmp` 只读核验；对可从官方 URL 下载的 tarball 一律 `shasum -a 256` 本地复算，凡有官方清单/第三方权威清单的一并交叉核对。

---

## 0. 结论摘要（TL;DR）

1. **7 类源码全部拿到真实 SHA256**，均可直接进 pin 表；没有一项需要"编造值充数"。
2. **CPython 选 3.11.x 是最优解**（不是最新 3.13）：三链交集下限是 Python≥3.10（pyelftools 0.33 / PyYAML 6.x 均要求 ≥3.10），而 Python 3.12 移除 `distutils`（PEP 632）会打断老式 `setup.py` 工具链；3.11 安全支持到 2027-10（PEP 664）。主推 **3.11.18**（最新补丁、安全），另给 **3.11.1 distfiles**（来源类别统一）备选。
3. **NASM / elfutils 的上游不发布 SHA256 清单**：值系从官方 tarball 本地实算；NASM 用 Gentoo 官方 Manifest 的 SHA512、elfutils 用 sourceware 官方 `sha512.sum` 逐字节交叉核对通过。已在下表标注置信度，不冒充"官方清单值"。
4. **加分项有结果**：CPython(3.11.1/3.8.16) 与 zlib(1.3.1) 可从 live-bootstrap distfiles 拿到（来源类别与现有 m4/bison/flex 统一）；NASM、ACPICA 在 live-bootstrap 中**不存在**。
5. **ACPICA parser 悬案已解**：release tarball 只随附部分 `.tab.c`（dtparser/prparser/dtcompilerparser），**iasl 主解析器仍在构建期由 bison+flex 生成** → 仍需 m4/bison/flex（已在严格链 pin），无新增依赖。

---

## 1. 取证方法与置信度分级

| 级别 | 含义 | 本报告中的组件 |
|---|---|---|
| **A｜官方清单直接给出 SHA256** | 官方下载页 / API `digest` / `.sha256` 旁车文件 / live-bootstrap `sources` 明文给出，且本地复算一致 | CPython(python.org 页面)、pyelftools(PyPI JSON)、ACPICA(GitHub Releases `digest`)、zlib 1.4(zlib.net 首页)、OpenSSL 3.5.7/3.5.10(官方 `.sha256`)、CPython 3.11.1 与 zlib 1.3.1(live-bootstrap) |
| **B｜官方产物本地实算 + 独立权威交叉核对** | 上游不发布 SHA256；从官方 URL 下载后本地实算 SHA256，并用官方/权威渠道发布的 SHA512 逐字节核对同一文件 | NASM 2.16.03 `.tar.xz`（Gentoo `dev-lang/nasm/Manifest` 的 SHA512 精确匹配）、elfutils 0.197（sourceware `sha512.sum` 精确匹配） |

> 置信度 B 的两个值仍是**真实 SHA256**（来自官方 tarball 字节流），可在构建机首次摄入时以 `sha256sum -c` 再次确认——这正是 `check_pin()` 的本职，不构成"未证实"。

---

## 2. 【核心】可直接粘贴进 sources.lock 的 pin 表

格式与现有锁一致：`<sha256>  <文件名>  <来源>`。来源类别沿用 `lab / distfiles / upstream` 定义。

```
# --- P8 新链工具链源码（S1 摄入候选；2026-12-17 一手查证）---
# CPython 3.11.18 — 三链共享(D1 LLVM/D2 elf2efi.py/D3 EDK2 BaseTools)；选 3.11 理由见 §3.1
9120e0a653868f6e3698d36cdd99e5a58903ec9469e448f21d98f7b16d8fa290  Python-3.11.18.tar.xz       upstream
# NASM 2.16.03 — D3 EDK2 汇编器(TianoCore 推荐≥2.15.05)；tarball 自带 configure，绕开 perl/autoconf【置信度B】
1412a1c760bbd05db026b6c0d1657affd6631cd0a63cddb6f73cc6d4aa616148  nasm-2.16.03.tar.xz          upstream
# ACPICA/iasl 20260930 — D3 DSDT 编译器；仍需 m4/bison/flex(已在锁内)
aa18901b92e30749be0edc3081c8d550c61fce4fa37546fc6a65d367a4ae71a5  acpica-unix-20260930.tar.gz  upstream
# pyelftools 0.33 — D2 systemd-boot 的 elf2efi.py 依赖(公共领域)；要求 Python≥3.10
660d82dcbeb8e83d1702bd97f223f761625da06111c0cc988eac6b8ab0c1b61f  pyelftools-0.33.tar.gz       upstream
# zlib 1.4 — D1(libbpf/bpftool) 与 D3(CPython 完整模块)共享；LLVM 要求≥1.2.3.4
02dd159783677a749c04adbdd02b55b8a2bcc7e054f51b76b549199a916ad584  zlib-1.4.tar.gz              upstream
# elfutils(libelf) 0.197 — D1 libbpf 内部依赖【置信度B】
1fdf525f22dcf796d99a99ba3ea00a1f7b1ae5421bc62e8443a708920b99b904  elfutils-0.197.tar.bz2       upstream
# OpenSSL 3.5.7 — D3 EDK2 submodule pin 8cf17aa…，OVMF X64 强制编入；勿随意升级(EDK2 patch 按版本)
a8c0d28a529ca480f9f36cf5792e2cd21984552a3c8e4aa11a24aa31aeac98e8  openssl-3.5.7.tar.gz         upstream
# OpenSSL 3.5.10 — D1 bpftool 独立系统 libcrypto；当前 3.5 LTS(EOL 2030-04-08)；与上行角色不同、并存
809c73022dfbda5dc7c6c6908cb838d59cbbace61c02f4e6b5cbf0b3c456ca03  openssl-3.5.10.tar.gz        upstream
```

### 2.1 来源类别统一替代行（可选，二选一，勿与上行同时摄入同一组件）

若优先与现有 `distfiles` 来源类别统一（可信度更高、避免新增 upstream 通道），可用下列行**替换**对应组件：

```
85879192f2cffd56cb16c092905949ebf3e5e394b7f764723529637901dfb58f  Python-3.11.1.tar.xz         distfiles
9a93b2b7dfdac77ceba5a558a580e74667dd6fede4585b91eefb60f03b72df23  zlib-1.3.1.tar.gz            distfiles
```

> 注意：CPython 3.11.1 为 2022-12 版本，未含后续 4 年 CVE 修复；安全敏感场景仍建议主表的 3.11.18。NASM / ACPICA **无法**从 distfiles 取得（§5）。

### 2.2 NASM 其它已核实候选（版本/格式备选）

```
5bc940dd8a4245686976a8f7e96ba9340a0915f2d5b88356874890e207bdb581  nasm-2.16.03.tar.gz          upstream
f504227b2f529e658d41629075f0503b38d67d790af345f34eba4af60c6a5998  nasm-3.02.tar.gz             upstream
```

---

## 3. 逐组件详述

### 3.1 CPython —— 推荐 3.11.18（备选 3.11.1 distfiles）

**版本选择理由（关键判断，不盲目追新）：**
- 三链下限：
  - D1：LLVM 官方文档 `GettingStarted` 一手原文 `python >=3.8`、`PyYAML >=5.1`；CMake≥3.31。
  - D3：TianoCore BaseTools 需 Python≥3.7（`build.py` 一手核实，见 D3 报告）。
  - D2：`elf2efi.py` 需 pyelftools；**PyPI 一手元数据：pyelftools 0.33 的 `requires_python = >=3.10`**，PyYAML 6.0.5 同为 `>=3.10`。
- 有效下限因此抬到 **Python≥3.10**。
- 为什么不选最新 3.13.17：**Python 3.12 起 `distutils` 被移出标准库（PEP 632 一手原文：\"Code that imports distutils will no longer work from Python 3.12\"）**，而 LLVM 侧声明的最低 PyYAML 5.1 正是依赖旧式 `setup.py`/distutils 构建；自举链应尽量避开这一代际断裂。3.13 还叠加更多 stdlib 清理，风险更高。
- 为什么选 3.11：**满足 ≥3.10 全部约束、规避 3.12 的 distutils 断层、安全支持至 2027-10（PEP 664 一手：source-only security fixes until October 2027）**，是"稳定 + 兼容 + 可维护"的交集最优解。
- 主推 **3.11.18**（2026-10-25，3.11 线最新补丁）；来源统一替代为 **3.11.1**（live-bootstrap distfiles，2022-12）。

| 项 | 值 |
|---|---|
| 官方 URL（3.11.18） | https://www.python.org/ftp/python/3.11.18/Python-3.11.18.tar.xz （页面：https://www.python.org/downloads/release/python-31118/） |
| SHA256（3.11.18） | `9120e0a653868f6e3698d36cdd99e5a58903ec9469e448f21d98f7b16d8fa290` — python.org 页面公示 + 本地下载复算一致 → **【已证实·A】** |
| 官方 URL（3.11.1） | https://www.python.org/ftp/python/3.11.1/Python-3.11.1.tar.xz |
| SHA256（3.11.1） | `85879192f2cffd56cb16c092905949ebf3e5e394b7f764723529637901dfb58f` — live-bootstrap `steps/python-3.11.1/sources` + 本地下载复算一致 → **【已证实·A】** |
| 许可证 | PSF License v2（CPython `LICENSE` 一手：\"Python software and documentation are licensed under the Python Software Foundation License Version 2\"；2.2+ 均 GPL-compatible） |
| 备注 | 核心解释器只需 C 编译器（devguide 一手）；完整模块（zlib/ssl）另需 §3.5/§3.6 依赖。 |

### 3.2 NASM —— 推荐 2.16.03（3.02 为最新备选）

| 项 | 值 |
|---|---|
| 版本理由 | TianoCore `nasm_setup.html` 一手：\"NASM 2.15.05 is the recommended minimum version.\" 2.16.03(2024-04) 成熟、Gentoo 仍 pin、与 EDK2 组合验证充分；3.02(2026-06-28) 太新，固件链保守起见不作首选。 |
| 官方 URL | https://www.nasm.us/pub/nasm/releasebuilds/2.16.03/nasm-2.16.03.tar.xz （目录：https://www.nasm.us/pub/nasm/releasebuilds/2.16.03/） |
| SHA256（`.tar.xz`） | `1412a1c760bbd05db026b6c0d1657affd6631cd0a63cddb6f73cc6d4aa616148` → **【已证实·B】** |
| SHA256（`.tar.gz`） | `5bc940dd8a4245686976a8f7e96ba9340a0915f2d5b88356874890e207bdb581` → **【已证实·B】** |
| SHA256（3.02 `.tar.gz`） | `f504227b2f529e658d41629075f0503b38d67d790af345f34eba4af60c6a5998` → **【已证实·B】** |
| 交叉核对 | nasm.us **不发布任何 SHA256/SHA512 清单**（已尝试 `SHA256SUMS`、`sha256sums.txt`、`.tar.gz.sha256` → 均 404）。本地实算 `.tar.xz` 的 SHA512 = `0c706e41a9c33e1ac3bad5056e8bf8cbcd51785b551a6e34ce7d0d723df8eaab8603a033e89b3dcda1004b558f9e9ef3196691500f10d8201bf47a323a516f84`，与 Gentoo `dev-lang/nasm/Manifest` 公示值**逐字节一致**。 |
| 许可证 | BSD-2-Clause（nasmdoc §1.1.1 / GitHub README 一手："simplified (2-clause) BSD license"） |
| tarball 优势（已核实） | tarball 内含 `configure`、`configure.ac`、`Makefile.in` → 直接 `./configure && make`，**绕开 git 构建所需的 perl/autoconf**，与严格链现状吻合。 |

### 3.3 ACPICA / iasl —— 推荐 20260930

| 项 | 值 |
|---|---|
| 版本理由 | acpica.org 官方 Downloads 页指向 GitHub `open-acpica/acpica` releases；最新非 pre-release tag = `20260930`（2026-09-30，GitHub API `prerelease: false`）。 |
| 官方 URL | https://github.com/open-acpica/acpica/releases/download/20260930/acpica-unix-20260930.tar.gz |
| SHA256 | `aa18901b92e30749be0edc3081c8d550c61fce4fa37546fc6a65d367a4ae71a5` — GitHub Releases API `digest: sha256:` 字段 + 本地下载复算一致 → **【已证实·A】** |
| 许可证 | 双许可 **BSD-3-Clause OR GPL-2.0-only**（仓库顶层 `LICENSE.BSD-3-Clause` / `LICENSE.GPL-2.0-only`）；严格链取 BSD 侧。 |
| parser 问题（悬案已解） | tarball **只随附部分**预生成文件：`source/compiler/{dtcompilerparser,dtparser,prparser}.tab.c`。但 `generate/unix/iasl/Makefile` 一手显示 `YACC=bison`、`LEX=flex`，主 ASL 解析器 `aslcompilerparse.c` 由 `aslparser.y` 经 `$(MACROPROC)`+bison 在构建期生成，lexer `aslcompilerlex.c` 由 flex 生成。→ **iasl 构建仍需 bison+flex+m4**（已在 sources.lock pin，且明确禁用宿主版本），无新增依赖。**修正 D3 报告中"【未证实】release tarball 是否随附预生成 parser C"**：部分随附，但不足以绕过 bison/flex。 |
| 其他依赖 | Makefile 注释 `gcc should be version 4 or greater`，gcc 15.2.0 满足。 |

### 3.4 pyelftools —— 推荐 0.33

| 项 | 值 |
|---|---|
| 版本理由 | 最新 stable = 0.33（PyPI JSON `info.version`）；systemd v255.7 `tools/elf2efi.py` 一手 imports 为 `elftools.elf.{constants,elffile,enums,relocation}`，属稳定 API。 |
| 官方 URL | https://files.pythonhosted.org/packages/a3/11/767522582afab1b884d277de0e6e011640cb9d7292a38694b4b1a1df1ae8/pyelftools-0.33.tar.gz （或 PyPI：https://pypi.org/pypi/pyelftools/0.33/） |
| SHA256 | `660d82dcbeb8e83d1702bd97f223f761625da06111c0cc988eac6b8ab0c1b61f` — PyPI JSON `digests.sha256` + 本地下载复算一致 → **【已证实·A】** |
| 许可证 | **公共领域**（PyPI `license: Public domain`；GitHub API 首句 "pyelftools is in the public domain"）——无合规义务，但仍须作源码 pin 纳入严格链。 |
| 兼容约束 | `requires_python: >=3.10` → 这是把 CPython 下限从 3.8 抬到 3.10 的直接原因之一。 |
| 备选 | 0.32 `6de90ee7b8263e740c8715a925382d4099b354f29ac48ea40d840cf7aa14ace5`；0.31 `c774416b10310156879443b81187d182d8d9ee499660380e645918b50bc88f99`（PyPI JSON 同字段）。 |

### 3.5 zlib —— 推荐 1.4（备选 1.3.1 distfiles）

| 项 | 值 |
|---|---|
| 版本理由 | zlib.net 首页当前 stable = 1.4，且首页逐格式公示 SHA-256；LLVM 要求 ≥1.2.3.4，1.4 满足。D1(libbpf/bpftool `-lz`) 与 D3(CPython 完整模块 `zlib`) 共用一份。 |
| 官方 URL | https://zlib.net/fossils/zlib-1.4.tar.gz |
| SHA256 | `02dd159783677a749c04adbdd02b55b8a2bcc7e054f51b76b549199a916ad584` — zlib.net 首页公示 "tar.gz format (1472K, SHA-256 hash …)" + 本地下载复算一致 → **【已证实·A】** |
| 备选格式 | 1.4 `.tar.xz`：`4f11c512053d7bab8d9e9b89bde3575add3e4c50a383b42ef6cb837035fc5a7c`（zlib.net 首页公示）。 |
| 许可证 | zlib license（`madler/zlib` LICENSE "provided 'as-is'"）。 |
| distfiles 备选 | 1.3.1 `9a93b2b7dfdac77ceba5a558a580e74667dd6fede4585b91eefb60f03b72df23`（live-bootstrap `steps/zlib-1.3.1/sources`；与 zlib.net fossils 本地复算一致）→ **【已证实·A】**。 |

### 3.6 elfutils (libelf) —— 推荐 0.197

| 项 | 值 |
|---|---|
| 版本理由 | sourceware 官方 \"Last release\" = 0.197（elfutils 官网/邮件列表一手）；libbpf 内部依赖 libelf，必须。 |
| 官方 URL | https://sourceware.org/elfutils/ftp/0.197/elfutils-0.197.tar.bz2 |
| SHA256 | `1fdf525f22dcf796d99a99ba3ea00a1f7b1ae5421bc62e8443a708920b99b904` → **【已证实·B】** |
| 交叉核对 | sourceware 只发布 **SHA512**（该目录 `sha512.sum` 一手）：`66287a189cf939216e87781e3376908f5ac7ae0c1ba9f20424bbcf1696257475de736b01727ca3d1eba5c57197e141c6e46633546dd3aac30b7faed9b40f0782`，本地对同一 tarball 实算 SHA512 精确匹配。 |
| 许可证 | 库 **LGPLv3+（或 GPLv2+）**、独立程序 GPLv3+（elfutils 官网/NEWS 一手："dual GPLv2+/LGPLv3+" for libraries）。静态链接进严格链产物，需在分发口径记录。 |
| 构建注意 | elfutils 依赖较多（zlib/lzma/zstd/bzip2/json-c 等）；最小 libelf 可 configure 关闭 debuginfod/dw 等可选件（D1 报告已有工程判断），不影响 pin 本身。 |

### 3.7 OpenSSL —— 两个版本、两种角色（分别说明）

| 角色 | 版本 | SHA256 | 证实状态 |
|---|---|---|---|
| **D3 EDK2 强制**（OVMF X64 无条件编入） | 3.5.7 | `a8c0d28a529ca480f9f36cf5792e2cd21984552a3c8e4aa11a24aa31aeac98e8` | **【已证实·A】** |
| **D1 bpftool 独立系统 libcrypto** | 3.5.10 | `809c73022dfbda5dc7c6c6908cb838d59cbbace61c02f4e6b5cbf0b3c456ca03` | **【已证实·A】** |

- **为何 3.5.7 不能随便升到 3.5.10（EDK2 角色）**：EDK2 `CryptoPkg/Library/OpensslLib/openssl` submodule pin `8cf17aaeb4599f8af87fefd810b5b5fee90fe69e`；GitHub API 解析 `openssl-3.5.7` annotated tag → 正好指向该 commit，`.sha256` 旁车文件与本地下载复算一致。EDK2 的 CryptoPkg patch 集按版本制作，换版本需同步换 patch，属独立工程决策，不在本次"照单 pin"范围。
- **为何独立系统库选 3.5.10**：openssl.org `source/` 一手：当前 3.5 LTS = 3.5.10（2026-12-01，EOL 2030-04-08），页面明确"所有未列出版本已 out of support"→ 3.5.7 作系统库已停止支持；bpftool `-lcrypto` 用 3.5.10 更稳。二者 tarball 不同、角色不同，**并存不冲突**。
- 官方 URL：https://github.com/openssl/openssl/releases/download/openssl-3.5.7/openssl-3.5.7.tar.gz 、https://github.com/openssl/openssl/releases/download/openssl-3.5.10/openssl-3.5.10.tar.gz
- `.sha256` 旁车：在同名 URL 后加 `.sha256`（本地抓取值与上表一致）。
- 许可证：**Apache-2.0**（`LICENSE.txt` 首行 "Apache License / Version 2.0, January 2004"）。

---

## 4. 与现有 sources.lock 的一致性核对

现有 `m4-1.4.19 / bison-3.8.2 / flex-2.6.4` 三行来源类别为 `distfiles`。本次直接抓取 live-bootstrap `steps/*/sources` 核对：

| 组件 | 现有 sources.lock SHA256 | live-bootstrap sources SHA256 | 一致 |
|---|---|---|---|
| m4-1.4.19 | `63aede5c…af96` | `63aede5c6d33b6d9b13511cd0be2cac046f2e70fd0a07aa9573a04a82783af96` | ✅ |
| bison-3.8.2 | `9bba0214…5bf2` | `9bba0214ccf7f1079c5d59210045227bcf619519840ebfa80cd3849cff5a5bf2` | ✅ |
| flex-2.6.4 | `e87aae03…e995` | `e87aae032bf07c26f85ac0ed3250998c37621d95f8bd748b31f15b33c45ee995` | ✅ |

→ `distfiles` 类别定义（"来自 live-bootstrap distfiles/，校验和取自 steps/*/sources"）属实，本报告 §2.1 的替代行可放心采用。

---

## 5. 加分项：live-bootstrap distfiles 可得性核查

一手来源：`github.com/oriansj/live-bootstrap` 已迁移，现址 **fosslinux/live-bootstrap**（`api.github.com/repos/fosslinux/live-bootstrap`，default branch `master`），逐个读 `steps/*/sources`。

| 组件 | 能否从 distfiles 取得 | 版本 / SHA256（`steps/*/sources` 明文） | 说明 |
|---|---|---|---|
| CPython | ✅ 能 | `python-3.11.1`: `85879192…dfb58f`（Python-3.11.1.tar.xz）；`python-3.8.16`: `d85dbb3774132473d8081dcb158f34a10ccad7a90b96c7e50ea4bb61f5ce4562`。另有 2.x/3.1/3.3/3.4 老版本。 | **无 3.11.18**。要最新安全补丁只能走 upstream；要来源统一用 3.11.1。 |
| zlib | ✅ 能 | `zlib-1.3.1`: `9a93b2b7…2df23` | 无 1.4。 |
| OpenSSL | ✅ 能（但版本不符） | `openssl-3.6.0`: `b6a5f44b7eb69e3fa35dbf15524405b44837a481d43d81daddde3ff21fcbb8e9` | EDK2 要 3.5.7、系统库建议 3.5.10，distfiles 的 3.6.0 **均不匹配**，故未采用。 |
| NASM | ❌ 不能 | steps/ 全部 146 个目录中**无 nasm** | 只能 upstream + 置信度 B（§3.2）。 |
| ACPICA/iasl | ❌ 不能 | steps/ 中**无 acpica/iasl** | 只能 upstream（§3.3）。 |

---

## 6. 待构建机获取清单

**无。** 本次请求的 7 类组件全部取得真实 SHA256 并进入 pin 表。

补充说明（不属"拿不到"，仅操作提醒）：
- **NASM / elfutils** 上游无官方 SHA256 清单，值为从官方 tarball 本地实算并经 SHA512 交叉核对（置信度 B）。构建机首次摄入时按现有 `check_pin()` 流程 `sha256sum -c` 复核即可。
- pyelftools / ACPICA / OpenSSL 的 Python 兼容性、systemd 255.7 与 pyelftools 0.33 的实测联动，属 S2/S5 阶段编译验证项，不影响 pin 的真实性。

---

## 7. 一手来源 URL 清单

- CPython 3.11.18：https://www.python.org/downloads/release/python-31118/ ；tarball https://www.python.org/ftp/python/3.11.18/Python-3.11.18.tar.xz
- Python 3.12 移除 distutils（PEP 632）：https://peps.python.org/pep-0632/
- Python 3.11 支持周期（PEP 664）：https://peps.python.org/pep-0664/
- LLVM Python≥3.8 / PyYAML≥5.1 / CMake≥3.31 与 `LLVM_MINIMUM_PYTHON_VERSION 3.8`：https://llvm.org/docs/GettingStarted.html ；https://raw.githubusercontent.com/llvm/llvm-project/main/llvm/CMakeLists.txt
- NASM 发布目录：https://www.nasm.us/pub/nasm/releasebuilds/2.16.03/ ；SHA512 交叉核对 https://raw.githubusercontent.com/gentoo/gentoo/master/dev-lang/nasm/Manifest ；TianoCore 推荐版本 https://www.tianocore.org/tianocore-wiki.github.io/build-tooling/environment-setup/nasm_setup.html
- ACPICA releases API：https://api.github.com/repos/open-acpica/acpica/releases/tags/20260930 ；iasl Makefile `YACC/LEX`：release tarball 内 `generate/unix/iasl/Makefile`
- pyelftools PyPI JSON：https://pypi.org/pypi/pyelftools/json （0.33 `digests.sha256`、`requires_python`、`license`）
- systemd v255.7 elf2efi.py：https://raw.githubusercontent.com/systemd/systemd/v255.7/tools/elf2efi.py
- zlib 官方首页（版本+SHA-256）：https://zlib.net/ ；tarball https://zlib.net/fossils/zlib-1.4.tar.gz
- elfutils 官方：https://sourceware.org/elfutils/ftp/0.197/sha512.sum ；tarball https://sourceware.org/elfutils/ftp/0.197/elfutils-0.197.tar.bz2
- OpenSSL 源码页：https://www.openssl.org/source/ ；`.sha256` 旁车 https://github.com/openssl/openssl/releases/download/openssl-3.5.7/openssl-3.5.7.tar.gz.sha256 ；tag→commit https://api.github.com/repos/openssl/openssl/git/tags/6ca677c395a4ae4472a12c5857c122ec33b36f66
- live-bootstrap distfiles：https://api.github.com/repos/fosslinux/live-bootstrap/contents/steps?ref=master ；`steps/python-3.11.1/sources`、`steps/zlib-1.3.1/sources`、`steps/openssl-3.6.0/sources`

---

## 8. 合规声明

本轮工作仅为只读查证：除本报告 `deliverables/research/p8-s1-pin-sources-2026-12-17.md` 外，未修改仓库任何文件；`build/strict-base/pins/sources.lock` 保持原样。所附 pin 行是**建议值**，实际写入需 team-lead 评审版本取舍（尤其 CPython 3.11.18 vs 3.11.1、NASM 2.16.03 vs 3.02、OA 版本角色）后决定。
