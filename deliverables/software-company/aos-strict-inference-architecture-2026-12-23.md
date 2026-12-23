# AOS 真实推理后端纳入严格链 — 系统架构设计与任务分解

> 架构师：高见远（Gao）· 架构师 · 团队 `software-aos-strict-inference` · 主理人：齐活林（Qi）
> 上游 PRD：`deliverables/software-company/aos-strict-inference-prd-2026-12-23.md`（产品经理许清楚）
> 基线 commit：`b43eb0f` · 日期：2026-12-23 · 语言：中文
> 阶段约束：**本文件仅为设计文档与任务列表，不含实现代码、不改构建产物、不动真机分区/引导**

---

## 0. 设计前提：已核实的硬事实（本设计全部基于此）

以下数据由本阶段只读核实（真机严格链 SSH `192.0.2.102`、代码与构建脚本通读），不是推测：

| 项 | 核实结果 | 对架构的约束 |
|---|---|---|
| 真机分区 `/proc/partitions` | `nvme0n1` 1,000,204,632 块；p1=204,800（ESP 100M）、p2=16,384（MSR 8M）、p3=208,581,632（≈99.5G）、p4=1,133,568（≈553M）、p5=680,166,400（≈324.4G Windows NTFS）、**p6 不存在**、p7=1,048,576（1 GiB ext4，严格链 `/`）、p8=109,052,231（≈52G 旧栈 ostree btrfs） | 无安全空闲分区可新增；p3/p4/p5 属 Windows、p8 属回退栈，禁止触碰；**模型必须落在 p7 现有空间内** |
| p7 空间 | `df -h`: 973.4M 总 / 610.8M 已用 / **295.4M 可用（67%）**；inode 15,406/65,536；`du -sh /usr`=119.2M | 610.8M 中约 480M 为 4 份 rootfs 备份副本（`.pre-tui` / `.pre-tui-display` / `.pre-tui-loglevel` / `.pre-tui-wifi`）+ 当前 rootfs 120M；模型若放进 rootfs 会被备份/tar 放大 3–4× |
| 硬件 | 12th Gen Intel i7-1260U，12 逻辑核，AVX2/FMA/BMI2（无 AVX512），15.4G 内存（可用 15.0G） | 可用 `-march=x86-64-v3` 编译 llama.cpp CPU 后端，推理性能充足；内存不是瓶颈 |
| 严格链运行库 | `/usr/lib` 有 `libc.so.6`、`libm.so.6`、`libpthread.so.0`、`libdl.so.2`、`librt.so.1`、`libsystemd.so.0`；**无 `libstdc++.so.6`、无 `libgcc_s.so.1`** | C++ 引擎必须 `-static-libstdc++ -static-libgcc`，将 GCC 15.2.0 自带的 `libstdc++.a`/`libgcc.a` 静态链入产物，NEEDED 白名单仅允许 glibc 系列 |
| 严格链工具 | `tar`/`gzip`/`dd`/`busybox` 在；**无 `gcc`/`python3`/`curl`/`wget`/`sha256sum`/`nproc`/`openssl`/`git`/`cargo`/`xz`/`blkid`/`lsblk`/`fdisk`** | 运行期 SHA 自校必须在二进制内完成（复用 llama.cpp `vendor/hash/sha256`）；线程数从配置读取不用 `nproc`；SSH 健康探测用 `busybox nc` |
| 协议契约 | `compositor/crates/aos-agent-chat/src/engine.rs` + `bridge.rs`；`bridge.rs::part()` 三条件：`part.time.end` 存在、`part.messageID` 属已声明 assistant message、`part.text` 非空且未 finalized；`belongs()` 要求 `properties.sessionID` 等于当前 session | 严格链服务必须完整复刻 OpenCode HTTP/SSE 事件序列，不改 `bridge.rs`；`POST /prompt_async` 必须立即返回 202（engine.rs 15s 总超时） |
| `:model` 口径 | `aos-tui::ModelIdentity::label()` = `{provider}/{model} [{state}]`；`state=ready` 条件为 `engine.health()` 为真且 `model.pair().is_some()`；配置读 `/etc/aos/opencode-engine.json` | 镜像内置本机配置 `aos-strict/<model>` + `http://127.0.0.1:4096/v1`，输出 `Model: aos-strict/... [ready]` |
| 当前宿主依赖现状 | 真机 `/etc/aos/opencode-engine.json` 当前为 `{"model":"ollama/deepseek-coder:6.7b", ... "baseURL":"http://192.0.2.160:4096/v1"}`；chat.log 有 SSE 重连退避 | 注入脚本必须覆写该配置，且全链禁用任何 `192.0.2.160` 字面量 |
| QEMU 门禁 | `verify-tui-network-qemu.sh` 用 p7 子目录 `/aos-strict-rootfs/` + `aosroot=` bind-mount initrd；`flash-tui-rootfs-to-realmachine.sh` 门卫 `TAR_SHA` + `AOS_TUI_NETWORK_MANIFEST.txt` + p7 可用 ≥200M | 新设计必须保持这些门卫 PASS，并在其上叠加推理层门禁 |
| llama.cpp 上游 | `vendor/cpp-httplib`、`vendor/nlohmann`、`vendor/hash`（含 sha256）均随仓库自带；CMake 选项 `LLAMA_OPENSSL`、`LLAMA_USE_PREBUILT_UI`、`LLAMA_BUILD_SERVER` 等可关 | 可零第三方外部依赖、零预编译 UI、零 OpenSSL 地自编译出单二进制 |

---

## Part A：系统设计

### 1. 实现方案与框架选型

#### 1.1 正面回答 PRD §5 全部 7 个开放问题（推荐决策 + 取舍理由）

| # | 问题 | **推荐决策** | 取舍理由与诚实边界 |
|---|---|---|---|
| **Q1** | 模型存放与体积上限；「开机即用」是否允许首次导入 | **不允许首次导入。选用 135M 级开源模型：`SmolLM2-135M-Instruct-Q8_0.gguf`（144,811,360 B = 138.1 MiB，Apache-2.0），以「独立 pinned 模型资产」形式随严格链镜像发布包一次性落盘到 p7 `/aos/models/`，开机即加载、即 `[ready]`。** 推理二进制 ≤10 MiB，运行期 p7 仍余 ~147 MiB。 | ① 3.8GB `deepseek-coder:6.7b` 物理上放不进 295.4M；② 实测 `Qwen2.5-0.5B-Instruct-Q4_K_M` = 491,400,032 B（468.7 MiB）、最小 `Q2_K` = 415,182,688 B（395.9 MiB），**均超 295M**，不能选「0.5B 凑合」；③ 若把 138 MiB 模型塞进 rootfs tar，会被 4 份备份 + staging 放大到 ~550 MiB，直接击穿 p7；独立落 `/aos/models/` 只占 1 份，且严格链 `/` 就是 p7，旧栈 `/boot/aos/models/` 与 `/boot/aos-strict-rootfs` 平级，备份 rootfs 时不会复制模型。**「单镜像自足」重新精确定义为：发布包 = rootfs tar + 模型 GGUF + SHA 清单，三者共同构成严格链镜像，全部在写盘阶段一次性固化，无外部介质、无联网、无首次导入。** |
| **Q2** | 是否允许新增分区/外部存储 | **不允许**。不新增分区、不用 U 盘、不动 p3/p4/p5/p8/GPT/ESP/BootOrder；模型仅存 p7 现有空闲区。 | p6 不存在、无安全空闲块；Windows NTFS 与旧栈是回退生命线，任何分区表写操作都违反项目铁律；外部介质违背「拔介质/断电仍可用」。 |
| **Q3** | 能力 vs 延迟、响应秒数、量化、质量基准 | **优先保证「严格链自足 + 两位数算术/简单代码真实可用」**，接受量化（Q8_0 相对 FP16 近乎无损）。预算：开机到 `:model [ready]` T≤60s；单轮响应 ≤30s（目标 ≤15s）；首字 ≤5s；6–8 线程。质量基准：去宿主对照下 8 道随机化算术（≥6/8 正确，含 `74+30=104`、`55+72=127` 类）+ 2 道代码/文本题（非固定串、语义相关、由 `AgentReply` 与知识库沉淀原文双重判定），每题带唯一 nonce 并隔离知识库防回放。 | i7-1260U AVX2 + 135M Q8_0 预计 20–60 tok/s，128–256 token 回复约 3–12s，远优于 T=60s。**诚实权衡：135M 模型的通用知识与复杂代码能力显著低于 6.7B deepseek-coder；本方案不声称等价，只承诺「真机严格链自足的可用真实推理」。** 若 135M 质量门不达标，升级路径 `SmolLM2-360M-Instruct-Q3_K_M`（234,686,880 B = 223.8 MiB，Apache-2.0），p7 余量降至 ~70M，需清理旧备份，风险更高，作为 T02 内的显式决策门而非默认。 |
| **Q4** | 离线可用性边界；权重是否须开源可登记 | **构建期联网下载一次并固化，运行期零联网（不解析外网、不拉权重）**；权重必须开源可审计可登记。选 `HuggingFaceTB/SmolLM2-135M-Instruct`（Apache-2.0，LlamaForCausalLM）由 `bartowski` 量化为 GGUF，登记 HF repo + commit SHA + 文件名 + 文件 SHA256 + license 到 `model-registry.json` 与 `provenance.json`；`llama.cpp` 亦 pinned commit（MIT）。 | 「完全开源可控」延伸到权重本身；拒绝来源不明/闭源许可权重。构建期一次性下载不违反运行期离线，且 SHA 锁定可复现。 |
| **Q5** | 协议兼容范围；是否改 `aos-agent-chat` | **在严格链内完整复刻 OpenCode HTTP/SSE 契约（含 `belongs()`/`part()` 事件序列），零修改 `engine.rs`/`bridge.rs` 协议语义**；仅对 `settings.rs` 的 `fallback()` 做 P1 小改（默认指向本机 `127.0.0.1:4096` 而非虚构的 `Bonsai-2-27B`），并内置 `/etc/aos/opencode-engine.json`。不做与宿主方案的双向兼容。 | 改协议层会破坏步骤流/授权/预算账本回归，且引入双态复杂度；复刻契约可复用 `test-opencode-bridge.py` 全部断言。宿主桥仅作开发对照，不进严格链镜像。 |
| **Q6** | 宿主桥与 ollama 处置；rollback 是否保留 | 宿主 `aos-opencode-bridge.py` + `ollama serve` **保留在宿主机作开发对照/能力基准，严格链镜像内零残留**；`ACTION=rollback` **保留**，回到 `AOS_OPENCODE_URL=http://127.0.0.1:1` 离线 mock，同时停用 `aos-inference.service`。 | 保留宿主对照便于能力 A/B；rollback 是既有安全网，P0-07 硬要求，不移除。验收路径 B 用停宿主服务 + 屏蔽 `192.0.2.160:4096` 证明彻底无依赖。 |
| **Q7** | 启动时间 T 与常驻内存/磁盘预算 | **T=60s**（开机到 `:model [ready]`）；推理服务常驻内存 ≤512 MiB（138 MiB 模型 + ~32 MiB KV cache@2048ctx + ~50 MiB 运行时，实测 `/proc/<pid>/status` 为准）；磁盘增量 ≤150 MiB（模型 138.1 + 二进制 ≤10）；p7 运行期余量 ≥140 MiB；CPU 推理限 6–8 线程，空闲近 0。 | 15.0G 可用内存与 295.4M 分区余量下边界充裕；T=60s 主要覆盖 Wi-Fi/DHCP/systemd 冷启，模型加载 <5s。 |

#### 1.2 核心难点与解决思路

1. **295.4M vs 3.8GB 的硬约束** → 换用 138.1 MiB 的 Apache-2.0 小模型 + 独立资产落 p7（见 Q1），不跨分区、不引入外部介质、不允许首次导入。
2. **严格链无 C++ 运行库、无 Python/OpenSSL/动态库** → GCC 15.2.0 + sysroot-p6 交叉编译 llama.cpp，`-static-libstdc++ -static-libgcc` 静态链入 GCC 自带运行库；关 `LLAMA_OPENSSL` / `LLAMA_USE_PREBUILT_UI` / `LLAMA_CONNECT` / `LLAMA_SUBPROCESS`；NEEDED 白名单门卫。
3. **严格链无 `sha256sum` 裸命令** → 在推理二进制内用 llama.cpp `vendor/hash/sha256` 启动时自校 GGUF SHA256，失败即 fail-closed（不回落宿主）；构建机/旧栈仍用 `sha256sum -c` 生成与校验清单。
4. **协议事件序列必须精确满足 `bridge.rs`** → 单二进制内实现 `OpenCodeProtocol` 事件构造器，严格按宿主参考桥 `aos-opencode-bridge.py` 的顺序与字段发出，并用 `test-opencode-bridge.py` 回归。
5. **「配方 = 产物 = 运行时」逐字节一致** → 配方 = `pins.env` + `model-registry.json`（llama.cpp commit、构建 flags、HF commit、GGUF SHA256）；产物 = 交叉编译二进制 + 下载 GGUF；运行时 = 真机 `/usr/bin/aos-strict-inference` 与 `/aos/models/*.gguf`；`AOS_TUI_NETWORK_MANIFEST.txt` + `AOS_STRICT_INFERENCE_MANIFEST.txt` 双清单 + 启动自校闭环。

#### 1.3 框架与技术选型（含取舍矩阵）

| 组件 | **推荐方案 A** | 备选方案 B | 取舍结论 |
|---|---|---|---|
| 推理引擎 | **llama.cpp（pinned commit，MIT）CPU 后端，交叉编译为 `libllama.a`/`libggml*.a` 静态库**，`-DGGML_NATIVE=OFF -DGGML_OPENMP=OFF -DGGML_BLAS=OFF -DLLAMA_CURL=OFF -DLLAMA_OPENSSL=OFF -DBUILD_SHARED_LIBS=OFF -DCMAKE_C_FLAGS=-march=x86-64-v3 -DCMAKE_CXX_FLAGS=-march=x86-64-v3 -static-libstdc++ -static-libgcc` | `llama.cpp` 自带 `llama-server` 直接跑 + 前置协议代理 | 静态库更易被单二进制吸收，单进程启动快、SHA 清单简单；`llama-server` 配置面大且默认依赖openssl/UI下载，需更多裁剪 |
| 协议承载层 | **C++ 单二进制 `aos-strict-inference`**：复用 llama.cpp 自带 `vendor/cpp-httplib`（HTTP/SSE）+ `vendor/nlohmann`（JSON）+ `vendor/hash`（SHA256），监听 `127.0.0.1:4096` | `llama-server`（`127.0.0.1:8092`）+ Rust `aos-opencode-bridge-rs`（`127.0.0.1:4096`，crt-static shim，复用 `serde_json`/`ureq`） | 方案 A：1 进程 / 1 二进制 / 1 工具链（GCC 15.2.0，`readelf -p .comment` 直接过现有门卫），无 FFI、无双进程启动时序；方案 B 协议层 Rust 更易写但需双进程双端口双清单，且 Rust 静态件 `.comment` 非 15.2.0 要额外校验。**选 A，B 保留为兜底** |
| 模型格式 | **GGUF Q8_0（135M）**，pinned SHA256，Apache-2.0 | GGUF Q4_K_M（100.6 MiB，更小但精度更低）；360M Q3_K_M（223.8 MiB，更强但空间紧张） | Q8_0 在 138 MiB 下尽量保住算术精度，是体积/质量最优点 |
| 模型存放 | **p7 `/aos/models/<pinned>.gguf`**（旧栈视角 `/boot/aos/models/`），独立于 rootfs tar | 放进 rootfs `/usr/share/aos/models/` | 独立落盘避免 3–4× 备份放大，仍属镜像发布包一体，开机即用 |
| 服务管理 | `aos-inference.service`（`Type=simple`, `Restart=always`, `RestartSec=2`, `Before=aos-agent-runtime.service`；chat 单元加 `After=` + `Wants=`） | 由 `aos-agent-runtime.service` 的 `ExecStartPre` 拉起 | 独立 unit 才满足 P1-01 健康检查/失败重启/状态查询，且 rollback 可单独停用 |

#### 1.4 架构分层

```
[真机 p7 严格链 rootfs]
  ├─ aos-tui@tty1.service          (TUI / :model)
  ├─ aos-agent-runtime.service     (aos-comp-headless + aos-agent-chat)
  │      └─ AOS_OPENCODE_URL=http://127.0.0.1:4096
  ├─ aos-inference.service         (aos-strict-inference, 127.0.0.1:4096)
  │      ├─ ManifestVerifier       (vendor/hash SHA256 自校)
  │      ├─ LlamaContext           (GGUF mmap, 2048ctx, 6-8 threads)
  │      ├─ OpenCodeProtocol       (HTTP/SSE + bridge.rs 事件契约)
  │      └─ SessionStore           (持久化 ses_<hex> 到 /var/lib/aos/inference/sessions.json)
  └─ /aos/models/SmolLM2-135M-Instruct-Q8_0.gguf   (p7 独立 pinned 资产)
```

---

### 2. 文件列表（相对路径，基于仓库根）

#### 2.1 新增源码与严格链构建

| 路径 | 说明 |
|---|---|
| `build/real-machine/strict-inference/pins.env` | 唯一版本锚：llama.cpp commit、模型 HF repo/commit/文件名/SHA256、工具链路径、CMake flags |
| `build/real-machine/strict-inference/model-registry.json` | 模型登记表：id/provider/quant/bytes/sha256/license/来源/上下文/线程/prompt 模板；含默认 135M Q8_0 与备选 360M Q3_K_M |
| `build/real-machine/strict-inference/llama-aos.patch` | 对 pinned llama.cpp 源码树的确定性补丁：新增 `tools/aos-strict-inference/CMakeLists.txt` 并把 `aos-strict-inference` 加入构建目标 |
| `build/real-machine/strict-inference/CMakeLists.txt` | 补丁内的目标定义：链 `llama` `ggml` `ggml-base` `ggml-cpu` `cpp-httplib` `nlohmann_json` `hash_library`，`-static-libstdc++ -static-libgcc` |
| `build/real-machine/strict-inference/aos_strict_protocol.hpp` | OpenCode 事件构造器、JSON 字段常量、`sessionID`/`messageID`/`partID` 生成、SSE 帧序列化 |
| `build/real-machine/strict-inference/aos-strict-inference.cpp` | 主程序：SHA 自校 → GGUF 加载 → HTTP/SSE 服务 → 推理 worker → `--status` 诊断模式 |
| `build/real-machine/strict-inference/aos-inference.service` | systemd unit 模板（含 `After`/`Before`/`Restart`/日志重定向） |
| `build/real-machine/strict-inference/model-manifest.schema.json` | 运行时清单结构约束（便于审计与 QA 校验） |
| `build/real-machine/build-strict-inference.sh` | 严格链交叉编译 + `.comment=15.2.0` + NEEDED 白名单 + `file`/`readelf` 产物属性验证 + 生成 `SHA256SUMS` |
| `build/real-machine/fetch-strict-model.sh` | 构建期从 HF 下载 pinned GGUF、校验 SHA256、生成 `provenance.json`（来源/许可/量化/commit） |

#### 2.2 修改的注入/门卫/接入脚本

| 路径 | 修改要点 |
|---|---|
| `build/real-machine/inject-tui-network.sh` | 新增注入 `usr/bin/aos-strict-inference`、`usr/lib/systemd/system/aos-inference.service`、`etc/aos/opencode-engine.json`（本机 127.0.0.1:4096）、`etc/aos/inference/model-manifest.json`；`aos-agent-runtime.service` 加 `After=aos-inference.service` + `Wants=aos-inference.service`；更新 `AOS_TUI_NETWORK_PATHS.txt` 与 `AOS_TUI_NETWORK_MANIFEST.txt`；**移除/禁止任何 `192.0.2.160` 字面量** |
| `build/real-machine/flash-tui-rootfs-to-realmachine.sh` | 增加 `MODEL_FILE` 与 `MODEL_SHA` 入参，写盘前校验并把模型单份拷到 `/boot/aos/models/<pinned>.gguf`（旧栈视角）；`TAR_SHA` 更新；门卫增加模型 SHA 与 `AOS_STRICT_INFERENCE_MANIFEST.txt` 校验；**不动分区表/ESP/BootOrder/Windows，不清理备份** |
| `build/real-machine/wire-real-inference.sh` | `BACKEND_URL` 默认改 `http://127.0.0.1:4096`；`do_apply` 不再写宿主 IP，改为确认本机 `aos-inference.service` active；`do_verify` 增加「无宿主残留」断言（配置/监听/进程/日志不含 `192.0.2.160`）；`rollback` 同时 `systemctl stop aos-inference.service`，恢复 `AOS_OPENCODE_URL=http://127.0.0.1:1` |
| `compositor/crates/aos-agent-chat/src/settings.rs` | `fallback()` 的 `provider/model/base_url` 改为 `aos-strict/<default-model>` + `http://127.0.0.1:4096/v1`，消除配置缺失时指向虚构/外部后端的可能（不改协议语义） |

#### 2.3 门禁与证据脚本

| 路径 | 说明 |
|---|---|
| `build/real-machine/verify-strict-inference-qemu.sh` | QEMU 门禁：清单自校 + `aos-inference.service` active + OpenCode 事件序列 + ≥2 轮真实问答 |
| `build/real-machine/test-opencode-bridge.py` | 增补严格链服务用例（复用既有事件序列/contract 断言） |
| `build/real-machine/verify-strict-inference-realmachine.sh` | 真机严格链 SSH 一键采集路径 A/B/C 原始证据（含停宿主服务+屏蔽宿主 IP 对照、账本/联网/服务不回退、rollback） |
| `build/real-machine/evidence/2026-12-23/strict-inference/` | 证据归档目录（QEMU 日志、真机 A/B/C 原始输出、SHA256SUMS、provenance） |

---

### 3. 数据结构与接口（Mermaid `classDiagram`）

```mermaid
classDiagram
    class PinsAndRegistry {
        +String llama_commit
        +String gcc_version
        +String sysroot
        +String model_repo
        +String model_commit
        +String model_file
        +String model_sha256
        +String license
        +load(pins.env) PinsAndRegistry
        +verify_sources() bool
    }

    class ManifestVerifier {
        +String manifest_path
        +String model_path
        +sha256_file(path) String
        +verify_model() Result
        +verify_manifest() Result
    }

    class LlamaContext {
        +String gguf_path
        +int ctx_size
        +int n_threads
        +llama_model* model
        +llama_context* ctx
        +llama_sampler* sampler
        +init_from_gguf(path) Result
        +tokenize(prompt) Vec~int~
        +generate(prompt, max_tokens, on_token) GenerationResult
        +free()
    }

    class GenerationResult {
        +String text
        +int prompt_tokens
        +int completion_tokens
        +int elapsed_ms
        +bool aborted
    }

    class Session {
        +String id
        +int created_ms
        +String status
        +String provider_id
        +String model_id
        +int tokens_input
        +int tokens_output
        +float cost
    }

    class SessionStore {
        +Map~String,Session~ sessions
        +Map~String,AbortFlag~ aborts
        +String persist_path
        +create() Session
        +get_or_restore(id) Session
        +list() List~Session~
        +set_abort(id)
        +save_atomic()
    }

    class SseEvent {
        +String type
        +Map~String,Any~ properties
        +to_frame() String
    }

    class OpenCodeProtocol {
        +String provider_id
        +String model_id
        +server_connected() SseEvent
        +session_status(sid, type) SseEvent
        +session_updated(sid, info) SseEvent
        +message_updated(sid, msg_id, role) SseEvent
        +message_part_delta(sid, part_id, delta) SseEvent
        +message_part_updated(sid, part_id, msg_id, text, start, end) SseEvent
        +session_idle(sid) SseEvent
        +session_error(sid, detail) SseEvent
        +permission_asked(sid, id, title) SseEvent
    }

    class SseBroadcaster {
        +Set~Sender~ subscribers
        +subscribe() Receiver
        +broadcast(event) void
        +heartbeat_15s() void
    }

    class HttpServer {
        +String listen_addr
        +int port
        +route(path, method, handler) void
        +serve() void
        +get_global_health() Json
        +get_config() Json
        +get_config_providers() Json
        +get_session() Json
        +get_session_id(id) Json
        +post_session() Json
        +post_prompt_async(id, body) Json202
        +post_abort(id) Json
        +post_permission_reply(id, body) Json
        +put_auth(provider, body) Json
        +get_event_sse() Stream
    }

    class InferenceWorker {
        +SessionStore store
        +LlamaContext llama
        +SseBroadcaster sse
        +OpenCodeProtocol proto
        +run(sid, prompt, abort_flag) void
        +build_prompt(question) String
    }

    class StrictInferenceDaemon {
        +String listen
        +String model_path
        +String manifest_path
        +main(argc, argv) int
        +status_mode() int
        +startup_self_check() Result
    }

    class BuildAndDeploy {
        +build_strict_inference_sh
        +fetch_strict_model_sh
        +inject_tui_network_sh
        +flash_tui_rootfs_to_realmachine_sh
        +wire_real_inference_sh
    }

    class Verification {
        +verify_strict_inference_qemu_sh
        +verify_strict_inference_realmachine_sh
        +test_opencode_bridge_py
    }

    StrictInferenceDaemon --> ManifestVerifier : startup self-check
    StrictInferenceDaemon --> LlamaContext : owns
    StrictInferenceDaemon --> HttpServer : owns
    StrictInferenceDaemon --> SessionStore : owns
    HttpServer --> InferenceWorker : dispatch prompt_async
    InferenceWorker --> LlamaContext : generate tokens
    InferenceWorker --> SseBroadcaster : broadcast events
    InferenceWorker --> SessionStore : update status/tokens
    SseBroadcaster --> OpenCodeProtocol : serializes
    HttpServer --> OpenCodeProtocol : server.connected
    ManifestVerifier ..> PinsAndRegistry : checks against
    BuildAndDeploy ..> PinsAndRegistry : consumes
    BuildAndDeploy ..> StrictInferenceDaemon : compiles & injects
    Verification ..> StrictInferenceDaemon : gate & evidence
    LlamaContext ..> GenerationResult : returns
    SessionStore o-- Session : contains
```

#### 3.1 HTTP/SSE 端点契约（与 `engine.rs` / `aos-opencode-bridge.py` 逐项对齐）

| 方法 | 路径 | 响应 | 关键约束 |
|---|---|---|---|
| GET | `/global/health` | `200 {"healthy":true,"version":"aos-strict-inference","model":"aos-strict/<id>","ready":true}` | 模型加载完成后即返回 200；推理中也不阻塞，`engine.health()` 恒真 |
| GET | `/config` | `200 {"model":"aos-strict/<id>"}` | `:model` 与后端身份一致 |
| GET | `/config/providers` | `200 {"providers":{...},"default":{...}}` | 供 `settings::test` 使用 |
| GET | `/session` | `200 [Session,...]` | `engine.session_count()` |
| POST | `/session` | `200 {"id":"ses_<hex>"}` | 会话持久化，重启可恢复 |
| GET | `/session/{id}` | `200 Session` | 未知合法 id 按需补建（避免 chat 恢复会话卡死） |
| POST | `/session/{id}/prompt_async` | `202 {"sessionID":id,"status":"busy"}` | **立即返回**，worker 线程异步推理 |
| POST | `/session/{id}/abort` | `200 {"sessionID":id,"status":"idle"}` | 置 abort flag 并发 `session.idle` |
| POST | `/permission/{id}/reply` | `200 {"ok":true}` | 契约占位，不触发真实权限 |
| PUT | `/auth/{provider}` | `200 {"ok":true}` | 本机推理无需 key，接受但不落盘 |
| GET | `/event` | `200 text/event-stream` | 连上先发 `server.connected`；每 15s `: ping\n\n`；广播 `data: <json>\n\n` |

#### 3.2 SSE 事件序列（满足 `bridge.rs::belongs()` 与 `part()` 三条件）

```
server.connected                                       # 无 sessionID
session.status              {sessionID, status:{type:"busy"}}
message.updated             {sessionID, info:{id:msg_<hex>, role:"assistant", sessionID}}
session.updated             {sessionID, info:{id, model:{providerID:"aos-strict", id:<model>}, tokens:{input:0,output:0}, cost:0.0}}
message.part.delta          {sessionID, partID:prt_<hex>, field:"text", delta:"..."}   # 逐 token/块
message.part.updated        {sessionID, part:{id:prt_<hex>, type:"text", messageID:msg_<hex>, text:<完整非空>, time:{start,end}}}  # 三条件硬满足
session.updated             {sessionID, info:{..., tokens:{input,output}, cost:0.0}}
session.idle                {sessionID}
session.status              {sessionID, status:{type:"idle"}}
```
出错时以 `session.error {sessionID, error:{name:"InferenceError",message}}` 替代后半段，不回落任何宿主地址。

#### 3.3 模型登记与清单格式

`model-registry.json`（配方侧，进源码仓库）：
```json
{
  "schema": 1,
  "provider_id": "aos-strict",
  "default_model": "SmolLM2-135M-Instruct-Q8_0",
  "models": [
    {
      "id": "SmolLM2-135M-Instruct-Q8_0",
      "hf_repo": "bartowski/SmolLM2-135M-Instruct-GGUF",
      "base_model": "HuggingFaceTB/SmolLM2-135M-Instruct",
      "hf_commit": "<pinned>",
      "file": "SmolLM2-135M-Instruct-Q8_0.gguf",
      "bytes": 144811360,
      "sha256": "<pinned>",
      "license": "apache-2.0",
      "quant": "Q8_0",
      "ctx_size": 2048,
      "threads": 8,
      "chat_template": "smollm2-imstart",
      "aim_font_size": null
    }
  ]
}
```

`/etc/aos/inference/model-manifest.json`（产物/运行时侧，注入 rootfs，真机启动由二进制内 `vendor/hash` 自校）：
```json
{
  "schema": 1,
  "provider_id": "aos-strict",
  "model_id": "SmolLM2-135M-Instruct-Q8_0",
  "model_path": "/aos/models/SmolLM2-135M-Instruct-Q8_0.gguf",
  "model_bytes": 144811360,
  "model_sha256": "<pinned>",
  "binary_sha256": "<pinned>",
  "llama_commit": "<pinned>",
  "license": "apache-2.0",
  "origin": "HuggingFaceTB/SmolLM2-135M-Instruct (Apache-2.0) via bartowski GGUF"
}
```
`AOS_STRICT_INFERENCE_MANIFEST.txt`：相对/绝对路径 `sha256sum` 清单，覆盖 `/usr/bin/aos-strict-inference`、`/etc/aos/inference/model-manifest.json`、`/etc/aos/opencode-engine.json`、`/aos/models/<pinned>.gguf`，由 QEMU 门禁与写盘门卫双重校验。

---

### 4. 程序调用流程（Mermaid `sequenceDiagram`）

```mermaid
sequenceDiagram
    autonumber
    participant FW as UEFI / sd-boot
    participant SYS as systemd (p7 strict rootfs)
    participant INF as aos-strict-inference (127.0.0.1:4096)
    participant VER as ManifestVerifier (vendor/hash)
    participant LLAMA as LlamaContext (GGUF)
    participant RT as aos-agent-runtime (comp-headless + chat)
    participant TUI as aos-tui (:model / prompt)
    participant BR as bridge.rs (BridgeState)
    participant KB as learn::remember (knowledge.jsonl)

    Note over FW,KB: 路径 A — 开机即用（零宿主动作）
    FW->>SYS: 引导内核 + initrd(aosroot) + mount p7 as /
    SYS->>SYS: aos-inference.service start (Before chat)
    SYS->>INF: ExecStart /usr/bin/aos-strict-inference
    INF->>VER: verify_model() SHA256(/aos/models/<pinned>.gguf)
    VER-->>INF: MODEL_SHA_OK (不符则 fail-closed 退出，绝不连宿主)
    INF->>LLAMA: init_from_gguf(model_path, ctx=2048, threads=8)
    LLAMA-->>INF: model loaded (<5s)
    INF->>INF: HttpServer::serve() bind 127.0.0.1:4096
    SYS->>RT: aos-agent-runtime.service start (After/Wants inference)
    RT->>INF: GET /global/health
    INF-->>RT: 200 {"healthy":true,"ready":true}
    RT->>INF: GET /event (SSE)
    INF-->>RT: data: {"type":"server.connected","properties":{}}
    RT->>INF: POST /session
    INF-->>RT: 200 {"id":"ses_..."} (持久化 sessions.json)
    TUI->>RT: :model (AgentModelQuery)
    RT->>INF: GET /global/health (ready)
    RT-->>TUI: AgentModel{aos-strict/<id>, state="ready"}
    TUI-->>TUI: 输出 Model: aos-strict/SmolLM2-135M-Instruct-Q8_0 [ready]

    Note over TUI,KB: 真实问答（≥2 轮，算术/代码非记忆题）
    TUI->>RT: 用户输入 "74+30等于几？只回答数字（校验码N1）"
    RT->>RT: note_prompt() + learn::context_block() 拼接已知知识
    RT->>INF: POST /session/{sid}/prompt_async {parts:[{type:"text",text}]}
    INF-->>RT: 202 (立即返回，<15s 超时内)
    INF->>BR: SSE session.status{busy} + message.updated{role=assistant} + session.updated{model=aos-strict/...}
    INF->>LLAMA: generate(prompt, max_tokens=256, on_token)
    loop 逐 token 生成
        LLAMA-->>INF: token chunk
        INF->>BR: SSE message.part.delta{partID, field:"text", delta}
    end
    LLAMA-->>INF: GenerationResult{text, prompt_tokens, completion_tokens}
    INF->>BR: SSE message.part.updated{id, type:"text", messageID=assistant_id, text非空, time.end存在}
    Note right of BR: part() 三条件全部满足 → AgentReply
    BR->>RT: Request::AgentReply{text}
    RT->>KB: learn::remember(question, answer) (长答 ≥24 字符)
    KB-->>RT: 写入 knowledge.jsonl (source=conversation)
    INF->>BR: SSE session.updated{tokens, cost=0.0} + session.idle + session.status{idle}
    BR->>RT: Request::AgentStatus{READY} / CopilotState{idle}
    RT-->>TUI: 显示真实回复 + 账本/步骤流不退化

    Note over TUI,KB: 路径 B — 去宿主对照（核心证据）
    participant HOST as 宿主 192.0.2.160
    HOST->>HOST: systemctl stop ollama serve; kill aos-opencode-bridge.py; 屏蔽 192.0.2.160:4096
    TUI->>RT: 重复 :model + 2 轮随机 nonce 问答
    RT->>INF: 全部走 127.0.0.1:4096
    INF-->>RT: 真实 LLM 回复
    Note over RT,TUI: 断言 PASS: :model [ready], LEDGER_VERIFY_PASS, NET_PROBE_OK, 六核心 service active, 无宿主 IP 残留

    Note over SYS,INF: 路径 C — rollback
    participant WIRE as wire-real-inference.sh
    WIRE->>SYS: ACTION=rollback (SSH)
    SYS->>INF: systemctl stop aos-inference.service
    SYS->>SYS: rm drop-in → AOS_OPENCODE_URL=http://127.0.0.1:1
    SYS->>RT: systemctl daemon-reload && restart aos-agent-runtime.service
    RT-->>TUI: 回到离线 mock 行为（与现有一致）
```

---

### 5. Anything UNCLEAR（假设与已显式关闭的不确定性）

1. **135M 模型的算术/代码质量是否足够通过 PRD 验收**：这是本设计唯一实质性风险。设计上通过 T02 的「模型质量门」实证关闭：若 `SmolLM2-135M-Instruct-Q8_0` 在 8 题随机算术 + 2 题代码上不达标，则在 T02 切换到 `SmolLM2-360M-Instruct-Q3_K_M`（223.8 MiB）并同步收紧 p7 备份清理策略（仅保留 1 份旧备份）。**不预先假定 135M 一定通过，也不因担心质量而引入宿主依赖。**
2. **llama.cpp 具体 pinned commit 与 GGUF 官方 SHA256**：设计阶段已核实 HF 文件的精确字节数与许可证；实现 T01 时由 `pins.env` 锁定具体 commit 与 SHA256，并写入 `provenance.json` 审计。
3. **构建机 `/glibc-lab/sysroot-p6` 中 `libstdc++.a` 是否随 cross2 GCC 15.2.0 提供**：标准 GCC 交叉工具链自带；T01 编译门卫会实证 `-static-libstdc++ -static-libgcc` 与 NEEDED 白名单，若环境变量缺失则立即失败并修正工具链参数，不放松门卫。
4. **是否需要修改 `aos-agent-chat` 的协议层**：本设计不需要；`settings.rs` fallback 仅为防御性小改。若实测发现 `message.part.delta` 与最终 `message.part.updated` 去重有误，优先修严格链服务端事件序列而非改 `bridge.rs`。

---

## Part B：任务分解

### 6. 依赖包列表（严格链可用 / 不可用与替代）

#### 6.1 严格链可用的系统库与自编译依赖

| 依赖 | 来源 | 用途 | 验证门卫 |
|---|---|---|---|
| `glibc` (`libc.so.6`, `libm.so.6`, `libpthread.so.0`, `libdl.so.2`, `librt.so.1`) | sysroot-p6（GCC 15.2.0 严格链） | C++ 运行时基础 | `readelf -d` NEEDED 白名单 |
| `libstdc++.a`, `libgcc.a` | cross2 GCC 15.2.0 自带（静态链入） | llama.cpp / cpp-httplib / nlohmann C++ 运行库 | `-static-libstdc++ -static-libgcc`，产物无 `libstdc++.so.6` / `libgcc_s.so.1` NEEDED |
| `llama.cpp`（pinned commit, MIT）自带 `vendor/cpp-httplib`、`vendor/nlohmann`、`vendor/hash`、`ggml` | 源码从官方仓库 pinned commit 拉取，构建期一次性校验 SHA | 推理 + HTTP/SSE + JSON + SHA256 自校 | 源码 SHA 固定、不下载预编译 UI（`LLAMA_USE_PREBUILT_UI=OFF`）、不开 OpenSSL |
| `systemd`（已在严格链 rootfs） | P3/P5 严格链自编 | `aos-inference.service` 服务管理 | `systemctl is-active` |

#### 6.2 严格链不可用项与替代方案

| 不可用 | 影响 | 替代 |
|---|---|---|
| Python 3 / `aos-opencode-bridge.py` | 不能跑宿主桥 | 单二进制 C++ `aos-strict-inference` 直接实现协议 |
| OpenSSL / GnuTLS / `libssl.so` / `libcrypto.so` | 无法 HTTPS / TLS | 仅 `127.0.0.1` 明文 HTTP（回环，无泄露面）；`-DLLAMA_OPENSSL=OFF` |
| `libstdc++.so.6` / `libgcc_s.so.1` | C++ 动态库不可运行 | 静态链入 GCC 15.2.0 自带静态库 |
| `curl` / `wget` / `sftp-server` | 无 HTTP 客户端 | 二进制内 cpp-httplib；SSH 侧用 `busybox nc -w 2 -z`；推理服务自带 `--status` 输出诊断 |
| `sha256sum` 裸命令 | 运行期无独立校验工具 | 二进制内 `vendor/hash` SHA256（启动自校）；构建机/旧栈用 `sha256sum` 生成与校验清单 |
| `nproc` | 无 CPU 核数探测 | 从 `model-registry.json` / unit `Environment=AOS_MODEL_THREADS=8` 读取 |
| `Go` / Node / Rust 运行期 | 不可用 | 不涉及；如启用兜底方案 B，Rust 走已验证的 `crt-static` shim 静态编译 |
| 现成二进制 / 宿主产物 / 来源不明权重 | 违反铁律 | 全部严格链源码自编译 + Apache-2.0 开源权重 pinned SHA |

---

### 7. 任务列表（有序、含依赖、归属与验收点；交工程师寇豆码 / QA）

> 严格遵循：≤5 个任务、每任务 ≥3 个相关文件、T01 为项目基础设施、依赖按实现顺序。

| ID | 任务名 | 归属 | 优先级 | 源文件 | 依赖 | 验收点 |
|---|---|---|---|---|---|---|
| **T01** | **项目基础设施与严格链构建底座**（配置 + 入口 + 依赖声明 + 模型固化） | 工程师（寇豆码） | P0 | `build/real-machine/strict-inference/pins.env`；`build/real-machine/strict-inference/model-registry.json`；`build/real-machine/strict-inference/llama-aos.patch`；`build/real-machine/strict-inference/CMakeLists.txt`；`build/real-machine/build-strict-inference.sh`；`build/real-machine/fetch-strict-model.sh` | — | ① `fetch-strict-model.sh` 从 pinned HF commit 下载 GGUF，SHA256/字节数与 registry 一致，`provenance.json` 含许可/来源；② `build-strict-inference.sh` 用 GCC 15.2.0 + sysroot-p6 交叉编译 llama.cpp 静态库与 `aos-strict-inference` 骨架，`readelf -p .comment` 含 `15.2.0`，NEEDED 仅 glibc 系列（无 `libstdc++.so.6`/`libgcc_s.so.1`/`libssl`/`libcurl`），`file` ELF64；③ 生成 `SHA256SUMS` |
| **T02** | **单二进制 OpenCode 协议推理引擎实现与模型质量门** | 工程师（寇豆码） | P0 | `build/real-machine/strict-inference/aos-strict-inference.cpp`；`build/real-machine/strict-inference/aos_strict_protocol.hpp`；`build/real-machine/strict-inference/aos-inference.service`；`build/real-machine/strict-inference/model-manifest.schema.json` | T01 | ① 启动自校 `/aos/models/<pinned>.gguf` SHA256（失败 fail-closed，不连宿主）；② 全部 11 个 HTTP/SSE 端点按 §3.1 实现，事件序列满足 `bridge.rs::belongs()/part()` 三条件；③ `--status` 输出 `MODEL_SHA_OK`/`MODEL=`/`READY=1`；④ **模型质量门**：8 道随机算术 ≥6/8 正确 + 2 道代码/文本非固定串；不达标则切换 360M Q3_K_M 并重跑门卫 |
| **T03** | **镜像注入、写盘门卫与宿主解耦** | 工程师（寇豆码） | P0 | `build/real-machine/inject-tui-network.sh`（改）；`build/real-machine/flash-tui-rootfs-to-realmachine.sh`（改）；`build/real-machine/wire-real-inference.sh`（改）；`compositor/crates/aos-agent-chat/src/settings.rs`（改） | T02 | ① rootfs 内 `AOS_TUI_NETWORK_MANIFEST.txt` + `AOS_STRICT_INFERENCE_MANIFEST.txt` 双清单自校 PASS；② `/etc/aos/opencode-engine.json` 与 `aos-agent-runtime.service` 生效 URL 均为 `http://127.0.0.1:4096`，**全链零 `192.0.2.160`**；③ 写盘把模型单份落 `/boot/aos/models/` 且 SHA 校验通过，不动分区表/ESP/BootOrder/Windows；④ `ACTION=rollback` 恢复 `AOS_OPENCODE_URL=http://127.0.0.1:1` 且停用推理服务 |
| **T04** | **QEMU 门禁与协议契约回归** | QA | P0 | `build/real-machine/verify-strict-inference-qemu.sh`；`build/real-machine/test-opencode-bridge.py`（改）；`build/real-machine/evidence/2026-12-23/strict-inference/qemu/SHA256SUMS` | T02, T03 | ① QEMU 冷启 + `AOS_TUI_NETWORK_MANIFEST.txt` 与推理清单自校 PASS；② `aos-inference.service` active，`aos-tui` banner/prompt 可见；③ `test-opencode-bridge.py` 对严格链服务全绿（事件序列、去重、授权、步骤流）；④ QEMU 内 ≥2 轮真实问答正确（QEMU 仅作门禁，不作最终真机结论） |
| **T05** | **真机严格链端到端实证与去宿主对照** | QA | P0 | `build/real-machine/verify-strict-inference-realmachine.sh`；`build/real-machine/evidence/2026-12-23/strict-inference/realmachine/path-A.txt`；`.../path-B.txt`；`.../path-C.txt` | T03, T04 | ① 路径 A：`:model` 为 `aos-strict/... [ready]`，≥2 轮真实问答正确、知识库沉淀原文非 mock；② 路径 B：停宿主 `ollama serve` + `aos-opencode-bridge.py`、屏蔽 `192.0.2.160:4096` 后全部 PASS，`LEDGER_VERIFY_PASS`、`NET_PROBE_OK`、六核心 service active，配置/监听/进程/日志无宿主残留；③ 路径 C：清单 SHA 自校 PASS、QEMU 门禁 PASS、`ACTION=rollback` 回离线 mock；④ 全程真机 SSH 自主完成，不反复要求用户重启，仅必要时一次性 `BootNext=0002` |

### 8. 共享知识（跨文件约定）

| 约定项 | 口径 |
|---|---|
| 监听地址 | **仅 `127.0.0.1:4096`**（回环）；禁止 `0.0.0.0`、禁止任何宿主 IP |
| 模型资产路径 | 严格链 `/aos/models/<pinned>.gguf`；旧栈 `/boot/aos/models/<pinned>.gguf`；**同一 p7 分区，不进 rootfs tar** |
| 配置路径 | `/etc/aos/opencode-engine.json`（`model`: `aos-strict/<id>`，`baseURL`: `http://127.0.0.1:4096/v1`）；`/etc/aos/inference/model-manifest.json`（含 SHA） |
| 服务单元 | `aos-inference.service`：`Before=aos-agent-runtime.service`；chat 单元 `After=` + `Wants=aos-inference.service`；`Restart=always`，日志 `/var/log/aos/inference.log` |
| 环境变量 | `AOS_OPENCODE_URL`（chat 侧，本机或 `http://127.0.0.1:1`）；`AOS_MODEL_THREADS`（默认 8）；`AOS_MODEL_CTX`（默认 2048）；`XDG_RUNTIME_DIR=/run/aos`、`XDG_STATE_HOME=/var/lib/aos/agent`、`XDG_CONFIG_HOME=/etc/aos`、`AOS_WILL_DIR=/var/lib/aos/will` 保持既有 |
| 模型标识 | `providerID = "aos-strict"`；`modelID = <registry.id>`；`:model` 形如 `Model: aos-strict/SmolLM2-135M-Instruct-Q8_0 [ready]` |
| SHA 清单口径 | 构建机/旧栈 `sha256sum -c AOS_TUI_NETWORK_MANIFEST.txt` 与 `AOS_STRICT_INFERENCE_MANIFEST.txt`；严格链运行期由二进制内 `vendor/hash` 自校 `model-manifest.json` 中 `model_sha256`；配方/产物/运行时三方逐字节一致 |
| 事件字段 | 所有会话级事件必须带 `properties.sessionID`；`message.part.updated` 的 `part` 必须含 `type:"text"`、`messageID`（属已声明 assistant message）、`text` 非空、`time.end` 存在；`cost` 恒 `0.0`（本机推理零费用，预算账本不退化） |
| 命名规范 | 会话 `ses_<16hex>`、消息 `msg_<16hex>`、part `prt_<16hex>`（与宿主桥一致，便于复用测试） |
| 知识库与验收隔离 | `knowledge.jsonl` 路径 `/var/lib/aos/agent/aos/agents/atlas/knowledge.jsonl`；验收必须备份→清空→恢复，且题目带唯一 nonce 防相似度回放 |
| 禁止项 | 禁止 `192.0.2.160` 出现在任何严格链文件/日志/进程；禁止宿主 Python 产物、现成二进制、预编译 UI、来源不明权重；禁止改分区表/ESP/BootOrder/Windows/NTFS |

### 9. 任务依赖图（Mermaid）

```mermaid
graph TD
    T01["T01 项目基础设施与严格链构建底座<br/>pins/registry/patch/build/fetch · 工程师"]
    T02["T02 单二进制 OpenCode 协议推理引擎<br/>cpp/hpp/service/schema + 模型质量门 · 工程师"]
    T03["T03 镜像注入、写盘门卫与宿主解耦<br/>inject/flash/wire/settings · 工程师"]
    T04["T04 QEMU 门禁与协议契约回归<br/>qemu gate/bridge tests · QA"]
    T05["T05 真机严格链端到端实证与去宿主对照<br/>A/B/C 路径证据 · QA"]
    T01 --> T02
    T02 --> T03
    T02 --> T04
    T03 --> T04
    T03 --> T05
    T04 --> T05
```

---

### 10. 待明确事项（无需用户拍板；给出默认建议以便不阻塞开发）

| 事项 | 默认建议（不阻塞开发） |
|---|---|
| 135M 模型质量若不达算术门槛是否升级到 360M Q3_K_M | **默认：T02 内按质量门实测自动决策**；135M 优先，不达标且 p7 余量/备份清理可控时升级 360M Q3_K_M，并在 `model-registry.json` 与清单中同步 pinned SHA；不向用户反复确认 |
| 是否保留宿主 ollama/bridge | **默认保留在宿主作开发对照，严格链镜像零残留**；路径 B 以停宿主服务+屏蔽 IP 证明无依赖 |
| 写盘窗口是否需要一次性 `BootNext=0002` | **默认仅在 T05 首次切换严格链镜像时允许一次**；后续全部经真机严格链 SSH 自主完成，不反复要求用户重启 |
| 模型是否随 rootfs 备份 | **默认不随**（独立 `/aos/models/`，单份落 p7）；理由是 p7 295.4M 余量硬约束，且仍属镜像发布包一体、开机即用 |

---

> 设计结论：以 **llama.cpp 严格链静态自编译单二进制 + Apache-2.0 138 MiB GGUF 独立落 p7 + 完整复刻 OpenCode HTTP/SSE 契约** 实现「配方 = 产物 = 运行时」的真机严格链真实推理。所有行为可通过真机严格链 SSH 自主复现，并在停宿主服务、屏蔽宿主 IP 后仍成立，永久关闭「依赖宿主」这一诚实边界。
