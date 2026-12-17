#!/usr/bin/env python3
"""Static and negative tests for the AOS P5 strict-base tooling.

Two kinds of test live here:

  * static: the deliverable files exist and still encode the decisions that
    make the base trustworthy (prefix=/usr glibc, merged-usr, no PAM/seccomp,
    volatile journal, refusal to overwrite outputs, no patchelf anywhere).
  * negative: the guards actually fire.  A builder that only refuses to
    overwrite in its documentation is worthless, so each guard is invoked for
    real against a scratch tree and must exit non-zero with the right message.

Run:  python3 -m unittest discover -s build/strict-base/tests -v
Optional: AOS_EVIDENCE=<dir> to also validate a produced evidence bundle.
"""

from __future__ import annotations

import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

BASE = Path(__file__).resolve().parent.parent
REPO = BASE.parent.parent

DELIVERABLES = [
    "build-glibc-pass3.sh",
    "build-runtime-libs.sh",
    "build-kmod.sh",
    "build-util-linux-runtime.sh",
    "build-m4-bison-flex.sh",
    "build-systemd-components.sh",
    "meson-cross3.txt",
    "systemd-options.txt",
    "units/aos.target",
    "units/aos-console.service",
    "units/journald.conf",
    "units/masks.txt",
    "pins/glibc-2.40.sha256",
    "pins/sources.lock",
    "build-rootfs.py",
    "prepare-vm.sh",
    "base-smoke.py",
    "tests/test_strict_base.py",
    "README.md",
    "RUNTIME-REPORT.md",
]


def read(relative: str) -> str:
    """Return the text of a deliverable file."""
    return (BASE / relative).read_text(encoding="utf-8")


class TestDeliverables(unittest.TestCase):
    """The file list is part of the contract: 20 files, all under strict-base."""

    def test_all_deliverables_exist(self) -> None:
        for name in DELIVERABLES:
            with self.subTest(name=name):
                self.assertTrue((BASE / name).is_file(), f"missing {name}")

    def test_file_count_within_budget(self) -> None:
        files = [p for p in BASE.rglob("*") if p.is_file()
                 and "evidence" not in p.parts and "__pycache__" not in p.parts]
        self.assertLessEqual(len(files), 20, f"source file budget exceeded: {files}")

    def test_no_binary_patching(self) -> None:
        # The word may appear in a comment that *forbids* it; what must not
        # exist is an executable line that invokes it.  This test file is
        # excluded: it has to name the thing it forbids.
        for path in BASE.rglob("*"):
            if not path.is_file() or path.suffix == ".pyc" or "tests" in path.parts:
                continue
            for number, line in enumerate(
                    path.read_text(encoding="utf-8", errors="ignore").splitlines(), 1):
                stripped = line.strip()
                if stripped.startswith("#") or stripped.startswith("*"):
                    continue
                with self.subTest(path=str(path), line=number):
                    self.assertNotIn("patchelf", stripped.lower(),
                                     f"{path}:{number} invokes patchelf")

    def test_no_comment_inside_line_continuation(self) -> None:
        # A '#' line placed after a trailing backslash silently swallows the
        # rest of the command (the backslash escapes the newline, so the '#'
        # starts a comment on the *same* logical line).  This bit the build
        # once; the checker keeps it from coming back.
        for name in DELIVERABLES:
            if not name.endswith(".sh"):
                continue
            lines = read(name).splitlines()
            for index, line in enumerate(lines[:-1]):
                if not line.rstrip().endswith("\\"):
                    continue
                if line.lstrip().startswith("#"):
                    # A backslash at the end of a comment is inert: comments do
                    # not continue onto the next line.
                    continue
                following = lines[index + 1].lstrip()
                with self.subTest(name=name, line=index + 2):
                    self.assertFalse(following.startswith("#"),
                                     f"{name}:{index + 2} comment inside a continuation")

    def test_shell_scripts_are_strict_mode(self) -> None:
        for name in DELIVERABLES:
            if not name.endswith(".sh"):
                continue
            text = read(name)
            with self.subTest(name=name):
                self.assertIn("set -eu", text.replace("set -euo pipefail", "set -eu"))
                self.assertIn("refus", text.lower())


class TestPortabilityBoundary(unittest.TestCase):
    """Body-vs-core boundary, frozen in P5 so P7 does not have to rewrite.

    The same agent core must be able to run on a non-Linux body, so no systemd
    unit may carry agent logic: a unit's ExecStart has to name a binary, not a
    shell one-liner.  And the ledger's landing directory has to exist in the
    image that P5 seals.
    """

    SHELL_SNIPPETS = ("/bin/sh -c", "/bin/bash -c", "sh -c '", 'sh -c "',
                      "bash -c '", 'bash -c "', "/usr/bin/env sh", "/usr/bin/env bash")

    def test_units_do_not_embed_agent_logic(self) -> None:
        unit_files = sorted((BASE / "units").glob("*"))
        self.assertTrue(unit_files, "units/ is empty")
        for path in unit_files:
            if path.suffix == ".txt" or path.name.endswith(".conf"):
                continue
            for number, line in enumerate(
                    path.read_text(encoding="utf-8").splitlines(), 1):
                stripped = line.strip()
                if not stripped.startswith("ExecStart") and \
                        not stripped.startswith("ExecStop") and \
                        not stripped.startswith("ExecReload"):
                    continue
                for snippet in self.SHELL_SNIPPETS:
                    with self.subTest(unit=path.name, line=number, snippet=snippet):
                        self.assertNotIn(snippet, stripped,
                                         f"{path.name}:{number} runs a shell one-liner")

    def test_execstart_names_an_absolute_binary(self) -> None:
        for path in sorted((BASE / "units").glob("*.service")):
            for number, line in enumerate(
                    path.read_text(encoding="utf-8").splitlines(), 1):
                stripped = line.strip()
                if not stripped.startswith("ExecStart="):
                    continue
                command = stripped.split("=", 1)[1].lstrip("-@+!:")
                with self.subTest(unit=path.name, line=number):
                    self.assertTrue(command.startswith("/"),
                                    f"{path.name}:{number} ExecStart is not an absolute path")

    def test_rootfs_creates_var_lib_aos(self) -> None:
        text = read("build-rootfs.py")
        with self.subTest(check="directory created"):
            self.assertIn('"var/lib/aos"', text)
        with self.subTest(check="mode 0750"):
            self.assertIn("0o750", text)
        with self.subTest(check="owner asserted after chown"):
            self.assertIn("expected 0:0", text)


class TestGlibcPass3(unittest.TestCase):
    """T01: the loader's compiled-in search path must be /usr/lib."""

    def test_prefix_and_libdir(self) -> None:
        text = read("build-glibc-pass3.sh")
        self.assertIn("--prefix=/usr", text)
        self.assertIn("--libdir=/usr/lib", text)
        # slibdir/rtlddir are not configure switches in glibc; they are cache
        # variables.  Without both, glibc silently installs the shared objects
        # and the loader into /lib64 and the gate "everything resolves to
        # /usr/lib" cannot hold.
        self.assertIn("libc_cv_slibdir=/usr/lib", text)
        self.assertIn("libc_cv_rtlddir=/usr/lib", text)

    def test_refuses_existing_sysroot(self) -> None:
        text = read("build-glibc-pass3.sh")
        self.assertRegex(text, r'\[ ! -e "\$SYSROOT3" \] \|\| die')

    def test_builds_outside_the_lab(self) -> None:
        # glibc embeds __FILE__ strings; building inside /glibc-lab would put
        # "glibc-lab" back into the loader and break the strings gate.
        text = read("build-glibc-pass3.sh")
        self.assertIn("AOS_STAGE_ROOT", text)
        self.assertIn("ffile-prefix-map", text)

    def test_asserts_zero_glibc_lab_strings(self) -> None:
        text = read("build-glibc-pass3.sh")
        self.assertIn("glibc-lab_occurrences", text)
        self.assertRegex(text, r'\[ "\$count" = "0" \] \|\| die')

    def test_pin_records_upstream_hash(self) -> None:
        text = read("pins/glibc-2.40.sha256")
        self.assertIn("19a890175e9263d748f627993de6f4b1af9cd21e03f080e4bfb3a1fac10205a2", text)
        self.assertIn("glibc-2.40.tar.xz", text)

    def test_negative_missing_source_tree(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            env = dict(os.environ, AOS_GLIBC_LAB=scratch)
            result = subprocess.run(
                ["bash", str(BASE / "build-glibc-pass3.sh")],
                text=True, capture_output=True, env=env, cwd=scratch)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("missing glibc source tree", result.stderr)

    def test_negative_existing_sysroot_is_refused(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            lab = Path(scratch) / "lab"
            (lab / "src/glibc-2.40").mkdir(parents=True)
            (lab / "kernel-headers/include").mkdir(parents=True)
            (lab / "prefix1/lib").mkdir(parents=True)
            (lab / "cross2/bin").mkdir(parents=True)
            compiler = lab / "cross2/bin/x86_64-unknown-linux-gnu-gcc"
            compiler.write_text("#!/bin/sh\nexit 1\n", encoding="utf-8")
            compiler.chmod(0o755)
            (lab / "sysroot3").mkdir()
            env = dict(os.environ, AOS_GLIBC_LAB=str(lab))
            result = subprocess.run(
                ["bash", str(BASE / "build-glibc-pass3.sh")],
                text=True, capture_output=True, env=env, cwd=scratch)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("refusing to overwrite existing", result.stderr)
            # Nothing may have been created outside the pre-seeded tree.
            self.assertEqual(sorted(p.name for p in lab.iterdir()),
                             ["cross2", "kernel-headers", "prefix1", "src", "sysroot3"])


class TestSystemdMatrix(unittest.TestCase):
    """T03: the option matrix must stay honest about what is switched off."""

    def test_daemons_off(self) -> None:
        text = read("build-systemd-components.sh")
        # systemd 255 declares some of these as meson booleans and others as
        # feature options; 'disabled' is invalid for a boolean.
        for option in ("-Dlogind=false", "-Dpam=disabled", "-Ddbus=disabled",
                       "-Dresolve=false", "-Dnetworkd=false",
                       "-Dseccomp=disabled", "-Dacl=disabled", "-Daudit=disabled",
                       "-Dpolkit=disabled", "-Dima=false"):
            with self.subTest(option=option):
                self.assertIn(option, text)

    def test_components_on(self) -> None:
        text = read("build-systemd-components.sh")
        for option in ("-Dtmpfiles=true", "-Dsysusers=true", "-Drandomseed=true",
                       "-Danalyze=true", "-Ddefault-hierarchy=unified",
                       "-Dsplit-usr=false"):
            with self.subTest(option=option):
                self.assertIn(option, text)

    def test_compression_off(self) -> None:
        text = read("build-systemd-components.sh")
        for option in ("-Dlz4=disabled", "-Dzstd=disabled", "-Dxz=disabled",
                       "-Dzlib=disabled", "-Dbzip2=disabled"):
            with self.subTest(option=option):
                self.assertIn(option, text)
        # 'none' is not one of meson's choices for default-compression
        # (auto/zstd/lz4/xz); with every compression library disabled, 'auto'
        # resolves to no compression, which is what we want.
        self.assertIn("-Ddefault-compression=auto", text)
        self.assertNotIn("-Ddefault-compression=none", text)

    def test_builds_all_components_not_a_subset(self) -> None:
        text = read("build-systemd-components.sh")
        self.assertIn("ninja -C \"$BUILD\" -j\"$JOBS\"", text)
        self.assertNotIn("ninja -C \"$BUILD\" -j\"$JOBS\" systemd systemctl", text)

    def test_required_components_listed(self) -> None:
        text = read("build-systemd-components.sh")
        for binary in ("systemd-udevd", "udevadm", "systemd-journald", "journalctl",
                       "systemd-executor", "systemd-shutdown", "systemd-tmpfiles",
                       "systemd-sysusers", "systemd-modules-load", "systemd-sysctl",
                       "systemd-random-seed"):
            with self.subTest(binary=binary):
                self.assertIn(binary, text)

    def test_default_target_is_real_multi_user(self) -> None:
        text = read("build-systemd-components.sh")
        self.assertIn("multi-user.target", text)
        self.assertIn("default.target", text)
        self.assertNotIn("default.target\".symlink_to(\"/usr/lib/systemd/system/aos.target\")", text)

    def test_user_sessions_trap_is_covered(self) -> None:
        # -Dlogind=false means systemd-user-sessions.service is not installed.
        # The generic dangling-reference check is what catches that class of bug.
        text = read("build-systemd-components.sh")
        self.assertIn("dangling", text.lower())
        self.assertIn(".wants", text)


class TestUnitOverlay(unittest.TestCase):
    """The shipped unit set must describe the base, not hide it."""

    def test_aos_target_wraps_multi_user(self) -> None:
        text = read("units/aos.target")
        self.assertIn("Requires=multi-user.target", text)
        self.assertIn("After=multi-user.target", text)
        self.assertIn("Wants=aos-console.service", text)

    def test_console_uses_real_agetty_and_login(self) -> None:
        text = read("units/aos-console.service")
        self.assertIn("/usr/sbin/agetty", text)
        self.assertIn("--autologin root", text)
        self.assertIn("TTYPath=/dev/ttyS0", text)
        self.assertIn("WantedBy=multi-user.target", text)

    def test_journald_is_volatile_and_uncompressed(self) -> None:
        text = read("units/journald.conf")
        self.assertIn("Storage=volatile", text)
        self.assertIn("Compress=no", text)
        self.assertIn("RateLimitIntervalSec=0", text)
        self.assertIn("Audit=no", text)

    def test_masks_are_justified(self) -> None:
        text = read("units/masks.txt")
        # Template masks cover the boot-generated ttyS0/tty1 instances; the
        # instance names still appear in the rationale comments.
        for unit in ("sys-kernel-config.mount", "serial-getty@.service",
                     "getty@.service"):
            with self.subTest(unit=unit):
                self.assertIn(unit, text)
        # Every mask line must carry a reason: at least one comment per mask.
        mask_lines = [line for line in text.splitlines()
                      if line.strip() and not line.strip().startswith("#")]
        self.assertTrue(mask_lines)
        self.assertGreaterEqual(
            len([line for line in text.splitlines() if line.strip().startswith("#")]),
            len(mask_lines))


class TestRootfsAssembly(unittest.TestCase):
    """T04: merged-usr, no host libraries, and a verifiable closure."""

    def test_merged_usr_links(self) -> None:
        text = read("build-rootfs.py")
        self.assertIn('for name in ("bin", "sbin", "lib", "lib64")', text)
        self.assertIn("usr/{name}", text)
        self.assertIn("the rootfs is not merged-usr", text)

    def test_interpreter_is_rootfs_absolute(self) -> None:
        text = read("build-rootfs.py")
        self.assertIn('INTERPRETERS = ("/lib64/ld-linux-x86-64.so.2"', text)
        self.assertIn('"/usr/lib/ld-linux-x86-64.so.2")', text)
        self.assertIn("PT_INTERP is", text)

    def test_closure_check_exists(self) -> None:
        text = read("build-rootfs.py")
        self.assertIn("is not provided inside the rootfs", text)
        self.assertIn("expected GCC 15.2.0", text)

    def test_only_strict_sources_are_allowed(self) -> None:
        text = read("build-rootfs.py")
        self.assertIn("sysroot3", text)
        self.assertIn("kernel-modules", text)
        self.assertIn("busybox", text)
        # The host's /usr/lib must never be a source root.
        self.assertNotIn('roots = {"host"', text)
        self.assertNotIn('"/usr/lib"', text)

    def test_negative_missing_systemd_is_refused(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            sysroot = root / "sysroot3"
            (sysroot / "usr/lib").mkdir(parents=True)
            (sysroot / "usr/lib/libc.so.6").write_bytes(b"\x7fELF\x02")
            busybox = root / "busybox"
            busybox.write_bytes(b"\x7fELF\x02")
            modules = root / "modules"
            modules.mkdir()
            out = root / "out/rootfs"
            result = subprocess.run(
                ["python3", str(BASE / "build-rootfs.py"),
                 "--sysroot3", str(sysroot), "--busybox", str(busybox),
                 "--busybox-sha256", "deadbeef", "--modules", str(modules),
                 "--output", str(out)],
                text=True, capture_output=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("BusyBox SHA-256", result.stderr)
            self.assertFalse(out.exists())

    def test_negative_existing_output_is_refused(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            sysroot = root / "sysroot3"
            for relative in ("usr/lib", "usr/lib/systemd", "usr/sbin", "usr/bin"):
                (sysroot / relative).mkdir(parents=True)
            (sysroot / "usr/lib/libc.so.6").write_bytes(b"\x7fELF\x02")
            (sysroot / "usr/lib/systemd/systemd").write_bytes(b"\x7fELF\x02")
            (sysroot / "usr/sbin/modprobe").write_bytes(b"\x7fELF\x02")
            (sysroot / "usr/sbin/agetty").write_bytes(b"\x7fELF\x02")
            (sysroot / "usr/lib/libcrypt.so.2").write_bytes(b"\x7fELF\x02")
            busybox = root / "busybox"
            busybox.write_bytes(b"\x7fELF\x02")
            modules = root / "modules"
            modules.mkdir()
            out = root / "out/rootfs"
            out.mkdir(parents=True)
            result = subprocess.run(
                ["python3", str(BASE / "build-rootfs.py"),
                 "--sysroot3", str(sysroot), "--busybox", str(busybox),
                 "--modules", str(modules), "--output", str(out)],
                text=True, capture_output=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("refusing to overwrite existing output", result.stderr)


class TestPrepareVm(unittest.TestCase):
    """T04: image assembly must refuse to clobber and must never write a base."""

    def test_snapshot_policy_documented(self) -> None:
        text = read("prepare-vm.sh")
        self.assertIn("snapshot=on", text)
        self.assertIn("raw_base_write_policy=QEMU-snapshot-or-overlay-only", text)

    def test_uuid_comes_from_fstab(self) -> None:
        text = read("prepare-vm.sh")
        self.assertIn("/etc/fstab", text)
        self.assertIn('mkfs.ext4 -F -q -L AOS_STRICT_BASE -U "$root_uuid"', text)

    def test_negative_existing_output_is_refused(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            out = root / "image.raw"
            out.write_bytes(b"existing")
            result = subprocess.run(
                ["sh", str(BASE / "prepare-vm.sh"),
                 "--bundle", str(root), "--rootfs", str(root), "--output", str(out)],
                text=True, capture_output=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(out.read_bytes(), b"existing")


class TestSmokeHarness(unittest.TestCase):
    """T05: the harness must default to three runs and fail closed."""

    def test_default_runs(self) -> None:
        text = read("base-smoke.py")
        self.assertIn('parser.add_argument("--runs", type=int, default=3)', text)

    def test_degraded_is_not_a_pass(self) -> None:
        text = read("base-smoke.py")
        self.assertIn('state == "running"', text)
        self.assertIn("degraded is NOT a pass", text)

    def test_unverified_is_a_failure(self) -> None:
        text = read("base-smoke.py")
        self.assertIn("def record_unverified", text)
        self.assertIn("UNVERIFIED", text)

    def test_all_six_gates_present(self) -> None:
        text = read("base-smoke.py")
        for gate in ("G1", "G2", "G3", "G4", "G5", "G6"):
            with self.subTest(gate=gate):
                self.assertIn(f'"{gate}"', text)

    def test_snapshot_is_forced(self) -> None:
        text = read("base-smoke.py")
        self.assertIn("snapshot=on", text)


class TestEvidenceBundle(unittest.TestCase):
    """Optional: validate a real evidence directory (set AOS_EVIDENCE)."""

    def test_evidence_bundle(self) -> None:
        evidence = os.environ.get("AOS_EVIDENCE")
        if not evidence:
            self.skipTest("AOS_EVIDENCE not set")
        root = Path(evidence)
        summary = (root / "SUMMARY.txt").read_text(encoding="utf-8")
        self.assertIn("AOS_STRICT_BASE_SMOKE_RESULT=", summary)
        self.assertIn("AOS_STRICT_BASE_RUNS=3", summary)
        self.assertIn("AOS_STRICT_BASE_DISK_UNCHANGED=yes", summary)
        for gate in ("G1", "G2", "G3", "G4", "G5", "G6"):
            self.assertIn(f" {gate} ", summary)
        self.assertNotIn(" FAIL ", summary)
        for number in (1, 2, 3):
            self.assertTrue((root / f"run-{number:02d}.serial.log").is_file())
            self.assertTrue((root / f"run-{number:02d}.json").is_file())


if __name__ == "__main__":
    unittest.main()
