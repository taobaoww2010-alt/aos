# AOS 真机严格链刷盘授权门 — 2026-12-21

## 0. 状态口径（先读这段）

真机 `192.0.2.113`（华为 MateBook E 2023 / DRR-WXX，账号 `aos`）已于 2026-12-21 上线并 SSH 可达。本轮完成**只读盘点**，证据见 `build/real-machine/evidence/2026-12-21/baseline-oldstack/`（`REALMACHINE-RAW.txt` + `RESULTS.txt` + `EVIDENCE.SHA256SUMS`）。

| 项 | 状态 | 说明 |
|---|---|---|
| 真机 SSH 可达 | ✅ 已做实 | `aos@192.0.2.113`，sudo 可用（wheel 组），Wi-Fi `wlp0s20f3` 已关联 SSID `803` |
| 真机硬件身份（G6 硬件侧） | ✅ 已做实 | GPU `8086:46aa` + i915 驱动 + `card1-DSI-1` 内屏；Wi-Fi `8086:51f0` = Intel AX211 160MHz + `iwlwifi` 固件 `so-a0-gf-a0-89.ucode` |
| 真机 Wi-Fi 数据面（原 P6 真机边界） | ✅ 已做实 | DHCP 租约 `192.0.2.113/24`、默认路由、`ping 网关/构建机` 均 0% 丢包 —— 这是 QEMU hwsim 拿不到的真机数据面 |
| 真机 BTF/BPF 运行时 | ✅ 已做实（旧栈） | `/sys/kernel/btf/vmlinux` 存在、bpffs + cgroup2 已挂载；systemd 259 编译含 `+BPF_FRAMEWORK +BTF` |
| 6.18.67 内核 bundle 暂存 | ✅ 已做实（暂存，未引导） | `/var/home/aos/aos-incoming/aos-kernel-bundle{,-v2,-v3}/bzImage`，`6.18.67 (builder@builder)` #1/#2/#3，含 i915 DSI patch + AX211 固件 + wpa 2.12.2 + initramfs |
| **P8 严格链真机门（G1–G8）** | 🔴 未做 —— **需用户授权** | 当前引导栈 ≠ 严格链产物；切换需写盘/改启动顺序，属高风险授权门，本轮未执行 |

**本文件不是"真机绿"声明。** 它记录：真机上哪些事实已坐实、哪些严格链门仍被授权门挡住、放行后会做什么。

---

## 1. 关键发现：真机当前跑的不是 P8 严格链产物

一手证据（`REALMACHINE-RAW.txt`）：

| 维度 | 真机当前引导栈 | P8 严格链目标 | 是否一致 |
|---|---|---|---|
| 内核 | `7.2.15-200.fc44.x86_64`（Sun Nov 1 2026） | `6.18.67`（GCC 15.2.0 严格链，pass3 sysroot） | ❌ |
| systemd | `259.10-1.fc44`（+BPF_FRAMEWORK +BTF） | `255.7`（严格链重编，S5c） | ❌ |
| 引导器 | GRUB 2.12（无 boot counting） | systemd-boot 严格链重编 + boot counting + bless | ❌ |
| 根布局 | ostree（`AOSBOOT`/`AOSROOT`，btrfs `/sysroot`） | GPT 双 slot A/B（ext4，BLS 切换） | ❌ |
| 启动介质 | `BOOT_IMAGE=(hd0,gpt7)/ostree/.../vmlinuz-7.2.15` | ESP + `bzImage.efi`（EFI stub）从严格链路径加载 | ❌ |
| Secure Boot | disabled (setup) | 严格链签名/信任链（未验） | ❌ |

**结论**：真机在线 ≠ P8 严格链真机绿。`CI 绿 ≠ QEMU 绿 ≠ 严格链绿 ≠ 真机绿` 的纪律在此同样适用——不能把"旧栈真机 Wi-Fi 通"写成"P8 严格链真机门通过"。

---

## 2. 为什么切换严格链需要用户明确授权

按项目既定纪律与用户长期规则，以下操作属**高风险授权门**，不得自主执行：

1. **写盘**：把 6.18.67 严格链内核/initramfs/ESP 写入真机 NVMe（`nvme0n1p1` EFI 200M、`nvme0n1p7` boot 1G、`nvme0n1p8` sysroot 104G）。真机是双系统（p3/p4/p5 为 Windows NTFS），误写会破坏 Windows 分区。
2. **改启动顺序 / 引导器**：安装 systemd-boot 到 ESP、改 NVRAM `BootOrder`、生成 BLS 条目。 MateBook E 无串口，一旦起不来只能靠物理恢复。
3. **真机重启**：每次重启代价高，且引导失败无现场诊断通道（G8 未坐实）。

因此本轮**只做只读探测**，不触碰以上任何一项。

---

## 3. 一个待核实的桥接点：暂存 bundle 是否等于严格链产物

真机 `/var/home/aos/aos-incoming/aos-kernel-bundle-v3/bzImage` 是 `6.18.67 (builder@builder)` #3（Sat Dec 12 18:28:53 2026），带 `CONFIG_EFI_STUB=y`、`CONFIG_IWLWIFI=m`、`CONFIG_DRM_I915=m` 和 i915 DSI 补丁。但构建机上的严格链产物是 pass3 sysroot + GCC 15.2.0 编译。两者是否同一件，需对账：

- `.comment` 编译器戳：严格链应为 `GCC 15.2.0`（staged bundle 的 `.comment` 本轮未读出，需复核）
- `SHA256SUMS` 与构建机 `build/p8-formal/evidence/` 内核 bundle 清单比对
- 是否含 `DEBUG_INFO_BTF`（严格链 pahole 决策 A=不做，预期无）

**在对账完成前，不把暂存 bundle 认作严格链交付物。** 这是防止"文件名像严格链"就误判的诚实边界。

---

## 4. 放行后我会做什么（授权门一旦批准）

若用户明确授权"写盘 + 改启动顺序 + 真机重启"，按以下顺序做实 G1–G8 严格链真机门（每一步都落证据，失败即停、不掩盖）：

1. **对账**（只读先做）：暂存 bundle SHA/`.comment` vs 构建机严格链 bundle，确认是否可用；不一致则从构建机传严格链产物。
2. **备份**：写盘前备份 ESP 与当前可引导条目（`efibootmgr -v`、`bootctl`、`/boot/efi`  tar），确认可回退到 7.2.15 旧栈。
3. **最小侵入**：优先尝试把 6.18.67 严格链内核作为**新增** BLS/ESP 条目，不删旧条目；用 boot counting + bless 验证失败自动回落（G5/G6）。
4. **真机冷启**：验证 EFI stub → 内核 → systemd 255 → Agent L3 四门串口/日志，坐实 G4/G6。
5. **AX211 真机 Wi-Fi**：用严格链 wpa_supplicant 2.12.2 在真机关联 + DHCP + 数据面（此时才是 P6 严格链真机门）。
6. **诊断通道**：坐实 G8（netconsole 或 framebuffer dump，MateBook E 无串口）。

---

## 5. 结论与下一步（需用户拍板）

- **不需要授权、已完成**：真机只读盘点、硬件身份、旧栈 Wi-Fi 数据面、BTF 运行时、暂存 bundle 发现。
- **需要用户明确授权才能继续**：写盘 / 改启动顺序 / 真机重启 —— 即"是否现在就把 P8 严格链推上真机"。
- **仍需决策门**：D4（AX211 固件 blob 是否纳入严格链发行）、G7（固件 blob 决策拍板）。

用户一句话即可放行或继续搁置。在放行前，真机严格链门保持 `BLOCKED / UNVERIFIED`，不写成 PASS。
