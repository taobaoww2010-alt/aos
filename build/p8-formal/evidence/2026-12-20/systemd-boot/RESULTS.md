# D2=A / S5c 结果：systemd-boot 严格链重编门（2026-12-20）

**阶段**：P8 地基线延展 D2=A（systemd-boot）+ S5c 重编，**构建门**，非 ESP 接入、非 A/B 回滚、非真机。
**执行**：构建机 `aos-builder`，全新工作目录 `/glibc-lab/work/p5-systemd-boot`（不动 `p5-systemd` 与 sysroot3，无 install），`JOBS=7`，cross2 GCC 15.2.0 + sysroot3。
**脚本**：`build/p8-formal/d2-systemd-boot.sh`。
**契约**：`deliverables/gstack/development-plan-v2.1.0-2026-12-17.md` §S5.4（D2=A）；`deliverables/research/p8-plan-2026-12-16.md` §D2。

---

## 结论

| 项 | 结果 |
|---|---|
| meson 不再 `Skipping systemd-boot.7`；`bootloader : enabled` | ✅ `D2_SYSTEMD_BOOT_BUILD_OK` |
| `systemd-bootx64.efi` 产物 | ✅ PE32+ EFI application x86-64，PE sig @0x40，machine=0x8664，`file.txt` |
| PE/COFF 头 | ✅ `PE_COFF_OK: MZ magic, PE sig at 0x40, machine=0x8664`（`pecoff.txt`）|
| 无宿主动态库 | ✅ `NO_NEEDED_OK`（EFI app 无 `DT_NEEDED`）|
| 严格链编译 | ✅ 25 次 cross2 `x86_64-unknown-linux-gnu-gcc`，`--sysroot=/glibc-lab/sysroot3`，**0 次宿主 gcc**（`strict-chain-proof.txt`）|
| bootctl 识别 | ✅ `systemd 255 (255)`，配置串 `+BLKID +KMOD +LIBFDISK -BPF_FRAMEWORK`（经 sysroot3 loader，`bootctl-version.txt`）|
| pyelftools（build tool） | ✅ 严格链 distfile `pyelftools-0.33.tar.gz`，SHA256 `660d82dc…`，仅经 PYTHONPATH 供 elf2efi.py，**不进镜像** |
| 证据清单 | ✅ `EVIDENCE.SHA256SUMS` 8/8 OK |

---

## 三条出口判据（development-plan S5.4，逐条独立实测）

1. **meson 不再 `Skipping systemd-boot.7`**：`meson-setup.log` 的 `enabled` 列表含 `bootloader, efi`，`bootloader : enabled`；脚本对该字符串 fail-closed（出现即 die）。
2. **产物 PE/COFF 头有效**：`systemd-bootx64.efi` 有 MZ magic，PE 签名在 0x3c 指向的 0x40，machine=0x8664（x86-64）。用 `python3 struct` 独立解析，不依赖 `file`。
3. **bootctl 识别**：`bootctl --version` 输出 `systemd 255 (255)` 及完整编译开关串。直接 exec 因宿主 loader 缺 `libcrypt.so.2` 失败，改用 sysroot3 loader + `--library-path` 成功（build tool，不进镜像）。

---

## 严格链纯度（关键）

EFI 应用是 PE/COFF stripped，不能用 ELF `.comment` 段做纯度判定。改从构建命令取证：
- `ninja -t commands src/boot/efi/systemd-bootx64.efi` → 25 次编译全部为 `/glibc-lab/cross2/bin/x86_64-unknown-linux-gnu-gcc`。
- 全构建 `ninja -t commands` 中宿主 `/usr/bin/gcc`、`/usr/bin/cc` 出现 **0 次**。
- meson `c_args` = `--sysroot=/glibc-lab/sysroot3 -I/glibc-lab/sysroot3/usr/include`。
- **不引入 gnu-efi**：systemd 自带 `libefi_sources`，用 `-nostdlib -static-pie -Wl,--entry=efi_main` 编出 PE/COFF（meson `efi=true` 路径）；产物无 `DT_NEEDED`。
- CO-RE 未引入：编译串 `-BPF_FRAMEWORK`；一手查证 systemd-255.7 全树仅 `src/core/bpf/restrict_fs/restrict-fs.bpf.c` 一个 bpf C，且本轮 `bpf-framework=disabled`，故不需要 pahole/BTF（development-plan "未证实门，不预建"）。

---

## 边界（诚实，不可越界宣称）

- **这是构建门，不是运行门**：`systemd-bootx64.efi` 已编出并通过 PE/COFF 与纯度检查，**未写入 ESP、未做 UEFI/QEMU 冷启引导、未验 `bootctl status` 的运行态 `Boot Loader: systemd-boot` + `Boot counting`**。
- **没有 S6 A/B 回滚**：GPT 3 分区、BLS `aos-a.conf`/`aos-b+3.conf`、3 次失败自动回落、bless 均未做。
- **没有 install**：sysroot3 现有 systemd 未被触碰，`p5-systemd` 证据链未失效。
- **非真机**：真机窗口、4 项授权签批、AX211 blob 决策（D4）均未涉及。
- 下一阶段（S6）依赖本门产物，但需另立 ESP 改造 + QEMU 门脚本，不在本证据范围。
