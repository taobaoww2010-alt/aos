#!/usr/bin/env python3
"""极简 VNC(RFB) 客户端：截图 + 发送按键

用法：
  python3 aos-vnc.py shot <host:port> <out.png>
  python3 aos-vnc.py type <host:port> <text>   # \\n 表示回车
"""
import os
import socket
import struct
import subprocess
import sys
import time

from PIL import Image

ENTER = 0xFF0D
AUTH_NONE = 1
AUTH_VNC = 2


def _des_response(password, challenge):
    """VNC 认证：密码补零到 8 字节、逐字节比特反转后当 DES 密钥加密挑战值。"""
    key = password.encode("latin-1")[:8].ljust(8, b"\x00")
    reversed_key = bytes(int(f"{b:08b}"[::-1], 2) for b in key)
    out = subprocess.run(
        [
            "openssl", "enc", "-des-ecb", "-nopad",
            "-K", reversed_key.hex(),
            "-provider", "legacy", "-provider", "default",
        ],
        input=challenge,
        capture_output=True,
        check=True,
    )
    return out.stdout


class Rfb:
    def __init__(self, host, port, password=None):
        self.password = password
        self.timeout = float(os.environ.get("AOS_VNC_TIMEOUT", "15"))
        self.sock = socket.create_connection((host, port), timeout=self.timeout)
        self._handshake()

    def _recv(self, n):
        buf = b""
        while len(buf) < n:
            chunk = self.sock.recv(n - len(buf))
            if not chunk:
                raise RuntimeError("连接被关闭")
            buf += chunk
        return buf

    def _handshake(self):
        version = self._recv(12)
        if not version.startswith(b"RFB "):
            raise RuntimeError(f"非法服务端版本: {version!r}")
        self.sock.sendall(b"RFB 003.008\n")
        n = self._recv(1)[0]
        if n == 0:
            reason_len = struct.unpack(">I", self._recv(4))[0]
            raise RuntimeError(self._recv(reason_len).decode(errors="replace"))
        types = self._recv(n)
        if AUTH_NONE in types and not self.password:
            # QEMU 的 -vnc 默认不设口令；RFB 3.8 仍会回一个 SecurityResult
            self.sock.sendall(bytes([AUTH_NONE]))
            result = struct.unpack(">I", self._recv(4))[0]
            if result != 0:
                raise RuntimeError(f"认证失败: {result}")
        elif AUTH_VNC in types and self.password:
            self.sock.sendall(bytes([AUTH_VNC]))
            challenge = self._recv(16)
            self.sock.sendall(_des_response(self.password, challenge))
            result = struct.unpack(">I", self._recv(4))[0]
            if result != 0:
                raise RuntimeError(f"认证失败: {result}")
        else:
            raise RuntimeError(f"服务端要求认证，支持类型 {list(types)}")
        self.sock.sendall(bytes([1]))  # shared
        self.w, self.h = struct.unpack(">HH", self._recv(4))
        self._recv(16)  # pixel format
        name_len = struct.unpack(">I", self._recv(4))[0]
        self.name = self._recv(name_len).decode(errors="replace")
        # 统一按 32bpp BGRX 取图，避免解析服务端像素格式
        pf = struct.pack(
            ">BBBBHHHBBBBBB",
            32, 24, 0, 1, 255, 255, 255, 16, 8, 0, 0, 0, 0,
        )
        self.sock.sendall(b"\x00\x00\x00\x00" + pf)
        # 只启用 Raw 编码
        self.sock.sendall(struct.pack(">BBH", 2, 0, 1) + struct.pack(">i", 0))

    def shot(self, path):
        self.sock.sendall(struct.pack(">BBHHHH", 3, 0, 0, 0, self.w, self.h))
        while True:
            msg = self._recv(1)[0]
            if msg != 0:
                continue
            self._recv(1)  # padding
            nrects = struct.unpack(">H", self._recv(2))[0]
            for _ in range(nrects):
                x, y, w, h = struct.unpack(">HHHH", self._recv(8))
                enc = struct.unpack(">i", self._recv(4))[0]
                if enc != 0:
                    raise RuntimeError(f"不支持的编码 {enc}")
                data = self._recv(w * h * 4)
                w = min(w, self.w - x)
                h = min(h, self.h - y)
                if w <= 0 or h <= 0:
                    continue
                img = Image.frombytes("RGB", (w, h), data, "raw", "BGRX")
                full = getattr(self, "_base", None)
                if full is None:
                    full = Image.new("RGB", (self.w, self.h))
                full.paste(img, (x, y))
                self._base = full
            break
        self._base.save(path)

    def key(self, keysym):
        self.sock.sendall(struct.pack(">BBHI", 4, 1, 0, keysym))
        time.sleep(0.03)
        self.sock.sendall(struct.pack(">BBHI", 4, 0, 0, keysym))
        time.sleep(0.12)

    def type_text(self, text):
        for ch in text:
            if ch == "\n":
                self.key(ENTER)
            elif ch == "\b":
                self.key(0xFF08)
            else:
                self.key(ord(ch))
        time.sleep(0.5)


def main():
    mode, addr = sys.argv[1], sys.argv[2]
    host, port = addr.split(":")
    rfb = Rfb(host, int(port), password=os.environ.get("AOS_VNC_PASS"))
    if mode == "shot":
        rfb.shot(sys.argv[3])
        print(f"saved {sys.argv[3]} ({rfb.w}x{rfb.h})")
    elif mode == "login":
        user, pwd = sys.argv[3], sys.argv[4]
        rfb.type_text("\b" * 20 + user + "\n")
        time.sleep(2)
        rfb.type_text(pwd + "\n")
        time.sleep(15)
        rfb.shot(sys.argv[5])
        print(f"logged in, saved {sys.argv[5]}")
    elif mode == "type":
        rfb.type_text(sys.argv[3])
        print("typed")


if __name__ == "__main__":
    main()
