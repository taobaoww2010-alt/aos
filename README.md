# AOS

**从源码自建的操作系统。** 不是任何现有发行版的定制版或派生版。

> 当前版本：**2.1.0**（`v2.1.0`，P8 严格自举链开局）· 变更日志见 [`CHANGELOG.md`](CHANGELOG.md)
> **终极目标纲领见 [`docs/VISION.md`](docs/VISION.md)**（AOS 是什么、G1–G8、什么算做成）；**接手/研发进度权威报告见 [`PROGRESS-REPORT.md`](PROGRESS-REPORT.md)**（截至 2027-01-01），完整历史状态见 [`HANDOFF.md`](HANDOFF.md)；最新阶段进展见下方 [「阶段性成果（2026-12-23）」](#阶段性成果2026-12-23严格链推理闭环)（历史看板 [2026-12-21](#阶段性成果2026-12-21)）。

## 阶段性成果（2026-12-23，严格链推理闭环）

**推理后端纳入严格链** 已完成 T03/T04/T05 全闭环：真机不再依赖宿主推理桥/ollama/宿主 IP，严格链 rootfs 自带回环（`127.0.0.1:4096`）真实推理服务与 pinned 模型。

| 进展 | 状态 | 证据 |
|---|---|---|
| 严格链推理 ELF + 默认模型切 360M | ✅ 构建机 GCC 15.2.0 重编 `aos-strict-inference` sha256 `996f8124…b346`（NEEDED 仅 glibc，`.comment=15.2.0`）；`pins.env`/`model-registry.json`/协议头默认 `SmolLM2-360M-Instruct-Q3_K_M`（135M 降 fallback，质量门 5/8 未过） | `build/real-machine/strict-inference/` |
| T03 注入/写盘/wire 本机化 | ✅ `inject-tui-network.sh` 注入 ELF+`aos-inference.service`+`opencode-engine.json`+`model-manifest.json`+双清单；模型单份落 `/aos/models`；`wire` 默认本机 4096、verify 增 `--status` 自校与零宿主残留、rollback 用 `systemctl mask --now` 停推理回 `127.0.0.1:1` | `build/real-machine/{inject-tui-network,flash-tui-rootfs-to-realmachine,wire-real-inference}.sh` |
| T05 真机去宿主实证 | ✅ 路径 A 全链 verify（TUI 真实问答 `58+49=137`、`:model aos-strict/SmolLM2-360M-Instruct-Q3_K_M [ready]`、账本/联网/服务 active）；路径 B 宿主推理不可用对照仍 PASS；路径 C 双清单自校 → rollback 回离线 mock → 恢复 | `build/real-machine/evidence/2026-12-23/strict-inference/realmachine/` |
| 协议契约 | ✅ 经 SSH 隧道对真机严格链服务 `test-opencode-bridge.py` 18/18 PASS（`BRIDGE_CONTRACT_OK`） | `.../evidence/2026-12-23/strict-inference/contract/` |
| T04 QEMU 门禁 | ✅ 构建机自编 QEMU 7.2.0 TCG（`build-qemu72-tcg.sh`，`-cpu max` 提供 AVX2）冷启：内核/TUI/双清单/服务 active/仅回环监听/`--status`/`/config`+`/health`/零宿主残留全过 `STRICT_INF_QEMU_RESULT: OK` | `.../evidence/2026-12-23/strict-inference/qemu/` |
| 基准与资源（P2-02/P1-04） | ✅ 真机 3 题单轮总时延 389/432/500ms（中位 432ms ≪ ≤15s 目标），算术与代码题全对；推理进程 RSS≈487MiB、12 线程、NRestarts=0 | `.../evidence/2026-12-23/strict-inference/bench/` |
| 主动主体闭环第一步：`aos-goald` | ✅ 严格链 C 工具（GCC 15.2.0，纯 libc，sha256 `1747c5dd…`）：长期目标 `rules.jsonl` + 7 传感器（磁盘/内存/负载/温度/进程/uptime）+ 去抖/冷却 + `log/notify/exec` 动作 + `events.jsonl` 审计；**真机无 LLM/无 TUI 自动触发**并记账，规则与冷却落 `/var/lib/aos/goal` 跨重启；QEMU 7.2 门禁 `STRICT_INF_QEMU_RESULT: OK`（tar `23bb28a6…`，双清单 28+4） | `build/agent-core/aos-goald.c`、`build/agent-core/test-aos-goald.sh`、`.../evidence/2026-12-23/proactive-goal/` |
| 自然语言 → 长期目标（TUI） | ✅ `aos-agent-chat` 新增 `Route::Goal`：TUI 说「磁盘剩余少于 200MB 每小时通知我」→ 直达 `aos-goald add`（不调 LLM，支持 GB→MiB/负载×100/分钟→秒、`持续 N 秒` 去抖、`每 N 分钟` 冷却、同 id 幂等更新、列表/取消）；单测 51 passed；**真机 TUI 实证**创建/更新/自动触发/查询/取消全通，static-pie 新版 sha256 `4c88f1ab…`，清单 28/28+5/5；QEMU 7.2 门禁增 `QEMU_NL_GOAL_*` 断言 `STRICT_INF_QEMU_RESULT: OK`（tar `9ad6c317…`） | `compositor/crates/aos-agent-chat/src/controller.rs`、`main.rs`、`.../evidence/2026-12-23/proactive-goal/natural-language-goal.txt` |
| 包 A · 账本审计 + TUI 通知 + 新传感器 | ✅ 目标增删改/触发经 `aos-core` socket 写入 will 账本（`goal.rule.*`/`goal.event.*`，哈希链 `LEDGER_VERIFY_PASS entries=13`，`state.toml` 不动）；`aos-tui` 读 `notify.jsonl` 游标展示 `[NOTIFY]` 行 + `:notify`；`aos-goald` 增 `svc:<unit>` / `http:<port><path>` 传感器与 NL 短语；单测 52 passed、goadd 测试 11 项 PASS；QEMU 门禁 8 项新断言 `STRICT_INF_QEMU_RESULT: OK`（tar `c5be135b…`） | `build/agent-core/aos_core.c`、`aos-goald.c`、`compositor/crates/aos-tui`、`.../evidence/2026-12-23/proactive-goal/packageA-will-ledger-tui-notify.txt` |
| 包 B · G4 经验沉淀 + 失效修正 | ✅ 严格链 C 工具 `aos-distill`（纯 libc，GCC 15.2.0，sha256 `583c4dab…`）：账本 → `mind/experiences.jsonl`（`Verdict::Failed`）+ `skills-drafts/*/SKILL.md`（`parse_skill_md` 兼容）+ `APPROVED`/`INVALIDATED` + `distill.jsonl` 审计；exec 失败→修复技能草稿→修复验证 3 次成功 `gate=hold:attribution`→TUI `:mind`/`:approve`→Active→回归失败自动失效（`retired/too_many_failures` + 经验 `downweighted`）；`aos-distill.timer` 15s 周期自动归纳；`aos-ipc` 57 / `agent-chat` 52 passed、`test-aos-distill.sh` 7 组 PASS；真机 `LEDGER_VERIFY_PASS entries=24`、3 条真实目标保留、`state.toml` 不动；QEMU 门禁 12 项新断言 `STRICT_INF_QEMU_RESULT: OK`（tar `662e27bd…`） | `build/agent-core/aos-distill.c`、`compositor/crates/aos-tui`、`compositor/crates/aos-ipc/src/mind.rs`、`.../evidence/2026-12-23/proactive-goal/packageB-knowledge-lifecycle.txt` |
| 包 C · ESP32 最小身体（VISION §9 终局场景） | ✅ 真机实证 + RV32/x86 QEMU 双门禁 | 从源码自建 `riscv32-unknown-elf` 工具链（binutils 2.44 + GCC 15.2.0 + picolibc 1.8.6，`build-riscv32-toolchain.sh`）；同一核心 `aos_core.c` ABI 1 换身体：`esp32_body.c`+`port_bare.c`+板级 HAL → `esp32-body-rv32.elf`（RV32IMC，sha256 `96c7e108…`，QEMU virt 门禁 `BODY_RV32_RESULT: OK`）/`aos-body-sim`（`bba83b83…`）+ `aos-body-bridge`（`1450c663…`）→ `/run/aos/body/{temp_c,hum_pct,body}`；`aos-goald` 增 `body_temp_c`/`body_hum_pct`（120s 过期门卫）；自然语言「阳台/环境温度」→ `body_temp_c`（`agent-chat` 53 passed，sha256 `ce86ebc9…`）；真机 TUI 建 `goal-body-temp-gt-35` → 31℃ 不触发 → 36℃ 触发 `[NOTIFY]` + will 账本 `entries=26`，停 LLM/UI+重启 goadd 后规则仍触发（终态 `entries=31`、4 目标保留）；x86 QEMU 增 12 项断言 `STRICT_INF_QEMU_RESULT: OK` | `build/agent-core/esp32_body.c`、`port_bare.c`、`aos-body-bridge.c`、`build-riscv32-toolchain.sh`、`build-body.sh`、`.../evidence/2026-12-23/proactive-goal/packageC-*.txt` |
| 包 D · 地基收尾（规则权限模型 + `WillRollback` + `aos-recipe` 事务回滚） | ✅ 真机增量实证 + QEMU/RV32 双门禁 | `aos-goald` 增 `policy.conf`（exec actor/前缀白名单、配额/频率闸/重试死信 `dead.jsonl`/`dead`/`policy` 子命令、`--priority`、日志轮转、rlimit+进程组超时，sha `bb1bf5fe…`）；严格链 C `aos-core` 增 `WillRollback` 真恢复 `state.toml` + rollback 账本行 + 修 load bug（`d386b35d…`）；`aos-tools` 增 `willrollback`（`9834b3df…`）；新严格链 C 工具 `aos-recipe`（`9022cd8c…`：#11 改配方→生效→验证→失败自动回滚→history）+ `aos-body.service` 读 `body.env`；`aos-body-sim` 随新 core 重编（`26c51fba…`）RV32 ELF `84ac5720…`；QEMU 门禁 `QEMU_D_*`/`QEMU_RB_*`/`QEMU_RECIPE_*` `STRICT_INF_QEMU_RESULT: OK`、RV32 `BODY_RV32_RESULT: OK`；真机 7 服务 active、`LEDGER_VERIFY_PASS entries=35`、recipe `history=4`；slim tar 重打 `606c0cf2…`（87,470,080 B，清单 35 项 + 严格链 4 项） | `build/agent-core/aos-recipe.c`、`aos-goald.c`、`aos_core.c`、`aos-tools.c`、`.../evidence/2026-12-23/proactive-goal/packageD-*.txt`、`qemu-pkgD-*` |
| 包 E · 能力发现与授权租约 + 通知出箱投递（G6/G8，VISION §9 第 2/3/4/6 步） | ✅ QEMU/RV32 门禁 + C 单测；**真机增量验证 BLOCKED**（缺 `AOS_REALMACHINE_ROOT_PW`，未登录/未部署） | 严格链 C `aos-caps`（`3346da2a…`：`discover`/`resolve`/`grant`/`grant-auto`/`release`/`status`、租约与 `cap_actors`/`max_leases`、`notify-lan.json` 仅回环/私网白名单、`cap.grant.*`/`cap.release.*` 审计）+ `aos-notify-d`（`92ea347c…`，`aos-notify-d.service` `f6aa3812…`：`notify.outbox.seen` 游标、`channel=phone-lan` 回环 HTTP/1.0 POST、5s/仅 2xx、3 次死信 `dead.jsonl`、`delivery_id` 幂等）+ 重编 `aos-goald`（`4d81383c…` 联动 grant/release、`channel`/`delivery_id`）与 `aos-core`（`9f05ce32…` 白名单扩 `cap.grant.*`/`cap.release.*`/`notify.delivery.*`）；三套 C 单测 16+7+5 项 PASS、`aos-ipc` 60 passed；QEMU `STRICT_INF_QEMU_RESULT: OK`（26 项 `QEMU_E_*` 无 degraded、`LEDGER_VERIFY_PASS entries=34→36`、CGI `127.0.0.1:18888` 实收 1 条不重发）、RV32 `BODY_RV32_RESULT: OK`；清单 38 项、slim tar `0ecaeac8…`（87,562,240 B）；「手机提醒」为受控本机回环 HTTP 通道，非真实手机推送网关 | `build/agent-core/{aos-caps.c,aos-notify-d.c,aos-notify-d.service,aos-goald.c,aos_core.c}`、`.../evidence/2026-12-23/proactive-goal/packageE-*.txt` |

| 包 F · 能力/授权 TUI 与自然语言入口（2026-12-24） | ✅ 单测 59+60 + QEMU `QEMU_F_*` 10 项；**真机 BLOCKED** | `aos-agent-chat` `Route::Capability`（`extract_cap` 置于 Rollback 之前）+ `aos-tui` `:caps`/`:grant`/`:release`；`aos-agent-chat` `3e7985b5…`、`aos-tui` `df2dfb72…`；tar `290658b0…`（38 项清单） | `compositor/crates/aos-agent-chat`、`compositor/crates/aos-tui`、`.../evidence/2026-12-24/proactive-goal/` |
| 包 G · 严格链图形桌面 `aos-desktop`（2026-12-24） | ✅ 单测 52 + QEMU 截图/发键门禁 `STRICT_INF_QEMU_RESULT: OK`（`QEMU_G_*`、PPM amber 2370/3428）；**真机 BLOCKED** | fbdev 直写 + evdev 键盘 + 内嵌 4 档字形图集 + DECK 视觉（顶栏 F1–F6、左 72% 主区、右 28% 坞 5 卡、底 `aos>` 输入行、6 视图、`SIGUSR1` PPM 快照）；`aos-desktop@tty1.service` 取代 `aos-tui@tty1`（TUI 保留回退）；清单 40 项；tar `f887f7fd…`（90,511,360 B） | `compositor/crates/aos-desktop`、`build/real-machine/{build-desktop.sh,gen-desktop-font-atlas.py}`、`deliverables/software-company/aos-desktop-package-g-2026-12-24.md`、`.../evidence/2026-12-24/desktop/` |
| 包 G2 / G2b · 桌面 v2「MÖBIUS」粒子莫比斯环（2026-12-24） | ✅ 单测 64 + QEMU 门禁 `STRICT_INF_QEMU_RESULT: OK`（`QEMU_G_VIEW=result`、`KNOW2=9`、PPM amber 3285/4886、DIFF 188912）；**真机 BLOCKED** | 结果优先：仅 `Result`（默认）/`Knowledge` 两视图；居中结果面板 + 背景 **4,920 粒**立体莫比斯环（**无线条**，`mobius.rs`）；`Knowledge` 显示 `KNOWLEDGE`=经验+技能、`CAPABILITY`=可用/总数 + 明细/列表；状态行增 `know_*/caps_*/goals/ledger/rot_deg`；`aos-desktop` 2,732,376 B `3efb249d…`；tar `1f4b4c42…`（90,306,560 B，40+4 项） | `compositor/crates/aos-desktop`（`mobius.rs`/`state.rs`/`views.rs`/`main.rs`）、`.../evidence/2026-12-24/desktop-mobius/` |
| 包 G3 · 桌面 v2.2「WORLD」：世界地图背景 + 全球知识粒子流 + 连续自转（2026-12-24） | ✅ 单测 77 + QEMU 门禁 `STRICT_INF_QEMU_RESULT: OK`（`KNOW2=8`、PPM amber 3251/4934、DIFF 224895）；**真机待同步** | 点阵世界地图（Natural Earth 1:110m land 公有领域离线栅格化内嵌 `world_data.rs`，钢青/蓝灰点阵、无国界/无地名/0 amber、示意底图）铺满背景；37 个全球知识枢纽错开发射知识粒子流（亮头+14 颗渐隐尾珠、弧线飞行、知识 cyan/能力 amber、在飞 10–18 条、到达 0.45s 微光、无线条）飞向旋转中的环上节点；莫比斯环连续自转（`rot_yaw` 弧度）；`--dump` 增 `--rot DEG`/`--t SEC`；`aos-desktop` 2,807,688 B `cd88566a…`；tar `c06a7e13…`（90,388,480 B，40+4） | `compositor/crates/aos-desktop`（`world.rs`/`world_data.rs`/`streams.rs`/`mobius.rs`）、`build/real-machine/gen-world-mask.py`、`.../evidence/2026-12-24/desktop-world/` |
| 包 G5 / G5b / G5c · 桌面「NIGHT ATLAS 夜航星图」+ 严格链 Wi-Fi 修复（2026-12-24 ~ 12-25） | ✅ 单测 93+2 + QEMU 门禁 `STRICT_INF_QEMU_RESULT: OK`（G5b/G5c 均 PASS；G5c PPM amber 2655/3711、DIFF 422500）；**真机 PASS（2026-12-25）** | 信息回到画面：青色夜光海岸线世界地图（`coast_cells()` 预计算海岸格）+ 琥珀景深莫比斯环（5,472 粒）+ 极光弧珠链（32 珠、五大洲在飞 22–27 条）+ 37 城市光点；**底部字幕带 + 左侧抽屉**（默认收起，`+N EARLIER - F1 HISTORY` 置顶左对齐，`NOTE` 行）；`aos-desktop` 2,863,232 B `8dd05c23…`；G5b 修占位 PSK/测试 DNS/`root/.ssh` 属主回归；G5c 修 wpa `psk` 尾部多引号（chroot 实测 len 13→11）+ 2 条 PSK 格式门卫；pkgG5c tar `e9d5b6ab…`（90,439,680 B，40+4）；真机：写盘 `TUI_FLASH_DONE` → 26s 上线 `.102` → `wpa_state=COMPLETED` → root SSH 登录成功 → `desktop-status` `w=2560 h=1600 state=ready` → `SIGUSR1` 快照目视齐全 | `compositor/crates/aos-desktop`（`world.rs`/`mobius.rs`/`streams.rs`/`views.rs`/`main.rs`）、`build/real-machine/flash-tui-rootfs-to-realmachine.sh`、`.../evidence/2026-12-24/desktop-atlas-g5c/`、`.../evidence/2026-12-25/real-machine-g5c/` |
| 包 H1 · 「查一下并讲清楚」最小闭环（2026-12-26 ~ 12-28，`0ac5b97`） | ✅ 单测 113+2 + QEMU 门禁 `STRICT_INF_QEMU_RESULT: OK`（`QEMU_H_*` H-C/H-D 全过、PPM amber 3286、DIFF 1719920/1697398；证据 10/10 自校）；**⚠️ 真机 H1 待验证 / BLOCKED**（`.102/.113` 自 12-25 后离线，未写盘 pkgH1、未真机取数阅读） | 新严格链 C 工具 `aos-net`（`fetch\|read`：租约核对 `web.read`/`net.fetch` fail-closed、HTTP/1.0 GET 仅 UTF-8、HTML→文本、账本审计；43,680 B `abf8d624…`）；`aos-caps` discover 16 项（+`net.fetch`/`web.read`）、默认 `cap_actors=root,agent,desktop,tui`；`aos-core` 白名单 +`net.fetch.*`/`web.read.*`；桌面 CJK 字模 v2（`atlas.bin` 2,518,647 B `6f39559c…`：ASCII 95×4 档 + GB2312 符号+一级汉字 4,437 字×{18,26} 4bpp，Noto Sans CJK SC OFL）+ **READER 第三视图**（F3 进入，分页/翻页/Esc，`reader_page/reader_pages/reader_chars/reader_cjk`）+ `:read <http://url>`/`:grant web.read`/`:release <rule>`；`aos-input` 独立输入线程修 H-D 丢键；`aos-tui` 增 `:read`；pkgH1 tar `c522ae25…`（93,163,520 B，1290 成员，41+4 清单），`flash` `TAR_SHA=c522ae25…` | `build/agent-core/{aos-net.c,aos-caps.c,aos_core.c,test-aos-net.sh,test-aos-caps.sh}`、`compositor/crates/aos-desktop/src/{reader.rs,font.rs,input.rs,views.rs,state.rs,main.rs}`、`compositor/crates/aos-desktop/assets/atlas.bin`、`.../evidence/2026-12-26/pkg-h1-qemu/` |
| 包 H1.5 · 「查一下 · 接着看」（2026-12-28，`6980601`） | ✅ 单测 121+5 + QEMU 门禁 `STRICT_INF_QEMU_RESULT: OK`（`QEMU_H15_*`：gz/gbk/big5/br/bad-encoding、resolve 6 组、`:ask/:follow/:find`；账本 entries 66→69；证据 14/14 自校）；**⚠️ 真机 H1/H1.5 均未验证**（`.102/.113` 离线，未做任何 H1.5 真机操作） | `aos-net` 增自包含 gzip/deflate（RFC1951/1952/1950）+ GB2312/GBK→UTF-8（7,445 码位）+ `resolve`/`read --query` 确定性 NL→URL（`--search` > `AOS_NET_SEARCH` > `/etc/aos/net.conf`）+ `--url-out`/`--links-out`（`<a href>` 仅 http/去重/≤64）+ `NET_READ` 尾追 `enc= charset= bad= links=`（73,352 B `3671f52a…`；不扩权，`aos-caps`/`aos-core` 未改仍 16 项）；桌面字集 **v3**（`atlas.bin` 4,201,032 B `f35879fe…`，GB2312 全 7,445 字，「渲」命中）+ READER `:ask <query>`/`:follow <n>`/`:find <text>` + `reader_links= reader_missing=`（27 键）+ host 行 `LINKS <n>`（`aos-desktop` 7,242,472 B `81ac26fc…`）；`aos-tui :ask`（2,527,232 B `01041c84…`）；新 `build/real-machine/net.conf`（出厂仅注释）→ `/etc/aos/net.conf`，清单 **42 项**；pkgH15 tar `065823ff…244f`（94,904,320 B，1291 成员，42+4），`flash` `TAR_SHA=065823ff…` | `build/agent-core/{aos-net.c,aos-gbk-table.h,gen-gbk-table.py,test-aos-net.sh}`、`build/real-machine/{net.conf,inject-tui-network.sh,gen-desktop-font-atlas.py}`、`compositor/crates/aos-desktop/src/{font.rs,reader.rs,state.rs,views.rs,main.rs}`、`compositor/crates/aos-tui/src/main.rs`、`.../evidence/2026-12-28/pkg-h15-qemu/` |
| 包 H2 · 「连上真站」HTTPS 最小闭环（2026-12-31 ~ 2027-01-01，`3e424f1` / `62f63fa` / `7c7e75c` / `8ec3f60`） | ✅ 单测 25+128+6 + QEMU 门禁 `STRICT_INF_QEMU_RESULT: OK`（`QEMU_H2_*`，证据 34/34 自校）+ **真机 PASS（2027-01-01，证据 11/11 自校）** | `aos-net` 静态链接严格链自编 OpenSSL 3.5.10（`NEEDED` 仍仅 `libc.so.6`，5,583,632 B `b1ed1df2…`）：默认验真（链+主机名+有效期，无 skip-verify）、CA `--cacert` > `AOS_NET_CAFILE` > `/etc/ssl/certs/ca-certificates.crt`、`verify=20/10/62/64`、`tls-handshake-failed`、`tls-downgrade`、`scheme=` 审计、https resolve 模板；系统 CA bundle（167,431 B / 112 张 `abdbee3f…`）进 rootfs（清单 **43 项**，tar `f13b902a…`，1294 成员）；桌面 TLS 失败文案 + NO SEARCH ENDPOINT 指引（7,244,480 B `a5ce01bb…`）、TUI HELP `:read https`（2,527,296 B `e0b386d8…`）；不扩权（`aos-caps`/`aos-core` 未改仍 16 项）；真机：真实站点 qq/163/ifeng https 取数（gzip）、fixture 契约矩阵全过、账本 `entries=53`、TUI `:ask`/`:read`、桌面 2560×1600 快照 | `build/agent-core/{aos-net.c,aos-tls-fixture.c,build-tls-fixture.sh,tls-pin.txt,h2-certs/}`、`build/real-machine/ca-certificates.crt`、`.../evidence/2026-12-31/pkg-h2-qemu/`、`.../evidence/2027-01-01/real-machine-h2/` |
| 包 H2.5d · 桌面改动态链接二进制（2027-01-01，`a5d0316` / `cdde633` / `22ad0e9`） | ✅ QEMU 门禁 `STRICT_INF_QEMU_RESULT: OK`（tar `8f2848e3…ce2fb`，1295 成员）+ **真机 PASS（证据 4/4 自校）** | `aos-desktop` 从 static-pie 改**动态链接 PIE**（源码零改动、像素渲染形态不变，`--dump` 两尺寸自检）：5,949,200 B `47f99aee…fb17`（较静态 −17.9%）、NEEDED 白名单 {libgcc_s, libm, libc, ld-linux} 禁 libstdc++；Rust std 无条件链 `-lgcc_s` → 严格链同源补建 shared libgcc（新 `build-libgcc-shared.sh`，`libgcc_s.so.1` 1,387,416 B `893df06d…2483`，NEEDED 仅 libc）进 rootfs（清单 43→**44 项**）；flash 门卫桌面 NEEDED 白名单 + 无 readelf 时 staging `ld-linux --list` 回退（sed 兼容行首 TAB）；QEMU H2 段 rot 判定改轮询（TCG 渲染饥饿）；真机双清单 44/44+4/4 全 OK、rot 自转 297→355→52、2560×1600 快照全要素、https 回归 `status=200 scheme=https`；**功能冻结**：默认搜索引擎/拼音 IME 不再做（`wip/pkg-h25-feature-freeze` 存档），主线转 G6 能力热插拔 → G4 知识主体 → G5 目标执行器 | `build/real-machine/{build-desktop.sh,build-libgcc-shared.sh,inject-tui-network.sh,flash-tui-rootfs-to-realmachine.sh,verify-strict-inference-qemu.sh}`、`.../evidence/2027-01-01/real-machine-h25d/` |
| 包 G6 · 能力热插拔（2027-01-01，`b1dd6b0` / `beeedcf` / `1b23866` / `72b439a`） | ✅ 单测 **30/30** + QEMU 门禁三轮 `STRICT_INF_QEMU_RESULT: OK`（pkgG6 tar `1f4aee97…4757`，1296 成员，45+4 清单）+ **真机 PASS**（45/45+4/4 自校；creg install/discover/grant/disable 释租/enable/verify ok=1 layers=3/remove/重装全生命周期；账本 `LEDGER_VERIFY_PASS` cap.registry.* 5 行；https qq.com 回归；桌面快照自转目视全要素） | 新严格链工具 `aos-creg`（41,136 B，NEEDED 仅 libc）：能力包=自包含目录、**目录即事务单元（rename 原子提交）**、install fail-closed（拒 symlink/硬链/设备/路径逃逸/超限）、disable/remove **自动释放租约**、verify 配方=产物=运行时三层；`aos-caps discover` 扫注册表（disabled→可见不可授权）；账本新前缀 `cap.registry.*`；能力运行时增删，不再整包重刷 rootfs |
| 包 G4 · 知识服役回流/泛化（2027-01-01，`c2adea6` + 真机证据） | ✅ 单测 **9 组** + Rust 三 crate **157 PASS** + QEMU 门禁 R11 `STRICT_INF_QEMU_RESULT: OK`（pkgG4 tar `ecc6cfab…0e7f`，1296 成员，45+4 清单）+ **真机 PASS**（4 件 ELF 文件级增量替换 + 清单 45/45+4/4 自校；训练 3/1→approve→active → 服役 svc=2/0 tasks=2 generalized=1 → 回滚 hold:service + 审计 → 自愈 active + 审计 → 账本 entries=19 → https qq.com 200 → 桌面两帧自转目视全要素） | 技能激活后不再是「终身制」——**服役数据回流闭环**：`aos-distill` 归因 `reason="skill:<name>"` WillPatch → 独立 `skillsvc.<name>` 服役 subject（训练统计零污染）；SKILL.md frontmatter 增 `service_success/service_failure/tasks/generalized`（泛化=tasks≥2 且零失败，门④素材）；状态机=最近一次服役失败 → `hold:service`（直达路由自动停用劣技能）→ 最近一次成功自愈回 active（不需人审），`service_degraded/service_recovered` 审计只记真实迁移；**修包 B 遗留错位**：agent-chat knowledge 目录错位致 distill 技能永不可直达消费 → `AOS_KNOWLEDGE_DIR` 口径（默认 `/var/lib/aos`）；mind.rs 契约向后兼容；详见 §4.21 |
| 包 G5 · 目标执行器 `aos-plan`（2027-01-02，`ce21896` / `0b24948` / `9bd662b` / `c3c0b19` / `9f45775` / `41c79ce` / `bbef1f5` / `d1e6f24`） | ✅ 单测 **9 组**（`test-aos-plan.sh`）+ Rust 四 crate **294 PASS** + QEMU 门禁 R3 `STRICT_INF_QEMU_RESULT: OK`（pkgG5 tar 100,853,760 B / 1297 成员 / `5b90e426…9829`，46+4 清单）+ **真机 PASS**（4 件 ELF 文件级增量替换、46/46+4/4 自校、正例 done / 负例 failed→rolled-back / cancel / skill-direct `"reason":"skill:rmg5skill"` 同契约回流、`plan.*` 16 行、`PLAN_LIST count=4`、账本 entries=38→https 回归 42、桌面两帧自转且字幕带 `NOTIFY: svc done`） | 冻结路线第三步（G6→G4→G5），补「多步有序执行 + 计划级验证/回滚/回流」：严格链纯 libc 新工具 **`aos-plan`**（`/var/lib/aos/plan/<id>.plan` tab 严格格式，`new/run/status/list/cancel/rollback`，4 类步骤 goal-rule/skill-direct/recipe-apply/notify，verify 谓词 file-exists/goal-present/recipe-status，retry+onfail+断点续跑+逆序 rollback，skill-direct fail-closed 且账本记账成功才算执行）；账本新前缀 `plan.<id>.<event>`（core 白名单扩 `plan.`）；`aos-ipc` `PlanSummary` 契约 + `PLAN <id> <status> <ok>/<total>` 桌面行；agent-chat `extract_plan()` 确定性中文语序解析（2..=4 步、未知歧义回退 LLM）+ `execute_plan()` 调 `aos-plan new→run`；G4 `aos-distill` **零改动复用**服役归因（reason 改 `skill:<真实技能名>`）；清单 45→**46 项**；详见 §4.22 |

**诚实边界**：① **p7 余量充足**——曾在模型落盘后仅剩 ~62M；2026-12-23 先就地清理构建残留（`/usr/include`、`/usr/share/i18n`、`/usr/share/doc`、`/usr/lib{64}/*.a` 约 43MiB），再清理子目录外两份过期 rootfs 备份、保留最近一份回退 `.pre-tui-wifi`；p7 现用 572MiB / 空闲 **334MiB（63%）**；`inject-tui-network.sh` 已内置 `SLIM_ROOTFS` 裁剪；**包 D 已重打 slim tar `606c0cf2…`（87,470,080 B，网络清单 35 项 + 严格链 4 项，解包复核全 OK）**，`flash-tui-rootfs-to-realmachine.sh` `TAR_SHA` 与包 C/D 写盘门卫已同步，但**真机重刷尚未执行**——当前真机运行严格链（`BootCurrent` 非旧栈 0004），写盘脚本要求回旧栈后执行，需用户明确授权；真机现为等价增量部署（包 D 新件 `aos-core`/`aos-tools`/`aos-goald`/`aos-recipe`/`aos-body-sim`/`aos-body.service`，旧版备份 `.bak-pkgD`）；② **凭据轮换未执行**——公开仓库已两轮全历史脱敏，但旧凭据必须人工轮换，见 [`SECURITY-ROTATION.md`](SECURITY-ROTATION.md)；③ QEMU 门禁验证到冷启/服务/监听/`--status`/HTTP 身份，真实问答与 SSE 契约由真机（T05）实证；④ 旧栈宿主桥（`192.0.2.160`）仅保留为开发对照，不参与严格链；⑤ 包 C 身体在真机侧是**同一固件源码的 x86_64 宿主仿真板**（虚拟传感器输入 + TUI `[NOTIFY]` 通道），真实 ESP32-C3 硅片烧录/外设/ESP-IDF 预编译 Wi-Fi 协议栈/物理传感器/flash 持久化均未验证（UNVERIFIED 边界）；RV32 固件仅在 qemu-system-riscv32 `virt` 板验证（同 RV32IMC ISA，非 esp32c3 machine）；⑥ 包 D 诚实边界：规则 `actor` 为 CLI 声明身份，真实权限仍由状态目录/服务属主决定；`aos-recipe` 的「重编」在真机体现为配方落盘 + 重启服务；两套 will 账本并存（Rust `aos-comp-headless` 网关 `/var/lib/aos/will` 空目录 vs 严格链 `aos-core` `/var/lib/aos/will.jsonl`，`WillRollback` 落后者）；⑦ **包 E 诚实边界**：真机增量验证 **BLOCKED**（缺 `AOS_REALMACHINE_ROOT_PW`，未登录/未部署/未伪造真机证据，仅 QEMU/RV32 门禁 + 构建机单测通过，新 slim tar `0ecaeac8…` 清单 38 项已就绪、真机 p7 全量重刷待授权）；「手机提醒」为受控本机回环 HTTP 通道，非真实手机推送网关；真实 ESP32-C3 硅片/ESP-IDF/物理传感器未验证、actor 非内核级隔离、无多小时长稳、凭据轮换仍未做。⑧ **真机状态（2027-01-01 实测包 H2，真机 PASS）**：2027-01-01 真机在线，旧栈 `.113` 写盘 pkgH2 → 严格链 `.102` 上线；真实站点 https 取数、fixture TLS 契约矩阵、TUI `:ask`/`:read`、桌面 2560×1600 快照均实测（证据 `evidence/2027-01-01/real-machine-h2/` 11/11）；**包 H1/H1.5 的独立真机实证仍未做**（H2 轮顺带覆盖 gzip/链接计数/resolve/TUI 路径；GBK 真机页与桌面 `:follow/:find` 未单独复测）。桌面无鼠标/触控、单显示器、fbdev 32bpp fail-closed、无长稳测试；世界地图为 Natural Earth 1:110m land 公有领域数据离线栅格化**示意性海岸线**（无国界、无地名、不联网）；旧栈需再重启回落 `BootOrder 0004` 才上线。⑨ **包 H1 诚实边界**：桌面已从 ASCII-only 升级为**纯 ASCII + GB2312 符号区/一级汉字（4,437 字）CJK 字模**（二级汉字如「渲」与繁体/扩展区显示 tofu），新增 READER 第三视图与 `:read/:grant/:release`；**非目标**：HTTPS/TLS、gzip/deflate、cookie/POST/表单、JS/CSS/DOM、图片/视频/语音、链接提取、NL→URL 解析、GBK 等非 UTF-8 转码；`aos-net` 仅 HTTP GET 单请求（≤3 跳重定向、正文 ≤1 MiB、超时 10s）；pkgH1 仅 QEMU 7.2 级验证（证据 10/10），**真机 H1 写盘/增量部署/取数/阅读/2560×1600 快照均未做，不得写成真机 PASS**；凭据轮换仍未做。⑩ **包 H1.5 诚实边界**：`aos-net` 增 gzip/deflate、GB2312/GBK 转码、确定性 `resolve`（不联网/不查租约/不写账本）与链接提取，桌面字模升 v3（GB2312 全 7,445 字，「體」等繁体仍 tofu）、READER 增 `:ask/:follow/:find`；**H1.5 当时仍无 HTTPS/TLS**（已由包 H2 补齐，见 ⑪）、**无默认搜索引擎**（出厂 `/etc/aos/net.conf` 仅注释，开箱 `:ask` 报 `no-search-endpoint`，须配 `search_endpoint=`）、**无 IME**（桌面键盘仅 US ASCII，中文查询由 CLI `--query` 与 GBK 页面覆盖）、GBK 仅 GB2312 7,445 码位（扩展区/繁体→U+FFFD 或拒，big5 仍 `unsupported-charset`）、解压截断时不做 CRC32/adler 校验、链接仅 http/≤64/https 丢弃/无内联角标/无历史栈；pkgH15 仅 QEMU 7.2 级验证（证据 14/14），**H1/H1.5 的独立真机实证未做**（H2 真机轮已顺带覆盖 gzip/链接计数/resolve/TUI `:ask`/`:read`）；凭据轮换仍未做。⑪ **包 H2 诚实边界**：HTTPS 仅到「默认验真 + 系统 CA + 失败契约 + `scheme=` 审计」的最小闭环，仍无 TLS 会话复用/证书自举报价/企业代理、无默认搜索引擎（出厂 `/etc/aos/net.conf` 仅注释，开箱 `:ask` 报 `no-search-endpoint`）、无 IME、GBK 仅 GB2312 7,445 码位、链接仅收 http/≤64/无内联角标/无历史栈、cookie/POST/JS/CSS/DOM/图片/视频/语音仍不支持；真机桌面交互键未驱动（严格链无 `/dev/uinput`，由 QEMU `H2-D` + 128 单测覆盖）；`tls-downgrade` 真机未单测（QEMU 覆盖）；`aos-caps` manifest detail 仍沿用 H1 文案（`aos-caps.c` 未改，能力仍 16 项）；写盘脚本曾因 CA 期望 sha 多写一个 `d` 在真机首轮被拦（已修 `7c7e75c`，首轮失败日志保留在证据目录）。⑫ **包 H2.5d 诚实边界**：动态化仅桌面（`aos-tui`/`aos-headless`/`aos-chat` 与全部严格链 C 工具仍 static-pie/NEEDED=libc）；`aos-desktop` 源码零改动（单测 128/0/1 与渲染行为不变）；`libgcc_s.so.1` 为严格链同源 GCC 15.2.0 + 严格 sysroot 补建产物（非发行版二进制，rootfs 首个动态链接共享库，清单 44 项新增行）；功能冻结：默认搜索引擎与桌面 IME/拼音输入不再做（`wip/pkg-h25-feature-freeze` 存档，真机回 pkgH2 基线）。⑬ **包 G6 诚实边界**：`cap.grant.*` 租约事件不进账本（白名单仅 `cap.registry.*`，租约存 leases 文件+内存 refcount）；creg 安装 exec 能力不自动放行 goald 执行路径（`EXEC_HINT` 提示需在 policy 显式追加 exec_prefix）；demo.echo 未做 goald 实际执行；注册表损坏条目降级由 QEMU/单测覆盖（真机未复测）；真机备份 `.pre-tui-wifi` 为 pkgH2.5d 无模型版（模型可从 p8 源恢复，flash [3/6] 会重新落盘校验）。⑭ **包 G4 诚实边界**：① 归因只覆盖 `reason="skill:<name>"` 的 DirectSkill 服役（与 agent-chat 同一 WillPatch 契约），人手 `aos-tools willpatch` 无 skill: 归因的执行不进服役统计；② tasks 聚簇阈值 ≥60s 是启发式（同技能连续成功的最小时间分隔），跨重启时钟回拨未特殊处理；③ `hold:service` 自愈是「最近一次成功即回 active」的自动路径，无独立人审门（训练期回归 retired 仍需重建）；④ QEMU 事件端用 `aos-tools willpatch/willrollback` 直发（与 DirectSkill 同契约），QEMU 内 agent-chat SSE 引擎包 B 前即不可用（重连退避不止，既有缺陷，G4 范围外），故 QEMU 直达链后段由 aos-tools 等价覆盖；⑤ 真机为 **4 件 ELF 文件级增量替换**（p7 空间差 7,324K 不足整盘 flash），非整包重刷；真机 agent-chat 直达消费端到端未单独实测（knowledge 目录修正已由单测+QEMU 覆盖）；⑥ 既有缺陷记录待修：agent-runtime unit `sh -c '…& wait'` 托双进程，子进程死 unit 仍 active（G4 范围外）。⑮ **包 G5 诚实边界**：① 首批仅 4 类步骤 / 3 类 verify 谓词 / 确定性中文语序解析（2..=4 步、以「先」起始，未知动词或歧义 fail-closed 回退 LLM），无并发步骤、无循环/条件分支、无 LLM 动态编排；② **自然语言多步解析端到端已于 2027-01-02 真机实测 PASS**（证据 `build/real-machine/evidence/2027-01-02/real-machine-g5-e2e/` 4/4 自校）：用严格链同源编译的 QA 注入器 `build/agent-core/aos-ipc-probe.c` 向 `/run/aos/aos/ipc.sock` 发 NDJSON `AgentPrompt`，`aos-comp-headless` 广播 → `extract_plan` → `Route::PlanRun` → `execute_plan` → `aos-plan new→run`，实证 `p45fbd151` 2 步 notify→notify `status=done`、账本 `plan.p45fbd151.*` 4 行、`PLAN_LIST count=5`、notify.jsonl 两条、桌面快照历史区回执与 `NOTIFY` 全可见；**注入路径是 IPC 而非物理键盘**（严格链无 `/dev/uinput`），桌面 `PLAN` 行仍由单测覆盖。QEMU 内 SSE 引擎既有故障经根因调查确认是 `verify-tui-network-qemu.sh` 未拷 `/aos/models` 致 4096 未监听（**非协议不匹配**），且 SSE 在独立线程、不阻塞确定性路由；agent-runtime unit 双进程缺陷已由加固 T02 修复并真机实证整对重启（`evidence/2027-01-02/real-machine-g5-hardening/`）；③ `notify` 步不可真实回滚（实证 `PLAN_ROLLBACK_STEP n=1 action=none (notify not reversible)`），`skill-direct` 步回滚只标记 + 审计（需人工 `willrollback`）；④ 桌面 `PLAN` 行仅在知识视图 `:caps` 可见，严格链无 `/dev/uinput`、真机未驱动交互键（由 aos-desktop 单测覆盖），默认 Result 视图快照不含 PLAN 行；⑤ 真机为 4 件 ELF **文件级增量替换**（非整盘 flash），回滚=`/root/pre-g5-bak/` 内 3 件旧 ELF 逆向替换 + 移除 `aos-plan` + 清单回 45 项；⑥ https 回归首次 `NET_DENY reason=no-lease` 需显式 grant `net.fetch`（`rule=web actor=agent`）才过，说明计划执行器的能力租约仍按既有 `aos-caps` 契约逐次核对，未做自动授权；⑦ `Pitfall` 路由在 `extract_plan` 之前（`controller.rs::classify_with_known` 3→3b），`mind.rs::match_pitfall` 用字符 bigram 重叠率 ≥0.25 判定——含历史坑特征词的多步话术会被静默拦截不生成计划（本轮首条正例即被 `goal.exec.rm-g4` 坑拦截，实证回执在快照历史区）；⑧ **「上线前全检」只读安全审计发现 R1–R9，其中 R1/R2/R3+R8 已由 `fbb6b6c` 与加固 T02 落地并 QEMU/真机 PASS（2027-01-02）**：`aos-plan` 增 step target 参数键白名单（拒 `--apply-cmd`/`--candidate` 等，new 与 plan 文件直改双路径 defense-in-depth）、`will_path` 保留命名空间前缀拒（`theme.`/`cap.`/`goal.`/`plan.`…）、`lease_present` 改读 `<goal>/caps/leases.jsonl` 8 字段 TSV 精确匹配、`field_check` 禁全部控制字符；`aos-agent-runtime.service` 改 `while kill -0 …; exit 1` 修双进程缺陷；12 组 `PLAN_TEST_ALL_PASS`、QEMU R3 `STRICT_INF_QEMU_RESULT: OK`（10 项 `QEMU_G5H_*`）、真机 R1/R2/R3 行为与 E2E 不回归，证据 `evidence/2027-01-02/qemu-g5-hardening/` 与 `real-machine-g5-hardening/` 各 4 文件自校。**R4–R7/R9 仍待修**；R2 加固 ∩ core 九种 path 白名单后 `skill-direct` 合法 `will_path` 收窄为 `net.fetch.*`/`web.read.*`（需真租约），门禁/真机用例已据此改口径。

**包 G5 加固 C4 · env 信任边界（诚实边界补充）**：`aos-plan` 的四个环境变量 `AOS_PLAN_CORE_SOCKET` / `AOS_PLAN_LEDGER=0` / `AOS_GOALD_BIN` / `AOS_RECIPE_BIN` 是 **root 等价信任面**——`aos-agent-runtime.service` 无 `User=`（root），能写 systemd drop-in/override.conf 或 `systemctl set-environment` 注 env 者已可直接替换 `/usr/bin/aos-goald`，故不构成非特权提权；但环境值此前未经校验即进入 `execv` / `popen` / socket。加固 C4 对 raw 值做绝对路径 + `[A-Za-z0-9._/-]` + 长度上限校验，并把 `recipe-get` 谓词的 `popen` 改为不经 shell 的 `fork/execv`；`AOS_PLAN_LEDGER=0` 仍优先于 `AOS_PLAN_CORE_SOCKET`（显式关账本哨兵，空串豁免校验）。**未做**：把 env 路径前缀钉死 `/usr/bin`、`/run/aos`（会破坏 12 组单测的隔离 harness）、`AOS_PLAN_BIN`/`AOS_PLAN_STATE_DIR`（Rust 侧，单独评审）、systemd unit 禁止接不可信 `EnvironmentFile`（现有唯一 `EnvironmentFile` 为 `aos-body.service` 的 `/var/lib/aos/recipe/body.env`，不在 aos-plan 链路）。

## 阶段性成果（2026-12-21）

严格链从"QEMU 绿"首次推进到"真机可见 + L3 真机运行"，并补上核心命题的跨重启持久一环：

| 进展 | 状态 | 证据 |
|---|---|---|
| 真机严格链启动 | ✅ 内核 6.18.67 完整启动、四阶段埋点全到、无 panic | `build/real-machine/evidence/2026-12-21/diag-result/` |
| 真机屏幕可见 | ✅ 重编 fbcon 内核（`22a7f35e`），屏幕不再停 HUAWEI logo；QEMU A/B 对照证明 efifb 绑定 | `build/real-machine/evidence/2026-12-21/fbcon-kernel/`、`fbcon-verify/` |
| 真机 L3 跑通 | ✅ 四门 + 换模型身份强门在真机输出（`AOS_L3_BEGIN`、`AOS L3 model swap`、`AOS_L3_ALL`） | `build/real-machine/evidence/2026-12-21/fbcon-verify/` |
| 账本跨真冷启持久 | ✅ 两轮 QEMU 真冷启，gen1/Tokyo Night 跨重启保持，镜像字节变化实证落盘 | `build/agent-core/evidence/2026-12-21/ledger-persist-coldboot/` |
| txt 交互界面（aos-tui） | ✅ 静态 Rust 前端绑 tty1，读键盘 → IPC AgentPrompt → AgentReply；**真机拍屏确认 ASCII banner + `aos>` 提示符、无中文方块**；残余两行内核 printk 已构建机 + QEMU 修复（TUI 启动前降 console_loglevel=3）并**写回真机 + 独立读回**（待重启拍屏确认日志行消失） | `build/real-machine/evidence/2026-12-21/tui-network-qemu/`、`2026-12-22/tui-display-flash/`、`2026-12-22/tui-loglevel-quiet/`、`2026-12-22/tui-loglevel-flash/`、`2026-12-22/tui-wifi-flash/`、`2026-12-22/tui-wifi-probe-fix/`、`2026-12-22/strict-ssh-dropbear/`、`2026-12-22/strict-ssh-hostkey-dir/`、`2026-12-23/strict-net-dns-live/`、`2026-12-23/strict-full-landing/` |
| 联网配置 + AX211 固件 | ✅ SSID 803 + wlan DHCP + regulatory.db(带签名) + 4 件固件(明文)注入 strict rootfs，清单 14/14 自校；D4 用户授权"接受固件例外" | `build/real-machine/evidence/2026-12-21/tui-network-qemu/` |

**诚实边界**：真机严格链仍是"无显示依赖的 headless Agent"形态起步，屏幕可见靠新增 fbcon；真机严格链 rootfs 跑的是 L3 验证 unit（state 在 tmpfs），产品级持久账本仅在 QEMU 级验证、尚未部署到真机；txt 交互界面 + 联网配置在 QEMU 验证通过后已写盘到真机 p7 子目录，首版拍屏发现 fbcon 无 CJK 字形导致方块 + 日志刷屏，已改为全 ASCII UI + 日志分流并写回真机，第二轮拍屏确认 banner/提示符可见但残余两行内核 printk，已再修（console_loglevel=3）并第三次写盘（BootNext=0002 一次性、独立读回 SHA/清单全绿），**第三轮拍屏与 Wi-Fi 关联/DHCP 尚未现场确认**；随后定位严格链 Wi-Fi 三个根因（`Name=wl*` 接口匹配、udev 自动拉起 + 显式 enable `wpa_supplicant@wlp0s20f3`、探针等 DHCP 后刷新 resolv.conf）并第四次写盘（tar `ee28ace…`，清单 18/18、独立读回全绿），**屏幕日志行消失已拍屏确认；严格链 Wi-Fi 关联/DHCP/DNS 已现场坐实**；已新增严格链自编 dropbear SSH（`:22`，root 密码（见安全交接渠道），`-F -R`）并第六次写盘（tar `c9cc18d0…`），现场发现握手即断，根因是缺 `/etc/dropbear` 目录致 `-R` 首次生成主机密钥失败；补目录后新增 QEMU 端到端 SSH 登录门禁（真实 KEX + 密码认证 + 执行 echo，不再只查监听 22），第七次写盘（tar `575a0905…`，清单 20/20、独立读回全绿、QEMU `ssh_login=True`），**2026-12-23 真机重启进严格链现场坐实：`ssh root@192.0.2.102`（密码（见安全交接渠道））登录成功、ED25519 主机密钥首次连接自动生成、`NET_PROBE_OK`（网关/外网/DNS/域名 ping 全通 0% 丢包）**；现场另修 `nsswitch.conf` hosts 补 `dns` 与探针锁 PID 自恢复（wpa Restart 遗留死锁），新 tar `1de4dea0…` QEMU 全链全绿、真机 p7 同步一致；**2026-12-23 完整落地**：扩展版 `aos-tools`（willget/willpatch）进真机，产品级持久账本在 `/var/lib/aos` 跨两次自主重启实证（gen1/Tokyo Night→gen2/Nord，`LEDGER_VERIFY_PASS entries=2`）、TUI 输入链路真机端到端（AgentPrompt→AgentReply）、开机自动探针修 `ping -4` 假阴性后稳定 `NET_PROBE_OK`，清单 22/22、tar `3239510b…` QEMU 全链全绿；AX211 固件是闭源 blob，经用户明确授权作为硬件微码例外纳入（`AOS_D4_FIRMWARE_EXCEPTION.txt` 已标注），是对第 1 铁律"完全开源可控"的有限例外；G1–G8 完整字面 PASS 仍以 QEMU fullchain-coldboot stdout 为准。

## 这是什么

我们的目标是**重新写一套 Linux 系统**：从最底层的编译工具链、内核、C 运行时，到桌面合成器、Agent 运行时、安装器，全部由我们从开源源码完整编译、验证、发布。交付的是一台开机即 Agent 的机器，不是一个加装了 Agent 的 Fedora。

**地基（最高优先级，不可妥协）**：完全开源可控 + 自主完整编译发布。信任根是 256 字节 hex0 可打印文本种子；从这里自举出 hex0 → gcc 全链，再编译内核与用户态。不拼装任何别人的预编译二进制。用户原话："AOS 是在一套完全开源可控的 Linux 代码上，我们进行的完整编译发布的。"

| 层 | 目标实现 | 状态 |
|---|---|---|
| 信任根 | 256B hex0 文本种子 → stage0-posix 自举链 | ✅ P1 已跑通：gcc 15.2.0 静态自举，149 步成功 / 412 分钟 |
| 内核 | Linux 6.18.67 LTS 源码自编译 | ✅ 已编出 bzImage（12,157,952 B）+ 22 模块（含 i915.ko） |
| C 运行时 | glibc pass1/pass2 自举（严格路线，不走 musl 捷径） | ✅ P2 已跑通：libc.so.6 + pass2 gcc/g++ 实链自建 glibc |
| 系统服务 | meson / ninja → systemd 自编译 | ✅ P3 已跑通：systemd 255；networkd 需按本轮网络路线重开 |
| 网络 | 内核网络栈 + iwlwifi + systemd-networkd + wpa_supplicant / wpa_cli | 🔄 QEMU 门已过（WPA2-PSK 关联 `COMPLETED`、SAE/DHCP 能力门）；真机旧栈 Wi-Fi 数据面已做实（DHCP `192.0.2.113/24`、ping 0% 丢包）。**严格链已注入 AX211 固件**（4 件明文 ucode/pnvm，D4 用户授权"接受固件例外"，标注于 `AOS_D4_FIRMWARE_EXCEPTION.txt`）+ Wi-Fi 配置并写盘到真机；已定位并修复严格链 Wi-Fi 三个根因（`Name=wl*`、udev 自动拉起 wpa_supplicant、探针等 DHCP 后刷新 resolv.conf）并第四次写盘 + 独立读回（清单 18/18）；**严格链真机 Wi-Fi 关联 + DHCP + DNS 已现场坐实**（`wpa_state=COMPLETED`、`ip_address=192.0.2.102`、`nameserver 192.0.2.1`）；探针改用 `ip` 修复后已第五次写盘，ping 外网数据面待再次重启确认 |
| 桌面合成器 | Rust + Smithay 自研 `aos-comp`，Wayland，顶栏 / HUD / 通知 / 星图 | ✅ 已实现，含无显示栈的 headless 后端；本轮先用文本界面，不把 GUI 当验收前置 |
| Agent 运行时 | `aos-agentd` + 知识直达控制循环 + Will 意志账本 | ✅ 已实现，LLM 降为按需调用的逻辑单元；L3 四门 + 换模型身份强门真机跑通；账本跨 QEMU 真冷启持久门已过（gen1 跨重启保持） |
| 安装器 / 回滚 | 自研安装器 + OS 侧 A/B 槽位 + generation 对齐回滚 | ✅ P4 槽位状态机与 headless 启动钩子已落地；旧 bootc 安装器仍是 legacy |

### 当前优先级（本轮拍板）

**网络 > 文本界面 > 图形桌面。** 视窗窗口只是 agent 和人之间的交互接口，不是 OS 本身；先把网络这条"神经"打通，再谈界面。首轮验收只用 Linux 文本终端 + `wpa_cli` + headless Agent 的文本回执，不做 Wayland 视觉回归；图形合成器保留为后续可选层。

## 边界（诚实说明）

- **内核源码取自 Linux 主线 6.18.67**：我们完整编译它，但不发明新内核。"重新写一套系统"指自己构建整套 OS 并掌控全链，不是重写内核算法。
- **固件层**（Intel FSP / ME / CPU 微码 / EC）物理上闭源，是硬件信任根，无法自编译。coreboot 无华为板支持、libreboot 上限 8 代 Intel，详见 [`deliverables/software-company/aos-firmware-track-2026-12-09.md`](deliverables/software-company/aos-firmware-track-2026-12-09.md)。对外统一表述"软件层全链自编译 + 固件为硬件信任根"，不写"100% 自由固件"。
- **`os/Containerfile` 与 `build/build-root-image.sh` 里的 Fedora bootc 底座是旧地基的历史残留**，正被上表的自编译链替换。在切换完成前，不要把它当成目标架构。

## 目录结构

```
compositor/     Rust workspace：合成器、顶栏、HUD、通知、Agent 面板
installer/      v2 安装器：winboot（Windows 端）/ core（分区与 BLS）/ setup（目标机）
os/             Containerfile 与 rootfs 覆盖（systemd 单元、配置）
build/          构建脚本（镜像、安装器、staging、i915 补丁模块）
docs/           设计文档与已知问题台账
specs/          阶段性需求与任务拆解
```

## 构建

### 自编译底座（P1–P3 已跑通，剩余边界见上表）

从 hex0 种子到完整工具链的可复现脚本在 `bootstrap-lab/`：

```bash
bash bootstrap-lab/run-p1.sh     # P1：live-bootstrap 端到端（下载+校验+chroot 自举+产物哈希）
```

详见 [`bootstrap-lab/README.md`](bootstrap-lab/README.md) 的信任边界与分期说明。

### 网络优先（当前阶段）

网络能力按"内核栈 → 驱动与固件 → 用户态守护 → 文本界面"四层补齐：

```bash
sh build/packages/linux/verify-config.sh build/packages/linux/config.min   # 语法/断言自测（正式用法传 .config）
sh build/network/build-network-userland.sh --dry-run                       # 查看将执行的自编译步骤
```

- **内核层**：`build/packages/linux/config.min` 已把 `CONFIG_NET / CONFIG_INET / CONFIG_FW_LOADER / CONFIG_CFG80211 / CONFIG_MAC80211 / CONFIG_IWLWIFI / CONFIG_IWLMVM` 定为显式约束；`CONFIG_VIRTIO_NET=y` 让 VM 也走同一套网络栈。
- **固件层**：`CONFIG_EXTRA_FIRMWARE=""` 保持不变——固件不内嵌内核镜像，运行时从 `/lib/firmware` 热插拔加载。Intel Wi-Fi 固件是硬件信任根的一部分，不宣称"完全自由固件"。
- **用户态**：`build/network/` 提供 systemd-networkd 的 DHCP `.network` 文件，以及用 P2 pass2 工具链自编译 wpa_supplicant 2.12.2 + `wpa_cli` 的脚本；`wpa_cli` 就是本轮的文本界面。
- **验收口径**：拿到 `ip link` 看到 wlan/virtio 网卡、`wpa_cli status` 显示 `COMPLETED`、`networkctl` 拿到地址、headless Agent 能经 Unix socket 回执，才算网络通；此前不宣称真机网络可用。

完整说明与一手依据见 [`build/network/README.md`](build/network/README.md)。

### 旧地基脚本（legacy，bootc 体系，待替换）

以下脚本仍基于 Fedora bootc，保留仅为过渡期可用；目标架构如上，不再是 bootc：

```bash
./build/build-root-image.sh      # 旧：构建 bootc 镜像
./build/build-installer.sh       # 安装器（A/B 槽位改造见 P4）
./build/build-staging.sh         # 旧：构建 staging 镜像（安装时写入 AOSSTAGE 分区）
```

合成器单独构建（这部分是当前实现，与底座路线无关）：

```bash
./build/build-shell.sh           # cargo build --workspace --release
```

## 上手

- [**AOS 使用手册**](docs/guide.md) —— 桌面构成、快捷键总表、每个功能配实际界面截图
- [**功能演示视频**](docs/guide/aos-features-demo.mp4) —— 18 个功能、1080p / 64 秒的真实界面演示
- [安装指南](docs/install.md) —— Windows 免 U 盘安装 / U 盘 ISO

## 已适配硬件

**华为 MateBook E 2023（DRR-WXX）** —— Intel Alder Lake-P + 2560×1600 DSI OLED（dual-link DSC + command mode）。

这块屏在标准 i915 上起不来，需要下游 DSI 补丁。完整排查过程（四层独立故障、源码级根因、验证数据）见：

- [让华为 MateBook E 2023 的内屏亮起来](docs/bringup-drr-wxx-dsi-oled.md)
- [已知问题台账](docs/known-issues.md)

网络侧不预设 Wi-Fi 型号：真机接上后先用 `lspci -nn | grep -i network` 确认芯片。若为 Intel AX201 / AX211，Intel 官方给出的最小内核版本分别是 5.2 / 5.14，6.18.67 均满足；对应 `iwlwifi` 固件从 `/lib/firmware` 热插拔加载，不进内核镜像。

## 许可

**非商业使用免费，商业使用需授权。**

采用 [PolyForm Noncommercial License 1.0.0](LICENSE)（附 Required Notice）。个人学习、研究、教学、非营利组织可自由使用与修改；公司或其他商业实体的任何使用（含内部使用）需事先取得书面授权，通过 GitHub 联系所有者。

中文速览见 [LICENSE.zh-CN.md](LICENSE.zh-CN.md)。2026-12-08 之前按 MIT 取得的代码副本，其授权仍然有效，见 [LICENSE-MIT](LICENSE-MIT)。

> 注意：限制商用的协议不属于 OSI 开源定义，本项目现在属于源码可见（source-available）授权，不再是 OSI 认证开源项目。
