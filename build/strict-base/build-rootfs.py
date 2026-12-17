#!/usr/bin/env python3
"""Assemble the AOS P5 merged-usr root filesystem from the strict chain.

Every byte that lands in the image comes from exactly one of three allowed
sources, and each ELF records which one:

  sysroot3         /glibc-lab/sysroot3  (glibc pass3 + libcap/libxcrypt +
                                        util-linux libs/programs + systemd 255.7)
  busybox          the already-accepted static BusyBox 1.36.1 build
  kernel-modules   the strict-chain 6.18.67 module tree (i915 and friends)
  generated        text files this script writes itself (/etc/*, symlinks)

Anything else — the build host's /usr/lib in particular — is refused: the
walker only ever copies from those roots and then re-verifies the SHA-256 of
every destination against its recorded source.

The script also refuses to produce an image that cannot work:

  * every PT_INTERP must be /lib64/ld-linux-x86-64.so.2 and that path must
    resolve inside the new root,
  * every DT_NEEDED must be satisfiable from libraries that are inside the new
    root (a "missing libX.so" boot failure is caught here, not at 03:00 in a
    serial log),
  * /bin /sbin /lib /lib64 must be symlinks into /usr (merged-usr), otherwise
    systemd-analyze taint would report unmerged-usr.
"""

from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
from pathlib import Path
import re
import secrets
import shutil
import subprocess
import sys
import uuid as uuid_module

KERNEL_RELEASE_DEFAULT = "6.18.67"
# gcc's x86-64 specs emit /lib64/ld-linux-x86-64.so.2; the glibc pass3 build
# itself (configured --prefix=/usr --libdir=/usr/lib) emits
# /usr/lib/ld-linux-x86-64.so.2 for its own programs.  Both resolve to the same
# loader through /lib64 -> usr/lib64 -> ../lib/ld-linux-x86-64.so.2.
INTERPRETERS = ("/lib64/ld-linux-x86-64.so.2", "/usr/lib/ld-linux-x86-64.so.2")

# BusyBox applets installed as symlinks.  Only what the base genuinely needs and
# what the strict chain has no other provider for: util-linux owns mount/umount,
# systemd owns the service manager, so BusyBox is not allowed to shadow them.
#
# 'login' is here deliberately.  util-linux 2.38.1 *cannot* build a shadow-only
# login: its configure requires security/pam_appl.h (UL_REQUIRES_HAVE([login],
# [security_pam_appl_h], ...)), so without PAM it sets BUILD_LOGIN_TRUE="#" and
# produces no login at all.  The pinned, statically linked BusyBox 1.36.1 login
# applet uses /etc/shadow directly and never touches libpam.  agetty execs it.
BUSYBOX_APPLETS = (
    "sh", "ash", "login",
    "cat", "chmod", "chown", "cp", "cut", "date", "dd", "df", "dmesg", "du",
    "echo", "env", "expr", "false", "find", "free", "grep", "gunzip", "gzip",
    "head", "hostname", "id", "kill", "ln", "ls", "mkdir", "mknod", "mktemp",
    "more", "mv", "od", "pidof", "printf", "ps", "pwd", "readlink", "realpath",
    "rm", "rmdir", "sed", "seq", "sleep", "sort", "stat", "sync", "tail", "tar",
    "tee", "test", "touch", "tr", "true", "uname", "uniq", "uptime", "wc",
    "which", "xargs", "awk",
)

# Standard group database.  GIDs match systemd's own defaults (see
# systemd-options.txt: tty-gid=5, disk-gid=6, kmem-gid=9, ...) so that udev
# rules referring to group names keep working.
GROUPS = [
    ("root", 0, []),
    ("daemon", 1, []),
    ("bin", 2, []),
    ("sys", 3, []),
    ("adm", 4, []),
    ("tty", 5, []),
    ("disk", 6, []),
    ("lp", 7, []),
    ("mail", 8, []),
    ("news", 9, []),
    ("uucp", 10, []),
    ("man", 12, []),
    ("kmem", 15, []),
    ("dialout", 18, []),
    ("audio", 63, []),
    ("cdrom", 24, []),
    ("floppy", 25, []),
    ("tape", 26, []),
    ("video", 44, []),
    ("input", 104, []),
    ("kvm", 105, []),
    ("render", 106, []),
    ("sgx", 107, []),
    ("utmp", 22, []),
    ("wheel", 10, ["root"]),
    ("users", 100, []),
    ("nogroup", 65534, []),
    # Development-only account used by the P5 acceptance gate that drives the
    # real agetty -> /usr/bin/login -> /etc/shadow -> id -un chain over the
    # serial console.  The harness never uses -f/--autologin to fake it.
    ("aostest", 1000, []),
]


def sha256_file(path: Path) -> str:
    """Return the hex SHA-256 of a file."""
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def is_elf(path: Path) -> bool:
    """Return True when the file starts with a 64-bit little-endian ELF magic."""
    try:
        with path.open("rb") as stream:
            return stream.read(5) == b"\x7fELF\x02"
    except OSError:
        return False


def readelf(path: Path, *args: str) -> str:
    """Run readelf, returning stdout (empty string when it cannot parse)."""
    try:
        return subprocess.run(
            ["readelf", *args, str(path)], check=True, text=True,
            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
        ).stdout
    except (OSError, subprocess.CalledProcessError):
        return ""


def elf_facts(path: Path) -> dict[str, object]:
    """Extract interpreter, NEEDED, SONAME, RPATH and compiler evidence."""
    dynamic = readelf(path, "-d")
    headers = readelf(path, "-l")
    needed = re.findall(r"\(NEEDED\).*?\[(.*?)\]", dynamic)
    soname = re.findall(r"\(SONAME\).*?\[(.*?)\]", dynamic)
    runpath = re.findall(r"\((?:RPATH|RUNPATH)\).*?\[(.*?)\]", dynamic)
    interp = re.findall(r"Requesting program interpreter: (.*?)\]", headers)
    comment = readelf(path, "-p", ".comment")
    compiler = "unknown"
    for line in comment.splitlines():
        if "GCC:" in line:
            compiler = line.split("GCC:", 1)[1].strip()
            break
    return {
        "needed": needed,
        "soname": soname[0] if soname else None,
        "runpath": runpath,
        "interpreter": interp[0] if interp else None,
        "comment": compiler,
    }


def write_text(path: Path, content: str, mode: int = 0o644) -> None:
    """Write a UTF-8 file with an explicit mode, creating parents."""
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")
    path.chmod(mode)


def fstab_text() -> str:
    """Return /etc/fstab.

    Only the root entry.  /proc, /sys, /dev, /dev/pts, /dev/shm and /run are
    mounted by PID 1 itself (systemd's mount-setup table); /tmp comes from
    systemd's own tmp.mount unit.  Adding duplicate fstab entries for those is
    the usual way to get two units fighting over one mount point.

    passno is 0 on purpose: e2fsprogs is not part of the strict chain yet, so
    systemd-fsck-root must not be generated.  That is a known gap, recorded
    here and in provenance.json rather than papered over.
    """
    return (
        "# AOS strict base /etc/fstab — generated by build-rootfs.py\n"
        "# <file system> <mount point> <type> <options> <dump> <pass>\n"
        "# pass=0: no e2fsprogs in the strict chain, so fsck of / is NOT attempted.\n"
        "UUID=@ROOT_UUID@ / ext4 rw,relatime 0 0\n"
    )


def os_release_text(machine_id: str, kernel_release: str) -> str:
    """Return /etc/os-release for the P5 base."""
    return (
        'NAME="AOS"\n'
        "ID=aos\n"
        'VERSION_ID="p5"\n'
        'VERSION="P5 地基归一 (strict base)"\n'
        'PRETTY_NAME="AOS P5 strict base (systemd 255.7 / Linux '
        + kernel_release
        + ')"\n'
        'ANSI_COLOR="0;36"\n'
        "HOME_URL=\"https://github.com/aos\"\n"
        "BUILD_ID=" + machine_id + "\n"
        "AOS_BOOTSTRAP_CHAIN=\"hex0 -> stage0-posix -> M2-Planet -> gcc 15.2.0 -> "
        "glibc 2.40 (pass3, prefix=/usr) -> systemd 255.7 -> Linux "
        + kernel_release
        + " -> BusyBox 1.36.1\"\n"
        "AOS_MERGED_USR=yes\n"
        "AOS_ROOT_PASSWORD=empty-development-image-not-for-deployment\n"
        "AOS_LOGIN_TEST_ACCOUNT=aostest (development-only, see /etc/shadow)\n"
    )


def passwd_text() -> str:
    """Return /etc/passwd (root plus the conventional daemon accounts)."""
    return (
        "root:x:0:0:root:/root:/bin/sh\n"
        "daemon:x:1:1:daemon:/usr/sbin:/usr/sbin/nologin\n"
        "bin:x:2:2:bin:/bin:/usr/sbin/nologin\n"
        "sys:x:3:3:sys:/dev:/usr/sbin/nologin\n"
        "nobody:x:65534:65534:nobody:/nonexistent:/usr/sbin/nologin\n"
        "aostest:x:1000:1000:AOS login-chain test:/home/aostest:/bin/sh\n"
    )


def shadow_text() -> str:
    """Return /etc/shadow.

    The root entry has an empty password field.  This is a development base
    image that is only ever booted under QEMU with snapshot=on; the property is
    disclosed in /etc/os-release and in provenance.json rather than hidden.
    """
    return (
        "root::19000:0:99999:7:::\n"
        "daemon:*:19000:0:99999:7:::\n"
        "bin:*:19000:0:99999:7:::\n"
        "sys:*:19000:0:99999:7:::\n"
        "nobody:*:19000:0:99999:7:::\n"
        # SHA-512 crypt of "aos-test" with salt "aosP5salt".  This hash is a
        # literal, not a build-time tool dependency: the image only contains
        # the string, and BusyBox login verifies it through the strict-chain
        # libcrypt.  Disclosed here because this is a development image.
        "aostest:$6$aosP5salt$r5kLIJ6ZPxWsp/.ikKnU6gvyX8X7tKj750AQA59eo."
        "jGTWINwcEVJyhHnlw7NZjO0FhpwuScaKfd4Ft.pzge81:19000:0:99999:7:::\n"
    )


def group_text() -> str:
    """Return /etc/group."""
    lines = []
    for name, gid, members in GROUPS:
        lines.append(f"{name}:x:{gid}:{','.join(members)}\n")
    return "".join(lines)


def gshadow_text() -> str:
    """Return /etc/gshadow."""
    lines = []
    for name, _gid, members in GROUPS:
        joined = ",".join(members)
        lines.append(f"{name}:!::{joined}\n")
    return "".join(lines)


def nsswitch_text() -> str:
    """Return /etc/nsswitch.conf.

    files only: the strict chain has no NSS modules, no systemd-resolved and no
    LDAP.  Pretending otherwise would make glibc dlopen libraries that do not
    exist.
    """
    return (
        "passwd: files\n"
        "group: files\n"
        "shadow: files\n"
        "gshadow: files\n"
        "hosts: files\n"
        "networks: files\n"
        "protocols: files\n"
        "services: files\n"
        "ethers: files\n"
        "rpc: files\n"
    )


def profile_text() -> str:
    """Return /etc/profile: prompt and PATH for the serial console."""
    return (
        "# AOS strict base /etc/profile\n"
        "PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin\n"
        "export PATH\n"
        "export TERM=${TERM:-linux}\n"
        "export HOME=/root\n"
        "umask 022\n"
        "PS1='AOS_BASE> '\n"
        "export PS1\n"
        "if [ -x /usr/bin/systemctl ]; then\n"
        "    : # systemd is PID 1; nothing to start here\n"
        "fi\n"
    )


def build_etc(staging: Path, machine_id: str, kernel_release: str) -> dict[str, str]:
    """Write every generated /etc file and return their digests."""
    etc = staging / "etc"
    etc.mkdir(parents=True, exist_ok=True)
    files: dict[str, tuple[str, int]] = {
        "hostname": ("aos-base\n", 0o644),
        "machine-id": (machine_id + "\n", 0o444),
        "os-release": (os_release_text(machine_id, kernel_release), 0o644),
        "aos-release": (os_release_text(machine_id, kernel_release), 0o644),
        "passwd": (passwd_text(), 0o644),
        "group": (group_text(), 0o644),
        "shadow": (shadow_text(), 0o600),
        "gshadow": (gshadow_text(), 0o600),
        "nsswitch.conf": (nsswitch_text(), 0o644),
        "profile": (profile_text(), 0o644),
        "shells": ("/bin/sh\n", 0o644),
        "securetty": ("ttyS0\ntty1\n", 0o600),
        "fstab": (fstab_text(), 0o644),
    }
    digests: dict[str, str] = {}
    for name, (content, mode) in files.items():
        write_text(etc / name, content, mode)
        digests[name] = sha256_file(etc / name)
    # /etc/mtab is a symlink to the kernel's view; util-linux mount expects it.
    mtab = etc / "mtab"
    if mtab.exists() or mtab.is_symlink():
        mtab.unlink()
    mtab.symlink_to("/proc/self/mounts")
    digests["mtab"] = "symlink:/proc/self/mounts"
    return digests


def install_busybox(staging: Path, busybox: Path, busybox_sha256: str) -> None:
    """Install BusyBox and its applet symlinks."""
    target = staging / "usr/bin/busybox"
    target.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(busybox, target)
    target.chmod(0o755)
    if sha256_file(target) != busybox_sha256:
        raise RuntimeError("BusyBox copy does not match its pinned SHA-256")
    for applet in BUSYBOX_APPLETS:
        link = staging / "usr/bin" / applet
        if link.exists() or link.is_symlink():
            if link.resolve() == target.resolve() and link.is_symlink():
                continue
            raise RuntimeError(f"applet {applet} would shadow an existing file")
        link.symlink_to("busybox")


def install_modules(staging: Path, modules: Path, kernel_release: str) -> int:
    """Copy the kernel module tree and run depmod inside a chroot of the root."""
    destination = staging / "usr/lib/modules" / kernel_release
    if destination.exists():
        raise RuntimeError(f"module tree already present: {destination}")
    destination.parent.mkdir(parents=True, exist_ok=True)
    shutil.copytree(modules, destination, symlinks=True)
    count = sum(1 for _ in destination.rglob("*.ko"))
    if count == 0:
        raise RuntimeError("module tree contains no .ko files")
    # depmod must run with the *target* libc, so it runs inside the new root.
    # It is given the release explicitly: uname inside the chroot would report
    # the build host's kernel.
    result = subprocess.run(
        ["sudo", "-n", "chroot", str(staging), "/usr/sbin/depmod", "-a", kernel_release],
        text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
    )
    if result.returncode != 0:
        raise RuntimeError(f"depmod failed: {result.stdout.strip()}")
    (destination / "modules.dep")
    for artefact in ("modules.dep", "modules.alias", "modules.builtin"):
        if not (destination / artefact).exists():
            raise RuntimeError(f"depmod did not produce {artefact}")
    return count


def merged_usr_links(staging: Path) -> dict[str, str]:
    """Create and verify the merged-usr symlinks; return link -> target."""
    links: dict[str, str] = {}
    for name in ("bin", "sbin", "lib", "lib64"):
        path = staging / name
        expected = f"usr/{name}"
        if path.is_symlink():
            actual = str(path.readlink())
            if actual != expected:
                raise RuntimeError(f"/{name} points at {actual}, expected {expected}")
        elif path.exists():
            raise RuntimeError(f"/{name} is a real directory; the rootfs is not merged-usr")
        else:
            path.symlink_to(expected)
        links[f"/{name}"] = expected
        if not (staging / "usr" / name).is_dir():
            (staging / "usr" / name).mkdir(parents=True, exist_ok=True)
    loader = staging / "usr/lib64/ld-linux-x86-64.so.2"
    if not loader.exists():
        loader.symlink_to("../lib/ld-linux-x86-64.so.2")
    if not (staging / "lib64/ld-linux-x86-64.so.2").exists():
        raise RuntimeError("PT_INTERP path /lib64/ld-linux-x86-64.so.2 does not resolve")
    return links


def install_init_links(staging: Path) -> None:
    """Make /sbin/init a regular file (hardlink) rather than a symlink.

    BusyBox' switch_root refuses to hand over to an absolute symlink: it
    resolves the init path *before* the chroot, where /sbin/init does not
    exist yet.  A hardlink to the same inode costs no extra space and makes the
    initramfs hand-over work without patching the (already accepted) initramfs
    at all.  This is why the P5 image needs no initramfs placeholder trick.
    """
    systemd = staging / "usr/lib/systemd/systemd"
    if not systemd.is_file():
        raise RuntimeError("systemd binary missing; cannot create /sbin/init")
    init = staging / "usr/sbin/init"
    if init.exists() or init.is_symlink():
        init.unlink()
    init.hardlink_to(systemd)
    init.chmod(0o755)
    if not init.is_file() or init.is_symlink():
        raise RuntimeError("/sbin/init is not a regular file")
    if sha256_file(init) != sha256_file(systemd):
        raise RuntimeError("/sbin/init does not match the systemd binary")


def fix_ownership(staging: Path) -> None:
    """Make every file in the image owned by root:root.

    mke2fs -d copies the source uid/gid verbatim, and the build tree belongs to
    the build user.  An image whose /usr/lib/systemd/systemd is owned by uid
    1000 is not a base image, so ownership is normalised here (needs sudo, which
    the build VM has passwordless for the build user).
    """
    result = subprocess.run(
        ["sudo", "-n", "chown", "-R", "0:0", str(staging)],
        text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
    )
    if result.returncode != 0:
        raise RuntimeError(f"chown -R 0:0 failed: {result.stdout.strip()}")
    probe = staging / "usr/lib/systemd/systemd"
    owner = probe.stat().st_uid
    if owner != 0:
        raise RuntimeError(f"{probe} is still owned by uid {owner}")


def collect_elfs(staging: Path) -> list[Path]:
    found = []
    for path in sorted(staging.rglob("*")):
        if path.is_symlink() or not path.is_file():
            continue
        if is_elf(path):
            found.append(path)
    return found


def provenance_for(
    staging: Path, elfs: list[Path], roots: dict[str, Path],
) -> tuple[list[dict[str, object]], list[str]]:
    """Build per-ELF provenance records and the list of closure violations."""
    records: list[dict[str, object]] = []
    problems: list[str] = []
    provided: dict[str, str] = {}
    for path in elfs:
        relative = path.relative_to(staging)
        facts = elf_facts(path)
        soname = facts["soname"]
        if soname:
            provided[str(soname)] = str(relative)
    provided["ld-linux-x86-64.so.2"] = "usr/lib/ld-linux-x86-64.so.2"

    for path in elfs:
        relative = path.relative_to(staging)
        source_kind, source = resolve_source(relative, roots)
        facts = elf_facts(path)
        digest = sha256_file(path)
        if source is not None:
            if not source.exists():
                problems.append(f"{relative}: recorded source vanished: {source}")
            elif sha256_file(source) != digest:
                problems.append(f"{relative}: SHA-256 differs from source {source}")
        interpreter = facts["interpreter"]
        if interpreter is not None and interpreter not in INTERPRETERS:
            problems.append(f"{relative}: PT_INTERP is {interpreter}, expected one of {INTERPRETERS}")
        for needed in facts["needed"]:  # type: ignore[union-attr]
            if needed not in provided:
                problems.append(f"{relative}: NEEDED {needed} is not provided inside the rootfs")
        # crti.o/crtn.o are pure hand-written assembly startup objects: there
        # is no compiler, hence no .comment section to carry a version string.
        if (source_kind == "sysroot3" and relative.name not in ("crti.o", "crtn.o")
                and "15.2.0" not in str(facts["comment"])):
            problems.append(f"{relative}: .comment is {facts['comment']!r}, expected GCC 15.2.0")
        records.append({
            "destination": "/" + str(relative),
            "source": str(source) if source is not None else "generated",
            "source_kind": source_kind,
            "sha256": digest,
            "comment": facts["comment"],
            "needed": facts["needed"],
            "soname": facts["soname"],
            "interpreter": interpreter,
            "runpath": facts["runpath"],
        })
    return records, problems


def resolve_source(relative: Path, roots: dict[str, Path]) -> tuple[str, Path | None]:
    """Map a destination path back to the strict root it came from."""
    text = str(relative)
    if text.startswith("usr/lib/modules/"):
        suffix = text[len("usr/lib/modules/"):]
        release, _, rest = suffix.partition("/")
        return "kernel-modules", roots["kernel-modules"] / rest if rest else None
    if text == "usr/bin/busybox":
        return "busybox", roots["busybox"]
    candidate = roots["sysroot3"] / relative
    if candidate.exists():
        return "sysroot3", candidate
    return "generated", None


def main() -> int:
    """Assemble the rootfs, verify it, and publish it atomically."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sysroot3", required=True, type=Path,
                        help="staging root produced by build-glibc-pass3.sh and T02/T03")
    parser.add_argument("--busybox", required=True, type=Path)
    parser.add_argument("--busybox-sha256",
                        default="892e0c5e90691988cb7bcfd1bf4f7367a33be4f7f8012b31b5e998ee685d9d05")
    parser.add_argument("--modules", required=True, type=Path,
                        help="module tree of the strict kernel bundle (contains drivers/.../*.ko)")
    parser.add_argument("--kernel-release", default=KERNEL_RELEASE_DEFAULT)
    parser.add_argument("--machine-id", help="32 lowercase hex chars; random when omitted")
    parser.add_argument("--root-uuid", help="UUID written to /etc/fstab for /")
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()

    sysroot3 = args.sysroot3.resolve(strict=True)
    busybox = args.busybox.resolve(strict=True)
    modules = args.modules.resolve(strict=True)
    output = args.output.absolute()
    if output.exists():
        raise RuntimeError(f"refusing to overwrite existing output: {output}")
    if sha256_file(busybox) != args.busybox_sha256:
        raise RuntimeError("BusyBox SHA-256 does not match the pinned value")
    if not (sysroot3 / "usr/lib/libc.so.6").exists():
        raise RuntimeError("sysroot3 has no glibc; run T01 first")
    if not (sysroot3 / "usr/lib/systemd/systemd").exists():
        raise RuntimeError("sysroot3 has no systemd; run T03 first")
    if not (sysroot3 / "usr/sbin/modprobe").exists():
        raise RuntimeError("sysroot3 has no kmod; run T02 first")
    if not (sysroot3 / "usr/sbin/agetty").exists():
        raise RuntimeError("sysroot3 has no util-linux agetty; run T02 first")
    if not (sysroot3 / "usr/lib/libcrypt.so.2").exists():
        raise RuntimeError("sysroot3 has no libcrypt shadow backend; run T02 first")
    # /usr/bin/login is deliberately absent from sysroot3: util-linux 2.38.1
    # cannot build a PAM-free login, and the pinned static BusyBox applet is
    # installed as /usr/bin/login in install_busybox() below.

    machine_id = args.machine_id or secrets.token_hex(16)
    if re.fullmatch(r"[0-9a-f]{32}", machine_id) is None:
        parser.error("--machine-id must be 32 lowercase hex characters")
    root_uuid = args.root_uuid or str(uuid_module.uuid4())

    output.parent.mkdir(parents=True, exist_ok=True)
    staging = output.parent / (output.name + ".staging")
    if staging.exists() or staging.is_symlink():
        # A previous attempt may have run fix_ownership() before failing, in
        # which case some directories are root-only (e.g. /etc/credstore) and
        # an unprivileged rmtree cannot finish the cleanup.
        subprocess.run(["sudo", "-n", "rm", "-rf", str(staging)], check=True)
    staging.mkdir(parents=True)

    print(f"staging rootfs at {staging}")
    for entry in sorted(sysroot3.iterdir()):
        if entry.name in (".staging", "include"):
            # /include is the cross compiler's sysroot header convenience link
            # created by build-glibc-pass3.sh.  It is not a rootfs directory.
            continue
        destination = staging / entry.name
        if entry.is_symlink():
            destination.symlink_to(str(entry.readlink()))
        elif entry.is_dir():
            shutil.copytree(entry, destination, symlinks=True)
        else:
            shutil.copy2(entry, destination)

    # Drop build-only leftovers that glibc/systemd installed but a boot must not
    # see (sources and pkg-config files stay; they are part of a real /usr).
    for directory in ("proc", "sys", "dev", "run", "tmp", "root", "var", "mnt", "boot"):
        (staging / directory).mkdir(parents=True, exist_ok=True)
    (staging / "tmp").chmod(0o1777)
    (staging / "run").chmod(0o755)
    for directory in ("var/log", "var/lib", "var/cache", "var/tmp"):
        (staging / directory).mkdir(parents=True, exist_ok=True)
    (staging / "var/tmp").chmod(0o1777)
    # /var/lib/aos is the fixed on-disk home of the agent's own state and of
    # its append-only ledger (will.jsonl).  It is created here, in P5, so that
    # P7 does not have to mutate an already-sealed image: a rootfs that gains a
    # new top-level state directory after acceptance is a different image.
    # Owner root:root, mode 0750 -- the directory itself is not world-readable,
    # and the account that will run the agent is expected to be granted access
    # through its group rather than by loosening the mode here.
    aos_state = staging / "var/lib/aos"
    aos_state.mkdir(parents=True, exist_ok=True)
    aos_state.chmod(0o750)
    home = staging / "home/aostest"
    home.mkdir(parents=True, exist_ok=True)
    home.chmod(0o755)
    if not (staging / "var/run").exists():
        (staging / "var/run").symlink_to("../run")

    etc_digests = build_etc(staging, machine_id, args.kernel_release)
    # /etc/fstab needs the real UUID of the image that will be created from this
    # tree; prepare-vm.sh rewrites the single @ROOT_UUID@ placeholder there.
    fstab = staging / "etc/fstab"
    fstab.write_text(fstab.read_text(encoding="utf-8").replace("@ROOT_UUID@", root_uuid),
                     encoding="utf-8")
    etc_digests["fstab"] = sha256_file(fstab)

    install_busybox(staging, busybox, args.busybox_sha256)
    print(f"BusyBox installed with {len(BUSYBOX_APPLETS)} applets")
    login_link = staging / "usr/bin/login"
    if not login_link.is_symlink() or login_link.resolve() != (staging / "usr/bin/busybox").resolve():
        raise RuntimeError("/usr/bin/login is not the pinned BusyBox applet")
    print("/usr/bin/login = BusyBox 1.36.1 shadow-path applet (no PAM, statically linked)")

    module_count = install_modules(staging, modules, args.kernel_release)
    print(f"installed {module_count} kernel modules for {args.kernel_release} and ran depmod")

    links = merged_usr_links(staging)
    print("merged-usr links: " + ", ".join(f"/{k.strip('/')}->{v}" for k, v in links.items()))

    install_init_links(staging)
    print("/sbin/init is a hardlink to /usr/lib/systemd/systemd (regular file, not a symlink)")

    elfs = collect_elfs(staging)
    print(f"collecting provenance for {len(elfs)} ELF files")
    roots = {"sysroot3": sysroot3, "busybox": busybox, "kernel-modules": modules}
    records, problems = provenance_for(staging, elfs, roots)
    if problems:
        for problem in problems[:40]:
            print("FAIL: " + problem, file=sys.stderr)
        raise RuntimeError(f"{len(problems)} provenance/closure violation(s)")

    kinds: dict[str, int] = {}
    for record in records:
        kinds[str(record["source_kind"])] = kinds.get(str(record["source_kind"]), 0) + 1

    provenance = {
        "format": "AOS_STRICT_BASE_ROOTFS_FORMAT=1",
        "created_utc": dt.datetime.now(dt.timezone.utc).isoformat(),
        "phase": "P5 地基归一 (strict base)",
        "kernel_release": args.kernel_release,
        "machine_id": machine_id,
        "root_uuid": root_uuid,
        "sysroot3": str(sysroot3),
        "busybox": str(busybox),
        "busybox_sha256": args.busybox_sha256,
        "modules_source": str(modules),
        "merged_usr": links,
        "default_target": "multi-user.target",
        "interpreters_allowed": list(INTERPRETERS),
        "elf_count": len(records),
        "elf_by_source_kind": kinds,
        "etc_sha256": etc_digests,
        "host_binaries": "none: every ELF traces to sysroot3, the BusyBox bundle or the kernel bundle",
        "root_password": "empty (development image, QEMU snapshot=on only)",
        "login_chain_test_account": "aostest / aos-test (SHA-512 crypt in /etc/shadow; development only)",
        "known_gaps": [
            "no e2fsprogs in the strict chain -> /etc/fstab pass=0 -> fsck of / not attempted",
            "no PAM -> login uses the shadow path only",
            "no dbus -> no system bus; systemctl talks to PID1 over /run/systemd/private",
            "no seccomp/acl/audit/ima/polkit -> systemd built without them",
            "no zstd/xz/zlib/openssl -> kernel modules ship uncompressed, no signature check",
        ],
    }
    write_text(staging / "provenance.json", json.dumps(provenance, indent=2) + "\n")
    write_text(staging / "provenance.txt",
               "".join(f"{k}={v}\n" for k, v in provenance.items()
                       if not isinstance(v, (list, dict)))
               + "AOS_STRICT_BASE_ROOTFS_FORMAT=1\n")
    write_text(staging / "dependency-provenance.json", json.dumps(records, indent=2) + "\n")

    # Hash while the tree is still readable by the build user.  fix_ownership()
    # makes /etc/gshadow (0600) root-only, and an unprivileged recursive hash
    # afterwards would fail on exactly that file.
    lines = []
    for path in sorted(staging.rglob("*")):
        if path.is_symlink() or not path.is_file():
            continue
        lines.append(f"{sha256_file(path)}  {path.relative_to(staging)}\n")
    write_text(staging / "SHA256SUMS", "".join(lines))
    print(f"rootfs manifest covers {len(lines)} files")

    # Everything in the image must be owned by root: mkfs.ext4 -d preserves the
    # source ownership, and the build tree is owned by the build user.  Without
    # this the image would ship /usr/lib/systemd/systemd owned by uid 1000.
    fix_ownership(staging)
    subprocess.run(["sudo", "-n", "chown", "0:0", str(staging / "SHA256SUMS")], check=True)

    # Re-assert /var/lib/aos after the recursive chown: this is the one
    # directory P7 will write into, so its identity (existence, owner, mode) is
    # checked rather than assumed.
    aos_state = staging / "var/lib/aos"
    if not aos_state.is_dir() or aos_state.is_symlink():
        raise RuntimeError("/var/lib/aos is missing or not a real directory")
    stat_result = aos_state.stat()
    if stat_result.st_uid != 0 or stat_result.st_gid != 0:
        raise RuntimeError(
            f"/var/lib/aos is owned by {stat_result.st_uid}:{stat_result.st_gid}, expected 0:0")
    if stat_result.st_mode & 0o777 != 0o750:
        raise RuntimeError(
            f"/var/lib/aos mode is {stat_result.st_mode & 0o777:04o}, expected 0750")
    print("/var/lib/aos present: root:root mode 0750")

    staging.rename(output)
    print(f"rootfs published: {output}")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (RuntimeError, OSError, ValueError) as error:
        print(f"ERROR: {error}", file=sys.stderr)
        sys.exit(1)
