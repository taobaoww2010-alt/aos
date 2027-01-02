# 包 G5 加固 T02 QEMU 门禁事实（2027-01-02，builder 实测）

## 门禁

- 命令：`cd /home/ubuntu/aos-p8/build/real-machine && AOS_ROOTFS=/tmp/aos-realmachine-l3-rootfs bash verify-strict-inference-qemu.sh`
- 结果：**R3 PASS**，`QEMU_G5H_EXIT=0` / `STRICT_INF_QEMU_RESULT: OK`，
  RESULTS 780 行（见 `qemu-pkgG5H-RESULTS.txt`），G5/G5H 摘录 25 行
  （见 `qemu-pkgG5H-G5H-excerpt.txt`）。
- 迭代记录（均为断言/用例口径，非产品件回归）：
  - **R1 EXIT=1** 挂既有 `QEMU 内 TUI 未展示 [NOTIFY] 通知`（`sleep 8` 时序 flaky）；
    同时发现 guest 内 `sha256sum` 不可用导致 `QEMU_G5H_PLAN_SHA=/UNIT_SHA=` 空，
    以及 R2 加固把 G5 段 (c) 的 `will_path: plan.g5svc.probe` 拒成
    `bad-will-path reserved-prefix plan.`（`QEMU_G5_SVC_ROW=0`）。
  - **R2 EXIT=1** 挂 `QEMU 内 skill-direct 步未执行`：把 will_path 改
    `svc.g5svc.probe` 后不在 `aos_core.c` 九种 path 白名单内 →
    `PLAN_DENY kind=skill-direct path=svc.g5svc.probe reason=ledger-unavailable`。
    此轮 `QEMU_NOTIFY_WAIT=4`、G5H 9 项已全部符合预期。
  - **R3 EXIT=0**：will_path 收敛为 `net.fetch.g5svc` + 现场 8 字段 TSV 租约
    （用完即删），10 项 G5H 断言全过。

## tar / 清单 pins（加固版）

| 项 | pkgG5 上线版 | pkgG5 加固 T02 |
|---|---|---|
| tar sha256 | `5b90e426…9829` | `479323db0ce1cfa84d99dd2f309b50d670c46189dd7d2be9c75b8f07aacadd6a` |
| 字节 / 成员 | 100,853,760 / 1297 | 100,853,760 / 1297（不变） |
| `usr/bin/aos-plan` | `2c6ffc41…4977`（40,528 B） | `918f3b19…2ee0`（40,632 B） |
| `usr/lib/systemd/system/aos-agent-runtime.service` | `1d35c05f…c37`（`wait $CPID $APID`） | `8c966a60…342`（`while kill -0 …; exit 1`） |

- 门禁实证：`H2_TAR_BYTES=100853760`、`H2_TAR_MEMBERS=1297`、
  `H2_TAR_SHA=479323db…dd6a`、`QEMU_H2_PKG_TAR_OK=1`、`QEMU_H2_MANIFEST_46=1`；
  双清单 46/46 + 4/4 自校 OK；`H2_CORE_SHA_PIN=72fe2dc3…5f04` 等旧 pins 不变。
- 打包方式：文件级替换 2 件 → `(cd ROOTFS && sha256sum $(cat AOS_TUI_NETWORK_PATHS.txt))`
  重算清单 → `(cd ROOTFS && tar --format=ustar -cf … .)` 重打；未跑完整
  `inject-tui-network.sh`（会触发 PSK/regdb/wpa 重建等已知坑）。

## G5H 新增断言（10 项，全部实测符合）

| 断言 | 实测 |
|---|---|
| 被测 ELF 基线自证 | `QEMU_G5H_PLAN_SHA=918f3b19…2ee0` |
| 被测 unit 基线自证 | `QEMU_G5H_UNIT_SHA=8c966a60…342` |
| ExecStart 主动监控 | `QEMU_G5H_UNIT_MONITOR=1` |
| ExecStart 无旧 wait | `QEMU_G5H_UNIT_WAIT=0`（仅注释里保留 `wait $CPID $APID` 说明，用 `^ExecStart=` 精确匹配） |
| R1 cmd_new 拒危险键 | `QEMU_G5H_R1=forbidden key --apply-cmd` |
| R1 被拒后不落 plan 文件 | `QEMU_G5H_R1_PLAN=0` |
| R2 保留命名空间拒 | `QEMU_G5H_R2=reserved-prefix theme.` |
| R2 按 onfail=abort 落 failed | `QEMU_G5H_R2_STATUS=status=failed` |
| R1 注入命令未执行 | `QEMU_G5H_PWN=0` |
| 临时租约未污染后续段 | `QEMU_G5H_LEASE_CLEAN=1` |

## G5 段实测（R3）

- 正例 `g5ok`：2 步 notify + goal-rule → `PLAN_RUN id=g5ok status=done`，
  `QEMU_G5_NOTIFY=1`、`QEMU_G5_RULE=1`。
- 负例 `g5bad`：retry 耗尽 `detail=verify-failed` → `status=failed` →
  `PLAN_ROLLBACK id=g5bad status=rolled-back rolled=0 skipped=1`，含
  `notify not reversible` 诚实边界。
- G4 复用 `g5svc`：`PLAN_WILL path=net.fetch.g5svc gen=46`，
  `PLAN_RUN id=g5svc status=done`、`QEMU_G5_SVC_ROW=1`（`reason=skill:g5skill`）。
- 账本：`QEMU_G5_LEDGER_ROWS=13`、`PLAN_LIST count=3`、
  `QEMU_G5_VERIFY=LEDGER_VERIFY_PASS entries=50`。
- 桌面 G / H / H1.5 / H2 / G6 等既有段断言全过（PYDRIVER 全 True）。

## 口径修正与边界

1. **R2 保留命名空间 ∩ core path 白名单** ⇒ `skill-direct` 合法 `will_path` 收窄为
   `net.fetch.*` / `web.read.*`（需 `<goal>/caps/leases.jsonl` 8 字段 TSV 租约）。
   门禁用例从 `plan.g5svc.probe` 改为 `net.fetch.g5svc` + 现场租约，跑完即删并输出
   `QEMU_G5H_LEASE_CLEAN=1`，避免影响后续 `E_GOAL=/var/lib/aos/goal` 等段。
   真机侧对应实证见 `../real-machine-g5-hardening/`（`net.fetch.rmhskill`）。
2. **门禁 flaky 加固**：`QEMU_NOTIFY_LINE` 前固定 `sleep 8` 改为最多 20 次 1s
   轮询 notify.jsonl，输出 `QEMU_NOTIFY_WAIT=<n>`；R3 实测 `6`。
3. guest 内无 `sha256sum`，基线自证统一 `/usr/bin/busybox sha256sum`。
4. QEMU 内 SSE 引擎不可用（根因：`verify-tui-network-qemu.sh` 未拷 `/aos/models`）
   与自然语言多步解析真机 E2E 由 `../real-machine-g5-e2e/` 实证，本门禁直接驱动 CLI，
   不重复记为 QEMU 已实证。
5. unit 双进程修复的**动态**实证（kill 单子进程 → RestartSec 内整对重启）在真机完成，
   QEMU 侧只做 ExecStart 静态基线自证，避免干扰 driver 截图/发键时序。
