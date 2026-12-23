/*
 * AOS ESP32 最小身体 —— 同一主体（aos_core.c ABI 1）在 RV32IMC 小内存身体上的运行
 *
 * 流程：
 *   1. board_init()，打印启动横幅（board/isa/abi）
 *   2. aos_core_init(arena, port, "/aos")：不改核心，换 port_bare.c
 *   3. 向核心注入一条 WillPatch（goal.rule.body-report，allowed namespace）
 *      → 核心写 RAM will.jsonl + 回 Event|WillApplied|boot-1|1|1|
 *   4. 循环：板级传感器采样（温度/湿度）→ 打印遥测帧
 *        AOS_BODY telemetry temp_c=36 hum_pct=58 sample=3 body=esp32c3-01 core=abi1
 *      遥测帧由宿主 aos-body-bridge 解析落盘（/run/aos/body/temp_c 等），
 *      再被 aos-goald 的 body_temp_c / body_hum_pct 传感器读取。
 *
 * 编译目标：
 *   -DAOS_BOARD_HOST（x86_64 严格链宿主仿真板）：main(argc, argv)，遥测走 stdout
 *   裸机 RV32IMC（qemu virt）：body_main()，遥测走 16550 UART
 *
 * 边界（诚实标注）：真实 ESP32-C3 硅片、Wi-Fi/BLE 协议栈（ESP-IDF 预编译 .a）、
 * 物理温湿度传感器与 flash 掉电持久化均未在真机验证（UNVERIFIED）。
 */

#include "aos_port.h"
#include "body_board.h"
#include "body_port.h"

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define BODY_STATE_DIR "/aos"
#define BODY_PERIOD_MS 200u

#ifndef AOS_BODY_BOARD
#define AOS_BODY_BOARD "unknown"
#endif

static uint8_t g_arena[AOS_CORE_ARENA_MIN] __attribute__((aligned(8)));
static struct bare_ctx g_ctx;
static struct aos_port g_port;

static int body_run(uint32_t max_samples, uint32_t period_ms)
{
    struct aos_core *core = NULL;
    char frame[192];
    uint32_t sample = 0u;
    int rc = 0;
    char banner[160];
    int bn = 0;

    board_init();
    bn = snprintf(banner, sizeof(banner),
                  "AOS_BODY boot board=%s isa=rv32imc abi=%u body=%s\n",
                  AOS_BODY_BOARD, (unsigned)AOS_PORT_ABI, AOS_BODY_ID_STR);
    if (bn > 0) {
        board_uart_write(banner, (uint32_t)bn);
    }

    bare_port_init(&g_ctx, &g_port);
    rc = aos_core_init(g_arena, (uint32_t)sizeof(g_arena), &g_port,
                       BODY_STATE_DIR, &core);
    if (rc != AOS_OK || core == NULL) {
        bn = snprintf(banner, sizeof(banner),
                      "AOS_BODY core init_fail rc=%d\n", rc);
        if (bn > 0) {
            board_uart_write(banner, (uint32_t)bn);
        }
        return 1;
    }

    /* 身体启动时给核心提交一条上报规则（goal.rule.* 白名单），证明核心真的在跑 */
    bare_port_arm(&g_ctx,
                  "WillPatch\tboot-1\tbody\tgoal.rule.body-report\t"
                  "sensor=body_temp_c interval_ms=200\tboot\n");
    (void)aos_core_step(core);
    (void)aos_core_step(core);
    (void)bare_port_flush_tx(&g_ctx);

    for (;;) {
        int temp_c = board_sensor_temp_c();
        int hum_pct = board_sensor_hum_pct();
        int n = 0;

        (void)aos_core_step(core);
        (void)bare_port_flush_tx(&g_ctx);

        sample++;
        n = snprintf(frame, sizeof(frame),
                     "AOS_BODY telemetry temp_c=%d hum_pct=%d sample=%u body=%s core=abi1\n",
                     temp_c, hum_pct, (unsigned)sample, AOS_BODY_ID_STR);
        if (n > 0) {
            board_uart_write(frame, (uint32_t)n);
        }
        if (max_samples > 0u && sample >= max_samples) {
            break;
        }
        board_sleep_ms(period_ms);
    }
    board_exit(0);
    return 0;
}

#if defined(AOS_BOARD_HOST)
static int is_uint(const char *s)
{
    if (s == NULL || s[0] == '\0') {
        return 0;
    }
    while (*s != '\0') {
        if (*s < '0' || *s > '9') {
            return 0;
        }
        s++;
    }
    return 1;
}

int main(int argc, char **argv)
{
    uint32_t max_samples = 0u;
    uint32_t period_ms = 1000u;
    int i;
    for (i = 1; i < argc; i++) {
        if (strcmp(argv[i], "--samples") == 0 && i + 1 < argc &&
            is_uint(argv[i + 1])) {
            max_samples = (uint32_t)strtoul(argv[i + 1], NULL, 10);
            i++;
        } else if (strcmp(argv[i], "--period-ms") == 0 && i + 1 < argc &&
                   is_uint(argv[i + 1])) {
            period_ms = (uint32_t)strtoul(argv[i + 1], NULL, 10);
            if (period_ms == 0u) {
                period_ms = 1u;
            }
            i++;
        } else if (strcmp(argv[i], "--help") == 0) {
            printf("aos-body-sim [--samples N] [--period-ms N]\n");
            printf("board=%s isa=rv32imc(firmware source) abi=%u body=%s\n",
                   AOS_BODY_BOARD, (unsigned)AOS_PORT_ABI, AOS_BODY_ID_STR);
            return 0;
        }
    }
    return body_run(max_samples, period_ms);
}
#else
int body_main(void)
{
    return body_run(0u, BODY_PERIOD_MS);
}
#endif
