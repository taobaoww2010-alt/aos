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

set +e
buildah run --isolation chroot "$ctr" -- /bin/bash -s <<'EOF'
export PATH=/usr/local/bin:$PATH
fail=0
echo "== 版本 =="; cat /usr/lib/aos-release
echo "== Intel GPU 固件 =="
for fw in adlp_dmc.bin.xz adlp_guc_70.bin.xz; do
  if [[ -f /usr/lib/firmware/i915/$fw ]]; then echo "  ok i915/$fw"; else echo "  MISSING i915/$fw"; fail=1; fi
done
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
# 远程维护默认开启：真机没有屏幕/键盘时只能靠 SSH 进入；安装器可以按用户选择关掉
if [[ -e /etc/systemd/system/multi-user.target.wants/sshd.service ]]; then
  echo "  ok sshd 默认启用（远程维护）"
else
  echo "  sshd 未启用（应为默认启用）"; fail=1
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
echo "== 输入法与语言 =="
ime_home=/tmp/aos-verify-ime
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
# 不用 set -e 直接中断：系统镜像断言失败也要继续跑暂存包校验（P6 交付项）
img_rc=$?
set -e
[[ $img_rc -eq 0 ]] || echo "系统镜像 $IMAGE 校验失败（rc=$img_rc）"
[[ $img_rc -ne 0 ]] || echo "镜像 $IMAGE 校验通过"

# ---- v2 暂存包 setup 组件校验（build-staging.sh 产物）----
# 校验对象是 aos-stage.img（不是 OS 镜像）：首启 setup 的全部运行组件必须齐备。
# 需要 root（losetup/mount）；镜像不存在时跳过（例如尚未跑 build-staging.sh）。
STAGE_IMG=${STAGE_IMG:-/var/tmp/aos-staging/aos-stage.img}
sfail=0
if [[ ! -e $STAGE_IMG ]]; then
  echo "SKIP 暂存包校验：$STAGE_IMG 不存在（先跑 build/build-staging.sh，或设 STAGE_IMG）"
elif [[ $EUID -ne 0 ]]; then
  echo "SKIP 暂存包校验：需要 root 挂载 $STAGE_IMG"
else
  echo "== 暂存包 setup 组件 =="
  sfail=0
  smnt=$(mktemp -d /tmp/aos-stage-verify.XXXX)
  sloop=""
  strap() {
    umount "$smnt" 2>/dev/null
    [[ -n $sloop ]] && losetup -d "$sloop" 2>/dev/null
    rmdir "$smnt" 2>/dev/null
  }
  # 链式 trap：保留 buildah 容器清理，追加暂存挂载清理
  trap 'strap || true; buildah rm "$ctr" >/dev/null 2>&1 || true' EXIT
  sloop=$(losetup -f --show "$STAGE_IMG")
  mount -o ro "$sloop" "$smnt"
  label=$(blkid -o value -s LABEL "$sloop" 2>/dev/null || true)
  [[ $label == AOSSTAGE ]] && echo "  ok LABEL=AOSSTAGE" || { echo "  FAIL LABEL=$label（应为 AOSSTAGE）"; sfail=1; }
  for f in usr/bin/aos-setup live/vmlinuz live/initrd.img \
           images/root.img.zst images/boot.tar.zst images/esp.tar.zst \
           images/SHA256SUMS images/payload.json images/staging.json \
           etc/systemd/system/aos-setup.service; do
    if [[ -s $smnt/$f ]]; then echo "  ok /$f"; else echo "  MISSING /$f"; sfail=1; fi
  done
  [[ -x $smnt/usr/bin/aos-setup ]] || { echo "  FAIL aos-setup 不可执行"; sfail=1; }
  for fw in adlp_dmc.bin.xz adlp_guc_70.bin.xz; do
    if [[ -f $smnt/usr/lib/firmware/i915/$fw ]]; then
      echo "  ok /usr/lib/firmware/i915/$fw"
    else
      echo "  MISSING /usr/lib/firmware/i915/$fw"; sfail=1
    fi
  done
  # 注意：wants 下是绝对路径软链，宿主侧解析必然悬空，必须用 -L 判断而不能用 -e
  if [[ -L $smnt/etc/systemd/system/multi-user.target.wants/aos-setup.service || -e $smnt/etc/systemd/system/multi-user.target.wants/aos-setup.service ]]; then
    echo "  ok aos-setup.service 已 enable"
  else
    echo "  MISSING aos-setup.service 未 enable"; sfail=1
  fi
  # 载荷三件套哈希必须与随包 SHA256SUMS 一致（setup 首启校验的预演）
  if ( cd "$smnt/images" && sha256sum -c SHA256SUMS >/dev/null 2>&1 ); then
    echo "  ok /images SHA256SUMS 校验通过"
  else
    echo "  FAIL /images SHA256SUMS 校验失败"; sfail=1
  fi
  # 暂存内核 = staging.json 记录 = /live/vmlinuz = 模块目录（wl.ko 依赖同源）
  skver=$(sed -n 's/.*"kernel": *"\([^"]*\)".*/\1/p' "$smnt/images/staging.json")
  if [[ -n $skver && -f $smnt/usr/lib/modules/$skver/vmlinuz ]]; then
    echo "  ok 内核 $skver 与 staging.json 一致"
  else
    echo "  FAIL 内核不一致：staging.json=$skver modules=$(ls "$smnt/usr/lib/modules" 2>/dev/null | tr '\n' ' ')"; sfail=1
  fi
  if cmp -s "$smnt/live/vmlinuz" "$smnt/usr/lib/modules/$skver/vmlinuz" 2>/dev/null; then
    echo "  ok /live/vmlinuz 与模块内核同文件"
  else
    echo "  FAIL /live/vmlinuz 与模块内核不匹配"; sfail=1
  fi
  if [[ -f $smnt/usr/lib/modules/$skver/extra/wl/wl.ko.xz ]]; then
    echo "  ok broadcom wl.ko 已注入"
  else
    echo "  WARN wl.ko 缺失（MacBook BCM4360 暂存期无 Wi-Fi）"
  fi
  for unit in seatd.service NetworkManager.service; do
    if [[ -L $smnt/etc/systemd/system/multi-user.target.wants/$unit || -e $smnt/etc/systemd/system/multi-user.target.wants/$unit ]]; then
      echo "  ok $unit 已 enable"
    else
      echo "  MISSING $unit 未 enable（GUI 输入/网络配置依赖）"; sfail=1
    fi
  done
  strap || true; sloop=""
  trap 'buildah rm "$ctr" >/dev/null 2>&1 || true' EXIT
  [[ $sfail -eq 0 ]] || { echo "暂存包校验失败"; exit 1; }
  echo "暂存包 $STAGE_IMG 校验通过"
fi

# 任一环节失败都返回非零，便于 CI 判定
[[ $img_rc -eq 0 && $sfail -eq 0 ]] || exit 1
