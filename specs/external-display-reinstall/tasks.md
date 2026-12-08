# 任务清单：外接屏无信号 → 重建镜像并重装真机部署

- [x] 定位根因：真机 cmdline 带 `nomodeset`，i915/xe 未加载，跑在 `simple-framebuffer`
- [x] 合成器修复：热插拔 `rescan_outputs`、`simple-framebuffer` 识别、第二屏镜像层、镜像层输入换算
- [x] 安装器修复：`installer/src/engine.rs::sanitize_options` 过滤 `nomodeset`
- [x] 同步源码到构建机 `<builder-user>@<builder-host>:~/aos`
- [x] 构建机修复 `build/opencode/`（`sync-to-builder.sh` 会删除该目录）
- [x] 构建全部 Shell 二进制：`build/build-shell.sh`（25 个二进制，EXIT=0）
- [x] 构建镜像 `127.0.0.1:5000/aos/os:0.1-20261128`（8 GiB，EXIT=0）
- [x] 推送镜像到构建机 registry（digest `sha256:b71d155d…`）
- [x] 真机配置 insecure registry `<builder-host>:5000`
- [x] 真机 `rpm-ostree rebase` 到新镜像（增量 377.7 MB，staging 完成）
- [x] 远程维护开关改为镜像默认开启：`sshd` enabled、firewalld public 区放行 ssh、`PasswordAuthentication yes`
- [x] 新增用户单元 `aos-remote.service`（wayvnc 127.0.0.1:5900，随 `aos-shell.target` 自启）
- [x] 重新打包镜像 `0.1-20261128b`（2026-11-28T10:12Z，digest `sha256:c6394f59…`）并推送 registry
- [ ] 真机重启进入新部署 —— **阻塞：重启后真机从网络上消失**（`<device-host>` 无 ping、无 ARP、IPv6 邻居表里也没有），
      与 `docs/known-issues.md` 记录的「去掉 nomodeset 后 i915 KMS 黑屏/卡住」一致，需要现场键盘恢复
- [ ] 现场恢复：断电重启 → GRUB 菜单选旧部署（`ostree:0` 上一条）或在内核行尾追加 `nomodeset` → 起来后确认 SSH 可用
- [ ] 恢复后改用「保留 nomodeset 的 live/首次启动探测」方案重试：先用 `video=`/`i915.enable_display=0` 之类最小改动验证外屏，再决定是否长期去掉 nomodeset
- [ ] 真机恢复后用 `0.1-20261128b` 重新 rebase（该版本默认开 SSH + VNC，恢复后可直接远程接管）
- [ ] 校验 `/proc/cmdline` 无 `nomodeset`、`lsmod` 有 i915/xe
- [ ] 校验 `/sys/class/drm` connector 枚举、外屏 `status=connected`
- [ ] 校验外屏显示（星图/顶栏），内建屏不黑屏；黑屏则 `rpm-ostree rollback`
- [x] 修复图形安装器窗口"缩在左上角"：`installer/gui/src/main.rs` 按屏幕分辨率注入 `SLINT_SCALE_FACTOR`，`ui/main.slint` 去掉固定 1024x768，改为按窗口自适应
- [x] 安装器生成 GRUB 菜单时追加 `AOS (safe graphics)`（nomodeset）兜底项，菜单超时 1s → 3s
- [x] 重编安装器 TUI/GUI（构建机 `/var/tmp/aos-inst-bin`，18:36）与 Windows 免 U 盘写入器 `aos-install.exe`
- [x] 构建机开 HTTP 分发：`http://<builder-host>:8000/`
- [ ] **阻塞**：重打 ISO 需要构建机 rootful podman（`build-root-image.sh` + `build-installer.sh`），构建机用户的 sudo 需要密码
- [ ] 待用户给 Windows 机器地址后，把 ISO / exe / 安装说明传过去
- [ ] 重新安装前清理旧 AOS 分区（nvme0n1p7 2G ext4 / p8 74G btrfs），给并存安装留出空闲区，Windows 分区不动
