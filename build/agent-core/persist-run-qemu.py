#!/usr/bin/env python3
"""账本跨 QEMU 真冷启持久门驱动。

两轮真冷启动同一 raw 镜像（非 snapshot），每轮：
  - pexpect 等 login: → root 登录（root 空密码）
  - 执行账本命令（轮1 willpatch 写；轮2 willget 读回 + ledger-verify）
  - root 执行 systemctl poweroff --no-block，等 QEMU 正常退出（rc=0）
断言：轮2 读到轮1 写入的 generation/主题，证明账本跨冷启持久。

严格纪律：不用 QMP system_powerdown/quit 绕开关机事务；用完整 systemd 关机。
"""
import os
import sys
import time
import pexpect

IMG = "/tmp/aos-ledger-persist/ledger-persist.img"
BUNDLE = "/home/ubuntu/aos-minimal-bundle-v4"
QEMU = "qemu-system-x86_64"
RUN = "/tmp/aos-ledger-persist"
PROMPT_TIMEOUT = 120
CMD_TIMEOUT = 30

ROOT_PASSWORD = ""  # P5 开发镜像 root 空密码


def run_round(round_no: int, commands: list[str], log_path: str) -> dict:
    """启动一轮 QEMU，root 登录，执行 commands，正常 poweroff，返回采集结果。"""
    serial = []
    child = pexpect.spawn(
        QEMU,
        [
            "-machine", "q35", "-accel", "tcg", "-m", "768", "-smp", "2",
            "-nographic", "-monitor", "none", "-no-reboot",
            "-nic", "user,id=aosnet,model=virtio-net-pci",
            "-drive", f"file={IMG},format=raw,if=virtio",
            "-kernel", f"{BUNDLE}/bzImage",
            "-initrd", f"{BUNDLE}/initramfs.cpio",
            "-append", "console=ttyS0 rw root=/dev/vda panic=-1",
        ],
        encoding="utf-8", timeout=PROMPT_TIMEOUT, codec_errors="replace",
    )
    child.logfile_read = _Tee(sys.stdout)
    outputs = {}

    # P7 镜像 root 无密码，登录后 prompt 为 `AOS_BASE>`（也可能是 `#`）。
    PROMPTS = [r"AOS_BASE>\s*", r"#\s*", r"Password:\s*", r"login:\s*"]

    try:
        # 等登录提示（P7 镜像 agetty）
        child.expect([r"login:\s*", r"AOS_STRICT_BASE login:\s*"], timeout=PROMPT_TIMEOUT)
        child.sendline("root")
        idx = child.expect(PROMPTS, timeout=CMD_TIMEOUT)
        if idx == 2:  # Password:
            child.sendline(ROOT_PASSWORD)
            idx = child.expect(PROMPTS, timeout=CMD_TIMEOUT)
        if idx == 3:  # 回到 login: = 登录失败
            raise RuntimeError("root 登录失败，回到 login:")

        for i, cmd in enumerate(commands):
            child.sendline(cmd)
            idx = child.expect(PROMPTS, timeout=CMD_TIMEOUT)
            if idx == 3:
                raise RuntimeError(f"round{round_no} cmd{i} 后 shell 退出")
            before = child.before or ""
            outputs[f"cmd{i}"] = before
            serial.append(f"[round{round_no} cmd{i}] {cmd}\n{before}")

        # 正常关机（完整 systemd 事务）
        child.sendline("systemctl poweroff --no-block")
        child.expect(pexpect.EOF, timeout=PROMPT_TIMEOUT)
        child.close(force=False)
        rc = child.exitstatus
    except Exception as e:
        try:
            child.close(force=True)
        except Exception:
            pass
        raise RuntimeError(f"round{round_no} 驱动失败: {e}") from e

    outputs["exitstatus"] = rc
    with open(log_path, "w", encoding="utf-8") as f:
        f.write("\n".join(serial))
        f.write(f"\nQEMU_EXITSTATUS={rc}\n")
    if rc != 0:
        raise RuntimeError(f"round{round_no} QEMU 非正常退出 rc={rc}")
    return outputs


class _Tee:
    def __init__(self, stream):
        self.stream = stream
    def write(self, s):
        try:
            self.stream.write(s)
            self.stream.flush()
        except Exception:
            pass
    def flush(self):
        pass


def main() -> int:
    os.makedirs(RUN, exist_ok=True)
    must = [IMG, f"{BUNDLE}/bzImage", f"{BUNDLE}/initramfs.cpio"]
    for f in must:
        if not os.path.isfile(f):
            print(f"PERSIST_QEMU_FAIL: 缺前置 {f}")
            return 1

    print("=== 轮1：冷启 → willpatch 写账本 → 正常关机 ===")
    r1 = run_round(1, [
        "echo ROUND1_BEGIN",
        "/usr/bin/aos-tools willget /run/aos/aos-core.sock",
        "/usr/bin/aos-tools willpatch /run/aos/aos-core.sock 7 agent theme.package 'Tokyo Night' persist-coldboot-test",
        "/usr/bin/aos-tools willget /run/aos/aos-core.sock",
        "/usr/bin/aos-tools ledger-verify /var/lib/aos",
        "echo ROUND1_END",
    ], f"{RUN}/round1.serial.log")

    print("=== 轮2：同一镜像冷启 → willget 读回 → 验证持久 ===")
    r2 = run_round(2, [
        "echo ROUND2_BEGIN",
        "/usr/bin/aos-tools willget /run/aos/aos-core.sock",
        "/usr/bin/aos-tools ledger-verify /var/lib/aos",
        "echo ROUND2_END",
    ], f"{RUN}/round2.serial.log")

    # 断言（命令索引：轮1 = [echo, willget, willpatch, willget, ledger, echo]，
    #        轮2 = [echo, willget, ledger, echo]）
    r1w = r1.get("cmd2", "")       # willpatch 回执
    r1read = r1.get("cmd3", "")    # willpatch 后 willget
    r1ledger = r1.get("cmd4", "")
    r2read = r2.get("cmd1", "")
    r2ledger = r2.get("cmd2", "")
    checks = {
        "轮1 willpatch 成功": "Event|WillApplied|7|1|1|" in r1w,
        "轮1 willget 读到写入值": "Event|WillSnapshot|1|theme.package|Tokyo Night" in r1read,
        "轮1 ledger-verify PASS": "LEDGER_VERIFY_PASS" in r1ledger,
        "轮2 willget 读到持久值(gen1/Tokyo Night)": "Event|WillSnapshot|1|theme.package|Tokyo Night" in r2read,
        "轮2 非 gen0 初始值": "WillSnapshot|0|theme.package|default" not in r2read,
        "轮2 ledger-verify PASS": "LEDGER_VERIFY_PASS" in r2ledger,
    }
    print("=== 断言 ===")
    for name, ok in checks.items():
        print(f"  [{'PASS' if ok else 'FAIL'}] {name}")

    with open(f"{RUN}/RESULT.txt", "w", encoding="utf-8") as f:
        f.write("AOS_LEDGER_PERSIST_COLDBOOT\n")
        f.write(f"IMAGE={IMG}\n")
        f.write(f"IMAGE_SHA256={open(f'{RUN}/ledger-persist.img.sha256').read().split()[0]}\n")
        for name, ok in checks.items():
            f.write(f"[{'PASS' if ok else 'FAIL'}] {name}\n")
        f.write(f"VERDICT={'PASS' if all(checks.values()) else 'FAIL'}\n")

    if all(checks.values()):
        print("PERSIST_QEMU_OK: 账本跨 QEMU 真冷启持久（gen1/Tokyo Night 两轮一致）")
        return 0
    print("PERSIST_QEMU_FAIL: 见 RESULT.txt")
    return 1


if __name__ == "__main__":
    sys.exit(main())
