# B 网络闭环实跑结果：QEMU virtio-net DHCP/DNS/连通性/断链恢复（2026-12-19）

## 结论

| 门 | 结果 | 证据 |
|---|---|---|
| 网络恢复门（3 轮冷启） | ✅ `NETWORK_RECOVERY_PASS: 3 round(s), direct-kernel`，RC=0 | `network-recovery-run.log` |
| DHCP 拿地址 | ✅ 每轮两次（初始+恢复）均得 `10.0.2.15`，router `10.0.2.2` | `serial-1/2/3-*.log` 的 `AOS_DHCP=eth0 ip=... router=...` |
| DNS | ✅ 每轮两次 `/etc/resolv.conf` 均有 `nameserver 10.0.2.3` | `serial-*.log` |
| 数据面连通（ping 网关） | ✅ 断链前/恢复后 `64 bytes from 10.0.2.2` rc=0 | `serial-*.log` 的 `AOS_PING_RC=0` |
| 断链失败注入 | ✅ QMP `set_link aosnet off` 后 ping rc=1（无回包） | `qmp-*.log` + `serial-*.log` 的 `AOS_PING_RC=1` |
| 恢复链路 | ✅ QMP `set_link aosnet on` 后重新 DHCP + ping 恢复 | `qmp-*.log` + `serial-*.log` |
| bundle 纯度 | ✅ `sha256sum -c SHA256SUMS` 全 OK（bzImage/config/initramfs/provenance） | `bundle-sha256-check.txt` |

**这是 QEMU 网络闭环门，不是真机/固件/Wi-Fi 门。** 脚本 `network-recovery-test.py` 此前只有代码、从未实跑（构建机无任何 `NETWORK_RECOVERY_PASS` 记录）；本轮首次把它从"代码就绪"推到"3/3 实跑通过 + 证据落库"。

## 执行参数

- 构建机：`aos-builder`，代码目录 `~/aos-p8`。QEMU emulator 6.2.0（Debian 1:6.2+dfsg-2ubuntu6.32）。
- bundle：`~/aos-minimal-bundle-bpf`（严格链 cross2 GCC 15.2 重编的 6.18.67 内核 + P5 静态 busybox），sha256 清单实跑全绿。
- 命令：
  ```sh
  python3 build/minimal-vm/network-recovery-test.py --boots 3 \
    --bundle ~/aos-minimal-bundle-bpf \
    --log-dir /glibc-lab/work/aos-network-recovery-evidence --timeout 180
  ```
- 每轮模式 `direct-kernel`（`-kernel bzImage -initrd initramfs.cpio`，`-nic user,id=aosnet,model=virtio-net-pci`）；QMP 通过 `set_link aosnet off/on` 做物理链路故障注入。

## 实测闭环（每轮 5 阶段）

| 阶段 | guest 实测 | 判定 |
|---|---|---|
| 初始 DHCP | `net eth0` → `AOS_DHCP=eth0 ip=10.0.2.15 router=10.0.2.2`；DNS `10.0.2.3` | 地址/路由/DNS 三要素齐 |
| 初始连通 | `ping -c1 -W2 10.0.2.2` → `64 bytes from 10.0.2.2`，`AOS_PING_RC=0` | 数据面通 |
| 断链注入 | QMP `set_link aosnet off` → 同 ping `AOS_PING_RC=1` | 链路故障被正确观测 |
| 恢复重连 | QMP `set_link aosnet on` → `net eth0` 再拿 `10.0.2.15`，DNS 仍在 | DHCP 可重入 |
| 恢复连通 | `ping -c1 -W2 10.0.2.2` → `64 bytes from 10.0.2.2`，`AOS_PING_RC=0` | 数据面自愈 |

3 轮结果一致：`initial_ip=10.0.2.15 initial_dns=10.0.2.3 offline_ping_rc=1 recovered_ip=10.0.2.15 recovered_dns=10.0.2.3`。

## 证据可信度（防假绿）

- 每轮 ping 都被拆成命令回显 + 独立 `AOS_PING_RC=<n>` 标记行，脚本用随机 nonce 分段打印标记（`AOS_DONE_` + nonce），命令回显无法冒充结果。
- QMP transcript 是完整 JSON 会话记录（greeting → `qmp_capabilities` → `set_link ... off` → `on`），断链/恢复由控制面独立证实，不依赖 guest 自述。
- 串口日志含 `=== AOS_MINIMAL_IDENTITY_BEGIN/END ===` 与 PID1=1，证明是真实 minimal VM 而非宿主回环。

## 边界（不得写成 PASS）

- `direct-kernel` 模式绕过 UEFI 固件，本门**不验证固件/systemd-boot/UEFI 冷启**（那些由 G3 冷启门覆盖）。
- 用的是 QEMU user-mode NAT 网络（`10.0.2.0/24`），**不是真机网卡**；真机 Wi-Fi（AX211/AX201）、`iwlwifi` 固件 blob、`wpa_supplicant` WPA 关联、systemd-networkd 全部未验。
- `build/network/build-network-userland.sh`（wpa_supplicant/libnl 严格链自编）**从未实编**，构建机无产物、distfiles 无 pin。本门不含用户态 Wi-Fi 栈。
- ping 通网关 ≠ 外网可达 / DNS 解析成功；本门只验到网关数据面 + DNS 配置文件存在，未做 `wget` 外网或域名解析实测。
- agent 主体如何融合网络（用户明确"晚点再说"）本轮完全未涉及。
- `CI 绿 ≠ QEMU 绿 ≠ 真机绿`；本轮通过的是 QEMU virtio-net 网络闭环门。

## 证据文件

- `network-recovery-run.log`：3 轮完整运行输出（`NETWORK_RECOVERY_PASS` 与各轮 PASS 行）。
- `serial-1/2/3-*.log`：三轮完整串口记录（DHCP/DNS/ping/identity/QMP 断链期命令）。
- `qmp-1/2/3-*.log`：三轮 QMP JSON 会话（set_link off/on 控制面证据）。
- `bundle-sha256-check.txt`：bundle 四件套 sha256 实跑结果。
- `SHA256SUMS`：以上文件校验和。
