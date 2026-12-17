#!/usr/bin/env python3
"""Serial smoke runner for AOS minimal VM; stdlib-only, no expect dependency."""

import argparse
import datetime
import ipaddress
import os
import pathlib
import pty
import re
import secrets
import selectors
import shlex
import subprocess
import sys
import time

HERE = pathlib.Path(__file__).resolve().parent
SHELL_FILES = ["common.sh", "build-minimal-vm.sh", "init", "net", "run-qemu.sh", "prepare-disk.sh"]


def syntax_check() -> None:
    """Validate Python and POSIX-shell syntax without booting a VM."""
    compile(pathlib.Path(__file__).read_text(encoding="utf-8"), __file__, "exec")
    for name in SHELL_FILES:
        subprocess.run(["/bin/sh", "-n", str(HERE / name)], check=True)
    print("SYNTAX_PASS: Python and shell sources parsed")


def run_boot(
    command: list[str],
    log_dir: pathlib.Path,
    boot: int,
    timeout: float,
    require_disk_root: bool = False,
) -> None:
    """Drive one cold serial boot and save the complete transcript."""
    master, slave = pty.openpty()
    process = subprocess.Popen(
        command,
        stdin=slave,
        stdout=slave,
        stderr=slave,
        close_fds=True,
        start_new_session=True,
    )
    os.close(slave)
    selector = selectors.DefaultSelector()
    selector.register(master, selectors.EVENT_READ)
    transcript = bytearray()
    serial_buffer = bytearray()
    deadline = time.monotonic() + timeout

    def normalized() -> str:
        return serial_buffer.decode("utf-8", errors="replace").replace("\r", "")

    def read_serial() -> bool:
        """Read one available chunk; return False on EOF."""
        events = selector.select(timeout=0.25)
        if not events:
            return True
        try:
            chunk = os.read(master, 65536)
        except OSError:
            chunk = b""
        if not chunk:
            return False
        serial_buffer.extend(chunk)
        transcript.extend(chunk)
        return True

    def pump_until(pattern: str, description: str) -> re.Match[str]:
        """Wait for a normalized serial pattern without accepting command echoes."""
        while time.monotonic() < deadline:
            match = re.search(pattern, normalized(), re.MULTILINE)
            if match is not None:
                return match
            if not read_serial():
                raise RuntimeError(f"serial closed before {description}")
            if process.poll() is not None:
                # Drain any final kernel messages before declaring failure.
                if not read_serial():
                    raise RuntimeError(f"QEMU exited rc={process.returncode} before {description}")
        raise TimeoutError(f"timed out waiting for {description}")

    def run_command(line: str) -> str:
        """Run one command and require its unique standalone marker plus prompt."""
        nonce = secrets.token_hex(12)
        marker = f"AOS_DONE_{nonce}"
        start = len(normalized())
        # Split the marker in the echoed command so echo/history cannot satisfy it.
        command_line = f"{line}; printf '%s%s\\n' 'AOS_DONE_' '{nonce}'\n"
        os.write(master, command_line.encode())
        match = pump_until(rf"^{marker}\nAOS_PROMPT> ", f"command completion {marker}")
        return normalized()[start:match.end()]

    def poweroff() -> None:
        """Require a standalone sent marker, then clean QEMU exit; no log wording guess."""
        nonce = secrets.token_hex(12)
        marker = f"AOS_POWEROFF_{nonce}"
        os.write(master, f"printf '%s%s\\n' 'AOS_POWEROFF_' '{nonce}'; poweroff -f\n".encode())
        pump_until(rf"^{marker}$", "poweroff command marker")
        while time.monotonic() < deadline:
            if not read_serial():
                break
            if process.poll() is not None and not selector.select(timeout=0):
                break
        if process.poll() is None:
            try:
                process.wait(timeout=max(0.1, min(15.0, deadline - time.monotonic())))
            except subprocess.TimeoutExpired as error:
                raise RuntimeError("poweroff did not terminate QEMU") from error
        # Capture output emitted between the marker and process termination.
        while read_serial():
            if process.poll() is None:
                break

    try:
        pump_until(r"^AOS_REAL_SHELL_READY\nAOS_PROMPT> ", "real interactive shell prompt")
        outputs = {
            "command": run_command("printf 'AOS_SMOKE_CMD_OK\\n'"),
            "uname": run_command("uname -srm"),
            "mounts": run_command("cat /proc/mounts"),
            "network": run_command("net eth0"),
        }
        poweroff()
    finally:
        if process.poll() is None:
            try:
                process.wait(timeout=max(1.0, min(15.0, deadline - time.monotonic())))
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait(timeout=5)
        selector.close()
        os.close(master)
        stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%SZ")
        path = log_dir / f"boot-{boot}-{stamp}.log"
        path.write_bytes(transcript)
        print(f"SERIAL_LOG={path}")
    if process.returncode != 0:
        raise RuntimeError(f"QEMU exited rc={process.returncode}")
    text = transcript.decode("utf-8", errors="replace").replace("\r", "")
    begin = text.rfind("=== AOS_MINIMAL_IDENTITY_BEGIN ===")
    end = text.rfind("=== AOS_MINIMAL_IDENTITY_END ===")
    if begin < 0 or end <= begin:
        raise AssertionError("missing or incomplete AOS identity block")
    identity = text[begin:end]
    disk_failure_markers = ("AOS_DISK_MOUNT_FAILED=", "AOS_DISK_INIT_MISSING=")
    if require_disk_root and any(marker in text for marker in disk_failure_markers):
        raise AssertionError("disk root transition failed; initramfs fallback is not a disk PASS")
    dhcp_match = re.search(r"(?m)^AOS_DHCP=eth0 ip=(\S+) router=(\S+)$", outputs["network"])
    dhcp_valid = False
    if dhcp_match is not None:
        try:
            dhcp_valid = ipaddress.IPv4Address(dhcp_match.group(1)).packed != b"\0" * 4
        except ipaddress.AddressValueError:
            dhcp_valid = False
    checks = {
        "identity": "AOS_IDENTITY=aos" in identity,
        "pid1": bool(re.search(r"(?m)^AOS_PID1=1$", identity)),
        "uname": bool(re.search(r"(?m)^AOS_UNAME=Linux \S+ x86_64$", identity)),
        "hashes": bool(re.search(r"(?m)^[0-9a-f]{64}  /bin/busybox$", identity)),
        "proc": "proc /proc proc" in identity and "proc /proc proc" in outputs["mounts"],
        "sysfs": "sysfs /sys sysfs" in identity and "sysfs /sys sysfs" in outputs["mounts"],
        "devtmpfs": "devtmpfs /dev devtmpfs" in identity and "devtmpfs /dev devtmpfs" in outputs["mounts"],
        "command": bool(re.search(r"(?m)^AOS_SMOKE_CMD_OK$", outputs["command"])),
        "uname_command": bool(re.search(r"(?m)^Linux \S+ x86_64$", outputs["uname"])),
        "network": bool(re.search(r"(?m)^AOS_NET_BEGIN=eth0$", outputs["network"])) and dhcp_valid,
    }
    if require_disk_root:
        checks["disk_root"] = bool(
            re.search(r"(?m)^/dev/vda / ext4(?: |$)", identity)
        )
    failed = [name for name, ok in checks.items() if not ok]
    if failed:
        raise AssertionError("failed serial assertions: " + ", ".join(failed))
    if "AOS_NET_ERROR=" in outputs["network"]:
        raise AssertionError("network command failed; see serial log")
    print(f"BOOT_{boot}_ASSERTIONS_PASS={','.join(sorted(checks))}")


def main() -> int:
    """Parse arguments and run three cold boots unless explicitly in dry-run mode."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mode", choices=["direct-kernel", "disk", "uefi"], default="direct-kernel")
    parser.add_argument("--log-dir", type=pathlib.Path)
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument("--syntax-only", action="store_true")
    parser.add_argument("--boots", type=int, choices=[1, 3], default=3)
    parser.add_argument("--timeout", type=float, default=90.0)
    args, forwarded = parser.parse_known_args()
    if forwarded[:1] == ["--"]:
        forwarded = forwarded[1:]
    if args.syntax_only:
        syntax_check()
        return 0
    if args.log_dir is None:
        parser.error("--log-dir is required unless --syntax-only is used")
    args.log_dir.mkdir(parents=True, exist_ok=True)
    command = [str(HERE / "run-qemu.sh"), "--mode", args.mode, *forwarded]
    print("SMOKE_COMMAND=" + shlex.join(command))
    if args.dry_run:
        subprocess.run([*command, "--dry-run"], check=True)
        for boot in range(1, args.boots + 1):
            print(f"COLD_BOOT_{boot}={args.boots}")
        print("DRY_RUN_ONLY: artifacts validated; no QEMU process started; no runtime PASS claimed")
        return 0
    for boot in range(1, args.boots + 1):
        run_boot(
            command,
            args.log_dir,
            boot,
            args.timeout,
            require_disk_root=args.mode in {"disk", "uefi"},
        )
    print(f"SMOKE_PASS: {args.boots} cold boot(s), {args.mode}")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (AssertionError, RuntimeError, TimeoutError, subprocess.CalledProcessError) as error:
        print(f"SMOKE_FAIL: {error}", file=sys.stderr)
        sys.exit(1)
