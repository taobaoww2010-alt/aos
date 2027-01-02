#!/usr/bin/env bash
# 真机写盘：把注入了 aos-tui + 联网配置 + AX211 固件 + 严格链本机推理的 rootfs 换到
# /boot/aos-strict-rootfs（NVMe p7 子目录），并把 pinned 模型单份落到该 rootfs 的
# /aos/models/<pinned>.gguf（严格链运行期视角 /aos/models；与 rootfs 同一 p7 分区，
# 不进 rootfs tar，避免 3–4x 备份放大）。
#
# 安全边界（与 fbcon 写盘同款）：
#   - 旧 rootfs 备份为 /boot/aos-strict-rootfs.pre-tui-wifi（一键回退）
#     保留 .pre-tui / .pre-tui-display / .pre-tui-loglevel 不动，
#     回退链：.pre-tui → .pre-tui-display → .pre-tui-loglevel → .pre-tui-wifi → 当前
#   - 不动 ESP 内核/initrd/BLS/GRUB(0004)/Windows(0003)/BootOrder/分区表
#   - BootNext=0002 一次性，失败自动回落旧栈
#   - 门卫：AOS_REALMACHINE_FLASH_CONFIRM=YES；tar SHA；模型 SHA/字节数；
#     双清单自校（AOS_TUI_NETWORK_MANIFEST + AOS_STRICT_INFERENCE_MANIFEST）；
#     严格链零宿主地址 192.0.2.160
#   包 E 门卫说明（2026-12-23 已随新 tar 启用）：
#     usr/bin/aos-caps、usr/bin/aos-notify-d、usr/lib/systemd/system/aos-notify-d.service
#     （ExecStart=/usr/bin/aos-notify-d --daemon，After=aos-goald.service，Restart=always，
#     multi-user.target.wants 已 enable）；aos-core 白名单扩 cap.grant.* / cap.release.* /
#     notify.delivery.*；AOS_TUI_NETWORK_PATHS 由 35 项增至 38 项，
#     严格链推理清单仍为 4 项。TAR_SHA 对应包 E 重打 tar。
#   包 F 门卫说明（2026-12-24 已随新 tar 启用）：
#     aos-tui 新增 :caps/:grant/:release 命令 + aos-agent-chat 新增 NL 能力查询/授权/释放
#     （Route::Capability → /usr/bin/aos-caps status|grant|release，状态目录 /var/lib/aos/goal）；
#     不新增 rootfs 路径，双清单仍为 38 项 + 4 项。TAR_SHA 对应包 F 重打 tar。
#   包 G 门卫说明（2026-12-24 已随新 tar 启用；tty1 升级为图形桌面 aos-desktop）：
#     usr/bin/aos-desktop（static-pie）+ usr/lib/systemd/system/aos-desktop@.service
#     （ExecStart=/usr/bin/aos-desktop、printk 压制）；AOS_TUI_NETWORK_PATHS 38→40 项；
#     aos-tui@.service 保留作回退但不 enable，multi-user.target.wants 启用
#     aos-desktop@tty1.service。TAR_SHA 对应包 G 重打 tar。
#   包 G2 门卫说明（2026-12-24 已随新 tar 启用；aos-desktop v2 "MÖBIUS" 立体莫比斯环桌面）：
#     仅替换 usr/bin/aos-desktop（v2：3D 莫比斯环 + Result/Knowledge 双视图居中面板 +
#     输入行 :knowledge/:caps/:mind/:result/:chat/:home/:help/:quit + notify.jsonl 追加）；
#     不新增 rootfs 路径，双清单仍为 40 项 + 4 项。TAR_SHA 对应包 G2 重打 tar。
#   包 G2b 门卫说明（2026-12-24 已随新 tar 启用；aos-desktop v2 "MÖBIUS" 粒子莫比斯环版）：
#     仅替换 usr/bin/aos-desktop（莫比斯环改为纯粒子渲染：约 4,920 颗星尘粒子，无任何线条；
#     节点按深度叠在粒子之上；视图/命令/状态行契约不变）；不新增 rootfs 路径，
#     双清单仍为 40 项 + 4 项。TAR_SHA 对应包 G2b 重打 tar。
#   包 G2c 门卫说明（连续自转，已合入包 G3 的 usr/bin/aos-desktop）：
#     莫比斯粒子环按真实时间连续自转（`rot_yaw` 弧度，不再 1° 量化）；`--dump` 新增 `--rot DEG`。
#   包 G3 门卫说明（2026-12-24 已随新 tar 启用；aos-desktop v2.2 "WORLD" 世界地图 + 全球知识粒子流）：
#     仅替换 usr/bin/aos-desktop（点阵世界地图背景：Natural Earth 1:110m land 公有领域数据离线栅格化
#     内嵌 `world_data.rs`，钢青/蓝灰点阵 + 热点格，仍 0 amber，仅示意性陆地轮廓、不表示国界、
#     无国界/地名/城市文字上屏；37 个全球知识枢纽（五大洲各 ≥4，按大洲周期均匀错开发射，
#     静帧同时在飞 10–18 条）向旋转中的莫比斯环节点发射粒子流：亮头（3×3 亮心+hot+微 halo；
#     2560 为 5×5）+ 14 颗沿尾线性渐隐（0.75→0.10）尾珠，沿弧线飞行、目标避开中央面板，
#     无连续线段；到达时节点 0.45s 微光；`--dump` 新增 `--t SEC` 动画时刻，
#     `--rot`+`--t` 固定输出逐字节可复现；状态行字段不变）。
#     不新增 rootfs 路径，双清单仍为 40 项 + 4 项。TAR_SHA 对应包 G3 重打 tar（观感调优版）。
#   包 G4 门卫说明（2026-12-24 已随新 tar 启用；aos-desktop v2.2 "WORLD" · 居中面板默认收起）：
#     仅替换 usr/bin/aos-desktop：环心居中面板（Result / KNOWLEDGE & CAPABILITY）默认收起，平时只显示
#     世界地图（铺满环心、不挖空）+ 粒子环 + 知识粒子流（不避让面板）；`Tab` 切换面板显示/收起，
#     `Esc` 收起已开面板（优先关 help；面板已收起时仍清输入行），F1/F2、`:result`/`:chat`/`:home`、
#     `:knowledge`/`:caps`/`:mind`、提交提问、收到 AI 回复时自动展开，系统通知不强制弹出；
#     底行提示新增 `TAB PANEL`（`ENTER SEND  TAB PANEL  F1 RESULT  F2 KNOWLEDGE  F10 QUIT`，1024×768 可见），
#     `:help` 新增 `TAB  SHOW/HIDE PANEL` 行；面板展开时渲染与 G3 完全一致；
#     `--dump` 新增布尔开关 `--panel`（默认无 → 面板收起；`--panel` 强制展开），
#     `DESKTOP_DUMP` 行在 `t=` 后追加 `panel=0|1`；DESKTOP_STATUS 仍 16 字段不变。
#     不新增 rootfs 路径，双清单仍为 40 项 + 4 项。TAR_SHA 对应包 G4 重打 tar。
#     注意：真机已刷 G3 且当前离线；G4 包仅备着（后续由 lead 决定增量部署或再写盘）。
#   包 G5 门卫说明（2026-12-24；aos-desktop v2.3 "NIGHT ATLAS · 夜航星图"）：
#     G5 夜航星图（世界海岸线 + 深度星环 + 极光弧 + 字幕带/左侧抽屉），不新增 rootfs 路径，双清单仍 40+4，
#     真机待同步。基于 pkgG4 tar 增量替换：仅 `usr/bin/aos-desktop`（2,808,680 B sha256 83b72620…bbf09 →
#     2,863,232 B sha256 8dd05c23…2a696，static-pie、NEEDED=0）与 `AOS_TUI_NETWORK_MANIFEST.txt` 中
#     `usr/bin/aos-desktop` 那一行 sha256（清单大小不变 3,976 B，仍 40 行；AOS_TUI_NETWORK_PATHS.txt 40 行、
#     AOS_STRICT_INFERENCE_MANIFEST.txt 4 行均未动）；与 pkgG4 tar 逐成员比对：路径集合/顺序/条目类型完全一致，
#     内容差异只有上述两项；其余 rootfs 条目逐字节不变（连 etc/dropbear 的 root:root 0700 都保持）。
#     观感：世界 = Natural Earth 海岸线夜光（预计算海岸格 + 亮芯 + 方形 halo + 内陆压暗底纹，仍 0 amber）；
#     莫比斯环 = 全环琥珀景深（rib_color 5 段 + 按深度提亮粒子，近环带 edge 粒子加大增亮，5,472 颗）；
#     知识流 = 亮彗尾极光弧（头 5×5/7×7 亮芯 + 四臂 + r=4/6 方形 halo；32 颗尾珠 k=1.0-0.80·tt^1.25，
#     1280 档 3×3→2×2→1px、2560 档 4×4→3×3→2×2；发射周期 4.2–4.8s，静帧 22–27 条在飞、五大洲都有；
#     37 个枢纽城市光点呼吸；到达微光半径 (6.0+4.5·fade)·scale、alpha 上限 200；全程点/小方块、无连续线段）；
#     信息架构 = 默认收起时底部左对齐字幕带（无边框上下渐变暗幕 + 左右 32px smoothstep 羽化；只显示最新一轮
#     YOU / RESULT，WORKING 紧跟 RESULT 标签右侧 +1 空格，历史轮数 >1 时最上方一行 `+N EARLIER - F1 HISTORY`，
#     idle 两行提示，NOTE 行纳入同带）；Tab/Esc/自动展开后为左侧抽屉（HISTORY / CAPABILITIES 标题 +
#     TAB CLOSE + BORDER 横线）；底行提示 `ENTER SEND  TAB PANEL  F1 HISTORY  F2 KNOWLEDGE  F10 QUIT`；
#     `:help` 增 `TAB  SHOW/HIDE DRAWER`；`--dump` 参数/字段与 DESKTOP_STATUS 16 字段不变。
#     注意：真机 .113 当前在线，由 lead 决定何时同步；G4/G5 包均仅备着（本脚本不自动刷写）。
#   包 G5b 门卫说明（2026-12-24；pkgG5b = pkgG5 + Wi-Fi 修复，桌面仍为 aos-desktop v2.3 "NIGHT ATLAS"）：
#     G5b：修复占位 Wi-Fi PSK/测试 DNS 回归（从 .pre-tui-wifi 恢复正确 wpa conf + DNS=192.168.31.1，
#     更新清单两行、规范 root/.ssh 属主）；新增占位门卫。
#     背景：真机 .113 刷 G3 后严格链 1h44m 无法上网/SSH（net-probe.log：wlp0s20f3 存在、扫描到 SSID 803，
#     但 wpa_state=SCANNING、gateway=、NET_PROBE_FAIL）。根因 = G3/G4/G5 tar 一路继承的
#     `etc/wpa_supplicant/wpa_supplicant.conf` 是 inject-tui-network.sh 默认占位 PSK（18 位，含 CHANGE-ME，
#     清单 sha 前缀 ffc0f0f3…），而真机正确 PSK 为 11 位（与 .pre-tui-wifi 及旧栈 NetworkManager
#     aos-803.nmconnection 一致）→ 关联一直失败；`etc/systemd/network/25-wlan.network` 是占位测试网段
#     DNS=192.0.2.1（应为 DNS=192.168.31.1）。
#     基于 pkgG5 tar 增量替换（1289 条，路径名/顺序/条目类型与 pkgG5 完全一致；内容差异 = 3 个文件 + 3 处属主）：
#       • etc/wpa_supplicant/wpa_supplicant.conf ← .pre-tui-wifi 正确文件（135 B，sha256 0186f1c2…c576，root:root 600）
#       • etc/systemd/network/25-wlan.network   ← .pre-tui-wifi 正确文件（78 B，sha256 f156196b…56fe，DNS=192.168.31.1，root:root 644）
#       • AOS_TUI_NETWORK_MANIFEST.txt：仅第 31、33 行（上述两路径）sha256 更新，仍 3,976 B / 40 行；
#         AOS_TUI_NETWORK_PATHS.txt 40 行、AOS_STRICT_INFERENCE_MANIFEST.txt 4 行与其余 1,286 条逐字节不变
#       • root(700)、root/.ssh(700)、root/.ssh/authorized_keys(600) 属主由 uid 1000 规范为 root:root
#         （authorized_keys 指纹仍 SHA256:c+mP6Hng2iqzPjgTVCcglsofLOVHFRvIdrFa85LWv/0；etc/shadow 等其余权限保持）
#     pkgG5b tar：90,439,680 B，sha256 07b9198382da022ca66a15687930eee3ccb1a958fdccd05754e78d1eb20378ee
#     （pkgG5 tar 90,439,680 B，sha256 657f1f9f…1856）；`usr/bin/aos-desktop` 不变（2,863,232 B sha256 8dd05c23…2a696）。
#     新增门卫：[2/6] chown 段之后校验 staging `root/.ssh/authorized_keys` 属主 0:0、权限 600；
#     Wi-Fi 段新增：wpa_supplicant.conf 不含 CHANGE-ME（staging 内为 root:root 600，须 su_run 读）、
#     25-wlan.network 不含 192.0.2.1。其余门卫逻辑不变。
#   包 G5c 门卫说明（2026-12-24；pkgG5c = pkgG5b + wpa PSK 引号修复，G5b 其余内容不变）：
#     G5c：wpa PSK 引号修复——clean conf 133 B sha 4afed923…0cb7，解析 len=11。
#     背景：G5b 从 .pre-tui-wifi 拷回的 wpa conf（135 B，sha 0186f1c2…c576）第 7 行实际是 `psk="<11位>""`
#     （闭合引号后多粘了一个 `"`；单行检查形如 `psk="<11位>"` 再跟一个 `"`），用 rootfs 内 wpa_supplicant 在 builder
#     chroot 实测：坏配置解析出 `PSK (ASCII passphrase) - hexdump_ascii(len=13)`（把尾部引号算进口令）→ 仍关联失败；
#     干净配置 `/tmp/aos-g5-wifi-fix/wpa_supplicant.clean.conf`（133 B，sha256
#     4afed9232072598a512840e20ce4cb9af2069a06f428c60efe54cbad597e0cb7）解析出 `len=11`。正确口令本身未变
#     （真机 11 位）。25-wlan.network 与 G5b 相同（78 B，f156196b…956fe，DNS=192.168.31.1）。
#     基于 pkgG5b tar 重打：仅替换 `etc/wpa_supplicant/wpa_supplicant.conf` ← clean 文件（root:root 600，133 B）+
#     更新 `AOS_TUI_NETWORK_MANIFEST.txt` 第 31 行该路径 sha（仍 3,976 B / 40 行；第 33 行与其余不动）；
#     其余与 pkgG5b 逐字节一致（含 root/.ssh 0:0、25-wlan.network、desktop 2,863,232 B 8dd05c23…2a696、etc/dropbear）。
#     pkgG5c tar：90,439,680 B，sha256 e9d5b6ab6a2a7b7954fc6eff44ac91917c209521fa6d59c8d44add74f9d210db
#     （pkgG5b tar 07b91983…78ee，同 90,439,680 B）；与 pkgG5b 逐成员比对：1289 条名称/顺序/类型一致，
#     `tar --full-time -tvf` 差异仅上述两项（文件大小/mtime）。
#     新增门卫（Wi-Fi 段，su_run 读 wpa，因 staging 内为 root:root 600）：psk 行必须是单个合法 `psk="..."`（引号对），
#     且不得出现 `psk="...""` 尾部多引号；原 CHANGE-ME / DNS 占位门卫保持不变。
#     注意：真机 .113 当前在线（仍为 G3）；G4/G5/G5b/G5c 包均仅备着，由 lead 决定何时同步（本脚本不自动刷写）。
#   包 H1 门卫说明（2026-12-26；pkgH1 = pkgG5c + 联网阅读最小闭环「查一下并讲清楚」，基于 pkgG5c tar 增量重打）：
#     - 新增 usr/bin/aos-net（43,680 B，sha256 abf8d624…48d7；严格链 cross2 GCC 15.2.0，NEEDED 仅 libc.so.6）：
#       fetch|read 子命令；read 走 goald 能力租约（web.read → web.read.<host>，--actor desktop|tui，--rule web），
#       仅 http（TLS 返回 tls-unsupported）；AOS_TUI_NETWORK_PATHS / AOS_TUI_NETWORK_MANIFEST 由 40 项增至 41 项
#       （新增行 usr/bin/aos-net，位于 usr/bin/aos-caps 之后）；AOS_STRICT_INFERENCE_MANIFEST 仍 4 项。
#     - usr/bin/aos-core（35,216 B，sha256 a01ecb57…474d）：aos_goal_path_ok 白名单增 net.fetch.* / web.read.*
#       （cap.grant.* / cap.release.* / notify.delivery.* 保留）。
#     - usr/bin/aos-caps（44,264 B，sha256 9bfe3ff1…e2b3）：discover 增 net.fetch（kind=network，可用性=/usr/bin/aos-net
#       可执行，AOS_NET_BIN 覆盖）与 web.read（kind=content）两条 manifest → CAP_DISCOVER total=16；
#       policy_load 默认 cap_actors 由 `root,agent` 扩为 `root,agent,desktop,tui`（无 policy.conf 时开箱允许桌面
#       `:grant` 的 --actor desktop 与 TUI 的 --actor tui；未知 actor 仍 actor-not-allowed；policy.conf 显式写
#       cap_actors 时按显式列表覆盖，root 隐式保留）。
#     - usr/bin/aos-desktop（5,540,992 B，sha256 7ce07fe1…4536；static-pie、NEEDED=0）：CJK 字模图集 v2（内嵌
#       assets/atlas.bin，ASCII 95×{14,18,26,40} 8bpp + GB2312 符号区/一级汉字 4,437×{18,26} 4bpp，缺字画 tofu），
#       第三视图 READER（F3）：纸面板 + 标题 26px + `HOST <host>  <page>/<pages>` + 18px 正文按列折行分页 + 进度条；
#       输入 `:read <http://url>` 异步调 aos-net，`:grant web.read`（或 `:grant <rule> <cap>`）/`:release <rule>` 异步调
#       aos-caps，PgUp/PgDn/Home/End 翻页、Esc 回 Result；status_line 末尾追加 reader_page/reader_pages/reader_chars/
#       reader_cjk 四字段（原 20 键与顺序不变）；--dump 行尾同样追加这 4 字段（reader_page=0 reader_pages=1 reader_chars=0 reader_cjk=0）。
#       evdev 键盘改独立后台线程（poll(2) 10ms + 排空各 fd → mpsc channel，主循环每帧 try_recv 非阻塞 drain；
#       EVIOCGRAB/ungrab Drop 语义保留），TCG 慢帧不再让 evdev 缓冲溢出丢键；`:read` spawn 前把 URL 原文（trim、无换行）
#       写入 `/run/aos/net/last.url` 供门禁核对（写失败忽略）。
#     - usr/bin/aos-tui（2,526,424 B，sha256 0ba68a9a…df6d）：新增 `:read <http://url>`（同步调 aos-net read --actor tui --rule web）。
#     - 与 pkgG5c 逐成员比对：成员 1289→1290（仅 + ./usr/bin/aos-net）；内容差异 = usr/bin/aos-net（新）+ aos-core +
#       aos-caps + aos-desktop + aos-tui + AOS_TUI_NETWORK_PATHS.txt（+1 行 usr/bin/aos-net）+ AOS_TUI_NETWORK_MANIFEST.txt
#       （aos-tui/aos-desktop/aos-caps 三行 sha 更新 + 新增 usr/bin/aos-net 行）；Wi-Fi 两文件保持 clean 版
#       （wpa_supplicant.conf 133 B sha 4afed923…0cb7 root:root 600；25-wlan.network 78 B sha f156196b…956fe root:root 644），
#       root/、root/.ssh/、root/.ssh/authorized_keys、etc/dropbear/ 等 6 项 root:root 属主不变，其余 1284 项 ubuntu/ubuntu。
#     - pkgH1 tar：93,163,520 B（POSIX/GNU tar 未压缩），sha256 c522ae257e4606ca66bd81eb16589dfb97eb5df66d4aee4ed6b58ac89b41cf73
#       （最终版：desktop 输入线程版 7ce07fe1…4536 + 默认 cap_actors 扩展后的 aos-caps 9bfe3ff1…e2b3；此前 117babf2… / b0be03f3… / 65de48d5… 已作废）。
#     - 新增/变更门卫：[2/6] staging 内 `usr/bin/aos-net` 必须为可执行文件（包 E 段之后、清单自校之前）；
#       `AOS_TUI_NETWORK_PATHS.txt` 行数由 40 项改为 41 项；其余门卫（aos-caps/aos-notify-d/core 白名单/Wi-Fi/严格链 4 项）不变。
#     - 注意：真机 .113 当前在线（G3 + Wi-Fi 修复后）；G4/G5/G5b/G5c/pkgH1 包均仅备着，由 lead 决定何时同步（本脚本不自动刷写）。
#   包 H1.5 门卫说明（2026-12-28；pkgH15 = pkgH1 +「查一下 · 接着看」：自然语言 resolve / gzip+deflate 解压 /
#     GBK 转码 / 链接提取 / 桌面 :ask :follow :find；基于 pkgH1 tar 增量重打；aos-core 与 aos-caps 两件不动）：
#     - 新增 etc/aos/net.conf（1,303 B，sha256 38d97f8abddae48032dc6ad7a0a20ee2f14e5e272bf434ae1167d772ebd6832e，
#       root:root 0644）：搜索模板配置，仓库内只含注释、无生效行（`:ask` 报 no-search-endpoint）；
#       运维写一行 `search_endpoint=http://…?q={q}` 即启用（aos-net 每次启动现读）。
#       AOS_TUI_NETWORK_PATHS / AOS_TUI_NETWORK_MANIFEST 由 41 项增至 42 项（新增行 etc/aos/net.conf，
#       位于 etc/aos/inference/model-manifest.json 之后，为清单第 30 行；wpa_supplicant.conf 由第 32 行移到第 33 行、
#       25-wlan.network 由第 34 行移到第 35 行，两行 sha 仍为 clean 值）；AOS_STRICT_INFERENCE_MANIFEST 仍 4 项且逐字节不变。
#     - usr/bin/aos-net（73,352 B，sha256 3671f52a496f979fdfc30c0818f4a687e77ea62299ea2ee639a35462a3d93d5d；严格链
#       cross2 GCC 15.2.0，NEEDED 仅 libc.so.6；替代 H1 的 43,680 B abf8d624…48d7）：新增
#       `resolve --query TEXT [--search TPL]`（NL→URL 确定性解析：剥前缀/标点、URL 透传、主机名补 http://、模板
#       --search > AOS_NET_SEARCH > /etc/aos/net.conf 的 search_endpoint、{q}=UTF-8 百分号编码）；
#       `read --query TEXT [--search TPL]`（先 NET_RESOLVE 再取数）、`--url-out FILE`（解析后 URL 原文无换行）、
#       `--links-out FILE`（read 成功页 `<a href>` 按最终 URL 解析、仅 http、去重保首、上限 64，每行 "<1-based idx>\t<url>\n"）；
#       自包含 RFC1951 inflate + gzip（RFC1952 多成员/可选头/CRC32/ISIZE）+ deflate（仅 RFC1950 zlib，FDICT 拒）；
#       GBK/GB2312 → UTF-8（内置 7445 码位表）；NET_READ 尾插 `enc= charset= bad= links=`、NET_FETCH 尾插 `enc=`；
#       新错误 slug：bad-encoding / unsupported-encoding / unsupported-charset / empty-query /
#       no-search-endpoint / bad-search-endpoint（均 rc=4 并入 web.read.err 账本，不带查询原文）。
#     - usr/bin/aos-desktop（7,242,472 B，sha256 81ac26fc961dd07e17f16c8c2c911850863fe12a53961808d14280a974b6f147；
#       static-pie、NEEDED=0；替代 H1 的 5,540,992 B 7ce07fe1…4536）：CJK 字模图集 v3（assets/atlas.bin 4,201,032 B
#       sha256 f35879fe8c2cd75d37d26ee099399679be5a99930959f010d00c9760ddc536f9：ASCII + GB2312 682 符号 + 3755
#       一级汉字 + 3008 二级汉字 = 7,445 字 × {18,26}px 4bpp）；READER 视图 host 行追加 `LINKS <n>`；
#       新命令 `:ask <query>`（aos-net read --query --actor desktop --rule web --out last.out --url-out last.url
#       --links-out last.links；不预写 last.url）、`:follow <n>`（用 last.links 第 n 条走 read --url，spawn 前删旧
#       last.links；无表→`FOLLOW FAILED - NO LINKS`，越界→`FOLLOW FAILED - BAD INDEX`）、`:find <text>`（本地从当前页
#       向后不回绕、ASCII 大小写不敏感，`FIND FOUND - PAGE p/N` / `FIND NOT FOUND`）；失败文案按前缀泛化
#       （READ/ASK/FOLLOW + DENIED/FAILED）；status_line 与 --dump 行尾再追加 ` reader_links=<n> reader_missing=<m>`
#       （旧 25 键顺序不动，DESKTOP_STATUS 共 27 键；非 Reader 视图两值为 0）。
#     - usr/bin/aos-tui（2,527,232 B，sha256 01041c8464d6f9a8a0338b856c966607b920062c91fe6a5f3df3d52a32a02764；替代 H1 的
#       2,526,424 B 0ba68a9a…df6d）：新增 `:ask <query>`（同步调 `aos-net read --query <query> --actor tui --rule web`）。
#     - 与 pkgH1 逐成员比对：成员 1290→1291（仅 + ./etc/aos/net.conf；顺序不变，插在原第 52 个成员之后）；
#       内容差异仅 4 个文件 usr/bin/aos-net + usr/bin/aos-desktop + usr/bin/aos-tui + etc/aos/net.conf（新），加两份清单
#       AOS_TUI_NETWORK_PATHS.txt（+1 行 etc/aos/net.conf）与 AOS_TUI_NETWORK_MANIFEST.txt（aos-tui/aos-desktop/aos-net
#       三行 sha 更新 + 新增 net.conf 行）；aos-core（35,216 B a01ecb57…474d）、aos-caps（44,264 B 9bfe3ff1…e2b3）、
#       aos-strict-inference 及 4 项严格链清单逐字节不变；Wi-Fi 两文件保持 clean 版（wpa_supplicant.conf 133 B
#       sha 4afed923…0cb7 root:root 600；25-wlan.network 78 B sha f156196b…956fe root:root 644）；root:root 属主项由
#       6 项增为 7 项（+ etc/aos/net.conf）；其余成员内容/大小/属主与 pkgH1 相同（mtime 因重打刷新）。
#     - pkgH15 tar：94,904,320 B（POSIX/GNU tar 未压缩），sha256 065823ffa2d8da903cbe0722a3b9597dca686913169aaf87b967789d7170244f
#     - 新增/变更门卫：[2/6] `AOS_TUI_NETWORK_PATHS.txt` 行数由 41 项改为 42 项；新增 `etc/aos/net.conf` 存在、
#       属主/权限 root:root 644、不含生效行（只允许注释/空行）且含 search_endpoint 说明；其余门卫不变。
#   包 H2 门卫说明（2026-12-31；pkgH2 = pkgH15 +「连上真站」HTTPS 最小闭环；基于 pkgH15 tar 增量重打；
#     aos-core 与 aos-caps 两件不动，Wi-Fi 两文件保持 clean 版）：
#     - 新增 etc/ssl/certs/ca-certificates.crt（167,431 B，sha256 abdbee3fd02dfed3e85f784a4cab55791a6138f9af932ab87b4233e82aca3f44，
#       112 张 CA，root:root 0644；新增目录 etc/ssl/、etc/ssl/certs/ 为 ubuntu:ubuntu 0775）。
#       AOS_TUI_NETWORK_PATHS / AOS_TUI_NETWORK_MANIFEST 由 42 项增至 43 项（新增行 etc/ssl/certs/ca-certificates.crt，
#       位于 etc/aos/net.conf 之后，为清单第 31 行）；AOS_STRICT_INFERENCE_MANIFEST 仍 4 项且逐字节不变。
#     - usr/bin/aos-net（5,583,632 B，sha256 b1ed1df2302441c42cd0032312e7b6fd1a94a429f9550380618d9a20d5bdefc8；严格链
#       cross2 GCC 15.2.0，NEEDED 仅 libc.so.6；替代 H1.5 的 73,352 B 3671f52a496f979fdfc30c0818f4a687e77ea62299ea2ee639a35462a3d93d5d）：
#       静态链接严格链自编 OpenSSL 3.5.10（libssl.a dd28ea7f1b5d14d11a2a45eb95fce07477450c39e417588a8448920408220cee /
#       libcrypto.a 80bd07c1a494df35576265488b52cd862ed2ae61695f5453c4564474432944c3，pin 见 build/agent-core/tls-pin.txt）；
#       https:// 强制 TLS 1.2+ 证书链 + 主机名校验（IP SAN / DNS+SNI；无 --insecure、无明文回退、动态 libssl/libcrypto 不进 rootfs）；
#       CA 优先级 --cacert > env AOS_NET_CAFILE > /etc/ssl/certs/ca-certificates.crt；TLS 失败 slug：
#       tls-verify-failed detail=verify=<N>（20 不可信/缺 CA、10 过期、62 DNS 主机名不符、64 IP 字面量不符）、
#       tls-handshake-failed、tls-downgrade（https→http 重定向拒绝；http→https 升级允许）；NET_READ/NET_FETCH/NET_ERR
#       行尾追加 scheme=<http|https>，will 账本审计值同带 scheme=（NET_RESOLVE 行不变）；resolve 搜索模板允许 http(s)://。
#     - usr/bin/aos-desktop（7,244,480 B，sha256 a5ce01bba5b156ba61ca54c65bc155047b60751462bacf67b7ed0d4cb12c0892；
#       static-pie、NEEDED=0；替代 H1.5 的 7,242,472 B 81ac26fc961dd07e17f16c8c2c911850863fe12a53961808d14280a974b6f147）：
#       :read/:ask/:follow 失败文案映射 TLS slug（TLS CERT UNTRUSTED / TLS CERT EXPIRED / TLS HOSTNAME MISMATCH（62 与 64 同文案）/
#       TLS VERIFY FAILED / TLS HANDSHAKE FAILED / TLS DOWNGRADE BLOCKED；no-search-endpoint →
#       NO SEARCH ENDPOINT (SET search_endpoint= IN /etc/aos/net.conf)）；单测 121→128 passed（+7，1 ignored 不变）。
#     - usr/bin/aos-tui（2,527,296 B，sha256 e0b386d8fe53fd923378b44194d7206ebfba36a826bd55cb23fc484abf6bbfb0；替代 H1.5 的
#       2,527,232 B 01041c8464d6f9a8a0338b856c966607b920062c91fe6a5f3df3d52a32a02764）：HELP 增 `:read <https://url>`
#       （https URL 原样透传 aos-net，无 --insecure）；单测 5→6。
#     - 测试件（不进 rootfs tar）：build/agent-core/h2-certs/（test-only 证书，gen-h2-certs.sh + SHA256SUMS）、
#       build/agent-core/aos-tls-fixture.c + build-tls-fixture.sh（原生 TLS fixture，host 单测/QEMU 门禁用）。
#     - 与 pkgH15 逐成员比对：成员 1291→1294（+ ./etc/ssl/、./etc/ssl/certs/、./etc/ssl/certs/ca-certificates.crt；
#       顺序不变，插在 ./etc/ 之后）；内容差异仅 usr/bin/aos-net + usr/bin/aos-desktop + usr/bin/aos-tui + 两份清单；
#       root:root 属主项 7→8（+ CA bundle）；Wi-Fi 两文件保持 clean 版（wpa_supplicant.conf 133 B sha 4afed923…0cb7 root:root 600；
#       25-wlan.network 78 B sha f156196b…956fe root:root 644）；aos-core（a01ecb57…474d）、aos-caps（9bfe3ff1…e2b3）逐字节不变；
#       其余 1286 项为 ubuntu:ubuntu。
#     - pkgH2 tar：100,587,520 B（POSIX/GNU tar 未压缩），sha256 f13b902a28b9c8af347561110aa5e4dba773e4499116c22c63b6f7902df484e4
#     - 新增/变更门卫：[2/6] `AOS_TUI_NETWORK_PATHS.txt` 行数由 42 项改为 43 项；新增 etc/ssl/certs/ca-certificates.crt
#       存在、root:root 644、大小 167431、sha256 匹配、含 112 张证书、两清单含该行；aos-net 含 `OpenSSL 3.5.10`
#       且不含 libssl/libcrypto 动态库；[6/6] ls 增 CA bundle。其余门卫不变。
#     - 注意：本脚本不自动刷写；是否同步到真机由 lead 决定。
# 在真机上以 aos 用户执行（内部 sudo），全程不自动重启。
set -euo pipefail
[ "${AOS_REALMACHINE_FLASH_CONFIRM:-}" = YES ] || { echo "REFUSE: need AOS_REALMACHINE_FLASH_CONFIRM=YES" >&2; exit 1; }

IN=${IN:-/var/home/aos/aos-incoming/strict-tui/rootfs-tui.tar}
# 2026-12-24 包 G5c slim 版（= pkgG5b tar 替换 etc/wpa_supplicant/wpa_supplicant.conf 为 clean 133 B
# （wpa PSK 引号修复，解析 len=11）+ 更新 AOS_TUI_NETWORK_MANIFEST.txt 第 31 行 sha；
# pkgG5b = pkgG5 tar 增量替换 Wi-Fi 两文件 + 清单对应两行 + 规范 root/.ssh 属主；
# pkgG5 = pkgG4 tar 增量替换 usr/bin/aos-desktop 与其清单行；
# inject-tui-network.sh 已剔除 /usr/include、/usr/share/{doc,i18n,man,locale}、/usr/lib{64}/**/*.a）：
# 90,439,680 B（含包 A–G5c：goald 权限/重试死信/轮转/优先级 + 严格链 core WillRollback 及
# cap.grant.*/cap.release.*/notify.delivery.* 白名单 + 身体遥测 + aos-recipe 事务回滚 +
# aos-caps 能力租约 + aos-notify-d 出箱投递 + TUI/NL 能力与授权入口 + aos-desktop v2.3
# "NIGHT ATLAS · 夜航星图" 图形桌面（fbdev 直写 + evdev 键盘，aos-desktop@tty1 替代 tty1 ASCII TUI；
# 包 G5c wpa PSK 引号修复：wpa_supplicant.conf 133 B sha 4afed923…0cb7（root:root 600，解析 len=11）+ 清单第 31 行；
# 包 G5b 修复占位 Wi-Fi PSK / 测试 DNS 回归：25-wlan.network DNS=192.168.31.1（root:root 644，78 B f156196b…956fe）
# 取自 .pre-tui-wifi，清单第 33 行同步，root/.ssh 属主规范 root:root；桌面二进制与 pkgG5 相同 2,863,232 B sha256 8dd05c23…2a696）；
# 包 G5b tar 90,439,680 B（sha256 07b91983…78ee：Wi-Fi 两文件 + 清单两行 + root/.ssh 属主）；
# 包 G5 tar 90,439,680 B（二进制 2,863,232 B sha256 8dd05c23…2a696：夜航星图 + 仅换二进制/清单行，不新增路径）；
# 包 G4 tar 90,388,480 B（二进制 2,808,680 B sha256 83b72620…bbf09：居中面板默认收起 + --panel）；
# 包 G3 tar 90,388,480 B（二进制 2,807,688 B sha256 cd88566a…d431e）；
# 包 G2b 粒子环二进制 2,732,376 B sha256 3efb249d…b5287，tar 90,306,560 B；包 G2c tar 90,327,040 B；
# 包 G2 线条款二进制 2,733,768 B sha256 01ad20d8…4061；旧包 G tar 90,511,360 B；
# 更旧版含构建残留 128,778,240 B）。
# 包 H1 tar 93,163,520 B：在 pkgG5c tar 基础上新增 usr/bin/aos-net（43,680 B abf8d624…48d7）并替换
# aos-core（a01ecb57…474d）/ aos-caps（9bfe3ff1…e2b3，默认 cap_actors=root,agent,desktop,tui）/ aos-desktop（5,540,992 B 7ce07fe1…4536，输入线程版）/
# aos-tui（2,526,424 B 0ba68a9a…df6d），双清单 41 项 + 4 项（新增 usr/bin/aos-net；Wi-Fi 两文件保持 clean 版）。
# 包 H1.5 tar 94,904,320 B（pkgH1 增量重打：aos-net 73,352 B 3671f52a…3d3d5d / aos-desktop 7,242,472 B 81ac26fc…b6f147
# （atlas v3 7,445 字 + :ask/:follow/:find + reader_links/reader_missing）/ aos-tui 2,527,232 B 01041c84…a02764
# （+:ask）+ 新增 etc/aos/net.conf 1,303 B 38d97f8a…bd6832e root:root 644；双清单 42 项 + 4 项，成员 1291；
# aos-core/aos-caps 与 Wi-Fi 两文件 clean 版不动）。
# 包 H2 tar 100,587,520 B（pkgH15 增量重打：aos-net 5,583,632 B b1ed1df2302441c42cd0032312e7b6fd1a94a429f9550380618d9a20d5bdefc8（静态 OpenSSL 3.5.10 https）/
# aos-desktop 7,244,480 B a5ce01bba5b156ba61ca54c65bc155047b60751462bacf67b7ed0d4cb12c0892（TLS 失败文案）/ aos-tui 2,527,296 B
# e0b386d8fe53fd923378b44194d7206ebfba36a826bd55cb23fc484abf6bbfb0（HELP :read https）+ 新增 etc/ssl/certs/ca-certificates.crt 167,431 B
# abdbee3fd02dfed3e85f784a4cab55791a6138f9af932ab87b4233e82aca3f44 root:root 644；双清单 43 项 + 4 项，成员 1294；
# aos-core/aos-caps 与 Wi-Fi 两文件 clean 版不动）。
# 包 H2.5d tar（pkgH2 增量重打 + 动态桌面）：aos-desktop 5,949,200 B 47f99aee0294f96977e28b93bc7f7236e032e005797d2ea3a4c1334691e1fb17
# （动态链接 glibc+libgcc_s，NEEDED=libgcc_s.so.1 libm.so.6 libc.so.6 ld-linux）+ 新增 usr/lib/libgcc_s.so.1
# 1,387,416 B 893df06d4cd4608bea26615f08bef9aa79a13fa62bf628226064802cd3e22483（严格链 gcc15.2.0 补建 shared libgcc，
# build-libgcc-shared.sh，.comment GCC 15.2.0，NEEDED=libc.so.6）root:root 755；其余同 pkgH2（aos-net b1ed1df2…/aos-tui e0b386d8…/
# net.conf 1,303 B 38d97f8a…/CA 167,431 B abdbee3fd0… 不变）；双清单 44 项 + 4 项，成员 1295；tar 100,679,680 B。
# 包 G6 tar（pkgH2.5d 增量重打 + 能力热插拔）：+usr/bin/aos-creg（41,136 B 75756357c712280ab60bb98bff1726758c9a05001852213def8c072487a878f1，
# 严格链纯 libc NEEDED=libc.so.6，GCC 15.2.0）root:root 755；aos-caps 换 discover 注册表扫描版 e29a3f3e…fefc；
# aos-core 换 cap.registry.* 白名单版 052ed92e…21c0；双清单 45 项 + 4 项，成员 1296；tar 100,720,640 B 1f4aee97…4757。
# 包 G4 tar（pkgG6 增量重打 + 知识服役回流）：aos-distill 换服役归因版 6212de2b…e89b（analyze 归因 reason=skill: 服役
# subject + SKILL.md service_success/service_failure/tasks/generalized + hold:service 降级自愈）；aos-tui 换 aos-ipc
# 服役字段版 e884ecce…d253（static-pie）；其余同 pkgG6；双清单 45 项 + 4 项，成员 1296；tar 100,720,640 B 00f96b81…cc30。
# 包 G4 tar（pkgG6 增量重打 + 知识服役回流）：aos-distill 换服役归因版 6212de2b…e89b（analyze 归因 reason=skill: 服役
# subject + SKILL.md service_success/service_failure/tasks/generalized + hold:service 降级自愈）；aos-tui 换 aos-ipc
# 服役字段版 e884ecce…d253；aos-comp-headless c939e145…e14d + aos-agent-chat 1e28d69b…a613（knowledge 域修正——
# agent-runtime unit 下 XDG_STATE_HOME=/var/lib/aos/agent 使知识库错位 /var/lib/aos/agent/aos，distill 技能永不可
# 直达消费，改 AOS_KNOWLEDGE_DIR 口径读 /var/lib/aos）；其余同 pkgG6；双清单 45 项 + 4 项，成员 1296；
# tar 100,720,640 B ecc6cfab…0e7f（wpa conf 与 pkgG6 真值 sha 一致 4afed923…）。
# 包 G5「目标执行器」tar（pkgG4 增量重打 + 多步计划）：+usr/bin/aos-plan（40,528 B
# 2c6ffc41f0b0a2f6858e4aac480f2fbd5d4a9e6a46d32a238aee9405aae94977，严格链纯 libc NEEDED=libc.so.6，
# GCC 15.2.0）；aos-core 换 plan.* 白名单版 72fe2dc3…5f04；aos-agent-chat 换 extract_plan 版
# 3af4c57e…d400（static-pie）；aos-desktop 换 plan 视图行版 928e3f1c…3b6d（动态 NEEDED 白名单）；
# 双清单 46 项 + 4 项（+usr/bin/aos-plan），成员 1297；tar 100,853,760 B 5b90e426…9829。
# 包 G5 加固 T02 tar（文件级增量换 2 件、重算清单后重打）：aos-plan 换 R1/R2/R3+R8 加固版
# 918f3b19…2ee0（40,632 B，严格链纯 libc NEEDED=libc.so.6 / GCC 15.2.0）；
# aos-agent-runtime.service 换 8c966a60…342（Type=simple 下 `wait $CPID $APID` 只跟踪 MainPID=sh，
# 单子进程死 unit 仍 active 且 Restart 不触发；改 sh 主动 kill -0 监控，任一退出即 exit 1 整对重启）。
# 双清单 46/46 + 4/4 自校 OK，成员 1297 / 100,853,760 B 不变；tar sha 479323db…dd6a。
# C5：包 G5 加固 C1–C4 累计最终版 tar（1 件文件级增量替换 + 清单回算后重打）：
# usr/bin/aos-plan → 9dca31f8…c02f5b（45,360 B，严格链纯 libc NEEDED=libc.so.6 / GCC 15.2.0；
# R4/R9a/R1/R2/R3 + R6 retry 幂等 + R5 plan 运行锁与读侧复核 + R7 env 字符集/R9b popen→fork/execv）；
# aos-agent-runtime.service 保持 8c966a60…342 不变；双清单 46/46 + 4/4 自校 OK
#（AOS_STRICT_INFERENCE_MANIFEST.txt 4 项不含 aos-plan，未变）；成员 1297 / 100,853,760 B
# 现场实测不变（ELF +4,608 B 由 ustar 10240 B 阻塞因子尾部填充吸收）；tar sha ca2ff324…be99。
# 夜航知识星环 v3（本轮）：桌面重设计原型 aos-desktop-redesign.html 落地，新增 src/v3.rs
# 装饰层（真实陆地边界点阵 + 经纬网 + 琥珀星尘弧 + 离散莫比斯粒子星云 + 汇入散点），
# 契约层/chrome/单测口径不动。文件级增量换 2 件（usr/bin/aos-desktop + 清单）后重打：
# 新 ELF aad02f06…7faf / 5,985,976 B；双清单 46/46 + 4/4 自校 OK；成员 1297 不变，
# 字节数因新 ELF 更小跨过 10240 B 阻塞因子降为 100,843,520 B（现场实测，不作假定）；
# 虹彩夜航 v4（本轮）：按用户反馈改底色（深空黑 → 深石墨灰）、地图（钢青蓝 → 暖灰白）、
# 中间星环（琥珀/青 → 五彩斑斓的白：近白主体 + 稀疏虹彩彩点）。theme.rs 色板层级相对
# BG 的明暗关系不变，信号色 ACCENT/SUCCESS 契约层冻结。文件级增量换 2 件后重打：
# 新 ELF c645a445…45ac / 5,985,688 B；双清单 46/46 + 4/4 自校 OK；成员 1297 / 100,843,520 B
# 现场实测不变（v4 ELF 比 v3 小 288 B，仍在同一 ustar 10240 B 阻塞因子内）；
# tar sha e1269668…aa36（v4，历史轮次）。
# 「天空之梦」v5（本轮）：按用户指定配色图「大自然的配色·天空之梦」中国传统色
# （晨雾蓝 / 飞燕草蓝 / 藤紫色 / 兰花粉 / 铃铛花蓝 / 绀桔梗）重搭 v3 虹彩彩点与
# theme.rs UI 中性令牌；BG 与暖灰白地图沿用 v4 裁定不动（不回退到黑、不引入偏蓝），
# 信号色 ACCENT/SUCCESS 契约层冻结。文件级增量换 2 件后重打：
# 新 ELF c5c45627…4c7a / 5,985,984 B；双清单 46/46 + 4/4 自校 OK；成员 1297 /
# 100,843,520 B 现场实测不变（v5 ELF 比 v4 大 296 B，仍在同一 ustar 阻塞因子内）；
# tar sha 56d17557…ead5f。上方 e1269668…aa36 / 18ee56a8…523b / ca2ff324…be99 等
# 均为历史轮次沿革，非当前 pin。
# 「中文控制台」v6（本轮）：views.rs 落地输入行中文 placeholder（原型 .ph 逐字，l.faces.body +
# MUTED，光标紧随，不污染 reader_cjk 诊断）与 cmdbar 顶边渐变线（原型 .cmdbar::before
# BG→ACCENT_DIM→ACCENT→ACCENT_DIM→BG）；INPUT_HINT_* 冻结串、idle 双提示语、S6b 文字承载面边界不变。
# 文件级增量换 2 件后重打：新 ELF 01632211…c7ea / 5,986,728 B；双清单 46/46 + 4/4 自校 OK；
# 成员 1297 / 100,843,520 B 现场实测不变（v6 ELF 比 v5 大 744 B，仍在同一 ustar 阻塞因子内）；
# tar sha 480911ba…7abab（v6 历史轮次）。
# 「智能体真融合」v7（本轮）：aos-comp-headless/aos-agent-chat/aos-strict-inference 三件换新
# （权威账本接入 aos-core、心智投影含真实运行态与投影落点统一 /var/lib/aos、system 提示与
# 历史分离、多轮会话历史、Qwen3-0.6B 中文模型、agent-runtime unit 接入 core socket）；
# 双清单 46/46 + 4/4 自校 OK；成员 1297 / 101,171,200 B；tar sha 7dc87cbf…4c7d；
# unit sha 2968709b…0034；strict-inference e29d7edd…ca30 / 8,741,360 B；
# 模型 Qwen3-0.6B-Q3_K_M.gguf 347,127,488 B sha 30bb9f92…1f5d。
TAR_SHA=7dc87cbf2bb270e11dc1c2b06dca6fc6ea93f46fb6b3adcc311ccb24e17b4c7d
ROOT=/boot/aos-strict-rootfs
BACKUP=/boot/aos-strict-rootfs.pre-tui-wifi
STAGE=/boot/.aos-strict-rootfs.tui-new
# 模型入参（默认取当前 pin：Qwen3-0.6B-Q3_K_M，Apache-2.0；2027-01-02 起替代 SmolLM2-360M）
MODEL_FILE=${MODEL_FILE:-Qwen3-0.6B-Q3_K_M.gguf}
MODEL_SHA=${MODEL_SHA:-30bb9f9222cf58c076277879881a24e7127a10be32076d76d8c70f8defc01f5d}
MODEL_BYTES=${MODEL_BYTES:-347127488}
MODEL_SRC=${MODEL_SRC:-/var/home/aos/aos-incoming/strict-tui/$MODEL_FILE}
SUDO_PW="${AOS_SUDO_PW:?set AOS_SUDO_PW}"
su_run(){ echo "$SUDO_PW" | sudo -S -p "" "$@"; }

die(){ echo "TUI_FLASH_FAIL: $*" >&2; exit 1; }
ok(){ echo "TUI_FLASH_OK: $*"; }

echo "[0/6] 前置校验"
[ -f "$IN" ] || die "rootfs tar 未传到真机: $IN"
[ "$(su_run sha256sum "$IN" | cut -d' ' -f1)" = "$TAR_SHA" ] || die "rootfs tar SHA 不符"
[ -f "$MODEL_SRC" ] || die "模型文件未传到真机: $MODEL_SRC"
[ "$(su_run sha256sum "$MODEL_SRC" | cut -d' ' -f1)" = "$MODEL_SHA" ] || die "模型 SHA 不符: $MODEL_SRC"
MSIZE=$(su_run stat -c %s "$MODEL_SRC" 2>/dev/null || echo 0)
[ "$MSIZE" = "$MODEL_BYTES" ] || die "模型字节数不符: got $MSIZE expected $MODEL_BYTES"
[ -d "$ROOT" ] || die "当前 strict rootfs 不存在: $ROOT（旧栈可能未把 p7 挂到 /boot：查 findmnt /boot，必要时 sudo mount /dev/nvme0n1p7 /boot）"
[ -x "$ROOT/sbin/init" ] || die "当前 rootfs 缺 sbin/init（状态异常，停止）"
[ ! -L "$BACKUP" ] || die "备份路径是符号链接，拒绝删除: $BACKUP"
# p7 只有 974M：写盘峰值 = 当前 rootfs 备份副本（cp -a，可能已含 360M Q3_K_M 模型 ≈ 224M）
#                      + staging 解包（≈ tar 体积）+ 切换后模型落盘（通常由旧 rootfs 释放抵消）。
# 旧 BACKUP（.pre-tui-wifi）会在 [1/6] 先被删除以腾空间，因此空间门卫必须把它计入可用量；
# 计入门卫前不删目录（若计入后仍不足则直接 die，不破坏现状与旧回退）。
USE_KB=$(( MODEL_BYTES / 1024 ))
IN_KB=$(( ($(su_run stat -c %s "$IN") + 1023) / 1024 ))
UNPACK_KB=$(( IN_KB + 16384 ))          # tar 未压缩，解包 ≈ tar 体积 + 16M 余量
ROOT_KB=$(su_run du -sk "$ROOT" | awk '{print $1}')   # 当前 rootfs 实际占用（含 /aos/models）
COPY_KB=$(( ROOT_KB > USE_KB ? ROOT_KB : USE_KB ))    # 峰值备份副本 / 切换后模型副本二者取大
SAFETY_KB=16384                          # 留 16M 余量避免写满 p7
NEED_KB=$(( UNPACK_KB + COPY_KB + SAFETY_KB ))
AVAIL_KB=$(df -Pk /boot | awk 'NR==2{print $4}')
BACKUP_KB=0
if [ -d "$BACKUP" ]; then
  BACKUP_KB=$(su_run du -sk "$BACKUP" | awk '{print $1}')
fi
EFF_AVAIL_KB=$(( AVAIL_KB + BACKUP_KB ))
[ "$EFF_AVAIL_KB" -ge "$NEED_KB" ] || die "p7 /boot 可用空间不足：需 ${NEED_KB}KB（备份副本 ${COPY_KB}K + 解包 ${UNPACK_KB}K + 余量 ${SAFETY_KB}K），当前可用 ${AVAIL_KB}K，可回收旧 BACKUP ${BACKUP_KB}K，合计 ${EFF_AVAIL_KB}K；请先清理 p7 其它旧备份"
ok "空间门卫：可用 ${AVAIL_KB}K + 可回收旧 BACKUP ${BACKUP_KB}K = ${EFF_AVAIL_KB}K ≥ 需 ${NEED_KB}K（备份副本 ${COPY_KB}K + 解包 ${UNPACK_KB}K + 余量 ${SAFETY_KB}K）"
# 确认当前引导栈是旧栈（不允许在严格链运行时写自己的 rootfs）
CUR=$(su_run efibootmgr 2>/dev/null | grep -oP 'BootCurrent: \K[0-9A-F]+' || true)
[ "$CUR" = "0004" ] || die "BootCurrent=$CUR 非旧栈 0004（可能在严格链运行时，停止）"
ok "SHA 一致（tar+模型）、当前旧栈 0004、rootfs 就位"

echo "[1/6] 备份当前 rootfs → $BACKUP"
su_run rm -rf "$BACKUP"
su_run cp -a "$ROOT" "$BACKUP"
[ -x "$BACKUP/sbin/init" ] || die "备份失败"
ok "备份完成：$BACKUP"

echo "[2/6] 解包新 rootfs 到 staging"
su_run rm -rf "$STAGE"
su_run mkdir -p "$STAGE"
su_run tar -xf "$IN" -C "$STAGE"
# 修正 /root 与密钥属主（tar 由非 root 打包，/root 可能是 uid1000；dropbear 要求密钥文件属主 root 或本人）
# 并修正 /etc 关键文件属主。失败即中止，绝不能切换一个无法密钥登录的 rootfs。
if [ -d "$STAGE/root" ]; then
  su_run chown root:root "$STAGE/root"
  su_run chmod 700 "$STAGE/root"
  if [ -d "$STAGE/root/.ssh" ]; then
    su_run chown -R root:root "$STAGE/root/.ssh"
    su_run chmod 700 "$STAGE/root/.ssh"
    if [ -f "$STAGE/root/.ssh/authorized_keys" ]; then
      su_run chmod 600 "$STAGE/root/.ssh/authorized_keys"
    fi
  fi
fi
for f in etc/shadow etc/passwd etc/group etc/gshadow; do
  if [ -f "$STAGE/$f" ]; then su_run chown root:root "$STAGE/$f"; fi
done
# 包 G5b 硬门卫：staging 内 root/.ssh/authorized_keys 必须属主 root:root 且 600（dropbear 会拒读非 root 的密钥文件；
# tar 内已规范为 0:0，此处校验 chown/chmod 之后的结果，失败即中止，绝不切换无法密钥登录的 rootfs）
[ "$(su_run stat -c %u:%g "$STAGE/root/.ssh/authorized_keys")" = "0:0" ] || die "staging root/.ssh/authorized_keys 属主非 root:root（dropbear 将拒读）"
[ "$(su_run stat -c %a "$STAGE/root/.ssh/authorized_keys")" = "600" ] || die "staging root/.ssh/authorized_keys 权限非 600"
[ -x "$STAGE/sbin/init" ] || die "新 rootfs 缺 sbin/init"
[ -x "$STAGE/usr/bin/aos-tui" ] || die "新 rootfs 缺 aos-tui"
# 包 G：图形桌面（fbdev + evdev；tty1 默认界面，aos-tui 保留作 ASCII 回退）
[ -x "$STAGE/usr/bin/aos-desktop" ] || die "新 rootfs 缺 aos-desktop"
[ -f "$STAGE/usr/lib/systemd/system/aos-desktop@.service" ] || die "新 rootfs 缺 aos-desktop@.service"
grep -q '^ExecStart=/usr/bin/aos-desktop' "$STAGE/usr/lib/systemd/system/aos-desktop@.service" || die "aos-desktop@.service ExecStart 不符"
grep -q 'echo 3 > /proc/sys/kernel/printk' "$STAGE/usr/lib/systemd/system/aos-desktop@.service" || die "aos-desktop@.service 未压制内核 console 日志"
[ -L "$STAGE/etc/systemd/system/multi-user.target.wants/aos-desktop@tty1.service" ] || die "aos-desktop@tty1.service 未 enable"
[ ! -e "$STAGE/etc/systemd/system/multi-user.target.wants/aos-tui@tty1.service" ] || die "aos-tui@tty1.service 仍被 enable（应仅启用 aos-desktop@tty1）"
[ -f "$STAGE/usr/lib/firmware/iwlwifi-so-a0-gf-a0-89.ucode" ] || die "新 rootfs 缺 AX211 固件"
grep -q 'echo 3 > /proc/sys/kernel/printk' "$STAGE/usr/lib/systemd/system/aos-tui@.service" || die "新 rootfs 未压制内核 console 日志"
# Wi-Fi 修复门卫（接口名匹配 + udev 自动拉起 + 探针）
grep -q '^Name=wl\*' "$STAGE/etc/systemd/network/25-wlan.network" || die "25-wlan.network 未匹配 wl*"
grep -q 'DHCP=yes' "$STAGE/etc/systemd/network/25-wlan.network" || die "25-wlan.network 缺 DHCP=yes"
# 包 G5b 硬门卫（占位回归）：wpa conf 不得是 inject 默认占位 PSK（CHANGE-ME），wlan 不得是占位测试网段 DNS
# 注意：staging 内 wpa_supplicant.conf 由 tar 以 root:root 600 解出，aos 直接 grep 权限不够，必须 su_run 读
! su_run grep -q 'CHANGE-ME' "$STAGE/etc/wpa_supplicant/wpa_supplicant.conf" || die "wpa_supplicant.conf 仍为占位 PSK（含 CHANGE-ME）——Wi-Fi 关联会一直失败"
# 包 G5c 硬门卫（PSK 引号 bug）：psk 行必须是单个合法 `psk="..."`（闭合引号后不得再粘引号；否则多余引号会被算进口令 → len 13 vs 11）
su_run grep -qE '^[[:space:]]*psk="[^"]+"$' "$STAGE/etc/wpa_supplicant/wpa_supplicant.conf" || die "wpa_supplicant.conf 缺合法 psk=\"...\" 行（引号对）——PSK 无法正确解析"
! su_run grep -qE 'psk="[^"]*""' "$STAGE/etc/wpa_supplicant/wpa_supplicant.conf" || die "wpa_supplicant.conf 的 psk 行尾部多粘了引号（psk=\"...\"\"）——会把多余引号算进口令（len 13 vs 11），关联必失败"
! grep -q '192\.0\.2\.1' "$STAGE/etc/systemd/network/25-wlan.network" || die "25-wlan.network 仍含占位测试网段 DNS 192.0.2.1（应为 DNS=192.168.31.1）"
grep -q 'SYSTEMD_WANTS.*wpa_supplicant@%k.service' "$STAGE/etc/udev/rules.d/70-aos-wifi.rules" || die "缺 Wi-Fi udev 自动拉起规则"
[ -x "$STAGE/usr/bin/aos-net-probe.sh" ] || die "缺网络探针脚本"
[ -L "$STAGE/etc/systemd/system/multi-user.target.wants/wpa_supplicant@wlp0s20f3.service" ] || die "wpa_supplicant@wlp0s20f3 未 enable"
grep -q 'RuntimeDirectory=wpa_supplicant' "$STAGE/usr/lib/systemd/system/wpa_supplicant@.service" || die "wpa unit 缺 RuntimeDirectory"
grep -q 'aos-net-probe.sh' "$STAGE/usr/lib/systemd/system/wpa_supplicant@.service" || die "wpa unit 缺探针钩子"
grep -q 'ip -4 addr show' "$STAGE/usr/bin/aos-net-probe.sh" || die "探针未用 ip（rootfs 无 ifconfig/route）"
! grep -qE '^[^#]*(ifconfig|route -n)' "$STAGE/usr/bin/aos-net-probe.sh" || die "探针仍调用不存在的 ifconfig/route"
grep -q 'kill -0 "\$OLDPID"' "$STAGE/usr/bin/aos-net-probe.sh" || die "探针缺 PID 自恢复锁"
grep -q 'ping -4 -c 2 -W 2 www.baidu.com' "$STAGE/usr/bin/aos-net-probe.sh" || die "探针域名 ping 未强制 IPv4"
grep -q '^hosts:.*dns' "$STAGE/etc/nsswitch.conf" || die "nsswitch.conf hosts 缺 dns（域名解析不生效）"
[ -x "$STAGE/usr/bin/aos-tools" ] || die "缺 aos-tools"
grep -aq 'WillSnapshot' "$STAGE/usr/bin/aos-tools" || die "aos-tools 非扩展版（缺 willget/willpatch）"
# 严格链 SSH（dropbear）门卫：二进制/unit/enable/root 哈希/无 -E
[ -x "$STAGE/usr/sbin/dropbear" ] || die "新 rootfs 缺 dropbear"
[ -d "$STAGE/etc/dropbear" ] || die "新 rootfs 缺 /etc/dropbear 目录（-R 生成主机密钥失败，SSH 握手即断）"
grep -q 'ExecStart=/usr/sbin/dropbear -F -R -p 22' "$STAGE/usr/lib/systemd/system/dropbear.service" || die "dropbear unit ExecStart 不符"
! grep -q 'dropbear -F -E' "$STAGE/usr/lib/systemd/system/dropbear.service" || die "dropbear unit 仍带 -E"
[ -L "$STAGE/etc/systemd/system/multi-user.target.wants/dropbear.service" ] || die "dropbear 未 enable"
# 注意：上面已把 staging 内 etc/shadow 修正为 root:root 600，必须用 su_run 读（aos 直接 grep 会权限不够）
su_run grep -q '^root:\$6\$' "$STAGE/etc/shadow" || die "root 密码哈希未设置"
# 严格链本机推理门卫（ELF + service + 本机配置 + 运行时清单 + 双清单）
[ -x "$STAGE/usr/bin/aos-strict-inference" ] || die "新 rootfs 缺 aos-strict-inference"
[ -f "$STAGE/usr/lib/systemd/system/aos-inference.service" ] || die "新 rootfs 缺 aos-inference.service"
[ -L "$STAGE/etc/systemd/system/multi-user.target.wants/aos-inference.service" ] || die "aos-inference.service 未 enable"
grep -q 'Before=aos-agent-runtime.service' "$STAGE/usr/lib/systemd/system/aos-inference.service" || die "aos-inference.service 缺 Before=aos-agent-runtime.service"
grep -q 'Restart=always' "$STAGE/usr/lib/systemd/system/aos-inference.service" || die "aos-inference.service 缺 Restart=always"
grep -q 'Environment=AOS_OPENCODE_URL=http://127.0.0.1:4096' "$STAGE/usr/lib/systemd/system/aos-agent-runtime.service" || die "agent-runtime 默认 URL 非本机 127.0.0.1:4096"
grep -q '^Wants=aos-inference.service' "$STAGE/usr/lib/systemd/system/aos-agent-runtime.service" || die "agent-runtime 缺 Wants=aos-inference.service"
grep -q '^After=.*aos-inference.service' "$STAGE/usr/lib/systemd/system/aos-agent-runtime.service" || die "agent-runtime 缺 After=aos-inference.service"
# 主动目标守护门卫（aos-goald + unit + enable）
[ -x "$STAGE/usr/bin/aos-goald" ] || die "新 rootfs 缺 aos-goald"
[ -f "$STAGE/usr/lib/systemd/system/aos-goald.service" ] || die "新 rootfs 缺 aos-goald.service"
# 包 C/D 门卫：身体遥测 + 配方事务工具 + 严格链 core WillRollback + body unit 读配方 env
[ -x "$STAGE/usr/bin/aos-body-sim" ] || die "新 rootfs 缺 aos-body-sim"
[ -x "$STAGE/usr/bin/aos-body-bridge" ] || die "新 rootfs 缺 aos-body-bridge"
[ -x "$STAGE/usr/bin/aos-recipe" ] || die "新 rootfs 缺 aos-recipe"
grep -q 'aos-body-sim --period-ms' "$STAGE/usr/lib/systemd/system/aos-body.service" || die "aos-body.service 未接身体仿真板"
grep -q 'EnvironmentFile=-/var/lib/aos/recipe/body.env' "$STAGE/usr/lib/systemd/system/aos-body.service" || die "aos-body.service 未接配方 env"
grep -aq 'WillRollback' "$STAGE/usr/bin/aos-core" || die "aos-core 缺 WillRollback"
grep -aq 'WillRollback' "$STAGE/usr/bin/aos-tools" || die "aos-tools 缺 willrollback"
grep -q '^ExecStart=/usr/bin/aos-goald --state-dir /var/lib/aos/goal daemon' "$STAGE/usr/lib/systemd/system/aos-goald.service" || die "aos-goald.service ExecStart 不含持久状态目录"
[ -L "$STAGE/etc/systemd/system/multi-user.target.wants/aos-goald.service" ] || die "aos-goald.service 未 enable"
[ -f "$STAGE/etc/aos/inference/model-manifest.json" ] || die "缺 /etc/aos/inference/model-manifest.json"
grep -q "\"model_id\": \"${MODEL_FILE%.gguf}\"" "$STAGE/etc/aos/inference/model-manifest.json" || die "model-manifest model_id 非 $MODEL_FILE"
grep -q "\"model_path\": \"/aos/models/${MODEL_FILE}\"" "$STAGE/etc/aos/inference/model-manifest.json" || die "model-manifest model_path 非 /aos/models/$MODEL_FILE"
grep -q "\"model_sha256\": \"${MODEL_SHA}\"" "$STAGE/etc/aos/inference/model-manifest.json" || die "model-manifest model_sha256 与 MODEL_SHA 不符"
grep -q "\"model_bytes\": ${MODEL_BYTES}" "$STAGE/etc/aos/inference/model-manifest.json" || die "model-manifest model_bytes 与 MODEL_BYTES 不符"
STAGE_BIN_SHA=$(cd "$STAGE" && sha256sum usr/bin/aos-strict-inference | cut -d' ' -f1)
grep -q "\"binary_sha256\": \"${STAGE_BIN_SHA}\"" "$STAGE/etc/aos/inference/model-manifest.json" || die "model-manifest binary_sha256 与 rootfs 内 ELF 不符"
grep -q '"model": "aos-strict/' "$STAGE/etc/aos/opencode-engine.json" || die "opencode-engine.json model 非 aos-strict/*"
grep -q 'http://127.0.0.1:4096/v1' "$STAGE/etc/aos/opencode-engine.json" || die "opencode-engine.json baseURL 非本机 127.0.0.1:4096/v1"
if grep -rIn '192\.0\.2\.160' "$STAGE/etc/aos" "$STAGE/usr/lib/systemd/system/aos-agent-runtime.service" "$STAGE/usr/lib/systemd/system/aos-inference.service" 2>/dev/null; then
  die "新 rootfs 仍含宿主地址 192.0.2.160"
fi
# 包 E 可执行门卫：能力发现/授权租约（aos-caps）+ 出箱通知投递（aos-notify-d）+ unit/enable + core 白名单
[ -x "$STAGE/usr/bin/aos-caps" ] || die "新 rootfs 缺 aos-caps"
[ -x "$STAGE/usr/bin/aos-notify-d" ] || die "新 rootfs 缺 aos-notify-d"
[ -f "$STAGE/usr/lib/systemd/system/aos-notify-d.service" ] || die "新 rootfs 缺 aos-notify-d.service"
grep -q '^ExecStart=/usr/bin/aos-notify-d --daemon' "$STAGE/usr/lib/systemd/system/aos-notify-d.service" || die "aos-notify-d.service ExecStart 不符"
grep -q '^After=aos-goald.service' "$STAGE/usr/lib/systemd/system/aos-notify-d.service" || die "aos-notify-d.service 缺 After=aos-goald.service"
grep -q '^Restart=always' "$STAGE/usr/lib/systemd/system/aos-notify-d.service" || die "aos-notify-d.service 缺 Restart=always"
[ -L "$STAGE/etc/systemd/system/multi-user.target.wants/aos-notify-d.service" ] || die "aos-notify-d.service 未 enable"
grep -aq 'cap.grant.' "$STAGE/usr/bin/aos-core" || die "aos-core 缺 cap.grant.* 白名单"
grep -aq 'cap.release.' "$STAGE/usr/bin/aos-core" || die "aos-core 缺 cap.release.* 白名单"
grep -aq 'notify.delivery.' "$STAGE/usr/bin/aos-core" || die "aos-core 缺 notify.delivery.* 白名单"
# 包 H1 门卫：联网阅读最小闭环（aos-net + core 白名单 net.fetch.* / web.read.*；AOS_TUI_NETWORK_PATHS 40→41 项）
[ -x "$STAGE/usr/bin/aos-net" ] || die "新 rootfs 缺 aos-net"
grep -aq 'net.fetch.' "$STAGE/usr/bin/aos-core" || die "aos-core 缺 net.fetch.* 白名单"
grep -aq 'web.read.' "$STAGE/usr/bin/aos-core" || die "aos-core 缺 web.read.* 白名单"
# 包 G6 门卫：能力热插拔注册表（aos-creg 严格链纯 libc NEEDED=libc + core 白名单 cap.registry.*）
[ -x "$STAGE/usr/bin/aos-creg" ] || die "新 rootfs 缺 aos-creg（包 G6）"
if command -v readelf >/dev/null 2>&1; then
  CREG_NEED=$(readelf -d "$STAGE/usr/bin/aos-creg" 2>/dev/null | grep '(NEEDED)' | sed -E 's/.*\[([^]]+)\].*/\1/' | sort -u || true)
  [ -n "$CREG_NEED" ] || die "aos-creg NEEDED 提取为空"
  for lib in $CREG_NEED; do
    case "$lib" in
      libc.so.6) ;;
      *) die "aos-creg NEEDED 含非白名单库: $lib（严格链纯 libc）" ;;
    esac
  done
fi
grep -aq 'cap.registry.' "$STAGE/usr/bin/aos-core" || die "aos-core 缺 cap.registry.* 白名单"
[ "$(wc -l < "$STAGE/AOS_TUI_NETWORK_PATHS.txt")" = 45 ] || die "AOS_TUI_NETWORK_PATHS 非 45 项"
# 包 H2.5d 门卫：桌面动态链接 + 严格链 shared libgcc（root:root 755；桌面 NEEDED ⊆ glibc 系+libgcc_s）
[ -f "$STAGE/usr/lib/libgcc_s.so.1" ] || die "新 rootfs 缺 usr/lib/libgcc_s.so.1"
[ "$(stat -c '%U:%G %a' "$STAGE/usr/lib/libgcc_s.so.1")" = "root:root 755" ] || die "libgcc_s.so.1 属主/权限非 root:root 755"
file "$STAGE/usr/bin/aos-desktop" | grep -q "dynamically linked" || die "aos-desktop 非动态链接（包 H2.5d 应为动态件）"
# 包 H2.5d：NEEDED 白名单。旧栈宿主可能无 readelf（.113 实测无 binutils）→
# 回退用 staging 自带的动态链接器 `ld-linux --list` 提取依赖库名（同样 fail-closed）。
DESK_NEED=""
if command -v readelf >/dev/null 2>&1; then
  DESK_NEED=$(readelf -d "$STAGE/usr/bin/aos-desktop" 2>/dev/null | grep '(NEEDED)' | sed -E 's/.*\[([^]]+)\].*/\1/' | sort -u || true)
else
  LDSO_STAGE=$(ls "$STAGE/lib64/ld-linux-x86-64.so.2" "$STAGE/usr/lib/ld-linux-x86-64.so.2" 2>/dev/null | head -1)
  [ -n "$LDSO_STAGE" ] || die "staging 缺动态链接器 ld-linux（无法做 NEEDED 门卫）"
  DESK_NEED=$("$LDSO_STAGE" --list "$STAGE/usr/bin/aos-desktop" 2>/dev/null | sed -n 's/^[[:space:]]*\([a-zA-Z0-9._+-]*\.so[0-9.]*\) => .*/\1/p' | sort -u || true)
fi
[ -n "$DESK_NEED" ] || die "aos-desktop 无 NEEDED（疑似静态件）"
for lib in $DESK_NEED; do
  case "$lib" in
    libc.so.6|libm.so.6|libdl.so.2|libpthread.so.0|libgcc_s.so.1|ld-linux-x86-64.so.2) ;;
    libstdc++.so.6) die "aos-desktop NEEDED 含 libstdc++（禁止 C++ 运行时）" ;;
    *) die "aos-desktop NEEDED 含非白名单库: $lib" ;;
  esac
done
grep -qx 'usr/lib/libgcc_s.so.1' "$STAGE/AOS_TUI_NETWORK_PATHS.txt" || die "AOS_TUI_NETWORK_PATHS.txt 缺 usr/lib/libgcc_s.so.1 行"
grep -qx 'usr/bin/aos-creg' "$STAGE/AOS_TUI_NETWORK_PATHS.txt" || die "AOS_TUI_NETWORK_PATHS.txt 缺 usr/bin/aos-creg 行（包 G6）"
# 包 H1.5 门卫：搜索模板配置 etc/aos/net.conf（root:root 644；默认只含注释/空行、无生效行）+ 清单含该行
[ -f "$STAGE/etc/aos/net.conf" ] || die "新 rootfs 缺 /etc/aos/net.conf"
[ "$(stat -c '%U:%G %a' "$STAGE/etc/aos/net.conf")" = "root:root 644" ] || die "etc/aos/net.conf 属主/权限非 root:root 644（实际 $(stat -c '%U:%G %a' "$STAGE/etc/aos/net.conf")）"
if grep -qE '^[[:space:]]*[^#[:space:]]' "$STAGE/etc/aos/net.conf"; then die "etc/aos/net.conf 含生效行（仓库默认应只含注释/空行）"; fi
grep -q 'search_endpoint=' "$STAGE/etc/aos/net.conf" || die "etc/aos/net.conf 缺 search_endpoint 配置说明"
grep -qx 'etc/aos/net.conf' "$STAGE/AOS_TUI_NETWORK_PATHS.txt" || die "AOS_TUI_NETWORK_PATHS.txt 缺 etc/aos/net.conf 行"
grep -q '  etc/aos/net.conf$' "$STAGE/AOS_TUI_NETWORK_MANIFEST.txt" || die "AOS_TUI_NETWORK_MANIFEST.txt 缺 etc/aos/net.conf 行"
# 包 H2 门卫：系统 CA bundle（etc/ssl/certs/ca-certificates.crt；root:root 644；167431 B / 112 张 / 固定 sha256）+ 两清单一览含该行
[ -f "$STAGE/etc/ssl/certs/ca-certificates.crt" ] || die "新 rootfs 缺 /etc/ssl/certs/ca-certificates.crt（系统 CA bundle）"
[ "$(stat -c '%U:%G %a' "$STAGE/etc/ssl/certs/ca-certificates.crt")" = "root:root 644" ] || die "etc/ssl/certs/ca-certificates.crt 属主/权限非 root:root 644（实际 $(stat -c '%U:%G %a' "$STAGE/etc/ssl/certs/ca-certificates.crt")）"
[ "$(stat -c %s "$STAGE/etc/ssl/certs/ca-certificates.crt")" = 167431 ] || die "etc/ssl/certs/ca-certificates.crt 大小非 167431 B（实际 $(stat -c %s "$STAGE/etc/ssl/certs/ca-certificates.crt")）"
[ "$(sha256sum "$STAGE/etc/ssl/certs/ca-certificates.crt" | cut -d' ' -f1)" = "abdbee3fd02dfed3e85f784a4cab55791a6138f9af932ab87b4233e82aca3f44" ] || die "etc/ssl/certs/ca-certificates.crt sha256 不符（实际 $(sha256sum "$STAGE/etc/ssl/certs/ca-certificates.crt" | cut -d' ' -f1)）"
[ "$(grep -c '^-----BEGIN CERTIFICATE-----$' "$STAGE/etc/ssl/certs/ca-certificates.crt")" = 112 ] || die "etc/ssl/certs/ca-certificates.crt 证书张数非 112"
grep -qx 'etc/ssl/certs/ca-certificates.crt' "$STAGE/AOS_TUI_NETWORK_PATHS.txt" || die "AOS_TUI_NETWORK_PATHS.txt 缺 etc/ssl/certs/ca-certificates.crt 行"
grep -q '  etc/ssl/certs/ca-certificates.crt$' "$STAGE/AOS_TUI_NETWORK_MANIFEST.txt" || die "AOS_TUI_NETWORK_MANIFEST.txt 缺 etc/ssl/certs/ca-certificates.crt 行"
# 包 H2 门卫：aos-net 为含 TLS 的新件（静态 OpenSSL 3.5.10；不得带 libssl/libcrypto 动态库或外部 openssl/curl 可执行）
grep -q 'OpenSSL 3.5.10' "$STAGE/usr/bin/aos-net" || die "aos-net 不含 OpenSSL 3.5.10（不是包 H2 的 https 新件）"
[ -z "$(readelf -d "$STAGE/usr/bin/aos-net" 2>/dev/null | grep -E 'NEEDED.*(libssl|libcrypto)')" ] || die "aos-net 依赖动态 libssl/libcrypto"
[ ! -e "$STAGE/usr/bin/curl" ] && [ ! -e "$STAGE/usr/bin/wget" ] && [ ! -e "$STAGE/usr/bin/openssl" ] || die "rootfs 不应含 curl/wget/openssl 可执行"
[ -z "$(find "$STAGE" \( -name 'libssl*' -o -name 'libcrypto*' \) -print -quit 2>/dev/null)" ] || die "rootfs 不应含动态 libssl/libcrypto 文件"
[ ! -e "$STAGE/etc/aos-h2" ] && [ ! -e "$STAGE/usr/bin/aos-tls-fixture" ] || die "rootfs 不得含测试件 etc/aos-h2 / aos-tls-fixture"
# 清单 SHA 自校（网络/TUI 清单 44 项 + 严格链推理清单 4 项）
( cd "$STAGE" && su_run sha256sum -c AOS_TUI_NETWORK_MANIFEST.txt ) || die "新 rootfs 清单 SHA 校验失败（AOS_TUI_NETWORK_MANIFEST）"
( cd "$STAGE" && su_run sha256sum -c AOS_STRICT_INFERENCE_MANIFEST.txt ) || die "新 rootfs 清单 SHA 校验失败（AOS_STRICT_INFERENCE_MANIFEST）"
ok "新 rootfs 解包 + 双清单自校通过（含 aos-tui/aos-desktop/aos-net + 固件 + 本机严格链推理）"

echo "[3/6] 原子切换 rootfs + 模型单份落 /aos/models"
# 先把旧的挪走（保留 BACKUP），再把 staging 移到 ROOT
su_run mv "$ROOT" "$ROOT.pre-swap-old"
if su_run mv "$STAGE" "$ROOT"; then
  su_run rm -rf "$ROOT.pre-swap-old"
else
  # 回滚
  su_run mv "$ROOT.pre-swap-old" "$ROOT"
  die "切换失败，已回滚"
fi
[ -x "$ROOT/usr/bin/aos-tui" ] || die "切换后 aos-tui 缺失"
# 模型单份落盘（不进 rootfs tar；临时名校验通过后原子改名）
su_run mkdir -p "$ROOT/aos/models"
su_run cp -f "$MODEL_SRC" "$ROOT/aos/models/$MODEL_FILE.tmp"
[ "$(su_run sha256sum "$ROOT/aos/models/$MODEL_FILE.tmp" | cut -d' ' -f1)" = "$MODEL_SHA" ] \
  || { su_run rm -f "$ROOT/aos/models/$MODEL_FILE.tmp"; die "落盘模型 SHA 校验失败（已清理临时文件）"; }
su_run mv -f "$ROOT/aos/models/$MODEL_FILE.tmp" "$ROOT/aos/models/$MODEL_FILE"
[ "$(su_run sha256sum "$ROOT/aos/models/$MODEL_FILE" | cut -d' ' -f1)" = "$MODEL_SHA" ] || die "落盘模型 SHA 复核失败"
[ "$(su_run stat -c %s "$ROOT/aos/models/$MODEL_FILE")" = "$MODEL_BYTES" ] || die "落盘模型字节数不符"
ok "rootfs 已切换为 TUI+本机推理版；模型单份已落 $ROOT/aos/models/${MODEL_FILE}（SHA 校验通过）"

echo "[4/6] 确认系统 unit 未受影响（ESP 内核/initrd/BLS 不动）"
su_run sha256sum /boot/efi/EFI/aos-strict/bzImage.efi /boot/efi/EFI/aos-strict/initrd-v3.cpio 2>/dev/null || true
echo "--- BLS ---"
su_run cat /boot/efi/loader/entries/aos-strict.conf 2>/dev/null || true

echo "[5/6] 设 BootNext=0002（一次性，不改 BootOrder/Windows）"
su_run efibootmgr -n 0002 | tee /tmp/aos-tui-bootnext.txt
grep -q 'BootNext: 0002' /tmp/aos-tui-bootnext.txt || die "BootNext 未设"
ok "BootNext=0002"

echo "[6/6] 最终状态"
su_run efibootmgr | grep -E '^BootNext|^BootCurrent|^BootOrder|^Boot0002|^Boot0003|^Boot0004'
echo "--- rootfs ---"
su_run ls -ld "$ROOT" "$BACKUP"
echo "--- TUI + 桌面 + 推理件 ---"
su_run ls -la "$ROOT/usr/bin/aos-tui" "$ROOT/usr/bin/aos-desktop" "$ROOT/usr/bin/aos-net" "$ROOT/usr/bin/aos-strict-inference" \
  "$ROOT/usr/lib/systemd/system/aos-tui@.service" \
  "$ROOT/usr/lib/systemd/system/aos-desktop@.service" \
  "$ROOT/etc/systemd/system/multi-user.target.wants/aos-desktop@tty1.service" \
  "$ROOT/usr/lib/systemd/system/aos-inference.service" \
  "$ROOT/etc/aos/opencode-engine.json" \
  "$ROOT/etc/aos/inference/model-manifest.json" \
  "$ROOT/etc/aos/net.conf" \
  "$ROOT/etc/ssl/certs/ca-certificates.crt" \
  "$ROOT/aos/models/$MODEL_FILE"
echo "TUI_FLASH_DONE"
echo "回退：重启回旧栈后，sudo rm -rf $ROOT && sudo mv $BACKUP $ROOT && sudo efibootmgr -n 0004（或直接 BootNext 回落）"
