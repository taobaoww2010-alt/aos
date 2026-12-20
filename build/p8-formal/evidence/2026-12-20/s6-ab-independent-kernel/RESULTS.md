# S6 阶段四·两 slot 独立内核版本门（2026-12-20）

**性质**：补齐 s6-ab-probe 边界「两 slot 共用同一内核」。每 slot 的 BLS linux= 指向各自内核。
- slot A(good): /home/ubuntu/aos-minimal-bundle/bzImage SHA ac155380f7894b312c7085275bdcd4ee0b35f2c96252e47326eb0b80865d5ec7，构建戳 Mon Dec 14 03:29:00
- slot B(升级): /home/ubuntu/aos-minimal-bundle-bpf/bzImage SHA d3ccda36c7adc8cdfc2001c5f19f6357c4fbeb2483b0348184c55bdcae8f2c93，构建戳 Thu Dec 17 11:33:48
两内核同为 Linux 6.18.67 + cross2 GCC 15.2.0，但 BuildID/编译戳不同=真·不同构建。

## 判定
### 场景1：升级写 inactive slot B → 启动 BPF 内核
- 启动 slot B: [    0.000000] Command line: initrd=\initrd-ab.cpio console=ttyS0 root=/dev/vda2 rw panic=-1 aos.slot=b
- root=/dev/vda2: [    0.000000] Command line: initrd=\initrd-ab.cpio console=ttyS0 root=/dev/vda2 rw panic=-1 aos.slot=b
- BPF 内核构建戳 Thu Dec 17 11:33:48 命中: [    0.000000] Linux version 6.18.67 (ubuntu@aos-build) (x86_64-unknown-linux-gnu-gcc (GCC) 15.2.0, GNU ld (GNU Binutils
- 全链到 L3_GUEST_VERIFY_OK
### 场景2：真实 rootfs 损坏 → 回落 good slot A + base 内核
- slot B(vda2) ext4 magic: 53ef → 0000（dd 写坏，真损坏）
- 计数递减后回落到 good slot A(vda1) + base 内核 Mon Dec 14 03:29:00
- 回落轮次: round=1 slot=aos.slot=b candidate=aos-b+2-1.conf;round=2 slot=aos.slot=b candidate=aos-b+1-2.conf;round=3 slot=aos.slot=b candidate=aos-b+0-3.conf;round=4 slot=aos.slot=a candidate=aos-b+0-3.conf;
## 边界
- 两内核同为 6.18.67（版本号相同），差异在构建戳/BuildID，非语义版本升级
- 非真机；QEMU TCG cpuhp override；损坏为 ext4 superblock 写坏非物理坏道
