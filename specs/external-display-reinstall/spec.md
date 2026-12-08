# 外接屏无信号：重建 OS 镜像并在真机重装部署

## 1. 目标

真机（华为 DRR-WXX，`aos@<device-host>`）外接屏「无信号」。要求不是改启动参数凑合，而是：

1. 把今天所有合成器/安装器改动重新整理、重新打包成新的 OS 镜像与安装载荷；
2. 用新镜像替换真机上正在运行的系统部署，重启验证外接屏；
3. 全程保留机器上的 Windows 分区与 NVMe 现有分区布局，不做整盘擦除。

## 2. 根因（已确认）

- 真机 `/proc/cmdline` 与 `/boot/loader/entries/ostree-1.conf` 带 `nomodeset`，`lsmod` 无 `i915`/`xe`。
- `/sys/class/drm/card0/device/uevent` 显示 `DRIVER=simple-framebuffer`，只有虚拟输出 `card0-Unknown-1`，HDMI/DP connector 未被枚举 → 外接屏无信号。
- `nomodeset` 的来源有两条：
  - 安装时 `installer/src/engine.rs::sanitize_options` 把 BLS 的 options 规范化（当前源码已过滤 `nomodeset`，见 engine.rs:535-558；真机上仍带，说明装机用的是旧安装器）；
  - `installer/writer/src/iso.rs` 的 Windows 写入器默认菜单仍带 `nomodeset`（live 用，不影响安装后系统）。
- 合成器侧缺陷：`is_software_drm` 未识别 `simple-framebuffer`、无输出热插拔重扫、第二屏无镜像层。

## 3. 本次纳入镜像的代码改动

| 文件 | 改动 |
|---|---|
| `compositor/crates/aos-comp/src/backend/drm.rs` | 新增 `rescan_outputs`（udev `Changed` 重扫 connector）；`is_software_drm` 识别 `simpledrm` 与 `simple-framebuffer`；connector 扫描/跳过 GPU 日志 |
| `compositor/crates/aos-comp/src/render.rs` | 新增 `mirrored_layer`，第二屏按主屏局部坐标镜像 Background/Bottom/Top |
| `compositor/crates/aos-comp/src/input.rs` | `layer_at` 支持镜像层命中换算；`usable_area` 改用 `effective_insets` |
| `compositor/crates/aos-comp/src/state.rs` | 新增 `effective_insets`（第二屏无自有 layer 时沿用主屏独占区） |
| `installer/src/engine.rs` | `sanitize_options` 过滤 `nomodeset`（装机后系统不再带） |

以上源码已同步到构建机 `<builder-user>@<builder-host>:~/aos`，`build-shell.sh` 全 workspace 构建通过（25 个二进制进 `build/shell/`）。

## 4. 构建与交付（已完成）

- 镜像：`127.0.0.1:5000/aos/os:0.1-20261128`（AOS 1.1，rolling），由 `SKIP_SHELL_BUILD=1 SKIP_OPENCODE_FETCH=1 PULL=0` 构建；
  注意 `build/sync-to-builder.sh` 的 `--delete` 会删掉构建机上的 `build/opencode/`，必须先跑 `build/fetch-opencode.sh`。
- 已 `podman push --tls-verify=false` 到构建机本地 registry（`<builder-host>:5000`），manifest digest `sha256:b71d155da7d1f0b8db8ecfa2ca953520c867dd5610152788b1282cbb2274d2da`。
- 真机新增 `/etc/containers/registries.conf.d/999-aos-builder.conf`，把 `<builder-host>:5000` 标为 insecure。

## 5. 真机「重装」方式（决策）

不采用整盘擦除式 ISO 安装：真机 `nvme0n1` 上 Windows（p1/p3/p4/p5）与 AOS（p7 `/boot`、p8 btrfs 根）共存，擦除会毁掉 Windows；且现场无 U 盘、只能 SSH 远程操作。

改为 bootc/ostree 的等价重装：**用新镜像整体替换系统部署**（`rpm-ostree rebase`），内核、驱动、合成器、安装器产物全部来自新镜像；`/var`（用户数据）与 Windows 分区不动；旧部署保留可回滚。

- 已完成：`rpm-ostree rebase ostree-unverified-registry:<builder-host>:5000/aos/os:0.1-20261128`，增量 layer 仅 377.7 MB，部署已 staging。
- 待做：重启（`systemctl reboot`），确认新部署为 booted。
- 启动参数：新部署若继承 `nomodeset`，用 `rpm-ostree kargs --delete=nomodeset` 清掉——这不是"调参数绕过问题"，而是删除旧安装器写进 BLS 的错误参数；新安装器（engine.rs 已过滤）产出的系统本就不会带。

## 6. 验证标准

1. `rpm-ostree status` 显示新部署 booted，版本 2026-11-28T09:47:54Z。
2. `/proc/cmdline` 无 `nomodeset`；`lsmod | grep -E '^(i915|xe)'` 有输出。
3. `/sys/class/drm/` 出现 `card0-eDP-1`、`card0-HDMI-A-1`/`card0-DP-*`；插上外屏后对应 `status` 为 `connected`。
4. `aos-comp` 日志出现 connector 扫描与第二屏镜像；外屏显示星图与顶栏。
5. 内建屏不黑屏；若 i915 起不来导致黑屏，SSH 仍可用，执行 `rpm-ostree rollback` 回滚。

## 7. 回滚

`rpm-ostree rollback && systemctl reboot`（旧部署仍在，无 LUKS，可远程重启）。

## 8. 未完成/阻塞

- `build-root-image.sh` / `build-installer.sh`（root.img.zst、boot.tar.zst、esp.tar.zst、aos-1.1.iso）需要构建机 rootful podman，构建机用户的 sudo 需要密码；当前会话没有该密码。物理重装用 ISO 需先补齐这步，或沿用 2026-11-22 的旧 ISO（旧 ISO 的安装器/合成器已过期，不推荐）。
