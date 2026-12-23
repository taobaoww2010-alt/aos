# T04 QEMU 门禁 状态（2026-12-23 晚更新：PASS）

**结论：T04 QEMU 门禁 PASS**（`STRICT_INF_QEMU_RESULT: OK`）。

- 环境：构建机自编 **QEMU 7.2.0**（`/glibc-lab/work/qemu-7.2-tcg/qemu-system-x86_64` + `data/` ROM 资源；
  构建脚本 `build/real-machine/build-qemu72-tcg.sh`），`-accel tcg -cpu max`（TCG AVX2）+
  `-nic none`。Ubuntu 22.04 自带 QEMU 6.2 TCG 不支持 AVX2，是此前受阻的唯一原因，非镜像缺陷。
- 镜像：`/tmp/aos-realmachine-l3-rootfs-infer` + pinned 模型
  `SmolLM2-360M-Instruct-Q3_K_M.gguf`（sha256 `39683fe57014873905cf7fa25a5beecf36d355b900a0270eb049fd560c85cf63`，
  234,686,880 B）；严格链 ELF `aos-strict-inference` sha256 `996f81241fddad7e29e027c883bb7e71880fdc76a872ac0bbb2ebbc107b3b346`。
- 冷启方式：UEFI OVMF（严格链自编 FV）+ sd-boot + 严格链内核 6.18.67 + 补丁版 initrd，NVMe
  `nvme0n1p7` 子目录 `/aos-strict-rootfs`，`console=ttyS0,115200`。

## 通过项（`RESULTS.txt` / `serial-excerpt.txt`）

- 双清单自校（`AOS_TUI_NETWORK_MANIFEST` 26 项、`AOS_STRICT_INFERENCE_MANIFEST` 含模型）与模型 pin、零宿主地址；
- 内核 6.18.67 启动、`EXT4-fs (nvme0n1p7)` 挂载、`aos-tui` ASCII banner 与 `aos>` 提示符在串口可见；
- `aos-inference.service` active；`127.0.0.1:4096` 单回环 LISTEN（`QEMU_LISTEN_COUNT=1`，`QEMU_LISTEN_WILDCARD=0`）；
- `aos-strict-inference --status`：`MODEL_SHA_OK` / `BINARY_SHA_OK` / `READY=1` /
  `MODEL=aos-strict/SmolLM2-360M-Instruct-Q3_K_M` / `LISTEN=127.0.0.1:4096` /
  `LLAMA_COMMIT=b580dc116e822c85138c7dfcfc396ec60645cb23`；
- HTTP 自校：`QEMU_CONFIG={"model":"aos-strict/SmolLM2-360M-Instruct-Q3_K_M"}`、
  `QEMU_HEALTH={"healthy":true,"model":"aos-strict/SmolLM2-360M-Instruct-Q3_K_M","ready":true,"version":"aos-strict-inference"}`；
- 配置/单元/目录零宿主地址（无 `192.0.2.160`），`aos-agent-runtime.service` `Wants=aos-inference.service` + 默认回环 URL。

## 备注

- QEMU 内不做真实问答/SSE 契约（无 python3/curl，且 TCG 性能不适合多轮推理）：协议契约 18/18 与真实问答
  由 T05 真机（`../realmachine/`、`../contract/bridge-contract.txt`）实证。
- 复跑：`bash build/real-machine/verify-strict-inference-qemu.sh`（默认自动选择 `/glibc-lab/work/qemu-7.2-tcg`）。

## slim rootfs 复跑（2026-12-23 晚）

`inject-tui-network.sh` 新增 `SLIM_ROOTFS` 步骤（默认 YES）：注入前剔除 `/usr/include`、`/usr/share/{doc,i18n,man,locale}`、`/usr/lib{64}/**/*.a`（与真机 p7 就地清理对齐），重跑注入后 rootfs 目录 128M→84M，新 tar 87,040,000 B、sha256 `3b5b094bd77d84b0f4d025d154c6ddb3f09b81354ece81e53786334755879f90`（旧版 `b92a4d9b…` 128,778,240 B 含构建残留）。对 slim rootfs 重跑本门禁：`STRICT_INF_QEMU_RESULT: OK`（`RESULTS-slim.txt`、`serial-excerpt-slim.txt`，2026-12-23T07:24:03Z）。`flash-tui-rootfs-to-realmachine.sh` 的 `TAR_SHA` 已同步为 slim 值。
