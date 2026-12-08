# i915 DSI 补丁适配评估（DRR-WXX / AOS 7.3.4）

日期：2026-12-05
方法：**上网查权威一手资料 + 本地实做验证**，不再靠推理。

## 1. 权威来源（已实地抓取）

| 来源 | URL | 价值 |
|---|---|---|
| muyuawa/matebook-e-2023-linux | https://github.com/muyuawa/matebook-e-2023-linux | 针对本机型 DRR-WXX 的实测补丁集，最新 commit 3 个月前，README 双语 |
| 复现验证记录 | `docs/verification.md`（仓库内） | 2026-08-24 在全新 v7.2 源码树验证，i915 `srcversion=BA91A367462169BB3F5A083` |
| 显示补丁 | `patches/v7.2/0001-drm-i915-dsi-preserve-firmware-display-state-on-Huaw.patch` | 5 文件、~220 行新增，核心 quirk |
| 上游 i915 issue #12045 | gitlab.freedesktop.org/drm/i915/kernel/-/issues/12045 | Anubis 反爬挡住，未能直读；但补丁代码本身已足以坐实根因 |

> 注：Google 搜索触发 reCAPTCHA、Bing 返回被污染结果（六合彩）、GitLab 被 Anubis 拦截；
> 最终用浏览器打开 GitHub + raw.githubusercontent 直读一手文件。

## 2. 根因（补丁代码直接坐实，不再是"推理"）

补丁引入 `huawei_drr_wxx_firmware_phy_quirk()`，匹配条件精确对应真机：
```c
alderlake_p && dual_link && is_cmd_mode && dsc.compression_enable
&& crtc_hdisplay == 2560 && crtc_vdisplay == 1600
```
即 **ADL-P + 双链路 DSI + command mode + DSC + 2560×1600 OLED**——正是真机这块屏。
补丁做的事：
1. 保留固件已建立的 DPHY 时序（固定 `0xc8608500`、t-init `0x0fa0`、timeout 固定值）；
2. 恢复 HTOTAL 为 `hactive+320`、强制 `VTOTAL=1666`（修 7.x 里 line-time 整数截断导致的
   vtotal 错算——这正是台账第 8 条记录的 4060/2720、1632/2000 那组错值）；
3. `intel_dsc_enable()` 覆盖 DSS_CTL1/2 后，重新 `configure_dual_link_mode()` 并清 `JOINER_ENABLE`；
4. 重新打开两个 port 的 Display On（`mipi_dsi_dcs_set_display_on`），补回 VBT 缺失的 DISPLAY_ON；
5. 强制 periodic command mode + post-DSC 触发 FRAME_UPDATE（修 TE/vblank 不触发导致的 flip timeout）；
6. `intel_crtc_check_fastset` / dpll / backlight / vdsc 配套。

结论：与我此前写进 known-issues 第 8 条的判断**方向一致**，现在有补丁源码作为实锤。

## 3. 关键问题：7.2 补丁能否套到 AOS 的 7.3.4？

**结论：能，且是干净套用，无需手工改码。**

验证过程（本地实做，可复现）：
```bash
# 取主线 v7.3 的 5 个 i915 源文件（.4 稳定版不改这些函数结构）
for f in icl_dsi.c intel_display.c intel_dpll_mgr.c \
         intel_dsi_dcs_backlight.c intel_vdsc.c; do
  curl -o drivers/gpu/drm/i915/display/$f \
    https://raw.githubusercontent.com/torvalds/linux/v7.3/drivers/gpu/drm/i915/display/$f
done
git init -q
git apply --check <0001-dsi.patch>   # → exit 0
git apply <0001-dsi.patch>           # → exit 0
```
结果：
- `git apply --check` = **0**（无冲突）
- `git apply` = **0**，5 个文件全部 `Applied ... cleanly`
- 仅 3 处小 offset（icl_dsi hunk12/13 各 +1 行、intel_display +58 行），git 自动处理
- 补丁核心逻辑落地 13 处 `huawei_drr_wxx`

### 2026-12-06 补充：在 7.3.4 真实上游分支复验（关闭"7.3.4 vs 7.3 待复验"）
- 纠正一个认知：Linux 主线**没有 v7.3.4 tag**（v7.3 之后直接 v7.4）；`7.3.4-200.fc44` 是
  Fedora 的版本号，对应上游 **stable `linux-7.3.y` 分支**。
- 从 `gregkh/linux` 的 `linux-7.3.y` 取 5 文件（v7.3 与 stable 7.3.y 比对：icl_dsi、
  intel_dsi_dcs_backlight、intel_vdsc 完全相同；intel_display +24/-6、intel_dpll_mgr +2/-1 有小改动）。
- **复验结果**：`git apply --check` = 0、`git apply` = 0，5 文件 +220/-14 全部落地，
  `huawei_drr_wxx_firmware_phy_quirk` 在 icl_dsi.c 落地 13 处。**补丁对 7.3.4（Fedora 44）同样干净适用。**
- 结论：正式编译前"用真机内核版本复验 apply"这一步已完成，无需再担心主线 vs Fedora 版本差异导致冲突。

## 4. 适用范围与风险

- **只针对显示**：补丁 0001 是显示（i915），0002/0003 是音频（CX11970/FS2119），
  与"黑屏"无关，本次不纳入。
- **已知限制（上游 README 明列）**：DPMS 熄屏不可恢复、suspend/resume 后 OLED 黑屏。
  → 必须在桌面禁用自动关屏/休眠（AOS 侧需确认 sway 空闲配置）。
- **验证环境差异**：上游在 Ubuntu v7.2 + KDE 验证；AOS 是 Fedora 44 + 7.3.4 + Sway。
  补丁是内核模块层，与桌面环境无关，但需在真机实测确认。
- **7.3.4 vs 7.3**：本评估用主线 tag v7.3；7.3.4 为稳定维护版，通常只合 bugfix。
  建议正式编译前用真机内核 headers 版本再跑一次 `git apply --check`（成本极低）。

## 5. 建议的下一步（按风险递增）

1. **准备构建环境**（低风险）：在构建机拉 v7.3.4 源码 + AOS 内核 config，
   打补丁后用 `git apply --check` 复核（预计同样干净）。
2. **编译 i915 模块**（中风险）：`make M=drivers/gpu/drm/i915 modules`，
   产物 i915.ko 用 `modinfo` 核对 vermagic 与真机 7.3.4 匹配。
3. **真机灰度**（高风险，需用户在场）：保留已知good内核 + SSH 通道，
   把自定义 i915.ko 放到 updates 目录 + depmod，重启后从正常菜单进，
   检查 `dmesg | grep 'Huawei DRR-WXX'` 是否出现"restoring firmware DSI timings"。
4. **兜底**：内屏物理断电无法软件恢复——禁用自动熄屏/休眠，失败时走 rescue 菜单 + SSH 回退。

## 6. 状态

- [x] 上网拿到权威一手补丁与验证记录
- [x] 逐 hunk 验证 7.2 补丁在 7.3 源码干净套用
- [x] 确认根因与已知限制
- [ ] 用精确 7.3.4 headers 复核 apply
- [ ] 构建机试编译 i915.ko
- [ ] 真机灰度验证
