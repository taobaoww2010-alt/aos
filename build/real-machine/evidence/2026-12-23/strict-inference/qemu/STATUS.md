# T04 QEMU 门禁 状态（2026-12-23）

## 已通过
- QEMU UEFI 冷启严格链 rootfs（NVMe nvme0n1p7 子目录 `/aos-strict-rootfs`，`console=ttyS0`）：
  内核 6.18.67 启动、ext4 rootfs 挂载、`aos-tui` ASCII banner + `aos>` 提示符在串口可见。
- rootfs 双清单 SHA 自校：`AOS_TUI_NETWORK_MANIFEST.txt`（26 项）与
  `AOS_STRICT_INFERENCE_MANIFEST.txt`（含落盘模型 `aos/models/SmolLM2-360M-Instruct-Q3_K_M.gguf`）全 OK；
  模型缓存 SHA=39683fe57014873905cf7fa25a5beecf36d355b900a0270eb049fd560c85cf63 与 pin 一致。
- 配置/单元零宿主残留（无 192.0.2.160），runtime 默认 URL=http://127.0.0.1:4096、`Wants=aos-inference.service`。
- 串口摘录见 `serial-excerpt.txt`。

## 受阻（QEMU 环境限制，非镜像缺陷）
- 构建机 QEMU 6.2.0 TCG（且构建机 CPU 无 AVX2、无 /dev/kvm）不支持 AVX2 指令集；
  严格链 `aos-strict-inference` 按 `AOS_ARCH_FLAGS="-march=x86-64-v3"` 编译，在 QEMU TCG 内
  执行即 `Illegal instruction (core dumped)` → `aos-inference.service` 处于 activating（重启循环），
  `127.0.0.1:4096` 未监听。串口证据：`Illegal instruction (core dumped)`、`QEMU_INF_STATE=activating`、`QEMU_LISTEN_COUNT=0`。
- 因而「QEMU 内 ≥2 轮真实问答 / QEMU 内协议契约」未能在本环境执行；协议契约改用
  SSH 端口转发对真机严格链服务实测全绿（见 `../contract/bridge-contract.txt`），
  真实问答由真机 T05（路径 A/B/C，`../realmachine/`）实证。
