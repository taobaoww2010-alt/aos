# 包 G5 真机实证（2027-01-02，严格链 192.168.31.102）

## 上线与部署方式
- 旧栈 `.113`（`aos` 用户 + 前半段口令）确认 `BootCurrent: 0004`、`Boot0002* AOS Strict 6.18.67` 仍在 →
  `efibootmgr --bootnext 0002` + `reboot -f`（ssh 随重启断连 exit 255 属正常）→ 严格链 `.102` 上线；
  严格链用 `~/.ssh/id_ed25519` 公钥认证（先 `ssh-keygen -R 192.168.31.102`），口令认证不适用。
- 沿用 G4 的**文件级增量替换**（非整盘 flash；p7 根 `/` rw 可用 ~226MB）：
  从 pkgG5 tar 取 4 件 ELF 打成 11,141,120 B ustar 小包（sha `eac1ac4c…1a2`），经
  `cat tar | ssh root@.102 'cat > /root/g5-rm-payload.tar'` 上传 → 旧 3 件备份 `/root/pre-g5-bak/` →
  替换 4 件（755 root:root）→ `AOS_TUI_NETWORK_PATHS.txt` sed 插 `usr/bin/aos-plan`（aos-creg 之后）→
  `busybox sha256sum $(cat PATHS)` 全量重算 MANIFEST → **双清单 46/46 + 4/4 全 OK**。
- `systemctl restart aos-core / aos-agent-runtime / aos-desktop@tty1` 加载新件（MainPID exe 分别
  `/usr/bin/aos-core`、`/usr/bin/busybox`（unit 用 sh 托双进程，既有缺陷）、`/usr/bin/aos-desktop`）。

## 版本自证（真机 /usr/bin 实测 sha）
- `aos-plan` 40,528 B `2c6ffc41f0b0a2f6858e4aac480f2fbd5d4a9e6a46d32a238aee9405aae94977`（新增）
- `aos-core` `72fe2dc311089beb7b6f23a7fca8c4326a007d1d7711bf68207903e3af1c5f04`（plan.* 白名单）
- `aos-agent-chat` 5,052,424 B `3af4c57e…d400`（extract_plan，static-pie）
- `aos-desktop` 5,999,424 B `928e3f1c…3b6d`（plan 视图行，动态白名单）
- 与 pkgG5 tar / QEMU 门禁 pins 逐件一致；`aos-comp-headless` 等保持 G4 基线。

## G5 全生命周期（真机实测时序，原始行见 RESULTS.md）
1. 初始：`LEDGER_VERIFY_PASS entries=21`、`PLAN_LIST count=0`。
2. **正例 2 步** `rmg5ok`：notify（verify=file-exists:/var/lib/aos/will.jsonl）+ goal-rule
   （verify=goal-present:rmg5rule）→ `PLAN_RUN id=rmg5ok status=done`；`G5RM_NOTIFY=1`、
   `G5RM_RULE=1`（aos-goald 真落规则）。
3. **负例 3 步** `rmg5bad`：notify ok → verify 失败（retry 耗尽 `detail=verify-failed`）→ 余步 skipped
   → `status=failed` → `rollback`：`PLAN_ROLLBACK_STEP n=1 action=none (notify not reversible)`、
   `PLAN_ROLLBACK id=rmg5bad status=rolled-back rolled=0 skipped=1`。
4. **cancel**：`rmg5can` armed → `PLAN_CANCEL id=rmg5can status=cancelled` + `plan.rmg5can.cancel` 账本行。
5. **G4 复用（skill-direct）**：现场造 `skills-drafts/rmg5skill/SKILL.md`（status=active、
   will_path=plan.rmg5svc.probe）→ `rmg5svc` 计划 skill-direct 步 → 账本
   `"reason":"skill:rmg5skill"` 行=1（同 DirectSkill 归因契约）。
6. **账本**：`plan.*` 前缀 16 行、`PLAN_LIST count=4`、`LEDGER_VERIFY_PASS entries=38`；
   G4 技能仍 `status=active svc=4/1 tasks=2`（无回归）。
7. **回归**：https www.qq.com 先 `NET_DENY reason=no-lease cap=net.fetch rule=web actor=agent`（旧租约
   rule=rm-g6-net actor=root 不匹配）→ `CAP_GRANT cap=net.fetch rule=web actor=agent refcount=2` 后
   `NET_FETCH ok=1 status=200 bytes=136829 truncated=0 ms=379 enc=gzip scheme=https`，
   `LEDGER_VERIFY_PASS entries=42`。
8. **桌面**：SIGUSR1 两帧 `/run/aos/desktop-snap.ppm` 各 12,288,017 B，sha 不同（自转）；
   PNG 2560×1600 目视 NIGHT ATLAS 全要素（海岸线/粒子环/模型 READY/时钟/字幕带），
   字幕带显示 `NOTIFY: svc done` —— G5 计划 notify 步写入 notify.jsonl 并被桌面消费展示。

## 事实与边界
- 真机自然语言多步解析（agent-chat extract_plan → IPC → Route::PlanRun）端到端未单独实测：
  QEMU 内 agent-chat SSE 引擎在包 B 前即不可用（既有缺陷，G4 已记录），agent-runtime unit 的
  `sh -c '…& wait'` 双进程缺陷亦在；本轮真机与 QEMU 均直接驱动 aos-plan CLI + 同契约账本，
  解析/执行器接线由 Rust 单测（294 PASS）覆盖。
- 桌面 `plan` 视图行在知识视图（`:caps`）才可见；严格链无 `/dev/uinput`，真机未驱动交互键，
  该行由 aos-desktop 单测覆盖；默认 Result 视图快照不含 PLAN 行。
- 回滚路径：`/root/pre-g5-bak/` 内 3 件旧 ELF 逆向替换（+ 移除 aos-plan、清单回 45 项）即可回 G4 基线。
- QEMU 门禁：`STRICT_INF_QEMU_RESULT: OK`（见 ../qemu-g5/）。
