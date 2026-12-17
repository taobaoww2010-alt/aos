/*
 * AOS P7 host mock port -- ABI 1.
 *
 * This is a *port*, not the core: all POSIX calls live here (files, AF_UNIX
 * sockets, pthreads, clock, /dev/urandom).  It is used by the host conformance
 * target.  wall_utc deliberately returns AOS_ENOTSUP by default so the host
 * target exercises the schema-v2 "rel" clock path; set AOS_MOCK_WALL=1 to
 * exercise the "abs" path on the same binary.
 */

#include "aos_port.h"

#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>

#define MOCK_SOCKET_DEFAULT "/tmp/aos-core-mock.sock"
#define MOCK_STATE_DEFAULT  "/tmp/aos-core-mock-state"
#define MOCK_BODY_ID_LEN 12u

struct mock_ctx {
    char socket_path[256];
    char state_dir[256];
    int wall_enabled;
};

/* -- clock / entropy / identity / logging ---------------------------- */

static uint32_t mock_mono_ms(void *ctx)
{
    struct timespec ts;
    (void)ctx;
    if (clock_gettime(CLOCK_MONOTONIC, &ts) != 0) {
        return 0u;
    }
    return (uint32_t)((uint64_t)ts.tv_sec * 1000ull +
                      (uint64_t)ts.tv_nsec / 1000000ull);
}

static int64_t mock_wall_utc(void *ctx)
{
    struct mock_ctx *m = (struct mock_ctx *)ctx;
    struct timespec ts;
    if (m == NULL || !m->wall_enabled) {
        return (int64_t)AOS_ENOTSUP;
    }
    if (clock_gettime(CLOCK_REALTIME, &ts) != 0) {
        return (int64_t)AOS_ENOTSUP;
    }
    return (int64_t)((uint64_t)ts.tv_sec * 1000ull +
                     (uint64_t)ts.tv_nsec / 1000000ull);
}

static int mock_rand_bytes(void *ctx, uint8_t *out, uint32_t len)
{
    int fd = 0;
    ssize_t got = 0;
    (void)ctx;
    fd = open("/dev/urandom", O_RDONLY);
    if (fd < 0) {
        return AOS_EIO;
    }
    got = read(fd, out, (size_t)len);
    close(fd);
    return got == (ssize_t)len ? AOS_OK : AOS_EIO;
}

static int mock_log(void *ctx, uint32_t level, const char *msg, uint32_t len)
{
    const char *tag = "INFO";
    (void)ctx;
    if (level == AOS_LOG_ERROR) {
        tag = "ERROR";
    } else if (level == AOS_LOG_WARN) {
        tag = "WARN";
    } else if (level == AOS_LOG_DEBUG) {
        tag = "DEBUG";
    }
    fprintf(stderr, "[mock:%s] %.*s\n", tag, (int)len, msg);
    return 0;
}

static int mock_body_id(void *ctx, uint8_t *out, uint32_t cap)
{
    static const uint8_t id[MOCK_BODY_ID_LEN] = {
        'm', 'o', 'c', 'k', '-', 'b', 'o', 'd', 'y', '-', '0', '1'
    };
    (void)ctx;
    if (cap < MOCK_BODY_ID_LEN) {
        return AOS_EIO;
    }
    memcpy(out, id, MOCK_BODY_ID_LEN);
    return (int)MOCK_BODY_ID_LEN;
}

/* -- storage --------------------------------------------------------- */

static int mock_store_replace(void *ctx, const char *name,
                              const uint8_t *data, uint32_t len)
{
    char tmp[512];
    FILE *stream = NULL;
    int rc = 0;
    (void)ctx;
    if (snprintf(tmp, sizeof(tmp), "%s.tmp", name) >= (int)sizeof(tmp)) {
        return AOS_EIO;
    }
    stream = fopen(tmp, "wb");
    if (stream == NULL) {
        return AOS_EIO;
    }
    if (fwrite(data, 1u, (size_t)len, stream) != (size_t)len) {
        fclose(stream);
        return AOS_EIO;
    }
    if (fclose(stream) != 0) {
        return AOS_EIO;
    }
    rc = rename(tmp, name);
    return rc == 0 ? AOS_OK : AOS_EIO;
}

static int mock_store_append(void *ctx, const char *name,
                             const uint8_t *data, uint32_t len)
{
    int fd = 0;
    ssize_t written = 0;
    int ok = 0;
    (void)ctx;
    fd = open(name, O_WRONLY | O_CREAT | O_APPEND, 0600);
    if (fd < 0) {
        return AOS_EIO;
    }
    written = write(fd, data, (size_t)len);
    ok = written == (ssize_t)len;
    if (fsync(fd) != 0) {
        ok = 0;
    }
    close(fd);
    return ok ? AOS_OK : AOS_EIO;
}

static int mock_store_iter(void *ctx, const char *name,
                           int (*visit)(void *ctx2, const uint8_t *line, uint32_t len),
                           void *ctx2)
{
    FILE *stream = NULL;
    char line[8192];
    int stop = 0;
    (void)ctx;
    stream = fopen(name, "rb");
    if (stream == NULL) {
        return AOS_OK; /* absent state is a valid empty ledger */
    }
    while (fgets(line, sizeof(line), stream) != NULL) {
        uint32_t len = (uint32_t)strlen(line);
        while (len > 0u && (line[len - 1u] == '\n' || line[len - 1u] == '\r')) {
            line[--len] = '\0';
        }
        if (len == 0u) {
            continue;
        }
        if (visit(ctx2, (const uint8_t *)line, len) != 0) {
            stop = 1;
            break;
        }
    }
    fclose(stream);
    return stop ? AOS_EIO : AOS_OK;
}

/* -- streams (nonblocking AF_UNIX) ----------------------------------- */

static int mock_stream_listen(void *ctx, const char *path)
{
    struct mock_ctx *m = (struct mock_ctx *)ctx;
    struct sockaddr_un addr;
    int fd = -1;
    const char *target = (path != NULL) ? path : m->socket_path;
    if (strlen(target) >= sizeof(addr.sun_path)) {
        return AOS_EIO;
    }
    (void)unlink(target);
    fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0) {
        return AOS_EIO;
    }
    /* Portable nonblocking + close-on-exec (macOS has no SOCK_NONBLOCK). */
    (void)fcntl(fd, F_SETFL, fcntl(fd, F_GETFL, 0) | O_NONBLOCK);
    (void)fcntl(fd, F_SETFD, FD_CLOEXEC);
    memset(&addr, 0, sizeof(addr));
    addr.sun_family = AF_UNIX;
    memcpy(addr.sun_path, target, strlen(target) + 1u);
    if (bind(fd, (struct sockaddr *)&addr, (socklen_t)sizeof(addr)) != 0 ||
        listen(fd, 16) != 0) {
        close(fd);
        return AOS_EIO;
    }
    return fd;
}

static int mock_stream_accept(void *ctx, int listener)
{
    int fd = 0;
    (void)ctx;
    fd = accept(listener, NULL, NULL);
    if (fd < 0) {
        return AOS_EIO;
    }
    (void)fcntl(fd, F_SETFL, fcntl(fd, F_GETFL, 0) | O_NONBLOCK);
    (void)fcntl(fd, F_SETFD, FD_CLOEXEC);
    return fd;
}

static int mock_stream_read(void *ctx, int handle, uint8_t *buf, uint32_t len)
{
    ssize_t n = 0;
    (void)ctx;
    n = read(handle, buf, (size_t)len);
    if (n > 0) {
        return (int)n;
    }
    if (n == 0) {
        return AOS_EIO; /* peer closed */
    }
    if (errno == EAGAIN || errno == EWOULDBLOCK || errno == EINTR) {
        return 0;
    }
    return AOS_EIO;
}

static int mock_stream_write(void *ctx, int handle, const uint8_t *buf, uint32_t len)
{
    ssize_t n = 0;
    (void)ctx;
    n = write(handle, buf, (size_t)len);
    return n >= 0 ? (int)n : AOS_EIO;
}

static int mock_stream_close(void *ctx, int handle)
{
    (void)ctx;
    return close(handle) == 0 ? AOS_OK : AOS_EIO;
}

/* -- tasks / sleep --------------------------------------------------- */

static void *mock_task_trampoline(void *arg)
{
    void (*entry)(void *) = NULL;
    void **pair = (void **)arg;
    if (pair == NULL) {
        return NULL;
    }
    entry = (void (*)(void *))pair[0];
    if (entry != NULL) {
        entry(pair[1]);
    }
    free(pair);
    return NULL;
}

static int mock_task_spawn(void *ctx, void *(*entry)(void *), void *arg)
{
    pthread_t thread;
    void **pair = NULL;
    (void)ctx;
    pair = (void **)malloc(sizeof(void *) * 2u);
    if (pair == NULL) {
        return AOS_EIO;
    }
    pair[0] = (void *)entry;
    pair[1] = arg;
    if (pthread_create(&thread, NULL, mock_task_trampoline, pair) != 0) {
        free(pair);
        return AOS_EIO;
    }
    pthread_detach(thread);
    return AOS_OK;
}

static void mock_sleep_ms(void *ctx, uint32_t ms)
{
    struct timespec ts;
    (void)ctx;
    ts.tv_sec = (time_t)(ms / 1000u);
    ts.tv_nsec = (long)((ms % 1000u) * 1000000ul);
    (void)nanosleep(&ts, NULL);
}

static const struct aos_port MOCK_PORT = {
    AOS_PORT_ABI,
    mock_mono_ms,
    mock_wall_utc,
    mock_rand_bytes,
    mock_log,
    mock_store_append,
    mock_store_replace,
    mock_store_iter,
    mock_stream_listen,
    mock_stream_accept,
    mock_stream_read,
    mock_stream_write,
    mock_stream_close,
    mock_task_spawn,
    mock_sleep_ms,
    mock_body_id,
    NULL /* ctx is assigned in main */
};

static void usage(const char *argv0)
{
    fprintf(stderr,
            "usage: %s [--socket PATH] [--state-dir DIR]\n"
            "defaults: socket=%s state-dir=%s\n"
            "env: AOS_SOCKET, AOS_STATE_DIR, AOS_MOCK_WALL=1\n",
            argv0, MOCK_SOCKET_DEFAULT, MOCK_STATE_DEFAULT);
}

int main(int argc, char **argv)
{
    struct mock_ctx ctx;
    struct aos_port port = MOCK_PORT;
    void *arena = NULL;
    struct aos_core *core = NULL;
    const char *env = NULL;
    int i = 0;
    int rc = 0;

    memset(&ctx, 0, sizeof(ctx));
    memcpy(ctx.socket_path, MOCK_SOCKET_DEFAULT, strlen(MOCK_SOCKET_DEFAULT) + 1u);
    memcpy(ctx.state_dir, MOCK_STATE_DEFAULT, strlen(MOCK_STATE_DEFAULT) + 1u);
    for (i = 1; i < argc; i++) {
        if (strcmp(argv[i], "--socket") == 0 && i + 1 < argc) {
            snprintf(ctx.socket_path, sizeof(ctx.socket_path), "%s", argv[++i]);
        } else if (strcmp(argv[i], "--state-dir") == 0 && i + 1 < argc) {
            snprintf(ctx.state_dir, sizeof(ctx.state_dir), "%s", argv[++i]);
        } else if (strcmp(argv[i], "--help") == 0) {
            usage(argv[0]);
            return 0;
        } else {
            usage(argv[0]);
            return 2;
        }
    }
    env = getenv("AOS_SOCKET");
    if (env != NULL && env[0] != '\0') {
        snprintf(ctx.socket_path, sizeof(ctx.socket_path), "%s", env);
    }
    env = getenv("AOS_STATE_DIR");
    if (env != NULL && env[0] != '\0') {
        snprintf(ctx.state_dir, sizeof(ctx.state_dir), "%s", env);
    }
    env = getenv("AOS_MOCK_WALL");
    ctx.wall_enabled = (env != NULL && strcmp(env, "1") == 0);

    if (mkdir(ctx.state_dir, 0700) != 0 && errno != EEXIST) {
        fprintf(stderr, "mock: mkdir %s failed: %s\n", ctx.state_dir, strerror(errno));
        return 1;
    }
    port.ctx = &ctx;
    arena = malloc(AOS_CORE_ARENA_MIN);
    if (arena == NULL) {
        fprintf(stderr, "mock: arena allocation failed\n");
        return 1;
    }
    rc = aos_core_init(arena, AOS_CORE_ARENA_MIN, &port, ctx.state_dir, &core);
    if (rc != AOS_OK) {
        fprintf(stderr, "mock: aos_core_init failed: %d\n", rc);
        free(arena);
        return 1;
    }
    rc = aos_core_run(core);
    free(arena);
    return rc == AOS_OK ? 0 : 1;
}
