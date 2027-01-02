# 包 G5 加固 T02 真机事实（2027-01-02，严格链 192.168.31.102）

## 目标与结论

「上线前全检」三专家只读结论落地后的**第二个提交包**：把 T01 已提交的
`aos-plan` 安全加固 ELF（R1/R2/R3+R8）与 `aos-agent-runtime.service`
双进程缺陷修复真正部署到严格链，并完成打包链、QEMU 门禁、真机全链实证。

**结论：PASS**。

| 环节 | 实证 |
|---|---|
| 打包链 | 构建机 rootfs 2 文件级增量替换、46 项清单重算、46/46 + 4/4 自校 OK；重打 tar 100,853,760 B / 1297 成员不变，sha `5b90e426…9829` → `479323db…dd6a`；verify/flash pins 同步 |
| 部署 | 真机文件级增量替换 2 件 + 清单重算 + 46/46 + 4/4 自校 OK；`systemctl daemon-reload` + `restart` |
| unit 修复 | kill chat 5527 → T+1 `active=activating MAINPID=0`（sh 主动 exit 1）→ T+5 新整对 6059/6061/6062；journal `status=1/FAILURE → Scheduled restart job` |
| R1 | `PLAN_ERR step target: forbidden key --apply-cmd (kind=recipe-apply)`，无 plan 文件、`/tmp/rmh-pwn` 不存在 |
| R2 | `reserved-prefix theme.` → `PLAN_DENY`、`status=failed`，未新增 `theme.package` 账本行 |
| R3 | 真 TSV 租约 `cap\tnet.fetch\trule\tr1…` 放行，`PLAN_WILL path=net.fetch.rmhskill gen=94`、`"reason":"skill:rmhskill"` 1 行、`rmhsvc status=done` |
| G5 全链不回归 | 正例 `rmhok done`（notify + goal-rule）、负例 `rmhbad` retry→failed→rolled-back（notify 不可回滚）、`rmhcan cancelled` |
| E2E 不回归 | `p280d022f status=done`，`AgentReply` 含 `PLAN_RUN`、`CopilotState idle`；count 10→11、entries 110→114、notify 12→14、plan 行 38→42 |
| 桌面 | 2560×1600 自转快照目视 NIGHT ATLAS 全要素，HISTORY 含新计划回执与 `NOTIFY: 加固巡检开始/完成` |

## 被测基线必须分版（qa-lead / security-officer 基线告警）

| 项 | 部署前（G5 上线版） | 部署后（加固版） |
|---|---|---|
| `/usr/bin/aos-plan` | `2c6ffc41…4977`，40,528 B | `918f3b19…2ee0`，40,632 B |
| `aos-agent-runtime.service` | `1d35c05f…c37`（`wait $CPID $APID`） | `8c966a60…342`（`while kill -0 …; exit 1`） |
| 严格链 `.comment` / NEEDED | GCC 15.2.0 / 仅 `libc.so.6`（两版一致） | 同左 |

安全审计 R1–R9 报告基于 HEAD `a8150d5` 的 936 行 `aos-plan.c`；T01 加固提交
`fbb6b6c` 后源码为 1015 行，行号（989/990 env、413 lease、536 reserved、680/755
step_target_check）以新基线为准。本包不再改产品 C 源码，只改打包链与门禁用例。

## unit 双进程缺陷与修复（本包核心）

- 旧 `ExecStart=/bin/sh -c '… & CPID=$!; … & APID=$!; wait $CPID $APID'`：
  `wait` 带多个 pid 时等**全部**并返回最后一个 pid 的 rc；`Type=simple` 只跟踪
  MainPID=sh，单个子进程死亡后 sh 仍活、unit 仍 `active`，`Restart=always` 不触发。
- 新 `ExecStart` 改为 sh 主动监控：
  `while kill -0 $CPID 2>/dev/null && kill -0 $APID 2>/dev/null; do sleep 1; done; exit 1`
  任一子进程退出即 `exit 1`，`RestartSec=2` 后整对重启（KillMode 默认清残留）。
- 真机动态实证是决定性证据：旧语义下 kill chat 只会留下 headless 孤儿且 unit 恒 active；
  本轮实测 `T+1 activating / MAINPID=0` → `T+5 active / 6059`，且 headless 与 chat
  **都换了 pid**（6061/6062），journal 明确 `Main process exited, status=1/FAILURE`
  → `Scheduled restart job, restart counter is at 1` → `Started`。

## 加固引入的用例口径修正（诚实边界，必须记录）

R2 前缀白名单 `theme. cap. goal. plan. notify. recipe. state. will. mind.` 与
`aos_core.c` 账本 path 白名单（仅 `goal.rule. / goal.event. / cap.grant. /
cap.release. / notify.delivery. / net.fetch. / web.read. / cap.registry. / plan.`）
取交集后，**`skill-direct` 步合法 `will_path` 收窄为 `net.fetch.*` / `web.read.*`**，
且 `skill_direct_preflight()` 对含 `net.fetch`/`web.read` 的 will_path 要求
`<state>/goal/caps/leases.jsonl` 的 8 字段 TSV 真租约。

- G5 上线时 QEMU 门禁 (c) 用例用的 `will_path: plan.g5svc.probe` 现被 R2 拒；
  真机 T05 的 `rmg5skill` 曾写 `plan.*`，加固后同类输入会 fail-closed。
- 门禁用例已改为 `net.fetch.g5svc` + 现场造租约（用完即删，输出
  `QEMU_G5H_LEASE_CLEAN=1` 防止污染后续段）；真机用 `net.fetch.rmhskill` +
  已有 `cap net.fetch … granted` 租约表实证放行。
- 这不是功能倒退到「不可用」：G4 服役归因契约 `reason="skill:<真实技能名>"`
  仍实证有效（`R3_SVC_ROW=1`），只是技能直达可写的账本命名空间按安全语义收窄。
  是否要放宽 reserved 列表以重新允许 `plan.*` 给 skill-direct，需单独评审，本包不改。

## 门禁 flaky 加固（非产品代码）

- `QEMU_NOTIFY_LINE` 原固定 `sleep 8` 偶发未等到 goald 守护落 notify 行即拉
  `:notify` 视图 → 空行；改为最多 20 次 1s 轮询 `grep goal-uptime-gt-0
  /var/lib/aos/goal/notify.jsonl`，输出 `QEMU_NOTIFY_WAIT=<n>`。R2 重跑实测
  `QEMU_NOTIFY_WAIT=4`、`QEMU_NOTIFY_LINE=[NOTIFY] id=goal-uptime-gt-0 …`。
- guest 内无 `sha256sum`，基线自证统一用 `/usr/bin/busybox sha256sum`。
- QEMU 门禁 R1/R2 两次失败均为**断言/用例口径迭代**（第一次：TUI notify flaky +
  sha256sum 不可用 + `plan.g5svc.probe` 被 R2 拒；第二次：`svc.g5svc.probe`
  不在 core 白名单 → `ledger-unavailable`），非产品件回归。

## 复现口径

```
# 构建机（文件级增量，勿跑完整 inject —— 会触发 PSK/regdb/wpa 重建）
cp /tmp/aos-plan-out/aos-plan /tmp/aos-realmachine-l3-rootfs/usr/bin/aos-plan
cp /tmp/new-agent-runtime.service /tmp/aos-realmachine-l3-rootfs/usr/lib/systemd/system/aos-agent-runtime.service
( cd /tmp/aos-realmachine-l3-rootfs && sha256sum $(cat AOS_TUI_NETWORK_PATHS.txt) ) > AOS_TUI_NETWORK_MANIFEST.txt
( cd /tmp/aos-realmachine-l3-rootfs && tar --format=ustar -cf /tmp/aos-rootfs-tui-infer-pkgG5.tar . )
cd /home/ubuntu/aos-p8/build/real-machine && AOS_ROOTFS=/tmp/aos-realmachine-l3-rootfs bash verify-strict-inference-qemu.sh
# 真机（root@192.168.31.102，公钥 ~/.ssh/id_ed25519；sha256sum 用 /usr/bin/busybox）
cat /tmp/g5h-aos-plan | ssh root@.102 'cat > /usr/bin/aos-plan'
cat /tmp/g5h-agent-runtime.service | ssh root@.102 'cat > /usr/lib/systemd/system/aos-agent-runtime.service'
( cd / && /usr/bin/busybox sha256sum $(cat /AOS_TUI_NETWORK_PATHS.txt) ) > /AOS_TUI_NETWORK_MANIFEST.txt
systemctl daemon-reload && systemctl restart aos-agent-runtime.service
/tmp/aos-ipc-probe /run/aos/aos/ipc.sock "{\"type\":\"AgentPrompt\",\"text\":\"先提醒我 加固巡检开始，然后提醒我 加固巡检完成\"}" 6
kill -USR1 <aos-desktop pid>   # /run/aos/desktop-snap.ppm → PNG
```

## 事实与边界

- 本包**没有改任何产品 C/Rust 源码**；改的是 `inject-tui-network.sh`（unit 注释+修复，
  提交 `c658644`）、`verify-strict-inference-qemu.sh`、`flash-tui-rootfs-to-realmachine.sh`、
  `test-aos-plan.sh`（两处注释口径勘误）与打包产物 pins。
- `aos-ipc-probe` 仍在 `/tmp`，不进 46 项清单；`EXPECTED_PATHS=46`、
  严格链清单 4 项、成员 1297 均不变；旧件备份在真机 `/tmp/g5h-backup/`。
- 两条 socket 契约不混用：`/run/aos/aos/ipc.sock` = Rust `aos-ipc` NDJSON
  （`AgentPrompt` 注入），`/run/aos/aos-core.sock` = C `aos-core` `|` 分隔账本协议
  （`aos-tools` 只连后者）。
- 安全审计 **R4（伪 core 应答）/R5（plan 文件无锁与完整性）/R6（重复记账/副作用）/
  R7（env 信任面）/R9（解析层细节）与 T01 残留差异**（R1 执行前复查仍是黑名单、
  R2 reserved 未含 `net./web./skillsvc.`、R3 仅对含 `net.fetch/web.read` 的
  will_path 触发租约）**本包未修**，维持原结论。
- QEMU 内 SSE 引擎不可用根因（`verify-tui-network-qemu.sh` 未拷 `/aos/models`）与
  `Pitfall` 路由优先于 `extract_plan` 仍为既有边界，本包未改。
- 桌面 `PLAN` 行仍只在知识视图 `:caps` 可见；严格链无 `/dev/uinput`，本包快照为
  默认 `view=result`，不写成真机已实证交互键。
