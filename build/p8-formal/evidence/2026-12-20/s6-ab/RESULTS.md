# S6 阶段四：真 GPT 双 slot A/B 门（2026-12-20）

**性质**：S6 完整双 slot 门。GPT 磁盘 p1=slot A(vda1,v1) / p2=slot B(vda2,v2升级写入)，
ESP 上放增强 initramfs（/init 加 vda2 case，不动 bundle 基线），BLS 条目指向各自 rootfs。

## 判定
### 场景1：升级写 inactive slot
- GPT 双分区: vda1=slot A(v1), vda2=slot B(v2 升级写入)
- 启动 inactive slot B: [    0.000000] Command line: initrd=\initrd-ab.cpio console=ttyS0 root=/dev/vda2 rw panic=-1 aos.slot=b
- root=/dev/vda2: [    0.000000] Command line: initrd=\initrd-ab.cpio console=ttyS0 root=/dev/vda2 rw panic=-1 aos.slot=b
- 全链到 L3_GUEST_VERIFY_OK
### 场景2：升级写坏 → 失败回落
- 坏 slot B 候选 aos-b+3.conf（坏 initrd）启动失败、计数递减后回落到 good slot A(vda1)
- 回落轮次: round=1 slot=NONE candidate=aos-b+1-2.conf;round=2 slot=aos.slot=a candidate=aos-b+0-3.conf;
## 边界
- 增强 initramfs 仅加 vda2 case（bundle 原 initramfs.cpio 未改）
- 非真机；QEMU TCG cpuhp override；bless 成功去后缀见阶段三证据
- 场景2 失败注入为坏 initrd 路径；非真实 rootfs 写入损坏
