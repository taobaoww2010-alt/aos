/*
 * AOS baseline skeleton prototype (C).
 *
 * Purpose: falsifiable experiment -- prove that the agent skeleton (IPC +
 * will/state ledger) can exist with no display stack, no compositor and no
 * LLM. This is NOT the final baseline: the user decided Rust stays in the
 * baseline. The C prototype only validates the semantics before porting them
 * back into the Rust baseline.
 *
 * Build: make
 * Run:   ./aos-baseline [--socket PATH] [--state-dir DIR]
 *        env AOS_SOCKET / AOS_STATE_DIR are also accepted.
 *
 * Protocol (one LF-terminated line per message, TAB-separated fields):
 *   Ping
 *   Subscribe
 *   WillGet
 *   WillPatch \t <request_id> \t <actor> \t <path> \t <new> \t <reason>
 *
 * Responses/events:
 *   Event|Pong
 *   Event|Subscribed
 *   Event|WillSnapshot|<generation>|theme.package|<value>
 *   Event|WillChanged|<generation>|<actor>|<path>|<reason>
 *   Event|WillApplied|<request_id>|<ok:0|1>|<generation>|<error>
 *   Event|Error|<message>
 *
 * Persistence:
 *   <state-dir>/state.toml   single intent document, atomic temp+rename
 *   <state-dir>/will.jsonl   append-only will ledger
 * Production note: state-dir must be /var/lib/aos, NOT ~/.local/state/aos,
 * because the self-built base no longer inherits Fedora bootc's
 * /home -> /var/home symlink (installer/core/src/fstab.rs:6-12 has no /home).
 */
#define _POSIX_C_SOURCE 200809L

#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <sys/un.h>
#include <unistd.h>

#define MAX_CLIENTS 16
#define LINE_MAX 4096
#define VAL_MAX 512
#define PATH_MAX_LOCAL 512

struct client {
    int fd;
    char buf[LINE_MAX];
    size_t len;
    bool subscribed;
    bool used;
};

static char g_socket_path[PATH_MAX_LOCAL] = "/tmp/aos-baseline.sock";
static char g_state_dir[PATH_MAX_LOCAL] = "/tmp/aos-baseline-state";
static char g_state_file[PATH_MAX_LOCAL];
static char g_ledger_file[PATH_MAX_LOCAL];
static int g_server_fd = -1;
static struct client g_clients[MAX_CLIENTS];
static uint64_t g_generation = 0;
static char g_theme_package[VAL_MAX] = "default";
static volatile sig_atomic_t g_stop = 0;

static void die(const char *fmt, ...)
{
    va_list ap;
    va_start(ap, fmt);
    vfprintf(stderr, fmt, ap);
    va_end(ap);
    fputc('\n', stderr);
    exit(1);
}

static void on_signal(int sig)
{
    (void)sig;
    g_stop = 1;
}

static void json_escape(const char *in, char *out, size_t outsz)
{
    size_t o = 0;
    for (const unsigned char *p = (const unsigned char *)in; *p && o + 6 < outsz; p++) {
        switch (*p) {
        case '"':  memcpy(out + o, "\\\"", 2); o += 2; break;
        case '\\': memcpy(out + o, "\\\\", 2); o += 2; break;
        case '\n': memcpy(out + o, "\\n", 2);  o += 2; break;
        case '\r': memcpy(out + o, "\\r", 2);  o += 2; break;
        case '\t': memcpy(out + o, "\\t", 2);  o += 2; break;
        default:   out[o++] = (char)*p; break;
        }
    }
    out[o] = '\0';
}

static void send_line(struct client *c, const char *fmt, ...)
{
    char line[LINE_MAX];
    va_list ap;
    va_start(ap, fmt);
    int n = vsnprintf(line, sizeof(line), fmt, ap);
    va_end(ap);
    if (n < 0 || (size_t)n >= sizeof(line)) {
        return;
    }
    ssize_t w = write(c->fd, line, (size_t)n);
    (void)w; /* short writes are acceptable for this prototype's small lines */
}

static void broadcast(const char *fmt, ...)
{
    char line[LINE_MAX];
    va_list ap;
    va_start(ap, fmt);
    int n = vsnprintf(line, sizeof(line), fmt, ap);
    va_end(ap);
    if (n < 0 || (size_t)n >= sizeof(line)) {
        return;
    }
    for (size_t i = 0; i < MAX_CLIENTS; i++) {
        if (g_clients[i].used && g_clients[i].subscribed) {
            ssize_t w = write(g_clients[i].fd, line, (size_t)n);
            (void)w;
        }
    }
}

static void load_state(void)
{
    FILE *f = fopen(g_state_file, "r");
    if (f) {
        char line[LINE_MAX];
        while (fgets(line, sizeof(line), f)) {
            char value[VAL_MAX] = {0};
            if (sscanf(line, "theme.package = \"%511[^\"]\"", value) == 1) {
                snprintf(g_theme_package, sizeof(g_theme_package), "%s", value);
            }
        }
        fclose(f);
    }

    /* generation is the number of committed ledger entries */
    f = fopen(g_ledger_file, "r");
    if (f) {
        char line[LINE_MAX];
        while (fgets(line, sizeof(line), f)) {
            if (line[0] != '\0' && line[0] != '\n') {
                g_generation++;
            }
        }
        fclose(f);
    }
}

static int write_state_atomic(void)
{
    char tmp[PATH_MAX_LOCAL];
    snprintf(tmp, sizeof(tmp), "%.*s.tmp", (int)(sizeof(tmp) - 5), g_state_file);
    FILE *f = fopen(tmp, "w");
    if (!f) {
        return -1;
    }
    fprintf(f, "# AOS baseline prototype state (intent document)\n");
    fprintf(f, "theme.package = \"%s\"\n", g_theme_package);
    if (fclose(f) != 0) {
        return -1;
    }
    if (rename(tmp, g_state_file) != 0) {
        return -1;
    }
    return 0;
}

static int append_ledger(const char *actor, const char *path,
                         const char *old_value, const char *new_value,
                         const char *reason)
{
    char a[VAL_MAX], p[VAL_MAX], o[VAL_MAX], n[VAL_MAX], r[VAL_MAX];
    json_escape(actor, a, sizeof(a));
    json_escape(path, p, sizeof(p));
    json_escape(old_value, o, sizeof(o));
    json_escape(new_value, n, sizeof(n));
    json_escape(reason, r, sizeof(r));

    int fd = open(g_ledger_file, O_WRONLY | O_CREAT | O_APPEND, 0600);
    if (fd < 0) {
        return -1;
    }
    char line[LINE_MAX];
    int len = snprintf(line, sizeof(line),
                       "{\"generation\":%llu,\"actor\":\"%s\",\"path\":\"%s\","
                       "\"old\":\"%s\",\"new\":\"%s\",\"reason\":\"%s\"}\n",
                       (unsigned long long)g_generation, a, p, o, n, r);
    if (len < 0 || (size_t)len >= sizeof(line)) {
        close(fd);
        return -1;
    }
    ssize_t w = write(fd, line, (size_t)len);
    int ok = (w == (ssize_t)len) ? 0 : -1;
    if (fsync(fd) != 0) {
        ok = -1;
    }
    close(fd);
    return ok;
}

static void handle_line(struct client *c, char *line)
{
    char *save = NULL;
    char *cmd = strtok_r(line, "\t", &save);
    if (!cmd) {
        return;
    }

    if (strcmp(cmd, "Ping") == 0) {
        send_line(c, "Event|Pong\n");
        return;
    }
    if (strcmp(cmd, "Subscribe") == 0) {
        c->subscribed = true;
        send_line(c, "Event|Subscribed\n");
        return;
    }
    if (strcmp(cmd, "WillGet") == 0) {
        send_line(c, "Event|WillSnapshot|%llu|theme.package|%s\n",
                  (unsigned long long)g_generation, g_theme_package);
        return;
    }
    if (strcmp(cmd, "WillPatch") != 0) {
        send_line(c, "Event|Error|unknown command\n");
        return;
    }

    char *request_id = strtok_r(NULL, "\t", &save);
    char *actor = strtok_r(NULL, "\t", &save);
    char *path = strtok_r(NULL, "\t", &save);
    char *new_value = strtok_r(NULL, "\t", &save);
    char *reason = strtok_r(NULL, "\t", &save);
    if (!request_id || !actor || !path || !new_value || !reason) {
        send_line(c, "Event|WillApplied|%s|0|%llu|malformed WillPatch\n",
                  request_id ? request_id : "?", (unsigned long long)g_generation);
        return;
    }

    /* WillPath allowlist: the skeleton only owns theme.package.
     * /usr, kernel and service fields are rejected by construction. */
    if (strcmp(path, "theme.package") != 0 ||
        strlen(new_value) == 0 || strlen(new_value) >= VAL_MAX) {
        send_line(c, "Event|WillApplied|%s|0|%llu|path not allowed\n",
                  request_id, (unsigned long long)g_generation);
        return;
    }

    char old_value[VAL_MAX];
    snprintf(old_value, sizeof(old_value), "%s", g_theme_package);

    g_generation++;
    snprintf(g_theme_package, sizeof(g_theme_package), "%s", new_value);

    if (write_state_atomic() != 0 || append_ledger(actor, path, old_value, new_value, reason) != 0) {
        send_line(c, "Event|WillApplied|%s|0|%llu|persist failed\n",
                  request_id, (unsigned long long)g_generation);
        return;
    }

    broadcast("Event|WillChanged|%llu|%s|%s|%s\n",
              (unsigned long long)g_generation, actor, path, reason);
    send_line(c, "Event|WillApplied|%s|1|%llu|\n",
              request_id, (unsigned long long)g_generation);
}

static void handle_client_data(struct client *c)
{
    char buf[LINE_MAX];
    ssize_t n = read(c->fd, buf, sizeof(buf));
    if (n <= 0) {
        close(c->fd);
        c->used = false;
        return;
    }
    for (ssize_t i = 0; i < n; i++) {
        if (buf[i] == '\n') {
            char line[LINE_MAX];
            if (c->len < sizeof(line)) {
                memcpy(line, c->buf, c->len);
                line[c->len] = '\0';
                handle_line(c, line);
            }
            c->len = 0;
        } else if (c->len < sizeof(c->buf) - 1) {
            c->buf[c->len++] = buf[i];
        } else {
            c->len = 0; /* oversized line: drop it */
        }
    }
}

static void serve(void)
{
    struct pollfd pfds[MAX_CLIENTS + 1];
    while (!g_stop) {
        size_t count = 0;
        pfds[count].fd = g_server_fd;
        pfds[count].events = POLLIN;
        count++;
        for (size_t i = 0; i < MAX_CLIENTS; i++) {
            if (g_clients[i].used) {
                pfds[count].fd = g_clients[i].fd;
                pfds[count].events = POLLIN;
                count++;
            }
        }

        int rc = poll(pfds, count, 200);
        if (rc < 0) {
            if (errno == EINTR) {
                continue;
            }
            die("poll failed: %s", strerror(errno));
        }
        if (rc == 0) {
            continue;
        }
        if (pfds[0].revents & POLLIN) {
            int fd = accept(g_server_fd, NULL, NULL);
            if (fd >= 0) {
                size_t slot = MAX_CLIENTS;
                for (size_t i = 0; i < MAX_CLIENTS; i++) {
                    if (!g_clients[i].used) {
                        slot = i;
                        break;
                    }
                }
                if (slot == MAX_CLIENTS) {
                    close(fd);
                } else {
                    g_clients[slot].fd = fd;
                    g_clients[slot].len = 0;
                    g_clients[slot].subscribed = false;
                    g_clients[slot].used = true;
                }
            }
        }
        size_t idx = 1;
        for (size_t i = 0; i < MAX_CLIENTS; i++) {
            if (g_clients[i].used) {
                if (pfds[idx].revents & (POLLIN | POLLHUP | POLLERR)) {
                    handle_client_data(&g_clients[i]);
                }
                idx++;
            }
        }
    }
}

static void setup_socket(void)
{
    unlink(g_socket_path);
    g_server_fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (g_server_fd < 0) {
        die("socket failed: %s", strerror(errno));
    }
    struct sockaddr_un addr;
    memset(&addr, 0, sizeof(addr));
    addr.sun_family = AF_UNIX;
    if (strlen(g_socket_path) >= sizeof(addr.sun_path)) {
        die("socket path too long");
    }
    snprintf(addr.sun_path, sizeof(addr.sun_path), "%s", g_socket_path);
    if (bind(g_server_fd, (struct sockaddr *)&addr, sizeof(addr)) != 0) {
        die("bind %s failed: %s", g_socket_path, strerror(errno));
    }
    if (listen(g_server_fd, 16) != 0) {
        die("listen failed: %s", strerror(errno));
    }
}

static void usage(void)
{
    fprintf(stderr,
            "usage: aos-baseline [--socket PATH] [--state-dir DIR]\n"
            "defaults: socket=%s state-dir=%s\n"
            "env: AOS_SOCKET, AOS_STATE_DIR\n",
            g_socket_path, g_state_dir);
}

int main(int argc, char **argv)
{
    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "--socket") == 0 && i + 1 < argc) {
            snprintf(g_socket_path, sizeof(g_socket_path), "%s", argv[++i]);
        } else if (strcmp(argv[i], "--state-dir") == 0 && i + 1 < argc) {
            snprintf(g_state_dir, sizeof(g_state_dir), "%s", argv[++i]);
        } else if (strcmp(argv[i], "--help") == 0) {
            usage();
            return 0;
        } else {
            usage();
            return 2;
        }
    }
    const char *env = getenv("AOS_SOCKET");
    if (env && *env) {
        snprintf(g_socket_path, sizeof(g_socket_path), "%s", env);
    }
    env = getenv("AOS_STATE_DIR");
    if (env && *env) {
        snprintf(g_state_dir, sizeof(g_state_dir), "%s", env);
    }

    if (mkdir(g_state_dir, 0700) != 0 && errno != EEXIST) {
        die("mkdir %s failed: %s", g_state_dir, strerror(errno));
    }
    snprintf(g_state_file, sizeof(g_state_file), "%.*s/state.toml",
             (int)(sizeof(g_state_file) - 12), g_state_dir);
    snprintf(g_ledger_file, sizeof(g_ledger_file), "%.*s/will.jsonl",
             (int)(sizeof(g_ledger_file) - 12), g_state_dir);

    signal(SIGPIPE, SIG_IGN);
    signal(SIGINT, on_signal);
    signal(SIGTERM, on_signal);

    load_state();
    setup_socket();
    fprintf(stderr, "aos-baseline ready: socket=%s state=%s generation=%llu\n",
            g_socket_path, g_state_dir, (unsigned long long)g_generation);

    serve();

    close(g_server_fd);
    unlink(g_socket_path);
    fprintf(stderr, "aos-baseline stopped\n");
    return 0;
}
