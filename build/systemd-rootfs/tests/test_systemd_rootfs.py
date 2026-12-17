#!/usr/bin/env python3
"""Unit tests for strict source guarding and systemd smoke evidence checks."""

from __future__ import annotations

import argparse
import importlib.util
from pathlib import Path
import tempfile
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]


def load_module(name: str, filename: str):
    """Load one sibling module without importing the whole build directory."""
    spec = importlib.util.spec_from_file_location(name, ROOT / filename)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"cannot load {filename}")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


builder = load_module("systemd_rootfs_builder", "build-rootfs.py")
smoke = load_module("systemd_rootfs_smoke", "systemd-smoke.py")

MACHINE_ID = "5f6ea2d8d77f45d6a43c7ee25d0a68ab"
VALID_IDENTITY = (
    "AOS_SD_PID1=/usr/lib/systemd/systemd\n"
    "AOS_SD_UNAME=Linux 6.18.67 x86_64\n"
    "AOS_SD_CGROUP=1\n"
    "AOS_SD_ID=aos/AOS strict-chain systemd 255 diagnostic\n"
    f"AOS_SD_MACHINE_ID={MACHINE_ID}\n"
    "AOS_SD_INTERACTIVE=ok\n"
).encode()
VALID_STATE = (
    "running\n"
    "AOS_SD_IS_RC=0\n"
    "ActiveState=active\n"
    "SubState=active\n"
    "ActiveState=active\n"
    "SubState=running\n"
    "AOS_SD_STATE_DONE\n"
).encode()
VALID_SHUTDOWN = (
    "systemd[1]: Reached target AOS diagnostic shutdown transaction (minimal subset).\n"
    "systemd[1]: Reached target AOS diagnostic final target.\n"
    "systemd[1]: systemd-poweroff.service: Deactivated successfully.\n"
    "systemd[1]: Reached target AOS minimal poweroff target.\n"
    "systemd[1]: Shutting down.\n"
    "systemd-shutdown[1]: Syncing filesystems and block devices.\n"
    "systemd-shutdown[1]: Unmounting file systems.\n"
    "systemd-shutdown[1]: Powering off.\n"
    "reboot: Power down\n"
).encode()


class SourceGuardTests(unittest.TestCase):
    """Verify dependency resolution cannot silently select host libraries."""

    def setUp(self) -> None:
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.build = base / "systemd-build"
        self.prefix = base / "prefix1"
        self.sysroot = base / "sysroot"
        self.host = base / "host"
        for directory in (self.build, self.prefix, self.sysroot, self.host):
            directory.mkdir()
        self.roots = [self.build, self.prefix, self.sysroot]

    def test_under_requires_a_real_path_boundary(self) -> None:
        root = self.prefix / "lib"
        root.mkdir()
        self.assertTrue(builder.under(root / "libc.so.6", root))
        self.assertFalse(builder.under(self.prefix / "lib-host" / "libc.so.6", root))

    def test_validate_source_rejects_host_file(self) -> None:
        host_file = self.host / "libc.so.6"
        host_file.write_bytes(b"host")
        with self.assertRaises(RuntimeError):
            builder.validate_source(host_file, self.roots)

    def test_validate_source_rejects_symlink_escape(self) -> None:
        host_file = self.host / "libc.so.6"
        host_file.write_bytes(b"host")
        link = self.prefix / "libc.so.6"
        link.symlink_to(host_file)
        with self.assertRaises(RuntimeError):
            builder.validate_source(link, self.roots)

    def test_resolve_dependency_skips_host_rpath(self) -> None:
        host_lib = self.host / "libdemo.so.1"
        host_lib.write_bytes(b"host")
        strict_lib = self.sysroot / "lib" / "libdemo.so.1"
        strict_lib.parent.mkdir()
        strict_lib.write_bytes(b"strict")
        parent = self.build / "systemd"
        parent.write_bytes(b"elf")
        resolved = builder.resolve_dependency(
            "libdemo.so.1",
            parent,
            {"search": [str(self.host)]},
            self.roots,
            {},
            {},
        )
        self.assertEqual(resolved, strict_lib.resolve())

    def test_walk_rejects_unexpected_compiler_evidence(self) -> None:
        seed = self.build / "systemd"
        seed.write_bytes(b"elf")
        metadata = {
            "needed": [],
            "soname": None,
            "interpreter": None,
            "search": [],
            "compiler": "14.2.0",
        }
        with mock.patch.object(builder, "loaders", return_value={}), mock.patch.object(
            builder, "elf_metadata", return_value=metadata
        ):
            with self.assertRaisesRegex(RuntimeError, "unexpected compiler evidence"):
                builder.walk(self.roots, [seed])


class FakeSession:
    """ controllable serial session used to exercise smoke assertions """

    def __init__(
        self,
        *,
        state: bytes = VALID_STATE,
        shutdown: bytes = VALID_SHUTDOWN,
        status: int = 0,
        startup: bytes = b"systemd[1]: systemd 255 running in system mode\n",
        reap_error: RuntimeError | None = None,
    ) -> None:
        self.buffer = bytearray(startup + b"AOS_SYSTEMD_PROMPT> ")
        self.state = state
        self.shutdown = shutdown
        self.status = None
        self.final_status = status
        self.reap_error = reap_error
        self.fd = 123
        self.log_path = Path("/unused")

    def wait_for(self, marker: bytes, timeout: float) -> None:
        if marker not in self.buffer:
            raise RuntimeError(f"missing startup marker {marker!r}")

    def send_command(self, command: str, marker: str, timeout: float = 15.0) -> bytes:
        if marker == "AOS_SD_INTERACTIVE=ok":
            return VALID_IDENTITY
        if marker == "AOS_SD_STATE_DONE":
            return self.state
        raise AssertionError(f"unexpected marker {marker!r}")

    def write_log(self, data: bytes) -> None:
        pass

    def wait_for_line(self, marker: bytes, timeout: float) -> None:
        if marker != b"AOS_SD_POWEROFF_SENT":
            raise AssertionError(f"unexpected line {marker!r}")

    def reap(self, timeout: float = 30.0) -> int:
        if self.reap_error is not None:
            raise self.reap_error
        self.buffer.extend(self.shutdown)
        self.status = self.final_status
        return self.status

    def abort(self) -> None:
        pass


class SmokeEvidenceTests(unittest.TestCase):
    """Verify smoke rejects incomplete or contradictory runtime evidence."""

    def setUp(self) -> None:
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.args = argparse.Namespace(
            minimal_dir=base,
            bundle=base,
            disk=base / "rootfs.raw",
            log_dir=base / "logs",
            accel="tcg",
            qmp_socket=None,
            boot_timeout=1.0,
            shutdown_timeout=1.0,
            expected_machine_id=MACHINE_ID,
        )
        self.args.log_dir.mkdir()

    def run_with(self, session: FakeSession) -> str:
        with mock.patch.object(smoke, "SerialSession", return_value=session), mock.patch.object(
            smoke.os, "write", return_value=1
        ):
            return smoke.run_once(self.args, 1)

    def test_valid_runtime_evidence_passes(self) -> None:
        self.assertIn("PASS", self.run_with(FakeSession()))

    def test_nonzero_qemu_exit_fails(self) -> None:
        with self.assertRaisesRegex(RuntimeError, "QEMU exited unsuccessfully"):
            self.run_with(FakeSession(status=1))

    def test_shutdown_timeout_fails(self) -> None:
        with self.assertRaisesRegex(RuntimeError, "did not exit"):
            self.run_with(FakeSession(reap_error=RuntimeError("QEMU did not exit")))

    def test_forced_poweroff_fails(self) -> None:
        shutdown = VALID_SHUTDOWN + b"poweroff -f\n"
        with self.assertRaisesRegex(RuntimeError, "forced poweroff"):
            self.run_with(FakeSession(shutdown=shutdown))

    def test_incomplete_shutdown_transaction_fails(self) -> None:
        shutdown = (
            b"systemd[1]: Shutting down.\n"
            b"systemd-shutdown[1]: Syncing filesystems and block devices.\n"
            b"systemd-shutdown[1]: Unmounting file systems.\n"
            b"systemd-shutdown[1]: Powering off.\n"
            b"reboot: Power down\n"
        )
        with self.assertRaisesRegex(RuntimeError, "shutdown transaction"):
            self.run_with(FakeSession(shutdown=shutdown))

    def test_inactive_aos_target_fails(self) -> None:
        state = (
            b"running\n"
            b"AOS_SD_IS_RC=0\n"
            b"ActiveState=inactive\n"
            b"SubState=dead\n"
            b"ActiveState=active\n"
            b"SubState=running\n"
            b"AOS_SD_STATE_DONE\n"
        )
        with self.assertRaisesRegex(RuntimeError, "aos.target"):
            self.run_with(FakeSession(state=state))

    def test_startup_requires_systemd_pid1_log_identity(self) -> None:
        startup = b"fake banner: systemd 255\n"
        with self.assertRaisesRegex(RuntimeError, "systemd startup"):
            self.run_with(FakeSession(startup=startup))


if __name__ == "__main__":
    unittest.main()
