# 让华为 MateBook E 2023 的内屏亮起来

> 一台 Alder Lake-P 二合一平板上，一块 2560×1600 的 DSI OLED，四层独立故障，和一次把自己坑进去的 `ostree hotfix`。
> 记录时间：2026-12-05 至 2026-12-08。

## 1. 背景

AOS 是一套基于 Fedora bootc（ostree 镜像）的自研桌面系统，自带 Rust 写的 Wayland 合成器 `aos-comp`（基于 Smithay）。

目标机器：

| 项目 | 值 |
|---|---|
| 机型 | 华为 MateBook E 2023（`DRR-WXX`） |
| SoC | Intel Alder Lake-P，i5-1235U |
| GPU | Iris Xe，PCI ID `8086:46aa`，display 13.00 D0 |
| 内屏 | 2560×1600 DSI OLED，**dual-link + DSC + command mode** |
| 内核 | 7.2.15-200.fc44.x86_64 |
| 显示补丁 | `muyuawa/matebook-e-2023-linux` 的 `0001-drm-i915-dsi-preserve-firmware-display-state-on-Huaw.patch` |

装完系统后，症状是"黑屏"和"花屏"交替出现，前后折腾了四天。最后确认这不是一个问题，而是**四个互相独立、但表象都像"屏幕坏了"的故障**，必须逐个剥开。

---

## 2. 四层故障，四个根因

### 2.1 第一层：i915 根本没加载（黑屏，落 simpledrm）

系统活着、SSH 能进，但 `/dev/dri` 里只有 `card0-Unknown-1`，`lsmod` 没有 i915。

排查时踩过的坑：以为是模块 alias 不匹配，试了 `force_probe=46aa`、手动 `insmod`、检查依赖链（`drm_display_helper`、`ttm`、`video` 全在），全部无效，`modprobe i915` 始终 `No such device`。

**真因**：`/proc/cmdline` 里带着 `nomodeset`。

```
... rw ostree=/ostree/boot.1/default/.../0 root=UUID=... nomodeset systemd.unit=multi-user.target console=tty0
```

而 `nomodeset` 的来源不是安装器，也不是 `/etc/default/grub`——是 **GRUB 菜单默认选中了 rescue 条目**。`grub2-editenv /boot/grub2/grubenv set next_entry=0` 锁定到 BLS 主条目后重启，`nomodeset` 消失，i915 正常加载，四条 quirk 日志全部出现。

**教训**：i915 加载失败时，第一件事是看 `/proc/cmdline` 里有没有 `nomodeset` / `i915.modeset=0`，不要先去查模块和固件。

### 2.2 第二层：SSH 起不来（SELinux 标签）

`sshd` 报主机密钥读取失败，`/etc/ssh/ssh_host_*` 是 `unlabeled_t`。原因是安装器在 chroot 里 `ssh-keygen`，生成的文件没有正确 SELinux 上下文，而首启时 `restorecon` 没有覆盖到。

修法：安装器在 chroot 里生成密钥后立即 `restorecon`，并加一个首启 systemd 单元兜底重打标签。账号统一成 `aos/aos`。

### 2.3 第三层：kernel panic（`exitcode=0x00000000`）

换成 7.2 内核后，开机直接 panic：

```
Attempted to kill init! exitcode=0x00000000
```

这是源码级确证的。7.2 的 bootc 生成的 BLS 条目多了一个参数：

```diff
- options root=UUID=... rw ostree=/ostree/boot.1/default/<csum>/0
+ options root=UUID=... rw init=/ostree/.../0/usr/lib/ostree/ostree-prepare-root ostree=/ostree/boot.1/default/<csum>/0
```

而目标机 initramfs 是完整的 dracut + systemd（`/init → usr/lib/systemd/systemd`），自带 `ostree-prepare-root.service`，**根本不需要 `init=`**。

systemd 的 switch-root 会读 `/proc/cmdline` 的 `init=` 并把它当 PID1 执行。但那个路径上的二进制是**非 static 版** `ostree-prepare-root`——它的 `main()` 结尾只有 `exit(EXIT_SUCCESS)`，不 exec `/sbin/init`（只有 `ostree-prepare-root-static.c` 才有 `execl("/sbin/init", ...)` 和 `assert(getpid() == 1)`）。

于是闭环形成：PID1 做完准备工作，正常退出 0 → 内核报 `Attempted to kill init!` → panic。

**修复**：安装器的 BLS 改写逻辑里剥离 `init=`，保留 `ostree=`（initramfs 的 `ostree-prepare-root.service` 靠它选 deployment）。

```rust
// 必须剥离 init=：7.2 bootc 生成的 BLS 会带
// init=/ostree/.../ostree-prepare-root。目标机 initramfs 内是 dracut+systemd，
// systemd 的 switch-root 会读 cmdline 的 init= 把它当 PID1 执行；但该路径上的
// 二进制是 **非 static 版** ostree-prepare-root（main 结尾只有 exit(EXIT_SUCCESS)，
// 不 exec /sbin/init），PID1 正常退出 0 → "Attempted to kill init!" panic。
// ostree= 参数必须保留（initramfs 的 ostree-prepare-root.service 靠它选 deployment）。
if tok.starts_with("init=") {
    continue;
}
```

### 2.4 第四层：登录后花屏（真正难的那一层）

前三层修完后，出现了一个非常有欺骗性的现象：

- **开机到 tuigreet 登录框，画面清晰锐利**
- **输入密码登录，进入桌面，立刻变成全屏雪花**

一开始怀疑是内核参数、DSC 时序、补丁版本，都不是。真正的分界点是**合成器的第一次 DRM 提交**。

#### 证据

`dmesg`：

```
i915 *ERROR* [CRTC:151:pipe A] mismatch in hw.pipe_mode.crtc_htotal (expected 4060, found 2880)
i915 *ERROR* [CRTC:151:pipe A] mismatch in hw.pipe_mode.crtc_vtotal (expected 1632, found 1666)
i915 *ERROR* [CRTC:151:pipe A] mismatch in dsc.config.pic_width (expected 2560, found 1280)
i915 *ERROR* [CRTC:151:pipe A] mismatch in dsc.slice_config.streams_per_pipe (expected 2, found 1)
i915 [drm] pipe state doesn't match!
WARNING: display/intel_modeset_verify.c:225 at verify_crtc_state, CPU#2: aos-comp/1747
```

`/sys/kernel/debug/dri/1/i915_display_info`（软件 state）：

```
uapi:  mode="2560x1600": ... 2560 3560 3572 4060 ... 1632    ← 软件认为 4060/1632
dsc-dss: compressed-bpp:8.0, slice-count: 2, num_streams: 2   ← 软件认为 2 streams
```

**软件以为在跑 2560 宽、2 个 DSC stream；硬件实际是 2880 htotal、1 个 stream、1280 宽。**
也就是说，DSC 只编码了半屏，另一半屏幕没有数据 → 全屏雪花。

#### 关键：补丁只对 `inherited` 放行

DSI 补丁在 `intel_crtc_check_fastset()` 里加了这段（源码注释非常关键）：

```c
/*
 * Huawei MateBook E 2023 firmware leaves a working dual-link DSC
 * command-mode DSI pipeline behind. The raw transcoder timing
 * representation differs from the mode recomputed by i915.
 *
 * Accept that difference only while adopting inherited firmware
 * state. Normal userspace modesets, DPMS and suspend/resume do not
 * carry the inherited flag and still use the normal checks.
 */
if ((old_crtc_state->inherited || new_crtc_state->inherited) &&
    display->platform.alderlake_p &&
    intel_crtc_has_type(new_crtc_state, INTEL_OUTPUT_DSI) &&
    new_crtc_state->uapi.adjusted_mode.crtc_hdisplay == 2560 &&
    new_crtc_state->uapi.adjusted_mode.crtc_vdisplay == 1600) {
        drm_info(display->drm, "Huawei DRR-WXX: accepting inherited DSI pipe state\n");
        new_crtc_state->uapi.mode_changed = false;
        return;
}
```

**只有 `inherited` 为真时**，i915 才接受固件留下的 pipe 时序（2880 / 1666），走 fastset 不重编程硬件。

fbcon 阶段是 `inherited=true`（从固件读出的状态），所以清晰。合成器阶段为什么不是？

#### 根因：`DrmDevice::new(fd, true)`

AOS 合成器的 DRM 初始化：

```rust
let (device, notifier) = DrmDevice::new(fd.clone(), true)
```

第二个参数是 smithay 的 `disable_connectors`。它的实现（`backend/drm/device/atomic.rs:154`）：

```rust
if disable_connectors {
    debug!("Resetting drm device to known state");
    dev.reset_state()?;
}
```

`reset_state()` 把所有 connector 置为 disabled 并提交一次。**这一步把 `inherited` 标志清掉了。**

于是合成器的首次提交不带 `inherited`，补丁的 fastset 分支不成立 → 走 full modeset → DSC 被重配成单 stream 半宽 → 花屏。

smithay 的文档也写得很清楚：

> `disable_connectors` — Setting this to true will initialize all connectors as disabled on device creation. … Setting this to `false` … **will also prevent flickering of already turned on connectors (assuming you won't change the resolution)**.

#### 修复

```rust
// disable_connectors 必须是 false。
//
// 传 true 会让 smithay 调 reset_state()，把所有 connector 置为 disabled 并提交，
// 这会把 i915 的 inherited 标志一并清掉。华为 DRR-WXX 的 DSI 补丁只在 inherited
// 为真时接受固件的 pipe 时序（硬件 htotal=2880 vs DTD 4060、DSC 单链路 1280），
// 一旦走 full modeset 就会把 DSC 重配成单 stream 半宽，另一半屏幕没有编码数据
// → 全屏花屏。
let (device, notifier) = DrmDevice::new(fd.clone(), false)
```

#### 验证

| 指标 | 修复前 | 修复后 |
|---|---|---|
| `mismatch in` 计数 | 14 | **0** |
| `flip_done timed out` | — | **0** |
| `atomic commit failed` | — | **0** |
| compositor `NRestarts` | — | **0** |
| 桌面 | 全屏雪花 | 顶栏 / starmap / HUD / 状态栏全部正常 |

---

## 3. 顺带修掉的两个"看起来像硬件坏了"的问题

### 3.1 登录框被内核日志刷屏

`tuigreet` 是画在 framebuffer console 上的文本登录框。而 iwlwifi 在 AP 间漫游时，会持续往 console 打印：

```
iwlwifi 0000:00:14.3: missed beacons exceeds threshold, but receiving data. Stay connected, Expect bugs.
iwlwifi 0000:00:14.3: missed_beacons:19, missed_beacons_since_rx:3
wlp0s20f3: Connection to AP 50:4f:3b:29:8b:fa lost
```

这些是 `KERN_INFO`，而默认 `kernel.printk = 7 4 1 7` 会把它们全打到 tty1，**整屏刷掉登录框**，根本没法输密码。

```ini
# /etc/sysctl.d/99-aos-quiet-console.conf
kernel.printk = 3 4 1 3
```

### 3.2 SSH 间歇性断连

同一个日志的另一面：`missed beacons` 之后就是 `Connection to AP ... lost`，然后在两个相邻 AP 之间反复漫游，SSH 随机断。

根因是 **WiFi 省电**：

```bash
$ iw dev wlp0s20f3 get power_save
Power save: on
```

```ini
# /etc/NetworkManager/conf.d/wifi-powersave-off.conf
[connection]
wifi.powersave = 2
```

关掉之后信号 -41 dBm 稳定，不再漫游。

### 3.3 禁用挂起（补丁作者的已知缺陷）

`muyuawa` 的 README 明确记录两个缺陷：**DPMS 关屏后无法恢复**、**suspend/resume 后 OLED 黑屏只能强制重启**。

这块屏是级联 DDIC（RM69380 + RM692E6），VBT 里的 `DISPLAY_OFF` 是 `LP 0x28 → 125ms → LP 0x10(Sleep In)`，但没有独立的 `DISPLAY_ON`，一旦进了 Sleep In 就重建不回来。

所以：

```ini
# /etc/systemd/logind.conf.d/10-aos-no-suspend.conf
[Login]
IdleAction=ignore
IdleActionSec=0
HandleLidSwitch=ignore
HandleLidSwitchExternalPower=ignore
HandleLidSwitchDocked=ignore
HandleSuspendKey=ignore
HandleHibernateKey=ignore
```

```dockerfile
systemctl mask sleep.target suspend.target hibernate.target hybrid-sleep.target
```

---

## 4. 一次把自己坑进去的操作（`ostree hotfix`）

在验证合成器修复时，为了省一次重装，我在真机上执行了：

```bash
sudo ostree admin unlock --hotfix
```

然后替换 `/usr/libexec/aos/aos-comp`，重启。

**结果两个启动条目全挂**：

| 条目 | 报错 |
|---|---|
| `ostree:0` | `Attempted to kill init! exitcode=0x00000100` |
| `ostree:1` | `VFS: Unable to mount root fs on unknown-block(0,0)` |

查证后才知道 `--hotfix` 到底做了什么：

- 官方 manpage：*"the current deployment will be cloned as a rollback target … reboots will retain any changes"*
- libostree 原始提交（Colin Walters）：*"`--hotfix` first clones your current deployment, then creates an overlayfs over `/usr` persistent to this deployment. Persistent in that **now the initramfs switchroot tool knows how to mount it as well**."*

也就是说它**改写了 initramfs 里的 switchroot 逻辑**。而 `unknown-block(0,0)` 的官方定义就是 **initramfs / initrd 损坏**。

最后只能回 Windows，用安装器重装恢复。

**正确做法**（也是最终采用的）：

```bash
# 二进制放 /var（可写、持久），用 systemd drop-in 覆盖 ExecStart
install -m 755 aos-comp /var/lib/aos/aos-comp
chcon -t bin_t /var/lib/aos/aos-comp

cat > /etc/systemd/user/aos-comp.service.d/10-var-binary.conf <<EOF
[Service]
ExecStart=
ExecStart=/var/lib/aos/aos-comp --backend drm
EOF
```

完全不动 ostree 部署结构，重启后依然有效，随时可以删 drop-in 回滚。

---

## 5. 复盘：四层故障的判别表

| 层级 | 现象 | 判别方法 | 根因 |
|---|---|---|---|
| 1 | 黑屏，SSH 可进 | `lsmod \| grep i915` 为空；`/dev/dri` 只有 `Unknown-1` | cmdline 带 `nomodeset`（误从 rescue 条目启动） |
| 2 | sshd 起不来 | `journalctl -u sshd` 报主机密钥读取失败 | chroot 生成的密钥无 SELinux 标签 |
| 3 | 开机 panic `exitcode=0x0` | 看 BLS 条目有没有 `init=` | 非 static `ostree-prepare-root` 被当 PID1，正常退出 |
| 4 | 登录后花屏 | `dmesg \| grep mismatch`；`i915_display_info` 对比软硬件 state | 合成器 `DrmDevice::new(true)` 清掉 `inherited`，触发 full modeset，DSC 变单 stream |

**最有价值的一条经验**：当"登录前清晰、登录后花屏"时，问题几乎一定在**合成器的 DRM 初始化/首次提交**，而不是内核显示栈。因为 fbcon 和合成器走的是两条不同的提交路径，前者继承固件态，后者自己重建。

---

## 6. 参考

- 补丁仓库：<https://github.com/muyuawa/matebook-e-2023-linux>
- 上游 issue：`drm/i915` #12045（Huawei MateBook E / DRR-WXX）
- 同类机型案例（小新 Duet，ADL-P + DSI 内屏，同样 `crtc_htotal` mismatch 与花屏）：<https://garden.maxieewong.com/000.wiki/记录一次 Arch Linux 图形加速丢失问题排查/>
- smithay `DrmDevice::new` 文档：`backend/drm/device/mod.rs`
- ostree `admin unlock` manpage：<https://manpages.ubuntu.com/manpages/noble/man1/ostree-admin-unlock.1.html>

---

## 附：关键命令速查

```bash
# 判断 i915 是否真的接管了内屏
lsmod | grep -E '^i915|^xe'
cat /sys/class/drm/card1-DSI-1/status          # 期望 connected
cat /sys/class/drm/card1-DSI-1/modes | head -1 # 期望 2560x1600
dmesg | grep -c 'mismatch in'                  # 期望 0

# 看软件 state 与硬件真实值的差异
mount -t debugfs none /sys/kernel/debug
grep -A6 'CRTC:.*pipe A' /sys/kernel/debug/dri/1/i915_display_info

# 确认 cmdline 干净
cat /proc/cmdline | tr ' ' '\n' | grep -E 'nomodeset|init='   # 期望无输出

# 确认补丁 quirk 生效
dmesg | grep 'Huawei DRR-WXX'
#   adopting firmware DCS backlight state
#   preserving firmware DSC state during initial commit
#   forcing periodic command mode
#   accepting inherited DSI pipe state
```
