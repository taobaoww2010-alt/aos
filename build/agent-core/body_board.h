/*
 * AOS ESP32 最小身体 —— 板级 HAL（身体与具体板卡的唯一耦合面）
 *
 * 同一份 esp32_body.c + port_bare.c 编译到两种板：
 *   board_qemu_virt.c  qemu-system-riscv32 -machine virt（RV32IMC，QEMU 门禁）
 *   board_host.c       x86_64 宿主同源仿真板（真机集成/演示，遥测输出到 stdout）
 *
 * 不依赖 ESP-IDF / Wi-Fi 协议栈；真实 ESP32-C3 芯片的 UART/Clock/Sensor 外设
 * 驱动属 UNVERIFIED 边界（见 packageC 证据）。
 */
#ifndef AOS_BODY_BOARD_H
#define AOS_BODY_BOARD_H

#include <stdint.h>

#define AOS_BODY_ID_STR "esp32c3-01"
#define AOS_BODY_ID_LEN 10u

void board_init(void);
void board_uart_write(const char *s, uint32_t len);
uint32_t board_millis(void);
void board_sleep_ms(uint32_t ms);
int board_sensor_temp_c(void);
int board_sensor_hum_pct(void);
void board_exit(int code);

#endif /* AOS_BODY_BOARD_H */
