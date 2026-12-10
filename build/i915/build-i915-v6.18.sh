#!/usr/bin/env bash
# Build record for the Huawei MateBook E 2023 (DRR-WXX) i915 DSI OLED patch
# ported from Linux 7.2 to our self-built 6.18.67 kernel.
#
# This file documents the exact commands executed on the build VM; it is not
# meant to be run locally (the kernel tree lives on the VM).

set -euo pipefail

VM_HOST="192.168.31.164"
VM_PORT="2222"
VM_USER="ubuntu"
KDIR="~/kernel-build/src/linux-6.18.67"
PATCH_REL="build/i915/patches/v6.18/0001-drm-i915-dsi-preserve-firmware-display-state-on-Huaw-v6.18.patch"

# ---------------------------------------------------------------------------
# 1. Protect the pristine tree: back up the 5 files the patch touches.
# ---------------------------------------------------------------------------
# ssh -p 2222 ubuntu@192.168.31.164 'set -e
#   B=~/kernel-build/aos-i915-backup/display
#   K=~/kernel-build/src/linux-6.18.67/drivers/gpu/drm/i915/display
#   mkdir -p "$B"
#   for f in icl_dsi.c intel_display.c intel_dpll_mgr.c \
#            intel_dsi_dcs_backlight.c intel_vdsc.c; do
#     cp "$K/$f" "$B/$f"
#   done'

# ---------------------------------------------------------------------------
# 2. Copy the ported patch to the VM and pre-flight it.
# ---------------------------------------------------------------------------
# scp -P 2222 <repo>/${PATCH_REL} ubuntu@192.168.31.164:/tmp/i915-dsi-v6.18.patch
# ssh -p 2222 ubuntu@192.168.31.164 \
#   "cd ${KDIR} && patch -p1 --dry-run --fuzz=0 < /tmp/i915-dsi-v6.18.patch"

# All 17 hunks apply with line offsets only (no fuzz).

# ---------------------------------------------------------------------------
# 3. Apply the patch.
# ---------------------------------------------------------------------------
# ssh -p 2222 ubuntu@192.168.31.164 \
#   "cd ${KDIR} && patch -p1 --fuzz=0 < /tmp/i915-dsi-v6.18.patch"

# The one 6.18-specific source adaptation (dsc.slice_config.streams_per_pipe
# -> dsc.num_streams, 3 sites in intel_vdsc.c) is ALREADY in the patch file.

# ---------------------------------------------------------------------------
# 4. Build the module, low concurrency.
# ---------------------------------------------------------------------------
# ssh -p 2222 ubuntu@192.168.31.164 \
#   "cd ${KDIR} && make -j4 M=drivers/gpu/drm/i915 modules"

# Key output lines (2026-12-10):
#   CC [M]  display/icl_dsi.o
#   CC [M]  display/intel_display.o
#   CC [M]  display/intel_dpll_mgr.o
#   CC [M]  display/intel_dsi_dcs_backlight.o
#   CC [M]  display/intel_vdsc.o
#   LD [M]  i915.o
#   MODPOST Module.symvers
#   LD [M]  i915.ko
#   RECOMPILE RC=0

# First build attempt (before the field rename) failed with:
#   display/intel_vdsc.c:731:29: error: 'const struct <anonymous>' has no
#   member named 'slice_config'; did you mean 'slice_count'?
# Fixed by using dsc.num_streams; rebuild succeeded in 7s (incremental).

# ---------------------------------------------------------------------------
# 5. Verify the produced module on the VM.
# ---------------------------------------------------------------------------
# ssh -p 2222 ubuntu@192.168.31.164 "cd ${KDIR}/drivers/gpu/drm/i915 && \
#   modinfo ./i915.ko | grep -E '^(vermagic|depends|license):' && \
#   strings ./i915.ko | grep 'Huawei DRR-WXX'"

# Verified result:
#   vermagic:     6.18.67 SMP preempt mod_unload
#   depends:      drm_display_helper,drm,drm_kms_helper,zlib_deflate,ttm,drm_buddy,i2c-algo-bit
#   module size:  8.7M
#   11 Huawei DRR-WXX log anchors, covering all five patched files:
#     accepting inherited DSI pipe state          (intel_display.c)
#     forcing firmware DPLL 1                     (intel_dpll_mgr.c)
#     adopting firmware DCS backlight state        (intel_dsi_dcs_backlight.c)
#     preserving firmware DSC state during initial commit
#     forcing periodic command mode
#     restoring firmware DPHY clk=... t-init=... timeouts=...
#     restoring firmware DSI timings HTOTAL/VTOTAL
#     restored DSI splitter and periodic command update
#     post-DSC Display On port ...
#     sending per-link DSC PPS width=... slice=...
#     pre-PPS Display Off port ...

# ---------------------------------------------------------------------------
# 6. Deliverables.
# ---------------------------------------------------------------------------
#   VM:    ~/kernel-build/src/linux-6.18.67/drivers/gpu/drm/i915/i915.ko
#   Repo:  build/i915/patches/v6.18/0001-drm-i915-dsi-preserve-firmware-display-state-on-Huaw-v6.18.patch
#          build/i915/build-i915-v6.18.sh (this file)

echo "Build record for the v6.18.67 i915 DSI OLED port."
echo "Patch: ${PATCH_REL}"
