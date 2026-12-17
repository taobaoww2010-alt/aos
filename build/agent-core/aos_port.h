#ifndef AOS_PORT_H
#define AOS_PORT_H

/*
 * AOS P7 ABI 1 -- portable agent core / port contract.
 *
 * The core is plain C with no malloc and no direct POSIX calls.  The caller
 * allocates one arena and passes it to aos_core_init(); the core carves its
 * single instance out of that arena.  Everything outside the core (clock,
 * storage, streams, tasks, logging, body identity) is injected through the
 * vtable below.  A NULL port, a wrong abi, or a missing required method makes
 * aos_core_init() refuse to start.
 *
 * Symbol rule for aos_core.o: only memcpy/memmove/memset/memcmp/strlen/
 * strcmp/strncmp/vsnprintf may appear in `nm -u`.  No malloc, no socket,
 * no poll, no fopen, no getenv, no signal, no mkdir: those live in a port.
 *
 * Stream callback contract (nonblocking):
 *   stream_listen  -> listener handle (>=0) or negative error code
 *   stream_accept  -> new handle (>=0), or AOS_EIO when nothing is pending
 *   stream_read    -> >0 bytes read; 0 = no data available right now
 *                     (would-block, NOT EOF); AOS_EIO = peer closed/error
 *   stream_write   -> >=0 bytes written, negative error code
 *   stream_close   -> void-equivalent (return value ignored by core)
 *
 * Storage callbacks receive a full path (state_dir + "/" + logical name).
 * store_iter passes each raw ledger/state line (LF stripped) to `visit`.
 */

#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define AOS_PORT_ABI 1u

/* Negative error codes returned by the core and by ports. */
#define AOS_OK       (0)
#define AOS_EIO      (-5)
#define AOS_EINVAL   (-22)
#define AOS_ENOTSUP  (-95)

/* Fixed core capacities.  The arena must be at least AOS_CORE_ARENA_MIN. */
#define AOS_MAX_CLIENTS 8u
#define AOS_LINE_MAX    1024u
#define AOS_PATH_MAX    256u
#define AOS_VALUE_MAX   256u
#define AOS_BODY_ID_MAX 32u
#define AOS_CORE_ARENA_MIN (128u * 1024u)

/*
 * Profile parameter: maximum accepted length of a WillPatch `reason`.
 * A product profile may override with -DAOS_PROFILE_REASON_MAX=<n> at compile
 * time; the frozen value below is the reference/profile-A default and is
 * recorded in SCHEMA-v2.md and will.schema.json.
 */
#ifndef AOS_PROFILE_REASON_MAX
#define AOS_PROFILE_REASON_MAX 256u
#endif

/* Log levels used by the core; ports map these to syslog or a UART. */
#define AOS_LOG_ERROR 0u
#define AOS_LOG_WARN  1u
#define AOS_LOG_INFO  2u
#define AOS_LOG_DEBUG 3u

struct aos_core;

/*
 * ABI 1 vtable.  `ctx` is opaque port state; every callback receives it first.
 * Required methods: mono_ms, rand_bytes, log, store_append, store_replace,
 * store_iter, stream_listen, stream_accept, stream_read, stream_write,
 * stream_close, sleep_ms, body_id.  Optional (may be NULL): wall_utc
 * (absent wall clock -> ledger records ts=0/ts_kind="rel"), task_spawn.
 */
struct aos_port {
    uint32_t abi;

    uint32_t (*mono_ms)(void *ctx);
    int64_t (*wall_utc)(void *ctx);                 /* AOS_ENOTSUP when absent */
    int (*rand_bytes)(void *ctx, uint8_t *out, uint32_t len);
    int (*log)(void *ctx, uint32_t level, const char *msg, uint32_t len);

    int (*store_append)(void *ctx, const char *name, const uint8_t *data,
                        uint32_t len);
    int (*store_replace)(void *ctx, const char *name, const uint8_t *data,
                         uint32_t len);
    int (*store_iter)(void *ctx, const char *name,
                      int (*visit)(void *ctx2, const uint8_t *line, uint32_t len),
                      void *ctx2);

    int (*stream_listen)(void *ctx, const char *path);
    int (*stream_accept)(void *ctx, int listener);
    int (*stream_read)(void *ctx, int handle, uint8_t *buf, uint32_t len);
    int (*stream_write)(void *ctx, int handle, const uint8_t *buf, uint32_t len);
    int (*stream_close)(void *ctx, int handle);

    int (*task_spawn)(void *ctx, void *(*entry)(void *), void *arg);
    void (*sleep_ms)(void *ctx, uint32_t ms);
    int (*body_id)(void *ctx, uint8_t *out, uint32_t cap); /* returns byte count */

    void *ctx;
};

/*
 * Initialise one core in caller-owned `arena`.  Returns AOS_OK and sets *out,
 * or a negative error.  The port's abi must equal AOS_PORT_ABI and every
 * required method must be non-NULL.  `state_dir` must be NUL-terminated and
 * fit in AOS_PATH_MAX bytes.
 */
int aos_core_init(void *arena, uint32_t arena_size, const struct aos_port *port,
                  const char *state_dir, struct aos_core **out);

/* One nonblocking scheduler step; call repeatedly.  Returns AOS_OK. */
int aos_core_step(struct aos_core *core);

/* Format into a fixed buffer via vsnprintf (the only variadic allowed). */
int aos_format(char *buf, uint32_t cap, const char *fmt, ...);

/* Deterministic FNV-1a hash used by the ledger hash chain, plus its hex form. */
uint64_t aos_hash_bytes(const uint8_t *data, uint32_t len);
void aos_hash_hex(uint64_t value, char out_hex[17]);

/* Entry point used by the daemon main; sleeps between steps, never returns. */
int aos_core_run(struct aos_core *core);

#ifdef __cplusplus
}
#endif
#endif  /* AOS_PORT_H */
