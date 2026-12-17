#!/usr/bin/env python3
"""Verify DHCP/ping recovery across QMP-controlled virtio link outages."""

import argparse
import datetime
import ipaddress
import json
import os
import pathlib
import pty
import re
import secrets
import selectors
import shlex
import socket
import subprocess
import sys
import time
from typing import Optional

HERE = pathlib.Path(__file__).resolve().parent
GATEWAY = "10.0.2.2"


class SerialSession:
    """PTY serial session with CR-safe output and unique command markers."""

    def __init__(self, command: list[str], timeout: float) -> None:
        self.master, slave = pty.openpty()
        self.process = subprocess.Popen(
            command,
            stdin=slave,
            stdout=slave,
            stderr=slave,
            close_fds=True,
            start_new_session=True,
        )
        os.close(slave)
        self.selector = selectors.DefaultSelector()
        self.selector.register(self.master, selectors.EVENT_READ)
        self.transcript = bytearray()
        self.buffer = bytearray()
        self.deadline = time.monotonic() + timeout

    def normalized(self) -> str:
        """Remove every CR, including QEMU CR plus PTY ONLCR double CR."""
        return self.buffer.decode("utf-8", errors="replace").replace("\r", "")

    def read_serial(self) -> bool:
        """Read one available serial chunk; return False on EOF."""
        events = self.selector.select(timeout=0.25)
        if not events:
            return True
        try:
            chunk = os.read(self.master, 65536)
        except OSError:
            chunk = b""
        if not chunk:
            return False
        self.buffer.extend(chunk)
        self.transcript.extend(chunk)
        return True

    def wait_for(self, pattern: str, description: str) -> re.Match[str]:
        """Wait for a normalized serial pattern."""
        while time.monotonic() < self.deadline:
            match = re.search(pattern, self.normalized(), re.MULTILINE)
            if match is not None:
                return match
            if not self.read_serial():
                raise RuntimeError(f"serial closed before {description}")
            if self.process.poll() is not None and not self.read_serial():
                raise RuntimeError(
                    f"QEMU exited rc={self.process.returncode} before {description}"
                )
        raise TimeoutError(f"timed out waiting for {description}")

    def wait_for_prompt(self) -> None:
        """Require the real interactive shell, not PID 1 setup output."""
        self.wait_for(r"^AOS_REAL_SHELL_READY\nAOS_PROMPT> ", "real shell prompt")

    def run_command(self, line: str) -> str:
        """Run a command and require its unique marker followed by the prompt."""
        nonce = secrets.token_hex(12)
        marker = f"AOS_DONE_{nonce}"
        start = len(self.normalized())
        command_line = f"{line}; printf '%s%s\\n' 'AOS_DONE_' '{nonce}'\n"
        os.write(self.master, command_line.encode())
        match = self.wait_for(rf"^{marker}\nAOS_PROMPT> ", f"command marker {marker}")
        return self.normalized()[start:match.end()]

    def ping(self) -> tuple[str, int]:
        """Ping the QEMU gateway and return output plus the guest exit code."""
        output = self.run_command(
            f"ping -c1 -W2 {GATEWAY}; rc=$?; printf 'AOS_PING_RC=%s\\n' \"$rc\""
        )
        match = re.search(r"(?m)^AOS_PING_RC=([0-9]+)$", output)
        if match is None:
            raise AssertionError("ping command did not report an exit code")
        return output, int(match.group(1))

    def poweroff(self) -> None:
        """Require a standalone sent marker and clean QEMU termination."""
        nonce = secrets.token_hex(12)
        marker = f"AOS_POWEROFF_{nonce}"
        os.write(
            self.master,
            f"printf '%s%s\\n' 'AOS_POWEROFF_' '{nonce}'; poweroff -f\n".encode(),
        )
        self.wait_for(rf"^{marker}$", "poweroff marker")
        while time.monotonic() < self.deadline:
            if not self.read_serial():
                break
            if self.process.poll() is not None and not self.selector.select(timeout=0):
                break
        if self.process.poll() is None:
            try:
                self.process.wait(
                    timeout=max(0.1, min(15.0, self.deadline - time.monotonic()))
                )
            except subprocess.TimeoutExpired as error:
                raise RuntimeError("poweroff did not terminate QEMU") from error
        while self.read_serial():
            if self.process.poll() is None:
                break

    def finish(self, log_path: pathlib.Path) -> None:
        """Stop failed guests and always save the complete serial transcript."""
        if self.process.poll() is None:
            try:
                self.process.wait(
                    timeout=max(1.0, min(15.0, self.deadline - time.monotonic()))
                )
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait(timeout=5)
        self.selector.close()
        os.close(self.master)
        log_path.write_bytes(self.transcript)
        print(f"SERIAL_LOG={log_path}")


class QmpClient:
    """Minimal synchronous QMP client over a Unix socket."""

    def __init__(self, path: pathlib.Path, deadline: float) -> None:
        self.path = path
        self.deadline = deadline
        self.sock: Optional[socket.socket] = None
        self.buffer = bytearray()
        self.request_id = 0
        self.transcript: list[str] = []

    def connect(self) -> None:
        """Connect to QEMU's listening Unix socket and negotiate capabilities."""
        while time.monotonic() < self.deadline:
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
            raise TimeoutError(f"QMP socket did not appear: {self.path}")
        greeting = self._read_object()
        self.transcript.append(json.dumps(greeting, sort_keys=True))
        if "QMP" not in greeting:
            raise RuntimeError("invalid QMP greeting")
        self.execute("qmp_capabilities")

    def _read_object(self) -> dict:
        """Read one newline-delimited JSON object before the deadline."""
        if self.sock is None:
            raise RuntimeError("QMP socket is not connected")
        while time.monotonic() < self.deadline:
            newline = self.buffer.find(b"\n")
            if newline >= 0:
                raw = bytes(self.buffer[:newline])
                del self.buffer[: newline + 1]
                obj = json.loads(raw.decode("utf-8"))
                self.transcript.append(raw.decode("utf-8"))
                return obj
            try:
                chunk = self.sock.recv(65536)
            except socket.timeout:
                continue
            if not chunk:
                raise RuntimeError("QMP socket closed unexpectedly")
            self.buffer.extend(chunk)
        raise TimeoutError("timed out reading QMP response")

    def execute(self, name: str, arguments: Optional[dict] = None) -> object:
        """Execute one QMP command and return its result or raise on error."""
        if self.sock is None:
            raise RuntimeError("QMP socket is not connected")
        self.request_id += 1
        request_id = self.request_id
        request = {
            "execute": name,
            "id": request_id,
        }
        if arguments:
            request["arguments"] = arguments
        raw = json.dumps(request, sort_keys=True)
        self.transcript.append(raw)
        self.sock.sendall(raw.encode("utf-8") + b"\n")
        while True:
            response = self._read_object()
            if response.get("id") != request_id:
                continue
            if "error" in response:
                raise RuntimeError(f"QMP {name} failed: {response['error']}")
            return response.get("return")

    def set_link(self, state: str) -> None:
        """Set the fixed aosnet backend link state through HMP."""
        if state not in {"on", "off"}:
            raise ValueError("link state must be on or off")
        result = self.execute(
            "human-monitor-command",
            {"command-line": f"set_link aosnet {state}"},
        )
        if isinstance(result, str) and re.search(
            r"(?i)(error|invalid|unknown|not found|failed)", result
        ):
            raise RuntimeError(f"set_link {state} failed: {result}")

    def close(self) -> None:
        """Close the QMP socket; transcript is persisted by the caller."""
        if self.sock is not None:
            self.sock.close()
            self.sock = None


def dhcp_address(output: str, phase: str) -> str:
    """Extract and validate a non-empty DHCP IPv4 address for this command."""
    match = re.search(r"(?m)^AOS_DHCP=eth0 ip=(\S+) router=(\S+)$", output)
    if match is None or "AOS_NET_ERROR=" in output:
        raise AssertionError(f"{phase}: DHCP lease was not obtained")
    try:
        address = ipaddress.IPv4Address(match.group(1))
    except ipaddress.AddressValueError as error:
        raise AssertionError(f"{phase}: invalid DHCP IPv4 address") from error
    if address.packed == b"\0" * 4:
        raise AssertionError(f"{phase}: empty DHCP IPv4 address")
    return str(address)


def require_dns_config(session: SerialSession, phase: str) -> list[str]:
    """Require at least one valid non-empty nameserver after a DHCP lease."""
    output = session.run_command("cat /etc/resolv.conf")
    servers = re.findall(r"(?m)^nameserver[ \t]+([^ \t\r\n]+)[ \t]*$", output)
    if not servers:
        raise AssertionError(f"{phase}: /etc/resolv.conf has no nameserver")
    for server in servers:
        try:
            ipaddress.ip_address(server)
        except ValueError as error:
            raise AssertionError(f"{phase}: invalid nameserver address: {server}") from error
    return servers


def run_round(
    command: list[str],
    log_dir: pathlib.Path,
    boot: int,
    timeout: float,
    require_disk_root: bool,
) -> None:
    """Run one cold boot with link off/on recovery and save both transcripts."""
    serial_path = log_dir / f"serial-{boot}-{datetime.datetime.now(datetime.timezone.utc):%Y%m%dT%H%M%SZ}.log"
    qmp_path = log_dir / f"qmp-{boot}-{datetime.datetime.now(datetime.timezone.utc):%Y%m%dT%H%M%SZ}.log"
    session = SerialSession(command, timeout)
    qmp = QmpClient(pathlib.Path(command[-1]), session.deadline)
    try:
        session.wait_for_prompt()
        first_net = session.run_command("net eth0")
        first_ip = dhcp_address(first_net, "initial DHCP")
        first_dns = require_dns_config(session, "initial DHCP")
        _, first_ping_rc = session.ping()
        if first_ping_rc != 0:
            raise AssertionError(f"initial gateway ping failed rc={first_ping_rc}")

        qmp.connect()
        qmp.set_link("off")
        offline_output, offline_ping_rc = session.ping()
        if offline_ping_rc == 0:
            raise AssertionError("gateway ping unexpectedly succeeded with link off")
        if not re.search(r"(?m)^AOS_DONE_[0-9a-f]+\nAOS_PROMPT> ", offline_output):
            raise AssertionError("serial command marker missing while link off")

        qmp.set_link("on")
        second_net = session.run_command("net eth0")
        second_ip = dhcp_address(second_net, "recovered DHCP")
        second_dns = require_dns_config(session, "recovered DHCP")
        _, second_ping_rc = session.ping()
        if second_ping_rc != 0:
            raise AssertionError(f"recovered gateway ping failed rc={second_ping_rc}")
        session.poweroff()
    finally:
        qmp.close()
        session.finish(serial_path)
        qmp_path.write_text("\n".join(qmp.transcript) + "\n", encoding="utf-8")
        print(f"QMP_LOG={qmp_path}")

    if session.process.returncode != 0:
        raise RuntimeError(f"QEMU exited rc={session.process.returncode}")
    text = session.transcript.decode("utf-8", errors="replace").replace("\r", "")
    begin = text.rfind("=== AOS_MINIMAL_IDENTITY_BEGIN ===")
    end = text.rfind("=== AOS_MINIMAL_IDENTITY_END ===")
    if begin < 0 or end <= begin:
        raise AssertionError("missing or incomplete AOS identity block")
    identity = text[begin:end]
    if "AOS_IDENTITY=aos" not in identity or not re.search(r"(?m)^AOS_PID1=1$", identity):
        raise AssertionError("invalid AOS identity/PID1")
    if require_disk_root:
        if not re.search(r"(?m)^/dev/vda / ext4(?: |$)", identity):
            raise AssertionError("disk root was not active")
        if "AOS_DISK_MOUNT_FAILED=" in text or "AOS_DISK_INIT_MISSING=" in text:
            raise AssertionError("disk root transition failed")
    print(
        f"NETWORK_RECOVERY_ROUND_{boot}_PASS initial_ip={first_ip} "
        f"initial_dns={','.join(first_dns)} offline_ping_rc={offline_ping_rc} "
        f"recovered_ip={second_ip} recovered_dns={','.join(second_dns)}"
    )


def syntax_check() -> None:
    """Validate this Python source and all POSIX shell entry points."""
    compile(pathlib.Path(__file__).read_text(encoding="utf-8"), __file__, "exec")
    for name in ["common.sh", "build-minimal-vm.sh", "init", "net", "run-qemu.sh", "prepare-disk.sh"]:
        subprocess.run(["/bin/sh", "-n", str(HERE / name)], check=True)
    print("NETWORK_RECOVERY_SYNTAX_PASS")


def main() -> int:
    """Parse arguments and run three recovery rounds by default."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mode", choices=["direct-kernel", "disk"], default="direct-kernel")
    parser.add_argument("--log-dir", type=pathlib.Path)
    parser.add_argument("--boots", type=int, choices=[1, 3], default=3)
    parser.add_argument("--timeout", type=float, default=180.0)
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument("--syntax-only", action="store_true")
    args, forwarded = parser.parse_known_args()
    if forwarded[:1] == ["--"]:
        forwarded = forwarded[1:]
    if args.syntax_only:
        syntax_check()
        return 0
    if args.log_dir is None:
        parser.error("--log-dir is required unless --syntax-only is used")
    args.log_dir.mkdir(parents=True, exist_ok=True)
    args.log_dir = args.log_dir.resolve()
    for boot in range(1, args.boots + 1):
        qmp_socket = args.log_dir / f"qmp-{boot}.sock"
        if qmp_socket.exists() or qmp_socket.is_symlink():
            parser.error(f"QMP socket path already exists: {qmp_socket}")
        command = [
            str(HERE / "run-qemu.sh"),
            "--mode",
            args.mode,
            *forwarded,
            "--qmp-socket",
            str(qmp_socket),
        ]
        print("NETWORK_RECOVERY_COMMAND=" + shlex.join(command))
        if args.dry_run:
            subprocess.run([*command, "--dry-run"], check=True)
            continue
        try:
            run_round(
                command,
                args.log_dir,
                boot,
                args.timeout,
                require_disk_root=args.mode == "disk",
            )
        finally:
            if qmp_socket.is_socket():
                qmp_socket.unlink()
    if args.dry_run:
        print("NETWORK_RECOVERY_DRY_RUN_ONLY: no QEMU started; no runtime PASS claimed")
        return 0
    print(f"NETWORK_RECOVERY_PASS: {args.boots} round(s), {args.mode}")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (AssertionError, RuntimeError, TimeoutError, subprocess.CalledProcessError) as error:
        print(f"NETWORK_RECOVERY_FAIL: {error}", file=sys.stderr)
        sys.exit(1)
