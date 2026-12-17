#!/usr/bin/env python3
"""P6-T3: assemble the networkd-enabled rootfs and the final QEMU image.

The accepted P5 rootfs/image builders are invoked read-only as subprocesses;
this script only adds the P6 network configuration and rewrites provenance so
that the added files are covered by SHA256SUMS.  It never touches the P5 image
or any already accepted tree.
"""

from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys

KERNEL_RELEASE_DEFAULT = "6.18.67"

# The DNS writer is a body-layer networking utility, not an agent component.
# Every external command it uses is a pinned BusyBox 1.36.1 applet symlink
# installed by the P5 rootfs builder.  No shell one-liner lives in a unit.
RESOLVCONF_SCRIPT = """#!/bin/sh
# AOS P6 body-layer helper: publish the DNS servers from systemd-networkd's
# DHCP leases into /etc/resolv.conf.  Provider of every command below:
# BusyBox 1.36.1 static applets (SHA-256
# 892e0c5e90691988cb7bcfd1bf4f7367a33be4f7f8012b31b5e998ee685d9d05).
# No systemd-resolved, no nss-resolve, no agent logic.
set -eu
out=/etc/resolv.conf
tmp=/run/aos-resolv.conf.$$
: > "$tmp"
if [ -d /run/systemd/netif/leases ]; then
    for lease in /run/systemd/netif/leases/*; do
        [ -f "$lease" ] || continue
        /usr/bin/grep '^DNS=' "$lease" | /usr/bin/sed 's/^DNS=//' \\
            | /usr/bin/tr ' ' '\\n' | /usr/bin/grep -v '^$' || true
    done | /usr/bin/sort -u | while read -r dns; do
        /usr/bin/printf 'nameserver %s\\n' "$dns" >> "$tmp"
    done
fi
if [ ! -s "$tmp" ]; then
    /usr/bin/printf '# AOS P6: no DHCP DNS lease yet\\n' > "$tmp"
fi
/usr/bin/chmod 0644 "$tmp"
/usr/bin/mv -f "$tmp" "$out"
"""

RESOLVCONF_SERVICE = """[Unit]
Description=AOS P6 resolv.conf from systemd-networkd DHCP leases
After=network-online.target
Wants=network-online.target

[Service]
Type=oneshot
ExecStart=/usr/bin/aos-resolvconf
RemainAfterExit=yes

[Install]
WantedBy=multi-user.target
"""

RESOLVCONF_PATH = """[Unit]
Description=Watch systemd-networkd DHCP leases for DNS changes

[Path]
PathChanged=/run/systemd/netif/leases
Unit=aos-resolvconf.service

[Install]
WantedBy=multi-user.target
"""


def sha256_file(path: Path) -> str:
    """Return the hex SHA-256 of one file."""
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def write_text(path: Path, content: str, mode: int = 0o644) -> None:
    """Write a UTF-8 file with an explicit mode, creating parents."""
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")
    path.chmod(mode)


def run_logged(command: list[str], log_path: Path) -> None:
    """Run one build step, teeing its output into an evidence log."""
    print("+ " + " ".join(command), flush=True)
    result = subprocess.run(command, text=True, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT)
    log_path.write_text(result.stdout, encoding="utf-8")
    print(result.stdout, flush=True)
    if result.returncode != 0:
        raise RuntimeError(f"command failed ({result.returncode}): {command[0]}")


def prepare_sysroot(sysroot: Path, units: Path, busybox: Path) -> dict[str, str]:
    """Install P6 network configuration into the isolated sysroot."""
    digest: dict[str, str] = {}

    def install(source: Path | None, destination: Path, content: str | None,
                mode: int = 0o644) -> None:
        if content is not None:
            write_text(destination, content, mode)
        else:
            assert source is not None
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, destination)
            destination.chmod(mode)
        digest[str(destination.relative_to(sysroot))] = sha256_file(destination)

    install(units / "10-eth-dhcp.network",
            sysroot / "etc/systemd/network/10-eth-dhcp.network", None)
    install(units / "wpa_supplicant.conf",
            sysroot / "etc/wpa_supplicant/wpa_supplicant.conf", None)
    install(units / "wpa_supplicant@.service",
            sysroot / "usr/lib/systemd/system/wpa_supplicant@.service", None)
    install(None, sysroot / "usr/bin/aos-resolvconf", RESOLVCONF_SCRIPT, 0o755)
    install(None, sysroot / "usr/lib/systemd/system/aos-resolvconf.service",
            RESOLVCONF_SERVICE)
    install(None, sysroot / "usr/lib/systemd/system/aos-resolvconf.path",
            RESOLVCONF_PATH)

    # BusyBox is installed later by the accepted P5 builder; these relative
    # applet links are stable because /usr/bin/busybox will exist in the image.
    for applet in ("ip", "ping", "ping6"):
        link = sysroot / "usr/bin" / applet
        if link.is_symlink() or link.exists():
            link.unlink()
        link.symlink_to("busybox")
        digest[str(link.relative_to(sysroot))] = "symlink:busybox"

    wants = sysroot / "etc/systemd/system/multi-user.target.wants"
    wants.mkdir(parents=True, exist_ok=True)
    for unit in ("systemd-networkd.service", "systemd-networkd.socket",
                 "aos-resolvconf.service", "aos-resolvconf.path"):
        source = sysroot / "usr/lib/systemd/system" / unit
        if not source.exists():
            raise RuntimeError(f"missing enabled unit: {source}")
        link = wants / unit
        if link.is_symlink() or link.exists():
            link.unlink()
        link.symlink_to(f"/usr/lib/systemd/system/{unit}")
        digest[str(link.relative_to(sysroot))] = f"symlink:{link.readlink()}"

    # -Dresolve=false means systemd ships no stub-resolv.conf here.  Replace
    # any inherited symlink with a real file that the P6 helper owns.
    resolv = sysroot / "etc/resolv.conf"
    if resolv.is_symlink() or resolv.exists():
        resolv.unlink()
    install(None, resolv, "# AOS P6: managed by /usr/bin/aos-resolvconf\n")
    if sha256_file(busybox) != (
            "892e0c5e90691988cb7bcfd1bf4f7367a33be4f7f8012b31b5e998ee685d9d05"):
        raise RuntimeError("BusyBox input does not match the pinned SHA-256")
    return digest


def rewrite_rootfs_provenance(rootfs: Path, metadata_path: Path) -> None:
    """Internal root-owned pass: annotate provenance and rebuild SHA256SUMS."""
    metadata = json.loads(metadata_path.read_text(encoding="utf-8"))
    provenance_path = rootfs / "provenance.json"
    provenance = json.loads(provenance_path.read_text(encoding="utf-8"))
    provenance["phase"] = "P6 网络闭环 (networkd + wpa_supplicant)"
    provenance["p6"] = metadata

    text_path = rootfs / "provenance.txt"
    lines = [f"{key}={value}\n" for key, value in provenance.items()
             if not isinstance(value, (list, dict))]
    # prepare-vm.sh requires the bare marker line (P5 wrote it separately
    # from the `format=` scalar); keep it verbatim for compatibility.
    lines.append("AOS_STRICT_BASE_ROOTFS_FORMAT=1\n")
    lines.append("AOS_P6_NETWORK_ROOTFS_FORMAT=1\n")
    text_path.write_text("".join(lines), encoding="utf-8")

    dependency_path = rootfs / "dependency-provenance.json"
    records = json.loads(dependency_path.read_text(encoding="utf-8"))
    for record in records:
        if record.get("source_kind") == "sysroot3":
            record["source_kind"] = "sysroot-p6"
        destination = str(record.get("destination", ""))
        if destination in ("/usr/sbin/wpa_supplicant", "/usr/bin/wpa_cli",
                           "/usr/lib/libnl-3.so.200",
                           "/usr/lib/libnl-genl-3.so.200"):
            record["p6_note"] = ("built in P6 with strict-chain m4/bison/flex; "
                                 "NLA_S8 mapped to NLA_U8 at compile time, source untouched")
        if destination in ("/usr/lib/systemd/systemd-networkd", "/usr/bin/networkctl",
                           "/usr/lib/systemd/systemd-networkd-wait-online"):
            record["p6_note"] = "rebuilt in P6 with -Dnetworkd=true; resolve remains disabled"
    dependency_path.write_text(json.dumps(records, indent=2) + "\n", encoding="utf-8")

    manifest = []
    for path in sorted(rootfs.rglob("*")):
        if path.is_symlink() or not path.is_file():
            continue
        if path.name == "SHA256SUMS":
            continue
        digest = hashlib.sha256()
        with path.open("rb") as stream:
            for chunk in iter(lambda: stream.read(1024 * 1024), b""):
                digest.update(chunk)
        manifest.append(f"{digest.hexdigest()}  {path.relative_to(rootfs)}\n")
    (rootfs / "SHA256SUMS").write_text("".join(manifest), encoding="utf-8")
    print(f"P6_ROOTFS_MANIFEST_OK {len(manifest)}")


def write_evidence_manifest(evidence: Path) -> int:
    """Write SHA256SUMS over every evidence file except itself."""
    lines = []
    for path in sorted(evidence.rglob("*")):
        if path.is_file() and path.name != "SHA256SUMS" and path.suffix != ".sock":
            lines.append(f"{sha256_file(path)}  {path.relative_to(evidence)}\n")
    (evidence / "SHA256SUMS").write_text("".join(lines), encoding="utf-8")
    return len(lines)


def main() -> int:
    """Build the P6 rootfs/image and record all provenance."""
    if len(sys.argv) >= 2 and sys.argv[1] == "--rebuild-manifest":
        rewrite_rootfs_provenance(Path(sys.argv[2]), Path(sys.argv[3]))
        return 0

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sysroot", required=True, type=Path)
    parser.add_argument("--busybox", required=True, type=Path)
    parser.add_argument("--modules", required=True, type=Path)
    parser.add_argument("--bundle", required=True, type=Path)
    parser.add_argument("--rootfs", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--kernel-release", default=KERNEL_RELEASE_DEFAULT)
    parser.add_argument("--evidence", required=True, type=Path)
    args = parser.parse_args()

    script_dir = Path(__file__).resolve().parent
    units = script_dir / "units"
    p5_rootfs_builder = script_dir.parent / "strict-base/build-rootfs.py"
    p5_image_builder = script_dir.parent / "strict-base/prepare-vm.sh"
    for path in (args.sysroot, args.busybox, args.modules, args.bundle,
                 units, p5_rootfs_builder, p5_image_builder):
        if not path.exists():
            raise RuntimeError(f"missing prerequisite: {path}")
    if args.rootfs.exists() or args.output.exists():
        raise RuntimeError("refusing to overwrite an existing rootfs or image")
    for artefact in ("usr/sbin/wpa_supplicant", "usr/bin/wpa_cli",
                     "usr/lib/systemd/systemd-networkd", "usr/bin/networkctl"):
        if not (args.sysroot / artefact).exists():
            raise RuntimeError(f"P6 sysroot lacks {artefact}")
    args.evidence.mkdir(parents=True, exist_ok=True)
    evidence = args.evidence.resolve()

    print("installing P6 network configuration into the isolated sysroot")
    config_digests = prepare_sysroot(args.sysroot.resolve(), units, args.busybox.resolve())
    config_path = evidence / "p6-config-sha256.json"
    config_path.write_text(json.dumps(config_digests, indent=2) + "\n", encoding="utf-8")

    run_logged(
        [sys.executable, str(p5_rootfs_builder),
         "--sysroot3", str(args.sysroot), "--busybox", str(args.busybox),
         "--modules", str(args.modules), "--kernel-release", args.kernel_release,
         "--output", str(args.rootfs)],
        evidence / "p5-rootfs-builder.log",
    )

    metadata = {
        "created_utc": dt.datetime.now(dt.timezone.utc).isoformat(),
        "sysroot": str(args.sysroot),
        "networkd": "systemd 255.7 rebuilt with -Dnetworkd=true; resolve=false",
        "wpa_supplicant": "2.12.2, CONFIG_TLS=internal, CONFIG_WPA_CLI_EDIT=y",
        "libnl": "3.2.25, -DNLA_S8=NLA_U8 compile-time alias, source untouched",
        "dns_helper_provider": ("BusyBox 1.36.1 static applets; "
                                "/usr/bin/aos-resolvconf is body-layer only"),
        "dhcp": "systemd-networkd DHCP=ipv4 (no BusyBox udhcpc)",
        "config_sha256": config_digests,
        "bpf": "DEFERRED / UNVERIFIED; unchanged from P5",
        "host_binaries": "none",
    }
    metadata_path = evidence / "rootfs-p6-metadata.json"
    metadata_path.write_text(json.dumps(metadata, indent=2) + "\n", encoding="utf-8")
    subprocess.run(
        ["sudo", "-n", sys.executable, str(Path(__file__).resolve()),
         "--rebuild-manifest", str(args.rootfs), str(metadata_path)],
        check=True,
    )

    run_logged(
        ["/bin/sh", str(p5_image_builder), "--bundle", str(args.bundle),
         "--rootfs", str(args.rootfs), "--output", str(args.output),
         "--size-mib", "1024"],
        evidence / "p5-image-builder.log",
    )

    image_sha = sha256_file(args.output)
    provenance_text = Path(str(args.output) + ".provenance.txt")
    uuid_line = next((line for line in provenance_text.read_text(
        encoding="utf-8").splitlines() if line.startswith("rootfs_uuid=")), "")
    image_provenance = {
        "format": "AOS_P6_NETWORK_IMAGE_FORMAT=1",
        "created_utc": dt.datetime.now(dt.timezone.utc).isoformat(),
        "phase": "P6 网络闭环",
        "image": str(args.output),
        "image_sha256": image_sha,
        "root_uuid": uuid_line.split("=", 1)[1] if "=" in uuid_line else "",
        "rootfs": str(args.rootfs),
        "rootfs_sha256": sha256_file(args.rootfs / "SHA256SUMS"),
        "kernel_bundle": str(args.bundle),
        "kernel_bundle_manifest_sha256": sha256_file(args.bundle / "SHA256SUMS"),
        "rootfs_p6": metadata,
        "filesystem": "ext4",
        "base_write_policy": "QEMU snapshot=on or overlay only",
        "boot_boundary": "QEMU only; no kexec, no flashing, no real hardware",
        "bpf": "DEFERRED / UNVERIFIED; kernel unchanged from P5",
    }
    image_provenance_path = Path(str(args.output) + ".provenance.json")
    image_provenance_path.write_text(
        json.dumps(image_provenance, indent=2) + "\n", encoding="utf-8")

    # The P5 builder already wrote a manifest for the raw image.  Extend it so
    # the image provenance is covered by the same SHA256SUMS file.
    manifest_path = Path(str(args.output) + ".SHA256SUMS")
    manifest_lines = [line.rstrip("\n")
                      for line in manifest_path.read_text(encoding="utf-8").splitlines()]
    for extra in (image_provenance_path, provenance_text):
        manifest_lines.append(f"{sha256_file(extra)}  {extra.name}")
    manifest_path.write_text("\n".join(manifest_lines) + "\n", encoding="utf-8")

    evidence_provenance = {
        "format": "AOS_P6_NETWORK_EVIDENCE_FORMAT=1",
        "created_utc": dt.datetime.now(dt.timezone.utc).isoformat(),
        "rootfs": str(args.rootfs),
        "rootfs_manifest_sha256": sha256_file(args.rootfs / "SHA256SUMS"),
        "image": str(args.output),
        "image_sha256": image_sha,
        "image_manifest": str(manifest_path),
        "image_manifest_sha256": sha256_file(manifest_path),
        "p6": metadata,
    }
    (evidence / "provenance.json").write_text(
        json.dumps(evidence_provenance, indent=2) + "\n", encoding="utf-8")
    count = write_evidence_manifest(evidence)
    print(f"P6_IMAGE_SHA256={image_sha}")
    print(f"P6_EVIDENCE_MANIFEST_OK={count}")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (RuntimeError, OSError, ValueError, subprocess.CalledProcessError) as error:
        print(f"ERROR: {error}", file=sys.stderr)
        sys.exit(1)
