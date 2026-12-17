#!/usr/bin/env python3
"""Static and negative tests for the AOS P6 strict network deliverables."""

from __future__ import annotations

from pathlib import Path
import unittest

HERE = Path(__file__).resolve().parent.parent

DELIVERABLES = [
    "README.md",
    "RUNTIME-REPORT.md",
    "pins/sources.lock",
    "meson-cross-p6.txt",
    "build-systemd-networkd.sh",
    "build-wpa-strict.sh",
    "build-network-image.py",
    "network-smoke.py",
    "units/10-eth-dhcp.network",
    "units/wpa_supplicant.conf",
    "units/wpa_supplicant@.service",
    "tests/test_network_strict.py",
]


def read(name: str) -> str:
    """Read one deliverable as UTF-8."""
    return (HERE / name).read_text(encoding="utf-8")


class TestP6Deliverables(unittest.TestCase):
    """Check the source set and the hard boundaries."""

    def test_source_count_is_at_most_twelve(self) -> None:
        actual = sorted(
            str(path.relative_to(HERE))
            for path in HERE.rglob("*")
            if path.is_file() and "evidence" not in path.parts
            and "__pycache__" not in path.parts
        )
        self.assertLessEqual(len(actual), 12, actual)
        self.assertEqual(actual, sorted(DELIVERABLES))

    def test_pins_are_exact(self) -> None:
        text = read("pins/sources.lock")
        for digest in (
            "38e74f77bc47b1f75c8df5e3cac5038d2b481c1bdff2ec1376b8fcfad1e6e1c2",
            "69355cba5418b1beefbb0ab1dee8516ad863b19abab942b22535b6cd113012c5",
            "8beb7590674957b931de6b7f81c530b85dc7c1ad8fbda015398bc1e8d1ce8ec5",
        ):
            with self.subTest(digest=digest):
                self.assertIn(digest, text)

    def test_no_transition_binary_or_deb_fetch(self) -> None:
        for name in ("build-wpa-strict.sh", "build-systemd-networkd.sh"):
            text = read(name)
            self.assertNotIn("apt-get", text)
            self.assertNotIn("dpkg-deb", text)
            self.assertNotIn("CC=gcc-11", text)


class TestSystemdRebuild(unittest.TestCase):
    """T1 must change exactly one P5 option and keep BPF deferred."""

    def test_networkd_enabled_resolve_disabled(self) -> None:
        text = read("build-systemd-networkd.sh")
        self.assertIn("-Dtimesyncd=false -Dnetworkd=true -Dresolve=false", text)
        self.assertIn("-Dnss-resolve=disabled", text)
        self.assertIn("-Ddbus=disabled", text)

    def test_isolated_sysroot_and_build_dir(self) -> None:
        text = read("build-systemd-networkd.sh")
        self.assertIn("sysroot-p6", text)
        self.assertIn("work/p6-systemd", text)
        self.assertNotIn("DESTDIR=\"$SYSROOT3\"", text)

    def test_networkd_units_required(self) -> None:
        text = read("build-systemd-networkd.sh")
        for unit in ("systemd-networkd.service", "systemd-networkd.socket",
                     "systemd-networkd-wait-online.service"):
            with self.subTest(unit=unit):
                self.assertIn(unit, text)

    def test_bpf_is_not_a_pass(self) -> None:
        text = read("RUNTIME-REPORT.md")
        self.assertIn("G-BPF: DEFERRED / UNVERIFIED", text)
        self.assertNotIn("BPF PASS", text)


class TestWpaBuild(unittest.TestCase):
    """T2 must use strict parsers and record the NLA_S8 alias."""

    def test_strict_parser_tools(self) -> None:
        text = read("build-wpa-strict.sh")
        self.assertIn("/glibc-lab/tools3/usr/bin", text)
        self.assertIn("--library-path", text)
        self.assertIn("ac_cv_func_malloc_0_nonnull=yes", text)

    def test_wpa_options(self) -> None:
        text = read("build-wpa-strict.sh")
        for option in ("CONFIG_TLS=internal", "CONFIG_INTERNAL_LIBTOMMATH=y",
                       "CONFIG_WPA_CLI_EDIT=y", "CONFIG_DRIVER_NL80211=y",
                       "CONFIG_LIBNL32=y"):
            with self.subTest(option=option):
                self.assertIn(option, text)

    def test_nla_s8_alias_is_provenance_not_source_patch(self) -> None:
        text = read("build-wpa-strict.sh")
        self.assertIn("-DNLA_S8=NLA_U8", text)
        self.assertIn('"source_modified": False', text)
        self.assertIn("source unchanged", text)


class TestRootfsAndUnits(unittest.TestCase):
    """T3 units must be binary entry points with no agent logic."""

    def test_networkd_config(self) -> None:
        text = read("units/10-eth-dhcp.network")
        self.assertIn("[Match]", text)
        self.assertIn("Type=ether", text)
        self.assertIn("[Network]", text)
        self.assertIn("DHCP=ipv4", text)
        self.assertNotIn("ExecStart", text)

    def test_wpa_unit_has_absolute_binary_entry(self) -> None:
        text = read("units/wpa_supplicant@.service")
        self.assertIn("ExecStart=/usr/sbin/wpa_supplicant", text)
        self.assertNotIn("/bin/sh -c", text)
        self.assertNotIn("/bin/bash", text)

    def test_resolvconf_provider_is_busybox(self) -> None:
        text = read("build-network-image.py")
        self.assertIn("/usr/bin/aos-resolvconf", text)
        self.assertIn("BusyBox 1.36.1", text)
        self.assertIn("/run/systemd/netif/leases", text)
        self.assertNotIn("nss-resolve", text.replace("no nss-resolve", ""))

    def test_ip_and_ping_are_busybox_applets(self) -> None:
        text = read("build-network-image.py")
        self.assertIn('"ip", "ping", "ping6"', text)
        self.assertIn('link.symlink_to("busybox")', text)


class TestSmokeHarness(unittest.TestCase):
    """The harness must really drive QMP and refuse to fake unrun gates."""

    def test_qmp_link_cycle(self) -> None:
        text = read("network-smoke.py")
        self.assertIn('qmp.set_link("off")', text)
        self.assertIn('qmp.set_link("on")', text)
        self.assertIn("[0, 1, 0]", text)

    def test_default_three_cold_boots_and_nonzero_failure(self) -> None:
        text = read("network-smoke.py")
        self.assertIn('parser.add_argument("--runs", type=int, default=3)', text)
        self.assertIn("return 0 if verdict == \"PASS\" else 1", text)
        self.assertIn("snapshot=on", text)

    def test_p5_regression_present(self) -> None:
        text = read("network-smoke.py")
        for gate in ("G0", "G1", "G2", "G3", "G4", "G5", "G7"):
            with self.subTest(gate=gate):
                self.assertIn(f'"{gate}"', text)
        self.assertIn("systemctl show -P Tainted", text)
        self.assertIn("degraded is NOT a pass", text)

    def test_dns_and_wpa_assertions(self) -> None:
        text = read("network-smoke.py")
        self.assertIn("10.0.2.3", text)
        self.assertIn("wpa_cli -v", text)
        self.assertIn('"readelf", "-p", ".comment"', text)

    def test_password_login_is_unverified(self) -> None:
        text = read("network-smoke.py")
        self.assertIn("AOS_P6_PASSWORD_LOGIN=UNVERIFIED / P7", text)
        self.assertIn("AOS_P6_G_BPF=DEFERRED / UNVERIFIED", text)


if __name__ == "__main__":
    unittest.main()
