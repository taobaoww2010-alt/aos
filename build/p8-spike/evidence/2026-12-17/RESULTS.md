# P8 S1/S2 构建机实编结果（2026-12-17）

## 结论

| 门 | 结果 | 证据 |
|---|---|---|
| S0 决策门 | 用户回「授权」= 写 SSH 别名 + S0 签批（接受 CPython/CMake/LLVM 进严格链，D1=B/D3=B/D2=A/D4=A 维持） | 会话记录 |
| 源码摄入 | `FETCH_SOURCES=YES`，10/10 tarball SHA256 与 `PINS-TO-APPLY.md` 一致 | 构建机 `fetch-sources.sh --verify-only` |
| LLVM 验签 | GPG `Good signature`（官方 release keys，Tobias Hieta key `D574BD5D…`）；attestation subject digest 与 pin `3c29e3e3…` 一致；本地 `sha256sum` 再核一致 | 构建机 `gpg --verify` + attestation payload 解析 |
| pin 落库 | `PIN_APPLY_OK`，`sources.lock` 45→55 行 | `apply-pins-rerun.log` |
| 预检门 | `S2_SPIKE_READY=YES`（pass3 sysroot、cross2、10 个 pin 与哈希、439→434 GiB 可用 ≥25 GiB） | 构建机 `preflight.sh` |
| spike-A（D1=B） | **`CLANG_BPF_POC_PASS`**，clang 23.1.8 可由严格链 GCC 15.2 编出并支持 `-target bpf` | `clang-poc.log` |
| spike-B（D3） | **`SPIKE_B_OK`**，CPython 3.11.18 + NASM 2.16.03 + iasl 20260930 全部由 cross2 GCC 15.2 编出 | `build-tools.log` + `tools3-PROVENANCE.txt` |

## 执行环境与关键参数

- 构建机：`aos-builder`（`ubuntu@192.168.31.164:2222`，hostname `aos-build`，Ubuntu 22.04.5）。
- 代码目录：远端 `~/aos-p8`（**不是**旧 `~/aos`；后者有 P5/P6 验收资产，`--delete` 会误删约 1.1 万项）。
- 源码目录：`~/aos-bootstrap/live-bootstrap/distfiles`。
- 严格链：`/glibc-lab/sysroot3`（glibc 2.40 loader）、`/glibc-lab/cross2/bin`（GCC/G++ 15.2.0）、`/glibc-lab/tools3/wrap`（m4/bison/flex）。
- spike-A：`PATH=/glibc-lab/cross2/bin:$PATH AOS_GLIBC_LAB=/glibc-lab JOBS=3 ./build/p8-spike/clang-poc.sh`，耗时 2h10m59s。
- spike-B：`AOS_SPIKE_TOOLS3=/glibc-lab/tools3-spike-b AOS_STRICT_WRAP=/glibc-lab/tools3/wrap AOS_BUILD_PYTHON=/glibc-lab/tools3/build-python-3.11/bin/python3.11 JOBS=4 ./build/p8-spike/build-tools.sh`，耗时 6m15s。

## 实编中修正的问题（均已进代码并推送）

1. CMake bootstrap 的 C++ 探测被宿主 glibc 2.35 加载，报 `GLIBCXX_3.4.32 not found` → `CFLAGS/CXXFLAGS` 绑定 pass3 loader 与 cross2 rpath。
2. CMake bootstrap 注入宿主 `-I/usr/include`，与 prefix1 glibc 2.40 头混用导致 `L_tmpnam undeclared` → 在 bootstrap 之后、make **之前**清除 `flags.make` 中的注入项。
3. CMake 自带 curl 找不到宿主 OpenSSL dev 头 → bootstrap 追加 `-- -DCMAKE_USE_OPENSSL=OFF -DBUILD_TESTING=OFF -DCMAKE_BUILD_TYPE=Release`。
   CMake 只是 PoC 构建工具，不需 TLS 下载能力；正式链仍按 S1 pin 使用 OpenSSL 3.5.7/3.5.10。
- CMake 3.31 bootstrap 产物在 `<src>/bin/cmake`；LLVM release tarball 顶层目录是 `llvm-project-<ver>.src`，均已修正脚本路径。
4. `/glibc-lab/tools3` 已有在链 m4/bison/flex → 新增 `AOS_SPIKE_TOOLS3` 与 `AOS_STRICT_WRAP`，把 spike 安装根与构建期 wrapper 源分离。
5. CPython 交叉 configure 在无 ipv6 开关时硬编码 `ac_cv_buggy_getaddrinfo=yes` → 显式 `--enable-ipv6`，不砍网络能力。
6. 末尾 smoke 自调用用相对路径 `"$0"` 且 cwd 已切走 → 改用绝对 `SCRIPT_PATH`；smoke 检查的 wrapper 目录改回 `$TOOLS3/wrap`。

## 边界（不得写成 PASS）

- spike-A 的 clang 在 `/glibc-lab/work/p8-spike-clang/.../build/bin/clang`，**未进 sysroot3**，不是严格链交付物；正式自举仍需 Python+CMake 严格链中链。
- spike-B 的 build python 只做 `--with-build-python` 生成器；交付 ELF 均带 GCC 15.2.0 `.comment`。残留：frozen module marshal `.h` 由 build python 从 pinned `Lib/*.py` 生成，这是 CPython 3.11 交叉编译固有步骤；要消除需用第一次产物做 AOS_BUILD_PYTHON 再重建一次。
- 构建 VM 曾在原 15 GiB 配置下于 LLVM 编译中途崩溃（宿主总内存 23 GiB，已用 15 GiB）；后以 **6 GiB / 8 vCPU** 重启并降 `JOBS=3` 完成。这是环境降配，不是编译失败或成功证明。
- `sync-to-builder.sh` 带 `--delete`，会把远端 `sources.lock` 覆盖回本地 45 行版本；**最后一次同步之后必须重跑 `apply-pins.sh`**（本轮已在 VM 重启后重跑并复核预检）。
- 内核 BPF 冻结 bundle 未重编；运行时 BPF、systemd bpf-framework、UEFI 冷启、A/B 回滚、真机、ESP32 runtime 均未验证。`CI 绿 ≠ 严格链绿 ≠ 真机绿`。

## 证据文件

- `clang-poc.log`：从构建机 `/tmp/aos-clang-poc.log` 原样拷贝（含 `CLANG_BPF_POC_PASS`）。
- `build-tools.log`：构建机 `/tmp/aos-build-tools.log` 在 VM 重启后已不在，本文件由捕获的终端输出逐行重建（含 `SPIKE_B_OK`），未修饰结果。
- `tools3-PROVENANCE.txt`：从构建机 `/glibc-lab/tools3-spike-b/PROVENANCE.txt` 原样拷贝。
- `apply-pins-rerun.log`：VM 重启后重新落 pin 的原始日志。
- `SHA256SUMS`：以上文件校验和。
