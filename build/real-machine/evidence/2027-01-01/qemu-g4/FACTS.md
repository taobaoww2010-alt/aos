# 包 G4 QEMU 门禁事实（2027-01-01，builder 实测）

## 门禁
- 命令：`AOS_ROOTFS=/tmp/aos-realmachine-l3-rootfs bash verify-strict-inference-qemu.sh`
- 结果：`STRICT_INF_QEMU_RESULT: OK`（run11，EXIT=0；此前 R1-R10 为参数/断言口径迭代，
  G4 数据链自 run8 起即全 PASS，run9/10 仅为 host 断言格式修正）
- tar pin：100,720,640 B / 1296 成员 / sha256 ecc6cfab26565f1682cfe64eb5ddf0597d07ab67b365a1981928b0e5d4080e7f
  （清单 45 项不变；wpa conf 与 pkgG6 真值 sha 一致 4afed923…）

## G4 段实测（serial 摘录见 qemu-pkgG4-G4-excerpt.txt）
- 训练：qemu-g4 exec 失败 → 草稿 → 修复成功 → `:approve` → active
  （QEMU_G4_APPROVE=DISTILL_APPROVE … status=active）
- 服役 #1：aos-tools willpatch reason=skill:aos-fix-goal-exec-qemu-g4 → 账本行 SVC_ROW=1
  → distill 归因 svc=1/0 tasks=1
- 服役 #2（间隔 >60s）：svc=2/0 tasks=2 generalized=1；frontmatter=2/0/2/1
- 训练统计无污染：success=2 failure=1（goald rate 窗口下 4 次 run-once fired 2 次）
- 降级：willpatch+willrollback → 最近一次服役失败 → status=hold:service + service_degraded 审计=1
- 自愈：再服役成功 → status=active + service_recovered 审计=1
- 账本：LEDGER_VERIFY_PASS entries=34（含 cap.registry 5 行回归）

## 换版件（G4）
- aos-distill 6212de2b47fea89b（服役归因/frontmatter/降级自愈）
- aos-tui e884ecce3d00d253（aos-ipc 服役字段，static-pie）
- aos-comp-headless c939e1451d40e14d + aos-agent-chat 1e28d69bdfa38613（knowledge 域修正，static-pie）
- aos-caps 恢复 G6 pin 版 e29a3f3e…（构建机 /tmp 曾被旧版覆盖，已从 pkgG6 tar 校验恢复）

## 已知缺陷（包 G4 范围外，记录待修）
- aos-agent-runtime unit 的 ExecStart 用 `sh -c '…& wait'` 托双进程：子进程退出后 unit 仍报
  active（systemd 无法感知）；QEMU 内 aos-agent-chat 的 SSE 引擎在包 B 段前即不可用（SSE 重连
  退避不止）。R5-R7 曾因此 TUI 直达无响应。G4 事件端改用 aos-tools willpatch 同契约直发；
  agent-chat 直达消费端由 Rust 单测覆盖（aos-ipc+chat+agentd 157 PASS）。
