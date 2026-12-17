# AOS 全链 QA 验收与真机验证报告

- 任务：Task #7「全链 QA 验收与真机验证」（收口验收，非开发任务）
- 角色：QA 工程师（Edward）
- 日期：2026-12-10
- 构建 VM：`ssh -p 2222 ubuntu@192.168.31.164`（Ubuntu 22.04 / kernel 5.15.0-203，16 vCPU / 15 GiB）
- 仓库 HEAD：`7c3b47adb71a4f4acf38d3570c0baacd84ef54ab`（2026-12-10 `fix(slot): 按终局决定保持 installer 原样`）
- 实验边界：**只读验证**。未修改任何仓库代码；未写入 `~/aos-bootstrap/live-bootstrap/target/` 产物（仅读取 / chroot 执行）；VM 上临时目录 `/tmp/aos-qa-baseline`、`/tmp/qa-*` 用后即删。
- 状态定义：
  - **【已实证-主理人复核】** = 主理人已独立复核通过，本报告采信并给出可重放命令（不重复长时间构建）。
  - **【QA 独立复核 PASS】** = 本次 QA 亲自在 VM 重跑，证据在本文 §2/§3 逐条给出。
  - **【需真机-当前未验证】** = 需要物理硬件，VM 无法覆盖，不得写成 PASS。
  - **【需显示栈-当前未验证】** = 需要 X/Wayland/DRM 显示栈，VM 无显示栈，不得写成 PASS。

---

## 0. 结论摘要（先给判定）

AOS 地基全链（256B hex0 种子 → 工具链 → glibc → systemd → 内核 6.18.67）与 agent 层（headless / Will 账本 / 知识直达）的**编译层与逻辑层证据全部成立**，其中多项经本次 QA 独立重跑复核通过（见 §2）。C 原型 `make test` 在构建 VM 上双断言 PASS（见 §3）。

**未被验证、不计入 PASS 的两项**（硬边界，VM 无对应能力）：
1. **UI 视觉回归**（Slint 1.16 `viewport-*` vs 1.18 `content-*` 语义）——【需显示栈-当前未验证】。
2. **MateBook E 内屏 i915 真机点亮**——【需真机-当前未验证】。

| # | 验收项 | 状态 | 证据来源 |
|---|---|---|---|
| 1 | Rust 全量 `cargo test --workspace` 232 passed / 0 failed | 【已实证-主理人复核】 | HEAD 7c3b47a，VM，本文 §4.1 |
| 2 | P1 live-bootstrap EXIT=0 / 149 步 / gcc 15.2.0 静态 ELF32 | 【已实证-主理人复核】+【QA 独立复核 PASS（哈希）】 | 本文 §4.2 + §2.4 |
| 3 | P2 glibc 2.40 pass1/pass2 + C/C++ 实跑 | 【已实证-主理人复核】+【QA 独立复核 PASS】 | 本文 §4.3 + §2.2/§2.3 |
| 4 | P3 systemd 255 `systemd`/`systemctl --version` 退出码 0、链自建 glibc | 【已实证-主理人复核】+【QA 独立复核 PASS】 | 本文 §4.4 + §2.5/§2.6 |
| 5 | 内核 6.18.67 bzImage + 22 模块 + extract-ikconfig CONFIG 断言 | 【已实证-主理人复核】+【QA 独立复核 PASS】 | 本文 §4.5 + §2.1 |
| 6 | headless WillPatch 端到端（WillApplied / 非法路径拒绝 / 重启恢复） | 【已实证-主理人复核】 | 本文 §4.6 |
| 7 | C 原型 `baseline/ make test` 双端 PASS | 【QA 独立复核 PASS】 | 本文 §3 |
| 8 | UI 视觉回归（Slint 1.16 vs 1.18） | **【需显示栈-当前未验证】** | 本文 §5.1 |
| 9 | MateBook E i915 真机点亮 | **【需真机-当前未验证】** | 本文 §5.2 |

QA 路由决策（按 QA 流程）：**NoOne（无源码 bug）**。本轮未发现实现缺陷；所有失败断言均可由环境路径（LD_LIBRARY_PATH / 脚本位置）解释，非源码问题，已由 QA 自行修正验证方式。未进入 Round 2（无需路由 Engineer）。

---

## 1. QA 本轮实际动作（做了什么 / 没做什么）

**做了：**
1. 通读 `baseline/Makefile`、`baseline/aos_baseline.c`、`baseline/test-protocol.sh`，确认存在 `make test` 且含两条独立断言（协议 IPC/WillPatch/账本/白名单 + 重启恢复）。
2. 在构建 VM 上把三个文件复制到临时目录 `/tmp/aos-qa-baseline`，执行 `make clean && make test`，记录原始输出（§3）。
3. 独立复核主理人证据中的 5 项：内核 CONFIG（extract-ikconfig + 完整断言脚本）、libc.so.6 哈希、P1 产物哈希、pass2 C/C++ 实跑、systemd 版本与哈希（§2）。
4. 确认 VM 无显示栈 / 无真机（§5），据此把 UI 与真机项标注为未验证。
5. 用 `git status` / `git rev-parse HEAD` 确认 QA 未改动仓库代码（§6）。

**没做（严格按边界）：**
- 未重跑 P1 的 412 分钟全链（采信主理人复核）。
- 未重跑 Rust `cargo test --workspace`（采信主理人复核，仅列命令）。
- 未修改 `~/aos-bootstrap/live-bootstrap/target/` 内任何产物（chroot 执行 hello 程序只产生读取，源码/产物未变）。
- 未写任何仓库代码文件；本报告的写入是唯一新增文件。

---

## 2. QA 独立复核证据（本次亲自重跑，逐条原始输出）

### 2.1 内核 CONFIG 反查（从 bzImage 用 extract-ikconfig）
```
$ cd ~/kernel-build/src/linux-6.18.67
$ ./scripts/extract-ikconfig arch/x86/boot/bzImage > /tmp/cfg   # extract_rc=0, 5437 行, 145595 字节
$ grep -E '^CONFIG_(UNIX|EXTRA_FIRMWARE|...)=' /tmp/cfg
CONFIG_IKCONFIG=y
CONFIG_IKCONFIG_PROC=y
CONFIG_MODULES=y
CONFIG_UNIX=y
CONFIG_DEVTMPFS=y
CONFIG_DEVTMPFS_MOUNT=y
CONFIG_EXTRA_FIRMWARE=""
CONFIG_DRM=m
CONFIG_DRM_I915=m
CONFIG_VIRTIO=y
CONFIG_EXT4_FS=y
CONFIG_TMPFS=y
$ grep -c '^CONFIG_DRM_XE=' /tmp/cfg   → 0        # DRM_XE 未设置
```
再用项目自带完整断言脚本（从仓库复制到 VM `/tmp`，**在内核源码树内执行**，因为脚本依赖 `scripts/extract-ikconfig`）：
```
$ sh /tmp/qa-verify-config.sh --ikconfig arch/x86/boot/bzImage
ok    CONFIG_UNIX=y
ok    CONFIG_EXTRA_FIRMWARE=""
ok    CONFIG_MODULES=y
ok    CONFIG_IKCONFIG=y
ok    CONFIG_IKCONFIG_PROC=y
ok    CONFIG_DRM=m
ok    CONFIG_DRM_I915=m
ok    CONFIG_DRM_XE 未设置
ok    CONFIG_VIRTIO=y
ok    CONFIG_VIRTIO_PCI=y
ok    CONFIG_VIRTIO_BLK=y
ok    CONFIG_VIRTIO_NET=m
ok    CONFIG_EXT4_FS=y
ok    CONFIG_BLK_DEV_INITRD 未设置
ok    CONFIG_DEVTMPFS=y
ok    CONFIG_DEVTMPFS_MOUNT=y
ok    CONFIG_TMPFS=y
配置断言全部通过    (VERIFY_RC=0)
```
bzImage 大小：`stat -c %s` → `12157952` 字节（与主理人记录的 12,157,952 B 逐字节一致）；`.ko` 模块计数 → `22`。**判定：PASS，与主理人复核一致。**

### 2.2 glibc libc.so.6 哈希（P2 关键锚点）
```
$ sha256sum ~/aos-bootstrap/live-bootstrap/target/glibc-lab/prefix1/lib/libc.so.6
95c6cb1869f79058d53466a625ebab6ba22e439ac0cabe8699b19fc1deb98ecb
```
与 P2 报告 §4 记录的 `95c6cb18…ecb` 逐字符一致。**判定：PASS。**

### 2.3 pass2 C / C++ hello 实跑（chroot 内）
```
$ T=~/aos-bootstrap/live-bootstrap/target
$ sudo chroot $T /bin/bash -lc 'LD_LIBRARY_PATH=/glibc-lab/prefix1/lib /tmp/hello2c'
PASS2_GLIBC_C_OK
$ sudo chroot $T /bin/bash -lc \
   'LD_LIBRARY_PATH=/glibc-lab/prefix1/lib:/glibc-lab/cross2/x86_64-unknown-linux-gnu/lib64 /tmp/hello2cpp'
PASS2_GLIBC_CXX_OK
```
> QA 备注：C++ 首次仅设 `/glibc-lab/prefix1/lib` 时报 `libstdc++.so.6: cannot open shared object file`，补入 pass2 `libstdc++` 的 `lib64` 路径后 PASS。这是**运行时库搜索路径**问题，非自举失败；与 P2 报告「环境性修复，非源码缺陷」的定性一致。**判定：PASS。**

### 2.4 P1 产物哈希自检（只读 `sha256sum -c`）
```
$ cd $T && sha256sum -c ~/aos-bootstrap/p1-key-artifacts.sha256
external/repo/gcc-15.2.0_0.tar.bz2: OK
external/repo/binutils-2.41_1.tar.bz2: OK
external/repo/musl-1.2.5_0.tar.bz2: OK
usr/bin/gcc: OK              # 923f5e46…bec473  gcc 15.2.0（musl 宿主）
```
**判定：PASS（distfiles 与 P1 gcc 未被污染）。**

### 2.5 systemd 255 可执行性（chroot 内）
```
$ sudo chroot $T /bin/bash -lc \
   'LD_LIBRARY_PATH=/glibc-lab/sysroot/lib /glibc-lab/sysroot/bin/systemctl --version | head -2; echo EXIT=$?'
systemd 255 (255)
-PAM -AUDIT -SELINUX ... +BLKID ... +UTMP +SYSVINIT default-hierarchy=unified
EXIT=0
```
**判定：PASS，与主理人复核一致。**

### 2.6 systemd 核心二进制哈希（QA 独立复核）
```
$ sha256sum $T/glibc-lab/sysroot/lib/systemd/systemd $T/glibc-lab/sysroot/bin/systemctl
5e9a5ed55c8b222283a3c28d858cc1672d75cd051815375b4256e1fe55c51210  .../systemd/systemd
de9fb1684ce56d48336010a6ae8e45e8fb5ec247cad3d21b0ccd931924482dc2  .../bin/systemctl
```
与 P3 报告 §5.3 哈希清单逐字符一致。**判定：PASS。**

---

## 3. C 原型 `make test`（本次 QA 亲跑，双端 PASS）

- 本地存在 C 原型：`/Users/amyyu12/Documents/aos/baseline/`，含 `Makefile` / `aos_baseline.c` / `test-protocol.sh`，`make test` 目标 = `all` + `sh ./test-protocol.sh`。
- 测试协议为「订阅端 subscriber + 补丁端 patcher」双客户端模型；两条 PASS 断言分别覆盖 (a) IPC/WillPatch/账本/白名单，(b) 重启后从账本恢复 generation 与 state。
- 在 VM 上复制到 `/tmp/aos-qa-baseline`（**未在本地仓库目录内编译，避免产生 `aos-baseline` 二进制污染工作树**）：

```
$ ssh -p 2222 ubuntu@192.168.31.164
$ cd /tmp/aos-qa-baseline && make clean && make test
rm -f aos-baseline
cc -std=c11 -O2 -Wall -Wextra -Werror -o aos-baseline aos_baseline.c
sh ./test-protocol.sh
PASS: IPC + WillPatch + ledger + allowlist; no display, no LLM
PASS: restart recovers generation + state from ledger
MAKE_TEST_EXIT=0
```
编译器/解释器：`cc (Ubuntu 11.4.0-1ubuntu1~22.04.3) 11.4.0` / `Python 3.10.12`。

**判定：双端 PASS**（两条断言均输出，退出码 0）。该原型证明「无显示栈、无 LLM 下 IPC + Will 账本语义成立」——与 headless 路径目标一致，但其结论仅覆盖 C 原型语义，不替代 Rust 基线的 232 项测试。

---

## 4. 可复现验收命令清单（collected commands，VM 可重放）

> 约定：`$VM = ssh -p 2222 ubuntu@192.168.31.164`；`$T = ~/aos-bootstrap/live-bootstrap/target`（chroot 根）。每条给出**期望输出**。长时构建（P1 412 分钟、Rust 全量）仅列命令与已记录结果，不重放。

### 4.1 【已实证-主理人复核】Rust 全量测试
```bash
$VM 'cd ~/aos && git rev-parse HEAD'                      # 期望 7c3b47ad...54ab
$VM 'cd ~/aos/compositor && cargo test --workspace'       # 期望 test result: 232 passed / 0 failed
```
> 注：主理人在 P4 后（HEAD 7c3b47a）复核；本 QA 未重跑（采信）。本地仓库 HEAD 已核为 `7c3b47a…54ab`（§6）。

### 4.2 【已实证-主理人复核】+【QA 独立复核 PASS（哈希）】P1 live-bootstrap
```bash
$VM 'cd ~/aos-bootstrap/live-bootstrap/target && \
     sha256sum -c ~/aos-bootstrap/p1-key-artifacts.sha256'
# 期望：gcc/binutils/musl tarball + usr/bin/gcc 全部 OK（QA 已重跑，§2.4）
$VM 'cd ~/aos-bootstrap/live-bootstrap && <重放 P1 全链脚本>'
# 期望：EXIT=0，149 步成功，gcc 15.2.0 静态 ELF32（412 分钟，QA 未重放，采信主理人）
```

### 4.3 【已实证-主理人复核】+【QA 独立复核 PASS】P2 glibc
```bash
$VM "cd $T && sha256sum glibc-lab/prefix1/lib/libc.so.6"
# 期望 95c6cb1869f79058d53466a625ebab6ba22e439ac0cabe8699b19fc1deb98ecb（§2.2）
$VM "sudo chroot $T /bin/bash -lc 'LD_LIBRARY_PATH=/glibc-lab/prefix1/lib /tmp/hello2c'"
# 期望 PASS2_GLIBC_C_OK（§2.3）
$VM "sudo chroot $T /bin/bash -lc \
     'LD_LIBRARY_PATH=/glibc-lab/prefix1/lib:/glibc-lab/cross2/x86_64-unknown-linux-gnu/lib64 /tmp/hello2cpp'"
# 期望 PASS2_GLIBC_CXX_OK（§2.3，注意 libstdc++ 路径）
$VM "chroot $T 'readelf -d /tmp/hello2c | grep NEEDED'"    # 期望 NEEDED libc.so.6（glibc，非 musl）
```

### 4.4 【已实证-主理人复核】+【QA 独立复核 PASS】P3 systemd
```bash
$VM "sudo chroot $T /bin/bash -lc \
     'LD_LIBRARY_PATH=/glibc-lab/sysroot/lib /glibc-lab/sysroot/bin/systemctl --version | head -1; echo EXIT=\$?'"
# 期望 systemd 255 (255) / EXIT=0（§2.5）
$VM "sudo chroot $T /bin/bash -lc \
     'LD_LIBRARY_PATH=/glibc-lab/sysroot/lib /glibc-lab/sysroot/lib/systemd/systemd --version | head -1'"
# 期望 systemd 255 (255)
$VM "sha256sum $T/glibc-lab/sysroot/lib/systemd/systemd $T/glibc-lab/sysroot/bin/systemctl"
# 期望 5e9a5ed5... 与 de9fb168...（§2.6）
$VM "chroot $T 'readelf -d /glibc-lab/sysroot/lib/systemd/systemd | grep -E NEEDED'"
# 期望 NEEDED libsystemd-shared-255.so / libsystemd-core-255.so / libc.so.6
```

### 4.5 【已实证-主理人复核】+【QA 独立复核 PASS】内核 6.18.67
```bash
$VM 'stat -c %s ~/kernel-build/src/linux-6.18.67/arch/x86/boot/bzImage'   # 期望 12157952
$VM 'find ~/kernel-build/src/linux-6.18.67 -name "*.ko" -type f | wc -l'  # 期望 22
$VM 'cd ~/kernel-build/src/linux-6.18.67 && \
     sh /path/to/verify-config.sh --ikconfig arch/x86/boot/bzImage'
# 期望 17 条 ok + 「配置断言全部通过」，退出码 0（§2.1；脚本须在内核源码树内执行）
```

### 4.6 【已实证-主理人复核】headless WillPatch 端到端
```bash
$VM 'cd ~/aos/compositor && cargo test --workspace'       # 含 headless/ipc_bridge 相关测试（232 passed）
# 期望三件事：WillApplied 回传 request_id/generation 1；非法路径（/usr）拒绝；重启从 will.jsonl 恢复
```
> 主理人已核；本 QA 未重跑单测套件（采信）。C 原型层面同类语义由 §3 的 `make test` 独立覆盖（协议 WillApplied + 白名单拒绝 + 重启恢复）。

### 4.7 【QA 独立复核 PASS】C 原型 make test
```bash
# 本地基线 → VM 临时目录（避免污染工作树）
scp -P 2222 baseline/{Makefile,aos_baseline.c,test-protocol.sh} \
    ubuntu@192.168.31.164:/tmp/aos-qa-baseline/
$VM 'cd /tmp/aos-qa-baseline && make clean && make test'
# 期望两行 PASS（IPC+WillPatch+ledger+allowlist / restart recovers），MAKE_TEST_EXIT=0
```

### 4.8 【需显示栈-当前未验证】UI 视觉回归（不得写成 PASS）
```bash
# 以下命令在 VM 上预期失败/无意义 —— VM 无 DISPLAY、无 /dev/dri、无 X/Wayland
$VM 'echo $DISPLAY $WAYLAND_DISPLAY; ls /dev/dri; command -v Xorg weston Xvfb'
# 期望：DISPLAY/WAYLAND_DISPLAY 为空，/dev/dri 不存在，无合成器 → 证明无法做视觉回归
# 真机执行（当前未验证）：
#   - Slint 1.16 viewport-* 与 1.18 content-* 语义对照截图
#   - 2560×1600 与 1366×768 各看一次：无溢出、无固定像素错位、Agent 六态可扫读
#   - 主题切换 deep-field ↔ tokyo-night 后 signal 仍为 #ffa028
```

### 4.9 【需真机-当前未验证】MateBook E i915 点亮（不得写成 PASS）
```bash
# VM 无真实 i915 GPU（lspci 显示 1234:1111 虚拟 VGA），无法点亮内屏
# 真机执行（当前未验证）：
#   - 写入 i915.ko（CONFIG_DRM_I915=m，vermagic 匹配）→ 内屏 eDP 点亮
#   - 确认无需 MOK 签名（Secure Boot 已关）、无需重编 vmlinuz
```

---

## 5. 诚实边界（Hard Boundary — 未验证项，明确标注）

### 5.1 【需显示栈-当前未验证】UI 视觉回归
- 事项：Slint 1.16 `viewport-*` 与 1.18 `content-*` 语义差异的视觉回归；设计系统验收清单 §8 的第 1/2/5 项（浏览器画布完整、真机双分辨率无溢出、主题切换色彩不变）。
- **为何未验证**：构建 VM 实测 `DISPLAY`/`WAYLAND_DISPLAY` 为空、`/dev/dri` 不存在、无 `Xorg`/`weston`/`Xvfb`，`lspci` 仅见 QEMU 虚拟 VGA（`1234:1111`）。无显示栈，无法渲染、无法截图比对。
- **判定：未验证（NOT VERIFIED）**，不得记为 PASS。设计系统 §8 的第 3/4 项（grep 硬编码色值、slint-build 语法闸门）属静态检查，可由后续任务单独覆盖；本次 QA 未将其等同于视觉回归。

### 5.2 【需真机-当前未验证】MateBook E 内屏 i915 点亮
- 事项：MateBook E（i915 + eDP）真机点亮内屏、模块注入 `i915.ko`（`CONFIG_DRM_I915=m`）、Secure Boot 关闭下无需 MOK 重签。
- **为何未验证**：当前仅有构建 VM，无 MateBook E 物理机；VM 内 `CONFIG_DRM_I915=m` 只证明模块已编出（extract-ikconfig 断言 PASS），**不等于真机点亮**。固件层研究（`gstack/i915-*`）为纸面方案，未经真机执行。
- **判定：未验证（NOT VERIFIED）**，不得记为 PASS。

---

## 6. 仓库未被改动（证据）

```
$ git rev-parse HEAD
7c3b47adb71a4f4acf38d3570c0baacd84ef54ab
$ git status --short
 M README.md                       # 主理人/他人先前改动，非 QA 本轮产生
?? bootstrap-lab/ ...              # 同上，均为先前存在
?? deliverables/software-company/  # 含本报告（唯一 QA 新增文件）
```
本次 QA 未在 VM 的 `$T`（live-bootstrap/target）内写入任何文件；chroot 内执行 hello/systemd 仅读取产物与打印输出。VM 临时目录 `/tmp/aos-qa-baseline`、`/tmp/qa-*`、脚本副本 `/tmp/qa-verify-config.sh` 均已删除。

---

## 7. Test Report（QA 格式化汇总）

```
# Test Report
## Summary
- Total Acceptance Items: 9 | Verified PASS: 7 | Not Verified (真机/显示栈): 2
- QA 亲跑重复核: 6 项（内核 CONFIG / libc 哈希 / P1 哈希 / pass2 C+C++ / systemd 版本+哈希）+ C make test 双断言
- 采信主理人复核（未重跑长链）: Rust 232 passed、P1 412 分钟全链、headless WillPatch 单测
- Routing Decision: NoOne（无源码 bug；未进入 Round 2）
## Failed Tests
- 无。C++ hello 首次路径缺失由 QA 修正 LD_LIBRARY_PATH 后 PASS（环境问题，非源码 bug）。
## Known Issues
- [需显示栈-当前未验证] Slint 1.16/1.18 viewport-* vs content-* 视觉回归 —— VM 无显示栈。
- [需真机-当前未验证] MateBook E i915 内屏点亮 —— 无物理真机。
```

**总判定**：地基与 agent 层编译/逻辑验收 **PASS**（多项经 QA 独立复核）；C 原型 `make test` **双端 PASS**；**UI 视觉回归与真机点亮两项维持「未验证」**，须在具备显示栈/真机的环境另行验收。
