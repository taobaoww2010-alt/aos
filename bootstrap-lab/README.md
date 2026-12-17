# bootstrap-lab — Task #6 严格自编译底座实验

用户终极地基原话：**「AOS 是在一套完全开源可控的 Linux 代码上，我们进行的完整编译发布的」**，
且所有编译按最严格路线，不为省事走 musl+轻量 init 捷径（用户拍板）。

## 信任边界（先读，别把"可复现"误当成"绝对自由"）

| 层 | 状态 | 证据 |
|---|---|---|
| hex0 文本种子（256B） | 完全透明 | `stage0-posix/bootstrap-seeds/POSIX/AMD64/hex0-seed`，可打印文本 |
| hex0→hex2→M0→M2-Planet→mes/tcc→gcc | 自举链，宿主工具不参与 | `sha256sum -c amd64.answers` 0 失败；Phase0 重建产物与种子逐字节一致 |
| 固件（FSP / ME / CPU 微码 / EC） | **闭源，硬件信任根** | coreboot 无华为板、libreboot 上限 8 代 Intel、Intel FSP 按设计闭源，见 `deliverables/software-company/aos-firmware-track-2026-12-09.md` |

所以「零不透明预编译二进制」的准确表述是：**软件层从 hex0 文本种子全链自编译，固件层作为不可消除的硬件信任根**。
对外不要写「100% 自由固件」——那是假的。

## 分期（Task #6）

- **P1**（本目录）：live-bootstrap 端到端，拿到自举出的 `gcc-15.2.0 + binutils-2.41 + musl-1.2.5`。已完成 verify：312 distfiles 全校验通过。
- **P2**：glibc pass1/pass2。用 P1 的 gcc 交叉编 glibc ≥2.34 到独立 prefix，再用 glibc 重建 binutils+gcc。
  注意 util-linux ≥2.30 且 `--disable-libmount-mtab`（systemd README 强制）。
- **P3**：meson（纯 Python）+ ninja + dbus + libcap → systemd。
- **P4**：内核 6.18.67（产物在 VM `~/kernel-build/src/linux-6.18.67/`）+ A/B 槽位 + generation 对齐回滚。

## 文件

- `fetch-distfiles.py`：并行、断点续跑、sha256 校验的 distfiles 抓取器。
  候选源顺序：TUNA 镜像 → manifest 原始 URL → 扁平镜像（samuelt.me / stikonas）。
- `run-p1.sh`：P1 一键封装（准备 seed → 下载 → 复核 → chroot 实跑 → 产物哈希清单）。

## 实跑记录（2026-12-10，构建 VM 192.168.31.164）

- 链头日志：`~/aos-bootstrap/p1-run.log`，从 `kaem-optional-seed` → hex0 → hex1 → hex2 → M0 → cc_x86 → M2-Planet 逐级重建中。
- distfiles：312/312 校验通过，`fetch-distfiles.py` 退出码 0。
- 前置已核：`CONFIG_IA32_EMULATION=y`（种子是 ELF32）、sudo NOPASSWD、chroot 可用、465GB 空闲。

## 为何 chroot 而非 QEMU builder-hex0

live-bootstrap README 明确：chroot/bwrap 模式从两个 raw binary seed（hex0-seed + kaem-optional-seed）起步，
这两个种子由 hex0 文本源码编译且逐字节可复现（stage0-posix 实跑证据），满足「透明种子」。
QEMU 模式从 builder-hex0 stage1.hex0 纯文本引导，更严格但复杂度高一个量级，作为 P1 完成后的对照验证项，
不在首轮 P1 范围（先把 glibc 全链打通，再回头加固链头）。
