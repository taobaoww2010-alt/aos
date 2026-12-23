# 凭据泄漏处置与轮换清单（2026-12-23）

> 触发原因：仓库此前为公开仓库，历史提交与文档中出现真机 root 口令、Wi-Fi PSK、Windows/VNC 口令、构建机内网地址等明文。
> 本文记录已完成的仓库侧处置，以及**必须由设备/网络管理员执行**的凭据轮换步骤。仓库脱敏不能替代轮换。

---

## 1. 已完成的仓库侧处置（全历史重写）

| 项目 | 处理方式 |
|---|---|
| 真机 Wi-Fi PSK（SSID 803） | 全历史替换为 `CHANGE-ME-WIFI-PSK`；`inject-tui-network.sh` 仍支持 `AOS_WIFI_PSK` 环境变量注入真实值 |
| 真机严格链 root 口令 | 文档/证据中出现"密码 `...`"的明文替换为「密码（见安全交接渠道）」 |
| 真机严格链 root 口令哈希（sha512crypt，旧口令可离线爆破） | `AOS_ROOT_PWHASH` 默认值替换为 `$6$REDACTED$REDACTED`；脚本改为必须经环境变量传入 |
| 真机 `aos` 用户 sudo 口令（写盘脚本硬编码） | `SUDO_PW` 的硬编码口令替换为 `${AOS_SUDO_PW:?set AOS_SUDO_PW}` |
| 旧栈内核 cmdline 中的 `aos.password=...` | 替换为 `aos.password=<REDACTED>` |
| QEMU 开发 rootfs 的 `aostest` 口令哈希、installer 测试口令 | 哈希与旧测试口令串替换为占位值 |
| Windows / AOS 默认开发账号表格 | 口令列替换为 `REDACTED`；`sshpass -p ...` 替换为 `sshpass -p REDACTED` |
| 真机 VNC 口令 | 替换为 `REDACTED-VNC-PW` |
| 内网拓扑地址 | 映射到 RFC 5737 文档地址段 `192.0.2.0/24`（`.102` 真机 / `.160` 宿主推理 / `.164` 构建机 / `.113` 旧栈） |
| 构建机用户名、本机绝对路径 | 构建机用户名 → `builder`；本机用户目录 → `/path/to` |
| QEMU 开发镜像 root 口令 | 形如 `AOS_ROOT_PASSWORD=empty-…` 的默认值 → `AOS_ROOT_PASSWORD=REDACTED` |
| 重写范围 | 3 条分支（`main`、`p8/strict-chain-bootstrap`、`workbuddy/p8-strict-chain-bootstrap-da10b7a7`）+ tag `v2.1.0`，共 123 个提交；提交说明同步重写 |
| 收尾 | 文档中的旧提交短哈希已按重写映射回写；受影响的 18 份证据 `SHA256SUMS` 已按脱敏后内容重算 |

注意事项：

- **所有提交哈希已改变**（包括 tag `v2.1.0`）。重写前克隆的本地副本仍含旧对象，请重新 clone 或 `git reset --hard origin/<branch>` 后再 `git gc --prune=now`。
- 历史提交内的证据清单是重写前快照对应的哈希，只有各分支最新提交内的清单保证自校；脱敏属有意改动，不影响证据结论本身。
- 2026-12-23 进行了两轮全历史重写（第二轮补清：root 口令哈希、写盘脚本 sudo 口令、旧栈 cmdline 口令、开发镜像测试口令哈希），提交哈希以第二次重写后为准。
- `aos/aos` 作为 AOS 默认开发账号在 compositor 规格/任务文档中仍按产品默认值出现（不属于本仓库的私密凭据），**真机上必须改掉**（见第 3 节）。
- GitHub 侧缓存/不可达对象可能短期仍可访问：已通知仓库管理员向 GitHub Support 申请清理缓存视图；如无法清理，以凭据轮换为准。

## 2. 必须执行的轮换（按优先级）

1. **Wi-Fi（SSID 803）换 PSK** — 在路由器管理页修改，并同步更新本机未入库环境文件（如 `~/.aos/env`）：`AOS_WIFI_PSK=<新口令>`；之后重新执行 `inject-tui-network.sh` 下发到真机严格链 rootfs。
2. **真机严格链 root 口令** — 生成新口令（≥12 位随机，保存到密码管理器），在真机严格链内修改 `/etc/shadow`（dropbear 用同一口令）；新口令仅经安全交接渠道传递，不写入仓库。
3. **真机 Windows 账号 `aos`** — 修改 Windows 登录口令；如 VNC 仍启用，同时更换 VNC 口令并优先改为仅监听 `127.0.0.1` + SSH 隧道。
4. **构建机** — 修改 `ubuntu` 登录口令与 sudo 口令，禁用口令登录改 SSH 公钥；检查 `authorized_keys` 是否有未知密钥。
5. **LUKS 解锁口令** — 如仍复用旧口令，尽快用 `cryptsetup luksChangeKey` 更换（需重新输入旧口令）。
6. **历史明文残留自查** — 其他可能扩散位置：聊天记录、工单、CI 日志、旧克隆。轮换后旧口令即便再次可见也已失效。

## 3. 长期防复发

- 真机/构建机口令、Wi-Fi PSK 一律通过环境变量或未入库文件传入（`AOS_WIFI_PSK`、`AOS_WIFI_SSID`、`AOS_DEVICE_HOST` 等），脚本默认值只留占位符。
- 证据落盘前用 `scripts/redact.sh`（或等价 `sed` 规则）过滤内网 IP、口令与用户名。
- 如仓库重新公开，先跑 `git log --all -G'(psk|password|passwd|密码)'` 与 secret scanner 再推送；`main` 不再承载活跃口令。
