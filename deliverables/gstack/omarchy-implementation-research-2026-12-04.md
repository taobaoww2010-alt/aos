# Omarchy 是如何实现的 —— 源码级研究（2026-12-04）

> 研究方法：用 REA 的浏览器连接器抓取 omarchy.org 官网与 GitHub 仓库页面，浅克隆 `omacom/omarchy`（quattro 分支，4.x）源码到 `/tmp/omarchy-src` 精读。本文结论均有源码或官方文档支撑。

## 0. 一句话结论

Omarchy **不是一个单体安装器**，而是一套「ISO 构建器 + 两个 Arch 包 + 首启状态机 + 多仓库」的工程体系。它本质上是一个高度工程化的 Arch Linux dotfiles/配置发行版（仓库 54.7% 是 Shell），DHH 的核心理念是 omakase（厨师套餐）：默认帮你选好调好，但一切都可以改。3.1k issues、4.4k PR、8,886 commits、723 贡献者，说明这早已是团队协作的成熟项目，不只是个人 dotfiles。

---

## 1. 仓库分工（关键：安装器不在主仓库）

主仓库 `omacom/omarchy` 只是配置层。真正的『装机动作』分散在几个独立仓库：

| 仓库 | 职责 |
|------|------|
| **omarchy-iso** | ISO 构建器（`omarchy-iso-make`），负责分区、LUKS、pacstrap 装系统、写引导 —— 这是真正的"安装器" |
| **omarchy 主仓库** | 运行时脚本 `bin/`、安装/收尾脚本 `install/`、迁移、主题、Quickshell 桌面 `shell/` |
| **omarchy-pkgs** | 所有 PKGBUILD（两个 Arch 包 + keyring + nvim）|
| **omarchy-site** | omarchy.org 网站（Astro 构建，Cloudflare 托管）|
| **omarchy-mac-installer** | Apple Silicon 原生安装器（从 macOS 装，无需 U 盘）|
| **omarchy-local-ai / themes-\*** | 本地模型引擎、主题背景/片头/循环素材 |

主仓库把自己打成**两个 Arch 包**，这个切分很讲究：
- **`omarchy-settings`**：必须在 `useradd -m` 和 bootloader 安装**之前**就位的东西 —— `/etc/skel/**`、`/etc/` drop-in、`/usr/share` 系统文件、字体、plymouth 主题、**Limine/snapper 配置**。
- **`omarchy`**：运行时二进制 `bin/`、安装/收尾脚本 `install/`、migrations、themes、Quickshell 桌面。依赖 `omarchy-settings`。

---

## 2. 用户目录三层填充模型（dotfiles 的核心机制）

`docs/file-layout.md` 定义的三层，解决了"新用户 / 老用户 / 强制恢复"三种场景：

1. **Seed（种子）**：`omarchy-settings` 把静态默认放到 `/etc/skel/`，Arch 的 `useradd -m` 在建用户时复制进 `$HOME`。**这是唯一触碰全新用户家目录的机制**。
2. **Finalize（收尾）**：`omarchy-provision-user`（即 `omarchy finalize user`）每用户跑一次，处理 `/etc/skel` 做不了的事——需要 `$HOME` 展开、运行时 `$OMARCHY_PATH`、或需要探测系统状态的。
3. **Resync（重同步）**：`omarchy-reinstall-configs` 是显式、破坏性的命令，让老用户把配置强制恢复成出厂默认。

关键设计约束：`/etc/skel` **只在建用户时触发一次**，老用户拿新默认必须走 resync。

---

## 3. 首启 provisioning 状态机（最有工程价值的部分）

Omarchy 把"装机后还没完成的个性化"做成一个**可中断、可续跑、带 journal 的状态机**，这是它健壮性的核心：

- **延迟配置（deferred provisioning）**：给他人装机时，ISO 不替对方回答个人问题。ISO 留下 `/var/lib/omarchy/provisioning/pending` 标记，首启由 `omarchy-provision-owner.service` 在 tty1 弹出表单创建用户。**新机首次开机的人设的密码同时成为磁盘加密密码**。
- **LUKS 重密钥可续跑**：加密安装先用临时安装密钥加密，首启 owner 表单后 `luks-rekey.sh` 把密钥换成 owner 密码，每一步（phase、slot 号，绝不记密钥）写进 `/var/lib/omarchy/provisioning/luks-rekey.state`。只有临时密钥已开不了盘才算完成，然后删 journal。中断了下次开机会自动续。
- **硬件配置延迟到真机**：预装镜像（image）构建时不知道目标硬件，`omarchy-apply-hardware` 把每个硬件步骤排进 `/var/lib/omarchy/image/deferred-steps`，首启由 `omarchy-provision-hardware.service` 在 owner 表单和登录界面**之前**跑完，且**离线**跑（镜像自带所有包）。失败的步骤留在队列里下次开机重试。
- **镜像构建不共享密钥**：aarch64 镜像构建时生成自己的 pacman keyring，避免多台机器共用 master key。

---

## 4. 无人值守安装：cidata 卷标（cloud-init NoCloud）

这是 Omarchy 最巧妙的设计之一，和我们 AOS 的 `aos.*` 内核参数思路完全不同：

- ISO 检测是否有第二块卷标为 **`cidata`** 的盘（cloud-init 的 NoCloud 标签，所有虚拟化工具都认识）。
- 有则拷贝配置文件、**完全跳过向导**、装完自己重启；没有则走正常向导。**无需特殊 ISO、无需额外启动菜单项**。
- 配置文件就是向导自己会写的那些，最省事的获取方式是先交互装一次，把 `/root` 下写出的文件拷出来：
  - `user_configuration.json`（必需）：磁盘、hostname、时区、键盘
  - `user_credentials.json`（必需）：用户名 + 密码哈希（`openssl passwd -6`）
  - `authorized_keys`（可选）：SSH 公钥；有则自动配好、启用 sshd、开防火墙
  - `tailscale_authkey`（可选）：首启加入 tailnet
  - `user_encrypt_installation.txt`：`true` 表示配置带 disk_encryption 块
  - `defer-provisioning`（空文件）：代替 credentials，装完不写个人信息，首启再让使用者自己设（适合做镜像、盘上不带任何人的凭据）
- 典型用途：Proxmox / Packer 里做一次性开发环境，"开机走人，回头 SSH 进去"。
- 注意：加密的无人值守**不是完全无人值守**——首启仍要人输 LUKS 口令；且 `disk_encryption` 块里口令是明文，cidata 盘要当秘密对待。

构造 cidata：`genisoimage -output cidata.iso -volid cidata -joliet -rock cidata/`

---

## 5. 引导链：Limine → systemd-boot 的可回滚迁移（4.x 新特性）

这是本轮研究最重要的发现，跟我们 AOS 的华为引导问题直接相关：

- **历史上**：Omarchy 默认用 **Limine**（`limine-entry-tool`、`/etc/limine-entry-tool.d/*.conf`、内核参数写在 `KERNEL_CMDLINE[default]+="..."`）。官网 dual-boot 文档仍写 Limine + `limine-scan` 添加 Windows 项，菜单默认隐藏、1 秒后自动进 Omarchy，按任意键才出菜单；还有 Setup > Direct Boot 让固件跳过 Limine。
- **4.x（quattro 分支）**：正在迁移到 **systemd-boot**，且做成**带 trial/rollback 的安全切换**：
  - `omarchy-boot-backend` 判断当前引导器：读 `/var/lib/omarchy/boot/state` 的 phase（staged / trial / trial-failed / promoted / active）。
  - `omarchy-boot-switch` 做切换；trial 阶段固件仍从 Limine 启动，但 systemd-boot 已 staged 在旁边，两者都保持更新（--managed 返回两个）。失败可回退。
  - `omarchy-boot-cmdline set NAME PARAMS...` 把一组内核参数写成 drop-in 文件（Limine: `/etc/limine-entry-tool.d/NAME.conf`；systemd-boot: `/etc/cmdline.d/NAME.conf`），改完 `omarchy-boot-rebuild` 重建。
  - `omarchy-boot-partitions` 是引导分区发现的**单一可信源**：用 GPT 类型 GUID 严格识别 ESP（`c12a7328-...`）和 XBOOTLDR（`bc13c2ff-...`），交叉校验 fstab 与实时挂载，任何不确定就 **refuse 而非猜测**。支持"ESP 在 /efi + XBOOTLDR 在 /boot"的分裂布局（Windows 旁边 ESP 太小时）。
- **安全启动**：`install/omarchy-x86_64-only.packages` 里默认装 `omarchy-boot-secure`（x86_64）——即它默认处理 Secure Boot 信任链，而不是像老教程那样让用户关掉。

---

## 6. 安装介质与首次安装流程（从手册 + ISO 脚本反推）

1. 官网下 ISO → Rufus/Etcher/caligula 写 U 盘 → 从 U 盘启动。
2. 旧版要求 BIOS 关 Secure Boot/TPM；4.x 用 `omarchy-boot-secure` 默认处理。
3. 回答配置问题（语言、键盘、时区、hostname、用户、密码）→ 选盘。
4. 两种模式：**full-disk**（清空整盘）或 **free-space**（在空闲空间装，即与 Windows 双系统，需先关 BitLocker）。默认全盘 LUKS 加密。
5. ISO 在目标 chroot 里 pacstrap 装包 → 调 `omarchy-apply-system --install-user USER --first-install` 做 root 侧系统配置（并调用 `omarchy-apply-hardware`）→ 写引导 → 重启。
6. 首启：LUKS 解锁 → owner 表单（若延迟配置）→ 硬件 provisioning → boot 重建 → 登录。

**China edition**：安装器根据时区（中国大陆）自动切到中国版——用中国镜像、把被墙应用换成可用的并配好热键。`omarchy region set cn|global` 可切换。这一点对我们 AOS 的国内网络处理很有参考价值。

---

## 7. 与我们 AOS 项目的对照（可借鉴点）

| Omarchy 做法 | 我们 AOS 现状 | 借鉴价值 |
|---|---|---|
| **cidata 卷标注入无人值守配置** | 用 `aos.*` 内核参数（要手改 grub.cfg，且华为固件引导参数易丢） | 高：卷标方案不依赖内核命令行，规避我们反复踩的 GRUB 参数坑 |
| **引导分区 GUID 严格校验 + refuse 不猜** | 我们靠 label/UUID 找 AOSSTAGE/AOSBOOT，双分区时歧义 | 高：应引入类型 GUID + fstab/挂载交叉校验，不确定就报错 |
| **systemd-boot 切换带 trial/rollback phase** | 我们直接改 ESP grub.cfg/BootNext，华为固件忽略一次性引导 | 高：应给 AOS 加可回退的引导切换状态机，而非原地覆盖 |
| **首启 provisioning 状态机 + journal 可续跑** | 我们 setup 失败后无持久日志，只能反复重启猜 | 高：这正是我本次给 AOS 补 rescue + verify 断言想解决的问题 |
| **omarchy-settings 先于 useradd 就位** | 我们包与首启配置混在一起 | 中：拆分"用户创建前必须就位"与"运行时"两层 |
| **默认装 boot-secure 处理 Secure Boot** | 我们让用户关 Secure Boot | 中：长期应做签名信任链 |
| **China edition 由时区自动切换镜像/应用** | 我们有内网 164 源 + 公网兜底 | 中：可做成自动识别地区选源 |

---

## 8. 证据来源

- REA 浏览器场景抓取：omarchy.org 首页、dual-boot-install、unattended-installs；GitHub `omacom/omarchy` 仓库与 `install/`、`install/provisioning/`、`bin/` 目录。
- 源码精读：`/tmp/omarchy-src`（quattro 分支浅克隆）的 `docs/file-layout.md`、`bin/omarchy-boot-partitions`、`bin/omarchy-boot-cmdline`、`bin/omarchy-boot-backend`、`bin/omarchy-apply-system`、`install/provisioning/*`、`test/shell.d/format-drive-test.sh`。
- 官方手册：`manual/02-getting-started.md`、`50-dual-boot-install.md`、`51-unattended-installs.md`。
