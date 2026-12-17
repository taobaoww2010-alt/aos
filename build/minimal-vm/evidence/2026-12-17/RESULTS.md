# S4 内核 BPF 产物化与 QEMU 验收结果（2026-12-17）

## 结论

| 门 | 结果 | 证据 |
|---|---|---|
| 内核重编（BPF 配置进产物） | ✅ `BUILD_RC=0`，1427 秒，`bzImage is ready (#1)` | `build/packages/linux/aos-kernel-bundle-strict/BUILD-INFO.txt` |
| 配置断言 | ✅ `.config` 与 `bzImage` IKCONFIG 均通过 BPF 断言 | `verify-config.sh` 实跑；bundle 内 `logs/aos-verify-config.log` |
| 工具链纯度 | ✅ `vmlinux` 与模块 `.comment` 为 GCC 15.2.0，无宿主 11.4.0 污染；i915 锚点 `Huawei DRR-WXX = 11` | `package-bundle.sh` 实跑 |
| 内核 bundle 固化 | ✅ `aos-kernel-bundle-bpf.tar.xz` SHA256 `ae4b8eba1e72d047ddec850ef3b8f6ef39e8f373c762186ea5c9cd29ba025eb0` | 本地 `shasum -a 256 -c` 全 OK；已知差异见边界段 |
| 最小 VM bundle | ✅ 新内核 + P5 严格链静态 busybox，`host_binaries_in_initramfs=none` | `bundle-bpf.provenance.txt`、`bundle-bpf.SHA256SUMS` |
| 3 次真实冷启 | ✅ `SMOKE_PASS: 3 cold boot(s), direct-kernel`，每轮 10 项断言全过 | `boot-1/2/3-*.log` |
| BPF 运行时 | ✅ `BPF_RUNTIME_PASS=bpffs_mount,btf_not_configured,cgroup2_mount,unprivileged_bpf_disabled` | `bpf-runtime-20261217T113952Z.log` |
| BTF / CO-RE | ⚠️ `BTF_STATUS=NOT_CONFIGURED_NOT_COVERED`（内核未开 `CONFIG_DEBUG_INFO_BTF`，`/sys/kernel/btf/vmlinux` 不存在） | `bpf-runtime-20261217T113952Z.log` |

## 执行参数

- 构建机：`aos-builder`，代码目录 `~/aos-p8`，内核产物 `/home/ubuntu/aos-kernel-bundle-bpf`。
- 新最小 VM bundle：`/home/ubuntu/aos-minimal-bundle-bpf`。
  - `kernel_sha256=d3ccda36c7adc8cdfc2001c5f19f6357c4fbeb2483b0348184c55bdcae8f2c93`
  - `kernel_config_sha256=b450bb4df5d187b441077aeab4245489930e1523bf1ffbec924376dcc8405651`
  - `busybox_sha256=892e0c5e90691988cb7bcfd1bf4f7367a33be4f7f8012b31b5e998ee685d9d05`
  - `initramfs_sha256=44ab60ca729ecea3c6581f34c77d43a51f47bf33d30411e21309a76cdb2ab68a`
- 同步前先把本机 6 个最小 VM 脚本拷到构建机，`sha256sum` 逐项一致，避免新旧脚本漂移。
- 冷启命令：
  ```sh
  python3 build/minimal-vm/smoke-test.py --mode direct-kernel \
    --bundle /home/ubuntu/aos-minimal-bundle-bpf \
    --log-dir /tmp/aos-bpf-kernel-smoke --boots 3 --timeout 180
  ```
- BPF 运行时命令：
  ```sh
  python3 build/minimal-vm/bpf-runtime-check.py \
    --bundle /home/ubuntu/aos-minimal-bundle-bpf \
    --log-dir /tmp/aos-bpf-runtime-check --timeout 180
  ```

## BPF 运行时实测值

| 检查 | guest 实测 | 判定依据 |
|---|---|---|
| `uname -r` | `6.18.67` | 新内核确实在跑，不是旧 bundle |
| `/proc/sys/kernel/unprivileged_bpf_disabled` | `2` | kernel.org `sysctl/kernel.rst`：`BPF_UNPRIV_DEFAULT_OFF=y` 时默认 `2`，语义为「非特权 `bpf()` 已禁用」（管理员可改）；`1` 为不可恢复禁用 |
| `mount -t bpf bpf /mnt/aos-bpf` | `/proc/mounts` 命中 1 行 | bpffs 可挂载 |
| `mount -t cgroup2 none /mnt/aos-cgroup` | `/proc/mounts` 命中 1 行 | cgroup2 可挂载，是 cgroup BPF 的运行时前提 |
| `/sys/kernel/btf/vmlinux` | `BTF_ABSENT` | 内核未配 `CONFIG_DEBUG_INFO_BTF`；本轮**不宣称** BTF/CO-RE 可用 |

## 实编中修正的门

1. 运行时门首轮报 `unprivileged_bpf_disabled` FAIL：脚本原断言只接受 `1`。查 kernel.org 官方文档后确认 `BPF_UNPRIV_DEFAULT_OFF=y` 的默认值就是 `2`，`2` 同样是 disabled；改为按 config 推导期望值（`y`→`2`，否则 `0`）。首轮日志 `bpf-runtime-20261217T113910Z.log` 保留作为纠错证据。
2. 首轮同时把 BTF 判成 PRESENT：命令回显里含 `BTF_PRESENT` 字面量，被子串匹配误命中；改为只匹配独立行 `^BTF_PRESENT$`。

## 边界（不得写成 PASS）

- `direct-kernel` 模式绕过固件，**不是 UEFI 冷启**，也不验证 systemd-boot。
- `CONFIG_BPF_SYSCALL=y` + bpffs 挂载成功 ≠ systemd 单元级沙箱可用。`CONFIG_CGROUP_DEVICE=y` 不等于设备沙箱；bpf-framework、单元级 BPF 程序加载未验证。
- 未开 `CONFIG_DEBUG_INFO_BTF`：BTF/CO-RE、`bpftool` 依赖的内核类型信息未覆盖，补做需要严格链 `pahole` 并重编内核。
- A/B 启动计数与回滚、UEFI 冷启、真机 Wi-Fi/DSI、AX211 blob 例外、ESP32/ARM64 runtime 均未验证。
- `CI 绿 ≠ 严格链绿 ≠ 真机绿`；本轮通过的是 QEMU 门，不是真机门。
- 构建机回传的 bundle 目录里 `i915-dsi-v6.18.patch` 丢了 42 行移植说明头部（diff 主体一致，锚点仍为 11）。本地 bundle 目录已恢复完整说明并重算该文件的清单哈希；`tar.xz` 是构建机原始打包、未重打，故其 SHA256 仍是 `ae4b8eba…`。该差异只影响注释，不影响已编译内核与 `.ko` 锚点验证。

## 证据文件

- `boot-1/2/3-*.log`：三次冷启完整串口记录（含 identity、PID1、mount、DHCP、命令执行）。
- `bpf-runtime-20261217T113910Z.log`：首轮失败（断言错误，非内核失败）。
- `bpf-runtime-20261217T113952Z.log`：修正后通过，含上述全部实测值。
- `bundle-bpf.provenance.txt` / `bundle-bpf.SHA256SUMS`：新最小 VM bundle 的来源与清单。
- `SHA256SUMS`：以上文件校验和。
