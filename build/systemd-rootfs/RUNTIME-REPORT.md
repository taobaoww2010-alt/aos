# AOS systemd 255.7 诊断 rootfs 真实运行验收

日期：2026-12-14  
范围：隔离 QEMU 虚拟机；未操作真机、未 kexec、未刷盘、未部署。  
定位：严格链 systemd 诊断最小系统，**不是**完整 AOS，也不是 `basic.target` / `multi-user.target` 完整验收。

## 结论

**PASS：严格链 systemd 255.7 已作为 PID 1 启动，cgroup v2 正常，串口交互可用，并由 systemd 事务完成优雅关机。**

本轮回答的是“自编 systemd 能否真正接管系统”，不是“AOS 已是可用桌面”。

## 最终产物

- 镜像：VM `~/aos-systemd-rootfs-release-v3/rootfs.raw`
- SHA256：`d7c5695cc8e1873893ba57cccf7e2d9672566ba41108b426de160fb676958db1`
- machine-id：`1ad3abfebb15b64fc0408dd69a86a496`（按镜像随机生成，已写入 rootfs 与磁盘 provenance）
- systemd：`b6c892949290277305ffce8a9829c15bc6689ccfef21d03bcaec729d588d32d1`
- systemctl：`5dcb7244d6522046c25b0fc53b93742c03b203baa6b56cd00a02a3e6b79ee942`
- systemd-executor：`7d830abb3ef805ad6653097a6d2a8b786d2a65734ae853a9e83c4c607180ffb2`
- systemd-shutdown：`939dcac849d32174d5fb058312e455550635809824dfa9e30f0654db26c35d24`
- 严格 glibc loader：`8465751f3aad535c9c582f766a4987b00850175eb638a385d0356d3d3b996631`
- 复用严格内核：`ac155380f7894b312c7085275bdcd4ee0b35f2c96252e47326eb0b80865d5ec7`

## 真实验收结果

| 项目 | 结果 |
|---|---|
| 冷启动 | 3/3 PASS，QA 另独立实跑 1/1 PASS |
| PID 1 | `/proc/1/exe` = `/usr/lib/systemd/systemd` |
| systemd 身份 | 启动日志确认 `systemd 255 running in system mode` |
| cgroup | cgroup v2 已挂载于 `/sys/fs/cgroup` |
| 管理状态 | `systemctl is-system-running` 返回 `running`，RC=0 |
| 目标状态 | `aos.target` active/active；`aos-console.service` active/running |
| 串口交互 | `AOS_SYSTEMD_PROMPT>` 下命令真实执行 |
| 身份 | machine-id 与 rootfs/磁盘 provenance 一致 |
| 优雅关机 | shutdown/final/poweroff 事务按序完成；`systemd-shutdown` 执行 sync、SIGTERM/SIGKILL、卸载、remount-ro、Powering off |
| 强制关机防护 | 日志无 `poweroff -f` / `poweroff --force` |
| 基础盘保护 | QA 实跑前后 SHA256 一致，`snapshot=on` 生效 |
| 清单校验 | rootfs、bundle 与磁盘清单全部 OK |
| 依赖来源 | 12 个 ELF 均来自严格 systemd 构建树、prefix1 或 sysroot；`.comment` 全为 GCC 15.2.0；无宿主 `/usr/lib` |
| 自动测试 | 12/12 PASS |

## 证据

- `build/systemd-rootfs/evidence/2026-12-14/SUMMARY.txt`：三轮冷启汇总。
- `build/systemd-rootfs/evidence/2026-12-14/run-01..03.serial.log`：完整串口日志。
- `build/systemd-rootfs/evidence/2026-12-14/qa-v3-independent/`：QA 独立实跑与基础盘前后哈希。
- `build/systemd-rootfs/evidence/2026-12-14/dependency-provenance.json`：每个 ELF 的来源、目标、哈希、编译器证据。
- `build/systemd-rootfs/evidence/2026-12-14/rootfs-provenance.json`：rootfs 身份与边界。

## 本轮修复的关键问题

1. P3 只构建了 `systemd` / `systemctl`，真实启动还需 `systemd-executor` 与 `systemd-shutdown`；已在原严格构建树用同一 GCC 15.2.0 工具链补齐。
2. 自举 loader 的编译期搜索路径是 `/glibc-lab/prefix1/lib`，与构建树 `$ORIGIN` RPATH 不同；已将同一批严格 so 镜像到该路径并记录来源。
3. 复用 BusyBox initramfs 的 `switch_root` 需要在 chroot 前看到绝对 `/sbin/init`；仅加入永不执行的预检占位，真实 PID 1 始终来自 ext4 rootfs。
4. `machine-id` 原为硬编码，克隆会复用身份；已改为按镜像随机生成，并从 provenance 校验。
5. 关机断言最初只看 `reboot: Power down`，无法区分强制断电；已要求完整 `systemd-shutdown` 阶段与事务顺序。

## 明确未验证

- `basic.target` / `multi-user.target` 完整启动。
- `systemd-udevd`、`systemd-journald`、`systemd-logind`、`systemd-networkd`、getty、fstab mount units。
- merged-/usr；当前有 `unmerged-usr` taint。
- 内核缺 `CONFIG_BPF_SYSCALL` / `CONFIG_CGROUP_BPF`，不影响本诊断 unit 集，但不能据此声称完整 sandbox 能力。
- UEFI/OVMF/GRUB 冷启动。
- 真机、AX211 Wi-Fi、OLED。
- Agent 身份与持久记忆。

## 复现

```sh
ssh -p 2222 -i ~/.ssh/id_ed25519 ubuntu@192.168.31.164

cd ~/aos-systemd-rootfs
python3 systemd-smoke.py \
  --minimal-dir ~/aos-minimal-vm \
  --bundle ~/aos-systemd-rootfs-release-v3/rootfs.raw.bundle \
  --disk ~/aos-systemd-rootfs-release-v3/rootfs.raw \
  --log-dir ~/aos-systemd-smoke-local
```

## 下一阶段建议

1. 消除 `/glibc-lab` 绝对路径依赖，改为 merged-/usr 的标准 rootfs 布局。
2. 补 `systemd-udevd`、`journald`、`logind`、`getty` 和 `basic.target` 必需服务，再做完整启动验收。
3. 接入 `systemd-networkd`，把当前 BusyBox 手动 DHCP 替换为系统服务。
4. 以上稳定后再进入 UEFI 镜像与真机验收。
