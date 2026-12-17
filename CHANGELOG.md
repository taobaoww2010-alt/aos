# AOS 变更日志

本文件记录 AOS 的版本变更。版本号语义：`主版本.次版本.修订号`；
次版本号递增表示新增里程碑阶段，主版本号保留给地基级重写完成。

---

## [2.1.0] — 2026-12-17

**主题**：P8 严格自举链开局 —— 内核 BPF 能力配方 + D1/D3 双链可行性摸底 + 可复现的源码摄入到 spike 验证链。

**发布信息**

| 项 | 值 |
|---|---|
| 仓库 | https://github.com/taobaoww2010-alt/aos |
| 分支 | `p8/strict-chain-bootstrap`（从 `main` @ `10ccdaa` 切出，独立于此前开发） |
| 发布 commit | `39b12c7` |
| 版本 tag | `v2.1.0`（annotated，指向 `39b12c7`） |
| PR（未创建，按需） | https://github.com/taobaoww2010-alt/aos/pull/new/p8/strict-chain-bootstrap |

### 新增

- **内核 BPF 配置配方**（仅配方源头，未改冻结产物）
  - `build/packages/linux/config.min` 新增 `CONFIG_BPF_SYSCALL=y`、`CONFIG_CGROUP_BPF=y`、
    `CONFIG_BPF_JIT=n`、`CONFIG_BPF_UNPRIV_DEFAULT_OFF=y`，附 Linux v6.18 Kconfig 一手依据。
  - `build/packages/linux/verify-config.sh` 增加对应 4 条静态断言。
  - **边界**：`aos-kernel-bundle-strict/` 冻结产物零改动；未重编内核，运行时 BPF 未验证。

- **P8 可行性研究（一手查证，均标注置信度与未验项）**
  - `deliverables/research/p8-bpf-capability-decision.md`：否掉「`CGROUP_DEVICE=y`=设备沙箱」「开 BPF_SYSCALL=单元沙箱可用」「改 config.min=内核已支持」三种错误口径。
  - `deliverables/research/p8-d1-bootstrap-preflight-2026-12-17.md`：clang/LLVM 自举链，无硬阻断，新增 8–9 棵源码树、估计 12–25 人天，`bpftool` 硬依赖 OpenSSL。
  - `deliverables/research/p8-d3-edk2-bootstrap-preflight-2026-12-17.md`：EDK2/OVMF 全链自举，无许可证硬阻断，估计 12–18 人天，OVMF X64 强制编入 OpenSSL 3.5.7。
  - `deliverables/research/p8-s1-pin-sources-2026-12-17.md`：首轮 7 类源码真实 SHA256 与一手出处。
  - `deliverables/research/p8-s1-pin-llvm-cmake-2026-12-17.md`：LLVM/CMake 补钉；LLVM 23.1.8 官方无 SHA-256 清单，pin 取自 GitHub attestation subject digest。
  - `deliverables/gstack/feature-dev-p8-kickoff-2026-12-17.md`：团队协作收口报告。

- **P8 spike 工具链**（`build/p8-spike/`，本机 macOS 验证 fail-closed，实际执行待构建机）
  - `fetch-sources.sh`：从 `PINS-TO-APPLY.md` 解析 pin+URL，下载 10 个 tarball 并逐字节 SHA256 校验，断点续传，缺精确 URL 即拒绝「同构猜测」。
  - `apply-pins.sh`：幂等落库，冲突 fail-closed，两阶段不半改 lock。
  - `preflight.sh`：预检门，双向验证（缺件→NO；9 类齐全→YES）。
  - `clang-poc.sh`（spike-A）：严格链 GCC 引导 CMake + 编出带 BPF 后端的 clang 可行性验证。
  - `build-tools.sh`（spike-B）：交叉自编最小 CPython + NASM + iasl 可行性验证。
  - `PINS-TO-APPLY.md` / `README.md`：pin 备料单一真相源与完整流程说明。
  - 完整构建机顺序：`fetch-sources.sh` → `apply-pins.sh` → LLVM 验签 → `preflight.sh` → 两个 spike。

### 变更

- `VERSION`：`2.0` → `2.1.0`。

### 未验证 / 明确边界（不得当作 PASS）

- 内核 bundle 冻结产物未改、未重编；运行时 BPF、systemd bpf-framework 未验证。
- 两个 spike 仅在本机验证 fail-closed；真实编译需在 Linux 构建机（需 `REMOTE=user@host`）。
- 本机未改 `build/strict-base/pins/sources.lock`；落库动作留构建机。
- UEFI 冷启、A/B 回滚、真机、ESP32 runtime 全部未验证。
- LLVM 摄入时需在构建机补做 attestation/GPG 验签。
