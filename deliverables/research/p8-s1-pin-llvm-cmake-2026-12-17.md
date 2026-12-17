# P8-S1 补钉：LLVM / CMake 源码 pin（2026-12-17）

补掉 `build/p8-spike/clang-poc.sh`（spike-A）此前唯一缺口：脚本需要 LLVM/CMake
tarball，但 S1 首轮报告 `p8-s1-pin-sources-2026-12-17.md` 未覆盖这两棵树，
且脚本原本对 tarball **只查存在、不校验哈希**。本轮完成一手查证并把 pin 接入
fail-closed 校验链。

## 1. 结论（可直接落库）

| 组件 | 版本 | 文件名 | SHA256 | 来源类别 / 置信度 |
|---|---|---|---|---|
| LLVM | 23.1.8 | `llvm-project-23.1.8.src.tar.xz` | `3c29e3e3f31b01df916fabbbf3590bb1901e6e88f96daa1891f9722a33916433` | upstream attestation / A- |
| CMake | 3.31.12 | `cmake-3.31.12.tar.gz` | `5f3fd5a54dfa65602bdbed64f981a72673cc19f2d304cc2955cf0dfa0cfd8272` | upstream SHA-256.txt / A |

备选（记录但不采纳）：`cmake-4.5.1.tar.gz` =
`a79bf33cbe05686fdf79c2bbbcfe5e8e62ad16d3d540fa737cbedfeed41fb69e`
（CMake 官方 SHA-256.txt）。

## 2. 版本选择依据（一手）

### LLVM 23.1.8
- 官方 release 页 `https://github.com/llvm/llvm-project/releases/latest` 显示当前
  latest 为 **LLVM 23.1.8**，源码 tarball 名为 `llvm-project-23.1.8.src.tar.xz`。
- `llvm/CMakeLists.txt`（tag `llvmorg-23.1.8`，raw.githubusercontent.com）逐字：
  - `cmake_minimum_required(VERSION 3.20.0)`
  - `set(LLVM_REQUIRED_CXX_STANDARD 17)`
  - 并有一条 WARNING："Starting with LLVM 24, the minimum version of CMake required
    to build LLVM will become 3.31.0" —— 故钉 CMake 3.31.12 既满足当下 3.20 门槛，
    又前瞻满足 LLVM 24。
- 由此修正旧报告口径：LLVM 主线文档写 CMake≥3.31 是针对 **LLVM 24 起**，
  23.1.8 本身只要 3.20；不必为旧版本强上 CMake 4.x。

### CMake 3.31.12（而非 4.5.1）
- CMake 官方 `cmake.org/download/` 把 4.5.1 列为 Latest、4.4.6 为 Previous、
  **3.31.12 为 Legacy**；源码 tarball 在 GitHub Kitware/CMake release。
- 不采纳 CMake 4.x 的理由：4.x 系列提高兼容门槛，而 LLVM 23 只要求 3.20；
  3.31.12 稳定、被官方长期维护、且满足 LLVM 24 的前瞻门槛。CMake 只需
  C+C++ 编译器 + make 即可 bootstrap，无自举悖论。

## 3. SHA256 的一手出处与置信度说明

### CMake（置信度 A）
`cmake-3.31.12-SHA-256.txt` 由 CMake 官方 release 提供并有 PGP 签名
（发布者 key `2D2CEF1034921684`）。本轮直接从官方 checksum 文件读取
`cmake-3.31.12.tar.gz` 对应行，非估算。

### LLVM（置信度 A-，附构建机验签动作）
LLVM **官方不提供 SHA-256 清单**：release 页只给 `.sig`（GPG）与
`.jsonl`（GitHub artifact attestation）。本轮实测 GitHub API
`repos/llvm/llvm-project/releases/tags/llvmorg-23.1.8` 的 assets 列表，
`llvm-project-23.1.8.src.tar.xz` 同目录存在 `.src.tar.xz.sig` 与
`.src.tar.xz.jsonl`，无 `*.sha256`。

本轮从 attestation 的 DSSE envelope 解出 subject digest：

```
subject name: llvm-project-23.1.8.src.tar.xz
subject digest: {"sha256": "3c29e3e3f31b01df916fabbbf3590bb1901e6e88f96daa1891f9722a33916433"}
（同一 payload 还含 test-suite-23.1.8.src.tar.xz = 145ae50171657f4c70c482924d8f22518d09d7b5bbae12254f6dc66c3a8e5d08）
```

这是 LLVM 官方签名产物内的 subject 摘要，属一手。之所以标 A- 而非 A：
attestation 的 signature 未在本机解验（本机 macOS 无构建机环境、也不下载
250MB+ tarball）。**构建机摄入时必须补两步**：

1. `gh attestation verify --repo llvm/llvm-project llvm-project-23.1.8.src.tar.xz \
   --bundle llvm-project-23.1.8.src.tar.xz.jsonl`（或下载 `.sig` 用
   `releases.llvm.org/release-keys.asc` 做 `gpg --verify`）；
2. `sha256sum -c` 用本文件 pin 值再核一遍，与上表一致方可进 distfiles。

## 4. 下载 URL（构建机拉取）

- LLVM: https://github.com/llvm/llvm-project/releases/download/llvmorg-23.1.8/llvm-project-23.1.8.src.tar.xz
- LLVM attestation: https://github.com/llvm/llvm-project/releases/download/llvmorg-23.1.8/llvm-project-23.1.8.src.tar.xz.jsonl
- LLVM GPG sig: https://github.com/llvm/llvm-project/releases/download/llvmorg-23.1.8/llvm-project-23.1.8.src.tar.xz.sig
- LLVM release keys: https://releases.llvm.org/release-keys.asc
- CMake 3.31.12: https://github.com/Kitware/CMake/releases/download/v3.31.12/cmake-3.31.12.tar.gz
- CMake checksum: https://github.com/Kitware/CMake/releases/download/v3.31.12/cmake-3.31.12-SHA-256.txt

## 5. 已接入的代码改动

- `build/p8-spike/clang-poc.sh`：默认版本 `LLVM_VER=23.1.8` / `CMAKE_VER=3.31.12`
  （原为占位 18.1.8 / 3.31.0）；新增 `LLVM_SHA256` / `CMAKE_SHA256` 成对绑定变量；
  两个 tarball 存在性检查后各加 `verify_sha256`，哈希不符即 die（fail-closed）。
  版本可用 `AOS_LLVM_VER` 覆盖，但必须同时覆盖 `AOS_LLVM_SHA256`，否则校验必失败。
- `build/p8-spike/preflight.sh`：`required_prefixes` 与哈希核对 `case` 均加入
  `llvm-project-` / `cmake-`，使 spike-A 前置也在同一预检门内。
- `build/p8-spike/PINS-TO-APPLY.md`：追加两行 pin 与下载 URL。

## 6. 边界（不得写成 PASS）

- 本机 macOS 未下载 LLVM tarball、未跑 attestation sig 验签、未实编 clang。
- spike-A 仍未执行；`CLANG_BPF_POC_PASS` 只在构建机 clang 真正产出并通过
  `-target bpf` 验收后成立。
- 上表 pin 值是构建输入，不等于 D1=B 已验证；BPF 后端能否由严格链 GCC 15.2
  编出，仍是待实测问题。
