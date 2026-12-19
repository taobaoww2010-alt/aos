# 全链冷启验证（严格链 OVMF → 内核 → systemd → Agent）

性质：QEMU 加电冷启，UEFI 固件从 ESP 加载 bzImage.efi（内核 EFI stub），
经 initramfs switch_root 到严格链 P7 rootfs，systemd 起 L3 unit，
在 guest 内跑 G-L3-1..4，串口 L3_GUEST_VERIFY_OK。

## 串口关键行
- BdsDxe: starting Boot0003 "UEFI QEMU HARDDISK QM00001 " from PciRoot(0x0)/Pci(0x1F,0x2)/Sata(0x0,0xFFFF,0x0)
- [2J[001;001H[001;001HUEFI Interactive Shell v2.2
- [    0.000000] Linux version 6.18.67 (ubuntu@aos-build) (x86_64-unknown-linux-gnu-gcc (GCC) 15.2.0, GNU ld (GNU Binutils) 2.41) #1 SMP PREEMPT_DYNAMIC Mon Dec 14 03:29:00 UTC 2026
- === AOS_MINIMAL_IDENTITY_BEGIN ===
- === AOS_MINIMAL_IDENTITY_END ===
- [    4.624038] systemd[1]: systemd 255 running in system mode (-PAM -AUDIT -SELINUX -APPARMOR -IMA -SMACK -SECCOMP -GCRYPT -GNUTLS -OPENSSL -ACL +BLKID -CURL -ELFUTILS -FIDO2 -IDN2 -IDN -IPTC +KMOD -LIBCRYPTSETUP +LIBFDISK -PCRE2 -PWQUALITY -P11KIT -QRENCODE -TPM2 -BZIP2 -LZ4 -XZ -ZLIB -ZSTD -BPF_FRAMEWORK -XKBCOMMON +UTMP +SYSVINIT default-hierarchy=unified)
- Welcome to [0;36mAOS P5 strict base (systemd 255.7 / Linux 6.18.67)[0m!
- [    6.851171] systemd[1]: Reached target Login Prompts.
- [[0;32m  OK  [0m] Reached target [0;1;39mLogin Prompts[0m.
- [    6.853375] systemd[1]: Reached target Slice Units.
- [[0;32m  OK  [0m] Reached target [0;1;39mSlice Units[0m.
- [    6.855657] systemd[1]: Reached target Swaps.
- [[0;32m  OK  [0m] Reached target [0;1;39mSwaps[0m.
- [    6.891109] systemd[1]: Reached target Socket Units.
- [[0;32m  OK  [0m] Reached target [0;1;39mSocket Units[0m.
- [[0;32m  OK  [0m] Reached target [0;1;39mPreparation for Local File Systems[0m.
- [[0;32m  OK  [0m] Reached target [0;1;39mLocal File Systems[0m.
- [[0;32m  OK  [0m] Reached target [0;1;39mNetwork[0m.
- [[0;32m  OK  [0m] Reached target [0;1;39mNetwork is Online[0m.
- [[0;32m  OK  [0m] Reached target [0;1;39mSystem Initialization[0m.
- [[0;32m  OK  [0m] Reached target [0;1;39mPath Units[0m.
- [[0;32m  OK  [0m] Reached target [0;1;39mBasic System[0m.
- [[0;32m  OK  [0m] Reached target [0;1;39mTimer Units[0m.
- L3_GUEST_BEGIN: in-guest static L3 verification
- L3_GUEST_OK: G-L3-3 关模型身份在场（atlas / AOS 系统 agent）
- L3_GUEST_OK: G-L3-1 知识直达（theme=dracula generation 2）
- AOS P5 strict base (systemd 255.7 / Linux 6.18.67)
- aos-base login: L3_GUEST_OK: G-L3-4 一句话改系统可回滚（generation 3 theme=nord）
- L3_GUEST_OK: mind 投影 theme=nord generation=3 identity=atlas
- L3_GUEST_PHASE_DONE: phase1
- L3_GUEST_OK: G-L3-2 换 endpoint 知识不变（theme=nord generation 3）
- L3_GUEST_PHASE_DONE: phase2
- L3_GUEST_VERIFY_OK: all four gates passed in-guest (static ELF, no python/host libs)

## 边界
- QEMU virtio 磁盘路径，cpuhp override 是宿主 QEMU 6.2 bug 绕过，非真机。
- G-L3-2 换 endpoint 弱形式、模型恒离线；A-B/SecureBoot 运行时/真机未验。
- 复跑：构建机执行 `build/p8-formal/evidence/2026-12-19/fullchain-coldboot/fullchain-coldboot.sh`。
