#!/usr/bin/env python3
"""把一次真实的 AOS 串口启动日志渲染成自包含的 HTML 回放页面。

用法: python3 make-replay.py <serial.log> <output.html>
不依赖第三方库，不联网。
"""
import hashlib
import html
import re
import sys
from datetime import datetime, timezone
from pathlib import Path

# 与本次镜像对应的已知事实（来自验收证据）
ROOTFS_SHA = "d7c5695cc8e1873893ba57cccf7e2d9672566ba41108b426de160fb676958db1"
BUSYBOX_SHA = "892e0c5e90691988cb7bcfd1bf4f7367a33be4f7f8012b31b5e998ee685d9d05"
BZIMAGE_SHA = "ac155380f7894b312c7085275bdcd4ee0b35f2c96252e47326eb0b80865d5ec7"

ANCHORS = [
    ("内核接管", r"Linux version 6\.18\.67"),
    ("systemd 成为 PID 1", r"systemd 255 running in system mode"),
    ("目标达成", r"Reached target AOS diagnostic minimal target"),
    ("交互 Shell", r"AOS_SYSTEMD_PROMPT>"),
    ("身份自证", r"AOS_SD_PID1="),
    ("优雅关机", r"Shutting down\."),
    ("断电完成", r"reboot: Power down"),
]


ANSI_RE = re.compile(r"\x1b\[[0-9;?]*[A-Za-z]|\x1b\][^\x07]*\x07")


def classify(line):
    if "reboot: Power down" in line:
        return "power"
    if line.startswith("AOS_SYSTEMD_PROMPT>"):
        return "prompt"
    if re.match(r"^AOS_[A-Z0-9_]+=", line):
        return "fact"
    if "systemd-shutdown[1]:" in line:
        return "shutdown"
    if "systemd[1]:" in line:
        return "systemd"
    if "[  OK  ]" in line or "Reached target" in line:
        return "ok"
    if line.startswith("Welcome to"):
        return "welcome"
    if re.match(r"^\[\s*\d+\.\d+\]", line):
        return "kernel"
    if line.startswith("AOS_"):
        return "meta"
    return "plain"


def build(serial_path, out_path):
    src = Path(serial_path)
    dst = Path(out_path)
    raw = src.read_bytes()
    log_sha = hashlib.sha256(raw).hexdigest()

    text = raw.decode("utf-8", "replace").replace("\r", "")
    text = ANSI_RE.sub("", text)
    lines = text.split("\n")
    while lines and lines[-1] == "":
        lines.pop()

    anchor_pos = {}
    for label, pat in ANCHORS:
        rx = re.compile(pat)
        for i, ln in enumerate(lines):
            if rx.search(ln):
                anchor_pos[label] = i
                break

    facts = {}
    for ln in lines:
        if ln.startswith("AOS_SD_PID1="):
            facts["pid1"] = ln.split("=", 1)[1].strip()
        elif ln.startswith("AOS_SD_UNAME="):
            facts["uname"] = ln.split("=", 1)[1].strip()
        elif ln.startswith("AOS_SD_CGROUP="):
            facts["cgroup"] = ln.split("=", 1)[1].strip()
        elif ln.startswith("AOS_SD_MACHINE_ID="):
            facts["machine_id"] = ln.split("=", 1)[1].strip()

    body = []
    for i, ln in enumerate(lines):
        body.append(
            '<div class="ln k-%s" data-i="%d"><span class="gut">%d</span>'
            '<span class="tx">%s</span></div>'
            % (classify(ln), i, i + 1, html.escape(ln) if ln else "&nbsp;")
        )

    jumps = []
    for label, _ in ANCHORS:
        if label in anchor_pos:
            jumps.append(
                '<button class="jump" data-line="%d">%s<span class="jl">行 %d</span></button>'
                % (anchor_pos[label], label, anchor_pos[label] + 1)
            )

    boot_time = datetime.fromtimestamp(src.stat().st_mtime, timezone.utc)

    page = TEMPLATE
    for key, val in {
        "BODY": "\n".join(body),
        "JUMPS": "\n".join(jumps),
        "TOTAL": str(len(lines)),
        "LOG_SHA": log_sha,
        "LOG_SHA_SHORT": log_sha[:16],
        "LOG_NAME": html.escape(src.name),
        "BOOT_TIME": boot_time.strftime("%Y-%m-%d %H:%M:%SZ"),
        "ROOTFS_SHA_SHORT": ROOTFS_SHA[:16],
        "BUSYBOX_SHA_SHORT": BUSYBOX_SHA[:16],
        "BZIMAGE_SHA_SHORT": BZIMAGE_SHA[:16],
        "MACHINE_ID": facts.get("machine_id", "(未捕获)"),
        "PID1": facts.get("pid1", "(未捕获)"),
        "UNAME": facts.get("uname", "(未捕获)"),
        "CGROUP": facts.get("cgroup", "(未捕获)"),
    }.items():
        page = page.replace("%%" + key + "%%", val)

    dst.write_text(page, encoding="utf-8")
    print("wrote %s (%d lines, log sha256=%s)" % (dst, len(lines), log_sha))
    return 0


TEMPLATE = r"""<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>AOS 真实启动回放 · systemd 255.7</title>
<style>
  :root {
    --bg: #0a0c10;
    --panel: #11151c;
    --panel-2: #151a23;
    --line: #232a36;
    --tx: #c8d3e0;
    --dim: #6b7789;
    --accent: #5eead4;
    --amber: #f5b544;
    --green: #4ade80;
    --violet: #c084fc;
  }
  * { box-sizing: border-box; }
  html, body { margin: 0; padding: 0; }
  body {
    background: radial-gradient(1200px 600px at 20% -10%, #12202a 0%, var(--bg) 55%) no-repeat, var(--bg);
    color: var(--tx);
    font-family: "SF Mono", "JetBrains Mono", Menlo, Consolas, monospace;
    font-size: 13px;
    line-height: 1.5;
    padding: 22px 26px 40px;
  }
  .head { display: flex; align-items: flex-end; justify-content: space-between; gap: 20px; flex-wrap: wrap; margin-bottom: 16px; }
  .brand { display: flex; align-items: center; gap: 12px; }
  .logo {
    width: 40px; height: 40px; border-radius: 10px;
    background: linear-gradient(140deg, #0f766e, #164e63);
    border: 1px solid #1f6f66;
    display: grid; place-items: center;
    font-size: 15px; font-weight: 700; color: #ccfbf1; letter-spacing: .5px;
  }
  h1 { font-size: 17px; margin: 0; font-weight: 600; letter-spacing: .2px; }
  .sub { color: var(--dim); font-size: 12px; margin-top: 3px; }
  .chips { display: flex; gap: 8px; flex-wrap: wrap; }
  .chip {
    border: 1px solid var(--line); background: var(--panel);
    border-radius: 999px; padding: 4px 11px; font-size: 11.5px; color: var(--dim);
  }
  .chip b { color: var(--tx); font-weight: 600; }
  .chip.live { border-color: #1f6f66; color: #7fe3d4; }

  .grid { display: grid; grid-template-columns: minmax(0,1fr) 310px; gap: 16px; align-items: start; }
  @media (max-width: 1080px) { .grid { grid-template-columns: 1fr; } }

  .term {
    background: #06080b; border: 1px solid var(--line); border-radius: 12px;
    overflow: hidden; box-shadow: 0 24px 60px -30px #000;
  }
  .bar {
    display: flex; align-items: center; gap: 10px;
    padding: 9px 12px; background: linear-gradient(180deg, #161c25, #11161d);
    border-bottom: 1px solid var(--line);
  }
  .dots { display: flex; gap: 6px; }
  .dots i { width: 10px; height: 10px; border-radius: 50%; display: block; }
  .dots i:nth-child(1) { background: #ff5f57; }
  .dots i:nth-child(2) { background: #febc2e; }
  .dots i:nth-child(3) { background: #28c840; }
  .bar .title { color: var(--dim); font-size: 11.5px; margin-left: 4px; }
  .bar .spacer { flex: 1; }
  .ctrl { display: flex; gap: 6px; flex-wrap: wrap; }
  .ctrl button {
    font-family: inherit; font-size: 11.5px; color: var(--tx);
    background: #1b222d; border: 1px solid #2a3342; border-radius: 7px;
    padding: 4px 10px; cursor: pointer;
  }
  .ctrl button:hover { background: #232c39; border-color: #3a4658; }
  .ctrl button.on { border-color: #1f6f66; color: #7fe3d4; background: #10231f; }

  .screen { height: 560px; overflow-y: auto; padding: 12px 14px 18px; }
  .screen::-webkit-scrollbar { width: 9px; }
  .screen::-webkit-scrollbar-thumb { background: #222b38; border-radius: 9px; }
  .ln { display: flex; gap: 12px; white-space: pre-wrap; word-break: break-word; }
  .screen.replay .ln { display: none; }
  .screen.replay .ln.show { display: flex; }
  .gut { color: #2f3947; text-align: right; min-width: 34px; user-select: none; flex: none; }
  .tx { flex: 1; min-width: 0; }
  .k-kernel .tx { color: #7f8b9c; }
  .k-systemd .tx { color: #8fd3e8; }
  .k-ok .tx { color: var(--green); }
  .k-welcome .tx { color: #e2e8f0; font-weight: 600; }
  .k-shutdown .tx { color: var(--amber); }
  .k-fact .tx { color: #fde68a; font-weight: 600; }
  .k-meta .tx { color: var(--accent); }
  .k-power .tx { color: #fff; background: #7f1d1d; font-weight: 700; }
  .k-prompt .tx { color: var(--violet); }
  .k-prompt { background: #14101c; }

  .prog { height: 3px; background: #0d1219; }
  .prog > i { display: block; height: 100%; width: 0; background: linear-gradient(90deg, #0f766e, var(--accent)); transition: width .08s linear; }

  .side { display: flex; flex-direction: column; gap: 12px; }
  .card { background: var(--panel); border: 1px solid var(--line); border-radius: 12px; padding: 13px 14px; }
  .card h2 { font-size: 11px; text-transform: uppercase; letter-spacing: .12em; color: var(--dim); margin: 0 0 10px; font-weight: 600; }
  .kv { display: grid; grid-template-columns: 82px 1fr; gap: 6px 10px; font-size: 12px; margin: 0; }
  .kv dt { color: var(--dim); }
  .kv dd { margin: 0; color: var(--tx); word-break: break-all; }
  .kv dd.mono { font-size: 11.5px; color: #9fb0c4; }
  .jump {
    display: flex; justify-content: space-between; align-items: baseline; gap: 8px;
    width: 100%; text-align: left; font-family: inherit; font-size: 12px;
    color: #b6c4d6; background: var(--panel-2); border: 1px solid var(--line);
    border-radius: 8px; padding: 6px 10px; margin-bottom: 6px; cursor: pointer;
  }
  .jump:hover { border-color: #1f6f66; color: #7fe3d4; }
  .jump .jl { color: #3f4a5a; font-size: 10.5px; }
  .cmd { position: relative; }
  .cmd pre {
    margin: 0; background: #06080b; border: 1px solid var(--line); border-radius: 8px;
    padding: 10px 11px; font-size: 11.5px; line-height: 1.55; color: #a5e8dd;
    white-space: pre-wrap; word-break: break-all;
  }
  .cmd button {
    position: absolute; top: 8px; right: 8px; font-family: inherit; font-size: 10.5px;
    color: var(--dim); background: #141a22; border: 1px solid var(--line);
    border-radius: 6px; padding: 2px 7px; cursor: pointer;
  }
  .cmd button:hover { color: var(--accent); }
  .hint { color: var(--dim); font-size: 11.5px; margin-top: 8px; line-height: 1.65; }
  code { color: #cbd5e1; }

  .notes { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; margin-top: 16px; }
  @media (max-width: 780px) { .notes { grid-template-columns: 1fr; } }
  .notes ul { margin: 0; padding-left: 18px; }
  .notes li { margin-bottom: 5px; color: #b6c4d6; font-size: 12px; }
  .yes h2 { color: var(--green); }
  .no h2 { color: var(--amber); }
</style>
</head>
<body>
  <div class="head">
    <div class="brand">
      <div class="logo">AOS</div>
      <div>
        <h1>AOS 真实启动回放</h1>
        <div class="sub">严格链 systemd 255.7 · 自编内核 6.18.67 · QEMU 串口实录</div>
      </div>
    </div>
    <div class="chips">
      <span class="chip live">● 真实运行，非模拟</span>
      <span class="chip">日志 <b>%%BOOT_TIME%%</b></span>
      <span class="chip"><b>%%TOTAL%%</b> 行串口输出</span>
      <span class="chip">日志 SHA256 <b>%%LOG_SHA_SHORT%%…</b></span>
    </div>
  </div>

  <div class="grid">
    <div class="term">
      <div class="bar">
        <div class="dots"><i></i><i></i><i></i></div>
        <span class="title">aos · ttyS0 · %%LOG_NAME%%</span>
        <span class="spacer"></span>
        <div class="ctrl">
          <button id="play" class="on">重播启动过程</button>
          <button data-speed="40">1x</button>
          <button data-speed="14" class="on">2x</button>
          <button data-speed="4">5x</button>
          <button data-speed="0">即时</button>
          <button id="restart">回到顶部</button>
        </div>
      </div>
      <div class="screen" id="screen">
%%BODY%%
      </div>
      <div class="prog"><i id="prog"></i></div>
    </div>

    <div class="side">
      <div class="card">
        <h2>这次启动证明了什么</h2>
        <dl class="kv">
          <dt>PID 1</dt><dd class="mono">%%PID1%%</dd>
          <dt>内核</dt><dd class="mono">%%UNAME%%</dd>
          <dt>cgroup v2</dt><dd>%%CGROUP%%</dd>
          <dt>machine-id</dt><dd class="mono">%%MACHINE_ID%%</dd>
          <dt>根文件系统</dt><dd class="mono">ext4 · /dev/vda</dd>
          <dt>镜像 SHA</dt><dd class="mono">%%ROOTFS_SHA_SHORT%%…</dd>
        </dl>
      </div>

      <div class="card">
        <h2>跳到关键瞬间</h2>
%%JUMPS%%
      </div>

      <div class="card cmd">
        <h2>亲手进入这台 AOS</h2>
        <button id="copy">复制</button>
        <pre id="sshcmd">ssh -t -p 2222 -i ~/.ssh/id_ed25519 ubuntu@192.168.31.164 \
  /home/ubuntu/aos-minimal-vm/run-qemu.sh --mode disk \
  --bundle /home/ubuntu/aos-systemd-rootfs-release-v3/rootfs.raw.bundle \
  --disk /home/ubuntu/aos-systemd-rootfs-release-v3/rootfs.raw \
  --ack-systemd-unverified</pre>
        <div class="hint">进去后停在 <b style="color:#c084fc">AOS_SYSTEMD_PROMPT&gt;</b>。可以敲 <code>uname -a</code>、<code>cat /proc/1/comm</code>、<code>systemctl is-system-running</code>、<code>systemctl poweroff</code>。退出 QEMU 用 <code>Ctrl-A X</code>。</div>
      </div>
    </div>
  </div>

  <div class="notes">
    <div class="card yes">
      <h2>已经真实成立的</h2>
      <ul>
        <li>自编内核 6.18.67 冷启动，从 ext4 磁盘切换根</li>
        <li>自编 systemd 255.7 成为 PID 1，接管 cgroup v2</li>
        <li>串口交互 Shell 可执行命令，systemctl 返回 running</li>
        <li>关机走完整 systemd 事务，由 systemd-shutdown 卸载后断电</li>
        <li>所有 ELF 来自严格链，编译器 GCC 15.2.0，无宿主发行版库</li>
      </ul>
    </div>
    <div class="card no">
      <h2>还没有验证的</h2>
      <ul>
        <li>UEFI/OVMF 固件冷启动（当前是直接内核 + 磁盘）</li>
        <li>udev、journald、logind、networkd、getty、fstab</li>
        <li>完整的 basic.target / multi-user.target</li>
        <li>真机 AX211 Wi-Fi 与 OLED 点亮</li>
        <li>Agent 身份与跨重启记忆</li>
      </ul>
    </div>
  </div>

<script>
(function () {
  var screen = document.getElementById('screen');
  var lines = Array.prototype.slice.call(document.querySelectorAll('.ln'));
  var prog = document.getElementById('prog');
  var playBtn = document.getElementById('play');
  var speed = 14;
  var idx = 0, raf = null, lastTs = 0, playing = false;

  function updateProgress() {
    var max = screen.scrollHeight - screen.clientHeight;
    var p = max > 0 ? screen.scrollTop / max : 1;
    prog.style.width = (p * 100).toFixed(1) + '%';
  }

  function reveal(step) {
    var end = Math.min(idx + step, lines.length);
    for (var i = idx; i < end; i++) lines[i].classList.add('show');
    idx = end;
    if (idx > 0) {
      var el = lines[idx - 1];
      if (el.offsetTop - screen.scrollTop > screen.clientHeight - 70) {
        screen.scrollTop = el.offsetTop - screen.clientHeight + 70;
      }
    }
  }

  function tick(ts) {
    if (!lastTs) lastTs = ts;
    if (ts - lastTs >= 55) {
      lastTs = ts;
      reveal(speed);
    }
    if (idx < lines.length) raf = requestAnimationFrame(tick);
    else finish();
  }

  function finish() {
    playing = false;
    if (raf) cancelAnimationFrame(raf);
    raf = null;
    screen.classList.remove('replay');
    playBtn.textContent = '重播启动过程';
    playBtn.classList.remove('on');
    updateProgress();
  }

  function start() {
    if (raf) cancelAnimationFrame(raf);
    screen.classList.add('replay');
    for (var i = 0; i < lines.length; i++) lines[i].classList.remove('show');
    screen.scrollTop = 0;
    idx = 0; lastTs = 0; playing = true;
    playBtn.textContent = '跳过到结束';
    playBtn.classList.add('on');
    raf = requestAnimationFrame(tick);
  }

  playBtn.addEventListener('click', function () {
    if (playing) finish(); else start();
  });

  Array.prototype.forEach.call(document.querySelectorAll('[data-speed]'), function (b) {
    b.addEventListener('click', function () {
      Array.prototype.forEach.call(document.querySelectorAll('[data-speed]'), function (x) {
        x.classList.remove('on');
      });
      b.classList.add('on');
      speed = parseInt(b.getAttribute('data-speed'), 10);
      if (speed === 0) speed = lines.length;
    });
  });

  document.getElementById('restart').addEventListener('click', function () {
    if (raf) cancelAnimationFrame(raf);
    raf = null; playing = false;
    screen.classList.remove('replay');
    playBtn.textContent = '重播启动过程';
    playBtn.classList.remove('on');
    screen.scrollTop = 0;
    updateProgress();
  });

  Array.prototype.forEach.call(document.querySelectorAll('.jump'), function (b) {
    b.addEventListener('click', function () {
      if (raf) cancelAnimationFrame(raf);
      raf = null; playing = false;
      screen.classList.remove('replay');
      playBtn.textContent = '重播启动过程';
      playBtn.classList.remove('on');
      var target = parseInt(b.getAttribute('data-line'), 10);
      var el = lines[Math.min(target, lines.length - 1)];
      screen.scrollTop = el.offsetTop - 40;
      updateProgress();
    });
  });

  document.getElementById('copy').addEventListener('click', function () {
    var btn = this;
    var t = document.getElementById('sshcmd').textContent.replace(/\\\s*\n\s*/g, ' ');
    var ta = document.createElement('textarea');
    ta.value = t;
    document.body.appendChild(ta);
    ta.select();
    try { document.execCommand('copy'); btn.textContent = '已复制'; }
    catch (e) { btn.textContent = '请手动选择'; }
    document.body.removeChild(ta);
    setTimeout(function () { btn.textContent = '复制'; }, 1600);
  });

  screen.addEventListener('scroll', updateProgress);
  updateProgress();
})();
</script>
</body>
</html>
"""

if __name__ == "__main__":
    raise SystemExit(build(sys.argv[1], sys.argv[2]))
