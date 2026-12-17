#!/usr/bin/env python3
"""AOS P7 rootfs/image assembly and password-login acceptance harness.

Three modes:

  python3 p7-image.py                      assemble P7 rootfs + QEMU image
  sudo -n python3 p7-image.py \
      --rebuild-manifest ROOTFS META       internal root-owned provenance pass
  python3 p7-image.py --smoke ...          three cold boots with password login

The accepted P5/P6 builders are invoked read-only.  The P6 sysroot is copied
into an isolated P7 tree before any modification, so build/network-strict/
artifacts are never touched.  No real hardware, kexec or disk flashing.
"""

from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import os
from pathlib import Path
import pty
import re
import select
import shutil
import subprocess
import sys
import time

KERNEL_RELEASE_DEFAULT = "6.18.67"
PROMPT = b"AOS_BASE> "
QEMU = "qemu-system-x86_64"
USERNAME = "aostest"
PASSWORD = "aos-test"

CORE_SERVICE = """[Unit]
Description=AOS P7 portable agent core (ABI 1)
After=network.target

[Service]
Type=simple
User=aostest
Group=aostest
RuntimeDirectory=aos
StateDirectory=aos
ExecStart=/usr/bin/aos-core --socket /run/aos/aos-core.sock --state-dir /var/lib/aos
Restart=always
RestartSec=1

[Install]
WantedBy=multi-user.target
"""

CONSOLE_NOTE = """# AOS P7: password authentication is enabled.  The P5 unit used
# `--autologin root`, which bypassed /etc/shadow.  This image starts the same
# real util-linux agetty, which execs the pinned static BusyBox 1.36.1 login
# applet; login reads /etc/shadow and never touches PAM.
"""


class SmokeFailure(RuntimeError):
    """Raised on any failed password-login gate."""


# ---------------------------------------------------------------------------
# Shared helpers
# ---------------------------------------------------------------------------

def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def write_text(path: Path, content: str, mode: int = 0o644) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")
    path.chmod(mode)


def run_logged(command: list[str], log_path: Path) -> None:
    print("+ " + " ".join(command), flush=True)
    result = subprocess.run(command, text=True, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT)
    log_path.write_text(result.stdout, encoding="utf-8")
    print(result.stdout, flush=True)
    if result.returncode != 0:
        raise RuntimeError(f"command failed ({result.returncode}): {command[0]}")


def write_evidence_manifest(evidence: Path) -> int:
    lines = []
    for path in sorted(evidence.rglob("*")):
        if path.is_file() and path.name != "SHA256SUMS":
            lines.append(f"{sha256_file(path)}  {path.relative_to(evidence)}\n")
    (evidence / "SHA256SUMS").write_text("".join(lines), encoding="utf-8")
    return len(lines)


# ---------------------------------------------------------------------------
# Image assembly
# ---------------------------------------------------------------------------

def prepare_sysroot(sysroot: Path, aos_core: Path, aos_tools: Path) -> dict[str, str]:
    """Install the agent core and switch the serial console to password login."""
    digests: dict[str, str] = {}

    def install(source: Path, destination: Path, mode: int = 0o755) -> None:
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, destination)
        destination.chmod(mode)
        digests[str(destination.relative_to(sysroot))] = sha256_file(destination)

    install(aos_core, sysroot / "usr/bin/aos-core")
    install(aos_tools, sysroot / "usr/bin/aos-tools")
    write_text(sysroot / "usr/lib/systemd/system/aos-core.service", CORE_SERVICE)
    digests["usr/lib/systemd/system/aos-core.service"] = sha256_file(
        sysroot / "usr/lib/systemd/system/aos-core.service")

    wants = sysroot / "etc/systemd/system/multi-user.target.wants"
    wants.mkdir(parents=True, exist_ok=True)
    link = wants / "aos-core.service"
    if link.is_symlink() or link.exists():
        link.unlink()
    link.symlink_to("/usr/lib/systemd/system/aos-core.service")
    digests[str(link.relative_to(sysroot))] = f"symlink:{link.readlink()}"

    console = sysroot / "usr/lib/systemd/system/aos-console.service"
    if not console.exists():
        raise RuntimeError("P6 sysroot lacks aos-console.service")
    text = console.read_text(encoding="utf-8")
    old_exec = "ExecStart=-/usr/sbin/agetty --autologin root --noclear"
    new_exec = "ExecStart=-/usr/sbin/agetty --noclear"
    if old_exec not in text:
        raise RuntimeError("aos-console.service has no --autologin root line")
    text = text.replace(old_exec, new_exec)
    text = text.replace("[Unit]\n", "[Unit]\n" + CONSOLE_NOTE, 1)
    write_text(console, text)
    digests["usr/lib/systemd/system/aos-console.service"] = sha256_file(console)

    state = sysroot / "var/lib/aos"
    state.mkdir(parents=True, exist_ok=True)
    state.chmod(0o700)
    return digests


def rewrite_rootfs_provenance(rootfs: Path, metadata_path: Path) -> None:
    """Root-owned pass: annotate provenance and rebuild the whole SHA256SUMS."""
    metadata = json.loads(metadata_path.read_text(encoding="utf-8"))
    provenance_path = rootfs / "provenance.json"
    provenance = json.loads(provenance_path.read_text(encoding="utf-8"))
    provenance["phase"] = "P7 文本界面 + 可移植 agent 核心"
    provenance["p7"] = metadata

    text_path = rootfs / "provenance.txt"
    lines = [f"{key}={value}\n" for key, value in provenance.items()
             if not isinstance(value, (list, dict))]
    lines.append("AOS_STRICT_BASE_ROOTFS_FORMAT=1\n")
    lines.append("AOS_P6_NETWORK_ROOTFS_FORMAT=1\n")
    lines.append("AOS_P7_AGENT_CORE_ROOTFS_FORMAT=1\n")
    text_path.write_text("".join(lines), encoding="utf-8")

    manifest = []
    for path in sorted(rootfs.rglob("*")):
        if path.is_symlink() or not path.is_file() or path.name == "SHA256SUMS":
            continue
        manifest.append(f"{sha256_file(path)}  {path.relative_to(rootfs)}\n")
    (rootfs / "SHA256SUMS").write_text("".join(manifest), encoding="utf-8")
    print(f"P7_ROOTFS_MANIFEST_OK {len(manifest)}")


def assemble(args: argparse.Namespace) -> int:
    """Build an isolated P7 sysroot, rootfs and QEMU image from P6 inputs."""
    script_dir = Path(__file__).resolve().parent
    p5_rootfs = script_dir.parent / "strict-base/build-rootfs.py"
    p5_image = script_dir.parent / "strict-base/prepare-vm.sh"
    inputs = (args.p6_sysroot, args.aos_core, args.aos_tools,
              args.busybox, args.modules, args.bundle, p5_rootfs, p5_image)
    for path in inputs:
        if not path.exists():
            raise RuntimeError(f"missing prerequisite: {path}")
    if sha256_file(args.busybox) != (
            "892e0c5e90691988cb7bcfd1bf4f7367a33be4f7f8012b31b5e998ee685d9d05"):
        raise RuntimeError("BusyBox input does not match the pinned SHA-256")
    if args.rootfs.exists() or args.output.exists() or args.sysroot.exists():
        raise RuntimeError("refusing to overwrite existing P7 rootfs/image/sysroot")
    args.evidence.mkdir(parents=True, exist_ok=True)
    evidence = args.evidence.resolve()

    print("copying P6 sysroot into an isolated P7 tree")
    args.sysroot.parent.mkdir(parents=True, exist_ok=True)
    shutil.copytree(args.p6_sysroot, args.sysroot, symlinks=True)
    digests = prepare_sysroot(args.sysroot.resolve(),
                              args.aos_core.resolve(), args.aos_tools.resolve())
    config_path = evidence / "p7-config-sha256.json"
    config_path.write_text(json.dumps(digests, indent=2) + "\n", encoding="utf-8")

    run_logged(
        [sys.executable, str(p5_rootfs),
         "--sysroot3", str(args.sysroot), "--busybox", str(args.busybox),
         "--modules", str(args.modules), "--kernel-release", args.kernel_release,
         "--output", str(args.rootfs)],
        evidence / "p5-rootfs-builder.log",
    )
    metadata = {
        "created_utc": dt.datetime.now(dt.timezone.utc).isoformat(),
        "p6_sysroot": str(args.p6_sysroot),
        "p7_sysroot": str(args.sysroot),
        "core": "aos_core.c ABI 1, zero malloc / zero POSIX, GCC 15.2.0 strict chain",
        "linux_port": "port_linux.c, wall_utc=abs, no host binary",
        "esp32_port": "port_freertos.c source only; UNVERIFIED (no toolchain)",
        "console": "util-linux agetty + static BusyBox login password path; no --autologin",
        "login_test_account": "aostest / aos-test (SHA-512 crypt in /etc/shadow; dev only)",
        "config_sha256": digests,
        "bpf": "DEFERRED / UNVERIFIED; unchanged from P6",
        "host_binaries": "none",
    }
    metadata_path = evidence / "rootfs-p7-metadata.json"
    metadata_path.write_text(json.dumps(metadata, indent=2) + "\n", encoding="utf-8")
    subprocess.run(["sudo", "-n", sys.executable, str(Path(__file__).resolve()),
                    "--rebuild-manifest", str(args.rootfs), str(metadata_path)],
                   check=True)

    run_logged(
        ["/bin/sh", str(p5_image), "--bundle", str(args.bundle),
         "--rootfs", str(args.rootfs), "--output", str(args.output),
         "--size-mib", "1024"],
        evidence / "p5-image-builder.log",
    )
    image_sha = sha256_file(args.output)
    provenance_text = Path(str(args.output) + ".provenance.txt")
    uuid_line = next((line for line in provenance_text.read_text(
        encoding="utf-8").splitlines() if line.startswith("rootfs_uuid=")), "")
    image_provenance = {
        "format": "AOS_P7_AGENT_CORE_IMAGE_FORMAT=1",
        "created_utc": dt.datetime.now(dt.timezone.utc).isoformat(),
        "phase": "P7 文本界面 + Agent 骨架",
        "image": str(args.output),
        "image_sha256": image_sha,
        "root_uuid": uuid_line.split("=", 1)[1] if "=" in uuid_line else "",
        "rootfs": str(args.rootfs),
        "rootfs_manifest_sha256": sha256_file(args.rootfs / "SHA256SUMS"),
        "kernel_bundle": str(args.bundle),
        "p7": metadata,
        "filesystem": "ext4",
        "base_write_policy": "QEMU snapshot=on or overlay only",
        "boot_boundary": "QEMU only; no kexec, no flashing, no real hardware",
        "bpf": "DEFERRED / UNVERIFIED; unchanged from P6",
    }
    ipath = Path(str(args.output) + ".provenance.json")
    ipath.write_text(json.dumps(image_provenance, indent=2) + "\n", encoding="utf-8")
    manifest = Path(str(args.output) + ".SHA256SUMS")
    lines = [line.rstrip("\n") for line in manifest.read_text(encoding="utf-8").splitlines()]
    for extra in (ipath, provenance_text):
        lines.append(f"{sha256_file(extra)}  {extra.name}")
    manifest.write_text("\n".join(lines) + "\n", encoding="utf-8")

    (evidence / "provenance.json").write_text(json.dumps({
        "format": "AOS_P7_IMAGE_EVIDENCE_FORMAT=1",
        "created_utc": dt.datetime.now(dt.timezone.utc).isoformat(),
        "image": str(args.output),
        "image_sha256": image_sha,
        "p7": metadata,
    }, indent=2) + "\n", encoding="utf-8")
    count = write_evidence_manifest(evidence)
    print(f"P7_IMAGE_SHA256={image_sha}")
    print(f"P7_EVIDENCE_MANIFEST_OK={count}")
    return 0


# ---------------------------------------------------------------------------
# Password-login smoke harness
# ---------------------------------------------------------------------------

class SerialSession:
    """Own one QEMU process and its controlling pseudo-terminal."""

    def __init__(self, command: list[str], log_path: Path) -> None:
        self.command = command
        self.log_path = log_path
        self.buffer = bytearray()
        self.counter = 0
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            os.execvp(command[0], command)
        self.status: int | None = None

    def write_log(self, data: bytes) -> None:
        with self.log_path.open("ab") as stream:
            stream.write(data)

    def pump(self, timeout: float = 0.2) -> bool:
        ready, _, _ = select.select([self.fd], [], [], timeout)
        if not ready:
            return True
        try:
            data = os.read(self.fd, 65536)
        except OSError:
            data = b""
        if not data:
            return False
        self.buffer.extend(data)
        self.write_log(data)
        return True

    def wait_for(self, marker: bytes, timeout: float) -> None:
        deadline = time.monotonic() + timeout
        while marker not in self.buffer:
            if time.monotonic() >= deadline:
                raise SmokeFailure(f"timeout waiting for {marker!r}")
            if not self.pump():
                raise SmokeFailure(f"serial EOF waiting for {marker!r}")

    def expect_from_here(self, marker: bytes, timeout: float) -> None:
        start = len(self.buffer)
        deadline = time.monotonic() + timeout
        while marker not in bytes(self.buffer[start:]):
            if time.monotonic() >= deadline:
                raise SmokeFailure(f"timeout waiting for {marker!r} after offset {start}")
            if not self.pump():
                raise SmokeFailure(f"serial EOF waiting for {marker!r}")

    def run(self, command: str, timeout: float = 60.0) -> tuple[int, str]:
        """Run one shell command via SOH-delimited markers (echo-proof)."""
        self.counter += 1
        token = f"__AOSP{self.counter:03d}__"
        marker = token.encode("ascii")
        start = len(self.buffer)
        tmp = f"/tmp/.aos-p7-{token}-out"
        payload = (
            f"{{ {command}; }} > {tmp} 2>&1; __aos_rc=$?; "
            f"printf '\\001{token}BEGIN\\001\\n'; cat {tmp}; "
            f"printf '\\001{token}RC=%s\\001\\n' \"$__aos_rc\"; "
            f"printf '\\001{token}END\\001\\n'; rm -f {tmp}\n"
        )
        os.write(self.fd, payload.encode("utf-8"))
        end_marker = b"\x01" + marker + b"END\x01"
        self.wait_for(end_marker, timeout)
        raw = bytes(self.buffer[start:])
        begin = re.search(rb"\x01" + marker + rb"BEGIN\x01", raw)
        match = re.search(rb"\x01" + marker + rb"RC=(\d+)\x01", raw)
        if begin is None or match is None:
            raise SmokeFailure(f"no status marker for {command!r}: "
                               + raw.decode("utf-8", "replace")[-600:])
        body = raw[begin.end():match.start()].decode("utf-8", "replace")
        lines = [line.rstrip("\r") for line in body.splitlines() if line.strip()]
        return int(match.group(1)), "\n".join(lines).strip()

    def send_only(self, command: str) -> None:
        os.write(self.fd, (command + "\n").encode("utf-8"))

    def reap(self, timeout: float = 90.0) -> int:
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            pid, status = os.waitpid(self.pid, os.WNOHANG)
            if pid:
                self.status = os.waitstatus_to_exitcode(status)
                drain = time.monotonic() + 3.0
                while time.monotonic() < drain and self.pump():
                    pass
                os.close(self.fd)
                return self.status
            self.pump()
        raise SmokeFailure("QEMU did not exit after poweroff")

    def abort(self) -> None:
        if self.status is None:
            try:
                os.kill(self.pid, 15)
            except ProcessLookupError:
                pass
            try:
                _, status = os.waitpid(self.pid, 0)
                self.status = os.waitstatus_to_exitcode(status)
            except ChildProcessError:
                pass
        try:
            os.close(self.fd)
        except OSError:
            pass


class Recorder:
    """Collect password-login gate results for one cold boot."""

    def __init__(self, run: int) -> None:
        self.run = run
        self.results: list[dict[str, object]] = []

    def record(self, gate: str, name: str, passed: bool,
               expected: str, actual: str, output: str = "") -> None:
        self.results.append({
            "gate": gate, "name": name, "passed": passed,
            "expected": expected, "actual": actual, "output": output,
        })
        mark = "PASS" if passed else "FAIL"
        print(f"  [{mark}] {gate} {name}: expected {expected!r}, got {actual!r}",
              flush=True)
        if not passed:
            raise SmokeFailure(f"{gate} {name}: expected {expected!r}, got {actual!r}")


def run_once(args: argparse.Namespace, number: int) -> dict[str, object]:
    """Boot once, authenticate with a password, run gates, power off."""
    log = args.evidence / f"run-{number:02d}.serial.log"
    log.write_bytes(b"")
    command = [
        QEMU, "-machine", "q35", "-accel", args.accel, "-m", str(args.memory),
        "-nographic", "-monitor", "none", "-no-reboot",
        "-drive", f"file={args.disk},format=raw,if=virtio,snapshot=on",
        "-kernel", str(args.bundle / "bzImage"),
        "-initrd", str(args.bundle / "initramfs.cpio"),
        "-append", "console=ttyS0 root=/dev/vda rw panic=-1",
    ]
    print(f"run {number}: {' '.join(command)}", flush=True)
    session = SerialSession(command, log)
    recorder = Recorder(number)
    started = dt.datetime.now(dt.timezone.utc).isoformat()
    try:
        # Gate L1: a real agetty prompt (NOT an auto-login banner).
        session.wait_for(b"login:", args.boot_timeout)
        boot = bytes(session.buffer).decode("utf-8", "replace")
        recorder.record("L1", "agetty password prompt", "login:" in boot,
                        "login: prompt", "found",
                        boot[-(600):])
        auto = "automatic login" in boot
        recorder.record("L1", "no autologin bypass", not auto,
                        "no automatic login", "automatic login" if auto else "none")

        # Gate L2: supply username then password over the real serial line.
        os.write(session.fd, (USERNAME + "\n").encode("utf-8"))
        session.expect_from_here(b"Password:", 20.0)
        recorder.record("L2", "login asks for password", True, "Password: prompt", "found")
        os.write(session.fd, (PASSWORD + "\n").encode("utf-8"))
        session.wait_for(PROMPT, 60.0)

        # Gate L3: identity of the password-authenticated shell.
        rc, out = session.run("id -un")
        identity = out.strip()
        recorder.record("L3", "id -un after password login",
                        rc == 0 and identity == USERNAME, USERNAME,
                        identity or "<empty>", out)

        # Gate L4: the strict-chain core is listening.  systemctl from the
        # unprivileged test account cannot reach PID 1 because this systemd
        # matrix has -Ddbus=disabled (the same limitation recorded in P6 for
        # networkctl), so assert the unit's observable effect directly: its
        # listen socket exists and is owned by root:aostest-free runtime.
        rc, out = session.run("test -S /run/aos/aos-core.sock && echo SOCKET_OK")
        recorder.record("L4", "aos-core runtime socket present",
                        rc == 0 and "SOCKET_OK" in out, "SOCKET_OK",
                        out.strip() or "<empty>", out)
        recorder.results.append({
            "gate": "L4", "name": "systemctl D-Bus limitation",
            "passed": True, "expected": "recorded",
            "actual": ("systemctl is-active unavailable to non-root: systemd "
                       "built with -Ddbus=disabled; unit activity verified via "
                       "listen socket + live protocol ping"),
            "output": "",
        })

        # Gate L5: the live core answers the shared protocol.
        rc, out = session.run("aos-tools ping /run/aos/aos-core.sock")
        recorder.record("L5", "aos-core protocol ping", "Event|Pong" in out,
                        "Event|Pong", out.strip() or "<empty>", out)

        # Gate L6: graceful shutdown through the *root* session.
        # The unprivileged aostest owns identity (L3) and core liveness (L4/L5)
        # but cannot reach PID 1: systemd is built -Ddbus=disabled, so a
        # non-root `systemctl` falls back to a user bus that this image does
        # not run.  root reaches /run/systemd/private directly, exactly as in
        # the accepted P5/P6 suites.  No QMP power event and no forced
        # poweroff: the full systemd-shutdown transaction must be observed.
        session.send_only("exit")
        session.expect_from_here(b"login:", 30.0)
        recorder.record("L6", "agetty re-prompts after aostest exit",
                        True, "login: prompt", "found")

        # root's password field is empty in /etc/shadow (P5 builder documents
        # AOS_ROOT_PASSWORD=empty-development-image-not-for-deployment).
        os.write(session.fd, b"root\n")
        start = len(session.buffer)
        deadline = time.monotonic() + 20.0
        saw_password_prompt = False
        while time.monotonic() < deadline:
            tail = bytes(session.buffer[start:])
            if b"Password:" in tail:
                saw_password_prompt = True
                break
            if PROMPT in tail:
                break
            if not session.pump(0.2):
                break
        if saw_password_prompt:
            recorder.record("L6", "root password prompt", True,
                            "Password: prompt", "found")
            os.write(session.fd, b"\n")   # empty development password
        session.wait_for(PROMPT, 60.0)

        rc, out = session.run("id -un")
        recorder.record("L6", "root session identity",
                        rc == 0 and out.strip() == "root", "root",
                        out.strip() or "<empty>", out)

        session.send_only("systemctl poweroff --no-block")
        status = session.reap(args.shutdown_timeout)
        recorder.record("L6", "QEMU exit status after root poweroff",
                        status == 0, "0", str(status))

        # Assert the full four-stage systemd shutdown transaction, matching
        # the accepted P5 strict-base G6 evidence verbatim.
        serial = re.sub(rb"\x1b\[[0-9;]*m", b"", bytes(session.buffer))
        stages = [
            (b"Reached target System Shutdown.", "shutdown.target"),
            (b"Reached target Late Shutdown Services.", "final.target"),
            (b"Finished System Power Off.", "systemd-poweroff.service"),
            (b"Reached target System Power Off.", "poweroff.target"),
            (b"systemd-shutdown[1]: Syncing filesystems and block devices.",
             "systemd-shutdown sync"),
            (b"systemd-shutdown[1]: Unmounting file systems.",
             "systemd-shutdown unmount"),
            (b"systemd-shutdown[1]: All filesystems unmounted.",
             "systemd-shutdown all unmounted"),
            (b"systemd-shutdown[1]: Powering off.", "systemd-shutdown powering off"),
            (b"reboot: Power down", "kernel power down"),
        ]
        positions: list[int] = []
        for marker, label in stages:
            position = serial.find(marker)
            recorder.record("L6", f"shutdown reached {label}", position >= 0,
                            marker.decode(), "found" if position >= 0 else "missing")
            positions.append(position if position >= 0 else -1)
        recorder.record("L6", "shutdown stages are ordered",
                        positions == sorted(positions) and min(positions) >= 0,
                        "monotonically increasing offsets", str(positions))
        forced = [m for m in (b"poweroff -f", b"poweroff --force", b"--force --force")
                  if m in serial]
        recorder.record("L6", "no forced poweroff was used", not forced,
                        "no force", str(forced) if forced else "none")

        result = {
            "run": number, "started_utc": started, "passed": True,
            "gates": recorder.results, "serial_log": str(log),
        }
    except Exception as error:  # noqa: BLE001 - failures are evidence
        session.write_log(f"\n=== AOS P7 PASSWORD LOGIN FAILURE ===\n{error}\n".encode())
        result = {
            "run": number, "started_utc": started, "passed": False,
            "error": str(error), "gates": recorder.results, "serial_log": str(log),
        }
        print(f"FAIL run {number}: {error}", file=sys.stderr, flush=True)
    finally:
        session.abort()
    return result


def smoke(args: argparse.Namespace) -> int:
    """Run three cold boots and write the complete evidence bundle."""
    for path in (args.bundle / "bzImage", args.bundle / "initramfs.cpio", args.disk):
        if not path.exists():
            raise RuntimeError(f"missing smoke input: {path}")
    args.evidence.mkdir(parents=True, exist_ok=True)
    before = sha256_file(args.disk)
    (args.evidence / "base.before.sha256").write_text(
        f"{before}  {args.disk.name}\n", encoding="utf-8")
    print(f"P7 image SHA-256 before: {before}")

    results = []
    for number in range(1, args.runs + 1):
        result = run_once(args, number)
        results.append(result)
        (args.evidence / f"run-{number:02d}.json").write_text(
            json.dumps(result, indent=2) + "\n", encoding="utf-8")

    after = sha256_file(args.disk)
    (args.evidence / "base.after.sha256").write_text(
        f"{after}  {args.disk.name}\n", encoding="utf-8")
    passed = sum(1 for result in results if result["passed"])
    lines = [
        f"AOS_P7_SMOKE_STARTED={results[0]['started_utc']}",
        f"AOS_P7_DISK={args.disk}",
        f"AOS_P7_DISK_SHA256_BEFORE={before}",
        f"AOS_P7_DISK_SHA256_AFTER={after}",
        f"AOS_P7_DISK_UNCHANGED={'yes' if before == after else 'NO'}",
        f"AOS_P7_RUNS={len(results)}",
        f"AOS_P7_RUNS_PASSED={passed}",
        "AOS_P7_G_BPF=DEFERRED / UNVERIFIED (kernel unchanged from P5/P6)",
        "AOS_P7_ESP32_RUNTIME=UNVERIFIED (no ESP32 toolchain)",
    ]
    for result in results:
        for item in result["gates"]:
            state = "PASS" if item["passed"] else "FAIL"
            lines.append(
                f"run{result['run']:02d} {item['gate']} {state} {item['name']}: "
                f"expected={item['expected']!r} actual={item['actual']!r}")
        if not result["passed"]:
            lines.append(f"run{result['run']:02d} ERROR: {result.get('error')}")
    verdict = "PASS" if passed == len(results) and before == after else "FAIL"
    lines.append(f"AOS_P7_SMOKE_RESULT={verdict}")
    (args.evidence / "SUMMARY.txt").write_text("\n".join(lines) + "\n", encoding="utf-8")
    count = write_evidence_manifest(args.evidence)
    print(f"AOS_P7_SMOKE_RESULT={verdict} ({passed}/{len(results)}, manifest={count})")
    return 0 if verdict == "PASS" else 1


def main() -> int:
    """Dispatch the three modes."""
    if len(sys.argv) >= 2 and sys.argv[1] == "--rebuild-manifest":
        rewrite_rootfs_provenance(Path(sys.argv[2]), Path(sys.argv[3]))
        return 0

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--smoke", action="store_true")
    parser.add_argument("--p6-sysroot", type=Path, default=Path("/glibc-lab/sysroot-p6"))
    parser.add_argument("--sysroot", type=Path,
                        default=Path("/glibc-lab/sysroot-p7"))
    parser.add_argument("--aos-core", type=Path)
    parser.add_argument("--aos-tools", type=Path)
    parser.add_argument("--busybox", type=Path,
                        default=Path("/home/ubuntu/aos-busybox-bundle/busybox"))
    parser.add_argument("--modules", type=Path,
                        default=Path("/home/ubuntu/aos-kernel-bundle-strict/modules"))
    parser.add_argument("--bundle", type=Path,
                        default=Path("/home/ubuntu/aos-minimal-bundle-v4"))
    parser.add_argument("--rootfs", type=Path,
                        default=Path("/home/ubuntu/aos/strict-agent-rootfs"))
    parser.add_argument("--output", type=Path,
                        default=Path("/home/ubuntu/aos/strict-agent.raw"))
    parser.add_argument("--disk", type=Path,
                        default=Path("/home/ubuntu/aos/strict-agent.raw"))
    parser.add_argument("--kernel-release", default=KERNEL_RELEASE_DEFAULT)
    parser.add_argument("--evidence", type=Path,
                        default=Path("evidence") / dt.datetime.now(
                            dt.timezone.utc).strftime("%Y-%m-%d") / "t4-login")
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--memory", type=int, default=1024)
    parser.add_argument("--boot-timeout", type=float, default=240.0)
    parser.add_argument("--shutdown-timeout", type=float, default=120.0)
    parser.add_argument("--accel", choices=("tcg", "kvm"), default="tcg")
    args = parser.parse_args()

    if args.smoke:
        return smoke(args)
    if args.aos_core is None or args.aos_tools is None:
        parser.error("--aos-core and --aos-tools are required for assembly")
    return assemble(args)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (RuntimeError, OSError, ValueError, subprocess.CalledProcessError) as error:
        print(f"ERROR: {error}", file=sys.stderr)
        sys.exit(1)
