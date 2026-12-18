# D3 首件结果：EDK2 BaseTools 严格链自编（2026-12-18）

**阶段**：P8 D3 首件（BaseTools C 工具），非 OVMF.fd、非 D3 全阶段 PASS。
**执行**：构建机 `aos-builder`，全新工作目录 `AOS_D3_WORK=/glibc-lab/work/p8-formal-d3-clean`，`JOBS=1` 串行，`cross2 GCC 15.2.0`。
**脚本**：`build/p8-formal/d3-basetools.sh`。

---

## 结论

| 项 | 结果 |
|---|---|
| 12 个 BaseTools C 工具严格链自编 | ✅ `D3_BASETOOLS_OK` |
| verify 门（15 条断言） | ✅ `D3_BASETOOLS_VERIFY_OK`，RC=0 |
| PT_INTERP | ✅ 12/12 全为 pass3 loader（`/glibc-lab/sysroot3/usr/lib/ld-linux-x86-64.so.2`）|
| 证据清单 | ✅ 见下方 SHA256SUMS |

**这是 D3 首件（BaseTools）通过，不是 D3=B 全阶段 PASS。** 阶段标记 `D3_LIBUUID_OK`/`D3_BASETOOLS_OK`/`D3_BASETOOLS_VERIFY_OK` 只证明阶段跑完；本结论由各断言未触发 die 推出，原始输出见 `verify.log`，可独立复核。

---

## 实测门（15 条，全部独立实测，缺一即 FAIL）

1. pin 复核：edk2 `3c1eb08d…`、brotli `db24a98…`、util-linux `60492a19…` 三包 SHA256 独立重算一致。
2. 可执行性：12 工具逐个在 pass3 loader 下跑 `--version`，退出码 <128 且首行含工具 banner（如 `GenFv Version 0.1…`）。
3. `.comment` 双向：12 工具含 15.2.0 且不含 11.4.0/Ubuntu/clang。
4. 解释器硬断言：12 工具 PT_INTERP == `$STRICT_LD`，**不放行宿主 `/lib64/ld-linux`**。
5. 依赖解析：`$STRICT_LD --list` 无宿主库（`/lib/x86_64-linux-gnu/`、`/usr/lib/`、`/lib64/`）、无 not found；严格链 sysroot3 路径按 `$LAB` 前缀放行。
6. rpath：全在 `$LAB` 下。
7. 无动态 libuuid NEEDED。
8. 生成器溯源：bison/flex/m4（tools3/wrap）、python3/nasm（tools3-spike-b/wrap）五件均落 `$LAB` 且能 `--version`。
   **口径订正（本机静态复核，不改上面实测事实）**：此处的 `python3` 是 `command -v python3`
   在 PATH 中解析到的 `/glibc-lab/tools3-spike-b/wrap/python3`——它是 cross2 GCC 15.2.0
   自编的严格链产物，但缺 `_posixsubprocess/_struct/_hashlib`，**不能**作 BaseTools
   的 `PYTHON_COMMAND`。BaseTools 实际生成期解释器绑定 `$BUILD_PY`
   （`d3-basetools.sh:41,44`，默认 `/glibc-lab/tools3/build-python-3.11/bin/python3.11`，
   构建机实测 `.comment` 为宿主 GCC 11.4.0，仅作生成器、不入交付物）。两者职责不同，
   均不进交付 ELF；不得把 `command -v` 解析到的 spike-b python 说成 BaseTools 生成器，
   也不得把 build-python 说成“严格链自编”。另见第 7 条 make.log 实证解释器是 `BUILD_PY`。
9. 交付目录自洽：12 目标工具均为 ELF，无 python3*/脚本混入，NEEDED/RPATH 不引用 build-python。
10. libuuid.a 纯度：`.comment` 含 15.2.0 无宿主污染。
11. **libuuid 正控**：cross2 静态链 libuuid.a 编探针、pass3 loader 实跑，产出合法 UUID `5f56a2b4-bb54-4dcb-a510-b6c6573f35c8`，探针 `.comment`=15.2.0。（pinned BaseTools 全树无 `uuid_*()` 调用，"NEEDED 无 libuuid"本身是平凡通过，正控才是 libuuid 可用的证据。）
12. SHA256SUMS：12 工具清单用 coreutils `sha256sum` 生成，`sha256sum -c` 全绿（common.sh 的 verify_manifest 用缺 `_hashlib` 的 python3，故不用）。
13. 功能冒烟：GenFv 无参输出 Usage、VfrCompile `--version` 固定 banner。
14. provenance：无条件落盘（无静默跳过开关）。
15. 构建纯度：全新目录 + `JOBS=1` 串行，无陈旧 .o 参与。

**libuuid 交付边界**：libuuid 进入交付 ELF = **否**。pinned BaseTools 全树无 `uuid_*()` 调用，`CROSS_LIB_UUID` 钩子只加 `-L` 不加 `-luuid`；libuuid.a 仅由正控探针验证可用，不构成 12 工具的运行依赖。

---

## 本轮实编纠错（均写回脚本）

1. **F3 链接策略（🔴）**：命令行 `LDFLAGS=` 覆盖 header.makefile 的 `LDFLAGS += $(EXTRA_LDFLAGS)`，11 个走 app.makefile 的工具丢 `--dynamic-linker/-rpath`。实证旧产物 10/12 PT_INTERP 是宿主 loader（仅 VfrCompile 走 `VFR_LFLAGS=$(EXTRA_LDFLAGS)` 例外）。修法：删命令行 LDFLAGS，把 STRICT_LDFLAGS 并入 EXTRA_LDFLAGS，让 `+=` 生效。修后 12/12 全 pass3。
2. **TOOL_INCLUDE 覆盖（两次）**：命令行 `TOOL_INCLUDE=` 覆盖 VfrCompile 的 `-I Pccts/h`（pcctscfg.h 找不到）和 BrotliCompress 的 `-I ./brotli/c/include`（brotli/port.h 找不到）。根因同 F3。最终修法：命令行不传 TOOL_INCLUDE，改用 `EXTRA_OPTFLAGS="-I $PREFIX/include"`（header 的 `BUILD_OPTFLAGS +=` 纯追加，各子目录保留自己的 TOOL_INCLUDE）。
3. **依赖解析断言假红**：`$STRICT_LD --list` 输出 `libc.so.6 => /glibc-lab/sysroot3/usr/lib/libc.so.6`，原模式 `*/usr/lib/*` 误伤严格链 libc。修法：先按 `$LAB`/`$PREFIX` 前缀放行，再判宿主路径。
4. **交付目录计数假红**：`$PREFIX/bin` 与 D1 共享（38 文件），"恰好 12 个"断言不成立。修法：改为断言 12 目标工具均为 ELF + 无脚本混入。
5. **dispatch bug**：usage 接受 `libuuid` 但执行 case 漏 `libuuid)` 分支，静默 RC=0 不编译。补分支。
6. **生成器事实更正**：VfrCompile 用树内 Pccts antlr/dlg（非脚本头注释所称宿主 bison/flex）；antlr/dlg 由 cross2 自编、`.comment`=15.2.0。脚本头注释已更正。
7. **PYTHON_COMMAND 争点**：调查员曾报"未 export 会命中 spike-b 坏 python"，后一手反证撤回（make.log 实证解释器是 BUILD_PY，header L19 `ifndef` 守卫 + L57 自 export）。保留显式 `export` 仅作纵深防御，不作为缺陷修复。

---

## 边界（PASS 不代表，不得写成 D3=B 通过）

- OVMF.fd（D3 第二阶段）、14 个 edk2 submodule（本轮仅钉 brotli gitlink 1/14）、OpenSSL 编入固件、Python 包交付 —— 未验证。
- iasl 本脚本根本未用；NASM 仅 build-python 路径可见，非固件链产物。
- UEFI 冷启 / systemd-boot（S4 是 direct-kernel）、A/B 回滚 —— 未验证。
- BTF/CO-RE、真机绿、产物并入 sysroot3 —— 未验证。
- `CI 绿 ≠ QEMU 绿 ≠ 严格链绿 ≠ 真机绿`。

---

## 协作来源
软件工坊团队 gstack-aos-d3：产品评审（条件 Go）、安全审计（8+ 断言 + libuuid 正控 + 归档自校）、调查（F3 实证 + 前置齐备 + 三轮覆盖坑根因）、QA（v8 门 14 条 + 假红回改）。决议见 `deliverables/gstack/feature-dev-d3-basetools-2026-12-18.md`。门细则（GATE_CLOSED/banner 基线人工核/SUMS 物理顺序）属验证流程打磨，本轮按实测需要落核心断言；若进 OVMF 二阶段再补齐完整证据体系。
