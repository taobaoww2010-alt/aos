/*
 * aos-recipe — 自主体配方事务应用器（VISION §7「受控演进」最小闭环）
 *
 * 解决的问题：#11「主体改配方 → 重编/生效 → 验证 → 失败自动回滚」不能只停留在
 * 账本里写一行。这里把「配方」落成受白名单约束的键值文件，并做原子事务：
 *
 *   apply --candidate FILE
 *     1) 解析候选配方（白名单键 + 范围校验；未知键/非法值直接拒绝，不落盘）
 *     2) 备份当前配方 → recipe.prev，原子写入新配方 → recipe.conf（+ 派生 body.env）
 *     3) 执行 apply 命令（默认 systemctl restart aos-body.service：让新配方生效）
 *     4) 执行 verify（内置校验或 --verify-cmd）：失败或 apply 命令失败 →
 *        自动恢复 recipe.prev（+ body.env）→ 执行 rollback 命令 → 记 history
 *   status / get <key> / history / rollback（人工回退到 prev）
 *
 * 数据（默认 /var/lib/aos/recipe，p7 持久目录）：
 *   recipe.conf          当前生效配方（key=value 行）
 *   recipe.prev          上一次成功应用前的配方（原子备份）
 *   body.env             systemd EnvironmentFile（AOS_BODY_PERIOD_MS=...）
 *   recipe.history.jsonl 每次 apply/rollback 的审计行（actor/reason/old/new/result）
 *
 * 键白名单（受控边界，非任意配置）：
 *   body.period_ms  身体遥测采样周期毫秒，解析范围 100..600000；
 *                   验证边界 100..5000（过频采样视为无效 → 回滚）
 *
 * 本文件只依赖 libc（严格链 cross2 GCC 15.2.0 + sysroot-p6 编译，不链接第三方库）。
 */

#define _GNU_SOURCE
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#define RECIPE_DEFAULT_DIR "/var/lib/aos/recipe"
#define RECIPE_BODY_UNIT "aos-body.service"
#define RECIPE_CMD_TIMEOUT_MS 15000
#define RECIPE_VERIFY_TIMEOUT_MS 10000
#define RECIPE_MAX_KEYS 8
#define RECIPE_LINE_LEN 512

struct rkey {
    const char *name;
    const char *def;
    long long min;
    long long max;
    long long vmin; /* 验证边界（生效后必须落在 [vmin,vmax]） */
    long long vmax;
};

static const struct rkey g_keys[] = {
    {"body.period_ms", "1000", 100, 600000, 100, 5000},
};
#define RECIPE_NKEYS ((int)(sizeof(g_keys) / sizeof(g_keys[0])))

struct recipe {
    char val[RECIPE_MAX_KEYS][64];
};

static void die(const char *fmt, ...)
{
    va_list ap;
    va_start(ap, fmt);
    fprintf(stderr, "RECIPE_FAIL: ");
    vfprintf(stderr, fmt, ap);
    fprintf(stderr, "\n");
    va_end(ap);
    exit(2);
}

static const struct rkey *key_find(const char *name)
{
    int i;
    for (i = 0; i < RECIPE_NKEYS; i++) {
        if (strcmp(g_keys[i].name, name) == 0) return &g_keys[i];
    }
    return NULL;
}

static int key_index(const char *name)
{
    int i;
    for (i = 0; i < RECIPE_NKEYS; i++) {
        if (strcmp(g_keys[i].name, name) == 0) return i;
    }
    return -1;
}

static long long now_epoch(void)
{
    return (long long)time(NULL);
}

static char *trim(char *s)
{
    size_t n;
    while (*s == ' ' || *s == '\t') s++;
    n = strlen(s);
    while (n > 0 && (s[n - 1] == ' ' || s[n - 1] == '\t' || s[n - 1] == '\n' || s[n - 1] == '\r')) s[--n] = '\0';
    return s;
}

static int parse_long(const char *s, long long *out)
{
    char *end = NULL;
    long long v;
    if (s == NULL || s[0] == '\0') return -1;
    errno = 0;
    v = strtoll(s, &end, 10);
    if (errno != 0 || end == s || *end != '\0') return -1;
    *out = v;
    return 0;
}

static void recipe_defaults(struct recipe *r)
{
    int i;
    memset(r, 0, sizeof(*r));
    for (i = 0; i < RECIPE_NKEYS; i++) snprintf(r->val[i], sizeof(r->val[i]), "%s", g_keys[i].def);
}

/* 从 key=value 文本加载（overlay=1 时在现有值上覆盖，未知键/重复键/越界返回错误描述） */
static int recipe_parse_text(const char *text, struct recipe *r, int overlay, char *err, size_t errcap)
{
    char buf[4096];
    char *line, *save = NULL;
    int seen[RECIPE_MAX_KEYS];
    int i;
    memset(seen, 0, sizeof(seen));
    if (!overlay) recipe_defaults(r);
    snprintf(buf, sizeof(buf), "%s", text);
    for (line = strtok_r(buf, "\n", &save); line != NULL; line = strtok_r(NULL, "\n", &save)) {
        char *s = trim(line), *eq, *k, *v;
        const struct rkey *rk;
        long long n;
        int idx;
        if (s[0] == '\0' || s[0] == '#') continue;
        eq = strchr(s, '=');
        if (eq == NULL) { snprintf(err, errcap, "malformed line: %s", s); return -1; }
        *eq = '\0';
        k = trim(s);
        v = trim(eq + 1);
        rk = key_find(k);
        if (rk == NULL) { snprintf(err, errcap, "unknown key: %s", k); return -1; }
        idx = key_index(k);
        if (seen[idx]) { snprintf(err, errcap, "duplicate key: %s", k); return -1; }
        seen[idx] = 1;
        if (parse_long(v, &n) != 0 || n < rk->min || n > rk->max) {
            snprintf(err, errcap, "invalid value for %s: %s (range %lld..%lld)", k, v, rk->min, rk->max);
            return -1;
        }
        snprintf(r->val[idx], sizeof(r->val[idx]), "%lld", n);
    }
    (void)i;
    return 0;
}

static int read_file(const char *path, char *out, size_t cap)
{
    FILE *f = fopen(path, "r");
    size_t n;
    if (f == NULL) return -1;
    n = fread(out, 1, cap - 1, f);
    out[n] = '\0';
    fclose(f);
    return 0;
}

static void recipe_load(const char *dir, struct recipe *r)
{
    char path[600], text[4096], err[160];
    recipe_defaults(r);
    snprintf(path, sizeof(path), "%s/recipe.conf", dir);
    if (read_file(path, text, sizeof(text)) != 0) return;
    if (recipe_parse_text(text, r, 1, err, sizeof(err)) != 0) recipe_defaults(r);
}

static void recipe_format(const struct recipe *r, char *out, size_t cap)
{
    size_t o = 0;
    int i;
    out[0] = '\0';
    for (i = 0; i < RECIPE_NKEYS; i++) {
        int n = snprintf(out + o, cap > o ? cap - o : 0, "%s%s=%s\n", i ? "" : "", g_keys[i].name, r->val[i]);
        if (n < 0) break;
        o += (size_t)n;
        if (o >= cap) break;
    }
}

static void body_env_format(const struct recipe *r, char *out, size_t cap)
{
    int idx = key_index("body.period_ms");
    if (idx >= 0) snprintf(out, cap, "AOS_BODY_PERIOD_MS=%s\n", r->val[idx]);
    else snprintf(out, cap, "AOS_BODY_PERIOD_MS=1000\n");
}

static int write_atomic(const char *path, const char *text)
{
    char tmp[640];
    FILE *f;
    snprintf(tmp, sizeof(tmp), "%s.tmp", path);
    f = fopen(tmp, "w");
    if (f == NULL) return -1;
    fputs(text, f);
    if (fclose(f) != 0) { unlink(tmp); return -1; }
    if (rename(tmp, path) != 0) { unlink(tmp); return -1; }
    return 0;
}

static int write_recipe_files(const char *dir, const struct recipe *r)
{
    char path[600], text[1024];
    recipe_format(r, text, sizeof(text));
    snprintf(path, sizeof(path), "%s/recipe.conf", dir);
    if (write_atomic(path, text) != 0) return -1;
    body_env_format(r, text, sizeof(text));
    snprintf(path, sizeof(path), "%s/body.env", dir);
    if (write_atomic(path, text) != 0) return -1;
    return 0;
}

static int mkdir_p(const char *path)
{
    char tmp[512];
    size_t len;
    snprintf(tmp, sizeof(tmp), "%s", path);
    len = strlen(tmp);
    if (len == 0) return -1;
    if (tmp[len - 1] == '/') tmp[len - 1] = '\0';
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

static void append_history(const char *dir, const char *line)
{
    char path[600];
    FILE *f;
    snprintf(path, sizeof(path), "%s/recipe.history.jsonl", dir);
    f = fopen(path, "a");
    if (f == NULL) return;
    fputs(line, f);
    fputc('\n', f);
    fclose(f);
}

static void history_escape(const char *in, char *out, size_t cap)
{
    size_t o = 0;
    const unsigned char *p = (const unsigned char *)in;
    if (cap == 0) return;
    for (; *p && o + 2 < cap; p++) {
        unsigned char c = *p;
        if (c == '"' || c == '\\') { out[o++] = '\\'; out[o++] = (char)c; }
        else if (c == '\n' || c == '\r' || c == '\t' || c < 0x20) { out[o++] = ' '; }
        else { out[o++] = (char)c; }
    }
    out[o] = '\0';
}

/* 运行 /bin/sh -c cmd，带 RECIPE_* 环境变量与超时；返回退出码（超时=-2，fork 失败=-1） */
static int run_shell(const char *cmd, const char *key, const char *oldv, const char *newv, int timeout_ms)
{
    pid_t pid = fork();
    int waited = 0, status = 0;
    if (cmd == NULL || cmd[0] == '\0') return 0;
    if (pid < 0) return -1;
    if (pid == 0) {
        int devnull;
        (void)setpgid(0, 0);
        if (key != NULL) setenv("RECIPE_KEY", key, 1);
        if (oldv != NULL) setenv("RECIPE_OLD", oldv, 1);
        if (newv != NULL) setenv("RECIPE_NEW", newv, 1);
        devnull = open("/dev/null", O_RDWR);
        if (devnull >= 0) {
            dup2(devnull, STDIN_FILENO);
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
        if (waited >= timeout_ms) {
            kill(-pid, SIGKILL);
            kill(pid, SIGKILL);
            waitpid(pid, &status, 0);
            return -2;
        }
        struct timespec ts = {0, 50 * 1000 * 1000};
        nanosleep(&ts, NULL);
        waited += 50;
    }
    if (WIFEXITED(status)) return WEXITSTATUS(status);
    if (WIFSIGNALED(status)) return 128 + WTERMSIG(status);
    return -1;
}

/* 扫描 /proc/<pid>/cmdline：是否在跑 `<prog> --period-ms <want>` */
static int proc_has_period(long long want)
{
    DIR *d = opendir("/proc");
    struct dirent *de;
    int found = 0;
    if (d == NULL) return 0;
    while (!found && (de = readdir(d)) != NULL) {
        char path[64], buf[1024];
        FILE *f;
        ssize_t n;
        size_t off = 0;
        int i, saw = 0;
        if (de->d_name[0] < '0' || de->d_name[0] > '9') continue;
        snprintf(path, sizeof(path), "/proc/%s/cmdline", de->d_name);
        f = fopen(path, "rb");
        if (f == NULL) continue;
        n = (ssize_t)fread(buf, 1, sizeof(buf) - 1, f);
        fclose(f);
        if (n <= 0) continue;
        buf[n] = '\0';
        for (i = 0; i < (int)n; i++) if (buf[i] == '\0') off++;
        (void)off;
        {
            int pos = 0, next_is_period = 0;
            while (pos < (int)n) {
                const char *tok = buf + pos;
                int len = (int)strlen(tok);
                if (len == 0) { pos++; continue; }
                if (!saw) {
                    if (strstr(tok, "aos-body-sim") != NULL) saw = 1;
                } else if (next_is_period) {
                    long long v = 0;
                    if (parse_long(tok, &v) == 0 && v == want) { found = 1; break; }
                    next_is_period = 0;
                } else if (strcmp(tok, "--period-ms") == 0) {
                    next_is_period = 1;
                }
                pos += len + 1;
            }
        }
    }
    closedir(d);
    return found;
}

static int verify_builtin(const char *key, const char *val)
{
    const struct rkey *rk = key_find(key);
    long long v = 0;
    int i;
    if (rk == NULL) return 1;
    if (parse_long(val, &v) != 0) return 1;
    if (v < rk->vmin || v > rk->vmax) return 1; /* 超出可接受运行区间 → 无效配方 */
    if (strcmp(key, "body.period_ms") == 0) {
        /* systemd 环境（真机/QEMU）下要求运行时进程确实带上了新周期 */
        if (access("/run/systemd/system", F_OK) == 0 || getenv("AOS_RECIPE_REQUIRE_PROC") != NULL) {
            for (i = 0; i < 100; i++) {
                if (proc_has_period(v)) return 0;
                struct timespec ts = {0, 100 * 1000 * 1000};
                nanosleep(&ts, NULL);
            }
            return 1;
        }
    }
    return 0;
}

static const char *openv(int argc, char **argv, const char *name, const char *def)
{
    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], name) == 0) {
            if (i + 1 < argc) return argv[i + 1];
            return def;
        }
    }
    return def;
}

static const char *default_apply_cmd(void)
{
    const char *e = getenv("AOS_RECIPE_APPLY_CMD");
    if (e != NULL) return e;
    if (access("/run/systemd/system", F_OK) == 0) return "systemctl restart " RECIPE_BODY_UNIT;
    return "";
}

static const char *default_rollback_cmd(void)
{
    const char *e = getenv("AOS_RECIPE_ROLLBACK_CMD");
    if (e != NULL) return e;
    return default_apply_cmd();
}

static int cmd_status(const char *dir)
{
    struct recipe r;
    char path[600], hist[64];
    int hist_n = 0, prev = 0, i;
    FILE *f;
    recipe_load(dir, &r);
    snprintf(path, sizeof(path), "%s/recipe.prev", dir);
    prev = access(path, F_OK) == 0;
    snprintf(path, sizeof(path), "%s/recipe.history.jsonl", dir);
    f = fopen(path, "r");
    if (f != NULL) {
        char line[1024];
        while (fgets(line, sizeof(line), f) != NULL) if (line[0] == '{') hist_n++;
        fclose(f);
    }
    (void)hist;
    printf("RECIPE_STATUS dir=%s keys=%d", dir, RECIPE_NKEYS);
    for (i = 0; i < RECIPE_NKEYS; i++) printf(" %s=%s", g_keys[i].name, r.val[i]);
    printf(" prev=%s history=%d\n", prev ? "yes" : "no", hist_n);
    return 0;
}

static int cmd_get(int argc, char **argv, const char *dir)
{
    const char *key = NULL;
    int idx, i;
    struct recipe r;
    for (i = 1; i < argc; i++) {
        if (argv[i][0] == '-') {
            if (strcmp(argv[i], "--state-dir") == 0) i++;
            continue;
        }
        if (strcmp(argv[i], "get") == 0) continue;
        key = argv[i];
        break;
    }
    if (key == NULL) die("usage: aos-recipe get <key>");
    idx = key_index(key);
    if (idx < 0) die("unknown key: %s", key);
    recipe_load(dir, &r);
    printf("%s\n", r.val[idx]);
    return 0;
}

static int cmd_history(const char *dir)
{
    char path[600], line[1024];
    FILE *f;
    int n = 0;
    snprintf(path, sizeof(path), "%s/recipe.history.jsonl", dir);
    f = fopen(path, "r");
    printf("RECIPE_HISTORY dir=%s", dir);
    if (f != NULL) {
        while (fgets(line, sizeof(line), f) != NULL) {
            if (line[0] == '{') n++;
        }
        rewind(f);
        printf(" count=%d\n", n);
        while (fgets(line, sizeof(line), f) != NULL) fputs(line, stdout);
        fclose(f);
    } else {
        printf(" count=0\n");
    }
    return 0;
}

static int cmd_apply(int argc, char **argv, const char *dir)
{
    const char *candidate = openv(argc, argv, "--candidate", NULL);
    const char *actor = openv(argc, argv, "--actor", "root");
    const char *reason = openv(argc, argv, "--reason", "recipe:apply");
    const char *apply_cmd = openv(argc, argv, "--apply-cmd", NULL);
    const char *verify_cmd = openv(argc, argv, "--verify-cmd", NULL);
    const char *rollback_cmd = openv(argc, argv, "--rollback-cmd", NULL);
    char text[4096], err[200];
    char prev_path[600];
    struct recipe old, cur, next;
    char old_text[1024], new_text[1024];
    char e_actor[80], e_reason[256];
    int apply_exit = 0, verify_exit = 0, rollback_apply_exit = 0;
    int verify_exit_manual = 0;

    if (candidate == NULL) die("apply requires --candidate FILE");
    if (mkdir_p(dir) != 0) die("cannot create state dir %s", dir);
    if (read_file(candidate, text, sizeof(text)) != 0) die("cannot read candidate %s", candidate);
    recipe_load(dir, &old);
    cur = old;
    if (recipe_parse_text(text, &cur, 1, err, sizeof(err)) != 0) {
        printf("RECIPE_REJECT err=%s\n", err);
        fprintf(stderr, "RECIPE_FAIL: %s\n", err);
        return 2;
    }
    next = cur;
    recipe_format(&old, old_text, sizeof(old_text));
    recipe_format(&next, new_text, sizeof(new_text));
    snprintf(prev_path, sizeof(prev_path), "%s/recipe.prev", dir);

    /* 1) 备份当前配方 → recipe.prev（最近一次 apply 前的配方） */
    if (write_atomic(prev_path, old_text) != 0) die("cannot write %s", prev_path);
    /* 2) 原子落新配方（recipe.conf + body.env） */
    if (write_recipe_files(dir, &next) != 0) die("cannot write recipe under %s", dir);

    /* 3) 生效（重启服务 / 重编） */
    {
        const char *ac = apply_cmd != NULL ? apply_cmd : default_apply_cmd();
        char oldv[64], newv[64];
        int idx = key_index("body.period_ms");
        snprintf(oldv, sizeof(oldv), "%s", idx >= 0 ? old.val[idx] : "");
        snprintf(newv, sizeof(newv), "%s", idx >= 0 ? next.val[idx] : "");
        apply_exit = run_shell(ac, "body.period_ms", oldv, newv, RECIPE_CMD_TIMEOUT_MS);
    }
    /* 4) 验证 */
    if (verify_cmd != NULL) {
        char oldv[64], newv[64];
        int idx = key_index("body.period_ms");
        snprintf(oldv, sizeof(oldv), "%s", idx >= 0 ? old.val[idx] : "");
        snprintf(newv, sizeof(newv), "%s", idx >= 0 ? next.val[idx] : "");
        verify_exit = run_shell(verify_cmd, "body.period_ms", oldv, newv, RECIPE_VERIFY_TIMEOUT_MS);
    } else {
        verify_exit = verify_builtin("body.period_ms", next.val[key_index("body.period_ms")]);
    }

    if (apply_exit != 0 || verify_exit != 0) {
        const char *rc = rollback_cmd != NULL ? rollback_cmd
                       : (apply_cmd != NULL ? apply_cmd : default_rollback_cmd());
        char oldv[64], newv[64];
        int idx = key_index("body.period_ms");
        /* 自动回滚：恢复旧配方（conf + body.env）并重放旧配方 */
        if (write_recipe_files(dir, &old) != 0) die("rollback restore failed under %s", dir);
        snprintf(oldv, sizeof(oldv), "%s", idx >= 0 ? next.val[idx] : "");
        snprintf(newv, sizeof(newv), "%s", idx >= 0 ? old.val[idx] : "");
        rollback_apply_exit = run_shell(rc, "body.period_ms", oldv, newv, RECIPE_CMD_TIMEOUT_MS);
        if (verify_cmd == NULL) verify_exit_manual = verify_builtin("body.period_ms", old.val[idx]);
        else verify_exit_manual = 0;
        history_escape(actor, e_actor, sizeof(e_actor));
        history_escape(reason, e_reason, sizeof(e_reason));
        {
            char line[1400];
            snprintf(line, sizeof(line),
                     "{\"ts\":%lld,\"actor\":\"%s\",\"reason\":\"%s\",\"key\":\"body.period_ms\","
                     "\"old\":\"%s\",\"new\":\"%s\",\"result\":\"rolled_back\","
                     "\"apply_exit\":%d,\"verify_exit\":%d,\"restore_apply_exit\":%d,\"restored\":\"%s\"}",
                     now_epoch(), e_actor, e_reason, old.val[idx], next.val[idx],
                     apply_exit, verify_exit, rollback_apply_exit, old.val[idx]);
            append_history(dir, line);
        }
        printf("RECIPE_ROLLBACK key=body.period_ms old=%s new=%s apply_exit=%d verify_exit=%d restored=%s restore_apply_exit=%d restored_verify=%s\n",
               old.val[idx], next.val[idx], apply_exit, verify_exit, old.val[idx],
               rollback_apply_exit, verify_exit_manual == 0 ? "ok" : "fail");
        return 3;
    }

    history_escape(actor, e_actor, sizeof(e_actor));
    history_escape(reason, e_reason, sizeof(e_reason));
    {
        int idx = key_index("body.period_ms");
        char line[1400];
        snprintf(line, sizeof(line),
                 "{\"ts\":%lld,\"actor\":\"%s\",\"reason\":\"%s\",\"key\":\"body.period_ms\","
                 "\"old\":\"%s\",\"new\":\"%s\",\"result\":\"applied\","
                 "\"apply_exit\":%d,\"verify_exit\":%d}",
                 now_epoch(), e_actor, e_reason, old.val[idx], next.val[idx],
                 apply_exit, verify_exit);
        append_history(dir, line);
        printf("RECIPE_APPLIED key=body.period_ms old=%s new=%s apply_exit=%d verify_exit=%d\n",
               old.val[idx], next.val[idx], apply_exit, verify_exit);
    }
    return 0;
}

static int cmd_rollback(int argc, char **argv, const char *dir)
{
    const char *actor = openv(argc, argv, "--actor", "root");
    const char *reason = openv(argc, argv, "--reason", "recipe:manual-rollback");
    const char *apply_cmd = openv(argc, argv, "--apply-cmd", NULL);
    char prev_path[600], text[4096], err[200], e_actor[80], e_reason[256];
    struct recipe cur, prev;
    int apply_exit, idx;
    snprintf(prev_path, sizeof(prev_path), "%s/recipe.prev", dir);
    if (read_file(prev_path, text, sizeof(text)) != 0) die("no recipe.prev under %s", dir);
    recipe_load(dir, &cur);
    if (recipe_parse_text(text, &prev, 0, err, sizeof(err)) != 0) die("corrupt recipe.prev: %s", err);
    if (write_recipe_files(dir, &prev) != 0) die("cannot restore recipe under %s", dir);
    {
        const char *ac = apply_cmd != NULL ? apply_cmd : default_apply_cmd();
        idx = key_index("body.period_ms");
        apply_exit = run_shell(ac, "body.period_ms", cur.val[idx], prev.val[idx], RECIPE_CMD_TIMEOUT_MS);
    }
    history_escape(actor, e_actor, sizeof(e_actor));
    history_escape(reason, e_reason, sizeof(e_reason));
    {
        char line[1400];
        snprintf(line, sizeof(line),
                 "{\"ts\":%lld,\"actor\":\"%s\",\"reason\":\"%s\",\"key\":\"body.period_ms\","
                 "\"old\":\"%s\",\"new\":\"%s\",\"result\":\"manual_rollback\",\"apply_exit\":%d}",
                 now_epoch(), e_actor, e_reason, cur.val[idx], prev.val[idx], apply_exit);
        append_history(dir, line);
    }
    printf("RECIPE_MANUAL_ROLLBACK key=body.period_ms old=%s restored=%s apply_exit=%d\n",
           cur.val[idx], prev.val[idx], apply_exit);
    return apply_exit == 0 ? 0 : 3;
}

static void usage(void)
{
    fprintf(stderr,
            "usage:\n"
            "  aos-recipe [--state-dir DIR] status\n"
            "  aos-recipe [--state-dir DIR] get <key>\n"
            "  aos-recipe [--state-dir DIR] history\n"
            "  aos-recipe [--state-dir DIR] apply --candidate FILE [--actor WHO --reason WHY]\n"
            "            [--apply-cmd CMD] [--verify-cmd CMD] [--rollback-cmd CMD]\n"
            "  aos-recipe [--state-dir DIR] rollback [--actor WHO --reason WHY] [--apply-cmd CMD]\n"
            "  default state dir: " RECIPE_DEFAULT_DIR "\n"
            "  keys: body.period_ms (parse 100..600000, verify 100..5000)\n");
}

int main(int argc, char **argv)
{
    const char *dir = openv(argc, argv, "--state-dir", getenv("AOS_RECIPE_DIR") ? getenv("AOS_RECIPE_DIR") : RECIPE_DEFAULT_DIR);
    const char *cmd = NULL;
    for (int i = 1; i < argc; i++) {
        if (argv[i][0] == '-') {
            if (strcmp(argv[i], "--state-dir") == 0 || strcmp(argv[i], "--candidate") == 0 ||
                strcmp(argv[i], "--actor") == 0 || strcmp(argv[i], "--reason") == 0 ||
                strcmp(argv[i], "--apply-cmd") == 0 || strcmp(argv[i], "--verify-cmd") == 0 ||
                strcmp(argv[i], "--rollback-cmd") == 0) {
                i++;
                continue;
            }
            continue;
        }
        cmd = argv[i];
        break;
    }
    if (cmd == NULL) { usage(); return 2; }
    if (strcmp(cmd, "status") == 0) return cmd_status(dir);
    if (strcmp(cmd, "get") == 0) return cmd_get(argc, argv, dir);
    if (strcmp(cmd, "history") == 0) return cmd_history(dir);
    if (strcmp(cmd, "apply") == 0) return cmd_apply(argc, argv, dir);
    if (strcmp(cmd, "rollback") == 0) return cmd_rollback(argc, argv, dir);
    usage();
    return 2;
}
