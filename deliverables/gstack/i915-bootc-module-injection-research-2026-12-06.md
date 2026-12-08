# i915 补丁模块在 bootc/ostree 系统上的持久注入方案（查证报告）

- 日期：2026-12-06
- 触发：用户要求"继续查" i915 图形的修复路径；按长期规则先上网查一手资料，不自己推理。
- 关联：`i915-dsi-adaptation-assessment-2026-12-05.md`（补丁适配结论：v7.2 补丁在 v7.3 干净套用）

## 0. 一句话结论

**在构建期（Containerfile）用精确 7.3.4-200.fc44 内核源码把打了 muyuawa 补丁的 i915.ko 编出来，
覆盖镜像内 `/usr/lib/modules/7.3.4-200.fc44.x86_64/kernel/drivers/gpu/drm/i915/i915.ko.xz`，
depmod 后随镜像分发** —— 这是官方/社区唯一认可的持久做法。
真机 Secure Boot 已关闭，i915 是模块（`CONFIG_DRM_I915=m`），因此**不需要 MOK 签名、不需要重编内核**，
这是最省事的一种情形。

## 1. 真机已确认的事实（2026-12-06 13:1x，SSH <lan-host>）

| 项 | 值 | 含义 |
|---|---|---|
| `CONFIG_DRM_I915` | `=m` | i915 是内核模块，可单独替换，不必重编 vmlinuz |
| 模块路径 | `/usr/lib/modules/7.3.4-200.fc44.x86_64/kernel/drivers/gpu/drm/i915/i915.ko.xz` | 目标覆盖点（压缩 .xz） |
| `modinfo i915` vermagic | `7.3.4-200.fc44.x86_64 SMP preempt mod_unload` | 补丁模块必须同版本编译，否则 vermagic 不匹配拒绝加载 |
| Secure Boot | `disabled`，`Platform is in Setup Mode` | 自定义 .ko 可直接加载，**无需 MOK 签名** |
| 当前加载状态 | i915 未加载 | 因在 rescue text console（nomodeset），符合预期 |

## 2. 上网查证的一手资料（关键来源）

1. **Red Hat《Integrating third-party drivers in image mode for RHEL》第 17 章**
   https://docs.redhat.com/en/documentation/Red_Hat_Enterprise_Linux/10/html/using_image_mode_for_rhel_to_build_deploy_and_manage_operating_systems/integrating-third-party-drivers-in-image-mode-for-rhel
   - 多阶段 Containerfile：builder 阶段装 gcc/kernel-devel 编译驱动，final 阶段只 COPY 产物（RPM/.ko），不残留工具链。
   - RPM 的 `%post` 跑 `depmod`；开机自动加载放 `/usr/lib/modules-load.d/`。
   - 校验：`ls /usr/lib/modules/$(uname -r)/extra/`、`modinfo`、`journalctl -b -k`。
2. **Red Hat 第 13 章 Managing bootc images（initramfs）**
   https://docs.redhat.com/es/documentation/Red_Hat_Enterprise_Linux/9/html/using_image_mode_for_rhel_to_build_deploy_and_manage_operating_systems/managing-rhel-bootc-images
   - initramfs 位于 `/usr/lib/modules/<kver>/initramfs.img`；dracut 必须**显式传内核版本**（`kver=$(cd /usr/lib/modules && echo *)`），否则抓"运行中内核"报错。
3. **andrew.dunn.dev — Kernel Modules as Multi-Stage Container Builds**
   https://andrew.dunn.dev/writing/multi-stage-kernel-modules
   - **builder 与 final 内核版本必须严格一致**（vermagic），基础镜像内核更新要 pin/降级回来。
   - 不可变系统上 DKMS 无意义（内核运行时不变），只会留 ~500MB 工具链。
4. **Margine handbook — Replacing the kernel in an atomic image**
   https://margine.dev/handbook/kernel
   - 换内核的坑：kernel-install 钩子要在容器里 stub、`/usr/lib/modules` 下只能有一个内核、initramfs 路径必须是 `initramfs.img`、dracut 必须 `--add ostree` + `--no-hostonly`、`ostree.linux` OCI label 要同步。
   - Secure Boot 章：MOK 自签 + `--mount=type=secret` 注入密钥、sbsign vmlinuz / sign-file 每个 .ko、`.ko.xz` 要先解压再签再压。
5. **Fedora Atomic Troubleshooting**
   https://doc.fedoraproject.org/en-US/fedora-sericea/troubleshooting/
   - 不支持 DKMS，推荐 kmod 包 + akmods；Secure Boot 下本地驱动要 mokutil 登记密钥。
6. **rpm-ostree man page**
   https://rockyman.org/9.8/rpm-ostree/man1/rpm-ostree.1.html
   - `usroverlay` = 仅本次启动有效的可写 /usr（开发调试用，重启即失）；
     `ostree admin unlock --hotfix` 重启保留但语义是 hotfix；
     `initramfs --enable` 客户端重生成 initramfs（拖慢每次升级）；
     `initramfs-etc --track` 轻量加 /etc 文件。

## 3. 方案排序（从优到劣）

| 方案 | 持久 | 适用 | 评价 |
|---|---|---|---|
| **A. 构建期把补丁 i915 烤进镜像** | ✅ 随 bootc upgrade | 本场景 | **首选**。Secure Boot 关闭，无需签名；精确 pin 内核版本 |
| B. 构建期换整个内核（含补丁） | ✅ | i915 是 builtin 时才需要 | 本场景 i915=m，无需走这条；且有 initramfs/ostree.linux 一堆坑 |
| C. 运行期 `usroverlay` 放 .ko | ❌ 重启即失 | 临时验证 | 只适合灰度试一次；Secure Boot 关闭时能加载 |
| D. `ostree admin unlock --hotfix` | ⚠️ 重启保留但升级失效 | 紧急 hotfix | 语义是救火，不持久 |
| E. `/etc` overlay + `rpm-ostree initramfs --enable` | ⚠️ 跨重启但每台漂移 | 无法重建镜像时 | 要配 initramfs 重生成，拖慢升级 |

## 4. 推荐实施路径（方案 A）

1. **在构建机准备源码**：克隆补丁仓库 `muyuawa/matebook-e-2023-linux`，取 v7.2 已验证补丁；
   用与真机完全一致的 `kernel-7.3.4-200.fc44.x86_64` 源码/headers（ Fedora 官方 kernel src RPM 或对应 git tag）。
2. **构建期编译 i915**：Containerfile 里 builder 阶段 `dnf install kernel-devel-7.3.4-200.fc44.x86_64 gcc make`，
   `make M=drivers/gpu/drm/i915`（带补丁后的源码树），产出 `i915.ko`，xz 压缩。
   - 关键：`CONFIG_DRM_I915=m`，只编 i915.ko，不动 vmlinuz；vermagic 必须与真机一致。
3. **覆盖进 final 镜像**：把 `i915.ko.xz` COPY 到 `/usr/lib/modules/7.3.4-200.fc44.x86_64/kernel/drivers/gpu/drm/i915/i915.ko.xz`，
   `depmod -a 7.3.4-200.fc44.x86_64`。
   - 因为只替换同路径同文件，**不需要改 initramfs**（模块本来就在 rootfs，非早期启动所需）。
   - 不需要 dracut 重生成，不需要 `--add ostree`（那是换内核才需要）。
4. **不出包前本地验证**：`modinfo i915` 看 vermagic + 补丁符号 `huawei_drr_wxx_firmware_phy_quirk` 是否编入；
   `bootc container lint`。
5. **构建机出 os 镜像 → payload → staging → 发布 → 真机 winboot 重装**（沿用 SSH 修复那套已打通的链路）。
6. **真机验证**：默认菜单（无 nomodeset）启动，SSH 上去 `lsmod | grep i915`、
   `dmesg | grep -i i915`、看内屏是否点亮；留 rescue 菜单作回退。

## 5. 风险与注意

- **内屏物理断电不可恢复**（评估报告的已知限制）：补丁版必须禁自动关屏/休眠，避免 DPMS 熄屏后点不亮。
- **vermagic 严格匹配**：必须用 7.3.4-200.fc44 的 headers 编译，任何版本偏差都会导致 `insmod: invalid module format`。
- **保留回退**：不要删 rescue text console 菜单；出问题可从救援菜单 SSH 进去回滚或重刷。
- **Secure Boot 现状**：当前 disabled，所以方案 A 不签名可行；若将来开启 Secure Boot，必须补 MOK 签名流程。
- **灰度建议**：可先用方案 C（`usroverlay` + 放 .ko）在真机上试一次，确认点亮后再走方案 A 烤进镜像，降低重建成本。

## 6. 待用户决策

- 先方案 C 灰度（快，重启即失）还是直接方案 A（构建镜像，持久）？
- 是否现在就在构建机克隆内核源码 + 补丁，开始编译验证？
