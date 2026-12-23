/*
 * AOS ESP32 最小身体 —— x86_64 宿主同源仿真板（真机集成/演示用）
 *
 * 与 board_qemu_virt.c 是同一 HAL 的另一块"板"：固件逻辑、ABI 1 端口、核心
 * （aos_core.c）完全相同，只是 UART→stdout、时钟→CLOCK_MONOTONIC、
 * 温湿度→从 AOS_BODY_SENSOR_DIR（默认 /run/aos/body-input）读虚拟传感器值
 * （temp_c / hum_pct，缺省 31℃ / 58%）。
 *
 * 这不是物理 ESP32 硬件；它让同一份身体固件在真机 x86_64 上跑通
 * "身体上报 → 遥测桥 → aos-goald → 通知"整链。真实 ESP32-C3 硅片为 UNVERIFIED。
 */
#include "body_board.h"

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>

void board_init(void)
{
    setvbuf(stdout, NULL, _IOLBF, 0);
}

void board_uart_write(const char *s, uint32_t len)
{
    (void)fwrite(s, 1u, (size_t)len, stdout);
    (void)fflush(stdout);
}

uint32_t board_millis(void)
{
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts) != 0) {
        return 0u;
    }
    return (uint32_t)((uint64_t)ts.tv_sec * 1000ull +
                      (uint64_t)ts.tv_nsec / 1000000ull);
}

void board_sleep_ms(uint32_t ms)
{
    struct timespec req;
    req.tv_sec = (time_t)(ms / 1000u);
    req.tv_nsec = (long)((ms % 1000u) * 1000000u);
    (void)nanosleep(&req, NULL);
}

static int read_sensor_int(const char *name, int fallback, int lo, int hi)
{
    const char *dir = getenv("AOS_BODY_SENSOR_DIR");
    char path[256];
    FILE *f = NULL;
    int value = 0;
    if (dir == NULL || dir[0] == '\0') {
        dir = "/run/aos/body-input";
    }
    (void)snprintf(path, sizeof(path), "%s/%s", dir, name);
    f = fopen(path, "r");
    if (f == NULL) {
        return fallback;
    }
    if (fscanf(f, "%d", &value) != 1) {
        fclose(f);
        return fallback;
    }
    fclose(f);
    if (value < lo || value > hi) {
        return fallback;
    }
    return value;
}

int board_sensor_temp_c(void)
{
    return read_sensor_int("temp_c", 31, -40, 125);
}

int board_sensor_hum_pct(void)
{
    return read_sensor_int("hum_pct", 58, 0, 100);
}

void board_exit(int code)
{
    (void)fflush(stdout);
    exit(code);
}
