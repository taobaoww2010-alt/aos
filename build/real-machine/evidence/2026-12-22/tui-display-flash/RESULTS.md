# 显示修复版 TUI rootfs 真机写盘 — 2026-12-22

## 结论

上一轮真机拍屏确认 TUI 已启动，但中文/边框字符变方块、日志刷屏。本轮把 QEMU 全绿验证通过的显示修复版写回真机，**写盘与独立读回均通过**。真机当前 `/boot/aos-strict-rootfs/` 内为修复版 `aos-tui`（SHA `1abaa60a…`），`BootNext=0002` 一次性。**屏幕效果与 Wi-Fi 数据面仍待用户重启后拍屏/现场确认，不得写成 PASS。**

## 写盘事实（非脚本自报，独立读回）

| 项 | 结果 |
|---|---|
| tar SHA | `4e204e1b…`（构建机与真机 staging 一致），清单 16/16 自校通过 |
| 写盘脚本 | `44d0b1a4…`（本地与真机一致），门卫 `AOS_REALMACHINE_FLASH_CONFIRM=YES` |
| 前置 | `BootCurrent=0004` 旧栈、`/boot/aos-strict-rootfs/sbin/init` 存在 |
| rootfs 切换 | 原子切换完成；旧版备份 `/boot/aos-strict-rootfs.pre-tui-display`，原始 `.pre-tui` 保留不动 |
| aos-tui | `1abaa60a05618532deed51e02e347ba7ccd8a8a43cf115f625624f1a0f1dc527`（旧 `191a3e84…`） |
| ASCII banner | 二进制内可检索到 `AOS  ::  Boot-to-Agent` / `Knowledge belongs to the OS` |
| 日志分流 | `aos-agent-runtime.service` 输出改到 `/var/log/aos/{comp,chat}.log`、`RUST_LOG=warn`；L3 guest override 只写 `/run/aos-l3/result.txt` |
| TTY 绑定 | `TTYPath=/dev/%I`（真机 tty1，修复 `/dev/ttyttyS0` 旧错） |
| 固件/regdb | SO 89 `fb3025e8…`、regdb `7e236cae…`，与构建机一致 |
| ESP 未动 | 内核 `22a7f35e…`、initrd-v3 `5223bef1…`、BLS 未改 |
| 引导 | `BootNext=0002`；`BootOrder=0004,0001,0003,2001,2002,2003,0000`；Windows 0003 / GRUB 0004 / 分区表未动 |
| 重启 | **未自动重启**，留给用户在方便时机执行 |

原始输出：`REALMACHINE-READBACK.raw`（106 行，含完整 flash log + 独立 readback）。

## 边界（不得写成 PASS）

- **屏幕效果未验**：写盘只证明件正确落盘；ASCII banner 是否真的无方块、是否无日志刷屏，需用户重启后拍屏确认。
- **真机 Wi-Fi 数据面未验**：SO/TY 89 固件与 regdb 已就位，但关联/DHCP 需严格链运行时 `wpa_cli status` / `networkctl` 现场确认。
- **键盘输入未在真机端到端打过**：键盘→AgentPrompt→AgentReply 由本地 IPC 快验覆盖，QEMU 只断言 banner/提示符可见。
- **模型后端仍是离线 mock**：`AOS_OPENCODE_URL=http://127.0.0.1:1`，回执是离线身份回执，非真实推理。
- **D4 固件例外仍在**：Intel 闭源 ucode/pnvm 作为硬件初始化数据有限例外纳入，`AOS_D4_FIRMWARE_EXCEPTION.txt` 在 rootfs 内诚实标注。

## 回退

用户重启回旧栈（BootNext 一次性自动回落 0004）后：

```sh
sudo rm -rf /boot/aos-strict-rootfs
sudo mv /boot/aos-strict-rootfs.pre-tui-display /boot/aos-strict-rootfs
sudo efibootmgr -n 0004
```

更早的 L3 验证版仍在 `/boot/aos-strict-rootfs.pre-tui`。

## 下一步

1. 用户重启真机（一次即可进入严格链）。
2. 拍屏确认：ASCII banner、`aos>` 提示符、无中文方块、无日志刷屏、无 panic。
3. 若 SSH 不通是预期（strict rootfs 无 sshd），回旧栈后再读日志/落证；Wi-Fi 数据面需在严格链运行时取状态。
4. 把现场结论并入 `build/real-machine/evidence/2026-12-21/tui-network-qemu/RESULTS.md`、`HANDOFF.md`、`CHANGELOG.md`、`README.md` 并提交。
