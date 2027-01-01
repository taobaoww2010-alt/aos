/*
 * aos-creg — 包 G6 能力热插拔注册表（严格链 C，纯 libc，GCC 15.2.0）
 *
 * 让系统能力获得运行时生命周期：install / enable / disable / remove / list / verify。
 * 一个能力 = 注册表目录下一个自包含子目录（目录即事务单元，rename 即原子提交）：
 *
 *   状态根 AOS_CREG_STATE_DIR（默认 /var/lib/aos/caps）：
 *     caps.d/<name>/            enabled（发现与授权可用）
 *     caps.d/.disabled/<name>/  disabled（保留产物，manifest available=0）
 *     caps.d/.staging/…         安装事务暂存（校验不过整体删除）
 *     inbox/<name>-cap.tar      安装源（本地投递）
 *
 * 安装包为 ustar tar：cap.json（能力清单）+ CAPS.sha256（配方=产物清单）
 *   + 任意只读产物。校验 fail-closed：
 *     - cap.json 缺字段/名字非法/与目录名不一致/kind 非法 → 拒
 *     - CAPS.sha256 缺失/格式错/任何文件 sha 不符/包内有清单外文件 → 拒
 *     - tar 内符号链接/硬链接/设备/绝对路径/.. 逃逸 → 拒
 *     - 名字撞内建 16 项（编译期能力）→ 拒
 *
 * 禁用/卸载前强制释放该能力全部租约（fail-closed），grants.jsonl 记
 * op=auto-release。全部状态变更经 aos-core will 账本审计：
 *   cap.registry.installed / enabled / disabled / removed / install-fail / verify-fail
 *
 * 用法：
 *   aos-creg [--state-dir DIR] [--goal-dir DIR] [--core-sock PATH]
 *            install <inbox.tar> [--reason R] [--actor A]
 *            enable|disable|remove <cap> [--reason R]
 *            list
 *            verify [cap]
 *
 * 本工具只写 /var/lib/aos（数据区），绝不写 /usr（系统区）；rootfs 清单除
 * 本二进制外不变。
 */
#define _GNU_SOURCE
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdarg.h>
#include <stdint.h>
#include <unistd.h>
#include <errno.h>
#include <time.h>
#include <dirent.h>
#include <fcntl.h>
#include <sys/stat.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <sys/time.h>

#define CREG_PATH_MAX      512
#define CREG_NAME_MAX      64
#define CREG_LINE_MAX      1024
#define CREG_VALUE_MAX     256
#define CREG_LEASES_MAX    128
#define CREG_CAPS_MAX      64
#define CREG_TAR_MAX_BYTES (16u * 1024u * 1024u)
#define CREG_TAR_MAX_FILES 64

#define CREG_DEFAULT_STATE_DIR "/var/lib/aos/caps"
#define CREG_DEFAULT_GOAL_DIR  "/var/lib/aos/goal"
#define CREG_DEFAULT_CORE_SOCK "/run/aos/aos-core.sock"

static const char *g_builtin_caps[] = {
    "disk_free_mb", "disk_used_pct", "mem_avail_mb", "load1_c",
    "temp_c", "procs", "uptime_s",
    "svc", "http", "body_temp_c", "body_hum_pct",
    "notify.local", "notify.phone-lan", "svc:aos-notify-d",
    "net.fetch", "web.read", NULL
};

static const char *g_kinds[] = {
    "sensor", "channel", "service", "network", "content", "exec", NULL
};

static char g_state_dir[CREG_PATH_MAX] = CREG_DEFAULT_STATE_DIR;
static char g_goal_dir[CREG_PATH_MAX]  = CREG_DEFAULT_GOAL_DIR;
static char g_core_sock[CREG_PATH_MAX] = CREG_DEFAULT_CORE_SOCK;

/* ---------- 小工具 ---------- */

static void die(const char *fmt, ...)
{
    va_list ap;
    va_start(ap, fmt);
    fprintf(stderr, "CREG_FAIL: ");
    vfprintf(stderr, fmt, ap);
    fputc('\n', stderr);
    va_end(ap);
    exit(1);
}

static long long now_epoch(void)
{
    return (long long)time(NULL);
}

/* 折为单行、去控制字符、截断 */
static void sanitize_one_line(const char *in, char *out, size_t cap, size_t max)
{
    size_t n = 0, i;
    if (cap == 0) return;
    out[0] = '\0';
    if (in == NULL) return;
    for (i = 0; in[i] != '\0' && n + 1u < cap && n < max; i++) {
        unsigned char c = (unsigned char)in[i];
        if (c == '\n' || c == '\r' || c == '\t') { out[n++] = ' '; continue; }
        if (c < 0x20 || c == 0x7f) continue;
        out[n++] = (char)c;
    }
    out[n] = '\0';
}

/* JSON 字符串转义（写入 jsonl 用） */
static void json_escape(const char *in, char *out, size_t cap)
{
    size_t n = 0, i;
    if (cap == 0) return;
    out[0] = '\0';
    if (in == NULL) return;
    for (i = 0; in[i] != '\0' && n + 7u < cap; i++) {
        unsigned char c = (unsigned char)in[i];
        if (c == '"' || c == '\\') { out[n++] = '\\'; out[n++] = (char)c; }
        else if (c == '\n') { memcpy(out + n, "\\n", 2u); n += 2u; }
        else if (c == '\r') { memcpy(out + n, "\\r", 2u); n += 2u; }
        else if (c == '\t') { memcpy(out + n, "\\t", 2u); n += 2u; }
        else if (c < 0x20) { n += (size_t)snprintf(out + n, cap - n, "\\u%04x", c); }
        else out[n++] = (char)c;
    }
    out[n] = '\0';
}

/* 从单行 JSON 取字符串字段（简化扫描器，cap.json 均为单行对象） */
static int json_get_str(const char *line, const char *key, char *out, size_t cap)
{
    char pat[CREG_NAME_MAX + 8u];
    const char *p, *q;
    size_t n = 0;
    if (line == NULL || key == NULL) return 0;
    snprintf(pat, sizeof(pat), "\"%s\":\"", key);
    p = strstr(line, pat);
    if (p == NULL) return 0;
    p += strlen(pat);
    if (cap == 0) return 0;
    for (q = p; *q != '\0' && *q != '"'; q++) {
        if (*q == '\\' && q[1] != '\0') q++;
        if (n + 1u >= cap) return 0;
        out[n++] = *q;
        if (*q == '\\' && q > p) { /* 保留转义原文 */ }
    }
    if (*q != '"') return 0;
    out[n] = '\0';
    return n > 0 || (q == p); /* 空串也算命中，但调用方按需判空 */
}

static int starts_with(const char *s, const char *pre)
{
    return strncmp(s, pre, strlen(pre)) == 0;
}

static int mkdir_p(const char *path)
{
    char tmp[CREG_PATH_MAX];
    char *p;
    snprintf(tmp, sizeof(tmp), "%s", path);
    for (p = tmp + 1; *p != '\0'; p++) {
        if (*p == '/') {
            *p = '\0';
            if (mkdir(tmp, 0755) != 0 && errno != EEXIST) return -1;
            *p = '/';
        }
    }
    if (mkdir(tmp, 0755) != 0 && errno != EEXIST) return -1;
    return 0;
}

static int append_line(const char *path, const char *line)
{
    FILE *f = fopen(path, "a");
    if (f == NULL) return -1;
    fputs(line, f);
    fputc('\n', f);
    if (fclose(f) != 0) return -1;
    return 0;
}

/* 递归删除 path 下的内容（仅允许删 state_dir 之下、不含 ".." 的路径） */
static int rm_rf_inner(const char *path)
{
    DIR *d;
    struct dirent *e;
    struct stat st;
    if (lstat(path, &st) != 0) return (errno == ENOENT) ? 0 : -1;
    if (S_ISDIR(st.st_mode)) {
        d = opendir(path);
        if (d == NULL) return -1;
        while ((e = readdir(d)) != NULL) {
            char sub[CREG_PATH_MAX];
            if (strcmp(e->d_name, ".") == 0 || strcmp(e->d_name, "..") == 0) continue;
            snprintf(sub, sizeof(sub), "%s/%s", path, e->d_name);
            if (rm_rf_inner(sub) != 0) { closedir(d); return -1; }
        }
        closedir(d);
        return rmdir(path);
    }
    return unlink(path);
}

static int rm_rf(const char *state_dir, const char *path)
{
    if (!starts_with(path, state_dir)) return -1;
    if (strstr(path, "..") != NULL) return -1;
    return rm_rf_inner(path);
}

static int file_exists(const char *path)
{
    struct stat st;
    return lstat(path, &st) == 0;
}

/* ---------- SHA-256（自包含，FIPS 180-4） ---------- */

typedef struct {
    uint32_t h[8];
    uint64_t len;
    unsigned char buf[64];
    size_t buflen;
} sha256_ctx;

static uint32_t ror32(uint32_t x, int r) { return (x >> r) | (x << (32 - r)); }

static void sha256_init(sha256_ctx *c)
{
    c->h[0] = 0x6a09e667u; c->h[1] = 0xbb67ae85u;
    c->h[2] = 0x3c6ef372u; c->h[3] = 0xa54ff53au;
    c->h[4] = 0x510e527fu; c->h[5] = 0x9b05688cu;
    c->h[6] = 0x1f83d9abu; c->h[7] = 0x5be0cd19u;
    c->len = 0;
    c->buflen = 0;
}

static void sha256_block(sha256_ctx *c, const unsigned char *p)
{
    static const uint32_t k[64] = {
        0x428a2f98u,0x71374491u,0xb5c0fbcfu,0xe9b5dba5u,0x3956c25bu,0x59f111f1u,
        0x923f82a4u,0xab1c5ed5u,0xd807aa98u,0x12835b01u,0x243185beu,0x550c7dc3u,
        0x72be5d74u,0x80deb1feu,0x9bdc06a7u,0xc19bf174u,0xe49b69c1u,0xefbe4786u,
        0x0fc19dc6u,0x240ca1ccu,0x2de92c6fu,0x4a7484aau,0x5cb0a9dcu,0x76f988dau,
        0x983e5152u,0xa831c66du,0xb00327c8u,0xbf597fc7u,0xc6e00bf3u,0xd5a79147u,
        0x06ca6351u,0x14292967u,0x27b70a85u,0x2e1b2138u,0x4d2c6dfcu,0x53380d13u,
        0x650a7354u,0x766a0abbu,0x81c2c92eu,0x92722c85u,0xa2bfe8a1u,0xa81a664bu,
        0xc24b8b70u,0xc76c51a3u,0xd192e819u,0xd6990624u,0xf40e3585u,0x106aa070u,
        0x19a4c116u,0x1e376c08u,0x2748774cu,0x34b0bcb5u,0x391c0cb3u,0x4ed8aa4au,
        0x5b9cca4fu,0x682e6ff3u,0x748f82eeu,0x78a5636fu,0x84c87814u,0x8cc70208u,
        0x90befffau,0xa4506cebu,0xbef9a3f7u,0xc67178f2u
    };
    uint32_t w[64], a, b, cc, d, e, f, g, h;
    int i;
    for (i = 0; i < 16; i++)
        w[i] = ((uint32_t)p[i*4] << 24) | ((uint32_t)p[i*4+1] << 16) |
               ((uint32_t)p[i*4+2] << 8) | (uint32_t)p[i*4+3];
    for (i = 16; i < 64; i++) {
        uint32_t s0 = ror32(w[i-15], 7) ^ ror32(w[i-15], 18) ^ (w[i-15] >> 3);
        uint32_t s1 = ror32(w[i-2], 17) ^ ror32(w[i-2], 19) ^ (w[i-2] >> 10);
        w[i] = w[i-16] + s0 + w[i-7] + s1;
    }
    a = c->h[0]; b = c->h[1]; cc = c->h[2]; d = c->h[3];
    e = c->h[4]; f = c->h[5]; g = c->h[6]; h = c->h[7];
    for (i = 0; i < 64; i++) {
        uint32_t t1 = h + (ror32(e,6) ^ ror32(e,11) ^ ror32(e,25)) + ((e & f) ^ (~e & g)) + k[i] + w[i];
        uint32_t t2 = (ror32(a,2) ^ ror32(a,13) ^ ror32(a,22)) + ((a & b) ^ (a & cc) ^ (b & cc));
        h = g; g = f; f = e; e = d + t1;
        d = cc; cc = b; b = a; a = t1 + t2;
    }
    c->h[0] += a; c->h[1] += b; c->h[2] += cc; c->h[3] += d;
    c->h[4] += e; c->h[5] += f; c->h[6] += g; c->h[7] += h;
}

static void sha256_update(sha256_ctx *c, const void *data, size_t n)
{
    const unsigned char *p = (const unsigned char *)data;
    c->len += (uint64_t)n;
    while (n > 0) {
        size_t take = 64u - c->buflen;
        if (take > n) take = n;
        memcpy(c->buf + c->buflen, p, take);
        c->buflen += take;
        p += take;
        n -= take;
        if (c->buflen == 64u) {
            sha256_block(c, c->buf);
            c->buflen = 0;
        }
    }
}

static void sha256_final(sha256_ctx *c, unsigned char out[32])
{
    uint64_t bits = c->len * 8u;
    unsigned char pad = 0x80;
    unsigned char z[8];
    int i;
    sha256_update(c, &pad, 1u);
    pad = 0x00;
    while (c->buflen != 56u) sha256_update(c, &pad, 1u);
    for (i = 0; i < 8; i++) z[i] = (unsigned char)(bits >> (56 - 8 * i));
    sha256_update(c, z, 8u); /* buflen 归零后无实际拷贝风险：update 会压块 */
    for (i = 0; i < 8; i++) {
        out[i*4]   = (unsigned char)(c->h[i] >> 24);
        out[i*4+1] = (unsigned char)(c->h[i] >> 16);
        out[i*4+2] = (unsigned char)(c->h[i] >> 8);
        out[i*4+3] = (unsigned char)(c->h[i]);
    }
}

static void hex_of32(const unsigned char d[32], char *hex /* 65 bytes */)
{
    static const char *hx = "0123456789abcdef";
    int i;
    for (i = 0; i < 32; i++) {
        hex[i*2]   = hx[d[i] >> 4];
        hex[i*2+1] = hx[d[i] & 15u];
    }
    hex[64] = '\0';
}

static int sha256_file(const char *path, char *hex /* 65 bytes */)
{
    FILE *f = fopen(path, "rb");
    sha256_ctx c;
    unsigned char buf[8192], d[32];
    size_t n;
    if (f == NULL) return -1;
    sha256_init(&c);
    while ((n = fread(buf, 1u, sizeof(buf), f)) > 0) sha256_update(&c, buf, n);
    if (ferror(f)) { fclose(f); return -1; }
    fclose(f);
    sha256_final(&c, d);
    hex_of32(d, hex);
    return 0;
}

/* ---------- ustar 解包（fail-closed） ---------- */

static int tar_octal(const char *field, size_t n, long long *out)
{
    long long v = 0;
    size_t i;
    int any = 0;
    for (i = 0; i < n; i++) {
        char ch = field[i];
        if (ch == '\0' || ch == ' ') { if (any) break; continue; }
        if (ch < '0' || ch > '7') return -1;
        v = v * 8 + (ch - '0');
        any = 1;
    }
    if (!any) return -1;
    *out = v;
    return 0;
}

static int safe_member_name(const char *name, const char *prefix)
{
    char full[CREG_PATH_MAX];
    const char *s;
    if (name[0] == '/' || prefix[0] == '/') return -1;
    if (name[0] == '\0') return -1;
    if (prefix[0] != '\0') snprintf(full, sizeof(full), "%s/%s", prefix, name);
    else snprintf(full, sizeof(full), "%s", name);
    /* 逐段拒绝 ".." 与 "."，拒绝结尾 '/' 后再判断目录 */
    s = full;
    while (*s != '\0') {
        const char *seg = s;
        size_t n = 0;
        while (s[n] != '\0' && s[n] != '/') n++;
        if (n == 2u && seg[0] == '.' && seg[1] == '.') return -1;
        s += n;
        if (*s == '/') s++;
    }
    return 0;
}

/* 把 tar 解包到 dest_dir；成功返回 0。任何可疑成员整体失败。 */
static int tar_extract(const char *tar_path, const char *dest_dir,
                       long long *files_out, long long *bytes_out)
{
    FILE *f = fopen(tar_path, "rb");
    long long files = 0, total = 0;
    if (f == NULL) return -1;
    for (;;) {
        unsigned char hdr[512];
        char name[101], prefix[156], typeflag;
        long long size, mode, i;
        size_t got = fread(hdr, 1u, 512u, f);
        if (got == 0u) break;                 /* EOF（无尾零块也可接受） */
        if (got != 512u) { fclose(f); return -1; }
        /* 全零块 = 结束 */
        {
            int allz = 1;
            for (i = 0; i < 512; i++) if (hdr[i] != 0) { allz = 0; break; }
            if (allz) break;
        }
        /* 校验和：chksum 字段按空格计 */
        {
            long long sum = 0, expect;
            for (i = 0; i < 512; i++)
                sum += (i >= 148 && i < 156) ? 0x20 : (long long)hdr[i];
            if (tar_octal((const char *)hdr + 148, 8, &expect) != 0 ||
                expect != sum) { fclose(f); return -1; }
        }
        memcpy(name, hdr + 0, 100u);   name[100] = '\0';
        memcpy(prefix, hdr + 345, 155u); prefix[155] = '\0';   /* prefix 槽位 156 含哨兵 */
        typeflag = (char)hdr[156];
        if (tar_octal((const char *)hdr + 124, 12, &size) != 0 || size < 0 ||
            size > (long long)CREG_TAR_MAX_BYTES) { fclose(f); return -1; }
        if (tar_octal((const char *)hdr + 100, 8, &mode) != 0 || mode < 0)
            mode = 0644;                      /* mode 解析失败按普通文件 */
        mode &= 0777;                          /* 剥 suid/sgid/sticky */
        if (safe_member_name(name, prefix) != 0) { fclose(f); return -1; }
        if (typeflag == '1' || typeflag == '2' || typeflag == '3' ||
            typeflag == '4' || typeflag == '6' || typeflag == '7') {
            fclose(f); return -1;             /* 链接/设备/其它：一律拒 */
        }
        if (typeflag != '0' && typeflag != '\0' && typeflag != '5') {
            fclose(f); return -1;
        }
        files++;
        if (files > CREG_TAR_MAX_FILES) { fclose(f); return -1; }
        if (typeflag == '5') {
            char p[CREG_PATH_MAX];
            if (prefix[0] != '\0') snprintf(p, sizeof(p), "%s/%s/%s", dest_dir, prefix, name);
            else snprintf(p, sizeof(p), "%s/%s", dest_dir, name);
            while (p[strlen(p) - 1u] == '/') p[strlen(p) - 1u] = '\0';
            if (mkdir_p(p) != 0) { fclose(f); return -1; }
        } else {
            char p[CREG_PATH_MAX];
            FILE *o;
            long long left = size;
            unsigned char buf[4096];
            if (prefix[0] != '\0') snprintf(p, sizeof(p), "%s/%s/%s", dest_dir, prefix, name);
            else snprintf(p, sizeof(p), "%s/%s", dest_dir, name);
            /* 建父目录 */
            {
                char dirpart[CREG_PATH_MAX];
                char *sl;
                snprintf(dirpart, sizeof(dirpart), "%s", p);
                sl = strrchr(dirpart, '/');
                if (sl != NULL) { *sl = '\0'; if (mkdir_p(dirpart) != 0) { fclose(f); return -1; } }
            }
            o = fopen(p, "wb");
            if (o == NULL) { fclose(f); return -1; }
            while (left > 0) {
                size_t take = (left > 4096) ? 4096u : (size_t)left;
                size_t rn = fread(buf, 1u, take, f);
                if (rn != take) { fclose(o); fclose(f); return -1; }
                if (fwrite(buf, 1u, rn, o) != rn) { fclose(o); fclose(f); return -1; }
                left -= (long long)rn;
            }
            if (fclose(o) != 0) { fclose(f); return -1; }
            chmod(p, (mode_t)mode);           /* 保留 rwx（执行位必须活着，bin 依赖它） */
            total += size;
            /* 跳过 512 对齐补零 */
            if (size % 512 != 0) {
                long long pad = 512 - (size % 512);
                if (fseek(f, pad, SEEK_CUR) != 0) { fclose(f); return -1; }
            }
            if (total > (long long)CREG_TAR_MAX_BYTES) { fclose(f); return -1; }
        }
    }
    fclose(f);
    *files_out = files;
    *bytes_out = total;
    return 0;
}

/* ---------- cap.json / CAPS.sha256 ---------- */

struct cap_meta {
    char name[CREG_NAME_MAX];
    char kind[32];
    char version[32];
    char detail[CREG_VALUE_MAX];
    char bin[CREG_NAME_MAX];
    char exec_prefix[CREG_PATH_MAX];
};

static int kind_valid(const char *k)
{
    int i;
    for (i = 0; g_kinds[i] != NULL; i++)
        if (strcmp(g_kinds[i], k) == 0) return 1;
    return 0;
}

static int name_valid(const char *n)
{
    size_t i, len = strlen(n);
    if (len == 0 || len >= CREG_NAME_MAX) return 0;
    if (n[0] == '.') return 0;
    if (!(n[0] >= 'a' && n[0] <= 'z') && !(n[0] >= '0' && n[0] <= '9')) return 0;
    for (i = 0; i < len; i++) {
        char c = n[i];
        if ((c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') ||
            c == '.' || c == '-' || c == '_') continue;
        return 0;
    }
    for (i = 0; g_builtin_caps[i] != NULL; i++)
        if (strcmp(n, g_builtin_caps[i]) == 0) return 0;
    return 1;
}

/* dir 内读取并校验 cap.json（不查目录名一致性，调用方负责） */
static int cap_meta_load(const char *dir, struct cap_meta *m)
{
    char path[CREG_PATH_MAX], line[CREG_LINE_MAX];
    FILE *f;
    snprintf(path, sizeof(path), "%s/cap.json", dir);
    f = fopen(path, "r");
    if (f == NULL) return -1;
    memset(m, 0, sizeof(*m));
    if (fgets(line, sizeof(line), f) == NULL) { fclose(f); return -1; }
    fclose(f);
    if (!json_get_str(line, "name", m->name, sizeof(m->name))) return -1;
    if (!json_get_str(line, "kind", m->kind, sizeof(m->kind))) return -1;
    if (!json_get_str(line, "version", m->version, sizeof(m->version))) return -1;
    (void)json_get_str(line, "detail", m->detail, sizeof(m->detail));
    (void)json_get_str(line, "bin", m->bin, sizeof(m->bin));
    (void)json_get_str(line, "exec_prefix", m->exec_prefix, sizeof(m->exec_prefix));
    if (!name_valid(m->name)) return -1;
    if (!kind_valid(m->kind)) return -1;
    if (m->version[0] == '\0') return -1;
    if (m->bin[0] != '\0') {
        snprintf(path, sizeof(path), "%s/%s", dir, m->bin);
        if (access(path, X_OK) != 0) return -1;
        if (strstr(m->bin, "..") != NULL || m->bin[0] == '/') return -1;
    }
    if (m->exec_prefix[0] != '\0' &&
        (m->exec_prefix[0] != '/' || strstr(m->exec_prefix, "..") != NULL)) return -1;
    return 0;
}

/* 校验 staging：CAPS.sha256 与目录内容双向一致 */
static int bundle_verify_files(const char *dir, char *err, size_t errcap)
{
    char path[CREG_PATH_MAX], line[CREG_LINE_MAX];
    FILE *f;
    struct covered { char rel[CREG_PATH_MAX]; } covered[CREG_TAR_MAX_FILES];
    int ncover = 0, i;
    snprintf(path, sizeof(path), "%s/CAPS.sha256", dir);
    f = fopen(path, "r");
    if (f == NULL) { snprintf(err, errcap, "CAPS.sha256 missing"); return -1; }
    while (fgets(line, sizeof(line), f) != NULL) {
        char hex[65], rel[CREG_PATH_MAX], full[CREG_PATH_MAX], actual[65];
        size_t ln = strlen(line);
        if (ln > 0 && line[ln-1] == '\n') line[ln-1] = '\0';
        if (line[0] == '\0') continue;
        if (sscanf(line, "%64s %511s", hex, rel) != 2 ||
            strlen(hex) != 64u || rel[0] == '/' || strstr(rel, "..") != NULL) {
            fclose(f); snprintf(err, errcap, "bad CAPS.sha256 line"); return -1;
        }
        snprintf(full, sizeof(full), "%s/%s", dir, rel);
        if (!file_exists(full)) {
            fclose(f); snprintf(err, errcap, "listed file missing: %s", rel); return -1;
        }
        if (sha256_file(full, actual) != 0 || strcmp(actual, hex) != 0) {
            fclose(f); snprintf(err, errcap, "sha mismatch: %s", rel); return -1;
        }
        if (ncover < CREG_TAR_MAX_FILES) snprintf(covered[ncover++].rel, CREG_PATH_MAX, "%s", rel);
    }
    fclose(f);
    /* 反向：目录内除 CAPS.sha256 外每个常规文件必须在清单中 */
    {
        DIR *d = opendir(dir);
        struct dirent *e;
        if (d == NULL) { snprintf(err, errcap, "opendir failed"); return -1; }
        while ((e = readdir(d)) != NULL) {
            char full[CREG_PATH_MAX];
            struct stat st;
            int found = 0;
            if (strcmp(e->d_name, ".") == 0 || strcmp(e->d_name, "..") == 0) continue;
            if (strcmp(e->d_name, "CAPS.sha256") == 0) continue;
            snprintf(full, sizeof(full), "%s/%s", dir, e->d_name);
            if (lstat(full, &st) != 0) continue;
            if (S_ISDIR(st.st_mode)) {
                DIR *d2 = opendir(full);
                struct dirent *e2;
                if (d2 == NULL) continue;
                while ((e2 = readdir(d2)) != NULL) {
                    char rel[CREG_PATH_MAX], f2[CREG_PATH_MAX];
                    struct stat st2;
                    int k;
                    if (strcmp(e2->d_name, ".") == 0 || strcmp(e2->d_name, "..") == 0) continue;
                    snprintf(rel, sizeof(rel), "%s/%s", e->d_name, e2->d_name);
                    snprintf(f2, sizeof(f2), "%s/%s", dir, rel);
                    if (lstat(f2, &st2) != 0 || !S_ISREG(st2.st_mode)) continue;
                    for (k = 0; k < ncover; k++)
                        if (strcmp(covered[k].rel, rel) == 0) { found = 1; break; }
                    if (!found) {
                        closedir(d2); closedir(d);
                        snprintf(err, errcap, "file not in CAPS.sha256: %s", rel);
                        return -1;
                    }
                    found = 0;
                }
                closedir(d2);
                continue;
            }
            if (!S_ISREG(st.st_mode)) {
                closedir(d);
                snprintf(err, errcap, "non-regular file: %s", e->d_name);
                return -1;
            }
            for (i = 0; i < ncover; i++)
                if (strcmp(covered[i].rel, e->d_name) == 0) { found = 1; break; }
            if (!found) {
                closedir(d);
                snprintf(err, errcap, "file not in CAPS.sha256: %s", e->d_name);
                return -1;
            }
        }
        closedir(d);
    }
    if (ncover == 0) { snprintf(err, errcap, "CAPS.sha256 empty"); return -1; }
    return 0;
}

/* ---------- 租约（与 aos-caps 同格式） ---------- */

struct lease {
    char cap[CREG_NAME_MAX];
    char rule[CREG_NAME_MAX];
    char actor[64];
    long long granted;
};

static int append_grant_line(const char *caps_dir, const char *line)
{
    char path[CREG_PATH_MAX];
    snprintf(path, sizeof(path), "%s/grants.jsonl", caps_dir);
    return append_line(path, line);
}

static int leases_load(const char *caps_dir, struct lease *arr, int max, int *n_out)
{
    char path[CREG_PATH_MAX], line[CREG_LINE_MAX];
    FILE *f;
    int n = 0;
    *n_out = 0;
    snprintf(path, sizeof(path), "%s/leases.jsonl", caps_dir);
    f = fopen(path, "r");
    if (f == NULL) return 0;
    while (fgets(line, sizeof(line), f) != NULL && n < max) {
        char *fields[16];
        int nf = 0;
        char *tok = strtok(line, "\t\n");
        while (tok != NULL && nf < 16) { fields[nf++] = tok; tok = strtok(NULL, "\t\n"); }
        if (nf != 8) continue;
        if (strcmp(fields[0], "cap") != 0 || strcmp(fields[2], "rule") != 0 ||
            strcmp(fields[4], "actor") != 0 || strcmp(fields[6], "granted") != 0) continue;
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
    char path[CREG_PATH_MAX], tmp[CREG_PATH_MAX];
    FILE *f;
    int i;
    snprintf(path, sizeof(path), "%s/leases.jsonl", caps_dir);
    snprintf(tmp, sizeof(tmp), "%s.tmp", path);
    f = fopen(tmp, "w");
    if (f == NULL) return -1;
    for (i = 0; i < n; i++)
        fprintf(f, "cap\t%s\trule\t%s\tactor\t%s\tgranted\t%lld\n",
                arr[i].cap, arr[i].rule, arr[i].actor, arr[i].granted);
    if (fclose(f) != 0) return -1;
    if (rename(tmp, path) != 0) return -1;
    return 0;
}

static long long grants_next_seq(const char *caps_dir)
{
    char path[CREG_PATH_MAX], line[CREG_LINE_MAX];
    FILE *f;
    long long maxseq = 0;
    snprintf(path, sizeof(path), "%s/grants.jsonl", caps_dir);
    f = fopen(path, "r");
    if (f != NULL) {
        while (fgets(line, sizeof(line), f) != NULL) {
            const char *p = strstr(line, "\"seq\":");
            if (p != NULL) {
                long long v = atoll(p + 6);
                if (v > maxseq) maxseq = v;
            }
        }
        fclose(f);
    }
    return maxseq + 1;
}

/* 释放某能力的全部租约；返回释放条数，-1 出错 */
static int auto_release_leases(const char *caps_dir, const char *cap, const char *reason)
{
    struct lease arr[CREG_LEASES_MAX];
    struct lease keep[CREG_LEASES_MAX];
    int n = 0, nk = 0, i, released = 0;
    long long seq = grants_next_seq(caps_dir);
    leases_load(caps_dir, arr, CREG_LEASES_MAX, &n);
    for (i = 0; i < n; i++) {
        if (strcmp(arr[i].cap, cap) == 0) {
            char line[CREG_LINE_MAX * 2];
            char ec[CREG_NAME_MAX * 2], er[CREG_NAME_MAX * 2], ea[64], ere[CREG_VALUE_MAX * 3];
            int j, rc = 0;
            for (j = i + 1; j < n; j++) if (strcmp(arr[j].cap, cap) == 0) rc++;
            json_escape(cap, ec, sizeof(ec));
            json_escape(arr[i].rule, er, sizeof(er));
            json_escape(arr[i].actor, ea, sizeof(ea));
            json_escape(reason, ere, sizeof(ere));
            snprintf(line, sizeof(line),
                     "{\"seq\":%lld,\"ts\":%lld,\"op\":\"auto-release\",\"cap\":\"%s\","
                     "\"rule\":\"%s\",\"actor\":\"%s\",\"reason\":\"%s\",\"refcount\":%d}",
                     seq++, now_epoch(), ec, er, ea, ere, rc);
            if (append_grant_line(caps_dir, line) != 0) return -1;
            released++;
        } else {
            keep[nk++] = arr[i];
        }
    }
    if (released > 0 && leases_save(caps_dir, keep, nk) != 0) return -1;
    return released;
}

/* ---------- 账本（WillPatch，与 aos-caps will_note 同协议） ---------- */

static int will_note(const char *actor, const char *path,
                     const char *new_value, const char *reason)
{
    int fd;
    struct sockaddr_un addr;
    struct timeval tv;
    char line[CREG_LINE_MAX * 2], val[CREG_VALUE_MAX + 1], rsn[CREG_VALUE_MAX + 1], act[64];
    char reqid[64], resp[512];
    ssize_t got = 0;
    static unsigned long seq = 0;
    char *bar;
    if (g_core_sock[0] == '\0') return 0;
    if (strlen(g_core_sock) >= sizeof(addr.sun_path)) return -1;
    sanitize_one_line(new_value, val, sizeof(val), CREG_VALUE_MAX);
    sanitize_one_line(reason, rsn, sizeof(rsn), CREG_VALUE_MAX);
    sanitize_one_line(actor, act, sizeof(act), 40u);
    if (val[0] == '\0') snprintf(val, sizeof(val), "-");
    if (rsn[0] == '\0') snprintf(rsn, sizeof(rsn), "creg");
    if (act[0] == '\0') snprintf(act, sizeof(act), "creg");
    seq++;
    snprintf(reqid, sizeof(reqid), "creg-%ld-%lu", (long)getpid(), seq);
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

/* ---------- 路径组装 ---------- */

static void path_enabled(char *out, size_t cap, const char *name)  { snprintf(out, cap, "%s/caps.d/%s", g_state_dir, name); }
static void path_disabled(char *out, size_t cap, const char *name) { snprintf(out, cap, "%s/caps.d/.disabled/%s", g_state_dir, name); }
static void path_staging_root(char *out, size_t cap) { snprintf(out, cap, "%s/caps.d/.staging", g_state_dir); }
static void path_goal_caps(char *out, size_t cap) { snprintf(out, cap, "%s/caps", g_goal_dir); }

/* ---------- 命令 ---------- */

static const char *opt_reason(int argc, char **argv)
{
    int i;
    for (i = 0; i < argc - 1; i++)
        if (strcmp(argv[i], "--reason") == 0) return argv[i + 1];
    return "creg";
}

static const char *opt_actor(int argc, char **argv)
{
    int i;
    for (i = 0; i < argc - 1; i++)
        if (strcmp(argv[i], "--actor") == 0) return argv[i + 1];
    return "creg";
}

static void ledger_event(const char *event, const char *summary,
                         const char *reason, const char *actor, int must)
{
    char path[CREG_VALUE_MAX + 32];
    snprintf(path, sizeof(path), "cap.registry.%s", event);
    if (will_note(actor, path, summary, reason) != 0 && must)
        die("账本写入失败（core socket 无响应）：cap.registry.%s", event);
}

static int cmd_install(int argc, char **argv)
{
    const char *tar = NULL, *reason, *actor;
    char staging[CREG_PATH_MAX], staging_cap[CREG_PATH_MAX], old[CREG_PATH_MAX];
    char enp[CREG_PATH_MAX], disp[CREG_PATH_MAX];
    char err[CREG_LINE_MAX] = "";
    struct cap_meta m;
    char hex[65];
    char summary[CREG_VALUE_MAX];
    long long files = 0, bytes = 0;
    int i;
    for (i = 0; i < argc; i++)
        if (strcmp(argv[i], "install") == 0 && i + 1 < argc) { tar = argv[i + 1]; break; }
    if (tar == NULL) die("usage: aos-creg install <inbox.tar> [--reason R]");
    reason = opt_reason(argc, argv);
    actor = opt_actor(argc, argv);
    if (!file_exists(tar)) die("install 源不存在: %s", tar);
    path_staging_root(staging, sizeof(staging));
    if (mkdir_p(staging) != 0) die("cannot create %s", staging);

    /* 事务 staging：先解包到 .staging/install.<pid>，校验全过才原子换名 */
    snprintf(staging_cap, sizeof(staging_cap), "%s/install.%ld", staging, (long)getpid());
    rm_rf(g_state_dir, staging_cap);
    if (mkdir_p(staging_cap) != 0) die("cannot create staging dir");
    if (tar_extract(tar, staging_cap, &files, &bytes) != 0) {
        rm_rf(g_state_dir, staging_cap);
        snprintf(summary, sizeof(summary), "name=- tar-rejected files=%lld", files);
        ledger_event("install-fail", summary, "tar unsafe or malformed", actor, 0);
        die("tar 解包失败（可疑成员/超限/校验和错）");
    }
    if (cap_meta_load(staging_cap, &m) != 0) {
        rm_rf(g_state_dir, staging_cap);
        snprintf(summary, sizeof(summary), "name=- cap.json invalid");
        ledger_event("install-fail", summary, "cap.json invalid or name/kind rejected", actor, 0);
        die("cap.json 无效（缺字段/名字非法/kind 非法/bin 不可执行）");
    }
    if (strcmp(m.name, ".") == 0 || strcmp(m.name, "..") == 0 ||
        strcmp(m.name, ".disabled") == 0 || strcmp(m.name, ".staging") == 0) {
        rm_rf(g_state_dir, staging_cap);
        die("能力名非法");
    }
    if (bundle_verify_files(staging_cap, err, sizeof(err)) != 0) {
        rm_rf(g_state_dir, staging_cap);
        snprintf(summary, sizeof(summary), "name=%s version=%s", m.name, m.version);
        ledger_event("install-fail", summary, err, actor, 0);
        die("CAPS.sha256 校验失败: %s", err);
    }
    /* sha 摘要（cap.json 为代表产物） */
    {
        char cj[CREG_PATH_MAX];
        snprintf(cj, sizeof(cj), "%s/cap.json", staging_cap);
        if (sha256_file(cj, hex) != 0) die("cap.json sha 计算失败");
    }
    /* 同名旧状态处理：备份到 .staging/.old-<ts> 再覆盖 */
    snprintf(enp, sizeof(enp), "%s/caps.d/%s", g_state_dir, m.name);
    snprintf(disp, sizeof(disp), "%s/caps.d/.disabled/%s", g_state_dir, m.name);
    snprintf(old, sizeof(old), "%s/.old-%lld", staging, now_epoch());
    if (file_exists(enp)) {
        if (rename(enp, old) != 0) die("cannot backup old enabled dir");
    } else if (file_exists(disp)) {
        if (rename(disp, old) != 0) die("cannot backup old disabled dir");
    }
    if (rename(staging_cap, enp) != 0) die("atomic rename staging→caps.d failed");
    /* 启用即可用：discover 立即可见（available=1） */
    snprintf(summary, sizeof(summary), "name=%s version=%s kind=%s sha=%.16s files=%lld",
             m.name, m.version, m.kind, hex, files);
    ledger_event("installed", summary, reason, actor, 1);
    printf("CREG_INSTALL_OK name=%s version=%s kind=%s files=%lld bytes=%lld sha=%.16s\n",
           m.name, m.version, m.kind, files, bytes, hex);
    return 0;
}

static int cmd_lifecycle(int argc, char **argv, const char *verb)
{
    const char *cap = NULL, *reason, *actor;
    char enp[CREG_PATH_MAX], disp[CREG_PATH_MAX], capsd[CREG_PATH_MAX];
    struct cap_meta m;
    char summary[CREG_VALUE_MAX], hex[65], cj[CREG_PATH_MAX];
    int i, released = 0;
    for (i = 0; i < argc; i++)
        if (strcmp(argv[i], verb) == 0 && i + 1 < argc) { cap = argv[i + 1]; break; }
    if (cap == NULL) die("usage: aos-creg %s <cap> [--reason R]", verb);
    reason = opt_reason(argc, argv);
    actor = opt_actor(argc, argv);
    if (!name_valid(cap)) die("能力名非法: %s", cap);
    path_goal_caps(capsd, sizeof(capsd));
    path_enabled(enp, sizeof(enp), cap);
    path_disabled(disp, sizeof(disp), cap);

    if (strcmp(verb, "enable") == 0) {
        if (!file_exists(disp)) die("不存在 disabled 状态的能力: %s", cap);
        if (cap_meta_load(disp, &m) != 0) die("cap.json 无效（disabled 目录）");
        if (bundle_verify_files(disp, summary, sizeof(summary)) != 0)
            die("产物校验失败，拒绝 enable: %s", summary);
        if (rename(disp, enp) != 0) die("rename 失败");
        snprintf(cj, sizeof(cj), "%s/cap.json", enp);
        (void)sha256_file(cj, hex);
        snprintf(summary, sizeof(summary), "name=%s version=%s", m.name, m.version);
        ledger_event("enabled", summary, reason, actor, 1);
        printf("CREG_ENABLE_OK name=%s version=%s\n", m.name, m.version);
        if (m.exec_prefix[0] != '\0')
            printf("CREG_EXEC_HINT exec_prefix 未自动放行，需在 goald policy.conf 追加: %s\n",
                   m.exec_prefix);
        return 0;
    }
    if (strcmp(verb, "disable") == 0) {
        if (!file_exists(enp)) die("不存在 enabled 状态的能力: %s", cap);
        if (cap_meta_load(enp, &m) != 0) die("cap.json 无效（enabled 目录）");
        released = auto_release_leases(capsd, cap, "cap-disabled");
        if (released < 0) die("租约自动释放失败（fail-closed）");
        if (rename(enp, disp) != 0) die("rename 失败");
        snprintf(summary, sizeof(summary), "name=%s released=%d", m.name, released);
        ledger_event("disabled", summary, reason, actor, 1);
        printf("CREG_DISABLE_OK name=%s released=%d\n", m.name, released);
        return 0;
    }
    /* remove */
    if (file_exists(enp)) {
        if (cap_meta_load(enp, &m) != 0) memset(&m, 0, sizeof(m));
        released = auto_release_leases(capsd, cap, "cap-removed");
        if (released < 0) die("租约自动释放失败（fail-closed）");
        if (rm_rf(g_state_dir, enp) != 0) die("删除失败");
    } else if (file_exists(disp)) {
        if (cap_meta_load(disp, &m) != 0) memset(&m, 0, sizeof(m));
        released = 0;
        if (rm_rf(g_state_dir, disp) != 0) die("删除失败");
    } else {
        die("能力不存在: %s", cap);
    }
    snprintf(summary, sizeof(summary), "name=%s version=%s released=%d",
             (m.name[0] != '\0') ? m.name : cap, m.version, released);
    ledger_event("removed", summary, reason, actor, 1);
    printf("CREG_REMOVE_OK name=%s released=%d\n", cap, released);
    return 0;
}

static int cmd_list(void)
{
    char capsd[CREG_PATH_MAX], disd[CREG_PATH_MAX];
    DIR *d;
    struct dirent *e;
    int ne = 0, nd = 0;
    path_enabled(capsd, sizeof(capsd), "");
    capsd[strlen(capsd) - 1u] = '\0';   /* 去掉尾部 '/' */
    path_disabled(disd, sizeof(disd), "");
    disd[strlen(disd) - 1u] = '\0';
    d = opendir(capsd);
    if (d != NULL) {
        while ((e = readdir(d)) != NULL) {
            char p[CREG_PATH_MAX], cj[CREG_PATH_MAX], hex[65];
            struct cap_meta m;
            if (e->d_name[0] == '.') continue;
            snprintf(p, sizeof(p), "%s/%s", capsd, e->d_name);
            if (!file_exists(p)) continue;
            snprintf(cj, sizeof(cj), "%s/cap.json", p);
            if (sha256_file(cj, hex) != 0) snprintf(hex, sizeof(hex), "-");
            if (cap_meta_load(p, &m) != 0) {
                printf("CREG_LIST state=enabled name=%s version=- kind=- sha=%.16s INVALID\n",
                       e->d_name, hex);
            } else {
                printf("CREG_LIST state=enabled name=%s version=%s kind=%s sha=%.16s\n",
                       m.name, m.version, m.kind, hex);
            }
            ne++;
        }
        closedir(d);
    }
    d = opendir(disd);
    if (d != NULL) {
        while ((e = readdir(d)) != NULL) {
            char p[CREG_PATH_MAX];
            struct cap_meta m;
            if (e->d_name[0] == '.') continue;
            snprintf(p, sizeof(p), "%s/%s", disd, e->d_name);
            if (!file_exists(p)) continue;
            if (cap_meta_load(p, &m) != 0)
                printf("CREG_LIST state=disabled name=%s version=- kind=- INVALID\n", e->d_name);
            else
                printf("CREG_LIST state=disabled name=%s version=%s kind=%s\n",
                       m.name, m.version, m.kind);
            nd++;
        }
        closedir(d);
    }
    printf("CREG_LIST_SUMMARY enabled=%d disabled=%d\n", ne, nd);
    return 0;
}

static int cmd_verify(int argc, char **argv)
{
    const char *only = NULL;
    char capsd[CREG_PATH_MAX], goalcaps[CREG_PATH_MAX];
    DIR *d;
    struct dirent *e;
    int checked = 0, failed = 0;
    int i;
    for (i = 0; i < argc; i++)
        if (strcmp(argv[i], "verify") == 0 && i + 1 < argc) { only = argv[i + 1]; break; }
    path_enabled(capsd, sizeof(capsd), "");
    capsd[strlen(capsd) - 1u] = '\0';
    path_goal_caps(goalcaps, sizeof(goalcaps));
    d = opendir(capsd);
    if (d == NULL) { printf("CREG_VERIFY_SUMMARY checked=0 failed=0\n"); return 0; }
    while ((e = readdir(d)) != NULL) {
        char p[CREG_PATH_MAX], cj[CREG_PATH_MAX], err[CREG_LINE_MAX] = "";
        struct cap_meta m;
        FILE *mf;
        char mline[CREG_LINE_MAX];
        int manifest_ok = 0;
        if (e->d_name[0] == '.') continue;
        if (only != NULL && strcmp(e->d_name, only) != 0) continue;
        snprintf(p, sizeof(p), "%s/%s", capsd, e->d_name);
        if (!file_exists(p)) continue;
        checked++;
        if (cap_meta_load(p, &m) != 0) {
            printf("CREG_VERIFY name=%s ok=0 reason=cap.json-invalid\n", e->d_name);
            failed++;
            continue;
        }
        if (bundle_verify_files(p, err, sizeof(err)) != 0) {
            printf("CREG_VERIFY name=%s ok=0 reason=%s\n", m.name, err);
            failed++;
            continue;
        }
        /* 第三层：运行时 manifest（available 必须为 1，detail 须含版本） */
        snprintf(cj, sizeof(cj), "%s/manifest.jsonl", goalcaps);
        mf = fopen(cj, "r");
        if (mf != NULL) {
            while (fgets(mline, sizeof(mline), mf) != NULL) {
                char mn[CREG_NAME_MAX];
                if (!json_get_str(mline, "name", mn, sizeof(mn))) continue;
                if (strcmp(mn, m.name) != 0) continue;
                if (strstr(mline, "\"available\":1") != NULL &&
                    strstr(mline, m.version) != NULL) manifest_ok = 1;
                break;
            }
            fclose(mf);
        }
        if (!manifest_ok) {
            printf("CREG_VERIFY name=%s ok=0 reason=manifest-mismatch（先跑 aos-caps discover）\n",
                   m.name);
            failed++;
            continue;
        }
        printf("CREG_VERIFY name=%s ok=1 layers=3 version=%s\n", m.name, m.version);
    }
    closedir(d);
    printf("CREG_VERIFY_SUMMARY checked=%d failed=%d\n", checked, failed);
    return failed > 0 ? 2 : 0;
}

/* ---------- main ---------- */

static void usage(void)
{
    fprintf(stderr,
        "usage: aos-creg [--state-dir DIR] [--goal-dir DIR] [--core-sock PATH]\n"
        "                install <inbox.tar> [--reason R] [--actor A]\n"
        "                enable|disable|remove <cap> [--reason R]\n"
        "                list\n"
        "                verify [cap]\n");
    exit(1);
}

int main(int argc, char **argv)
{
    int i = 1;
    const char *verb;
    for (; i < argc; i++) {
        if (strcmp(argv[i], "--state-dir") == 0 && i + 1 < argc) {
            snprintf(g_state_dir, sizeof(g_state_dir), "%s", argv[++i]);
        } else if (strcmp(argv[i], "--goal-dir") == 0 && i + 1 < argc) {
            snprintf(g_goal_dir, sizeof(g_goal_dir), "%s", argv[++i]);
        } else if (strcmp(argv[i], "--core-sock") == 0 && i + 1 < argc) {
            snprintf(g_core_sock, sizeof(g_core_sock), "%s", argv[++i]);
        } else if (strcmp(argv[i], "--core-sock") == 0) {
            g_core_sock[0] = '\0';  /* 显式空 = 不写账本（单测用） */
        } else {
            break;
        }
    }
    if (i >= argc) usage();
    verb = argv[i];
    if (mkdir_p(g_state_dir) != 0) die("cannot create state dir %s", g_state_dir);
    {
        char p[CREG_PATH_MAX];
        snprintf(p, sizeof(p), "%s/caps.d/.disabled", g_state_dir);
        if (mkdir_p(p) != 0) die("cannot create disabled dir");
        snprintf(p, sizeof(p), "%s/caps.d/.staging", g_state_dir);
        if (mkdir_p(p) != 0) die("cannot create staging dir");
    }
    if (strcmp(verb, "install") == 0) return cmd_install(argc - i, argv + i);
    if (strcmp(verb, "enable") == 0)  return cmd_lifecycle(argc - i, argv + i, "enable");
    if (strcmp(verb, "disable") == 0) return cmd_lifecycle(argc - i, argv + i, "disable");
    if (strcmp(verb, "remove") == 0)  return cmd_lifecycle(argc - i, argv + i, "remove");
    if (strcmp(verb, "list") == 0)    return cmd_list();
    if (strcmp(verb, "verify") == 0)  return cmd_verify(argc - i, argv + i);
    usage();
    return 1;
}
