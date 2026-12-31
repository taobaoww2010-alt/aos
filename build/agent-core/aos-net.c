/*
 * aos-net — AOS 联网取数与网页阅读 CLI（包 H1；H1.5 增 resolve / 解压 / GBK / 链接；H2 增 HTTPS/TLS）
 *
 * 用法：
 *   aos-net [--state-dir DIR] [--core-sock PATH] [--cacert FILE] fetch --url URL [--actor A] [--rule R]
 *           [--out FILE] [--max-bytes N] [--timeout S]
 *   aos-net [--state-dir DIR] [--core-sock PATH] [--cacert FILE] read  --url URL | --query TEXT
 *           [--search TPL] [--url-out FILE] [--links-out FILE] [--actor A] [--rule R]
 *           [--out FILE] [--max-bytes N] [--timeout S]
 *   aos-net resolve --query TEXT [--search TPL]
 *
 * 语义（fail-closed）：
 *   * 执行前读 <caps_dir>/leases.jsonl，要求存在租约 cap == 本子命令能力 且 rule == --rule；
 *     fetch 需要 net.fetch，read 需要 web.read（read 内部 GET 由同一份 web.read 租约覆盖）。
 *     无租约：stderr `NET_DENY reason=no-lease cap=<cap> rule=<rule> actor=<actor>`，退出码 3。
 *     resolve 子命令为确定性 NL→URL 变换：不联网、不查租约、不写账本。
 *   * 支持 http:// 与 https://（包 H2，TLS 1.2+ 强制校验；**无 --insecure / 无明文回退**）：
 *     https 用严格链自编 OpenSSL 3.5.10 静态件（libssl.a/libcrypto.a，见 tls-pin.txt）；
 *     CA 文件优先级 --cacert > env AOS_NET_CAFILE > /etc/ssl/certs/ca-certificates.crt；
 *     校验失败 → NET_ERR reason=tls-verify-failed detail=verify=<N>（N=X509_V_ERR_*，20 不可信/缺 CA、
 *     10 过期、62 DNS 主机名不符（set1_host 路径）、64 IP 字面量不符（set1_ip_asc 路径））；
 *     CA 文件缺失/不可读/0 证书同走 tls-verify-failed（fail-closed）；
 *     握手/协议/对端非 TLS → tls-handshake-failed；https→http 重定向降级 → tls-downgrade（拒绝）；
 *     http→https 升级允许；其它 scheme → bad-url。
 *   * 数据走 stdout（或 --out 文件），状态/错误走 stderr：
 *       成功：NET_FETCH ok=1 status=200 bytes=N truncated=0 ms=N enc=identity|gzip|deflate scheme=http|https
 *             NET_READ  ok=1 status=200 bytes=N chars=N truncated=0 title_bytes=N ms=N host=H enc=.. charset=.. bad=N links=N scheme=http|https
 *             resolve → stdout 一行 URL；stderr NET_RESOLVE ok=1 url=<url> ms=N
 *       失败：NET_ERR reason=<slug> ... scheme=<http|https>（退出码 4）
 *   * 每次结束经 will 账本写一条审计（<cap>.ok|deny|err），AOS_NET_LEDGER=0 可关；resolve 不审计。
 *   * 响应 Content-Encoding：空/identity 原样；gzip/x-gzip → RFC1952 解压（自包含 inflate）；
 *     deflate → 仅 RFC1950 zlib 封装；其它 → NET_ERR reason=unsupported-encoding。
 *   * read 的字符集：Content-Type charset → 正文前 4096B 内 <meta charset> → 缺省 utf-8；
 *     utf-8/utf8/us-ascii/ascii → UTF-8 清洗；gbk/gb2312/x-gbk/cp936/gb_2312-80 → GBK→UTF-8
 *     （表 build/agent-core/aos-gbk-table.h，7445 码位）；其它 → NET_ERR reason=unsupported-charset。
 *   * read 的链接：<a href> 按最终响应 URL 解析为绝对 http://，去重上限 64，写 --links-out
 *     （每行 "<1-based idx>\t<url>\n"），stdout 文本不插任何链接。
 *
 * 默认值：--state-dir → env AOS_GOALD_STATE_DIR → /var/lib/aos/goal
 *         --core-sock → env AOS_CORE_SOCK → /run/aos/aos-core.sock
 *         --cacert → env AOS_NET_CAFILE → /etc/ssl/certs/ca-certificates.crt（仅 https 使用）
 *         --actor desktop   --rule web   --max-bytes 2097152   --timeout 10
 *         搜索模板：--search TPL → env AOS_NET_SEARCH → /etc/aos/net.conf 的 search_endpoint
 *
 * 本文件只依赖 libc + 严格链自编 OpenSSL 静态件（cross2 GCC 15.2.0 + sysroot-p6 编译；链接见 build-net.sh）。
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

#include <openssl/err.h>
#include <openssl/ssl.h>
#include <openssl/x509v3.h>

#include "aos-gbk-table.h"

#define NET_PATH_MAX       600
#define NET_TLS_DEFAULT_CA "/etc/ssl/certs/ca-certificates.crt"
#define NET_URL_MAX        4096
#define NET_LINKS_MAX      64
#define NET_LINKS_RAW_MAX  4096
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
static char g_cafile[NET_PATH_MAX] = NET_TLS_DEFAULT_CA;   /* 包 H2：CA bundle（--cacert > AOS_NET_CAFILE > 默认） */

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

/* 写一条审计：path = <cap>.<kind>，value 一行摘要（≤240B，不含 tab/换行；包 H2 起带 scheme=） */
static void audit(const char *cap, const char *kind, const char *actor, const char *rule,
                  const char *host, int status, unsigned long long bytes, int truncated,
                  long long ms, const char *reason, const char *scheme)
{
    char path[96], value[NET_VALUE_MAX + 1];
    char ca[40], cr[56], ch[72], cre[40];
    const char *rs = "";
    const char *sc = (scheme != NULL && strcmp(scheme, "https") == 0) ? "https" : "http";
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
                 "actor=%s rule=%s host=%s status=%d bytes=%llu truncated=%d ms=%lld reason=%s scheme=%s",
                 ca, cr, ch, status, bytes, truncated ? 1 : 0, ms, rs, sc);
    } else {
        snprintf(value, sizeof(value),
                 "actor=%s rule=%s host=%s status=%d bytes=%llu truncated=%d ms=%lld scheme=%s",
                 ca, cr, ch, status, bytes, truncated ? 1 : 0, ms, sc);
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
    int https;                         /* 包 H2：0=http，1=https */
    int is_ip;                         /* host 为 IPv4/IPv6 字面量（TLS 用 IP 校验，不发 SNI） */
    char host[NET_HOST_MAX];
    int port;
    char path[NET_URL_MAX + 8];
    char authority[NET_HOST_MAX + 16]; /* Host 头值 */
    char origin[NET_HOST_MAX + 32];    /* scheme://authority */
};

/* 返回 0 成功（http/https）；-1 bad-url（其它 scheme 或畸形） */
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
    if (strncasecmp(s, "https://", 8) == 0) {
        u->https = 1;
        p = s + 8;
    } else if (strncasecmp(s, "http://", 7) == 0) {
        u->https = 0;
        p = s + 7;
    } else {
        return -1;
    }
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
        u->is_ip = 1; /* [IPv6] 字面量 */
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
        {
            struct in_addr ina4;
            if (inet_pton(AF_INET, u->host, &ina4) == 1) u->is_ip = 1;
        }
    }
    u->port = u->https ? 443 : 80;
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
    if (u->port == (u->https ? 443 : 80)) {
        snprintf(u->authority, sizeof(u->authority), "%s", u->host);
    } else {
        snprintf(u->authority, sizeof(u->authority), "%s:%d", u->host, u->port);
    }
    /* origin = scheme://authority 原样 */
    {
        size_t al = (size_t)(auth_end - p);
        const char *sch = u->https ? "https://" : "http://";
        size_t sl = strlen(sch);
        if (al + sl + 1 >= sizeof(u->origin)) return -1;
        memcpy(u->origin, sch, sl);
        memcpy(u->origin + sl, p, al);
        u->origin[sl + al] = '\0';
    }
    return 0;
}

/* 解析重定向 Location：返回 0 成功（out=绝对 http/https URL；相对路径与 //host 继承基址 scheme），-1 bad-url */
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
    if (strncasecmp(l, "https://", 8) == 0 || strncasecmp(l, "http://", 7) == 0) {
        if (snprintf(out, cap, "%s", l) >= (int)cap) return -1;
        return 0;
    }
    if (l[0] == '/' && l[1] == '/') {
        const char *sch = (strncasecmp(base_url, "https://", 8) == 0) ? "https" : "http";
        if (snprintf(out, cap, "%s:%s", sch, l) >= (int)cap) return -1;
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

/* ---------- 确定性 NL → URL（resolve，包 H15） ---------- */

static int is_ws_byte(unsigned char c)
{
    return c == ' ' || c == '\t' || c == '\r' || c == '\n' || c == '\v' || c == '\f';
}

/* 原地 trim（去首尾 ASCII 空白），返回 s */
static char *trim_inplace(char *s)
{
    char *p = s;
    size_t n;
    while (*p && is_ws_byte((unsigned char)*p)) p++;
    if (p != s) memmove(s, p, strlen(p) + 1u);
    n = strlen(s);
    while (n > 0 && is_ws_byte((unsigned char)s[n - 1])) s[--n] = '\0';
    return s;
}

/* 去尾部连续 `？ ? 。 ！`（UTF-8 全角三字节或 ASCII '?'） */
static void strip_trailing_punct(char *s)
{
    size_t n = strlen(s);
    for (;;) {
        if (n == 0) break;
        if (s[n - 1] == '?') { s[--n] = '\0'; continue; }
        if (n >= 3 && (unsigned char)s[n - 3] == 0xEF && (unsigned char)s[n - 2] == 0xBC &&
            ((unsigned char)s[n - 1] == 0x9F || (unsigned char)s[n - 1] == 0x81)) {
            /* "？" U+FF1F = EF BC 9F；"！" U+FF01 = EF BC 81 */
            n -= 3;
            s[n] = '\0';
            continue;
        }
        if (n >= 3 && (unsigned char)s[n - 3] == 0xE3 && (unsigned char)s[n - 2] == 0x80 &&
            (unsigned char)s[n - 1] == 0x82) {
            /* "。" U+3002 = E3 80 82 */
            n -= 3;
            s[n] = '\0';
            continue;
        }
        break;
    }
}

static const char *const NET_RESOLVE_PREFIXES[] = {
    "帮我查一下", "帮我查下", "帮我查", "查一下", "查下", "查一查", "搜索一下", "搜索",
    "搜一下", "搜一搜", "看看", "看一下", "什么是", "介绍一下", "告诉我", NULL
};

/* 剥离一个最长匹配的指令前缀（单次），再 trim */
static void strip_resolve_prefix(char *s)
{
    size_t best = 0;
    for (int i = 0; NET_RESOLVE_PREFIXES[i] != NULL; i++) {
        size_t l = strlen(NET_RESOLVE_PREFIXES[i]);
        if (l > best && strncmp(s, NET_RESOLVE_PREFIXES[i], l) == 0) best = l;
    }
    if (best > 0) {
        memmove(s, s + best, strlen(s + best) + 1u);
        trim_inplace(s);
    }
}

/* 主机名形态：^[A-Za-z0-9]([A-Za-z0-9-]*[A-Za-z0-9])?(\.[...])+(:[0-9]{1,5})?(/[^\s]*)?$
 * 且（4 段全数字 = IPv4 或 最后 label 纯字母且长度 ≥2）；无空白 */
static int host_url_match(const char *s)
{
    size_t slen = strlen(s), hlen, hl, pos;
    const char *slash, *c;
    int labels = 0, num_digits_labels = 0, last_alpha = 1, last_all_digits = 1, last_all_alpha = 1;
    size_t last_len = 0;

    if (slen == 0 || slen > NET_URL_MAX) return 0;
    for (size_t i = 0; i < slen; i++) {
        unsigned char ch = (unsigned char)s[i];
        if (is_ws_byte(ch) || ch < 0x20 || ch == 0x7f) return 0;
    }
    if (!isalnum((unsigned char)s[0])) return 0;
    slash = strchr(s, '/');
    hlen = slash ? (size_t)(slash - s) : slen;
    hl = hlen;
    c = memchr(s, ':', hlen);
    if (c != NULL) {
        const char *d = c + 1;
        long v = 0;
        int nd = 0;
        if (memchr(c + 1, ':', (size_t)(s + hlen - (c + 1))) != NULL) return 0;
        while (d < s + hlen) {
            if (!isdigit((unsigned char)*d) || nd >= 5) return 0;
            v = v * 10 + (*d - '0');
            d++;
            nd++;
        }
        if (nd == 0 || v < 1 || v > 65535) return 0;
        hl = (size_t)(c - s);
    }
    if (hl == 0 || hl > 253) return 0;
    pos = 0;
    while (pos < hl) {
        size_t e = pos;
        int all_digits = 1, all_alpha = 1;
        while (e < hl && s[e] != '.') e++;
        last_len = e - pos;
        if (last_len == 0) return 0;
        if (!isalnum((unsigned char)s[pos]) || !isalnum((unsigned char)s[e - 1])) return 0;
        for (size_t k = pos; k < e; k++) {
            unsigned char ch = (unsigned char)s[k];
            if (!isalnum(ch) && ch != '-') return 0;
            if (!isdigit(ch)) all_digits = 0;
            if (!isalpha(ch)) all_alpha = 0;
        }
        labels++;
        if (all_digits) num_digits_labels++;
        last_alpha = all_alpha;
        last_all_digits = all_digits;
        last_all_alpha = all_alpha;
        pos = e + 1;
    }
    (void)last_alpha;
    (void)last_all_alpha;
    if (labels < 2) return 0;
    if (last_all_alpha && last_len >= 2) return 1;
    if (labels == 4 && num_digits_labels == 4) return 1;
    (void)last_all_digits;
    return 0;
}

/* /etc/aos/net.conf：只认 search_endpoint；返回 1 找到并写入 out */
static int net_conf_search(const char *path, char *out, size_t cap)
{
    FILE *f = fopen(path, "r");
    char line[2048];
    if (f == NULL) return 0;
    while (fgets(line, sizeof(line), f) != NULL) {
        char *p = trim_inplace(line);
        char *eq;
        char *k, *v;
        if (p[0] == '\0' || p[0] == '#') continue;
        eq = strchr(p, '=');
        if (eq == NULL) continue;
        *eq = '\0';
        k = trim_inplace(p);
        v = trim_inplace(eq + 1);
        if (strcmp(k, "search_endpoint") == 0 && v[0] != '\0') {
            if (strlen(v) < cap) snprintf(out, cap, "%s", v);
            fclose(f);
            return 1;
        }
    }
    fclose(f);
    return 0;
}

/* 取搜索模板：--search > env AOS_NET_SEARCH > /etc/aos/net.conf */
static int resolve_search_template(const char *opt, char *out, size_t cap)
{
    const char *env;
    if (opt != NULL && opt[0] != '\0') {
        snprintf(out, cap, "%s", opt);
        return 1;
    }
    env = getenv("AOS_NET_SEARCH");
    if (env != NULL && env[0] != '\0') {
        snprintf(out, cap, "%s", env);
        return 1;
    }
    return net_conf_search("/etc/aos/net.conf", out, cap);
}

/* UTF-8 百分号编码：仅 A-Za-z0-9-._~ 原样，其余 %XX（大写） */
static int pct_encode(const char *s, char *out, size_t cap)
{
    static const char hex[] = "0123456789ABCDEF";
    size_t o = 0;
    for (const unsigned char *p = (const unsigned char *)s; *p; p++) {
        unsigned char c = *p;
        int plain = (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') ||
                    c == '-' || c == '.' || c == '_' || c == '~';
        if (plain) {
            if (o + 1 >= cap) return -1;
            out[o++] = (char)c;
        } else {
            if (o + 3 >= cap) return -1;
            out[o++] = '%';
            out[o++] = hex[c >> 4];
            out[o++] = hex[c & 0x0F];
        }
    }
    if (o >= cap) return -1;
    out[o] = '\0';
    return 0;
}

/* 确定性 NL → URL。成功返回 0 并写 out；失败返回 -1 并写 reason（slug）。 */
static int resolve_query(const char *raw, const char *search_opt, char *out, size_t outcap,
                         char *reason, size_t rcap)
{
    char *q;
    size_t qlen;
    if (raw == NULL) raw = "";
    q = malloc(strlen(raw) + 1u);
    if (q == NULL) { snprintf(reason, rcap, "bad-url"); return -1; }
    strcpy(q, raw);
    trim_inplace(q);
    strip_trailing_punct(q);
    trim_inplace(q);
    strip_resolve_prefix(q);
    if (q[0] == '\0') { free(q); snprintf(reason, rcap, "empty-query"); return -1; }
    qlen = strlen(q);
    if (strncmp(q, "http://", 7) == 0 || strncmp(q, "https://", 8) == 0) {
        if (qlen > NET_URL_MAX || qlen >= outcap) { free(q); snprintf(reason, rcap, "bad-url"); return -1; }
        memcpy(out, q, qlen + 1u);
        free(q);
        return 0;
    }
    if (host_url_match(q)) {
        if (qlen + 8 > NET_URL_MAX || qlen + 8 >= outcap) { free(q); snprintf(reason, rcap, "bad-url"); return -1; }
        snprintf(out, outcap, "http://%s", q);
        free(q);
        return 0;
    }
    {
        char tpl[NET_URL_MAX + 16];
        char *enc = NULL;
        size_t o = 0, elen = 0;
        if (!resolve_search_template(search_opt, tpl, sizeof(tpl)) || tpl[0] == '\0') {
            free(q);
            snprintf(reason, rcap, "no-search-endpoint");
            return -1;
        }
        if ((strncmp(tpl, "http://", 7) != 0 && strncmp(tpl, "https://", 8) != 0) ||
            strstr(tpl, "{q}") == NULL || strlen(tpl) > NET_URL_MAX) {
            free(q);
            snprintf(reason, rcap, "bad-search-endpoint");
            return -1;
        }
        enc = malloc(qlen * 3u + 1u);
        if (enc == NULL) { free(q); snprintf(reason, rcap, "bad-url"); return -1; }
        if (pct_encode(q, enc, qlen * 3u + 1u) != 0) {
            free(enc); free(q); snprintf(reason, rcap, "bad-url"); return -1;
        }
        elen = strlen(enc);
        for (size_t i = 0; tpl[i] != '\0';) {
            if (tpl[i] == '{' && tpl[i + 1] == 'q' && tpl[i + 2] == '}') {
                if (o + elen > NET_URL_MAX || o + elen >= outcap) {
                    free(enc); free(q); snprintf(reason, rcap, "bad-url"); return -1;
                }
                memcpy(out + o, enc, elen);
                o += elen;
                i += 3;
            } else {
                if (o + 1 > NET_URL_MAX || o + 1 >= outcap) {
                    free(enc); free(q); snprintf(reason, rcap, "bad-url"); return -1;
                }
                out[o++] = tpl[i++];
            }
        }
        out[o] = '\0';
        free(enc);
        free(q);
        return 0;
    }
}

/* ---------- 解压：自包含 inflate（RFC1951）+ gzip（RFC1952）/ zlib（RFC1950） ---------- */

struct huff {
    short count[16];
    short symbol[288];
};

struct inf {
    const unsigned char *in;
    size_t inlen, inpos;
    unsigned int bitbuf;
    int bitcnt;
    unsigned char *out;
    size_t outlen, outcap;
    int trunc;
};

static unsigned int crc32_calc(const unsigned char *p, size_t n)
{
    unsigned int crc = 0xFFFFFFFFu;
    for (size_t i = 0; i < n; i++) {
        crc ^= p[i];
        for (int k = 0; k < 8; k++) {
            crc = (crc & 1u) ? ((crc >> 1) ^ 0xEDB88320u) : (crc >> 1);
        }
    }
    return crc ^ 0xFFFFFFFFu;
}

static unsigned int adler32_calc(const unsigned char *p, size_t n)
{
    unsigned long a = 1, b = 0;
    for (size_t i = 0; i < n; i++) {
        a = (a + p[i]) % 65521u;
        b = (b + a) % 65521u;
    }
    return (unsigned int)((b << 16) | a);
}

static int inf_bits(struct inf *s, int need, unsigned int *val)
{
    while (s->bitcnt < need) {
        if (s->inpos >= s->inlen) return -1;
        s->bitbuf |= (unsigned int)s->in[s->inpos++] << s->bitcnt;
        s->bitcnt += 8;
    }
    *val = s->bitbuf & ((1u << need) - 1u);
    s->bitbuf >>= need;
    s->bitcnt -= need;
    return 0;
}

static int inf_byte(struct inf *s, unsigned int *b)
{
    if (s->bitcnt >= 8) {
        *b = s->bitbuf & 0xFFu;
        s->bitbuf >>= 8;
        s->bitcnt -= 8;
        return 0;
    }
    if (s->inpos >= s->inlen) return -1;
    *b = s->in[s->inpos++];
    return 0;
}

/* 构造 canonical Huffman；返回 0 成功，-1 超订/非法 */
static int inf_huff_build(struct huff *h, const short *length, int n)
{
    int offs[16];
    int left = 1;
    memset(h->count, 0, sizeof(h->count));
    for (int i = 0; i < n; i++) {
        if (length[i] < 0 || length[i] > 15) return -1;
        h->count[length[i]]++;
    }
    for (int len = 1; len <= 15; len++) {
        left <<= 1;
        left -= h->count[len];
        if (left < 0) return -1;
    }
    offs[1] = 0;
    for (int len = 1; len < 15; len++) offs[len + 1] = offs[len] + h->count[len];
    for (int i = 0; i < n; i++) {
        if (length[i] != 0) {
            if (offs[length[i]] >= (int)(sizeof(h->symbol) / sizeof(h->symbol[0]))) return -1;
            h->symbol[offs[length[i]]++] = (short)i;
        }
    }
    return 0;
}

static int inf_decode(struct inf *s, const struct huff *h)
{
    int code = 0, first = 0, index = 0;
    for (int len = 1; len <= 15; len++) {
        unsigned int b;
        if (inf_bits(s, 1, &b) != 0) return -1;
        code |= (int)b;
        {
            int count = h->count[len];
            if (code - count < first) return h->symbol[index + (code - first)];
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
    }
    return -1;
}

static int inf_put(struct inf *s, unsigned char c)
{
    if (s->outlen >= s->outcap) {
        s->trunc = 1;
        return 1;
    }
    s->out[s->outlen++] = c;
    return 0;
}

static int inf_stored(struct inf *s)
{
    unsigned int a, b, len, nlen, c;
    int drop = s->bitcnt & 7;
    if (drop > 0) {
        unsigned int tmp;
        if (inf_bits(s, drop, &tmp) != 0) return -1;
    }
    if (inf_byte(s, &a) != 0 || inf_byte(s, &b) != 0) return -1;
    if (inf_byte(s, &c) != 0) return -1;
    nlen = c;
    if (inf_byte(s, &c) != 0) return -1;
    nlen |= c << 8;
    len = a | (b << 8);
    if ((len ^ 0xFFFFu) != nlen) return -1;
    for (unsigned int i = 0; i < len; i++) {
        unsigned int v;
        if (inf_byte(s, &v) != 0) return -1;
        if (inf_put(s, (unsigned char)v) != 0) return 1;
    }
    return 0;
}

static int inf_codes(struct inf *s, const struct huff *lencode, const struct huff *distcode)
{
    static const unsigned short len_base[29] = {
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258
    };
    static const unsigned char len_extra[29] = {
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0
    };
    static const unsigned short dist_base[30] = {
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
        2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577
    };
    static const unsigned char dist_extra[30] = {
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
        13, 13
    };
    for (;;) {
        int sym = inf_decode(s, lencode);
        if (sym < 0) return -1;
        if (sym < 256) {
            if (inf_put(s, (unsigned char)sym) != 0) return 1;
        } else if (sym == 256) {
            return 0;
        } else {
            unsigned int v, len, dist;
            int lsym = sym - 257;
            int dsym;
            if (lsym >= 29) return -1;
            if (inf_bits(s, len_extra[lsym], &v) != 0) return -1;
            len = len_base[lsym] + v;
            dsym = inf_decode(s, distcode);
            if (dsym < 0 || dsym >= 30) return -1;
            if (inf_bits(s, dist_extra[dsym], &v) != 0) return -1;
            dist = dist_base[dsym] + v;
            if (dist == 0 || dist > s->outlen) return -1;
            for (unsigned int i = 0; i < len; i++) {
                if (s->outlen >= s->outcap) { s->trunc = 1; return 1; }
                s->out[s->outlen] = s->out[s->outlen - dist];
                s->outlen++;
            }
        }
    }
}

static int inf_fixed(struct inf *s)
{
    short lens[288];
    struct huff lencode, distcode;
    for (int i = 0; i < 144; i++) lens[i] = 8;
    for (int i = 144; i < 256; i++) lens[i] = 9;
    for (int i = 256; i < 280; i++) lens[i] = 7;
    for (int i = 280; i < 288; i++) lens[i] = 8;
    if (inf_huff_build(&lencode, lens, 288) != 0) return -1;
    for (int i = 0; i < 30; i++) lens[i] = 5;
    if (inf_huff_build(&distcode, lens, 30) != 0) return -1;
    return inf_codes(s, &lencode, &distcode);
}

static int inf_dynamic(struct inf *s)
{
    static const unsigned char order[19] = {
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15
    };
    unsigned int v;
    int hlit, hdist, hclen, n, i;
    short lengths[320];
    short clen[19];
    struct huff clcode, lencode, distcode;

    if (inf_bits(s, 5, &v) != 0) return -1;
    hlit = (int)v + 257;
    if (inf_bits(s, 5, &v) != 0) return -1;
    hdist = (int)v + 1;
    if (inf_bits(s, 4, &v) != 0) return -1;
    hclen = (int)v + 4;
    if (hlit > 286 || hdist > 30) return -1;
    memset(clen, 0, sizeof(clen));
    for (i = 0; i < hclen; i++) {
        if (inf_bits(s, 3, &v) != 0) return -1;
        clen[order[i]] = (short)v;
    }
    if (inf_huff_build(&clcode, clen, 19) != 0) return -1;
    n = hlit + hdist;
    memset(lengths, 0, sizeof(lengths));
    i = 0;
    while (i < n) {
        int sym = inf_decode(s, &clcode);
        if (sym < 0) return -1;
        if (sym < 16) {
            lengths[i++] = (short)sym;
        } else {
            int rep;
            short val = 0;
            if (sym == 16) {
                if (i == 0) return -1;
                val = lengths[i - 1];
                if (inf_bits(s, 2, &v) != 0) return -1;
                rep = (int)v + 3;
            } else if (sym == 17) {
                if (inf_bits(s, 3, &v) != 0) return -1;
                rep = (int)v + 3;
            } else {
                if (inf_bits(s, 7, &v) != 0) return -1;
                rep = (int)v + 11;
            }
            if (i + rep > n) return -1;
            while (rep-- > 0) lengths[i++] = val;
        }
    }
    if (lengths[256] == 0) return -1;
    if (inf_huff_build(&lencode, lengths, hlit) != 0) return -1;
    if (inf_huff_build(&distcode, lengths + hlit, hdist) != 0) return -1;
    return inf_codes(s, &lencode, &distcode);
}

/* inflate 到 BFINAL 块结束。返回 0 完成；1 输出触顶（截断）；-1 流损坏/输入不足 */
static int inflate_raw(struct inf *s)
{
    unsigned int v;
    int bfinal = 0;
    do {
        int r;
        if (inf_bits(s, 1, &v) != 0) return -1;
        bfinal = (int)v;
        if (inf_bits(s, 2, &v) != 0) return -1;
        if (v == 0) r = inf_stored(s);
        else if (v == 1) r = inf_fixed(s);
        else if (v == 2) r = inf_dynamic(s);
        else return -1;
        if (r < 0) return -1;
        if (r == 1) return 1;
    } while (!bfinal);
    return 0;
}

/* gzip（RFC1952）解压：支持多成员串联、FEXTRA/FNAME/FCOMMENT/FHCRC、CRC32+ISIZE 校验。
 * 输出触顶即停（*trunc=1，跳过校验）。返回 0 成功，-1 损坏。 */
static int gzip_decode(const unsigned char *in, size_t n, unsigned char *out, size_t outcap,
                       size_t *outlen, int *trunc)
{
    size_t pos = 0, total = 0;
    int tr = 0;
    if (n < 10) return -1;
    for (;;) {
        size_t p = pos, member_start = total;
        unsigned int flg;
        struct inf s;
        unsigned int crc, isize;
        size_t consumed;
        int r;
        if (p + 10 > n) return -1;
        if (in[p] != 0x1F || in[p + 1] != 0x8B || in[p + 2] != 8) return -1;
        flg = in[p + 3];
        if (flg & 0xE0u) return -1;
        p += 10;
        if (flg & 0x04u) {
            unsigned int xlen;
            if (p + 2 > n) return -1;
            xlen = (unsigned int)in[p] | ((unsigned int)in[p + 1] << 8);
            p += 2;
            if (p + xlen > n) return -1;
            p += xlen;
        }
        if (flg & 0x08u) {
            while (p < n && in[p] != 0) p++;
            if (p >= n) return -1;
            p++;
        }
        if (flg & 0x10u) {
            while (p < n && in[p] != 0) p++;
            if (p >= n) return -1;
            p++;
        }
        if (flg & 0x02u) {
            if (p + 2 > n) return -1;
            p += 2;
        }
        memset(&s, 0, sizeof(s));
        s.in = in + p;
        s.inlen = n - p;
        s.out = out;
        s.outlen = total;
        s.outcap = outcap;
        r = inflate_raw(&s);
        if (r < 0) return -1;
        total = s.outlen;
        if (r == 1) { tr = 1; break; }
        consumed = s.inpos - (size_t)(s.bitcnt >> 3);
        p += consumed;
        if (p + 8 > n) return -1;
        crc = (unsigned int)in[p] | ((unsigned int)in[p + 1] << 8) |
              ((unsigned int)in[p + 2] << 16) | ((unsigned int)in[p + 3] << 24);
        isize = (unsigned int)in[p + 4] | ((unsigned int)in[p + 5] << 8) |
                ((unsigned int)in[p + 6] << 16) | ((unsigned int)in[p + 7] << 24);
        if (crc32_calc(out + member_start, total - member_start) != crc) return -1;
        if ((unsigned int)(total - member_start) != isize) return -1;
        p += 8;
        if (p == n) break;
        if (n - p < 10) return -1;
        pos = p;
    }
    *outlen = total;
    *trunc = tr;
    return 0;
}

/* zlib（RFC1950）解压：CMF/FLG 校验、CM=8、CINFO≤7、FDICT 视为不支持、adler32 校验。
 * 返回 0 成功，-1 损坏/不支持。输出触顶即停（跳过 adler 校验）。 */
static int zlib_decode(const unsigned char *in, size_t n, unsigned char *out, size_t outcap,
                       size_t *outlen, int *trunc)
{
    unsigned int cmf, flg;
    struct inf s;
    size_t consumed, p;
    int r;
    unsigned int adler;
    if (n < 6) return -1;
    cmf = in[0];
    flg = in[1];
    if ((cmf & 0x0Fu) != 8u) return -1;
    if ((cmf >> 4) > 7u) return -1;
    if (((cmf << 8) | flg) % 31u != 0u) return -1;
    if (flg & 0x20u) return -1; /* FDICT */
    memset(&s, 0, sizeof(s));
    s.in = in + 2;
    s.inlen = n - 2;
    s.out = out;
    s.outcap = outcap;
    r = inflate_raw(&s);
    if (r < 0) return -1;
    *outlen = s.outlen;
    if (r == 1) { *trunc = 1; return 0; }
    consumed = s.inpos - (size_t)(s.bitcnt >> 3);
    p = 2 + consumed;
    if (p + 4 != n) return -1;
    adler = ((unsigned int)in[p] << 24) | ((unsigned int)in[p + 1] << 16) |
            ((unsigned int)in[p + 2] << 8) | (unsigned int)in[p + 3];
    if (adler32_calc(out, s.outlen) != adler) return -1;
    *trunc = 0;
    return 0;
}

/* ---------- TLS 客户端层（包 H2：严格链自编 OpenSSL 3.5.10 静态件；fail-closed） ---------- */

struct tls_conn {
    SSL_CTX *ctx;
    SSL *ssl;   /* NULL = 明文 http */
};

static void tls_free(struct tls_conn *tc)
{
    if (tc == NULL) return;
    if (tc->ssl != NULL) SSL_free(tc->ssl);
    if (tc->ctx != NULL) SSL_CTX_free(tc->ctx);
    tc->ssl = NULL;
    tc->ctx = NULL;
}

/* 在剩余 deadline 内等 fd 就绪：0 就绪；1 超时；-1 poll 错误 */
static int tls_wait(int fd, short events, long long deadline)
{
    for (;;) {
        long long r = rem_ms(deadline);
        struct pollfd pfd;
        int pp;
        if (r <= 0) return 1;
        pfd.fd = fd;
        pfd.events = events;
        pfd.revents = 0;
        pp = poll(&pfd, 1, (int)r);
        if (pp > 0) return 0;
        if (pp == 0) return 1;
        if (errno == EINTR) continue;
        return -1;
    }
}

/* TLS 握手（fd 必须非阻塞）。成功 0；失败 -1 并填 reason/detail：
 *   CA 缺失/不可读/0 证书 → tls-verify-failed detail=verify=20（fail-closed）
 *   证书校验失败 → tls-verify-failed detail=verify=<SSL_get_verify_result()>（20/10/62 DNS 名/64 IP 字面量）
 *   握手/协议/对端非 TLS → tls-handshake-failed；超时 → timeout */
static int tls_connect(struct tls_conn *tc, int fd, const struct url *u, long long deadline,
                       char *reason, size_t rcap, char *detail, size_t dcap)
{
    SSL_CTX *ctx;
    SSL *ssl;
    X509_VERIFY_PARAM *param;
    const X509_STORE *store;

    memset(tc, 0, sizeof(*tc));
    reason[0] = '\0';
    detail[0] = '\0';
    ctx = SSL_CTX_new(TLS_client_method());
    if (ctx == NULL) {
        snprintf(reason, rcap, "tls-handshake-failed");
        snprintf(detail, dcap, "host=%s port=%d", u->host, u->port);
        return -1;
    }
    (void)SSL_CTX_set_min_proto_version(ctx, TLS1_2_VERSION);
    SSL_CTX_set_verify(ctx, SSL_VERIFY_PEER, NULL); /* 绝不 SSL_VERIFY_NONE */
    if (g_cafile[0] == '\0' || SSL_CTX_load_verify_locations(ctx, g_cafile, NULL) != 1) {
        SSL_CTX_free(ctx);
        snprintf(reason, rcap, "tls-verify-failed");
        snprintf(detail, dcap, "detail=verify=20 host=%s", u->host);
        return -1;
    }
    store = SSL_CTX_get_cert_store(ctx);
    if (store == NULL || X509_STORE_get0_objects(store) == NULL ||
        sk_X509_OBJECT_num(X509_STORE_get0_objects(store)) <= 0) {
        SSL_CTX_free(ctx);
        snprintf(reason, rcap, "tls-verify-failed");
        snprintf(detail, dcap, "detail=verify=20 host=%s", u->host);
        return -1;
    }
    ssl = SSL_new(ctx);
    if (ssl == NULL) {
        SSL_CTX_free(ctx);
        snprintf(reason, rcap, "tls-handshake-failed");
        snprintf(detail, dcap, "host=%s port=%d", u->host, u->port);
        return -1;
    }
    param = SSL_get0_param(ssl);
    if (u->is_ip) {
        /* IP 字面量：校验 IP SAN（hostname 校验不适用于 IP）；不发 SNI */
        if (X509_VERIFY_PARAM_set1_ip_asc(param, u->host) != 1) goto hs_setup_fail;
    } else {
        X509_VERIFY_PARAM_set_hostflags(param, X509_CHECK_FLAG_NO_PARTIAL_WILDCARDS);
        if (X509_VERIFY_PARAM_set1_host(param, u->host, 0) != 1) goto hs_setup_fail;
        if (SSL_set_tlsext_host_name(ssl, u->host) != 1) goto hs_setup_fail;
    }
    if (SSL_set_fd(ssl, fd) != 1) goto hs_setup_fail;
    SSL_set_connect_state(ssl);
    tc->ctx = ctx;
    tc->ssl = ssl;
    for (;;) {
        int r = SSL_do_handshake(ssl);
        int e, w;
        long vr;
        if (r == 1) return 0;
        e = SSL_get_error(ssl, r);
        if (e == SSL_ERROR_WANT_READ || e == SSL_ERROR_WANT_WRITE) {
            w = tls_wait(fd, (e == SSL_ERROR_WANT_READ) ? POLLIN : POLLOUT, deadline);
            if (w == 0) continue;
            if (w == 1) {
                snprintf(reason, rcap, "timeout");
            } else {
                snprintf(reason, rcap, "tls-handshake-failed");
                snprintf(detail, dcap, "host=%s port=%d", u->host, u->port);
            }
            tls_free(tc);
            return -1;
        }
        vr = (long)SSL_get_verify_result(ssl);
        if (vr != (long)X509_V_OK) {
            snprintf(reason, rcap, "tls-verify-failed");
            snprintf(detail, dcap, "detail=verify=%ld host=%s", vr, u->host);
        } else {
            snprintf(reason, rcap, "tls-handshake-failed");
            snprintf(detail, dcap, "host=%s port=%d", u->host, u->port);
        }
        ERR_clear_error();
        tls_free(tc);
        return -1;
    }

hs_setup_fail:
    ERR_clear_error();
    SSL_free(ssl);
    SSL_CTX_free(ctx);
    snprintf(reason, rcap, "tls-handshake-failed");
    snprintf(detail, dcap, "host=%s port=%d", u->host, u->port);
    return -1;
}

/* 读：>0 字节；0 EOF（含 SSL_ERROR_ZERO_RETURN / 对端无 close_notify 关闭）；-1 错误（errno=ETIMEDOUT 表超时，其余 EIO/bad-response） */
static ssize_t net_read(int fd, struct tls_conn *tc, void *buf, size_t n, long long deadline)
{
    if (tc != NULL && tc->ssl != NULL) {
        for (;;) {
            int want = (n > 16384u) ? 16384 : (int)n;
            int r = SSL_read(tc->ssl, buf, want);
            int e, w;
            if (r > 0) return (ssize_t)r;
            e = SSL_get_error(tc->ssl, r);
            if (e == SSL_ERROR_ZERO_RETURN) return 0;
            if (e == SSL_ERROR_WANT_READ || e == SSL_ERROR_WANT_WRITE) {
                w = tls_wait(fd, (e == SSL_ERROR_WANT_READ) ? POLLIN : POLLOUT, deadline);
                if (w == 0) continue;
                errno = (w == 1) ? ETIMEDOUT : EIO;
                return -1;
            }
            if (e == SSL_ERROR_SYSCALL) {
                if (errno == EINTR) continue;
                if (r == 0 || errno == 0) return 0; /* 对端未发 close_notify 直接关 → 视作 EOF */
                if (errno == EAGAIN || errno == EWOULDBLOCK) {
                    w = tls_wait(fd, POLLIN, deadline);
                    if (w == 0) continue;
                    errno = (w == 1) ? ETIMEDOUT : EIO;
                    return -1;
                }
                errno = EIO;
                return -1;
            }
            ERR_clear_error();
            errno = EIO;
            return -1;
        }
    }
    for (;;) {
        long long r = rem_ms(deadline);
        struct timeval tv;
        ssize_t got;
        if (r <= 0) { errno = ETIMEDOUT; return -1; }
        tv.tv_sec = (time_t)(r / 1000);
        tv.tv_usec = (suseconds_t)((r % 1000) * 1000);
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
        got = recv(fd, buf, n, 0);
        if (got < 0) {
            if (errno == EINTR) continue;
            if (errno == EAGAIN || errno == EWOULDBLOCK) errno = ETIMEDOUT;
        }
        return got;
    }
}

/* 写：>0 已写字节；-1 错误（errno=ETIMEDOUT 表超时） */
static ssize_t net_write(int fd, struct tls_conn *tc, const void *buf, size_t n, long long deadline)
{
    if (tc != NULL && tc->ssl != NULL) {
        for (;;) {
            int want = (n > 16384u) ? 16384 : (int)n;
            int r = SSL_write(tc->ssl, buf, want);
            int e, w;
            if (r > 0) return (ssize_t)r;
            e = SSL_get_error(tc->ssl, r);
            if (e == SSL_ERROR_WANT_READ || e == SSL_ERROR_WANT_WRITE) {
                w = tls_wait(fd, (e == SSL_ERROR_WANT_READ) ? POLLIN : POLLOUT, deadline);
                if (w == 0) continue;
                errno = (w == 1) ? ETIMEDOUT : EIO;
                return -1;
            }
            ERR_clear_error();
            errno = EIO;
            return -1;
        }
    }
    for (;;) {
        ssize_t got = send(fd, buf, n, 0);
        if (got >= 0) return got;
        if (errno == EINTR) continue;
        if (errno == EAGAIN || errno == EWOULDBLOCK) {
            int w = tls_wait(fd, POLLOUT, deadline);
            if (w == 0) continue;
            errno = (w == 1) ? ETIMEDOUT : EIO;
            return -1;
        }
        return -1;
    }
}

/* ---------- HTTP 取数 ---------- */

struct http_result {
    char *body;          /* malloc 的响应体（解压后，最多 max_bytes 字节） */
    size_t len;
    int status;
    int truncated;
    char content_type[256];
    char final_host[NET_HOST_MAX];
    char final_url[NET_URL_MAX + 8];
    char enc[16];        /* identity | gzip | deflate */
    char scheme[8];      /* 包 H2：最终响应（或失败所在跳）的 scheme：http | https */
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
    snprintf(out->scheme, sizeof(out->scheme), "%s",
             (strncasecmp(url_in, "https://", 8) == 0) ? "https" : "http");
    for (hop = 0; hop <= NET_REDIRECT_MAX; hop++) {
        int pr = parse_url(cur, &u);
        int fd = -1;
        struct tls_conn tc;
        struct addrinfo hints, *res = NULL, *ai;
        char portstr[8];
        char req[NET_URL_MAX + 512];
        int reqlen;
        char *hbuf = NULL;
        size_t hlen = 0, hcap = 0;
        char *hdr_end = NULL;
        int status = 0;
        long long content_length = -1;
        int chunked = 0;
        char cenc[64] = "";
        int redirect = 0;
        char location[NET_URL_MAX + 8];
        char ctype[256];
        long long connect_deadline;

        memset(&tc, 0, sizeof(tc));
        location[0] = '\0';
        ctype[0] = '\0';
        if (pr != 0) {
            snprintf(reason, rcap, "bad-url");
            return -1;
        }
        snprintf(out->scheme, sizeof(out->scheme), "%s", u.https ? "https" : "http");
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
                if (!u.https) {
                    /* 明文 http：转回阻塞 + SO_RCVTIMEO 模型；https 保持非阻塞走 SSL + poll(deadline) */
                    int fl2 = fcntl(fd, F_GETFL, 0);
                    if (fl2 >= 0) (void)fcntl(fd, F_SETFL, fl2 & ~O_NONBLOCK);
                }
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
        if (u.https) {
            /* 包 H2：TLS 握手 + 证书/主机名校验（fail-closed；失败即返回，绝不回退明文） */
            if (tls_connect(&tc, fd, &u, deadline, reason, rcap, detail, dcap) != 0) {
                tls_free(&tc);
                close(fd);
                return -1;
            }
        }
        /* 发送请求：GET <path> HTTP/1.0 */
        reqlen = snprintf(req, sizeof(req),
                          "GET %s HTTP/1.0\r\n"
                          "Host: %s\r\n"
                          "User-Agent: aos/1.0\r\n"
                          "Accept: text/html,text/plain;q=0.9,*/*;q=0.5\r\n"
                          "Accept-Encoding: gzip\r\n"
                          "Connection: close\r\n\r\n",
                          u.path, u.authority);
        if (reqlen <= 0 || reqlen >= (int)sizeof(req)) {
            tls_free(&tc);
            close(fd);
            snprintf(reason, rcap, "bad-url");
            return -1;
        }
        {
            int sent = 0;
            while (sent < reqlen) {
                ssize_t n = net_write(fd, &tc, req + sent, (size_t)(reqlen - sent), deadline);
                if (n <= 0) {
                    int terr = errno;
                    tls_free(&tc);
                    close(fd);
                    snprintf(reason, rcap, (terr == ETIMEDOUT) ? "timeout" : "connect-failed");
                    return -1;
                }
                sent += (int)n;
            }
        }
        /* 读响应头（直到 \r\n\r\n，上限 NET_REQHDR_MAX） */
        hcap = 8192;
        hbuf = malloc(hcap);
        if (hbuf == NULL) { tls_free(&tc); close(fd); snprintf(reason, rcap, "bad-response"); return -1; }
        for (;;) {
            ssize_t n;
            if (rem_ms(deadline) <= 0) { snprintf(reason, rcap, "timeout"); goto hop_fail; }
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
            n = net_read(fd, &tc, hbuf + hlen, hcap - hlen - 1, deadline);
            if (n < 0) {
                if (errno == ETIMEDOUT) { snprintf(reason, rcap, "timeout"); goto hop_fail; }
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
                                size_t tl = vlen < sizeof(cenc) - 1 ? vlen : sizeof(cenc) - 1;
                                size_t co = 0;
                                for (size_t k = 0; k < tl; k++) {
                                    unsigned char cc = (unsigned char)val[k];
                                    if (cc == '\r' || cc == '\n') continue;
                                    cenc[co++] = (char)tolower(cc);
                                }
                                cenc[co] = '\0';
                                trim_inplace(cenc);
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
                    if (rr != 0) { snprintf(reason, rcap, "bad-url"); goto hop_fail; }
                    /* 包 H2：https → http 重定向降级一律拒绝；http → https 升级允许 */
                    if (u.https && strncasecmp(next, "http://", 7) == 0) {
                        snprintf(reason, rcap, "tls-downgrade");
                        goto hop_fail;
                    }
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
                size_t omax = cap;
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
                    ssize_t n;
                    char tmp[65536];
                    if (content_length >= 0 && (long long)blen >= content_length) break;
                    if (blen >= cap) {
                        /* 探一个字节判断是否还有更多数据（truncated=1；TLS 允许 close_notify 后 EOF） */
                        if (content_length >= 0 && (long long)blen >= content_length) break;
                        if (rem_ms(deadline) <= 0) { snprintf(reason, rcap, "timeout"); free(body); goto hop_fail; }
                        n = net_read(fd, &tc, tmp, 1, deadline);
                        if (n > 0) truncated = 1;
                        else if (n < 0 && errno == ETIMEDOUT) {
                            /* 探字节超时：与既有明文语义一致（探不到更多即按已读满结束） */
                            truncated = 0;
                        }
                        break;
                    }
                    if (rem_ms(deadline) <= 0) { snprintf(reason, rcap, "timeout"); free(body); goto hop_fail; }
                    {
                        size_t want = cap - blen;
                        if (want > sizeof(tmp)) want = sizeof(tmp);
                        n = net_read(fd, &tc, tmp, want, deadline);
                    }
                    if (n < 0) {
                        if (errno == ETIMEDOUT) { snprintf(reason, rcap, "timeout"); free(body); goto hop_fail; }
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
                /* 包 H15：Content-Encoding 解压（独立输出缓冲，上限同 --max-bytes） */
                {
                    const char *enc = "identity";
                    unsigned char *dout = NULL;
                    size_t dlen = blen;
                    int dtr = 0;
                    if (cenc[0] == '\0' || strcmp(cenc, "identity") == 0) {
                        enc = "identity";
                    } else if (strcmp(cenc, "gzip") == 0 || strcmp(cenc, "x-gzip") == 0) {
                        int dr;
                        enc = "gzip";
                        dout = malloc(omax + 1);
                        if (dout == NULL) { free(body); snprintf(reason, rcap, "bad-response"); goto hop_fail; }
                        dr = gzip_decode((const unsigned char *)body, blen, dout, omax, &dlen, &dtr);
                        if (dr != 0) {
                            free(dout);
                            free(body);
                            snprintf(reason, rcap, "bad-encoding");
                            snprintf(detail, dcap, "encoding=gzip");
                            goto hop_fail;
                        }
                    } else if (strcmp(cenc, "deflate") == 0) {
                        int dr;
                        enc = "deflate";
                        dout = malloc(omax + 1);
                        if (dout == NULL) { free(body); snprintf(reason, rcap, "bad-response"); goto hop_fail; }
                        dr = zlib_decode((const unsigned char *)body, blen, dout, omax, &dlen, &dtr);
                        if (dr != 0) {
                            free(dout);
                            free(body);
                            snprintf(reason, rcap, "bad-encoding");
                            snprintf(detail, dcap, "encoding=deflate");
                            goto hop_fail;
                        }
                    } else {
                        char csafe[64];
                        clean_field(cenc, csafe, sizeof(csafe), 47u);
                        free(body);
                        snprintf(reason, rcap, "unsupported-encoding");
                        snprintf(detail, dcap, "encoding=%s", csafe);
                        goto hop_fail;
                    }
                    if (dout != NULL) {
                        free(body);
                        body = (char *)dout;
                        blen = dlen;
                    }
                    if (dtr) truncated = 1;
                    body[blen] = '\0';
                    snprintf(out->enc, sizeof(out->enc), "%s", enc);
                }
                out->body = body;
                out->len = blen;
                out->status = status;
                out->truncated = truncated;
                snprintf(out->content_type, sizeof(out->content_type), "%s", ctype);
                snprintf(out->final_host, sizeof(out->final_host), "%s", u.host);
                snprintf(out->final_url, sizeof(out->final_url), "%s", cur);
                tls_free(&tc);
                close(fd);
                free(hbuf);
                return 0;
            }
            /* 重定向：丢弃连接，跟下一跳 */
            tls_free(&tc);
            close(fd);
            free(hbuf);
            fd = -1;
            hbuf = NULL;
            continue;
        }
    hop_fail:
        tls_free(&tc);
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
    size_t limit = len < 4096 ? len : 4096;
    char tmp[4097];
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

/* 规范化 charset（已小写）：utf-8|utf8|us-ascii|ascii → "utf-8"；gbk|gb2312|x-gbk|cp936|gb_2312-80 → "gbk"；
 * 空 → "utf-8"（缺省）；其它返回 0（不支持） */
static int charset_normalize(const char *cs, char *out, size_t cap)
{
    if (cs == NULL || cs[0] == '\0') { snprintf(out, cap, "utf-8"); return 1; }
    if (strcmp(cs, "utf-8") == 0 || strcmp(cs, "utf8") == 0 ||
        strcmp(cs, "us-ascii") == 0 || strcmp(cs, "ascii") == 0) {
        snprintf(out, cap, "utf-8");
        return 1;
    }
    if (strcmp(cs, "gbk") == 0 || strcmp(cs, "gb2312") == 0 || strcmp(cs, "x-gbk") == 0 ||
        strcmp(cs, "cp936") == 0 || strcmp(cs, "gb_2312-80") == 0) {
        snprintf(out, cap, "gbk");
        return 1;
    }
    return 0;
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

/* 非法 UTF-8 序列替换为 U+FFFD（EF BF BD）；返回 malloc 的新缓冲（*out_n 字节数，*bad 替换计数） */
static char *utf8_sanitize(const char *in, size_t n, size_t *out_n, size_t *bad)
{
    size_t cap = n * 3 + 16;
    char *out = malloc(cap);
    size_t o = 0;
    size_t i = 0;
    size_t nbad = 0;
    if (out == NULL) return NULL;
    while (i < n) {
        size_t sl = utf8_seq_len((const unsigned char *)in + i, n - i);
        if (sl == 0) {
            if (o + 3 >= cap) { char *nb = realloc(out, cap * 2 + 16); if (nb == NULL) { free(out); return NULL; } out = nb; cap = cap * 2 + 16; }
            out[o++] = (char)0xEF; out[o++] = (char)0xBF; out[o++] = (char)0xBD;
            nbad++;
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
    if (bad != NULL) *bad = nbad;
    return out;
}

static size_t utf8_encode(unsigned long cp, char out[5]);

/* GBK/GB2312 → UTF-8（表 aos-gbk-table.h）。返回 malloc 的 UTF-8 缓冲（*out_n 字节数，*bad 替换计数）。
 *   ASCII(<0x80) 原样；lead 0x81..0xFE 且 trail 0x40..0xFE(≠0x7F)：
 *     lead 0xA1..0xF7 ∧ trail 0xA1..0xFE ∧ 表项≠0 → 该码点 UTF-8；否则 U+FFFD 且 bad++（消费 2 字节）
 *   lead 合法 trail 非法 → U+FFFD bad++（消费 1 字节）；0x80/0xFF 等 → U+FFFD bad++ */
static char *gbk_to_utf8(const char *in, size_t n, size_t *out_n, size_t *bad)
{
    size_t cap = n * 3 + 16;
    char *out = malloc(cap);
    size_t o = 0, i = 0, nbad = 0;
    if (out == NULL) return NULL;
    while (i < n) {
        unsigned char c = (unsigned char)in[i];
        if (c < 0x80) {
            if (o + 1 >= cap) { char *nb = realloc(out, cap * 2 + 16); if (nb == NULL) { free(out); return NULL; } out = nb; cap = cap * 2 + 16; }
            out[o++] = (char)c;
            i++;
            continue;
        }
        if (c >= 0x81 && c <= 0xFE) {
            unsigned int t = (i + 1 < n) ? (unsigned char)in[i + 1] : 0;
            if (i + 1 < n && t >= 0x40 && t <= 0xFE && t != 0x7F) {
                unsigned int u = 0;
                if (c >= GB2312_LEAD_MIN && c <= GB2312_LEAD_MAX && t >= GB2312_TRAIL_MIN && t <= GB2312_TRAIL_MAX) {
                    u = gb2312_ucs[(c - GB2312_LEAD_MIN) * GB2312_TRAILS + (t - GB2312_TRAIL_MIN)];
                }
                if (o + 4 >= cap) { char *nb = realloc(out, cap * 2 + 16); if (nb == NULL) { free(out); return NULL; } out = nb; cap = cap * 2 + 16; }
                if (u != 0) {
                    char enc[5];
                    size_t el = utf8_encode(u, enc);
                    memcpy(out + o, enc, el);
                    o += el;
                } else {
                    out[o++] = (char)0xEF; out[o++] = (char)0xBF; out[o++] = (char)0xBD;
                    nbad++;
                }
                i += 2;
                continue;
            }
            /* lead 合法但 trail 非法/缺失：消费 1 字节 */
            if (o + 4 >= cap) { char *nb = realloc(out, cap * 2 + 16); if (nb == NULL) { free(out); return NULL; } out = nb; cap = cap * 2 + 16; }
            out[o++] = (char)0xEF; out[o++] = (char)0xBF; out[o++] = (char)0xBD;
            nbad++;
            i++;
            continue;
        }
        /* 0x80 / 0xFF 等孤立字节 */
        if (o + 4 >= cap) { char *nb = realloc(out, cap * 2 + 16); if (nb == NULL) { free(out); return NULL; } out = nb; cap = cap * 2 + 16; }
        out[o++] = (char)0xEF; out[o++] = (char)0xBF; out[o++] = (char)0xBD;
        nbad++;
        i++;
    }
    out[o] = '\0';
    *out_n = o;
    if (bad != NULL) *bad = nbad;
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

/* ---------- 链接收集（包 H15：read 的 <a href>） ---------- */

struct link_list {
    char **v;
    size_t n;
    size_t cap;
};

struct link_final {
    char *v[NET_LINKS_MAX];
    size_t n;
};

static void link_add(struct link_list *l, const char *s, size_t len)
{
    char *cp;
    if (l == NULL || l->n >= NET_LINKS_RAW_MAX) return;
    if (l->n == l->cap) {
        size_t nc = l->cap ? l->cap * 2 : 32;
        char **nv = realloc(l->v, nc * sizeof(char *));
        if (nv == NULL) return;
        l->v = nv;
        l->cap = nc;
    }
    cp = malloc(len + 1u);
    if (cp == NULL) return;
    memcpy(cp, s, len);
    cp[len] = '\0';
    l->v[l->n++] = cp;
}

static void link_list_free(struct link_list *l)
{
    if (l == NULL) return;
    for (size_t i = 0; i < l->n; i++) free(l->v[i]);
    free(l->v);
    l->v = NULL;
    l->n = 0;
    l->cap = 0;
}

static void link_final_free(struct link_final *l)
{
    for (size_t i = 0; i < l->n; i++) free(l->v[i]);
    l->n = 0;
}

/* href 属性值实体解码（&amp; 等，复用 decode_entity） */
static void href_decode(const char *raw, size_t len, char *out, size_t cap)
{
    size_t o = 0, i = 0;
    while (i < len && o + 1 < cap) {
        if (raw[i] == '&') {
            char ent[5];
            size_t el = decode_entity(raw + i, len - i, ent);
            if (el > 0) {
                if (o + el < cap) { memcpy(out + o, ent, el); o += el; }
                i++;
                while (i < len && raw[i] != ';') i++;
                i++;
                continue;
            }
        }
        out[o++] = raw[i++];
    }
    out[o] = '\0';
}

/* 链接候选过滤：空/#片段/含空白控制字符/非 http(s) 的其它 scheme → 丢弃 */
static int href_candidate_ok(const char *h)
{
    if (h[0] == '\0' || h[0] == '#') return 0;
    for (const unsigned char *p = (const unsigned char *)h; *p; p++) {
        if (*p <= 0x20 || *p == 0x7f) return 0;
    }
    if (strncasecmp(h, "http://", 7) == 0 || strncasecmp(h, "https://", 8) == 0) return 1;
    {
        const char *p = h;
        if (!isalpha((unsigned char)*p)) return 1; /* 相对路径 / ?query / //host */
        p++;
        while (isalnum((unsigned char)*p) || *p == '+' || *p == '-' || *p == '.') p++;
        if (*p == ':') return 0; /* javascript: / mailto: / tel: / data: … */
        return 1;
    }
}

/* 原始 href 列表 → 按最终响应 URL 解析为绝对 http://，去重（保首现），上限 NET_LINKS_MAX */
static void links_resolve(const struct link_list *raw, const char *base, struct link_final *out)
{
    out->n = 0;
    for (size_t i = 0; i < raw->n; i++) {
        char href[NET_URL_MAX + 1];
        char res[NET_URL_MAX + 16];
        size_t hl;
        int dup = 0;
        if (strlen(raw->v[i]) > NET_URL_MAX) continue;
        href_decode(raw->v[i], strlen(raw->v[i]), href, sizeof(href));
        hl = strlen(href);
        while (hl > 0 && is_ws_byte((unsigned char)href[hl - 1])) href[--hl] = '\0';
        {
            char *t = href;
            while (is_ws_byte((unsigned char)*t)) t++;
            if (t != href) memmove(href, t, strlen(t) + 1u);
        }
        if (!href_candidate_ok(href)) continue;
        if (resolve_location(base, href, res, sizeof(res)) != 0) continue;
        if (strncmp(res, "http://", 7) != 0 || strlen(res) > NET_URL_MAX) continue;
        for (size_t k = 0; k < out->n; k++) {
            if (strcmp(out->v[k], res) == 0) { dup = 1; break; }
        }
        if (dup) continue;
        if (out->n >= NET_LINKS_MAX) break;
        out->v[out->n] = strdup(res);
        if (out->v[out->n] == NULL) break;
        out->n++;
    }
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
    struct link_list *links;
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

/* 解析一个标签（i 指向 '<' 之后）。返回 '>' 之后的位置，并在 name 写入小写标签名。
 * 若 has_href 非 NULL：捕获首个 href 属性原始值（标签/属性名大小写不敏感；双引号/单引号/无引号；
 * `=` 两侧空白容忍）；*has_href 置 1 时 href 为原始值（尚未实体解码）。 */
static size_t parse_tag_ex(const char *h, size_t n, size_t i, char *name, size_t ncap, int *closing,
                           char *href, size_t hcap, int *has_href)
{
    size_t o = 0;
    *closing = 0;
    if (has_href != NULL) *has_href = 0;
    if (href != NULL && hcap > 0) href[0] = '\0';
    if (i < n && h[i] == '/') { *closing = 1; i++; }
    while (i < n && (isalnum((unsigned char)h[i]) || h[i] == '-' || h[i] == ':')) {
        if (o + 1 < ncap) name[o++] = (char)tolower((unsigned char)h[i]);
        i++;
    }
    name[o] = '\0';
    /* 属性扫描（容忍引号内的 '>'） */
    while (i < n) {
        size_t a0, alen, vlen = 0;
        const char *vstart = NULL;
        while (i < n && (h[i] == ' ' || h[i] == '\t' || h[i] == '\r' || h[i] == '\n' || h[i] == '/')) i++;
        if (i >= n) return n;
        if (h[i] == '>') return i + 1;
        a0 = i;
        while (i < n && h[i] != '=' && h[i] != '>' && h[i] != '/' && !isspace((unsigned char)h[i])) i++;
        alen = i - a0;
        while (i < n && (h[i] == ' ' || h[i] == '\t' || h[i] == '\r' || h[i] == '\n')) i++;
        if (i < n && h[i] == '=') {
            i++;
            while (i < n && (h[i] == ' ' || h[i] == '\t' || h[i] == '\r' || h[i] == '\n')) i++;
            if (i < n && (h[i] == '"' || h[i] == '\'')) {
                char q = h[i++];
                vstart = h + i;
                while (i < n && h[i] != q) i++;
                vlen = (size_t)((h + i) - vstart);
                if (i < n) i++; /* 跳过闭引号 */
            } else {
                vstart = h + i;
                while (i < n && h[i] != '>' && !isspace((unsigned char)h[i])) i++;
                vlen = (size_t)((h + i) - vstart);
            }
        }
        if (alen == 4 && vstart != NULL && has_href != NULL && !*has_href &&
            tolower((unsigned char)h[a0]) == 'h' && tolower((unsigned char)h[a0 + 1]) == 'r' &&
            tolower((unsigned char)h[a0 + 2]) == 'e' && tolower((unsigned char)h[a0 + 3]) == 'f') {
            size_t cp = vlen < hcap - 1 ? vlen : hcap - 1;
            if (href != NULL && hcap > 0) {
                memcpy(href, vstart, cp);
                href[cp] = '\0';
            }
            *has_href = 1;
        }
        if (alen == 0 && (i < n && h[i] != '=' && h[i] != '>' && h[i] != '/')) i++; /* 保证前进 */
    }
    return n;
}

static size_t parse_tag(const char *h, size_t n, size_t i, char *name, size_t ncap, int *closing)
{
    return parse_tag_ex(h, n, i, name, ncap, closing, NULL, 0, NULL);
}

/* 返回 malloc 的 title/body（UTF-8），*out_truncated 置截断标志；links 非 NULL 时收集 <a href> 原始值 */
static void html_to_text(const char *h, size_t n, size_t body_cap, struct link_list *links,
                         char **out_title, char **out_body, int *out_truncated)
{
    struct html_ctx c;
    size_t i = 0;
    memset(&c, 0, sizeof(c));
    c.body_cap = body_cap;
    c.links = links;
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
                    int closing = 0, has_href = 0;
                    char name[24];
                    char href[NET_URL_MAX + 1];
                    size_t j = parse_tag_ex(h, n, i + 1, name, sizeof(name), &closing, href, sizeof(href), &has_href);
                    if (name[0] == '\0') { /* 不是真标签：按字面 '<' 处理 */
                        body_text(&c, "<", 1);
                        i++;
                        continue;
                    }
                    if (!closing && has_href && strcmp(name, "a") == 0 && c.links != NULL) {
                        link_add(c.links, href, strlen(href));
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
            "  aos-net [--state-dir DIR] [--core-sock PATH] [--cacert FILE] fetch --url URL [--actor A] [--rule R] [--out FILE] [--max-bytes N] [--timeout S]\n"
            "  aos-net [--state-dir DIR] [--core-sock PATH] [--cacert FILE] read  (--url URL | --query TEXT) [--search TPL] [--url-out FILE] [--links-out FILE]\n"
            "          [--actor A] [--rule R] [--out FILE] [--max-bytes N] [--timeout S]\n"
            "  aos-net resolve --query TEXT [--search TPL]\n"
            "  --cacert FILE: https CA bundle (env AOS_NET_CAFILE, default /etc/ssl/certs/ca-certificates.crt);\n"
            "  TLS verification is always enforced (no --insecure, no plaintext fallback).\n");
}

int main(int argc, char **argv)
{
    const char *cmd = NULL;
    const char *state_dir = NULL, *core_sock = NULL, *url = NULL, *actor = "desktop";
    const char *rule = "web", *out_file = NULL;
    const char *query = NULL, *search_tpl = NULL, *url_out = NULL, *links_out = NULL;
    const char *cacert_opt = NULL;
    char resolved[NET_URL_MAX + 8];
    int have_resolved = 0;
    unsigned long long max_bytes = NET_DEFAULT_MAX;
    int timeout_s = 10;
    char caps_dir[NET_PATH_MAX], goal_dir[NET_PATH_MAX];
    char cap[16];
    int is_fetch, is_resolve;
    long long t0 = now_ms();
    char host_s[NET_HOST_MAX];
    char san_actor[40], san_rule[56];
    int rc = 0;

    for (int i = 1; i < argc; i++) {
        const char *a = argv[i];
        if (strcmp(a, "--state-dir") == 0 && i + 1 < argc) { state_dir = argv[++i]; }
        else if (strcmp(a, "--core-sock") == 0 && i + 1 < argc) { core_sock = argv[++i]; }
        else if (strcmp(a, "--url") == 0 && i + 1 < argc) { url = argv[++i]; }
        else if (strcmp(a, "--cacert") == 0 && i + 1 < argc) { cacert_opt = argv[++i]; }
        else if (strcmp(a, "--query") == 0 && i + 1 < argc) { query = argv[++i]; }
        else if (strcmp(a, "--search") == 0 && i + 1 < argc) { search_tpl = argv[++i]; }
        else if (strcmp(a, "--url-out") == 0 && i + 1 < argc) { url_out = argv[++i]; }
        else if (strcmp(a, "--links-out") == 0 && i + 1 < argc) { links_out = argv[++i]; }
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
    if (cmd == NULL || (strcmp(cmd, "fetch") != 0 && strcmp(cmd, "read") != 0 && strcmp(cmd, "resolve") != 0)) {
        usage();
        return 2;
    }
    is_fetch = strcmp(cmd, "fetch") == 0;
    is_resolve = strcmp(cmd, "resolve") == 0;
    /* 包 H2：CA bundle 优先级 --cacert > env AOS_NET_CAFILE > /etc/ssl/certs/ca-certificates.crt（仅 https 使用） */
    {
        const char *env_ca = getenv("AOS_NET_CAFILE");
        if (cacert_opt != NULL && cacert_opt[0] != '\0') {
            snprintf(g_cafile, sizeof(g_cafile), "%s", cacert_opt);
        } else if (env_ca != NULL && env_ca[0] != '\0') {
            snprintf(g_cafile, sizeof(g_cafile), "%s", env_ca);
        } else {
            snprintf(g_cafile, sizeof(g_cafile), "%s", NET_TLS_DEFAULT_CA);
        }
    }
    /* resolve 子命令：确定性 NL→URL；不查租约、不联网、不审计 */
    if (is_resolve) {
        char rsn[64];
        long long ms;
        const char *rsch = "http";
        if (query == NULL) {
            usage();
            return 2;
        }
        if ((query != NULL && strncasecmp(query, "https://", 8) == 0) ||
            (search_tpl != NULL && strncasecmp(search_tpl, "https://", 8) == 0)) rsch = "https";
        if (resolve_query(query, search_tpl, resolved, sizeof(resolved), rsn, sizeof(rsn)) != 0) {
            fprintf(stderr, "NET_ERR reason=%s host=- status=0 bytes=0 ms=%lld scheme=%s\n", rsn,
                    now_ms() - t0, rsch);
            return 4;
        }
        ms = now_ms() - t0;
        printf("%s\n", resolved);
        fflush(stdout);
        fprintf(stderr, "NET_RESOLVE ok=1 url=%s ms=%lld\n", resolved, ms);
        return 0;
    }
    if (!is_fetch && url != NULL && url[0] != '\0' && query != NULL) {
        /* read：--url 与 --query 同给 → usage */
        usage();
        return 2;
    }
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

    const char *sch = "http";
    if ((url != NULL && strncasecmp(url, "https://", 8) == 0) ||
        (query != NULL && strncasecmp(query, "https://", 8) == 0) ||
        (search_tpl != NULL && strncasecmp(search_tpl, "https://", 8) == 0)) sch = "https";
    if (!name_ok(actor, 31u) || !name_ok(rule, 47u)) {
        fprintf(stderr, "NET_ERR reason=bad-args actor=%s rule=%s scheme=%s\n", san_actor, san_rule, sch);
        return 4;
    }
    /* fail-closed 租约校验（最先；无租约时不解析/不联网/不写 url-out） */
    if (!lease_present(caps_dir, cap, rule)) {
        fprintf(stderr, "NET_DENY reason=no-lease cap=%s rule=%s actor=%s\n", cap, rule, actor);
        audit(cap, "deny", actor, rule, "-", 0, 0, 0, now_ms() - t0, "no-lease", sch);
        return 3;
    }
    if (!is_fetch && query != NULL) {
        /* read --query：确定性 NL→URL（stderr 先打 NET_RESOLVE 再继续取数） */
        char rsn[64];
        if (resolve_query(query, search_tpl, resolved, sizeof(resolved), rsn, sizeof(rsn)) != 0) {
            long long ms = now_ms() - t0;
            fprintf(stderr, "NET_ERR reason=%s host=- status=0 bytes=0 ms=%lld scheme=%s\n", rsn, ms, sch);
            audit(cap, "err", actor, rule, "-", 0, 0, 0, ms, rsn, sch);
            return 4;
        }
        have_resolved = 1;
        url = resolved;
        sch = (strncasecmp(resolved, "https://", 8) == 0) ? "https" : "http";
        fprintf(stderr, "NET_RESOLVE ok=1 url=%s ms=%lld\n", resolved, now_ms() - t0);
    }
    if (url == NULL || url[0] == '\0') {
        long long ms = now_ms() - t0;
        fprintf(stderr, "NET_ERR reason=bad-url host=- status=0 bytes=0 ms=%lld scheme=%s\n", ms, sch);
        audit(cap, "err", actor, rule, "-", 0, 0, 0, ms, "bad-url", sch);
        return 4;
    }
    sch = (strncasecmp(url, "https://", 8) == 0) ? "https" : "http";
    if (url_out != NULL && url_out[0] != '\0') {
        /* 解析出的 URL 原文（无尾部换行），在 fetch 之前落盘 */
        if (write_file_atomic(url_out, url, strlen(url)) != 0) {
            long long ms = now_ms() - t0;
            fprintf(stderr, "NET_ERR reason=write-failed host=- status=0 bytes=0 ms=%lld scheme=%s\n", ms, sch);
            audit(cap, "err", actor, rule, "-", 0, 0, 0, ms, "write-failed", sch);
            return 4;
        }
    }

    {
        struct http_result hr;
        char reason[64], detail[200];
        memset(&hr, 0, sizeof(hr));
        if (http_fetch(url, max_bytes, timeout_s, &hr, reason, sizeof(reason), detail, sizeof(detail)) != 0) {
            long long ms = now_ms() - t0;
            const char *hsch = hr.scheme[0] ? hr.scheme : sch;
            if (detail[0] != '\0') {
                fprintf(stderr, "NET_ERR reason=%s %s ms=%lld scheme=%s\n", reason, detail, ms, hsch);
            } else {
                fprintf(stderr, "NET_ERR reason=%s host=- status=0 bytes=0 ms=%lld scheme=%s\n", reason, ms, hsch);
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
            audit(cap, "err", actor, rule, host_s, 0, 0, 0, ms, reason, hsch);
            return 4;
        }
        sch = hr.scheme[0] ? hr.scheme : sch;
        snprintf(host_s, sizeof(host_s), "%s", hr.final_host[0] ? hr.final_host : "-");

        if (is_fetch) {
            long long ms = now_ms() - t0;
            int wrc;
            if (out_file != NULL && out_file[0] != '\0') {
                wrc = write_file_atomic(out_file, hr.body, hr.len);
                if (wrc != 0) {
                    fprintf(stderr, "NET_ERR reason=write-failed host=%s status=%d bytes=0 ms=%lld scheme=%s\n",
                            host_s, hr.status, ms, sch);
                    audit(cap, "err", actor, rule, host_s, hr.status, 0, 0, ms, "write-failed", sch);
                    free(hr.body);
                    return 4;
                }
            } else {
                if (hr.len > 0 && fwrite(hr.body, 1, hr.len, stdout) != hr.len) {
                    fprintf(stderr, "NET_ERR reason=write-failed host=%s status=%d bytes=0 ms=%lld scheme=%s\n",
                            host_s, hr.status, ms, sch);
                    audit(cap, "err", actor, rule, host_s, hr.status, 0, 0, ms, "write-failed", sch);
                    free(hr.body);
                    return 4;
                }
                fflush(stdout);
            }
            fprintf(stderr, "NET_FETCH ok=1 status=%d bytes=%zu truncated=%d ms=%lld enc=%s scheme=%s\n",
                    hr.status, hr.len, hr.truncated ? 1 : 0, ms, hr.enc[0] ? hr.enc : "identity", sch);
            audit(cap, "ok", actor, rule, host_s, hr.status, (unsigned long long)hr.len,
                  hr.truncated, ms, NULL, sch);
            free(hr.body);
            return 0;
        }
        /* read：charset → GBK/UTF-8 → HTML→文本（+ 链接提取） */
        {
            char cs[64] = "";
            char csn[16] = "utf-8";
            long long ms;
            char *san = NULL;
            size_t san_n = 0, bad = 0;
            char *title = NULL, *body = NULL;
            int body_trunc = 0;
            struct sbuf outp;
            unsigned long long chars = 0;
            size_t out_cap;
            size_t title_len = 0;
            int any_trunc;
            struct link_list raw_links;
            struct link_final links;
            struct sbuf linkbuf;
            size_t nl;
            memset(&raw_links, 0, sizeof(raw_links));
            memset(&links, 0, sizeof(links));
            memset(&linkbuf, 0, sizeof(linkbuf));
            charset_extract_header(hr.content_type, cs, sizeof(cs));
            if (cs[0] == '\0') charset_extract_meta(hr.body, hr.len, cs, sizeof(cs));
            if (!charset_normalize(cs, csn, sizeof(csn))) {
                char csafe[64];
                clean_field(cs, csafe, sizeof(csafe), 31u);
                ms = now_ms() - t0;
                fprintf(stderr, "NET_ERR reason=unsupported-charset charset=%s host=%s status=%d bytes=%zu ms=%lld scheme=%s\n",
                        csafe, host_s, hr.status, hr.len, ms, sch);
                audit(cap, "err", actor, rule, host_s, hr.status, (unsigned long long)hr.len, 0, ms,
                      "unsupported-charset", sch);
                free(hr.body);
                return 4;
            }
            if (strcmp(csn, "gbk") == 0) {
                san = gbk_to_utf8(hr.body, hr.len, &san_n, &bad);
            } else {
                san = utf8_sanitize(hr.body, hr.len, &san_n, &bad);
            }
            if (san == NULL) {
                ms = now_ms() - t0;
                fprintf(stderr, "NET_ERR reason=bad-response host=%s status=%d bytes=0 ms=%lld scheme=%s\n",
                        host_s, hr.status, ms, sch);
                audit(cap, "err", actor, rule, host_s, hr.status, 0, 0, ms, "bad-response", sch);
                free(hr.body);
                return 4;
            }
            out_cap = NET_READ_TEXT_MAX;
            if (max_bytes < out_cap) out_cap = (size_t)max_bytes;
            html_to_text(san, san_n, out_cap, &raw_links, &title, &body, &body_trunc);
            free(san);
            /* 链接：按最终响应 URL 解析、过滤、去重、上限 64 */
            links_resolve(&raw_links, hr.final_url, &links);
            link_list_free(&raw_links);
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
            /* --links-out 内容（每行 "<1-based idx>\t<url>\n"；0 链接 = 空文件） */
            for (size_t i = 0; i < links.n; i++) {
                char num[24];
                int nn = snprintf(num, sizeof(num), "%zu\t", i + 1);
                if (nn > 0) sb_putn(&linkbuf, num, (size_t)nn);
                sb_putn(&linkbuf, links.v[i], strlen(links.v[i]));
                sb_putn(&linkbuf, "\n", 1);
            }
            nl = linkbuf.n;
            ms = now_ms() - t0;
            if (out_file != NULL && out_file[0] != '\0') {
                if (write_file_atomic(out_file, outp.p ? outp.p : "", outp.n) != 0) {
                    fprintf(stderr, "NET_ERR reason=write-failed host=%s status=%d bytes=0 ms=%lld scheme=%s\n",
                            host_s, hr.status, ms, sch);
                    audit(cap, "err", actor, rule, host_s, hr.status, 0, 0, ms, "write-failed", sch);
                    free(title); free(body); free(outp.p); free(linkbuf.p); free(hr.body);
                    link_final_free(&links);
                    return 4;
                }
            } else {
                if (outp.n > 0 && fwrite(outp.p, 1, outp.n, stdout) != outp.n) {
                    fprintf(stderr, "NET_ERR reason=write-failed host=%s status=%d bytes=0 ms=%lld scheme=%s\n",
                            host_s, hr.status, ms, sch);
                    audit(cap, "err", actor, rule, host_s, hr.status, 0, 0, ms, "write-failed", sch);
                    free(title); free(body); free(outp.p); free(linkbuf.p); free(hr.body);
                    link_final_free(&links);
                    return 4;
                }
                fflush(stdout);
            }
            if (links_out != NULL && links_out[0] != '\0') {
                if (write_file_atomic(links_out, linkbuf.p ? linkbuf.p : "", nl) != 0) {
                    fprintf(stderr, "NET_ERR reason=write-failed host=%s status=%d bytes=0 ms=%lld scheme=%s\n",
                            host_s, hr.status, ms, sch);
                    audit(cap, "err", actor, rule, host_s, hr.status, 0, 0, ms, "write-failed", sch);
                    free(title); free(body); free(outp.p); free(linkbuf.p); free(hr.body);
                    link_final_free(&links);
                    return 4;
                }
            }
            fprintf(stderr,
                    "NET_READ ok=1 status=%d bytes=%zu chars=%llu truncated=%d title_bytes=%zu ms=%lld host=%s enc=%s charset=%s bad=%zu links=%zu scheme=%s\n",
                    hr.status, hr.len, chars, any_trunc ? 1 : 0, title_len, ms, host_s,
                    hr.enc[0] ? hr.enc : "identity", csn, bad, links.n, sch);
            audit(cap, "ok", actor, rule, host_s, hr.status, (unsigned long long)hr.len,
                  any_trunc, ms, NULL, sch);
            free(title); free(body); free(outp.p); free(linkbuf.p); free(hr.body);
            link_final_free(&links);
            (void)rc;
            (void)have_resolved;
            return 0;
        }
    }
}
