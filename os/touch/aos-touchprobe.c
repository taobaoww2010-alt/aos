// aos-touchprobe：在 Linux 侧直接读取 Goodix 触摸面板寄存器。
//
// 目的：这台机器（HUAWEI DRR-WXX）的触摸是 ACPI\GXTS7986（Goodix GT7986U，
// Berlin B，HID-over-SPI）。内核里能匹配它的驱动都缺参数或没编译，所以先不猜，
// 把面板的真实寄存器内容读出来，用数据确定协议（Berlin 原生 还是 HID）与参数
// （读前缀 dummy 是 3 还是 4、各信息块的真实地址）。
//
// 做法：把 spidev 通过 driver_override 绑到该 ACPI SPI 设备上，只做只读传输：
//   读：0xF1 + addr(BE32) + dummy(0xFF...)  + N 字节返回
// 覆盖两种 dummy（3=Berlin D/HID 的用法，4=Berlin A），并扫描候选信息区。
//
// 本工具只读，不写寄存器，不会改变面板状态。

#define _GNU_SOURCE
#include <ctype.h>
#include <errno.h>
#include <fcntl.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <dirent.h>
#include <unistd.h>
#include <sys/ioctl.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <linux/spi/spidev.h>

#define SPI_READ_FLAG 0xF1
#define PROBE_SPEED_HZ 1000000

static void note(const char *fmt, ...) __attribute__((format(printf, 1, 2)));
static void note(const char *fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	vfprintf(stdout, fmt, ap);
	va_end(ap);
	fputc('\n', stdout);
}

static int read_text(const char *path, char *buf, size_t len)
{
	int fd = open(path, O_RDONLY);
	ssize_t n;

	if (fd < 0)
		return -1;
	n = read(fd, buf, len - 1);
	close(fd);
	if (n < 0)
		return -1;
	buf[n] = 0;
	while (n > 0 && (buf[n - 1] == '\n' || buf[n - 1] == '\r'))
		buf[--n] = 0;
	return 0;
}

static int write_text(const char *path, const char *text)
{
	int fd = open(path, O_WRONLY);
	ssize_t n;

	if (fd < 0)
		return -1;
	n = write(fd, text, strlen(text));
	close(fd);
	return n == (ssize_t)strlen(text) ? 0 : -1;
}

static int run(const char *const argv[])
{
	pid_t pid = fork();
	int status = 0;

	if (pid == 0) {
		execvp(argv[0], (char *const *)argv);
		_exit(127);
	}
	if (pid < 0)
		return -1;
	waitpid(pid, &status, 0);
	return status;
}

static int contains_ci(const char *hay, const char *needle)
{
	size_t nl = strlen(needle);
	for (; *hay; hay++) {
		size_t i;
		for (i = 0; i < nl; i++) {
			if (!hay[i] ||
			    tolower((unsigned char)hay[i]) != tolower((unsigned char)needle[i]))
				break;
		}
		if (i == nl)
			return 1;
	}
	return 0;
}

// 列出所有 SPI 设备与其 modalias / 当前驱动
static void dump_spi_devices(void)
{
	DIR *d = opendir("/sys/bus/spi/devices");
	struct dirent *de;

	note("---- /sys/bus/spi/devices ----");
	if (!d) {
		note("打不开 /sys/bus/spi/devices: %s", strerror(errno));
		return;
	}
	while ((de = readdir(d))) {
		char path[512], id[128] = "", drv[600] = "";
		char link[600];
		ssize_t n;

		if (de->d_name[0] == '.')
			continue;
		snprintf(path, sizeof(path), "/sys/bus/spi/devices/%s/modalias", de->d_name);
		read_text(path, id, sizeof(id));
		snprintf(path, sizeof(path), "/sys/bus/spi/devices/%s/driver", de->d_name);
		n = readlink(path, link, sizeof(link) - 1);
		if (n > 0) {
			link[n] = 0;
			snprintf(drv, sizeof(drv), "%s", strrchr(link, '/') ? strrchr(link, '/') + 1 : link);
		}
		snprintf(path, sizeof(path), "/sys/bus/spi/devices/%s/irq", de->d_name);
		char irq[32] = "?";
		read_text(path, irq, sizeof(irq));
		note("  %-24s modalias=%-22s irq=%-4s driver=%s",
		     de->d_name, id[0] ? id : "-", irq, drv[0] ? drv : "(none)");
	}
	closedir(d);
}

// 找到 GXTS7986 的 SPI 设备名（spi-GXTS7986:00），找不到返回 0
static int find_gxts(char *out, size_t len)
{
	DIR *d = opendir("/sys/bus/spi/devices");
	struct dirent *de;

	if (!d)
		return -1;
	while ((de = readdir(d))) {
		char path[512], id[128] = "";

		if (de->d_name[0] == '.')
			continue;
		snprintf(path, sizeof(path), "/sys/bus/spi/devices/%s/modalias", de->d_name);
		if (read_text(path, id, sizeof(id)) < 0)
			continue;
		if (contains_ci(id, "GXTS7986") || contains_ci(de->d_name, "GXTS7986")) {
			snprintf(out, len, "%s", de->d_name);
			closedir(d);
			return 0;
		}
	}
	closedir(d);
	return -1;
}

// 把 spidev 强制绑到该设备，返回 /dev/spidevX.Y 路径（失败返回 -1）
static int bind_spidev(const char *dev, char *node, size_t len)
{
	char path[512], link[600];
	const char *modprobe[] = { "modprobe", "spidev", NULL };
	ssize_t n;

	run(modprobe);

	// 已有驱动先解绑
	snprintf(path, sizeof(path), "/sys/bus/spi/devices/%s/driver", dev);
	n = readlink(path, link, sizeof(link) - 1);
	if (n > 0) {
		char drvpath[700];
		link[n] = 0;
		snprintf(drvpath, sizeof(drvpath), "%s/unbind", link);
		if (write_text(drvpath, dev) == 0)
			note("已从 %s 解绑", strrchr(link, '/') ? strrchr(link, '/') + 1 : link);
	}

	snprintf(path, sizeof(path), "/sys/bus/spi/devices/%s/driver_override", dev);
	if (write_text(path, "spidev") < 0) {
		note("写 driver_override 失败: %s", strerror(errno));
		return -1;
	}
	if (write_text("/sys/bus/spi/drivers/spidev/bind", dev) < 0 && errno != EBUSY) {
		note("bind spidev 失败: %s", strerror(errno));
		return -1;
	}

	// 通过 /sys/class/spidev/*/device 反查节点名
	DIR *d = opendir("/sys/class/spidev");
	struct dirent *de;
	int found = -1;

	if (!d)
		return -1;
	while ((de = readdir(d))) {
		char devlink[700], target[600];
		ssize_t m;

		if (de->d_name[0] == '.')
			continue;
		snprintf(devlink, sizeof(devlink), "/sys/class/spidev/%s/device", de->d_name);
		m = readlink(devlink, target, sizeof(target) - 1);
		if (m <= 0)
			continue;
		target[m] = 0;
		if (strstr(target, dev)) {
			snprintf(node, len, "/dev/%s", de->d_name);
			found = 0;
			break;
		}
	}
	closedir(d);
	return found;
}

static int spi_read(int fd, uint32_t addr, int dummy, uint8_t *out, size_t len)
{
	size_t pre = 5 + (size_t)dummy;
	size_t total = pre + len;
	uint8_t *tx = calloc(1, total);
	uint8_t *rx = calloc(1, total);
	struct spi_ioc_transfer tr;
	int ret;

	if (!tx || !rx) {
		free(tx);
		free(rx);
		return -1;
	}
	tx[0] = SPI_READ_FLAG;
	tx[1] = (addr >> 24) & 0xFF;
	tx[2] = (addr >> 16) & 0xFF;
	tx[3] = (addr >> 8) & 0xFF;
	tx[4] = addr & 0xFF;
	memset(tx + 5, 0xFF, dummy);

	memset(&tr, 0, sizeof(tr));
	tr.tx_buf = (unsigned long)tx;
	tr.rx_buf = (unsigned long)rx;
	tr.len = total;
	tr.speed_hz = PROBE_SPEED_HZ;
	tr.bits_per_word = 8;

	ret = ioctl(fd, SPI_IOC_MESSAGE(1), &tr);
	if (ret >= 0)
		memcpy(out, rx + pre, len);
	free(tx);
	free(rx);
	return ret >= 0 ? 0 : -1;
}

static void dump_region(int fd, int dummy, uint32_t base, size_t len, const char *label)
{
	uint8_t *buf = malloc(len);
	size_t off;

	note("---- %s  base=0x%05X len=%zu  dummy=%d ----", label, base, len, dummy);
	if (!buf)
		return;
	if (spi_read(fd, base, dummy, buf, len) < 0) {
		note("  读取失败: %s", strerror(errno));
		free(buf);
		return;
	}
	for (off = 0; off < len; off += 16) {
		size_t i, n = len - off < 16 ? len - off : 16;
		char ascii[17];

		printf("  %05X  ", base + (unsigned)off);
		for (i = 0; i < 16; i++)
			printf("%s%02X", i < n ? " " : "   ", i < n ? buf[off + i] : 0);
		printf("  |");
		for (i = 0; i < n; i++) {
			uint8_t c = buf[off + i];
			ascii[i] = (c >= 0x20 && c < 0x7F) ? (char)c : '.';
		}
		ascii[n] = 0;
		printf("%s|\n", ascii);
	}
	free(buf);
}

int main(int argc, char **argv)
{
	char dev[300];
	char node[300];
	int fd, dummy;

	(void)argc;
	(void)argv;
	note("aos-touchprobe: 开始");
	dump_spi_devices();

	if (find_gxts(dev, sizeof(dev)) < 0) {
		note("结果：未找到 ACPI 为 GXTS7986 的 SPI 设备。若上面列表为空，"
		     "说明 LPSS SPI 主机或 ACPI 子设备没有枚举出来（驱动栈更靠前就断了）。");
		return 2;
	}
	note("找到触摸 SPI 设备: %s", dev);

	if (bind_spidev(dev, node, sizeof(node)) < 0) {
		note("结果：无法把 spidev 绑到 %s，见上面的错误", dev);
		return 3;
	}
	note("spidev 节点: %s", node);

	fd = open(node, O_RDWR);
	if (fd < 0) {
		note("打开 %s 失败: %s", node, strerror(errno));
		return 4;
	}

	{
		uint8_t mode = SPI_MODE_0, bits = 8;
		uint32_t speed = PROBE_SPEED_HZ;

		ioctl(fd, SPI_IOC_WR_MODE, &mode);
		ioctl(fd, SPI_IOC_WR_BITS_PER_WORD, &bits);
		ioctl(fd, SPI_IOC_WR_MAX_SPEED_HZ, &speed);
	}

	// 四种 dummy 都扫一遍：3 = Berlin D / hid-goodix-spi，4 = Berlin A，
	// 1/2 兜底覆盖尚未确认的 Berlin B 用法（读错时全 FF 或全 00，可据此排除）
	for (dummy = 1; dummy <= 4; dummy++) {
		dump_region(fd, dummy, 0x10000, 0x100, "版本/IC 信息区");
		dump_region(fd, dummy, 0x105A0, 0x60, "HID 描述符区");
		dump_region(fd, dummy, 0x10300, 0x80, "命令区");
		dump_region(fd, dummy, 0x22C80, 0xC0, "事件区");
	}

	close(fd);
	note("aos-touchprobe: 完成");
	return 0;
}
