#!/bin/sh
# Explicit strict-chain rootfs builder; no implicit host/distro discovery.
set -eu
SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
exec python3 "$SCRIPT_DIR/build-rootfs.py" "$@"
