# AOS P7 实测报告 — 文本界面 + 可移植 Agent 核心

日期 2026-12-16（UTC）。证据目录 `evidence/2026-12-16/` 下四组清单
`host/ SHA256SUMS`（7 项）、`strict/ SHA256SUMS`（8 项）、
`t4-image/ SHA256SUMS`（5 项）、`t4-login/ SHA256SUMS`（9 项），
外加源码清单 `evidence/SOURCE-SHA256.txt`（14 项）。所有清单在
VM 与本地均通过 `sha256sum -c`（Mach-O 侧用 `shasum -a 256 -c`）。

## 1. 范围与边界

全部新文件位于 `build/agent-core/`，共 **14 个源文件**。`build/minimal-vm`、
`build/systemd-rootfs`、`build/strict-base`、`build/network-strict` 的既有源码和
产物只读；P7 组装把 P6 sysroot **复制**到 `/glibc-lab/sysroot-p7` 后再改动。
不碰真机、kexec 或刷盘；所有运行证据来自 QEMU（`snapshot=on`）。

严格链：`GCC 15.2.0`（`/glibc-lab/cross2/bin/x86_64-unknown-linux-gnu-gcc`）
+ `/glibc-lab/sysroot-p6`（glibc 2.40）。未使用宿主 gcc、宿主头、Ubuntu deb、
GCC 11.4 过渡产物或联网 esp-idf。

## 2. T1 契约冻结

* `aos_port.h`：`AOS_PORT_ABI=1`，vtable 15 个回调，必需项缺失或 abi 错误时
  `aos_core_init()` 返回错误。`AOS_PROFILE_REASON_MAX=256`（profile A）。
* `SCHEMA-v2.md` + `will.schema.json`：v2 字段 `schema_version=2`、`ts`、
  `ts_kind`、`body_id`，以及 hash chain（`prev_hash -> hash`，FNV-1a 16 hex）。
* 时钟规则：墙钟缺失 → `ts=0, ts_kind="rel"`，`Clock` 返回
  `Event|Clock|untrusted|rel`；**mono 不冒充墙钟**。rel 时 ts 必须 0，abs 时
  ts 必须 >0，由 verifier 与共享向量的 `expect_one_of` 强制。

## 3. T2 三个构建目标

| 目标 | 状态 | 证据 |
|---|---|---|
| host mock（clang + mock port） | **PASS** | `host/nm-aos-core.txt`, `host-rel.log`, `host-abs.log` |
| x86_64 严格链（GCC 15.2.0 + linux port） | **PASS** | `strict/nm-aos-core.txt`, `comment.txt`, `interp.txt`, `strict-abs.log` |
| ESP32/FreeRTOS | **UNVERIFIED（源码）** | `port_freertos.c`；无工具链、无 runtime 声称 |

严格链产物属性：

* `.comment` = `GCC: (GNU) 15.2.0`（`strict/comment.txt`）
* `PT_INTERP` = `/lib64/ld-linux-x86-64.so.2`（sysroot-p6 loader，`strict/interp.txt`）
* `NEEDED` = `libc.so.6`，无 RPATH/RUNPATH 指向宿主路径（`strict/dynamic.txt`）

## 4. nm -u 白名单（`nm-aos-core.txt`）

* 严格链 `aos_core.o` 未定义符号：`memcpy, memset, strcmp, strlen, strncmp`
  —— **全部在允许集合内**，`NM_WHITELIST_PASS`。
* host Mach-O `aos_core.o` 额外记录 clang 平台桩 `chkstk_darwin`、
  `memcpy_chk`、`bzero`（显式记录，不计入 POSIX/malloc 违规），
  `NM_WHITELIST_PASS`。
* 核心没有 malloc、socket、poll、fopen、getenv、mkdir、signal 依赖。

## 5. T3 协议向量与工具

* `tests/vectors/proto_v1.txt`：12 条向量，覆盖 Ping / Subscribe /
  WillGet / WillPatch（成功与 allowlist 拒绝）/ 未知命令 / Clock 时钟信任 /
  state.toml 持久化 / schema v2 字段 / 重启恢复。
* host（rel 时钟）与 x86_64 严格链（abs 时钟）跑**同一份**文件，各自
  `CONFORMANCE_PASS vectors=12`（`host/host-rel.log`, `strict/strict-abs.log`）。
* `aos-ledger-verify`：两目标都 `LEDGER_VERIFY_PASS entries=1`。
* `aos-self-export/import`：两目标都 `EXPORT_PASS` + `IMPORT_PASS` +
  `LEDGER_VERIFY_PASS`，bundle hash 前后一致。
* 真实 ESP32 迁移 **UNVERIFIED**。

## 6. T4 密码登录（3/3）

P7 镜像去掉 `--autologin`，保留 util-linux agetty → 静态 BusyBox 1.36.1
login（无 PAM，直接读 `/etc/shadow`），开发账号 `aostest / aos-test`。
串口输入用户名与密码后断言 `id -un == aostest`。

服务以非 root 账号 `aostest` 运行（`User=aostest`，`RuntimeDirectory=aos`，
`StateDirectory=aos`），socket 在 `/run/aos/aos-core.sock`，避免 root socket
不可被测试账号连接的问题。

* 镜像：`/home/ubuntu/aos/strict-agent.raw`
* 镜像 SHA-256：`cb33f6e7d41444f04b4f9102264a08ade668c6c61b5d90aebac8ea09bea60307`
* 根文件系统 UUID：`0350cd46-a2b1-401b-93fc-1230502d7e1f`
* 3/3 结果：`AOS_P7_SMOKE_RESULT=PASS (3/3, manifest=9)`；镜像前后 SHA 一致；
  三轮每轮 21 项门全部 `passed=true`（见各 `run-0N.json`）。
* 每轮门：L1 agetty `login:` 且无 autologin；L2 `Password:` 提示；
  L3 `id -un=aostest`；L4 `/run/aos/aos-core.sock` 存在；
  L5 `aos-tools ping` = `Event|Pong`；L6 aostest `exit` 后 agetty 重新给出
  `login:`，用 root 登录（密码为空，来自 P5 builder 的
  `AOS_ROOT_PASSWORD=REDACTED`），在 root
  session 执行 `systemctl poweroff --no-block`，QEMU 正常退出。见
  `t4-login/SUMMARY.txt` 与 `run-0{1,2,3}.serial.log`。
* **完整 systemd 关机事务**（P5 strict-base G6 同款硬门，逐项按偏移顺序断言）：
  `shutdown.target`（Reached target System Shutdown.）→
  `final.target`（Reached target Late Shutdown Services.）→
  `systemd-poweroff.service`（Finished System Power Off.）→
  `poweroff.target`（Reached target System Power Off.）→
  `systemd-shutdown[1]` 的 sync filesystems / unmount / all filesystems
  unmounted / Powering off → 内核 `reboot: Power down` → QEMU rc=0；
  且 `poweroff -f` / `--force` 均未出现。三轮的顺序偏移均为单调递增。

**身份与总线边界**：本 systemd 矩阵 `-Ddbus=disabled` 且无 logind。非 root 的
aostest 只承担身份（L3）与 core 存活（L4/L5，走 IPC 协议 ping，不依赖
D-Bus）；关机由 root session 完成——root 经 `/run/systemd/private` 直连 PID1，
触发完整的 systemd-shutdown 事务。**不使用 QMP system_powerdown/quit 绕开
关机事务，不给 aostest 加 sudo/polkit，不用 `poweroff -f`/`--force`。**

## 7. 未验项（不得写成 PASS）

* 内核 BPF syscall/cgroup2 + bpffs/cgroup2 运行时门已在 P8 通过；BTF/CO-RE 与
  systemd bpf-framework 仍 `NOT_CONFIGURED / NOT_COVERED`。
* ESP32 runtime：无工具链，`UNVERIFIED`；桩头语法检查通过不等于 runtime PASS。
* 真机启动：仅 QEMU，无 kexec/刷盘。

## 8. 2026-12-20 可移植收口补充

`p7-portability-closeout.sh` 已在本机实跑得 `P7_PORTABILITY_CLOSEOUT_OK`，证据
`evidence/2026-12-20/p7-portability-closeout/`：

* host 与 strict 两端重新跑通 `CONFORMANCE_PASS vectors=12` 与
  `NM_WHITELIST_PASS`，严格链 `.comment` 仍为 `GCC: (GNU) 15.2.0`。
* 两端共用同一份 `tests/vectors/proto_v1.txt`，SHA256
  `cdb080fe2d22472b865d576814ddcf2f62fbee5801bb4c0543e338d129699589`。
* `port_freertos.c` 修正了缺失 `esp_log.h` / `sys/time.h` / `netinet/in.h` /
  `arpa/inet.h`、以及 `task_spawn` 丢弃 `arg` 并错误强转函数指针的问题；
  用最小 ESP-IDF/FreeRTOS 桩头 `clang -fsyntax-only -Werror` 得
  `FREERTOS_SOURCE_SYNTAX_OK`。**这仍是源码级检查，ESP32 runtime UNVERIFIED。**
* CI 分支触发补上当前工作分支
  `workbuddy/p8-strict-chain-bootstrap-da10b7a7`，避免该分支 push 不跑门；
  CI 仍只跑 host mock，不冒充严格链绿。
