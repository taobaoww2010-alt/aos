# 安装引导程序 v2 任务清单

> 规格：specs/installer-v2/spec.md ｜ 旧码归档：reference/installer-v1/
> 状态图例：[ ] 待办 ｜ [~] 进行中 ｜ [x] 完成

## P0 设计契约（决定其他一切）

- [x] 暂存分区选型：构建期生成 ext4 文件系统镜像 aos-stage.img（内含 setup 根 + /live 内核 + /images 载荷三件套），winboot 用 ruzstd 流式解压直写分区，引导 `root=LABEL=AOSSTAGE rw` 直接挂载——砍掉 squashfs/overlay/NTFS 三层复杂度，GRUB ext2 模块原生可读
- [x] 引导接管顺序：winboot 先占 `\EFI\BOOT\BOOTX64.EFI`（shim+grubx64+暂存 grub.cfg）指向暂存 → setup 成功后替换为正式系统引导 → 失败重启自动重入暂存（天然可重入）
- [x] 载荷复用 build-root-image.sh 三件套：root.img.zst / boot.tar.zst / esp.tar.zst + SHA256SUMS + payload.json；新增 staging.json 清单（大小/SHA256/内核/root_min_bytes），winboot 与 setup 均不硬编码
- [x] 暂存镜像大小动态计算：内容实测大小 + ext4 元数据 10% + 1GB 余量（build-staging.sh 内计算并写入 staging.json）

## P1 core crate（安装逻辑唯一权威，纯逻辑 + 单测）

- [x] workspace 脚手架：installer/{Cargo.toml, core, setup, winboot}
- [x] model.rs：InstallPlan / StagingManifest / Account / Network / InstallMode 数据模型 + 校验
- [x] partition.rs：DiskInfo/sfdisk json 解析、Alongside 空闲区建区、整盘重建脚本、暂存吸收扩容、防误删 Recovery 校验、分区表重读
- [x] luks.rs：cryptsetup luksFormat/open/luksUUID 命令构造（口令走 stdin，去换行教训）
- [x] payload.rs：三件套校验与展开命令（zstd|dd、zstd|tar）
- [x] bls.rs：BLS 条目改写（rd.luks.uuid、root=UUID、nomodeset 过滤、/boot 前缀修正）
- [x] fstab.rs：/boot、/boot/efi、/var bind 条目生成
- [x] grub.rs：暂存 grub.cfg + 正式 grub.cfg（AOSBOOT search + blscfg）+ ESP 多路径写入清单
- [x] firstboot.rs：owner.conf、firstboot.done 清理、sshd 主机密钥、防火墙放行、NM Wi-Fi 连接文件
- [x] verify.rs：引导断言检查项（loader/配置/内核/initrd 存在性与一致性）
- [x] unattend.rs：/proc/cmdline aos.* 参数解析（v1 参数集兼容）+ InstallPlan 转换
- [x] cmd.rs：Cmd 命令描述类型（argv/stdin/note/pipeline），核心只构造不执行
- [x] cargo test 全绿（43 项）

## P2 setup crate（首启安装向导）

- [x] engine.rs：按 spec §4.2 执行序列编排 core 命令，进度事件流 + 日志环形缓冲（10 步序列 + mock executor 单测）
- [x] TUI：crossterm 向导（语言/时区→磁盘→加密→账户→网络/SSH→摘要→执行）
- [x] GUI：Slint linuxkms + DPI 缩放（像素宽度主判据），后端失败 exit(3) 回退 TUI（已改 build.rs+ui/main.slint 独立文件模式，对齐 v1 已验证惯例；164 release 编译通过，9.2MB 二进制）
- [x] launch 入口：GUI 优先、rc=3 回退、aos.disk= 存在直接无人值守（日志走 ttyS0 + /run/aos-setup/install.log）
- [x] systemd 单元：aos-setup.service（ConditionPathExists=/dev/disk/by-label/AOSSTAGE，装完删暂存自然不再触发）
- [x] 可重入：状态文件 /run/aos-setup/state.json（计划指纹 + 步骤标记），失败点续跑/改计划安全重来
- [x] cargo test -p aos-setup 28 项全绿
- [x] 主线程修正：ESP grub.cfg 接管从 bootloader 步拆出为独立 takeover 步（verify 之后）——修复"断言失败时 ESP 已指向 AOSBOOT 无法重入 setup"的可重入漏洞；core::verify 新增 takeover_assertions（cfg 内容断言，取代接管前无意义存在性检查）；STEPS 10→11

## P3 winboot crate（Windows 端工具）

- [x] 下载器：多源（内网 164 优先/daoyi.xin 兜底）、断点续传、SHA256、清单来自 staging.json 不硬编码
- [x] 磁盘枚举：物理盘列表、系统盘标记、未分配空间检测、卷可压缩量查询（缺口明确展示）
- [x] 分区执行：末尾建暂存分区（diskpart）+ 预留未分配 gap、旧 AOS 残留清理（assert_deletable 类型校验，Recovery 拒删）
- [x] BitLocker：自动暂停（RebootCount=2）/状态展示/恢复
- [x] 暂存写入：ruzstd 流式解压 aos-stage.img.zst 直写分区偏移 + 端到端 SHA256（取代旧"文件投放"方案，对齐 P0 ext4 镜像契约）
- [x] 引导链：ESP 写 shim/BOOTX64.EFI + grub.cfg 双路径（清单取 core::grub）、NVRAM 项 + BootNext（尽力而为）、绝不碰 BCD
- [x] Win32 UI：原生向导（下载→磁盘→空间→BitLocker→摘要 diff→执行），仅系统 DLL（windows-sys），worker 线程 + 轮询
- [x] cargo check --target x86_64-pc-windows-gnu 通过（macOS 本机 check 验证，无需链接）
- [x] cargo test -p aos-winboot 23 项全绿（含伪造 Microsoft 引导条目的白名单排除断言）

## P4 构建与分发

- [x] build/build-staging.sh：ext4 暂存镜像组装（dnf --installroot 最小根 + 同款签名内核 + dracut + wl.ko/固件收集 + 三件套载荷 + 内嵌 /images/staging.json + dist 终版清单含 .zst 条目；大小=实测×1.1+1GiB 动态）
- [x] core 契约修正：staging_cfg 改 root=LABEL=AOSSTAGE rw 直接挂载（消灭 live 工具链）；ESP_GUID 修正为真实值
- [x] build-installer.sh 适配新目录（v1 安装器构建段改从 reference/installer-v1/ 取源码，与 v2 installer/ 工作区解耦；旧 ISO 路径保留至 v1 归档失效）
- [x] sync-to-builder.sh 排除项确认（补 installer/target/、dist/）
- [x] 164 上全量构建通过（暂存镜像 img 6315MiB，SHA256SUMS 校验通过；aos-setup 随镜像内置）

## P5 自动化验收（164，QEMU + OVMF）

- [x] test-installer-v2.sh：无人值守端到端脚本（prepare/install/boot/verify/fault/all 子命令，qemu-nbd 注入 + 串口断言 + QMP 关机）
- [x] 断言项脚本化：fallback 引导、BLS rd.luks.uuid/无 nomodeset、LUKS 解锁进 greetd、owner.conf/firstboot.done、暂存已删且根已扩容、Windows 分区字节级不变
- [x] 故障注入脚本化：载荷展开中 kill → 重入续跑 + Windows 完好
- [x] 164 实际执行通过（happy path：install → verify-preboot → boot → verify 全绿；fault：19 项全 PASS）
- [x] 本轮修复的真实缺陷（均已在 164 端到端验证）：暂存根缺 libinput 运行时库（含构建期 NEEDED 自检）、sfdisk --json 解析结构、暂存分区相对链接解析、getty@tty1 vhangup 抢终端、chroot 缺 /dev/proc/sys、firewall-cmd 需 D-Bus（改 firewall-offline-cmd）、ESP 解包冲掉暂存引导（可重入）、esp_efi_files 自拷把 EFI 写成 0 字节、BLS 缺 load_video 定义、growpart 在 LUKS 已开时失败（改 sfdisk -N + partx -u）
- [x] 测试脚本健壮性：AOS_SETUP_BIN 自动注入、串口改 chardev socket、失败即秒杀、nbd 断开等进程退出、verify-preboot 时机拆分
- [x] Windows ESP 保护加固：setup 将 esp.tar.zst 解到 `/run/aos-setup/esp-payload`，仅按 core 白名单复制；新增 Microsoft 目录全文件 SHA256 快照、伪造载荷覆盖回归、故障中断不变断言；164 正常安装 14 项、故障重入 22 项全 PASS
- [x] 修复包重建发布：暂存镜像内 setup 与测试二进制哈希一致，`aos-install.exe` 已更新内网发布目录，并在 Windows 上完成下载与 `--help` 冒烟验证
- [~] 真机 setup 黑屏根因修复：从 AOSSTAGE 持久化 journal 确认暂存镜像缺 `intel-gpu-firmware`，i915 加载 `adlp_dmc`/`adlp_guc` 失败并 GPU wedged，内屏 DSI 持续超时；已补系统镜像、暂存根和根镜像构建断言，待重建与真机复测
- [x] 真机故障修复：向导点击「下一步」后窗口 `(未响应)` —— `on_next`/`on_prev`/`WM_TIMER` 在持有 `APP` 锁时调用 `refresh_step()`，同线程重入 `std::sync::Mutex` 永久阻塞；已改为作用域内迁移状态后再刷新，并在完成时覆盖阶段文案，避免一直显示「解出引导文件」
- [~] 真机：华为笔记本（winboot 已跑通，setup 无人值守验收中）
  - winboot 真机趟平并修复（164 容器交叉编译 x86_64-pc-windows-gnu）：①`--cli` 出错走 MessageBoxW，SSH/服务会话无人点确定永久挂死（改 stderr 输出）；②尾部重启确认在非交互 stdin 下挂死（`--yes` 未带 `--reboot` 时不再询问）；③preflight 脚本是普通字符串却用 `{{`/`}}` 转义，PowerShell 解析成未执行脚本块、UEFI/GPT 检测恒为 0（改单括号）；④Win11 26100 移除 `Get-PartitionAccessPath`（改 `Get-Partition | Get-Volume` 的 `.Path` 卷 GUID 路径）；⑤NVRAM 写 BootNext 报 Win32 87 但启动项与 displayorder 实际已生效（fallback 接管验证通过）
  - 164 web 根补发 esp.tar.zst（初次只拷了三件套中的两件套）
  - 磁盘实况：Disk 0（321JN1024GB 1TB GPT，NVMe/SCSI）；p6/p7 经 GPT 名称+类型 GUID 核实为旧 AOS 残留（AOSBOOT 2GiB / AOSROOT 103GiB，非华为恢复区），winboot 清理后剩余空间已足够，**无需压缩任何 Windows 卷**
  - 无人值守参数经 ESP 暂存 grub.cfg 注入（`aos.disk=/dev/nvme0n1` 等，setup 接管后随 cfg 替换自然消失）
- [ ] 真机：Intel Xe 核显机型（待用户配合）
- [ ] 真机：MacBook Air 2015 Boot Camp 路径（待用户配合）

## P6 收尾

- [x] docs/install.md 更新为 v2 流程（Windows 免 U 盘 v2 主路径 + 首启 setup 向导六步/11 执行步；U 盘 ISO 标注为 v1 保留路径）
- [x] build/verify-image.sh 增加 setup 组件校验（挂载 aos-stage.img 断言 LABEL/aos-setup//live/载荷三件套哈希/内核同源/单元 enable/wl.ko；无镜像或非 root 时跳过）——164 实跑 18 项全 ok
- [x] verify-image.sh 两处既有缺陷修复：①「输入法与语言」段缺换行导致 `ime_home` 赋值被拼进 echo，输入法断言必然失败；②系统镜像断言失败时提前 `exit`，P6 的暂存包校验段永不可达（改为捕获 rc 继续跑、末尾合并返回码）；③wants 下绝对路径软链在宿主侧悬空，`-e` 判断恒假（改 `-L || -e`），曾误报 aos-setup/seatd/NetworkManager 未 enable
- [x] 旧 build-installer.sh 中 v1 安装器构建段移除（改为归档源码路径，见 P4 项）

## 遗留（非 v2 安装器范围）

- [ ] 系统镜像缺 go/rustc/cargo（verify-image.sh 报 MISSING，属 build-root-image.sh 的 aos-dev 工具链，与安装链路无关）
