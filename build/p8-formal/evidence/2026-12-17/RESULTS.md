# D1 正式链阶段结果（2026-12-17，正式链产物通过）

## 已确认

| 阶段 | 结果 | 证据 |
|---|---|---|
| 前置 pin | ✅ zlib 1.4 / OpenSSL 3.5.10 / CMake 3.31.12 / LLVM 23.1.8 四个 tarball 的 SHA256 与 `PINS-TO-APPLY.md` 逐字节一致 | 脚本输出（每阶段重跑均复核） |
| `deps` | ✅ `D1_DEPS_OK`。`libz.a`、`libcrypto.a`、`libssl.a` 全部由 cross2 GCC 15.2 编出；`.comment` 含 `15.2.0`；严格链 `openssl version` 输出 `OpenSSL 3.5.10 1 Dec 2026` | `zlib-*.log`、`openssl-*.log` |
| `cmake` | ✅ `D1_CMAKE_OK`。`cmake version 3.31.12`；bootstrap 日志 `Found OpenSSL: .../lib64/libcrypto.a (found version "3.5.10")`，PoC 的 `CMAKE_USE_OPENSSL=OFF` 已替换 | `cmake-openssl-proof.txt` |
| `llvm` | 🔄 构建中（首次失败已定位并修复，见下） | 构建机 `/tmp/aos-d1-llvm-rerun.log` |
| `verify` | ⏳ 未执行 | — |

## 环境

- 构建机 `aos-builder`，独立 prefix `/glibc-lab/p8-formal/prefix`，工作树 `/glibc-lab/work/p8-formal`。
- 全部编译用 cross2 GCC 15.2，链接绑定 pass3 loader 与 rpath：
  `-Wl,--dynamic-linker,/glibc-lab/sysroot3/usr/lib/ld-linux-x86-64.so.2 -Wl,-rpath,...`
- build Python 为 `/glibc-lab/tools3/build-python-3.11/bin/python3.11`（严格链自编 3.11.18，仅构建期生成器）。
- `JOBS=3`（VM 6 GiB / 8 vCPU，避免此前 15 GiB 配置下的 OOM 崩溃）。

## 实编中修正的问题

1. OpenSSL 交叉编译把带前缀的 `CC` 与 `--cross-compile-prefix` 叠成
   `x86_64-unknown-linux-gnu-x86_64-unknown-linux-gnu-gcc`。按 OpenSSL 3.5.10
   `INSTALL.md` 官方示例，`CC` 只给基础名 `gcc`/`g++`，前缀由 Configure 加。
2. OpenSSL `linux-x86_64` 把静态库装进 `$PREFIX/lib64`，zlib 进 `$PREFIX/lib`。
   脚本用 `find_lib()` 同时识别两者，链接参数同时给 `-L`，不重编已成功产物。
3. `set -o pipefail` 下 `readelf ... | grep -q` 被 grep 提前关闭管道，readelf
   收到 SIGPIPE 导致成功匹配被判失败；改为先取输出到变量再匹配。
4. CMake bootstrap 注入宿主 `-I/usr/include`，与 prefix1 glibc 2.40 头混用导致
   `L_tmpnam undeclared`；在 bootstrap 后、make 前清理 `flags.make`（沿用 spike-A 修复）。
5. LLVM configure 同样注入宿主 `-I/usr/include`，首次编译报
   `/usr/include/stdio.h:205: error: 'L_tmpnam' was not declared in this scope`。
   已在 configure 后、make 前清理 build 树全部 `flags.make`，并支持断点续跑。
   首次失败日志见构建机 `/tmp/aos-d1-llvm.log`，未修饰。
6. `cmake --install` 组件名核实：clang 主程序组件为 `clang`
   （`AddClang.cmake: COMPONENT ${name}`）；`llvm-strip` 是 `llvm-objcopy`
   的符号链接目标，有独立 `llvm-strip` 组件（`AddLLVM.cmake: llvm_add_tool_symlink`）。
8. 交付组件名三个坑（均从 pinned LLVM 源码一手核实后修正）：
   - 内置头 stddef.h/stdarg.h 属 `clang-resource-headers`，**不是** `clang-headers`
     （后者是 libclang 开发头）。只装 clang 会得到缺头 clang，systemd 编 BPF 程序会失败。
   - `llvm-strip` 是 `llvm-objcopy` 的符号链接（`llvm/tools/llvm-objcopy/CMakeLists.txt`），
     必须同时装 `llvm-objcopy` 组件，否则只有断链（第一次 verify 就栽在这里）。
   - SHA256SUMS 生成时 prefix 里 CMake 帮助文档含空格文件名
     （`Visual Studio 12 2013.rst`），`find|xargs` 必须 NUL 分隔（`-print0`/`sort -z`/`xargs -0`）。
9. LLVM configure 注入的宿主头是 **`-isystem /usr/include`**，不是 `-I`；
   只清 `-I` 不够（第二次重跑因此仍报 `L_tmpnam`）。从 `compile_commands.json`
   读到真实编译命令后定位；现在同时清理 `-I` 与 `-isystem` 两种形式，并在
   configure/cache 层把 `CMAKE_C{,_XX}_IMPLICIT_INCLUDE_DIRECTORIES` 对齐到
   `$LAB/prefix1/include`。第三次重跑日志错误数为 0，编译持续中。

## 一手依据

- OpenSSL `INSTALL.md` 3.5.10：交叉编译必须手动 `./Configure <target>`；
  `--cross-compile-prefix` 加工具前缀；`--openssldir` 指目标系统路径；
  警告不要混用 gcc 与系统编译器编译不同部分（unresolved symbols）。
- LLVM 23.1.8 `AddLLVM.cmake` / `AddClang.cmake`（从 pinned tarball 直接读取）。

## 边界（不得写成 PASS）

- `D1_FORMAL_PASS` 只代表 clang/llvm-strip/cmake/openssl 这一组工具在独立 prefix
  内自洽，**不代表**已进 `sysroot3`、不代表 systemd 已能用它编出 BPF 程序。
- 产物仍在 `/glibc-lab/p8-formal/prefix`，未并入 sysroot3；并入需另行评审并在
  provenance 中把 boundary 从 `prefix only` 改掉。
- systemd bpf-framework、libbpf/bpftool（`d1-bpf-tools.sh`）、BTF/CO-RE、A/B、UEFI、
  真机均未验证。
- 构建脚本曾被在运行中途改动，bash 尾部解析报 syntax error（`D1_LLVM_OK` 已先打印，
  产物未受影响）；教训是运行中不得改脚本，后续阶段改动都在编译结束后同步。


## D1 后续：libelf / libbpf / bpftool（同日完成）

| 门 | 结果 | 证据 |
|---|---|---|
| libelf | ✅ `D1_LIBELF_OK`。elfutils 0.197 pin 一致，libelf.a 由 cross2 GCC 15.2 编出 | 构建机日志 |
| bpftool | ✅ `D1_BPF_TOOLS_PASS`。bpftool v7.7.0 / libbpf v1.7，btf 子命令可用 | `bpf-tools-verify.log` |
| 宿主库污染 | ✅ 已消除：`ldd` 仅剩 `libc.so.6 => /glibc-lab/sysroot3/...` | `bpftool-ldd.txt` |

### 这一段的实编纠错

1. elfutils configure 探测 `__cxa_demangle` 失败 → 用官方 `--disable-demangler`
   （对 libelf/libdw 核心功能非必需），不降级编译器。
2. 注释插在 shell 环境变量赋值行与 `./configure` 之间，续行被吃掉导致
   configure 用了宿主 gcc → 注释移到赋值之前。
3. 在链 m4/flex/bison 的 ELF 解释器写死宿主 loader，直接调用报
   `GLIBC_2.38 not found` → PATH 把 `tools3/wrap` 放在 `tools3/usr/bin` 之前，
   用 spike-B 已验证的 wrapper 走 pass3 loader。
4. bpftool 默认从内核树 vmlinux 找 `.BTF` 生成 vmlinux.h，但内核未开
   `CONFIG_DEBUG_INFO_BTF` → 传 `VMLINUX_BTF=` 关掉 skeleton 生成（与 S4 边界一致）。
5. **地基问题**：Makefile 硬编码 `LIBS=$(LIBBPF) -lelf -lcrypto -lz`，`-l` 命中宿主
   `/lib/x86_64-linux-gnu` 的 libelf/libz（ldd 实证），违反"不拼装宿主二进制" →
   命令行覆盖 `LIBS`/`LIBS_BOOTSTRAP` 为严格链静态库绝对路径，并把 ldd 宿主库断言
   写进 verify 阶段（fail-closed）。首轮 `D1_BPF_TOOLS_PASS` 因此作废，重编后才算数。
6. 纯静态链接后 `features:` 为空（skeletons 关闭），与 BTF 未开一致，属预期。

### 仍未验证

systemd 以这套 clang/bpftool 编 BPF 程序、bpf-framework 单元级沙箱、BTF/CO-RE、
A/B、UEFI、真机 —— 均未验证。产物仍在独立 prefix，未并入 sysroot3。
