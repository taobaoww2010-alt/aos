# 包 G4 真机实证（2027-01-01，严格链 192.168.31.102）

## 部署方式（空间受限的增量替换，非整盘 flash）
- 旧栈 .113 p7 可用 254,748K < flash 需求 461,140K（差 7,324K）→ 改文件级增量替换：
  G4=G6 仅换 4 个 ELF，清单 45 项不变。
- 步骤：旧栈挂 p7 → 从 rootfs-g4.tar 提取 4 件（备份旧件至 /boot/pre-g4-bak/）→ 替换
  （755 root:root）→ sed 重算 AOS_TUI_NETWORK_MANIFEST.txt 4 行 → 双清单自校。
- reboot：BootNext=0002 → 严格链上线。

## 版本自证（真机 /usr/bin 实测 sha）
- aos-distill 6212de2b47fea89b…（G4 服役回流版）
- aos-tui e884ecce3d00d253…（aos-ipc 服役字段）
- aos-comp-headless c939e1451d40e14d…（knowledge 域修正）
- aos-agent-chat 1e28d69bdfa38613…（knowledge 域修正）
- 清单自校：TUI 45/45 OK + STRICT 4/4 OK（busybox sha256sum -c）

## G4 全生命周期（真机实测时序）
1. 训练：rm-g4 exec 失败（exit 3）→ 草稿 draft → 修复（exit 0）3 次 run-once
   → success=3 failure=1 streak=3 gate=hold:attribution → :approve 转发
   → DISTILL_APPROVE … status=active，frontmatter status: active
2. 服役 #1：aos-tools willpatch /run/aos/aos-core.sock rmsg4s1 agent theme.package
   Nord skill:aos-fix-goal-exec-rm-g4 → WillApplied|1|13 → 账本 reason=skill: 行=1
   → distill 归因 svc=1/0 tasks=1 gen=0
3. 服役 #2（间隔 65s 跨任务）：WillApplied|1|14 → frontmatter
   service_success:2 service_failure:0 tasks:2 generalized:1
4. 降级：willpatch（gen15）+ willrollback→gen15（WillApplied|1|16）→ 最近一次服役失败
   → status=hold:service + service_degraded 审计=1
5. 自愈：再 willpatch（gen17）→ status=active + service_recovered 审计=1
6. 账本：LEDGER_VERIFY_PASS entries=19
7. 回归：https www.qq.com → NET_FETCH ok=1 status=200 bytes=145239 ms=132（grant
   net.fetch 租约后）；桌面 SIGUSR1 两帧 12,288,017 B、sha 不同（自转），NIGHT ATLAS
   全要素正常（见 g4-snap-2560x1600.png）

## 事实与边界
- willget 的 WillSnapshot 输出不含 generation= 字段，真机取 gen 改从 will.jsonl 尾行解析；
  首次 willrollback 空参数被 core 拒绝（refused ok=0）——属调用端取参错误，非系统缺陷。
- grant-auto 在真机对 rm-g4 无产出（规则非 exec 类型授权路径），改手动 grant --cap net.fetch。
- 增量替换后 p7 无 .pre-g4 整盘备份；回滚路径=旧栈 flash 脚本重写 G6 tar（rootfs-g6.tar
  仍在旧栈 /var/home/aos/aos-incoming/strict-tui/），或 /boot/pre-g4-bak/ 内 4 件旧 ELF 逆向替换。
- QEMU 门禁：STRICT_INF_QEMU_RESULT: OK（见 ../qemu-g4/）。
