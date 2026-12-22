# 严格链 SSH（dropbear）修复 + 第六次写盘证据（2026-12-22）

## 问题
第五次写盘（Wi-Fi 探针修复版）后，QEMU 验证 `SSH_LISTEN_FAIL`，且 TUI banner/prompt 未出现。

## 根因
1. **dropbear unit 传了 `-E`**：严格链 dropbear 2026.95 编译时用了 `--disable-syslog`，源码里 `-E`（log to stderr）被 `#ifndef DISABLE_SYSLOG` 编译掉。启动即 `Invalid option -E` 退出。
2. systemd `Type=simple` 只要进程 fork 出来就报 `Started`，误导（日志显示 Started 但实际未监听）。
3. 因 dropbear 秒退，后续 TUI 依赖链受拖累 + QEMU 轮询在 100s 超时前没等到 `aos>`，Python 驱动 SIGTERM 提前收尾，串口截断在 `Finished AOS P6 resolv.conf`。

## 修复
- `inject-tui-network.sh`：`ExecStart=/usr/sbin/dropbear -F -R -p 22`（去 `-E`），加注释说明编译条件。
- `verify-tui-network-qemu.sh`：断言改为 `-F -R`，并加负断言 `! grep "dropbear -F -E"`。
- `flash-tui-rootfs-to-realmachine.sh`：TAR_SHA 更新 `c9cc18d0…`，加 dropbear 门卫（二进制/unit/enable/root 哈希/无 -E）。

## 构建机验证
- 重注入：`INJECT_OK`，清单 20 项。
- QEMU 冷启：`PYDRIVER: kernel=True banner=True prompt=True`，`SSH_LISTEN_OK`，全链断言通过（详见 `QEMU-VERIFY.raw`）。
- 新 tar SHA：`c9cc18d0798cac195fc3602cbd2053084d65c0f85947615ea3d98810fdb4888f`

## 真机写盘（第六次）
- 写盘日志：`FLASH.raw`（`TUI_FLASH_DONE`，BootNext=0002）。
- 独立读回：`REALMACHINE-READBACK.raw`
  - `BootNext: 0002`、`BootCurrent: 0004`、`BootOrder: 0004,0001,0003,2001,2002,2003,0000` 未动
  - ESP 内核 `22a7f35e…` / initrd `5223bef1…` / sd-boot `75a4ddfa…` 未动
  - dropbear SHA `3bef75d1…`、unit `ExecStart=/usr/sbin/dropbear -F -R -p 22`（无 -E）、已 enable、root sha512crypt 哈希已设
  - 备份 `/boot/aos-strict-rootfs.pre-tui-wifi`；保留 `.pre-tui`、`-pre-diag`
  - 清单 20/20 `成功`

## 待现场确认
- 重启真机进严格链（BootNext=0002 一次性），确认：
  1. TUI 屏幕正常（banner + `aos>`，无内核日志行）
  2. 旧栈 `aos@192.0.2.113` 可达后，尝试 `ssh root@192.0.2.113`（严格链 dropbear :22，密码（见安全交接渠道））验证 SSH 登录
  3. 读 `/boot/aos-strict-rootfs/var/log/aos/net-probe.log` 确认 `NET_PROBE_OK`
