# AOS 最小 VM 真实运行验收报告

日期：2026-12-14  
范围：隔离 QEMU 虚拟机；未操作真机、未 kexec、未刷盘、未部署。

## 结论

**PASS：AOS 最小系统已由严格链产物真实启动到交互 Shell，并从 ext4 磁盘切换根启动；DHCP、DNS 配置、网关连通、断网诊断与重连恢复均通过。**

本轮证明的是最小 BusyBox AOS 原型，不是 systemd AOS，也不是 UEFI 或真机验收。

## 环境与输入

- 构建 VM：`ssh -p 2222 -i ~/.ssh/id_ed25519 ubuntu@192.168.31.164`
- QEMU 6.2.0，TCG（VM 内无 `/dev/kvm`）
- 内核：严格链 Linux 6.18.67，bzImage SHA256 `ac155380f7894b312c7085275bdcd4ee0b35f2c96252e47326eb0b80865d5ec7`
- BusyBox：严格链静态 1.36.1，SHA256 `892e0c5e90691988cb7bcfd1bf4f7367a33be4f7f8012b31b5e998ee685d9d05`
- 最终启动包：VM `~/aos-minimal-bundle-v4`，initramfs SHA256 `2f809ea5937b274da4dd7cfa789e38f83f4e4b2fdc0be7a5e796af1ef6f7a05c`
- 最终根盘：VM `~/aos-root-v4.raw`，SHA256 `930eed253e40e7e38d0434ff4ffb19429d58c57c07b3abf5781ad1a3c40174c8`

## 真实运行结果

| 验收项 | 结果 | 证据 |
|---|---|---|
| initramfs 冷启动 | 3/3 PASS | `evidence/2026-12-14/boot-*-20261214T0519*.log` |
| ext4 磁盘冷启动 | 3/3 PASS | `evidence/2026-12-14/boot-*-20261214T0523*.log` |
| PID 1 | 每轮 `AOS_PID1=1` | 上述 6 份串口日志 |
| 内核身份 | 每轮 `Linux 6.18.67 x86_64` | 上述 6 份串口日志 |
| 磁盘根 | 每轮 `/dev/vda / ext4`，无回退标记 | 3 份磁盘串口日志 |
| DHCP | 每轮 `10.0.2.15`，网关 `10.0.2.2` | 上述日志 |
| DNS 配置 | 每轮 nameserver `10.0.2.3` | 3 份网络恢复串口日志 |
| 断网诊断 | 每轮断链后 ping 非零，串口仍可执行命令 | `serial-*-20261214T0529*.log` |
| 重连恢复 | 每轮恢复后重新获址、ping 成功 | 同上 |
| 基础盘不被写入 | 运行前后 SHA256 一致 | `root-v4.SHA256SUMS` |
| 正常关机 | 每轮 poweroff marker + 内核 Power down | 全部串口日志 |

断网恢复命令：

```sh
cd ~/aos-minimal-vm
python3 network-recovery-test.py --mode disk \
  --log-dir ~/aos-network-recovery-v4 \
  --bundle ~/aos-minimal-bundle-v4 \
  --disk ~/aos-root-v4.raw --timeout 180
```

结果：`NETWORK_RECOVERY_PASS: 3 round(s), disk`。

## 自动与独立验收

- 本地完整回归：12/12 PASS。
- VM 内完整回归：12/12 PASS。
- QA 独立实跑磁盘冷启动：1/1 PASS。
- QA 独立解析 6 份主理人冷启动日志：全部 PASS。
- 哈希篡改、清单路径逃逸、dash 构建、CRLF、命令回显误报、空 DHCP、PID1 非 1、磁盘回退假 PASS 等负向场景均拒绝。

## 已修复的真实集成问题

1. QEMU 6.2 不接受 `kvm:tcg`：默认改为 TCG，KVM 显式选择。
2. QEMU CR 与 PTY 换行叠加：串口归一化移除所有 CR。
3. 缺 `chmod`：DHCP 回调脚本无法执行；已加入 BusyBox applet。
4. initramfs 缺 `/mnt`：磁盘无法挂载；已补目录。
5. 磁盘测试读取切换前 identity：改为检查最后一份 identity，并强制 ext4 根。
6. 输出切片使用原始字节偏移：改为归一化坐标。
7. 重跑 DHCP 的 pidfile 冲突：显式管理租约进程。
8. 缺 DNS 配置：DHCP 回调写入 `/etc/resolv.conf`。

## 未验证边界

- UEFI/OVMF/GRUB 真实冷启动：UNVERIFIED。
- systemd 作为 PID 1 的完整 rootfs：UNVERIFIED。
- Intel AX211 真机 Wi-Fi、OLED 点亮：UNVERIFIED。
- 公网 DNS 解析：未作为本轮验收依赖。
- Agent 身份、持久记忆与权限隔离：未进入本轮最小系统范围。

## 用户查看方式

在能访问构建 VM 的终端执行：

```sh
ssh -t -p 2222 -i ~/.ssh/id_ed25519 ubuntu@192.168.31.164 \
  /home/ubuntu/aos-minimal-vm/run-qemu.sh --mode disk \
  --bundle /home/ubuntu/aos-minimal-bundle-v4 \
  --disk /home/ubuntu/aos-root-v4.raw
```

进入 `AOS_PROMPT>` 后可执行 `uname -a`、`cat /proc/mounts`、`net eth0`、`poweroff -f`。
