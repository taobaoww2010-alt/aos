/*
 * aos-body-bridge —— 身体遥测桥（严格链 GCC 15.2.0 纯 libc）
 *
 * 从 stdin 读取身体固件输出的遥测帧（UART / 管道）：
 *   AOS_BODY telemetry temp_c=36 hum_pct=58 sample=3 body=esp32c3-01 core=abi1
 * 校验字段范围后原子写入 --out 目录（默认 /run/aos/body）：
 *   temp_c  hum_pct  sample  body  last_report
 * aos-goald 的 body_temp_c / body_hum_pct 传感器读取这些文件，并以文件 mtime
 * 判断遥测是否新鲜（超过 120s 视为传感器不可用，不触发规则）。
 *
 * 用法：aos-body-bridge [--out DIR]
 */
#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

#define BRIDGE_DEFAULT_OUT "/run/aos/body"
#define BRIDGE_LINE_CAP 512

static int mkdir_p(const char *path)
{
    char tmp[512];
    size_t len;
    if (path == NULL || path[0] == '\0') return -1;
    len = strlen(path);
    if (len >= sizeof(tmp)) return -1;
    memcpy(tmp, path, len + 1u);
    while (len > 1u && tmp[len - 1u] == '/') tmp[--len] = '\0';
    for (char *p = tmp + 1; *p != '\0'; p++) {
        if (*p == '/') {
            *p = '\0';
            if (mkdir(tmp, 0755) != 0 && errno != EEXIST) return -1;
            *p = '/';
        }
    }
    if (mkdir(tmp, 0755) != 0 && errno != EEXIST) return -1;
    return 0;
}

static int write_atomic(const char *dir, const char *name, const char *text)
{
    char tmp[512], dst[512];
    FILE *f = NULL;
    if (snprintf(tmp, sizeof(tmp), "%s/.%s.tmp", dir, name) >= (int)sizeof(tmp)) {
        return -1;
    }
    if (snprintf(dst, sizeof(dst), "%s/%s", dir, name) >= (int)sizeof(dst)) {
        return -1;
    }
    f = fopen(tmp, "w");
    if (f == NULL) return -1;
    if (fputs(text, f) == EOF || fclose(f) != 0) {
        (void)unlink(tmp);
        return -1;
    }
    if (rename(tmp, dst) != 0) {
        (void)unlink(tmp);
        return -1;
    }
    return 0;
}

/* 在空格分隔的帧里找 key=value，返回值指针（指向 value）；找不到返回 NULL */
static const char *find_kv(const char *line, const char *key)
{
    size_t klen = strlen(key);
    const char *p = line;
    while ((p = strstr(p, key)) != NULL) {
        int at_start = (p == line) || (p[-1] == ' ');
        if (at_start && p[klen] == '=') {
            return p + klen + 1u;
        }
        p += klen;
    }
    return NULL;
}

static int parse_int_field(const char *line, const char *key, int *out)
{
    const char *v = find_kv(line, key);
    char *end = NULL;
    long value = 0;
    if (v == NULL) return -1;
    value = strtol(v, &end, 10);
    if (end == v) return -1;
    if (*end != '\0' && *end != ' ' && *end != '\n' && *end != '\r') return -1;
    *out = (int)value;
    return 0;
}

int main(int argc, char **argv)
{
    const char *out_dir = BRIDGE_DEFAULT_OUT;
    char line[BRIDGE_LINE_CAP];
    unsigned long good = 0u, bad = 0u;
    int i;

    for (i = 1; i < argc; i++) {
        if (strcmp(argv[i], "--out") == 0 && i + 1 < argc) {
            out_dir = argv[++i];
        } else if (strcmp(argv[i], "--help") == 0) {
            printf("aos-body-bridge [--out DIR]\n");
            return 0;
        }
    }
    if (mkdir_p(out_dir) != 0) {
        fprintf(stderr, "BRIDGE_FAIL: cannot mkdir %s\n", out_dir);
        return 1;
    }
    fprintf(stderr, "BRIDGE_READY out=%s\n", out_dir);

    while (fgets(line, (int)sizeof(line), stdin) != NULL) {
        int temp = 0, hum = 0, sample = 0;
        const char *body = NULL;
        char body_clean[64];
        char num[32];
        size_t blen = 0;
        time_t now = 0;
        char tmp[64];

        if (strncmp(line, "AOS_BODY telemetry ", 19) != 0) {
            continue;
        }
        if (parse_int_field(line, "temp_c", &temp) != 0 ||
            parse_int_field(line, "hum_pct", &hum) != 0 ||
            parse_int_field(line, "sample", &sample) != 0) {
            bad++;
            fprintf(stderr, "BRIDGE_BAD: missing temp_c/hum_pct/sample\n");
            continue;
        }
        if (temp < -40 || temp > 125 || hum < 0 || hum > 100 || sample <= 0) {
            bad++;
            fprintf(stderr, "BRIDGE_BAD: out of range temp=%d hum=%d sample=%d\n",
                    temp, hum, sample);
            continue;
        }
        body = find_kv(line, "body");
        if (body == NULL) {
            bad++;
            fprintf(stderr, "BRIDGE_BAD: missing body\n");
            continue;
        }
        while (body[blen] != '\0' && body[blen] != ' ' && body[blen] != '\n' &&
               body[blen] != '\r' && blen + 1u < sizeof(body_clean)) {
            body_clean[blen] = body[blen];
            blen++;
        }
        body_clean[blen] = '\0';
        if (blen == 0u) {
            bad++;
            continue;
        }
        for (size_t k = 0; k < blen; k++) {
            char c = body_clean[k];
            int ok = (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
                     (c >= '0' && c <= '9') || c == '-' || c == '_' || c == '.';
            if (!ok) {
                body_clean[0] = '\0';
                break;
            }
        }
        if (body_clean[0] == '\0') {
            bad++;
            continue;
        }

        snprintf(num, sizeof(num), "%d\n", temp);
        if (write_atomic(out_dir, "temp_c", num) != 0) goto io_fail;
        snprintf(num, sizeof(num), "%d\n", hum);
        if (write_atomic(out_dir, "hum_pct", num) != 0) goto io_fail;
        snprintf(num, sizeof(num), "%d\n", sample);
        if (write_atomic(out_dir, "sample", num) != 0) goto io_fail;
        snprintf(num, sizeof(num), "%s\n", body_clean);
        if (write_atomic(out_dir, "body", num) != 0) goto io_fail;
        now = time(NULL);
        snprintf(tmp, sizeof(tmp), "%lld\n", (long long)now);
        if (write_atomic(out_dir, "last_report", tmp) != 0) goto io_fail;
        good++;
        continue;
io_fail:
        fprintf(stderr, "BRIDGE_FAIL: write %s failed\n", out_dir);
        return 1;
    }
    fprintf(stderr, "BRIDGE_EOF good=%lu bad=%lu\n", good, bad);
    return 0;
}
