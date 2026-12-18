# D3 第三阶段结果：UEFI 冷启门（2026-12-18）

**阶段**：P8 D3 三阶段 G3（UEFI 冷启门），非内核引导、非 systemd-boot、非 A/B、非 Secure Boot 运行时、非真机。
**执行**：构建机 `aos-builder`，复用 d3-ovmf 构建门产物目录 `AOS_D3_WORK=/glibc-lab/work/p8-formal-d3-ovmf-1030`，QEMU 6.2.0 TCG。
**脚本**：`build/p8-formal/d3-uefi-coldboot.sh`（单阶段 coldboot，不构建）。
**契约**：`build/p8-formal/OVMF-GATE-SPEC.md` §2 A10「direct-kernel 不得顶替 UEFI 冷启」。

---

## 结论

| 项 | 结果 |
|---|---|
| UEFI 冷启门 | ✅ `D3_UEFI_COLDBOOT_OK`，SCRIPT_RC=0 |
| 固件引导链 | ✅ SEC/PEI → DXE → BDS → UEFI Shell（`BdsDxe: loading/starting Boot0002`）|
| 严格链自编 Shell.efi | ✅ 作为 `BOOTX64.EFI` 从 ESP 加载，`UEFI Interactive Shell v2.2 / EDK II / UEFI v2.70` |
| ESP 识别 | ✅ FS0: 映射（Sata → MBR → FAT 链路通）|
| startup.nsh 执行 | ✅ `ver` + `echo AOS_UEFI_COLD_BOOT_SHELL_OK`，标记出现 |
| 死循环/断言失败 | ✅ 串口无 `CpuDeadLoop`/`no TSEG`/ASSERT 痕迹 |
| 证据清单 | ✅ `D3-UEFI-COLDBOOT.SHA256SUMS` 4/4 OK |

**这是 QEMU 运行时冷启门结果，不是交付验收。** 固件与 EFI 载荷均为严格链自编（非宿主预编译 GRUB/kernel）。结论由各断言未触发 die 推出，原始串口见 `d3-uefi-coldboot-serial.log`，可独立复核。

---

## 关键产物与载荷（哈希，来自 PROVENANCE）

```
OVMF_CODE.fd    f833254a202ee0d05070a6f452c0f9e8f1cc6623ee4d1e56a4c4517568d2a910
OVMF_VARS.fd    5d2ac383371b408398accee7ec27c8c09ea5b74a0de0ceea6513388b15be5d1e
Shell.efi       89ac1302e9e77c54152bee9fec509388e09d5c3be37090a387cab80694a7903d
```

Shell.efi 为 EDK2 同一条严格链（`cross2 GCC 15.2.0`）自编的 PE32+ EFI 应用，放 ESP 的 `EFI/BOOT/BOOTX64.EFI`；固件从该路径自动加载。OVMF_CODE/VARS 的 SHA 与 d3-ovmf 构建门 `OVMF.SHA256SUMS` 对账通过。

---

## 冷启配置（全部有一手依据，不猜）

- **`-machine q35,smm=on`**：`OvmfPkgX64.dsc` 的 PlatformPei 要求 host bridge DID=0x29c0（Q35）+ TSEG/SMRAM；q35 默认 `smm=off` 会 `CpuDeadLoop`。
- **`-fw_cfg name=opt/org.tianocore/X-Cpuhp-Bugcheck-Override,string=yes`**：QEMU 6.2 的 CPU hotplug 拓扑触发 tianocore bug 4250，`OvmfPkg/Library/PlatformInitLib/Platform.c:42,492-533` 的 `PlatformCpuCountBugCheck` 会主动挂起；源码明确给出该官方绕过开关。**这是绕过宿主 QEMU bug，不是我们固件的缺陷**——固件主动 `CpuDeadLoop` 恰是它正确识别不一致后的保护行为。
- **pflash 分离加载**：`OVMF_CODE.fd`（unit0, readonly）+ `OVMF_VARS.fd` 副本（unit1, rw），标准 OVMF 引导姿势；不写回原始 VARS。
- **载荷**：严格链 Shell.efi（非宿主预编译 GRUB/kernel），EEPROM/ESP 全部本次构造。

---

## 本轮排错实证（从"卡死"到"冷启通过"）

冷启门抓到并定位了一个真实问题，全程用 RIP 采样 + 栈回溯 + addr2line + objdump 定位，不靠猜：

1. **现象**：`-bios OVMF.fd` / pflash 双方式下，RIP 连续 4 次采样锁死 `0x83d0d2`，串口/debugcon 全空。
2. **定位**：`Ovmf.map` 定 `0x83d0d2` 落在 `PlatformPei`（基址 `0x83c6c0`）→ objdump 见 `a12: jmp a00` = `CpuDeadLoop` 循环 → QMP 读栈得返回地址 `0x847706` → addr2line 命中 `OvmfPkg/Library/PlatformInitLib/Platform.c:533 PlatformCpuCountBugCheck`。
3. **根因**：QEMU 6.2 CPU hotplug 拓扑触发 tianocore bug 4250，固件按设计主动 `CpuDeadLoop` 挂起（防止 S3 数据丢失/SMM 提权）。不是构建缺陷。
4. **修复**：按源码给出的官方开关加 `-fw_cfg ...X-Cpuhp-Bugcheck-Override,string=yes`，配 `q35,smm=on` + pflash 分离，冷启一次通过到 Shell。

**一手依据**：`PlatformInitLib/Platform.c:42`（宏定义）、`:492`（源码内直接写明 `-fw_cfg name=...,string=yes`）、`:500-533`（bug 说明 + override 分支）、`PlatformPei/Platform.c:245-258`（Q35 DID + TSEG 检查）。

---

## 边界（PASS 不代表，不得越界宣称）

- 本门证明"严格链自编的 OVMF.fd 能在 QEMU 从加电冷启到 UEFI Shell 并执行 EFI 应用"，仅此。
- **cpuhp override 是已知宿主 QEMU 6.2 bug 的绕过**；真机若触发同一 bug 需另行评估，本门不覆盖。
- 未引导 Linux 内核、未验 systemd-boot / GRUB、未验 A/B 回滚、未验 Secure Boot 运行时行为、未验真机固件。
- 14 个 edk2 submodule 本门不逐个验证（沿用 d3-ovmf 构建门结论）。
- `CI 绿 ≠ 严格链绿 ≠ QEMU 冷启绿 ≠ 内核引导绿 ≠ 真机绿`；本门是"QEMU 冷启到 Shell 绿"。
