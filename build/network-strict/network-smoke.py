#!/usr/bin/env python3
"""AOS P6 acceptance harness: networkd DHCP, QMP link loss, wpa, P5 regression.

Three cold boots by default.  Every command is executed on the real serial
console, every byte is logged, and every assertion is stored in run-XX.json
and SUMMARY.txt.  An assertion that cannot be evaluated is a failure: nothing
is reported as PASS without observed output.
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
import signal
import socket
import subprocess
import sys
import time
import traceback
from typing import Any

PROMPT = b"AOS_BASE> "
GATEWAY = "10.0.2.2"
EXPECTED_IP = "10.0.2.15"
EXPECTED_DNS = "10.0.2.3"
QEMU = "qemu-system-x86_64"


class GateFailure(RuntimeError):
    """Raised when a gate assertion fails."""


class SerialSession:
    """One QEMU process and its controlling pseudo-terminal."""

    def __init__(self, command: list[str], log_path: Path) -> None:
        self.command = command
        self.log_path = log_path
        self.buffer = bytearray()
        self.counter = 0
        self.pid, self.fd = pty.fork()
        if self.pid == 0:  # child
            os.execvp(command[0], command)
        self.status: int | None = None

    def write_log(self, data: bytes) -> None:
        """Append exact serial bytes to the evidence log."""
        with self.log_path.open("ab") as stream:
            stream.write(data)

    def pump(self, timeout: float = 0.2) -> bool:
        """Read currently available serial bytes; return False at EOF."""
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

    def wait_for(self, marker: bytes, timeout: float, start: int = 0) -> None:
        """Wait for a marker, optionally only after a given buffer offset."""
        deadline = time.monotonic() + timeout
        while marker not in bytes(self.buffer[start:]):
            if time.monotonic() >= deadline:
                raise GateFailure(f"timeout waiting for {marker!r}")
            if not self.pump():
                self.reap()
                raise GateFailure(f"serial EOF waiting for {marker!r}; rc={self.status}")

    def wait_for_line(self, marker: bytes, timeout: float) -> None:
        """Wait for a complete line so an echo can never satisfy the match."""
        pattern = re.compile(rb"(?m)^" + re.escape(marker) + rb"\r*$")
        deadline = time.monotonic() + timeout
        while pattern.search(bytes(self.buffer)) is None:
            if time.monotonic() >= deadline:
                raise GateFailure(f"timeout waiting for output line {marker!r}")
            if not self.pump():
                self.reap()
                raise GateFailure(f"serial EOF waiting for {marker!r}; rc={self.status}")

    def run(self, command: str, timeout: float = 60.0) -> tuple[int, str]:
        """Run one shell command and return (exit status, exact output)."""
        self.counter += 1
        token = f"__AOS{self.counter:03d}__"
        marker = token.encode("ascii")
        start = len(self.buffer)
        tmp = f"/tmp/.aos-p6-{token}-out"
        payload = (
            f"{{ {command}; }} > {tmp} 2>&1; __aos_rc=$?; "
            f"printf '\\001{token}BEGIN\\001\\n'; cat {tmp}; "
            f"printf '\\001{token}RC=%s\\001\\n' \"$__aos_rc\"; "
            f"printf '\\001{token}END\\001\\n'; rm -f {tmp}\n"
        )
        os.write(self.fd, payload.encode("utf-8"))
        self.wait_for(b"\x01" + marker + b"END\x01", timeout, start)
        raw = bytes(self.buffer[start:])
        begin = re.search(rb"\x01" + marker + rb"BEGIN\x01", raw)
        rc_match = re.search(rb"\x01" + marker + rb"RC=(\d+)\x01", raw)
        if begin is None or rc_match is None:
            raise GateFailure("command produced no status marker: " + command)
        body = raw[begin.end():rc_match.start()].decode("utf-8", errors="replace")
        lines = [line.rstrip("\r") for line in body.splitlines() if line.strip()]
        return int(rc_match.group(1)), "\n".join(lines).strip()

    def send_only(self, command: str) -> None:
        """Send a command without waiting for markers (poweroff tears down tty)."""
        os.write(self.fd, (command + "\n").encode("utf-8"))

    def reap(self, timeout: float = 120.0) -> int:
        """Wait for QEMU to exit, draining the serial line until EOF."""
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
        raise GateFailure("QEMU did not exit after the poweroff request")

    def abort(self) -> None:
        """Terminate only the QEMU process this harness started."""
        if self.status is None:
            try:
                os.kill(self.pid, signal.SIGTERM)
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


class QmpClient:
    """Minimal synchronous QMP client over a Unix socket."""

    def __init__(self, path: Path, timeout: float = 30.0) -> None:
        self.path = path
        self.timeout = timeout
        self.sock: socket.socket | None = None
        self.buffer = bytearray()
        self.request_id = 0
        self.transcript: list[str] = []

    def connect(self) -> None:
        """Connect and negotiate QMP capabilities."""
        deadline = time.monotonic() + self.timeout
        while time.monotonic() < deadline:
            sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            sock.settimeout(1.0)
            try:
                sock.connect(str(self.path))
                self.sock = sock
                break
            except OSError:
                sock.close()
                time.sleep(0.1)
        if self.sock is None:
            raise GateFailure(f"QMP socket did not appear: {self.path}")
        greeting = self._read_object()
        self.transcript.append(json.dumps(greeting, sort_keys=True))
        if "QMP" not in greeting:
            raise GateFailure("invalid QMP greeting")
        self.execute("qmp_capabilities")

    def _read_object(self) -> dict[str, Any]:
        """Read one newline-delimited JSON object."""
        if self.sock is None:
            raise GateFailure("QMP socket is not connected")
        deadline = time.monotonic() + self.timeout
        while time.monotonic() < deadline:
            newline = self.buffer.find(b"\n")
            if newline >= 0:
                raw = bytes(self.buffer[:newline])
                del self.buffer[:newline + 1]
                text = raw.decode("utf-8", errors="replace")
                self.transcript.append(text)
                return json.loads(text)
            try:
                chunk = self.sock.recv(65536)
            except socket.timeout:
                continue
            if not chunk:
                raise GateFailure("QMP socket closed unexpectedly")
            self.buffer.extend(chunk)
        raise GateFailure("timed out reading QMP response")

    def execute(self, name: str, arguments: dict[str, Any] | None = None) -> Any:
        """Execute one QMP command and require a matching successful reply."""
        if self.sock is None:
            raise GateFailure("QMP socket is not connected")
        self.request_id += 1
        request: dict[str, Any] = {"execute": name, "id": self.request_id}
        if arguments:
            request["arguments"] = arguments
        text = json.dumps(request, sort_keys=True)
        self.transcript.append(text)
        self.sock.sendall(text.encode("utf-8") + b"\n")
        while True:
            response = self._read_object()
            if response.get("id") != self.request_id:
                continue
            if "error" in response:
                raise GateFailure(f"QMP {name} failed: {response['error']}")
            return response.get("return")

    def set_link(self, state: str) -> None:
        """Set the fixed aosnet backend link state."""
        if state not in ("on", "off"):
            raise ValueError("link state must be on or off")
        result = self.execute("human-monitor-command",
                              {"command-line": f"set_link aosnet {state}"})
        if isinstance(result, str) and re.search(
                r"(?i)(error|invalid|unknown|not found|failed)", result):
            raise GateFailure(f"set_link {state} failed: {result}")

    def close(self) -> None:
        """Close the QMP socket; the transcript is saved separately."""
        if self.sock is not None:
            self.sock.close()
            self.sock = None

    def save(self, path: Path) -> None:
        """Persist the complete QMP transcript."""
        path.write_text("\n".join(self.transcript) + "\n", encoding="utf-8")


class GateRecorder:
    """Collect every assertion for one run."""

    def __init__(self, run: int) -> None:
        self.run = run
        self.results: list[dict[str, Any]] = []

    def record(self, gate: str, name: str, passed: bool, expected: str,
               actual: str, output: str = "") -> None:
        """Record one assertion and print it immediately."""
        self.results.append({
            "gate": gate, "name": name, "passed": passed,
            "expected": expected, "actual": actual, "output": output,
        })
        mark = "PASS" if passed else "FAIL"
        print(f"  [{mark}] {gate} {name}: expected {expected!r}, got {actual!r}",
              flush=True)
        if not passed:
            raise GateFailure(f"{gate} {name}: expected {expected!r}, got {actual!r}\n{output}")

    def info(self, gate: str, name: str, value: str, output: str = "") -> None:
        """Record evidence that is not itself a boolean gate."""
        self.results.append({
            "gate": gate, "name": name, "passed": True,
            "expected": "recorded", "actual": value, "output": output,
        })


def sha256_file(path: Path) -> str:
    """Return the hex SHA-256 of a file."""
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def provenance_value(path: Path, key: str) -> str:
    """Read one scalar value from a provenance text file."""
    for line in path.read_text(encoding="utf-8").splitlines():
        if line.startswith(key + "="):
            return line.split("=", 1)[1]
    raise GateFailure(f"{path} has no {key}=")


def check_p5_regression(session: SerialSession, recorder: GateRecorder,
                        kernel_release: str) -> None:
    """G0-G5 and the P5 identity gate must not regress."""
    boot_log = bytes(session.buffer).decode("utf-8", errors="replace")
    banner = next((line.strip() for line in boot_log.splitlines()
                   if "login:" in line and "automatic login" in line), "")
    recorder.record("G7", "agetty auto-login banner",
                    "login:" in banner and "root" in banner,
                    "login: root (automatic login)", banner or "<missing>")
    status, output = session.run("id -un")
    recorder.record("G7", "login shell identity", status == 0 and output.strip() == "root",
                    "root", output.strip() or "<empty>", output)

    status, output = session.run(
        "echo \"$(cat /proc/1/comm) $(readlink /proc/1/exe)\"")
    match = re.search(r"systemd\s+(/\S+)", output)
    recorder.record("G0", "PID 1 is systemd",
                    match is not None and match.group(1) in
                    ("/usr/sbin/init", "/sbin/init", "/usr/lib/systemd/systemd"),
                    "comm=systemd with init path", output.strip() or "<empty>", output)

    status, output = session.run(
        "find / -xdev -name '*glibc-lab*' -print 2>/dev/null | head -10")
    recorder.record("G1", "no lab paths in the root filesystem",
                    status == 0 and output.strip() == "",
                    "empty output", output.strip() or "<empty>", output)
    status, output = session.run(
        "for d in bin sbin lib lib64; do readlink -f /$d; done")
    links = [line.strip() for line in output.splitlines() if line.strip()]
    recorder.record("G1", "merged-usr links",
                    links == ["/usr/bin", "/usr/sbin", "/usr/lib", "/usr/lib64"],
                    "/usr/bin,/usr/sbin,/usr/lib,/usr/lib64", str(links), output)

    status, output = session.run("systemctl show -P Tainted")
    recorder.record("G2", "no unmerged-usr taint",
                    status == 0 and "unmerged-usr" not in output.lower(),
                    "rc=0 and no unmerged-usr", output.strip() or "<empty>", output)
    recorder.info("G2", "taint substitution",
                  "255.7 lacks 'systemd-analyze taint'; used systemctl show -P Tainted")

    status, output = session.run("systemctl is-system-running", timeout=120.0)
    state = output.strip().splitlines()[-1].strip() if output.strip() else ""
    recorder.record("G3", "system manager is running", state == "running",
                    "running (degraded is NOT a pass)", state or "<empty>", output)
    status, output = session.run("systemctl --failed --no-legend --plain")
    failed = [line for line in output.splitlines() if line.strip()]
    recorder.record("G3", "no failed units", status == 0 and not failed,
                    "empty", str(failed) if failed else "<empty>", output)

    status, output = session.run("systemctl is-active systemd-journald")
    recorder.record("G4", "journald active", output.strip() == "active",
                    "active", output.strip() or "<empty>", output)
    status, output = session.run("journalctl -b --no-pager | wc -l", timeout=120.0)
    count = output.strip().splitlines()[-1].strip() if output.strip() else ""
    recorder.record("G4", "journal has content", count.isdigit() and int(count) >= 50,
                    ">= 50", count or "<empty>", output)

    status, output = session.run("udevadm info -q path /dev/vda")
    recorder.record("G5", "udev knows the root disk",
                    status == 0 and output.strip().startswith("/devices/"),
                    "/devices/...", output.strip() or "<empty>", output)
    status, output = session.run("uname -r")
    recorder.record("G5", "kernel release", output.strip() == kernel_release,
                    kernel_release, output.strip() or "<empty>", output)
    status, output = session.run("modprobe -n -v i915")
    recorder.record("G5", "kmod resolves i915",
                    status == 0 and f"/lib/modules/{kernel_release}/" in output,
                    f"rc=0 and /lib/modules/{kernel_release}/", f"rc={status}", output)


def ping(session: SerialSession) -> tuple[str, int]:
    """Ping the QEMU gateway and return output plus the guest exit code."""
    _, output = session.run(
        f"ping -c1 -W2 {GATEWAY}; rc=$?; printf 'AOS_PING_RC=%s\\n' \"$rc\"")
    match = re.search(r"(?m)^AOS_PING_RC=(\d+)$", output)
    if match is None:
        raise GateFailure("ping command did not report an exit code")
    return output, int(match.group(1))


def wait_for_ping_rc(session: SerialSession, wanted: int, timeout: float) -> tuple[str, int]:
    """Poll ping until the requested result is observed or time runs out."""
    deadline = time.monotonic() + timeout
    last_output = ""
    last_rc = -1
    while time.monotonic() < deadline:
        last_output, last_rc = ping(session)
        if last_rc == wanted:
            return last_output, last_rc
        time.sleep(1.0)
    return last_output, last_rc


def check_network(session: SerialSession, recorder: GateRecorder,
                  qmp: QmpClient) -> list[int]:
    """N1-N3: networkd address, lease DNS and QMP link-loss recovery."""
    status, output = session.run("systemctl is-active systemd-networkd")
    recorder.record("N1", "systemd-networkd is active", output.strip() == "active",
                    "active", output.strip() or "<empty>", output)
    _, netd_log = session.run(
        "journalctl -u systemd-networkd -b --no-pager | tail -40")
    recorder.info("N1", "networkd journal", netd_log[-1500:], netd_log)
    # P5 keeps -Ddbus=disabled, so networkctl has no system bus to query.
    # networkd itself publishes the same routable state in
    # /run/systemd/netif/links/<ifindex>; use that authoritative field and
    # record the networkctl limitation instead of faking a successful run.
    status, ctl_output = session.run("networkctl status eth0 2>&1 || true")
    recorder.info("N1", "networkctl availability",
                  "system bus disabled by the P5 meson matrix; using networkd's own "
                  "/run/systemd/netif/links state", ctl_output)
    _, link_dump = session.run(
        "ls -l /run/systemd/netif/links/ 2>&1; "
        "for f in /run/systemd/netif/links/*; do echo \"==$f\"; cat \"$f\"; done")
    recorder.info("N1", "networkd netif link files", link_dump[-1200:], link_dump)
    # systemd 255 link files are indexed by ifindex and do not carry IFNAME;
    # derive the index from the same `ip` command that proves the DHCP address.
    status, output = session.run(
        "idx=$(ip -4 -o addr show eth0 | head -1 | cut -d: -f1); "
        "[ -n \"$idx\" ] && "
        "grep -E '^(OPER_STATE|IPV4_ADDRESS_STATE)=' "
        "\"/run/systemd/netif/links/$idx\"")
    routable = any(line.strip() in ("STATE=routable", "OPER_STATE=routable",
                                    "IPV4_ADDRESS_STATE=routable")
                   for line in output.splitlines())
    recorder.record("N1", "networkd reports eth0 routable (equivalent field)", routable,
                    "STATE=routable / OPER_STATE=routable / IPV4_ADDRESS_STATE=routable",
                    output.strip() or "<empty>", output)
    status, output = session.run("ip -4 -o addr show eth0")
    recorder.record("N1", "eth0 has the QEMU DHCP address",
                    status == 0 and EXPECTED_IP in output,
                    EXPECTED_IP, output.strip() or "<empty>", output)

    status, output = session.run("cat /etc/resolv.conf")
    recorder.record("N2", "/etc/resolv.conf carries the lease DNS",
                    status == 0 and f"nameserver {EXPECTED_DNS}" in output,
                    f"nameserver {EXPECTED_DNS}", output.strip() or "<empty>", output)
    status, output = session.run(
        "for f in /run/systemd/netif/leases/*; do [ -f \"$f\" ] && cat \"$f\"; done")
    recorder.record("N2", "networkd lease contains the same DNS",
                    status == 0 and EXPECTED_DNS in output,
                    f"DNS=...{EXPECTED_DNS}", output.strip() or "<empty>", output)
    recorder.info("N2", "DNS provider",
                  "networkd lease -> /usr/bin/aos-resolvconf (BusyBox applets); no resolved")

    first_output, first_rc = wait_for_ping_rc(session, 0, 30.0)
    recorder.record("N3", "gateway ping before link loss", first_rc == 0,
                    "rc=0", f"rc={first_rc}", first_output)

    qmp.connect()
    qmp.set_link("off")
    offline_output, offline_rc = wait_for_ping_rc(session, 1, 30.0)
    recorder.record("N3", "gateway ping fails with QMP link off", offline_rc != 0,
                    "non-zero", f"rc={offline_rc}", offline_output)
    alive_rc, alive_output = session.run("id -un")
    recorder.record("N3", "serial console still executes commands while link is off",
                    alive_rc == 0 and alive_output.strip() == "root",
                    "root", alive_output.strip() or "<empty>", alive_output)

    qmp.set_link("on")
    deadline = time.monotonic() + 90.0
    last_status_output = ""
    state_command = (
        "idx=$(ip -4 -o addr show eth0 | head -1 | cut -d: -f1); "
        "[ -n \"$idx\" ] && "
        "grep -E '^(OPER_STATE|IPV4_ADDRESS_STATE)=' "
        "\"/run/systemd/netif/links/$idx\"")
    while time.monotonic() < deadline:
        _, last_status_output = session.run(state_command)
        _, address_output = session.run("ip -4 -o addr show eth0")
        if ("=routable" in last_status_output and EXPECTED_IP in address_output):
            break
        time.sleep(2.0)
    recorder.record("N3", "eth0 returns to routable after link restore",
                    "=routable" in last_status_output,
                    "networkd routable field", last_status_output.strip() or "<empty>",
                    last_status_output)
    recovered_output, recovered_rc = wait_for_ping_rc(session, 0, 60.0)
    recorder.record("N3", "gateway ping after link restore", recovered_rc == 0,
                    "rc=0", f"rc={recovered_rc}", recovered_output)
    recorder.record("N3", "ping rc sequence", [first_rc, offline_rc, recovered_rc] == [0, 1, 0],
                    "[0, 1, 0]", str([first_rc, offline_rc, recovered_rc]))
    return [first_rc, offline_rc, recovered_rc]


def check_wpa(session: SerialSession, recorder: GateRecorder, rootfs: Path) -> None:
    """N4: wpa_cli version in the guest and ELF provenance on the host."""
    status, output = session.run("wpa_cli -v")
    recorder.record("N4", "wpa_cli version", status == 0 and "2.12.2" in output,
                    "2.12.2", output.strip() or "<empty>", output)
    binary = rootfs / "usr/sbin/wpa_supplicant"
    if not binary.is_file():
        raise GateFailure(f"missing rootfs artefact: {binary}")
    comment = subprocess.run(["readelf", "-p", ".comment", str(binary)], check=True,
                             text=True, stdout=subprocess.PIPE).stdout
    recorder.record("N4", "wpa_supplicant .comment", "15.2.0" in comment,
                    "GCC 15.2.0", "found" if "15.2.0" in comment else comment[-300:], comment)
    dynamic = subprocess.run(["readelf", "-d", str(binary)], check=True,
                             text=True, stdout=subprocess.PIPE).stdout
    needed = re.findall(r"\(NEEDED\).*?\[(.*?)\]", dynamic)
    nl_needed = [name for name in needed if name.startswith("libnl-")]
    recorder.record("N4", "wpa_supplicant NEEDED libnl", bool(nl_needed),
                    "libnl-3.so.200", str(nl_needed), dynamic)
    for name in nl_needed:
        library = rootfs / "usr/lib" / name
        recorder.record("N4", f"{name} resolves under /usr/lib",
                        library.exists() or library.is_symlink(),
                        str(library), "found" if library.exists() else "missing")


def check_shutdown(session: SerialSession, recorder: GateRecorder, timeout: float) -> None:
    """N5: /tmp tmpfs and the four-stage systemd shutdown transaction."""
    status, output = session.run("findmnt -no FSTYPE /tmp")
    recorder.record("N5", "/tmp is tmpfs", output.strip() == "tmpfs",
                    "tmpfs", output.strip() or "<empty>", output)
    session.send_only("systemctl poweroff --no-block")
    status = session.reap(timeout)
    recorder.record("N5", "QEMU exit status", status == 0, "0", str(status))
    serial = re.sub(rb"\x1b\[[0-9;]*m", b"", bytes(session.buffer))
    stages = [
        (b"Reached target System Shutdown.", "shutdown.target"),
        (b"Reached target Late Shutdown Services.", "final.target"),
        (b"Reached target System Power Off.", "poweroff.target"),
        (b"systemd-shutdown[1]: Powering off.", "systemd-shutdown"),
    ]
    positions = []
    for marker, label in stages:
        position = serial.find(marker)
        recorder.record("N5", f"shutdown stage {label}", position >= 0,
                        marker.decode(), "found" if position >= 0 else "missing")
        positions.append(position)
    recorder.record("N5", "shutdown stages are ordered",
                    all(p >= 0 for p in positions) and positions == sorted(positions),
                    "monotonically increasing", str(positions))
    recorder.record("N5", "kernel power down", b"reboot: Power down" in serial,
                    "reboot: Power down",
                    "found" if b"reboot: Power down" in serial else "missing")


def run_once(args: argparse.Namespace, number: int, kernel_release: str,
             rootfs: Path) -> dict[str, Any]:
    """Boot once, run every gate and return the structured result."""
    serial_path = args.evidence / f"run-{number:02d}.serial.log"
    qmp_path = args.evidence / f"run-{number:02d}.qmp.log"
    qmp_socket = args.evidence / f"run-{number:02d}.qmp.sock"
    if qmp_socket.exists() or qmp_socket.is_symlink():
        qmp_socket.unlink()
    serial_path.write_bytes(b"")
    command = [
        QEMU, "-machine", "q35", "-accel", args.accel, "-m", str(args.memory),
        "-nographic", "-monitor", "none", "-no-reboot",
        "-qmp", f"unix:{qmp_socket},server=on,wait=off",
        "-nic", "user,id=aosnet,model=virtio-net-pci",
        "-drive", f"file={args.disk},format=raw,if=virtio,snapshot=on",
        "-kernel", str(args.bundle / "bzImage"),
        "-initrd", str(args.bundle / "initramfs.cpio"),
        # Keep the virtio NIC named eth0 (udev's predictable-name policy would
        # otherwise rename it to enp0s2 and miss 10-eth-dhcp.network).
        "-append", "console=ttyS0 root=/dev/vda rw panic=-1 net.ifnames=0 biosdevname=0",
    ]
    print(f"run {number}: {' '.join(command)}", flush=True)
    session = SerialSession(command, serial_path)
    qmp = QmpClient(qmp_socket, args.boot_timeout)
    recorder = GateRecorder(number)
    started = dt.datetime.now(dt.timezone.utc).isoformat()
    try:
        session.wait_for(PROMPT, args.boot_timeout)
        check_p5_regression(session, recorder, kernel_release)
        ping_sequence = check_network(session, recorder, qmp)
        check_wpa(session, recorder, rootfs)
        check_shutdown(session, recorder, args.shutdown_timeout)
        result = {
            "run": number, "started_utc": started, "passed": True,
            "gates": recorder.results, "ping_rc_sequence": ping_sequence,
            "serial_log": str(serial_path), "qmp_log": str(qmp_path),
        }
    except Exception as error:  # noqa: BLE001 - failures are evidence too
        detail = traceback.format_exc()
        session.write_log(f"\n=== AOS P6 GATE FAILURE ===\n{detail}\n".encode())
        result = {
            "run": number, "started_utc": started, "passed": False,
            "error": f"{error}\n{detail}", "gates": recorder.results,
            "ping_rc_sequence": [], "serial_log": str(serial_path),
            "qmp_log": str(qmp_path),
        }
        print(f"FAIL run {number}: {error}", file=sys.stderr, flush=True)
    finally:
        qmp.close()
        qmp.save(qmp_path)
        session.abort()
        if qmp_socket.exists() or qmp_socket.is_symlink():
            qmp_socket.unlink()
    return result


def write_evidence_manifest(evidence: Path) -> int:
    """Write SHA256SUMS over all evidence files except itself and sockets."""
    lines = []
    for path in sorted(evidence.rglob("*")):
        if path.is_file() and path.name != "SHA256SUMS" and path.suffix != ".sock":
            lines.append(f"{sha256_file(path)}  {path.relative_to(evidence)}\n")
    (evidence / "SHA256SUMS").write_text("".join(lines), encoding="utf-8")
    return len(lines)


def main() -> int:
    """Run the requested number of cold boots and write the evidence bundle."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bundle", required=True, type=Path)
    parser.add_argument("--disk", required=True, type=Path)
    parser.add_argument("--rootfs", required=True, type=Path)
    parser.add_argument("--evidence", required=True, type=Path)
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--memory", type=int, default=1024)
    parser.add_argument("--boot-timeout", type=float, default=240.0)
    parser.add_argument("--shutdown-timeout", type=float, default=120.0)
    parser.add_argument("--accel", choices=("tcg", "kvm"), default="tcg")
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("--runs must be positive")
    for path in (args.bundle / "bzImage", args.bundle / "initramfs.cpio",
                 args.disk, args.rootfs / "usr/sbin/wpa_supplicant"):
        if not path.exists():
            parser.error(f"missing required input: {path}")
    disk_provenance = Path(str(args.disk) + ".provenance.txt")
    if not disk_provenance.is_file():
        parser.error(f"missing disk provenance: {disk_provenance}")
    kernel_release = provenance_value(disk_provenance, "rootfs_kernel_release")
    args.evidence.mkdir(parents=True, exist_ok=True)

    before = sha256_file(args.disk)
    (args.evidence / "base.before.sha256").write_text(
        f"{before}  {args.disk.name}\n", encoding="utf-8")
    print(f"base image SHA-256 before: {before}", flush=True)

    results = []
    for number in range(1, args.runs + 1):
        results.append(run_once(args, number, kernel_release, args.rootfs))
        (args.evidence / f"run-{number:02d}.json").write_text(
            json.dumps(results[-1], indent=2) + "\n", encoding="utf-8")

    after = sha256_file(args.disk)
    (args.evidence / "base.after.sha256").write_text(
        f"{after}  {args.disk.name}\n", encoding="utf-8")
    base_unchanged = before == after
    passed_runs = sum(1 for result in results if result["passed"])
    lines = [
        f"AOS_P6_SMOKE_STARTED={results[0]['started_utc']}",
        f"AOS_P6_KERNEL={kernel_release}",
        f"AOS_P6_DISK={args.disk}",
        f"AOS_P6_DISK_SHA256_BEFORE={before}",
        f"AOS_P6_DISK_SHA256_AFTER={after}",
        f"AOS_P6_DISK_UNCHANGED={'yes' if base_unchanged else 'NO'}",
        f"AOS_P6_RUNS={len(results)}",
        f"AOS_P6_RUNS_PASSED={passed_runs}",
        "AOS_P6_G_BPF=DEFERRED / UNVERIFIED (kernel unchanged; systemd -Dbpf-framework=disabled)",
        "AOS_P6_PASSWORD_LOGIN=UNVERIFIED / P7 (P5 agetty uses --autologin root)",
    ]
    for result in results:
        for item in result["gates"]:
            lines.append(
                f"run{result['run']:02d} {item['gate']} "
                f"{'PASS' if item['passed'] else 'FAIL'} {item['name']}: "
                f"expected={item['expected']!r} actual={item['actual']!r}")
        lines.append(
            f"run{result['run']:02d} PING_SEQUENCE={result['ping_rc_sequence']}")
        if not result["passed"]:
            lines.append(f"run{result['run']:02d} ERROR: {result.get('error')}")
    verdict = "PASS" if passed_runs == len(results) and base_unchanged else "FAIL"
    lines.append(f"AOS_P6_SMOKE_RESULT={verdict}")
    (args.evidence / "SUMMARY.txt").write_text("\n".join(lines) + "\n", encoding="utf-8")
    count = write_evidence_manifest(args.evidence)
    print(f"AOS_P6_SMOKE_RESULT={verdict} ({passed_runs}/{len(results)} runs, "
          f"base image unchanged: {base_unchanged}, evidence files {count})", flush=True)
    return 0 if verdict == "PASS" else 1


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (GateFailure, OSError, ValueError, subprocess.CalledProcessError) as error:
        print(f"ERROR: {error}", file=sys.stderr)
        sys.exit(1)
