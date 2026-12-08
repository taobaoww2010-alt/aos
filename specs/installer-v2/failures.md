# AOS 安装引导 v2 失败原因档案

> 范围：`specs/installer-v2/` 对应实现的真机与 QEMU 验收失败。  
> 原则：只把有日志、代码或文件证据支持的结论记为“已确认”；猜测单独标注，不当作定论。  
> 状态：`已修复` / `待真机复测` / `已加固`。

## 真机与 Windows 端

### 1. Windows 无法启动，反复进入 AOS GRUB

- **现象**：Windows Boot Manager 存在，但选择 Windows 仍进入 AOS；调整 UEFI 顺序无效。
- **证据**：
  - `\EFI\Microsoft\Boot\bootmgfw.efi` 大小变为 `1036008`，与 shim 完全一致。
  - `bootmgfw.efi.aosbak` 大小为 `3087240`，是原 Windows 引导器。
  - Microsoft 目录中出现 `grubx64.efi`、`mmx64.efi`、`grub.cfg`。
- **根因**：Windows 引导器实体被替换成 shim，启动项名称仍叫 Windows Boot Manager，因此只改 BootOrder 无效。
- **修复**：
  - 从 `.aosbak` 还原原 `bootmgfw.efi`。
  - 将 AOS EFI 文件移出 Microsoft 目录并隔离。
  - 清理 AOS NVRAM 项，仅保留 Windows 和外设。
  - setup 的 `esp.tar.zst` 改为解到 `/run/aos-setup/esp-payload`，再按 `core::grub::esp_efi_files()` 白名单复制，禁止直接解包到 Windows ESP。
- **验证**：Windows 启动恢复；QEMU 正常安装与故障重入均断言整个 `EFI/Microsoft` 文件集合和 SHA256 不变。
- **状态**：已修复。

### 2. 安装向导点击“下一步”后永久未响应

- **现象**：下载完成后点击“下一步”，窗口标题变为 `(未响应)`，CPU 不再变化。
- **证据**：代码中 `on_next` 持有 `APP` 互斥锁时调用 `refresh_step()`，后者再次获取同一把 `std::sync::Mutex`。
- **根因**：同一线程重入非递归互斥锁，造成永久死锁。
- **修复**：`on_next`、`on_prev`、`WM_TIMER` 改为先释放锁、再刷新界面；任务完成时更新阶段文案，避免旧文案被轮询写回。
- **验证**：真机可进入第 2 步；Rust 测试 94 项通过。
- **状态**：已修复。

### 3. 第 2 步选择磁盘时程序崩溃

- **现象**：进入“选择磁盘”后窗口直接退出。
- **证据**：Windows 事件日志两次 `aos-install.exe` 崩溃，故障模块 `USER32.dll`，异常 `0xc0000005 → 0xc000041d`；崩溃发生在填充磁盘列表路径。
- **根因**：该机型 USER32 在磁盘列表消息路径上触发访问冲突；单磁盘场景不需要复杂 LISTBOX 交互。
- **修复**：单磁盘改为纯文本展示，不调用 LISTBOX 填充/选择消息；空列表增加中文提示。
- **验证**：真机第 2 步正常显示磁盘 0，窗口响应正常。
- **状态**：已修复。

### 4. 第 5 步看不到确认勾选框

- **现象**：用户看不到“我确认并同意执行”，“下一步”一直禁用。
- **证据**：确认按钮创建时使用 `WS_CHILD`，没有 `WS_VISIBLE`；`EnableWindow` 只改变可用状态，不会显示隐藏控件。
- **根因**：界面控件可见性处理错误。
- **修复**：按步骤显式 `ShowWindow` 显示/隐藏勾选框；按钮文案改为“执行写入”，未勾选时禁用。
- **验证**：真机第 5 步勾选框可见，可进入第 6 步。
- **状态**：已修复。

### 5. 重启后内屏黑屏，AOS setup 未执行

- **现象**：Windows 端显示安装引导完成，重启后内屏黑屏；AOSBOOT/AOSROOT 未创建，说明 setup 未进入分区步骤。
- **证据**：
  - 从 AOSSTAGE 只读导出 `/var/log/journal/bea65ac616a94c57a79165285cca39c2/system.journal`。
  - 内核日志：`i915/adlp_dmc.bin`、`i915/adlp_guc_70.bin` 等固件全部加载失败。
  - 随后 `GPU wedged`，内屏 `DSI-1` 多次 `flip_done timed out`。
  - 暂存镜像 `/usr/lib/firmware` 存在，但完全没有 `i915/` 目录。
- **根因**：Fedora 44 将 Intel GPU 固件从 `linux-firmware` 拆到独立包 `intel-gpu-firmware`；旧暂存根只装了 `linux-firmware`，导致 Alder Lake DMC/GuC 固件缺失。
- **修复**：
  - `os/packages/base.list` 增加 `intel-gpu-firmware`。
  - `build/build-staging.sh` 暂存根显式安装该包。
  - `os/Containerfile`、`build/build-root-image.sh`、`build/verify-image.sh`、`build/test-installer-v2.sh` 增加 `adlp_dmc.bin.xz` 与 `adlp_guc_70.bin.xz` 断言。
- **验证**：Rust 94 项测试通过；镜像重建与真机复测进行中。
- **状态**：待真机复测。

### 6. 安装完成后“立即重启”按钮不可见

- **现象**：第 7 步显示完成，但画面只有禁用的“上一步/下一步/取消”。
- **证据**：重启按钮创建时未带 `WS_VISIBLE`，完成步骤只调用了 `EnableWindow`。
- **根因**：与确认勾选框同类，隐藏控件未通过 `ShowWindow` 显示。
- **修复**：`STEP_DONE` 显示重启按钮并隐藏“下一步”。
- **验证**：待新版安装器真机复测。
- **状态**：已修复，待复测。

### 7. AOS NVRAM 启动项未写入

- **现象**：Windows 端完成后 `bcdedit /enum firmware` 只有 Windows 和外设，没有 AOS Setup。
- **证据**：安装器 `install_boot_vars` 失败被按“尽力而为”忽略；ESP fallback 文件已正确写入。
- **根因**：固件环境变量写入失败，具体 Win32 错误未持久化到 UI 日志。
- **修复**：
  - 现场通过 `bcdedit /copy {bootmgr}` 新建 AOS Setup 项，指向 `F:\EFI\BOOT\BOOTX64.EFI`，设置一次性 `bootsequence`。
  - 后续需把 NVRAM 写入结果持久化到安装日志，避免静默失败。
- **验证**：一次性启动项成功引导 AOSSTAGE。
- **状态**：现场已绕过，日志增强待做。

## 构建机

### 8. DNF 元数据 zchunk 校验失败

- **现象**：重建系统镜像时失败：`updateinfo.xml.zck: Unable to read zchunk lead`。
- **证据**：基础镜像仓库元数据下载后校验失败；`--refresh` 仍读取损坏的 zchunk。
- **根因**：构建机当前镜像源返回的 zchunk 元数据损坏。
- **修复**：在 Containerfile 中设置 `zchunk=False`，改用非 zchunk 元数据；暂存根 dnf 也加 `--setopt=zchunk=False`。
- **验证**：元数据可正常下载，镜像构建继续。
- **状态**：已绕过。

## QEMU 自动化验收修复

### 9. 暂存根缺 libinput 运行时库

- **现象**：setup GUI 启动失败。
- **根因**：构建期 NEEDED 自检发现暂存根缺少 `libinput` 运行时库。
- **修复**：暂存根补装 `libinput`，并保留构建期动态依赖自检。
- **状态**：已修复。

### 10. `sfdisk --json` 解析结构错误

- **现象**：分区规划读取失败。
- **根因**：解析逻辑与 `sfdisk --json` 实际输出结构不匹配。
- **修复**：按真实 JSON 结构解析分区表。
- **状态**：已修复。

### 11. 暂存分区相对链接解析错误

- **现象**：setup 找不到暂存分区设备。
- **根因**：`/dev/disk/by-label/AOSSTAGE` 相对链接解析路径处理错误。
- **修复**：使用正确的绝对设备路径解析。
- **状态**：已修复。

### 12. `getty@tty1` 抢终端

- **现象**：setup 输入被 getty 抢占或界面异常。
- **根因**：getty 与 setup 同时占用 `tty1`，触发 `vhangup`。
- **修复**：setup 服务与 getty 协调，避免争抢同一终端。
- **状态**：已修复。

### 13. chroot 缺 `/dev`、`/proc`、`/sys`

- **现象**：首启配置在 chroot 内失败。
- **根因**：chroot 到 ostree deployment 后缺少运行时挂载。
- **修复**：正确绑定 `/dev`、`/proc`、`/sys`，退出时安全卸载。
- **状态**：已修复。

### 14. `firewall-cmd` 需要 D-Bus

- **现象**：首启放行 SSH 失败。
- **根因**：安装环境没有运行 D-Bus，`firewall-cmd` 无法工作。
- **修复**：改用 `firewall-offline-cmd`。
- **状态**：已修复。

### 15. ESP 整包解压冲掉暂存引导

- **现象**：setup 重入时暂存 GRUB 配置被旧载荷覆盖。
- **根因**：`esp.tar.zst` 直接解到已挂载 ESP，覆盖当前暂存 `grub.cfg`。
- **修复**：改为临时目录解包 + 白名单复制；故障重入测试验证暂存引导仍可回到 setup。
- **状态**：已修复。

### 16. `esp_efi_files` 自拷把 EFI 写成 0 字节

- **现象**：ESP 中部分 EFI 文件为空。
- **根因**：源路径与目标路径相同，`fs::copy` 自拷截断文件。
- **修复**：增加源/目标相同保护，跳过自拷。
- **状态**：已修复。

### 17. BLS 缺 `load_video` 定义

- **现象**：GRUB 加载 BLS 菜单时报错。
- **根因**：生成的 BLS 引导配置缺少视频模块定义。
- **修复**：BLS 生成逻辑补充 `load_video`。
- **状态**：已修复。

### 18. LUKS 已打开时 `growpart` 失败

- **现象**：吸收暂存空间、扩容根分区失败。
- **根因**：LUKS 映射设备已打开，`growpart` 无法调整底层分区。
- **修复**：改用 `sfdisk -N` + `partx -u` 在线调整分区表。
- **状态**：已修复。

## 证据保留建议

- 真机 setup 日志优先读取：AOSSTAGE 上的 `/var/log/journal/<machine-id>/system.journal`。
- Windows 崩溃证据：`%LOCALAPPDATA%\CrashDumps`、Windows Application 事件日志。
- EFI 故障证据：文件大小、SHA256、`.aosbak` 备份、NVRAM 项，不能只看启动项名称。
- 每轮真机测试前先确认 Windows ESP 字节级不变，再继续 AOS 侧排查。
