# S6 阶段结果：systemd-boot 接入 + boot counting 失败回落门（2026-12-20）

**阶段**：P8 地基线延展 S6（ESP 接 systemd-boot + A/B 回滚）的**核心状态机门**（QEMU 运行时门），非完整双 slot 交付门。
**执行**：构建机 `aos-builder`，QEMU 6.2 TCG，`q35,smm=on`，严格链 OVMF + 严格链自编 `systemd-bootx64.efi`，复用 fullchain 的 `aos-l3.raw`（单 ext4，root=/dev/vda）。
**脚本**：`build/p8-formal/s6-sdboot-probe.sh`（阶段一）、`build/p8-formal/s6-bootcount-probe.sh`（阶段二）。
**契约**：`deliverables/gstack/development-plan-v2.1.0-2026-12-17.md` §S6；`deliverables/research/p8-plan-2026-12-16.md` §4；UAPI Boot Loader Specification §boot counting。

---

## 结论

| 门 | 结果 | 证据 |
|---|---|---|
| 阶段一：systemd-boot 读 BLS 引导内核到 Agent | ✅ `S6_PROBE_OK` | `sdboot-fullchain-serial.log`：命令行含 `aos.sdboot.probe=1` marker（只可能来自 BLS），全链到 `L3_GUEST_OK` |
| 阶段二：boot counting 计数递减 | ✅ `+3 → +2-1 → +0-3` | `count-decrement-serial.log` + `rounds.txt` |
| 阶段二：失败条目变 bad 后自动回落 good | ✅ 稳定 3 轮走 slot A | `serial-1.log`（坏 initrd 失败）→ `serial-2..5.log`（`aos.slot=a`） |
| 严格链产物 | ✅ systemd-bootx64.efi（S5c，`75a4ddfa…`）| 见 `2026-12-20/systemd-boot/` |
| 失败注入真实性 | ✅ 坏 initrd 导致 `Error preparing initrd: Not found` + `BdsDxe: No bootable option` | `serial-1.log` |

---

## 实测机制（全部 QEMU 实跑，非模拟）

### 阶段一：systemd-boot 替代 Shell+startup.nsh
ESP 构造：`EFI/BOOT/BOOTX64.EFI` = systemd-bootx64.efi，`loader/loader.conf`（default aos, timeout 0），`loader/entries/aos.conf`（BLS Type#1：linux /bzImage.efi + initrd /initramfs.cpio + options）。
- 固件 `BdsDxe: loading Boot0003` → 加载 ESP 的 BOOTX64.EFI（systemd-boot）。
- systemd-boot **静默引导**（banner 走图形 console，不到串口），故用 BLS options 注入 marker `aos.sdboot.probe=1` 判定：串口 `Command line:` 含该 marker，证明命令行由 systemd-boot 读 BLS 构造，而非 Shell+startup.nsh。
- 内核 → initramfs（`AOS_MINIMAL_IDENTITY_BEGIN`）→ systemd 255 → Login → Agent（`L3_GUEST_OK` 四门 + 换模型身份强门）全链贯通。
- **未改 bundle / initramfs / 磁盘布局**：root 仍 `/dev/vda`，复用 fullchain 磁盘。

### 阶段二：boot counting 失败回落
BLS 一条 good（`aos-a.conf`，无计数）+ 一条候选（`aos-b+3.conf`，tries-left=3，坏 initrd `/MISSING-initramfs.cpio`），loader.conf `default aos-b`。
- **round 1**：候选启动 → `Error preparing initrd: Not found` → `BdsDxe: failed to start` → `No bootable option`。sd-boot 递减计数 `aos-b+3.conf → aos-b+1-2.conf`（一次启动内减 2，因 bad initrd 触发重试）。
- **round 2**：计数到 `aos-b+0-3.conf`（tries-left=0 → 条目 bad）。systemd-boot 自动跳过 bad 条目，落到 good 条目 `aos-a.conf`，串口 marker `aos.slot=a` 确证。
- **round 3-5**：候选保持 `aos-b+0-3.conf`（bad 冻结），稳定启动 slot A。
- 这证明 UAPI BLS boot counting 的核心语义在严格链 sd-boot 上成立：tries-left>0=indeterminate，=0=bad，bad 条目被 bootloader 降权、自动回落到 good 条目。

---

## 诚实边界（不可越界宣称）

这是 **A/B 回滚的核心状态机门**，不是完整双 slot 交付门。以下均未做：

1. **没有真正的双 rootfs slot**：两个阶段用的是**单个 ext4 磁盘 + 两条 BLS 条目**（marker 区分 a/b），不是两套独立 rootfs。失败注入靠坏 initrd 路径，不是"升级写 inactive slot"。
2. **没有 GPT 三分区**：未做 GPT `p1 ESP / p2 slot A / p3 slot B` 布局；initramfs 的 init 硬编码只认 `root=/dev/vda|vda1`，改分区表需重建 initramfs（动 bundle 基线），本轮有意不动。
3. **没有 guest 内自动 bless**：`systemd-bless-boot` 二进制未进 rootfs（P5 重编时 `efi=false`，bless 工具未编入 sysroot3），所以"成功启动 → 去 `+N` 后缀变 good"这条路径未验证；本轮只验证了"未 bless → 计数递减到 bad → 回落"。严格链已编出 `p5-systemd-boot/build/systemd-bless-boot`，补进 rootfs 后可做完整 bless 路径。
4. **没有 bootctl status 运行态**：未验 `Boot Loader: systemd-boot` + `✓ Boot counting` 的 guest 内运行态输出。
5. **非真机**：写盘/改启动顺序授权、AX211 blob、i915 DSI 均未涉及。
6. **cpuhp override**：仍是宿主 QEMU 6.2 bug 绕过，非固件缺陷修复。

**下一步（完整双 slot A/B 门）**：把 bless 二进制 + generator 补进 rootfs、配 ESP 挂载，做 GPT 双 slot + 升级写 inactive slot + bless 成功去后缀，才能宣称 S6 完成态。
