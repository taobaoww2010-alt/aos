# 严格链 SSH 根因修复：补 /etc/dropbear 目录（第七次写盘）

## 现象
真机严格链（192.0.2.102）dropbear 22 端口在线、banner `SSH-2.0-dropbear_2026.95` 正常返回，
但任何 SSH 客户端一进密钥协商就被 `Connection closed` / `kex_exchange_identification: read: Connection reset by peer`。

## 根因（坐实，非猜测）
`dropbear.service` 用 `ExecStart=/usr/sbin/dropbear -F -R -p 22`，`-R` 在**首次连接**时延迟生成
主机密钥到 `/etc/dropbear/dropbear_ed25519_host_key`。但注入脚本从未创建 `/etc/dropbear` 目录：
- `signkey_generate()` 无法写目标路径 → `svr_ensure_hostkey()` 失败
- 子进程在 `KEXDH_REPLY` 阶段 `dropbear_exit("Couldn't read or generate hostkey ...")`
- 服务端已发出 banner、KEXINIT 协商成功，客户端随后收到连接关闭 → 表现为"握手后断开"
- 因 `--disable-syslog` 编译，`dropbear_exit` 的报错只写 stderr、被 systemd 收进 journal，
  **串口/TUI 看不到**，此前误判为 KEX 算法/PQ 兼容问题（走了弯路：编译禁 PQ 版，实为无关）。

## 验证方法升级（关键纪律修正）
旧 QEMU 验证只断言 `netstat -ltn | grep ":22 "`（仅"监听 22"），放过了 `-E` 秒退和本次握手即断。
新增 `build/real-machine/verify-dropbear-e2e-qemu.sh`：
QEMU 严格链 rootfs + user-net hostfwd，从宿主机用 OpenSSH 客户端做**真实 KEX + 密码认证 + 执行命令**
（`echo DROPBEAR_E2E_LOGIN_OK; id -u; hostname`，密码（见安全交接渠道），与真机一致），杜绝"监听即算通过"。

## 证据链（最小修复：只补目录，不动 dropbear 二进制/编译配方）
- `QEMU-E2E-ORIG-BIN.raw`：真机当前原版二进制 `3bef75d1…`（带 PQ）补 `/etc/dropbear` 后，端到端密码登录成功
  → 证明 PQ 非根因，无需重编 dropbear。
- `QEMU-E2E-LOGIN.raw`：用最终产物自身二进制端到端密码登录成功
  （`PYDRIVER: listen=True ssh_login=True` / `PYDRIVER_OK`）。
- `QEMU-VERIFY.raw`：主 QEMU 全链验证全绿（含新增 `/etc/dropbear` 目录门禁）。
- `REALMACHINE-READBACK.raw` + `TAR.SHA256`：第七次写盘后真机独立读回
  - `/etc/dropbear` `drwx------ root root` 就位
  - dropbear `3bef75d1…`、清单 20/20 失败 0、BootNext=0002、BootCurrent=0004、ESP 未动（bzImage `22a7f35e…`、initrd `5223bef1…`）。

## 变更
- `build/real-machine/inject-tui-network.sh`：装 dropbear 后加 `install -d -m700 "$ROOTFS/etc/dropbear"`
- `build/real-machine/verify-tui-network-qemu.sh`：加 `/etc/dropbear` 目录断言
- `build/real-machine/flash-tui-rootfs-to-realmachine.sh`：加 `/etc/dropbear` 门卫 + 新 `TAR_SHA=575a0905…`
- `build/real-machine/verify-dropbear-e2e-qemu.sh`（新增）：端到端 SSH 登录门禁
- 新 rootfs tar `575a090559598e8a50f6754e854c4eb6bcfcb700da7904c5a82475ab7098bb02`

## 待现场确认（只需正常重启一次进严格链）
- 严格链 Wi-Fi 关联 803 + DHCP + DNS（net-probe.log `NET_PROBE_OK`）
- `ssh root@<严格链IP>`（密码（见安全交接渠道））真正登录成功
