/*
 * aos-notify-d — AOS notify 出箱投递守护（包 E，G6/G8）
 *
 * 以 <goal-dir>/caps/notify.outbox.seen 字节游标读取 <goal-dir>/notify.jsonl，
 * 仅处理 channel=phone-lan 的行；向 caps/notify-lan.json 指定的授权端点发
 * HTTP/1.0 POST JSON（5s 超时、仅接受 2xx、不执行对端返回内容）。
 * 失败最多 3 次尝试后置 dead 并追加 <goal-dir>/dead.jsonl；成功/死亡均写
 * <goal-dir>/delivery.jsonl 并向 will 账本记 notify.delivery.<delivery_id>。
 *
 * 用法：
 *   aos-notify-d [--state-dir DIR] [--once] [--daemon] [--interval S]
 *                [--core-sock PATH]
 *   --state-dir 为 goal 目录（默认 /var/lib/aos/goal）。
 *
 * 本文件只依赖 libc（严格链 cross2 GCC 15.2.0 + sysroot-p6 编译）。
 */

#define _GNU_SOURCE
#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <netinet/in.h>
#include <signal.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/select.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <sys/types.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>

#define ND_LINE_MAX       1024
#define ND_PATH_MAX       600
#define ND_ID_MAX         64
#define ND_RULE_MAX       48
#define ND_MSG_MAX        256
#define ND_VALUE_MAX      255
#define ND_MAX_DELIVERIES 4096
#define ND_TIMEOUT_SEC    5
#define ND_MAX_ATTEMPTS   3
#define ND_DEFAULT_DIR    "/var/lib/aos/goal"
#define ND_DEFAULT_CORE_SOCK "/run/aos/aos-core.sock"

struct endpoint {
    char host[96];
    int port;
    char path[160];
    char token[128];
    int valid;
    char reason[128];
};

static volatile sig_atomic_t g_stop = 0;
static char g_core_sock[256] = ND_DEFAULT_CORE_SOCK;

static void on_signal(int sig)
{
    (void)sig;
    g_stop = 1;
}

static void die(const char *fmt, ...)
{
    va_list ap;
    va_start(ap, fmt);
    fprintf(stderr, "NOTIFY_D_FAIL: ");
    vfprintf(stderr, fmt, ap);
    fprintf(stderr, "\n");
    va_end(ap);
    exit(2);
}

static long long now_epoch(void)
{
    return (long long)time(NULL);
}

static char *trim_ws(char *s)
{
    size_t n;
    while (*s == ' ' || *s == '\t') s++;
    n = strlen(s);
    while (n > 0 && (s[n - 1] == ' ' || s[n - 1] == '\t' ||
                     s[n - 1] == '\n' || s[n - 1] == '\r')) s[--n] = '\0';
    return s;
}

static void json_escape(const char *in, char *out, size_t cap)
{
    size_t o = 0;
    const unsigned char *p = (const unsigned char *)in;
    if (cap == 0) return;
    for (; *p && o + 6 < cap; p++) {
        switch (*p) {
        case '"':  out[o++] = '\\'; out[o++] = '"'; break;
        case '\\': out[o++] = '\\'; out[o++] = '\\'; break;
        case '\n': out[o++] = '\\'; out[o++] = 'n'; break;
        case '\r': out[o++] = '\\'; out[o++] = 'r'; break;
        case '\t': out[o++] = '\\'; out[o++] = 't'; break;
        default:
            if (*p < 0x20) {
                o += (size_t)snprintf(out + o, cap - o, "\\u%04x", *p);
            } else {
                out[o++] = (char)*p;
            }
        }
    }
    out[o] = '\0';
}

static int json_get_str(const char *line, const char *key, char *out, size_t cap)
{
    char pat[64];
    const char *p;
    size_t o = 0;
    if (cap == 0) return 0;
    snprintf(pat, sizeof(pat), "\"%s\"", key);
    p = strstr(line, pat);
    if (p == NULL) return 0;
    p += strlen(pat);
    while (*p == ' ' || *p == '\t') p++;
    if (*p != ':') return 0;
    p++;
    while (*p == ' ' || *p == '\t') p++;
    if (*p != '"') return 0;
    p++;
    while (*p && *p != '"' && o + 1 < cap) {
        if (*p == '\\' && p[1]) {
            p++;
            switch (*p) {
            case 'n': out[o++] = '\n'; break;
            case 'r': out[o++] = '\r'; break;
            case 't': out[o++] = '\t'; break;
            default:  out[o++] = *p; break;
            }
            p++;
        } else {
            out[o++] = *p++;
        }
    }
    out[o] = '\0';
    return 1;
}

static int json_get_ll(const char *line, const char *key, long long *out)
{
    char pat[64];
    const char *p;
    char *end = NULL;
    snprintf(pat, sizeof(pat), "\"%s\"", key);
    p = strstr(line, pat);
    if (p == NULL) return 0;
    p += strlen(pat);
    while (*p == ' ' || *p == '\t') p++;
    if (*p != ':') return 0;
    p++;
    while (*p == ' ' || *p == '\t') p++;
    errno = 0;
    *out = strtoll(p, &end, 10);
    return end != p;
}

static void sanitize_one_line(const char *in, char *out, size_t cap, size_t max_bytes)
{
    size_t o = 0;
    const unsigned char *p = (const unsigned char *)in;
    if (cap == 0) return;
    while (*p != '\0' && o + 1 < cap && o < max_bytes) {
        unsigned char c = *p;
        out[o++] = (c == '\t' || c == '\n' || c == '\r' || c < 0x20) ? ' ' : (char)c;
        p++;
    }
    out[o] = '\0';
}

static void cap_path_suffix(const char *cap, char *out, size_t capsz)
{
    size_t o = 0;
    for (const unsigned char *p = (const unsigned char *)cap;
         *p && o + 1 < capsz && o < 48u; p++) {
        unsigned char c = *p;
        int ok = (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
                 (c >= '0' && c <= '9') || c == '-' || c == '_' || c == '.';
        out[o++] = ok ? (char)c : '_';
    }
    out[o] = '\0';
    if (o == 0) snprintf(out, capsz, "unnamed");
}

static int mkdir_p(const char *path)
{
    char tmp[ND_PATH_MAX];
    size_t len;
    if (path == NULL || path[0] == '\0') return -1;
    len = strlen(path);
    if (len >= sizeof(tmp)) return -1;
    memcpy(tmp, path, len + 1);
    while (len > 1 && tmp[len - 1] == '/') tmp[--len] = '\0';
    for (char *p = tmp + 1; *p; p++) {
        if (*p == '/') {
            *p = '\0';
            if (mkdir(tmp, 0755) != 0 && errno != EEXIST) return -1;
            *p = '/';
        }
    }
    if (mkdir(tmp, 0755) != 0 && errno != EEXIST) return -1;
    return 0;
}

static int write_file_atomic(const char *path, const char *data)
{
    char tmp[ND_PATH_MAX + 16];
    FILE *f;
    if (snprintf(tmp, sizeof(tmp), "%s.tmp", path) >= (int)sizeof(tmp)) return -1;
    f = fopen(tmp, "w");
    if (f == NULL) return -1;
    if (fputs(data, f) == EOF || fflush(f) != 0) { fclose(f); unlink(tmp); return -1; }
    if (fclose(f) != 0) { unlink(tmp); return -1; }
    if (rename(tmp, path) != 0) { unlink(tmp); return -1; }
    return 0;
}

static int append_line(const char *path, const char *line)
{
    FILE *f = fopen(path, "a");
    if (f == NULL) return -1;
    if (fputs(line, f) == EOF || fputc('\n', f) == EOF) { fclose(f); return -1; }
    return fclose(f) == 0 ? 0 : -1;
}

static const char *opt_val(int argc, char **argv, const char *name, const char *def)
{
    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], name) == 0 && i + 1 < argc) return argv[i + 1];
    }
    return def;
}

/* ---------- 端点校验（与 aos-caps 相同的回环/私网白名单） ---------- */

static void split_list(const char *csv, char out[][128], int max, int *n_out)
{
    char buf[1024];
    char *p;
    int n = 0;
    snprintf(buf, sizeof(buf), "%s", csv ? csv : "");
    p = strtok(buf, ", \t");
    while (p != NULL && n < max) {
        snprintf(out[n++], 128, "%s", p);
        p = strtok(NULL, ", \t");
    }
    *n_out = n;
}

static int parse_ipv4(const char *s, int o[4])
{
    char buf[64], *tok, *save = NULL;
    int i = 0;
    snprintf(buf, sizeof(buf), "%s", s);
    tok = strtok_r(buf, ".", &save);
    while (tok != NULL && i < 4) {
        char *end = NULL;
        long v = strtol(tok, &end, 10);
        if (end == tok || *end != '\0' || v < 0 || v > 255) return 0;
        o[i++] = (int)v;
        tok = strtok_r(NULL, ".", &save);
    }
    return i == 4;
}

static int host_allowed(char allow[][128], int n_allow, const char *host, int port)
{
    int o[4], i;
    if (strcmp(host, "127.0.0.1") == 0 || strcmp(host, "::1") == 0) return 1;
    if (!parse_ipv4(host, o)) return 0;
    if (!(o[0] == 10 ||
          (o[0] == 172 && o[1] >= 16 && o[1] <= 31) ||
          (o[0] == 192 && o[1] == 168))) return 0; /* 禁止公网地址 */
    for (i = 0; i < n_allow; i++) {
        const char *e = allow[i];
        char ehost[96];
        int eport = -1;
        const char *colon = strrchr(e, ':');
        if (colon != NULL) {
            snprintf(ehost, sizeof(ehost), "%.*s", (int)(colon - e), e);
            eport = atoi(colon + 1);
            if (eport < 1 || eport > 65535) continue;
        } else {
            snprintf(ehost, sizeof(ehost), "%s", e);
        }
        if (strcmp(ehost, host) == 0 && (eport == -1 || eport == port)) return 1;
    }
    return 0;
}

static int path_ok(const char *path)
{
    size_t n = 0;
    if (path == NULL || path[0] != '/') return 0;
    for (const unsigned char *p = (const unsigned char *)path; *p; p++, n++) {
        unsigned char c = *p;
        int ok = (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
                 (c >= '0' && c <= '9') || c == '/' || c == '.' || c == '_' || c == '-';
        if (!ok || n >= 128u) return 0;
    }
    return 1;
}

static void endpoint_load(const char *goal_dir, const char *caps_dir, struct endpoint *ep)
{
    char path[ND_PATH_MAX], line[ND_LINE_MAX];
    char allow[8][128];
    int n_allow = 0;
    long long port = 0;
    FILE *f;
    memset(ep, 0, sizeof(*ep));
    snprintf(ep->reason, sizeof(ep->reason), "config missing");
    snprintf(path, sizeof(path), "%s/policy.conf", goal_dir);
    f = fopen(path, "r");
    if (f != NULL) {
        while (fgets(line, sizeof(line), f) != NULL) {
            char *eq = strchr(line, '=');
            if (eq == NULL) continue;
            *eq = '\0';
            if (strcmp(trim_ws(line), "notify_lan_allow") == 0) {
                split_list(trim_ws(eq + 1), allow, 8, &n_allow);
            }
        }
        fclose(f);
    }
    snprintf(path, sizeof(path), "%s/notify-lan.json", caps_dir);
    f = fopen(path, "r");
    if (f == NULL) return;
    line[0] = '\0';
    if (fgets(line, sizeof(line), f) == NULL) { fclose(f); return; }
    fclose(f);
    if (!json_get_str(line, "host", ep->host, sizeof(ep->host)) || ep->host[0] == '\0') {
        snprintf(ep->reason, sizeof(ep->reason), "missing host");
        return;
    }
    if (!json_get_ll(line, "port", &port) || port < 1 || port > 65535) {
        snprintf(ep->reason, sizeof(ep->reason), "invalid port");
        return;
    }
    ep->port = (int)port;
    if (!json_get_str(line, "path", ep->path, sizeof(ep->path)) || ep->path[0] == '\0')
        snprintf(ep->path, sizeof(ep->path), "/notify");
    (void)json_get_str(line, "token", ep->token, sizeof(ep->token));
    sanitize_one_line(ep->token, ep->token, sizeof(ep->token), 127u);
    if (!path_ok(ep->path)) {
        snprintf(ep->reason, sizeof(ep->reason), "invalid path");
        return;
    }
    if (!host_allowed(allow, n_allow, ep->host, ep->port)) {
        snprintf(ep->reason, sizeof(ep->reason), "endpoint not allowed");
        return;
    }
    ep->valid = 1;
    snprintf(ep->reason, sizeof(ep->reason), "%s:%d%s", ep->host, ep->port, ep->path);
}

/* ---------- will 账本审计（与 aos-goald.c will_note 同协议） ---------- */

static int will_note(const char *actor, const char *path,
                     const char *new_value, const char *reason)
{
    int fd;
    struct sockaddr_un addr;
    struct timeval tv;
    char line[1024], val[ND_VALUE_MAX + 1], rsn[ND_VALUE_MAX + 1], act[64];
    char reqid[64], resp[512];
    ssize_t got = 0;
    static unsigned long seq = 0;
    char *bar;
    if (g_core_sock[0] == '\0') return 0;
    if (strlen(g_core_sock) >= sizeof(addr.sun_path)) return -1;
    sanitize_one_line(new_value, val, sizeof(val), ND_VALUE_MAX);
    sanitize_one_line(reason, rsn, sizeof(rsn), ND_VALUE_MAX);
    sanitize_one_line(actor, act, sizeof(act), 40u);
    if (val[0] == '\0') snprintf(val, sizeof(val), "-");
    if (rsn[0] == '\0') snprintf(rsn, sizeof(rsn), "notify-d");
    if (act[0] == '\0') snprintf(act, sizeof(act), "system");
    seq++;
    snprintf(reqid, sizeof(reqid), "ndlv-%ld-%lu", (long)getpid(), seq);
    fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0) return -1;
    tv.tv_sec = 2;
    tv.tv_usec = 0;
    setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
    setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, sizeof(tv));
    memset(&addr, 0, sizeof(addr));
    addr.sun_family = AF_UNIX;
    memcpy(addr.sun_path, g_core_sock, strlen(g_core_sock) + 1u);
    if (connect(fd, (struct sockaddr *)&addr, (socklen_t)sizeof(addr)) != 0) {
        close(fd);
        return -1;
    }
    snprintf(line, sizeof(line), "WillPatch\t%s\t%s\t%s\t%s\t%s\n",
             reqid, act, path, val, rsn);
    if (send(fd, line, strlen(line), 0) != (ssize_t)strlen(line)) { close(fd); return -1; }
    while (got + 1 < (ssize_t)sizeof(resp)) {
        ssize_t n = recv(fd, resp + got, sizeof(resp) - 1u - (size_t)got, 0);
        if (n <= 0) break;
        got += n;
        resp[got] = '\0';
        if (strchr(resp, '\n') != NULL) break;
    }
    close(fd);
    resp[got] = '\0';
    if (strncmp(resp, "Event|WillApplied|", 18u) != 0) return -1;
    bar = strchr(resp + 18u, '|');
    if (bar == NULL) return -1;
    if (bar[1] != '1' || bar[2] != '|') return -1;
    return 0;
}

/* ---------- HTTP/1.0 POST ---------- */

/* 返回 HTTP 状态码（仅 2xx 视为成功）；网络错误/超时/非 2xx 返回 0 或实际状态码。 */
static int http_post_json(const struct endpoint *ep, const char *delivery_id,
                          const char *rule, const char *message, long long ts)
{
    int fd, flags, rc, http_status = 0;
    struct sockaddr_in addr;
    struct sockaddr_in6 addr6;
    struct sockaddr *sa;
    socklen_t salen;
    fd_set wfds;
    struct timeval tv;
    char body[ND_MSG_MAX * 2 + 256], req[ND_MSG_MAX * 2 + 1024];
    char ed[ND_ID_MAX * 2], er[ND_RULE_MAX * 2], em[ND_MSG_MAX * 2];
    char tok_hdr[200], resp[512];
    ssize_t sent = 0, got = 0;
    const char *p;

    json_escape(delivery_id, ed, sizeof(ed));
    json_escape(rule, er, sizeof(er));
    json_escape(message, em, sizeof(em));
    snprintf(body, sizeof(body),
             "{\"delivery_id\":\"%s\",\"rule\":\"%s\",\"message\":\"%s\",\"ts\":%lld}",
             ed, er, em, ts);
    if (ep->token[0] != '\0')
        snprintf(tok_hdr, sizeof(tok_hdr), "X-AOS-Token: %s\r\n", ep->token);
    else
        tok_hdr[0] = '\0';
    snprintf(req, sizeof(req),
             "POST %s HTTP/1.0\r\n"
             "Host: %s:%d\r\n"
             "Content-Type: application/json\r\n"
             "Content-Length: %zu\r\n"
             "X-AOS-Delivery-Id: %s\r\n"
             "%s"
             "Connection: close\r\n"
             "\r\n"
             "%s",
             ep->path, ep->host, ep->port, strlen(body), delivery_id,
             tok_hdr, body);

    if (strcmp(ep->host, "::1") == 0) {
        memset(&addr6, 0, sizeof(addr6));
        addr6.sin6_family = AF_INET6;
        addr6.sin6_port = htons((uint16_t)ep->port);
        addr6.sin6_addr = in6addr_loopback;
        sa = (struct sockaddr *)&addr6;
        salen = sizeof(addr6);
        fd = socket(AF_INET6, SOCK_STREAM, 0);
    } else {
        memset(&addr, 0, sizeof(addr));
        addr.sin_family = AF_INET;
        addr.sin_port = htons((uint16_t)ep->port);
        addr.sin_addr.s_addr = inet_addr(ep->host);
        if (addr.sin_addr.s_addr == INADDR_NONE &&
            strcmp(ep->host, "127.0.0.1") != 0) return 0;
        if (strcmp(ep->host, "127.0.0.1") == 0)
            addr.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        sa = (struct sockaddr *)&addr;
        salen = sizeof(addr);
        fd = socket(AF_INET, SOCK_STREAM, 0);
    }
    if (fd < 0) return 0;
    tv.tv_sec = ND_TIMEOUT_SEC;
    tv.tv_usec = 0;
    setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
    setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, sizeof(tv));
    flags = fcntl(fd, F_GETFL, 0);
    (void)fcntl(fd, F_SETFL, flags | O_NONBLOCK);
    rc = connect(fd, sa, salen);
    if (rc != 0 && errno == EINPROGRESS) {
        FD_ZERO(&wfds);
        FD_SET(fd, &wfds);
        tv.tv_sec = ND_TIMEOUT_SEC;
        tv.tv_usec = 0;
        rc = select(fd + 1, NULL, &wfds, NULL, &tv);
        if (rc <= 0) { close(fd); return 0; }
        {
            int soerr = 0;
            socklen_t sl = sizeof(soerr);
            if (getsockopt(fd, SOL_SOCKET, SO_ERROR, &soerr, &sl) != 0 || soerr != 0) {
                close(fd);
                return 0;
            }
        }
    } else if (rc != 0) {
        close(fd);
        return 0;
    }
    (void)fcntl(fd, F_SETFL, flags);
    p = req;
    while (*p != '\0') {
        ssize_t n = send(fd, p, strlen(p), 0);
        if (n <= 0) { close(fd); return 0; }
        p += n;
        sent += n;
        if (sent > (ssize_t)sizeof(req) * 2) { close(fd); return 0; }
    }
    /* 只读响应头第一行判断状态码，绝不解析/执行对端返回内容 */
    got = recv(fd, resp, sizeof(resp) - 1u, 0);
    close(fd);
    if (got > 0) {
        char *sp;
        resp[got] = '\0';
        if (strncmp(resp, "HTTP/", 5) == 0 && (sp = strchr(resp + 5, ' ')) != NULL) {
            http_status = atoi(sp + 1);
        }
    }
    return http_status;
}

/* ---------- 去重与投递轮次 ---------- */

static int seen_has(char (*ids)[ND_ID_MAX], int n, const char *id)
{
    int i;
    for (i = 0; i < n; i++) {
        if (strcmp(ids[i], id) == 0) return 1;
    }
    return 0;
}

static int seen_load(const char *goal_dir, char (*ids)[ND_ID_MAX], int max)
{
    char path[ND_PATH_MAX], line[ND_LINE_MAX], id[ND_ID_MAX];
    FILE *f;
    int n = 0;
    snprintf(path, sizeof(path), "%s/delivery.jsonl", goal_dir);
    f = fopen(path, "r");
    if (f == NULL) return 0;
    while (fgets(line, sizeof(line), f) != NULL && n < max) {
        if (json_get_str(line, "delivery_id", id, sizeof(id)) && id[0] != '\0') {
            if (!seen_has(ids, n, id)) snprintf(ids[n++], ND_ID_MAX, "%s", id);
        }
    }
    fclose(f);
    return n;
}

static void delivery_record(const char *goal_dir, const char *delivery_id,
                            const char *channel, const char *status, int attempts,
                            int http_status, const char *rule)
{
    char path[ND_PATH_MAX], line[ND_LINE_MAX * 2];
    char ed[ND_ID_MAX * 2], er[ND_RULE_MAX * 2], ec[16];
    json_escape(delivery_id, ed, sizeof(ed));
    json_escape(rule, er, sizeof(er));
    json_escape(channel, ec, sizeof(ec));
    snprintf(line, sizeof(line),
             "{\"delivery_id\":\"%s\",\"channel\":\"%s\",\"status\":\"%s\","
             "\"attempts\":%d,\"http_status\":%d,\"ts\":%lld,\"rule\":\"%s\"}",
             ed, ec, status, attempts, http_status, now_epoch(), er);
    snprintf(path, sizeof(path), "%s/delivery.jsonl", goal_dir);
    (void)append_line(path, line);
}

static void dead_record(const char *goal_dir, const char *delivery_id,
                        const char *rule, const char *message, int attempts,
                        int http_status, const char *reason)
{
    char path[ND_PATH_MAX], line[ND_LINE_MAX * 3];
    char ed[ND_ID_MAX * 2], er[ND_RULE_MAX * 2], em[ND_MSG_MAX * 2], ere[128 * 2];
    json_escape(delivery_id, ed, sizeof(ed));
    json_escape(rule, er, sizeof(er));
    json_escape(message, em, sizeof(em));
    json_escape(reason, ere, sizeof(ere));
    snprintf(line, sizeof(line),
             "{\"ts\":%lld,\"delivery_id\":\"%s\",\"channel\":\"phone-lan\","
             "\"rule\":\"%s\",\"message\":\"%s\",\"attempts\":%d,\"http_status\":%d,\"reason\":\"%s\"}",
             now_epoch(), ed, er, em, attempts, http_status, ere);
    snprintf(path, sizeof(path), "%s/dead.jsonl", goal_dir);
    (void)append_line(path, line);
}

static void process_line(const char *goal_dir, const char *caps_dir,
                         const char *line, char (*ids)[ND_ID_MAX], int *n_ids)
{
    char channel[24], delivery_id[ND_ID_MAX], rule[ND_RULE_MAX], message[ND_MSG_MAX];
    char wpath[96], wnew[ND_VALUE_MAX + 1], suffix[48], clean_reason[128];
    struct endpoint ep;
    long long ts = 0;
    int attempt, http_status = 0, ok = 0;

    channel[0] = '\0';
    (void)json_get_str(line, "channel", channel, sizeof(channel));
    if (strcmp(channel, "phone-lan") != 0) return; /* 仅处理手机 LAN 通道 */
    if (!json_get_str(line, "delivery_id", delivery_id, sizeof(delivery_id)) ||
        delivery_id[0] == '\0') return;
    if (seen_has(ids, *n_ids, delivery_id)) return; /* 重启/重复行幂等 */
    rule[0] = '\0';
    message[0] = '\0';
    /* notify.jsonl 的规则字段为 id，兼容显式 rule 字段 */
    if (!json_get_str(line, "id", rule, sizeof(rule)))
        (void)json_get_str(line, "rule", rule, sizeof(rule));
    (void)json_get_str(line, "message", message, sizeof(message));
    if (!json_get_ll(line, "ts", &ts)) ts = now_epoch();

    for (attempt = 1; attempt <= ND_MAX_ATTEMPTS; attempt++) {
        endpoint_load(goal_dir, caps_dir, &ep);
        if (!ep.valid) {
            http_status = 0;
            snprintf(clean_reason, sizeof(clean_reason), "%s", ep.reason);
        } else {
            http_status = http_post_json(&ep, delivery_id, rule, message, ts);
            snprintf(clean_reason, sizeof(clean_reason),
                     http_status >= 200 && http_status < 300 ? "delivered" : "http failed");
        }
        if (http_status >= 200 && http_status < 300) { ok = 1; break; }
        if (attempt < ND_MAX_ATTEMPTS) {
            struct timespec tsleep = {0, 100L * 1000L * 1000L * attempt};
            (void)nanosleep(&tsleep, NULL);
        }
    }
    if (attempt > ND_MAX_ATTEMPTS) attempt = ND_MAX_ATTEMPTS; /* 循环尾自增回正 */
    delivery_record(goal_dir, delivery_id, "phone-lan",
                    ok ? "delivered" : "dead", attempt, http_status, rule);
    if (!ok) {
        dead_record(goal_dir, delivery_id, rule, message, attempt, http_status, clean_reason);
    }
    if (*n_ids < ND_MAX_DELIVERIES) {
        snprintf(ids[(*n_ids)++], ND_ID_MAX, "%s", delivery_id);
    }
    cap_path_suffix(delivery_id, suffix, sizeof(suffix));
    snprintf(wpath, sizeof(wpath), "notify.delivery.%s", suffix);
    snprintf(wnew, sizeof(wnew), "status=%s attempts=%d http_status=%d rule=%s",
             ok ? "delivered" : "dead", attempt, http_status, rule);
    if (will_note("system", wpath, wnew, clean_reason) != 0) {
        fprintf(stderr, "NOTIFY_WILL_WARN path=%s core=%s unavailable\n",
                wpath, g_core_sock);
    }
    printf("NOTIFY_%s delivery_id=%s status=%s attempts=%d http_status=%d\n",
           ok ? "DELIVERED" : "DEAD", delivery_id, ok ? "delivered" : "dead",
           attempt, http_status);
    fflush(stdout);
}

static int notify_round(const char *goal_dir, const char *caps_dir,
                        char (*ids)[ND_ID_MAX], int *n_ids)
{
    char notify[ND_PATH_MAX], cursor[ND_PATH_MAX], line[ND_LINE_MAX], offstr[64];
    struct stat st;
    FILE *f;
    long off = 0, noff;
    size_t l;

    snprintf(notify, sizeof(notify), "%s/notify.jsonl", goal_dir);
    snprintf(cursor, sizeof(cursor), "%s/notify.outbox.seen", caps_dir);
    f = fopen(cursor, "r");
    if (f != NULL) {
        offstr[0] = '\0';
        if (fgets(offstr, sizeof(offstr), f) != NULL) off = atol(offstr);
        fclose(f);
    }
    f = fopen(notify, "rb");
    if (f == NULL) return 0;
    if (stat(notify, &st) == 0 && off > st.st_size) off = 0; /* 轮转后自头重扫，靠 delivery_id 去重 */
    if (fseek(f, off, SEEK_SET) != 0) { fclose(f); return 0; }
    noff = off;
    while (fgets(line, sizeof(line), f) != NULL) {
        l = strlen(line);
        if (l == 0 || line[l - 1] != '\n') break; /* 末尾半行：等下一轮 */
        noff = ftell(f);
        if (noff < 0) break;
        process_line(goal_dir, caps_dir, line, ids, n_ids);
    }
    fclose(f);
    if (noff > off) {
        snprintf(offstr, sizeof(offstr), "%ld\n", noff);
        if (write_file_atomic(cursor, offstr) != 0) {
            fprintf(stderr, "NOTIFY_WARN reason=cursor-io path=%s\n", cursor);
        }
    }
    return 0;
}

static void usage(void)
{
    fprintf(stderr,
            "usage: aos-notify-d [--state-dir DIR] [--once] [--daemon] [--interval S] [--core-sock PATH]\n"
            "env: AOS_CAPS_CORE_SOCKET, AOS_GOALD_CORE_SOCKET, AOS_CAPS_LEDGER=0\n");
}

int main(int argc, char **argv)
{
    char goal_dir[ND_PATH_MAX], caps_dir[ND_PATH_MAX];
    const char *sd = opt_val(argc, argv, "--state-dir", ND_DEFAULT_DIR);
    const char *cs, *cse;
    long long interval = 2;
    int once = opt_val(argc, argv, "--once", NULL) != NULL ||
               opt_val(argc, argv, "--daemon", NULL) == NULL;
    char (*ids)[ND_ID_MAX];
    int n_ids;

    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "--help") == 0 || strcmp(argv[i], "-h") == 0) {
            usage();
            return 0;
        }
    }
    if (strlen(sd) >= sizeof(goal_dir) - 16u) die("state dir too long");
    snprintf(goal_dir, sizeof(goal_dir), "%s", sd);
    snprintf(caps_dir, sizeof(caps_dir), "%s/caps", goal_dir);
    cs = opt_val(argc, argv, "--core-sock", NULL);
    cse = getenv("AOS_CAPS_CORE_SOCKET");
    if (cse == NULL) cse = getenv("AOS_GOALD_CORE_SOCKET");
    if (cs != NULL) snprintf(g_core_sock, sizeof(g_core_sock), "%s", cs);
    else if (cse != NULL) snprintf(g_core_sock, sizeof(g_core_sock), "%s", cse);
    if (getenv("AOS_CAPS_LEDGER") != NULL &&
        strcmp(getenv("AOS_CAPS_LEDGER"), "0") == 0) g_core_sock[0] = '\0';
    interval = atoll(opt_val(argc, argv, "--interval", "2"));
    if (interval < 1) interval = 1;

    ids = (char (*)[ND_ID_MAX])calloc(ND_MAX_DELIVERIES, ND_ID_MAX);
    if (ids == NULL) die("out of memory");
    n_ids = seen_load(goal_dir, ids, ND_MAX_DELIVERIES);
    if (mkdir_p(caps_dir) != 0) {
        free(ids);
        die("cannot create caps dir %s", caps_dir);
    }
    if (once) {
        (void)notify_round(goal_dir, caps_dir, ids, &n_ids);
        printf("NOTIFY_ONCE_DONE dir=%s seen=%d\n", goal_dir, n_ids);
        free(ids);
        return 0;
    }
    signal(SIGINT, on_signal);
    signal(SIGTERM, on_signal);
    printf("NOTIFY_D_READY pid=%ld interval=%lld dir=%s\n",
           (long)getpid(), interval, goal_dir);
    fflush(stdout);
    while (!g_stop) {
        (void)notify_round(goal_dir, caps_dir, ids, &n_ids);
        {
            struct timespec ts = {0, 100L * 1000L * 1000L};
            long long waited = 0;
            while (!g_stop && waited < interval * 1000) {
                (void)nanosleep(&ts, NULL);
                waited += 100;
            }
        }
    }
    printf("NOTIFY_D_STOPPED\n");
    free(ids);
    return 0;
}
