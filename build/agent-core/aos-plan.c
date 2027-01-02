/*
 * aos-plan — 目标执行器（包 G5）：多步计划 = 解析 → 授权核对 → 逐步执行 → 验证 → 账本回流。
 *
 * 数据（<state-dir> 默认 /var/lib/aos）：
 *   plan/<id>.plan   计划文件（tab 分隔严格格式；字段禁 tab/换行/'|'，fail-closed）
 *   goal/            复用 aos-goald 状态目录（rules.jsonl / notify.jsonl / caps/leases.jsonl）
 *   skills-drafts/   复用 aos-distill 技能目录（frontmatter status/will_path）
 *
 * 步骤 kind（首批 4 种）：
 *   goal-rule     fork/exec aos-goald add <target...>；target 必须含 --id <ID>（回滚依赖）
 *   skill-direct  读 skills-drafts/<name>/SKILL.md，status=active 才执行；
 *                 WillPatch path=<will_path> reason="skill:<真实技能名>"（G4 服役归因零改动复用）；
 *                 will_path 拒保留命名空间（theme./cap./goal./plan./notify. 等），
 *                 提及 net.fetch/web.read 须有活租约（goal/caps/leases.jsonl）；记账成功才算执行
 *   recipe-apply  fork/exec aos-recipe apply <target...>
 *   notify        追加 goal/notify.jsonl（发出去即不可回滚）
 *
 * verify 谓词（verify=<pred>:<arg>，可 none；格式坏/未知谓词=不过，fail-closed）：
 *   none | file-exists:<path> | goal-present:<rule-id> | recipe-get:<substr>
 *
 * 账本（aos-core WillPatch；AOS_PLAN_LEDGER=0 关闭）：
 *   plan.<id>.create / plan.<id>.step<n>（ok|fail） / plan.<id>.done|cancel|rollback
 *   fail-closed：skill-direct 执行必须记账成功（无账本不执行）；其余 kind 账本不可用仅 WARN 不阻塞。
 *
 * 加固（2027-01-02「上线前全检」安全审计 R1/R2/R3）：
 *   R1 --step-target 的参数键白名单 + 危险键拒（--apply-cmd 等会被 aos-recipe 送 /bin/sh -c），
 *      plan 文件直改路径在执行前再查一次；R2 will_path 前缀白名单（不得写 state.toml/保留命名空间）；
 *      R3 lease_present 改读 <goal>/caps/leases.jsonl 并按 TSV 精确匹配 cap 字段。
 *
 * 诚实边界：回滚覆盖 goal-rule（goald remove）/ recipe-apply（aos-recipe rollback）；
 *   skill-direct 的账本级回滚由人工 aos-tools willrollback 做（本工具只标记+审计）；notify 不可回滚。
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <errno.h>
#include <time.h>
#include <fcntl.h>
#include <dirent.h>
#include <stdarg.h>
#include <sys/stat.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <sys/un.h>
#include <limits.h>

#define PLAN_DEFAULT_DIR      "/var/lib/aos"
#define PLAN_DEFAULT_CORE     "/run/aos/aos-core.sock"
#define PLAN_DEFAULT_GOALD    "/usr/bin/aos-goald"
#define PLAN_DEFAULT_RECIPE   "/usr/bin/aos-recipe"
#define PLAN_MAX_STEPS        16
#define PLAN_ID_LEN           48
#define PLAN_TITLE_LEN        128
#define PLAN_KIND_LEN         16
#define PLAN_TARGET_LEN       384
#define PLAN_VERIFY_LEN       256
#define PLAN_LINE_LEN         1024
#define PLAN_VALUE_MAX        255
#define PLAN_REASON_MAX       255
#define PLAN_ACTOR_LEN        40

static const char *KINDS[4] = { "goal-rule", "skill-direct", "recipe-apply", "notify" };

struct step {
    int  n;
    char kind[PLAN_KIND_LEN];
    char target[PLAN_TARGET_LEN];
    char verify[PLAN_VERIFY_LEN];
    int  retry;
    char onfail[12];                /* abort|continue */
    char state[12];                 /* pending|ok|fail|skipped */
    long ts;
};

struct plan {
    char   id[PLAN_ID_LEN];
    char   title[PLAN_TITLE_LEN];
    long   created;
    char   status[16];              /* armed|running|done|failed|rolled-back|cancelled */
    int    nsteps;
    struct step steps[PLAN_MAX_STEPS];
};

static char g_state_dir[384];
static char g_core_socket[256] = PLAN_DEFAULT_CORE;
static char g_goald_bin[256]   = PLAN_DEFAULT_GOALD;
static char g_recipe_bin[256]  = PLAN_DEFAULT_RECIPE;
static long g_generation = 0;
static int  g_lock_fd = -1;
static char g_lock_path[560];

static int fopen_guard_plan(const char *id, struct plan *pl); /* list 用容错版（坏文件跳过） */

/* ---------- 小工具 ---------- */

static void die(const char *fmt, ...)
{
    va_list ap;
    va_start(ap, fmt);
    fprintf(stderr, "PLAN_ERR ");
    vfprintf(stderr, fmt, ap);
    va_end(ap);
    fputc('\n', stderr);
    exit(2);
}

/* 字段值禁控制字符与 '|'（plan 行内安全；R8：ESC/0x01-0x1f 也禁，避免桌面 view_line 注入） */
static void field_check(const char *what, const char *s)
{
    if (s == NULL || s[0] == '\0') die("%s: empty", what);
    if (strlen(s) > 255)           die("%s: too long", what);
    for (const char *p = s; *p; p++) {
        unsigned char c = (unsigned char)*p;
        if (c < 0x20 || c == 0x7f || c == '|')
            die("%s: forbidden char (control/pipe)", what);
    }
}

/* field_check 的非 die 变体（plan_read 复核用）。字节级规则必须与 field_check 一致：
 * 禁 <0x20 / 0x7f / '|' / >255 字节；允许 >=0x80（中文 title / 话术依赖）。 */
static int field_check_rc(const char *s)
{
    if (s == NULL || s[0] == '\0') return -1;
    if (strlen(s) > 255) return -1;
    for (const unsigned char *p = (const unsigned char *)s; *p; p++)
        if (*p < 0x20 || *p == 0x7f || *p == '|') return -1;
    return 0;
}

/* plan id：与 cmd_new 同口径（1..23、无 '/'），并收紧到 [A-Za-z0-9._-]，
 * 阻断 plan 文件内 id 被直改成 '../../...' 后的路径穿越。 */
static int plan_id_check(const char *id)
{
    if (id == NULL || id[0] == '\0' || strlen(id) >= 24) return -1;
    for (const unsigned char *p = (const unsigned char *)id; *p; p++) {
        int ok = (*p >= 'a' && *p <= 'z') || (*p >= 'A' && *p <= 'Z') ||
                 (*p >= '0' && *p <= '9') || *p == '-' || *p == '_' || *p == '.';
        if (!ok) return -1;
    }
    return 0;
}

/* 账本 path：与 aos_core.c aos_goal_path_ok() 同款白名单。
 * will_note 的 path 未过 sanitize，必须在组装 TAB 协议行之前校验，
 * 否则被直改的 pl->id 可注入多余 TAB 字段。 */
static int ledger_path_check(const char *path)
{
    const char *rest = NULL;
    if (path == NULL) return -1;
    if (strcmp(path, "theme.package") == 0) return 0;
    if (strncmp(path, "plan.", 5u) == 0)            rest = path + 5u;
    else if (strncmp(path, "net.fetch.", 10u) == 0) rest = path + 10u;
    else if (strncmp(path, "web.read.", 9u) == 0)   rest = path + 9u;
    else return -1;
    size_t n = 0;
    for (; rest[n] != '\0'; n++) {
        unsigned char c = (unsigned char)rest[n];
        int ok = (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
                 (c >= '0' && c <= '9') || c == '-' || c == '_' || c == '.';
        if (!ok || n >= 48u) return -1;
    }
    return n > 0u ? 0 : -1;
}

/* 严格 '|' 分词（保留空尾字段）；禁 '\r'/'\n' 与多余字段。 */
static int split_pipe(char *s, char **f, int cap)
{
    int n = 0;
    char *p = s;
    if (strchr(s, '\r') != NULL || strchr(s, '\n') != NULL) return -1;
    while (1) {
        if (n >= cap) return -1;
        f[n++] = p;
        char *bar = strchr(p, '|');
        if (bar == NULL) break;
        *bar = '\0';
        p = bar + 1;
    }
    return n;
}

static int parse_u64_strict(const char *s, long *out)
{
    if (s == NULL || s[0] == '\0') return -1;
    for (const unsigned char *p = (const unsigned char *)s; *p; p++)
        if (*p < '0' || *p > '9') return -1;
    errno = 0;
    unsigned long long v = strtoull(s, NULL, 10);
    if (errno != 0 || v == 0 || v > (unsigned long long)LONG_MAX) return -1;
    *out = (long)v;
    return 0;
}

/* 严格 TAB 分词：连续 TAB / 空 token 一律拒（strtok_r 会吞掉空字段）。 */
static int split_tabs(char *line, char **f, int cap)
{
    int n = 0;
    char *p = line;
    while (1) {
        if (n >= cap) return -1;
        f[n++] = p;
        char *tab = strchr(p, '\t');
        if (tab == NULL) break;
        *tab = '\0';
        p = tab + 1;
    }
    for (int i = 0; i < n; i++) if (f[i][0] == '\0') return -1;
    return n;
}

/* R7：env 生效值的路径字符集校验。绝对路径 + 仅 [A-Za-z0-9._/-] + 长度 < cap，
 * 拒 ';' '$' 反引号 空白 引号等 shell 元字符。必须对 raw getenv 值调用，
 * 因 main 的 snprintf 会静默截断到 cap-1，查生效值会让长度分支成为死代码。 */
static int path_charset_ok(const char *p, size_t cap)
{
    if (p == NULL || p[0] != '/' || strlen(p) >= cap) return -1;
    for (const unsigned char *q = (const unsigned char *)p; *q; q++) {
        int ok = (*q >= 'a' && *q <= 'z') || (*q >= 'A' && *q <= 'Z') ||
                 (*q >= '0' && *q <= '9') ||
                 *q == '/' || *q == '.' || *q == '_' || *q == '-';
        if (!ok) return -1;
    }
    return 0;
}

static const char *optval(int argc, char **argv, const char *opt, const char *dflt)
{
    for (int i = 1; i < argc - 1; i++)
        if (strcmp(argv[i], opt) == 0) return argv[i + 1];
    return dflt;
}

static const char *optval_req(int argc, char **argv, const char *opt)
{
    for (int i = 1; i < argc - 1; i++)
        if (strcmp(argv[i], opt) == 0) return argv[i + 1];
    die("%s: missing", opt);
    return NULL;
}

static long now_s(void) { return (long)time(NULL); }

/* JSON 字符串转义（" \ 与控制字符），对齐 aos-goald json_escape 行为 */
static void json_escape(const char *in, char *out, size_t cap)
{
    size_t o = 0;
    for (const char *p = (in != NULL ? in : ""); *p && o + 7 < cap; p++) {
        unsigned char c = (unsigned char)*p;
        if (c == '"' || c == '\\') { out[o++] = '\\'; out[o++] = (char)c; }
        else if (c == '\n') { out[o++] = '\\'; out[o++] = 'n'; }
        else if (c == '\r') { out[o++] = '\\'; out[o++] = 'r'; }
        else if (c == '\t') { out[o++] = '\\'; out[o++] = 't'; }
        else if (c < 0x20)  { o += (size_t)snprintf(out + o, cap - o, "\\u%04x", c); }
        else out[o++] = (char)c;
    }
    out[o] = '\0';
}

static void sanitize(const char *in, char *out, size_t cap, size_t max)
{
    size_t o = 0;
    if (in == NULL) in = "";
    for (const char *p = in; *p && o + 1 < cap && o < max; p++) {
        unsigned char c = (unsigned char)*p;
        out[o++] = (c < 0x20 || c == '|') ? '_' : c;
    }
    out[o] = '\0';
}

/* ---------- 账本（同 aos-goald will_note 契约） ---------- */

static int will_note(const char *actor, const char *path, const char *value, const char *reason)
{
    int fd;
    struct sockaddr_un addr;
    struct timeval tv;
    char line[1024];
    char val[PLAN_VALUE_MAX + 1], rsn[PLAN_REASON_MAX + 1], act[PLAN_ACTOR_LEN + 1];
    char reqid[64], resp[512];
    ssize_t got = 0;
    static unsigned long seq = 0;

    if (g_core_socket[0] == '\0') return -2; /* 显式关闭 */
    if (strlen(g_core_socket) >= sizeof(addr.sun_path)) return -1;
    if (ledger_path_check(path) != 0) return -1;
    sanitize(value,  val,  sizeof(val),  PLAN_VALUE_MAX);
    sanitize(reason, rsn,  sizeof(rsn),  PLAN_REASON_MAX);
    sanitize(actor,  act,  sizeof(act),  PLAN_ACTOR_LEN);
    if (val[0] == '\0') snprintf(val,  sizeof(val),  "-");
    if (rsn[0] == '\0') snprintf(rsn,  sizeof(rsn),  "plan");
    if (act[0] == '\0') snprintf(act,  sizeof(act),  "plan");
    seq++;
    snprintf(reqid, sizeof(reqid), "plan-%ld-%lu", (long)getpid(), seq);

    fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0) return -1;
    tv.tv_sec = 2; tv.tv_usec = 0;
    setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
    setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, sizeof(tv));
    memset(&addr, 0, sizeof(addr));
    addr.sun_family = AF_UNIX;
    memcpy(addr.sun_path, g_core_socket, strlen(g_core_socket) + 1u);
    if (connect(fd, (struct sockaddr *)&addr, (socklen_t)sizeof(addr)) != 0) { close(fd); return -1; }
    snprintf(line, sizeof(line), "WillPatch\t%s\t%s\t%s\t%s\t%s\n", reqid, act, path, val, rsn);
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
    /* 仅剥掉协议行尾的单个 '\n'（含可选 '\r'）；split_pipe 仍拒任何残留的换行，
     * 保证不会把多行/注入行拼进应答。 */
    if (got > 0 && resp[got - 1] == '\n') {
        resp[--got] = '\0';
        if (got > 0 && resp[got - 1] == '\r') resp[--got] = '\0';
    }
    /* R4：严格 6 字段 Event|WillApplied|<reqid>|1|<gen>|<err=空>，并比对 reqid 回显。
     * 旧实现只查前缀与 ok 标志、丢弃 reqid、用 atoll 接受任意 generation，
     * 伪 core 可伪造「记账成功」绕过 skill-direct fail-closed 门槛。 */
    char *f[8];
    int nf = split_pipe(resp, f, 8);
    if (nf != 6 || strcmp(f[0], "Event") != 0 || strcmp(f[1], "WillApplied") != 0 ||
        strcmp(f[2], reqid) != 0 || strcmp(f[3], "1") != 0 || f[5][0] != '\0') return -1;
    long gen = 0;
    if (parse_u64_strict(f[4], &gen) != 0) return -1;
    g_generation = gen;
    return 0;
}

static int ledger_required_kind(const char *kind)
{
    return strcmp(kind, "skill-direct") == 0;
}

/* blocked 置 1 表示该 kind 无账本不得执行 */
static void ledger_note(const char *kind, const char *path, const char *value,
                        const char *reason, int *blocked)
{
    int rc = will_note("plan", path, value, reason);
    if (rc == 0) {
        printf("PLAN_WILL path=%s gen=%ld\n", path, g_generation);
        if (blocked) *blocked = 0;
    } else if (rc == -2) {
        if (ledger_required_kind(kind)) {
            fprintf(stderr, "PLAN_DENY kind=%s path=%s reason=no-ledger\n", kind, path);
            if (blocked) *blocked = 1;
        } else {
            fprintf(stderr, "PLAN_WILL_WARN path=%s core=off\n", path);
            if (blocked) *blocked = 0;
        }
    } else {
        if (ledger_required_kind(kind)) {
            fprintf(stderr, "PLAN_DENY kind=%s path=%s reason=ledger-unavailable\n", kind, path);
            if (blocked) *blocked = 1;
        } else {
            fprintf(stderr, "PLAN_WILL_WARN path=%s core=%s rc=%d\n", path, g_core_socket, rc);
            if (blocked) *blocked = 0;
        }
    }
    fflush(stdout);
    fflush(stderr);
}

/* ---------- fork/exec 外部工具 ---------- */

static int run_tool(const char *bin, const char *argline)
{
    char *argv[32];
    int argc = 0;
    char buf[PLAN_TARGET_LEN + 64];
    pid_t pid;
    int st = 0;

    if (access(bin, X_OK) != 0) {
        fprintf(stderr, "PLAN_STEP_WARN bin=%s not-executable\n", bin);
        return 127;
    }
    snprintf(buf, sizeof(buf), "%s", argline);
    argv[argc++] = (char *)bin;
    for (char *p = strtok(buf, " "); p != NULL && argc < 31; p = strtok(NULL, " "))
        argv[argc++] = p;
    argv[argc] = NULL;

    pid = fork();
    if (pid < 0) return -1;
    if (pid == 0) {
        int devnull = open("/dev/null", O_WRONLY);
        if (devnull >= 0) dup2(devnull, STDOUT_FILENO);
        execv(bin, argv);
        _exit(127);
    }
    if (waitpid(pid, &st, 0) < 0) return -1;
    if (WIFEXITED(st)) return WEXITSTATUS(st);
    return -1;
}

/* R1 加固（定义在 cmd_new 前，step_exec_once 需要前向声明） */
static const char *target_danger_key(const char *target);
static int target_check_rc(const char *kind, const char *target, char *bad, size_t cap);

/* ---------- 状态目录 ---------- */

static void plan_file(char *out, size_t cap, const char *id)
{
    snprintf(out, cap, "%s/plan/%s.plan", g_state_dir, id);
}

static void goal_dir(char *out, size_t cap)
{
    snprintf(out, cap, "%s/goal", g_state_dir);
}

/* ---------- R5：plan 运行锁（fcntl 记录锁，独立 inode） ---------- */

static void plan_unlock(void)
{
    /* 进程即将退出，先摘目录项再释放锁；此窗口内主流程已无写操作。
     * 保持 .lock 文件不残留，避免污染 plan 目录与清单口径。 */
    if (g_lock_path[0] != '\0') { unlink(g_lock_path); g_lock_path[0] = '\0'; }
    if (g_lock_fd >= 0) { close(g_lock_fd); g_lock_fd = -1; }
}

static int plan_lock(const char *id)
{
    char path[512];
    struct flock fl;

    if (plan_id_check(id) != 0) die("bad plan id");
    plan_file(path, sizeof(path), id);
    snprintf(g_lock_path, sizeof(g_lock_path), "%s.lock", path);
    g_lock_fd = open(g_lock_path, O_CREAT | O_RDWR, 0600);
    if (g_lock_fd < 0) die("lock %s: %s", g_lock_path, strerror(errno));
    memset(&fl, 0, sizeof(fl));
    fl.l_type = F_WRLCK;
    fl.l_whence = SEEK_SET;
    fl.l_start = 0;
    fl.l_len = 0;
    if (fcntl(g_lock_fd, F_SETLK, &fl) != 0) die("plan %s: locked", id);
    atexit(plan_unlock);
    return g_lock_fd;
}

/* ---------- plan 文件读写（严格 tab 格式） ---------- */

static void plan_write(const struct plan *pl)
{
    char path[512], tmp[560];
    FILE *f;
    plan_file(path, sizeof(path), pl->id);
    snprintf(tmp, sizeof(tmp), "%s.tmp", path);
    f = fopen(tmp, "w");
    if (f == NULL) die("write %s: %s", tmp, strerror(errno));
    fprintf(f, "plan\t%s\ttitle=%s\tcreated=%ld\tstatus=%s\n",
            pl->id, pl->title, pl->created, pl->status);
    for (int i = 0; i < pl->nsteps; i++) {
        const struct step *s = &pl->steps[i];
        fprintf(f, "step\t%d\tkind=%s\ttarget=%s\tverify=%s\tretry=%d\tonfail=%s\tstate=%s\tts=%ld\n",
                s->n, s->kind, s->target, s->verify, s->retry, s->onfail, s->state, s->ts);
    }
    if (fclose(f) != 0) die("write %s: %s", tmp, strerror(errno));
    if (rename(tmp, path) != 0) die("rename %s: %s", tmp, strerror(errno));
}

static int parse_kv(const char *tok, const char *key, char *out, size_t cap)
{
    size_t klen = strlen(key);
    if (strncmp(tok, key, klen) != 0 || tok[klen] != '=') return 0;
    snprintf(out, cap, "%s", tok + klen + 1);
    return 1;
}

static const char *STEP_KEYS[7] = {
    "kind", "target", "verify", "retry", "onfail", "state", "ts"
};

static const char *kv_value(const char *tok)
{
    const char *eq = strchr(tok, '=');
    return eq != NULL ? eq + 1 : NULL;
}

static int digits_only(const char *s)
{
    if (s == NULL || s[0] == '\0') return -1;
    for (const unsigned char *p = (const unsigned char *)s; *p; p++)
        if (*p < '0' || *p > '9') return -1;
    return 0;
}

/* R9a：读侧严格复核。严格 TAB 分词 + 已知键集合 + 未知/重复键拒 + 长行拒 +
 * 序号校验 + 每值 field_check_rc + 文件内 id 与请求 id 一致性（防路径穿越）。
 * 保持与 plan_write 产物及历史 .plan 格式兼容；不做 target 键白名单（那是 R1 执行前复查）。 */
static void plan_read(const char *id, struct plan *pl)
{
    char path[512], line[PLAN_LINE_LEN + 1];
    char *f[16];
    FILE *fp;
    int nsteps = 0;

    memset(pl, 0, sizeof(*pl));
    if (plan_id_check(id) != 0) die("bad plan id");
    plan_file(path, sizeof(path), id);
    fp = fopen(path, "r");
    if (fp == NULL) die("plan %s not found", id);
    while (fgets(line, sizeof(line), fp) != NULL) {
        if (strchr(line, '\n') == NULL && !feof(fp)) die("plan %s: overlong line", id);
        char *nl = strpbrk(line, "\r\n");
        if (nl) *nl = '\0';
        int nf = split_tabs(line, f, 16);
        if (nf < 0) die("plan %s: bad tab fields", id);
        if (strcmp(f[0], "plan") == 0) {
            char tmp[PLAN_TARGET_LEN + 1];
            if (nf != 5) die("bad plan header");
            if (plan_id_check(f[1]) != 0 || strcmp(f[1], id) != 0) die("plan id mismatch");
            snprintf(pl->id, sizeof(pl->id), "%s", f[1]);
            if (!parse_kv(f[2], "title", pl->title, sizeof(pl->title))) die("bad title");
            if (field_check_rc(kv_value(f[2])) != 0) die("bad title field");
            if (!parse_kv(f[3], "created", tmp, sizeof(tmp))) die("bad created");
            if (digits_only(kv_value(f[3])) != 0 || field_check_rc(kv_value(f[3])) != 0)
                die("bad created field");
            pl->created = atol(tmp);
            if (!parse_kv(f[4], "status", pl->status, sizeof(pl->status))) die("bad status");
            if (field_check_rc(kv_value(f[4])) != 0) die("bad status field");
        } else if (strcmp(f[0], "step") == 0) {
            if (nf < 3) die("bad step line");
            if (nsteps >= PLAN_MAX_STEPS) die("too many steps");
            struct step *s = &pl->steps[nsteps];
            char tmp[PLAN_TARGET_LEN + 1];
            memset(s, 0, sizeof(*s));
            snprintf(s->verify, sizeof(s->verify), "none");
            snprintf(s->onfail, sizeof(s->onfail), "abort");
            snprintf(s->state, sizeof(s->state), "pending");
            if (digits_only(f[1]) != 0) die("bad step number");
            s->n = atoi(f[1]);
            if (s->n != nsteps + 1 || s->n > PLAN_MAX_STEPS) die("bad step number");
            int seen = 0;
            for (int i = 2; i < nf; i++) {
                int key = -1;
                for (int k = 0; k < 7; k++) {
                    size_t kl = strlen(STEP_KEYS[k]);
                    if (strncmp(f[i], STEP_KEYS[k], kl) == 0 && f[i][kl] == '=') { key = k; break; }
                }
                if (key < 0) die("plan %s: unknown key", id);
                if (seen & (1 << key)) die("plan %s: duplicate key", id);
                seen |= 1 << key;
                if (field_check_rc(kv_value(f[i])) != 0) die("bad step field");
                if (!parse_kv(f[i], STEP_KEYS[key], tmp, sizeof(tmp))) die("bad kv");
                switch (key) {
                case 0: snprintf(s->kind,   sizeof(s->kind),   "%s", tmp); break;
                case 1: snprintf(s->target, sizeof(s->target), "%s", tmp); break;
                case 2: snprintf(s->verify, sizeof(s->verify), "%s", tmp); break;
                case 3: if (digits_only(tmp) == 0) s->retry = atoi(tmp); break;
                case 4: snprintf(s->onfail, sizeof(s->onfail), "%s", tmp); break;
                case 5: snprintf(s->state,  sizeof(s->state),  "%s", tmp); break;
                case 6: if (digits_only(tmp) == 0) s->ts = atol(tmp); break;
                }
            }
            if (!(seen & 0x2) || field_check_rc(s->target) != 0) die("bad step target");
            nsteps++;
        }
    }
    fclose(fp);
    pl->nsteps = nsteps;
    if (pl->id[0] == '\0' || nsteps == 0) die("plan %s: empty or header missing", id);
}

/* ---------- verify 谓词 ---------- */

static int goal_rule_present(const char *needle)
{
    char dir[384], path[512], line[PLAN_LINE_LEN + 1];
    FILE *f;
    int found = 0;
    goal_dir(dir, sizeof(dir));
    snprintf(path, sizeof(path), "%s/rules.jsonl", dir);
    f = fopen(path, "r");
    if (f == NULL) return 0;
    while (fgets(line, sizeof(line), f) != NULL) {
        if (strstr(line, needle) != NULL) { found = 1; break; }
    }
    fclose(f);
    return found;
}

/* R3 加固：真租约表是 aos-caps 的 <goal>/caps/leases.jsonl，不是 <goal>/leases.jsonl。
 * 格式（aos-caps.c:1031）：cap\t<name>\trule\t<id>\tactor\t<actor>\tgranted\t<ts>
 * 必须按 tab 精确匹配 cap 字段；旧 strstr(line,cap) 弱匹配会被任意行误授权。 */
static int lease_present(const char *cap)
{
    char dir[384], path[512], line[PLAN_LINE_LEN + 1];
    char *fields[8];
    FILE *f;
    int found = 0;
    goal_dir(dir, sizeof(dir));
    snprintf(path, sizeof(path), "%s/caps/leases.jsonl", dir);
    f = fopen(path, "r");
    if (f == NULL) return 0;
    while (fgets(line, sizeof(line), f) != NULL) {
        int n = 0;
        for (char *p = strtok(line, "\t\r\n"); p != NULL && n < 8; p = strtok(NULL, "\t\r\n"))
            fields[n++] = p;
        if (n == 8 && strcmp(fields[0], "cap") == 0 && strcmp(fields[1], cap) == 0 &&
            strcmp(fields[2], "rule") == 0 && strcmp(fields[4], "actor") == 0 &&
            strcmp(fields[6], "granted") == 0) {
            found = 1;
            break;
        }
    }
    fclose(f);
    return found;
}

/* 返回 1=过 0=不过；格式坏/未知谓词=不过（fail-closed） */
static int verify_run(const char *verify)
{
    char buf[PLAN_VERIFY_LEN + 1];
    char *colon;
    const char *pred, *arg;

    if (verify == NULL || verify[0] == '\0' || strcmp(verify, "none") == 0) return 1;
    snprintf(buf, sizeof(buf), "%s", verify);
    colon = strchr(buf, ':');
    if (colon == NULL) return 0;
    *colon = '\0';
    pred = buf;
    arg = colon + 1;
    if (arg[0] == '\0') return 0;
    if (strcmp(pred, "file-exists") == 0) {
        struct stat st;
        return stat(arg, &st) == 0;
    }
    if (strcmp(pred, "goal-present") == 0) return goal_rule_present(arg);
    if (strcmp(pred, "recipe-get") == 0) {
        /* R9b：旧实现 snprintf("%s get 2>/dev/null", g_recipe_bin) + popen()
         * 把 env 值送进 /bin/sh -c。改为与 run_tool 同构的 access + pipe +
         * fork + dup2 + execv，全程不经 shell（字符集校验是另一层）。 */
        char out[1024];
        int fds[2], st = 0, found = 0;
        FILE *fp;
        pid_t pid;
        if (access(g_recipe_bin, X_OK) != 0) return 0;
        if (pipe(fds) != 0) return 0;
        pid = fork();
        if (pid < 0) { close(fds[0]); close(fds[1]); return 0; }
        if (pid == 0) {
            char *av[3];
            int devnull = open("/dev/null", O_WRONLY);
            close(fds[0]);
            dup2(fds[1], STDOUT_FILENO);
            if (devnull >= 0) dup2(devnull, STDERR_FILENO);
            close(fds[1]);
            if (devnull >= 0) close(devnull);
            av[0] = (char *)g_recipe_bin;
            av[1] = (char *)"get";
            av[2] = NULL;
            execv(g_recipe_bin, av);
            _exit(127);
        }
        close(fds[1]);
        fp = fdopen(fds[0], "r");
        if (fp == NULL) { close(fds[0]); waitpid(pid, &st, 0); return 0; }
        while (fgets(out, sizeof(out), fp) != NULL) {
            if (strstr(out, arg) != NULL) { found = 1; break; }
        }
        fclose(fp);
        waitpid(pid, &st, 0);
        return found;
    }
    return 0;
}

/* ---------- skill-direct：frontmatter 解析 + 租约核对 ---------- */

static int skill_frontmatter(const char *name, char *status, size_t scap,
                             char *will_path, size_t wcap)
{
    char path[512], line[512];
    FILE *f;
    int have_status = 0, have_path = 0, fm_closed = 0;
    snprintf(path, sizeof(path), "%s/skills-drafts/%s/SKILL.md", g_state_dir, name);
    f = fopen(path, "r");
    if (f == NULL) return 0;
    while (fgets(line, sizeof(line), f) != NULL) {
        char *nl = strpbrk(line, "\r\n");
        if (nl) *nl = '\0';
        if (strncmp(line, "---", 3) == 0) {
            if (have_status && have_path) break;
            continue;
        }
        if (strncmp(line, "status:", 7) == 0) {
            const char *v = line + 7;
            while (*v == ' ' || *v == '\t') v++;
            snprintf(status, scap, "%s", v);
            have_status = 1;
        } else if (strncmp(line, "will_path:", 10) == 0) {
            const char *v = line + 10;
            while (*v == ' ' || *v == '\t') v++;
            snprintf(will_path, wcap, "%s", v);
            have_path = 1;
        }
        (void)fm_closed;
    }
    fclose(f);
    return have_status && have_path && status[0] != '\0' && will_path[0] != '\0';
}

/* 返回 0=可执行；-1=拒绝（deny 填原因） */
static int skill_direct_preflight(const char *name, char *will_path, size_t wcap, char *deny, size_t dcap)
{
    char status[64] = "";

    if (skill_frontmatter(name, status, sizeof(status), will_path, wcap) == 0) {
        snprintf(deny, dcap, "skill-missing-or-no-frontmatter");
        return -1;
    }
    if (strcmp(status, "active") != 0) {
        snprintf(deny, dcap, "skill-not-active status=%s", status);
        return -1;
    }
    /* will_path 是账本命名空间路径（同 DirectSkill 契约）：无 '/'、字符集 [A-Za-z0-9._-] */
    if (will_path[0] == '/' || strchr(will_path, '/') != NULL) {
        snprintf(deny, dcap, "bad-will-path slash");
        return -1;
    }
    for (const char *q = will_path; *q; q++) {
        if (!(((*q >= 'a' && *q <= 'z') || (*q >= 'A' && *q <= 'Z') ||
               (*q >= '0' && *q <= '9') || *q == '-' || *q == '_' || *q == '.') && q - will_path < 48)) {
            snprintf(deny, dcap, "bad-will-path charset");
            return -1;
        }
    }
    /* R2 加固：账本保留命名空间不得由技能直达改写。
     * theme.package 会被 aos_core.c:652 单独放行并写 state.toml；
     * cap./goal./plan./notify./recipe. 等可伪造能力授予、规则、网络结果、计划终态，
     * 且 reason 仍是 skill:<name>，会污染 G4 服役归因与回滚归因窗口。 */
    static const char *reserved[] = {
        "theme.", "cap.", "goal.", "plan.", "notify.", "recipe.", "state.", "will.", "mind."
    };
    for (size_t j = 0; j < sizeof(reserved) / sizeof(reserved[0]); j++) {
        if (strncmp(will_path, reserved[j], strlen(reserved[j])) == 0) {
            snprintf(deny, dcap, "bad-will-path reserved-prefix %s", reserved[j]);
            return -1;
        }
    }
    /* R2 收敛：R2 保留前缀 ∩ core 九种 path 白名单 ⇒ 合法 skill-direct will_path
     * 恰为 net.fetch.* / web.read.*。用显式 allowlist 收口（不把 net./web. 加进 reserved，
     * 否则合法集合变空、打断真机 net.fetch.rmhskill 与 QEMU net.fetch.g5svc）。
     * reserved 循环保留在前，仅用于维持 bad-will-path reserved-prefix <prefix> 既有文案。 */
    const char *cap = NULL;
    if (strncmp(will_path, "net.fetch.", 10u) == 0 && strlen(will_path) > 10u)
        cap = "net.fetch";
    else if (strncmp(will_path, "web.read.", 9u) == 0 && strlen(will_path) > 9u)
        cap = "web.read";
    if (cap == NULL) {
        const char *dot = strchr(will_path, '.');
        int seglen = dot != NULL ? (int)(dot - will_path + 1) : (int)strlen(will_path);
        snprintf(deny, dcap, "bad-will-path reserved-prefix %.*s", seglen, will_path);
        return -1;
    }
    /* R3：合法集合内无条件按精确前缀映射查真租约（不再用 strstr 子串匹配） */
    if (!lease_present(cap)) { snprintf(deny, dcap, "no-lease cap=%s", cap); return -1; }
    return 0;
}

/* ---------- 执行一步 ---------- */

static void step_set_state(struct plan *pl, int idx, const char *state)
{
    pl->steps[idx].ts = now_s();
    snprintf(pl->steps[idx].state, sizeof(pl->steps[idx].state), "%s", state);
    plan_write(pl);
}

static int step_exec_once(const struct plan *pl, const struct step *s, char *detail, size_t dcap)
{
    char will_path[PLAN_TARGET_LEN] = "";
    char deny[160];
    char bad[PLAN_TARGET_LEN];
    int blocked = 0;

    (void)pl;
    if (strcmp(s->kind, "goal-rule") == 0) {
        char argline[PLAN_TARGET_LEN + 16];
        /* R1 defense-in-depth：plan 文件可被本地改写，执行前用与 cmd_new 同一白名单复查；
         * 走 step fail 而非 die，保住 onfail/PLAN_RUN 状态机与 S1b 文案。 */
        if (target_check_rc(s->kind, s->target, bad, sizeof(bad)) != 0) {
            snprintf(detail, dcap, "forbidden-key %s", bad);
            return -1;
        }
        if (strstr(s->target, "--id") == NULL) {
            snprintf(detail, dcap, "goal-rule target missing --id");
            return -1;
        }
        snprintf(argline, sizeof(argline), "add %s", s->target);
        int rc = run_tool(g_goald_bin, argline);
        if (rc != 0) { snprintf(detail, dcap, "goald rc=%d", rc); return -1; }
        return 0;
    }
    if (strcmp(s->kind, "skill-direct") == 0) {
        if (skill_direct_preflight(s->target, will_path, sizeof(will_path), deny, sizeof(deny)) != 0) {
            snprintf(detail, dcap, "%s", deny);
            return -1;
        }
        /* G4 服役归因零改动复用：reason 必须是 "skill:<真实技能名>"，
         * distill 才会归因到 skillsvc.<name> 并计入服役/泛化，而非假的 <plan-exec> */
        char reason[PLAN_TARGET_LEN + 16];
        snprintf(reason, sizeof(reason), "skill:%s", s->target);
        blocked = 0;
        ledger_note(s->kind, will_path, "run", reason, &blocked);
        if (blocked) { snprintf(detail, dcap, "ledger-unavailable"); return -1; }
        return 0;
    }
    if (strcmp(s->kind, "recipe-apply") == 0) {
        char argline[PLAN_TARGET_LEN + 16];
        /* R1 defense-in-depth：--apply-cmd 会被 aos-recipe 送 /bin/sh -c，plan 文件直改同样要拦 */
        if (target_check_rc(s->kind, s->target, bad, sizeof(bad)) != 0) {
            snprintf(detail, dcap, "forbidden-key %s", bad);
            return -1;
        }
        snprintf(argline, sizeof(argline), "apply %s", s->target);
        int rc = run_tool(g_recipe_bin, argline);
        if (rc != 0) { snprintf(detail, dcap, "recipe rc=%d", rc); return -1; }
        return 0;
    }
    if (strcmp(s->kind, "notify") == 0) {
        char dir[384], pathn[512], line[PLAN_LINE_LEN + 1], dlv[96];
        FILE *f;
        char emsg[PLAN_TARGET_LEN * 2 + 8];
        /* R6：delivery_id 由 <plan-id>/<step-n>/<created> 派生（确定性），
         * 与 aos-goald/aos-notify-d 的 delivery_id 去重语义对齐；
         * 旧实现用 pid+nseq，每次 retry/重跑都产生新 id → 重复通知。 */
        snprintf(dlv, sizeof(dlv), "dlv-plan-%s-%d-%ld", pl->id, s->n, pl->created);
        goal_dir(dir, sizeof(dir));
        snprintf(pathn, sizeof(pathn), "%s/notify.jsonl", dir);
        f = fopen(pathn, "r");
        if (f != NULL) {
            int seen = 0;
            while (fgets(line, sizeof(line), f) != NULL)
                if (strstr(line, dlv) != NULL) { seen = 1; break; }
            fclose(f);
            if (seen) return 0;             /* 幂等：已投递过，不重复追加 */
        }
        /* 与 aos-goald notify.jsonl JSONL 格式对齐（TUI/桌面同消费者） */
        json_escape(s->target, emsg, sizeof(emsg));
        f = fopen(pathn, "a");
        if (f == NULL) { snprintf(detail, dcap, "notify append: %s", strerror(errno)); return -1; }
        fprintf(f, "{\"ts\":%ld,\"id\":\"plan-%s-%d\",\"message\":\"%s\",\"sensor\":\"plan\","
                   "\"op\":\"=\",\"threshold\":0,\"action\":\"notify\",\"value\":0,"
                   "\"channel\":\"local\",\"delivery_id\":\"%s\"}\n",
                now_s(), pl->id, s->n, emsg, dlv);
        fclose(f);
        return 0;
    }
    snprintf(detail, dcap, "unknown-kind");
    return -1;
}

static int step_run(struct plan *pl, int idx)
{
    struct step *s = &pl->steps[idx];
    char detail[160] = "";
    char spath[PLAN_ID_LEN + 96];
    int attempts = (s->retry > 0 && s->retry <= 5) ? s->retry + 1 : 1;

    snprintf(spath, sizeof(spath), "plan.%s.step%d", pl->id, s->n);

    /* R6：拆「执行阶段」与「验证阶段」。
     * 旧实现每轮都先 step_exec_once 再 verify_run ⇒ verify 失败也重复
     * notify 追加 / goald add / recipe apply / skill-direct WillPatch，
     * 后者会放大 G4 服役归因（每行 reason=skill:<name> 都进 will 账本）。
     * 现：仅执行失败才重试执行；执行成功但 verify 不过只轮询 verify（上限 retry<=5 次）。 */
    int exec_rc = -1;
    for (int a = 0; a < attempts; a++) {
        if (exec_rc != 0) {
            detail[0] = '\0';
            exec_rc = step_exec_once(pl, s, detail, sizeof(detail));
            if (exec_rc != 0) continue;      /* 执行失败：下一轮再试执行 */
        }
        if (verify_run(s->verify)) {
            int blocked = 0;
            step_set_state(pl, idx, "ok");
            ledger_note(s->kind, spath, "ok", "plan-step", &blocked);
            printf("PLAN_STEP n=%d state=ok attempts=%d\n", s->n, a + 1);
            fflush(stdout);
            return 0;
        }
        snprintf(detail, sizeof(detail), "verify-failed verify=%s", s->verify);
        if (a + 1 < attempts) sleep(1);    /* 只轮询验证，不再产生副作用 */
    }

    step_set_state(pl, idx, "fail");
    {
        int blocked = 0;
        ledger_note(s->kind, spath, "fail", "plan-step", &blocked);
    }
    printf("PLAN_STEP n=%d state=fail detail=%s\n", s->n, detail);
    fflush(stdout);
    return -1;
}

/* ---------- 子命令 ---------- */

/* ---------- R1 加固：step target 参数键白名单 ---------- */

/* 下游 aos-recipe.c:295 把 --apply-cmd 送 execl("/bin/sh","sh","-c",cmd)，
 * --candidate 可指向任意文件（/dev/null 空文本即可过 recipe_parse_text）。
 * 这些键绝不允许从 --step-target 透传；${IFS} 等绕空格分词的手法由键名本身拦住。 */
static const char *target_danger_key(const char *target)
{
    static const char *danger[] = {
        "--apply-cmd", "--verify-cmd", "--rollback-cmd", "--candidate",
        "--cmd", "--exec", "--shell", "--state-dir"
    };
    for (size_t j = 0; j < sizeof(danger) / sizeof(danger[0]); j++)
        if (strstr(target, danger[j]) != NULL) return danger[j];
    return NULL;
}

/* cmd_new 参数键白名单：凡以 -- 开头的 token 必须在允许集合内。
 * 无副作用的返回码版供 step_exec_once 执行前复查复用（不 die，走 step fail 路径）。 */
static int target_check_rc(const char *kind, const char *target, char *bad, size_t cap)
{
    static const char *allowed[] = {
        "--sensor", "--op", "--threshold", "--action", "--id", "--for", "--cooldown",
        "--priority", "--arg", "--recipe", "--value", "--message"
    };
    char buf[PLAN_TARGET_LEN];
    (void)kind;
    const char *d = target_danger_key(target);
    if (d != NULL) { snprintf(bad, cap, "%s", d); return -1; }
    snprintf(buf, sizeof(buf), "%s", target);
    for (char *p = strtok(buf, " \t"); p != NULL; p = strtok(NULL, " \t")) {
        if (strncmp(p, "--", 2) != 0) continue;
        int ok = 0;
        for (size_t j = 0; j < sizeof(allowed) / sizeof(allowed[0]); j++)
            if (strcmp(p, allowed[j]) == 0) ok = 1;
        if (!ok) { snprintf(bad, cap, "%s", p); return -1; }
    }
    return 0;
}

static void step_target_check(const char *kind, const char *target)
{
    char bad[PLAN_TARGET_LEN];
    if (target_check_rc(kind, target, bad, sizeof(bad)) != 0)
        die("step target: forbidden key %s (kind=%s)", bad, kind);
}

static int cmd_new(int argc, char **argv)
{
    struct plan pl;
    struct step *s = NULL;
    const char *id = optval_req(argc, argv, "--id");
    const char *title = optval_req(argc, argv, "--title");
    char path[512];
    struct stat st;

    memset(&pl, 0, sizeof(pl));
    if (strlen(id) >= 24 || strchr(id, '/') || id[0] == '\0') die("--id: bad (1..23 chars, no '/')");
    snprintf(pl.id, sizeof(pl.id), "%s", id);
    field_check("title", title);
    snprintf(pl.title, sizeof(pl.title), "%.*s", PLAN_TITLE_LEN - 1, title);
    pl.created = now_s();
    snprintf(pl.status, sizeof(pl.status), "armed");
    pl.nsteps = 0;

    plan_file(path, sizeof(path), pl.id);
    if (stat(path, &st) == 0) die("plan %s already exists", pl.id);

    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "--step-kind") == 0 && i + 1 < argc) {
            const char *k = argv[++i];
            int ok = 0;
            for (int j = 0; j < 4; j++) if (strcmp(k, KINDS[j]) == 0) ok = 1;
            if (!ok) die("--step-kind: unknown kind %s", k);
            if (pl.nsteps >= PLAN_MAX_STEPS) die("too many steps (max %d)", PLAN_MAX_STEPS);
            s = &pl.steps[pl.nsteps++];
            memset(s, 0, sizeof(*s));
            s->n = pl.nsteps;
            snprintf(s->kind, sizeof(s->kind), "%s", k);
            snprintf(s->verify, sizeof(s->verify), "none");
            snprintf(s->onfail, sizeof(s->onfail), "abort");
            snprintf(s->state, sizeof(s->state), "pending");
        } else if (strcmp(argv[i], "--step-target") == 0 && i + 1 < argc && s != NULL) {
            field_check("target", argv[i + 1]);
            snprintf(s->target, sizeof(s->target), "%.*s", PLAN_TARGET_LEN - 1, argv[i + 1]);
            i++;
        } else if (strcmp(argv[i], "--step-verify") == 0 && i + 1 < argc && s != NULL) {
            field_check("verify", argv[i + 1]);
            snprintf(s->verify, sizeof(s->verify), "%.*s", PLAN_VERIFY_LEN - 1, argv[i + 1]);
            i++;
        } else if (strcmp(argv[i], "--step-retry") == 0 && i + 1 < argc && s != NULL) {
            s->retry = atoi(argv[i + 1]);
            if (s->retry < 0 || s->retry > 5) die("--step-retry: 0..5");
            i++;
        } else if (strcmp(argv[i], "--step-onfail") == 0 && i + 1 < argc && s != NULL) {
            if (strcmp(argv[i + 1], "abort") != 0 && strcmp(argv[i + 1], "continue") != 0)
                die("--step-onfail: abort|continue only");
            snprintf(s->onfail, sizeof(s->onfail), "%s", argv[i + 1]);
            i++;
        }
    }
    for (int i = 0; i < pl.nsteps; i++) {
        if (pl.steps[i].target[0] == '\0') die("step %d: missing --step-target", pl.steps[i].n);
        step_target_check(pl.steps[i].kind, pl.steps[i].target);
        if (strcmp(pl.steps[i].kind, "goal-rule") == 0 && strstr(pl.steps[i].target, "--id") == NULL)
            die("step %d: goal-rule target must contain --id (rollback needs it)", pl.steps[i].n);
    }
    if (pl.nsteps < 2) die("plan needs >= 2 steps (single-step goes through direct/rule paths)");

    plan_write(&pl);
    {
        int blocked = 0;
        char ppath[PLAN_ID_LEN + 16];
        snprintf(ppath, sizeof(ppath), "plan.%s.create", pl.id);
        ledger_note("plan", ppath, "create", "plan-create", &blocked);
    }
    printf("PLAN_NEW id=%s steps=%d\n", pl.id, pl.nsteps);
    return 0;
}

static int cmd_run(int argc, char **argv)
{
    struct plan pl;
    char ppath[PLAN_ID_LEN + 16];
    int failed_any = 0, aborted = 0;

    if (argc < 1) die("run: missing plan id");
    plan_lock(argv[0]);
    plan_read(argv[0], &pl);
    /* armed 首跑；running 断点续跑；failed 修复后可重跑（已 ok 步自动跳过）。
       done/cancelled/rolled-back 终态不可重跑。 */
    if (strcmp(pl.status, "armed") != 0 && strcmp(pl.status, "running") != 0 &&
        strcmp(pl.status, "failed") != 0)
        die("plan %s status=%s not runnable (armed/running/failed only)", pl.id, pl.status);
    snprintf(pl.status, sizeof(pl.status), "running");
    plan_write(&pl);

    for (int i = 0; i < pl.nsteps; i++) {
        struct step *s = &pl.steps[i];
        if (strcmp(s->state, "ok") == 0) {   /* 断点续跑 */
            printf("PLAN_STEP n=%d state=ok (skip, already done)\n", s->n);
            continue;
        }
        if (aborted) {                        /* abort 后剩余 pending 步 */
            if (strcmp(s->state, "pending") == 0) step_set_state(&pl, i, "skipped");
            continue;
        }
        if (step_run(&pl, i) != 0) {
            failed_any = 1;
            if (strcmp(s->onfail, "abort") == 0) aborted = 1;
        }
    }

    snprintf(pl.status, sizeof(pl.status), failed_any ? "failed" : "done");
    plan_write(&pl);
    snprintf(ppath, sizeof(ppath), "plan.%s.done", pl.id);
    {
        int blocked = 0;
        ledger_note("plan", ppath, failed_any ? "failed" : "done", "plan-done", &blocked);
    }
    printf("PLAN_RUN id=%s status=%s\n", pl.id, pl.status);
    return failed_any ? 1 : 0;
}

static int cmd_status(int argc, char **argv)
{
    struct plan pl;
    if (argc < 1) die("status: missing plan id");
    plan_read(argv[0], &pl);
    printf("PLAN_STATUS id=%s title=%s status=%s steps=%d\n",
           pl.id, pl.title, pl.status, pl.nsteps);
    for (int i = 0; i < pl.nsteps; i++) {
        struct step *s = &pl.steps[i];
        printf("PLAN_STEP n=%d kind=%s state=%s ts=%ld verify=%s onfail=%s\n",
               s->n, s->kind, s->state, s->ts, s->verify, s->onfail);
    }
    return 0;
}

static int cmd_list(int argc, char **argv)
{
    char dir[384];
    DIR *d;
    struct dirent *e;
    int count = 0;
    (void)argc; (void)argv;
    snprintf(dir, sizeof(dir), "%s/plan", g_state_dir);
    d = opendir(dir);
    if (d == NULL) { printf("PLAN_LIST count=0\n"); return 0; }
    while ((e = readdir(d)) != NULL) {
        size_t l = strlen(e->d_name);
        if (l < 6 || strcmp(e->d_name + l - 5, ".plan") != 0) continue;
        e->d_name[l - 5] = '\0';
        struct plan pl;
        if (fopen_guard_plan(e->d_name, &pl) == 0) {
            printf("PLAN_ITEM id=%s status=%s steps=%d title=%s\n",
                   pl.id, pl.status, pl.nsteps, pl.title);
            count++;
        }
    }
    closedir(d);
    printf("PLAN_LIST count=%d\n", count);
    return 0;
}

/* 读单个 plan 容错版（坏文件跳过，不 die） */
static int fopen_guard_plan(const char *id, struct plan *pl)
{
    char path[512];
    FILE *f;
    char line[PLAN_LINE_LEN + 1];
    int nsteps = 0;

    memset(pl, 0, sizeof(*pl));
    plan_file(path, sizeof(path), id);
    f = fopen(path, "r");
    if (f == NULL) return -1;
    while (fgets(line, sizeof(line), f) != NULL) {
        char *nl = strpbrk(line, "\r\n");
        if (nl) *nl = '\0';
        char *save = NULL;
        char *t0 = strtok_r(line, "\t", &save);
        if (t0 == NULL) continue;
        if (strcmp(t0, "plan") == 0) {
            char *t1 = strtok_r(NULL, "\t", &save);
            char *t2 = strtok_r(NULL, "\t", &save);
            char *t3 = strtok_r(NULL, "\t", &save); /* created=<ts> */
            char *t4 = strtok_r(NULL, "\t", &save);
            if (t1 == NULL) break;
            snprintf(pl->id, sizeof(pl->id), "%s", t1);
            if (t2 != NULL) parse_kv(t2, "title", pl->title, sizeof(pl->title));
            if (t3 != NULL && strchr(t3, '=') != NULL) pl->created = atol(strchr(t3, '=') + 1);
            if (t4 != NULL) parse_kv(t4, "status", pl->status, sizeof(pl->status));
        } else if (strcmp(t0, "step") == 0) {
            nsteps++;
        }
    }
    fclose(f);
    pl->nsteps = nsteps;
    return (pl->id[0] != '\0' && nsteps > 0) ? 0 : -1;
}

static int cmd_cancel(int argc, char **argv)
{
    struct plan pl;
    char ppath[PLAN_ID_LEN + 16];
    if (argc < 1) die("cancel: missing plan id");
    plan_lock(argv[0]);
    plan_read(argv[0], &pl);
    if (strcmp(pl.status, "armed") != 0 && strcmp(pl.status, "failed") != 0)
        die("plan %s status=%s not cancellable (armed/failed only)", pl.id, pl.status);
    snprintf(pl.status, sizeof(pl.status), "cancelled");
    plan_write(&pl);
    snprintf(ppath, sizeof(ppath), "plan.%s.cancel", pl.id);
    {
        int blocked = 0;
        ledger_note("plan", ppath, "cancelled", "plan-cancel", &blocked);
    }
    printf("PLAN_CANCEL id=%s status=cancelled\n", pl.id);
    return 0;
}

static int cmd_rollback(int argc, char **argv)
{
    struct plan pl;
    char ppath[PLAN_ID_LEN + 16];
    int rolled = 0, skipped = 0;

    if (argc < 1) die("rollback: missing plan id");
    plan_lock(argv[0]);
    plan_read(argv[0], &pl);
    if (strcmp(pl.status, "failed") != 0 && strcmp(pl.status, "done") != 0)
        die("plan %s status=%s not rollback-able (failed/done only)", pl.id, pl.status);

    for (int i = pl.nsteps - 1; i >= 0; i--) {
        struct step *s = &pl.steps[i];
        if (strcmp(s->state, "ok") != 0) continue;
        if (strcmp(s->kind, "goal-rule") == 0) {
            const char *p = strstr(s->target, "--id");
            if (p != NULL) {
                char rule_id[PLAN_ID_LEN] = "";
                p += 4;
                while (*p == ' ') p++;
                if (sscanf(p, "%47s", rule_id) == 1 && rule_id[0] != '\0') {
                    char argline[PLAN_TARGET_LEN + 32];
                    snprintf(argline, sizeof(argline), "remove %s", rule_id);
                    int rc = run_tool(g_goald_bin, argline);
                    if (rc == 0) { rolled++; printf("PLAN_ROLLBACK_STEP n=%d action=goald-remove id=%s\n", s->n, rule_id); }
                    else { skipped++; printf("PLAN_ROLLBACK_STEP n=%d action=goald-remove rc=%d (skipped)\n", s->n, rc); }
                } else { skipped++; printf("PLAN_ROLLBACK_STEP n=%d action=none (no --id)\n", s->n); }
            } else { skipped++; printf("PLAN_ROLLBACK_STEP n=%d action=none (no --id)\n", s->n); }
        } else if (strcmp(s->kind, "recipe-apply") == 0) {
            int rc = run_tool(g_recipe_bin, "rollback");
            if (rc == 0) { rolled++; printf("PLAN_ROLLBACK_STEP n=%d action=recipe-rollback\n", s->n); }
            else { skipped++; printf("PLAN_ROLLBACK_STEP n=%d action=recipe-rollback rc=%d (skipped)\n", s->n, rc); }
        } else if (strcmp(s->kind, "skill-direct") == 0) {
            skipped++;
            printf("PLAN_ROLLBACK_STEP n=%d action=manual-willrollback (skill-direct)\n", s->n);
        } else {
            skipped++;
            printf("PLAN_ROLLBACK_STEP n=%d action=none (notify not reversible)\n", s->n);
        }
    }
    snprintf(pl.status, sizeof(pl.status), "rolled-back");
    plan_write(&pl);
    snprintf(ppath, sizeof(ppath), "plan.%s.rollback", pl.id);
    {
        int blocked = 0;
        char val[48];
        snprintf(val, sizeof(val), "rolled=%d skipped=%d", rolled, skipped);
        ledger_note("plan", ppath, val, "plan-rollback", &blocked);
    }
    printf("PLAN_ROLLBACK id=%s status=rolled-back rolled=%d skipped=%d\n", pl.id, rolled, skipped);
    return 0;
}

static void usage(void)
{
    fprintf(stderr,
        "usage:\n"
        "  aos-plan [--state-dir DIR] new --id ID --title T (--step-kind K --step-target T"
        " [--step-verify P:ARG] [--step-retry N] [--step-onfail abort|continue])+   (>=2 steps)\n"
        "  aos-plan [--state-dir DIR] run|status|cancel|rollback <id> | list\n"
        "  kinds: goal-rule|skill-direct|recipe-apply|notify\n"
        "  verify: none|file-exists:P|goal-present:ID|recipe-get:SUB\n"
        "  env: AOS_PLAN_CORE_SOCKET AOS_PLAN_LEDGER=0 AOS_GOALD_BIN AOS_RECIPE_BIN\n"
        "  env 覆盖为 root 等价信任面；仅允许绝对路径 [A-Za-z0-9._/-]\n");
}

int main(int argc, char **argv)
{
    const char *sd, *cmd = NULL;
    int cmd_idx = -1;
    char pl_dir[384];
    const char *ledger_off = getenv("AOS_PLAN_LEDGER");
    const char *cse = getenv("AOS_PLAN_CORE_SOCKET");
    const char *gb = getenv("AOS_GOALD_BIN");
    const char *rb = getenv("AOS_RECIPE_BIN");

    /* R7：raw getenv 前置校验（必须在 snprintf 截断之前，长度分支才有效）。
     * gb/rb 无条件查；cse 在 LEDGER=0 时被完全忽略（S7j 优先级语义），故不查。 */
    int ledger_disabled = (ledger_off != NULL && strcmp(ledger_off, "0") == 0);
    if (gb != NULL && gb[0] != '\0' && path_charset_ok(gb, sizeof(g_goald_bin)) != 0)
        die("env override: bad path charset");
    if (rb != NULL && rb[0] != '\0' && path_charset_ok(rb, sizeof(g_recipe_bin)) != 0)
        die("env override: bad path charset");
    if (!ledger_disabled && cse != NULL && cse[0] != '\0' &&
        path_charset_ok(cse, sizeof(g_core_socket)) != 0)
        die("env override: bad path charset");

    if (gb != NULL && gb[0] != '\0') snprintf(g_goald_bin, sizeof(g_goald_bin), "%s", gb);
    if (rb != NULL && rb[0] != '\0') snprintf(g_recipe_bin, sizeof(g_recipe_bin), "%s", rb);
    if (cse != NULL && cse[0] != '\0') snprintf(g_core_socket, sizeof(g_core_socket), "%s", cse);
    if (ledger_disabled) g_core_socket[0] = '\0';

    /* defense-in-depth：生效值复核。g_core_socket 空串 = will_note():-2 的
     * 显式关账本哨兵，豁免且不归一化成默认路径。 */
    if (path_charset_ok(g_goald_bin, sizeof(g_goald_bin)) != 0 ||
        path_charset_ok(g_recipe_bin, sizeof(g_recipe_bin)) != 0 ||
        (g_core_socket[0] != '\0' && path_charset_ok(g_core_socket, sizeof(g_core_socket)) != 0))
        die("env override: bad path charset");

    sd = optval(argc, argv, "--state-dir", PLAN_DEFAULT_DIR);
    snprintf(g_state_dir, sizeof(g_state_dir), "%s", sd);
    snprintf(pl_dir, sizeof(pl_dir), "%s/plan", g_state_dir);
    if (mkdir(pl_dir, 0755) != 0 && errno != EEXIST)
        die("mkdir %s: %s", pl_dir, strerror(errno));

    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "--state-dir") == 0) { i++; continue; }
        if (argv[i][0] == '-') continue;
        cmd = argv[i];
        cmd_idx = i;
        break;
    }
    if (cmd == NULL) { usage(); return 2; }

    if (strcmp(cmd, "new") == 0)      return cmd_new(argc, argv);
    if (strcmp(cmd, "run") == 0)      return cmd_run(argc - cmd_idx - 1, argv + cmd_idx + 1);
    if (strcmp(cmd, "status") == 0)   return cmd_status(argc - cmd_idx - 1, argv + cmd_idx + 1);
    if (strcmp(cmd, "list") == 0)     return cmd_list(0, NULL);
    if (strcmp(cmd, "cancel") == 0)   return cmd_cancel(argc - cmd_idx - 1, argv + cmd_idx + 1);
    if (strcmp(cmd, "rollback") == 0) return cmd_rollback(argc - cmd_idx - 1, argv + cmd_idx + 1);
    usage();
    return 2;
}
