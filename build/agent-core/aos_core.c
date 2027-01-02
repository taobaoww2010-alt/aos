/*
 * AOS P7 portable agent core -- ABI 1.
 *
 * This is the single portability-sensitive translation unit.  It implements
 * the baseline protocol semantics (Ping / Subscribe / WillGet / WillPatch,
 * WillPath allowlist, generation count, state.toml + append-only will.jsonl)
 * with ZERO direct POSIX calls and ZERO malloc.  Only the following external
 * symbols may appear in `nm -u aos_core.o`:
 *   memcpy memmove memset memcmp strlen strcmp strncmp vsnprintf
 * Everything else (clock, storage, streams, tasks, identity, logging) is
 * reached through `struct aos_port`.
 *
 * Ledger schema v2 adds schema_version/ts/ts_kind/body_id and a prev_hash ->
 * hash chain on top of the v1 baseline fields.  See SCHEMA-v2.md.
 */

#include "aos_port.h"

#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#define AOS_GENESIS_HASH "0000000000000000"
#define AOS_HASH_HEX_LEN 16u

/* JSON key names used by both the writer and the migration/verify tools. */
#define AOS_KEY_SCHEMA "schema_version"
#define AOS_KEY_GEN    "generation"
#define AOS_KEY_TS     "ts"
#define AOS_KEY_TSKIND "ts_kind"
#define AOS_KEY_BODY   "body_id"
#define AOS_KEY_ACTOR  "actor"
#define AOS_KEY_PATH   "path"
#define AOS_KEY_OLD    "old"
#define AOS_KEY_NEW    "new"
#define AOS_KEY_REASON "reason"
#define AOS_KEY_PREV   "prev_hash"
#define AOS_KEY_HASH   "hash"

struct aos_client {
    int handle;
    uint32_t len;
    uint8_t used;
    uint8_t subscribed;
    char buf[AOS_LINE_MAX];
};

struct aos_core {
    const struct aos_port *port;
    char state_dir[AOS_PATH_MAX];
    char state_file[AOS_PATH_MAX];
    char ledger_file[AOS_PATH_MAX];
    char body_hex[AOS_BODY_ID_MAX * 2u + 1u];
    char prev_hash[AOS_HASH_HEX_LEN + 1u];
    struct aos_client clients[AOS_MAX_CLIENTS];
    int listener;
    uint64_t generation;
    char theme[AOS_VALUE_MAX];
};

/* Context passed through store_iter's visit callback during load_state(). */
struct aos_load_ctx {
    struct aos_core *core;
    int is_ledger;
    int rows;
};

/* ------------------------------------------------------------------ */
/* Small string helpers built only on the allowlisted libc subset.     */
/* ------------------------------------------------------------------ */

static int aos_find(const char *hay, const char *needle)
{
    uint32_t hlen = (uint32_t)strlen(hay);
    uint32_t nlen = (uint32_t)strlen(needle);
    uint32_t i = 0u;
    if (nlen == 0u) {
        return 0;
    }
    while (i + nlen <= hlen) {
        if (strncmp(hay + i, needle, nlen) == 0) {
            return (int)i;
        }
        i++;
    }
    return -1;
}

static int aos_is_digit(char c)
{
    return c >= '0' && c <= '9';
}

static uint64_t aos_parse_u64(const char *s)
{
    uint64_t value = 0u;
    uint32_t i = 0u;
    int seen = 0;
    while (s[i] != '\0') {
        if (!aos_is_digit(s[i])) {
            break;
        }
        value = value * 10u + (uint64_t)(s[i] - '0');
        seen = 1;
        i++;
    }
    if (!seen) {
        return 0u;
    }
    return value;
}

static void aos_hex_byte(uint8_t value, char *out)
{
    static const char digits[] = "0123456789abcdef";
    out[0] = digits[(value >> 4) & 0x0fu];
    out[1] = digits[value & 0x0fu];
}

static void aios_unescape(const char *in, char *out, uint32_t outsz)
{
    uint32_t i = 0u;
    uint32_t o = 0u;
    while (in[i] != '\0' && o + 1u < outsz) {
        if (in[i] == '\\' && in[i + 1u] != '\0') {
            char next = in[i + 1u];
            if (next == 'n') {
                out[o++] = '\n';
            } else if (next == 'r') {
                out[o++] = '\r';
            } else if (next == 't') {
                out[o++] = '\t';
            } else if (next == '"') {
                out[o++] = '"';
            } else {
                out[o++] = next;
            }
            i += 2u;
        } else {
            out[o++] = in[i++];
        }
    }
    out[o] = '\0';
}

/*
 * Extract a JSON string field "key" : "value" from a compact one-line JSON
 * object.  Returns 1 when found, 0 otherwise.  No strstr/sscanf used.
 */
static int aos_json_string(const char *line, const char *key,
                           char *out, uint32_t outsz)
{
    char needle[64];
    int idx;
    uint32_t p = 0u;
    uint32_t start = 0u;
    char escaped[AOS_VALUE_MAX * 2u];

    if (aos_format(needle, sizeof(needle), "\"%s\":", key) < 0) {
        return 0;
    }
    idx = aos_find(line, needle);
    if (idx < 0) {
        return 0;
    }
    p = (uint32_t)idx + (uint32_t)strlen(needle);
    while (line[p] == ' ') {
        p++;
    }
    if (line[p] != '"') {
        return 0;
    }
    p++;
    start = p;
    while (line[p] != '\0' && line[p] != '"') {
        if (line[p] == '\\' && line[p + 1u] != '\0') {
            p += 2u;
        } else {
            p++;
        }
    }
    if (line[p] != '"') {
        return 0;
    }
    if (p - start >= sizeof(escaped)) {
        return 0;
    }
    memcpy(escaped, line + start, p - start);
    escaped[p - start] = '\0';
    aios_unescape(escaped, out, outsz);
    return 1;
}

static int aos_json_u64(const char *line, const char *key, uint64_t *out)
{
    char needle[64];
    int idx;
    uint32_t p = 0u;
    char number[32];
    uint32_t n = 0u;
    (void)aos_format(needle, sizeof(needle), "\"%s\":", key);
    idx = aos_find(line, needle);
    if (idx < 0) {
        return 0;
    }
    p = (uint32_t)idx + (uint32_t)strlen(needle);
    while (line[p] == ' ') {
        p++;
    }
    while (aos_is_digit(line[p]) && n + 1u < sizeof(number)) {
        number[n++] = line[p++];
    }
    number[n] = '\0';
    *out = aos_parse_u64(number);
    return n > 0u;
}

static void aos_json_escape(const char *in, char *out, uint32_t outsz)
{
    uint32_t o = 0u;
    const unsigned char *p = (const unsigned char *)in;
    while (*p != '\0' && o + 6u < outsz) {
        switch (*p) {
        case '"':  memcpy(out + o, "\\\"", 2u); o += 2u; break;
        case '\\': memcpy(out + o, "\\\\", 2u); o += 2u; break;
        case '\n': memcpy(out + o, "\\n", 2u);  o += 2u; break;
        case '\r': memcpy(out + o, "\\r", 2u);  o += 2u; break;
        case '\t': memcpy(out + o, "\\t", 2u);  o += 2u; break;
        default:   out[o++] = (char)*p; break;
        }
        p++;
    }
    out[o] = '\0';
}

/* ------------------------------------------------------------------ */
/* Public formatting + hash primitives.                                */
/* ------------------------------------------------------------------ */

int aos_format(char *buf, uint32_t cap, const char *fmt, ...)
{
    va_list ap;
    int written;
    va_start(ap, fmt);
    written = vsnprintf(buf, (size_t)cap, fmt, ap);
    va_end(ap);
    return written;
}

uint64_t aos_hash_bytes(const uint8_t *data, uint32_t len)
{
    uint64_t hash = 1469598103934665603ULL;
    uint32_t i = 0u;
    for (i = 0u; i < len; i++) {
        hash ^= (uint64_t)data[i];
        hash *= 1099511628211ULL;
    }
    return hash;
}

void aos_hash_hex(uint64_t value, char out_hex[17])
{
    uint32_t i = 0u;
    for (i = 0u; i < 8u; i++) {
        aos_hex_byte((uint8_t)((value >> (56u - 8u * i)) & 0xffu),
                     out_hex + i * 2u);
    }
    out_hex[16] = '\0';
}

/* ------------------------------------------------------------------ */
/* Port plumbing.                                                      */
/* ------------------------------------------------------------------ */

static int aos_port_required(const struct aos_port *port)
{
    if (port == NULL || port->abi != AOS_PORT_ABI) {
        return 0;
    }
    if (port->mono_ms == NULL || port->rand_bytes == NULL || port->log == NULL ||
        port->store_append == NULL || port->store_replace == NULL ||
        port->store_iter == NULL || port->stream_listen == NULL ||
        port->stream_accept == NULL || port->stream_read == NULL ||
        port->stream_write == NULL || port->stream_close == NULL ||
        port->sleep_ms == NULL || port->body_id == NULL) {
        return 0;
    }
    return 1;
}

static void aos_logf(struct aos_core *core, uint32_t level, const char *fmt, ...)
{
    char line[AOS_LINE_MAX];
    va_list ap;
    int n = 0;
    va_start(ap, fmt);
    n = vsnprintf(line, sizeof(line), fmt, ap);
    va_end(ap);
    if (n > 0 && (size_t)n < sizeof(line)) {
        core->port->log(core->port->ctx, level, line, (uint32_t)n);
    }
}

/* ------------------------------------------------------------------ */
/* State load (v1-compatible, v2-aware).                               */
/* ------------------------------------------------------------------ */

static int aos_visit_line(void *ctx2, const uint8_t *line, uint32_t len)
{
    struct aos_load_ctx *load = (struct aos_load_ctx *)ctx2;
    char copy[AOS_LINE_MAX];
    uint32_t n = len;
    uint64_t generation = 0u;
    char value[AOS_VALUE_MAX];
    char hash[AOS_HASH_HEX_LEN + 1u];

    if (n >= sizeof(copy)) {
        n = sizeof(copy) - 1u;
    }
    memcpy(copy, line, n);
    copy[n] = '\0';
    if (n == 0u) {
        return 0;
    }

    if (!load->is_ledger) {
        /* state.toml: theme.package = "value" -- same shape as the baseline. */
        int idx = aos_find(copy, "theme.package");
        uint32_t p = 0u;
        if (idx < 0) {
            return 0;
        }
        p = (uint32_t)idx + (uint32_t)strlen("theme.package");
        while (copy[p] == ' ' || copy[p] == '\t' || copy[p] == '=') {
            p++;
        }
        if (copy[p] != '"') {
            return 0;
        }
        p++;
        n = 0u;
        while (copy[p] != '\0' && copy[p] != '"' && n + 1u < sizeof(value)) {
            value[n++] = copy[p++];
        }
        value[n] = '\0';
        memcpy(load->core->theme, value, n + 1u);
        return 0;
    }

    /* will.jsonl: generation is the number of committed rows. */
    load->rows++;
    if (aos_json_u64(copy, AOS_KEY_GEN, &generation)) {
        load->core->generation = generation;
    }
    /* Only theme.package rows describe the single intent document; goal.* and
     * other audit rows must never be mistaken for the theme on restart. */
    {
        char path[64];
        int path_ok = aos_json_string(copy, AOS_KEY_PATH, path, sizeof(path));
        if ((!path_ok || strcmp(path, "theme.package") == 0) &&
            aos_json_string(copy, AOS_KEY_NEW, value, sizeof(value))) {
            memcpy(load->core->theme, value, strlen(value) + 1u);
        }
    }
    if (aos_json_string(copy, AOS_KEY_HASH, hash, sizeof(hash)) &&
        strlen(hash) == AOS_HASH_HEX_LEN) {
        memcpy(load->core->prev_hash, hash, sizeof(load->core->prev_hash));
    }
    return 0;
}

static int aos_load_state(struct aos_core *core)
{
    struct aos_load_ctx load;
    load.core = core;
    load.is_ledger = 0;
    load.rows = 0;
    (void)core->port->store_iter(core->port->ctx, core->state_file,
                                 aos_visit_line, &load);
    load.is_ledger = 1;
    load.rows = 0;
    (void)core->port->store_iter(core->port->ctx, core->ledger_file,
                                 aos_visit_line, &load);
    /* v1 ledgers count rows; v2 ledgers carry an explicit generation.  The
     * larger of the two is authoritative so a partial last row cannot shrink
     * the generation. */
    if ((uint64_t)load.rows > core->generation) {
        core->generation = (uint64_t)load.rows;
    }
    return 0;
}

/* ------------------------------------------------------------------ */
/* Persistence.                                                        */
/* ------------------------------------------------------------------ */

static int aos_write_state(struct aos_core *core)
{
    char text[AOS_LINE_MAX];
    int len = aos_format(text, sizeof(text),
                         "# AOS portable core state (intent document)\n"
                         "theme.package = \"%s\"\n", core->theme);
    if (len <= 0 || (size_t)len >= sizeof(text)) {
        return AOS_EIO;
    }
    if (core->port->store_replace(core->port->ctx, core->state_file,
                                  (const uint8_t *)text, (uint32_t)len) != 0) {
        return AOS_EIO;
    }
    return AOS_OK;
}

static int aos_build_ledger_line(struct aos_core *core, const char *actor,
                                 const char *path, const char *old_value,
                                 const char *new_value, const char *reason,
                                 char *out, uint32_t outsz)
{
    char a[AOS_VALUE_MAX * 2u];
    char p[AOS_VALUE_MAX * 2u];
    char o[AOS_VALUE_MAX * 2u];
    char n[AOS_VALUE_MAX * 2u];
    char r[AOS_PROFILE_REASON_MAX * 6u + 6u];
    char ts_kind[8];
    int64_t ts = 0;
    int len = 0;
    int hash_at = 0;
    char digest[AOS_HASH_HEX_LEN + 1u];
    uint64_t h = 0u;

    aos_json_escape(actor, a, sizeof(a));
    aos_json_escape(path, p, sizeof(p));
    aos_json_escape(old_value, o, sizeof(o));
    aos_json_escape(new_value, n, sizeof(n));
    aos_json_escape(reason, r, sizeof(r));

    if (core->port->wall_utc != NULL) {
        ts = core->port->wall_utc(core->port->ctx);
    } else {
        ts = (int64_t)AOS_ENOTSUP;
    }
    if (ts == (int64_t)AOS_ENOTSUP) {
        ts = 0;
        memcpy(ts_kind, "rel", 4u);
    } else {
        memcpy(ts_kind, "abs", 4u);
    }

    len = aos_format(out, outsz,
        "{\"schema_version\":2,\"generation\":%llu,\"ts\":%lld,"
        "\"ts_kind\":\"%s\",\"body_id\":\"%s\","
        "\"actor\":\"%s\",\"path\":\"%s\",\"old\":\"%s\",\"new\":\"%s\","
        "\"reason\":\"%s\",\"prev_hash\":\"%s\",\"hash\":\"%s\"}\n",
        (unsigned long long)core->generation,
        (long long)ts, ts_kind, core->body_hex,
        a, p, o, n, r, core->prev_hash, AOS_GENESIS_HASH);
    if (len <= 0 || (size_t)len >= outsz || (uint32_t)len < AOS_HASH_HEX_LEN) {
        return AOS_EIO;
    }

    /* Canonical form for the hash is the exact line with its 16 hash hex
     * characters replaced by zeros.  The verifier reproduces it by zeroing
     * those same 16 characters in the stored line. */
    {
        /* Hash the row without its trailing LF; store_iter and the verifier
         * both hand back lines with LF stripped, so the canonical bytes must
         * match that view exactly. */
        uint32_t hash_len = (uint32_t)strlen(out);
        if (hash_len > 0u && out[hash_len - 1u] == '\n') {
            hash_len--;
        }
        h = aos_hash_bytes((const uint8_t *)out, hash_len);
    }
    aos_hash_hex(h, digest);
    hash_at = aos_find(out, "\"hash\":\"0000000000000000\"");
    if (hash_at < 0) {
        return AOS_EIO;
    }
    hash_at += (int)strlen("\"hash\":\"");
    memcpy(out + hash_at, digest, AOS_HASH_HEX_LEN);
    return AOS_OK;
}

static int aos_append_ledger(struct aos_core *core, const char *actor,
                             const char *path, const char *old_value,
                             const char *new_value, const char *reason)
{
    char line[AOS_LINE_MAX * 8u];
    char prev[AOS_HASH_HEX_LEN + 1u];
    int rc = aos_build_ledger_line(core, actor, path, old_value, new_value,
                                   reason, line, sizeof(line));
    if (rc != AOS_OK) {
        return rc;
    }
    memcpy(prev, core->prev_hash, sizeof(prev));
    if (core->port->store_append(core->port->ctx, core->ledger_file,
                                 (const uint8_t *)line,
                                 (uint32_t)strlen(line)) != 0) {
        return AOS_EIO;
    }
    /* Advance the chain only after the append succeeded. */
    {
        int hash_at = aos_find(line, "\"hash\":\"");
        if (hash_at >= 0) {
            hash_at += (int)strlen("\"hash\":\"");
            memcpy(core->prev_hash, line + hash_at, AOS_HASH_HEX_LEN);
            core->prev_hash[AOS_HASH_HEX_LEN] = '\0';
        } else {
            memcpy(core->prev_hash, prev, sizeof(core->prev_hash));
        }
    }
    return AOS_OK;
}

/* ------------------------------------------------------------------ */
/* Protocol dispatch.                                                  */
/* ------------------------------------------------------------------ */

static int aos_send(struct aos_core *core, int handle, const char *fmt, ...)
{
    char line[AOS_LINE_MAX];
    va_list ap;
    int n = 0;
    va_start(ap, fmt);
    n = vsnprintf(line, sizeof(line), fmt, ap);
    va_end(ap);
    if (n <= 0 || (size_t)n >= sizeof(line)) {
        return AOS_EIO;
    }
    if (core->port->stream_write(core->port->ctx, handle,
                                 (const uint8_t *)line, (uint32_t)n) < 0) {
        return AOS_EIO;
    }
    return AOS_OK;
}

static void aos_broadcast(struct aos_core *core, const char *fmt, ...)
{
    char line[AOS_LINE_MAX];
    va_list ap;
    int n = 0;
    uint32_t i = 0u;
    va_start(ap, fmt);
    n = vsnprintf(line, sizeof(line), fmt, ap);
    va_end(ap);
    if (n <= 0 || (size_t)n >= sizeof(line)) {
        return;
    }
    for (i = 0u; i < AOS_MAX_CLIENTS; i++) {
        if (core->clients[i].used && core->clients[i].subscribed) {
            (void)core->port->stream_write(core->port->ctx,
                                           core->clients[i].handle,
                                           (const uint8_t *)line, (uint32_t)n);
        }
    }
}

static uint32_t aos_split_tabs(char *line, char **fields, uint32_t cap)
{
    uint32_t count = 0u;
    uint32_t i = 0u;
    if (line[0] == '\0') {
        return 0u;
    }
    fields[count++] = line;
    for (i = 0u; line[i] != '\0' && count < cap; i++) {
        if (line[i] == '\t') {
            line[i] = '\0';
            fields[count++] = line + i + 1u;
        }
    }
    return count;
}

/* Goal/capability namespace allowlist for the proactive goal loop (aos-goald,
 * aos-caps, aos-notify-d, aos-net):
 *   goal.rule.<id>        rule added / removed (new = compact rule summary or "removed")
 *   goal.event.<id>       rule fired           (new = fired sensor/value/action/exit)
 *   cap.grant.<cap>       capability lease granted
 *   cap.release.<cap>     capability lease released (refcount -> 0)
 *   notify.delivery.<id>  outbox delivery delivered / dead
 *   net.fetch.<ok|deny|err>   ao-net fetch outcome (audit-only summary)
 *   web.read.<ok|deny|err>    aos-net read outcome  (audit-only summary)
 *   cap.registry.<event>  capability hot-plug registry (aos-creg): installed /
 *                         enabled / disabled / removed / install-fail / verify-fail
 *   plan.<id>.<event>     goal executor plans (aos-plan): create / step<n>.ok|fail /
 *                         done / cancelled / rollback (pkg G5; id 1..23 chars so the
 *                         rest stays within the 48-char suffix budget)
 * The suffix is restricted to ASCII [A-Za-z0-9._-], 1..48 chars, so a ledger
 * row can never smuggle control bytes or escape its namespace.  These paths are
 * audit-only: they never touch state.toml (the single intent document keeps
 * theme.package as its only writable field). */
static int aos_goal_path_ok(const char *path)
{
    const char *rest = NULL;
    uint32_t n = 0u;
    if (strncmp(path, "goal.rule.", 10u) == 0) {
        rest = path + 10u;
    } else if (strncmp(path, "goal.event.", 11u) == 0) {
        rest = path + 11u;
    } else if (strncmp(path, "cap.grant.", 10u) == 0) {
        rest = path + 10u;
    } else if (strncmp(path, "cap.release.", 12u) == 0) {
        rest = path + 12u;
    } else if (strncmp(path, "notify.delivery.", 16u) == 0) {
        rest = path + 16u;
    } else if (strncmp(path, "net.fetch.", 10u) == 0) {
        rest = path + 10u;
    } else if (strncmp(path, "web.read.", 9u) == 0) {
        rest = path + 9u;
    } else if (strncmp(path, "cap.registry.", 13u) == 0) {
        rest = path + 13u;
    } else if (strncmp(path, "plan.", 5u) == 0) {
        rest = path + 5u;
    } else {
        return 0;
    }
    while (rest[n] != '\0') {
        char c = rest[n];
        int ok = (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
                 (c >= '0' && c <= '9') || c == '-' || c == '_' || c == '.';
        if (!ok || n >= 48u) {
            return 0;
        }
        n++;
    }
    return n > 0u;
}

static void aos_handle_patch(struct aos_core *core, int handle,
                             char **fields, uint32_t count)
{
    const char *request_id = count > 1u ? fields[1] : "?";
    const char *actor = count > 2u ? fields[2] : "";
    const char *path = count > 3u ? fields[3] : "";
    const char *new_value = count > 4u ? fields[4] : "";
    const char *reason = count > 5u ? fields[5] : "";
    char old_value[AOS_VALUE_MAX];
    uint64_t gen = core->generation;

    if (count < 6u || request_id[0] == '\0' || actor[0] == '\0' ||
        reason[0] == '\0') {
        (void)aos_send(core, handle,
                       "Event|WillApplied|%s|0|%llu|malformed WillPatch\n",
                       request_id, (unsigned long long)gen);
        return;
    }
    /* WillPath allowlist: theme.package (intent) + goal.* / cap.* / notify.delivery.*
     * (audit-only rows written by aos-goald / aos-caps / aos-notify-d;
     * state.toml is not touched). */
    int is_theme = (strcmp(path, "theme.package") == 0);
    int is_goal = aos_goal_path_ok(path);
    if ((!is_theme && !is_goal) || new_value[0] == '\0' ||
        strlen(new_value) >= AOS_VALUE_MAX) {
        (void)aos_send(core, handle,
                       "Event|WillApplied|%s|0|%llu|path not allowed\n",
                       request_id, (unsigned long long)gen);
        return;
    }
    if (strlen(reason) >= AOS_PROFILE_REASON_MAX) {
        (void)aos_send(core, handle,
                       "Event|WillApplied|%s|0|%llu|reason too long\n",
                       request_id, (unsigned long long)gen);
        return;
    }

    if (is_theme) {
        memcpy(old_value, core->theme, strlen(core->theme) + 1u);
        core->generation++;
        /* Apply the new value before persisting so state.toml and the ledger row
         * both describe the committed generation; roll back on any I/O failure. */
        memcpy(core->theme, new_value, strlen(new_value) + 1u);
        if (aos_append_ledger(core, actor, path, old_value, new_value, reason) != 0 ||
            aos_write_state(core) != AOS_OK) {
            core->generation = gen;
            memcpy(core->theme, old_value, strlen(old_value) + 1u);
            (void)aos_send(core, handle,
                           "Event|WillApplied|%s|0|%llu|persist failed\n",
                           request_id, (unsigned long long)gen);
            return;
        }
    } else {
        old_value[0] = '\0';
        core->generation++;
        if (aos_append_ledger(core, actor, path, old_value, new_value, reason) != 0) {
            core->generation = gen;
            (void)aos_send(core, handle,
                           "Event|WillApplied|%s|0|%llu|persist failed\n",
                           request_id, (unsigned long long)gen);
            return;
        }
    }
    aos_broadcast(core, "Event|WillChanged|%llu|%s|%s|%s\n",
                  (unsigned long long)core->generation, actor, path, reason);
    (void)aos_send(core, handle, "Event|WillApplied|%s|1|%llu|\n",
                   request_id, (unsigned long long)core->generation);
}

/* Rollback target lookup: last theme.package value at generation <= target. */
struct aos_rollback_ctx {
    uint64_t target_gen;
    uint64_t row_no;
    int found;
    char value[AOS_VALUE_MAX];
};

static int aos_visit_rollback(void *ctx2, const uint8_t *line, uint32_t len)
{
    struct aos_rollback_ctx *ctx = (struct aos_rollback_ctx *)ctx2;
    char copy[AOS_LINE_MAX];
    uint32_t n = len;
    uint64_t gen = 0u;
    char path[64];
    char value[AOS_VALUE_MAX];

    if (n >= sizeof(copy)) {
        n = sizeof(copy) - 1u;
    }
    memcpy(copy, line, n);
    copy[n] = '\0';
    if (n == 0u) {
        return 0;
    }
    ctx->row_no++;
    if (!aos_json_u64(copy, AOS_KEY_GEN, &gen)) {
        gen = ctx->row_no;
    }
    if (gen > ctx->target_gen) {
        return 0;
    }
    if (aos_json_string(copy, AOS_KEY_PATH, path, sizeof(path)) &&
        strcmp(path, "theme.package") != 0) {
        return 0;
    }
    if (aos_json_string(copy, AOS_KEY_NEW, value, sizeof(value))) {
        memcpy(ctx->value, value, strlen(value) + 1u);
        ctx->found = 1;
    }
    return 0;
}

static void aos_handle_rollback(struct aos_core *core, int handle,
                                char **fields, uint32_t count)
{
    const char *request_id = count > 1u ? fields[1] : "?";
    uint64_t to_generation = count > 2u ? aos_parse_u64(fields[2]) : 0u;
    uint64_t gen = core->generation;
    char old_value[AOS_VALUE_MAX];
    char reason[AOS_PROFILE_REASON_MAX];
    struct aos_rollback_ctx rb;

    if (count < 3u || request_id[0] == '\0' || to_generation == 0u ||
        to_generation > core->generation) {
        (void)aos_send(core, handle,
                       "Event|WillApplied|%s|0|%llu|unknown generation\n",
                       request_id, (unsigned long long)gen);
        return;
    }
    memset(&rb, 0, sizeof(rb));
    rb.target_gen = to_generation;
    (void)core->port->store_iter(core->port->ctx, core->ledger_file,
                                 aos_visit_rollback, &rb);
    if (!rb.found || rb.value[0] == '\0') {
        (void)aos_send(core, handle,
                       "Event|WillApplied|%s|0|%llu|unknown generation\n",
                       request_id, (unsigned long long)gen);
        return;
    }
    if (aos_format(reason, sizeof(reason), "rollback to generation %llu",
                   (unsigned long long)to_generation) <= 0) {
        (void)aos_send(core, handle,
                       "Event|WillApplied|%s|0|%llu|rollback failed\n",
                       request_id, (unsigned long long)gen);
        return;
    }
    memcpy(old_value, core->theme, strlen(core->theme) + 1u);
    core->generation++;
    memcpy(core->theme, rb.value, strlen(rb.value) + 1u);
    if (aos_append_ledger(core, "system", "theme.package", old_value,
                          rb.value, reason) != 0 ||
        aos_write_state(core) != AOS_OK) {
        core->generation = gen;
        memcpy(core->theme, old_value, strlen(old_value) + 1u);
        (void)aos_send(core, handle,
                       "Event|WillApplied|%s|0|%llu|persist failed\n",
                       request_id, (unsigned long long)gen);
        return;
    }
    aos_broadcast(core, "Event|WillChanged|%llu|system|theme.package|%s\n",
                  (unsigned long long)core->generation, reason);
    (void)aos_send(core, handle, "Event|WillApplied|%s|1|%llu|\n",
                   request_id, (unsigned long long)core->generation);
}

static void aos_handle_line(struct aos_core *core, int handle, char *line)
{
    char *fields[8];
    uint32_t count = aos_split_tabs(line, fields, 8u);
    if (count == 0u) {
        return;
    }
    if (strcmp(fields[0], "Ping") == 0) {
        (void)aos_send(core, handle, "Event|Pong\n");
        return;
    }
    if (strcmp(fields[0], "Subscribe") == 0) {
        uint32_t i = 0u;
        for (i = 0u; i < AOS_MAX_CLIENTS; i++) {
            if (core->clients[i].used && core->clients[i].handle == handle) {
                core->clients[i].subscribed = 1u;
                break;
            }
        }
        (void)aos_send(core, handle, "Event|Subscribed\n");
        return;
    }
    if (strcmp(fields[0], "WillGet") == 0) {
        (void)aos_send(core, handle, "Event|WillSnapshot|%llu|theme.package|%s\n",
                       (unsigned long long)core->generation, core->theme);
        return;
    }
    if (strcmp(fields[0], "Clock") == 0) {
        /* Snapshot clock trust.  A missing wall clock is reported honestly as
         * untrusted/rel; monotonic time is NEVER promoted to a wall clock. */
        int64_t wall = (int64_t)AOS_ENOTSUP;
        if (core->port->wall_utc != NULL) {
            wall = core->port->wall_utc(core->port->ctx);
        }
        if (wall == (int64_t)AOS_ENOTSUP) {
            (void)aos_send(core, handle, "Event|Clock|untrusted|rel\n");
        } else {
            (void)aos_send(core, handle, "Event|Clock|trusted|abs\n");
        }
        return;
    }
    if (strcmp(fields[0], "WillPatch") == 0) {
        aos_handle_patch(core, handle, fields, count);
        return;
    }
    if (strcmp(fields[0], "WillRollback") == 0) {
        aos_handle_rollback(core, handle, fields, count);
        return;
    }
    (void)aos_send(core, handle, "Event|Error|unknown command\n");
}

static void aos_drain_client(struct aos_core *core, uint32_t slot)
{
    struct aos_client *client = &core->clients[slot];
    uint8_t buf[AOS_LINE_MAX];
    int rc = core->port->stream_read(core->port->ctx, client->handle,
                                     buf, (uint32_t)sizeof(buf));
    uint32_t i = 0u;
    if (rc == 0) {
        return; /* would-block */
    }
    if (rc < 0) {
        (void)core->port->stream_close(core->port->ctx, client->handle);
        client->used = 0u;
        client->subscribed = 0u;
        client->len = 0u;
        return;
    }
    for (i = 0u; i < (uint32_t)rc; i++) {
        if (buf[i] == (uint8_t)'\n') {
            char line[AOS_LINE_MAX];
            if (client->len > 0u && client->len < sizeof(line)) {
                memcpy(line, client->buf, client->len);
                line[client->len] = '\0';
                aos_handle_line(core, client->handle, line);
            }
            client->len = 0u;
        } else if (client->len + 1u < AOS_LINE_MAX) {
            client->buf[client->len++] = (char)buf[i];
        } else {
            client->len = 0u; /* oversized line: drop */
        }
    }
}

/* ------------------------------------------------------------------ */
/* Public lifecycle.                                                   */
/* ------------------------------------------------------------------ */

int aos_core_init(void *arena, uint32_t arena_size, const struct aos_port *port,
                  const char *state_dir, struct aos_core **out)
{
    struct aos_core *core = NULL;
    uint8_t body[AOS_BODY_ID_MAX];
    int body_len = 0;
    int i = 0;
    int len = 0;

    if (out == NULL) {
        return AOS_EINVAL;
    }
    *out = NULL;
    if (arena == NULL || arena_size < (uint32_t)sizeof(struct aos_core) ||
        !aos_port_required(port) || state_dir == NULL ||
        strlen(state_dir) >= AOS_PATH_MAX) {
        return AOS_EINVAL;
    }

    memset(arena, 0, sizeof(struct aos_core));
    core = (struct aos_core *)arena;
    core->port = port;
    memcpy(core->state_dir, state_dir, strlen(state_dir) + 1u);
    len = aos_format(core->state_file, sizeof(core->state_file),
                     "%s/state.toml", state_dir);
    if (len <= 0 || (size_t)len >= sizeof(core->state_file)) {
        return AOS_EINVAL;
    }
    len = aos_format(core->ledger_file, sizeof(core->ledger_file),
                     "%s/will.jsonl", state_dir);
    if (len <= 0 || (size_t)len >= sizeof(core->ledger_file)) {
        return AOS_EINVAL;
    }
    memcpy(core->theme, "default", 8u);
    memcpy(core->prev_hash, AOS_GENESIS_HASH, sizeof(core->prev_hash));
    core->listener = -1;

    body_len = port->body_id(port->ctx, body, sizeof(body));
    if (body_len < 0 || (uint32_t)body_len > AOS_BODY_ID_MAX) {
        return AOS_EIO;
    }
    for (i = 0; i < body_len; i++) {
        aos_hex_byte(body[i], core->body_hex + i * 2u);
    }
    core->body_hex[body_len * 2u] = '\0';

    aos_load_state(core);
    core->listener = port->stream_listen(port->ctx, NULL);
    if (core->listener < 0) {
        return AOS_EIO;
    }
    aos_logf(core, AOS_LOG_INFO,
             "aos-core ABI=%u ready generation=%llu body_id=%s state=%s",
             (unsigned)AOS_PORT_ABI, (unsigned long long)core->generation,
             core->body_hex, core->state_dir);
    *out = core;
    return AOS_OK;
}

int aos_core_step(struct aos_core *core)
{
    uint32_t i = 0u;
    if (core == NULL) {
        return AOS_EINVAL;
    }
    for (;;) {
        int handle = core->port->stream_accept(core->port->ctx, core->listener);
        uint32_t slot = AOS_MAX_CLIENTS;
        if (handle < 0) {
            break; /* AOS_EIO: nothing pending */
        }
        for (i = 0u; i < AOS_MAX_CLIENTS; i++) {
            if (!core->clients[i].used) {
                slot = i;
                break;
            }
        }
        if (slot == AOS_MAX_CLIENTS) {
            (void)core->port->stream_close(core->port->ctx, handle);
        } else {
            core->clients[slot].handle = handle;
            core->clients[slot].len = 0u;
            core->clients[slot].used = 1u;
            core->clients[slot].subscribed = 0u;
        }
    }
    for (i = 0u; i < AOS_MAX_CLIENTS; i++) {
        if (core->clients[i].used) {
            aos_drain_client(core, i);
        }
    }
    return AOS_OK;
}

int aos_core_run(struct aos_core *core)
{
    if (core == NULL) {
        return AOS_EINVAL;
    }
    for (;;) {
        (void)aos_core_step(core);
        core->port->sleep_ms(core->port->ctx, 10u);
    }
    return AOS_OK; /* unreachable; keeps the signature total */
}
