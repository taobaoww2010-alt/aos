#!/bin/sh
# Shared validation helpers. Sourced only; no implicit component discovery.
set -eu

AOS_MINIMAL_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)

die() {
    printf 'ERROR: %s\n' "$*" >&2
    exit 1
}

require_cmd() {
    command -v "$1" >/dev/null 2>&1 || die "missing required host tool: $1"
}

sha256() {
    python3 -c 'import hashlib,sys
h=hashlib.sha256()
f=open(sys.argv[1],"rb")
while True:
 b=f.read(1024*1024)
 if not b: break
 h.update(b)
print(h.hexdigest())' "$1"
}

verify_sha256() {
    expected=$1
    path=$2
    [ -f "$path" ] || die "missing file: $path"
    actual=$(sha256 "$path")
    [ "$actual" = "$expected" ] || die "SHA256 mismatch for $path: expected $expected, got $actual"
}

verify_manifest() {
    manifest=$1
    base=$2
    [ -f "$manifest" ] || die "missing manifest: $manifest"
    python3 - "$manifest" "$base" <<'PY'
import hashlib
import pathlib
import sys

manifest = pathlib.Path(sys.argv[1]).resolve()
base = pathlib.Path(sys.argv[2]).resolve()
lines = manifest.read_text(encoding="utf-8").splitlines()
if not lines:
    raise SystemExit(f"ERROR: empty manifest: {manifest}")
for number, line in enumerate(lines, 1):
    if not line.strip():
        continue
    parts = line.split(None, 1)
    if len(parts) != 2 or len(parts[0]) != 64:
        raise SystemExit(f"ERROR: malformed manifest line {number}")
    expected, name = parts
    name = name.strip()
    if name.startswith("*"):
        name = name[1:]
    relative = pathlib.PurePosixPath(name)
    if relative.is_absolute() or ".." in relative.parts or not relative.parts:
        raise SystemExit(f"ERROR: unsafe manifest path on line {number}")
    path = base / relative
    if not path.is_file():
        raise SystemExit(f"ERROR: missing artifact: {path}")
    try:
        path.resolve().relative_to(base)
    except ValueError:
        raise SystemExit(f"ERROR: manifest path escapes artifact directory: {path}")
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    if digest.hexdigest() != expected.lower():
        raise SystemExit(f"ERROR: SHA256 mismatch: {path}")
PY
}

require_bundle() {
    bundle=$1
    [ -d "$bundle" ] || die "missing bundle directory: $bundle"
    for artifact in bzImage initramfs.cpio provenance.txt SHA256SUMS; do
        [ -f "$bundle/$artifact" ] || die "bundle lacks $artifact: $bundle"
    done
    verify_manifest "$bundle/SHA256SUMS" "$bundle"
    grep -qx 'AOS_MINIMAL_VM_FORMAT=1' "$bundle/provenance.txt" || \
        die "unsupported or missing provenance format: $bundle/provenance.txt"
}

verify_image_manifest() {
    manifest=$1
    image=$2
    verify_manifest "$manifest" "$(dirname -- "$image")"
    python3 - "$manifest" "$(basename -- "$image")" <<'PY'
import pathlib
import sys
manifest = pathlib.Path(sys.argv[1])
name = sys.argv[2]
expected = None
for line in manifest.read_text(encoding="utf-8").splitlines():
    parts = line.split(None, 1)
    if len(parts) == 2 and parts[1].lstrip("*") == name:
        expected = parts[0]
        break
if expected is None:
    raise SystemExit(f"ERROR: manifest does not cover the selected image: {name}")
PY
}

validate_elf_static() {
    python3 - "$1" <<'PY'
import struct
import sys

path = sys.argv[1]
data = open(path, "rb").read()
if len(data) < 64 or data[:4] != b"\x7fELF" or data[4] != 2 or data[5] != 1:
    raise SystemExit(f"ERROR: expected little-endian ELF64 binary: {path}")
endian = "<"
machine = struct.unpack_from(endian + "H", data, 18)[0]
if machine != 62:
    raise SystemExit(f"ERROR: expected x86-64 ELF machine 62, got {machine}: {path}")
phoff = struct.unpack_from(endian + "Q", data, 32)[0]
phentsize, phnum = struct.unpack_from(endian + "HH", data, 54)
if phentsize < 56 or phoff + phentsize * phnum > len(data):
    raise SystemExit(f"ERROR: invalid ELF program headers: {path}")
for index in range(phnum):
    ptype = struct.unpack_from(endian + "I", data, phoff + index * phentsize)[0]
    if ptype == 3:
        raise SystemExit(f"ERROR: ELF requires a dynamic interpreter: {path}")
print(f"validated static x86-64 ELF (no PT_INTERP): {path}")
PY
}
