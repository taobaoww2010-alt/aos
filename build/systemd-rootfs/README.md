# AOS systemd 255.7 严格链诊断 rootfs

本目录实现一个**诊断最小目标**：真实 systemd 255 作为 PID 1，保留 systemd 自身的 API、cgroup v2 初始化和事务式关机；串口提供 root 交互 BusyBox shell。它不是完整 AOS，不是 BusyBox identity 的复用，也不声称 `basic.target` / `multi-user.target` 完整通过。

## 1. 依赖边界

允许的目标二进制来源只有：

- `--systemd-build`：严格链 systemd 构建树；
- 每个显式 `--strict-lib-dir`：严格 `prefix1` / `sysroot`；
- `--busybox`：显式静态 BusyBox，默认钉死 SHA-256。

构建器用 `readelf -d/-l/-p .comment` 递归闭包 `DT_NEEDED`，校验：

- `systemd`、`systemctl` 的 P3 固定 SHA-256；
- 本阶段补齐的 `systemd-executor`、`systemd-shutdown` 固定 SHA-256；
- 每个 ELF 的 `.comment` 为 `GCC: (GNU) 15.2.0`；
- loader 为严格 glibc 2.40，SHA-256 `8465751f3aad535c9c582f766a4987b00850175eb638a385d0356d3d3b996631`；
- 解析后的每个来源必须位于显式允许根内；RPATH 指向其他构建目录时不采用，继续查严格 sysroot；
- 不搜索、不复制宿主 `/usr/lib`、Ubuntu glibc 2.35 或发行版 systemd。

`provenance.json` / `dependency-provenance.json` 记录每个 ELF 的原始绝对路径、目标路径、SHA-256、编译器证据、NEEDED、SONAME、解释器与搜索路径。`build.ninja` 路径作为编译器命令证据一并记录。

### machine-id 与克隆隔离

未提供 `--machine-id` 时，builder 使用 `secrets.token_hex(16)` 生成新的 32 位小写十六进制 ID，并同时写入 `/etc/machine-id`、`/etc/aos-release`、rootfs provenance。`prepare-systemd-vm.sh` 再把实际值写入 `DISK.provenance.txt`；smoke 默认从该文件读取期望值，也可用 `--expected-machine-id` 显式覆盖。没有内置固定 ID。

当前 v3 诊断镜像实测 ID 为 `1ad3abfebb15b64fc0408dd69a86a496`。**克隆镜像时必须重新生成 machine-id**（推荐重新运行 builder 且不传 `--machine-id`），不得把同一系统身份复制到不同实例。若复现特定诊断镜像，可显式传入相同的 `--machine-id HEX`，但必须理解其身份复用后果。

### 两个必要的启动兼容处理

1. 自举 loader 的 `ld.so --help` 显示其编译期系统搜索路径是 `/glibc-lab/prefix1/lib`，而构建树 `$ORIGIN` RPATH 在 `switch_root` 启动路径未解析。因此把**同一批严格 so**同时镜像到该路径；没有引入任何其他二进制。每个镜像目的路径也写入依赖证据。
2. 复用 minimal-vm 的 BusyBox initramfs 时，`switch_root` 会在 chroot 前检查绝对 `/sbin/init` 链接。新 bundle 仅在 initramfs 增加一个**永不执行**的 `/usr/lib/systemd/systemd` 预检占位脚本；chroot 后真正 PID1 始终是 ext4 rootfs 中的严格 systemd。bundle provenance 明确记录该改动。

## 2. 已补齐的严格链 helper

P3 只构建了 `systemd` / `systemctl`；真实启动还缺 `systemd-executor`，官方 `systemd-poweroff.service` 的 `SuccessAction=poweroff-force` 还会由 PID 1 调用 `systemd-shutdown`。本轮没有重编内核，只在原严格构建树执行：

```sh
B=$HOME/aos-bootstrap/live-bootstrap/target/glibc-lab
T=$HOME/aos-bootstrap/live-bootstrap/target
sudo env \
  PATH="/glibc-lab/cross2/bin:$T/usr/bin:/usr/bin:/bin" \
  LD_LIBRARY_PATH="$T/usr/lib/i686-unknown-linux-musl" \
  "$B/src/ninja-1.11.1/ninja" -C "$B/work/systemd-build" -j4 \
  systemd-executor systemd-shutdown
```

实测 SHA-256：

- `systemd-executor`: `7d830abb3ef805ad6653097a6d2a8b786d2a65734ae853a9e83c4c607180ffb2`
- `systemd-shutdown`: `939dcac849d32174d5fb058312e455550635809824dfa9e30f0654db26c35d24`

## 3. 构建与准备磁盘

以下命令在隔离 VM（192.168.31.164）执行；不会接触真机、kexec 或刷盘。

```sh
D=~/aos-systemd-rootfs
OUT=~/aos-systemd-rootfs-release-v3
B=$HOME/aos-bootstrap/live-bootstrap/target/glibc-lab

"$D/build-systemd-rootfs.sh" \
  --systemd-build "$B/work/systemd-build" \
  --strict-lib-dir "$B/prefix1" \
  --strict-lib-dir "$B/sysroot" \
  --busybox "$HOME/aos-busybox-bundle/busybox" \
  --output "$OUT/rootfs"

"$D/prepare-systemd-vm.sh" \
  --bundle "$HOME/aos-minimal-bundle-v4" \
  --rootfs "$OUT/rootfs" \
  --output "$OUT/rootfs.raw" \
  --size-mib 128
```

输出：

- `rootfs/`：完整目录、`SHA256SUMS`、`provenance.txt/json`、`dependency-provenance.json`；
- `rootfs.raw`：新建 raw ext4；
- `rootfs.raw.SHA256SUMS` / `rootfs.raw.provenance.txt`；
- `rootfs.raw.bundle/`：复用 minimal-vm 的严格内核与 initramfs，仅增加上述预检占位文件。

已有输出一律拒绝覆盖。运行复用 `minimal-vm/run-qemu.sh`，磁盘驱动固定 `snapshot=on`，base image 不被写入。

## 4. 新 systemd 验收

```sh
python3 "$D/systemd-smoke.py" \
  --minimal-dir "$HOME/aos-minimal-vm" \
  --bundle "$OUT/rootfs.raw.bundle" \
  --disk "$OUT/rootfs.raw" \
  --log-dir "$OUT/logs-final"
```

默认 3 次冷启；每次验证：

1. 等待 `systemd 255 running in system mode` 和真实 `AOS_SYSTEMD_PROMPT> `；
2. `/proc/1/exe` 为 `/usr/lib/systemd/systemd`；
3. `/sys/fs/cgroup` 是 cgroup v2；
4. `os-release` identity 与 32 位 machine-id；
5. `systemctl is-system-running` 返回 `running` / RC 0，按输出顺序绑定 `aos.target=active/active` 与 `aos-console.service=active/running`，避免 console 状态掩盖 target 失效；
6. 串口交互命令；
7. `systemctl poweroff` 事务按顺序到达 shutdown.target、final.target、systemd-poweroff.service、poweroff.target，随后 PID 1 进入 systemd-shutdown，serial 必须同时包含 `Shutting down.`、`systemd-shutdown[1]: Syncing filesystems`、`systemd-shutdown[1]: Unmounting file systems`、`systemd-shutdown[1]: Powering off.` 和 `reboot: Power down`，QEMU RC 0。仅有 Power down 不足以证明优雅关机；

日志按原始字节保存为 `run-NN.serial.log`，汇总为 `SUMMARY.txt`。任何失败均非零退出；不会用 `poweroff -f` 或 BusyBox forced poweroff 冒充优雅关机。

### 实测结果（2026-12-14，隔离 VM）

- `~/aos-systemd-rootfs-release-v3/logs-final-regression/SUMMARY.txt`：`AOS_SYSTEMD_SMOKE_RESULT=PASS runs=3`（QA Round 1 三项误报修复后的最终回归）；
- v3 rootfs.raw SHA-256：`d7c5695cc8e1873893ba57cccf7e2d9672566ba41108b426de160fb676958db1`；
- 3/3 冷启均完成真实 systemd PID1、cgroup v2、identity、交互和正常关机；
- QA 使用最终 v3 独立实跑 1/1 PASS，基础盘前后 SHA256 一致；证据见 `evidence/2026-12-14/qa-v3-independent/`；
- 完整验收报告见 `RUNTIME-REPORT.md`；
- 未修改 `build/minimal-vm` 或 QA tests。

## 5. 最小 unit 与诚实边界

- `default.target -> aos.target`，Description 明确 `NOT basic.target`；
- `aos.target` 只拉入 `aos-console.service`；
- `sysinit.target` / `basic.target` 指向 `aos.target` 仅用于满足少量默认依赖，不提供其标准服务集合；
- console service 使用 `cttyhack /bin/sh -i`，`PS1=AOS_SYSTEMD_PROMPT> `；
- systemd 已为服务进程建立 session，因此不再额外运行 `setsid`：实测额外 `setsid` 会 fork，systemd 将退出的父进程误判为 service 结束并反复重启。这是对需求字面 `setsid cttyhack sh -i` 的必要修正；
- 交互 BusyBox shell 忽略 SIGTERM，故 console unit 明确 `KillSignal=SIGKILL`、`TimeoutStopSec=2s`。这不是强制关机：关机仍由 systemd 事务和官方 poweroff marker 驱动，随后执行完整 systemd-shutdown；
- 未提供 `systemd-networkd`、`systemd-udevd`、`systemd-journald`、`systemd-logind`、getty、fstab mount units、完整 sysinit/basic 服务集合；
- 因未做 merged-/usr，systemd 会报告 `unmerged-usr` taint；不影响本诊断验收，但完整系统不得沿用该布局；
- 严格内核没有 `CONFIG_BPF_SYSCALL=y` / `CONFIG_CGROUP_BPF=y`。官方 systemd v255 README 说明这不是 PID1 的全局致命缺失，只影响 IP/socket 过滤、`RestrictFileSystems` 等 sandbox 能力。没有盲重编内核：本最小 unit 集不使用这些功能，3/3 runtime 已证明不阻断当前诊断路径；完整 systemd 功能不能据此推断支持；
- 只验证 direct-kernel + ext4 disk + QEMU TCG。UEFI、真实硬件、网络、journald、udev、完整 basic.target 均 **UNVERIFIED**。

## 6. 官方依据

- systemd bootup：<https://www.freedesktop.org/software/systemd/man/latest/bootup.html>
- systemd-system.conf：<https://www.freedesktop.org/software/systemd/man/latest/systemd-system.conf.html>
- systemctl：<https://www.freedesktop.org/software/systemd/man/latest/systemctl.html>
- 本地严格源码 `units/systemd-poweroff.service`、`units/poweroff.target`、`src/core/main.c` 的 `become_shutdown()`：用于确认 marker + PID 1 第二阶段关机的真实语义。
