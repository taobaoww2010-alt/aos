# D3 OVMF 验收门规格（OVMF-GATE-SPEC）

> 版本 v1.0 ｜ 撰写：QA 工程师 严过关（Yan）｜ 分支 `p8/strict-chain-bootstrap`
> 证据基线：`build/p8-formal/evidence/2026-12-18/`（D3 首件 BaseTools 断言风格）
> 来源：上一轮圆桌验收门研判（四级门 + D3 OVMF 断言 + 假绿防呆）结构化、可执行化。

**本文是断言契约，不是进度报告。** `build/p8-formal/d3-ovmf.sh` 必须逐条实现 §2 的 A1..A14；QA 下一轮按本文逐条回归。任何 `D3_*_OK` 阶段标记都不等于 PASS，PASS 必须是判据的独立实测。

---

## 0. 铁律与变量约定

### 0.1 四条铁律（贯穿全文，违者判假绿）

1. **配方 ≠ 产物 ≠ 运行时**：sources.lock / .dsc / .fdf 写对了，不代表编译出的 OVMF.fd 纯净；编译纯净不代表固件能在 QEMU/真机冷启。
2. **CI 绿 ≠ 严格链绿 ≠ QEMU 绿 ≠ 真机绿**：四级门各自独立取证，低阶门不得替高阶门背书。
3. **fail-closed**：任一断言无法取证、命令报错、输出不匹配 → 立即 `die`，不得降级、不得 `|| true`、不得用宿主件或预置产物兜底。
4. **hash pin 官方一手**：tarball / gitlink 必须是官方一手 SHA256 / commit，禁止浮动 HEAD、禁止镜像站二手值。

### 0.2 变量约定（沿用 d3-basetools.sh，脚本内需显式定义并导出）

| 变量 | 含义 | 构建机典型值 |
|---|---|---|
| `$LAB` | 严格链根 | `/glibc-lab` |
| `$STRICT_LD` | pass3 loader | `$LAB/sysroot3/usr/lib/ld-linux-x86-64.so.2` |
| `$PREFIX` | 交付 prefix | `$LAB/p8-formal/prefix` |
| `$WORK` | D3 全新工作目录（`AOS_D3_WORK`） | `$LAB/work/p8-formal-d3-ovmf-clean` |
| `$DISTFILES` | pinned 源码 tarball 目录（含 openssl-3.5.7.tar.gz） | `$HOME/aos-bootstrap/live-bootstrap/distfiles` |
| `$EDK2` | EDK2 主树 | `build/uefi/edk2` |
| `$FW` | 固件输出目录 | `build/uefi/firmware` |
| `$EVID` | 本轮证据归档目录 | `build/p8-formal/evidence/<date>/` |
| `$LIBPATH` | strict loader 搜索路径 | `$LAB/sysroot3/usr/lib:$LAB/cross2/x86_64-unknown-linux-gnu/lib64:$PREFIX/lib` |

> 说明：OVMF.fd 是 PE/TE 固件镜像，不是 ELF。A2 的断言对象是**本阶段构建产物**——OVMF 构建
> 中间 ELF（`$EDK2/Build/OvmfX64/RELEASE_<TC>/X64/**/*.obj`，ELF64 relocatable，`.comment` 必含 15.2.0）；
> OVMF.fd 本体用 A5/A6/A8/A14 断言约束。A3/A4/A12 只对带 PT_INTERP 的可执行 ELF 成立
> （d3-basetools 已交付的 12 个 BaseTools），d3-ovmf.sh 的 verify 对它们做**复核**并在日志里注明
> 「复核 d3-basetools 已交付，非新证据」——不得把 BaseTools 复核当成本阶段 OVMF 的新证据（2026-12-18 裁决）。
> **生成器口径**：宿主 GCC 11.4.0 的 build-python-3.11 只可作构建期生成器（role=generator），
> 必须写进 PROVENANCE；交付 ELF 的纯度铁律（`.comment=15.2.0`）不变。

---

## 1. 四级验收门总表

| 门 | PASS 判据（合取，缺一即 FAIL） | 必备证据（日志 / 清单 / provenance / 可复现命令） | 边界声明（本级门不得替高阶门背书） |
|---|---|---|---|
| **G1 · host 门**（宿主与配方齐备） | ① 构建机 Linux x86_64 标识确定；② cross2 GCC 15.2.0、pass3 loader、build-python 3.11.18、bison/flex/m4/nasm/iasl 五件生成器 `command -v` 全落 `$LAB` 且 `--version` banner 正确；③ EDK2 主树 pin `3c1eb08d…` 与 14 submodule gitlink 已按 pin 摄入（A1）；④ `sources.lock` 全部 tarball `sha256sum -c` 全绿，hash 为官方一手。 | `preflight.log`（含 host 检查与 `S2_SPIKE_READY=YES`）、`tools-version.txt`（逐件 `command -v` + `--version`）、`sources.lock` 校验输出、构建机 `uname -a` / 主机名。 | 只证明**构建环境与配方**齐备，不证明任何产物存在或纯净，不证明固件能启动。不得据此声称 D3 PASS 或 D3=B 通过。 |
| **G2 · 严格链产物门**（D3 OVMF.fd / BaseTools） | ① §2 的 A1..A14 **全部**独立实测通过；② 产物 `OVMF.fd` + `OVMF_VARS.fd` + `SHA256SUMS` + `PROVENANCE.txt` 齐备且自洽；③ 关闭 E1000/PXE/SecureBoot，固件无 blob 痕迹；④ 全程 fail-closed。 | `d3-ovmf-build.log`、`d3-ovmf-verify.log`（逐条断言 PASS 行）、`firmware.SHA256SUMS`、`d3-ovmf-PROVENANCE.txt`、可复现命令块（`env` + 完整命令行 + WORK 路径 + JOBS）。 | 只证明**构建机编译出的固件来自严格链且可复现**。不代表 QEMU 能启动，不代表真机绿，不代表 D3=B 全链 PASS（未并入 sysroot3、未验运行时）。 |
| **G3 · QEMU 运行时门** | ① 全新 OVMF.fd 在 QEMU **冷启**到 UEFI Shell / systemd-boot menu，串口日志出现固件 banner；② UEFI 变量服务可用（`efivar` 读写）；③ 被关闭项（E1000/PXE/SecureBoot）确认未加载；④ A/B 槽位切换与失败回退实测成功；⑤ bpf-framework / BTF-CO-RE 按 §4 前置门判定。 | `qemu-serial.log`（含冷启 marker 与固件 banner）、完整 `qemu-system-x86_64` 命令行、`qemu-screen.png`、`ab-switch.log`、bpf 门输出。 | 只证明**虚拟固件可冷启**。不代表真机硬件兼容（驱动、时序、SecureBoot 密钥注入），不代表产品验收，不追溯豁免 G1/G2 缺证。 |
| **G4 · 真机门** | ① 目标真机 UEFI 冷启到登录 shell；② A/B 回滚真机实测成功；③ BTF/CO-RE（若内核配置支持）在真机实测；④ 连续 N 次重启稳定性达标；⑤ G1..G3 证据齐全且在有效期。 | 真机串口 / IPMI 日志、固件烧写记录、`ab-rollback.log`、运行时指纹（`uname -r` / `bpftool feature`）、G1..G3 证据引用。 | 最终门。任一前置门未过不得进入；真机绿**不追溯豁免** G1..G3 的缺证或假绿结论。 |

> 四级门之间只有「前置条件」关系，没有「等价替代」关系。低阶门的一句 PASS 不得在高阶门被引用为真凭实据。

---

## 2. D3 OVMF 二阶段 fail-closed 断言清单（A1..A14）

> 实现约定：所有断言位于同一 `verify` 阶段，`set -euo pipefail`；`die()` 打印断言编号后退出非零。
> **SIGPIPE 陷阱**：`set -o pipefail` 下 `readelf … | grep -q` 会因 grep 提前退出触发 readelf 的 SIGPIPE，把成功匹配判成失败。因此凡"取文本再匹配"一律先赋变量再用 `case` / `printf | grep` 匹配。

### A1 · 14/14 submodule 全 pinned 且 gitlink SHA 匹配

- **断言内容**：EDK2 主树 pin 为 tarball SHA256 `3c1eb08d…` + 官方 tag commit `556dcfb4…`（`edk2-stable202611^{commit}`）；`.gitmodules` 中 14 个 submodule 的 gitlink 全部与官方 tag tree 一致、与 `sources.lock` 中 14 条 `edk2-submodule` pin 逐条相等；每个 submodule 工作树已离线摄入（目录存在且非空）；若含 `.git` 则 HEAD 必须等于 gitlink。禁止 `--recursive` 浮动 HEAD。
- **2026-12-18 裁决（口径订正）**：tarball 解出的 EDK2 树**没有 `.git`**，且 `$EDK2` 向上会找到 `/glibc-lab`（root 属主）的仓库导致 `dubious ownership`。因此 gitlink 不再用 `git -C $EDK2 submodule status` / `rev-parse :$path`（那是宿主仓库的输出），改由**本机离线 git mirror**（`blob:none --no-checkout` 的官方 tag tree，裸对象）提供 index —— 等价于「离线从 tarball 重建 edk2 index」。所有 git 调用一律 `git -c safe.directory='*' --git-dir="$EDK2_MIRROR"`。
- **怎么测**：
  ```sh
  git -c safe.directory='*' --git-dir="$EDK2_MIRROR" rev-parse "refs/tags/${EDK2_TAG}^{commit}" \
    | grep -qxF '556dcfb466e9f05affeaff881d738807f8156d3c' || die "A1 mirror tag commit 不符"
  tree_links=$(git -c safe.directory='*' --git-dir="$EDK2_MIRROR" ls-tree -r "refs/tags/${EDK2_TAG}" \
    | awk '$2=="commit"{sub(/^160000 commit /,"",$0); print $0}' | awk -F'\t' '{split($1,a," "); print a[1], $2}')
  [ "$(printf '%s\n' "$tree_links" | awk 'NF{n++}END{print n+0}')" -eq 14 ] || die "A1 gitlink != 14"
  # .gitmodules 的 14 条 path 集合 == mirror gitlink 的 path 集合
  # lock 的 14 条 edk2-submodule pin 逐条 == mirror gitlink（去尾换行后比）
  # 每个 submodule 目录存在且非空；有 .git 时 HEAD == gitlink
  ```
- **失败动作**：`die A1`，停固件构建；不得用 `git submodule update --init --remote` 或跳过未初始化项。

### A2 · 每个 OVMF 构建 ELF `.comment` 含 15.2.0 且无宿主污染（双向断言）

- **断言内容**：本阶段构建产物——OVMF 构建中间 ELF（`$EDK2/Build/OvmfX64/RELEASE_<TC>/X64/**/*.obj`，relocatable）的 `.comment` 必须含 cross2 GCC `15.2.0`，且不含 `11.4.0` / `Ubuntu` / `clang version` / `GCC: (GNU) 11` 等宿主编译器标记；对象数必须 > 0（防空过假绿）。
- **2026-12-18 裁决（口径订正）**：原实现误检 `$PREFIX/bin` 的 12 个 BaseTools（那是 d3-basetools 的交付物，不是 OVMF 的产物）；现改为断言 **OVMF 构建 ELF**。`$PREFIX/bin` 12 工具的 `.comment`/`INTERP`/`ldd`/`banner` 复核保留为 A3/A4/A12 的复核项，日志里注明「复核 d3-basetools 已交付，非新证据」。
- **怎么测**：
  ```sh
  build_dir=$EDK2/Build/OvmfX64/RELEASE_${TOOLCHAIN}/X64
  n=0
  while IFS= read -r elf; do
    [ -n "$elf" ] || continue
    c=$(readelf -p .comment "$elf" 2>&1) || die "A2 $elf .comment 读取失败"
    case "$c" in *15.2.0*) ;; *) die "A2 $elf .comment 不含 15.2.0" ;; esac
    case "$c" in
      *11.4.0*|*Ubuntu*|*'clang version'*|*'GCC: (GNU) 11'*) die "A2 $elf .comment 宿主污染" ;;
    esac
    n=$((n+1))
  done <<EOF
  $(find "$build_dir" -name '*.obj' -type f | sort)
  EOF
  [ "$n" -gt 0 ] || die "A2 OVMF 构建目录下无 .obj ELF —— 空过即假绿"
  ```
- **失败动作**：`die A2`，判定该 ELF 非严格链产物，重编；不得只挡 Ubuntu 而漏裸 `11.4.0`。

### A3 · PT_INTERP == pass3 loader（不放行宿主 /lib64）

- **断言内容**：每个产物 ELF 的 `PT_INTERP` 必须**精确等于** `$STRICT_LD`；`/lib64/ld-linux`、`/lib/x86_64-linux-gnu` 等宿主 loader 一律 FAIL。
- **怎么测**：
  ```sh
  for elf in "$TOOLS"/*; do
    interp=$(readelf -lW "$elf" | grep -o 'interpreter: [^]]*' | head -1)
    case "$interp" in
      *"$STRICT_LD"*) ;;
      *) die "A3 $elf 解释器异常（须为 $STRICT_LD）: $interp" ;;
    esac
  done
  ```
- **失败动作**：`die A3`；修构建（把 STRICT_LDFLAGS 并入 `EXTRA_LDFLAGS` 让 `+=` 生效），**不得**放宽白名单掩盖。

### A4 · ldd 无宿主库、无 not found（以 pass3 loader 视角）

- **断言内容**：用 `$STRICT_LD --list` 解析每个 ELF 的依赖，所有解析目标须落在 `$LAB` / `$PREFIX` 严格链前缀下；出现 `/lib/x86_64-linux-gnu/`、`/usr/lib/`、`/lib64/`（非 `$LAB` 前缀）或 `not found` 即 FAIL。注意先按 `$LAB`/`$PREFIX` 前缀放行，避免误伤严格链 libc（历史假红）。
- **怎么测**：
  ```sh
  for elf in "$TOOLS"/*; do
    while IFS= read -r line; do
      case "$line" in
        *not\ found*) die "A4 $elf 依赖缺失: $line" ;;
        *"$LAB"*|*"$PREFIX"*) continue ;;
        */lib/x86_64-linux-gnu/*|*/usr/lib/*|*/lib64/*) die "A4 $elf 宿主库: $line" ;;
      esac
    done < <("$STRICT_LD" --library-path "$LIBPATH" --list "$elf" 2>&1)
  done
  ```
- **失败动作**：`die A4`，判定宿主库混装；不得用宿主 `ldd`（对自定义 INTERP 视角不准）。

### A5 · 禁预置 .fd/.efi/.ko 拼装（产物必须本次编译产出）

- **断言内容**：编译前 `$WORK`/`$FW` 不得存在任何预置 `.fd`、`.efi`、`.ko`；产物 `OVMF.fd`/`OVMF_VARS.fd` 的 mtime 必须晚于本次 BUILD_START marker，且编译日志含 `OvmfPkg/build.sh` 或等价的实际编译轨迹（非 `cp`/`install` 拷贝轨迹）。
- **怎么测**：
  ```sh
  find "$WORK" "$FW" -type f \( -name '*.fd' -o -name '*.efi' -o -name '*.ko' \) -print \
    | grep -q . && die "A5 检测到预置固件/驱动件"
  : > "$WORK/.build-start"
  # ... build ...
  [ "$FW/OVMF.fd" -nt "$WORK/.build-start" ] || die "A5 OVMF.fd 非本次构建产出"
  grep -qE 'OvmfPkg/build.sh|Building|GenFv' "$WORK/build.log" || die "A5 无实际编译轨迹"
  ```
- **失败动作**：`die A5`；清空目录重来，禁止拿宿主/外部 OVMF.fd 或预编译 .efi 拼装。

### A6 · OpenSSL 来自 pinned 3.5.7 严格链且编入固件

- **断言内容**：OpenSSL submodule gitlink 必须为 `8cf17aaeb4599f8af87fefd810b5b5fee90fe69e`，tarball SHA256 必须为官方一手 `a8c0d28a529ca480f9f36cf5792e2cd21984552a3c8e4aa11a24aa31aeac98e8`，`VERSION.dat` 解析出 `3.5.7`，且 build log 证实 `OpensslLibCrypto.inf` 被编入固件（OVMF X64 默认强制编入，不可关 TLS 绕过）。
- **怎么测**：
  ```sh
  ossl="$EDK2/CryptoPkg/Library/OpensslLib/openssl"
  # 2026-12-18 裁决：tarball 树无 .git，gitlink 从离线 mirror 的 tag tree 取（等价 index）
  git -c safe.directory='*' --git-dir="$EDK2_MIRROR" ls-tree "refs/tags/${EDK2_TAG}" \
      -- CryptoPkg/Library/OpensslLib/openssl | awk '$2=="commit"{print $3}' \
    | grep -qxF '8cf17aaeb4599f8af87fefd810b5b5fee90fe69e' || die "A6 OpenSSL gitlink 不符"
  # 若工作树含 .git，则 HEAD 亦须等于 gitlink
  echo 'a8c0d28a529ca480f9f36cf5792e2cd21984552a3c8e4aa11a24aa31aeac98e8  openssl-3.5.7.tar.gz' \
    | (cd "$DISTFILES" && sha256sum -c -) || die "A6 OpenSSL tarball hash 不符"
  v=$(awk -F= '$1=="MAJOR"{m=$2}$1=="MINOR"{n=$2}$1=="PATCH"{p=$2}END{printf "%s.%s.%s",m,n,p}' "$ossl/VERSION.dat")
  [ "$v" = 3.5.7 ] || die "A6 OpenSSL 版本 $v != 3.5.7"
  grep -q 'OpensslLibCrypto.inf' "$WORK/build.log" || die "A6 OpenSSL 未编入固件"
  ```
- **失败动作**：`die A6`；不得用 3.5.10 顶替 3.5.7（EDK2 patch 按版本，会失配），不得外部 libcrypto 注入。

### A7 · 全新目录 + 固定 JOBS（无陈旧 .o 假绿）

- **断言内容**：`$WORK` 必须是此前**不存在**的全新目录，`JOBS` 显式固定（首件基线 `JOBS=1` 串行），且环境写入 `.build-env` 可复现。禁止复用旧 build 树（`-Werror` 下旧 .o 按时间戳不重编会假绿）。
- **怎么测**：
  ```sh
  [ ! -e "$WORK" ] || die "A7 $WORK 已存在，禁止复用旧产物"
  export JOBS=1
  mkdir -p "$WORK"
  printf 'WORK=%s\nJOBS=%s\nLAB=%s\n' "$WORK" "$JOBS" "$LAB" > "$WORK/.build-env"
  find "$WORK" -name '*.o' -newer "$WORK/.build-env" -print | grep -q . \
    && die "A7 检测到早于本次构建的陈旧 .o"
  ```
- **失败动作**：`die A7`；换全新 `AOS_D3_WORK`，全量重建；不得增量复用。

### A8 · SHA256SUMS 独立 coreutils `sha256sum -c` 全绿

- **断言内容**：以 coreutils `sha256sum` 生成固件与交付物清单，再用独立 `sha256sum -c` 校验全绿。**不得**用 `common.sh` 的 `verify_manifest`（其 python3 缺 `_hashlib`，会假失败/假绿）。
- **怎么测**：
  ```sh
  ( cd "$FW" && sha256sum OVMF.fd OVMF_VARS.fd > OVMF.SHA256SUMS ) || die "A8 生成清单失败"
  ( cd "$FW" && sha256sum -c OVMF.SHA256SUMS >/dev/null ) || die "A8 SHA256SUMS 校验失败"
  ```
- **失败动作**：`die A8`；清单与产物一并归档，不得只生成不校验，不得用 python hashlib 替代。

### A9 · PASS/ABSENT 整行锚定（吸取 BTF_PRESENT 子串误判）

- **断言内容**：所有布尔状态判定必须用**整行精确匹配**（`grep -qxF 'TOKEN'` 或 `^TOKEN$`），禁止 `grep -q 'PASS'` 类子串匹配。历史事故：命令回显本身含 `BTF_PRESENT` 字面量，子串匹配把它误判为存在，实际输出是 `BTF_ABSENT`。
- **怎么测**：
  ```sh
  grep -qxF 'D3_OVMF_VERIFY_OK' "$EVID/d3-ovmf-verify.log" || die "A9 缺整行 PASS 标记"
  # BTF 类：按期望独立行判定，禁用子串
  grep -qxF 'BTF_ABSENT' "$EVID/btf.log" || die "A9 BTF 状态与期望不符"
  # 负控：构造含 'BTF_PRESENT' 字样的回显行，断言不会误命中
  ```
- **失败动作**：`die A9`；把脚本里所有 `grep -q 'PASS'` / `grep -q 'BTF_PRESENT'` 改为整行锚定，并补负控用例。

### A10 · direct-kernel 不得顶替 UEFI 冷启

- **断言内容**：S4 的 direct-kernel 路径产物不得被写成「UEFI 冷启 PASS」；任何 UEFI 冷启结论必须有独立 QEMU 冷启证据（`qemu-cold-boot.log`）支撑。
- **怎么测**：
  ```sh
  if grep -qE 'UEFI.*PASS|冷启.*PASS' "$EVID/d3-ovmf-verify.log"; then
    [ -s "$EVID/qemu-cold-boot.log" ] || die "A10 direct-kernel 产物顶替 UEFI 冷启结论"
  fi
  grep -qiE 'systemd-boot.*direct.?kernel' "$WORK/build.log" \
    && grep -q 'UEFI' "$EVID/d3-ovmf-verify.log" \
    && die "A10 direct-kernel 与 UEFI 冷启结论混淆"
  ```
- **失败动作**：`die A10`；删除越界措辞，UEFI 冷启结论推迟到 G3 取证后再写。

### A11 · 并入 sysroot3 前禁用「D3=B 全链 PASS」措辞

- **断言内容**：在固件产物并入 `sysroot3` 且 G3/G4 门通过之前，脚本日志、README、CHANGELOG、证据目录均不得出现「D3=B 全链 PASS」或等价表述；只允许阶段标记（如 `D3_OVMF_BUILD_OK`）。
- **怎么测**：
  ```sh
  [ "${D3_MERGED_TO_SYSROOT3:-no}" = yes ] || \
    ! grep -rqiE 'D3.?B.{0,6}全链.{0,6}PASS' "$EVID" "$FW" "$WORK" \
    || die "A11 并入 sysroot3 前出现越界 PASS 措辞"
  ```
- **失败动作**：`die A11`；改为阶段标记措辞，删除全链 PASS 字样，保留可核实结论。

### A12 · 可执行文件退出码受控 + 固定 banner（拒绝 `|| true` + 非空）

- **断言内容**：每个产物 ELF 在 pass3 loader 下 `--version` 必须退出码 <128 且输出含固定 banner；不得以 `|| true` 加非空判断蒙混（loader 报错文本也算非空）。
- **怎么测**：
  ```sh
  for elf in "$TOOLS"/*; do
    out=$("$STRICT_LD" --library-path "$LIBPATH" "$elf" --version 2>&1) || die "A12 $elf 运行失败"
    printf '%s\n' "$out" | grep -qiE 'Version|Usage|Copyright' || die "A12 $elf banner 缺失"
  done
  ```
- **失败动作**：`die A12`；移除 `|| true`，按真实退出码判定。

### A13 · PROVENANCE 无条件落盘 + 可复现命令

- **断言内容**：`PROVENANCE.txt` 必须**无条件**落盘（无静默跳过开关），记录每个产物的 sha256、编译器/loader 版本、严格链 pin、完整命令行；归档到 `$EVID` 并附目录级 SHA256SUMS。
- **怎么测**：
  ```sh
  { echo "# LAB=$LAB JOBS=$JOBS STRICT_LD=$STRICT_LD"
    echo "# cross2=$(gcc --version | head -1)"
    for elf in "$TOOLS"/* "$FW"/OVMF.fd; do
      echo "$(basename "$elf"): sha256=$(sha256sum "$elf" | awk '{print $1}')"
    done
  } > "$WORK/d3-ovmf-PROVENANCE.txt"
  [ -s "$WORK/d3-ovmf-PROVENANCE.txt" ] || die "A13 PROVENANCE 为空"
  ( cd "$EVID" && sha256sum -c EVIDENCE.SHA256SUMS >/dev/null ) || die "A13 证据自校失败"
  ```
- **失败动作**：`die A13`；删除静默跳过开关，无条件落盘并归档自校。

### A14 · 关闭 E1000/PXE/SecureBoot，固件无 blob 痕迹

- **断言内容**：固件配置显式关闭 E1000、PXE/ipxe、SecureBoot、TLS/HTTP_BOOT；OVMF.fd 二进制中不出现已知 blob 特征串（如 `E3522X2.EFI`、`Intel...E1000`、iPXE 特征）；provenance 声明未使用 `edk2-non-osi`。
- **一手依据（2026-12-18 构建机实测，勿再凭推理改）**：
  - EDK2 的 `-D NAME=VALUE` 是**构建配置宏**，只参与 `.dsc/.fdf` 条件展开；它不会出现在 `build.log`，也不会进 AutoGen.h 或编译命令行。因此"从 build.log grep 宏名"是**错误证据源**（实测 8 个宏命中全 0），已废弃。
  - 真实落点在 `$EDK2/Build/<Arch>/<Target>_<TC>/BuildOptions` 的 `gCommandLineDefines: {'KEY': 'VALUE', ...}` 一行；EDK2 会记录**所有**传入的 `-D`（包括 dsc 里不存在的无效名），所以"有记录"不等于"真生效"。
  - pinned `OvmfPkgX64.dsc` L32/50-56 的真实宏名与默认值：`SECURE_BOOT_ENABLE=FALSE`、`NETWORK_TLS_ENABLE=FALSE`、`NETWORK_HTTP_BOOT_ENABLE=FALSE`、`NETWORK_IP6_ENABLE=FALSE`、`NETWORK_ISCSI_ENABLE=**TRUE**`、`NETWORK_PXE_BOOT_ENABLE=**TRUE**`。两个默认 TRUE 的必须显式置 FALSE；传 `NETWORK_PXE_ENABLE` / `TLS_ENABLE` / `HTTP_BOOT_ENABLE`（dsc 不存在）等于没关 = 假绿。
- **怎么测**：
  ```sh
  bo="$EDK2/Build/OvmfX64/RELEASE_${TOOLCHAIN}/BuildOptions"
  [ -f "$bo" ] || die "A14 缺 BuildOptions（无法证明关闭项配置）"
  # 只校验 dsc 真实存在的宏；两个默认 TRUE 的必须显式 FALSE
  for kv in SECURE_BOOT_ENABLE NETWORK_PXE_BOOT_ENABLE NETWORK_ISCSI_ENABLE NETWORK_TLS_ENABLE NETWORK_HTTP_BOOT_ENABLE NETWORK_IP6_ENABLE; do
    grep -q "'$kv': 'FALSE'" "$bo" || die "A14 未显式关闭真实宏 $kv"
  done
  grep -qE 'Active Platform.*OvmfPkgX64\.dsc' "$BUILD_OUT/build.log" || die "A14 build.log 缺 Active Platform 证据"
  # 产物层只匹配已知模块/特征名，不用裸 "pxe" 子串：
  # 2026-12-18 b10 实测压缩 FV 随机字节构成 "]pxe"（偏移 0x12e79f）造成子串误判，
  # 而真 PXE 驱动 NetworkPkg/UefiPxeBcDxe/UefiPxeBcDxe.inf 根本未编入。配置层上面的
  # BuildOptions 真宏断言已兜底，产物层抓 iPXE/UefiPxeBcDxe/E1000 即可。
  for sig in 'E3522X2.EFI' 'iPXE' 'UefiPxeBcDxe' 'E1000'; do
    strings "$FW/OVMF.fd" | grep -qi "$sig" && die "A14 固件含 blob 痕迹: $sig"
  done
  find "$build_dir" -type f \( -iname '*pxe*.efi' -o -iname '*ipxe*.efi' -o -iname '*e1000*.efi' \) | grep -q . \
    && die "A14 Build 目录含 PXE/iPXE/E1000 驱动产物"
  grep -q 'edk2-non-osi' "$EVID/d3-ovmf-PROVENANCE.txt" && die "A14 不应使用 edk2-non-osi"
  ```
- **失败动作**：`die A14`；用 dsc **真实宏名**关掉对应选项重建；不得保留预编译 .efi 驱动；不得传入 dsc 不存在的宏名充数。

---

## 3. 假绿风险防呆表（可直接抄进 d3-ovmf.sh）

| # | 风险描述 | engineer 在 d3-ovmf.sh 里应写的防呆断言 | QA 复核动作 |
|---|---|---|---|
| **F1** | **命令行变量覆盖 makefile**：命令行 `LDFLAGS=`/`TOOL_INCLUDE=` 覆盖 makefile 内 `+=`，导致 `--dynamic-linker`/`-rpath`/`-I` 丢失，INTERP 回落宿主 loader 却 RC=0。BaseTools 实证 11/12 中招。 | 构建后对每个 ELF 用 A3 硬断言 `PT_INTERP == $STRICT_LD`（case 精确，不放行 `/lib64`）；命令行**不传** `LDFLAGS=`/`TOOL_INCLUDE=`，统一并入 `EXTRA_LDFLAGS`/`EXTRA_OPTFLAGS` 走 `+=`。断言读的是**实际 ELF**，不是命令行参数"应该生效"。 | `grep -nE 'LDFLAGS=|TOOL_INCLUDE=' d3-ovmf.sh` 确认无命令行覆盖；随机抽 2 个 ELF 独立 `readelf -lW` 复核 PT_INTERP。 |
| **F2** | **PoC / 过渡方案当交付**：沿用 PoC 的 `CMAKE_USE_OPENSSL=OFF`，或用「外部 OVMF.fd + provenance」过渡冒充严格链产物。 | A5 + A6：断言 OVMF.fd mtime 晚于 BUILD_START、build log 含 `GenFv/OvmfPkg/build.sh` 编译轨迹（非 `cp`）；断言 OpenSSL gitlink `8cf17aa` + tarball `a8c0d28...` + `OpensslLibCrypto.inf` 编入。脚本不提供 `--use-system-ovmf` 类开关；若存在则该开关下强制不产 PASS 标记。 | 核对 OVMF.fd SHA256 与 PROVENANCE 一致；查 build log 有编译轨迹而非拷贝轨迹；确认无"外部固件"分支能输出 PASS。 |
| **F3** | **别名 / 子串误判**：命令回显含 `BTF_PRESENT`/`PASS` 字面量，子串匹配误命中（历史 BPF 门把 ABSENT 判成 PRESENT）。 | A9：所有布尔判定用 `grep -qxF 'TOKEN'` 或 `^TOKEN$` 整行锚定，禁 `grep -q 'PASS'`。状态输出与回显隔离（独立 printf 到文件），`set -o pipefail` 下先取变量再匹配（防 SIGPIPE 假红）。为关键 TOKEN 加负控用例（构造含字面量的假输入断言不误判）。 | `grep -nE "grep -q[^xF]" d3-ovmf.sh` 审查子串用法；用假日志（回显含 `BTF_PRESENT`、结果行 `BTF_ABSENT`）做负控，确认判 ABSENT。 |
| **F4** | **构建机产物 ≠ 运行时**：把「严格链绿」直接说成「QEMU 绿 / 真机绿」，或把 base 首件阶段标记当 D3 全阶段 PASS。 | 脚本只输出阶段标记 `D3_OVMF_BUILD_OK` / `D3_OVMF_VERIFY_OK`，并在标记旁注释"非运行时 PASS、非 D3=B 全链 PASS"；不写 QEMU/真机结论（A10/A11）；QEMU 门另起脚本、另归档证据。 | 核对 verify.log 无越界 PASS 措辞；确认 QEMU/真机证据独立目录归档、不被本脚本引用为既成事实。 |
| **F5** | **陈旧产物 / 计数假绿**：复用旧 build 树，`-Werror` 下旧 .o 按时间戳不重编；或"恰好 N 个文件"断言因与 D1 共享目录而假红/假绿。 | A7：强制 `$WORK` 此前不存在 + `JOBS=1` 显式导出 + `.build-env` 落盘；断言产物 mtime 晚于 marker，禁止增量复用。计数类改用"目标集合均为 ELF + 无脚本/python 残留"（如 BaseTools 的教训），不用脆弱的"恰好 N 个"计数。 | 核对 WORK 路径为首次使用（无历史日志）；抽查 .o/产物时间戳晚于 build-start marker；检查断言未用脆弱计数。 |

---

## 4. 开工前置门清单（先定门再开工，一行一条）

- **UEFI 冷启**：先定「OVMF.fd 在 QEMU 冷启到 UEFI Shell/systemd-boot menu + 串口固件 banner + 变量服务可用」，无此证据不进 A/B、不写冷启 PASS。
- **A-B 回滚**：先定「当前槽 / 备用槽 / 失败回退槽三态可判定 + 失败自动回退实测成功」，否则不写 A/B 逻辑、不宣称回滚可用。
- **systemd bpf-framework**：先定「systemd 编译进 bpf-framework 且加载 LSM/BPF 程序不依赖宿主 libbpf（A2/A4 纯度）」，否则不进 BPF 集成。
- **BTF-CO-RE**：先定「内核 `CONFIG_DEBUG_INFO_BTF=y` 且 `/sys/kernel/btf/vmlinux` 存在（整行锚定，非子串）+ CO-RE 重定位实测」；否则明确标注 `NOT_CONFIGURED_NOT_COVERED`，不得默认可用。
- **ESP32 runtime**：先定「严格链交叉工具产出的固件可在目标 ESP32 运行 + hash pin 一手」，禁用预置固件拼装，否则不宣称 ESP32 runtime 通过。

---

## 5. 本规格与 d3-ovmf.sh 的关系

本文件是**断言契约**：它定义"什么算通过"，不定义"怎么实现构建"。工程师的 `build/p8-formal/d3-ovmf.sh` 必须逐条实现 §2 的 A1..A14（每条的断言内容、命令检查点、失败动作），并把 §3 的 F1..F5 防呆写进脚本对应位置；脚本的 `verify` 阶段应能对 A1..A14 逐条打印 PASS 行（`D3_OVMF_VERIFY_OK` 须在全部通过后、以整行锚定方式输出）。

QA 下一轮**按本文件回归**：逐条重跑 A1..A14 的"怎么测"命令，核对证据齐备与整行锚定，据结果做路由——断言正确而实现不符 → 报工程师修脚本；断言写错 → QA 自行修本文档；全部通过 → 报告 `NoOne`。四级门结论只按 §1 各自取证，任何低阶门 PASS 不得被引用为高阶门背书。

### 5.1 本机（macOS）不可验证、必须在构建机 `aos-builder` 执行的判据

本机只做**文档撰写 + 只读查证 + 静态审查**，以下判据本机一律无法验证，必须由构建机执行并回传原始日志与证据：

- **A1..A14 全部断言**：依赖 `/glibc-lab` 严格链、EDK2 源码树、pass3 loader、coreutils、`readelf`/`strings`/`git` 的实机输出——本机 macOS 无这些产物与工具链，且不能编译严格链产物。
- **A2/A3/A4 的 ELF 二进制检查**：需构建机上的交叉编译产物与 `readelf`/`$STRICT_LD --list`。
- **A6 的 OpenSSL 编入验证**：需 EDK2 实际构建日志与固件二进制。
- **G3 QEMU 运行时门**：需构建机 QEMU 环境、串口日志、冷启实测。
- **G4 真机门**：需目标真机硬件、IPMI/串口、A/B 回滚实测。
- 本机可做的仅限：本规格静态自洽性检查、命令语法审阅、与既有证据（RESULTS.md / verify.log / PINS-TO-APPLY.md）的一致性比对。

---

## 6. G3 QEMU 冷启门实现（A10 的落地，2026-12-18 通过）

**实现**：`build/p8-formal/d3-uefi-coldboot.sh`（单阶段，不构建）；证据 `build/p8-formal/evidence/2026-12-18/uefi-coldboot/`，标记 `D3_UEFI_COLDBOOT_OK`。

**判据**（对应 §2 A10「direct-kernel 不得顶替 UEFI 冷启」）：固件必须从加电 SEC/PEI/DXE/BDS 冷启到 UEFI Shell 并执行 EFI 应用，串口须实证 `BdsDxe: loading/starting Boot` → `UEFI Interactive Shell` → FS0: 映射 → `startup.nsh` 的 AOS 标记，且无 CpuDeadLoop/ASSERT。载荷为严格链自编 `Shell.efi`（非宿主 GRUB/kernel），放 ESP `EFI/BOOT/BOOTX64.EFI`；CODE/VARS SHA 与 d3-ovmf 构建门清单对账。

**冷启配置的一手依据**（写进脚本注释与 PROVENANCE，不猜）：
- `-machine q35,smm=on`：`OvmfPkgX64.dsc` PlatformPei 要求 host bridge DID=0x29c0（Q35）+ TSEG/SMRAM；q35 默认 `smm=off` 会 `CpuDeadLoop`（`PlatformPei/Platform.c:245-258`）。
- `-fw_cfg name=opt/org.tianocore/X-Cpuhp-Bugcheck-Override,string=yes`：`OvmfPkg/Library/PlatformInitLib/Platform.c:42,492-533` 的 `PlatformCpuCountBugCheck` 对 QEMU 6.2 CPU hotplug 拓扑（tianocore bug 4250）主动挂起，源码 `:492` 直接给出该官方绕过开关。**边界**：这是宿主 QEMU bug 绕过，不是固件缺陷；固件主动挂起是正确保护行为。
- pflash 分离：`OVMF_CODE.fd`（unit0, ro）+ `OVMF_VARS.fd` 副本（unit1, rw），标准 OVMF 引导姿势，不写回原始 VARS。

**排错实证**（RIP 采样 + 栈回溯 + addr2line + objdump，非猜）：RIP 锁死 `0x83d0d2` → `Ovmf.map` 落 PlatformPei（基址 `0x83c6c0`）→ objdump `a12: jmp a00` = `CpuDeadLoop` → 栈返回地址 `0x847706` → addr2line 命中 `PlatformInitLib/Platform.c:533 PlatformCpuCountBugCheck`。加官方 override 后一次通过。
