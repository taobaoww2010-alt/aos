# AOS P5 独立 QA 验收报告

验收人：Edward (QA)。日期：2026-12-15（UTC）。方式：只读审代码 + 独立实跑；未修改任何工程师源文件，未做真机/kexec/刷盘/联网装包。

环境：VM `ssh -p 2222 ubuntu@192.168.31.164`，QEMU 6.2 TCG（无 KVM）；本地与 VM `~/aos/build/strict-base/` 的 `base-smoke.py` SHA-256 一致（`d3b6e7e3…`）。

## 总览

| # | 项目 | 结论 |
|---|---|---|
| 1 | G1–G7 原始串口逐条核对 | **PASS**（3/3 + 自跑 1/1） |
| 2 | G7 SOH 防伪造 | **PASS**（回显无法冒充） |
| 3 | 镜像哈希不一致 | **FAIL — 文档缺陷**（镜像确被重建过；旧日志未标过期；RUNTIME-REPORT journal 数字也不符） |
| 4 | 独立实跑 1 轮 QEMU 冷启 | **PASS**（base sha 前后一致） |
| 5 | 严格链来源守卫 | **PASS** |
| 6 | 偏差/欠账诚实性 | **PASS** |
| 7 | unit 与目录约束 | **PASS**（`/var/lib/aos` 在镜像内实测 0750 root:root） |
| 8 | 负向测试 | **PASS**（全部非零拒绝） |
| 9 | 静态测试 | **PASS**（41/41，含 evidence 测试） |

Routing Decision：**Engineer**（仅文档缺陷：第 3 项要求标注旧日志过期 + 修正 journal 计数；运行时代码与门控无缺陷）。

---

## 1. G1–G7 原始串口逐条核对 — PASS

 Reads：不读 SUMMARY，直接按字节解析 `strict-base-smoke/run-0{1,2,3}.serial.log`。命令映射取自 `base-smoke.py:243-524`，每轮 22 条命令（`__AOS001__`..`__AOS022__`），SOH 定界块用正则 `\x01__AOS(\d+)__BEGIN\x01(.*?)\x01__AOS\1__RC=(\d+)\x01` 提取。

实测值（三轮）：

- G1：`find *glibc-lab*` 空、count `0`、`readlink -f`=`['/usr/bin','/usr/sbin','/usr/lib','/usr/lib64']`、软链 `bin->usr/bin … lib64->usr/lib64`（`base-smoke.py:250-275`）。
- G2：`systemd-analyze taint` 返回 `Unknown command verb 'taint'`；`systemctl show -P Tainted` 空 → 无 `unmerged-usr`（`base-smoke.py:288-299`）。替换事实已记录，未伪称 verb 存在。
- G3：`is-system-running` 逐字节为 `running`（非 degraded）、`--failed` 空、multi-user/aos-console 均 active（`base-smoke.py:308-320`）。
- G4：journald active；`journalctl -b | wc -l` = **497 / 496 / 497**（`base-smoke.py:329-335`）。
- G5：`uname -r`=6.18.67；`udevadm info -q path /dev/vda`=`/devices/pci0000:00/0000:00:03.0/virtio1/block/vda`；`modprobe -n -v i915` rc=0 且输出 `/lib/modules/6.18.67/.../i915.ko`；`modinfo -n` 同路径（`base-smoke.py:347-361`）。
- G6：`findmnt -no FSTYPE /tmp`=`tmpfs`；四段偏移 `[52968,53064,53154,54498]`/`[53284,53380,53470,54814]`/`[53165,53261,53351,54695]` 严格递增；`reboot: Power down` 存在；无 force 标记（`base-smoke.py:435-458`）。
- G7：横幅 `aos-base login: root (automatic login)` 每轮 1 次；AOS001 `id -un` 响应 `root`，rc=0（`base-smoke.py:401-405`）。

结论：SUMMARY 每一条 PASS 断言都能在对应 serial 的原始 SOH 块里找到同值输出；无“只写在 SUMMARY 里”的断言。

命令：`python3 /tmp/qa_parse.py`（逐块 dump 三日志全部 22×3 个 SOH 块）。证据：`run-01/02/03.serial.log`。

## 2. G7 防伪造 — PASS

机制（`base-smoke.py:124-155`）：键入的 payload 只含字面 `\001`；printf 执行时才产生真 SOH(0x01)。因此 tty 回显永远只含 4 个 ASCII 字符 `\001`，不可能产生 0x01。命令输出重定向到 `/tmp/.aos-smoke-*`，再由 `cat` 回填到 BEGIN/RC 标记之间，进一步隔离回显。

字节级实测（三日志一致）：

- 每日志 SOH(0x01) 恰好 132 个 = 22 命令 × 3 标记 × 2 定界符。
- 含 `printf`/`AOS` 的回显行里**原始 SOH 字节数 = 0**；字面 `\001` 文本分别 229/241/235 处。
- AOS001 块：`\x01__AOS001__BEGIN\x01` → `root` → `\x01__AOS001__RC=0\x01` → `\x01__AOS001__END\x01`，`root` 是被 cat 的文件内容，非回显。
- `id -un` 出现次数每日志**恰好 1**；automatic login 横幅每日志 1。

结论：回显无法冒充标记或响应，判 PASS。

命令：`python3 -c 'data=open(f,"rb").read(); ...count(0x01)...'` + `/tmp/qa_parse.py`。

## 3. 镜像哈希不一致 — FAIL（文档缺陷）

调查结论：**镜像确实被重建过**。

- 旧日志 `evidence/2026-12-15/build-logs/p5-image.log:5`：`base image SHA-256: 56bd4954…`，UUID `b5c8f1b1-9cd8-48b2-b3c0-de6c9ae2e8ca`；`p5-smoke.log:1` 同 hash，且用的是**旧版 harness**（无 G7/SOH、journal=495、shutdown 偏移 `[45210,…]`）。
- 当前 VM 镜像：`sha256sum ~/aos/strict-base.raw` = `262b739928f5fafc74675e8d82107abca07ea6c606b8e57670ec6b1c830e89ab`（与 RUNTIME-REPORT:56、base.before/after、SUMMARY 一致）。
- 当前 UUID = `34f8734f-a1dd-48bf-814a-256b8c304893`（`strict-base.raw.provenance.txt`、VM `strict-rootfs/etc/fstab`、`provenance.json` 三处一致），与旧 UUID 不同 → 证明重建。
- `strict-base.raw.SHA256SUMS` 内容即 `262b7399…  strict-base.raw`，与当前镜像**匹配**；provenance `created_utc=2026-12-15T02:14:59Z`、镜像 mtime `02:14:58`，一致。
- 镜像 mtime 02:14:58 晚于旧 build-log 记录、早于最终 strict-base-smoke（02:35），与“先建 56bd 镜像→冒烟→重建为 262b→最终冒烟”的时序吻合。

缺陷：

1. `p5-image.log` / `p5-smoke.log` 保留在最终 `evidence/2026-12-15/build-logs/`，**未标注为过期/被取代**，审阅者会误判当前镜像 hash 为 `56bd…`。要求：在两文件首行加 `SUPERSEDED/STALE` 标注或在 README 明确说明其对应旧镜像。
2. `RUNTIME-REPORT.md:56` “本轮修改验收器与报告，镜像未重建、SHA 未变”只对最终一轮成立，未交代此前由 56bd→262b 的重建，易误导。
3. `RUNTIME-REPORT.md:65` 写 journal 计数 `496/497/495`，而原始串口为 **497/496/497**（`495` 来自旧 `p5-smoke.log` 的旧轮次）。要求按原始 serial 更正。

命令：`grep -rn "56bd4954\|262b7399" build/strict-base`；`sha256sum ~/aos/strict-base.raw`；`cat ~/aos/strict-base.raw.{SHA256SUMS,provenance.txt}`；`stat` 时间戳；`debugfs -R "stat /etc/systemd/system/default.target"`（UUID 对照见 `~/aos/strict-rootfs/etc/fstab`）。

运行时镜像本身无缺陷（hash/SHA256SUMS/provenance 自洽），故此项判**文档缺陷**而非运行时 FAIL。

## 4. 独立实跑 1 轮 — PASS

- 新证据目录：`evidence/2026-12-15/qa-independent/`（未覆盖工程师证据）。
- 命令（VM）：
  `python3 base-smoke.py --bundle ~/aos-minimal-bundle-v4 --disk ~/aos/strict-base.raw --evidence ~/aos/build/strict-base/evidence/2026-12-15/qa-independent --runs 1`
- 真实 QEMU 冷启：`qemu-system-x86_64 -machine q35 -accel tcg -m 1024 … snapshot=on`，exit 0。
- base sha before = after = `262b7399…`（`SUMMARY.txt` 内 `DISK_UNCHANGED=yes`）；`QA_SMOKE_RC=0`。
- 自跑 serial 独立解析：19/19 项 PASS（含 `is-system-running` 恰为 `running`、G7 防伪造）；`run-01.json` passed=true、35 条断言 0 失败；`SHA256SUMS` 5 项完整性 OK。
- 已把 serial/json/SUMMARY/SHA256SUMS + `qa-console.log` 拷回本地 `qa-independent/`。

## 5. 严格链来源守卫 — PASS

在 VM `~/aos/strict-rootfs/` 上执行：

- `dependency-provenance.json` 共 425 条：`sysroot3=399, kernel-modules=24, busybox=1, generated=1`；**宿主 `/usr` 来源 0 条**；唯一非严格前缀项是 `generated` 的 `/usr/sbin/init`（README:71-72 已披露为 systemd 逐字节副本）。
- `.comment` 含 GCC 15.2.0 者 423/425；2 例为纯汇编 `crti.o/crtn.o`（无 `.comment`，README:27-28 白名单）。
- `strings usr/lib/ld-linux-x86-64.so.2 | grep -c glibc-lab` = **0**（sysroot3 loader 同为 0）。
- 425 个 ELF 全量 `readelf -d`/`-l`：含 glibc-lab 的**动态标签/段 0 处**；`interpreter` 仅 `/lib64/ld-linux-x86-64.so.2`(88) 与 `/usr/lib/ld-linux-x86-64.so.2`(17)，均在允许清单。
- `.dynstr` 82 条残留（README:68-70、`artifacts/embedded-path-scan.txt`）：抽查 `systemctl`，`strings` 见 `d:/glibc-lab/sysroot3/lib64`，但真实 `RPATH=/usr/lib/systemd`、`PT_INTERP=/lib64/ld-linux-x86-64.so.2` —— 确认无动态标签引用，仅为未使用字符串。

## 6. 偏差/欠账诚实性 — PASS

- `G-BPF: DEFERRED / UNVERIFIED` 出现在 `README.md:64-65`、`RUNTIME-REPORT.md:10-11`、`SUMMARY.txt:10`（及 run JSON）；从未标 PASS。
- `G-PASSWD … UNVERIFIED / P7` 出现在 `RUNTIME-REPORT.md:13-15,74-75`、`SUMMARY.txt:9,45,80,115`（三轮各一条）；README:52-60 亦明示密码登录 UNVERIFIED/P7。从未标 PASS、未从清单删除。
- 结论：真实 UEFI / 真机 / BPF / 密码登录均未被计为 PASS，符合范围约束。

## 7. unit 与目录约束 — PASS

- `/var/lib/aos`：在**镜像内**用 `debugfs -R "stat /var/lib/aos" ~/aos/strict-base.raw` 实测 `Mode: 0750, User: 0, Group: 0`（root:root 0750），不是只读脚本。
- 所有 unit ExecStart：仅 `units/aos-console.service:26` 自定义项，为绝对路径 `-/usr/sbin/agetty …`；全 rootfs 扫描唯一 `/bin/sh` ExecStart 是被 mask 的上游 `debug-shell.service:20`（mask 见 `units/masks.txt`），无 `/bin/sh -c` 承载 agent 逻辑。
- 镜像内 `/etc/systemd/system/default.target` 为 symlink → `/usr/lib/systemd/system/multi-user.target`（debugfs `Fast link dest`），符合 `default.target=multi-user.target`。

## 8. 负向测试 — PASS

在隔离 `/tmp` 中用**真实** `common.sh:verify_image_manifest`（prepare-vm.sh 调用的同一函数）测试：

| 场景 | rc | 输出 |
|---|---|---|
| 合法 manifest+image | 0 | 通过 |
| 缺 manifest | 1 | `ERROR: missing manifest` |
| hash mismatch | 1 | `ERROR: SHA256 mismatch` |
| 镜像被篡改 | 1 | `ERROR: SHA256 mismatch` |
| manifest 未覆盖该镜像名 | 1 | `ERROR: missing artifact` |
| 路径穿越 | 1 | `ERROR: unsafe manifest path` |

`base-smoke.py` 缺 sidecar provenance → `error: missing disk provenance`（rc=2）；provenance 缺 `rootfs_kernel_release` → `has no rootfs_kernel_release=`（非零）。

测试后复核 `sha256sum ~/aos/strict-base.raw` 仍为 `262b7399…`，未留下被篡改镜像。命令：`/tmp/qa_negative.sh` + 独立 /tmp fixture。

## 9. 静态测试 — PASS

- `cd build/strict-base && python3 -m unittest tests.test_strict_base -v` → `Ran 41 tests … OK (skipped=1)`（AOS_EVIDENCE 未设）。
- `AOS_EVIDENCE=evidence/2026-12-15/strict-base-smoke python3 -m unittest tests.test_strict_base` → `Ran 41 tests … OK`（0 skip），evidence 测试检查真实 SUMMARY/run 文件存在且无 FAIL。
- 未见任何测试把“未运行”的东西标成 PASS：evidence 测试只读真实文件；门控 PASS 全部来自串口实跑。

## 范围外 / 不计入 PASS

真实 UEFI、真机启动、BPF（内核未开 CONFIG_BPF_SYSCALL/CGROUP_BPF）、基于密码的 /etc/shadow 登录：均 UNVERIFIED/DEFERRED，不计入任何 PASS。

## 已知问题（交 Engineer）

1. `build-logs/p5-image.log`、`p5-smoke.log` 未标注为过期（对应已被取代的 56bd 镜像/旧 harness），需加 SUPERSEDED 标注或在 README 说明。
2. `RUNTIME-REPORT.md:56` 需补一句交代 56bd→262b 的重建；`RUNTIME-REPORT.md:65` journal 计数需由 `496/497/495` 更正为 `497/496/497`。
