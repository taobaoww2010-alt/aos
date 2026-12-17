# AOS P5 实测报告

日期：2026-12-15（UTC）。VM：`ssh -p 2222 ubuntu@192.168.31.164`，QEMU 6.2 TCG，
无 KVM。所有引导均为 `snapshot=on`，基础盘 SHA-256 前后一致。

## 结论

T01–T05 全部完成，六组验收门 + G7 登录身份门 3/3 通过；`IS_PASS: YES`。

`G-BPF: DEFERRED / UNVERIFIED —— 内核未开 CONFIG_BPF_SYSCALL/CGROUP_BPF，
systemd 以 -Dbpf-framework=disabled 构建；本轮不作为 PASS，另行排期重编内核后补验`。

`G-PASSWD（基于密码的 /etc/shadow 登录）：UNVERIFIED / P7 —— P5 的 agetty 使用
--autologin root，绕过密码校验；本轮只验证 agetty→BusyBox login→shell 与 shell
身份，不声称密码认证已验证。` 此项写入每次 run 的 JSON 与 SUMMARY.txt。

## T01 — glibc pass3

* 尝试次数：**3 次，第 3 次通过**（前两次分别卡在 `--slibdir` 不是
  configure 选项、以及 loader 内嵌 `glibc-lab` 路径；第三次改为 cache 变量
  `libc_cv_slibdir/libc_cv_rtlddir` + `/build` 构建 + `-ffile-prefix-map`）。
* `strings ld-linux-x86-64.so.2 | grep -c glibc-lab` = **0**。
* `ld.so --list` 关键行：
  `libm.so.6 => /usr/lib/libm.so.6`、`libc.so.6 => /usr/lib/libc.so.6`、
  `/lib64/ld-linux-x86-64.so.2 => /usr/lib/ld-linux-x86-64.so.2`。
* probe 实跑：`AOS_PASS3_PROBE_OK 1.414214`。
* 303 个 ELF 中 301 带 `GCC: (GNU) 15.2.0`，2 个为 `crti.o/crtn.o`
  （纯汇编，无 `.comment`，白名单）。`SHA256SUMS` 覆盖 1407 个文件。
* 证据：`evidence/2026-12-14/glibc-pass3/`（已从 VM 下载到本地）。

## T02 — util-linux / kmod / 解析器工具链

* util-linux 2.38.1：`M4_OK` 之后的 `MAKE_OK`、`NO_PAM_OK`、
  「checked 12 artefacts / all util-linux runtime artefacts: no glibc-lab,
  no PAM, PT_INTERP=/lib64/ld-linux-x86-64.so.2, GCC 15.2.0」。
  安装清单 21 条（`install-manifest.txt`）。
* kmod 34.4：`MESON_SETUP_OK / NINJA_OK / INSTALL_OK`，
  「checked 7 artefacts / no glibc-lab, no zstd/lzma/zlib/openssl」。
* m4 1.4.19 → bison 3.8.2 → flex 2.6.4：
  `AOS_BISON_FLEX_RESULT=6`、`BISON_FLEX_PIPELINE_OK`；
  全部由 pass3 loader 运行，未使用宿主 m4/bison/flex。

## T03 — systemd 255.7 全组件

新 build dir `/glibc-lab/work/p5-systemd`，旧 `work/systemd-build` 未动。
`MESON_SETUP_OK / NINJA_OK / INSTALL_OK`，18 个必需组件全部 `ok`；
`unit files known: 164`、`no dangling .wants/.requires references`。
`systemd-user-sessions.service` 陷阱由 unit 覆盖与 mask 处理，未出现 degraded。

## T04 — merged-usr rootfs 与镜像

* `merged-usr links: /bin->usr/bin, /sbin->usr/sbin, /lib->usr/lib,
  /lib64->usr/lib64`；`/sbin/init` 为普通文件；24 个内核模块 + depmod。
* provenance 覆盖 425 个 ELF、2970 个文件；`/var/lib/aos` root:root 0750。
* 镜像时间线：`/home/ubuntu/aos/strict-base.raw` 初版为
  `56bd4954d8a63856b872f08480d86013b7295e24bfe972e31edd4d1d98344847`
  （UUID `b5c8f1b1-9cd8-48b2-b3c0-de6c9ae2e8ca`，旧 harness，
  `build-logs/p5-image.log` 与 `p5-smoke.log` 已标注 SUPERSEDED）；
  2026-12-15 02:14:59Z 按加入 `aostest` 账号后的 rootfs 重建为
  **SHA-256 `262b739928f5fafc74675e8d82107abca07ea6c606b8e57670ec6b1c830e89ab`**、
  UUID `34f8734f-a1dd-48bf-814a-256b8c304893`（mtime 02:14:58Z，与 fstab/provenance 一致）。
  最终 3/3 冒烟（02:35Z 完成）用的就是当前镜像，`base.before.sha256` 与
  `base.after.sha256` 均为 `262b7399…`；旧 `56bd…` 的验证轮次不再作为发布证据。

## T05 — 六组验收门 + G7（3/3）

| 门 | 关键实测输出 | 结果 |
|---|---|---|
| G1 | `find / -xdev -name '*glibc-lab*'` = 空、计数 `0`；`readlink -f` = `['/usr/bin','/usr/sbin','/usr/lib','/usr/lib64']` | PASS ×3 |
| G2 | `systemctl show -P Tainted` = 空（无 `unmerged-usr`）；255.7 无 `taint` verb，替换已记录 | PASS ×3 |
| G3 | `systemctl is-system-running` = `running`；`systemctl --failed` = 空；两个目标 unit active | PASS ×3 |
| G4 | journald active；`journalctl -b | wc -l` 最终三轮 = 497/496/497（≥50）；`495` 属早期被取代的验证轮次，不作为最终证据 | PASS ×3 |
| G5 | `udevadm info -q path /dev/vda` = `/devices/pci0000:00/0000:00:03.0/virtio1/block/vda`；`modprobe -n -v i915` rc=0，解析到 `/lib/modules/6.18.67/.../i915.ko` | PASS ×3 |
| G6 | `findmnt -no FSTYPE /tmp` = `tmpfs`；四段递增（本轮 `[52968, 53064, 53154, 54498]` / `[53284, 53380, 53470, 54814]` / `[53165, 53261, 53351, 54695]`）；`systemd-shutdown[1]: Powering off.`；`reboot: Power down`；无 force | PASS ×3 |
| G7 | 串口横幅 `aos-base login: root (automatic login)`×3；自动登录后 `id -un` 实测输出 `root` / `root` / `root` | PASS ×3 |

`AOS_STRICT_BASE_SMOKE_RESULT=PASS (3/3 runs, base image unchanged: True)`。
基础盘 before/after 均为 `262b7399…`。静态测试 41 项通过（1 skip 为 AOS_EVIDENCE）。
每次运行的 `run-XX.json` 有独立 `G7` 检查项；`SUMMARY.txt` 每次写出
`runXX G7 PASS login shell identity (id -un): expected='root' actual='root'`，
并写出 `runXX G-PASSWD UNVERIFIED ... (deferred to P7)` 与
`AOS_STRICT_BASE_G_BPF=DEFERRED / UNVERIFIED ...`，不把密码认证或 BPF 算作 PASS。

## 证据路径

本地：`build/strict-base/evidence/2026-12-14/glibc-pass3/`、
`build/strict-base/evidence/2026-12-15/{artifacts,build-logs,strict-base-smoke}/`。
VM 同源目录：`~/aos/build/strict-base/evidence/...`。

## 全局一致性审查

跨文件导入、接口签名、数据流与重复实现检查完成：
`IS_PASS: YES`。
