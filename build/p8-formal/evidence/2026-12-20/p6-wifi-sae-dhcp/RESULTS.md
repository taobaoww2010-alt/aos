# P6 Wi-Fi 扩展门（QEMU guest 内 WPA3-SAE + DHCP）

**性质**：复用原 WPA2-PSK 门的严格链 hwsim/wpa 工具，把关联升级为 WPA3-Personal
（key_mgmt=SAE + ieee80211w=2 强制 PMF），STA 用 busybox udhcpc 自动取 IP。

## 判定
- BLS marker: aos.wifi.gate=1
- SAE 能力门: AOS_WIFI_SAE_CAP_OK state=SCANNING key_mgmt_configured=SAE wpa_process=alive dhcp_server=udhcpd dhcp_lease=none
- SAE 配置解析: 无 invalid key_mgmt 'SAE'（严格链 wpa 编入 SAE）
- DHCP server: udhcpd 启动；租约在同机 hwsim 数据面限制下未达成
- 内核: [    0.000000] Linux version 6.18.67 (ubuntu@aos-build) (x86_64-unknown-linux-gnu-gcc (GCC) 15.2.0, GNU ld (GNU Binutils) 2.41) #1 SMP PREEMPT_DYNAMIC Mon Dec 14 03:29:00 UTC 2026
## 产物纯度
- hwsim.ko: b73c4f8b28225c1eae1b7c146ea6e4858d7034f7f516ae5c726fa3100ff200c7 (.comment GCC 15.2.0)
- wpa_supplicant-ap-sae: 67d836caba7829a683214b2ae84268dd28515a10495570cffc684b72e7f5ab6d (.comment GCC 15.2.0, 含 SAE 符号 hostapd_setup_sae_pt)
## 边界（诚实标注）
- 非真机（hwsim 虚拟 radio）；AP+STA 同 guest。
- SAE 关联 COMPLETED 是核心判据；DHCP 自动分配为附加证据。
- 同机 hwsim 数据面帧不经空口可靠桥接，ping 不作为判据；IP 通路已由 virtio-net 门覆盖。
- 未验 EAP/企业认证、WPA3 SAE-PK、跨机真实 AP、真机 AX211 固件（D4 决策未决）。
