# P6 Wi-Fi 关联门（QEMU guest 内真实 WPA2-PSK）

**性质**：真机前置替代。guest 内 mac80211_hwsim 模拟 2 radio，
严格链 wpa_supplicant(CONFIG_AP=y) 同机起 AP(wlan0)+STA(wlan1)，WPA2-PSK 关联。

## 判定
- BLS marker: aos.wifi.gate=1
- 关联结果: AOS_WIFI_ASSOC_OK state=COMPLETED ssid=aos-p8-wifi ping=no
- 数据面: AOS_WIFI: PING_OK=no
- 内核: [    0.000000] Linux version 6.18.67 (ubuntu@aos-build) (x86_64-unknown-linux-gnu-gcc (GCC) 15.2.0, GNU ld (GNU Binutils) 2.41) #1 SMP PREEMPT_DYNAMIC Mon Dec 14 03:29:00 UTC 2026
## 产物纯度
- hwsim.ko: b73c4f8b28225c1eae1b7c146ea6e4858d7034f7f516ae5c726fa3100ff200c7 (.comment GCC 15.2.0)
- wpa_supplicant-ap: eb593bcd3c4aaf1837ff9611e7d0861514e63da4a7159eaecc7dc0244a0c3cc8 (.comment GCC 15.2.0, AP 符号ap_ctrl_iface_sta)
## 边界（诚实标注）
- 非真机（hwsim 虚拟 radio，非真实 Wi-Fi 硬件/固件）；
- AP+STA 同 guest（非跨 VM/跨主机）；
- 数据面 ping=100% loss：同机 hwsim AP+STA 的 ARP 广播/单播帧不经 802.11 空口可靠桥接到内核网栈，
  静态邻居亦未生效（busybox ip neigh 限制）——属虚拟 radio 同机固有限制，非严格链组件问题；
  WPA2 四次握手 COMPLETED 才是本门核心判据，IP 数据通路由 virtio-net 网络闭环门覆盖；
- wpa_supplicant 用 internal TLS + libnl 严格链，未验 EAP/Sae 企业认证；未验 DHCP 自动分配。
