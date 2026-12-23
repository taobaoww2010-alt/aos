/*
 * aos-goald — AOS 主动目标守护（Proactive Goal Loop，G5/G2/G3 最小纵切）
 *
 * 解决的问题：AOS 不能只在用户敲字时才有反应。用户给一条长期目标
 *   「磁盘剩余低于 200MB 时提醒我 / 服务挂了就重启它」
 * 应当由 OS 主体自己持续感知、判断、执行、记账——不依赖聊天窗口、不依赖
 * 大模型、跨重启仍生效。
 *
 * 数据全部落在状态目录（默认 /var/lib/aos/goal，p7 持久目录）：
 *   rules.jsonl    长期目标/监测规则（append 添加，remove 重写）
 *   events.jsonl   每次触发的审计事件（时间/传感器值/动作/退出码）
 *   notify.jsonl   通知类动作的输出（TUI/agent 可读）
 *   state/<id>.state 每条规则的 last_fired / fired 计数（跨重启冷却）
 *   daemon.pid     守护进程 pid
 *
 * 用法：
 *   aos-goald add  --sensor S --op OP --threshold N [--for S] [--cooldown S]
 *                  --action log|notify|exec [--arg CMD] [--message TEXT] [--id ID]
 *   aos-goald list
 *   aos-goald remove <id>
 *   aos-goald status
 *   aos-goald run-once [--interval S]
 *   aos-goald daemon [--interval S]
 * 全局选项：--state-dir DIR（默认 /var/lib/aos/goal）
 *
 * 传感器（整数口径）：
 *   disk_free_mb  根文件系统可用空间 MiB
 *   disk_used_pct 根文件系统已用百分比
 *   mem_avail_mb  /proc/meminfo MemAvailable MiB
 *   load1_c       /proc/loadavg 1 分钟负载 ×100
 *   temp_c        /sys/class/thermal/thermal_zoneN/temp 最大值 ℃
 *   procs         /proc 下数字目录数量
 *   uptime_s      /proc/uptime 秒
 *   svc:<unit>    systemd 服务是否在跑（1=active 进程存在，0=未运行/失败）
 *                 例：svc:aos-inference（缺 .service 后缀自动补）
 *   http:<port><path>  回环 HTTP 探针，返回状态码（200 等）；连不上/超时=0
 *                 例：http:4096/global/health（仅 127.0.0.1，不发外网请求）
 *   body_temp_c   外部身体（ESP32 最小身体）上报温度 ℃；读 $AOS_BODY_DIR/temp_c
 *                 （默认 /run/aos/body），mtime 超过 120s 视为遥测过期=传感器不可用
 *   body_hum_pct  外部身体上报湿度 %RH；读 $AOS_BODY_DIR/hum_pct（同上新鲜度）
 *
 * 动作：log（只记账）、notify（写 notify.jsonl + 记账）、exec（/bin/sh -c CMD，
 * 退出码入事件；单次超时 10s）。规则文件由 root 持有，exec 属于等价 root 授权。
 *
 * 本文件只依赖 libc（严格链 cross2 GCC 15.2.0 + sysroot-p6 编译，不链接第三方库）。
 */

#define _GNU_SOURCE
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <arpa/inet.h>
#include <netinet/in.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/statvfs.h>
#include <sys/time.h>
#include <sys/types.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#define GOAL_MAX_RULES   64
#define GOAL_ID_LEN      48
#define GOAL_SENSOR_LEN  48
#define GOAL_OP_LEN      4
#define GOAL_ACTION_LEN  12
#define GOAL_ARG_LEN     256
#define GOAL_MSG_LEN     200
#define GOAL_LINE_LEN    1024
#define GOAL_DEFAULT_DIR "/var/lib/aos/goal"
#define GOAL_DEFAULT_CORE_SOCKET "/run/aos/aos-core.sock"
#define GOAL_WILL_VALUE_MAX 255
#define GOAL_WILL_REASON_MAX 255
#define GOAL_EXEC_TIMEOUT_MS 10000

/* aos-core will 账本（generation 审计）连接点；空串 = 关闭账本写入（测试/离线） */
static char g_core_socket[256] = GOAL_DEFAULT_CORE_SOCKET;
static long long g_will_generation = 0;

struct rule {
    char id[GOAL_ID_LEN];
    char sensor[GOAL_SENSOR_LEN];
    char op[GOAL_OP_LEN];
    long long threshold;
    long long for_s;
    long long cooldown_s;
    char action[GOAL_ACTION_LEN];
    char arg[GOAL_ARG_LEN];
    char message[GOAL_MSG_LEN];
    int enabled;
    long long since; /* 内存态：条件首次连续成立的墙钟秒 */
};

static volatile sig_atomic_t g_stop = 0;

static void on_signal(int sig)
{
    (void)sig;
    g_stop = 1;
}

static void die(const char *fmt, ...)
{
    va_list ap;
    va_start(ap, fmt);
    fprintf(stderr, "GOALD_FAIL: ");
    vfprintf(stderr, fmt, ap);
    fprintf(stderr, "\n");
    va_end(ap);
    exit(2);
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

/* 从一行 JSON 里取字符串字段（仅支持本工具自己生成的平坦对象）。 */
static int json_get_str(const char *line, const char *key, char *out, size_t cap)
{
    char pat[64];
    const char *p, *q;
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
    q = p;
    (void)q;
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
    if (strncmp(p, "true", 4) == 0) { *out = 1; return 1; }
    if (strncmp(p, "false", 5) == 0) { *out = 0; return 1; }
    errno = 0;
    *out = strtoll(p, &end, 10);
    return end != p;
}

static int mkdir_p(const char *path)
{
    char tmp[512];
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

static void state_paths(const char *dir, char *rules, char *events, char *notify,
                        char *statedir, char *pidfile, size_t cap)
{
    snprintf(rules, cap, "%s/rules.jsonl", dir);
    snprintf(events, cap, "%s/events.jsonl", dir);
    snprintf(notify, cap, "%s/notify.jsonl", dir);
    snprintf(statedir, cap, "%s/state", dir);
    snprintf(pidfile, cap, "%s/daemon.pid", dir);
}

static const char *known_sensors[] = {
    "disk_free_mb", "disk_used_pct", "mem_avail_mb", "load1_c",
    "temp_c", "procs", "uptime_s", "body_temp_c", "body_hum_pct", NULL
};

/* svc:<unit>：unit 仅允许 [A-Za-z0-9@._-]，1..40 字符 */
static int svc_name_ok(const char *unit)
{
    size_t n = 0;
    if (unit[0] == '\0') return 0;
    for (const char *p = unit; *p; p++, n++) {
        char c = *p;
        int ok = (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
                 (c >= '0' && c <= '9') || c == '@' || c == '.' || c == '_' || c == '-';
        if (!ok || n >= 40u) return 0;
    }
    return 1;
}

/* http:<port><path>：port 1..65535；path 仅 [A-Za-z0-9/._-]，缺省 "/"，<= 30 字符 */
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
    if (*p == '\0') {
        snprintf(path_out, path_cap, "/");
    } else if (*p == '/') {
        size_t plen = strlen(p);
        if (plen >= path_cap || plen > 40u) return 0;
        for (const char *q = p; *q; q++) {
            char c = *q;
            int ok = (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
                     (c >= '0' && c <= '9') || c == '/' || c == '.' || c == '_' || c == '-';
            if (!ok) return 0;
        }
        snprintf(path_out, path_cap, "%s", p);
    } else {
        return 0;
    }
    *port_out = (int)port;
    return 1;
}

static int sensor_known(const char *name)
{
    for (int i = 0; known_sensors[i] != NULL; i++) {
        if (strcmp(known_sensors[i], name) == 0) return 1;
    }
    if (strncmp(name, "svc:", 4) == 0 && svc_name_ok(name + 4)) return 1;
    if (strncmp(name, "http:", 5) == 0) {
        int port = 0;
        char path[64];
        if (http_spec_ok(name + 5, &port, path, sizeof(path))) return 1;
    }
    return 0;
}

static int op_valid(const char *op)
{
    return strcmp(op, "<") == 0 || strcmp(op, "<=") == 0 ||
           strcmp(op, ">") == 0 || strcmp(op, ">=") == 0 ||
           strcmp(op, "==") == 0 || strcmp(op, "!=") == 0;
}

static int action_valid(const char *a)
{
    return strcmp(a, "log") == 0 || strcmp(a, "notify") == 0 ||
           strcmp(a, "exec") == 0;
}

static int cmp_ll(long long v, const char *op, long long t)
{
    if (strcmp(op, "<") == 0)  return v < t;
    if (strcmp(op, "<=") == 0) return v <= t;
    if (strcmp(op, ">") == 0)  return v > t;
    if (strcmp(op, ">=") == 0) return v >= t;
    if (strcmp(op, "==") == 0) return v == t;
    if (strcmp(op, "!=") == 0) return v != t;
    return 0;
}

static long long now_epoch(void)
{
    return (long long)time(NULL);
}

/* ---------- 传感器 ---------- */

static int read_first_line(const char *path, char *buf, size_t cap)
{
    FILE *f = fopen(path, "r");
    if (f == NULL) return -1;
    if (fgets(buf, (int)cap, f) == NULL) {
        fclose(f);
        return -1;
    }
    fclose(f);
    return 0;
}

static int sensor_read(const char *name, long long *out)
{
    if (strcmp(name, "disk_free_mb") == 0) {
        struct statvfs st;
        if (statvfs("/", &st) != 0) return -1;
        *out = (long long)((unsigned long long)st.f_bavail * st.f_frsize / (1024ULL * 1024ULL));
        return 0;
    }
    if (strcmp(name, "disk_used_pct") == 0) {
        struct statvfs st;
        unsigned long long total, freeb;
        if (statvfs("/", &st) != 0 || st.f_blocks == 0) return -1;
        total = (unsigned long long)st.f_blocks;
        freeb = (unsigned long long)st.f_bavail;
        *out = (long long)((total - freeb) * 100ULL / total);
        return 0;
    }
    if (strcmp(name, "mem_avail_mb") == 0) {
        char line[256];
        FILE *f = fopen("/proc/meminfo", "r");
        if (f == NULL) return -1;
        while (fgets(line, sizeof(line), f) != NULL) {
            long long kb = 0;
            if (sscanf(line, "MemAvailable: %lld kB", &kb) == 1) {
                fclose(f);
                *out = kb / 1024;
                return 0;
            }
        }
        fclose(f);
        return -1;
    }
    if (strcmp(name, "load1_c") == 0) {
        char buf[128];
        char *end = NULL;
        double load = 0.0;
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
            char path[128], buf[64];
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
    if (strcmp(name, "body_temp_c") == 0 || strcmp(name, "body_hum_pct") == 0) {
        /* 外部身体遥测（aos-body-bridge 原子落盘）：文件缺失/过期/非整数 = 传感器不可用 */
        const char *bd = getenv("AOS_BODY_DIR");
        const char *file = strcmp(name, "body_temp_c") == 0 ? "temp_c" : "hum_pct";
        char path[256];
        char buf[64];
        char *end = NULL;
        struct stat st;
        long long v = 0;
        time_t now = 0;
        if (bd == NULL || bd[0] == '\0') bd = "/run/aos/body";
        if (snprintf(path, sizeof(path), "%s/%s", bd, file) >= (int)sizeof(path)) return -1;
        if (stat(path, &st) != 0) return -1;
        now = time(NULL);
        if (now > 0 && st.st_mtime > 0 && now - st.st_mtime > 120) return -1;
        if (read_first_line(path, buf, sizeof(buf)) != 0) return -1;
        v = strtoll(buf, &end, 10);
        if (end == buf) return -1;
        *out = v;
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
        char buf[128];
        char *end = NULL;
        double up = 0.0;
        if (read_first_line("/proc/uptime", buf, sizeof(buf)) != 0) return -1;
        up = strtod(buf, &end);
        if (end == buf) return -1;
        *out = (long long)up;
        return 0;
    }
    if (strncmp(name, "svc:", 4) == 0) {
        /* 以 cgroup v2 的 system.slice/<unit>/cgroup.procs 是否有进程作为 active 判据：
         * 不 fork systemctl，纯只读文件探测；QEMU 与真机同一路径。 */
        char unit[96], path[256], buf[64];
        const char *u = name + 4;
        FILE *f;
        if (strchr(u, '.') == NULL) {
            snprintf(unit, sizeof(unit), "%s.service", u);
        } else {
            snprintf(unit, sizeof(unit), "%s", u);
        }
        snprintf(path, sizeof(path), "/sys/fs/cgroup/system.slice/%s/cgroup.procs", unit);
        f = fopen(path, "r");
        if (f == NULL) {
            *out = 0; /* 单元不存在或未运行 */
            return 0;
        }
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
        /* 回环 HTTP 探针：GET <path> HTTP/1.0，读回第一行状态码；失败=0 */
        int port = 0;
        char path[64];
        int fd;
        struct sockaddr_in addr;
        struct timeval tv;
        char req[256], resp[256];
        ssize_t n;
        long code = 0;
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
        if (send(fd, req, strlen(req), 0) < 0) {
            close(fd);
            *out = 0;
            return 0;
        }
        n = recv(fd, resp, sizeof(resp) - 1u, 0);
        close(fd);
        if (n > 0) {
            resp[n] = '\0';
            /* 期望 "HTTP/1.x NNN ..." */
            if (strncmp(resp, "HTTP/", 5) == 0) {
                char *sp = strchr(resp, ' ');
                if (sp != NULL) code = atol(sp + 1);
            }
        }
        *out = code;
        return 0;
    }
    return -1;
}

/* ---------- 规则持久化 ---------- */

static int rule_parse(const char *line, struct rule *r)
{
    long long en = 1;
    memset(r, 0, sizeof(*r));
    if (!json_get_str(line, "id", r->id, sizeof(r->id)) || r->id[0] == '\0') return -1;
    if (!json_get_str(line, "sensor", r->sensor, sizeof(r->sensor))) return -1;
    if (!json_get_str(line, "op", r->op, sizeof(r->op))) return -1;
    if (!json_get_ll(line, "threshold", &r->threshold)) return -1;
    if (!json_get_ll(line, "for_s", &r->for_s)) r->for_s = 0;
    if (!json_get_ll(line, "cooldown_s", &r->cooldown_s)) r->cooldown_s = 300;
    if (!json_get_str(line, "action", r->action, sizeof(r->action))) return -1;
    (void)json_get_str(line, "arg", r->arg, sizeof(r->arg));
    (void)json_get_str(line, "message", r->message, sizeof(r->message));
    if (json_get_ll(line, "enabled", &en)) r->enabled = (int)en;
    if (!sensor_known(r->sensor) || !op_valid(r->op) || !action_valid(r->action)) return -1;
    if (r->for_s < 0) r->for_s = 0;
    if (r->cooldown_s < 0) r->cooldown_s = 0;
    return 0;
}

static int rules_load(const char *rules_path, struct rule *rules, int max)
{
    FILE *f = fopen(rules_path, "r");
    char line[GOAL_LINE_LEN];
    int n = 0;
    if (f == NULL) return 0;
    while (fgets(line, sizeof(line), f) != NULL && n < max) {
        size_t l = strlen(line);
        while (l > 0 && (line[l - 1] == '\n' || line[l - 1] == '\r')) line[--l] = '\0';
        if (l == 0) continue;
        if (rule_parse(line, &rules[n]) == 0) n++;
    }
    fclose(f);
    return n;
}

static void rule_format(const struct rule *r, char *out, size_t cap)
{
    char ea[GOAL_ARG_LEN * 2], em[GOAL_MSG_LEN * 2];
    json_escape(r->arg, ea, sizeof(ea));
    json_escape(r->message, em, sizeof(em));
    snprintf(out, cap,
             "{\"id\":\"%s\",\"sensor\":\"%s\",\"op\":\"%s\",\"threshold\":%lld,"
             "\"for_s\":%lld,\"cooldown_s\":%lld,\"action\":\"%s\",\"arg\":\"%s\","
             "\"message\":\"%s\",\"enabled\":%s}",
             r->id, r->sensor, r->op, r->threshold, r->for_s, r->cooldown_s,
             r->action, ea, em, r->enabled ? "true" : "false");
}

static int rule_id_exists(const char *rules_path, const char *id)
{
    struct rule *tmp = calloc(GOAL_MAX_RULES, sizeof(*tmp));
    int n, i, found = 0;
    if (tmp == NULL) return 0;
    n = rules_load(rules_path, tmp, GOAL_MAX_RULES);
    for (i = 0; i < n; i++) {
        if (strcmp(tmp[i].id, id) == 0) { found = 1; break; }
    }
    free(tmp);
    return found;
}

/* ---------- 每条规则的跨重启状态 ---------- */

struct rstate {
    long long last_fired;
    long long fired;
    long long last_value;
};

static void rstate_path(char *out, size_t cap, const char *statedir, const char *id)
{
    char safe[GOAL_ID_LEN];
    size_t j = 0;
    for (const char *p = id; *p && j + 1 < sizeof(safe); p++) {
        if ((*p >= 'a' && *p <= 'z') || (*p >= 'A' && *p <= 'Z') ||
            (*p >= '0' && *p <= '9') || *p == '-' || *p == '_') {
            safe[j++] = *p;
        } else {
            safe[j++] = '_';
        }
    }
    safe[j] = '\0';
    snprintf(out, cap, "%s/%s.state", statedir, safe);
}

static void rstate_load(const char *statedir, const char *id, struct rstate *st)
{
    char path[600], line[256];
    FILE *f;
    memset(st, 0, sizeof(*st));
    rstate_path(path, sizeof(path), statedir, id);
    f = fopen(path, "r");
    if (f == NULL) return;
    while (fgets(line, sizeof(line), f) != NULL) {
        long long v = 0;
        if (sscanf(line, "last_fired=%lld", &v) == 1) st->last_fired = v;
        else if (sscanf(line, "fired=%lld", &v) == 1) st->fired = v;
        else if (sscanf(line, "last_value=%lld", &v) == 1) st->last_value = v;
    }
    fclose(f);
}

static void rstate_save(const char *statedir, const char *id, const struct rstate *st)
{
    char path[600], tmp[640];
    FILE *f;
    rstate_path(path, sizeof(path), statedir, id);
    snprintf(tmp, sizeof(tmp), "%s.tmp", path);
    f = fopen(tmp, "w");
    if (f == NULL) return;
    fprintf(f, "last_fired=%lld\nfired=%lld\nlast_value=%lld\n",
            st->last_fired, st->fired, st->last_value);
    fclose(f);
    if (rename(tmp, path) != 0) unlink(tmp);
}

/* ---------- 动作 ---------- */

static int run_exec(const char *cmd)
{
    pid_t pid = fork();
    int waited_ms = 0;
    int status = 0;
    if (pid < 0) return -1;
    if (pid == 0) {
        int devnull = open("/dev/null", O_RDWR);
        if (devnull >= 0) {
            dup2(devnull, STDIN_FILENO);
            dup2(devnull, STDOUT_FILENO);
            dup2(devnull, STDERR_FILENO);
            if (devnull > 2) close(devnull);
        }
        execl("/bin/sh", "sh", "-c", cmd, (char *)NULL);
        _exit(127);
    }
    for (;;) {
        pid_t w = waitpid(pid, &status, WNOHANG);
        if (w == pid) break;
        if (w < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        if (waited_ms >= GOAL_EXEC_TIMEOUT_MS) {
            kill(pid, SIGKILL);
            waitpid(pid, &status, 0);
            return -2;
        }
        struct timespec ts = {0, 50 * 1000 * 1000};
        nanosleep(&ts, NULL);
        waited_ms += 50;
    }
    if (WIFEXITED(status)) return WEXITSTATUS(status);
    if (WIFSIGNALED(status)) return 128 + WTERMSIG(status);
    return -1;
}

static int append_line(const char *path, const char *line)
{
    FILE *f = fopen(path, "a");
    if (f == NULL) return -1;
    fputs(line, f);
    fputc('\n', f);
    fclose(f);
    return 0;
}

/* ---------- will 账本（aos-core generation 审计，best-effort） ---------- */

/* 把账本字段压成单行：制表符/换行/控制字符换空格，并按 UTF-8 字符边界截断 */
static void will_sanitize(const char *in, char *out, size_t cap, size_t max_bytes)
{
    size_t o = 0;
    const unsigned char *p = (const unsigned char *)in;
    if (cap == 0) return;
    while (*p != '\0' && o + 1 < cap && o < max_bytes) {
        unsigned char c = *p;
        out[o++] = (c == '\t' || c == '\n' || c == '\r' || c < 0x20) ? ' ' : (char)c;
        p++;
    }
    /* 截断落在多字节字符中间时退到字符边界，避免账本出现非法 UTF-8 */
    if (*p != '\0') {
        while (o > 0 && (((unsigned char)out[o - 1] & 0xC0u) == 0x80u)) o--;
        if (o > 0 && ((unsigned char)out[o - 1] & 0xC0u) == 0xC0u) o--;
    }
    out[o] = '\0';
}

/* 规则 id → 账本路径后缀（只保留 [A-Za-z0-9._-]，<=48） */
static void will_id_sanitize(const char *id, char *out, size_t cap)
{
    size_t o = 0;
    if (cap == 0) return;
    for (const unsigned char *p = (const unsigned char *)id; *p && o + 1 < cap && o < 48u; p++) {
        unsigned char c = *p;
        int ok = (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
                 (c >= '0' && c <= '9') || c == '-' || c == '_' || c == '.';
        out[o++] = ok ? (char)c : '_';
    }
    out[o] = '\0';
    if (o == 0) snprintf(out, cap, "unnamed");
}

/* 向 aos-core 发一条 WillPatch（goal.rule.<id> / goal.event.<id>）；成功返回 0 并
 * 把回执里的 generation 写入 g_will_generation。失败不阻塞规则执行（返回 -1）。 */
static int will_note(const char *actor, const char *path, const char *new_value, const char *reason)
{
    int fd;
    struct sockaddr_un addr;
    struct timeval tv;
    char line[1024];
    char val[GOAL_WILL_VALUE_MAX + 1];
    char rsn[GOAL_WILL_REASON_MAX + 1];
    char act[64];
    char reqid[64];
    char resp[512];
    ssize_t got = 0;
    static unsigned long seq = 0;
    const char *p;
    char *bar;

    if (g_core_socket[0] == '\0') return 0; /* 账本显式关闭 */
    if (strlen(g_core_socket) >= sizeof(addr.sun_path)) return -1;
    will_sanitize(new_value, val, sizeof(val), GOAL_WILL_VALUE_MAX);
    will_sanitize(reason, rsn, sizeof(rsn), GOAL_WILL_REASON_MAX);
    will_sanitize(actor, act, sizeof(act), 40u);
    if (val[0] == '\0') snprintf(val, sizeof(val), "-");
    if (rsn[0] == '\0') snprintf(rsn, sizeof(rsn), "goald");
    if (act[0] == '\0') snprintf(act, sizeof(act), "system");
    seq++;
    snprintf(reqid, sizeof(reqid), "goal-%ld-%lu", (long)getpid(), seq);

    fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0) return -1;
    tv.tv_sec = 2;
    tv.tv_usec = 0;
    setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
    setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, sizeof(tv));
    memset(&addr, 0, sizeof(addr));
    addr.sun_family = AF_UNIX;
    memcpy(addr.sun_path, g_core_socket, strlen(g_core_socket) + 1u);
    if (connect(fd, (struct sockaddr *)&addr, (socklen_t)sizeof(addr)) != 0) {
        close(fd);
        return -1;
    }
    snprintf(line, sizeof(line), "WillPatch\t%s\t%s\t%s\t%s\t%s\n",
             reqid, act, path, val, rsn);
    if (send(fd, line, strlen(line), 0) != (ssize_t)strlen(line)) {
        close(fd);
        return -1;
    }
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
    p = resp + 18u; /* reqid|ok|generation|err */
    bar = strchr(p, '|');
    if (bar == NULL) return -1;
    p = bar + 1;
    if (p[0] != '1' || p[1] != '|') return -1;
    p += 2;
    g_will_generation = atoll(p);
    return 0;
}

/* 规则摘要（<=255 B，账本 new 字段检索友好）：sensor/op/threshold/for/cooldown/action[/arg] */
static void rule_summary(const struct rule *r, char *out, size_t cap)
{
    int n = snprintf(out, cap,
                     "sensor=%s op=%s threshold=%lld for_s=%lld cooldown_s=%lld action=%s",
                     r->sensor, r->op, r->threshold, r->for_s, r->cooldown_s, r->action);
    if (strcmp(r->action, "exec") == 0 && r->arg[0] != '\0' && n > 0 && (size_t)n + 8 < cap) {
        char earg[160];
        will_sanitize(r->arg, earg, sizeof(earg), 128u);
        snprintf(out + n, cap - (size_t)n, " arg=%s", earg);
    }
}

/* 记一条规则变更到 will 账本；成功时 verbose 打印 GOAL_WILL，失败打印 GOAL_WILL_WARN */
static void will_note_rule(const char *actor, const char *path, const char *new_value,
                           const char *reason, int verbose)
{
    if (will_note(actor, path, new_value, reason) == 0) {
        if (verbose && g_core_socket[0] != '\0') {
            printf("GOAL_WILL path=%s gen=%lld\n", path, g_will_generation);
            fflush(stdout);
        }
    } else if (g_core_socket[0] != '\0') {
        fprintf(stderr, "GOAL_WILL_WARN path=%s core=%s unavailable\n", path, g_core_socket);
    }
}

/* 评估一条规则：返回 1 表示触发一次。 */
static int rule_eval(const struct rule *r, const char *state_dir,
                     const char *events_path, const char *notify_path,
                     long long now, long long value, long long *exit_out)
{
    char spath[600];
    struct rstate st;
    char ev[GOAL_LINE_LEN * 2];
    char emsg[GOAL_MSG_LEN * 2], earg[GOAL_ARG_LEN * 2], eid[GOAL_ID_LEN * 2];
    int exit_code = 0;

    rstate_load(state_dir, r->id, &st);
    if (st.last_fired > 0 && now >= st.last_fired &&
        now - st.last_fired < r->cooldown_s) {
        return 0;
    }

    if (strcmp(r->action, "exec") == 0) {
        exit_code = run_exec(r->arg);
    } else if (strcmp(r->action, "notify") == 0) {
        char nline[GOAL_MSG_LEN * 2 + 256];
        json_escape(r->message, emsg, sizeof(emsg));
        snprintf(nline, sizeof(nline),
                 "{\"ts\":%lld,\"id\":\"%s\",\"message\":\"%s\",\"sensor\":\"%s\","
                 "\"op\":\"%s\",\"threshold\":%lld,\"action\":\"%s\",\"value\":%lld}",
                 now, r->id, emsg, r->sensor, r->op, r->threshold, r->action, value);
        append_line(notify_path, nline);
        exit_code = 0;
    } else {
        exit_code = 0;
    }

    st.last_fired = now;
    st.fired += 1;
    st.last_value = value;
    rstate_save(state_dir, r->id, &st);
    rstate_path(spath, sizeof(spath), state_dir, r->id);
    (void)spath;

    json_escape(r->id, eid, sizeof(eid));
    json_escape(r->message, emsg, sizeof(emsg));
    json_escape(r->arg, earg, sizeof(earg));
    snprintf(ev, sizeof(ev),
             "{\"ts\":%lld,\"id\":\"%s\",\"sensor\":\"%s\",\"value\":%lld,\"op\":\"%s\","
             "\"threshold\":%lld,\"action\":\"%s\",\"arg\":\"%s\",\"exit\":%d,"
             "\"ok\":%s,\"fired\":%lld,\"message\":\"%s\"}",
             now, eid, r->sensor, value, r->op, r->threshold, r->action, earg,
             exit_code, (exit_code == 0) ? "true" : "false", st.fired, emsg);
    append_line(events_path, ev);
    {
        char idpart[64], wpath[96], wnew[GOAL_WILL_VALUE_MAX + 1], wrsn[GOAL_WILL_REASON_MAX + 1];
        will_id_sanitize(r->id, idpart, sizeof(idpart));
        snprintf(wpath, sizeof(wpath), "goal.event.%s", idpart);
        snprintf(wnew, sizeof(wnew),
                 "fired sensor=%s value=%lld op=%s threshold=%lld action=%s exit=%d ok=%d fired=%lld",
                 r->sensor, value, r->op, r->threshold, r->action, exit_code,
                 (exit_code == 0) ? 1 : 0, st.fired);
        snprintf(wrsn, sizeof(wrsn), "rule %s fired (value=%lld)", r->id, value);
        will_note_rule("system", wpath, wnew, wrsn, 1);
    }
    *exit_out = exit_code;
    return 1;
}

struct eval_stats {
    int evaluated;
    int fired;
    int skipped_sensor;
    int skipped_cooldown;
};

static void tick_once(const char *dir, long long now, int verbose, struct eval_stats *out)
{
    char rules_path[512], events_path[512], notify_path[512], statedir[512], pidfile[512];
    static struct rule rules[GOAL_MAX_RULES];
    static char since_id[GOAL_MAX_RULES][GOAL_ID_LEN];
    static long long since_val[GOAL_MAX_RULES];
    int n, i, j;
    memset(out, 0, sizeof(*out));
    state_paths(dir, rules_path, events_path, notify_path, statedir, pidfile, sizeof(rules_path));
    n = rules_load(rules_path, rules, GOAL_MAX_RULES);
    /* 规则每次 tick 重读（改规则无需重启 daemon），把上 tick 的「连续成立起点」按 id 接上 */
    for (i = 0; i < n; i++) {
        rules[i].since = 0;
        for (j = 0; j < GOAL_MAX_RULES; j++) {
            if (since_id[j][0] != '\0' && strcmp(since_id[j], rules[i].id) == 0) {
                rules[i].since = since_val[j];
                break;
            }
        }
    }
    for (i = 0; i < n; i++) {
        struct rule *r = &rules[i];
        long long value = 0, exit_code = 0;
        if (!r->enabled) { r->since = 0; continue; }
        if (sensor_read(r->sensor, &value) != 0) {
            out->skipped_sensor++;
            continue;
        }
        out->evaluated++;
        if (!cmp_ll(value, r->op, r->threshold)) {
            r->since = 0;
            continue;
        }
        if (r->since == 0) r->since = now;
        if (now - r->since < r->for_s) continue;
        if (!rule_eval(r, statedir, events_path, notify_path, now, value, &exit_code)) {
            out->skipped_cooldown++;
            continue;
        }
        r->since = 0;
        out->fired++;
        if (verbose) {
            printf("GOAL_FIRED id=%s sensor=%s value=%lld op=%s threshold=%lld action=%s exit=%lld\n",
                   r->id, r->sensor, value, r->op, r->threshold, r->action, exit_code);
            fflush(stdout);
        }
    }
    memset(since_id, 0, sizeof(since_id));
    memset(since_val, 0, sizeof(since_val));
    for (i = 0; i < n && i < GOAL_MAX_RULES; i++) {
        snprintf(since_id[i], sizeof(since_id[i]), "%s", rules[i].id);
        since_val[i] = rules[i].since;
    }
}

/* ---------- CLI ---------- */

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

static long long opt_ll(int argc, char **argv, const char *name, long long def)
{
    const char *v = opt_val(argc, argv, name, NULL);
    if (v == NULL) return def;
    return atoll(v);
}

static int cmd_add(int argc, char **argv, const char *dir)
{
    char rules_path[512], events_path[512], notify_path[512], statedir[512], pidfile[512];
    const char *sensor = opt_val(argc, argv, "--sensor", NULL);
    const char *op = opt_val(argc, argv, "--op", NULL);
    const char *action = opt_val(argc, argv, "--action", NULL);
    const char *op_thr = opt_val(argc, argv, "--threshold", NULL);
    const char *arg = opt_val(argc, argv, "--arg", "");
    const char *msg = opt_val(argc, argv, "--message", "");
    const char *id = opt_val(argc, argv, "--id", NULL);
    struct rule r;
    char line[GOAL_LINE_LEN];
    char auto_id[GOAL_ID_LEN];

    if (sensor == NULL || !sensor_known(sensor)) {
        fprintf(stderr, "GOALD_FAIL: unknown or missing --sensor (known: disk_free_mb disk_used_pct mem_avail_mb load1_c temp_c procs uptime_s body_temp_c body_hum_pct svc:<unit> http:<port><path>)\n");
        return 2;
    }
    if (op == NULL || !op_valid(op)) die("invalid or missing --op (< <= > >= == !=)");
    if (op_thr == NULL) die("missing --threshold");
    if (action == NULL || !action_valid(action)) die("invalid or missing --action (log|notify|exec)");
    if (strcmp(action, "exec") == 0 && arg[0] == '\0') die("exec action requires --arg");
    state_paths(dir, rules_path, events_path, notify_path, statedir, pidfile, sizeof(rules_path));
    if (mkdir_p(dir) != 0 || mkdir_p(statedir) != 0) die("cannot create state dir %s", dir);
    if (id == NULL || id[0] == '\0') {
        long long now = now_epoch();
        int k;
        for (k = 0; k < 1000; k++) {
            snprintf(auto_id, sizeof(auto_id), "g%lld-%d", now, k);
            if (!rule_id_exists(rules_path, auto_id)) break;
        }
        id = auto_id;
    }
    if (strlen(id) >= GOAL_ID_LEN) die("id too long");
    if (rule_id_exists(rules_path, id)) die("duplicate id %s", id);
    memset(&r, 0, sizeof(r));
    snprintf(r.id, sizeof(r.id), "%s", id);
    snprintf(r.sensor, sizeof(r.sensor), "%s", sensor);
    snprintf(r.op, sizeof(r.op), "%s", op);
    r.threshold = atoll(op_thr);
    r.for_s = opt_ll(argc, argv, "--for", 0);
    r.cooldown_s = opt_ll(argc, argv, "--cooldown", 300);
    snprintf(r.action, sizeof(r.action), "%s", action);
    snprintf(r.arg, sizeof(r.arg), "%s", arg);
    snprintf(r.message, sizeof(r.message), "%s", msg);
    r.enabled = 1;
    if (r.for_s < 0) r.for_s = 0;
    if (r.cooldown_s < 0) r.cooldown_s = 0;
    rule_format(&r, line, sizeof(line));
    if (append_line(rules_path, line) != 0) die("cannot write %s", rules_path);
    {
        const char *actor = opt_val(argc, argv, "--actor", "root");
        const char *reason = opt_val(argc, argv, "--reason", "goald:rule-add");
        char idpart[64], wpath[96], summary[GOAL_WILL_VALUE_MAX + 1];
        will_id_sanitize(r.id, idpart, sizeof(idpart));
        snprintf(wpath, sizeof(wpath), "goal.rule.%s", idpart);
        rule_summary(&r, summary, sizeof(summary));
        will_note_rule(actor, wpath, summary, reason, 1);
    }
    printf("GOAL_ADDED id=%s sensor=%s op=%s threshold=%lld for_s=%lld cooldown_s=%lld action=%s\n",
           r.id, r.sensor, r.op, r.threshold, r.for_s, r.cooldown_s, r.action);
    return 0;
}

static int cmd_remove(int argc, char **argv, const char *dir)
{
    char rules_path[512], events_path[512], notify_path[512], statedir[512], pidfile[512];
    char tmp_path[560], line[GOAL_LINE_LEN], spath[600];
    const char *id = NULL;
    FILE *in, *out;
    struct rule removed_rule;
    int removed = 0, i, ri = -1;
    for (i = 1; i < argc; i++) {
        if (strcmp(argv[i], "remove") == 0) { ri = i; break; }
    }
    if (ri >= 0 && ri + 1 < argc && argv[ri + 1][0] != '-') id = argv[ri + 1];
    if (id == NULL) die("usage: aos-goald remove <id>");
    state_paths(dir, rules_path, events_path, notify_path, statedir, pidfile, sizeof(rules_path));
    in = fopen(rules_path, "r");
    if (in == NULL) die("no rules file at %s", rules_path);
    snprintf(tmp_path, sizeof(tmp_path), "%s.tmp", rules_path);
    out = fopen(tmp_path, "w");
    if (out == NULL) { fclose(in); die("cannot write %s", tmp_path); }
    while (fgets(line, sizeof(line), in) != NULL) {
        struct rule r;
        size_t l = strlen(line);
        while (l > 0 && (line[l - 1] == '\n' || line[l - 1] == '\r')) line[--l] = '\0';
        if (l == 0) continue;
        if (rule_parse(line, &r) == 0 && strcmp(r.id, id) == 0) {
            removed = 1;
            removed_rule = r;
            continue;
        }
        fprintf(out, "%s\n", line);
    }
    fclose(in);
    fclose(out);
    if (rename(tmp_path, rules_path) != 0) { unlink(tmp_path); die("rename failed"); }
    if (!removed) die("rule not found: %s", id);
    rstate_path(spath, sizeof(spath), statedir, id);
    unlink(spath);
    {
        const char *actor = opt_val(argc, argv, "--actor", "root");
        const char *reason = opt_val(argc, argv, "--reason", "goald:rule-remove");
        char idpart[64], wpath[96], summary[GOAL_WILL_VALUE_MAX + 1];
        will_id_sanitize(id, idpart, sizeof(idpart));
        snprintf(wpath, sizeof(wpath), "goal.rule.%s", idpart);
        rule_summary(&removed_rule, summary, sizeof(summary));
        will_note_rule(actor, wpath, "removed", reason, 1);
        (void)summary;
    }
    printf("GOAL_REMOVED id=%s\n", id);
    return 0;
}

static int cmd_list(int argc, char **argv, const char *dir)
{
    (void)argc; (void)argv;
    char rules_path[512], events_path[512], notify_path[512], statedir[512], pidfile[512];
    struct rule rules[GOAL_MAX_RULES];
    int n, i;
    state_paths(dir, rules_path, events_path, notify_path, statedir, pidfile, sizeof(rules_path));
    n = rules_load(rules_path, rules, GOAL_MAX_RULES);
    printf("GOALS count=%d dir=%s\n", n, dir);
    for (i = 0; i < n; i++) {
        struct rstate st;
        long long value = 0;
        int ok = sensor_read(rules[i].sensor, &value) == 0;
        rstate_load(statedir, rules[i].id, &st);
        printf("GOAL id=%s enabled=%d sensor=%s value=%s%lld op=%s threshold=%lld for_s=%lld cooldown_s=%lld action=%s fired=%lld last_fired=%lld arg=%s message=%s\n",
               rules[i].id, rules[i].enabled, rules[i].sensor, ok ? "" : "ERR:", value,
               rules[i].op, rules[i].threshold, rules[i].for_s, rules[i].cooldown_s,
               rules[i].action, st.fired, st.last_fired, rules[i].arg, rules[i].message);
    }
    return 0;
}

static int count_lines(const char *path)
{
    FILE *f = fopen(path, "r");
    int c = 0, ch;
    if (f == NULL) return 0;
    while ((ch = fgetc(f)) != EOF) {
        if (ch == '\n') c++;
    }
    fclose(f);
    return c;
}

static int cmd_status(int argc, char **argv, const char *dir)
{
    (void)argc; (void)argv;
    char rules_path[512], events_path[512], notify_path[512], statedir[512], pidfile[512];
    struct rule rules[GOAL_MAX_RULES];
    int n;
    long long pid = 0;
    FILE *f;
    state_paths(dir, rules_path, events_path, notify_path, statedir, pidfile, sizeof(rules_path));
    n = rules_load(rules_path, rules, GOAL_MAX_RULES);
    f = fopen(pidfile, "r");
    if (f != NULL) {
        if (fscanf(f, "%lld", &pid) != 1) pid = 0;
        fclose(f);
    }
    printf("GOALD_STATUS dir=%s rules=%d events=%d notify=%d daemon_pid=%lld daemon_alive=%s will_socket=%s\n",
           dir, n, count_lines(events_path), count_lines(notify_path), pid,
           (pid > 0 && kill((pid_t)pid, 0) == 0) ? "yes" : "no",
           g_core_socket[0] != '\0' ? g_core_socket : "off");
    return 0;
}

static int cmd_run(int argc, char **argv, const char *dir)
{
    char rules_path[512], events_path[512], notify_path[512], statedir[512], pidfile[512];
    struct eval_stats st;
    long long interval = opt_ll(argc, argv, "--interval", 2);
    int oneshot = strcmp(argv[1], "run-once") == 0;
    state_paths(dir, rules_path, events_path, notify_path, statedir, pidfile, sizeof(rules_path));
    if (mkdir_p(dir) != 0 || mkdir_p(statedir) != 0) die("cannot create state dir %s", dir);
    if (interval < 1) interval = 1;
    {
        FILE *f = fopen(pidfile, "w");
        if (f != NULL) { fprintf(f, "%lld\n", (long long)getpid()); fclose(f); }
    }
    signal(SIGINT, on_signal);
    signal(SIGTERM, on_signal);
    if (oneshot) {
        tick_once(dir, now_epoch(), 1, &st);
        printf("RUN_ONCE evaluated=%d fired=%d skipped_sensor=%d skipped_cooldown=%d\n",
               st.evaluated, st.fired, st.skipped_sensor, st.skipped_cooldown);
        unlink(pidfile);
        return 0;
    }
    printf("GOALD_READY pid=%lld interval=%lld dir=%s\n", (long long)getpid(), interval, dir);
    fflush(stdout);
    while (!g_stop) {
        long long deadline;
        tick_once(dir, now_epoch(), 1, &st);
        deadline = now_epoch() + interval;
        while (!g_stop && now_epoch() < deadline) {
            struct timespec ts = {0, 100 * 1000 * 1000};
            nanosleep(&ts, NULL);
        }
    }
    unlink(pidfile);
    printf("GOALD_STOPPED\n");
    return 0;
}

static void usage(void)
{
    fprintf(stderr,
            "usage:\n"
            "  aos-goald [--state-dir DIR] add --sensor S --op OP --threshold N [--for S] [--cooldown S]\n"
            "            --action log|notify|exec [--arg CMD] [--message TEXT] [--id ID]\n"
            "  aos-goald [--state-dir DIR] list\n"
            "  aos-goald [--state-dir DIR] remove <id>\n"
            "  aos-goald [--state-dir DIR] status\n"
            "  aos-goald [--state-dir DIR] run-once [--interval S]\n"
            "  aos-goald [--state-dir DIR] daemon [--interval S]\n"
            "  global: --core-socket PATH (default " GOAL_DEFAULT_CORE_SOCKET "; env AOS_GOALD_CORE_SOCKET;\n"
            "          AOS_GOALD_LEDGER=0 disables will-ledger rows)\n"
            "  add/remove: --actor WHO --reason WHY (audited in the will ledger)\n");
}

int main(int argc, char **argv)
{
    char dir[384];
    const char *cmd = NULL;
    int cmd_idx = -1;
    const char *sd = opt_val(argc, argv, "--state-dir", GOAL_DEFAULT_DIR);
    const char *cs = opt_val(argc, argv, "--core-socket", NULL);
    const char *cse = getenv("AOS_GOALD_CORE_SOCKET");
    const char *ledger_off = getenv("AOS_GOALD_LEDGER");
    snprintf(dir, sizeof(dir), "%s", sd);
    if (cs != NULL) {
        snprintf(g_core_socket, sizeof(g_core_socket), "%s", cs);
    } else if (cse != NULL) {
        snprintf(g_core_socket, sizeof(g_core_socket), "%s", cse);
    }
    if (ledger_off != NULL && strcmp(ledger_off, "0") == 0) g_core_socket[0] = '\0';
    for (int i = 1; i < argc; i++) {
        if (argv[i][0] == '-') {
            if (strcmp(argv[i], "--state-dir") == 0 || strcmp(argv[i], "--sensor") == 0 ||
                strcmp(argv[i], "--op") == 0 || strcmp(argv[i], "--threshold") == 0 ||
                strcmp(argv[i], "--for") == 0 || strcmp(argv[i], "--cooldown") == 0 ||
                strcmp(argv[i], "--action") == 0 || strcmp(argv[i], "--arg") == 0 ||
                strcmp(argv[i], "--message") == 0 || strcmp(argv[i], "--id") == 0 ||
                strcmp(argv[i], "--interval") == 0 || strcmp(argv[i], "--actor") == 0 ||
                strcmp(argv[i], "--reason") == 0 || strcmp(argv[i], "--core-socket") == 0) {
                i++; /* 跳过选项值 */
                continue;
            }
            continue;
        }
        cmd = argv[i];
        cmd_idx = i;
        break;
    }
    if (cmd == NULL) { usage(); return 2; }
    if (strcmp(cmd, "add") == 0) return cmd_add(argc, argv, dir);
    if (strcmp(cmd, "remove") == 0) return cmd_remove(argc, argv, dir);
    if (strcmp(cmd, "list") == 0) return cmd_list(argc, argv, dir);
    if (strcmp(cmd, "status") == 0) return cmd_status(argc, argv, dir);
    if (strcmp(cmd, "run-once") == 0 || strcmp(cmd, "daemon") == 0) {
        /* cmd_run 依赖 argv[1] 判断模式：做一次紧凑重排 */
        char *sub[64];
        int sc = 0;
        sub[sc++] = argv[0];
        sub[sc++] = argv[cmd_idx];
        for (int i = 1; i < argc && sc < 63; i++) {
            if (i == cmd_idx) continue;
            sub[sc++] = argv[i];
        }
        sub[sc] = NULL;
        return cmd_run(sc, sub, dir);
    }
    usage();
    return 2;
}
