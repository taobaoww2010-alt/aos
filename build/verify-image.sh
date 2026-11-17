#!/bin/bash
# 校验 AOS 系统镜像内部结构
#
# 用法：./build/verify-image.sh [镜像:标签]
# 说明：Ubuntu 22.04 的 podman 3.4 rootless 跑不起普通容器（resolv.conf 挂载 bug），
#       这里用 buildah + chroot 隔离进入镜像检查。

set -euo pipefail

IMAGE=${1:-aos-os:latest}

ctr=$(buildah from "$IMAGE")
trap 'buildah rm "$ctr" >/dev/null 2>&1 || true' EXIT

buildah run --isolation chroot "$ctr" -- /bin/bash -s <<'EOF'
fail=0
echo "== 版本 =="; cat /usr/lib/aos-release
echo "== 二进制 =="; ls -l /usr/libexec/aos/
echo "== /usr/bin 软链 =="; ls -l /usr/bin/aos-* 2>/dev/null | head -10
echo "== 依赖检查 =="
for b in aos-comp aos-shell-bar aos-hud aos-launcher aos-notifyd aos-lock aos-agent-panel \
         aos-idle aos-capture aos-clipboard aos-control aos-menu aos-welcome aos-agentd aos-update aos-security; do
  miss=$(ldd "/usr/libexec/aos/$b" 2>&1 | grep -c "not found" || true)
  echo "  $b missing=$miss"
  [[ $miss -eq 0 ]] || fail=1
done
echo "== 安全默认值 =="
for f in /etc/ssh/sshd_config.d/90-aos.conf /etc/firewalld/zones/public.xml /etc/aos/update-channel \
         /etc/aos/menu.toml /etc/xdg/mimeapps.list /usr/lib/systemd/user/aos-welcome.service; do
  if [[ -f $f ]]; then echo "  ok $f"; else echo "  MISSING $f"; fail=1; fi
done
if [[ -e /etc/systemd/system/multi-user.target.wants/sshd.service ]]; then
  echo "  sshd 默认启用（应为关闭）"; fail=1
else
  echo "  ok sshd 默认关闭"
fi
for unit in firewalld.service aos-update-check.timer; do
  if compgen -G "/etc/systemd/system/*.wants/$unit" >/dev/null; then
    echo "  ok $unit 已启用"
  else
    echo "  MISSING $unit 未启用"; fail=1
  fi
done
echo "== 关键命令 =="
for c in dbus-run-session greetd seatd foot; do
  if command -v "$c" >/dev/null; then echo "  ok $c"; else echo "  MISSING $c"; fail=1; fi
done
echo "== 默认应用 =="
for d in chromium-browser.desktop org.gnome.Nautilus.desktop imv.desktop mpv.desktop \
         libreoffice-writer.desktop libreoffice-calc.desktop libreoffice-impress.desktop \
         org.gnome.DiskUtility.desktop; do
  if [[ -f /usr/share/applications/$d ]]; then echo "  ok $d"; else echo "  MISSING $d"; fail=1; fi
done
if command -v xdg-mime >/dev/null; then
  echo "  xdg-mime inode/directory -> $(xdg-mime query default inode/directory)"
  echo "  xdg-mime text/html       -> $(xdg-mime query default text/html)"
fi
echo "== systemd user 单元 =="; ls /usr/lib/systemd/user/
echo "== greetd =="; cat /etc/greetd/config.toml
echo "== 默认目标 =="; readlink -f /etc/systemd/system/default.target
echo "== greeter 用户 =="; getent passwd greeter || { echo "  MISSING greeter"; fail=1; }
echo "== 已 enable 的服务 =="; ls /etc/systemd/system/multi-user.target.wants/
exit $fail
EOF

echo "镜像 $IMAGE 校验通过"
