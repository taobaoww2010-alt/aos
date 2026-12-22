# 内核 printk 刷屏修复（真机拍屏第三轮反馈）— 2026-12-22

## 结论

用户拍屏确认**显示修复版 TUI 在真机成功**：ASCII banner 完整、无中文方块、`Model: aos-local/Bonsai-2-27B [ready]`、`aos>` 提示符可见。但 banner 之后仍刷出两行内核 printk：

```
[ 12.369427] i915 0000:00:02.0: drm_WARN_ON ... (235) used greatest stack depth: 12152 bytes left
[ 12.369???] pci 0000:00:1f.3: deferred probe pending: snd_hda_intel: couldn't bind off audio component
```

已查证一手内核文档并修复：TUI unit 启动前把 `console_loglevel` 降到 3（KERN_ERR），**只压 console 输出，不影响 dmesg 环形缓冲区**（事后诊断仍可读）。构建机 QEMU 冷启全绿。**真机尚未写盘**（用户拍屏时仍在严格链运行、SSH 不通，符合 strict rootfs 无 sshd 的边界），待用户回旧栈后一步写入。

## 查证与踩坑（重要）

- 第一版写 `/proc/sys/kernel/console_loglevel` → **不存在**。QEMU 日志：`/bin/sh: can't create /proc/sys/kernel/console_loglevel: nonexistent directory`，ExecStartPre 失败 → `aos-tui@.service` 反复重启，`PYDRIVER_FAIL: prompt not seen`。
- 查证 kernel.org `printk-basics` 与 sysctl/kernel 文档：**没有独立的 `console_loglevel` 文件**；它是 `/proc/sys/kernel/printk` 四个值里的第一个（`console_loglevel default_message_loglevel minimum_console_loglevel default_console_loglevel`）；官方示例 `echo 8 > /proc/sys/kernel/printk` 即只写第一个值。
- 修正为 `ExecStartPre=/bin/sh -c 'echo 3 > /proc/sys/kernel/printk || true'`：`|| true` 兜底，避免 sysctl 不可写时拖垮 TUI。重跑 QEMU 全绿。

## 构建机全绿事实

| 项 | 结果 |
|---|---|
| 注入 | `inject-tui-network.sh` 重跑，16/16 清单 SHA 自校通过 |
| TUI unit | `ExecStartPre=/bin/sh -c 'echo 3 > /proc/sys/kernel/printk \|\| true'` |
| QEMU 冷启 | NVMe p7 子目录 + sd-boot + fbcon 内核 + initrd-v2；`kernel=True banner=True prompt=True` |
| 断言 | ASCII banner/提示符可见、agent 日志无刷屏、L3 分流就位、console_loglevel 配置就位、串口无 sysctl 报错 |
| 新 tar | `310cceef86df4069e781783e770d90f665d75aa2d1b5dd570d6a918fd5a8e3a8` |
| 写盘脚本 | `57dee850…`，`TAR_SHA` 与构建机 tar 一致（`TAR_SHA_MATCH_OK`），备份目录 `.pre-tui-loglevel` |

原始输出：`QEMU-VERIFY.raw`（36 行）、`BUILDER-STATE.raw`、`FLASH-SCRIPT-CHECK.raw`。

## 待现场动作

1. 用户重启真机回旧栈（`BootNext=0002` 一次性自动回落 0004），SSH 恢复。
2. 把构建机 `/tmp/aos-rootfs-tui.tar`（SHA `310ccee…`）传到真机 staging，替换旧 tar；同步最新写盘脚本 `57dee850…`。
3. 执行 `AOS_REALMACHINE_FLASH_CONFIRM=YES bash flash-tui-rootfs-to-realmachine.sh`：备份旧版到 `.pre-tui-loglevel`（保留 `.pre-tui` / `.pre-tui-display`）、原子切换、BootNext=0002、不自动重启。
4. 用户再次重启拍屏：确认 banner + `aos>` 提示符、无内核日志行、无方块、无 panic；同时观察 Wi-Fi 关联/DHCP（仍待现场确认，不得写成 PASS）。

## 边界

- 本轮只做到构建机 + QEMU，**真机未写盘**。
- `console_loglevel=3` 压掉 KERN_WARNING(4) 及更低优先级（数值更大）消息；KERN_ERR(0–3) 仍会显示，属有意保留（真 panic/严重错误不能被吞掉）。
- `dmesg` 环形缓冲区不受影响，i915/snd_hda 警告仍可通过 `dmesg` 事后读取，诊断能力不丢失。
- 这是显示层压制，不是修 i915/snd_hda 驱动根因；内核来自 fbcon 部署基线，驱动问题不在严格链自编译范围内。
