/* aos-distill.c — 经验归纳与知识失效修正（G4 知识成长）
 *
 * 严格链纯 libc C 工具（GCC 15.2.0 + sysroot-p6），与 aos-goald / aos-core 同一套
 * 交叉工具链。输入是意志账本 will.jsonl（schema v2，aos-core 写入）+ goadd 事件
 * events.jsonl；输出是与 aos-ipc::mind 数据契约一致的：
 *   - <state>/mind/experiences.jsonl       （Experience 行，serde 字段名）
 *   - <state>/skills-drafts/<name>/SKILL.md（frontmatter 可被 parse_skill_md 读回）
 *   - <state>/skills-drafts/<name>/APPROVED / INVALIDATED（人审 / 失效标记）
 *   - <state>/mind/distill.jsonl           （审批 / 失效审计）
 *
 * 判定口径（全部来自账本，可回溯；不调用任何 LLM）：
 *   - 普通路径 reason 以 "rollback to generation" 开头 → 失败/Pitfall；其余带非空 path → 成功；
 *   - goal.rule.<id>：记录最近一次规则摘要与 removed 状态（规则删除 → 派生技能失效）；
 *   - goal.event.<id> 且 action=exec：ok=1 → 成功；ok=0 → 失败（Experience 草稿）；
 *     失败 >= 1 的规则生成修复技能草稿 aos-fix-goal-exec-<id>；
 *   - 四道门与 Rust gate() 同序：feedback → attribution → abstraction → subsequent；
 *     门② 只认人工 APPROVED（本工具永不自我批准）；修复类技能门① 要求最新证据为成功、
 *     门③ 样例数取"最近一次失败后的连续成功数"（修复验证）。
 *   - 失效修正：规则被删除 / 失败次数 > 1 / 已批准技能最新证据回归失败 → 自动写
 *     INVALIDATED 并把 SKILL.md 置为 retired（parse_skill_md 映射为 Draft，不可执行）；
 *     对应成功经验生命周期降权 downweighted 或退役 retired。人工 --approve 可显式重开。
 *
 * 用法：
 *   aos-distill [--state-dir DIR] [--ledger FILE] [--events FILE] [--apply]
 *   aos-distill [--state-dir DIR] --approve NAME
 *   aos-distill [--state-dir DIR] --invalidate NAME --why TEXT
 * 输出全部为 ASCII 键值行（TUI framebuffer 无 CJK 字形可直接显示）。
 */
#include <ctype.h>
#include <errno.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <time.h>
#include <unistd.h>

#define DISTILL_DEFAULT_STATE "/var/lib/aos"
#define DISTILL_MIN_SUCCESS 3
#define DISTILL_MAX_FAILURE 1
#define MAX_SUBJECTS 64
#define MAX_EVIDENCE 64
#define MAX_RULES 128
#define MAX_SKILLS 64
#define MAX_PITFALLS 4
#define LINE_CAP 8192

static void die(const char *fmt, ...)
{
    va_list ap;
    fprintf(stderr, "DISTILL_FAIL: ");
    va_start(ap, fmt);
    vfprintf(stderr, fmt, ap);
    va_end(ap);
    fputc('\n', stderr);
    exit(2);
}

/* ---------- 动态字符串 ---------- */

struct sbuf {
    char *p;
    size_t len;
    size_t cap;
};

static void sb_init(struct sbuf *b)
{
    b->cap = 1024;
    b->len = 0;
    b->p = (char *)malloc(b->cap);
    if (b->p == NULL) die("out of memory");
    b->p[0] = '\0';
}

static void sb_add(struct sbuf *b, const char *s, size_t n)
{
    if (b->len + n + 1 > b->cap) {
        size_t ncap = b->cap * 2;
        while (ncap < b->len + n + 1) ncap *= 2;
        b->p = (char *)realloc(b->p, ncap);
        if (b->p == NULL) die("out of memory");
        b->cap = ncap;
    }
    memcpy(b->p + b->len, s, n);
    b->len += n;
    b->p[b->len] = '\0';
}

static void sb_adds(struct sbuf *b, const char *s)
{
    sb_add(b, s, strlen(s));
}

static void sb_addf(struct sbuf *b, const char *fmt, ...)
{
    char tmp[2048];
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(tmp, sizeof(tmp), fmt, ap);
    va_end(ap);
    sb_adds(b, tmp);
}

static void sb_free(struct sbuf *b)
{
    free(b->p);
    b->p = NULL;
    b->len = 0;
    b->cap = 0;
}

static void json_esc(struct sbuf *b, const char *s)
{
    for (; *s; s++) {
        unsigned char c = (unsigned char)*s;
        switch (c) {
        case '"': sb_adds(b, "\\\""); break;
        case '\\': sb_adds(b, "\\\\"); break;
        case '\n': sb_adds(b, "\\n"); break;
        case '\r': sb_adds(b, "\\r"); break;
        case '\t': sb_adds(b, "\\t"); break;
        default:
            if (c < 0x20) sb_addf(b, "\\u%04x", c);
            else sb_add(b, (const char *)&c, 1);
            break;
        }
    }
}

/* ---------- 小工具 ---------- */

static int mkdir_p(const char *path)
{
    char tmp[600];
    size_t len = strlen(path);
    if (len == 0 || len >= sizeof(tmp)) return -1;
    memcpy(tmp, path, len + 1);
    while (len > 1 && tmp[len - 1] == '/') tmp[--len] = '\0';
    for (size_t i = 1; i < len; i++) {
        if (tmp[i] == '/') {
            tmp[i] = '\0';
            if (mkdir(tmp, 0755) != 0 && errno != EEXIST) return -1;
            tmp[i] = '/';
        }
    }
    if (mkdir(tmp, 0755) != 0 && errno != EEXIST) return -1;
    return 0;
}

static int file_exists(const char *path)
{
    struct stat st;
    return stat(path, &st) == 0 && S_ISREG(st.st_mode);
}

static unsigned long long fnv1a(const char *text)
{
    unsigned long long h = 0xcbf29ce484222325ULL;
    for (const unsigned char *p = (const unsigned char *)text; *p; p++) {
        h ^= (unsigned long long)*p;
        h *= 0x00000100000001b3ULL;
    }
    return h;
}

static void rfc3339_from_ms(long long ms, char *out, size_t cap)
{
    time_t sec = (time_t)(ms / 1000);
    struct tm tm;
    if (gmtime_r(&sec, &tm) == NULL) {
        snprintf(out, cap, "1970-01-01T00:00:00Z");
        return;
    }
    strftime(out, cap, "%Y-%m-%dT%H:%M:%SZ", &tm);
}

static void rfc3339_now(char *out, size_t cap)
{
    rfc3339_from_ms((long long)time(NULL) * 1000LL, out, cap);
}

/* 单行 JSON 字段：字符串值（反转义 \" \\ \n \r \t \uXXXX） */
static int json_str(const char *line, const char *key, char *out, size_t cap)
{
    char pat[96];
    const char *p;
    size_t n = 0;
    snprintf(pat, sizeof(pat), "\"%s\":\"", key);
    p = strstr(line, pat);
    if (p == NULL) return -1;
    p += strlen(pat);
    while (*p) {
        unsigned char c = (unsigned char)*p;
        if (c == '\\' && p[1]) {
            char e = p[1];
            char oc;
            if (e == 'u') {
                /* \uXXXX：本工具不还原 BMP（账本不用），跳过 6 字符写 '?' */
                if (strlen(p + 2) < 4) return -1;
                oc = '?';
                p += 6;
            } else {
                oc = e;
                if (e == 'n') oc = '\n';
                else if (e == 'r') oc = '\r';
                else if (e == 't') oc = '\t';
                p += 2;
            }
            if (n + 1 < cap) out[n++] = oc;
        } else if (c == '"') {
            out[n] = '\0';
            return 0;
        } else {
            if (n + 1 < cap) out[n++] = (char)c;
            p++;
        }
    }
    return -1;
}

static int json_ll(const char *line, const char *key, long long *out)
{
    char pat[96];
    const char *p;
    char *end = NULL;
    long long v;
    snprintf(pat, sizeof(pat), "\"%s\":", key);
    p = strstr(line, pat);
    if (p == NULL) return -1;
    p += strlen(pat);
    while (*p == ' ') p++;
    v = strtoll(p, &end, 10);
    if (end == p) return -1;
    *out = v;
    return 0;
}

/* 从 goadd 事件摘要串里取 "key=value" 词元（词元以空格分隔） */
static int token_val(const char *s, const char *key, char *out, size_t cap)
{
    size_t klen = strlen(key);
    const char *p = s;
    while ((p = strstr(p, key)) != NULL) {
        if (p == s || p[-1] == ' ') {
            const char *v = p + klen;
            size_t n = 0;
            while (v[n] && v[n] != ' ' && n + 1 < cap) {
                out[n] = v[n];
                n++;
            }
            out[n] = '\0';
            return 0;
        }
        p += klen;
    }
    return -1;
}

/* 清理为 frontmatter 列表安全：去掉 ',' '[' ']' 与换行 */
static void clean_list_item(const char *src, char *dst, size_t cap)
{
    size_t n = 0;
    for (; *src && n + 1 < cap; src++) {
        unsigned char c = (unsigned char)*src;
        if (c == '\n' || c == '\r' || c == ',' || c == '[' || c == ']') c = ';';
        dst[n++] = (char)c;
    }
    while (n > 0 && dst[n - 1] == ' ') n--;
    dst[n] = '\0';
}

static int valid_name(const char *name)
{
    size_t len = strlen(name);
    if (len == 0 || len > 80) return 0;
    if (name[0] == '.' || strstr(name, "..") != NULL) return 0;
    for (size_t i = 0; i < len; i++) {
        unsigned char c = (unsigned char)name[i];
        if (!(isalnum(c) || c == '.' || c == '_' || c == '-')) return 0;
    }
    return 1;
}

/* ---------- 知识模型 ---------- */

struct evidence {
    unsigned long long gen;
    long long ts_ms;
    int ok;
};

struct failrec {
    unsigned long long gen;
    long long ts_ms;
    int exit_code;
    char situation[220];
    char action[256];
};

struct ruleinfo {
    char id[64];
    char summary[300];
    char arg[256];
    char message[200];
    int removed;
    unsigned long long removed_gen;
    unsigned long long add_gen;
};

struct subject {
    char name[160];
    int is_exec;
    char rule_id[64];
    int successes;
    int failures;
    int streak;
    int last_ok;
    int has_ev;
    struct evidence ev[MAX_EVIDENCE];
    int ev_n;
    struct failrec fails[MAX_EVIDENCE];
    int fail_n;
};

struct skill_out {
    char name[128];
    char subject[160];
    char rule_id[64];
    int is_exec;
    int successes;
    int failures;
    int streak;
    unsigned long long gens[MAX_EVIDENCE];
    int gen_n;
    char pitfalls[MAX_PITFALLS][200];
    int pitfall_n;
    char boundary[300];
    int approved;
    int invalidated_file;
    int will_invalidate;
    char inv_code[32];
    char inv_detail[160];
    const char *status;
    const char *gate;
    /* 服役期（G4）：active 后被 agent-chat DirectSkill 直达执行的回流统计 */
    int service_success;
    int service_failure;
    int tasks;             /* 跨任务受益数：成功事件按 ts 聚簇（间隔 >=60s 记新任务） */
    int generalized;       /* 门④素材：tasks>=2 且服役零失败 */
    int service_has_ev;    /* 有服役事件 */
    int service_last_ok;   /* 最近一次服役事件成败（状态机口径） */
};

struct ctx {
    const char *state_dir;
    char ledger_path[512];
    char events_path[512];
    struct subject subjects[MAX_SUBJECTS];
    int n_subjects;
    struct ruleinfo rules[MAX_RULES];
    int n_rules;
    struct sbuf exps;
    int n_exps;
    struct skill_out skills[MAX_SKILLS];
    int n_skills;
    long long entries;
    int skipped;
    /* G4：最近一次 skill: 服役 WillPatch 的 path 与 subject 名（供回滚归因） */
    char last_svc_path[220];
    char last_svc_name[200];
    int last_svc_valid;
};

static struct ruleinfo *rule_get(struct ctx *c, const char *id)
{
    for (int i = 0; i < c->n_rules; i++) {
        if (strcmp(c->rules[i].id, id) == 0) return &c->rules[i];
    }
    if (c->n_rules >= MAX_RULES) return NULL;
    struct ruleinfo *r = &c->rules[c->n_rules++];
    memset(r, 0, sizeof(*r));
    snprintf(r->id, sizeof(r->id), "%s", id);
    return r;
}

static struct subject *subject_get(struct ctx *c, const char *name, int is_exec, const char *rule_id)
{
    for (int i = 0; i < c->n_subjects; i++) {
        if (strcmp(c->subjects[i].name, name) == 0) return &c->subjects[i];
    }
    if (c->n_subjects >= MAX_SUBJECTS) return NULL;
    struct subject *s = &c->subjects[c->n_subjects++];
    memset(s, 0, sizeof(*s));
    snprintf(s->name, sizeof(s->name), "%s", name);
    s->is_exec = is_exec;
    if (rule_id != NULL) snprintf(s->rule_id, sizeof(s->rule_id), "%s", rule_id);
    return s;
}

static void subject_add_ev(struct subject *s, unsigned long long gen, long long ts_ms, int ok)
{
    if (s->ev_n < MAX_EVIDENCE) {
        s->ev[s->ev_n].gen = gen;
        s->ev[s->ev_n].ts_ms = ts_ms;
        s->ev[s->ev_n].ok = ok;
        s->ev_n++;
    }
    s->has_ev = 1;
    s->last_ok = ok;
    if (ok) {
        s->successes++;
        s->streak++;
    } else {
        s->failures++;
        s->streak = 0;
    }
}

static void subject_add_fail(struct subject *s, unsigned long long gen, long long ts_ms,
                             int exit_code, const char *situation, const char *action)
{
    if (s->fail_n < MAX_EVIDENCE) {
        struct failrec *f = &s->fails[s->fail_n++];
        memset(f, 0, sizeof(*f));
        f->gen = gen;
        f->ts_ms = ts_ms;
        f->exit_code = exit_code;
        snprintf(f->situation, sizeof(f->situation), "%s", situation);
        snprintf(f->action, sizeof(f->action), "%s", action);
    }
}

/* 读账本与事件，构建 subject / rule 表 */
static void analyze(struct ctx *c)
{
    FILE *f;
    char line[LINE_CAP];
    char path[220], newv[520], reason[320], actor[64];
    long long gen = 0, ts = 0;

    f = fopen(c->ledger_path, "r");
    if (f != NULL) {
        while (fgets(line, sizeof(line), f) != NULL) {
            size_t l = strlen(line);
            while (l > 0 && (line[l - 1] == '\n' || line[l - 1] == '\r')) line[--l] = '\0';
            if (l == 0) continue;
            if (json_ll(line, "generation", &gen) != 0 || json_str(line, "path", path, sizeof(path)) != 0) {
                c->skipped++;
                continue;
            }
            if (json_ll(line, "ts", &ts) != 0) ts = 0;
            if (json_str(line, "new", newv, sizeof(newv)) != 0) newv[0] = '\0';
            if (json_str(line, "reason", reason, sizeof(reason)) != 0) reason[0] = '\0';
            if (json_str(line, "actor", actor, sizeof(actor)) != 0) actor[0] = '\0';
            (void)actor;
            c->entries++;
            if (strncmp(path, "goal.rule.", 10) == 0) {
                const char *id = path + 10;
                struct ruleinfo *r = rule_get(c, id);
                if (r == NULL) continue;
                if (strcmp(newv, "removed") == 0) {
                    r->removed = 1;
                    r->removed_gen = (unsigned long long)gen;
                } else {
                    r->removed = 0;
                    r->removed_gen = 0;
                    snprintf(r->summary, sizeof(r->summary), "%s", newv);
                    r->add_gen = (unsigned long long)gen;
                }
            } else if (strncmp(path, "goal.event.", 11) == 0) {
                const char *id = path + 11;
                char action[32] = "", okv[16] = "", exitv[16] = "";
                if (token_val(newv, "action=", action, sizeof(action)) != 0) continue;
                if (strcmp(action, "exec") != 0) continue; /* notify/log 事件不进知识 */
                if (token_val(newv, "ok=", okv, sizeof(okv)) != 0) snprintf(okv, sizeof(okv), "0");
                if (token_val(newv, "exit=", exitv, sizeof(exitv)) != 0) snprintf(exitv, sizeof(exitv), "0");
                int ok = atoi(okv) == 1 && atoi(exitv) == 0;
                char sname[160];
                snprintf(sname, sizeof(sname), "goal.exec.%s", id);
                struct subject *s = subject_get(c, sname, 1, id);
                if (s == NULL) continue;
                subject_add_ev(s, (unsigned long long)gen, ts, ok);
                if (!ok) {
                    char situation[220], action_text[256];
                    snprintf(situation, sizeof(situation), "目标规则 %s 的 exec 动作失败（exit=%d ok=0）", id, atoi(exitv));
                    action_text[0] = '\0';
                    if (token_val(newv, "arg=", action_text, sizeof(action_text)) != 0) action_text[0] = '\0';
                    if (action_text[0] == '\0') snprintf(action_text, sizeof(action_text), "exec rule %s", id);
                    subject_add_fail(s, (unsigned long long)gen, ts, atoi(exitv), situation, action_text);
                }
            } else if (strncmp(reason, "skill:", 6) == 0 && reason[6] != '\0') {
                /* G4 服役回流：agent-chat DirectSkill 的 WillPatch（reason="skill:<name>"）
                 * 归因到 skillsvc.<name> 独立 subject（训练期统计不受服役事件污染）；
                 * 记录 path 供后续 rollback 行归因服役失败 */
                const char *skname = reason + 6;
                char svc[200];
                snprintf(svc, sizeof(svc), "skillsvc.%s", skname);
                struct subject *s = subject_get(c, svc, 0, NULL);
                if (s == NULL) continue;
                subject_add_ev(s, (unsigned long long)gen, ts, 1);
                snprintf(c->last_svc_path, sizeof(c->last_svc_path), "%s", path);
                snprintf(c->last_svc_name, sizeof(c->last_svc_name), "%s", svc);
                c->last_svc_valid = 1;
            } else {
                /* 普通点分路径：回滚=失败，其余=成功（与 Rust distill 同口径） */
                struct subject *s = subject_get(c, path, 0, NULL);
                if (s == NULL) continue;
                if (strncmp(reason, "rollback to generation", 22) == 0) {
                    /* G4：回滚紧跟在 skill: 服役 WillPatch 之后且 path 相同 → 服役失败归因，
                     * 且该事件归服役域接管（训练域不再记失败，避免误判训练回归 retired） */
                    int svc_attributed = 0;
                    if (c->last_svc_valid && strcmp(c->last_svc_path, path) == 0) {
                        struct subject *sv = subject_get(c, c->last_svc_name, 0, NULL);
                        if (sv != NULL && sv->has_ev && sv->last_ok) {
                            subject_add_ev(sv, (unsigned long long)gen, ts, 0);
                            subject_add_fail(sv, (unsigned long long)gen, ts, 0, reason, newv);
                            svc_attributed = 1;
                        }
                        c->last_svc_valid = 0;
                    }
                    if (!svc_attributed) {
                        subject_add_ev(s, (unsigned long long)gen, ts, 0);
                        subject_add_fail(s, (unsigned long long)gen, ts, 0, reason, newv);
                    }
                } else {
                    subject_add_ev(s, (unsigned long long)gen, ts, 1);
                    /* 同 path 出现非回滚后续事件：取消回滚归因窗口 */
                    c->last_svc_valid = 0;
                }
            }
        }
        fclose(f);
    }

    /* events.jsonl：取每个规则最近一次 exec 的 arg / message（丰富经验与技能文档） */
    f = fopen(c->events_path, "r");
    if (f != NULL) {
        while (fgets(line, sizeof(line), f) != NULL) {
            char id[64], action[32], arg[256], msg[200];
            if (json_str(line, "id", id, sizeof(id)) != 0) continue;
            if (json_str(line, "action", action, sizeof(action)) != 0) continue;
            if (strcmp(action, "exec") != 0) continue;
            struct ruleinfo *r = rule_get(c, id);
            if (r == NULL) continue;
            if (json_str(line, "arg", arg, sizeof(arg)) == 0) snprintf(r->arg, sizeof(r->arg), "%s", arg);
            if (json_str(line, "message", msg, sizeof(msg)) == 0) snprintf(r->message, sizeof(r->message), "%s", msg);
        }
        fclose(f);
    }

    /* 回填 exec subject 的 arg（优先 events，其次账本规则摘要） */
    for (int i = 0; i < c->n_subjects; i++) {
        struct subject *s = &c->subjects[i];
        if (!s->is_exec) continue;
        struct ruleinfo *r = rule_get(c, s->rule_id);
        if (r == NULL) continue;
        for (int k = 0; k < s->fail_n; k++) {
            if (strncmp(s->fails[k].action, "exec rule ", 10) != 0) continue;
            if (r->arg[0] != '\0') {
                snprintf(s->fails[k].action, sizeof(s->fails[k].action), "%s", r->arg);
            } else if (r->summary[0] != '\0') {
                snprintf(s->fails[k].action, sizeof(s->fails[k].action), "%s", r->summary);
            }
        }
    }
}

/* ---------- 经验输出 ---------- */

struct exp_view {
    char id[32];
    const char *layer;
    const char *kind;
    char subject[160];
    char situation[240];
    char action[320];
    char outcome[120];
    char boundary[300];
    unsigned long long gens[MAX_EVIDENCE];
    const char *verdicts[MAX_EVIDENCE];
    long long ts_ms[MAX_EVIDENCE];
    int ev_n;
    double effect;
    int upvotes;
    int downvotes;
    const char *lifecycle;
    unsigned long long valid_from;
    unsigned long long last_hit;
    double confidence;
};

static void emit_exp(struct ctx *c, const struct exp_view *e)
{
    char nowbuf[40];
    char tsbuf[40];
    rfc3339_now(nowbuf, sizeof(nowbuf));
    sb_adds(&c->exps, "{\"id\":\"");
    sb_adds(&c->exps, e->id);
    sb_adds(&c->exps, "\",\"layer\":\"");
    sb_adds(&c->exps, e->layer);
    sb_adds(&c->exps, "\",\"kind\":\"");
    sb_adds(&c->exps, e->kind);
    sb_adds(&c->exps, "\",\"subject\":\"");
    json_esc(&c->exps, e->subject);
    sb_adds(&c->exps, "\",\"situation\":\"");
    json_esc(&c->exps, e->situation);
    sb_adds(&c->exps, "\",\"action\":\"");
    json_esc(&c->exps, e->action);
    sb_adds(&c->exps, "\",\"outcome\":\"");
    json_esc(&c->exps, e->outcome);
    sb_adds(&c->exps, "\",\"boundary\":\"");
    json_esc(&c->exps, e->boundary);
    sb_adds(&c->exps, "\",\"evidence\":[");
    for (int i = 0; i < e->ev_n; i++) {
        rfc3339_from_ms(e->ts_ms[i], tsbuf, sizeof(tsbuf));
        if (i > 0) sb_adds(&c->exps, ",");
        sb_addf(&c->exps, "{\"generation\":%llu,\"verdict\":\"%s\",\"ts\":\"%s\"}",
                e->gens[i], e->verdicts[i], tsbuf);
    }
    sb_adds(&c->exps, "],\"effect_score\":");
    sb_addf(&c->exps, "%.1f", e->effect);
    sb_addf(&c->exps, ",\"upvotes\":%d,\"downvotes\":%d", e->upvotes, e->downvotes);
    sb_adds(&c->exps, ",\"lifecycle\":\"");
    sb_adds(&c->exps, e->lifecycle);
    sb_addf(&c->exps, "\",\"valid_from_generation\":%llu,\"last_hit_generation\":%llu,\"confidence\":%.4f,\"ts\":\"%s\"}\n",
            e->valid_from, e->last_hit, e->confidence, nowbuf);
    c->n_exps++;
}

static void boundary_for(const char *subject, char *out, size_t cap)
{
    if (strcmp(subject, "theme.package") == 0) {
        snprintf(out, cap, "目标主题包必须已存在于 /usr/share/aos/themes");
    } else {
        snprintf(out, cap, "%s 的写入受 WillPath 白名单与授权策略约束", subject);
    }
}

/* 失效判定（返回 1 需要失效并写 inv_code/inv_detail） */
static int invalidation_of(const struct subject *s, const struct ruleinfo *r,
                           int approved, char *code, size_t ccap, char *detail, size_t dcap)
{
    if (s->is_exec && r != NULL && r->removed) {
        snprintf(code, ccap, "rule_removed");
        snprintf(detail, dcap, "rule %s removed at generation %llu", s->rule_id, r->removed_gen);
        return 1;
    }
    if (s->failures > DISTILL_MAX_FAILURE) {
        snprintf(code, ccap, "too_many_failures");
        snprintf(detail, dcap, "failures=%d > %d (last failure generation %llu)", s->failures,
                 DISTILL_MAX_FAILURE, s->fail_n > 0 ? s->fails[s->fail_n - 1].gen : 0ULL);
        return 1;
    }
    if (approved && s->has_ev && !s->last_ok) {
        unsigned long long g = s->ev_n > 0 ? s->ev[s->ev_n - 1].gen : 0ULL;
        snprintf(code, ccap, "regression");
        snprintf(detail, dcap, "approved skill regressed at generation %llu", g);
        return 1;
    }
    snprintf(code, ccap, "none");
    detail[0] = '\0';
    return 0;
}

static const char *compute_gate(const struct subject *s, int approved, const char *boundary, int is_exec)
{
    int has_ok = s->successes > 0;
    int samples;
    if (is_exec) {
        /* 修复类技能：修复后最新一次证据必须成功（修复成功即验收通过） */
        if (!has_ok || !s->last_ok) return "hold:feedback";
    } else {
        if (!has_ok || s->failures > 0) return "hold:feedback";
    }
    if (!approved) return "hold:attribution";
    samples = is_exec ? s->streak : s->successes;
    if (boundary == NULL || boundary[0] == '\0' || samples < DISTILL_MIN_SUCCESS) return "hold:abstraction";
    if ((s->successes - s->failures) <= 0 || s->successes < 2) return "hold:subsequent";
    return "pass";
}

static void build_experiences(struct ctx *c)
{
    for (int i = 0; i < c->n_subjects; i++) {
        struct subject *s = &c->subjects[i];
        if (strncmp(s->name, "skillsvc.", 9) == 0) continue; /* G4：服役 subject 不生成经验 */
        struct ruleinfo *r = s->is_exec ? rule_get(c, s->rule_id) : NULL;
        char namebuf[128];
        if (s->is_exec) snprintf(namebuf, sizeof(namebuf), "aos-fix-goal-exec-%s", s->rule_id);
        else snprintf(namebuf, sizeof(namebuf), "aos-%s", s->name);
        for (char *p = namebuf; *p; p++) {
            if (*p == '.' || *p == '/') *p = '-';
        }
        char appr_path[700], inv_path[700];
        snprintf(appr_path, sizeof(appr_path), "%s/skills-drafts/%s/APPROVED", c->state_dir, namebuf);
        snprintf(inv_path, sizeof(inv_path), "%s/skills-drafts/%s/INVALIDATED", c->state_dir, namebuf);
        int approved = file_exists(appr_path);
        char inv_code[32], inv_detail[160];
        int will_inv = invalidation_of(s, r, approved, inv_code, sizeof(inv_code), inv_detail, sizeof(inv_detail));
        int invalidated = will_inv || file_exists(inv_path);

        if (s->is_exec) {
            for (int k = 0; k < s->fail_n; k++) {
                struct failrec *f = &s->fails[k];
                struct exp_view e;
                memset(&e, 0, sizeof(e));
                char seed[300];
                snprintf(seed, sizeof(seed), "pitfall:%s:%llu", s->name, f->gen);
                snprintf(e.id, sizeof(e.id), "%016llx", fnv1a(seed));
                e.layer = "reflection";
                e.kind = "pitfall";
                snprintf(e.subject, sizeof(e.subject), "%s", s->name);
                snprintf(e.situation, sizeof(e.situation), "%s", f->situation);
                snprintf(e.action, sizeof(e.action), "%s", f->action);
                snprintf(e.outcome, sizeof(e.outcome), "exec exit=%d ok=0", f->exit_code);
                snprintf(e.boundary, sizeof(e.boundary),
                         "仅在目标规则 %s 的 exec 动作返回非零时适用；修复前不要重复执行该动作", s->rule_id);
                e.gens[0] = f->gen;
                e.verdicts[0] = "failed";
                e.ts_ms[0] = f->ts_ms;
                e.ev_n = 1;
                e.effect = -1.0;
                e.upvotes = 0;
                e.downvotes = 1;
                e.lifecycle = "candidate";
                e.valid_from = f->gen;
                e.last_hit = f->gen;
                e.confidence = 0.0;
                emit_exp(c, &e);
            }
            if (s->successes > 0) {
                struct exp_view e;
                memset(&e, 0, sizeof(e));
                char seed[300];
                snprintf(seed, sizeof(seed), "success:%s", s->name);
                snprintf(e.id, sizeof(e.id), "%016llx", fnv1a(seed));
                e.layer = "insight";
                e.kind = "success";
                snprintf(e.subject, sizeof(e.subject), "%s", s->name);
                snprintf(e.situation, sizeof(e.situation), "%d 次 exec 成功（修复验证）", s->successes);
                snprintf(e.action, sizeof(e.action), "%s", (r != NULL && r->arg[0] != '\0') ? r->arg : "exec");
                snprintf(e.outcome, sizeof(e.outcome), "%s", "成功");
                snprintf(e.boundary, sizeof(e.boundary),
                         "仅在目标规则 %s 的 exec 动作成功（exit=0）时适用；连续 3 次成功且失败 <= 1 方可人审", s->rule_id);
                for (int k = 0; k < s->ev_n && e.ev_n < MAX_EVIDENCE; k++) {
                    if (!s->ev[k].ok) continue;
                    e.gens[e.ev_n] = s->ev[k].gen;
                    e.verdicts[e.ev_n] = "ok";
                    e.ts_ms[e.ev_n] = s->ev[k].ts_ms;
                    e.ev_n++;
                }
                e.effect = (double)(s->successes - s->failures);
                e.upvotes = s->successes;
                e.downvotes = s->failures;
                e.lifecycle = invalidated ? ((will_inv && strcmp(inv_code, "rule_removed") == 0) ? "retired" : "downweighted") : "candidate";
                e.valid_from = e.gens[0];
                e.last_hit = e.gens[e.ev_n - 1];
                e.confidence = (double)s->successes / (double)(s->successes + s->failures);
                emit_exp(c, &e);
            }
        } else {
            for (int k = 0; k < s->fail_n; k++) {
                struct failrec *f = &s->fails[k];
                struct exp_view e;
                memset(&e, 0, sizeof(e));
                char seed[300];
                snprintf(seed, sizeof(seed), "pitfall:%s:%llu", s->name, f->gen);
                snprintf(e.id, sizeof(e.id), "%016llx", fnv1a(seed));
                e.layer = "reflection";
                e.kind = "pitfall";
                snprintf(e.subject, sizeof(e.subject), "%s", s->name);
                snprintf(e.situation, sizeof(e.situation), "%s", f->situation);
                snprintf(e.action, sizeof(e.action), "%s", f->action);
                snprintf(e.outcome, sizeof(e.outcome), "被回滚");
                e.boundary[0] = '\0';
                e.gens[0] = f->gen;
                e.verdicts[0] = "rollback";
                e.ts_ms[0] = f->ts_ms;
                e.ev_n = 1;
                e.effect = -1.0;
                e.upvotes = 0;
                e.downvotes = 1;
                e.lifecycle = "candidate";
                e.valid_from = f->gen;
                e.last_hit = f->gen;
                e.confidence = 0.0;
                emit_exp(c, &e);
            }
            if (s->successes > 0) {
                struct exp_view e;
                memset(&e, 0, sizeof(e));
                char seed[300];
                snprintf(seed, sizeof(seed), "success:%s", s->name);
                snprintf(e.id, sizeof(e.id), "%016llx", fnv1a(seed));
                e.layer = "insight";
                e.kind = "success";
                snprintf(e.subject, sizeof(e.subject), "%s", s->name);
                snprintf(e.situation, sizeof(e.situation), "%d 次成功变更", s->successes);
                snprintf(e.action, sizeof(e.action), "patch %s", s->name);
                snprintf(e.outcome, sizeof(e.outcome), "%s", "成功");
                boundary_for(s->name, e.boundary, sizeof(e.boundary));
                for (int k = 0; k < s->ev_n && e.ev_n < MAX_EVIDENCE; k++) {
                    if (!s->ev[k].ok) continue;
                    e.gens[e.ev_n] = s->ev[k].gen;
                    e.verdicts[e.ev_n] = "ok";
                    e.ts_ms[e.ev_n] = s->ev[k].ts_ms;
                    e.ev_n++;
                }
                e.effect = (double)(s->successes - s->failures);
                e.upvotes = s->successes;
                e.downvotes = s->failures;
                e.lifecycle = invalidated ? "downweighted" : "candidate";
                e.valid_from = e.gens[0];
                e.last_hit = e.gens[e.ev_n - 1];
                e.confidence = (double)s->successes / (double)(s->successes + s->failures);
                emit_exp(c, &e);
            }
        }
    }
}

/* ---------- 技能草稿 ---------- */

static void build_skills(struct ctx *c)
{
    for (int i = 0; i < c->n_subjects; i++) {
        struct subject *s = &c->subjects[i];
        if (strncmp(s->name, "skillsvc.", 9) == 0) continue; /* G4：服役 subject 由 merge_service 合并 */
        struct ruleinfo *r = s->is_exec ? rule_get(c, s->rule_id) : NULL;
        int make = 0;
        if (s->is_exec) {
            make = s->failures >= 1; /* exec 失败事件 → 修复技能草稿 */
        } else {
            make = s->successes >= DISTILL_MIN_SUCCESS && s->failures <= DISTILL_MAX_FAILURE;
        }
        if (!make || c->n_skills >= MAX_SKILLS) continue;

        struct skill_out *k = &c->skills[c->n_skills++];
        memset(k, 0, sizeof(*k));
        k->is_exec = s->is_exec;
        k->successes = s->successes;
        k->failures = s->failures;
        k->streak = s->streak;
        snprintf(k->subject, sizeof(k->subject), "%s", s->name);
        if (s->is_exec) {
            snprintf(k->rule_id, sizeof(k->rule_id), "%s", s->rule_id);
            snprintf(k->name, sizeof(k->name), "aos-fix-goal-exec-%s", s->rule_id);
            snprintf(k->boundary, sizeof(k->boundary),
                     "仅在目标规则 %s 的 exec 动作失败（exit 非零）时适用；修复后需连续 3 次成功验证", s->rule_id);
        } else {
            snprintf(k->name, sizeof(k->name), "aos-%s", s->name);
            boundary_for(s->name, k->boundary, sizeof(k->boundary));
        }
        for (char *p = k->name; *p; p++) {
            if (*p == '.' || *p == '/') *p = '-';
        }
        for (int e = 0; e < s->ev_n && k->gen_n < MAX_EVIDENCE; e++) {
            k->gens[k->gen_n++] = s->ev[e].gen;
        }
        for (int f = 0; f < s->fail_n && k->pitfall_n < MAX_PITFALLS; f++) {
            clean_list_item(s->fails[f].situation, k->pitfalls[k->pitfall_n], sizeof(k->pitfalls[0]));
            if (k->pitfalls[k->pitfall_n][0] != '\0') k->pitfall_n++;
        }
        char appr_path[700], inv_path[700];
        snprintf(appr_path, sizeof(appr_path), "%s/skills-drafts/%s/APPROVED", c->state_dir, k->name);
        snprintf(inv_path, sizeof(inv_path), "%s/skills-drafts/%s/INVALIDATED", c->state_dir, k->name);
        k->approved = file_exists(appr_path);
        k->invalidated_file = file_exists(inv_path);
        k->will_invalidate = invalidation_of(s, r, k->approved, k->inv_code, sizeof(k->inv_code),
                                             k->inv_detail, sizeof(k->inv_detail));
        if (k->will_invalidate || k->invalidated_file) k->status = "retired";
        else if (k->approved) k->status = "active";
        else k->status = "draft";
        k->gate = compute_gate(s, k->approved, k->boundary, k->is_exec);
    }
}

/* G4：把 skillsvc.* 服役统计合并进对应技能（name 匹配），修正服役状态与泛化标志 */
static int merge_service(struct ctx *c)
{
    int merged = 0;
    for (int i = 0; i < c->n_subjects; i++) {
        struct subject *s = &c->subjects[i];
        if (strncmp(s->name, "skillsvc.", 9) != 0) continue;
        const char *sname = s->name + 9;
        for (int j = 0; j < c->n_skills; j++) {
            struct skill_out *k = &c->skills[j];
            if (strcmp(k->name, sname) != 0) continue;
            int ok_n = 0, tasks = 0;
            long long last_ts = 0;
            for (int e = 0; e < s->ev_n; e++) {
                if (!s->ev[e].ok) continue;
                ok_n++;
                if (tasks == 0 || s->ev[e].ts_ms - last_ts >= 60000) tasks++;
                last_ts = s->ev[e].ts_ms;
            }
            k->service_success = ok_n;
            k->service_failure = s->failures;
            k->tasks = tasks;
            k->generalized = (tasks >= 2 && s->failures == 0 && ok_n > 0) ? 1 : 0;
            k->service_has_ev = s->has_ev;
            k->service_last_ok = s->last_ok;
            /* 服役状态机（G4）：最近一次服役失败 → hold:service（直达路由停用劣技能）；
             * 最近一次服役成功 → 自愈回 active；无服役事件保持 active。训练期 retired/审批语义不变 */
            if (k->approved && !k->will_invalidate && !k->invalidated_file) {
                if (k->service_has_ev && !k->service_last_ok) k->status = "hold:service";
                else k->status = "active";
            }
            merged++;
            break;
        }
    }
    return merged;
}

static void render_skill_md(const struct skill_out *k, struct sbuf *b)
{
    sb_adds(b, "---\n");
    sb_addf(b, "name: %s\n", k->name);
    if (k->is_exec) {
        sb_addf(b, "description: 修复目标规则 %s 的 exec 动作失败：核对命令/权限/依赖并重新触发验证。当规则 %s 告警或用户提到修复该目标时使用。\n",
                k->rule_id, k->rule_id);
    } else {
        sb_addf(b, "description: 变更 %s 并核对生效。当用户要求修改该配置时使用。\n", k->subject);
    }
    sb_adds(b, "origin: distilled\n");
    sb_adds(b, "risk: low\n");
    sb_addf(b, "status: %s\n", k->status);
    sb_addf(b, "success: %d\n", k->successes);
    sb_addf(b, "failure: %d\n", k->failures);
    /* G4：服役期回流统计（缺省 0，旧 SKILL.md 向后兼容） */
    sb_addf(b, "service_success: %d\n", k->service_success);
    sb_addf(b, "service_failure: %d\n", k->service_failure);
    sb_addf(b, "tasks: %d\n", k->tasks);
    sb_addf(b, "generalized: %d\n", k->generalized);
    /* trigger 列表 */
    sb_adds(b, "trigger: [");
    if (k->is_exec) {
        char t1[160], t2[160];
        clean_list_item(k->rule_id, t1, sizeof(t1));
        snprintf(t2, sizeof(t2), "修复目标 %s", k->rule_id);
        sb_addf(b, "%s, %s", t1, t2);
    } else if (strcmp(k->subject, "theme.package") == 0) {
        sb_adds(b, "换主题, 切换主题, 改主题, 主题, theme");
    } else {
        char t1[200];
        clean_list_item(k->subject, t1, sizeof(t1));
        sb_adds(b, t1);
    }
    sb_adds(b, "]\n");
    sb_adds(b, "source_generations: [");
    for (int i = 0; i < k->gen_n; i++) {
        if (i > 0) sb_adds(b, ", ");
        sb_addf(b, "%llu", k->gens[i]);
    }
    sb_adds(b, "]\n");
    sb_adds(b, "pitfalls: [");
    for (int i = 0; i < k->pitfall_n; i++) {
        if (i > 0) sb_adds(b, ", ");
        sb_adds(b, k->pitfalls[i]);
    }
    sb_adds(b, "]\n");
    sb_adds(b, "steps: [");
    if (k->is_exec) {
        sb_addf(b, "运行 aos-goald --state-dir /var/lib/aos/goal list 查看规则 %s 与 exec 参数", k->rule_id);
        sb_adds(b, ", 核对 events.jsonl 最近失败原因（exit 非零）与命令/权限/依赖");
        sb_adds(b, ", 修正规则后重新触发 aos-goald run-once 或等待守护下一次评估");
        sb_adds(b, ", 确认新事件 action=exec exit=0 ok=true 且 aos-distill 归纳 gate=pass");
        sb_adds(b, ", 人工确认 aos-distill --approve ");
        sb_adds(b, k->name);
    } else {
        sb_addf(b, "提交 WillPatch { path: %s; new: <目标值> }", k->subject);
        sb_adds(b, ", 等待 WillApplied.ok=true");
        sb_adds(b, ", 核对 generation 递增且无回滚");
    }
    sb_adds(b, "]\n");
    sb_adds(b, "---\n");
    sb_adds(b, "# 何时使用\n\n");
    if (k->is_exec) {
        sb_addf(b, "目标规则 %s 的 exec 动作失败（exit 非零）后使用：先核对失败原因，再修正命令/权限/依赖并重新验证。\n", k->rule_id);
    } else {
        sb_addf(b, "变更 %s 并核对生效。\n", k->subject);
    }
    sb_adds(b, "\n# 步骤\n\n");
    if (k->is_exec) {
        sb_addf(b, "1. 运行 aos-goald --state-dir /var/lib/aos/goal list 查看规则 %s 与 exec 参数\n", k->rule_id);
        sb_adds(b, "2. 核对 events.jsonl 最近失败原因（exit 非零）与命令/权限/依赖\n");
        sb_adds(b, "3. 修正规则后重新触发 aos-goald run-once 或等待守护下一次评估\n");
        sb_adds(b, "4. 确认新事件 action=exec exit=0 ok=true 且 aos-distill 归纳 gate=pass\n");
        sb_addf(b, "5. 人工确认 aos-distill --approve %s\n", k->name);
    } else {
        sb_addf(b, "1. 提交 WillPatch { path: %s; new: <目标值> }\n", k->subject);
        sb_adds(b, "2. 等待 WillApplied.ok=true\n");
        sb_adds(b, "3. 核对 generation 递增且无回滚\n");
    }
    sb_adds(b, "\n# 约束\n\n");
    if (k->is_exec) {
        sb_adds(b, "- exec 动作等价 root 授权，仅 root 可改规则；先核对 --arg 命令与依赖；禁止写 /usr\n");
        sb_adds(b, "- 未人工确认前停在草稿层，不得作为可执行技能\n");
    } else {
        sb_adds(b, "- 只经意志网关写白名单路径；禁止写 /usr\n");
    }
    sb_adds(b, "\n# 验收\n\n");
    if (k->is_exec) {
        sb_addf(b, "- 规则 %s 的 events.jsonl 最新一条 action=exec exit=0 ok=true\n", k->rule_id);
        sb_adds(b, "- 连续 3 次成功且失败 <= 1 才过门③，之后人工 --approve\n");
    } else {
        sb_adds(b, "- WillApplied.ok=true 且 generation 递增、无回滚\n");
    }
}

/* ---------- 文件落盘 ---------- */

static int write_atomic(const char *path, const char *body, size_t len)
{
    char tmp[700];
    FILE *f;
    if (strlen(path) + 8 >= sizeof(tmp)) return -1;
    snprintf(tmp, sizeof(tmp), "%s.tmp", path);
    f = fopen(tmp, "w");
    if (f == NULL) return -1;
    if (len > 0 && fwrite(body, 1, len, f) != len) {
        fclose(f);
        unlink(tmp);
        return -1;
    }
    if (fclose(f) != 0) {
        unlink(tmp);
        return -1;
    }
    if (rename(tmp, path) != 0) {
        unlink(tmp);
        return -1;
    }
    return 0;
}

static void append_audit(const char *state_dir, const char *event, const char *name,
                         const char *extra_key, const char *extra_val)
{
    char dir[560], path[600], nowbuf[40];
    struct sbuf b;
    FILE *f;
    snprintf(dir, sizeof(dir), "%s/mind", state_dir);
    (void)mkdir_p(dir);
    snprintf(path, sizeof(path), "%s/mind/distill.jsonl", state_dir);
    rfc3339_now(nowbuf, sizeof(nowbuf));
    sb_init(&b);
    sb_addf(&b, "{\"ts\":\"%s\",\"event\":\"%s\",\"name\":\"%s\"", nowbuf, event, name);
    if (extra_key != NULL && extra_val != NULL) {
        sb_addf(&b, ",\"%s\":\"", extra_key);
        json_esc(&b, extra_val);
        sb_adds(&b, "\"");
    }
    sb_adds(&b, "}\n");
    f = fopen(path, "a");
    if (f != NULL) {
        fwrite(b.p, 1, b.len, f);
        fclose(f);
    }
    sb_free(&b);
}

/* 读取 SKILL.md frontmatter 字段（简单 key: value） */
static int frontmatter_field(const char *path, const char *key, char *out, size_t cap)
{
    FILE *f = fopen(path, "r");
    char line[1024];
    int in_fm = 0;
    if (f == NULL) return -1;
    if (fgets(line, sizeof(line), f) == NULL) { fclose(f); return -1; }
    if (strncmp(line, "---", 3) != 0) { fclose(f); return -1; }
    in_fm = 1;
    while (fgets(line, sizeof(line), f) != NULL) {
        size_t l = strlen(line);
        while (l > 0 && (line[l - 1] == '\n' || line[l - 1] == '\r')) line[--l] = '\0';
        if (strcmp(line, "---") == 0) break;
        if (strncmp(line, key, strlen(key)) == 0 && line[strlen(key)] == ':') {
            const char *v = line + strlen(key) + 1;
            while (*v == ' ') v++;
            snprintf(out, cap, "%s", v);
            fclose(f);
            return 0;
        }
    }
    (void)in_fm;
    fclose(f);
    return -1;
}

/* 把 SKILL.md frontmatter 的 status 行改写为指定值（保留其余内容） */
static int rewrite_status(const char *path, const char *status)
{
    FILE *f = fopen(path, "r");
    struct sbuf in, out;
    char buf[2048];
    size_t n;
    int replaced = 0;
    if (f == NULL) return -1;
    sb_init(&in);
    while ((n = fread(buf, 1, sizeof(buf), f)) > 0) sb_add(&in, buf, n);
    fclose(f);
    sb_init(&out);
    {
        char *p = in.p;
        int line_no = 0;
        int in_fm = 0;
        while (*p) {
            char *eol = strchr(p, '\n');
            size_t len = eol ? (size_t)(eol - p) + 1 : strlen(p);
            line_no++;
            if (line_no == 1 && strncmp(p, "---", 3) == 0) {
                in_fm = 1;
            } else if (in_fm && strncmp(p, "---", 3) == 0 && (len == 3 || p[3] == '\n' || p[3] == '\r')) {
                in_fm = 0;
            } else if (in_fm && strncmp(p, "status:", 7) == 0 && !replaced) {
                sb_addf(&out, "status: %s\n", status);
                replaced = 1;
                p += len;
                continue;
            }
            sb_add(&out, p, len);
            p += len;
        }
    }
    sb_free(&in);
    if (!replaced) {
        sb_free(&out);
        return -1;
    }
    n = write_atomic(path, out.p, out.len);
    sb_free(&out);
    return n;
}

/* 写全部产物：experiences.jsonl、SKILL.md、INVALIDATED；返回新失效数 */
static int apply_outputs(struct ctx *c)
{
    char mind_dir[560], path[700];
    int invalidated_now = 0, active = 0, retired = 0, held = 0;
    snprintf(mind_dir, sizeof(mind_dir), "%s/mind", c->state_dir);
    if (mkdir_p(mind_dir) != 0) die("cannot create %s", mind_dir);
    snprintf(path, sizeof(path), "%s/experiences.jsonl", mind_dir);
    if (write_atomic(path, c->exps.p, c->exps.len) != 0) die("cannot write %s", path);

    for (int i = 0; i < c->n_skills; i++) {
        struct skill_out *k = &c->skills[i];
        char sdir[700], md[760], inv[760], appr[760];
        struct sbuf b;
        snprintf(sdir, sizeof(sdir), "%s/skills-drafts/%s", c->state_dir, k->name);
        if (mkdir_p(sdir) != 0) die("cannot create %s", sdir);
        snprintf(md, sizeof(md), "%s/SKILL.md", sdir);
        snprintf(inv, sizeof(inv), "%s/INVALIDATED", sdir);
        snprintf(appr, sizeof(appr), "%s/APPROVED", sdir);

        if (k->will_invalidate && !file_exists(inv)) {
            char nowbuf[40];
            struct sbuf ib;
            rfc3339_now(nowbuf, sizeof(nowbuf));
            sb_init(&ib);
            sb_addf(&ib, "invalidated_at: %s\nreason: %s\n", nowbuf, k->inv_code);
            sb_addf(&ib, "detail: %s\n", k->inv_detail);
            if (write_atomic(inv, ib.p, ib.len) != 0) die("cannot write %s", inv);
            sb_free(&ib);
            invalidated_now++;
            append_audit(c->state_dir, "auto_invalidate", k->name, "reason", k->inv_code);
        }
        /* 每轮按当前状态重写 SKILL.md（沿用 Rust write_report 的保留语义） */
        {
            const char *st = k->status;
            if (file_exists(inv)) st = "retired";
            else if (!k->approved && file_exists(appr)) {
                /* 运行间隙新批准：重过服役降级判定（G4） */
                st = (k->service_has_ev && !k->service_last_ok) ? "hold:service" : "active";
            }
            /* G4：服役状态迁移审计（仅记录真实迁移，不重复刷） */
            char oldst[40];
            if (frontmatter_field(md, "status", oldst, sizeof(oldst)) == 0) {
                if (strcmp(st, "hold:service") == 0 && strcmp(oldst, "hold:service") != 0) {
                    append_audit(c->state_dir, "service_degraded", k->name, "reason",
                                 "last service execution failed");
                } else if (strcmp(oldst, "hold:service") == 0 && strcmp(st, "active") == 0) {
                    append_audit(c->state_dir, "service_recovered", k->name, "reason",
                                 "recovered by service success");
                }
            }
            sb_init(&b);
            {
                struct skill_out tmp = *k;
                tmp.status = st;
                render_skill_md(&tmp, &b);
            }
            if (write_atomic(md, b.p, b.len) != 0) die("cannot write %s", md);
            sb_free(&b);
            if (strcmp(st, "active") == 0) active++;
            else if (strcmp(st, "retired") == 0) retired++;
            else if (strcmp(st, "hold:service") == 0) held++;
        }
    }
    fprintf(stdout, "DISTILL_APPLY state_dir=%s experiences=%d skills=%d active=%d retired=%d invalidated_now=%d held=%d\n",
            c->state_dir, c->n_exps, c->n_skills, active, retired, invalidated_now, held);
    return invalidated_now;
}

static void print_summary(struct ctx *c)
{
    fprintf(stdout, "DISTILL_SUMMARY state_dir=%s ledger=%s entries=%lld skipped=%d subjects=%d experiences=%d skills=%d\n",
            c->state_dir, c->ledger_path, c->entries, c->skipped, c->n_subjects, c->n_exps, c->n_skills);
    /* 经验行：从 exps JSONL 中按行摘要成 ASCII 键值（不回显中文） */
    {
        const char *p = c->exps.p;
        while (p != NULL && *p) {
            const char *eol = strchr(p, '\n');
            char line[4096];
            size_t len = eol ? (size_t)(eol - p) : strlen(p);
            if (len >= sizeof(line)) len = sizeof(line) - 1;
            memcpy(line, p, len);
            line[len] = '\0';
            char id[64] = "", kind[32] = "", subject[200] = "", layer[32] = "", lifecycle[32] = "", conf[32] = "";
            json_str(line, "id", id, sizeof(id));
            json_str(line, "kind", kind, sizeof(kind));
            json_str(line, "subject", subject, sizeof(subject));
            json_str(line, "layer", layer, sizeof(layer));
            json_str(line, "lifecycle", lifecycle, sizeof(lifecycle));
            {
                /* confidence 是数字，直接取文本 */
                const char *cp = strstr(line, "\"confidence\":");
                if (cp != NULL) {
                    cp += 13;
                    size_t n = 0;
                    while (cp[n] && cp[n] != ',' && cp[n] != '}' && n + 1 < sizeof(conf)) {
                        conf[n] = cp[n];
                        n++;
                    }
                    conf[n] = '\0';
                }
            }
            fprintf(stdout, "EXPERIENCE id=%s kind=%s subject=%s layer=%s lifecycle=%s confidence=%s\n",
                    id, kind, subject, layer, lifecycle, conf);
            p = eol ? eol + 1 : NULL;
        }
    }
    for (int i = 0; i < c->n_skills; i++) {
        struct skill_out *k = &c->skills[i];
        fprintf(stdout, "SKILL name=%s subject=%s status=%s risk=low success=%d failure=%d streak=%d gate=%s approved=%d invalidated=%d will_invalidate=%s svc=%d/%d tasks=%d gen=%d\n",
                k->name, k->subject, k->status, k->successes, k->failures, k->streak, k->gate,
                k->approved, (k->invalidated_file || k->will_invalidate) ? 1 : 0, k->inv_code,
                k->service_success, k->service_failure, k->tasks, k->generalized);
    }
}

/* ---------- 人工命令：approve / invalidate ---------- */

static void cmd_approve(const char *state_dir, const char *name)
{
    char md[760], appr[760], inv[760], risk[32], st[32], nowbuf[40];
    struct sbuf b;
    if (!valid_name(name)) die("invalid skill name '%s'", name);
    snprintf(md, sizeof(md), "%s/skills-drafts/%s/SKILL.md", state_dir, name);
    snprintf(appr, sizeof(appr), "%s/skills-drafts/%s/APPROVED", state_dir, name);
    snprintf(inv, sizeof(inv), "%s/skills-drafts/%s/INVALIDATED", state_dir, name);
    if (!file_exists(md)) die("skill draft not found: %s", md);
    if (frontmatter_field(md, "name", st, sizeof(st)) != 0) die("SKILL.md missing name frontmatter");
    if (frontmatter_field(md, "risk", risk, sizeof(risk)) != 0) snprintf(risk, sizeof(risk), "high");
    if (strcmp(risk, "low") != 0) die("%s risk=%s not low; refuse to promote", name, risk);
    rfc3339_now(nowbuf, sizeof(nowbuf));
    sb_init(&b);
    sb_addf(&b, "approved_at: %s\napproved_by: human\n", nowbuf);
    if (write_atomic(appr, b.p, b.len) != 0) die("cannot write %s", appr);
    sb_free(&b);
    int reopened = 0;
    if (file_exists(inv)) {
        unlink(inv);
        reopened = 1;
    }
    if (rewrite_status(md, "active") != 0) die("cannot rewrite status in %s", md);
    append_audit(state_dir, "approve", name, "reopened", reopened ? "1" : "0");
    fprintf(stdout, "DISTILL_APPROVE name=%s status=active approved=1 reopened=%d\n", name, reopened);
}

static void cmd_invalidate(const char *state_dir, const char *name, const char *why)
{
    char md[760], inv[760], nowbuf[40];
    struct sbuf b;
    char reason[240];
    if (!valid_name(name)) die("invalid skill name '%s'", name);
    snprintf(md, sizeof(md), "%s/skills-drafts/%s/SKILL.md", state_dir, name);
    snprintf(inv, sizeof(inv), "%s/skills-drafts/%s/INVALIDATED", state_dir, name);
    if (!file_exists(md)) die("skill draft not found: %s", md);
    clean_list_item(why != NULL ? why : "manual", reason, sizeof(reason));
    rfc3339_now(nowbuf, sizeof(nowbuf));
    sb_init(&b);
    sb_addf(&b, "invalidated_at: %s\nreason: %s\n", nowbuf, reason);
    if (write_atomic(inv, b.p, b.len) != 0) die("cannot write %s", inv);
    sb_free(&b);
    if (rewrite_status(md, "retired") != 0) die("cannot rewrite status in %s", md);
    append_audit(state_dir, "invalidate", name, "reason", reason);
    fprintf(stdout, "DISTILL_INVALIDATE name=%s status=retired why=%s\n", name, reason);
}

/* ---------- main ---------- */

static void usage(FILE *out)
{
    fprintf(out,
            "usage:\n"
            "  aos-distill [--state-dir DIR] [--ledger FILE] [--events FILE] [--apply]\n"
            "  aos-distill [--state-dir DIR] --approve NAME\n"
            "  aos-distill [--state-dir DIR] --invalidate NAME --why TEXT\n"
            "  --apply 写出 experiences.jsonl / SKILL.md / INVALIDATED（默认只打印摘要）\n"
            "  --approve 人工确认草稿：写 APPROVED + status=active（risk 非 low 拒绝）\n");
}

int main(int argc, char **argv)
{
    const char *state_dir = DISTILL_DEFAULT_STATE;
    const char *ledger = NULL;
    const char *events = NULL;
    const char *approve = NULL;
    const char *invalidate = NULL;
    const char *why = "manual";
    int apply = 0;

    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "--state-dir") == 0 && i + 1 < argc) state_dir = argv[++i];
        else if (strcmp(argv[i], "--ledger") == 0 && i + 1 < argc) ledger = argv[++i];
        else if (strcmp(argv[i], "--events") == 0 && i + 1 < argc) events = argv[++i];
        else if (strcmp(argv[i], "--apply") == 0) apply = 1;
        else if (strcmp(argv[i], "--approve") == 0 && i + 1 < argc) approve = argv[++i];
        else if (strcmp(argv[i], "--invalidate") == 0 && i + 1 < argc) invalidate = argv[++i];
        else if (strcmp(argv[i], "--why") == 0 && i + 1 < argc) why = argv[++i];
        else if (strcmp(argv[i], "--help") == 0 || strcmp(argv[i], "-h") == 0) { usage(stdout); return 0; }
        else { usage(stderr); die("unknown or incomplete option: %s", argv[i]); }
    }
    if (strchr(state_dir, '%') != NULL) die("bad state dir");
    if (approve != NULL) {
        cmd_approve(state_dir, approve);
        return 0;
    }
    if (invalidate != NULL) {
        cmd_invalidate(state_dir, invalidate, why);
        return 0;
    }

    struct ctx *c = (struct ctx *)calloc(1, sizeof(*c));
    if (c == NULL) die("out of memory");
    c->state_dir = state_dir;
    if (ledger != NULL) snprintf(c->ledger_path, sizeof(c->ledger_path), "%s", ledger);
    else snprintf(c->ledger_path, sizeof(c->ledger_path), "%s/will.jsonl", state_dir);
    if (events != NULL) snprintf(c->events_path, sizeof(c->events_path), "%s", events);
    else snprintf(c->events_path, sizeof(c->events_path), "%s/goal/events.jsonl", state_dir);
    sb_init(&c->exps);

    analyze(c);
    build_experiences(c);
    build_skills(c);
    merge_service(c);
    print_summary(c);
    if (apply) apply_outputs(c);
    sb_free(&c->exps);
    free(c);
    return 0;
}
