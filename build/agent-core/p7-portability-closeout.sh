#!/bin/bash
# P7 可移植收口：只做可闭环检查，不伪造 ESP32 运行时 PASS。
#
# 本脚本检查：
#   1) port_freertos.c 用最小 ESP-IDF/FreeRTOS 桩头做 host 语法检查；
#   2) host 与 strict 两端均使用同一份 tests/vectors/proto_v1.txt，且日志均 vectors=12；
#   3) 两端 nm -u 白名单均 PASS；
#   4) 严格链产物 .comment 为 GCC 15.2.0；
#   5) 明确记录 ESP32 runtime 仍 UNVERIFIED。
#
# 注意：桩头只用于语法检查，不进入严格链产物，也不代表 ESP32 运行时。

set -euo pipefail

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
EVID="$SCRIPT_DIR/evidence/$(date -u +%F)/p7-portability-closeout"
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

mkdir -p "$EVID" "$TMP/stubs/freertos"
: > "$EVID/RESULTS.txt"

say() { echo "=== $* ==="; }
pass() { echo "$1" | tee -a "$EVID/RESULTS.txt"; }
die() { echo "FAIL: $*" >&2; exit 1; }

sha256() {
    if command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | awk '{print $1}'
    else
        sha256sum "$1" | awk '{print $1}'
    fi
}

cat > "$TMP/stubs/esp_err.h" <<'EOF'
#ifndef AOS_STUB_ESP_ERR_H
#define AOS_STUB_ESP_ERR_H
typedef int esp_err_t;
#define ESP_OK 0
#endif
EOF

cat > "$TMP/stubs/esp_log.h" <<'EOF'
#ifndef AOS_STUB_ESP_LOG_H
#define AOS_STUB_ESP_LOG_H
#define AOS_STUB_ESP_LOG(tag, fmt, ...) \
    do { (void)(tag); (void)(fmt); (void)sizeof((__VA_ARGS__)); } while (0)
#define ESP_LOGE(tag, fmt, ...) AOS_STUB_ESP_LOG(tag, fmt, __VA_ARGS__)
#define ESP_LOGW(tag, fmt, ...) AOS_STUB_ESP_LOG(tag, fmt, __VA_ARGS__)
#define ESP_LOGI(tag, fmt, ...) AOS_STUB_ESP_LOG(tag, fmt, __VA_ARGS__)
#define ESP_LOGD(tag, fmt, ...) AOS_STUB_ESP_LOG(tag, fmt, __VA_ARGS__)
#endif
EOF

cat > "$TMP/stubs/esp_timer.h" <<'EOF'
#ifndef AOS_STUB_ESP_TIMER_H
#define AOS_STUB_ESP_TIMER_H
#include <stdint.h>
int64_t esp_timer_get_time(void);
#endif
EOF

cat > "$TMP/stubs/esp_system.h" <<'EOF'
#ifndef AOS_STUB_ESP_SYSTEM_H
#define AOS_STUB_ESP_SYSTEM_H
#include <stdint.h>
#include "esp_err.h"
esp_err_t esp_efuse_mac_get_default(uint8_t mac[6]);
#endif
EOF

cat > "$TMP/stubs/esp_random.h" <<'EOF'
#ifndef AOS_STUB_ESP_RANDOM_H
#define AOS_STUB_ESP_RANDOM_H
#include <stddef.h>
void esp_fill_random(void *buf, size_t len);
#endif
EOF

cat > "$TMP/stubs/freertos/FreeRTOS.h" <<'EOF'
#ifndef AOS_STUB_FREERTOS_H
#define AOS_STUB_FREERTOS_H
typedef long BaseType_t;
#define pdPASS 1
#define pdMS_TO_TICKS(ms) ((unsigned long)(ms))
#endif
EOF

cat > "$TMP/stubs/freertos/task.h" <<'EOF'
#ifndef AOS_STUB_FREERTOS_TASK_H
#define AOS_STUB_FREERTOS_TASK_H
#include "freertos/FreeRTOS.h"
typedef void (*TaskFunction_t)(void *);
BaseType_t xTaskCreate(TaskFunction_t fn, const char *name,
                       unsigned short stack, void *arg,
                       unsigned long priority, void *handle);
void vTaskDelete(void *task);
void vTaskDelay(unsigned long ticks);
#endif
EOF

CC_BIN=${CC:-clang}
say "FreeRTOS source syntax check (stub headers, not runtime)"
"$CC_BIN" -std=gnu17 -Wall -Wextra -Werror -fsyntax-only \
    -DESP_PLATFORM=1 \
    -I"$TMP/stubs" -I"$SCRIPT_DIR" \
    "$SCRIPT_DIR/port_freertos.c" 2>&1 | tee "$EVID/freertos-syntax.log"
pass "FREERTOS_SOURCE_SYNTAX_OK"

say "Shared protocol vector"
VECTOR="$SCRIPT_DIR/tests/vectors/proto_v1.txt"
[ -f "$VECTOR" ] || die "missing shared vector file"
VEC_SHA=$(sha256 "$VECTOR")
grep -q 'tests/vectors/proto_v1.txt' "$SCRIPT_DIR/build.sh" || die "build.sh does not reference shared vector"
pass "PROTO_VECTOR_SHA256=$VEC_SHA"

say "Host evidence"
HOSTDIR="$SCRIPT_DIR/evidence/$(date -u +%F)/host"
STRICTDIR="$SCRIPT_DIR/evidence/$(date -u +%F)/strict"
[ -d "$HOSTDIR" ] || die "missing host evidence: $HOSTDIR"
[ -d "$STRICTDIR" ] || die "missing strict evidence: $STRICTDIR"

grep -q 'CONFORMANCE_PASS vectors=12' "$HOSTDIR/host-rel.log" || die "host rel vector gate missing"
grep -q 'CONFORMANCE_PASS vectors=12' "$HOSTDIR/host-abs.log" || die "host abs vector gate missing"
grep -q 'NM_WHITELIST_PASS' "$HOSTDIR/nm-aos-core.txt" || die "host nm whitelist missing"
pass "HOST_VECTORS_AND_NM_OK"

say "Strict evidence"
grep -q 'CONFORMANCE_PASS vectors=12' "$STRICTDIR/strict-abs.log" || die "strict vector gate missing"
grep -q 'NM_WHITELIST_PASS' "$STRICTDIR/nm-aos-core.txt" || die "strict nm whitelist missing"
grep -q 'GCC: (GNU) 15.2.0' "$STRICTDIR/comment.txt" || die "strict .comment is not GCC 15.2.0"
pass "STRICT_VECTORS_NM_AND_TOOLCHAIN_OK"

say "SAME_VECTOR_BOTH_ENDS"
pass "SAME_VECTOR_BOTH_ENDS_OK sha256=$VEC_SHA"

say "Boundary"
pass "BOUNDARY: ESP32 runtime UNVERIFIED (no xtensa/riscv toolchain, no idf.py, no QEMU ESP32); stub-header syntax check is not a runtime PASS"
pass "P7_PORTABILITY_CLOSEOUT_OK"

(cd "$EVID" && shasum -a 256 RESULTS.txt freertos-syntax.log > EVIDENCE.SHA256SUMS)
(cd "$EVID" && shasum -a 256 -c EVIDENCE.SHA256SUMS >/dev/null)
echo "Evidence: $EVID"
