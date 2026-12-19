# L3 四门 · 镜像内运行时验证（严格链 rootfs + QEMU）

性质：三个静态 ELF（aos-comp-headless / aos-agent-chat / aos-l3-probe）装进严格链 P7 rootfs，
QEMU --mode disk 冷启，由 systemd unit 在 guest 内跑 G-L3-1..4 + G-L3-2 换模型身份强门，串口判定。
这是镜像内运行时证据，不再是构建机宿主 harness。

G-L3-2 强形式：phase1 记录模型身份 A（fallback aos-local/Bonsai-2-27B），phase3 写不同
provider/model 配置（alt-provider/Trial-7B）重启 chat，验证身份 A→B 真变了、知识 theme=nord
generation 3 与身份 atlas 不变 —— 证明知识属 OS 跨模型持久，不再仅是换 endpoint 弱形式。

## 静态 ELF
- aos-comp-headless sha256=07bd02369a33985d8b444afc77b91e6a9c65c9e45fe8f74f8ae80eb2ef5808e8 ELF 64-bit LSB pie executable, x86-64, version 1 (SYSV), static-pie linked, for GNU/Linux 3.2.0, BuildID[sha1]=70bc5d43b8c47b4b539cd1983dc0d8d70b44cbdc, not stripped
- aos-agent-chat sha256=5acb904a15cb120435fd2ec96e3fd924c4f5df450bac40353b8d43aaa176f592 ELF 64-bit LSB pie executable, x86-64, version 1 (SYSV), static-pie linked, for GNU/Linux 3.2.0, BuildID[sha1]=6b14ced66fc49a54075409df05558d7fc792ddac, not stripped
- aos-l3-probe sha256=50d926f2a9d9f7414317db6440f0fa6994e4409271f90956a299e81a8808bce0 ELF 64-bit LSB pie executable, x86-64, version 1 (SYSV), static-pie linked, for GNU/Linux 3.2.0, BuildID[sha1]=c4b2b7022dd5ef81ccc0ea2bdb82eaa8586dc8cd, not stripped

## 判定
- L3_GUEST_BEGIN: in-guest static L3 verification
- L3_GUEST_OK: G-L3-3 关模型身份在场（atlas / AOS 系统 agent）
- L3_GUEST_OK: G-L3-1 知识直达（theme=dracula generation 2）
- aos-base login: L3_GUEST_OK: G-L3-4 一句话改系统可回滚（generation 3 theme=nord）
- L3_GUEST_OK: mind 投影 theme=nord generation=3 identity=atlas
- L3_GUEST_OK: 模型身份 A 已记录 aos-local/Bonsai-2-27B
- L3_GUEST_PHASE_DONE: phase1
- L3_GUEST_OK: G-L3-2 换 endpoint 知识不变（theme=nord generation 3）
- L3_GUEST_PHASE_DONE: phase2
- L3_GUEST_OK: G-L3-2a 模型身份切换 aos-local/Bonsai-2-27B → alt-provider/Trial-7B
- L3_GUEST_OK: G-L3-2b 换模型身份知识不变（theme=nord generation 3）
- L3_GUEST_OK: G-L3-2c 换模型身份身份在场（atlas / AOS 系统 agent）
- L3_GUEST_PHASE_DONE: phase3
- L3_GUEST_VERIFY_OK: all

## 边界
- 模型恒离线（127.0.0.1:1 / :2 / :3）；G-L3-2 强形式为换 provider/model 配置（A→B），
  但仍是离线身份切换、不涉及真实模型权重；真·换权重/真机未验。
- 固件为 QEMU virtio 磁盘路径，非真机；真机未验。
- 复跑：构建机执行 `build/p8-formal/evidence/2026-12-19/l3-runtime-verify/guest/l3-guest-build-and-run.sh`（需先清理上次产物）。
