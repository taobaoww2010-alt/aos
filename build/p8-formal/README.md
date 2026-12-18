# P8 D1 正式链：从源码自编 clang/LLVM

## 目标与边界

把 `build/p8-spike/clang-poc.sh` 的可行性 PoC 推进为**可交付的严格链产物**：
PoC 的 CMake 用 `-DCMAKE_USE_OPENSSL=OFF` 关掉 TLS 只为验证 clang 后端；
正式链必须先自编 zlib/OpenSSL，再让 CMake 带 TLS，最后编出 clang 与
llvm-strip 并安装到独立 prefix。

**产物在验收通过前不进 `sysroot3`**，不冒充严格链交付物。本目录不验证
systemd bpf-framework、BTF/CO-RE、A/B、UEFI 或真机。

## 阶段（严格顺序，fail-closed）

```sh
cd /home/ubuntu/aos-p8
AOS_GLIBC_LAB=/glibc-lab JOBS=3 ./build/p8-formal/d1-bootstrap.sh deps
AOS_GLIBC_LAB=/glibc-lab JOBS=3 ./build/p8-formal/d1-bootstrap.sh cmake
AOS_GLIBC_LAB=/glibc-lab JOBS=3 ./build/p8-formal/d1-bootstrap.sh llvm
AOS_GLIBC_LAB=/glibc-lab JOBS=3 ./build/p8-formal/d1-bootstrap.sh verify
```

| 阶段 | 产出 | 关键约束 |
|---|---|---|
| `deps` | `libz.a`、`libcrypto.a`、`libssl.a` | 全部由 cross2 GCC 15.2 编出；`.comment` 必须含 `15.2.0`；OpenSSL CLI 必须能在 pass3 loader 下运行 |
| `cmake` | `$PREFIX/bin/cmake` | bootstrap 日志须出现 `Found OpenSSL ... 3.5.10`；**不得**再用 `CMAKE_USE_OPENSSL=OFF` |
| `llvm` | `clang`、`llvm-strip`（BPF target） | 只编必要目标；CMake/Python 均来自严格链 |
| `verify` | `PROVENANCE.txt`、`SHA256SUMS` | 版本/BPF 后端/`.comment` 纯度/loader 全过，才输出 `D1_FORMAL_PASS` |

阶段可断点续跑：已安装的库会被跳过；未完成的源码树只允许清理精确路径后重建。

## 输入与来源

全部 pin 来自 `build/p8-spike/PINS-TO-APPLY.md`，并在每阶段开始逐字节校验：

| 组件 | 版本 | pin 来源 |
|---|---|---|
| zlib | 1.4 | zlib.net 官方 |
| OpenSSL | 3.5.10 | GitHub release + `.sha256` / `.asc` 验签 |
| CMake | 3.31.12 | 官方 `cmake-3.31.12-SHA-256.txt` |
| LLVM | 23.1.8 | 官方 GitHub attestation subject digest |

`build-python`（D1/D3 默认 `/glibc-lab/tools3/build-python-3.11/bin/python3.11`）
是**构建期生成器，不是严格链自编交付物**。它只经 `--with-build-python` /
`PYTHON_FOR_FREEZE` / `Python3_EXECUTABLE` / `PYTHON_COMMAND` 产出文本配置、
frozen 模块 marshal 头与 parser 生成物；自身解释器字节、libpython、stdlib
一律不进 `$PREFIX`/`sysroot3`（一手：`build/p8-spike/build-tools.sh` 头注释 (a)-(c)、
`d1-bootstrap.sh:206,277`、`d3-basetools.sh:38-45`、`tools3-PROVENANCE.txt:2,8`）。

两件 python 必须分清，不可混称“严格链自编 CPython 3.11.18”：
- **宿主 GCC 11.4.0**：`tools3/build-python-3.11/bin/python3.11`。上一轮构建机实测
  `.comment` 为宿主 GCC 11.4.0，即宿主件；本机 macOS 无该产物、无原始 `readelf`
  输出，此实测结论**待构建机归档复核确认**。它只作生成器，故不违反“不拼装宿主二进制”
  的地基铁律——生成器不入交付物。
- **cross2 GCC 15.2.0**：`tools3-spike-b/usr/bin/python3.11` 才是 `build-tools.sh`
  用 cross2 自编、经 `verify_strict_elf` 强制断言 `.comment=15.2.0` 的严格链产物；
  但它缺 `_posixsubprocess/_struct/_hashlib` 等扩展，不能当 BaseTools 生成器
  （`d3-basetools.sh:39-40` 显式排除）。D1/D3 真正进入交付 ELF 的是 clang/
  llvm-strip/BaseTools C 工具（`.comment=15.2.0`、PT_INTERP=pass3 loader），
  python 均不在交付物内。

## 一手依据与踩坑

1. OpenSSL `INSTALL.md`（3.5.10）：交叉编译必须手动 `./Configure <target>`；
   `--openssldir` 指目标系统路径；**不要混用 gcc 与系统编译器**编译不同部分。
2. `CC` 只给基础名（`gcc`/`g++`），工具前缀由 `--cross-compile-prefix=` 加；
   同时给带前缀的 `CC` 会叠成 `x86_64-unknown-linux-gnu-x86_64-unknown-linux-gnu-gcc`。
3. OpenSSL `linux-x86_64` 把静态库装进 `$PREFIX/lib64`，zlib 装进 `$PREFIX/lib`；
   脚本用 `find_lib()` 同时识别两者，链接参数也同时给 `-L`。
4. CMake bootstrap 在交叉编译器下注入宿主 `-I/usr/include`，与 prefix1 glibc
   2.40 头混用导致 `L_tmpnam undeclared`；必须在 make **之前**清掉 `flags.make`。
5. `set -o pipefail` 下 `readelf ... | grep -q` 会因 grep 提前退出触发
   readelf 的 SIGPIPE，把成功匹配判成失败；改为先取输出到变量再匹配。
   LLVM configure 注入的宿主头是 `-isystem /usr/include`（不是 `-I`），
   必须同时清理两种形式；从 `compile_commands.json` 才能看到真实命令。
6. `llvm-strip` 在 LLVM 23 中是 `llvm-objcopy` 的符号链接目标，有独立的
   `llvm-strip` 安装组件；但必须**同时**装 `llvm-objcopy` 组件，否则只有断链。
7. 内置头（stddef.h/stdarg.h）属 `clang-resource-headers`（一手：
   `clang/lib/Headers/CMakeLists.txt: COMPONENT clang-resource-headers`），
   `clang-headers` 是 libclang 开发头，不能替代。
8. prefix 里的 CMake 帮助文档含空格文件名，生成 SHA256SUMS 必须用
   `-print0 | sort -z | xargs -0`，否则文件名被拆词。

## 明确不宣称

- `D1_DEPS_OK` / `D1_CMAKE_OK` / `D1_LLVM_OK` 只是阶段产物，不是交付验收。
- 只有 `D1_FORMAL_PASS` 且 `SHA256SUMS` 全绿，才算 D1 正式链产物就绪。
- 产物进 `sysroot3`、systemd 以该 clang 编 BPF 程序、BTF/CO-RE 可用，均属后续门。
