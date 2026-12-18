# D3 第二阶段结果：OVMF.fd 严格链首编门（2026-12-18）

**阶段**：P8 D3 OVMF 二阶段首编门（构建门），非 UEFI 冷启、非 A/B、非 D3=B 全链 PASS、非真机。
**执行**：构建机 `aos-builder`，全新工作目录 `AOS_D3_WORK=/glibc-lab/work/p8-formal-d3-ovmf-1030`，`JOBS=1` 串行，`cross2 GCC 15.2.0` + sysroot3，`-t GCC`。
**脚本**：`build/p8-formal/d3-ovmf.sh`（阶段 b 首编 + 阶段 v 对产物独立重跑 verify）。
**契约**：`build/p8-formal/OVMF-GATE-SPEC.md` §2 A1..A14、§3 F1..F5。

---

## 结论

| 项 | 结果 |
|---|---|
| OVMF.fd 严格链首编 | ✅ `D3_OVMF_BUILD_OK`（build.py 编译 3 分 18 秒，非拷贝拼装）|
| verify 门（A2/A3/A4/A5/A6/A8/A9/A10/A11/A12/A13/A14） | ✅ `D3_OVMF_VERIFY_OK`，RC=0 |
| 参与编译的 C 产物 `.comment` | ✅ 1929 个 `.obj` 全部含 GCC 15.2.0、无宿主标记 |
| NASM 汇编产物 | ✅ 55 个 `.obj` 逐个按 GNUmakefile `$(NASM)` 规则豁免（NASM 不写 `.comment`）|
| 12 个 BaseTools 交付件 | ✅ 复核 `.comment`=15.2.0 / PT_INTERP=pass3 / 无宿主库 / banner 正常（非本轮新证据）|
| OpenSSL 3.5.7 | ✅ gitlink + tarball SHA256 + 版本 + 编入固件全过 |
| 关闭项（配置层 + 产物层） | ✅ 6 个 dsc 真实宏显式 FALSE；无 iPXE/UefiPxeBcDxe/E1000 blob |
| 证据清单 | ✅ `EVIDENCE.SHA256SUMS` 4/4 OK（时序修正后重生成）|

**这是构建门结果，不是交付验收。** 阶段标记 `D3_OVMF_BUILD_OK`/`D3_OVMF_VERIFY_OK` 只证明构建与断言跑完；本结论由各断言未触发 die 推出，原始输出见 `d3-ovmf-verify.log`，可独立复核。OVMF.fd 未并入 sysroot3，未做 UEFI 冷启（QEMU），未验 A/B、真机。

---

## 实测门（全部独立实测，缺一即 FAIL）

- **A2**（主判据）：`Build/OvmfX64/RELEASE_GCC/X64` 下 1929 个 C 编译 `.obj` 的 `.comment` 全部含 15.2.0、无 11.4.0/Ubuntu/clang；55 个无 `.comment` 的 NASM 汇编产物逐个在模块 GNUmakefile 中证明由 `$(NASM) … -o <name>.obj` 产出，否则 fail-closed。负控：用 `objcopy --remove-section=.comment` 造一个"无 `.comment` 的非 NASM 产物"，验证同一豁免逻辑会拒绝它（防止豁免分支写宽）。
- **A3/A4/A12**：12 个 BaseTools 逐个 `.comment`=15.2.0、`INTERP`==pass3 loader、`$STRICT_LD --list` 无宿主库、`--version` 输出非空且含 banner；明确标注"复核 d3-basetools 已交付，非本轮新证据"。
- **A5**：编译前无预置 `.fd/.efi/.ko`；OVMF.fd mtime 晚于 `.build-start` marker；build.log 含实际编译轨迹。
- **A6**：OpenSSL 3.5.7 gitlink（`8cf17aae…`）从离线 mirror tag tree 读取、tarball SHA256 `a8c0d28a…`、版本与编入固件全过。
- **A8**：OVMF.fd / OVMF_VARS.fd 用 coreutils `sha256sum` 生成清单并 `-c` 全绿。
- **A9**：PASS 标记整行锚定输出；负控证明子串（`xxD3_OVMF_VERIFY_OKyy`）不会被 `grep -qxF` 误判。
- **A10/A11**：证据归档完整、无越界宣称 PASS。
- **A13**：PROVENANCE 无条件落盘，build.log/.build-env/verify.log/PROVENANCE 的 SHA256SUMS 在**全部断言与 PASS 写完之后**生成并自校（时序 bug 已修，见下）。
- **A14**：配置层——pinned `OvmfPkgX64.dsc` 的 6 个真实宏（`SECURE_BOOT_ENABLE`/`NETWORK_PXE_BOOT_ENABLE`/`NETWORK_ISCSI_ENABLE`/`NETWORK_TLS_ENABLE`/`NETWORK_HTTP_BOOT_ENABLE`/`NETWORK_IP6_ENABLE`）在 `BuildOptions/gCommandLineDefines` 中显式 FALSE；产物层——固件无 `E3522X2.EFI`/`iPXE`/`UefiPxeBcDxe`/`E1000` 特征，Build 目录无对应驱动 `.efi`。

---

## 产物（哈希，来自 `OVMF.SHA256SUMS`）

```
2601020e1b2c7677c6c9a8ce4bcd1810751324ee3087d77aea4ffbbc47de84dc  OVMF.fd        (4,194,304 B)
5d2ac383371b408398accee7ec27c8c09ea5b74a0de0ceea6513388b15be5d1e  OVMF_VARS.fd
```

---

## 本轮实编纠错（b2→b10，均写回脚本与规格文档）

1. **A7 / BUILD_OUT 复用（F5）**：EDK2 不认 `O=/BUILD_OUT`，`.o` 落在只读源码树的 `Build/`。改为精确清理 `$EDK2/Build`（限 `/glibc-lab/work` 下）+ 新建 BUILD_OUT + `.build-start` marker，verify 断言产物 mtime 晚于 marker，等价于全新构建树。
2. **工具链前缀**：`tools_def.template` 用 `ENV(GCC_BIN)`；旧脚本设 `GCC_X64_PREFIX` 无效，退化成宿主 `gcc` + 宿主 liblto_plugin 报 `Exec format error`。改设 `GCC_BIN=x86_64-unknown-linux-gnu-`、`GCC_HOST_BIN=/usr/bin/`。
3. **edksetup.sh 在 set -u 下炸**：显式定死 `WORKSPACE`/`EDK_TOOLS_PATH`/`CONF_PATH` 后 `set +u` source；tarball 解包树无 `.git`，edksetup 只做 source 不重编 BaseTools。
4. **A2 无 `.comment` 误判**：55 个 NASM 汇编产物无 `.comment`。改为按 GNUmakefile `$(NASM)` 规则逐个豁免 + objcopy 剥 `.comment` 负控（cross2 `gcc -c` 产物本身带 `.comment`，不能当"无 `.comment`"负控）。`OUTPUT/./JumpToKernel.obj` 的 `./` 路径用 `index($0,"/" f)` 而非裸子串匹配才命中。
5. **A12 banner 三类行为**：12 工具 `--version` 分三类——带 Version/Usage rc=0、`BrotliCompress 1.2.1` 无 Version 字样、EfiRom/VfrCompile 不识别 rc≠0。改为"输出非空且含 Version/Usage/Copyright/版本号样式即通过，纯崩溃仍 fail-closed"，不强制 rc=0。
6. **A14 证据源选错（🔴 假绿根因）**：EDK2 的 `-D` 是配置宏，不进 build.log/AutoGen.h/编译命令行（实测 8 个宏命中全 0）。改从 `BuildOptions/gCommandLineDefines` 取证。
7. **A14 宏名错配（🔴 实质缺陷）**：旧脚本传 `NETWORK_PXE_ENABLE`/`TLS_ENABLE`/`HTTP_BOOT_ENABLE` 是 dsc 不存在的名字，EDK2 照单记录但实际不引用；真实宏 `NETWORK_PXE_BOOT_ENABLE`、`NETWORK_ISCSI_ENABLE` 默认 **TRUE**，PXE 从未真正关闭。全部改为 dsc 真实宏名，补 `NETWORK_IP6_ENABLE=FALSE`。
8. **A14 产物层子串误判**：裸 `pxe` 命中压缩 FV 随机字节构成的 `]pxe`（偏移 0x12e79f，前后乱码），而真 PXE 驱动 `UefiPxeBcDxe` 根本未编入。改为只匹配已知模块/特征名（`E3522X2.EFI`/`iPXE`/`UefiPxeBcDxe`/`E1000`）+ Build 目录无对应 `.efi` 的独立断言；配置层已由第 7 条真宏兜底。
9. **A13 证据清单时序 bug**：清单在 verify.log 写全之前生成，归档后 `sha256sum -c` 报 verify.log FAILED。改为全部断言与 PASS 写完后再生成并自校；新增 `v|verify` 阶段支持对已编译产物独立重跑（QA 回归 / 断言修正免重编固件）。

---

## 生成器角色（诚实口径）

`python_role=generator`：`PYTHON_COMMAND=/glibc-lab/tools3/build-python-3.11/bin/python3.11`，其 `.comment` 为宿主 GCC 11.4.0，**仅作构建期生成文本（build.py / AutoGen）**，不进任何交付 ELF。交付物的纯度由 A2/A3/A4 约束（1929 个 `.obj` + 12 工具全部 15.2.0）。严格链自编的 `tools3-spike-b` python 缺 `_struct`/`_hashlib`/`_posixsubprocess` 扩展，不能承担 pyelftools 导入与 EDK2 build.py。

---

## 边界（PASS 不代表，不得写成 D3=B 通过）

- OVMF.fd 是 **DEBUG_GCC→RELEASE_GCC 构建门产物**，未并入 sysroot3、未做 UEFI 冷启（QEMU `-bios OVMF.fd`）、未验 secure boot 运行时行为。
- 14 个 edk2 submodule：本轮仅核 OpenSSL 3.5.7 gitlink + tarball；其余逐条 pin 见 sources.lock，未在运行时逐个验证内容。
- iasl 本脚本未用；NASM（`tools3-spike-b/wrap`）用于 55 个汇编产物，`.comment` 缺失已按规则豁免，但 NASM 二进制本身属构建期工具、非交付物。
- A/B 回滚、systemd-boot、真机绿、BTF/CO-RE、ESP32 —— 全部未验证。
- `CI 绿 ≠ QEMU 绿 ≠ 严格链绿 ≠ 真机绿`；本门是"严格链构建门绿"，仅此而已。
