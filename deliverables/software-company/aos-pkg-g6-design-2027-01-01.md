# 包 G6 · 能力热插拔（Capability Hot-Plug）设计评审

> 日期：2027-01-01 · 分支：`workbuddy/p8-strict-chain-bootstrap-da10b7a7` · 状态：设计评审稿（评审通过即开工 T01）
> 背景：功能冻结（2027-01-01，用户拍板「更激进精简」，不做庞大 Linux）后的**主体能力第一包**。路线：①G6 能力热插拔（地基）→②G4 知识主体→③G5 目标执行器。

---

## 1. 问题定义

**现状（诚实盘点）**：系统能力（传感器/通道/服务/网络/内容共 16 项，`aos-caps discover`）是**编译期硬编码**在 `aos-caps.c` 的 `cmd_discover()` 里——`static_sensors[]` 数组 + body/notify/net 四段 `entry_add()` 调用。增删任何能力都意味着：改 C 源码 → 严格链重编 → inject 重打 tar → 真机整包重刷 rootfs。这与「操作系统本身是会成长的主体」矛盾：**能力应该像数据一样在运行时装卸，而不是像固件一样重刷**。

**目标**：让能力获得**运行时可安装、可启用、可禁用、可卸载、可校验**的生命周期，且每一步都满足既有铁律：

1. **fail-closed**：未知/未校验/未启用 = 不可用、不可授权；禁用/卸载时租约自动释放。
2. **配方=产物=运行时**：安装包清单（sha256）== 落盘产物 == discover 出的 manifest，三层逐字节一致可审计。
3. **一切经账本**：install/enable/disable/remove 全走 `aos-core` will 账本（新事件前缀 `cap.registry.*`）。
4. **不扩运行时特权**：新工具仍是严格链纯 libc C（GCC 15.2.0，NEEDED 仅 libc.so.6），无 rootfs 之外的运行时。

**非目标（保持精简）**：不做通用包管理器（无依赖解析、无版本范围、无远端仓库签名体系——安装源仅本地 `/var/lib/aos/inbox/`）；不做动态加载 `.so`（能力=文件+清单，不是 dlopen）；不改 `aos-desktop`/`aos-tui`（`:caps` 视图自动受益于 manifest，无需改动）；不做能力间依赖排序。

## 2. 现有机器盘点（G6 直接复用，不重造）

| 机器 | 现状 | G6 复用点 |
|---|---|---|
| `aos-caps`（1310 行） | caps 状态根 `/var/lib/aos/goal/caps`：`manifest.jsonl`（discover 生成）+ `leases.jsonl` + `grants.jsonl` + `policy.conf`（`cap_actors`/`max_leases`）；`manifest_find` 按 name 查 available | discover 增扫注册表目录；`entry_add()` 去重逻辑（首现优先）保证内建 16 项与动态项不冲突；租约/授权机制原样复用 |
| `aos-core`（aos_core.c 981 行） | will 账本写白名单：`goal.rule.*`/`goal.event.*`/`net.fetch.*`/`web.read.*` 前缀 | 白名单扩 `cap.registry.*` 前缀（installs/enables/disables/removes/verify-fail） |
| `aos-recipe`（658 行） | `/var/lib/aos/recipe`：键白名单 → apply（备份 prev）→ verify（内置/`--verify-cmd`，超时 10s）→ 失败自动回滚 + `recipe.history.jsonl` | 事务模式模板（staging→验证→原子换名→失败回滚→history）照抄到 `aos-creg`；不直接调用 recipe（键值配方与文件安装是两类事务） |
| `aos-goald` | `policy.conf`：exec actor/前缀白名单、配额、频率闸、死信 | exec 前缀白名单天然覆盖「能力安装后才可 exec」——能力产物路径默认不在白名单，启用时按能力声明的 exec 前缀追加 |
| `aos-distill` | 技能草稿 → `:approve` → Active → 回归失败 retired | 本包不做衔接实现，仅在 SKILL.md 头部预留 `requires-cap:` 字段口径（G4 时启用） |
| 账本双清单门禁 | inject/flash/verify 三层 sha 门禁 | G6 只动 `/var/lib/aos/`（数据区），不动 `/usr`（系统区）——**运行时安装绝不写系统区**，rootfs 清单 44 项不变（新增 `aos-creg` 二进制本身除外，走正常 inject 流程） |

## 3. 设计

### 3.1 能力包形态（cap bundle）

一个能力 = 注册表目录下一个自包含子目录（**目录即事务单元，换名即原子提交**）：

```
/var/lib/aos/caps.d/<cap-name>/          # enabled 状态（发现与授权可用）
/var/lib/aos/caps.d/.disabled/<cap-name>/# disabled 状态（保留产物，不出 manifest）
/var/lib/aos/caps.d/.staging/<cap-name>/ # 安装事务 staging（校验不过即整体删除）
/var/lib/aos/inbox/<cap-name>-cap.tar    # 安装源（本地投递，如经 aos-net/scp 拷入）
```

tar 内容（`aos-creg install` 解包到 `.staging` 后逐项校验）：

```
cap.json          # {"name":"demo.echo","kind":"exec","version":"1",
                  #  "detail":"loopback echo probe","bin":"bin/demo-echo",
                  #  "exec_prefix":"/var/lib/aos/caps.d/demo.echo/bin/"}   ← exec 能力才有
CAPS.sha256       # 包内全部文件 sha256 清单（配方=产物：安装与 verify 都对它）
bin/…             # 产物（严格链 ELF / 资源文件，任意只读文件）
```

校验规则（fail-closed）：`cap.json` 缺字段/名字含 `/` 或不等于目录名/`kind` 不在 {sensor, channel, service, network, content, exec} → 拒；`CAPS.sha256` 缺失/格式错/任何文件 sha 不符 → 拒；`bin` 缺失或不可执行 → 拒；名字撞内建 16 项 → 拒（`entry_add` 首现优先 + install 前显式查重）。

### 3.2 新工具 `aos-creg`（严格链 C，纯 libc）

```
aos-creg [--state-dir DIR] [--core-sock PATH] install <inbox.tar> [--reason …]
aos-creg … enable <cap> / disable <cap> / remove <cap>
aos-creg … list          # 注册表状态（installed/enabled/disabled + version + sha）
aos-creg … verify [cap]  # 配方=产物=运行时三层校验：CAPS.sha256 vs 落盘 vs manifest detail
```

事务实现（install 为例，与 `aos-recipe` 同型）：
1. `inbox/*.tar` 解包到 `.staging/<name>/`（解包前拒绝对称链接、拒绝 `..` 路径成员——防 tar 路径逃逸）；
2. 全量校验（3.1 规则）+ `CAPS.sha256` 自校验；失败 → `rm -rf staging`，账本记 `cap.registry.install-fail`，rc=2；
3. 通过 → `rename(staging, caps.d/<name>)`（同文件系统原子）；若同名已存在则先 `rename` 到 `.staging/.old-<ts>` 备份；
4. 账本 `cap.registry.installed`（name/version/sha/actor/reason）→ rc=0。

enable/disable/remove 同为 rename + 账本一行；**disable/remove 前强制释放该 cap 全部租约**（复用 `aos-caps` 的 leases.jsonl 读写逻辑，grants.jsonl 记 `op=auto-release reason=cap-<disabled|removed>`）。

### 3.3 `aos-caps discover` 扩展（唯一侵入点）

`cmd_discover()` 在现有 16 条 `entry_add()` 之后、写 manifest 之前，增扫 `caps.d/*/cap.json`：

- enabled 子目录 → `entry_add(name, kind, source="aos-creg", available=1, detail="v<version> sha=<8hex>")`；
- disabled → 也入 manifest 但 `available=0`（可见不可授权，`manifest_find` 拒 grant）；
- 解析失败/目录残缺 → `available=0` + detail 记原因（不 crash、不跳过静默）；
- 内建 16 项与注册表同名时内建优先（首现去重已保证），`aos-creg install` 在源头就拒绝这种命名。

`do_grant/release` 零改动（`manifest_find` 自动感知 available）。桌面 `:caps` 视图与 TUI 零改动（读的是 manifest）。

### 3.4 账本与策略

- `aos_core.c` 白名单增 `cap.registry.` 前缀（installs/enables/disables/removes/install-fail/verify-fail 六事件，new = compact 摘要）；
- `aos-goald` exec 前缀：能力启用不自动放行 exec——`policy.conf` 的 `exec_prefix` 仍须显式含能力产物路径前缀（能力声明了 `exec_prefix`，`aos-creg enable` 只**提示**需追加，不代写；保持「权限显式授予」铁律）。

### 3.5 门禁与验收

- **单测**：`test-aos-creg.sh`（install 双包/坏 sha/坏 json/tar 逃逸/重名撞内建/enable-disable 租约释放/remove/verify 三层/跨重启持久）+ `test-aos-caps.sh` 回归（16 项不回归）；
- **QEMU 7.2 TCG 门禁**（`verify-strict-inference-qemu.sh` 增 `QEMU_G6_*`）：install 示例能力 `demo.echo` → discover total 16→17 → `:grant` 后 TUI 调用回执 → disable 后 manifest available=0 且租约自动释放（leases 数回 0）→ remove 后 total 回 16 → 账本 `cap.registry.*` 行数断言 → verify 三层 OK；`STRICT_INF_QEMU_RESULT: OK`；
- **真机**（`.102` 在线，增量部署）：`aos-creg`+示例能力进 rootfs（清单 44→45 项）→ QEMU PASS 后写盘 → 真机 install/enable/grant/执行回执/disable/自动释租/remove/verify 全链 + 账本取证 + 双清单 45/45 自校 → 证据 `evidence/<日期>/real-machine-g6/`。

### 3.6 任务分解

| 任务 | 内容 | 依赖 |
|---|---|---|
| T01 | `aos-creg` 全生命周期 + `test-aos-creg.sh`；构建脚本 `build-creg.sh`（build-caps.sh 同型） | — |
| T02 | `aos-caps` discover 扫描 caps.d + disable/remove 自动释租；`aos_core.c` 白名单 `cap.registry.*` | T01 接口定稿 |
| T03 | 示例能力包 `demo.echo`（严格链 C 回环探针 + `gen-cap-bundle.sh` 打包）+ `aos-goald` policy 提示行 | T01 |
| T04 | QEMU 门禁 `QEMU_G6_*` 断言集 + verify 脚本清单 45 项 | T01–T03 |
| T05 | 真机写盘与全链实证 + 证据 + 文档同步（PROGRESS-REPORT §4.20、ARCHITECTURE、CHANGELOG、README） | T04 |

## 4. 评审要点（开工前需确认的三个决策）

1. **disabled 是否入 manifest**：本稿选「入、available=0」（桌面可见「已装未启」），备选是完全隐藏。倾向前者（可见性即审计）。
2. **install 来源是否允许 rootfs 内置示例**：本稿允许 `inbox/` 与 rootfs 预置两来源（QEMU/真机首轮无外网投递路径时用内置示例），包内 sha 门禁不放松。
3. **`cap.registry.*` 是否需要 `:caps` 展示**：本稿不做（账本行已有，`PROGRESS-REPORT` 索引即可），避免桌面改动。

三个决策均无外部依赖，评审者（用户）未反对即按本稿默认执行。
