/*
 * aos-caps — AOS 能力发现 / 授权租约 CLI（包 E，G6/G8）
 *
 * 状态根：AOS_CAP_STATE_DIR（默认 /var/lib/aos/goal/caps，与 goald 状态目录
 * /var/lib/aos/goal 同根）。所有数据落盘、跨重启保持，全部经由 will 账本审计：
 *   caps/manifest.jsonl   能力发现清单
 *   caps/leases.jsonl     当前租约表（cap\t<name>\trule\t<id>\tactor\t<actor>\tgranted\t<ts>）
 *   caps/grants.jsonl     授权/释放追加审计行
 *   caps/notify-lan.json  手机 LAN 通知端点（0600 root:root）
 *
 * 用法：
 *   aos-caps [--state-dir DIR] [--core-sock PATH] discover
 *   aos-caps [--state-dir DIR] [--core-sock PATH] resolve --need NAME
 *   aos-caps [--state-dir DIR] [--core-sock PATH] grant --for-rule ID --cap NAME \
 *            --actor ACTOR --reason TEXT
 *   aos-caps [--state-dir DIR] [--core-sock PATH] grant-auto --for-rule ID [--actor ACTOR]
 *   aos-caps [--state-dir DIR] [--core-sock PATH] release --for-rule ID [--cap NAME]
 *   aos-caps [--state-dir DIR] status
 *
 * --state-dir DIR：若 basename 为 "caps"，则 DIR 为 caps 根、父目录为 goal 根；
 * 否则 DIR 为 goal 根、caps 根 = DIR/caps。两种形态均与集成调用兼容。
 *
 * 本文件只依赖 libc（严格链 cross2 GCC 15.2.0 + sysroot-p6 编译）。
 */

#define _GNU_SOURCE
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <netinet/in.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/statvfs.h>
#include <sys/time.h>
#include <sys/types.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>

#define CAP_LINE_MAX       1024
#define CAP_PATH_MAX       600
#define CAP_NAME_MAX       64
#define CAP_KIND_MAX       16
#define CAP_SOURCE_MAX     64
#define CAP_DETAIL_MAX     128
#define CAP_ACTOR_MAX      32
#define CAP_RULE_MAX       48
#define CAP_REASON_MAX     255
#define CAP_VALUE_MAX      255
#define CAP_MAX_CAPS       256
#define CAP_MAX_LEASES     128
#define CAP_MAX_ACTORS     8
#define CAP_MAX_ALLOW      8
#define CAP_MAX_RULES      64
#define CAP_SUFFIX_MAX     48
#define CAP_DEFAULT_CAPS_DIR  "/var/lib/aos/goal/caps"
#define CAP_DEFAULT_CORE_SOCK "/run/aos/aos-core.sock"
#define CAP_NOTIFY_BIN      "/usr/bin/aos-notify-d"
#define CAP_NET_BIN         "/usr/bin/aos-net"

struct cap_entry {
    char name[CAP_NAME_MAX];
    char kind[CAP_KIND_MAX];
    char source[CAP_SOURCE_MAX];
    char detail[CAP_DETAIL_MAX];
    int available;
};

struct lease {
    char cap[CAP_NAME_MAX];
    char rule[CAP_RULE_MAX];
    char actor[CAP_ACTOR_MAX];
    long long granted;
};

struct policy {
    char cap_actors[CAP_MAX_ACTORS][128];
    int n_cap_actors;
    int max_leases;
    char notify_lan_allow[CAP_MAX_ALLOW][128];
    int n_allow;
};

struct endpoint {
    char host[96];
    int port;
    char path[160];
    char token[128];
    int valid;
    char reason[CAP_DETAIL_MAX];
};

/* ---------- 基础工具 ---------- */

static void die(const char *fmt, ...)
{
    va_list ap;
    va_start(ap, fmt);
    fprintf(stderr, "CAPS_FAIL: ");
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

/* 将任意输入压成账本单行（制表符/换行/控制字符换空格） */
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

/* 账本路径后缀 / 标识符校验：[A-Za-z0-9._-]，1..48 */
static int suffix_ok(const char *s, size_t max)
{
    size_t n = 0;
    if (s == NULL || s[0] == '\0') return 0;
    for (const unsigned char *p = (const unsigned char *)s; *p; p++, n++) {
        int ok = (*p >= 'a' && *p <= 'z') || (*p >= 'A' && *p <= 'Z') ||
                 (*p >= '0' && *p <= '9') || *p == '-' || *p == '_' || *p == '.';
        if (!ok || n >= max) return 0;
    }
    return 1;
}

static void cap_path_suffix(const char *cap, char *out, size_t capsz)
{
    size_t o = 0;
    for (const unsigned char *p = (const unsigned char *)cap;
         *p && o + 1 < capsz && o < CAP_SUFFIX_MAX; p++) {
        unsigned char c = *p;
        int ok = (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
                 (c >= '0' && c <= '9') || c == '-' || c == '_' || c == '.';
        out[o++] = ok ? (char)c : '_';
    }
    out[o] = '\0';
    if (o == 0) snprintf(out, capsz, "unnamed");
}

/* 能力/租约名字允许字符（不含空白/制表符/控制字符，保障 TSV 行安全） */
static int cap_name_ok(const char *s)
{
    size_t n = 0;
    if (s == NULL || s[0] == '\0') return 0;
    for (const unsigned char *p = (const unsigned char *)s; *p; p++, n++) {
        unsigned char c = *p;
        int ok = (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
                 (c >= '0' && c <= '9') || c == '.' || c == '_' || c == '-' ||
                 c == ':' || c == '@' || c == '/';
        if (!ok || n >= CAP_NAME_MAX) return 0;
    }
    return 1;
}

static int actor_ok(const char *s)
{
    return suffix_ok(s, CAP_ACTOR_MAX - 1u);
}

static int mkdir_p(const char *path)
{
    char tmp[CAP_PATH_MAX];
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
    char tmp[CAP_PATH_MAX + 16];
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

static int opt_index(int argc, char **argv, const char *name)
{
    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], name) == 0) return i;
    }
    return -1;
}

static const char *opt_val(int argc, char **argv, const char *name, const char *def)
{
    int i = opt_index(argc, argv, name);
    if (i < 0 || i + 1 >= argc) return def;
    return argv[i + 1];
}

/* ---------- 路径与策略 ---------- */

static void set_paths(int argc, char **argv, char *caps_dir, char *goal_dir, size_t cap)
{
    const char *sd = opt_val(argc, argv, "--state-dir", NULL);
    const char *env = getenv("AOS_CAP_STATE_DIR");
    char tmp[CAP_PATH_MAX];
    size_t n;
    if (sd == NULL || sd[0] == '\0') sd = env;
    if (sd == NULL || sd[0] == '\0') sd = CAP_DEFAULT_CAPS_DIR;
    n = strlen(sd);
    if (n >= sizeof(tmp)) die("state dir too long");
    memcpy(tmp, sd, n + 1);
    while (n > 1 && tmp[n - 1] == '/') tmp[--n] = '\0';
    if (n >= cap - 16u) die("state dir too long");
    /* 包 G6 修复：原比较 tmp+n-4 少退一格（"/caps" 5 字符），导致以 /caps
     * 结尾的 AOS_CAP_STATE_DIR（文档口径 /var/lib/aos/goal/caps）永远落到
     * else 分支再补一层 /caps。改为 n-5。 */
    if (n > 5 && strcmp(tmp + n - 5, "/caps") == 0) {
        snprintf(caps_dir, cap, "%s", tmp);
        snprintf(goal_dir, cap, "%.*s", (int)(n - 4), tmp);
        if (goal_dir[0] == '\0') snprintf(goal_dir, cap, "/");
    } else if (strcmp(tmp, "caps") == 0) {
        snprintf(caps_dir, cap, "%s", tmp);
        snprintf(goal_dir, cap, ".");
    } else {
        snprintf(goal_dir, cap, "%s", tmp);
        snprintf(caps_dir, cap, "%s/caps", tmp);
    }
}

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

static void policy_load(const char *goal_dir, struct policy *p)
{
    char path[CAP_PATH_MAX], line[CAP_LINE_MAX];
    FILE *f;
    memset(p, 0, sizeof(*p));
    p->max_leases = 32;
    /* 默认无 policy.conf 时开箱即用：除 root/agent 外，内建界面进程 desktop（图形桌面）与 tui（ASCII TUI）
     * 也属于受信 actor（桌面 `:grant web.read` 以 --actor desktop 调本工具）；policy.conf 显式写 cap_actors
     * 时按显式列表覆盖（root 仍隐式保留）。 */
    split_list("root,agent,desktop,tui", p->cap_actors, CAP_MAX_ACTORS, &p->n_cap_actors);
    snprintf(path, sizeof(path), "%s/policy.conf", goal_dir);
    f = fopen(path, "r");
    if (f == NULL) return;
    while (fgets(line, sizeof(line), f) != NULL) {
        char *eq, *k, *v;
        k = trim_ws(line);
        if (k[0] == '\0' || k[0] == '#') continue;
        eq = strchr(k, '=');
        if (eq == NULL) continue;
        *eq = '\0';
        k = trim_ws(k);
        v = trim_ws(eq + 1);
        if (strcmp(k, "cap_actors") == 0 && v[0] != '\0') {
            split_list(v, p->cap_actors, CAP_MAX_ACTORS, &p->n_cap_actors);
        } else if (strcmp(k, "max_leases") == 0) {
            p->max_leases = atoi(v);
        } else if (strcmp(k, "notify_lan_allow") == 0 && v[0] != '\0') {
            split_list(v, p->notify_lan_allow, CAP_MAX_ALLOW, &p->n_allow);
        }
    }
    fclose(f);
    if (p->max_leases < 0) p->max_leases = 0;
}

static int policy_actor_ok(const struct policy *p, const char *actor)
{
    int i;
    if (strcmp(actor, "root") == 0) return 1; /* root 隐式保留 */
    for (i = 0; i < p->n_cap_actors; i++) {
        if (strcmp(p->cap_actors[i], actor) == 0) return 1;
    }
    return 0;
}

/* ---------- LAN 端点校验（仅回环或 policy 显式允许的私网端点） ---------- */

static int ipv4_private_octets(int a, int b)
{
    if (a == 10) return 1;                          /* 10.0.0.0/8 */
    if (a == 172 && b >= 16 && b <= 31) return 1;   /* 172.16.0.0/12 */
    if (a == 192 && b == 168) return 1;             /* 192.168.0.0/16 */
    return 0;
}

static int parse_ipv4(const char *s, int o[4])
{
    char buf[64];
    char *tok, *save = NULL;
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

static int host_allowed(const struct policy *pol, const char *host, int port)
{
    int o[4], i;
    if (strcmp(host, "127.0.0.1") == 0 || strcmp(host, "::1") == 0) return 1;
    if (!parse_ipv4(host, o)) return 0; /* 仅允许数字 IPv4 或 ::1，公网域名一律拒绝 */
    if (!ipv4_private_octets(o[0], o[1])) return 0; /* 禁止公网地址 */
    for (i = 0; i < pol->n_allow; i++) {
        const char *e = pol->notify_lan_allow[i];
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

static const char *notify_bin_path(void)
{
    const char *b = getenv("AOS_NOTIFY_D_BIN");
    return (b != NULL && b[0] != '\0') ? b : CAP_NOTIFY_BIN;
}

/* 包 H1：aos-net 路径（联网取数/阅读能力的宿主实现；AOS_NET_BIN 可覆盖便于测试） */
static const char *net_bin_path(void)
{
    const char *b = getenv("AOS_NET_BIN");
    return (b != NULL && b[0] != '\0') ? b : CAP_NET_BIN;
}

static void endpoint_load(const char *goal_dir, const char *caps_dir,
                          struct endpoint *ep)
{
    char path[CAP_PATH_MAX], line[CAP_LINE_MAX];
    struct policy pol;
    FILE *f;
    long long port = 0;
    memset(ep, 0, sizeof(*ep));
    snprintf(ep->reason, sizeof(ep->reason), "config missing");
    policy_load(goal_dir, &pol);
    snprintf(path, sizeof(path), "%s/notify-lan.json", caps_dir);
    f = fopen(path, "r");
    if (f == NULL) return;
    line[0] = '\0';
    if (fgets(line, sizeof(line), f) == NULL) { fclose(f); return; }
    fclose(f);
    if (!json_get_str(line, "host", ep->host, sizeof(ep->host)) ||
        ep->host[0] == '\0') {
        snprintf(ep->reason, sizeof(ep->reason), "missing host");
        return;
    }
    if (!json_get_ll(line, "port", &port) || port < 1 || port > 65535) {
        snprintf(ep->reason, sizeof(ep->reason), "invalid port");
        return;
    }
    ep->port = (int)port;
    if (!json_get_str(line, "path", ep->path, sizeof(ep->path)) ||
        ep->path[0] == '\0') {
        snprintf(ep->path, sizeof(ep->path), "/notify");
    }
    (void)json_get_str(line, "token", ep->token, sizeof(ep->token));
    sanitize_one_line(ep->token, ep->token, sizeof(ep->token), 127u);
    if (!path_ok(ep->path)) {
        snprintf(ep->reason, sizeof(ep->reason), "invalid path");
        return;
    }
    if (!host_allowed(&pol, ep->host, ep->port)) {
        snprintf(ep->reason, sizeof(ep->reason), "endpoint not allowed (loopback or notify_lan_allow private only)");
        return;
    }
    if (access(notify_bin_path(), X_OK) != 0) {
        snprintf(ep->reason, sizeof(ep->reason), "%s absent", notify_bin_path());
        return;
    }
    ep->valid = 1;
    snprintf(ep->reason, sizeof(ep->reason), "endpoint=%s:%d%s",
             ep->host, ep->port, ep->path);
}

/* ---------- 传感器探测 ---------- */

static int read_first_line(const char *path, char *buf, size_t cap)
{
    FILE *f = fopen(path, "r");
    if (f == NULL) return -1;
    if (fgets(buf, (int)cap, f) == NULL) { fclose(f); return -1; }
    fclose(f);
    return 0;
}

static int body_file_ok(const char *file)
{
    const char *bd = getenv("AOS_BODY_DIR");
    char path[CAP_PATH_MAX], buf[64], *end = NULL;
    struct stat st;
    time_t now = 0;
    if (bd == NULL || bd[0] == '\0') bd = "/run/aos/body";
    if (snprintf(path, sizeof(path), "%s/%s", bd, file) >= (int)sizeof(path)) return 0;
    if (stat(path, &st) != 0) return 0;
    now = time(NULL);
    if (now > 0 && st.st_mtime > 0 && now - st.st_mtime > 120) return 0;
    if (read_first_line(path, buf, sizeof(buf)) != 0) return 0;
    (void)strtoll(buf, &end, 10);
    return end != buf;
}

static int http_spec_ok(const char *spec, int *port_out, char *path_out, size_t path_cap)
{
    long port = 0;
    size_t n = 0;
    const char *p = spec;
    if (!(*p >= '0' && *p <= '9')) return 0;
    while (*p >= '0' && *p <= '9' && n < 5u) {
        port = port * 10 + (*p - '0');
        p++;
        n++;
    }
    if (n == 0u || port < 1 || port > 65535) return 0;
    if (*p == '\0') snprintf(path_out, path_cap, "/");
    else if (*p == '/') {
        size_t plen = strlen(p);
        if (plen >= path_cap || plen > 40u || !path_ok(p)) return 0;
        snprintf(path_out, path_cap, "%s", p);
    } else return 0;
    *port_out = (int)port;
    return 1;
}

static int svc_name_ok(const char *u)
{
    size_t n = 0;
    if (u[0] == '\0') return 0;
    for (const unsigned char *p = (const unsigned char *)u; *p; p++, n++) {
        unsigned char c = *p;
        int ok = (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
                 (c >= '0' && c <= '9') || c == '@' || c == '.' || c == '_' || c == '-';
        if (!ok || n >= 40u) return 0;
    }
    return 1;
}

static int sensor_read(const char *name, long long *out)
{
    struct statvfs st;
    char buf[256], *end = NULL;
    FILE *f;
    if (strcmp(name, "disk_free_mb") == 0) {
        if (statvfs("/", &st) != 0) return -1;
        *out = (long long)((unsigned long long)st.f_bavail * st.f_frsize / (1024ULL * 1024ULL));
        return 0;
    }
    if (strcmp(name, "disk_used_pct") == 0) {
        if (statvfs("/", &st) != 0 || st.f_blocks == 0) return -1;
        *out = (long long)(((unsigned long long)st.f_blocks - st.f_bavail) * 100ULL /
                           (unsigned long long)st.f_blocks);
        return 0;
    }
    if (strcmp(name, "mem_avail_mb") == 0) {
        long long kb = 0;
        f = fopen("/proc/meminfo", "r");
        if (f == NULL) return -1;
        while (fgets(buf, sizeof(buf), f) != NULL) {
            if (sscanf(buf, "MemAvailable: %lld kB", &kb) == 1) {
                fclose(f);
                *out = kb / 1024;
                return 0;
            }
        }
        fclose(f);
        return -1;
    }
    if (strcmp(name, "load1_c") == 0) {
        double load;
        if (read_first_line("/proc/loadavg", buf, sizeof(buf)) != 0) return -1;
        load = strtod(buf, &end);
        if (end == buf) return -1;
        *out = (long long)(load * 100.0 + 0.5);
        return 0;
    }
    if (strcmp(name, "temp_c") == 0) {
        int i;
        long long best = -1;
        for (i = 0; i < 32; i++) {
            char path[128];
            long long milli = 0;
            snprintf(path, sizeof(path), "/sys/class/thermal/thermal_zone%d/temp", i);
            if (read_first_line(path, buf, sizeof(buf)) != 0) continue;
            if (sscanf(buf, "%lld", &milli) != 1) continue;
            if (best < 0 || milli / 1000 > best) best = milli / 1000;
        }
        if (best < 0) return -1;
        *out = best;
        return 0;
    }
    if (strcmp(name, "procs") == 0) {
        DIR *d = opendir("/proc");
        struct dirent *e;
        long long n = 0;
        if (d == NULL) return -1;
        while ((e = readdir(d)) != NULL) {
            if (e->d_name[0] >= '0' && e->d_name[0] <= '9') n++;
        }
        closedir(d);
        *out = n;
        return 0;
    }
    if (strcmp(name, "uptime_s") == 0) {
        double up;
        if (read_first_line("/proc/uptime", buf, sizeof(buf)) != 0) return -1;
        up = strtod(buf, &end);
        if (end == buf) return -1;
        *out = (long long)up;
        return 0;
    }
    if (strcmp(name, "body_temp_c") == 0 || strcmp(name, "body_hum_pct") == 0) {
        if (!body_file_ok(strcmp(name, "body_temp_c") == 0 ? "temp_c" : "hum_pct")) return -1;
        *out = 1;
        return 0;
    }
    if (strncmp(name, "svc:", 4) == 0) {
        char unit[96], path[256];
        if (!svc_name_ok(name + 4)) return -1;
        if (strchr(name + 4, '.') == NULL)
            snprintf(unit, sizeof(unit), "%s.service", name + 4);
        else
            snprintf(unit, sizeof(unit), "%s", name + 4);
        snprintf(path, sizeof(path), "/sys/fs/cgroup/system.slice/%s/cgroup.procs", unit);
        f = fopen(path, "r");
        if (f == NULL) { *out = 0; return 0; }
        if (fgets(buf, sizeof(buf), f) == NULL || buf[0] == '\n') {
            fclose(f);
            *out = 0;
            return 0;
        }
        fclose(f);
        *out = 1;
        return 0;
    }
    if (strncmp(name, "http:", 5) == 0) {
        int port = 0, fd;
        char path[64], req[256], resp[256];
        struct sockaddr_in addr;
        struct timeval tv;
        ssize_t n;
        if (!http_spec_ok(name + 5, &port, path, sizeof(path))) return -1;
        fd = socket(AF_INET, SOCK_STREAM, 0);
        if (fd < 0) { *out = 0; return 0; }
        tv.tv_sec = 1;
        tv.tv_usec = 0;
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
        setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, sizeof(tv));
        memset(&addr, 0, sizeof(addr));
        addr.sin_family = AF_INET;
        addr.sin_port = htons((uint16_t)port);
        addr.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        if (connect(fd, (struct sockaddr *)&addr, (socklen_t)sizeof(addr)) != 0) {
            close(fd);
            *out = 0;
            return 0;
        }
        snprintf(req, sizeof(req),
                 "GET %s HTTP/1.0\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n", path);
        if (send(fd, req, strlen(req), 0) < 0) { close(fd); *out = 0; return 0; }
        n = recv(fd, resp, sizeof(resp) - 1u, 0);
        close(fd);
        *out = 0;
        if (n > 0) {
            resp[n] = '\0';
            if (strncmp(resp, "HTTP/", 5) == 0) {
                char *sp = strchr(resp, ' ');
                if (sp != NULL) *out = atol(sp + 1);
            }
        }
        return 0;
    }
    return -1;
}

/* ---------- will 账本审计（与 aos-goald.c will_note 同协议） ---------- */

static char g_core_sock[256] = CAP_DEFAULT_CORE_SOCK;

static int will_note(const char *actor, const char *path,
                     const char *new_value, const char *reason)
{
    int fd;
    struct sockaddr_un addr;
    struct timeval tv;
    char line[1024], val[CAP_VALUE_MAX + 1], rsn[CAP_VALUE_MAX + 1], act[64];
    char reqid[64], resp[512];
    ssize_t got = 0;
    static unsigned long seq = 0;
    char *bar;
    if (g_core_sock[0] == '\0') return 0;
    if (strlen(g_core_sock) >= sizeof(addr.sun_path)) return -1;
    sanitize_one_line(new_value, val, sizeof(val), CAP_VALUE_MAX);
    sanitize_one_line(reason, rsn, sizeof(rsn), CAP_VALUE_MAX);
    sanitize_one_line(actor, act, sizeof(act), 40u);
    if (val[0] == '\0') snprintf(val, sizeof(val), "-");
    if (rsn[0] == '\0') snprintf(rsn, sizeof(rsn), "caps");
    if (act[0] == '\0') snprintf(act, sizeof(act), "system");
    seq++;
    snprintf(reqid, sizeof(reqid), "caps-%ld-%lu", (long)getpid(), seq);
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

/* ---------- manifest / leases / grants ---------- */

static void entry_add(struct cap_entry *arr, int *n, int max,
                      const char *name, const char *kind, const char *source,
                      int available, const char *detail)
{
    int i;
    if (*n >= max) return;
    for (i = 0; i < *n; i++) {
        if (strcmp(arr[i].name, name) == 0) return; /* 去重：首次出现优先 */
    }
    snprintf(arr[*n].name, sizeof(arr[*n].name), "%s", name);
    snprintf(arr[*n].kind, sizeof(arr[*n].kind), "%s", kind);
    snprintf(arr[*n].source, sizeof(arr[*n].source), "%s", source);
    arr[*n].available = available ? 1 : 0;
    snprintf(arr[*n].detail, sizeof(arr[*n].detail), "%s", detail);
    (*n)++;
}

static int cmd_discover(const char *goal_dir, const char *caps_dir)
{
    static const char *static_sensors[] = {
        "disk_free_mb", "disk_used_pct", "mem_avail_mb", "load1_c",
        "temp_c", "procs", "uptime_s", NULL
    };
    struct cap_entry arr[CAP_MAX_CAPS];
    char path[CAP_PATH_MAX], rules[CAP_PATH_MAX], line[CAP_LINE_MAX];
    char name[CAP_NAME_MAX], detail[CAP_DETAIL_MAX], buf[CAP_LINE_MAX * 4];
    struct endpoint ep;
    int n = 0, i, available = 0, total = 0;
    FILE *f;
    if (mkdir_p(caps_dir) != 0) die("cannot create caps dir %s", caps_dir);
    memset(arr, 0, sizeof(arr));

    for (i = 0; static_sensors[i] != NULL; i++) {
        long long value = 0;
        int ok = sensor_read(static_sensors[i], &value) == 0;
        if (ok) snprintf(detail, sizeof(detail), "value=%lld", value);
        else snprintf(detail, sizeof(detail), "unreadable");
        entry_add(arr, &n, CAP_MAX_CAPS, static_sensors[i], "sensor",
                  "aos-goald", ok, detail);
    }
    /* svc:/http: 能力类与动态规则引用的具体传感器 */
    entry_add(arr, &n, CAP_MAX_CAPS, "svc", "sensor", "aos-goald", 1,
              "cgroup v2 svc:<unit> probe");
    entry_add(arr, &n, CAP_MAX_CAPS, "http", "sensor", "aos-goald", 1,
              "loopback http:<port><path> probe");
    snprintf(rules, sizeof(rules), "%s/rules.jsonl", goal_dir);
    f = fopen(rules, "r");
    if (f != NULL) {
        while (fgets(line, sizeof(line), f) != NULL) {
            if (!json_get_str(line, "sensor", name, sizeof(name))) continue;
            if (strncmp(name, "svc:", 4) != 0 && strncmp(name, "http:", 5) != 0) continue;
            {
                long long value = 0;
                int ok = sensor_read(name, &value) == 0;
                if (ok) snprintf(detail, sizeof(detail), "value=%lld", value);
                else snprintf(detail, sizeof(detail), "unavailable");
                entry_add(arr, &n, CAP_MAX_CAPS, name, "sensor", "aos-goald", ok, detail);
            }
        }
        fclose(f);
    }
    /* 身体遥测：mtime<=120s 才 available=1，source=aos-body-bridge */
    {
        const char *bd = getenv("AOS_BODY_DIR");
        if (bd == NULL || bd[0] == '\0') bd = "/run/aos/body";
        snprintf(detail, sizeof(detail), "fresh from %s", bd);
        entry_add(arr, &n, CAP_MAX_CAPS, "body_temp_c", "sensor", "aos-body-bridge",
                  body_file_ok("temp_c"), body_file_ok("temp_c") ? detail : "missing or stale (>120s)");
        entry_add(arr, &n, CAP_MAX_CAPS, "body_hum_pct", "sensor", "aos-body-bridge",
                  body_file_ok("hum_pct"), body_file_ok("hum_pct") ? detail : "missing or stale (>120s)");
    }
    /* 通知通道与服务 */
    entry_add(arr, &n, CAP_MAX_CAPS, "notify.local", "channel", "aos-goald", 1,
              "local notify.jsonl");
    endpoint_load(goal_dir, caps_dir, &ep);
    entry_add(arr, &n, CAP_MAX_CAPS, "notify.phone-lan", "channel", "aos-notify-d",
              ep.valid, ep.reason);
    entry_add(arr, &n, CAP_MAX_CAPS, "svc:aos-notify-d", "service",
              "aos-notify-d.service", access(notify_bin_path(), X_OK) == 0,
              notify_bin_path());
    /* 包 H1：联网取数与网页阅读（aos-net 就位且可执行才 available=1） */
    {
        int net_ok = access(net_bin_path(), X_OK) == 0;
        entry_add(arr, &n, CAP_MAX_CAPS, "net.fetch", "network", "aos-net", net_ok,
                  net_ok ? "http get only (no tls)" : "aos-net absent");
        entry_add(arr, &n, CAP_MAX_CAPS, "web.read", "content", "aos-net", net_ok,
                  net_ok ? "http html to text" : "aos-net absent");
    }
    /* 包 G6：能力热插拔注册表扫描（/var/lib/aos/caps，aos-creg 维护）。
     * enabled 子目录 available=1；.disabled available=0（可见不可授权）；
     * 内建 16 项首现优先，注册表同名不可能出现（aos-creg install 已在源头拒绝）。 */
    {
        const char *reg = getenv("AOS_CREG_STATE_DIR");
        char regdir[CAP_PATH_MAX], sub[CAP_PATH_MAX], cj[CAP_PATH_MAX];
        int pass;
        if (reg == NULL || reg[0] == '\0') reg = "/var/lib/aos/caps";
        for (pass = 0; pass < 2; pass++) {
            DIR *rd;
            struct dirent *e;
            if (pass == 0) snprintf(regdir, sizeof(regdir), "%s/caps.d", reg);
            else snprintf(regdir, sizeof(regdir), "%s/caps.d/.disabled", reg);
            rd = opendir(regdir);
            if (rd == NULL) continue;
            while ((e = readdir(rd)) != NULL) {
                FILE *cf;
                char line[CAP_LINE_MAX];
                char nm[CAP_NAME_MAX], kd[CAP_KIND_MAX], ver[32], deta[CAP_DETAIL_MAX];
                if (e->d_name[0] == '.') continue;
                snprintf(sub, sizeof(sub), "%s/%s", regdir, e->d_name);
                snprintf(cj, sizeof(cj), "%s/cap.json", sub);
                cf = fopen(cj, "r");
                if (cf == NULL) {
                    snprintf(deta, sizeof(deta), "registry entry broken (cap.json missing)");
                    entry_add(arr, &n, CAP_MAX_CAPS, e->d_name, "exec", "aos-creg", 0, deta);
                    continue;
                }
                if (fgets(line, sizeof(line), cf) == NULL) {
                    fclose(cf);
                    snprintf(deta, sizeof(deta), "registry entry broken (cap.json empty)");
                    entry_add(arr, &n, CAP_MAX_CAPS, e->d_name, "exec", "aos-creg", 0, deta);
                    continue;
                }
                fclose(cf);
                nm[0] = '\0'; kd[0] = '\0'; ver[0] = '\0'; deta[0] = '\0';
                if (!json_get_str(line, "name", nm, sizeof(nm)) ||
                    !json_get_str(line, "kind", kd, sizeof(kd)) ||
                    !json_get_str(line, "version", ver, sizeof(ver)) ||
                    strcmp(nm, e->d_name) != 0) {
                    snprintf(deta, sizeof(deta), "registry entry broken (cap.json invalid)");
                    entry_add(arr, &n, CAP_MAX_CAPS, e->d_name, "exec", "aos-creg", 0, deta);
                    continue;
                }
                (void)json_get_str(line, "detail", deta, sizeof(deta));
                {
                    char full[CAP_DETAIL_MAX];
                    snprintf(full, sizeof(full), "v%s %s%s", ver,
                             (pass == 0) ? "" : "[disabled] ",
                             (deta[0] != '\0') ? deta : "no detail");
                    entry_add(arr, &n, CAP_MAX_CAPS, nm, kd, "aos-creg",
                              (pass == 0) ? 1 : 0, full);
                }
            }
            closedir(rd);
        }
    }

    buf[0] = '\0';
    for (i = 0; i < n; i++) {
        char e[CAP_LINE_MAX];
        char en[CAP_NAME_MAX * 2], ek[CAP_KIND_MAX * 2], es[CAP_SOURCE_MAX * 2], ed[CAP_DETAIL_MAX * 2];
        json_escape(arr[i].name, en, sizeof(en));
        json_escape(arr[i].kind, ek, sizeof(ek));
        json_escape(arr[i].source, es, sizeof(es));
        json_escape(arr[i].detail, ed, sizeof(ed));
        snprintf(e, sizeof(e),
                 "{\"name\":\"%s\",\"kind\":\"%s\",\"source\":\"%s\",\"available\":%d,\"detail\":\"%s\"}",
                 en, ek, es, arr[i].available, ed);
        if (strlen(buf) + strlen(e) + 2u >= sizeof(buf)) break;
        strcat(buf, e);
        strcat(buf, "\n");
        total++;
        if (arr[i].available) available++;
    }
    snprintf(path, sizeof(path), "%s/manifest.jsonl", caps_dir);
    if (write_file_atomic(path, buf) != 0) die("cannot write %s", path);
    printf("CAP_DISCOVER total=%d available=%d\n", total, available);
    return 0;
}

static int manifest_find(const char *goal_dir, const char *caps_dir,
                         const char *name, struct cap_entry *out)
{
    char path[CAP_PATH_MAX], line[CAP_LINE_MAX];
    FILE *f;
    int found = 0;
    snprintf(path, sizeof(path), "%s/manifest.jsonl", caps_dir);
    f = fopen(path, "r");
    if (f == NULL) {
        if (cmd_discover(goal_dir, caps_dir) != 0) return 0;
        f = fopen(path, "r");
        if (f == NULL) return 0;
    }
    memset(out, 0, sizeof(*out));
    snprintf(out->source, sizeof(out->source), "-");
    while (fgets(line, sizeof(line), f) != NULL) {
        char ename[CAP_NAME_MAX];
        long long av = 0;
        if (!json_get_str(line, "name", ename, sizeof(ename))) continue;
        if (strcmp(ename, name) != 0) continue;
        (void)json_get_str(line, "kind", out->kind, sizeof(out->kind));
        (void)json_get_str(line, "source", out->source, sizeof(out->source));
        (void)json_get_str(line, "detail", out->detail, sizeof(out->detail));
        snprintf(out->name, sizeof(out->name), "%s", ename);
        if (json_get_ll(line, "available", &av)) out->available = (int)av;
        found = 1;
        break;
    }
    fclose(f);
    return found;
}

static int leases_load(const char *caps_dir, struct lease *arr, int max, int *n_out)
{
    char path[CAP_PATH_MAX], line[CAP_LINE_MAX];
    FILE *f;
    int n = 0;
    *n_out = 0;
    snprintf(path, sizeof(path), "%s/leases.jsonl", caps_dir);
    f = fopen(path, "r");
    if (f == NULL) return 0;
    while (fgets(line, sizeof(line), f) != NULL && n < max) {
        char *fields[10];
        int count = 0, i;
        size_t l = strlen(line);
        while (l > 0 && (line[l - 1] == '\n' || line[l - 1] == '\r')) line[--l] = '\0';
        if (l == 0) continue;
        fields[count++] = line;
        for (i = 0; line[i] != '\0' && count < 10; i++) {
            if (line[i] == '\t') { line[i] = '\0'; fields[count++] = line + i + 1; }
        }
        if (count < 8 || strcmp(fields[0], "cap") != 0 ||
            strcmp(fields[2], "rule") != 0 || strcmp(fields[4], "actor") != 0 ||
            strcmp(fields[6], "granted") != 0) continue;
        snprintf(arr[n].cap, sizeof(arr[n].cap), "%s", fields[1]);
        snprintf(arr[n].rule, sizeof(arr[n].rule), "%s", fields[3]);
        snprintf(arr[n].actor, sizeof(arr[n].actor), "%s", fields[5]);
        arr[n].granted = atoll(fields[7]);
        n++;
    }
    fclose(f);
    *n_out = n;
    return 0;
}

static int leases_save(const char *caps_dir, const struct lease *arr, int n)
{
    char path[CAP_PATH_MAX], buf[CAP_MAX_LEASES * 160];
    int i, len = 0;
    snprintf(path, sizeof(path), "%s/leases.jsonl", caps_dir);
    buf[0] = '\0';
    for (i = 0; i < n; i++) {
        int w = snprintf(buf + len, sizeof(buf) - (size_t)len,
                         "cap\t%s\trule\t%s\tactor\t%s\tgranted\t%lld\n",
                         arr[i].cap, arr[i].rule, arr[i].actor, arr[i].granted);
        if (w <= 0 || (size_t)len + (size_t)w >= sizeof(buf)) return -1;
        len += w;
    }
    return write_file_atomic(path, buf);
}

static int grants_next_seq(const char *caps_dir)
{
    char path[CAP_PATH_MAX], line[CAP_LINE_MAX];
    FILE *f;
    long long max = 0, seq = 0;
    snprintf(path, sizeof(path), "%s/grants.jsonl", caps_dir);
    f = fopen(path, "r");
    if (f == NULL) return 1;
    while (fgets(line, sizeof(line), f) != NULL) {
        if (json_get_ll(line, "seq", &seq) && seq > max) max = seq;
    }
    fclose(f);
    return (int)max + 1;
}

static int grant_line_append(const char *caps_dir, long long seq, const char *op,
                             const char *cap, const char *rule, const char *actor,
                             const char *reason, int refcount)
{
    char path[CAP_PATH_MAX], line[CAP_LINE_MAX * 2];
    char ec[CAP_NAME_MAX * 2], er[CAP_RULE_MAX * 2], ea[CAP_ACTOR_MAX * 2], ere[CAP_REASON_MAX * 6];
    json_escape(cap, ec, sizeof(ec));
    json_escape(rule, er, sizeof(er));
    json_escape(actor, ea, sizeof(ea));
    json_escape(reason, ere, sizeof(ere));
    snprintf(line, sizeof(line),
             "{\"seq\":%lld,\"ts\":%lld,\"op\":\"%s\",\"cap\":\"%s\",\"rule\":\"%s\","
             "\"actor\":\"%s\",\"reason\":\"%s\",\"refcount\":%d}",
             seq, now_epoch(), op, ec, er, ea, ere, refcount);
    snprintf(path, sizeof(path), "%s/grants.jsonl", caps_dir);
    return append_line(path, line);
}

static int refcount_of(const struct lease *arr, int n, const char *cap)
{
    int i, c = 0;
    for (i = 0; i < n; i++) {
        if (strcmp(arr[i].cap, cap) == 0) c++;
    }
    return c;
}

/* ---------- grant / release ---------- */

static int do_grant(const char *goal_dir, const char *caps_dir,
                    const char *rule, const char *cap,
                    const char *actor, const char *reason)
{
    struct cap_entry ent;
    struct policy pol;
    struct lease leases[CAP_MAX_LEASES];
    char wpath[96], summary[CAP_VALUE_MAX + 1];
    char suffix[CAP_SUFFIX_MAX + 1], clean_reason[CAP_VALUE_MAX + 1];
    int n = 0, i, rc = 0, refcount = 0;

    if (!cap_name_ok(cap) || !suffix_ok(rule, CAP_RULE_MAX - 1u) || !actor_ok(actor)) {
        printf("CAP_DENY reason=invalid-args cap=%s rule=%s actor=%s\n",
               cap ? cap : "-", rule ? rule : "-", actor ? actor : "-");
        return 2;
    }
    policy_load(goal_dir, &pol);
    if (!policy_actor_ok(&pol, actor)) {
        printf("CAP_DENY reason=actor-not-allowed actor=%s cap=%s\n", actor, cap);
        return 2;
    }
    if (!manifest_find(goal_dir, caps_dir, cap, &ent) || !ent.available) {
        printf("CAP_DENY reason=cap-unavailable cap=%s source=%s\n",
               cap, ent.source[0] ? ent.source : "-");
        return 1;
    }
    if (mkdir_p(caps_dir) != 0) { printf("CAP_DENY reason=state-io\n"); return 2; }
    (void)leases_load(caps_dir, leases, CAP_MAX_LEASES, &n);
    for (i = 0; i < n; i++) {
        if (strcmp(leases[i].cap, cap) == 0 && strcmp(leases[i].rule, rule) == 0) {
            int cur = refcount_of(leases, n, cap);
            printf("CAP_GRANT cap=%s rule=%s actor=%s refcount=%d idempotent=1\n",
                   cap, rule, actor, cur);
            return 0;
        }
    }
    if (n >= pol.max_leases || n >= CAP_MAX_LEASES) {
        printf("CAP_DENY reason=max-leases max_leases=%d leases=%d\n", pol.max_leases, n);
        return 2;
    }
    snprintf(leases[n].cap, sizeof(leases[n].cap), "%s", cap);
    snprintf(leases[n].rule, sizeof(leases[n].rule), "%s", rule);
    snprintf(leases[n].actor, sizeof(leases[n].actor), "%s", actor);
    leases[n].granted = now_epoch();
    n++;
    refcount = refcount_of(leases, n, cap);
    if (leases_save(caps_dir, leases, n) != 0) {
        printf("CAP_DENY reason=state-io\n");
        return 2;
    }
    sanitize_one_line(reason ? reason : "", clean_reason, sizeof(clean_reason), CAP_REASON_MAX);
    if (clean_reason[0] == '\0') snprintf(clean_reason, sizeof(clean_reason), "caps:grant");
    if (grant_line_append(caps_dir, grants_next_seq(caps_dir), "grant", cap, rule,
                          actor, clean_reason, refcount) != 0) {
        printf("CAP_WARN reason=grants-io cap=%s\n", cap);
    }
    cap_path_suffix(cap, suffix, sizeof(suffix));
    snprintf(wpath, sizeof(wpath), "cap.grant.%s", suffix);
    snprintf(summary, sizeof(summary), "cap=%s rule=%s actor=%s refcount=%d",
             cap, rule, actor, refcount);
    if (will_note(actor, wpath, summary, clean_reason) != 0) {
        fprintf(stderr, "CAP_WILL_WARN path=%s core=%s unavailable\n", wpath, g_core_sock);
    }
    printf("CAP_GRANT cap=%s rule=%s actor=%s refcount=%d idempotent=0\n",
           cap, rule, actor, refcount);
    (void)rc;
    return 0;
}

static int do_release(const char *caps_dir, const char *rule, const char *only_cap)
{
    struct lease leases[CAP_MAX_LEASES], keep[CAP_MAX_LEASES];
    char affected[CAP_MAX_LEASES][CAP_NAME_MAX];
    char wpath[96], summary[CAP_VALUE_MAX + 1];
    char suffix[CAP_SUFFIX_MAX + 1];
    int n = 0, kn = 0, na = 0, removed = 0, released = 0, i, j;

    if (!suffix_ok(rule, CAP_RULE_MAX - 1u)) {
        printf("CAP_RELEASE_FAIL reason=invalid-rule\n");
        return 2;
    }
    if (only_cap != NULL && only_cap[0] != '\0' && !cap_name_ok(only_cap)) {
        printf("CAP_RELEASE_FAIL reason=invalid-cap\n");
        return 2;
    }
    (void)leases_load(caps_dir, leases, CAP_MAX_LEASES, &n);
    for (i = 0; i < n; i++) {
        int match = strcmp(leases[i].rule, rule) == 0 &&
                    (only_cap == NULL || only_cap[0] == '\0' ||
                     strcmp(leases[i].cap, only_cap) == 0);
        if (!match) {
            keep[kn++] = leases[i];
        } else {
            int seen = 0;
            for (j = 0; j < na; j++) {
                if (strcmp(affected[j], leases[i].cap) == 0) { seen = 1; break; }
            }
            if (!seen && na < CAP_MAX_LEASES) {
                snprintf(affected[na++], CAP_NAME_MAX, "%s", leases[i].cap);
            }
            removed++;
        }
    }
    if (removed == 0) {
        printf("CAP_RELEASE rule=%s removed=0 released=0\n", rule);
        return 0;
    }
    if (leases_save(caps_dir, keep, kn) != 0) {
        printf("CAP_RELEASE_FAIL reason=state-io\n");
        return 2;
    }
    for (i = 0; i < na; i++) {
        if (refcount_of(keep, kn, affected[i]) != 0) continue;
        if (grant_line_append(caps_dir, grants_next_seq(caps_dir), "release",
                              affected[i], rule, "system", "caps:release", 0) != 0) {
            fprintf(stderr, "CAP_WARN reason=grants-io cap=%s\n", affected[i]);
        }
        cap_path_suffix(affected[i], suffix, sizeof(suffix));
        snprintf(wpath, sizeof(wpath), "cap.release.%s", suffix);
        snprintf(summary, sizeof(summary), "cap=%s rule=%s refcount=0", affected[i], rule);
        if (will_note("system", wpath, summary, "caps:release") != 0) {
            fprintf(stderr, "CAP_WILL_WARN path=%s core=%s unavailable\n", wpath, g_core_sock);
        }
        released++;
    }
    printf("CAP_RELEASE rule=%s removed=%d released=%d\n", rule, removed, released);
    return 0;
}

/* ---------- grant-auto：从 rules.jsonl 推导 cap ---------- */

static int cmd_grant_auto(int argc, char **argv, const char *goal_dir, const char *caps_dir)
{
    char rules[CAP_PATH_MAX], line[CAP_LINE_MAX];
    const char *rule = opt_val(argc, argv, "--for-rule", NULL);
    const char *actor_opt = opt_val(argc, argv, "--actor", NULL);
    char sensor[CAP_NAME_MAX], action[16], channel[16], actor[CAP_ACTOR_MAX];
    int found = 0, rc;
    FILE *f;
    if (rule == NULL || rule[0] == '\0' || !suffix_ok(rule, CAP_RULE_MAX - 1u)) {
        printf("CAP_DENY reason=missing-for-rule\n");
        return 2;
    }
    snprintf(rules, sizeof(rules), "%s/rules.jsonl", goal_dir);
    f = fopen(rules, "r");
    if (f != NULL) {
        while (fgets(line, sizeof(line), f) != NULL) {
            char id[CAP_RULE_MAX];
            if (!json_get_str(line, "id", id, sizeof(id)) || strcmp(id, rule) != 0) continue;
            if (!json_get_str(line, "sensor", sensor, sizeof(sensor))) continue;
            action[0] = '\0';
            (void)json_get_str(line, "action", action, sizeof(action));
            snprintf(channel, sizeof(channel), "local");
            (void)json_get_str(line, "notify_channel", channel, sizeof(channel));
            snprintf(actor, sizeof(actor), "root");
            (void)json_get_str(line, "actor", actor, sizeof(actor));
            found = 1;
            break;
        }
        fclose(f);
    }
    if (!found) {
        printf("CAP_DENY reason=rule-not-found rule=%s\n", rule);
        return 2;
    }
    if (actor_opt != NULL && actor_opt[0] != '\0') snprintf(actor, sizeof(actor), "%s", actor_opt);
    rc = do_grant(goal_dir, caps_dir, rule, sensor, actor, "caps:grant-auto");
    if (rc != 0) return rc;
    if (strcmp(action, "notify") == 0 && strcmp(channel, "phone-lan") == 0) {
        rc = do_grant(goal_dir, caps_dir, rule, "notify.phone-lan", actor,
                      "caps:grant-auto phone-lan");
        if (rc != 0) {
            fprintf(stderr, "CAP_WARN reason=phone-lan-grant-failed rule=%s\n", rule);
        }
        return rc;
    }
    return 0;
}

static int cmd_status(const char *goal_dir, const char *caps_dir)
{
    char path[CAP_PATH_MAX], line[CAP_LINE_MAX];
    struct lease leases[CAP_MAX_LEASES];
    struct endpoint ep;
    int n = 0, total = 0, avail = 0, grants = 0, i;
    FILE *f;
    snprintf(path, sizeof(path), "%s/manifest.jsonl", caps_dir);
    f = fopen(path, "r");
    if (f != NULL) {
        while (fgets(line, sizeof(line), f) != NULL) {
            long long a = 0;
            if (strstr(line, "\"name\"") == NULL) continue;
            total++;
            if (json_get_ll(line, "available", &a) && a) avail++;
        }
        fclose(f);
    }
    snprintf(path, sizeof(path), "%s/grants.jsonl", caps_dir);
    f = fopen(path, "r");
    if (f != NULL) {
        while (fgets(line, sizeof(line), f) != NULL) if (line[0] != '\0') grants++;
        fclose(f);
    }
    (void)leases_load(caps_dir, leases, CAP_MAX_LEASES, &n);
    endpoint_load(goal_dir, caps_dir, &ep);
    printf("CAP_STATUS caps_dir=%s goal_dir=%s manifest_total=%d manifest_available=%d leases=%d grants=%d notify_lan=%s core=%s\n",
           caps_dir, goal_dir, total, avail, n, grants,
           ep.valid ? "ok" : "off", g_core_sock[0] ? g_core_sock : "off");
    for (i = 0; i < n; i++) {
        printf("CAP_LEASE cap=%s rule=%s actor=%s granted=%lld\n",
               leases[i].cap, leases[i].rule, leases[i].actor, leases[i].granted);
    }
    return 0;
}

static void usage(void)
{
    fprintf(stderr,
            "usage:\n"
            "  aos-caps [--state-dir DIR] [--core-sock PATH] discover\n"
            "  aos-caps [--state-dir DIR] [--core-sock PATH] resolve --need NAME\n"
            "  aos-caps [--state-dir DIR] [--core-sock PATH] grant --for-rule ID --cap NAME --actor ACTOR --reason TEXT\n"
            "  aos-caps [--state-dir DIR] [--core-sock PATH] grant-auto --for-rule ID [--actor ACTOR]\n"
            "  aos-caps [--state-dir DIR] [--core-sock PATH] release --for-rule ID [--cap NAME]\n"
            "  aos-caps [--state-dir DIR] status\n"
            "global env: AOS_CAP_STATE_DIR, AOS_CAPS_CORE_SOCKET, AOS_CAPS_LEDGER=0, AOS_BODY_DIR\n");
}

int main(int argc, char **argv)
{
    char caps_dir[CAP_PATH_MAX], goal_dir[CAP_PATH_MAX];
    const char *cmd = NULL;
    struct cap_entry ent;
    const char *cs, *cse;
    int i;

    set_paths(argc, argv, caps_dir, goal_dir, sizeof(caps_dir));
    cs = opt_val(argc, argv, "--core-sock", NULL);
    cse = getenv("AOS_CAPS_CORE_SOCKET");
    if (cs != NULL) snprintf(g_core_sock, sizeof(g_core_sock), "%s", cs);
    else if (cse != NULL) snprintf(g_core_sock, sizeof(g_core_sock), "%s", cse);
    if (getenv("AOS_CAPS_LEDGER") != NULL &&
        strcmp(getenv("AOS_CAPS_LEDGER"), "0") == 0) g_core_sock[0] = '\0';

    for (i = 1; i < argc; i++) {
        if (strcmp(argv[i], "--state-dir") == 0 || strcmp(argv[i], "--core-sock") == 0 ||
            strcmp(argv[i], "--need") == 0 || strcmp(argv[i], "--for-rule") == 0 ||
            strcmp(argv[i], "--cap") == 0 || strcmp(argv[i], "--actor") == 0 ||
            strcmp(argv[i], "--reason") == 0) {
            i++;
            continue;
        }
        if (argv[i][0] == '-') continue;
        cmd = argv[i];
        break;
    }
    if (cmd == NULL) { usage(); return 2; }
    if (strcmp(cmd, "discover") == 0) return cmd_discover(goal_dir, caps_dir);
    if (strcmp(cmd, "resolve") == 0) {
        const char *need = opt_val(argc, argv, "--need", NULL);
        if (need == NULL || need[0] == '\0') { usage(); return 2; }
        if (!manifest_find(goal_dir, caps_dir, need, &ent)) {
            printf("CAP_RESOLVE name=%s available=0 source=-\n", need);
            return 1;
        }
        printf("CAP_RESOLVE name=%s available=%d source=%s\n",
               ent.name, ent.available, ent.source);
        return ent.available ? 0 : 1;
    }
    if (strcmp(cmd, "grant") == 0) {
        const char *rule = opt_val(argc, argv, "--for-rule", NULL);
        const char *cap = opt_val(argc, argv, "--cap", NULL);
        const char *actor = opt_val(argc, argv, "--actor", "root");
        const char *reason = opt_val(argc, argv, "--reason", "caps:grant");
        if (rule == NULL || cap == NULL) { usage(); return 2; }
        return do_grant(goal_dir, caps_dir, rule, cap, actor, reason);
    }
    if (strcmp(cmd, "grant-auto") == 0) return cmd_grant_auto(argc, argv, goal_dir, caps_dir);
    if (strcmp(cmd, "release") == 0) {
        const char *rule = opt_val(argc, argv, "--for-rule", NULL);
        const char *cap = opt_val(argc, argv, "--cap", NULL);
        if (rule == NULL) { usage(); return 2; }
        return do_release(caps_dir, rule, cap);
    }
    if (strcmp(cmd, "status") == 0) return cmd_status(goal_dir, caps_dir);
    usage();
    return 2;
}
