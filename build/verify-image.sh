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
export PATH=/usr/local/bin:$PATH
fail=0
echo "== 版本 =="; cat /usr/lib/aos-release
echo "== 二进制 =="; ls -l /usr/libexec/aos/
echo "== /usr/bin 软链 =="; ls -l /usr/bin/aos-* 2>/dev/null | head -10
echo "== 依赖检查 =="
for b in aos-comp aos-shell-bar aos-hud aos-launcher aos-notifyd aos-lock aos-agent-panel \
         aos-agent-console aos-idle aos-capture aos-clipboard aos-control aos-glance aos-menu aos-theme aos-welcome aos-agentd \
         aos-agent-chat aos-crash aos-skills aos-update aos-security; do
  if [[ ! -x "/usr/libexec/aos/$b" ]]; then
    echo "  $b MISSING"; fail=1; continue
  fi
  miss=$(ldd "/usr/libexec/aos/$b" 2>&1 | grep -c "not found" || true)
  echo "  $b missing=$miss"
  [[ $miss -eq 0 ]] || fail=1
done
echo "== 安全默认值 =="
for f in /etc/ssh/sshd_config.d/90-aos.conf /etc/firewalld/zones/public.xml /etc/aos/update-channel \
         /etc/aos/menu.toml /etc/xdg/mimeapps.list /usr/lib/systemd/user/aos-welcome.service \
         /usr/lib/systemd/user/aos-dev-setup.service /usr/share/aos/nvim/init.lua \
         /usr/libexec/aos/aos-dev /etc/profile.d/aos-dev.sh \
         /etc/environment.d/aos-ime.conf /usr/lib/systemd/user/aos-ime.service \
         /usr/share/aos/fcitx5/profile /usr/share/aos/fcitx5/conf/classicui.conf \
         /usr/share/fcitx5/themes/aos/theme.conf /usr/libexec/aos/aos-ime \
         /usr/libexec/aos/aos-share /usr/libexec/aos/aos-tailscale /usr/libexec/aos/aos-remote \
         /usr/libexec/aos/aos-webapp /usr/bin/Xwayland /usr/local/bin/Xwayland \
         /usr/bin/xterm /usr/bin/xclip \
         /usr/share/aos/themes/tokyo-night.toml /usr/share/aos/themes/tron.toml /usr/share/aos/themes/nord.toml; do
  if [[ -f $f ]]; then echo "  ok $f"; else echo "  MISSING $f"; fail=1; fi
done
if [[ -e /etc/systemd/system/multi-user.target.wants/sshd.service ]]; then
  echo "  sshd 默认启用（应为关闭）"; fail=1
else
  echo "  ok sshd 默认关闭"
fi
for unit in firewalld.service aos-update-check.timer tailscaled.service; do
  if compgen -G "/etc/systemd/system/*.wants/$unit" >/dev/null; then
    echo "  ok $unit 已启用"
  else
    echo "  MISSING $unit 未启用"; fail=1
  fi
done
echo "== 关键命令 =="
for c in dbus-run-session greetd seatd foot nvim git rg fd lazygit gh uv mise node npm \
         python3 go rustc cargo javac java podman podman-compose \
         fcitx5 fcitx5-remote fcitx5-configtool gnome-text-editor \
         qrencode tailscale wayvnc flatpak; do
  if command -v "$c" >/dev/null; then echo "  ok $c"; else echo "  MISSING $c"; fail=1; fi
done
echo "== 开发环境 =="
if [[ -f /usr/share/aos/nvim/init.lua && -f /usr/share/aos/nvim/lua/config/lazy.lua ]]; then
  echo "  ok LazyVim 默认配置"
else
  echo "  MISSING LazyVim 默认配置"; fail=1
fi
if HOME=/tmp/aos-verify aos-dev init >/tmp/aos-dev-init.log 2>&1 \
   && [[ -f /tmp/aos-verify/.config/nvim/init.lua ]]; then
  echo "  ok aos-dev init"
else
  echo "  aos-dev init 失败"; cat /tmp/aos-dev-init.log; fail=1
fi
if HOME=/tmp/aos-verify aos-dev status >/tmp/aos-dev-status.log 2>&1; then
  echo "  ok aos-dev status"
else
  echo "  aos-dev status 失败"; cat /tmp/aos-dev-status.log; fail=1
fi
echo "== 网页应用 =="
web_home=/tmp/aos-verify-webapp
rm -rf "$web_home"
if HOME=$web_home aos-webapp add word >/tmp/aos-webapp-add.log 2>&1 \
   && grep -q -- "--app=https://www.office.com/launch/word" \
        "$web_home/.local/share/applications/aos-webapp-word.desktop" \
   && HOME=$web_home aos-webapp list | grep -q "^word" ; then
  echo "  ok aos-webapp add/list"
else
  echo "  aos-webapp add/list 失败"; cat /tmp/aos-webapp-add.log; fail=1
fi
if HOME=$web_home aos-webapp remove word >/dev/null 2>&1 \
   && [[ ! -e $web_home/.local/share/applications/aos-webapp-word.desktop ]]; then
  echo "  ok aos-webapp remove"
else
  echo "  aos-webapp remove 失败"; fail=1
fi
echo "== 输入法与语言 =="ime_home=/tmp/aos-verify-ime
rm -rf "$ime_home"
if HOME=$ime_home aos-ime init >/tmp/aos-ime-init.log 2>&1 \
   && [[ -f $ime_home/.config/fcitx5/profile ]] \
   && [[ -f $ime_home/.config/fcitx5/conf/classicui.conf ]] \
   && grep -q "EnableCloudPinyin=False" "$ime_home/.config/fcitx5/conf/cloudpinyin.conf" \
   && [[ -f $ime_home/.local/share/fcitx5/themes/aos-dark/theme.conf ]] \
   && [[ -f $ime_home/.local/share/fcitx5/themes/aos-light/theme.conf ]] \
   && [[ $(cat "$ime_home/.config/aos/locale") == zh ]]; then
  echo "  ok aos-ime init"
else
  echo "  aos-ime init 失败"; cat /tmp/aos-ime-init.log; fail=1
fi
if ! grep -q "^GTK_IM_MODULE=" /etc/environment.d/aos-ime.conf \
   && grep -q "XMODIFIERS=@im=fcitx" /etc/environment.d/aos-ime.conf; then
  echo "  ok 输入法环境变量（Wayland 前端，不设 GTK_IM_MODULE）"
else
  echo "  MISSING/错误 输入法环境变量"; fail=1
fi
if HOME=$ime_home aos-ime status >/tmp/aos-ime-status.log 2>&1; then
  echo "  ok aos-ime status"; sed 's/^/    /' /tmp/aos-ime-status.log
else
  echo "  aos-ime status 失败"; cat /tmp/aos-ime-status.log; fail=1
fi
echo "== 默认应用 =="
for d in chromium-browser.desktop org.gnome.Nautilus.desktop org.gnome.TextEditor.desktop \
         imv.desktop mpv.desktop \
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
