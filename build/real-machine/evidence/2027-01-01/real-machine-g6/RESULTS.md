# 包 G6 真机实证记录（2027-01-01 晚，真机 PASS）

## 部署路径

1. QEMU 门禁 PASS（见 `../qemu-g6/`，最终轮 `STRICT_INF_QEMU_RESULT: OK`）后，pkgG6 tar
   `1f4aee973477083ca572cf16a07aa0968cf8d4f9a27df94d300967013a9a4757`（100,720,640 B / 1296 成员）
   经构建机管道直传真机严格链 `/root`（sha 复核一致）。
2. 真机重启回旧栈（BootCurrent=0004，旧栈实际地址 **192.168.31.113**——本日澄清：.113 即真机旧栈，
   此前「.113 是另一台设备」为误判；SSH 主机键三键与 known_hosts 完全一致）。
   - 身份修正：旧栈 aos 用户 SSH 密码 = 口令前半段（此前记忆「SSH=全串」系反置记录）。
3. tar 重新上传旧栈 `/var/home/aos/aos-incoming/strict-tui/rootfs-g6.tar`（sha 复核一致）。
4. flash 脚本两处修复后写盘成功：
   - `IN=` 硬赋值改 `${IN:-...}`（环境变量曾被覆盖回默认 tar，导致 sha 门卫误报）；
   - **空间腾挪**：删当前 rootfs 内冗余模型 `/boot/aos-strict-rootfs/aos/models/*.gguf`
     （229,184K；sha `39683fe5…` 先核对与 pin 一致；模型单份源在 p8 `/var/home/aos/aos-incoming/strict-tui/SmolLM2-…gguf`，
     flash [3/6] 会重新落盘到新 rootfs 并三重校验）。
   - 空间门卫第二轮 PASS：可用 263,612K + 可回收旧 BACKUP ≥ 需求。
5. `TUI_FLASH_DONE`（FLASH_RC=0）：备份 `.pre-tui-wifi`=pkgH2.5d（无模型版）、BootNext=0002 一次性。

## 真机 G6 全生命周期验证（.102 严格链上线后逐项实测）

| 步骤 | 结果 |
|---|---|
| 双清单自校 | **45/45 + 4/4 全 OK**（busybox sha256sum -c 在 `/` 下执行） |
| 服务 | aos-core active / aos-goald active / aos-desktop@tty1 active（fb 2560×1600 stride=10240） |
| creg list（初始） | `CREG_LIST_SUMMARY enabled=0 disabled=0` |
| install demo.echo v2.0 | `CREG_INSTALL_OK name=demo.echo version=2.0 kind=exec files=4 bytes=365 sha=bd8901ab113d04b0` rc=0 |
| discover | `CAP_DISCOVER total=17 available=16`；manifest 行 `{"name":"demo.echo","kind":"exec","source":"aos-creg","available":1,"detail":"v2.0 loopback echo probe (realmachine g6)"}` |
| grant 租约 | `CAP_GRANT cap=demo.echo rule=rm-g6-rule actor=root refcount=1 idempotent=0` |
| disable（自动释租） | `CREG_DISABLE_OK name=demo.echo released=1`；status leases=0 |
| disable 后 discover | `CAP_DISCOVER total=17 available=15`（16→15，可见不可授权） |
| enable | `CREG_ENABLE_OK name=demo.echo version=2.0`（附 EXEC_HINT：goald policy 需显式追加 exec_prefix 放行） |
| verify 三层 | 首次 `ok=0 manifest-mismatch（先跑 aos-caps discover）`＝fail-closed 提示；discover 后 **`CREG_VERIFY ok=1 layers=3 version=2.0`** |
| remove | `CREG_REMOVE_OK name=demo.echo released=0` |
| 覆盖重装 | `CREG_INSTALL_OK … sha=bd8901ab113d04b0` rc=0 |
| 账本 | `LEDGER_VERIFY_PASS entries=5`；`cap.registry.*` 5 行（schema_version 2，generation 3→5 递增） |
| https 回归 | grant net.fetch/web.read 后 `aos-net fetch --url https://www.qq.com/` 返回 `<!DOCTYPE html>… zh-CN` 正文 |
| 桌面渲染 | SIGUSR1 快照 `/run/aos/desktop-snap.ppm` **12,288,017 B**（2560×1600，与 H2.5d 同规格）；连续两次快照 sha 不同（自转确认）；PNG 目视 NIGHT ATLAS 全要素（轨道环/地图/状态行 ready/F2 KNOWLEDGE） |

## 诚实边界（不得写成 PASS）

- `CAP_WILL_WARN path=cap.grant.* … unavailable`：grants 租约事件不进账本（白名单只有 `cap.registry.*`），
  设计上租约仅存 leases 文件 + 内存 refcount；未做 grants 账本化。
- `aos-creg` 的 exec 能力安装后**不会自动放行 goald 执行路径**（policy 需显式追加 exec_prefix 前缀），
  demo.echo 仅作注册表/manifest/租约面验证，未做 goald 实际执行。
- 真机未验证：能力包卸载后 discover 的 manifest 清理细节、多能力包并发、注册表损坏条目在真机的降级
  （QEMU/单测已覆盖损坏条目 available=0）。
- 本目录 flash 日志摘要为会话捕获重建（旧栈 /tmp 随重启清空，原件不可回读），关键门卫输出
  （空间门卫数字、TUI_FLASH_DONE）已在 RESULTS 中转录。
