#!/bin/bash
# 安全部署新 aos-comp：不动 ostree 部署结构
# 思路：二进制放 /var/lib/aos（可写、持久），用 systemd user drop-in 覆盖 ExecStart
# 优点：不触发 ostree 部署变更、不改 initramfs、可随时回滚（删 drop-in 即可）
set -uo pipefail

HOST=${HOST:?请用 HOST=<目标机IP> 指定目标机}
SSHOPTS=(-o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o PreferredAuthentications=password -o PubkeyAuthentication=no -o NumberOfPasswordPrompts=1 -o IdentitiesOnly=yes -o ConnectTimeout=10)
rsh() { env -u SSH_AUTH_SOCK sshpass -p REDACTED ssh "${SSHOPTS[@]}" aos@$HOST "$@"; }

echo "[0] 现状检查"
rsh 'uptime; cat /proc/cmdline | tr " " "\n" | grep -E "nomodeset|init=" || echo "cmdline_clean"'

echo "[1] 取原 unit 的 ExecStart 作为参照"
rsh 'systemctl --user cat aos-comp.service 2>/dev/null | grep -E "^ExecStart|^WorkingDirectory|^Environment" || echo "no_unit"'

echo "[2] 安装二进制到 /var/lib/aos"
rsh 'echo "aos" | sudo -S -p "" bash -c "
  install -d -m 755 -o root -g root /var/lib/aos
  install -m 755 /var/tmp/aos-comp-new /var/lib/aos/aos-comp
  restorecon -v /var/lib/aos/aos-comp 2>&1 | tail -1
  ls -lZ /var/lib/aos/aos-comp
"'

echo "[3] 写 systemd user drop-in"
rsh 'echo "aos" | sudo -S -p "" bash -c "
  mkdir -p /etc/systemd/user/aos-comp.service.d
  cat > /etc/systemd/user/aos-comp.service.d/10-var-binary.conf <<EOF
[Service]
ExecStart=
ExecStart=/var/lib/aos/aos-comp --backend drm
EOF
  cat /etc/systemd/user/aos-comp.service.d/10-var-binary.conf
"'

echo "[4] 重载并重启会话"
rsh 'systemctl --user daemon-reload; systemctl --user restart aos-comp 2>&1 | tail -3; sleep 2; pgrep -a aos-comp'

echo "[5] 验证"
rsh 'echo "aos" | sudo -S -p "" dmesg 2>/dev/null | grep -cE "mismatch in"; echo "---quirk---"; echo "aos" | sudo -S -p "" dmesg 2>/dev/null | grep "Huawei DRR-WXX" | tail -6'
