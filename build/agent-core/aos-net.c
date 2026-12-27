/*
 * aos-net — AOS 联网取数与网页阅读 CLI（包 H1）
 *
 * 用法：
 *   aos-net [--state-dir DIR] [--core-sock PATH] fetch --url URL [--actor A] [--rule R]
 *           [--out FILE] [--max-bytes N] [--timeout S]
 *   aos-net [--state-dir DIR] [--core-sock PATH] read  --url URL [--actor A] [--rule R]
 *           [--out FILE] [--max-bytes N] [--timeout S]
 *
 * 语义（fail-closed）：
 *   * 执行前读 <caps_dir>/leases.jsonl，要求存在租约 cap == 本子命令能力 且 rule == --rule；
 *     fetch 需要 net.fetch，read 需要 web.read（read 内部 GET 由同一份 web.read 租约覆盖）。
 *     无租约：stderr `NET_DENY reason=no-lease cap=<cap> rule=<rule> actor=<actor>`，退出码 3。
 *   * 仅 http://（https:// 或重定向到 https → NET_ERR reason=tls-unsupported，退出 4）。
 *   * 数据走 stdout（或 --out 文件），状态/错误走 stderr：
 *       成功：NET_FETCH ok=1 status=200 bytes=N truncated=0 ms=N
 *             NET_READ  ok=1 status=200 bytes=N chars=N truncated=0 title_bytes=N ms=N host=H
 *       失败：NET_ERR reason=<slug> ...（退出码 4）
 *   * 每次结束经 will 账本写一条审计（<cap>.ok|deny|err），AOS_NET_LEDGER=0 可关。
 *
 * 默认值：--state-dir → env AOS_GOALD_STATE_DIR → /var/lib/aos/goal
 *         --core-sock → env AOS_CORE_SOCK → /run/aos/aos-core.sock
 *         --actor desktop   --rule web   --max-bytes 2097152   --timeout 10
 *
 * 本文件只依赖 libc（严格链 cross2 GCC 15.2.0 + sysroot-p6 编译），自包含。
 */

#define _GNU_SOURCE
#include <arpa/inet.h>
#include <ctype.h>
#include <errno.h>
#include <fcntl.h>
#include <netdb.h>
#include <netinet/in.h>
#include <poll.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <sys/types.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>

#define NET_PATH_MAX       600
#define NET_URL_MAX        4096
#define NET_HOST_MAX       256
#define NET_REQHDR_MAX     131072
#define NET_VALUE_MAX      255
#define NET_DEFAULT_STATE  "/var/lib/aos/goal"
#define NET_DEFAULT_SOCK   "/run/aos/aos-core.sock"
#define NET_DEFAULT_MAX    2097152ULL
#define NET_HARD_MAX       (64ULL * 1024ULL * 1024ULL)
#define NET_READ_TEXT_MAX  (1024ULL * 1024ULL)
#define NET_CONNECT_MS     5000
#define NET_REDIRECT_MAX   3

/* ---------- 基础工具 ---------- */

static long long now_ms(void)
{
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts) != 0) return 0;
    return (long long)ts.tv_sec * 1000LL + (long long)(ts.tv_nsec / 1000000LL);
}

static long long rem_ms(long long deadline)
{
    long long r = deadline - now_ms();
    return r > 0 ? r : 0;
}

static void die_usage(const char *msg)
{
    fprintf(stderr, "NET_FAIL: %s\n", msg);
    exit(2);
}

/* 字段清洗：保留 [A-Za-z0-9._:-]，其余替换为 '_'；截断到 max 字节 */
static void clean_field(const char *in, char *out, size_t cap, size_t max)
{
    size_t o = 0;
    if (cap == 0) return;
    if (in == NULL) in = "";
    for (const unsigned char *p = (const unsigned char *)in; *p && o + 1 < cap && o < max; p++) {
        unsigned char c = *p;
        int ok = (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
                 (c >= '0' && c <= '9') || c == '.' || c == '_' || c == '-' || c == ':';
        out[o++] = ok ? (char)c : '_';
    }
    out[o] = '\0';
    if (o == 0) snprintf(out, cap, "-");
}

static int name_ok(const char *s, size_t max)
{
    size_t n = 0;
    if (s == NULL || s[0] == '\0') return 0;
    for (const unsigned char *p = (const unsigned char *)s; *p; p++, n++) {
        unsigned char c = *p;
        int ok = (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
                 (c >= '0' && c <= '9') || c == '.' || c == '_' || c == '-';
        if (!ok || n >= max) return 0;
    }
    return 1;
}

static int mkdir_p(const char *path)
{
    char tmp[NET_PATH_MAX];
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

static int write_file_atomic(const char *path, const char *data, size_t len)
{
    char tmp[NET_PATH_MAX + 16];
    char dir[NET_PATH_MAX];
    FILE *f;
    const char *slash;
    if (snprintf(tmp, sizeof(tmp), "%s.tmp", path) >= (int)sizeof(tmp)) return -1;
    slash = strrchr(path, '/');
    if (slash != NULL && slash != path) {
        size_t dl = (size_t)(slash - path);
        if (dl >= sizeof(dir)) return -1;
        memcpy(dir, path, dl);
        dir[dl] = '\0';
        (void)mkdir_p(dir);
    }
    f = fopen(tmp, "wb");
    if (f == NULL) return -1;
    if (len > 0 && fwrite(data, 1, len, f) != len) { fclose(f); unlink(tmp); return -1; }
    if (fflush(f) != 0) { fclose(f); unlink(tmp); return -1; }
    if (fclose(f) != 0) { unlink(tmp); return -1; }
    if (rename(tmp, path) != 0) { unlink(tmp); return -1; }
    return 0;
}

/* ---------- will 账本审计（与 aos-caps.c will_note 同协议） ---------- */

static char g_core_sock[300] = NET_DEFAULT_SOCK;

static int will_note(const char *actor, const char *path,
                     const char *new_value, const char *reason)
{
    int fd;
    struct sockaddr_un addr;
    struct timeval tv;
    char line[1024], val[NET_VALUE_MAX + 1], rsn[64], act[64];
    char reqid[64], resp[512];
    ssize_t got = 0;
    static unsigned long seq = 0;
    char *bar;
    if (g_core_sock[0] == '\0') return 0;
    if (strlen(g_core_sock) >= sizeof(addr.sun_path)) return -1;
    snprintf(val, sizeof(val), "%s", new_value ? new_value : "");
    if (val[0] == '\0') snprintf(val, sizeof(val), "-");
    clean_field(reason ? reason : "", rsn, sizeof(rsn), 48u);
    clean_field(actor ? actor : "", act, sizeof(act), 40u);
    seq++;
    snprintf(reqid, sizeof(reqid), "net-%ld-%lu", (long)getpid(), seq);
    fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0) return -1;
    tv.tv_sec = 1;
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

/* 写一条审计：path = <cap>.<kind>，value 一行摘要（≤240B，不含 tab/换行） */
static void audit(const char *cap, const char *kind, const char *actor, const char *rule,
                  const char *host, int status, unsigned long long bytes, int truncated,
                  long long ms, const char *reason)
{
    char path[96], value[NET_VALUE_MAX + 1];
    char ca[40], cr[56], ch[72], cre[40];
    const char *rs = "";
    clean_field(actor, ca, sizeof(ca), 31u);
    clean_field(rule, cr, sizeof(cr), 47u);
    clean_field(host ? host : "-", ch, sizeof(ch), 63u);
    if (reason != NULL && reason[0] != '\0') {
        clean_field(reason, cre, sizeof(cre), 31u);
        rs = cre;
    }
    snprintf(path, sizeof(path), "%s.%s", cap, kind);
    if (reason != NULL && reason[0] != '\0') {
        snprintf(value, sizeof(value),
                 "actor=%s rule=%s host=%s status=%d bytes=%llu truncated=%d ms=%lld reason=%s",
                 ca, cr, ch, status, bytes, truncated ? 1 : 0, ms, rs);
    } else {
        snprintf(value, sizeof(value),
                 "actor=%s rule=%s host=%s status=%d bytes=%llu truncated=%d ms=%lld",
                 ca, cr, ch, status, bytes, truncated ? 1 : 0, ms);
    }
    value[240] = '\0';
    if (will_note(actor, path, value, "aos-net") != 0) {
        fprintf(stderr, "NET_WARN ledger=off path=%s\n", path);
    }
}

/* ---------- 租约校验（fail-closed） ---------- */

static int lease_present(const char *caps_dir, const char *cap, const char *rule)
{
    char path[NET_PATH_MAX], line[1024];
    FILE *f;
    int found = 0;
    if (snprintf(path, sizeof(path), "%s/leases.jsonl", caps_dir) >= (int)sizeof(path)) return 0;
    f = fopen(path, "r");
    if (f == NULL) return 0;
    while (fgets(line, sizeof(line), f) != NULL) {
        char *fields[10];
        int count = 0, i;
        size_t l = strlen(line);
        while (l > 0 && (line[l - 1] == '\n' || line[l - 1] == '\r')) line[--l] = '\0';
        if (l == 0) continue;
        fields[count++] = line;
        for (i = 0; line[i] != '\0' && count < 10; i++) {
            if (line[i] == '\t') { line[i] = '\0'; fields[count++] = line + i + 1; }
        }
        if (count < 8 || strcmp(fields[0], "cap") != 0 || strcmp(fields[2], "rule") != 0 ||
            strcmp(fields[4], "actor") != 0 || strcmp(fields[6], "granted") != 0) continue;
        if (strcmp(fields[1], cap) == 0 && strcmp(fields[3], rule) == 0) { found = 1; break; }
    }
    fclose(f);
    return found;
}

/* ---------- URL 解析 ---------- */

struct url {
    char host[NET_HOST_MAX];
    int port;
    char path[NET_URL_MAX + 8];
    char authority[NET_HOST_MAX + 16]; /* Host 头值 */
    char origin[NET_HOST_MAX + 32];    /* http://authority */
};

/* 返回 0 成功；-1 bad-url；-2 tls-unsupported */
static int parse_url(const char *s, struct url *u)
{
    size_t len, alen;
    const char *p, *auth_end, *rest;
    const char *colon = NULL;
    memset(u, 0, sizeof(*u));
    if (s == NULL) return -1;
    len = strlen(s);
    if (len == 0 || len > NET_URL_MAX) return -1;
    for (size_t i = 0; i < len; i++) {
        unsigned char c = (unsigned char)s[i];
        if (c <= 0x20 || c == 0x7f) return -1;
    }
    if (strncasecmp(s, "https://", 8) == 0) return -2;
    if (strncasecmp(s, "http://", 7) != 0) return -1;
    p = s + 7;
    auth_end = p;
    while (*auth_end && *auth_end != '/' && *auth_end != '?' && *auth_end != '#') auth_end++;
    alen = (size_t)(auth_end - p);
    if (alen == 0 || alen >= NET_HOST_MAX) return -1;
    for (size_t i = 0; i < alen; i++) {
        if (p[i] == '@') return -1; /* 拒绝 user[:pass]@（绝不回显 URL） */
    }
    if (p[0] == '[') {
        const char *rb = memchr(p, ']', alen);
        size_t hl;
        if (rb == NULL) return -1;
        hl = (size_t)(rb - p - 1);
        if (hl == 0 || hl >= NET_HOST_MAX - 2) return -1;
        for (size_t i = 0; i < hl; i++) {
            unsigned char c = (unsigned char)p[1 + i];
            if (!isxdigit(c) && c != ':' && c != '.') return -1;
        }
        memcpy(u->host, p + 1, hl);
        u->host[hl] = '\0';
        if (rb + 1 < p + alen) {
            if (rb[1] != ':') return -1;
            colon = rb + 1;
        }
    } else {
        const char *c2 = memchr(p, ':', alen);
        size_t hl = alen;
        if (c2 != NULL) {
            if (memchr(c2 + 1, ':', (size_t)(p + alen - c2 - 1)) != NULL) return -1; /* 裸 IPv6 拒绝 */
            colon = c2;
            hl = (size_t)(c2 - p);
        }
        if (hl == 0 || hl >= NET_HOST_MAX) return -1;
        for (size_t i = 0; i < hl; i++) {
            unsigned char c = (unsigned char)p[i];
            if (!isalnum(c) && c != '-' && c != '.') return -1;
        }
        memcpy(u->host, p, hl);
        u->host[hl] = '\0';
    }
    u->port = 80;
    if (colon != NULL) {
        const char *d = colon + 1;
        long v = 0;
        int nd = 0;
        while (d < p + alen) {
            if (!isdigit((unsigned char)*d) || nd >= 5) return -1;
            v = v * 10 + (*d - '0');
            d++;
            nd++;
        }
        if (nd == 0 || v < 1 || v > 65535) return -1;
        u->port = (int)v;
    }
    rest = auth_end;
    if (*rest == '\0' || *rest == '#') {
        snprintf(u->path, sizeof(u->path), "/");
    } else if (*rest == '?') {
        snprintf(u->path, sizeof(u->path), "/%.*s", (int)(len - (size_t)(rest - s)),
                 rest);
    } else {
        size_t pl = 0;
        while (rest[pl] && rest[pl] != '#') pl++;
        if (pl >= sizeof(u->path)) return -1;
        memcpy(u->path, rest, pl);
        u->path[pl] = '\0';
    }
    if (u->port == 80) {
        snprintf(u->authority, sizeof(u->authority), "%s", u->host);
    } else {
        snprintf(u->authority, sizeof(u->authority), "%s:%d", u->host, u->port);
    }
    /* origin = scheme://authority 原样 */
    {
        size_t al = (size_t)(auth_end - p);
        if (al + 8 >= sizeof(u->origin)) return -1;
        memcpy(u->origin, "http://", 7);
        memcpy(u->origin + 7, p, al);
        u->origin[7 + al] = '\0';
    }
    return 0;
}

/* 解析重定向 Location：返回 0 成功（out=绝对 http URL），-2 tls，-1 bad-url */
static int resolve_location(const char *base_url, const char *loc, char *out, size_t cap)
{
    char l[NET_URL_MAX];
    size_t n = 0;
    const char *p = loc;
    while (*p == ' ' || *p == '\t') p++;
    while (*p && *p != ' ' && *p != '\t' && *p != '\r' && *p != '\n' && n + 1 < sizeof(l)) l[n++] = *p++;
    l[n] = '\0';
    if (n == 0) return -1;
    {
        char *hash = strchr(l, '#');
        if (hash != NULL) *hash = '\0';
    }
    if (strncasecmp(l, "https://", 8) == 0) return -2;
    if (strncasecmp(l, "http://", 7) == 0) {
        if (snprintf(out, cap, "%s", l) >= (int)cap) return -1;
        return 0;
    }
    if (l[0] == '/' && l[1] == '/') {
        if (snprintf(out, cap, "http:%s", l) >= (int)cap) return -1;
        return 0;
    }
    {
        /* base origin = up to third '/' (after scheme://) */
        const char *s = strstr(base_url, "://");
        const char *slash;
        size_t olen;
        if (s == NULL) return -1;
        slash = strchr(s + 3, '/');
        olen = slash ? (size_t)(slash - base_url) : strlen(base_url);
        if (l[0] == '/') {
            if (snprintf(out, cap, "%.*s%s", (int)olen, base_url, l) >= (int)cap) return -1;
            return 0;
        }
        /* 相对路径：base 目录 + l */
        {
            const char *base_path = slash ? slash : "/";
            const char *last = strrchr(base_path, '/');
            size_t dlen = last ? (size_t)(last - base_url + 1) : olen + 1;
            if (dlen + strlen(l) >= cap) return -1;
            if (slash == NULL) {
                if (snprintf(out, cap, "%.*s/%s", (int)olen, base_url, l) >= (int)cap) return -1;
            } else {
                memcpy(out, base_url, dlen);
                strcpy(out + dlen, l);
            }
            return 0;
        }
    }
}

/* ---------- HTTP 取数 ---------- */

struct http_result {
    char *body;          /* malloc 的响应体（最多 max_bytes 字节） */
    size_t len;
    int status;
    int truncated;
    char content_type[256];
    char final_host[NET_HOST_MAX];
    char final_url[NET_URL_MAX + 8];
};

/* 返回 0 成功；-1 失败，reason/detail 填 slug 与附加字段 */
static int http_fetch(const char *url_in, unsigned long long max_bytes, int timeout_s,
                      struct http_result *out, char *reason, size_t rcap, char *detail, size_t dcap)
{
    long long deadline = now_ms() + (long long)timeout_s * 1000LL;
    char cur[NET_URL_MAX + 8];
    struct url u;
    int hop;
    snprintf(cur, sizeof(cur), "%s", url_in);
    reason[0] = '\0';
    detail[0] = '\0';
    for (hop = 0; hop <= NET_REDIRECT_MAX; hop++) {
        int pr = parse_url(cur, &u);
        int fd = -1;
        struct addrinfo hints, *res = NULL, *ai;
        char portstr[8];
        char req[NET_URL_MAX + 512];
        int reqlen;
        char *hbuf = NULL;
        size_t hlen = 0, hcap = 0;
        char *hdr_end = NULL;
        int status = 0;
        long long content_length = -1;
        int chunked = 0, bad_encoding = 0;
        int redirect = 0;
        char location[NET_URL_MAX + 8];
        char ctype[256];
        long long connect_deadline;

        location[0] = '\0';
        ctype[0] = '\0';
        if (pr == -2) {
            snprintf(reason, rcap, "tls-unsupported");
            return -1;
        }
        if (pr != 0) {
            snprintf(reason, rcap, "bad-url");
            return -1;
        }
        /* 解析 + 连接 */
        snprintf(portstr, sizeof(portstr), "%d", u.port);
        memset(&hints, 0, sizeof(hints));
        hints.ai_family = AF_UNSPEC;
        hints.ai_socktype = SOCK_STREAM;
        if (getaddrinfo(u.host, portstr, &hints, &res) != 0 || res == NULL) {
            snprintf(reason, rcap, "resolve-failed");
            snprintf(detail, dcap, "host=%s", u.host);
            return -1;
        }
        connect_deadline = now_ms() + NET_CONNECT_MS;
        if (connect_deadline > deadline) connect_deadline = deadline;
        for (ai = res; ai != NULL; ai = ai->ai_next) {
            int flags, cr;
            long long cdl;
            fd = socket(ai->ai_family, ai->ai_socktype, ai->ai_protocol);
            if (fd < 0) continue;
            flags = fcntl(fd, F_GETFL, 0);
            if (flags < 0) flags = 0;
            (void)fcntl(fd, F_SETFL, flags | O_NONBLOCK);
            cr = connect(fd, ai->ai_addr, ai->ai_addrlen);
            if (cr != 0 && errno == EINPROGRESS) {
                cdl = now_ms() + NET_CONNECT_MS;
                if (cdl > deadline) cdl = deadline;
                for (;;) {
                    struct pollfd pfd;
                    int pp;
                    pfd.fd = fd;
                    pfd.events = POLLOUT;
                    pfd.revents = 0;
                    pp = poll(&pfd, 1, (int)rem_ms(cdl));
                    if (pp == 0) { errno = ETIMEDOUT; cr = -1; break; }
                    if (pp < 0) { if (errno == EINTR) continue; cr = -1; break; }
                    {
                        int soerr = 0;
                        socklen_t sl = sizeof(soerr);
                        getsockopt(fd, SOL_SOCKET, SO_ERROR, &soerr, &sl);
                        if (soerr != 0) { errno = soerr; cr = -1; } else cr = 0;
                    }
                    break;
                }
            }
            if (cr == 0) {
                int fl2 = fcntl(fd, F_GETFL, 0);
                if (fl2 >= 0) (void)fcntl(fd, F_SETFL, fl2 & ~O_NONBLOCK);
                break;
            }
            close(fd);
            fd = -1;
        }
        freeaddrinfo(res);
        if (fd < 0) {
            snprintf(reason, rcap, "connect-failed");
            snprintf(detail, dcap, "host=%s port=%d", u.host, u.port);
            return -1;
        }
        if (rem_ms(deadline) <= 0) {
            close(fd);
            snprintf(reason, rcap, "timeout");
            return -1;
        }
        /* 发送请求：GET <path> HTTP/1.0（不发 Accept-Encoding） */
        reqlen = snprintf(req, sizeof(req),
                          "GET %s HTTP/1.0\r\n"
                          "Host: %s\r\n"
                          "User-Agent: aos/1.0\r\n"
                          "Accept: text/html,text/plain;q=0.9,*/*;q=0.5\r\n"
                          "Connection: close\r\n\r\n",
                          u.path, u.authority);
        if (reqlen <= 0 || reqlen >= (int)sizeof(req)) {
            close(fd);
            snprintf(reason, rcap, "bad-url");
            return -1;
        }
        {
            int sent = 0;
            while (sent < reqlen) {
                ssize_t n = send(fd, req + sent, (size_t)(reqlen - sent), 0);
                if (n < 0) {
                    if (errno == EINTR) continue;
                    if (errno == EAGAIN || errno == EWOULDBLOCK) {
                        struct pollfd pfd;
                        int pp;
                        pfd.fd = fd;
                        pfd.events = POLLOUT;
                        pfd.revents = 0;
                        pp = poll(&pfd, 1, (int)rem_ms(deadline));
                        if (pp <= 0) { sent = -1; errno = (pp == 0) ? ETIMEDOUT : errno; break; }
                        continue;
                    }
                    sent = -1;
                    break;
                }
                sent += (int)n;
            }
            if (sent < 0) {
                close(fd);
                snprintf(reason, rcap, (errno == ETIMEDOUT) ? "timeout" : "connect-failed");
                return -1;
            }
        }
        /* 读响应头（直到 \r\n\r\n，上限 NET_REQHDR_MAX） */
        hcap = 8192;
        hbuf = malloc(hcap);
        if (hbuf == NULL) { close(fd); snprintf(reason, rcap, "bad-response"); return -1; }
        for (;;) {
            long long r = rem_ms(deadline);
            struct timeval tv;
            ssize_t n;
            if (r <= 0) { snprintf(reason, rcap, "timeout"); goto hop_fail; }
            tv.tv_sec = (time_t)(r / 1000);
            tv.tv_usec = (suseconds_t)((r % 1000) * 1000);
            setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
            if (hlen + 4096 > hcap) {
                size_t nc = hcap * 2;
                char *nb;
                if (nc > NET_REQHDR_MAX) {
                    /* 头部超过上限：若仍无空行则 bad-response */
                    snprintf(reason, rcap, "bad-response");
                    goto hop_fail;
                }
                nb = realloc(hbuf, nc);
                if (nb == NULL) { snprintf(reason, rcap, "bad-response"); goto hop_fail; }
                hbuf = nb;
                hcap = nc;
            }
            n = recv(fd, hbuf + hlen, hcap - hlen - 1, 0);
            if (n < 0) {
                if (errno == EINTR) continue;
                if (errno == EAGAIN || errno == EWOULDBLOCK) { snprintf(reason, rcap, "timeout"); goto hop_fail; }
                snprintf(reason, rcap, "bad-response");
                goto hop_fail;
            }
            if (n == 0) break;
            hlen += (size_t)n;
            hbuf[hlen] = '\0';
            hdr_end = strstr(hbuf, "\r\n\r\n");
            if (hdr_end == NULL) hdr_end = strstr(hbuf, "\n\n");
            if (hdr_end != NULL) break;
        }
        if (hdr_end == NULL) { snprintf(reason, rcap, "bad-response"); goto hop_fail; }
        {
            size_t sep_len = (hdr_end[0] == '\r') ? 4u : 2u;
            size_t hdr_len = (size_t)(hdr_end - hbuf) + sep_len;
            size_t body_off = hdr_len;
            /* 解析状态行 */
            char *eol = strstr(hbuf, "\r\n");
            char *eol2;
            if (eol == NULL) eol = strchr(hbuf, '\n');
            if (eol == NULL || strncmp(hbuf, "HTTP/", 5) != 0) {
                snprintf(reason, rcap, "bad-response");
                goto hop_fail;
            }
            eol2 = eol;
            if (eol[0] == '\r' && eol[1] == '\n') eol2 = eol + 2; else eol2 = eol + 1;
            {
                char *sp = memchr(hbuf, ' ', (size_t)(eol - hbuf));
                if (sp == NULL || sp + 4 > eol || !isdigit((unsigned char)sp[1]) ||
                    !isdigit((unsigned char)sp[2]) || !isdigit((unsigned char)sp[3])) {
                    snprintf(reason, rcap, "bad-response");
                    goto hop_fail;
                }
                status = (sp[1] - '0') * 100 + (sp[2] - '0') * 10 + (sp[3] - '0');
            }
            /* 解析头部行 */
            {
                char *ln = eol2;
                while (ln < hbuf + hdr_len) {
                    char *le = strstr(ln, "\r\n");
                    if (le == NULL || le >= hdr_end + sep_len) le = hdr_end;
                    if (le == ln) break;
                    {
                        char *colon = memchr(ln, ':', (size_t)(le - ln));
                        if (colon != NULL) {
                            size_t nlen = (size_t)(colon - ln);
                            const char *val = colon + 1;
                            size_t vlen = (size_t)(le - (colon + 1));
                            while (vlen > 0 && (*val == ' ' || *val == '\t')) { val++; vlen--; }
                            while (vlen > 0 && (val[vlen - 1] == ' ' || val[vlen - 1] == '\t')) vlen--;
                            if (nlen == 14 && strncasecmp(ln, "Content-Length", 14) == 0) {
                                char tmp[32];
                                size_t tl = vlen < sizeof(tmp) - 1 ? vlen : sizeof(tmp) - 1;
                                char *endp = NULL;
                                memcpy(tmp, val, tl);
                                tmp[tl] = '\0';
                                content_length = strtoll(tmp, &endp, 10);
                                if (endp == tmp || content_length < 0) content_length = -1;
                            } else if (nlen == 17 && strncasecmp(ln, "Transfer-Encoding", 17) == 0) {
                                char tmp[128];
                                size_t tl = vlen < sizeof(tmp) - 1 ? vlen : sizeof(tmp) - 1;
                                memcpy(tmp, val, tl);
                                tmp[tl] = '\0';
                                if (strcasestr(tmp, "chunked") != NULL) chunked = 1;
                            } else if (nlen == 16 && strncasecmp(ln, "Content-Encoding", 16) == 0) {
                                char tmp[128];
                                size_t tl = vlen < sizeof(tmp) - 1 ? vlen : sizeof(tmp) - 1;
                                memcpy(tmp, val, tl);
                                tmp[tl] = '\0';
                                if (tl > 0 && strcasecmp(tmp, "identity") != 0) bad_encoding = 1;
                            } else if (nlen == 8 && strncasecmp(ln, "Location", 8) == 0) {
                                size_t tl = vlen < sizeof(location) - 1 ? vlen : sizeof(location) - 1;
                                memcpy(location, val, tl);
                                location[tl] = '\0';
                            } else if (nlen == 12 && strncasecmp(ln, "Content-Type", 12) == 0) {
                                size_t tl = vlen < sizeof(ctype) - 1 ? vlen : sizeof(ctype) - 1;
                                memcpy(ctype, val, tl);
                                ctype[tl] = '\0';
                            }
                        }
                    }
                    if (le == hdr_end) break;
                    ln = le + 2;
                }
            }
            if (chunked) { snprintf(reason, rcap, "unsupported-chunked"); goto hop_fail; }
            if (bad_encoding) { snprintf(reason, rcap, "unsupported-encoding"); goto hop_fail; }
            if ((status == 301 || status == 302 || status == 303 || status == 307 || status == 308) &&
                location[0] != '\0') {
                redirect = 1;
                if (hop >= NET_REDIRECT_MAX) {
                    snprintf(reason, rcap, "redirect-loop");
                    goto hop_fail;
                }
                {
                    char next[NET_URL_MAX + 8];
                    int rr = resolve_location(cur, location, next, sizeof(next));
                    if (rr == -2) { snprintf(reason, rcap, "tls-unsupported"); goto hop_fail; }
                    if (rr != 0) { snprintf(reason, rcap, "bad-url"); goto hop_fail; }
                    snprintf(cur, sizeof(cur), "%s", next);
                }
            } else if (status < 200 || status > 299) {
                snprintf(reason, rcap, "bad-response");
                snprintf(detail, dcap, "status=%d host=%s", status, u.host);
                goto hop_fail;
            } else if (content_length > (long long)NET_HARD_MAX) {
                snprintf(reason, rcap, "too-large");
                snprintf(detail, dcap, "content_length=%lld host=%s", content_length, u.host);
                goto hop_fail;
            }
            if (!redirect) {
                /* 读响应体：hbuf[body_off..hlen) 已到部分，继续 recv 直到 EOF/Content-Length/max_bytes */
                size_t cap = (size_t)(max_bytes < NET_HARD_MAX ? max_bytes : NET_HARD_MAX);
                size_t blen = 0;
                int truncated = 0;
                char *body;
                size_t initial = hlen - body_off;
                if (content_length >= 0 && (unsigned long long)content_length < cap) cap = (size_t)content_length;
                body = malloc(cap + 1);
                if (body == NULL) { snprintf(reason, rcap, "bad-response"); goto hop_fail; }
                if (initial > 0) {
                    size_t take = initial < cap ? initial : cap;
                    memcpy(body, hbuf + body_off, take);
                    blen = take;
                    if (take < initial) truncated = 1;
                }
                while (!truncated) {
                    long long r;
                    struct timeval tv;
                    ssize_t n;
                    char tmp[65536];
                    if (content_length >= 0 && (long long)blen >= content_length) break;
                    if (blen >= cap) {
                        /* 探一个字节判断是否还有更多数据（truncated=1） */
                        if (content_length >= 0 && (long long)blen >= content_length) break;
                        r = rem_ms(deadline);
                        if (r <= 0) { snprintf(reason, rcap, "timeout"); free(body); goto hop_fail; }
                        tv.tv_sec = (time_t)(r / 1000);
                        tv.tv_usec = (suseconds_t)((r % 1000) * 1000);
                        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
                        n = recv(fd, tmp, 1, 0);
                        if (n > 0) truncated = 1;
                        else if (n < 0 && !(errno == EINTR || errno == EAGAIN || errno == EWOULDBLOCK)) {
                            truncated = 0;
                        }
                        break;
                    }
                    r = rem_ms(deadline);
                    if (r <= 0) { snprintf(reason, rcap, "timeout"); free(body); goto hop_fail; }
                    tv.tv_sec = (time_t)(r / 1000);
                    tv.tv_usec = (suseconds_t)((r % 1000) * 1000);
                    setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
                    {
                        size_t want = cap - blen;
                        if (want > sizeof(tmp)) want = sizeof(tmp);
                        n = recv(fd, tmp, want, 0);
                    }
                    if (n < 0) {
                        if (errno == EINTR) continue;
                        if (errno == EAGAIN || errno == EWOULDBLOCK) { snprintf(reason, rcap, "timeout"); free(body); goto hop_fail; }
                        snprintf(reason, rcap, "bad-response"); free(body); goto hop_fail;
                    }
                    if (n == 0) {
                        if (content_length >= 0 && (long long)blen < content_length) {
                            snprintf(reason, rcap, "bad-response");
                            snprintf(detail, dcap, "short-body host=%s", u.host);
                            free(body);
                            goto hop_fail;
                        }
                        break;
                    }
                    memcpy(body + blen, tmp, (size_t)n);
                    blen += (size_t)n;
                    if (content_length < 0 && blen == cap) {
                        /* 恰好读满：下轮探测是否还有更多 */
                        continue;
                    }
                }
                body[blen] = '\0';
                out->body = body;
                out->len = blen;
                out->status = status;
                out->truncated = truncated;
                snprintf(out->content_type, sizeof(out->content_type), "%s", ctype);
                snprintf(out->final_host, sizeof(out->final_host), "%s", u.host);
                snprintf(out->final_url, sizeof(out->final_url), "%s", cur);
                close(fd);
                free(hbuf);
                return 0;
            }
            /* 重定向：丢弃连接，跟下一跳 */
            close(fd);
            free(hbuf);
            fd = -1;
            hbuf = NULL;
            continue;
        }
    hop_fail:
        if (fd >= 0) close(fd);
        free(hbuf);
        return -1;
    }
    snprintf(reason, rcap, "redirect-loop");
    return -1;
}

/* ---------- 字符集 ---------- */

static void charset_extract_header(const char *ctype, char *out, size_t cap)
{
    const char *p;
    out[0] = '\0';
    if (ctype == NULL) return;
    p = strcasestr(ctype, "charset");
    if (p == NULL) return;
    p += 7;
    while (*p == ' ' || *p == '\t') p++;
    if (*p != '=') return;
    p++;
    while (*p == ' ' || *p == '\t') p++;
    if (*p == '"' || *p == '\'') p++;
    {
        size_t o = 0;
        while (*p && o + 1 < cap && (isalnum((unsigned char)*p) || *p == '-' || *p == '_' || *p == '.')) {
            out[o++] = (char)tolower((unsigned char)*p);
            p++;
        }
        out[o] = '\0';
    }
}

static void charset_extract_meta(const char *body, size_t len, char *out, size_t cap)
{
    size_t limit = len < 2048 ? len : 2048;
    char tmp[2049];
    const char *p;
    out[0] = '\0';
    memcpy(tmp, body, limit);
    tmp[limit] = '\0';
    p = strcasestr(tmp, "charset");
    if (p == NULL) return;
    p += 7;
    while (*p == ' ' || *p == '\t') p++;
    if (*p != '=') return;
    p++;
    while (*p == ' ' || *p == '\t') p++;
    if (*p == '"' || *p == '\'') p++;
    {
        size_t o = 0;
        while (*p && o + 1 < cap && (isalnum((unsigned char)*p) || *p == '-' || *p == '_' || *p == '.')) {
            out[o++] = (char)tolower((unsigned char)*p);
            p++;
        }
        out[o] = '\0';
    }
}

static int charset_supported(const char *cs)
{
    if (cs == NULL || cs[0] == '\0') return 1;
    return strcmp(cs, "utf-8") == 0 || strcmp(cs, "utf8") == 0 ||
           strcmp(cs, "us-ascii") == 0 || strcmp(cs, "ascii") == 0;
}

/* ---------- UTF-8 校验/清洗 ---------- */

static size_t utf8_seq_len(const unsigned char *p, size_t avail)
{
    unsigned char b = p[0];
    size_t len;
    unsigned long cp;
    if (b < 0x80) return 1;
    if ((b & 0xE0) == 0xC0) { len = 2; cp = b & 0x1F; if (cp < 2) return 0; }
    else if ((b & 0xF0) == 0xE0) { len = 3; cp = b & 0x0F; }
    else if ((b & 0xF8) == 0xF0) { len = 4; cp = b & 0x07; }
    else return 0;
    if (len > avail) return 0;
    for (size_t i = 1; i < len; i++) {
        if ((p[i] & 0xC0) != 0x80) return 0;
        cp = (cp << 6) | (p[i] & 0x3F);
    }
    if (len == 3 && cp < 0x800) return 0;
    if (len == 4 && (cp < 0x10000 || cp > 0x10FFFF)) return 0;
    if (cp >= 0xD800 && cp <= 0xDFFF) return 0;
    return len;
}

/* 非法 UTF-8 序列替换为 U+FFFD（EF BF BD）；返回 malloc 的新缓冲（*out_n 字节数） */
static char *utf8_sanitize(const char *in, size_t n, size_t *out_n)
{
    size_t cap = n * 3 + 16;
    char *out = malloc(cap);
    size_t o = 0;
    size_t i = 0;
    if (out == NULL) return NULL;
    while (i < n) {
        size_t sl = utf8_seq_len((const unsigned char *)in + i, n - i);
        if (sl == 0) {
            if (o + 3 >= cap) { char *nb = realloc(out, cap * 2 + 16); if (nb == NULL) { free(out); return NULL; } out = nb; cap = cap * 2 + 16; }
            out[o++] = (char)0xEF; out[o++] = (char)0xBF; out[o++] = (char)0xBD;
            i++;
        } else {
            if (o + sl >= cap) { char *nb = realloc(out, cap * 2 + 16); if (nb == NULL) { free(out); return NULL; } out = nb; cap = cap * 2 + 16; }
            memcpy(out + o, in + i, sl);
            o += sl;
            i += sl;
        }
    }
    out[o] = '\0';
    *out_n = o;
    return out;
}

/* ---------- HTML → 文本 ---------- */

struct sbuf {
    char *p;
    size_t n;
    size_t cap;
};

static int sb_grow(struct sbuf *b, size_t extra)
{
    size_t nc;
    char *np;
    if (b->n + extra + 1 <= b->cap) return 0;
    nc = b->cap ? b->cap * 2 : 256;
    while (nc < b->n + extra + 1) nc *= 2;
    np = realloc(b->p, nc);
    if (np == NULL) return -1;
    b->p = np;
    b->cap = nc;
    return 0;
}

static void sb_putc(struct sbuf *b, char c)
{
    if (sb_grow(b, 1) == 0) { b->p[b->n++] = c; b->p[b->n] = '\0'; }
}

static void sb_putn(struct sbuf *b, const char *s, size_t n)
{
    if (sb_grow(b, n) == 0) { memcpy(b->p + b->n, s, n); b->n += n; b->p[b->n] = '\0'; }
}

static size_t utf8_encode(unsigned long cp, char out[5])
{
    if (cp == 0 || cp > 0x10FFFF || (cp >= 0xD800 && cp <= 0xDFFF)) {
        out[0] = (char)0xEF; out[1] = (char)0xBF; out[2] = (char)0xBD;
        return 3;
    }
    if (cp < 0x80) { out[0] = (char)cp; return 1; }
    if (cp < 0x800) {
        out[0] = (char)(0xC0 | (cp >> 6));
        out[1] = (char)(0x80 | (cp & 0x3F));
        return 2;
    }
    if (cp < 0x10000) {
        out[0] = (char)(0xE0 | (cp >> 12));
        out[1] = (char)(0x80 | ((cp >> 6) & 0x3F));
        out[2] = (char)(0x80 | (cp & 0x3F));
        return 3;
    }
    out[0] = (char)(0xF0 | (cp >> 18));
    out[1] = (char)(0x80 | ((cp >> 12) & 0x3F));
    out[2] = (char)(0x80 | ((cp >> 6) & 0x3F));
    out[3] = (char)(0x80 | (cp & 0x3F));
    return 4;
}

/* 实体解码：成功返回编码后的字节数（写入 out[0..5]），失败返回 0 */
static size_t decode_entity(const char *s, size_t avail, char out[5])
{
    size_t semi = 0;
    if (avail < 3 || s[0] != '&') return 0;
    for (size_t i = 1; i < avail && i <= 12; i++) {
        if (s[i] == ';') { semi = i; break; }
    }
    if (semi == 0) return 0;
    {
        const char *nm = s + 1;
        size_t nl = semi - 1;
        if (nl >= 2 && nm[0] == '#') {
            unsigned long cp = 0;
            int nd = 0;
            if (nm[1] == 'x' || nm[1] == 'X') {
                for (size_t i = 2; i < nl; i++) {
                    unsigned char c = (unsigned char)nm[i];
                    if (!isxdigit(c)) return 0;
                    cp = cp * 16 + (unsigned long)(isdigit(c) ? c - '0' : (tolower(c) - 'a' + 10));
                    if (cp > 0x10FFFF) return 0;
                    nd++;
                }
            } else {
                for (size_t i = 1; i < nl; i++) {
                    if (!isdigit((unsigned char)nm[i])) return 0;
                    cp = cp * 10 + (unsigned long)(nm[i] - '0');
                    if (cp > 0x10FFFF) return 0;
                    nd++;
                }
            }
            if (nd == 0) return 0;
            return utf8_encode(cp, out);
        }
        if (nl == 3 && strncmp(nm, "amp", 3) == 0) { out[0] = '&'; return 1; }
        if (nl == 2 && strncmp(nm, "lt", 2) == 0) { out[0] = '<'; return 1; }
        if (nl == 2 && strncmp(nm, "gt", 2) == 0) { out[0] = '>'; return 1; }
        if (nl == 4 && strncmp(nm, "quot", 4) == 0) { out[0] = '"'; return 1; }
        if (nl == 4 && strncmp(nm, "apos", 4) == 0) { out[0] = '\''; return 1; }
        if (nl == 4 && strncmp(nm, "nbsp", 4) == 0) { out[0] = ' '; return 1; }
    }
    return 0;
}

struct html_ctx {
    struct sbuf title;
    struct sbuf body;
    int pending_nl;
    int pending_space;
    int has_content;
    int title_space;
    size_t body_cap;
    int truncated;
    int in_title;
};

static void body_text(struct html_ctx *c, const char *s, size_t n)
{
    size_t k, room;
    if (c->truncated || n == 0) return;
    if (c->body.n >= c->body_cap) { c->truncated = 1; return; }
    if (c->has_content) {
        if (c->pending_nl > 0) {
            int nl = c->pending_nl > 2 ? 2 : c->pending_nl;
            for (int i = 0; i < nl; i++) {
                if (c->body.n >= c->body_cap) { c->truncated = 1; return; }
                sb_putc(&c->body, '\n');
            }
        } else if (c->pending_space) {
            if (c->body.n >= c->body_cap) { c->truncated = 1; return; }
            sb_putc(&c->body, ' ');
        }
    }
    c->pending_nl = 0;
    c->pending_space = 0;
    room = c->body_cap - c->body.n;
    k = n < room ? n : room;
    if (k < n) {
        while (k > 0 && ((unsigned char)s[k] & 0xC0) == 0x80) k--;
        if (k == 0) { c->truncated = 1; return; }
        c->truncated = 1;
    }
    sb_putn(&c->body, s, k);
    c->has_content = 1;
}

static void body_space(struct html_ctx *c)
{
    if (c->has_content && c->pending_nl == 0) c->pending_space = 1;
}

static void body_newline(struct html_ctx *c)
{
    if (c->has_content) {
        if (c->pending_nl < 2) c->pending_nl++;
        c->pending_space = 0;
    }
}

static void title_text(struct html_ctx *c, const char *s, size_t n)
{
    if (c->title.n > 600) return;
    if (c->title_space && c->title.n > 0) {
        sb_putc(&c->title, ' ');
    }
    c->title_space = 0;
    sb_putn(&c->title, s, n);
}

static int is_block_tag(const char *name)
{
    static const char *const blocks[] = {
        "br", "p", "div", "li", "h1", "h2", "h3", "h4", "h5", "h6", "tr",
        "section", "article", "header", "footer", "title", "table", "ul", "ol",
        "pre", "blockquote", NULL
    };
    for (int i = 0; blocks[i] != NULL; i++) {
        if (strcmp(name, blocks[i]) == 0) return 1;
    }
    return 0;
}

static int is_skip_tag(const char *name)
{
    return strcmp(name, "script") == 0 || strcmp(name, "style") == 0 ||
           strcmp(name, "noscript") == 0;
}

/* 在 [pos, n) 中找 `</name`（大小写不敏感）；返回 '>' 之后的位置，找不到返回 n */
static size_t skip_until_close(const char *h, size_t n, size_t pos, const char *name)
{
    size_t nl = strlen(name);
    for (size_t i = pos; i + 2 + nl <= n; i++) {
        if (h[i] == '<' && h[i + 1] == '/') {
            if (strncasecmp(h + i + 2, name, nl) == 0) {
                size_t j = i + 2 + nl;
                if (j >= n || h[j] == '>' || h[j] == ' ' || h[j] == '\t' || h[j] == '\r' || h[j] == '\n' || h[j] == '/') {
                    while (j < n && h[j] != '>') j++;
                    return j < n ? j + 1 : n;
                }
            }
        }
    }
    return n;
}

/* 解析一个标签（i 指向 '<' 之后）。返回 '>' 之后的位置，并在 name 写入小写标签名。 */
static size_t parse_tag(const char *h, size_t n, size_t i, char *name, size_t ncap, int *closing)
{
    size_t o = 0;
    *closing = 0;
    if (i < n && h[i] == '/') { *closing = 1; i++; }
    while (i < n && (isalnum((unsigned char)h[i]) || h[i] == '-' || h[i] == ':')) {
        if (o + 1 < ncap) name[o++] = (char)tolower((unsigned char)h[i]);
        i++;
    }
    name[o] = '\0';
    {
        char quote = 0;
        while (i < n) {
            char ch = h[i];
            if (quote != 0) {
                if (ch == quote) quote = 0;
            } else if (ch == '"' || ch == '\'') {
                quote = ch;
            } else if (ch == '>') {
                return i + 1;
            }
            i++;
        }
    }
    return n;
}

/* 返回 malloc 的 title/body（UTF-8），*out_truncated 置截断标志 */
static void html_to_text(const char *h, size_t n, size_t body_cap,
                         char **out_title, char **out_body, int *out_truncated)
{
    struct html_ctx c;
    size_t i = 0;
    memset(&c, 0, sizeof(c));
    c.body_cap = body_cap;
    while (i < n) {
        if (c.in_title) {
            if (h[i] == '<') {
                int closing = 0;
                char name[24];
                size_t j = parse_tag(h, n, i + 1, name, sizeof(name), &closing);
                if (closing && strcmp(name, "title") == 0) {
                    c.in_title = 0;
                    body_newline(&c);
                }
                i = j;
            } else if (h[i] == '&') {
                char ent[5];
                size_t el = decode_entity(h + i, n - i, ent);
                if (el > 0) {
                    if (el == 1 && ent[0] == ' ') c.title_space = 1;
                    else title_text(&c, ent, el);
                    i++;
                    while (i < n && h[i] != ';') i++;
                    i++;
                } else {
                    title_text(&c, "&", 1);
                    i++;
                }
            } else if (isspace((unsigned char)h[i])) {
                if (c.title.n > 0) c.title_space = 1;
                i++;
            } else {
                size_t j = i;
                while (j < n && h[j] != '<' && h[j] != '&' && !isspace((unsigned char)h[j])) j++;
                title_text(&c, h + i, j - i);
                i = j;
            }
            continue;
        }
        if (h[i] == '<') {
            if (i + 3 < n && h[i + 1] == '!' && h[i + 2] == '-' && h[i + 3] == '-') {
                const char *end = NULL;
                for (size_t j = i + 4; j + 2 < n; j++) {
                    if (h[j] == '-' && h[j + 1] == '-' && h[j + 2] == '>') { end = h + j; break; }
                }
                if (end == NULL) break; /* 未闭合注释：EOF 即结束 */
                i = (size_t)(end - h) + 3;
                continue;
            }
            if (i + 1 < n && (isalpha((unsigned char)h[i + 1]) || h[i + 1] == '/' || h[i + 1] == '!' || h[i + 1] == '?')) {
                if (h[i + 1] == '!' || h[i + 1] == '?') {
                    /* <!DOCTYPE ...> 或 <?...?>：跳到 '>' */
                    size_t j = i + 2;
                    while (j < n && h[j] != '>') j++;
                    i = j < n ? j + 1 : n;
                    continue;
                }
                {
                    int closing = 0;
                    char name[24];
                    size_t j = parse_tag(h, n, i + 1, name, sizeof(name), &closing);
                    if (name[0] == '\0') { /* 不是真标签：按字面 '<' 处理 */
                        body_text(&c, "<", 1);
                        i++;
                        continue;
                    }
                    if (!closing && is_skip_tag(name)) {
                        j = skip_until_close(h, n, j, name);
                        i = j;
                        continue;
                    }
                    if (strcmp(name, "title") == 0) {
                        if (closing) body_newline(&c);
                        else c.in_title = 1;
                        i = j;
                        continue;
                    }
                    if (is_block_tag(name)) body_newline(&c);
                    i = j;
                    continue;
                }
            }
            body_text(&c, "<", 1);
            i++;
            continue;
        }
        if (h[i] == '&') {
            char ent[5];
            size_t el = decode_entity(h + i, n - i, ent);
            if (el > 0) {
                if (el == 1 && ent[0] == ' ') body_space(&c);
                else body_text(&c, ent, el);
                i++;
                while (i < n && h[i] != ';') i++;
                i++;
            } else {
                body_text(&c, "&", 1);
                i++;
            }
            continue;
        }
        if (isspace((unsigned char)h[i])) {
            body_space(&c);
            i++;
            continue;
        }
        {
            size_t j = i;
            while (j < n && h[j] != '<' && h[j] != '&' && !isspace((unsigned char)h[j])) j++;
            body_text(&c, h + i, j - i);
            i = j;
        }
    }
    /* 收尾：去 title 尾空白（标题最长 200 字节，截断于 UTF-8 边界） */
    while (c.title.n > 0 && c.title.p[c.title.n - 1] == ' ') c.title.n--;
    if (c.title.p != NULL) c.title.p[c.title.n] = '\0';
    if (c.title.n > 200) {
        size_t k = 200;
        while (k > 0 && ((unsigned char)c.title.p[k] & 0xC0) == 0x80) k--;
        c.title.n = k;
        c.title.p[k] = '\0';
    }
    *out_truncated = c.truncated;
    *out_title = c.title.p;
    *out_body = c.body.p;
}

/* ---------- 主流程 ---------- */

static void usage(void)
{
    fprintf(stderr,
            "usage:\n"
            "  aos-net [--state-dir DIR] [--core-sock PATH] fetch --url URL [--actor A] [--rule R] [--out FILE] [--max-bytes N] [--timeout S]\n"
            "  aos-net [--state-dir DIR] [--core-sock PATH] read  --url URL [--actor A] [--rule R] [--out FILE] [--max-bytes N] [--timeout S]\n");
}

int main(int argc, char **argv)
{
    const char *cmd = NULL;
    const char *state_dir = NULL, *core_sock = NULL, *url = NULL, *actor = "desktop";
    const char *rule = "web", *out_file = NULL;
    unsigned long long max_bytes = NET_DEFAULT_MAX;
    int timeout_s = 10;
    char caps_dir[NET_PATH_MAX], goal_dir[NET_PATH_MAX];
    char cap[16];
    int is_fetch;
    long long t0 = now_ms();
    char host_s[NET_HOST_MAX];
    char san_actor[40], san_rule[56];
    int rc = 0;

    for (int i = 1; i < argc; i++) {
        const char *a = argv[i];
        if (strcmp(a, "--state-dir") == 0 && i + 1 < argc) { state_dir = argv[++i]; }
        else if (strcmp(a, "--core-sock") == 0 && i + 1 < argc) { core_sock = argv[++i]; }
        else if (strcmp(a, "--url") == 0 && i + 1 < argc) { url = argv[++i]; }
        else if (strcmp(a, "--actor") == 0 && i + 1 < argc) { actor = argv[++i]; }
        else if (strcmp(a, "--rule") == 0 && i + 1 < argc) { rule = argv[++i]; }
        else if (strcmp(a, "--out") == 0 && i + 1 < argc) { out_file = argv[++i]; }
        else if (strcmp(a, "--max-bytes") == 0 && i + 1 < argc) {
            char *endp = NULL;
            unsigned long long v = strtoull(argv[++i], &endp, 10);
            if (endp != argv[i] && v >= 1) max_bytes = v;
        } else if (strcmp(a, "--timeout") == 0 && i + 1 < argc) {
            int v = atoi(argv[++i]);
            if (v >= 1 && v <= 600) timeout_s = v;
        } else if (a[0] == '-') {
            /* 未知选项忽略 */
        } else if (cmd == NULL) {
            cmd = a;
        }
    }
    if (cmd == NULL || (strcmp(cmd, "fetch") != 0 && strcmp(cmd, "read") != 0)) {
        usage();
        return 2;
    }
    is_fetch = strcmp(cmd, "fetch") == 0;
    snprintf(cap, sizeof(cap), "%s", is_fetch ? "net.fetch" : "web.read");
    if (max_bytes > NET_HARD_MAX) max_bytes = NET_HARD_MAX;

    /* 状态根：--state-dir → env AOS_GOALD_STATE_DIR → /var/lib/aos/goal；
     * basename 为 caps 时 DIR 即 caps 根、父目录为 goal 根 */
    if (state_dir == NULL || state_dir[0] == '\0') state_dir = getenv("AOS_GOALD_STATE_DIR");
    if (state_dir == NULL || state_dir[0] == '\0') state_dir = NET_DEFAULT_STATE;
    {
        char tmp[NET_PATH_MAX];
        size_t n = strlen(state_dir);
        if (n >= sizeof(tmp)) die_usage("state dir too long");
        memcpy(tmp, state_dir, n + 1);
        while (n > 1 && tmp[n - 1] == '/') tmp[--n] = '\0';
        if (n > 4 && strcmp(tmp + n - 4, "/caps") == 0) {
            snprintf(caps_dir, sizeof(caps_dir), "%s", tmp);
            snprintf(goal_dir, sizeof(goal_dir), "%.*s", (int)(n - 4), tmp);
            if (goal_dir[0] == '\0') snprintf(goal_dir, sizeof(goal_dir), "/");
        } else if (strcmp(tmp, "caps") == 0) {
            snprintf(caps_dir, sizeof(caps_dir), "%s", tmp);
            snprintf(goal_dir, sizeof(goal_dir), ".");
        } else {
            snprintf(goal_dir, sizeof(goal_dir), "%s", tmp);
            snprintf(caps_dir, sizeof(caps_dir), "%s/caps", tmp);
        }
    }
    if (core_sock == NULL || core_sock[0] == '\0') core_sock = getenv("AOS_CORE_SOCK");
    if (core_sock == NULL || core_sock[0] == '\0') core_sock = NET_DEFAULT_SOCK;
    snprintf(g_core_sock, sizeof(g_core_sock), "%s", core_sock);
    if (getenv("AOS_NET_LEDGER") != NULL && strcmp(getenv("AOS_NET_LEDGER"), "0") == 0) g_core_sock[0] = '\0';

    clean_field(actor, san_actor, sizeof(san_actor), 31u);
    clean_field(rule, san_rule, sizeof(san_rule), 47u);
    snprintf(host_s, sizeof(host_s), "-");

    if (!name_ok(actor, 31u) || !name_ok(rule, 47u)) {
        fprintf(stderr, "NET_ERR reason=bad-args actor=%s rule=%s\n", san_actor, san_rule);
        return 4;
    }
    /* fail-closed 租约校验 */
    if (!lease_present(caps_dir, cap, rule)) {
        fprintf(stderr, "NET_DENY reason=no-lease cap=%s rule=%s actor=%s\n", cap, rule, actor);
        audit(cap, "deny", actor, rule, "-", 0, 0, 0, now_ms() - t0, "no-lease");
        return 3;
    }
    if (url == NULL || url[0] == '\0') {
        fprintf(stderr, "NET_ERR reason=bad-url host=- status=0 bytes=0 ms=%lld\n", now_ms() - t0);
        audit(cap, "err", actor, rule, "-", 0, 0, 0, now_ms() - t0, "bad-url");
        return 4;
    }

    {
        struct http_result hr;
        char reason[64], detail[200];
        memset(&hr, 0, sizeof(hr));
        if (http_fetch(url, max_bytes, timeout_s, &hr, reason, sizeof(reason), detail, sizeof(detail)) != 0) {
            long long ms = now_ms() - t0;
            if (detail[0] != '\0') {
                fprintf(stderr, "NET_ERR reason=%s %s ms=%lld\n", reason, detail, ms);
            } else {
                fprintf(stderr, "NET_ERR reason=%s host=- status=0 bytes=0 ms=%lld\n", reason, ms);
            }
            /* 从 detail/host 里取 host 进审计 */
            snprintf(host_s, sizeof(host_s), "%s", hr.final_host[0] ? hr.final_host : "-");
            if (strstr(detail, "host=") != NULL) {
                const char *hp = strstr(detail, "host=") + 5;
                char hb[NET_HOST_MAX];
                size_t ho = 0;
                while (hp[ho] && hp[ho] != ' ' && ho + 1 < sizeof(hb)) { hb[ho] = hp[ho]; ho++; }
                hb[ho] = '\0';
                snprintf(host_s, sizeof(host_s), "%s", hb);
            }
            audit(cap, "err", actor, rule, host_s, 0, 0, 0, ms, reason);
            return 4;
        }
        snprintf(host_s, sizeof(host_s), "%s", hr.final_host[0] ? hr.final_host : "-");

        if (is_fetch) {
            long long ms = now_ms() - t0;
            int wrc;
            if (out_file != NULL && out_file[0] != '\0') {
                wrc = write_file_atomic(out_file, hr.body, hr.len);
                if (wrc != 0) {
                    fprintf(stderr, "NET_ERR reason=write-failed host=%s status=%d bytes=0 ms=%lld\n",
                            host_s, hr.status, ms);
                    audit(cap, "err", actor, rule, host_s, hr.status, 0, 0, ms, "write-failed");
                    free(hr.body);
                    return 4;
                }
            } else {
                if (hr.len > 0 && fwrite(hr.body, 1, hr.len, stdout) != hr.len) {
                    fprintf(stderr, "NET_ERR reason=write-failed host=%s status=%d bytes=0 ms=%lld\n",
                            host_s, hr.status, ms);
                    audit(cap, "err", actor, rule, host_s, hr.status, 0, 0, ms, "write-failed");
                    free(hr.body);
                    return 4;
                }
                fflush(stdout);
            }
            fprintf(stderr, "NET_FETCH ok=1 status=%d bytes=%zu truncated=%d ms=%lld\n",
                    hr.status, hr.len, hr.truncated ? 1 : 0, ms);
            audit(cap, "ok", actor, rule, host_s, hr.status, (unsigned long long)hr.len,
                  hr.truncated, ms, NULL);
            free(hr.body);
            return 0;
        }
        /* read：charset → UTF-8 清洗 → HTML→文本 */
        {
            char cs[64] = "";
            long long ms;
            char *san = NULL;
            size_t san_n = 0;
            char *title = NULL, *body = NULL;
            int body_trunc = 0;
            struct sbuf outp;
            unsigned long long chars = 0;
            size_t out_cap;
            size_t title_len = 0;
            int any_trunc;
            charset_extract_header(hr.content_type, cs, sizeof(cs));
            if (cs[0] == '\0') charset_extract_meta(hr.body, hr.len, cs, sizeof(cs));
            if (!charset_supported(cs)) {
                char csafe[64];
                clean_field(cs, csafe, sizeof(csafe), 31u);
                ms = now_ms() - t0;
                fprintf(stderr, "NET_ERR reason=unsupported-charset charset=%s host=%s status=%d bytes=%zu ms=%lld\n",
                        csafe, host_s, hr.status, hr.len, ms);
                audit(cap, "err", actor, rule, host_s, hr.status, (unsigned long long)hr.len, 0, ms,
                      "unsupported-charset");
                free(hr.body);
                return 4;
            }
            san = utf8_sanitize(hr.body, hr.len, &san_n);
            if (san == NULL) {
                ms = now_ms() - t0;
                fprintf(stderr, "NET_ERR reason=bad-response host=%s status=%d bytes=0 ms=%lld\n",
                        host_s, hr.status, ms);
                audit(cap, "err", actor, rule, host_s, hr.status, 0, 0, ms, "bad-response");
                free(hr.body);
                return 4;
            }
            out_cap = NET_READ_TEXT_MAX;
            if (max_bytes < out_cap) out_cap = (size_t)max_bytes;
            html_to_text(san, san_n, out_cap, &title, &body, &body_trunc);
            free(san);
            memset(&outp, 0, sizeof(outp));
            if (title != NULL && title[0] != '\0') {
                title_len = strlen(title);
                sb_putn(&outp, title, title_len);
                sb_putn(&outp, "\n\n", 2);
            }
            if (body != NULL && body[0] != '\0') sb_putn(&outp, body, strlen(body));
            any_trunc = body_trunc || hr.truncated;
            chars = 0;
            if (outp.p != NULL) {
                for (size_t i = 0; i < outp.n; i++) {
                    if (((unsigned char)outp.p[i] & 0xC0) != 0x80) chars++;
                }
            }
            ms = now_ms() - t0;
            if (out_file != NULL && out_file[0] != '\0') {
                if (write_file_atomic(out_file, outp.p ? outp.p : "", outp.n) != 0) {
                    fprintf(stderr, "NET_ERR reason=write-failed host=%s status=%d bytes=0 ms=%lld\n",
                            host_s, hr.status, ms);
                    audit(cap, "err", actor, rule, host_s, hr.status, 0, 0, ms, "write-failed");
                    free(title); free(body); free(outp.p); free(hr.body);
                    return 4;
                }
            } else {
                if (outp.n > 0 && fwrite(outp.p, 1, outp.n, stdout) != outp.n) {
                    fprintf(stderr, "NET_ERR reason=write-failed host=%s status=%d bytes=0 ms=%lld\n",
                            host_s, hr.status, ms);
                    audit(cap, "err", actor, rule, host_s, hr.status, 0, 0, ms, "write-failed");
                    free(title); free(body); free(outp.p); free(hr.body);
                    return 4;
                }
                fflush(stdout);
            }
            fprintf(stderr,
                    "NET_READ ok=1 status=%d bytes=%zu chars=%llu truncated=%d title_bytes=%zu ms=%lld host=%s\n",
                    hr.status, hr.len, chars, any_trunc ? 1 : 0, title_len, ms, host_s);
            audit(cap, "ok", actor, rule, host_s, hr.status, (unsigned long long)hr.len,
                  any_trunc, ms, NULL);
            free(title); free(body); free(outp.p); free(hr.body);
            (void)rc;
            return 0;
        }
    }
}
