/*
 * AOS P7 ESP32 / FreeRTOS port -- ABI 1 -- SOURCE ONLY, UNVERIFIED.
 *
 * STATUS: UNVERIFIED.  This translation unit is deliberately NOT compiled in
 * this repository: the build VM and the host have no ESP32 toolchain
 * (`xtensa-esp32-elf-gcc`, `riscv32-esp-elf-gcc`, `idf.py`,
 * `qemu-system-xtensa`, `qemu-system-riscv32`, `~/esp`, `~/esp-idf` are all
 * absent), and no network installation of esp-idf is performed.  It is kept
 * as a reviewable source artifact only.  No runtime PASS is claimed for the
 * ESP32 target anywhere in P7 evidence.
 *
 * The port maps the ABI-1 vtable to ESP-IDF facilities:
 *   clock        esp_timer_get_time (mono) / esp_timer + set time (wall)
 *   entropy      esp_fill_random
 *   identity     eFuse MAC -> body_id
 *   storage      FatFS or NVS (append-only ledger file on SPIFFS)
 *   streams      lwIP BSD sockets on a local TCP loopback listener
 *   tasks        xTaskCreate
 *   sleep        vTaskDelay
 *
 * The *core* (aos_core.c) is unchanged: this file is the only port-specific
 * code.  Building requires esp-idf v5.x with FreeRTOS, lwIP and FatFS enabled.
 */

#include "aos_port.h"

#if !defined(ESP_PLATFORM)
#error "port_freertos.c requires ESP_PLATFORM (esp-idf); source-only in P7"
#endif

#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <netinet/in.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <sys/types.h>
#include <time.h>
#include <unistd.h>

#include "esp_err.h"
#include "esp_log.h"
#include "esp_timer.h"
#include "esp_system.h"
#include "esp_random.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"

#define FREERTOS_SOCKET_DEFAULT "127.0.0.1:39391"
#define FREERTOS_STATE_DEFAULT  "/spiffs/aos"
#define FREERTOS_BODY_ID_LEN 6u

struct freertos_ctx {
    char socket_spec[128];
    char state_dir[128];
    int listener;
    uint16_t port;
    /* task_spawn is optional in ABI 1 and is currently unused by aos_core.c.
     * Keep the entry/arg pair beside the port context; do not silently drop
     * the argument or cast a void *(*)(void *) entry to void (*)(void *). */
    void *(*spawn_entry)(void *);
    void *spawn_arg;
};

static uint32_t freertos_mono_ms(void *ctx)
{
    (void)ctx;
    return (uint32_t)(esp_timer_get_time() / 1000ll);
}

static int64_t freertos_wall_utc(void *ctx)
{
    struct timeval tv;
    (void)ctx;
    /* ESP-IDF maintains CLOCK_REALTIME once SNTP or set-time has run.  Before
     * that it returns AOS_ENOTSUP, which the core records as ts=0/"rel". */
    if (gettimeofday(&tv, NULL) != 0 || tv.tv_sec < 1735689600) {
        return (int64_t)AOS_ENOTSUP;
    }
    return (int64_t)tv.tv_sec * 1000ll + (int64_t)tv.tv_usec / 1000ll;
}

static int freertos_rand_bytes(void *ctx, uint8_t *out, uint32_t len)
{
    (void)ctx;
    esp_fill_random(out, (size_t)len);
    return AOS_OK;
}

static int freertos_log(void *ctx, uint32_t level, const char *msg, uint32_t len)
{
    const char *tag = "aos-core";
    (void)ctx;
    if (level == AOS_LOG_ERROR) {
        ESP_LOGE(tag, "%.*s", (int)len, msg);
    } else if (level == AOS_LOG_WARN) {
        ESP_LOGW(tag, "%.*s", (int)len, msg);
    } else if (level == AOS_LOG_DEBUG) {
        ESP_LOGD(tag, "%.*s", (int)len, msg);
    } else {
        ESP_LOGI(tag, "%.*s", (int)len, msg);
    }
    return 0;
}

static int freertos_body_id(void *ctx, uint8_t *out, uint32_t cap)
{
    uint8_t mac[FREERTOS_BODY_ID_LEN] = {0};
    (void)ctx;
    if (cap < FREERTOS_BODY_ID_LEN) {
        return AOS_EIO;
    }
    if (esp_efuse_mac_get_default(mac) != ESP_OK) {
        return AOS_EIO;
    }
    memcpy(out, mac, FREERTOS_BODY_ID_LEN);
    return (int)FREERTOS_BODY_ID_LEN;
}

static int freertos_store_replace(void *ctx, const char *name,
                                  const uint8_t *data, uint32_t len)
{
    char tmp[192];
    FILE *stream = NULL;
    (void)ctx;
    if (snprintf(tmp, sizeof(tmp), "%s.tmp", name) >= (int)sizeof(tmp)) {
        return AOS_EIO;
    }
    stream = fopen(tmp, "wb");
    if (stream == NULL) {
        return AOS_EIO;
    }
    if (fwrite(data, 1u, (size_t)len, stream) != (size_t)len || fclose(stream) != 0) {
        return AOS_EIO;
    }
    return rename(tmp, name) == 0 ? AOS_OK : AOS_EIO;
}

static int freertos_store_append(void *ctx, const char *name,
                                 const uint8_t *data, uint32_t len)
{
    int fd = 0;
    ssize_t written = 0;
    (void)ctx;
    fd = open(name, O_WRONLY | O_CREAT | O_APPEND, 0600);
    if (fd < 0) {
        return AOS_EIO;
    }
    written = write(fd, data, (size_t)len);
    fsync(fd);
    close(fd);
    return written == (ssize_t)len ? AOS_OK : AOS_EIO;
}

static int freertos_store_iter(void *ctx, const char *name,
                               int (*visit)(void *ctx2, const uint8_t *line, uint32_t len),
                               void *ctx2)
{
    FILE *stream = NULL;
    char line[1024];
    (void)ctx;
    stream = fopen(name, "rb");
    if (stream == NULL) {
        return AOS_OK;
    }
    while (fgets(line, sizeof(line), stream) != NULL) {
        uint32_t len = (uint32_t)strlen(line);
        while (len > 0u && (line[len - 1u] == '\n' || line[len - 1u] == '\r')) {
            line[--len] = '\0';
        }
        if (len != 0u) {
            (void)visit(ctx2, (const uint8_t *)line, len);
        }
    }
    fclose(stream);
    return AOS_OK;
}

static int freertos_stream_listen(void *ctx, const char *path)
{
    struct freertos_ctx *f = (struct freertos_ctx *)ctx;
    struct sockaddr_in addr;
    int fd = -1;
    int one = 1;
    (void)path;
    fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0) {
        return AOS_EIO;
    }
    (void)setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &one, sizeof(one));
    memset(&addr, 0, sizeof(addr));
    addr.sin_family = AF_INET;
    addr.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    addr.sin_port = htons(f->port);
    if (bind(fd, (struct sockaddr *)&addr, sizeof(addr)) != 0 ||
        listen(fd, 8) != 0) {
        close(fd);
        return AOS_EIO;
    }
    f->listener = fd;
    return fd;
}

static int freertos_stream_accept(void *ctx, int listener)
{
    int fd = 0;
    (void)ctx;
    fd = accept(listener, NULL, NULL);
    if (fd < 0) {
        return AOS_EIO;
    }
    return fd;
}

static int freertos_stream_read(void *ctx, int handle, uint8_t *buf, uint32_t len)
{
    int n = 0;
    (void)ctx;
    n = recv(handle, buf, (size_t)len, 0);
    if (n > 0) {
        return n;
    }
    if (n == 0) {
        return AOS_EIO;
    }
    if (errno == EAGAIN || errno == EWOULDBLOCK) {
        return 0;
    }
    return AOS_EIO;
}

static int freertos_stream_write(void *ctx, int handle, const uint8_t *buf, uint32_t len)
{
    (void)ctx;
    return send(handle, buf, (size_t)len, 0) >= 0 ? AOS_OK : AOS_EIO;
}

static int freertos_stream_close(void *ctx, int handle)
{
    (void)ctx;
    close(handle);
    return AOS_OK;
}

static void freertos_task_trampoline(void *arg)
{
    struct freertos_ctx *f = (struct freertos_ctx *)arg;
    if (f != NULL && f->spawn_entry != NULL) {
        (void)f->spawn_entry(f->spawn_arg);
    }
    vTaskDelete(NULL);
}

static int freertos_task_spawn(void *ctx, void *(*entry)(void *), void *arg)
{
    struct freertos_ctx *f = (struct freertos_ctx *)ctx;
    BaseType_t rc = 0;
    if (f == NULL || entry == NULL) {
        return AOS_EINVAL;
    }
    f->spawn_entry = entry;
    f->spawn_arg = arg;
    rc = xTaskCreate(freertos_task_trampoline, "aos_core", 8192,
                     (void *)f, 5, NULL);
    return rc == pdPASS ? AOS_OK : AOS_EIO;
}

static void freertos_sleep_ms(void *ctx, uint32_t ms)
{
    (void)ctx;
    vTaskDelay(pdMS_TO_TICKS(ms));
}

static const struct aos_port FREERTOS_PORT = {
    AOS_PORT_ABI,
    freertos_mono_ms,
    freertos_wall_utc,
    freertos_rand_bytes,
    freertos_log,
    freertos_store_append,
    freertos_store_replace,
    freertos_store_iter,
    freertos_stream_listen,
    freertos_stream_accept,
    freertos_stream_read,
    freertos_stream_write,
    freertos_stream_close,
    freertos_task_spawn,
    freertos_sleep_ms,
    freertos_body_id,
    NULL
};

/*
 * Entry point for an esp-idf app_main that owns one arena statically (no
 * heap fragmentation from the core).  Intentionally not compiled in P7.
 */
int aos_freertos_start(void)
{
    static uint8_t arena[AOS_CORE_ARENA_MIN];
    static struct freertos_ctx ctx;
    struct aos_port port = FREERTOS_PORT;
    struct aos_core *core = NULL;

    memset(&ctx, 0, sizeof(ctx));
    memcpy(ctx.socket_spec, FREERTOS_SOCKET_DEFAULT,
           strlen(FREERTOS_SOCKET_DEFAULT) + 1u);
    memcpy(ctx.state_dir, FREERTOS_STATE_DEFAULT,
           strlen(FREERTOS_STATE_DEFAULT) + 1u);
    ctx.port = 39391u;
    port.ctx = &ctx;
    if (aos_core_init(arena, sizeof(arena), &port, ctx.state_dir, &core) != AOS_OK) {
        return AOS_EIO;
    }
    return aos_core_run(core);
}
