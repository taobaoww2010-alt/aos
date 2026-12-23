/*
 * AOS ESP32 最小身体 —— qemu-system-riscv32 -machine virt 板级 HAL
 *   UART0 16550 @ 0x10000000
 *   CLINT mtime @ 0x200bff8（10 MHz 时基）
 *   虚拟温度传感器：前两次采样 30/33℃，之后 36℃（模拟"阳台被晒热"）
 */
#include "body_board.h"

#include <stdint.h>

#define VIRT_UART0 0x10000000UL
#define VIRT_CLINT_MTIME 0x200bff8UL
#define VIRT_TIMEBASE_HZ 10000000ULL

static volatile uint8_t *const g_uart = (volatile uint8_t *)VIRT_UART0;
static volatile uint64_t *const g_mtime = (volatile uint64_t *)VIRT_CLINT_MTIME;
static int g_sensor_calls = 0;

void board_init(void)
{
    /* 16550 上电默认即可直接轮询 THR；无需额外初始化 */
}

void board_uart_write(const char *s, uint32_t len)
{
    uint32_t i;
    for (i = 0u; i < len; i++) {
        while ((g_uart[5] & 0x20u) == 0u) {
            /* 等 THR 空 */
        }
        g_uart[0] = (uint8_t)s[i];
    }
}

uint32_t board_millis(void)
{
    return (uint32_t)((*g_mtime) / (VIRT_TIMEBASE_HZ / 1000ULL));
}

void board_sleep_ms(uint32_t ms)
{
    uint64_t end = (*g_mtime) + (uint64_t)ms * (VIRT_TIMEBASE_HZ / 1000ULL);
    while ((*g_mtime) < end) {
        /* 忙等（裸机最小身体无调度器） */
    }
}

int board_sensor_temp_c(void)
{
    g_sensor_calls++;
    if (g_sensor_calls == 1) {
        return 30;
    }
    if (g_sensor_calls == 2) {
        return 33;
    }
    return 36;
}

int board_sensor_hum_pct(void)
{
    return 58;
}

void board_exit(int code)
{
    (void)code;
    for (;;) {
        __asm__ volatile("wfi");
    }
}
