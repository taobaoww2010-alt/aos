# AOS 全源码自举链可行性验证报告

- 任务：Task #2「全源码自举链可行性验证（最高风险）」
- 作者：software-architect（Bob）
- 日期：2026-12-09
- 实验机：构建 VM `ssh -p 2222 ubuntu@192.168.31.164`（Ubuntu 22.04，kernel 5.15.0-203，16 vCPU / 15 GiB / 470G 空闲，gcc 11.4.0，g++ 11.4.0）
- 实验目录：`~/aos-bootstrap/`（未触碰 `~/aos/` 与 `compositor/`；构建用低并发，load average 峰值 5.85，未干扰工程师的 `make -j10`）

---

## 0. 结论摘要（先给判定）

**「零不透明预编译二进制 + Rust 进基线」在原理上可成立，但当前没有任何现成链路可一次跑通，需自建约三段未验证的补齐工程；且严格意义上无法消除「固件/BIOS」这一硬件层。** 建议采用「一次性从 hex0 自举出可复现 stage-1 工具链+libc 基线并冻结校验，之后用该基线做常规源码构建」的务实路线，而非每次发布都从 256B 重跑全自举。

- 已验证跑通（本次实跑）：`256B hex0 种子 → stage0-posix → M2-Planet + mescc-tools`，43 秒完成，Phase 0 逐字节自洽（见 §2.A）。
- 上游文档声称但本次未复跑：`live-bootstrap → musl-1.2.5 + gcc-15.2.0 + linux-4.14.341 + grub-2.06`，且自认「无外部准备无法自举 / 自动化不可信」（见 §2、§3）。
- **缺口（任何项目都没做过）**：把 live-bootstrap 从 musl/4.14/无 systemd 扩到 **glibc + systemd + meson + ninja + 内核 6.18.67**；以及把 **cmake + LLVM + mrustc** 纳入自举链做 Rust。
- mrustc：`v0.12.0` 在本机 gcc 11.4 干净编译通过（3m29s）；但完整 rustc 1.91.1 自举未跑（rustc 源码包 602 MB，下载仅 ~33 KB/s，见 §2.B）。

---

## 1. 一手来源核实（全部于 2026-12-09 访问）

| 来源 | 关键原文（verbatim） |
|---|---|
| stage0-posix README `https://github.com/oriansj/stage0-posix` | "It bootstraps all these from a single 256 byte seed … The ultimate goal is for this to bootstrap all the way up to GCC. … Everything you need to go from Hex0 to GCC+Guile is just a kaem.run away." 以及 "**There is only one "missing" part that is not bootstrappable from the hex0 seed; a kernel.** This issue was solved in live-bootstrap thanks to … `https://github.com/ironmeld/builder-hex0.git` and thus solved up to the firmware level." |
| mrustc README `https://github.com/thepowersgang/mrustc` | "**Currently tested to fully bootstrap (with a binary-equal 1.91.1) version 1.90.0**"；依赖 "C++14-compatible compiler … `cmake` (at least 3.4.3, required for building llvm in rustc) … `python3`"；"x86-64 linux GNU (… fully bootstrap tested)"；"it's best to do `PARLEVEL=1`" |
| live-bootstrap README.rst `https://github.com/fosslinux/live-bootstrap` | "**Currently, there is no way to perform the bootstrap without external preparations! This is a currently unsolved problem.**"；"(All of this *can* be automated, but **not in a trustable way**.)"；拒绝清单："1. Binaries (apart from seed hex0, kaem, builder-hex0). 2. Any pre-generated configure scripts … 3. Pre-generated bison/flex … 4. Any source code/binaries downloaded within a software's build system … 5. Any non-free software."；QEMU 要求 "4+G RAM … a NIC with model E1000 … `-machine kernel-irqchip=split`" |
| live-bootstrap `steps/manifest` `…/master/steps/manifest` | 真实产物：`musl-1.2.5`、`gcc-15.2.0`、`binutils-2.41`、`linux-4.14.341-openela`、`grub-2.06`、`python-3.11.1`、`gperf-3.3`。**全文无 `glibc` / `systemd` / `meson` / `ninja` / `cmake`**。 |
| live-bootstrap `parts.rst` `…/master/parts.rst` | "the `builder-hex0-x86-stage1` and `builder-hex0-x86-stage2` kernels are written in `hex0`."；"Linux kernel version 4.14.y is used because **newer versions require much more stringent requirements on the make and GCC versions**."；musl 切换原因："Our previous Mes C library was incomplete which prevented us from building many newer or more complex programs."（未与 glibc 直接对比） |
| gccrs README `https://github.com/Rust-GCC/gccrs` | "**Please note, the compiler is in a very early stage and not usable yet for compiling real Rust programs.**"；调用需 `-frust-incomplete-and-experimental-compiler-do-not-use`。官方页 `https://gcc.gnu.org/projects/rust/` 返回 **404 Not Found**（已核）。 |
| systemd README `https://github.com/systemd/systemd/blob/main/README` | 构建要求：`meson >= 0.62.0`（Rust 程序需 `>= 1.8.0`）、`ninja`、`gcc >= 8.4`、`binutils >= 2.35`、`glibc >= 2.34`（musl 构建需 `musl >= 1.2.6`）、`libmount >= 2.30`（util-linux，须禁 mtab）、`python >= 3.9` + `python-jinja2`、`pkg-config`、`gperf` |

---

## 2. 实跑记录

### A. stage0-posix：256B hex0 种子 → M2-Planet + mescc-tools（**完整跑通，EXIT=0**）

```bash
$ cd ~/aos-bootstrap/stage0-posix
$ git submodule update --init --recursive          # 已完成；嵌套 M2libc 子模块告警非致命
$ /usr/bin/time -v ./bootstrap-seeds/POSIX/AMD64/kaem-optional-seed
=== START Wed Dec  9 08:51:52 UTC 2026 ===
EXIT=0
=== END   Wed Dec  9 08:52:35 UTC 2026 ===
	Elapsed (wall clock) time (h:mm:ss or m:ss): 0:42.72
	User time (seconds): 31.00
	Maximum resident set size (kbytes): 94728
	Exit status: 0
```

日志显示从 `kaem-optional-seed` 逐级引导：`hex0-seed → hex0 → kaem-minimal → hex1 → hex2-0 → M0 → cc_amd64 → M2-Planet → M1 → hex2 → kaem → mescc-tools-full-kaem(Phase12-15) → mescc-tools-extra(Phase16-23)`，收尾 after.kaem 打印 "Replace me if you wish to do more"（stage0 到此为止，到 GCC 的部分由 live-bootstrap 接管）。

**关键信任锚点 —— Phase 0 逐字节自洽（证据）：**
```bash
$ sha256sum bootstrap-seeds/POSIX/AMD64/hex0-seed  AMD64/artifact/hex0
66c95985e668f20f2465c2b876f83fef066fd7c8c2dd3adb51a969f2d7120c8b  bootstrap-seeds/POSIX/AMD64/hex0-seed
66c95985e668f20f2465c2b876f83fef066fd7c8c2dd3adb51a969f2d7120c8b  AMD64/artifact/hex0
# 由种子重建出的 hex0 与种子本身 sha256 完全一致 → 种子未被污染
$ ./AMD64/bin/sha256sum -c amd64.answers
AMD64/bin/sha256sum: OK          # 所有产出二进制对照 amd64.answers 校验通过
```

**产出二进制清单（20 个，均源自 256B 种子）：** `M1 M2-Planet M2-Mesoplanet blood-elf catm chmod cp get_machine hex2 kaem match mkdir replace rm sha256sum unbz2 ungz untar unxz wrap`；`AMD64/artifact` 21M、`AMD64/bin` 2.1M。

> 结论：**stage0-posix 这一段（种子→C 编译器 M2-Planet + 工具链）在真实 Linux 上稳定、快速、可复现（43s，逐字节自洽）。** 这一段不构成风险。

### B. mrustc：rustc 1.90.0 → 1.91.1（**部分验证**）

**B1. mrustc 自身编译：**
- `master` HEAD 在本机 **gcc 11.4 编译失败**（C++ 两阶段查找严格性），原始报错：
  ```
  src/hir/hir.hpp:95:9: error: 'HIR::VisEnt<Ent>::ent' has incomplete type
     95 |     Ent ent;
  src/hir/hir.hpp:44:7: note: forward declaration of 'class HIR::ValueItem'
  make: *** [Makefile:187: .obj/main.o] Error 1
  ```
- 改用 **release tag `v0.12.0`**（CI 测试版）→ **编译通过**：
  ```bash
  $ curl -fsSL -o mrustc-v0.12.0.tar.gz https://codeload.github.com/thepowersgang/mrustc/tar.gz/refs/tags/v0.12.0
  $ cd mrustc-0.12.0 && make -j4      # PARLEVEL 低并发
  EXIT=0   Elapsed: 0:03:29 (3m29s)
  $ ls -lh bin/
  -rwxrwxr-x  11M  bin/mrustc
  -rwxrwxr-x 623K  bin/minicargo
  ```
  > 关键发现：**必须用 `v0.12.0`，不要用 master HEAD**（HEAD 与 gcc 11 不兼容）。

**B2. 完整 rustc 1.91.1 自举 —— 判定为「本轮跑不完」，未启动（非编造）：**
- rustc 源码包 `rustc-1.90.0-src.tar.gz` 实际 **602,086,131 字节（≈602 MB）**（`curl -sI` content-length）。
- 唯一可用源是 `static.rust-lang.org`；实测下载 **≈14 MB / 7 分钟（≈33 KB/s）**；镜像 `mirrors.ustc.edu.cn/rust-static/…` 返回 **403**、`mirrors.tuna.tsinghua.edu.cn/rustup/dist/…` 返回 **404**。
- 推算：仅下载 602 MB 就需 **4–6 小时**；再加 cmake 构建 LLVM（rustc 1.90 自带 llvm-project，需 cmake+python，重）+ mrustc 把 rustc 编成 C + gcc 编译海量 C，整体 **远超 60 分钟预算**。按团队指示不启动，只交成本估算。
- 上游 `TestRustcBootstrap.sh` 声称可复现 binary-equal 1.91.1，但**本次未复跑**（记为「上游声称，未核实」）。

---

## 3. 卡点与原因（逐条带证据）

1. **内核是「唯一的不可自举缺口」** —— stage0-posix README 原文承认 "only one 'missing' part … a kernel"，靠 live-bootstrap 的 `builder-hex0`（用 hex0 写的 stage1/stage2 内核）补上，"thus solved up to the firmware level"。**即固件/BIOS 及以上可自举，固件本身不可（属硬件）。**
2. **live-bootstrap 自认无「可信自动化」** —— README.rst 原文："no way to perform the bootstrap without external preparations"；"can be automated, but not in a trustable way"。所谓「外部准备」= ①distfiles 镜像（或联网）②用 Python(`rootfs.py`) 或手工在 chroot/QEMU/裸机上摆放磁盘与种子 ③一个能跑起来的内核。这些是「准备动作」不是「不透明二进制」（内核可由 builder-hex0 提供），但说明**没有一键可信流水线**。
3. **产物与目标栈错位** —— manifest 真实产物是 `musl-1.2.5 + gcc-15.2.0 + linux-4.14.341 + grub-2.06`，**无 glibc/systemd/meson/ninja/cmake**；parts.rst 明确 Linux 4.14 是因为"更新内核要求更严格的 make/GCC"。我们的目标是 **glibc + systemd + 内核 6.18.67**，全部不在现成产物里。
4. **mrustc 的编译环境有坑** —— master HEAD 与 gcc 11 不兼容（§2.B1 原始报错），须用 v0.12.0。
5. **Rust 路径新增硬缺口 cmake** —— mrustc 构建 rustc 需 cmake（"required for building llvm in rustc"），而 cmake 本身传统上需要预编译 cmake 自举（`bootstrap.cmake` 类项目存在但**未纳入 live-bootstrap**）。全自举场景没有系统 LLVM 可绕开，这是 Rust 进基线的最大新缺口。
6. **rustc 源码分发慢** —— 602 MB 仅 static.rust-lang.org 可下，~33 KB/s（§2.B2）。
7. **gccrs 不是出路** —— 原文 "not usable yet for compiling real Rust programs"，官方页 404。

---

## 4. 目标栈补齐方案（musl 产物 → glibc/systemd/6.18 可启动底座）

从 live-bootstrap 产物基线（`musl-1.2.5 + gcc-15.2.0 + binutils-2.41 + python-3.11.1 + gperf-3.3`）出发，补齐顺序（每条注明由谁编译、依据）：

1. **util-linux ≥ 2.30**（manifest 现为 2.19.1，太旧）：产出 `libmount/libblkid/libfdisk`；须 `--disable-libmount-mtab`（systemd README 强制）。用 gcc-15.2.0 编译。
2. **glibc ≥ 2.34**：用 gcc-15.2.0(musl) 编译 glibc → 安装独立 prefix → 用 glibc **重建 binutils+gcc（pass2）**，得到 glibc-target 工具链（标准 LFS pass1/pass2 流程）。此后工具链以 glibc 为目标。
3. **meson**（纯 Python）：用 python-3.11.1 + 源码/`pip` 安装，无编译依赖，简单。
4. **ninja**（C++）：用 `python3 configure.py --bootstrap` + g++ 直接引导，**不需要 cmake**。
5. **python-jinja2**（纯 Python）+ **dbus / openssl-3.x（manifest 已有）/ libcap** 等 systemd 运行依赖。
6. **systemd**：`meson setup -Dlibc=glibc && ninja`（需上述全部就位）。
7. **内核 6.18.67**：替换 manifest 的 `linux-4.14.341`，用 gcc-15.2.0 编译（6.18 需 gcc ≥ ~5，满足），grub 引导。注意 parts.rst 关于「新内核对 make/GCC 要求更严」—— 必须用最终 gcc-15.2.0 而非早期 gcc-4.x 编内核。
8. **Rust**：新增 **cmake**（最难点）→ `mrustc v0.12.0` → `rustc-1.90.0-src`(602MB) → `rustc 1.91.1` → 我们 1.91 基线 + Slint 1.16。

### 取舍（换 init / 换 libc？）

| 选项 | 省掉什么 | 代价 |
|---|---|---|
| **保留 systemd + glibc**（如上全补） | —— | 工作量最大：glibc pass1/pass2 + meson/ninja + util-linux≥2.30 + dbus + 内核 6.18，全部无现成自举先例 |
| **换 init（s6/runit/OpenRC/busybox init）** | 省掉 meson/ninja/glibc 大部分（它们多为 C+autotools，可 musl 直编） | 放弃 systemd 生态（journald/logind/service 单元）；需自研/适配服务管理。**AOS 是 agent OS，服务管理可简化 → 换 init 是降低地基风险的合理选项** |
| **换 libc 留 musl** | 省掉整个 glibc pass1/pass2；musl 是 live-bootstrap 原生产物 | systemd 支持 musl 但要求 `musl >= 1.2.6`（需把 manifest 的 1.2.5 提到 1.2.6+）；musl 与 glibc 行为差异（部分 Rust crate 的 libc 假设、闭源/预编译软件） |

> 建议：若要「最快落地地基」，**musl + 换轻量 init + 内核 6.18** 风险最低；若要保 systemd 生态则必须补 glibc 全链，工期以月计。

---

## 5. 可行性判定（对「零不透明预编译二进制 + Rust 进基线」）

**能成立，但有明确边界与代价。**

**最小可信链（建议）：**
```
[硬件/固件 BIOS]  ← 唯一物理不可自举层（parts.rst：solved up to the firmware level）
   └─ 256B hex0 种子（唯一允许的可打印文本种子）
        └─ stage0-posix  →  M2-Planet + mescc-tools         【本次已实跑，43s，逐字节自洽】
             └─ live-bootstrap（builder-hex0 内核 + manifest）→ gcc-15.2.0 + libc
                  └─ 【自建补齐】glibc(或留 musl) + systemd(或换 init) + 内核 6.18.67
                       └─ 【自建补齐】cmake + LLVM + mrustc v0.12.0 → rustc 1.91.1 → 我们 1.91 基线 + Slint 1.16
```

**必须放开的两个边界及代价：**
1. **固件/BIOS 作为硬件信任根保留**（物理上无法自举到晶体管）。代价：接受一小段不可审计固件；若要消除需定制硬件（超范围）。
2. **不追求「每次构建都从 hex0 重跑全自举」**，改为「**一次性**从 hex0 自举出可复现的 stage-1 工具链+libc，SHA256 冻结校验，之后用该基线做常规源码构建」。代价：需维护一份「stage-1 基线」的可复现构建与校验记录；但**仍然满足「无预编译二进制」**（一切由我们从未经改动的源码编译，根在 hex0），只是不每次重跑数小时自举。

**若不接受上述任一放宽 → 不能成立**（固件层无法消除）。

---

## 6. 对后续任务（尤其 Task #6 自编译用户态链/镜像）的阻塞判断

- **不构成硬阻塞**，但把 Task #6 的「全自举」拆成可分期：
  - 已可用：stage0-posix 段（可直接作为链头）。
  - 需立项攻坚：live-bootstrap 扩链到 glibc/systemd/6.18（新 bootstrap 工程，未见先例）。
  - 需立项攻坚：cmake+LLVM+mrustc 纳入自举链（Rust 进基线的真正难点）。
- **给主理人的建议**：先按「musl + 轻量 init + 内核 6.18 + mrustc(Rust)」做**最小可信链 PoC**，验证「零预编译二进制」在 AOS 目标栈上端到端成立；systemd/glibc 作为「生态兼容增强」后置。若产品强依赖 systemd，则需追加 glibc 全链预算（以月计）。

---

## 7. 未核实 / 待补

- mrustc `TestRustcBootstrap.sh` 的 binary-equal 1.91.1：**上游声称，本次未复跑**（源码 602MB/33KB·s⁻¹，超预算）。
- live-bootstrap 端到端实跑（musl+gcc-15）：**本次未跑**（需 QEMU 双层嵌套或 chroot+distfiles 镜像，属多小时级；本机已确认具备嵌套虚拟化能力：`vmx`、`kvm_intel nested=Y`、`/dev/kvm` 存在，理论可跑）。
- glibc/systemd/6.18 的 bootstrap 可行性：**无任何项目先例，属未验证**，本文 §4 为设计推演，需实跑验证。
