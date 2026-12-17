# AOS P7 独立 QA 验收报告

验收人：Edward (QA)，第二层质量门。日期：2026-12-16（UTC）。方式：只读审码 + 独立重跑全部核心门与 T4 完整关机门 + 负向测试。未改任何工程师源文件，未碰真机/kexec/刷盘/联网装包。自建 scratch 目录（`~/aos/p7-qa-strict`、`/tmp/aos-p7-qa-host`）与全新证据目录 `evidence/2026-12-16/qa-independent/` 重跑，未覆盖工程师证据。

环境：VM `ssh -p 2222 ubuntu@192.168.31.164`，QEMU 6.2 TCG 无 KVM；严格链 `/glibc-lab/cross2/bin/x86_64-unknown-linux-gnu-gcc`（GCC 15.2.0）+ `/glibc-lab/sysroot-p6`；host clang（本地 macOS）。镜像 `/home/ubuntu/aos/strict-agent.raw` 实测 SHA-256 `cb33f6e7d41444f04b4f9102264a08ade668c6c61b5d90aebac8ea09bea60307`（sidecar 一致）。

## IS_ACCEPTED = YES

逐项：8 PASS / 0 FAIL / 0 UNVERIFIED（仅范围外项按 UNVERIFIED 披露）。独立重跑证明代码真能工作，未发现假通过或门降级。P7 可作为结案门通过。

---

## 1. 源码清单 — PASS
VM 与本地分别 `sha256sum -c evidence/SOURCE-SHA256.txt`：各 **14/14 OK**，两清单逐字节一致。`aos_port.h=bde6abc6…`（ABI 1 冻结值）、`p7-image.py=9a4758e4…`、`README.md=949d8e91…`、`RUNTIME-REPORT.md=f9dca5ae…` 与 team-lead 核验的最新版一致。

## 2. 核心门 — PASS（全部独立重跑，非读日志）

在自建 scratch 目录重新编译并驱动，未复用工程师 work/evidence。

- **nm 白名单**：严格链 `nm -u aos_core.o` undefined=`memcpy,memset,strcmp,strlen,strncmp,vsnprintf`（8 项白名单子集），`unexpected=none`，`NM_WHITELIST_PASS`；无 malloc/socket/poll/fopen/getenv/mkdir/signal。host Mach-O 额外 `bzero/chkstk_darwin/memcpy_chk` 显式记为平台桩，未计入严格目标。
- **12 协议向量**（同一 `tests/vectors/proto_v1.txt`）：host(rel)、host(abs)、strict(abs) 三路各 `CONFORMANCE_PASS vectors=12`。
- **账本**：两目标 `LEDGER_VERIFY_PASS entries=1`。**self-export/import**：host 与 strict 均 `EXPORT_PASS`+`IMPORT_PASS`+`LEDGER_VERIFY_PASS`，export 的 sha256 与 import 的 bundle_hash 一致（host `d710789f89935a61`、strict `a8c39aeb88ca55e4`）。
- **严格链产物属性**：`.comment` = `GCC: (GNU) 15.2.0`；PT_INTERP=`/lib64/ld-linux-x86-64.so.2`；NEEDED 仅 `libc.so.6`；无 RPATH/RUNPATH。
- **schema v2 时钟规则**：host rel 行 `ts=0,ts_kind=rel`；strict abs 行 `ts=1797424272082,ts_kind=abs`（>0）。`conformance.py:153-161` 与 `aos-tools.c:233-244` 双重强制；wall_utc 返回 ENOTSUP 时写 rel、不用 mono 冒充墙钟（SCHEMA-v2.md:41-55）。
- 命令：`cd scratch && ./build.sh strict`（VM）、`./build.sh host`（本地）；`nm -u`、`readelf -p/-l/-d`；独立检查 ledger jsonl。

## 3. T4 密码登录 — PASS（独立重跑 3 轮，逐字节核实）

`python3 p7-image.py --smoke --bundle ~/aos-minimal-bundle-v4 --disk ~/aos/strict-agent.raw --evidence …/qa-independent --runs 3`，真实 QEMU TCG 冷启，`AOS_P7_SMOKE_RESULT=PASS (3/3, manifest=9)`，base sha before=after=`cb33f6e7…`。

每轮原始 `run-0N.serial.log` 逐字节核实：
- `aos-base login: aostest`（echo 用户名）×1、`Password: `×1、`automatic login`=0 → 真实 agetty 密码提示，无 autologin 绕过（L1/L2）。
- 4 个 SOH 块（`__AOSP001__`–`__AOSP004__`）：原始 SOH 24/24 全落在合法标记内，`stray SOH=0`；块体分别 `aostest`（id -un，L3）、`SOCKET_OK`（L4 `/run/aos/aos-core.sock`）、`PING_PASS Event|Pong`（L5）、`root`（L6 root 会话 id -un）。键入命令只含字面 `\001`，回显无法冒充输出。
- aostest `exit` → agetty 重新出 `login:` → root 登录 → `id -un=root` → `systemctl poweroff --no-block`（L6）。

## 4. 完整关机门（首要审查点）— PASS（独立亲自开 3 轮）

QMP 已彻底删除：`p7-image.py` 无 `-qmp` 启动参数、无 `qmp_quit` 函数、无 qmp.sock；`grep -i qmp p7-image.py` 仅第 476 行注释「No QMP power event」。QEMU 启动命令无 `-qmp`。

每轮原始 serial（去 ANSI 后偏移，三轮全单调递增）：
`Reached target System Shutdown.`(41642) → `Reached target Late Shutdown Services.`(41738) → `Finished System Power Off.`(41789) → `Reached target System Power Off.`(41828) → `systemd-shutdown[1]: Syncing filesystems and block devices.`(41879) → `Unmounting file systems.`(42203) → `All filesystems unmounted.`(42428) → `Powering off.`(43172) → 内核 `reboot: Power down`(43344)。run02 `[41807…43509]`、run03 `[41806…43508]` 同样单调。`poweroff -f`/`--force`/`--force --force` 均无；QEMU rc=0。

**回答 team-lead 三问的更新版**：QMP 版本已作废，无需判定 QMP 假通过。当前版本用 root 经 `/run/systemd/private` 执行 `systemctl poweroff --no-block`，在真实 serial 上逐项断言完整 systemd-shutdown 事务，与我独立实测一致——是真实四段式关机，不是门降级、不是假通过。

**说明（非缺陷）**：engineer 与我的 `run-0N.json` 都是 **21 项**门（非 team-lead 所说的 22），且都**没有**「root password prompt」PASS 门。原因：root 空密码被 agetty 直接放行、不出现 `Password:` 提示（`Password:` 每轮仅 1 次，属 aostest），验收器 `p7-image.py:488-501` 只在确实看到提示时才记该门——如实不记，未把未发生的提示包装成 PASS。

## 5. 新增检查（披露/清除）— PASS
- root 开发空密码三处披露：README.md:80「开发镜像专用」、RUNTIME-REPORT.md:84 字面 `AOS_ROOT_PASSWORD=empty-development-image-not-for-deployment`、rootfs provenance.json:47 `"root_password": "empty (development image, QEMU snapshot=on only)"`；README.md:79 与 RUNTIME-REPORT.md:99 明确「不用 QMP/强制关机」。
- 旧「不重验关机 / clean shutdown verification scope: not re-asserted」PASS gate 描述已从 README.md、RUNTIME-REPORT.md 彻底清除（grep 无命中）。README.md:71 的「密码路径 UNVERIFIED / P7」是描述 P5 历史状态、紧接说明 P7 已改为密码验证，非遗留假陈述。

## 6. 负向测试 — PASS
独立 scratch 中把 rel 行 `ts` 从 0 改为 999 → `aos-ledger-verify` 输出 `LEDGER_VERIFY_FAIL row 1 ts_kind=rel but ts=999`、rc=1（改前基线 PASS、rc=0），测试后删除坏 state 恢复。证明 schema 时钟规则真强制、验收器不假 PASS。

## 7. 全局 — PASS
- 4 个既有阶段源码/产物自 P7 开始（2026-12-16 06:00）后零改动（VM `find -newermt` 检查 minimal-vm/systemd-rootfs/strict-base/network-strict 均空；network-strict 的 12-16 文件仅为我上一轮 P6 QA 探针日志 02:4x）。
- ABI 1 冻结：`aos_port.h=bde6abc6…` 未动。
- UNVERIFIED 诚实：ESP32 runtime（无工具链，仅 `port_freertos.c` 源码）、G-BPF（DEFERRED/UNVERIFIED）、真机启动均标注、不计 PASS（README.md:84-88、RUNTIME-REPORT.md:104-105、SUMMARY `AOS_P7_G_BPF`、`AOS_P7_ESP32_RUNTIME=UNVERIFIED`）。
- 未碰真机/kexec/刷盘；全部 QEMU snapshot=on。

## 证据路径
- 独立 T4/关机证据：`evidence/2026-12-16/qa-independent/`（SUMMARY.txt、run-0{1,2,3}.{json,serial.log}、base.before/after.sha256、SHA256SUMS、qa-console.log）。
- 工程师证据：`evidence/2026-12-16/t4-login/`、`evidence/2026-12-16/strict/`、`evidence/2026-12-16/t4-image/`、`evidence/SOURCE-SHA256.txt`。
- strict scratch 证据：`~/aos/p7-qa-strict/evidence/2026-12-16/strict/`；host scratch：`/tmp/aos-p7-qa-host/`。

## 范围外（不计 PASS，均已披露 UNVERIFIED）
真实 UEFI / 真机启动 / kexec / 刷盘、ESP32/FreeRTOS runtime、G-BPF syscall、密码学部署级加固（root 空密码仅开发镜像）。
