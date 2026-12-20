# S6 阶段三：bless 成功去后缀门（2026-12-20）

**性质**：boot counting 的 'good' 半环。sd-boot 读带计数条目 aos-b+3.conf → guest 启动成功
→ boot-complete.target → systemd-bless-boot good → ESP 条目去 +N-M 后缀变 aos-b.conf。
与阶段一（BLS 引导）、阶段二（失败回落）合起来覆盖 boot counting 完整状态机。

## 判定
- S6_BLESS_OK（去后缀）: aos-b+3.conf → aos-b.conf
- 串口 bless good: Marked boot as 'good'. (Boot attempt counter is at 1.)
- BLS marker: aos.slot=b
- 全链到 L3_GUEST_VERIFY_OK
- bootctl status 运行态:          File: └─/EFI/BOOT/BOOTX64.EFI (systemd-boot 255);Default Boot Loader Entry:;
## 严格链产物
- systemd-bootx64.efi: 75a4ddfad14b480a35fb19c1868802cb5c5684cfb53fca086b903c10fe3a2617
- systemd-bless-boot: e0349a7b20fb44ad8d4e5465871fffbd51d0290ba14970cdaf28d5e1120a8813
- libsystemd-shared-255.so: 5bfb4b8b66b6420f150da7090290b5ddf8cd5f14ac709accf43699f748acea4a
## 边界
- 单 rootfs（marker 区分）+ 真 FAT ESP；非双 rootfs slot、非 GPT 三分区、非真机。
- 注入 bless 工具链到 P5 rootfs 副本（未改 bundle/initramfs 基线、未 install 回 sysroot3）。
- QEMU TCG cpuhp override 绕过宿主 QEMU 6.2 bug。
