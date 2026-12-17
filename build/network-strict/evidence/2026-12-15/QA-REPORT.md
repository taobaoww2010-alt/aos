# AOS P6 独立 QA 验收报告

验收人：Edward (QA)。日期：2026-12-16（UTC）。方式：只读审代码 + 独立实跑 + 独立 netif 探针；未改工程师源文件，未做真机/kexec/刷盘/联网装包。

环境：VM `ssh -p 2222 ubuntu@192.168.31.164`，QEMU 6.2 TCG（无 KVM）。镜像 `/home/ubuntu/aos/strict-network.raw`，实测 SHA-256 `793f4ca232155e36ed0c11cd4839d3fc900c80c1373278b976e3057f0882c0bb`（与 sidecar .SHA256SUMS 一致）。

## 总览

| # | 项目 | 结论 |
|---|---|---|
| 1 | 三份原始 serial SOH 块逐条核对 N1–N5 + P5 回归 | **PASS**（3/3 + 自跑 1/1） |
| 2 | 防伪造（含 818 混行、ping RC） | **PASS** |
| 3 | networkd 状态真实性（重点） | **PASS**（独立探针证实时变 off/routable） |
| 4 | 镜像内 readelf wpa / libnl | **PASS** |
| 5 | DNS helper（BusyBox、无 resolved） | **PASS** |
| 6 | 欠账诚实性（BPF/密码/SAE 等） | **PASS** |
| 7 | 独立实跑 1 轮 | **PASS**（base sha 前后一致） |
| 8 | 负向测试 | **PASS** |
| 9 | 静态测试 | **PASS**（19/19） |

Routing Decision：**NoOne**。未发现源码 bug 或假通过。见文末「注意」一条（对 team-lead 前提的澄清，非缺陷）。

---

## 1. 三份原始 serial SOH 块逐条核对 — PASS

不读 SUMMARY，按字节解析 `network-smoke/run-0{1,2,3}.serial.log`。机制同 P5：`SerialSession.run()`（`network-smoke.py:94-115`）键入只含字面 `\001`，真实 SOH(0x01) 由 printf 产出，块格式 `\x01__AOSnnn__BEGIN\x01…\x01__AOSnnn__RC=n\x01`。每轮 28 个命令块（AOS001–028）。命令→门映射来自 `network-smoke.py:294-530`。

逐块实测（三份一致，列 run-01 值；run-02/03 已全量解析同形）：

- AOS001 `root`（G7 id-un）；AOS002 `systemd /usr/sbin/init`（G0）；AOS003 空（G1 无 lab path）；AOS004 `/usr/bin /usr/sbin /usr/lib /usr/lib64`（G1 merged-usr）；AOS005 空（G2 Tainted 无 unmerged-usr）。
- AOS006 **`running`**（G3 `is-system-running`，恰为 running 非 degraded）；AOS007 空（G3 --failed）；AOS008 `active`（G4 journald）；AOS009 `520`（run01）/520/519（run02/03，G4 journal ≥50）。
- AOS010 `/devices/.../virtio1/block/vda`（G5 udev）；AOS011 `6.18.67`（G5）；AOS012 insmod `/lib/modules/6.18.67/...i915.ko`（G5 kmod）。
- AOS013 `active`（N1 networkd active）；AOS014 networkd journal（含 `07:05:55 DHCPv4 address 10.0.2.15/24 …acquired from 10.0.2.2`）；AOS015 `Failed to connect to system bus`（networkctl 不可用，如实记录）；AOS016 `/run/systemd/netif/links/{1,2,3}` 全量（link2 `OPER_STATE=routable`，owner systemd-，Dec 15 07:05）；AOS017 `OPER_STATE=routable / IPV4_ADDRESS_STATE=routable`（N1 等价字段）。
- AOS018 `inet 10.0.2.15/24 … dynamic eth0`（N1 DHCP）；AOS019 `nameserver 10.0.2.3`（N2）；AOS020 lease 含 `DNS=10.0.2.3`（N2，与 resolv.conf 一致）。
- AOS021/022/025/026 ping：rc 序列 [0,1,0]（N3）；AOS023 `root`（断链时串口仍执行）；AOS024 恢复后 routable。
- AOS027 `wpa_cli v2.12.2`（N4，在**镜像串口内**执行）；AOS028 `tmpfs`（N5）。
- N5 关机四段 `Reached target System Shutdown.`→`Late Shutdown Services.`→`System Power Off.`→`systemd-shutdown[1]: Powering off.` 偏移严格递增（run01 `[60846,60942,61032,62376]` / run02 `[60739,60835,60925,62269]` / run03 `[60463,60559,60649,61993]`），`reboot: Power down` 存在，无 force。
- base.before/after 均 `793f4ca2…`，`DISK_UNCHANGED=yes`，3/3 PASS。

结论：SUMMARY 每条断言都能在 SOH 块找到同值；无“只在 SUMMARY”的断言。命令：`python3 /tmp/qa6_parse.py`、`/tmp/qa6_full.py`。

## 2. 防伪造（含 818 混行） — PASS

- 三日志各：raw SOH(0x01)=168；合法标记（`\x01__AOSnnn__(BEGIN|RC=n|END)\x01`）恰 84 个 ×2 字节=168 → **所有 SOH 都属于合法标记**（自跑日志同样 168/168）。
- 键入/回显行只含字面 `\001`（run-01 有 300 处 `\001` 文本，回显行 raw SOH=0）。
- **818 行混行**（`{ ping … } > /tmp/.aos-p6-_AOS_BASE> { ping …`）只是 tty 回显被下一命令覆盖：紧随其后的 AOS022 SOH 块体是 `ping: sendto: Network is unreachable` + `AOS_PING_RC=1`，与回显彻底分离。
- ping RC 逐字节定位：`AOS_PING_RC=0/1/0` 三值全部位于 SOH 块体内（echo 中只有 `AOS_PING_RC=%s` 字面），非 echo 伪造。命令：正则定位每个 `AOS_PING_RC=` 的字节偏移并判定是否在 SOH body span 内。

## 3. networkd 状态真实性（重点） — PASS

**澄清前提**：team-lead 提到 `run-01.serial.log:749` 的 `OPER_STATE=off` 是断链信号。实测该行属于 AOS016 初始全量 dump 的 `links/3`（`ADMIN_STATE=unmanaged` 的未管理接口，如 sit0），发生在断链**之前**；harness 的 N3 并未在断链窗口读 link2 字段，而是用真实 ping rc=1 + QMP `set_link off` 证明断链。因此不能据 749 行下结论——我另做了独立探针直接验证字段跳变。

独立探针（自写脚本 `qa6_netif_probe3.py`，只读、不改工程师文件；证据 `qa-independent/qa6-netif-probe3.summary` + 3 份 `.serial.log`），硬编码 ifindex=2，跨 QMP off/on 读 `/run/systemd/netif/links/2`：

- BEFORE：`OPER_STATE=routable, IPV4_ADDRESS_STATE=routable, ONLINE_STATE=online`，size=500，mtime=02:43:50，owner `systemd-network:systemd-network`。
- OFF（3 次采样一致）：`OPER_STATE=no-carrier, IPV4_ADDRESS_STATE=off, ONLINE_STATE=offline`，size=454，mtime=02:43:57（时间更新），owner 不变。
- ON：恢复 `routable/routable/online`，size=500，mtime=02:44:09。

补充静态反证：

- 镜像 rootfs `~/aos/strict-network-rootfs/run/` 下**文件数=0**（无打包写死的 netif 文件）；`/run` 由 systemd 挂载 tmpfs。
- AOS016 显示 link 文件 owner `systemd-`（systemd-network），mtime `Dec 15 07:05`，与 AOS014 journal 的 `07:05:55 DHCPv4 … acquired` 吻合（本次启动时刻）。

结论：`/run/systemd/netif/links/2` 是 networkd 进程实时写入的权威状态，断链真变 off/no-carrier、恢复真变 routable，绝非静态伪造。PASS。

## 4. 镜像内 readelf wpa / libnl — PASS

在 VM `~/aos/strict-network-rootfs`（镜像 rootfs，非仅 provenance）直接 readelf：

- `usr/sbin/wpa_supplicant`、=`usr/bin/wpa_cli`：`.comment` = `GCC: (GNU) 15.2.0`；NEEDED = `libnl-genl-3.so.200`、`libnl-3.so.200`、`libc.so.6`。
- `usr/lib/libnl-3.so.200 → libnl-3.so.200.20.0`、`libnl-genl-3.so.200 → …20.0` 均在镜像 `/usr/lib`。
- `.comment` 无 GCC11/Ubuntu/Debian 残留（`(none)`）。
- T2 provenance 钉值：libnl `8beb7590…`、wpa `69355cba…`；m4/bison/flex 来自 P5 严格链 pass3 loader；`source_modified=false`，NLA_S8 仅编译期别名；`host_binaries_in_image= none`。

## 5. DNS helper — PASS

- `build-network-image.py:27-49` 的 `aos-resolvconf` 只用 `/usr/bin/{grep,sed,tr,sort,printf,chmod,mv}`（均为已 pin BusyBox 1.36.1 applet，SHA `892e0c5e…`），从 lease 的 `DNS=` 写 `/etc/resolv.conf`，无 agent 逻辑。
- 镜像内 `find … -name '*resolved*' -o -name 'nss-resolve*'` = 空（无 systemd-resolved/nss-resolve 混入）。
- N2 实测：resolv.conf `nameserver 10.0.2.3` 与 lease `DNS=10.0.2.3` 一致。
- `.path`+`.service` 触发（`build-network-image.py:59,67,71`）；unit `ExecStart=/usr/bin/aos-resolvconf`、wpa unit `ExecStart=/usr/sbin/wpa_supplicant …` 均绝对路径二进制入口，无 `/bin/sh -c` 承载 agent 逻辑。

## 6. 欠账诚实性 — PASS

- `AOS_P6_G_BPF=DEFERRED / UNVERIFIED`：SUMMARY.txt:9、RUNTIME-REPORT.md:12-13、README.md:37 一致出现。
- `AOS_P6_PASSWORD_LOGIN=UNVERIFIED / P7`：SUMMARY.txt:10、RUNTIME-REPORT.md:15-17、README.md:52 一致出现。
- SAE/DPP/企业 EAP/MACsec 关闭披露：README.md:43-48、RUNTIME-REPORT.md:31-35。
- 无一处把 BPF/密码写成 PASS（grep `BPF.*PASS|password.*PASS` 仅命中否定句“不作为 PASS”“BPF 与密码认证除外”）。

## 7. 独立实跑 1 轮 — PASS

新证据目录 `evidence/2026-12-15/qa-independent/`（未覆盖工程师证据）。命令（VM）：
`python3 network-smoke.py --bundle ~/aos-minimal-bundle-v4 --disk ~/aos/strict-network.raw --rootfs ~/aos/strict-network-rootfs --evidence …/qa-independent --runs 1`

- 真实 QEMU TCG 冷启（含 QMP `set_link off/on`），exit 0，`QA_SMOKE_RC=0`，1/1 PASS。
- base sha before=after=`793f4ca2…`（`DISK_UNCHANGED=yes`）。
- 自跑 serial 独立复核 29/29 项 PASS（全部门 + 防伪造 + ping RC 序列 [0,1,0] 均来自 SOH 块）；`run-01.json` 42 条断言 0 失败；SHA256SUMS 完整性 OK。
- 中间我的校验脚本一度报 3 FAIL，均为**脚本自身断言错误**（过了峰值字符串限定、错用 sorted、anti-forgery 过滤把合法标记行算入）；修正后 29/29 PASS，源码无问题。

## 8. 负向测试 — PASS

用真实 `common.sh:verify_image_manifest`（prepare-vm 同一函数）隔离 /tmp：合法 rc=0；缺 manifest / hash mismatch / 镜像篡改 / manifest 未覆盖镜像名 / 路径穿越 全部 rc=1 非零拒绝。
`network-smoke.py` 缺 disk provenance → argparse error（非零）。
fake-off 测试：直接调 `GateRecorder.record`，若 `offline_rc=0`（断链未生效）则 `GateFailure` 抛出 → 验收器拒绝虚假断链（PASS）。

全部测后复核镜像仍 `793f4ca2…`，未留篡改镜像。

## 9. 静态测试 — PASS

`cd build/network-strict && python3 -m unittest tests.test_network_strict -v` → `Ran 19 tests … OK`。含 `test_bpf_is_not_a_pass`、`test_password_login_is_unverified`、`test_qmp_link_cycle`、`test_resolvconf_provider_is_busybox` 等；无测试把未运行项标 PASS（无 AOS_EVIDENCE 式跳过证据测试）。

## 注意（澄清，非缺陷）

team-lead 关于 `run-01.serial.log:749 OPER_STATE=off` 为断链信号的判断不成立：该行是初始 dump 里 links/3（未管理接口）的 off，早于断链。真正的断链证据是 ping rc=1 + QMP，且我以独立探针证明 link2 字段确实在 off 窗口变为 `no-carrier/off/offline`、恢复后 routable。此项不影响任何门结论，P6 五门结论稳固。

## 范围外 / 不计 PASS

真实 UEFI、真机、BPF、密码登录、SAE/DPP/EAP：均 DEFERRED / UNVERIFIED，不计入任何 PASS。

## Routing Decision

**NoOne** —— 五组门 + P5 回归 3/3 与独立 1/1 全部成立，防伪造、networkd 状态真实性、严格链、DNS、诚实性、负向与静态测试均通过；未发现需回 Engineer 的源码 bug 或文档假通过。
