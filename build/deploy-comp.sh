#!/bin/bash
# 把新编译的 aos-comp 部署到真机并重启会话验证
# 用法：./deploy-comp.sh <本地二进制路径>
set -euo pipefail

BIN=${1:?需要传入新 aos-comp 路径}
HOST=${HOST:?请用 HOST=<目标机IP> 指定目标机}
SSHOPTS="-o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o PreferredAuthentications=password -o PubkeyAuthentication=no -o NumberOfPasswordPrompts=1 -o IdentitiesOnly=yes -o ConnectTimeout=10"
rsh() { env -u SSH_AUTH_SOCK sshpass -p REDACTED ssh $SSHOPTS aos@$HOST "$@"; }
rcp() { env -u SSH_AUTH_SOCK sshpass -p REDACTED scp $SSHOPTS "$@"; }

echo "[1/5] 上传新二进制"
rcp "$BIN" aos@$HOST:/var/tmp/aos-comp-new

echo "[2/5] 解锁 ostree（hotfix overlay）"
rsh "echo 'aos' | sudo -S -p '' ostree admin unlock --hotfix 2>&1 | tail -3" || true

echo "[3/5] 备份并替换"
rsh "echo 'aos' | sudo -S -p '' bash -c '
  cp -a /usr/libexec/aos/aos-comp /var/tmp/aos-comp.bak 2>/dev/null || true
  cp -f /var/tmp/aos-comp-new /usr/libexec/aos/aos-comp
  chmod 755 /usr/libexec/aos/aos-comp
  restorecon -v /usr/libexec/aos/aos-comp 2>&1 | tail -2
  ls -l /usr/libexec/aos/aos-comp
'"

echo "[4/5] 重启会话（停 target 再起）"
rsh "systemctl --user stop aos-shell.target 2>/dev/null; sleep 2; echo stopped"

echo "[5/5] 完成。请手动登录或在 tty1 重新登录，然后检查："
echo "  dmesg | grep -c 'mismatch in'"
echo "  dmesg | grep 'Huawei DRR-WXX'"
