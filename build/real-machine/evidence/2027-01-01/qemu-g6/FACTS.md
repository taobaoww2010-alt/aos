# 包 G6 T04 QEMU 门禁证据摘要（2027-01-01）

- tar: aos-rootfs-tui-infer-pkgG6.tar，100,720,640 B，1296 成员，sha256 1f4aee973477083ca572cf16a07aa0968cf8d4f9a27df94d300967013a9a4757
- 门禁：verify-strict-inference-qemu.sh 最终轮 `STRICT_INF_QEMU_RESULT: OK`（VERIFY_RC=0，第三轮）
- 断言全过（详见 RESULTS-excerpt.txt）：install/list/discover(17/15)/grant/disable(released=1+leases=0)/available=0/enable/remove/覆盖重装/账本 PASS(entries=91)/cap.registry.* 5 行
- 本包二进制：aos-creg 41,136 B `75756357c712280a…`、aos-caps 44,264 B `e29a3f3e66d9d111…`、aos-core 35,216→052ed92e1fcfd9e8…（cap.registry.* 白名单版）
- 三轮迭代：R1 FAIL 旧包 H1 core pin（更新 H15 段 pin）；R2 FAIL 断言口径（available 基线 15/14、manifest 路径 state_dir+/caps）；R3 PASS
- 真机侧：tar 已传至真机（严格链 /root，sha 复核一致），reboot 回旧栈后真机未再上线（SSH/ICMP 全无，扫段无新 22 端口）——T05 真机写盘待真机恢复
