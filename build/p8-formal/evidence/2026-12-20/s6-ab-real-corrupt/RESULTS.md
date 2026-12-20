# S6 阶段四·真实 rootfs 损坏门（2026-12-20）

**性质**：把 s6-ab-probe 的失败注入从「坏 initrd 路径」升级为「真实 rootfs 写入损坏」。
GPT 磁盘 p1=slot A(vda1,v1) / p2=slot B(vda2,v2升级写入)。BLS 条目在两场景均完全正常。

## 判定
### 场景1：升级写 inactive slot（正常盘）
- GPT 双分区: vda1=slot A(v1), vda2=slot B(v2 升级写入)
- 启动 inactive slot B: [    0.000000] Command line: initrd=\initrd-ab.cpio console=ttyS0 root=/dev/vda2 rw panic=-1 aos.slot=b
- root=/dev/vda2: [    0.000000] Command line: initrd=\initrd-ab.cpio console=ttyS0 root=/dev/vda2 rw panic=-1 aos.slot=b
- 全链到 L3_GUEST_VERIFY_OK
### 场景2：真实 rootfs 损坏 → 失败回落
- slot B(vda2) ext4 superblock magic: 53ef → 0000（dd 写坏，真损坏）
- BLS 条目正常（initrd=/initrd-ab.cpio + root=/dev/vda2），失败来自文件系统损坏
- 计数递减后回落到 good slot A(vda1)
- 回落轮次: round=1 slot=aos.slot=b candidate=aos-b+2-1.conf;round=2 slot=aos.slot=b candidate=aos-b+1-2.conf;round=3 slot=aos.slot=b candidate=aos-b+0-3.conf;round=4 slot=aos.slot=a candidate=aos-b+0-3.conf;
## 边界
- 增强 initramfs 仅加 vda2 case（bundle 原 initramfs.cpio 未改）
- 非真机；QEMU TCG cpuhp override；bless 成功去后缀见阶段三证据
- 损坏为 ext4 superblock 写坏（模拟升级写入中断），非物理磁盘坏道；两 slot 共用同一内核
