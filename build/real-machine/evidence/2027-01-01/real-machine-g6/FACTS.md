# 包 G6 真机关键事实（2027-01-01）

- pkgG6 tar：100,720,640 B / 1296 成员 / sha `1f4aee973477083ca572cf16a07aa0968cf8d4f9a27df94d300967013a9a4757`
- 双清单：AOS_TUI_NETWORK_MANIFEST 45 项 / AOS_STRICT_INFERENCE_MANIFEST 4 项，真机自校 45/45+4/4 全 OK
- demo.echo bundle：4608 B tar，sha `4bf8fb38d88972dc…`；安装后产物 sha `bd8901ab113d04b0`（files=4 bytes=365）
- 生命周期关键行：CREG_INSTALL_OK / CAP_GRANT refcount=1 / CREG_DISABLE_OK released=1 / CREG_VERIFY ok=1 layers=3 / CREG_REMOVE_OK / 覆盖重装 OK
- discover：install 后 total=17 available=16；disable 后 total=17 available=15
- 账本：LEDGER_VERIFY_PASS entries=5；cap.registry.* 5 行（generation 3→5）
- 桌面快照：/run/aos/desktop-snap.ppm 12,288,017 B（2560×1600）；两帧 sha ffc431bf… ≠ 0b00b676…（自转）；PNG 926,432 B
- 内核 6.18.67；Wi-Fi wlp0s20f3 192.168.31.102/24；BootCurrent=0002（BootNext 路径）
- flash 空间腾挪：删当前 rootfs 冗余模型 229,184K（模型 sha 39683fe5… 与 pin 一致后删；[3/6] 重新落盘校验）
- flash 修复：`IN=${IN:-…}`（原硬赋值使环境变量失效）
- 旧栈身份修正：真机旧栈 = 192.168.31.113（SSH 主机键三键比对 known_hosts 一致）；旧栈 aos SSH 密码 = 口令前半段
