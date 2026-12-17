# AOS P7 `-- will.jsonl` schema v2 (frozen)

This document freezes the on-disk will ledger and the portable core contract
for P7.  It is the single source of truth for the fields that the core writes,
`aos-ledger-verify` checks, and `aos-self-export/import` migrates.  v2 is a
strict superset of the baseline v1 ledger: every v1 field is kept verbatim,
and four fields plus an integrity chain are added.

## 1. Format

`will.jsonl` is an append-only file, one compact JSON object per line (LF
terminated).  A row is committed only after `fsync` by the port, matching the
baseline's persistence contract.  The `state.toml` intent document remains a
separate file and is written atomically (temp + rename) by `store_replace`.

## 2. Fields

| field | type | rule |
|---|---|---|
| `schema_version` | integer | **2** for every v2 row; v1 rows have no such field and are accepted on read for migration only |
| `generation` | uint64 | monotonic, starts at 1, increments once per committed `WillPatch`; equals the count of committed rows |
| `ts` | int64 | epoch **milliseconds** when `ts_kind="abs"`; **0** when `ts_kind="rel"` |
| `ts_kind` | enum | `abs` or `rel` (see clock rule) |
| `body_id` | string | lowercase hex of the injected `body_id()` bytes (up to 32 bytes -> 64 hex chars); identifies the writing body, never a host/path guess |
| `actor` | string | JSON-escaped `WillPatch` actor |
| `path` | string | JSON-escaped will path; the ABI-1 allowlist currently owns only `theme.package` |
| `old` | string | previous value (JSON-escaped) |
| `new` | string | committed value (JSON-escaped) |
| `reason` | string | JSON-escaped reason; length limit is a **profile parameter** `AOS_PROFILE_REASON_MAX` (reference profile A = 256 bytes), compiled into the core |
| `prev_hash` | string | 16 lowercase hex chars: `hash` of the previous row, or `0000000000000000` (genesis) |
| `hash` | string | 16 lowercase hex chars: FNV-1a over this row's exact text with its 16 `hash` characters replaced by zeros (trailing LF excluded) |

Example row:

```json
{"schema_version":2,"generation":1,"ts":0,"ts_kind":"rel","body_id":"6d6f636b2d626f64792d3031","actor":"agent","path":"theme.package","old":"default","new":"Tokyo Night","reason":"user requested","prev_hash":"0000000000000000","hash":"dd87ed21ce38ba99"}
```

## 3. Clock rule (no monotonic masquerade)

The core calls `port.wall_utc(ctx)` once per row.

* If the port returns `AOS_ENOTSUP` (no trusted wall clock), the core writes
  `ts=0`, `ts_kind="rel"`.  It **never** substitutes `mono_ms()` for wall time.
* Otherwise it writes the returned epoch-ms value with `ts_kind="abs"`.
* A snapshot of clock trust is available over the protocol as
  `Clock` -> `Event|Clock|untrusted|rel` or `Event|Clock|trusted|abs`.
* The host mock port has no wall clock by default (`AOS_MOCK_WALL=0`) and
  therefore exercises the `rel` path; the x86_64 Linux port supplies a real
  epoch clock and exercises the `abs` path.  Both are checked by the shared
  vector file through `expect_one_of`.

`aos-ledger-verify` rejects any row where `ts_kind="rel"` and `ts != 0`, or
where `ts_kind="abs"` and `ts <= 0`, so an untrusted clock cannot be
laundered into an absolute timestamp after the fact.

## 4. Integrity chain

`hash[0] = 0000000000000000 -> hash[n] = FNV1a(row[n] with hash field zeroed)`
and `prev_hash[n] = hash[n-1]`.  The verifier recomputes every hash from the
stored bytes and walks the chain from genesis, so an edited or reordered row
is detected.  Generation must be exactly `1..N`.

## 5. Reason length profile parameter

`AOS_PROFILE_REASON_MAX` (default **256**) is a compile-time profile knob in
`aos_port.h`.  A `WillPatch` whose `reason` is at or above the limit is
rejected with `Event|WillApplied|<id>|0|<gen>|reason too long`; no ledger row
is appended.  The value is part of the frozen profile recorded here and in
`will.schema.json`; changing it requires a new profile identifier.

## 6. Port ABI 1 boundary

The core (`aos_core.c`) has zero malloc and zero POSIX calls.  Its only
allowed unresolved symbols are `memcpy`, `memmove`, `memset`, `memcmp`,
`strlen`, `strcmp`, `strncmp`, `vsnprintf`; `nm -u aos_core.o` is checked by
`build.sh`.  Clock, entropy, logging, storage, streams, tasks and body
identity are injected through `struct aos_port` (ABI 1 in `aos_port.h`).
A NULL/wrong-ABI port or a missing required method makes `aos_core_init()`
refuse to start.

## 7. Migration

`aos-self-export` emits an `AOS-MIGRATION-V1` bundle that preserves the exact
ledger rows and the intent value; `aos-self-import` rebuilds a fresh state
dir, recomputes the bundle hash and runs the same `aos-ledger-verify`.  This is
a **mock** migration proof only.  Real ESP32/NVS migration is **UNVERIFIED**:
no ESP32 toolchain exists in this environment and no runtime claim is made.
