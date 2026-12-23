/*
 * AOS 最小身体 ABI 1 端口 —— 裸机（无 POSIX / 无 malloc / 无 OS）
 *
 * 与 host 的 port_mock.c / port_linux.c 是同一 ABI 1 的另一种实现：
 *   clock      board_millis
 *   entropy    xorshift32（无硬件 RNG；仅用于协议随机数，不声称密码学安全）
 *   identity   "esp32c3-01"
 *   storage    RAM 内 state.toml / will.jsonl（掉电丢失；ESP32 flash 持久化未覆盖）
 *   streams    单客户端内存回环：启动时注入一条 WillPatch 请求，
 *              stream_read 交完请求后返回 AOS_EIO（对端关闭）；
 *              stream_write 落进 rx 缓冲，由 body 打印成 "AOS_BODY will <line>"
 *   tasks      task_spawn 为 NULL（ABI 1 可选）
 *
 * 核心 aos_core.c 不改一行：同一主体，只换身体。
 */

#include "aos_port.h"
#include "body_board.h"
#include "body_port.h"

#include <stdint.h>
#include <string.h>

static uint32_t bare_mono_ms(void *ctx)
{
    (void)ctx;
    return board_millis();
}

static int bare_rand_bytes(void *ctx, uint8_t *out, uint32_t len)
{
    struct bare_ctx *c = (struct bare_ctx *)ctx;
    uint32_t i;
    if (out == NULL) {
        return AOS_EINVAL;
    }
    for (i = 0u; i < len; i++) {
        uint32_t x = c->rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        c->rng = x;
        out[i] = (uint8_t)(x & 0xffu);
    }
    return AOS_OK;
}

static int bare_log(void *ctx, uint32_t level, const char *msg, uint32_t len)
{
    char line[BARE_BUF_CAP];
    uint32_t n = 0u;
    (void)ctx;
    (void)level;
    n = (uint32_t)strlen("AOS_BODY core ");
    memcpy(line, "AOS_BODY core ", n);
    if (len > 200u) {
        len = 200u;
    }
    memcpy(line + n, msg, len);
    n += len;
    line[n++] = '\n';
    board_uart_write(line, n);
    return (int)len;
}

/* ---- RAM storage：按路径后缀区分 state.toml / will.jsonl ---- */

static int bare_is_ledger(const char *name)
{
    size_t n = strlen(name);
    const char *suffix = "/will.jsonl";
    size_t sl = strlen(suffix);
    return n >= sl && strcmp(name + n - sl, suffix) == 0;
}

static int bare_is_state(const char *name)
{
    size_t n = strlen(name);
    const char *suffix = "/state.toml";
    size_t sl = strlen(suffix);
    return n >= sl && strcmp(name + n - sl, suffix) == 0;
}

static int bare_store_append(void *ctx, const char *name,
                             const uint8_t *data, uint32_t len)
{
    struct bare_ctx *c = (struct bare_ctx *)ctx;
    if (!bare_is_ledger(name)) {
        return AOS_EIO;
    }
    if (c->ledger_len + len > sizeof(c->ledger)) {
        return AOS_EIO;
    }
    memcpy(c->ledger + c->ledger_len, data, len);
    c->ledger_len += len;
    return AOS_OK;
}

static int bare_store_replace(void *ctx, const char *name,
                              const uint8_t *data, uint32_t len)
{
    struct bare_ctx *c = (struct bare_ctx *)ctx;
    if (!bare_is_state(name)) {
        return AOS_EIO;
    }
    if (len > sizeof(c->state_toml)) {
        return AOS_EIO;
    }
    memcpy(c->state_toml, data, len);
    c->state_len = len;
    return AOS_OK;
}

static int bare_store_iter(void *ctx, const char *name,
                           int (*visit)(void *ctx2, const uint8_t *line, uint32_t len),
                           void *ctx2)
{
    struct bare_ctx *c = (struct bare_ctx *)ctx;
    const uint8_t *buf = NULL;
    uint32_t total = 0u;
    uint32_t start = 0u;
    uint32_t i;
    if (bare_is_ledger(name)) {
        buf = c->ledger;
        total = c->ledger_len;
    } else if (bare_is_state(name)) {
        buf = c->state_toml;
        total = c->state_len;
    } else {
        return AOS_OK; /* 不存在的文件 = 空 */
    }
    for (i = 0u; i <= total; i++) {
        if (i == total || buf[i] == (uint8_t)'\n') {
            uint32_t len = i - start;
            if (len > 0u && visit(ctx2, buf + start, len) != 0) {
                return AOS_EIO;
            }
            start = i + 1u;
        }
    }
    return AOS_OK;
}

/* ---- 单客户端内存回环 ---- */

static int bare_stream_listen(void *ctx, const char *path)
{
    (void)ctx;
    (void)path;
    return 0; /* 逻辑监听器，恒就绪 */
}

static int bare_stream_accept(void *ctx, int listener)
{
    struct bare_ctx *c = (struct bare_ctx *)ctx;
    (void)listener;
    if (c->inject_armed && !c->accepted) {
        c->accepted = 1;
        return BARE_HANDLE;
    }
    return AOS_EIO; /* 没有待接入连接 */
}

static int bare_stream_read(void *ctx, int handle, uint8_t *buf, uint32_t len)
{
    struct bare_ctx *c = (struct bare_ctx *)ctx;
    uint32_t remain;
    uint32_t n;
    if (handle != BARE_HANDLE) {
        return AOS_EIO;
    }
    remain = c->inject_len - c->inject_pos;
    if (remain == 0u) {
        return AOS_EIO; /* 请求已交完，对端关闭 */
    }
    n = remain < len ? remain : len;
    memcpy(buf, c->inject + c->inject_pos, n);
    c->inject_pos += n;
    return (int)n;
}

static int bare_stream_write(void *ctx, int handle, const uint8_t *buf, uint32_t len)
{
    struct bare_ctx *c = (struct bare_ctx *)ctx;
    if (handle != BARE_HANDLE) {
        return AOS_EIO;
    }
    if (c->rx_len + len > sizeof(c->rx)) {
        return AOS_EIO;
    }
    memcpy(c->rx + c->rx_len, buf, len);
    c->rx_len += len;
    return (int)len;
}

static int bare_stream_close(void *ctx, int handle)
{
    struct bare_ctx *c = (struct bare_ctx *)ctx;
    if (handle == BARE_HANDLE) {
        c->accepted = 0;
        c->inject_armed = 0;
        c->inject_pos = 0u;
        c->inject_len = 0u;
    }
    return AOS_OK;
}

static void bare_sleep_ms(void *ctx, uint32_t ms)
{
    (void)ctx;
    board_sleep_ms(ms);
}

static int bare_body_id(void *ctx, uint8_t *out, uint32_t cap)
{
    (void)ctx;
    if (cap < AOS_BODY_ID_LEN) {
        return AOS_EIO;
    }
    memcpy(out, AOS_BODY_ID_STR, AOS_BODY_ID_LEN);
    return (int)AOS_BODY_ID_LEN;
}

/* ---- 供 body 调用 ---- */

void bare_port_init(struct bare_ctx *c, struct aos_port *p)
{
    memset(c, 0, sizeof(*c));
    c->rng = 0x9e3779b9u;
    memset(p, 0, sizeof(*p));
    p->abi = AOS_PORT_ABI;
    p->mono_ms = bare_mono_ms;
    p->wall_utc = NULL; /* 无墙钟：账本 ts=0 / ts_kind="rel" */
    p->rand_bytes = bare_rand_bytes;
    p->log = bare_log;
    p->store_append = bare_store_append;
    p->store_replace = bare_store_replace;
    p->store_iter = bare_store_iter;
    p->stream_listen = bare_stream_listen;
    p->stream_accept = bare_stream_accept;
    p->stream_read = bare_stream_read;
    p->stream_write = bare_stream_write;
    p->stream_close = bare_stream_close;
    p->task_spawn = NULL;
    p->sleep_ms = bare_sleep_ms;
    p->body_id = bare_body_id;
    p->ctx = c;
}

void bare_port_arm(struct bare_ctx *c, const char *request)
{
    uint32_t n = (uint32_t)strlen(request);
    if (n >= sizeof(c->inject)) {
        n = sizeof(c->inject) - 1u;
    }
    memcpy(c->inject, request, n);
    c->inject[n] = '\0';
    c->inject_len = n;
    c->inject_pos = 0u;
    c->accepted = 0;
    c->inject_armed = 1;
}

/* 取出核心写回的协议响应并打印；返回打印字节数 */
uint32_t bare_port_flush_tx(struct bare_ctx *c)
{
    char line[BARE_BUF_CAP + 32u];
    uint32_t n;
    if (c->rx_len == 0u) {
        return 0u;
    }
    n = (uint32_t)strlen("AOS_BODY will ");
    memcpy(line, "AOS_BODY will ", n);
    memcpy(line + n, c->rx, c->rx_len);
    n += c->rx_len;
    if (line[n - 1u] != '\n') {
        line[n++] = '\n';
    }
    board_uart_write(line, n);
    c->rx_len = 0u;
    return n;
}
