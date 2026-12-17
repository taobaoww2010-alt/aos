# AOS QEMU 最小 VM（快速集成）

只在新建 QEMU 虚拟机中验证 AOS identity、静态 BusyBox PID1、串口 shell、DHCPv4、ext4 启动和可选 OVMF/GRUB 路径。禁止真机、kexec、刷盘；不修改既有内核、systemd、busybox 产物。

## 来源与当前边界

- 内核：显式传入严格链 bundle，例如 `build/packages/linux/aos-kernel-bundle-strict`。脚本先校验其完整 `SHA256SUMS`，再复制 `bzImage` 和 `config-*`；不复制宿主内核。
- BusyBox：显式传入静态 x86-64 ELF，必须同时给 SHA256 和来源说明。优先使用 P5 严格链报告中的 `~/aos-busybox-bundle/busybox`；本机不存在时不自动下载或借用发行版 BusyBox。来源示例：`P5 strict GCC15.2/glibc2.40 static, sha verified`。
- 网络：仅 DHCPv4；`net eth0` 优先 `udhcpc` + `ip`，无 `ip` 时回退 BusyBox `ifconfig`/`route`。与 `build/network/networkd/10-eth-dhcp.network` 的 `DHCP=ipv4` 策略一致。
- systemd：未提供 rootfs 时构建 BusyBox 根盘；提供含 systemd 的 rootfs 只标记 `PROVIDED_UNVERIFIED`，必须附来源，且运行盘需 `--ack-systemd-unverified`。不伪造 disk-systemd PASS。
- OVMF、GRUB EFI、rootfs 不自动发现，全部显式传路径与 SHA256。`CONFIG_EFI_STUB=y` 存在只代表内核具备能力，不代表 UEFI 启动已实测。

## 构建与直接启动

```sh
D=build/minimal-vm
"$D/build-minimal-vm.sh" \
  --kernel-dir build/packages/linux/aos-kernel-bundle-strict \
  --busybox "$HOME/aos-busybox-bundle/busybox" \
  --busybox-sha256 892e0c5e90691988cb7bcfd1bf4f7367a33be4f7f8012b31b5e998ee685d9d05 \
  --provenance 'P5 strict GCC15.2/glibc2.40 static bundle' \
  --output /tmp/aos-minimal-bundle

"$D/run-qemu.sh" --mode direct-kernel --bundle /tmp/aos-minimal-bundle
"$D/run-qemu.sh" --mode direct-kernel --bundle /tmp/aos-minimal-bundle \
  --hostfwd tcp::2222-10.0.2.15:22 --dry-run
# 仅在宿主提供 /dev/kvm 且明确需要硬件加速时：
"$D/run-qemu.sh" --mode direct-kernel --bundle /tmp/aos-minimal-bundle --accel kvm
```

QEMU 加速器默认固定为 `-accel tcg`，兼容没有 `/dev/kvm` 的环境；`--accel` 只接受 `tcg` 或 `kvm`，其他值立即失败。KVM 必须显式请求，脚本不会自动回退或假定宿主支持。

输出：`bzImage`、`config`、`initramfs.cpio`、`provenance.txt`、`SHA256SUMS`。initramfs 为未压缩 newc，只含显式 BusyBox 与本目录 init/net。PID1 打印 identity、uname、PID、输入哈希和挂载表，然后在 `/dev/console` 自动登录 root（无密码）。真实交互 shell 启动后打印 `AOS_REAL_SHELL_READY`，固定提示符为 `AOS_PROMPT> `；冒烟测试不会把 PID1  setup 阶段的 `AOS_BOOT_STATUS` 当作 shell 已就绪。`net eth0` 启动 udhcpc。direct-kernel 使用 `-kernel/-initrd`，明确 **不是 UEFI pass-through**。

## 新建临时 ext4 根盘

```sh
"$D/prepare-disk.sh" --bundle /tmp/aos-minimal-bundle \
  --busybox "$HOME/aos-busybox-bundle/busybox" --busybox-sha256 <SHA256> \
  --output /tmp/aos-root.raw --size-mib 64
"$D/run-qemu.sh" --mode disk --bundle /tmp/aos-minimal-bundle --disk /tmp/aos-root.raw
```

`--output` 必须不存在；使用 `qemu-img create` + `mkfs.ext4 -d`。盘仅通过 QEMU `snapshot=on` 附加，不写入基础镜像。提供完整 rootfs 时加 `--rootfs DIR --rootfs-provenance TEXT`；它必须已有可执行 `/sbin/init`。未提供既有 `/sbin/init` 时生成最小包装脚本，`switch_root` 后由它 `exec /init`；磁盘内 `/init` 重新挂载 proc/sys/dev 并通过 `AOS_DISK_INIT_ACTIVE=1` 跳过二次磁盘探测，PID1 仍是 `/init`（`$$=1`）。运行前会验证 `<disk>.SHA256SUMS` 与 `<disk>.provenance.txt`。

## 可选 UEFI（需要额外显式来源）

```sh
"$D/prepare-disk.sh" --bundle /tmp/aos-minimal-bundle --busybox "$BB" \
  --busybox-sha256 <BB_SHA> --output /tmp/aos-root.raw \
  --uefi-output /tmp/aos-esp.raw --uefi-dir /tmp/aos-uefi \
  --grub-efi /path/to/grubx64.efi --grub-sha256 <GRUB_SHA>
"$D/run-qemu.sh" --mode uefi --bundle /tmp/aos-minimal-bundle --disk /tmp/aos-root.raw \
  --uefi-disk /tmp/aos-esp.raw --uefi-dir /tmp/aos-uefi \
  --ovmf-code /path/OVMF_CODE.fd --ovmf-code-sha256 <SHA> \
  --ovmf-vars /path/OVMF_VARS.fd --ovmf-vars-sha256 <SHA>
```

依赖 Linux 宿主工具 `python3`、`qemu-system-x86_64`；构建 initramfs 另需基础 POSIX 工具。制盘另需 `qemu-img`、`mkfs.ext4`；UEFI 另需 `mkfs.fat`、`mmd`、`mcopy`。缺少依赖时立即报错，不下载替代组件。OVMF vars 每次复制到临时文件，启动后清理。UEFI 仍需实际冷启后才能升级验证状态。

## 串口冒烟与验收

```sh
python3 "$D/smoke-test.py" --syntax-only
python3 "$D/smoke-test.py" --mode direct-kernel --log-dir /tmp/aos-smoke \
  --bundle /tmp/aos-minimal-bundle --dry-run
python3 "$D/smoke-test.py" --mode direct-kernel --log-dir /tmp/aos-smoke \
  --bundle /tmp/aos-minimal-bundle
```

默认 **3 次冷启**，每次先等待真实 shell marker + 固定 prompt，再逐条发送带唯一完成 marker 的命令；每条命令要求完成 marker 独占一行且随后再次出现 prompt，并单独验证本次 uname、挂载表和网络输出。还验证 identity、精确 `AOS_PID1=1`、输入哈希、proc/sys/devtmpfs，以及非空、可解析的 IPv4 DHCP 租约。`poweroff -f` 只要求独立发送 marker 和 QEMU 正常退出，不假设特定内核关机日志文案。完整串口日志逐次保存，读取断言统一 CRLF→LF。`--dry-run` 校验产物并打印 QEMU 命令，不启动虚拟机、不声称运行通过。`--boots 1` 仅供调试。全部断言通过才输出 `SMOKE_PASS`。

## QMP 断网恢复自动验收

```sh
python3 "$D/network-recovery-test.py" --mode direct-kernel \
  --log-dir /tmp/aos-network-recovery --bundle /tmp/aos-minimal-bundle --dry-run
python3 "$D/network-recovery-test.py" --mode direct-kernel \
  --log-dir /tmp/aos-network-recovery --bundle /tmp/aos-minimal-bundle
# 磁盘 BusyBox 根盘同样可验收；不需要 UEFI/systemd：
python3 "$D/network-recovery-test.py" --mode disk \
  --log-dir /tmp/aos-network-recovery-disk --bundle /tmp/aos-minimal-bundle \
  --disk /tmp/aos-root.raw
```

默认 3 轮，可用 `--boots 1` 调试。每轮启动 `run-qemu.sh --qmp-socket <new absolute Unix socket>`；QEMU 网卡固定为 `id=aosnet` 的 virtio-net。测试先验证 DHCP 租约与 `ping -c1 -W2 10.0.2.2` 成功，再通过 QMP/HMP `set_link aosnet off` 断链，要求 ping 非零但唯一串口完成 marker 仍可用；随后 `set_link aosnet on`，重新执行 `net eth0` 获取租约并再次 ping 成功。最后 poweroff 且 QEMU RC=0。完整 serial 与 QMP transcript 逐轮保存；任何步骤失败都非零退出，只有全部断言通过才输出 `NETWORK_RECOVERY_PASS`。`--dry-run` 不启动 QEMU，不声称运行通过。

## 断网恢复与失败诊断

VM 暂时不可达时，可在能 SSH 到构建机后显式复制 BusyBox/bundle，再回到本机执行以上命令；脚本不会硬编码 IP、账号或密码，也不会自动 SSH。优先保留 P5 构建报告中的 SHA256 与 `BUILD-INFO.txt` 作为来源证据；网络组件报告中的 Ubuntu 过渡产物不得冒充严格链产物。

- `missing required host tool`：在隔离 Linux 环境安装/提供同名工具，或用 `--qemu` 指定 QEMU。
- `SHA256 mismatch`：重新核对显式输入和来源，不跳过校验。
- 无 shell / `AOS_SHELL_READY` 缺失：查看串口日志中的 kernel panic；确认 config 的 initrd、8250 console、proc/sys/devtmpfs。
- `AOS_NET_ERROR`：确认 QEMU 用户网络与 virtio 网卡；DHCP 失败不算联网 PASS。
- 盘启动失败：确认 `/dev/vda` 出现在串口、ext4 中有 `/sbin/init`，并检查基础盘 companion 清单。
- UEFI 无输出：确认 OVMF code/vars 配套、GRUB 是 x86_64 EFI 且来源可信、ESP 内 `\EFI\BOOT\grub.cfg` 存在；不要用 Fedora 或其他发行版文件静默替换。

**实测口径**：direct-kernel 与 disk 各 3 次真实冷启已通过；disk 模式的 QMP 断网恢复 3/3 通过（DHCP、DNS 配置、网关 ping、断链串口诊断、重连恢复）。详见 `RUNTIME-REPORT.md` 与 `evidence/2026-12-14/`。UEFI/systemd 仍为 **UNVERIFIED**。本地静态与 synthetic 测试不等于对应真实运行验收。串口冒烟契约面向 BusyBox PID1 根盘；提供并启动 systemd rootfs 时 PID1 是 systemd，不适用本脚本的 AOS identity 断言，仍需独立 systemd 验收。
