#!/usr/bin/env python3
"""Independent synthetic tests for the AOS minimal VM tooling.

These tests never start QEMU or touch a block device.  A tiny fake QEMU process
is used only to inspect launcher arguments and the serial-smoke harness.
"""

import hashlib
import importlib.util
import os
import pathlib
import shutil
import stat
import struct
import subprocess
import sys
import tempfile
import unittest
from unittest import mock


HERE = pathlib.Path(__file__).resolve().parent
MINIMAL_VM = HERE.parent
TEMP_ROOT = HERE / ".tmp"
SHELL_FILES = [
    "common.sh",
    "build-minimal-vm.sh",
    "init",
    "net",
    "run-qemu.sh",
    "prepare-disk.sh",
]


def run(command, *, env=None, check=False):
    return subprocess.run(
        [str(part) for part in command],
        text=True,
        capture_output=True,
        env=env,
        check=check,
    )


def sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def write_manifest(root, names):
    lines = [f"{sha256(root / name)}  {name}" for name in names]
    (root / "SHA256SUMS").write_text("\n".join(lines) + "\n", encoding="utf-8")


def synthetic_static_elf(path):
    """Create a minimal ELF64 x86-64 ET_EXEC with one PT_LOAD and no PT_INTERP."""
    ident = b"\x7fELF" + bytes([2, 1, 1, 0]) + bytes(8)
    header = ident + struct.pack(
        "<HHIQQQIHHHHHH",
        2,
        62,
        1,
        0,
        64,
        0,
        0,
        64,
        56,
        1,
        0,
        0,
        0,
    )
    program_header = struct.pack(
        "<IIQQQQQQ",
        1,
        5,
        0,
        0,
        0,
        len(header),
        len(header),
        0x1000,
    )
    path.write_bytes(header + program_header)


def make_kernel_bundle(root):
    root.mkdir()
    (root / "bzImage").write_bytes(b"synthetic kernel for packaging tests\n")
    (root / "config-test").write_text(
        "CONFIG_BLK_DEV_INITRD=y\n"
        "CONFIG_PROC_FS=y\n"
        "CONFIG_SYSFS=y\n"
        "CONFIG_SERIAL_8250_CONSOLE=y\n"
        "CONFIG_EFI_STUB=y\n",
        encoding="utf-8",
    )
    write_manifest(root, ["bzImage", "config-test"])


def make_busybox(path):
    synthetic_static_elf(path)
    return sha256(path)


def build_bundle(kernel, busybox, output, *, shell=None):
    command = [
        shell or MINIMAL_VM / "build-minimal-vm.sh",
        "--kernel-dir",
        kernel,
        "--busybox",
        busybox,
        "--busybox-sha256",
        sha256(busybox),
        "--provenance",
        "synthetic QA ELF; packaging test only",
        "--output",
        output,
    ]
    if shell is not None:
        command.insert(1, str(MINIMAL_VM / "build-minimal-vm.sh"))
    return run(command)


def parse_newc(data):
    offset = 0
    entries = {}
    while True:
        header = data[offset : offset + 110]
        if len(header) != 110 or not header.startswith(b"070701"):
            raise AssertionError("invalid newc header")
        fields = [
            int(header[6 + index * 8 : 14 + index * 8], 16)
            for index in range(13)
        ]
        size = fields[6]
        name_size = fields[11]
        name_start = offset + 110
        name = data[name_start : name_start + name_size].rstrip(b"\0").decode()
        offset = (name_start + name_size + 3) & ~3
        content = data[offset : offset + size]
        offset = (offset + size + 3) & ~3
        if name == "TRAILER!!!":
            return entries
        entries[name] = (fields[1], content)


def make_disk(path, *, systemd="NOT_PROVIDED"):
    path.write_bytes(b"synthetic raw disk\n")
    pathlib.Path(str(path) + ".SHA256SUMS").write_text(
        f"{sha256(path)}  {path.name}\n", encoding="utf-8"
    )
    pathlib.Path(str(path) + ".provenance.txt").write_text(
        "AOS_DISK_FORMAT=1\n"
        f"rootfs_systemd={systemd}\n"
        "rootfs_systemd_verification=UNVERIFIED\n",
        encoding="utf-8",
    )


def make_uefi_inputs(root, bundle):
    root.mkdir()
    (root / "grub.cfg").write_text("synthetic grub config\n", encoding="utf-8")
    (root / "payload").write_bytes(b"synthetic UEFI payload\n")
    write_manifest(root, ["grub.cfg", "payload"])
    esp = root.parent / "esp.raw"
    esp.write_bytes(b"synthetic ESP\n")
    pathlib.Path(str(esp) + ".SHA256SUMS").write_text(
        f"{sha256(esp)}  {esp.name}\n", encoding="utf-8"
    )
    code = root.parent / "OVMF_CODE.fd"
    variables = root.parent / "OVMF_VARS.fd"
    code.write_bytes(b"synthetic OVMF code\n")
    variables.write_bytes(b"synthetic OVMF vars\n")
    return esp, code, variables


def load_network_recovery():
    spec = importlib.util.spec_from_file_location(
        "aos_network_recovery", MINIMAL_VM / "network-recovery-test.py"
    )
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class MinimalVmTests(unittest.TestCase):
    def setUp(self):
        if not TEMP_ROOT.exists():
            TEMP_ROOT.mkdir()
        self.temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.root = pathlib.Path(self.temp.name)
        self.kernel = self.root / "kernel"
        make_kernel_bundle(self.kernel)
        self.busybox = self.root / "busybox"
        self.busybox_sha = make_busybox(self.busybox)

    def tearDown(self):
        self.temp.cleanup()

    def make_bundle(self, name="bundle"):
        output = self.root / name
        result = build_bundle(self.kernel, self.busybox, output)
        self.assertEqual(result.returncode, 0, result.stderr)
        return output

    def test_static_syntax_and_help(self):
        for name in SHELL_FILES:
            with self.subTest(shell=name):
                result = run(["/bin/sh", "-n", MINIMAL_VM / name])
                self.assertEqual(result.returncode, 0, result.stderr)
        compile(
            (MINIMAL_VM / "smoke-test.py").read_text(encoding="utf-8"),
            str(MINIMAL_VM / "smoke-test.py"),
            "exec",
        )
        for script in ["build-minimal-vm.sh", "run-qemu.sh", "prepare-disk.sh"]:
            with self.subTest(help=script):
                result = run([MINIMAL_VM / script, "--help"])
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertIn("Usage:", result.stdout)
        result = run([sys.executable, MINIMAL_VM / "smoke-test.py", "--syntax-only"])
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("SYNTAX_PASS", result.stdout)

        with self.subTest(tool="network-recovery syntax"):
            result = run(
                [
                    sys.executable,
                    MINIMAL_VM / "network-recovery-test.py",
                    "--syntax-only",
                ]
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn("NETWORK_RECOVERY_SYNTAX_PASS", result.stdout)

        with self.subTest(tool="network-recovery rejects uefi"):
            result = run(
                [
                    sys.executable,
                    MINIMAL_VM / "network-recovery-test.py",
                    "--mode",
                    "uefi",
                    "--log-dir",
                    self.root / "network-recovery-logs",
                ]
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("invalid choice", result.stderr)
            self.assertIn("uefi", result.stderr)

    def test_build_happy_path_and_initramfs_contents(self):
        bundle = self.make_bundle()
        self.assertEqual(
            set(path.name for path in bundle.iterdir()),
            {"bzImage", "config", "initramfs.cpio", "provenance.txt", "SHA256SUMS"},
        )
        entries = parse_newc((bundle / "initramfs.cpio").read_bytes())
        regular = {
            name for name, (mode, _) in entries.items() if stat.S_ISREG(mode)
        }
        symlinks = {
            name for name, (mode, _) in entries.items() if stat.S_ISLNK(mode)
        }
        self.assertIn("bin/busybox", regular)
        self.assertIn("init", regular)
        self.assertIn("sbin/net", regular)
        self.assertIn("bin/sh", symlinks)
        self.assertIn("sbin/init", symlinks)
        self.assertNotIn("bin/bash", regular)
        self.assertNotIn("usr/bin/python3", regular)
        self.assertIn("host_binaries_in_initramfs=none", (bundle / "provenance.txt").read_text())
        result = run(
            [
                "/bin/sh",
                "-c",
                '. "$1"; require_bundle "$2"',
                "sh",
                MINIMAL_VM / "common.sh",
                bundle,
            ]
        )
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_build_rejects_hash_tamper(self):
        output = self.root / "bundle"
        result = run(
            [
                MINIMAL_VM / "build-minimal-vm.sh",
                "--kernel-dir",
                self.kernel,
                "--busybox",
                self.busybox,
                "--busybox-sha256",
                "0" * 64,
                "--provenance",
                "synthetic QA ELF",
                "--output",
                output,
            ]
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("SHA256 mismatch", result.stderr)
        self.assertFalse(output.exists())

    def test_build_rejects_missing_kernel_config_requirement(self):
        config = self.kernel / "config-test"
        config.write_text(
            "CONFIG_BLK_DEV_INITRD=y\n"
            "CONFIG_SYSFS=y\n"
            "CONFIG_SERIAL_8250_CONSOLE=y\n",
            encoding="utf-8",
        )
        write_manifest(self.kernel, ["bzImage", "config-test"])
        output = self.root / "bundle"
        result = build_bundle(self.kernel, self.busybox, output)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("CONFIG_PROC_FS=y", result.stderr)
        self.assertFalse(output.exists())

    def test_build_rejects_existing_output(self):
        output = self.root / "bundle"
        output.mkdir()
        result = build_bundle(self.kernel, self.busybox, output)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("output must not already exist", result.stderr)

    def test_manifest_rejects_traversal_and_symlink_escape(self):
        base = self.root / "base"
        base.mkdir()
        outside = self.root / "outside"
        outside.write_bytes(b"outside\n")
        traversal = base / "SHA256SUMS"
        traversal.write_text(f"{sha256(outside)}  ../outside\n", encoding="utf-8")
        result = run(
            [
                "/bin/sh",
                "-c",
                '. "$1"; verify_manifest "$2" "$3"',
                "sh",
                MINIMAL_VM / "common.sh",
                traversal,
                base,
            ]
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("unsafe manifest path", result.stderr)
        (base / "link").symlink_to(outside)
        traversal.write_text(f"{sha256(outside)}  link\n", encoding="utf-8")
        result = run(
            [
                "/bin/sh",
                "-c",
                '. "$1"; verify_manifest "$2" "$3"',
                "sh",
                MINIMAL_VM / "common.sh",
                traversal,
                base,
            ]
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("escapes artifact directory", result.stderr)

    def test_run_qemu_direct_dry_run_and_tampered_bundle(self):
        bundle = self.make_bundle()
        result = run(
            [
                MINIMAL_VM / "run-qemu.sh",
                "--mode",
                "direct-kernel",
                "--bundle",
                bundle,
                "--dry-run",
            ]
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("-kernel", result.stdout)
        self.assertIn("-initrd", result.stdout)
        self.assertIn("AOS_UEFI_PASS_THROUGH=no", result.stdout)

        with self.subTest(feature="QMP absolute path accepted"):
            qmp_socket = self.root / "qmp.sock"
            result = run(
                [
                    MINIMAL_VM / "run-qemu.sh",
                    "--mode",
                    "direct-kernel",
                    "--bundle",
                    bundle,
                    "--qmp-socket",
                    qmp_socket,
                    "--dry-run",
                ]
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn(f"-qmp unix:{qmp_socket}", result.stdout)

        with self.subTest(feature="QMP relative path refused"):
            result = run(
                [
                    MINIMAL_VM / "run-qemu.sh",
                    "--mode",
                    "direct-kernel",
                    "--bundle",
                    bundle,
                    "--qmp-socket",
                    "relative.sock",
                    "--dry-run",
                ]
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("absolute Unix socket path", result.stderr)

        with self.subTest(feature="QMP existing path refused"):
            qmp_socket = self.root / "existing.sock"
            qmp_socket.write_bytes(b"existing")
            result = run(
                [
                    MINIMAL_VM / "run-qemu.sh",
                    "--mode",
                    "direct-kernel",
                    "--bundle",
                    bundle,
                    "--qmp-socket",
                    qmp_socket,
                    "--dry-run",
                ]
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("path already exists", result.stderr)

        with self.subTest(feature="ignored QMP off cannot pass and logs remain"):
            network = load_network_recovery()

            class FakeSerial:
                def __init__(self, command, timeout):
                    self.command = command
                    self.deadline = 0
                    self.process = type("FakeProcess", (), {"returncode": 0})()
                    self.transcript = bytearray(
                        b"=== AOS_MINIMAL_IDENTITY_BEGIN ===\n"
                        b"AOS_IDENTITY=aos\n"
                        b"AOS_PID1=1\n"
                        b"=== AOS_MINIMAL_IDENTITY_END ===\n"
                    )
                    self.ping_results = iter([0, 0])

                def wait_for_prompt(self):
                    return None

                def run_command(self, line):
                    if line == "net eth0":
                        return "AOS_DHCP=eth0 ip=10.0.2.15 router=10.0.2.2\n"
                    if line == "cat /etc/resolv.conf":
                        return "nameserver 10.0.2.3\n"
                    return ""

                def ping(self):
                    return "", next(self.ping_results)

                def poweroff(self):
                    return None

                def finish(self, log_path):
                    log_path.write_bytes(self.transcript)

            class FakeQmp:
                def __init__(self, path, deadline):
                    self.path = path
                    self.transcript = []

                def connect(self):
                    return None

                def set_link(self, state):
                    self.transcript.append(f"set_link aosnet {state}")

                def close(self):
                    return None

            log_dir = self.root / "network-recovery-negative"
            log_dir.mkdir()
            with mock.patch.object(network, "SerialSession", FakeSerial), mock.patch.object(
                network, "QmpClient", FakeQmp
            ):
                with self.assertRaisesRegex(
                    AssertionError, "gateway ping unexpectedly succeeded with link off"
                ):
                    network.run_round(
                        ["fake-qemu", "--qmp-socket", str(log_dir / "qmp.sock")],
                        log_dir,
                        1,
                        1.0,
                        require_disk_root=False,
                    )
            serial_logs = list(log_dir.glob("serial-*.log"))
            qmp_logs = list(log_dir.glob("qmp-*.log"))
            self.assertEqual(len(serial_logs), 1)
            self.assertEqual(len(qmp_logs), 1)
            self.assertIn("AOS_IDENTITY=aos", serial_logs[0].read_text())
            self.assertIn("set_link aosnet off", qmp_logs[0].read_text())

        with (bundle / "initramfs.cpio").open("ab") as stream:
            stream.write(b"tamper")
        result = run(
            [
                MINIMAL_VM / "run-qemu.sh",
                "--mode",
                "direct-kernel",
                "--bundle",
                bundle,
                "--dry-run",
            ]
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("SHA256 mismatch", result.stderr)

    def test_run_qemu_disk_snapshot_and_systemd_ack(self):
        bundle = self.make_bundle()
        disk = self.root / "root.raw"
        make_disk(disk, systemd="PROVIDED_UNVERIFIED")
        base_command = [
            MINIMAL_VM / "run-qemu.sh",
            "--mode",
            "disk",
            "--bundle",
            bundle,
            "--disk",
            disk,
            "--dry-run",
        ]
        result = run(base_command)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("--ack-systemd-unverified", result.stderr)
        result = run([*base_command, "--ack-systemd-unverified"])
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("snapshot=on", result.stdout)
        make_disk(disk, systemd="NOT_PROVIDED")
        result = run(base_command)
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_run_qemu_uefi_uses_vars_copy_and_preserves_original(self):
        bundle = self.make_bundle()
        disk = self.root / "root.raw"
        make_disk(disk)
        esp, code, variables = make_uefi_inputs(self.root / "uefi", bundle)
        fake_qemu = self.root / "fake-qemu"
        fake_qemu.write_text(
            "#!/usr/bin/env python3\n"
            "import os, pathlib, sys\n"
            "args = sys.argv[1:]\n"
            "pathlib.Path(os.environ['AOS_FAKE_QEMU_LOG']).write_text('\\n'.join(args))\n"
            "for arg in args:\n"
            "    if arg.startswith('if=pflash,unit=1,'):\n"
            "        for item in arg.split(','):\n"
            "            if item.startswith('file='):\n"
            "                with open(item[5:], 'ab') as stream:\n"
            "                    stream.write(b'MUTATED')\n"
            "sys.exit(0)\n",
            encoding="utf-8",
        )
        fake_qemu.chmod(0o755)
        log = self.root / "qemu-args"
        env = os.environ.copy()
        env["AOS_FAKE_QEMU_LOG"] = str(log)
        original = variables.read_bytes()
        result = run(
            [
                MINIMAL_VM / "run-qemu.sh",
                "--mode",
                "uefi",
                "--bundle",
                bundle,
                "--disk",
                disk,
                "--uefi-disk",
                esp,
                "--uefi-dir",
                self.root / "uefi",
                "--ovmf-code",
                code,
                "--ovmf-vars",
                variables,
                "--ovmf-code-sha256",
                sha256(code),
                "--ovmf-vars-sha256",
                sha256(variables),
                "--qemu",
                fake_qemu,
            ],
            env=env,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(variables.read_bytes(), original)
        args = log.read_text(encoding="utf-8")
        self.assertIn("snapshot=on", args)
        self.assertIn("readonly=on", args)
        vars_arg = next(line for line in args.splitlines() if line.startswith("if=pflash,unit=1"))
        vars_copy = pathlib.Path(next(item[5:] for item in vars_arg.split(",") if item.startswith("file=")))
        self.assertNotEqual(vars_copy, variables)
        self.assertFalse(vars_copy.exists())

    def test_prepare_disk_reports_missing_dependency(self):
        restricted = self.root / "restricted-bin"
        restricted.mkdir()
        for name, source in [
            ("dirname", shutil.which("dirname")),
            ("python3", sys.executable),
        ]:
            (restricted / name).symlink_to(source)
        grep = restricted / "grep"
        grep.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
        grep.chmod(0o755)
        env = os.environ.copy()
        env["PATH"] = str(restricted)
        result = run(
            [
                MINIMAL_VM / "prepare-disk.sh",
                "--bundle",
                self.make_bundle(),
                "--busybox",
                self.busybox,
                "--busybox-sha256",
                self.busybox_sha,
                "--output",
                self.root / "root.raw",
            ],
            env=env,
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("missing required host tool: qemu-img", result.stderr)

    def test_build_under_dash(self):
        dash = shutil.which("dash")
        if dash is None:
            self.skipTest("dash is not installed")
        output = self.root / "bundle-dash"
        result = build_bundle(self.kernel, self.busybox, output, shell=dash)
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_smoke_three_cold_boots_logs_and_failure_exit(self):
        harness = self.root / "harness"
        harness.mkdir()
        shutil.copy2(MINIMAL_VM / "smoke-test.py", harness / "smoke-test.py")
        fake_qemu = harness / "run-qemu.sh"
        fake_qemu.write_text(
            "#!/usr/bin/env python3\n"
            "import os, sys, termios\n"
            "mode = os.environ.get('AOS_FAKE_SMOKE_MODE', 'good')\n"
            "attrs = termios.tcgetattr(sys.stdin.fileno())\n"
            "attrs[1] &= ~termios.OPOST\n"
            "termios.tcsetattr(sys.stdin.fileno(), termios.TCSANOW, attrs)\n"
            "pid = 7 if mode == 'badpid' else 1\n"
            "disk_identity = mode.startswith('disk-')\n"
            "print('=== AOS_MINIMAL_IDENTITY_BEGIN ===')\n"
            "print('AOS_IDENTITY=aos')\n"
            "print(f'AOS_PID1={pid}')\n"
            "print('AOS_UNAME=Linux 6.0 x86_64')\n"
            "print('AOS_INPUT_HASHES_BEGIN')\n"
            "print('a' * 64 + '  /bin/busybox')\n"
            "print('AOS_INPUT_HASHES_END')\n"
            "print('AOS_MOUNTS_BEGIN')\n"
            "print('proc /proc proc rw')\n"
            "print('sysfs /sys sysfs rw')\n"
            "print('devtmpfs /dev devtmpfs rw')\n"
            "if disk_identity and mode != 'disk-no-ext4':\n"
            "    print('/dev/vda / ext4 rw')\n"
            "if mode == 'disk-mount-failed':\n"
            "    print('AOS_DISK_MOUNT_FAILED=/dev/vda')\n"
            "if mode == 'disk-init-missing':\n"
            "    print('AOS_DISK_INIT_MISSING=/dev/vda')\n"
            "print('AOS_MOUNTS_END')\n"
            "print('=== AOS_MINIMAL_IDENTITY_END ===')\n"
            "print('AOS_REAL_SHELL_READY')\n"
            "print('AOS_PROMPT> ', end='', flush=True)\n"
            "if mode == 'silent':\n"
            "    sys.stdin.readline()\n"
            "    sys.exit(0)\n"
            "for line in sys.stdin:\n"
            "    command = line.strip()\n"
            "    if \"'AOS_POWEROFF_' '\" in command:\n"
            "        nonce = command.split(\"'AOS_POWEROFF_' '\", 1)[1].split(\"'\", 1)[0]\n"
            "        print(f'AOS_POWEROFF_{nonce}', flush=True)\n"
            "        sys.exit(0)\n"
            "    if \"'AOS_DONE_' '\" not in command:\n"
            "        continue\n"
            "    nonce = command.split(\"'AOS_DONE_' '\", 1)[1].split(\"'\", 1)[0]\n"
            "    if command.startswith(\"printf 'AOS_SMOKE_CMD_OK\"):\n"
            "        if mode != 'no-command':\n"
            "            print('AOS_SMOKE_CMD_OK', flush=True)\n"
            "    elif command.startswith('uname -srm'):\n"
            "        if mode != 'no-uname':\n"
            "            print('Linux 6.0 x86_64', flush=True)\n"
            "    elif command.startswith('cat /proc/mounts'):\n"
            "        print('AOS_MOUNTS_BEGIN', flush=True)\n"
            "        print('proc /proc proc rw', flush=True)\n"
            "        print('sysfs /sys sysfs rw', flush=True)\n"
            "        print('devtmpfs /dev devtmpfs rw', flush=True)\n"
            "        print('AOS_MOUNTS_END', flush=True)\n"
            "    elif command.startswith('net eth0'):\n"
            "        print('AOS_NET_BEGIN=eth0', flush=True)\n"
            "        if mode == 'empty-dhcp':\n"
            "            print('AOS_DHCP=eth0 ip= router=none', flush=True)\n"
            "        else:\n"
            "            print('AOS_DHCP=eth0 ip=10.0.2.15 router=10.0.2.2', flush=True)\n"
            "        print('AOS_NET_END=eth0', flush=True)\n"
            "    print(f'AOS_DONE_{nonce}', flush=True)\n"
            "    print('AOS_PROMPT> ', end='', flush=True)\n",
            encoding="utf-8",
        )
        fake_qemu.chmod(0o755)

        def invoke(mode, boots=None, boot_mode="direct-kernel"):
            log_dir = self.root / f"logs-{boot_mode}-{mode}"
            env = os.environ.copy()
            env["AOS_FAKE_SMOKE_MODE"] = mode
            command = [
                sys.executable,
                harness / "smoke-test.py",
                "--mode",
                boot_mode,
                "--timeout",
                "3",
                "--log-dir",
                log_dir,
            ]
            if boots is not None:
                command.extend(["--boots", str(boots)])
            return run(command, env=env), log_dir

        with self.subTest(case="three default cold boots"):
            result, log_dir = invoke("good")
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(result.stdout.count("SERIAL_LOG="), 3)
            self.assertIn("SMOKE_PASS: 3 cold boot(s)", result.stdout)
            logs = sorted(log_dir.glob("boot-*.log"))
            self.assertEqual(len(logs), 3)
            for log in logs:
                text = log.read_text(encoding="utf-8")
                self.assertIn("AOS_MINIMAL_IDENTITY_BEGIN", text)
                self.assertIn("AOS_POWEROFF_", text)
                self.assertNotIn("reboot: Power down", text)

        for mode, assertion in [
            ("no-command", "command"),
            ("no-uname", "uname_command"),
            ("empty-dhcp", "network"),
            ("badpid", "pid1"),
        ]:
            with self.subTest(case=f"reject {mode}"):
                result, _ = invoke(mode, boots=1)
                self.assertNotEqual(result.returncode, 0, result.stdout)
                self.assertIn(f"failed serial assertions: {assertion}", result.stderr)

        with self.subTest(case="disk mode accepts ext4 root"):
            result, _ = invoke("disk-valid", boots=1, boot_mode="disk")
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn("disk_root", result.stdout)
            self.assertIn("SMOKE_PASS: 1 cold boot(s), disk", result.stdout)

        with self.subTest(case="disk mode rejects missing ext4 root"):
            result, _ = invoke("disk-no-ext4", boots=1, boot_mode="disk")
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn("failed serial assertions: disk_root", result.stderr)

        for mode in ["disk-mount-failed", "disk-init-missing"]:
            with self.subTest(case=f"disk mode rejects {mode}"):
                result, _ = invoke(mode, boots=1, boot_mode="disk")
                self.assertNotEqual(result.returncode, 0, result.stdout)
                self.assertIn("disk root transition failed", result.stderr)

        with self.subTest(case="missing serial assertion exits nonzero"):
            result, log_dir = invoke("silent", boots=1)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("SMOKE_FAIL", result.stderr)
            self.assertEqual(len(list(log_dir.glob("boot-*.log"))), 1)


if __name__ == "__main__":
    unittest.main(verbosity=2)
