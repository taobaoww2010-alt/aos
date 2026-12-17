#!/usr/bin/env python3
"""BPF runtime gate for the AOS minimal VM; stdlib-only, no expect dependency.

Kept separate from smoke-test.py on purpose: three clean cold boots prove the
P5 baseline, not that bpffs/cgroup2/unprivileged-bpf interfaces actually work.
"""

import argparse
import datetime
import os
import pathlib
import pty
import re
import secrets
import selectors
import subprocess
import time

HERE = pathlib.Path(__file__).resolve().parent


def config_value(config: pathlib.Path, name: str) -> str:
    try:
        lines = config.read_text(encoding="utf-8", errors="replace").splitlines()
    except OSError:
        return "missing"
    for line in lines:
        if line.startswith(name + "="):
            return line.split("=", 1)[1].strip()
        if line == "# " + name + " is not set":
            return "n"
    return "missing"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bundle", type=pathlib.Path, required=True)
    parser.add_argument("--log-dir", type=pathlib.Path, required=True)
    parser.add_argument("--timeout", type=float, default=180.0)
    args = parser.parse_args()

    bundle = args.bundle.resolve()
    for artifact in ("bzImage", "initramfs.cpio", "provenance.txt", "SHA256SUMS", "config"):
        if not (bundle / artifact).is_file():
            raise SystemExit(f"ERROR: bundle lacks {artifact}: {bundle}")
    args.log_dir.mkdir(parents=True, exist_ok=True)

    command = [str(HERE / "run-qemu.sh"), "--mode", "direct-kernel", "--bundle", str(bundle)]
    print("BPF_CHECK_COMMAND=" + " ".join(command), flush=True)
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
    deadline = time.monotonic() + args.timeout

    def normalized() -> str:
        return serial_buffer.decode("utf-8", errors="replace").replace("\r", "")

    def read_serial() -> bool:
        if not selector.select(timeout=0.25):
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

    def pump_until(pattern: str, description: str) -> re.Match:
        while time.monotonic() < deadline:
            match = re.search(pattern, normalized(), re.MULTILINE)
            if match is not None:
                return match
            if not read_serial():
                raise RuntimeError(f"serial closed before {description}")
            if process.poll() is not None and not read_serial():
                raise RuntimeError(f"QEMU exited rc={process.returncode} before {description}")
        raise TimeoutError(f"timed out waiting for {description}")

    def run_command(line: str) -> str:
        nonce = secrets.token_hex(12)
        marker = f"AOS_DONE_{nonce}"
        start = len(normalized())
        # Split the marker in the echoed command so echo/history cannot satisfy it.
        command_line = f"{line}; printf '%s%s\\n' 'AOS_DONE_' '{nonce}'\n"
        os.write(master, command_line.encode())
        match = pump_until(rf"^{marker}\nAOS_PROMPT> ", f"command completion {marker}")
        return normalized()[start:match.end()]

    def poweroff() -> None:
        nonce = secrets.token_hex(12)
        marker = f"AOS_POWEROFF_{nonce}"
        os.write(master, f"printf '%s%s\\n' 'AOS_POWEROFF_' '{nonce}'; poweroff -f\n".encode())
        pump_until(rf"^{marker}$", "poweroff marker")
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
        while read_serial():
            if process.poll() is None:
                break

    outputs = {}
    try:
        pump_until(r"^AOS_REAL_SHELL_READY\nAOS_PROMPT> ", "real interactive shell prompt")
        outputs = {
            "uname": run_command("uname -r"),
            "disabled": run_command("cat /proc/sys/kernel/unprivileged_bpf_disabled"),
            "bpffs": run_command(
                "mkdir -p /mnt/aos-bpf && mount -t bpf bpf /mnt/aos-bpf "
                "&& grep -c ' /mnt/aos-bpf bpf ' /proc/mounts"
            ),
            "cgroup2": run_command(
                "mkdir -p /mnt/aos-cgroup && mount -t cgroup2 none /mnt/aos-cgroup "
                "&& grep -c ' /mnt/aos-cgroup cgroup2 ' /proc/mounts"
            ),
            "btf": run_command(
                "if [ -e /sys/kernel/btf/vmlinux ]; then printf 'BTF_PRESENT\\n'; "
                "else printf 'BTF_ABSENT\\n'; fi"
            ),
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
        path = args.log_dir / f"bpf-runtime-{stamp}.log"
        path.write_bytes(transcript)
        print(f"BPF_SERIAL_LOG={path}", flush=True)

    for name in ("uname", "disabled", "bpffs", "cgroup2", "btf"):
        print(f"BPF_OUTPUT_{name}={outputs.get(name, '')!r}", flush=True)
    if process.returncode != 0:
        raise AssertionError(f"QEMU exited rc={process.returncode}")

    # kernel.org sysctl/kernel.rst: with BPF_UNPRIV_DEFAULT_OFF=y the value
    # defaults to 2 ("unprivileged calls to bpf() are disabled", admin can
    # still change it); 1 means permanently disabled. Both are "disabled",
    # but this gate checks the exact boot default implied by our config.
    unpriv_default_off = config_value(bundle / "config", "CONFIG_BPF_UNPRIV_DEFAULT_OFF") == "y"
    expected_disabled = "2" if unpriv_default_off else "0"
    observed_disabled = re.search(r"(?m)^([0-2])$", outputs["disabled"])
    checks = {
        "unprivileged_bpf_disabled": observed_disabled is not None
        and observed_disabled.group(1) == expected_disabled,
        "bpffs_mount": bool(re.search(r"(?m)^1$", outputs["bpffs"])),
        "cgroup2_mount": bool(re.search(r"(?m)^1$", outputs["cgroup2"])),
    }
    btf_config = config_value(bundle / "config", "CONFIG_DEBUG_INFO_BTF")
    # Match a standalone line: the echoed command itself contains BTF_PRESENT.
    btf_present = bool(re.search(r"(?m)^BTF_PRESENT$", outputs["btf"]))
    if btf_config == "y":
        checks["btf_sysfs"] = btf_present
        btf_status = "CONFIGURED_AND_PRESENT" if btf_present else "CONFIGURED_BUT_ABSENT"
    else:
        checks["btf_not_configured"] = not btf_present
        btf_status = "NOT_CONFIGURED_NOT_COVERED"

    failed = sorted(name for name, ok in checks.items() if not ok)
    print(f"BTF_STATUS={btf_status}")
    if failed:
        raise AssertionError("failed BPF runtime assertions: " + ", ".join(failed))
    print(f"BPF_RUNTIME_PASS={','.join(sorted(checks))}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
