# L3 四门 · 镜像内运行时验证（严格链 rootfs + QEMU）

性质：三个静态 ELF（aos-comp-headless / aos-agent-chat / aos-l3-probe）装进严格链 P7 rootfs，
QEMU --mode disk 冷启，由 systemd unit 在 guest 内跑 G-L3-1..4，串口判定。
这是镜像内运行时证据，不再是构建机宿主 harness。

## 静态 ELF
- aos-comp-headless sha256=2b3944c5c9f8b58d9a72a55150a99e7e5372b05dbd00f3e99eb3e36def9ef73e ELF 64-bit LSB pie executable, x86-64, version 1 (SYSV), static-pie linked, for GNU/Linux 3.2.0, BuildID[sha1]=35b97fe8249465119423bc0658c4ca22cb55e528, not stripped
- aos-agent-chat sha256=5acb904a15cb120435fd2ec96e3fd924c4f5df450bac40353b8d43aaa176f592 ELF 64-bit LSB pie executable, x86-64, version 1 (SYSV), static-pie linked, for GNU/Linux 3.2.0, BuildID[sha1]=6b14ced66fc49a54075409df05558d7fc792ddac, not stripped
- aos-l3-probe sha256=de3a4b599447cb89ebeef75883cd5494dcbc645186f36bb6865061863cc953f7 ELF 64-bit LSB pie executable, x86-64, version 1 (SYSV), static-pie linked, for GNU/Linux 3.2.0, BuildID[sha1]=52772a4136107c13c298a7646ff210742a2da021, not stripped

## 判定
- L3_GUEST_BEGIN: in-guest static L3 verification
- L3_GUEST_OK: G-L3-3 关模型身份在场（atlas / AOS 系统 agent）
- L3_GUEST_OK: G-L3-1 知识直达（theme=dracula generation 2）
- aos-base login: L3_GUEST_OK: G-L3-4 一句话改系统可回滚（generation 3 theme=nord）
- L3_GUEST_OK: mind 投影 theme=nord generation=3 identity=atlas
- L3_GUEST_PHASE_DONE: phase1
- L3_GUEST_OK: G-L3-2 换 endpoint 知识不变（theme=nord generation 3）
- L3_GUEST_PHASE_DONE: phase2
- L3_GUEST_VERIFY_OK: all fo

## 边界
- 模型恒离线（127.0.0.1:1 / :2）；G-L3-2 为换 endpoint 弱形式。
- 固件为 QEMU  virtio 磁盘路径，非真机；真机未验。
- 复跑：构建机执行 `build/p8-formal/evidence/2026-12-19/l3-runtime-verify/guest/l3-guest-build-and-run.sh`（需先清理上次产物）。
