#!/bin/sh
# 在 initramfs 里执行：把触摸/SPI 证据写到 ESP，然后恢复默认启动项并重启。
# 失败时安静退出，让正常启动流程继续（安全性由这一点保证）。

grep -q 'aos\.diag=1' /proc/cmdline || exit 0

log() { echo "aos-diag: $*"; }

report() {
	echo "== AOS 触摸诊断（一次性引导）=="
	date -Is 2>/dev/null
	uname -a
	echo
	echo "== 内核命令行 =="
	cat /proc/cmdline
	echo
	echo "== 触摸/SPI 相关内核日志 =="
	dmesg | grep -iE 'goodix|gxts|spi|lpss|pinctrl|hid|INTC1055|51fb' | tail -250
	echo
	echo "== 内核日志末尾 =="
	dmesg | tail -150
	echo
	echo "== /sys/bus/spi/devices =="
	for d in /sys/bus/spi/devices/*; do
		[ -e "$d" ] || continue
		echo "-- $(basename "$d") modalias=$(cat "$d/modalias" 2>/dev/null) irq=$(cat "$d/irq" 2>/dev/null)"
	done
	echo
	echo "== ACPI 设备 =="
	ls /sys/bus/acpi/devices 2>/dev/null | grep -iE 'GXTS|HWSP|GOODIX|INTC|SPI' || echo "(无匹配)"
	echo
	echo "== 中断 =="
	cat /proc/interrupts
	echo
	echo "== 面板寄存器探针 =="
	/usr/bin/aos-touchprobe 2>&1 || echo "(探针不可用)"
}

mkdir -p /esp
wrote=

for dev in $(blkid -t TYPE=vfat -o device 2>/dev/null); do
	mount -o rw "$dev" /esp 2>/dev/null || continue
	if [ -d /esp/loader/entries ] || [ -d /esp/EFI ]; then
		log "命中 ESP: $dev"
		report > /esp/aos-diag.txt 2>&1
		sync
		# 恢复原 loader.conf，让下次启动回到默认系统
		if [ -f /esp/loader/loader.conf.aosbak ]; then
			cp -f /esp/loader/loader.conf.aosbak /esp/loader/loader.conf
			sync
		fi
		umount /esp 2>/dev/null
		wrote=$dev
		break
	fi
	umount /esp 2>/dev/null
done

if [ -n "$wrote" ]; then
	log "已写入 $wrote:/aos-diag.txt，重启"
	sleep 1
	reboot -f
fi

log "未找到 ESP，继续正常启动"
exit 0
