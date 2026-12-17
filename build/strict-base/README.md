# AOS P5 — 地基归一（strict base）

本目录只包含 P5 新增的源文件与证据。已验收的 `../minimal-vm/` 与
`../systemd-rootfs/` 一律不改动；所有构建都写在 VM 新建的
`/glibc-lab/work/p5-*` 目录里，输出目录若已存在则脚本拒绝覆盖。

## 链

`hex0 → stage0-posix → M2-Planet → gcc 15.2.0 → glibc 2.40 → systemd 255.7 →
Linux 6.18.67 → BusyBox 1.36.1`。P5 不引入任何宿主发行版二进制；
唯一的两个外部「辅助」来源是严格链自己造出来的：

* `gperf`（`/home/ubuntu/aos-bootstrap/live-bootstrap/target/usr/bin/gperf`，
  SHA-256 `9389cf0a95c0523ea0bf0d5b6e2677b4eeda11b9e00b114c8b9ef30483193071`）
  只在 meson 配置期运行，不进镜像。脚本只把这一个二进制通过私有 PATH 暴露。
* BusyBox 1.36.1 静态 `login` applet（SHA-256
  `892e0c5e90691988cb7bcfd1bf4f7367a33be4f7f8012b31b5e998ee685d9d05`），
  与 minimal-vm 用的是同一个已 pin 产物。

## 构建顺序（VM 上，`~/aos/build/strict-base/`）

```sh
bash build-glibc-pass3.sh                 # T01；产生 /glibc-lab/sysroot3
bash build-runtime-libs.sh                # T02 前置：libcap 2.69 + libxcrypt 4.4.36
bash build-util-linux-runtime.sh          # T02：库 + agetty/mount/findmnt/...
bash build-kmod.sh                        # T02：kmod 34.4 + modprobe/depmod
bash build-m4-bison-flex.sh               # P2 前置；独立于 P5 验收门
bash build-systemd-components.sh          # T03：新 build dir，全组件
python3 build-rootfs.py \
  --sysroot3 /glibc-lab/sysroot3 \
  --busybox /home/ubuntu/aos-busybox-bundle/busybox \
  --modules /home/ubuntu/aos-kernel-bundle-strict/modules \
  --kernel-release 6.18.67 \
  --output /home/ubuntu/aos/strict-rootfs
bash prepare-vm.sh \
  --bundle /home/ubuntu/aos-minimal-bundle-v4 \
  --rootfs /home/ubuntu/aos/strict-rootfs \
  --output /home/ubuntu/aos/strict-base.raw --size-mib 1024
python3 base-smoke.py \
  --bundle /home/ubuntu/aos-minimal-bundle-v4 \
  --disk /home/ubuntu/aos/strict-base.raw \
  --evidence evidence/$(date -u +%F)/strict-base-smoke --runs 3
python3 -m unittest tests.test_strict_base
```

`build-*.sh` 的重入方式：`build-util-linux-runtime.sh --install-only`、
`build-kmod.sh --verify-only`、`build-systemd-components.sh --resume`、
`build-m4-bison-flex.sh --smoke-only`。这些模式都会重新跑断言，不会跳过校验。

## 已知偏差（均为严格链内的取舍，已在证据中披露）

1. **login 提供方与验证边界**：util-linux 2.38.1 没有 shadow-only 的 login。它的
   configure 用 `UL_REQUIRES_HAVE([login], [security_pam_appl_h], [PAM header file])`，
   无 PAM 时 `BUILD_LOGIN_TRUE="#"`、根本不产出 login。因此 `/usr/bin/login`
   是已验收的静态 BusyBox 1.36.1 applet；`agetty` 仍是 util-linux 真品。
   P5 冒烟验证的是 **agetty → BusyBox login → shell 与 shell 身份**：串口出现
   `aos-base login: root (automatic login)`，进入 `AOS_BASE>` 后执行 `id -un`
   返回 `root`，作为独立 G7 检查写入每次 run 的 JSON 与 SUMMARY.txt。
   **基于密码的 `/etc/shadow` 登录为 UNVERIFIED / P7**：agetty 使用
   `--autologin root`，绕过密码校验，本轮不声称密码认证已验证。
2. **`systemd-analyze taint` 在 255.7 不存在**：改用 manager 的
   `systemctl show -P Tainted`，这是该 verb 在较新版本里打印的同一个值。
   验收器把替换事实作为证据记录，不伪装成命令存在。
3. **`G-BPF: DEFERRED / UNVERIFIED —— 内核未开 CONFIG_BPF_SYSCALL/CGROUP_BPF，
   systemd 以 -Dbpf-framework=disabled 构建；本轮不作为 PASS，另行排期重编内核后补验`。**
   现有 bundle 满足门控所需的 10 个 CONFIG 且含 `i915.ko`，但 BPF 不是 PASS，
   也未从门中删除；验收器 SUMMARY.txt 每次都写出该 DEFERRED 行。
4. **`.dynstr` 残留**：meson 安装期替换 RPATH 后，旧字符串仍留在 ELF 的
   `.dynstr`，没有任何动态标签引用它。脚本逐条检查 RPATH/RUNPATH/NEEDED/
   PT_INTERP，并把残留写进 `embedded-path-scan.txt`。
5. **`mkfs.ext4 -d` 不保留硬链接**：`/sbin/init` 在 staging 里是 systemd 的
   硬链接，在最终盘上是逐字节相同的普通文件；BusyBox switch_root 需要后者。

## 边界约束（P7 预留）

* `/var/lib/aos` 已建，root:root 0750，组装后复验。
* 所有 unit 的 `ExecStart` 都是绝对路径二进制入口；验收器禁止
  `/bin/sh -c` 一类把 agent 逻辑塞进 unit 的写法。

完整实测结果见 [RUNTIME-REPORT.md](RUNTIME-REPORT.md)。
