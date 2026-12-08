# 已知问题台账

> 记录已确认但暂缓处理的问题。每条包含：现象、已查明的原因、回退或绕开方式。
> 状态：`待修` / `已修待验证` / `暂缓` / `不做`

---

## 1. HiDPI 下桌面只占左上四分之一（已修，2026-11-28）

**现象**：输出缩放为 2 倍时，`grim` 截图里内容只占 0..1279 × 0..799，其余纯黑；
看起来像「顶栏右侧的 vol 落在 44% 宽度处、舞台标签居中在 1/4 宽度处、底部状态栏整条黑」。

**真正原因**（11-28 量化确认，与最初的猜测不同）：合成上屏是对的，坏的是**截图回读链**。

- 1280×800 正好是输出的逻辑尺寸（2560/2 × 1600/2）；
- 截图里顶栏高 88px、底栏高 76px，都是逻辑值（44 / 38）的 2 倍 —— 元素确实按 scale 2 绘制了；
- 纯黑区没有任何清除色，说明离屏缓冲本身只有 1280×800。

调用链：`AosState::output_rect()`（`OutputEntry::size()` 已除缩放，返回 `Logical`）
→ `backend/drm.rs::render` 把它当 `Size<Physical>` 传给 `render::render_offscreen`
→ 离屏纹理按 1280×800 创建 → `screencopy::service` 再按 `state.output_size`
（物理 2560×1600）回读，越界部分是未定义内容（黑）。

**修复**：

- `render::physical_size()`：逻辑尺寸 × 输出缩放，单测覆盖 1 倍 / 2 倍 / 缺省；
- `backend/drm.rs` 截屏分支用 `output_scale()` 换算后再离屏渲染；
- `screencopy::service` 在帧缓冲小于请求区域时直接 `failed()`，不再静默出黑图。

**验证**：修复后 `grim` 非黑包围盒 0..2559 × 0..1599，顶栏 86px、底栏自 y=1524 起、
右侧副驾面板 1760..2528（30vw），与设计稿一致（`build/output/before.png` / `after.png`）。

**遗留**：`crate::scale::auto()` 仍按像素宽取 2 倍（`scale.rs`），字小/字大的观感问题可继续用
`AOS_SCALE=1|2|3` 或 `display.conf` 覆盖，不再是布局缺陷。

---

## 2. 合成器长时间运行后画面冻结（已修待验证）

**现象**：运行约 2.5 小时后完全停止重绘。杀窗口、切主题、切勿扰，日志全部确认处理成功，但截图 MD5 恒定不变。wayvnc 同时表现为全灰。

**原因**：`backend/drm.rs` 里每个输出的 `pending` 标志只由 page-flip 完成事件清除。simpledrm 上该事件会丢失，一旦丢失 `pending` 永远为真，输出就再也不出帧。

**修复**：
- `pending` 增加 500ms 超时兜底，超时判定事件丢失，清标志并 `reset_buffer_ages()` 重排一帧，同时打 warn。
- frame 回调从"渲染前"挪到"渲染后"。回调语义是"上一帧已上屏"，提前发会让客户端在帧还没画之前就再提交一帧，空转吃 CPU。

**验证方式**：重启后两次截图 MD5 不同即说明恢复实时刷新。长时间不冻结需要挂机观察。

---

## 3. i915 未加载，全靠 simpledrm 软件渲染（暂缓）

**现象**：`/sys/class/drm` 只有 `card0`，连接器名为 `Unknown`，合成器常驻约 6% CPU。

**原因**：`/proc/cmdline` 里带着 `nomodeset`（冷启动黑屏时的应急参数），i915 因此不加载，"跳过 simpledrm、启用 i915"的逻辑无从生效。

**处理方式**：需要改 GRUB 去掉 `nomodeset` 再试。风险高：之前去掉后会黑屏，得靠 GRUB 编辑行尾追加 `nomodeset` 应急恢复。

---

## 4. 每轮对话固定 7869 token 开销（待修）

**现象**：`aos-local/Bonsai-2-27B` 下问一句"只回答两个字"，输入 7830 token、总耗时 65 秒。

**原因**：全部走 OpenCode 的 agent 系统提示词，日常琐事（整理文件、查价、出图）不需要这套重循环。

**方向**：给小事一条轻量通道——短提示词、单轮工具调用，不走完整 agent 循环。参照抖音上那类"私人助理"演示，自定义小模型也能跑日常事务。

---

## 5. 产物出不了这台机器（待修）

**现象**：目前只有"产物即窗口"（HTML 开浏览器、视频开播放器、图片开查看器），没有外送通道。

**方向**：飞书机器人或局域网只读页面，成本很低。

---

## 6. 桌面图标层缺失（暂缓）

整理桌面、图标排齐这类任务缺少可操作的桌面图标层（现在只有壁纸）。要么补这一层，要么把任务定义成"整理 `~/Desktop` 并归类"，不承诺图标动画。

---

## 7. 改一次内核参数就把系统搞成 dracut emergency（已修待验证，2026-11-28）

**现象**：Windows 免 U 盘装完能启动；在装好的系统上跑一次 `rpm-ostree kargs` 再重启，就停在

```
ostree-prepare-root: Couldn't find spec file OSTree root
'/sysroot//ostree/boot.1/default/<csum>/0': No such file or directory
[FAILED] Failed to start ostree-prepare-root.service
```

**原因**：`engine.rs::render_esp_grub_cfg` 把安装那一刻的 `linux` / `initrd` 路径和
`ostree=.../0` 直接内联进 ESP 上的 GRUB 菜单。`rpm-ostree` 换部署后索引变成 `/1`、
旧条目被回收，菜单还指着 `/0`，GRUB 照旧传参，dracut 找不到就进 emergency。
升级、回滚同理——任何部署变更都会踩。

**修复**：菜单不再由安装器静态生成，改为启动时按 BLS 生成：

- ESP `EFI/{fedora,aos}/grub.cfg` 只做定位：`search --label AOSBOOT` → `configfile ($root)/grub2/aos.cfg`；
- `/boot/grub2/aos.cfg` 设 `blsdir=($root)/loader/entries` 后调 `blscfg`（签名版 grubx64.efi 内建）；
- `patch_bls` 写 BLS 时去掉 `linux /boot/`、`initrd /boot/` 前缀（GRUB 的 root 就是 /boot 分区本身，
  带前缀会去找 `($root)/boot/ostree`）；
- `validate_boot` 增加对引导壳和 `aos.cfg` 的断言。

**验证（构建机 QEMU + OVMF）**：按新逻辑拼盘（ESP + AOSBOOT + 13G 根镜像直写）后，GRUB 从 BLS
生成菜单，加载 19M 内核 + 114M initrd，pivot 到真实系统，systemd 正常起来，无 `out of memory`、
无 emergency；再把 BLS 里的 `/0` 改成 `/9` 重启，稳定复现 emergency 且报错路径正是 `/9`，
证明菜单确实跟着 BLS 走。

**遗留**：ostree 在**已安装系统**上重新部署时写出的 BLS 是否也不带 `/boot` 前缀，尚未实测
（镜像构建时 /boot 是普通目录，写出的带前缀；装机后 /boot 是独立分区，理论上不带）。
首次真机启动后用 `grep ^linux /boot/loader/entries/*.conf` 确认；若仍带前缀，需要一个
systemd oneshot 在部署后做同样的去前缀。

---

## 8. 12 代 Iris Xe + DSI 内屏：i915 起得来但画面不上屏（已修，2026-12-08）

**现象**：华为笔记本（`8086:46AA`，ADL-P，display 13.00 D0）装完重启黑屏，但系统活着、SSH 可登录。

**已查明**：不是驱动没加载——i915 已绑定，`card1-DSI-1` 为 `connected` 且 `enabled`。
坏在提交：`flip_done timed out` / `commit wait timed out` / `DSB 0 timed out waiting for idle`
每 10 秒一轮，画面从未真正上屏；首次 `intel_fbdev_set_par` 就报 pipe state mismatch
（expected htotal 4060 / vtotal 1632，found 2720 / 2000）。

**影响**：`nomodeset`（simpledrm 软件渲染）能出画面，但没有 KMS，合成器登录后立刻黑屏，
外接屏也没信号——第 3 条记的就是这个状态。所以这台机器上"安全图形"不是可用兜底。

**暂缓原因**：要一组组试 `i915.enable_dsb` / `enable_dc` / `enable_psr` / `disable_power_well`，
每组一次真机重启，代价高，未做。

**当前策略**：安装器不再把 live 的 `nomodeset` 带进系统（见第 10 条）；主菜单按 KMS 启动。
若某台机器 KMS 也黑屏，重启时在 GRUB 菜单选 `AOS rescue: safe graphics (nomodeset)`
即可进 simpledrm 软件渲染，选 `AOS rescue: text console` 可进纯文本控制台。

**真正根因（2026-12-05 上游查证，替换"调 i915 参数矩阵"的旧思路）**：
这不是 i915 没加载或参数没调好，而是上游 `icl_dsi.c` 在 **command-mode 双链路 DSI** 上的系统性缺陷，
对应 drm/i915 issue #12045（标题即 Huawei MateBook E / DRR-WXX，与本机型 8086:46aa 完全相同）。三条独立故障路径：

1. **line time 整数截断 + 双链路 htotal 半/全值不一致** → vtotal 算得比 vsync_end 还小 →
   `Invalid vsync_end value` / `crtc_vtotal mismatch`（就是本台账记的 4060/2720、1632/2000 那组）。
   上游 Jinman Ma 补丁（v2, 2026-08）改 64 位纳秒运算 + dual-link `link_htotal=htotal/2`，**未合入主线**；
   作者实测仍有撕裂/抖动、切 console 仍黑屏。
2. **DSC 在 command mode 被错误横向缩放**（`53693f02d80e` 引入）→ htotal 缩到 line_time=0 → 除零。
   上游 Ville Syrjälä 修复 `0b475e91ecc2` 已合入 7.0 并回填 6.6/6.12/6.18/6.19（CVE-2026-31767），
   但作者原话："doesn't actually make the display work, but kernel no longer explodes" —— **只止血、不点亮**。
3. **TE（Tearing Effect）引脚未配置**（`gen11_dsi_config_util_pin` 对含 PORT_B 的掩码一律跳过）
   → 双链路下 PORT_A 没配成 TE 输入 → vblank 中断永不触发 → **`flip_done timed out` 的直接原因**。
   Yu Zhang 3 补丁系列（2026-06，`Fixes: 963bbdb32b47`）修复，**未合入主线**。
另有第 4 条路径：VBT 的 `DISPLAY_OFF` 是 `LP 0x28 → 125ms → LP 0x10(Sleep In)`，
但无独立 DISPLAY_ON —— i915 标准 DPMS 把级联 DDIC（RM69380+RM692E6）打进 Sleep In 后无法可靠重建，
故"熄屏/切 console/挂起后再也点不亮"。

**结论：靠升级内核只会拿到第 2 条的止血补丁，仍点不亮；`enable_dsb/enable_dc/enable_psr/disable_power_well`
参数矩阵方向是错的**（它们改不了时序计算和 TE 配置）。可行的只有下游按机型补丁：

- `muyuawa/matebook-e-2023-linux`：v7.2 上 `0001-drm-i915-dsi-preserve-firmware-display-state-on-Huaw.patch`，
  以 override 模块方式装 i915。保留固件已建立的 DSI/DSC 管线，不重建。
- `northws/matebook-e-oled-fix`：在本机（DRR-WXX，7.2.0-070200-generic）加
  `0002-...-drr-wxx-oled-0023.patch`，在 DRM CRTC 层桥接 DPMS，软熄屏只发 LP 0x28/0x29，不进 Sleep In。
  2026-09-03 实测：DPMS on 后原样恢复、无 flip_done/vblank timeout，TE 计数持续增长。

**约束/风险**（2026-12-05 上网+实做更新）：补丁虽在 v7.2 验证，但**实测可直接干净套用到主线 v7.3**：
取 torvalds/linux tag v7.3 的 5 个 i915 源文件，`git apply --check` 与 `git apply` 均 exit 0、
5 文件全部 applied cleanly、仅 3 处小 offset（1/1/58 行）自动处理、13 处 quirk 落地。
说明 7.2→7.3 显示补丁无需手工改码；正式编译前用真机 7.3.4 headers 再复核一次 apply 即可。
详见 `deliverables/gstack/i915-dsi-adaptation-assessment-2026-12-05.md`。
内屏一旦物理断电无法可靠重新初始化，必须禁用自动关屏/休眠；必须保留可启动的备份内核 + SSH。
升级路径：等上游 #12045 的三组补丁合入后再评估，当前（2026-12）均未合入。

### 8.1 最终根因：合成器把 `inherited` 标志冲掉了（2026-12-08 真机坐实）

装上 `muyuawa` 补丁 + 7.2 内核后，**fbcon 阶段清晰、登录后全屏雪花**。分界点在合成器的首次提交。

补丁在 `intel_crtc_check_fastset()` 里加了这个分支（`0001-...preserve-firmware-display-state...patch`）：

```c
/*
 * Accept that difference only while adopting inherited firmware state.
 * Normal userspace modesets, DPMS and suspend/resume do not carry the
 * inherited flag and still use the normal checks.
 */
if ((old_crtc_state->inherited || new_crtc_state->inherited) && ...)
        new_crtc_state->uapi.mode_changed = false;
```

即：**只有 `inherited` 为真时**，i915 才接受固件留下的 pipe 时序（硬件 `htotal=2880`、DSC 单链路 1280）
与 DTD 重算值（`4060`、2560/2 streams）的差异，走 fastset 不重编程。

而 AOS 合成器原来写的是 `DrmDevice::new(fd, true)`。smithay 0.7 的 `disable_connectors=true`
会调用 `reset_state()`，把所有 connector 置为 disabled 并提交一次（`backend/drm/device/atomic.rs:154`），
**这一步把 `inherited` 标志清掉了**。于是合成器的首次提交被判为 full modeset，
DSC 被重配成 **1 个 stream、1280 宽（只有半屏有编码数据）**，另一半屏幕没有数据 → 全屏雪花。

真机证据（修复前）：

```
uapi:  mode="2560x1600": ... 2560 3560 3572 4060 ... 1632   ← 软件认为 4060/1632
dsc-dss: slice-count: 2, num_streams: 2                     ← 软件认为 2 streams
i915 *ERROR* mismatch in hw.pipe_mode.crtc_htotal (expected 4060, found 2880)
i915 *ERROR* mismatch in dsc.config.pic_width (expected 2560, found 1280)
i915 *ERROR* mismatch in dsc.slice_config.streams_per_pipe (expected 2, found 1)
i915 [drm] pipe state doesn't match!
```

**修复**：`compositor/crates/aos-comp/src/backend/drm.rs` 改成 `DrmDevice::new(fd, false)`，
保留内核当前 CRTC 状态，首次提交因 `mode_changed=false` 走 fastset，继承固件已配好的 dual-link DSC。
smithay 文档对该参数的说明也印证："`false` … will also prevent flickering of already turned on
connectors (assuming you won't change the resolution)"。

修复后真机结果：`mismatch in` 计数 **14 → 0**，`flip_done timed out` / `atomic commit failed` 均为 0，
`/proc/<pid>/exe → /var/lib/aos/aos-comp`，桌面完整显示（顶栏 / starmap / HUD / 状态栏全部正常）。

**配套加固**（同批入库）：
- `os/rootfs/etc/systemd/logind.conf.d/10-aos-no-suspend.conf`：合盖/挂起键/IdleAction 全 ignore
- `os/Containerfile`：`systemctl mask sleep.target suspend.target hibernate.target hybrid-sleep.target`
- `os/rootfs/etc/sysctl.d/99-aos-quiet-console.conf`：`kernel.printk = 3 4 1 3`
  （iwlwifi 漫游日志是 info 级，默认 loglevel=7 会把 tuigreet 登录框刷掉）
- `os/rootfs/etc/NetworkManager/conf.d/wifi-powersave-off.conf`：`wifi.powersave = 2`
  （`power_save=on` 导致 `missed beacons exceeds threshold` 反复断连 + console 刷屏）

**教训**：不要用 `ostree admin unlock --hotfix` 在真机上做临时替换。按 manpage，`--hotfix`
会 clone 当前 deployment，并把 overlay 挂载逻辑写进 initramfs 的 switchroot；重启后两个 BLS 条目
分别报 `Attempted to kill init! exitcode=0x00000100` 和 `VFS: Unable to mount root fs on
unknown-block(0,0)`（initramfs 损坏），只能回 Windows 重装。
正确做法是二进制放 `/var/lib/aos/`，用 systemd drop-in 覆盖 `ExecStart`，完全不动部署结构。

---

## 9. 并存安装装完重启又进安装器（已修，2026-11-29）

**现象**：Windows 免 U 盘安装走完，提示安装成功后重启，又回到 live 安装器；第二次运行时
报 `磁盘空闲空间只有 0.0 GiB`（因为上一次已经把 Windows 预留区用掉了）。

**原因**：`write_esp_grub` 只写了 `EFI/aos` 与 `EFI/fedora` 两份引导壳，漏了 `EFI/BOOT`。
并存安装时 `EFI/BOOT/grub.cfg` 还是 writer 写进去的 **live 安装器菜单**（`search --label AOSLIVE`），
而固件/GRUB 完全可能从 `\EFI\BOOT\BOOTX64.EFI` 加载并读同目录的 `grub.cfg`，
于是系统本身是装好的，但启动永远回到安装器。同类历史坑见第 7 条（都是"ESP 上的菜单不代表当前部署"）。

**修复**（三条不变式，改动都在 `installer/src/engine.rs`）：

1. `write_esp_grub` 同时写 `EFI/BOOT`、`EFI/aos`、`EFI/fedora`，三份内容完全一致（4 行桩）；
2. `validate_boot` 断言三份都在且都是有效桩，缺一份就判安装失败，不留"能装不能起"的系统；
3. 并存安装加幂等保护：磁盘上已存在 `AOSBOOT` 标签分区时明确报"已安装，请先删除旧的 AOS 分区"
   （`AOS_REINSTALL=1` 可强制），避免"二次安装吃掉预留区再报 0.0 GiB"。

另外：注册 AOS 固件项前先删掉所有同名旧项（`efi_remove_label`），`BootNext` 只做一次性切换。
`BootNext` 语义见 efibootmgr(8)，固件偏好 `\EFI\BOOT` 的已知问题见 RH Bug 995834。

**真机验证（321JN1024GB，2026-11-29）**：

- Windows 侧 `<windows-host>`，AOS 侧固定 `<device-host>`（`ssh aos@…`，口令见安装文档）；
- 装完首启：`aos-wifi` 已激活（Wi-Fi <ssid>）、`sshd active`、用户 `aos` 在 `wheel`；
- `lsblk`：`p1` ESP 200M、`p7` AOSBOOT 2G `/boot`、`p8` root 74G btrfs `/sysroot`，
  Windows 的 `p3/p5` 完好；临时 AOSLIVE 分区已被首启清理单元删除。

**排障入口**（不要再靠猜）：安装日志同时落在三处 —— `/var/log/aos-install.log`、
目标 ESP 根目录 `aos-install.log`、live 介质根目录 `aos-install.log`（live 分区会被 remount rw）。
装挂了直接把 ESP 挂到 Windows 上读日志即可。

---

## 10. 启动链重新梳理：装完重启即可用（已修，2026-11-29）

前几轮每次都在真机上手工改 GRUB 菜单才能起来。这批改动把「引导」变成安装器负责的不变式，
用户只做两件事：跑安装包、重启。

**写入的引导结构**（全部由 `installer/src/engine.rs` 生成/校验）：

1. ESP 上 `EFI/BOOT`、`EFI/aos`、`EFI/fedora` 三份 `grub.cfg` 完全相同，只有 4 行：
   按标签 `AOSBOOT`（退化为 UUID）找 `/boot`，转交 `/boot/grub2/aos.cfg`；
2. `aos.cfg` 里 `blscfg` 按当前 `loader/entries/*.conf` 生成主菜单，永远对应当前部署；
3. `aos.cfg` 末尾 `source aos-rescue.cfg`，提供两条固定自救项：
   `AOS rescue: safe graphics (nomodeset)`、`AOS rescue: text console (no desktop)`；
   内核路径取自当前 BLS，由 `aos-bootmenu.timer`（开机 15s）每次启动重写，升级/回滚不失效；
4. 安装末尾 `validate_boot` 按目标分区**实际文件**校验：三份引导壳、`/boot` 标签是 AOSBOOT、
   BLS 的 `kernel/initrd` 文件存在且不带 `/boot` 前缀、`root=UUID` 与本次根文件系统一致、
   加密时 `rd.luks.uuid` 存在、`fstab` 的 `/boot` UUID 正确、**BLS 里没有 `nomodeset`**、
   自救菜单与首启单元都在。任一条不成立安装直接失败，不再产出「能装不能起」的系统；
5. Wi-Fi 连接配置在安装时直接写进目标
   `/etc/NetworkManager/system-connections/aos-wifi.nmconnection`（0600），
   首启单元只做 `restorecon` 修正 SELinux 标签与 SSH 开关，不再依赖「首启之后再连接」的时序；
6. 首次开机 45s 后写 `aos-boot-report.txt` 到 ESP 根目录（同时留 `/var/log/`），
   内含 cmdline、DRM 设备、GPU 模块、失败单元、网络、部署、`aos-comp` 日志与 journal 尾巴。
   黑屏又没网时，把 ESP 挂到 Windows 上直接看这个文件，不需要 SSH。

**系统镜像**固定为 `127.0.0.1:5000/aos/os:1.1`（digest `sha256:f424f1d6…`，内核 7.3.4）。
`build-installer.sh` 出 ISO 前强制比对「载荷内核 == 指定镜像内核」，读不到内核或载荷缺内核都直接失败，
不再出现标称 7.3.4、实际打进 7.3.5 的包。

**验证（构建机 QEMU + OVMF，48G GPT 测试盘，2026-11-29）**：`build/test-bootstrap.sh`
`prepare → install → boot` 全流程通过；安装日志有 `Boot check passed`；装完首启用户 `amy` 建好、
`systemctl --failed` 为空、`aos-bootmenu` 成功重写自救菜单、ESP 上拿到 `aos-boot-report.txt`、
内核 7.3.4、cmdline 无 `nomodeset`。

**用户侧**：双击 `aos-install-full.exe` → 装完重启 → 进 AOS；换任何一台 Windows 机器同样流程，
不需要任何手工修引导。


---

## 11. SSH 起不来：chroot 生成的主机密钥无 SELinux 标签（已修，2026-12-05）

**现象**：AOS 装好后 22 端口 refused，`ssh amy@<IP>` 连不上；屏幕被 audit 日志刷屏。

**真因**（真机 audit + ls -lZ 实证）：安装器 `enable_ssh_cmds()` 在 chroot 里
`ssh-keygen -A` 生成 `/etc/ssh/ssh_host_*_key`，但这些文件**没有 SELinux 标签**
（`ls -lZ` 第三列为 `?`）。sshd 以 `system_u:system_r:sshd_t:s0` 运行，读密钥被拒：
```
audit: type=1400 avc: denied { read } for pid=1417 comm="sshd"
       name="ssh_host_rsa_key" dev="nvme0n1p8"
audit: type=1300 arch=c000003e syscall=257 success=no exit=-13
```
sshd 无限重启刷 audit，永远起不来。**与 i915 无关**。

**修复**（commit `d4a6272`）：`ssh-keygen -A` 后立即在 chroot 内执行
`restorecon -RF /etc/ssh`，给密钥打回 `sshd_key_t` 标签；缺工具时告警降级。
测试断言覆盖调用。106 项测试全过。

**真机临时修复**（无需重装）：`restorecon -RFv /etc/ssh && systemctl restart sshd`。

**教训**：任何在 chroot/installroot 里创建、安装后要被 SELinux 域读取的文件，
都必须 restorecon 或手工 setfilecon —— chroot 里的写操作不经过 SELinux 标签策略。
同类风险：Wi-Fi keyfile（NetworkManager 读，需 `nm_connection_t`）、owner.conf（firstboot 读）。

---

## 12. 2026-12-05 二次取证：三个"故障"其实是三件独立的事（重要，纠正前面判断）

通过 SSH 进系统内部取证（此时真机在 `.118`，账号 **amy** / 口令 **<password>**，
**系统里没有 aos 账号**），`/proc/cmdline` 与 greetd 日志把现象一次性拆开：

```
/boot/... vmlinuz-7.3.4 rw ostree=... root=UUID=0654fd19... nomodeset
  systemd.unit=multi-user.target console=tty0 enforcing=0
```

**12.1 当前不是"崩溃"，是启动进了救援菜单第二项（text console）**。
`systemd.unit=multi-user.target` → `graphical.target`/`greetd` 必然 inactive；
`nomodeset` → i915 不加载（`lsmod | grep i915` 为空，只有 simpledrm 软件帧缓冲）；
`enforcing=0` → SELinux 运行时 permissive。三者都是该菜单的**预期行为**，不是故障。
注意 BLS 正常菜单（`ostree-1.conf`）的 options 已无 nomodeset——安装器的 BLS 改写修复是生效的，
救援菜单参数来自 `aos-rescue.cfg`，两者不要混为一谈。
`enforcing=0` 不在 `rescue_cfg()` 生成的参数里，是本次手工注入 cmdline 临时加的。

**12.2 "登录界面循环"的直接原因是账号输错，不是 compositor 崩**。
greetd 日志明确：`auth could not identify password for [aos]` / `check pass; user unknown`。
用户按旧文档用 `aos` 登录，但本机唯一账号是 `amy`（`getent passwd` 只有 amy:1000）。
认证失败 → tuigreet 弹回，看起来像"登录后又回登录界面"。
另有 `greeter exited without creating a session`（正常菜单 KMS 路径下），
那才是 i915 DSI 黑屏的表现，与本次救援菜单启动无关。
**待办**：DEVELOPMENT.md 与真机账号不一致（文档写 aos，实际 amy），需统一。

**12.3 d4a6272 的 chroot restorecon 时机不对，标签问题未根治**。
真机 `ls -lZ /etc/ssh/ssh_host_*_key` 第三列仍全为 `?`，
`matchpathcon` 期望 `system_u:object_r:sshd_key_t:s0`；
密钥 mtime `22:43:56` 晚于安装阶段 → 首启才由 ssh-keygen.target 经 ostree 可写 `/etc`
（`/dev/nvme0n1p8 on /etc type btrfs (rw,seclabel)`）重新落位，chroot 阶段打的标签被覆盖/从未生效。
当前 SSH 能用完全靠 cmdline 的 `enforcing=0`；一旦从正常菜单（无 enforcing=0）启动，
22 端口会再次 refused。
**正确修法（已实现，commit b056658，待重建镜像后真机验证）**：把 restorecon 放到
**首启 systemd 单元**（/etc 已可写、sshd 启动前，`After=ssh-keygen.target Before=sshd.service`），
而不是 chroot 安装阶段。新增 `os/rootfs/usr/lib/systemd/system/aos-ssh-relabel.service`
并在 Containerfile 里 enable；以系统域执行 `restorecon -RF /etc/ssh`（用户域直跑会 Permission
denied，这正是 `systemd-run` 能成功、普通 shell 失败的原因）。每次启动幂等执行。
chroot 内 restorecon 降级为辅助保险。契约有 include_str! 单测守护。
**注意**：新单元随 os 镜像分发，必须重建镜像并重装才在真机生效；当前系统仍靠 `enforcing=0`。

**落地进展（16:40+）**：commit b056658 已精准同步到构建机 <builder-host>（5 文件，含新 unit）。
- ✅ os 镜像重建成功：tag `2.0-sshlabel`（e7a818bc24fd，8.43GB）。容器内实验：
  unit 文件完整、`/etc/systemd/system/multi-user.target.wants/aos-ssh-relabel.service` 软链正确、
  内核 7.3.4-200.fc44。22 步构建日志里 STEP 21 明确 `Created symlink ... aos-ssh-relabel.service`。
- ✅ payload 导出成功（18:28，images-sshlabel 独立目录）：
  `image_digest=sha256:1915c901...`、内核 7.3.4、root.img 9.1G→3.3G、SHA256SUMS -c 三项全 OK。
- ✅ staging 组装成功（19:23，7/7；`aos-stage.img.zst` sha `9bcee85b...` 4.1G、内核 7.3.4、
  SHA256SUMS -c 三项 OK）。途中遇 Fedora 44 updates 元数据 404 外部故障，
  build-staging.sh 步骤 3 加了 `--disablerepo='*updates*' --skip-unavailable` 降级（工作区改动，未入库）。
- ✅ 发布完成：`/var/www/chinese-cuisine-report/downloads/aos/staging/`（winboot 硬编码源），
  HTTP 三端点 200 / Content-Length 4329273455 / SHA256SUMS -c 全 OK；旧版备份 staging.bak-preshlabel。
  **SSH 修复代码→镜像→payload→staging→发布整链已打通。**
- **真机重装已发起（12-06）**：
  - winboot 写新 staging 成功（主镜像 4.03G SHA256 校验通过、ESP fallback 接管）。
  - 途中踩坑：winboot 下载 `esp.tar.zst` 404——**发布目录漏了该文件**（`dist/staging/` 本就不含它，
    但实际 winboot 需要从同一 URL 下载；旧发布目录里有是历史残留）。
    已从 `images-sshlabel/esp.tar.zst`（sha `a8ff715c...`）补到发布目录，HTTP 200。
    **教训：发布 staging 必须同时发布 esp.tar.zst，不能只 cp dist/staging 四件套。**
  - ESP grub.cfg 三份注入完整 aos.* 参数（LF-only CR=0 LF=6）：`aos.user=aos aos.password=<REDACTED>`、
    `aos.disk=/dev/nvme0n1 aos.net=wifi ... aos.ssh=1`，PARAMS_OK。
  - 已重启进 setup，等待无人值守安装完成（约 10-15 分钟）后 SSH 验证。
- **验证清单**（待执行）：`/etc/ssh` 密钥标签 `sshd_key_t`、sshd active、22 可连、账号 aos/aos、
  `getenforce` 应从正常菜单为 Enforcing（不再靠 enforcing=0）。
- **12-06 重装结果：卡住，待回 Windows 取证**。重启后 30+ 分钟：Windows(.102) 已下线、
  网络出现 `.119`（MAC `12:50:e5:6f:39:b` 随机私有地址）**仅 ICMP 通、无任何 TCP 服务**
  （22/5900/80 全闭），用户看屏幕是**黑屏**。两种可能未区分：
  ① setup 卡在 KMS 图形向导黑屏（aos.* 参数未生效）；
  ② 已装完进 AOS 正常菜单、i915 DSI 黑屏（known-issues #8，已知未修）+ sshd 在 Enforcing 下挂掉
  （relabel 单元未生效——若属实则本次修复需再排查）。
  **唯一可靠取证**：回 Windows 后只读挂 AOSSTAGE/AOSBOOT，读 `aos-setup-diag.log`
  （看 10 步 completed 到哪）、`owner.conf`、AOSBOOT 上的 boot report，区分①②。
  已请用户物理重启回 Windows（选 Windows Boot Manager）。

**补证（16:33 用户再发刷屏照片）**：当前 boot（16:11 起）journal 里 AVC 计数 = 0、
sshd 自 16:11:08 持续 active、SSH 全程顺畅 → 照片是 enforcing=1 那几轮的历史画面，
非新故障。历史 boot -2 里 `no hostkeys available` 出现 **18 次**，与 `restart counter at 17`
吻合，确证刷屏根源就是 sshd 读不到密钥。另注：该系统未装 auditd（无 /var/log/audit、
无 ausearch/auditctl），AVC 是内核 printk 直打控制台，故 journal 里 grep 不到——
排查时不要因为没有 audit 日志就误判"没有问题"。
