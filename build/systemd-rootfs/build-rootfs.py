#!/usr/bin/env python3
"""Build the deliberately small AOS systemd rootfs from strict-chain inputs.

Only directories below the explicit systemd build tree, prefix1, or sysroot
are eligible as binary sources. The dependency walker never consults the host.
"""

from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
from pathlib import Path
import re
import secrets
import shutil
import subprocess
import sys
import tempfile

SYSTEMD_SHA256 = "b6c892949290277305ffce8a9829c15bc6689ccfef21d03bcaec729d588d32d1"
SYSTEMCTL_SHA256 = "5dcb7244d6522046c25b0fc53b93742c03b203baa6b56cd00a02a3e6b79ee942"
EXECUTOR_SHA256 = "7d830abb3ef805ad6653097a6d2a8b786d2a65734ae853a9e83c4c607180ffb2"
SHUTDOWN_SHA256 = "939dcac849d32174d5fb058312e455550635809824dfa9e30f0654db26c35d24"
LOADER_SHA256 = "8465751f3aad535c9c582f766a4987b00850175eb638a385d0356d3d3b996631"


def sha256(path: Path) -> str:
    """Return the SHA-256 of a regular file."""
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def under(path: Path, root: Path) -> bool:
    """Return whether a resolved path is within a resolved root."""
    try:
        path.resolve().relative_to(root.resolve())
        return True
    except ValueError:
        return False


def readelf(path: Path, *args: str) -> str:
    """Run readelf and return decoded output, raising a useful error."""
    try:
        return subprocess.run(
            ["readelf", *args, str(path)], check=True, text=True,
            stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        ).stdout
    except (OSError, subprocess.CalledProcessError) as exc:
        raise RuntimeError(f"readelf failed for {path}: {exc}") from exc


def elf_metadata(path: Path) -> dict[str, object]:
    """Extract interpreter, direct dependencies, SONAME and compiler evidence."""
    dynamic = readelf(path, "-d")
    headers = readelf(path, "-l")
    needed = re.findall(r"\(NEEDED\).*?\[(.*?)\]", dynamic)
    sonames = re.findall(r"\(SONAME\).*?\[(.*?)\]", dynamic)
    interp = re.findall(r"Requesting program interpreter: (.*?)\]", headers)
    search = re.findall(r"\((?:RPATH|RUNPATH)\).*?\[(.*?)\]", dynamic)
    comment = readelf(path, "-p", ".comment")
    compiler = re.findall(r"GCC: \(GNU\) ([0-9.]+)", comment)
    if path.read_bytes()[:5] != b"\x7fELF\x02":
        raise RuntimeError(f"not a little-endian ELF64 input: {path}")
    return {
        "needed": needed,
        "soname": sonames[0] if sonames else None,
        "interpreter": interp[0] if interp else None,
        "search": search,
        "compiler": compiler[0] if compiler else "unknown",
    }


def allowed_roots(build: Path, strict_dirs: list[Path]) -> list[Path]:
    """Normalize and validate the three permitted source categories."""
    roots = [build.resolve(), *(p.resolve() for p in strict_dirs)]
    for root in roots:
        if not root.is_dir():
            raise RuntimeError(f"source root does not exist: {root}")
    return roots


def validate_source(path: Path, roots: list[Path]) -> Path:
    """Reject symlinks or resolved paths that escape all permitted roots."""
    resolved = path.resolve(strict=True)
    if not any(under(resolved, root) for root in roots):
        raise RuntimeError(f"dependency escapes strict source roots: {path} -> {resolved}")
    if not resolved.is_file():
        raise RuntimeError(f"dependency is not a regular file: {path}")
    return resolved


def loaders(roots: list[Path]) -> dict[str, Path]:
    """Locate the strict glibc loader and require the pinned provenance."""
    candidates: dict[str, Path] = {}
    for root in roots:
        direct = root / "lib/ld-linux-x86-64.so.2"
        if direct.is_file():
            candidates.setdefault(str(direct), validate_source(direct, roots))
    loader = candidates.get(str(roots[-1] / "lib/ld-linux-x86-64.so.2"))
    if loader is None:
        loader = next(iter(candidates.values()), None)
    if loader is None:
        raise RuntimeError("strict loader missing (expected <prefix>/lib/ld-linux-x86-64.so.2)")
    if sha256(loader) != LOADER_SHA256:
        raise RuntimeError(f"strict loader SHA-256 mismatch: {loader}")
    return {"ld-linux-x86-64.so.2": loader}


def resolve_dependency(
    name: str, parent: Path, meta: dict[str, object], roots: list[Path],
    libraries: dict[str, Path], loaders_by_name: dict[str, Path],
) -> Path:
    """Resolve a NEEDED name using RPATH first, then strict sysroot dirs."""
    candidates: list[Path] = []
    for entry in meta.get("search", []):  # type: ignore[union-attr]
        for item in str(entry).split(":"):
            expanded = item.replace("${ORIGIN}", str(parent.parent)).replace("$ORIGIN", str(parent.parent))
            if expanded:
                candidates.append(Path(expanded) / name)
    if name in libraries:
        candidates.insert(0, libraries[name])
    for root in roots:
        if root.name != "systemd-build":
            for relative in ("lib", "lib64", "usr/lib", "usr/lib64"):
                candidates.append(root / relative / name)
    if name in loaders_by_name:
        candidates.append(loaders_by_name[name])
    for candidate in candidates:
        if candidate.is_file():
            resolved = candidate.resolve()
            if not any(under(resolved, root) for root in roots):
                continue
            return validate_source(candidate, roots)
    raise RuntimeError(f"unresolved strict dependency {name!r}, required by {parent}")


def walk(roots: list[Path], seeds: list[Path]) -> tuple[dict[str, Path], list[dict[str, object]]]:
    """Recursively close NEEDED dependencies using only strict roots."""
    loader_map = loaders(roots)
    libraries = {name: path for name, path in loader_map.items()}
    metadata: dict[Path, dict[str, object]] = {}
    queue = list(seeds)
    while queue:
        path = validate_source(queue.pop(0), roots)
        if path in metadata:
            continue
        meta = elf_metadata(path)
        if meta["compiler"] != "15.2.0":
            raise RuntimeError(f"unexpected compiler evidence {meta['compiler']!r}: {path}")
        if meta["interpreter"] not in (
            None, "/lib64/ld-linux-x86-64.so.2", "/glibc-lab/prefix1/lib/ld-linux-x86-64.so.2"
        ):
            raise RuntimeError(f"unexpected ELF interpreter {meta['interpreter']!r}: {path}")
        metadata[path] = meta
        soname = meta["soname"]
        if soname:
            previous = libraries.get(str(soname))
            if previous is not None and previous != path:
                raise RuntimeError(f"conflicting providers for {soname}: {previous}, {path}")
            libraries[str(soname)] = path
        for name in meta["needed"]:  # type: ignore[union-attr]
            queue.append(resolve_dependency(str(name), path, meta, roots, libraries, loader_map))
    for name, path in loader_map.items():
        if path not in metadata:
            meta = elf_metadata(path)
            metadata[path] = meta
    return libraries, [
        {
            "source": str(path),             "destination": "/lib64/ld-linux-x86-64.so.2"
            if path == loader_map["ld-linux-x86-64.so.2"] else f"/usr/lib64/{meta['soname'] or path.name}",
            "sha256": sha256(path), **meta,
        }
        for path, meta in sorted(metadata.items(), key=lambda item: str(item[0]))
    ]


def write(path: Path, content: str, mode: int = 0o644) -> None:
    """Write a UTF-8 rootfs file with an explicit permission mode."""
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")
    path.chmod(mode)


def emit_files(root: Path, busybox: Path, records: list[dict[str, object]], machine_id: str) -> None:
    """Populate identity, diagnostic units, BusyBox applets and manager config."""
    for directory in ("bin", "sbin", "usr/lib/systemd", "usr/lib/systemd/system",
                      "usr/lib64", "lib64", "glibc-lab/prefix1/lib", "etc", "proc", "sys", "dev", "run", "tmp", "root"):
        (root / directory).mkdir(parents=True, exist_ok=True)
    (root / "tmp").chmod(0o1777)
    (root / "var").mkdir(parents=True, exist_ok=True)
    (root / "var/run").symlink_to("../run")
    (root / "usr/lib/systemd/system").mkdir(parents=True, exist_ok=True)
    shutil.copy2(busybox, root / "bin/busybox")
    (root / "bin/busybox").chmod(0o755)
    for applet in ("sh", "setsid", "cttyhack", "mount", "umount", "mkdir", "mknod",
                   "cat", "uname", "sleep", "ls", "echo", "printf", "grep", "readlink",
                   "poweroff", "halt", "reboot", "sync"):
        (root / "bin" / applet).symlink_to("busybox")
    for record in records:
        dest = str(record["destination"])
        target = root / dest.lstrip("/")
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(record["source"], target)
        # The self-bootstrap loader's compiled system search path is
        # /glibc-lab/prefix1/lib (verified with ld.so --help). Mirror the
        # exact same strict bytes there because this loader does not resolve
        # the build-tree $ORIGIN RPATH in the switch_root boot path.
        if ".so" in target.name:
            shutil.copy2(record["source"], root / "glibc-lab/prefix1/lib" / target.name)
    (root / "sbin/init").symlink_to("/usr/lib/systemd/systemd")
    (root / "usr/bin").mkdir(parents=True, exist_ok=True)
    (root / "usr/bin/systemctl").symlink_to("/usr/lib/systemd/systemctl")
    write(root / "etc/machine-id", machine_id + "\n")
    write(root / "etc/hostname", "aos-systemd-diagnostic\n")
    write(root / "etc/passwd", "root:x:0:0:root:/root:/bin/sh\n")
    write(root / "etc/group", "root:x:0:\n")
    write(root / "etc/shadow", "root::19723:0:99999:7:::\n", 0o600)
    write(root / "etc/os-release", 'NAME="AOS"\nID=aos\nVERSION_ID="systemd-255-diagnostic"\nPRETTY_NAME="AOS strict-chain systemd 255 diagnostic"\n')
    write(root / "etc/aos-release", 'ID=aos\nPRETTY_NAME="AOS strict-chain systemd 255 diagnostic"\nMACHINE_ID="' + machine_id + '"\n')
    write(root / "etc/systemd/system.conf", "[Manager]\nDefaultStandardOutput=null\nDefaultStandardError=inherit\nDefaultMemoryAccounting=no\nDefaultTasksAccounting=no\n")
    units = root / "usr/lib/systemd/system"
    write(units / "aos.target", "[Unit]\nDescription=AOS diagnostic minimal target (NOT basic.target)\nWants=aos-console.service\n")
    write(units / "aos-console.service", """[Unit]
Description=AOS diagnostic serial shell
DefaultDependencies=no
Conflicts=shutdown.target
Before=shutdown.target
[Service]
Type=simple
Environment=PS1="AOS_SYSTEMD_PROMPT> "
Environment=PATH=/bin:/sbin:/usr/bin:/usr/sbin
ExecStart=/bin/cttyhack /bin/sh -i
StandardInput=tty
StandardOutput=tty
StandardError=tty
TTYPath=/dev/ttyS0
Restart=on-failure
RestartSec=1s
KillSignal=SIGKILL
TimeoutStopSec=2s
[Install]
WantedBy=aos.target
""")
    (root / "etc/systemd/system/default.target").parent.mkdir(parents=True, exist_ok=True)
    (root / "etc/systemd/system/default.target").symlink_to("/usr/lib/systemd/system/aos.target")
    (root / "etc/systemd/system/sysinit.target").symlink_to("/usr/lib/systemd/system/aos.target")
    (root / "etc/systemd/system/basic.target").symlink_to("/usr/lib/systemd/system/aos.target")
    write(units / "shutdown.target", """[Unit]
Description=AOS diagnostic shutdown transaction (minimal subset)
DefaultDependencies=no
Conflicts=aos.target aos-console.service
After=aos.target aos-console.service
AllowIsolate=yes
""")
    write(units / "poweroff.target", """[Unit]
Description=AOS minimal poweroff target
DefaultDependencies=no
Requires=systemd-poweroff.service
After=systemd-poweroff.service
AllowIsolate=yes
JobTimeoutSec=30s
JobTimeoutAction=poweroff-force
""")
    write(units / "final.target", "[Unit]\nDescription=AOS diagnostic final target\nDefaultDependencies=no\nAfter=shutdown.target\n")
    write(units / "systemd-poweroff.service", """[Unit]
Description=AOS strict-chain graceful poweroff marker
DefaultDependencies=no
Requires=shutdown.target final.target
After=shutdown.target final.target
SuccessAction=poweroff-force
""")
    write(root / "etc/aos-boundary.txt", "DIAGNOSTIC_MINIMAL_TARGET=yes\nBASIC_TARGET_NOT_PROVIDED=yes\nNETWORKD_UDEV_JOURNALD_NOT_PROVIDED=yes\n")


def main() -> int:
    """Parse arguments, construct a temporary rootfs, then atomically publish it."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--systemd-build", required=True, type=Path)
    parser.add_argument("--strict-lib-dir", required=True, action="append", type=Path)
    parser.add_argument("--busybox", required=True, type=Path)
    parser.add_argument("--busybox-sha256", default="892e0c5e90691988cb7bcfd1bf4f7367a33be4f7f8012b31b5e998ee685d9d05")
    parser.add_argument("--machine-id", help="32 lowercase hex characters; random when omitted")
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    machine_id = args.machine_id or secrets.token_hex(16)
    if re.fullmatch(r"[0-9a-f]{32}", machine_id) is None:
        parser.error("--machine-id must contain exactly 32 lowercase hexadecimal characters")
    build = args.systemd_build.resolve(strict=True)
    strict_dirs = [p.resolve(strict=True) for p in args.strict_lib_dir]
    busybox = args.busybox.resolve(strict=True)
    output = args.output.absolute()
    if output.exists():
        raise RuntimeError(f"output already exists: {output}")
    if sha256(busybox) != args.busybox_sha256:
        raise RuntimeError("BusyBox SHA-256 mismatch")
    for name, expected in (
        ("systemd", SYSTEMD_SHA256), ("systemctl", SYSTEMCTL_SHA256),
        ("systemd-executor", EXECUTOR_SHA256), ("systemd-shutdown", SHUTDOWN_SHA256),
    ):
        if sha256(build / name) != expected:
            raise RuntimeError(f"pinned {name} SHA-256 mismatch")
    roots = allowed_roots(build, strict_dirs)
    seeds = [build / "systemd", build / "systemctl", build / "systemd-shutdown", build / "systemd-executor"]
    for seed in seeds:
        if not seed.is_file():
            raise RuntimeError(f"missing strict build artifact: {seed}")
    libraries, records = walk(roots, seeds)
    # Internal systemd libraries must retain $ORIGIN-relative layout.
    build_records = []
    for record in records:
        source = Path(str(record["source"]))
        if under(source, build):
            if source.name in ("systemd-executor", "systemd-shutdown"):
                record["destination"] = "/glibc-lab/sysroot/lib/systemd/" + source.name
            else:
                record["destination"] = "/usr/lib/systemd/" + str(source.relative_to(build))
        if ".so" in Path(str(record["source"])).name:
            record["loader_default_destination"] = "/glibc-lab/prefix1/lib/" + Path(str(record["destination"])).name
        build_records.append(record)
    output.parent.mkdir(parents=True, exist_ok=True)
    staging = Path(tempfile.mkdtemp(prefix=".systemd-rootfs-", dir=output.parent))
    try:
        emit_files(staging, busybox, build_records, machine_id)
        provenance = {
            "format": "AOS_SYSTEMD_ROOTFS_FORMAT=1",
            "created_utc": dt.datetime.now(dt.timezone.utc).isoformat(),
            "systemd_build": str(build), "strict_lib_dirs": [str(p) for p in strict_dirs],
            "busybox": str(busybox), "busybox_sha256": args.busybox_sha256,
            "systemd_sha256": SYSTEMD_SHA256, "systemctl_sha256": SYSTEMCTL_SHA256,
            "systemd_executor_sha256": EXECUTOR_SHA256,
            "systemd_shutdown_sha256": SHUTDOWN_SHA256,
            "loader_sha256": LOADER_SHA256, "machine_id": machine_id,
            "compiler_evidence": "readelf .comment: GCC: (GNU) 15.2.0 for every ELF",
            "compiler_command_evidence": str(build / "build.ninja"),
            "host_or_distro_binaries": "none; source resolution restricted to explicit roots",
            "target": "aos.target diagnostic subset; NOT basic.target",
            "not_provided": ["systemd-networkd", "systemd-udevd", "systemd-journald", "systemd-logind", "getty", "fstab mount units"],
        }
        (staging / "provenance.json").write_text(json.dumps(provenance, indent=2) + "\n", encoding="utf-8")
        provenance_lines = ["AOS_SYSTEMD_ROOTFS_FORMAT=1"]
        provenance_lines.extend(f"{key}={value}" for key, value in provenance.items() if key != "format" and not isinstance(value, (list, dict)))
        (staging / "provenance.txt").write_text("\n".join(provenance_lines) + "\n", encoding="utf-8")
        (staging / "dependency-provenance.json").write_text(json.dumps(build_records, indent=2) + "\n", encoding="utf-8")
        lines = []
        for path in sorted(staging.rglob("*")):
            if path.is_file() and not path.is_symlink():
                lines.append(f"{sha256(path)}  {path.relative_to(staging)}\n")
        (staging / "SHA256SUMS").write_text("".join(lines), encoding="utf-8")
        staging.chmod(0o755)
        staging.rename(output)
    finally:
        if staging.exists():
            shutil.rmtree(staging)
    print(f"Built {output} with {len(build_records)} strict ELF records")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (RuntimeError, OSError, ValueError) as error:
        print(f"ERROR: {error}", file=sys.stderr)
        sys.exit(1)
