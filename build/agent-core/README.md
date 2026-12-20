# AOS P7 — 文本界面 + 可移植 Agent 核心

P7 把 P5 基线里那套「Unix socket IPC + will/state ledger」语义抽成一个**零
malloc、零 POSIX 依赖**的可移植核心 `aos_core.c`，再通过 ABI 1 vtable 注入
时钟、存储、流、任务、日志与 body identity。三份产物共用同一份核心源码：
host mock、x86_64 严格链 GCC 15.2.0、ESP32/FreeRTOS（仅源码）。

**没有**用 baseline 顶替：baseline 只作为语义参照（协议、generation、allowlist、
持久化顺序）存在于 `baseline/aos_baseline.c`，P7 目录里没有复制或链接它。

## 文件（14 个源文件，含文档与向量）

| 文件 | 角色 |
|---|---|
| `aos_port.h` | ABI 1 契约：vtable、错误码、profile 参数、API；冻结 |
| `SCHEMA-v2.md` | will.jsonl schema v2、时钟规则、hash chain、迁移契约 |
| `will.schema.json` | 同一契约的机器可读 JSON Schema |
| `aos_core.c` | 核心：协议分派、状态/账本、schema v2、hash chain、零 POSIX |
| `port_mock.c` | host mock port + main（rel/abs 两种时钟模式） |
| `port_linux.c` | x86_64 严格链 Linux port + daemon main（abs 时钟） |
| `port_freertos.c` | ESP32/FreeRTOS port **源码**，语法检查通过，runtime UNVERIFIED |
| `aos-tools.c` | `ledger-verify` / `self-export` / `self-import` / `ping` |
| `conformance.py` | 共享协议向量解释器（host 与 x86_64 都跑同一份文件） |
| `tests/vectors/proto_v1.txt` | 12 条协议向量（Ping/Subscribe/WillGet/WillPatch/allowlist/Clock/重启恢复/schema v2） |
| `build.sh` | `host` / `strict` 两个构建目标 + nm 白名单 + 向量回归 |
| `p7-portability-closeout.sh` | 可移植收口：FreeRTOS 桩头语法检查 + 两端同向量/nm/工具链证据核验 |
| `p7-image.py` | rootfs/镜像组装 + 3/3 密码登录冷启验收 |
| `README.md` | 本文件 |
| `RUNTIME-REPORT.md` | 实测报告与证据索引 |

## 契约要点

* `struct aos_port` 的 `abi` 必须等于 `AOS_PORT_ABI=1`；必需回调缺失时
  `aos_core_init()` 直接拒绝启动。
* `wall_utc()` 返回 `AOS_ENOTSUP` → 账本写 `ts=0, ts_kind="rel"`，协议
  `Clock` 返回 `Event|Clock|untrusted|rel`。**mono_ms 永远不冒充墙钟。**
* `reason` 长度上限是编译期 profile 参数 `AOS_PROFILE_REASON_MAX`（默认 256）。
* `nm -u aos_core.o` 只允许
  `memcpy/memmove/memset/memcmp/strlen/strcmp/strncmp/vsnprintf`；
  host Mach-O 额外记录 clang 平台桩（`chkstk_darwin`/`memcpy_chk`/`bzero`），
  严格链 ELF 目标不允许任何额外符号。

## 构建与验收

```sh
# host（Mac 本机）
./build.sh host

# x86_64 严格链（在 ubuntu@aos-build:2222 的 ~/aos/build/agent-core 下）
./build.sh strict

# 可移植收口（本机；只做源码/证据核验，不冒充 ESP32 runtime）
./p7-portability-closeout.sh

# 组装镜像（同一 VM）
python3 p7-image.py --aos-core work/strict/aos-core \
    --aos-tools work/strict/aos-tools \
    --bundle /home/ubuntu/aos-minimal-bundle-v4 \
    --evidence evidence/$(date -u +%F)/t4-image

# 3/3 密码登录冷启
python3 p7-image.py --smoke --disk /home/ubuntu/aos/strict-agent.raw \
    --bundle /home/ubuntu/aos-minimal-bundle-v4 \
    --evidence evidence/$(date -u +%F)/t4-login
```

严格链目标复用 P5/P6 已验收的 `/glibc-lab/cross2/bin/x86_64-unknown-linux-gnu-gcc`
（GCC 15.2.0）与 `/glibc-lab/sysroot-p6`；不使用宿主 gcc、宿主头、Ubuntu deb
或 GCC 11.4 过渡产物。镜像组装把 P6 sysroot **复制**到 `/glibc-lab/sysroot-p7`
后再修改，P5/P6 的源码、sysroot 与产物只读。

## 登录边界（P5 → P7）

P5/P6 的 `aos-console.service` 用 `agetty --autologin root` 绕过密码，只验证
agetty→BusyBox login→shell 身份链，密码路径明确记为 `UNVERIFIED / P7`。
P7 去掉 `--autologin`，保留同一份 util-linux agetty 与静态 BusyBox 1.36.1
login applet（无 PAM，直接读 `/etc/shadow`），用开发账号 `aostest/aos-test`
在串口输入密码，断言 `id -un == aostest`；core 存活由 `aos-tools ping` 走 IPC
验证（不依赖 D-Bus）。关机时 aostest `exit`，agetty 重新给出 `login:`，用 root
登录（空密码）执行 `systemctl poweroff --no-block`，完整 systemd 关机事务
（shutdown.target → final.target → systemd-poweroff.service → poweroff.target →
systemd-shutdown sync/unmount/powering off → 内核 Power down → QEMU rc=0）
逐项断言，不用 QMP 或强制关机。SHA-512 crypt 字符串来自已验收的 P5 rootfs
构建器，开发镜像专用，已在其 provenance 中披露。

## 未验项（不得写成 PASS）

* **ESP32 runtime**：`xtensa-esp32-elf-gcc`、`riscv32-esp-elf-gcc`、`idf.py`、
  `qemu-system-xtensa`、`qemu-system-riscv32`、`~/esp*`、`~/esp-idf` 均不存在；
  `port_freertos.c` 已做桩头语法检查（`FREERTOS_SOURCE_SYNTAX_OK`），但 runtime
  仍标 **UNVERIFIED**，不联网装 esp-idf。
* **BPF**：内核 `CONFIG_BPF_SYSCALL/CGROUP_BPF` 与 bpffs/cgroup2 运行时门已通过；
  BTF/CO-RE 与 systemd bpf-framework 仍 `NOT_CONFIGURED / NOT_COVERED`，见
  `deliverables/research/p8-btf-core-bpf-framework-decision-2026-12-20.md`。
* **真实硬件**：仅 QEMU（`snapshot=on`）冷启，不碰 kexec、刷盘或真机。
