#!/bin/bash
# dracut 模块 99aosdiag
#
# 目的：做一次「一次性诊断引导」。内核命令行带 aos.diag=1 时，在 initramfs 阶段
# （此时还没挂载真正的根）把触摸/SPI 证据写到 ESP（FAT32），然后重启回默认系统。
# 不带该参数时完全透明，不影响正常启动。
#
# Fedora 44 的 initramfs 是 systemd 驱动的，initqueue 钩子不保证执行，
# 所以这里用一个独立的 initrd 单元，排在 initrd-switch-root 之前。

check() {
	return 0
}

depends() {
	echo base
}

install() {
	inst_multiple sh mount umount mkdir cat grep sed sync blkid dmesg reboot sleep
	inst_multiple -o /usr/bin/aos-touchprobe
	inst_simple "$moddir/aos-diag.sh" /aos-diag.sh
	inst_simple "$moddir/aos-diag.service" /usr/lib/systemd/system/aos-diag.service
	mkdir -p "${initdir}/etc/systemd/system/initrd.target.wants"
	ln -sf /usr/lib/systemd/system/aos-diag.service \
		"${initdir}/etc/systemd/system/initrd.target.wants/aos-diag.service"
}
