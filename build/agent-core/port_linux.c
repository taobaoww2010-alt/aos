/*
 * AOS P7 x86_64 Linux port -- ABI 1.
 *
 * Built only with the strict-chain GCC 15.2.0 cross toolchain against
 * sysroot-p6 (glibc 2.40), never with a host compiler or a host header.
 * All POSIX calls are confined to this file.  wall_utc supplies a real
 * epoch-ms value, so the x86_64 target exercises the schema-v2 "abs" clock
 * path; the host mock supplies no wall clock and exercises "rel".
 */

#ifndef _GNU_SOURCE
#define _GNU_SOURCE 1
#endif

#include "aos_port.h"

#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <signal.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>

#define LINUX_SOCKET_DEFAULT "/run/aos-core.sock"
#define LINUX_STATE_DEFAULT  "/var/lib/aos"
#define LINUX_BODY_MAX 32u

struct linux_ctx {
    char socket_path[256];
    char state_dir[256];
};

static uint32_t linux_mono_ms(void *ctx)
{
    struct timespec ts;
    (void)ctx;
    if (clock_gettime(CLOCK_MONOTONIC, &ts) != 0) {
        return 0u;
    }
    return (uint32_t)((uint64_t)ts.tv_sec * 1000ull +
                      (uint64_t)ts.tv_nsec / 1000000ull);
}

static int64_t linux_wall_utc(void *ctx)
{
    struct timespec ts;
    (void)ctx;
    if (clock_gettime(CLOCK_REALTIME, &ts) != 0) {
        return (int64_t)AOS_ENOTSUP;
    }
    return (int64_t)((uint64_t)ts.tv_sec * 1000ull +
                     (uint64_t)ts.tv_nsec / 1000000ull);
}

static int linux_rand_bytes(void *ctx, uint8_t *out, uint32_t len)
{
    int fd = 0;
    ssize_t got = 0;
    (void)ctx;
    fd = open("/dev/urandom", O_RDONLY | O_CLOEXEC);
    if (fd < 0) {
        return AOS_EIO;
    }
    got = read(fd, out, (size_t)len);
    close(fd);
    return got == (ssize_t)len ? AOS_OK : AOS_EIO;
}

static int linux_log(void *ctx, uint32_t level, const char *msg, uint32_t len)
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
    fprintf(stderr, "<%u>%s aos-core[%d]: %.*s\n", level, tag, (int)getpid(),
            (int)len, msg);
    return 0;
}

static int linux_body_id(void *ctx, uint8_t *out, uint32_t cap)
{
    FILE *stream = NULL;
    char line[LINUX_BODY_MAX + 8u];
    uint32_t n = 0u;
    (void)ctx;
    if (cap < 16u) {
        return AOS_EIO;
    }
    stream = fopen("/etc/machine-id", "rb");
    if (stream != NULL && fgets(line, sizeof(line), stream) != NULL) {
        n = (uint32_t)strlen(line);
        while (n > 0u && (line[n - 1u] == '\n' || line[n - 1u] == '\r')) {
            n--;
        }
        if (n > cap) {
            n = cap;
        }
    }
    if (stream != NULL) {
        fclose(stream);
    }
    if (n >= 16u) {
        memcpy(out, line, n);
        return (int)n;
    }
    {
        static const uint8_t fallback[LINUX_BODY_MAX] =
            "aos-x86-strict-body-01";
        memcpy(out, fallback, 22u);
        return 22;
    }
}

static int linux_store_replace(void *ctx, const char *name,
                               const uint8_t *data, uint32_t len)
{
    char tmp[512];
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

static int linux_store_append(void *ctx, const char *name,
                              const uint8_t *data, uint32_t len)
{
    int fd = 0;
    ssize_t written = 0;
    int ok = 0;
    (void)ctx;
    fd = open(name, O_WRONLY | O_CREAT | O_APPEND | O_CLOEXEC, 0600);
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

static int linux_store_iter(void *ctx, const char *name,
                            int (*visit)(void *ctx2, const uint8_t *line, uint32_t len),
                            void *ctx2)
{
    FILE *stream = NULL;
    char line[8192];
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
        if (len == 0u) {
            continue;
        }
        if (visit(ctx2, (const uint8_t *)line, len) != 0) {
            break;
        }
    }
    fclose(stream);
    return AOS_OK;
}

static int linux_stream_listen(void *ctx, const char *path)
{
    struct linux_ctx *l = (struct linux_ctx *)ctx;
    struct sockaddr_un addr;
    int fd = -1;
    const char *target = (path != NULL) ? path : l->socket_path;
    if (strlen(target) >= sizeof(addr.sun_path)) {
        return AOS_EIO;
    }
    (void)unlink(target);
    fd = socket(AF_UNIX, SOCK_STREAM | SOCK_NONBLOCK | SOCK_CLOEXEC, 0);
    if (fd < 0) {
        return AOS_EIO;
    }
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

static int linux_stream_accept(void *ctx, int listener)
{
    int fd = accept4(listener, NULL, NULL, SOCK_NONBLOCK | SOCK_CLOEXEC);
    (void)ctx;
    return fd >= 0 ? fd : AOS_EIO;
}

static int linux_stream_read(void *ctx, int handle, uint8_t *buf, uint32_t len)
{
    ssize_t n = 0;
    (void)ctx;
    n = read(handle, buf, (size_t)len);
    if (n > 0) {
        return (int)n;
    }
    if (n == 0) {
        return AOS_EIO;
    }
    if (errno == EAGAIN || errno == EWOULDBLOCK || errno == EINTR) {
        return 0;
    }
    return AOS_EIO;
}

static int linux_stream_write(void *ctx, int handle, const uint8_t *buf, uint32_t len)
{
    ssize_t n = 0;
    (void)ctx;
    n = write(handle, buf, (size_t)len);
    return n >= 0 ? (int)n : AOS_EIO;
}

static int linux_stream_close(void *ctx, int handle)
{
    (void)ctx;
    return close(handle) == 0 ? AOS_OK : AOS_EIO;
}

static void linux_sleep_ms(void *ctx, uint32_t ms)
{
    struct timespec ts;
    (void)ctx;
    ts.tv_sec = (time_t)(ms / 1000u);
    ts.tv_nsec = (long)((ms % 1000u) * 1000000ul);
    (void)nanosleep(&ts, NULL);
}

static const struct aos_port LINUX_PORT = {
    AOS_PORT_ABI,
    linux_mono_ms,
    linux_wall_utc,
    linux_rand_bytes,
    linux_log,
    linux_store_append,
    linux_store_replace,
    linux_store_iter,
    linux_stream_listen,
    linux_stream_accept,
    linux_stream_read,
    linux_stream_write,
    linux_stream_close,
    NULL, /* task_spawn: not needed by the daemon; optional in ABI 1 */
    linux_sleep_ms,
    linux_body_id,
    NULL /* ctx assigned in main */
};

static void usage(const char *argv0)
{
    fprintf(stderr,
            "usage: %s [--socket PATH] [--state-dir DIR]\n"
            "defaults: socket=%s state-dir=%s\n"
            "env: AOS_SOCKET, AOS_STATE_DIR\n",
            argv0, LINUX_SOCKET_DEFAULT, LINUX_STATE_DEFAULT);
}

int main(int argc, char **argv)
{
    struct linux_ctx ctx;
    struct aos_port port = LINUX_PORT;
    void *arena = NULL;
    struct aos_core *core = NULL;
    const char *env = NULL;
    int i = 0;
    int rc = 0;

    memset(&ctx, 0, sizeof(ctx));
    memcpy(ctx.socket_path, LINUX_SOCKET_DEFAULT, strlen(LINUX_SOCKET_DEFAULT) + 1u);
    memcpy(ctx.state_dir, LINUX_STATE_DEFAULT, strlen(LINUX_STATE_DEFAULT) + 1u);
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

    (void)signal(SIGPIPE, SIG_IGN);
    if (mkdir(ctx.state_dir, 0700) != 0 && errno != EEXIST) {
        fprintf(stderr, "aos-core: mkdir %s failed: %s\n", ctx.state_dir, strerror(errno));
        return 1;
    }
    port.ctx = &ctx;
    arena = malloc(AOS_CORE_ARENA_MIN);
    if (arena == NULL) {
        fprintf(stderr, "aos-core: arena allocation failed\n");
        return 1;
    }
    rc = aos_core_init(arena, AOS_CORE_ARENA_MIN, &port, ctx.state_dir, &core);
    if (rc != AOS_OK) {
        fprintf(stderr, "aos-core: aos_core_init failed: %d\n", rc);
        free(arena);
        return 1;
    }
    rc = aos_core_run(core);
    free(arena);
    return rc == AOS_OK ? 0 : 1;
}
