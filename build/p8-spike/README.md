# P8 S1/S2 spike（构建机执行）

本目录承载 P8 两条新自举链（D1=B clang/LLVM、D3=B EDK2）开工前的**低成本验证门**。
目的：在投入 12–25 + 12–18 人天之前，先用 2–4 人天校准"严格链能不能自编出这些工具"，
失败就如实上报成本上修，绝不默默退回 D3=A / D1=A 的省事口径。

## 为什么本机做不了，必须在构建机

- 本机是 macOS：无 docker、无 nasm，且严格链纪律禁止用宿主
  `/opt/homebrew` 的 gcc/iasl/python 冒充严格链产物。
- 所有工具链必须对 pass3 sysroot（`/glibc-lab/sysroot3`）编译，经 cross2 工具链，
  通过 `sources.lock` 的 SHA256 逐字节校验——这套环境只在构建机存在。
- 构建机地址按部署纪律不入库。执行时显式指定：
  `REMOTE=user@host DEST=aos ./build/sync-to-builder.sh`

## 步骤

### 第 0 步：S1 一手 pin 锁定 + 源码摄入（本机可查证，构建机执行）
- 查证报告：`p8-s1-pin-sources-2026-12-17.md`（首轮 7 类）+ `p8-s1-pin-llvm-cmake-2026-12-17.md`（补钉 2 类）。
- **① 下载摄入 `fetch-sources.sh`**（pin + URL 单一真相源=PINS-TO-APPLY.md）：
  ```sh
  AOS_DISTFILES="$HOME/aos-bootstrap/live-bootstrap/distfiles" \
    ./build/p8-spike/fetch-sources.sh
  #   --verify-only 只校验不下载；curl -C - 断点续传；.part 未过校验不发布为摄入件
  #   任何 pin 没有精确 URL → 拒绝"同构猜测"直接停（曾抓出 openssl-3.5.10 缺 URL）
  ```
- **② 落库 `apply-pins.sh`**（幂等 / 冲突 fail-closed / 两阶段不半改 lock）：
  ```sh
  AOS_DISTFILES="$HOME/aos-bootstrap/live-bootstrap/distfiles" \
    ./build/p8-spike/apply-pins.sh
  ```
  pin 的**单一真相源是 `PINS-TO-APPLY.md`**，脚本解析它、不另存拷贝，避免哈希漂移。
  已钉且一致→跳过；缺项→备份后追加；已钉但哈希冲突→拒绝且不覆盖；摄入件哈希不符→拒绝。
- **③ LLVM 验签**：按 `p8-s1-pin-llvm-cmake` 报告 §3 做 attestation/GPG 验证。
- 纪律：SHA256 必须来自官方发布清单，**不得估算或复制猜测值**；拿不到的列
  "待构建机获取"，不许塞进 lock 充数。
- 完整顺序：`fetch-sources.sh` → `apply-pins.sh` → LLVM 验签 → `preflight.sh` → 两个 spike。

### 第 1 步：预检门（构建机）
```sh
AOS_GLIBC_LAB=/glibc-lab \
AOS_DISTFILES="$HOME/aos-bootstrap/live-bootstrap/distfiles" \
  ./build/p8-spike/preflight.sh
```
- 检查 4 组：严格链环境 / S1 pin 是否钉齐 / distfiles 实存且哈希一致 / 磁盘空间。
- 任一不满足 → `S2_SPIKE_READY=NO`，非零退出。脚本只读，不下载、不编译。
- `AOS_MIN_FREE_GIB` 可调（默认 25G，覆盖 LLVM Debug 全量 15–20GB）。

### 第 2 步：两个 spike（预检通过后才开跑，各自时间盒）
- **spike-A（`clang-poc.sh`，D1）**：验证"严格链 GCC 15.2 能否编出带 BPF 后端的
  clang"，仅 BPF target + Release。脚本内先 bootstrap CMake（CMake 官方 bootstrap
  只需 C+C++ 编译器+make，不需预装 cmake，已一手核实），再编 clang。
  验收：`clang -target bpf --print-supported-cpus` + 编译最小 BPF 目标文件成功。
  过不了 → D1 止损回 A，如实上报。
  - **PoC 边界**：产物落在 `$WORK`，**不进 sysroot3、不冒充严格链交付物**。
    C++17 探测只验编译器能力；构建机执行时必须显式 `AOS_HOST_CC/AOS_HOST_CXX`
    指向严格链 GCC 15.2，正式自举另由 CXXFLAGS 锁 libstdc++。LLVM/CMake 源码
    需按 S1 补钉（`p8-s1-pin-llvm-cmake-2026-12-17.md`）在 `AOS_DISTFILES` 就位，
    脚本不自动下载，且对两个 tarball 逐字节校验 SHA256（不符即 die）。
    钉的版本：LLVM 23.1.8 / CMake 3.31.12；覆盖版本必须同时覆盖哈希。
- **spike-B（`build-tools.sh`，D3）**：用严格链自编最小 CPython + NASM + iasl
  （复用已锁的 bison/flex/m4）。验收：`python3 -V` / `nasm -v` / `iasl -v`
  都来自严格链构建目录而非宿主路径。3 天时间盒，过不了 → 上报成本上修，不默默降级。
  - CPython cross-compile 的 host-python 生成 parser 问题见脚本内一手查证注释。

两个脚本都支持 `--smoke-only`（只验已产出、不重编），都在本机 macOS 验证过
fail-closed（缺件即非零退出、不降级）。

## 口径纪律（全局否决）

- 宿主 iasl/NASM/Python/pyelftools 混入固件或工具链构建 → 停（违反 H4）。
- `sources.lock` 用浮动 HEAD 或漏 pin OpenSSL → 停，产物不可复现。
- spike 失败却把"固件暂不算严格链产物"写进文档 → 停，这正是 D3=B 明确否决的口径。
- 预检脚本报 `S2_SPIKE_READY=NO` 却强行开跑 → 停。

## 状态

- fetch-sources.sh：✅ 已实现；10 个 URL 本机 HEAD 全 206 可达（含确认 openssl-3.5.10 精确 URL）；本机验证 3 条行为：篡改件→明确拒绝且不覆盖、哈希一致→跳过、缺失→报告且退出1。解析器抓出过文档"3.5.10 同构"缺精确 URL 并 fail-closed。构建机执行下载。
- preflight.sh：✅ 已实现并在本机双向验证（缺件→NO/退出1；9 类真实文件名合成齐全→YES/退出0，补 llvm/cmake 后复验通过）。
- apply-pins.sh：✅ 已实现并在本机验证 4 条行为：全缺→追加 10 条、重复跑→幂等无新增、pin 冲突→报错正确且退出1不覆盖、摄入件哈希不符→拒绝且 lock 不变。构建机执行。
- 全量修正"变量紧贴全角标点触发 set -u unbound"隐患：fetch 与 clang-poc 共 5 处改 `${var}`；grep 扫描非注释行已全干净。
- S1 pin 报告：✅ 已完成（`p8-s1-pin-sources-2026-12-17.md` 7 类 + `p8-s1-pin-llvm-cmake-2026-12-17.md` LLVM/CMake 补钉）；落库备料见 `PINS-TO-APPLY.md`，共 9 类真实 SHA256。
- clang-poc.sh（spike-A）：✅ 已实现并在本机验证 fail-closed；默认 LLVM 23.1.8 / CMake 3.31.12，两个 tarball 均 `verify_sha256`，版本与哈希成对绑定。
- build-tools.sh（spike-B，326 行）：✅ 已实现并在本机验证 fail-closed。CPython 交叉编译
  build-python 必须 3.11.x（configure.ac 硬门槛）；宿主 python 仅作 build-time 生成器，
  产物 ELF 经 `readelf .comment` 验 GCC 15.2.0 证明非宿主件；frozen 模块 marshal .h
  的残留已如实标注（彻底去重需两阶段重建）。iasl parser 由在链 m4/bison/flex 生成。
- 三个脚本（preflight + 两个 spike）本机 macOS 均验证 fail-closed（退出码 1、不降级）；补钉后复验通过。
- LLVM 官方无 SHA-256 清单，pin 取自官方 GitHub attestation 的 subject digest；**构建机摄入时必须再做** `gh attestation verify` 或 `gpg --verify .sig`，然后 `sha256sum -c` 复核（见补钉报告 §3）。
- 两个 spike 的**实际执行**待 S1 pin 在构建机落库 + 预检 `YES` 后在构建机进行；本机 macOS 无法实编。
