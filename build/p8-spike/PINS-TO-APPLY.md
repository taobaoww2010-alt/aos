# P8-S1 待写入 sources.lock 的 pin（构建机执行）

本文件是**备料**，不是已落地。本机（macOS）未改 `build/strict-base/pins/sources.lock`；
在构建机摄入源码时，由工程师把下列行追加到 lock 末尾，并对每个 tarball 跑
`sha256sum -c` 校验通过后才可使用。

- 一手查证报告：`deliverables/research/p8-s1-pin-sources-2026-12-17.md`（S1 首轮 7 类）
- 补钉报告：`deliverables/research/p8-s1-pin-llvm-cmake-2026-12-17.md`（LLVM/CMake，spike-A）
- 全部 SHA256 为官方值或官方产物本地实算 + 权威 SHA512 交叉核对，无编造。

## 采纳的版本取舍（主理人已定，执行细节非方向决策）

| 组件 | 采纳 | 理由 | 未采纳的备选 |
|---|---|---|---|
| CPython | **3.11.18** (upstream) | 三链下限 Python≥3.10；3.12 移除 distutils 打断老工具链；3.11 安全支持到 2027-10 | 3.11.1 (distfiles，来源统一但 4 年 CVE 未修)、3.13 (stdlib 清理风险) |
| NASM | **2.16.03** (.tar.xz) | TianoCore 推荐≥2.15.05；tarball 自带 configure 绕开 perl/autoconf；Gentoo 仍 pin | 3.02 (太新)、.tar.gz 格式 |
| ACPICA/iasl | **20260930** | 最新非 pre-release；iasl 仍需已在链的 bison/flex/m4 | — |
| pyelftools | **0.33** | 最新 stable；要求 Python≥3.10；公共领域 | 0.32/0.31 |
| zlib | **1.4** | zlib.net 当前 stable；LLVM 要求≥1.2.3.4；D1/D3 共享 | 1.3.1 (distfiles) |
| elfutils | **0.197** | sourceware 最新；libbpf 内部依赖 libelf | — |
| OpenSSL | **3.5.7 + 3.5.10 并存** | 3.5.7 匹配 EDK2 submodule pin `8cf17aa`（EDK2 patch 按版本，勿升）；3.5.10 为 bpftool 独立系统库（3.5 LTS，EOL 2030） | 用 3.5.10 替 EDK2 的 3.5.7（会 patch 失配） |
| LLVM | **23.1.8** (src.tar.xz) | 官方 latest；CMake 门槛 3.20、C++17，GCC 15.2 可引导；spike-A 只需 BPF target | 18.1.8（旧占位值，无 pin） |
| CMake | **3.31.12** (tar.gz) | LLVM 23 只要 3.20，3.31.12 前瞻满足 LLVM 24 的 3.31 门槛；bootstrap 只需 C/C++/make | 4.5.1（Latest，兼容门槛过高，记录为备选） |

## 追加到 build/strict-base/pins/sources.lock 的行

```
# --- P8 新链工具链源码（S1 摄入；2026-12-17 一手查证，见 p8-s1-pin-sources 报告）---
# CPython 3.11.18 — 三链共享(D1 LLVM/D2 elf2efi.py/D3 EDK2 BaseTools)
9120e0a653868f6e3698d36cdd99e5a58903ec9469e448f21d98f7b16d8fa290  Python-3.11.18.tar.xz       upstream
# NASM 2.16.03 — D3 EDK2 汇编器；tarball 绕开 perl/autoconf【置信度B：本地实算+Gentoo SHA512 交叉核对】
1412a1c760bbd05db026b6c0d1657affd6631cd0a63cddb6f73cc6d4aa616148  nasm-2.16.03.tar.xz          upstream
# ACPICA/iasl 20260930 — D3 DSDT 编译器；仍需 m4/bison/flex(已在锁内)
aa18901b92e30749be0edc3081c8d550c61fce4fa37546fc6a65d367a4ae71a5  acpica-unix-20260930.tar.gz  upstream
# pyelftools 0.33 — D2 elf2efi.py 依赖(公共领域)；要求 Python≥3.10
660d82dcbeb8e83d1702bd97f223f761625da06111c0cc988eac6b8ab0c1b61f  pyelftools-0.33.tar.gz       upstream
# zlib 1.4 — D1(libbpf/bpftool) 与 D3(CPython 完整模块)共享
02dd159783677a749c04adbdd02b55b8a2bcc7e054f51b76b549199a916ad584  zlib-1.4.tar.gz              upstream
# elfutils(libelf) 0.197 — D1 libbpf 内部依赖【置信度B：本地实算+sourceware SHA512 交叉核对】
1fdf525f22dcf796d99a99ba3ea00a1f7b1ae5421bc62e8443a708920b99b904  elfutils-0.197.tar.bz2       upstream
# OpenSSL 3.5.7 — D3 EDK2 submodule pin 8cf17aa，OVMF X64 强制编入；勿随意升级
a8c0d28a529ca480f9f36cf5792e2cd21984552a3c8e4aa11a24aa31aeac98e8  openssl-3.5.7.tar.gz         upstream
# OpenSSL 3.5.10 — D1 bpftool 独立系统 libcrypto；与上行角色不同、并存
809c73022dfbda5dc7c6c6908cb838d59cbbace61c02f4e6b5cbf0b3c456ca03  openssl-3.5.10.tar.gz        upstream
# LLVM 23.1.8 — spike-A（clang BPF PoC）；来源=官方 GitHub attestation subject.sha256
3c29e3e3f31b01df916fabbbf3590bb1901e6e88f96daa1891f9722a33916433  llvm-project-23.1.8.src.tar.xz  upstream
# CMake 3.31.12 — spike-A bootstrap；来源=官方 cmake-3.31.12-SHA-256.txt
5f3fd5a54dfa65602bdbed64f981a72673cc19f2d304cc2955cf0dfa0cfd8272  cmake-3.31.12.tar.gz           upstream
```

## 摄入后立刻跑预检

```sh
AOS_GLIBC_LAB=/glibc-lab \
AOS_DISTFILES="$HOME/aos-bootstrap/live-bootstrap/distfiles" \
  ./build/p8-spike/preflight.sh
```

`S2_SPIKE_READY=YES` 才开跑 3 天时间盒 spike。任一 FAIL 先消除，不降级、不用宿主件替代。

## 下载 URL（构建机拉取用）

- CPython 3.11.18: https://www.python.org/ftp/python/3.11.18/Python-3.11.18.tar.xz
- NASM 2.16.03: https://www.nasm.us/pub/nasm/releasebuilds/2.16.03/nasm-2.16.03.tar.xz
- ACPICA 20260930: https://github.com/open-acpica/acpica/releases/download/20260930/acpica-unix-20260930.tar.gz
- pyelftools 0.33: https://files.pythonhosted.org/packages/a3/11/767522582afab1b884d277de0e6e011640cb9d7292a38694b4b1a1df1ae8/pyelftools-0.33.tar.gz
- zlib 1.4: https://zlib.net/fossils/zlib-1.4.tar.gz
- elfutils 0.197: https://sourceware.org/elfutils/ftp/0.197/elfutils-0.197.tar.bz2
- OpenSSL 3.5.7: https://github.com/openssl/openssl/releases/download/openssl-3.5.7/openssl-3.5.7.tar.gz
- OpenSSL 3.5.10: https://github.com/openssl/openssl/releases/download/openssl-3.5.10/openssl-3.5.10.tar.gz
- LLVM 23.1.8: https://github.com/llvm/llvm-project/releases/download/llvmorg-23.1.8/llvm-project-23.1.8.src.tar.xz
- LLVM 校验（摄入时必做）: `.jsonl` attestation 与 `.sig` GPG 同目录；见补钉报告 §3/§4
- CMake 3.31.12: https://github.com/Kitware/CMake/releases/download/v3.31.12/cmake-3.31.12.tar.gz
