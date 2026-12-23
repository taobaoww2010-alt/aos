/*
 * AOS P7 tools: ledger verification, self-export/import migration and a
 * minimal protocol ping probe.  These are host/VM utilities, not the core:
 * they may use full libc.  They consume exactly the bytes produced by
 * aos_core.c so schema/generation/hash-chain checks are independent of the
 * daemon process.
 *
 *   aos-tools ledger-verify <state-dir>
 *   aos-tools export          <state-dir> <bundle>
 *   aos-tools import          <bundle> <state-dir>
 *   aos-tools ping            <socket-path>
 *   aos-tools willget         <socket-path>
 *   aos-tools willpatch       <socket-path> <reqid> <actor> <path> <new> <reason>
 *
 * Ledger hash rule (shared with aos_core.c): a row's `hash` is FNV-1a over
 * the exact row text with its 16 `hash` hex characters replaced by zeros.
 * `prev_hash` of row N equals `hash` of row N-1 (genesis = 16 zeros).
 */

#include "aos_port.h"

#include <errno.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <sys/un.h>
#include <unistd.h>

#define TOOLS_HASH_HEX 16u
#define TOOLS_LINE 8192u
#define GENESIS_HASH "0000000000000000"

static uint64_t fnv1a(const char *data, size_t len)
{
    uint64_t h = 1469598103934665603ULL;
    size_t i = 0u;
    for (i = 0u; i < len; i++) {
        h ^= (uint64_t)(unsigned char)data[i];
        h *= 1099511628211ULL;
    }
    return h;
}

static void hex_of(uint64_t value, char out[17])
{
    static const char d[] = "0123456789abcdef";
    int i = 0;
    for (i = 0; i < 8; i++) {
        unsigned char byte = (unsigned char)((value >> (56 - 8 * i)) & 0xffu);
        out[i * 2] = d[byte >> 4];
        out[i * 2 + 1] = d[byte & 0x0fu];
    }
    out[16] = '\0';
}

static char *read_all(const char *path, size_t *out_len)
{
    FILE *f = fopen(path, "rb");
    char *buf = NULL;
    size_t cap = 0u;
    size_t len = 0u;
    if (f == NULL) {
        return NULL;
    }
    for (;;) {
        size_t n = 0u;
        if (len + 65537u > cap) {
            char *next = NULL;
            cap = cap == 0u ? 131072u : cap * 2u;
            next = (char *)realloc(buf, cap);
            if (next == NULL) {
                free(buf);
                fclose(f);
                return NULL;
            }
            buf = next;
        }
        n = fread(buf + len, 1u, 65536u, f);
        len += n;
        if (n < 65536u) {
            break;
        }
    }
    fclose(f);
    if (buf == NULL) {
        buf = (char *)malloc(2u);
    }
    if (buf != NULL) {
        buf[len] = '\0';
    }
    *out_len = len;
    return buf;
}

static int field_string(const char *line, const char *key, char *out, size_t outsz)
{
    char needle[96];
    const char *at = NULL;
    const char *p = NULL;
    size_t n = 0u;
    snprintf(needle, sizeof(needle), "\"%s\":\"", key);
    at = strstr(line, needle);
    if (at == NULL) {
        return 0;
    }
    p = at + strlen(needle);
    while (*p != '\0' && *p != '"' && n + 1u < outsz) {
        out[n++] = *p++;
    }
    out[n] = '\0';
    return *p == '"';
}

static long long field_number(const char *line, const char *key)
{
    char needle[96];
    const char *at = NULL;
    snprintf(needle, sizeof(needle), "\"%s\":", key);
    at = strstr(line, needle);
    if (at == NULL) {
        return -1;
    }
    return strtoll(at + strlen(needle), NULL, 10);
}

/* Return 1 on success; write the recomputed hash into `computed`. */
static int verify_line_hash(const char *line, char computed[17])
{
    char canonical[TOOLS_LINE * 2u];
    const char *at = NULL;
    if (strlen(line) >= sizeof(canonical)) {
        return 0;
    }
    memcpy(canonical, line, strlen(line) + 1u);
    at = strstr(canonical, "\"hash\":\"");
    if (at == NULL) {
        return 0;
    }
    at += strlen("\"hash\":\"");
    if (strlen(at) < TOOLS_HASH_HEX) {
        return 0;
    }
    memset((char *)at, '0', TOOLS_HASH_HEX);
    hex_of(fnv1a(canonical, strlen(canonical)), computed);
    return 1;
}

static int fail(const char *fmt, ...)
{
    va_list ap;
    va_start(ap, fmt);
    fputs("LEDGER_VERIFY_FAIL ", stderr);
    vfprintf(stderr, fmt, ap);
    fputc('\n', stderr);
    va_end(ap);
    return 1;
}

static int cmd_ledger_verify(const char *state_dir)
{
    char path[1024];
    size_t len = 0u;
    char *data = NULL;
    char *cursor = NULL;
    uint64_t expected_gen = 1u;
    char prev[TOOLS_HASH_HEX + 1u];
    int entries = 0;

    snprintf(path, sizeof(path), "%s/will.jsonl", state_dir);
    data = read_all(path, &len);
    if (data == NULL) {
        return fail("missing %s", path);
    }
    memcpy(prev, GENESIS_HASH, sizeof(prev));
    cursor = data;
    while (*cursor != '\0') {
        char line[TOOLS_LINE];
        char *nl = strchr(cursor, '\n');
        size_t n = (nl != NULL) ? (size_t)(nl - cursor) : strlen(cursor);
        char parsed_hash[TOOLS_HASH_HEX + 1u];
        char parsed_prev[TOOLS_HASH_HEX + 1u];
        char tskind[16];
        char body_id[128];
        char computed[17];
        long long gen = -1;
        long long ts = -1;
        long long schema = -1;

        if (n >= sizeof(line)) {
            n = sizeof(line) - 1u;
        }
        memcpy(line, cursor, n);
        line[n] = '\0';
        cursor = (nl != NULL) ? nl + 1 : cursor + n;
        if (n == 0u) {
            continue;
        }
        entries++;

        schema = field_number(line, "schema_version");
        gen = field_number(line, "generation");
        ts = field_number(line, "ts");
        if (!field_string(line, "ts_kind", tskind, sizeof(tskind)) ||
            !field_string(line, "hash", parsed_hash, sizeof(parsed_hash)) ||
            !field_string(line, "prev_hash", parsed_prev, sizeof(parsed_prev)) ||
            !field_string(line, "body_id", body_id, sizeof(body_id)) ||
            ts < 0) {
            int rc = fail("row %d missing v2 field: %s", entries, line);
            free(data);
            return rc;
        }
        if (schema != 2) {
            int rc = fail("row %d schema_version=%lld (want 2)", entries, schema);
            free(data);
            return rc;
        }
        if (gen < 0 || (uint64_t)gen != expected_gen) {
            int rc = fail("row %d generation=%lld expected=%llu",
                          entries, gen, (unsigned long long)expected_gen);
            free(data);
            return rc;
        }
        if (strlen(parsed_hash) != TOOLS_HASH_HEX ||
            strlen(parsed_prev) != TOOLS_HASH_HEX ||
            strcmp(parsed_prev, prev) != 0) {
            int rc = fail("row %d prev_hash=%s expected=%s", entries, parsed_prev, prev);
            free(data);
            return rc;
        }
        if (strcmp(tskind, "rel") == 0 && ts != 0) {
            int rc = fail("row %d ts_kind=rel but ts=%lld", entries, ts);
            free(data);
            return rc;
        }
        if (strcmp(tskind, "abs") == 0 && ts <= 0) {
            int rc = fail("row %d ts_kind=abs but ts=%lld", entries, ts);
            free(data);
            return rc;
        }
        if (strcmp(tskind, "rel") != 0 && strcmp(tskind, "abs") != 0) {
            int rc = fail("row %d bad ts_kind=%s", entries, tskind);
            free(data);
            return rc;
        }
        if (body_id[0] == '\0') {
            int rc = fail("row %d body_id empty", entries);
            free(data);
            return rc;
        }
        if (!verify_line_hash(line, computed) || strcmp(parsed_hash, computed) != 0) {
            int rc = fail("row %d hash=%s computed=%s", entries, parsed_hash, computed);
            free(data);
            return rc;
        }
        memcpy(prev, parsed_hash, sizeof(prev));
        expected_gen++;
    }
    free(data);
    printf("LEDGER_VERIFY_PASS entries=%d\n", entries);
    return 0;
}

static int cmd_export(const char *state_dir, const char *bundle)
{
    char ledger_path[1024];
    char state_path[1024];
    size_t llen = 0u;
    size_t slen = 0u;
    char *ledger = NULL;
    char *state = NULL;
    FILE *out = NULL;
    char theme[AOS_VALUE_MAX];
    char body[AOS_LINE_MAX * 8u];
    size_t body_len = 0u;
    char *cursor = NULL;
    int entries = 0;

    snprintf(ledger_path, sizeof(ledger_path), "%s/will.jsonl", state_dir);
    snprintf(state_path, sizeof(state_path), "%s/state.toml", state_dir);
    ledger = read_all(ledger_path, &llen);
    state = read_all(state_path, &slen);
    if (ledger == NULL || state == NULL) {
        fprintf(stderr, "EXPORT_FAIL missing or unreadable state files\n");
        free(ledger);
        free(state);
        return 1;
    }
    theme[0] = '\0';
    {
        const char *at = strstr(state, "theme.package");
        const char *q = (at != NULL) ? strchr(at, '"') : NULL;
        size_t n = 0u;
        if (q != NULL) {
            q++;
            while (*q != '\0' && *q != '"' && n + 1u < sizeof(theme)) {
                theme[n++] = *q++;
            }
            theme[n] = '\0';
        }
    }
    out = fopen(bundle, "wb");
    if (out == NULL) {
        fprintf(stderr, "EXPORT_FAIL cannot write %s\n", bundle);
        free(ledger);
        free(state);
        return 1;
    }
    body[0] = '\0';
    {
        char tag[AOS_LINE_MAX];
        size_t tag_len = 0u;
        snprintf(tag, sizeof(tag), "AOS-MIGRATION-V1\nSTATE|%s\n", theme);
        tag_len = strlen(tag);
        memcpy(body, tag, tag_len);
        body_len = tag_len;
    }
    cursor = ledger;
    while (*cursor != '\0') {
        char *nl = strchr(cursor, '\n');
        size_t n = (nl != NULL) ? (size_t)(nl - cursor) : strlen(cursor);
        if (n == 0u) {
            cursor = (nl != NULL) ? nl + 1 : cursor + n;
            continue;
        }
        if (body_len + n + 16u >= sizeof(body)) {
            fprintf(stderr, "EXPORT_FAIL bundle too large\n");
            fclose(out);
            free(ledger);
            free(state);
            return 1;
        }
        memcpy(body + body_len, "ENTRY|", 6u);
        body_len += 6u;
        memcpy(body + body_len, cursor, n);
        body_len += n;
        body[body_len++] = '\n';
        body[body_len] = '\0';
        entries++;
        cursor = (nl != NULL) ? nl + 1 : cursor + n;
    }
    {
        char hex[17];
        hex_of(fnv1a(body, body_len), hex);
        fprintf(out, "%sBUNDLE_HASH|%s\n", body, hex);
        printf("EXPORT_PASS entries=%d sha256=%s\n", entries, hex);
    }
    fclose(out);
    free(ledger);
    free(state);
    return 0;
}

/* Hash the bundle body: every byte before the BUNDLE_HASH line. */
static int bundle_digest(const char *data, const char *body_end, char hex[17])
{
    hex_of(fnv1a(data, (size_t)(body_end - data)), hex);
    return 0;
}

static int cmd_import(const char *bundle, const char *state_dir)
{
    size_t len = 0u;
    char *data = NULL;
    char *cursor = NULL;
    char state_path[1024];
    char ledger_path[1024];
    FILE *state_out = NULL;
    FILE *ledger_out = NULL;
    char expected[17];
    char computed[17];
    char theme[AOS_VALUE_MAX];
    const char *header = "AOS-MIGRATION-V1\n";
    int entries = 0;

    data = read_all(bundle, &len);
    if (data == NULL || strncmp(data, header, strlen(header)) != 0) {
        fprintf(stderr, "IMPORT_FAIL bad bundle header\n");
        free(data);
        return 1;
    }
    (void)bundle_digest(data, strstr(data, "BUNDLE_HASH|"), computed);
    {
        const char *tag = strstr(data, "BUNDLE_HASH|");
        if (tag == NULL) {
            fprintf(stderr, "IMPORT_FAIL missing BUNDLE_HASH\n");
            free(data);
            return 1;
        }
        snprintf(expected, sizeof(expected), "%s", tag + strlen("BUNDLE_HASH|"));
        if (strlen(expected) != 16u || strcmp(expected, computed) != 0) {
            fprintf(stderr, "IMPORT_FAIL bundle hash mismatch got=%s expected=%s\n",
                    computed, expected);
            free(data);
            return 1;
        }
    }
    if (mkdir(state_dir, 0700) != 0 && errno != EEXIST) {
        fprintf(stderr, "IMPORT_FAIL mkdir %s: %s\n", state_dir, strerror(errno));
        free(data);
        return 1;
    }
    snprintf(state_path, sizeof(state_path), "%s/state.toml", state_dir);
    snprintf(ledger_path, sizeof(ledger_path), "%s/will.jsonl", state_dir);
    state_out = fopen(state_path, "wb");
    ledger_out = fopen(ledger_path, "wb");
    if (state_out == NULL || ledger_out == NULL) {
        fprintf(stderr, "IMPORT_FAIL cannot open destination state files\n");
        free(data);
        return 1;
    }
    theme[0] = '\0';
    cursor = data + strlen(header);
    while (*cursor != '\0') {
        char *nl = strchr(cursor, '\n');
        size_t n = (nl != NULL) ? (size_t)(nl - cursor) : strlen(cursor);
        char line[AOS_LINE_MAX];
        if (n >= sizeof(line)) {
            n = sizeof(line) - 1u;
        }
        memcpy(line, cursor, n);
        line[n] = '\0';
        if (strncmp(line, "STATE|", 6) == 0) {
            snprintf(theme, sizeof(theme), "%s", line + 6);
            fprintf(state_out, "# AOS migrated state\n");
            fprintf(state_out, "theme.package = \"%s\"\n", theme);
        } else if (strncmp(line, "ENTRY|", 6) == 0) {
            fprintf(ledger_out, "%s\n", line + 6);
            entries++;
        }
        cursor = (nl != NULL) ? nl + 1 : cursor + n;
    }
    fclose(state_out);
    fclose(ledger_out);
    free(data);
    printf("IMPORT_PASS entries=%d bundle_hash=%s\n", entries, computed);
    return cmd_ledger_verify(state_dir);
}

static int cmd_ping(const char *socket_path)
{
    int fd = 0;
    struct sockaddr_un addr;
    char buf[256];
    ssize_t n = 0;
    memset(&addr, 0, sizeof(addr));
    if (strlen(socket_path) >= sizeof(addr.sun_path)) {
        fprintf(stderr, "PING_FAIL path too long\n");
        return 1;
    }
    fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0) {
        fprintf(stderr, "PING_FAIL socket: %s\n", strerror(errno));
        return 1;
    }
    addr.sun_family = AF_UNIX;
    memcpy(addr.sun_path, socket_path, strlen(socket_path) + 1u);
    if (connect(fd, (struct sockaddr *)&addr, (socklen_t)sizeof(addr)) != 0) {
        fprintf(stderr, "PING_FAIL connect %s: %s\n", socket_path, strerror(errno));
        close(fd);
        return 1;
    }
    if (send(fd, "Ping\n", 5u, 0) != 5) {
        fprintf(stderr, "PING_FAIL send\n");
        close(fd);
        return 1;
    }
    n = recv(fd, buf, sizeof(buf) - 1u, 0);
    close(fd);
    if (n <= 0) {
        fprintf(stderr, "PING_FAIL no response\n");
        return 1;
    }
    buf[n] = '\0';
    if (strncmp(buf, "Event|Pong", 10) != 0) {
        fprintf(stderr, "PING_FAIL unexpected response: %s\n", buf);
        return 1;
    }
    printf("PING_PASS %s\n", buf);
    return 0;
}

/* Send one tab-separated request line on a Unix socket and print the first
 * response line.  Shared by ping/willget/willpatch so protocol framing stays
 * identical to the core.  `line` must already be newline-terminated. */
static int ipc_request(const char *socket_path, const char *line, size_t line_len,
                       const char *ok_prefix, char *out, size_t outsz)
{
    int fd = 0;
    struct sockaddr_un addr;
    char buf[1024];
    ssize_t n = 0;
    memset(&addr, 0, sizeof(addr));
    if (strlen(socket_path) >= sizeof(addr.sun_path)) {
        fprintf(stderr, "IPC_FAIL path too long\n");
        return 1;
    }
    fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0) {
        fprintf(stderr, "IPC_FAIL socket: %s\n", strerror(errno));
        return 1;
    }
    addr.sun_family = AF_UNIX;
    memcpy(addr.sun_path, socket_path, strlen(socket_path) + 1u);
    if (connect(fd, (struct sockaddr *)&addr, (socklen_t)sizeof(addr)) != 0) {
        fprintf(stderr, "IPC_FAIL connect %s: %s\n", socket_path, strerror(errno));
        close(fd);
        return 1;
    }
    if (send(fd, line, line_len, 0) != (ssize_t)line_len) {
        fprintf(stderr, "IPC_FAIL send\n");
        close(fd);
        return 1;
    }
    n = recv(fd, buf, sizeof(buf) - 1u, 0);
    close(fd);
    if (n <= 0) {
        fprintf(stderr, "IPC_FAIL no response\n");
        return 1;
    }
    buf[n] = '\0';
    if (out != NULL && outsz > 0u) {
        snprintf(out, outsz, "%s", buf);
    }
    if (ok_prefix != NULL && strncmp(buf, ok_prefix, strlen(ok_prefix)) != 0) {
        fprintf(stderr, "IPC_FAIL unexpected response: %s\n", buf);
        return 1;
    }
    return 0;
}

/* WillGet: print Event|WillSnapshot|<gen>|<path>|<value>.  Used to observe the
 * persisted will/generation after a cold boot without any host-side state. */
static int cmd_willget(const char *socket_path)
{
    char resp[1024];
    if (ipc_request(socket_path, "WillGet\n", 8u, "Event|WillSnapshot|",
                    resp, sizeof(resp)) != 0) {
        return 1;
    }
    printf("WILLGET_PASS %s", resp);
    return 0;
}

/* WillPatch: args are already tab-safe fields from the caller; assemble the
 * exact core protocol line and require a WillApplied acknowledgement. */
static int cmd_willpatch(const char *socket_path, const char *reqid,
                         const char *actor, const char *path,
                         const char *newval, const char *reason)
{
    char line[1024];
    char resp[1024];
    int n = snprintf(line, sizeof(line), "WillPatch\t%s\t%s\t%s\t%s\t%s\n",
                     reqid, actor, path, newval, reason);
    if (n <= 0 || (size_t)n >= sizeof(line)) {
        fprintf(stderr, "WILLPATCH_FAIL request too long\n");
        return 1;
    }
    if (ipc_request(socket_path, line, (size_t)n, "Event|WillApplied|",
                    resp, sizeof(resp)) != 0) {
        return 1;
    }
    /* Response: Event|WillApplied|<reqid>|<ok>|<generation>|<err>.
     * Field index 3 (0-based) is ok, i.e. after the 3rd pipe; do NOT
     * string-match "1" because the generation field may also be 1. */
    {
        int pipes = 0;
        const char *p = resp;
        const char *ok_field = NULL;
        for (; *p != '\0'; p++) {
            if (*p == '|') {
                pipes++;
                if (pipes == 3) {
                    ok_field = p + 1;
                    break;
                }
            }
        }
        if (ok_field == NULL || *ok_field != '1') {
            fprintf(stderr, "WILLPATCH_FAIL refused: %s", resp);
            return 1;
        }
    }
    printf("WILLPATCH_PASS %s", resp);
    return 0;
}

/* WillRollback: to_generation must be a decimal generation already in the
 * ledger; core replies WillApplied (ok=1 on success). */
static int cmd_willrollback(const char *socket_path, const char *reqid,
                            const char *to_generation)
{
    char line[256];
    char resp[1024];
    int n = snprintf(line, sizeof(line), "WillRollback\t%s\t%s\n",
                     reqid, to_generation);
    int pipes = 0;
    const char *p;
    const char *ok_field = NULL;
    if (n <= 0 || (size_t)n >= sizeof(line)) {
        fprintf(stderr, "WILLROLLBACK_FAIL request too long\n");
        return 1;
    }
    if (ipc_request(socket_path, line, (size_t)n, "Event|WillApplied|",
                    resp, sizeof(resp)) != 0) {
        return 1;
    }
    for (p = resp; *p != '\0'; p++) {
        if (*p == '|') {
            pipes++;
            if (pipes == 3) {
                ok_field = p + 1;
                break;
            }
        }
    }
    if (ok_field == NULL || *ok_field != '1') {
        fprintf(stderr, "WILLROLLBACK_FAIL refused: %s", resp);
        return 1;
    }
    printf("WILLROLLBACK_PASS %s", resp);
    return 0;
}

static void usage(void)
{
    fprintf(stderr,
            "usage: aos-tools <command> [args]\n"
            "  ledger-verify <state-dir>\n"
            "  export <state-dir> <bundle>\n"
            "  import <bundle> <state-dir>\n"
            "  ping <socket-path>\n"
            "  willget <socket-path>\n"
            "  willpatch <socket-path> <reqid> <actor> <path> <new> <reason>\n"
            "  willrollback <socket-path> <reqid> <to_generation>\n");
}

int main(int argc, char **argv)
{
    if (argc < 3) {
        usage();
        return 2;
    }
    if (strcmp(argv[1], "ledger-verify") == 0 && argc == 3) {
        return cmd_ledger_verify(argv[2]);
    }
    if (strcmp(argv[1], "export") == 0 && argc == 4) {
        return cmd_export(argv[2], argv[3]);
    }
    if (strcmp(argv[1], "import") == 0 && argc == 4) {
        return cmd_import(argv[2], argv[3]);
    }
    if (strcmp(argv[1], "ping") == 0 && argc == 3) {
        return cmd_ping(argv[2]);
    }
    if (strcmp(argv[1], "willget") == 0 && argc == 3) {
        return cmd_willget(argv[2]);
    }
    if (strcmp(argv[1], "willpatch") == 0 && argc == 8) {
        return cmd_willpatch(argv[2], argv[3], argv[4], argv[5], argv[6], argv[7]);
    }
    if (strcmp(argv[1], "willrollback") == 0 && argc == 5) {
        return cmd_willrollback(argv[2], argv[3], argv[4]);
    }
    usage();
    return 2;
}
