/*
 * AOS 最小身体 ABI 1 裸机端口内部接口（port_bare.c 实现，esp32_body.c 使用）
 */
#ifndef AOS_BODY_PORT_H
#define AOS_BODY_PORT_H

#include "aos_port.h"

#define BARE_LEDGER_CAP 4096u
#define BARE_BUF_CAP    512u
#define BARE_HANDLE     7

struct bare_ctx {
    uint32_t rng;
    uint8_t state_toml[BARE_BUF_CAP];
    uint32_t state_len;
    uint8_t ledger[BARE_LEDGER_CAP];
    uint32_t ledger_len;
    char inject[BARE_BUF_CAP];
    uint32_t inject_len;
    uint32_t inject_pos;
    int inject_armed;
    int accepted;
    char rx[BARE_BUF_CAP];
    uint32_t rx_len;
};

void bare_port_init(struct bare_ctx *c, struct aos_port *p);
void bare_port_arm(struct bare_ctx *c, const char *request);
uint32_t bare_port_flush_tx(struct bare_ctx *c);

#endif /* AOS_BODY_PORT_H */
