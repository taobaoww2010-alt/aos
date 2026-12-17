#!/usr/bin/env bash
# Task #6 P1: live-bootstrap 端到端实跑（严格路线）。
#
# 信任边界（务必先读 bootstrap-lab/README.md）：
#   - 链头是 256B hex0 可打印文本种子；chroot 模式用它重建的
#     hex0-seed / kaem-optional-seed（ELF32，sha256 逐字节对齐 stage0 answer）。
#   - 全程不调用宿主 gcc/binutils/make；每个工具由前一阶段自举出的工具编译。
#   - 固件层（FSP/ME/微码）是硬件信任根，不在本脚本范围，见 Task #9。
#
# 在构建 VM 上运行：  bash bootstrap-lab/run-p1.sh
# 前置：VM 已装 python3 / curl / chroot / sudo(NOPASSWD)，/dev/kvm 非必需（chroot 模式）。
set -euo pipefail

VM_USER=${VM_USER:-ubuntu}
LAB_DIR=/home/${VM_USER}/aos-bootstrap
LB_DIR=${LAB_DIR}/live-bootstrap
DIST=${LB_DIR}/distfiles
CORES=${CORES:-8}
MIRROR=${MIRROR:-https://live-bootstrap.stikonas.eu}

echo "== [1/4] 准备 live-bootstrap 源码树 =="
if [ ! -d "${LB_DIR}/steps" ]; then
  echo "缺少 ${LB_DIR}，请先解压 live-bootstrap tarball 到该目录" >&2
  exit 1
fi
# seed/stage0-posix 子模块：tarball 里为空时用已验证的 stage0-posix 填充。
if [ ! -f "${LB_DIR}/seed/stage0-posix/bootstrap-seeds/POSIX/x86/kaem-optional-seed" ]; then
  echo "seed/stage0-posix 不完整，从 ${LAB_DIR}/stage0-posix 填充"
  rm -rf "${LB_DIR}/seed/stage0-posix"
  cp -r "${LAB_DIR}/stage0-posix" "${LB_DIR}/seed/stage0-posix"
fi

echo "== [2/4] 下载全部 distfiles（并行、断点续跑、sha256 校验） =="
cd "${LB_DIR}"
python3 -u "${LAB_DIR}/fetch-distfiles.py" --distfiles "${DIST}" --workers 16

echo "== [3/4] 独立复核 manifest 全部校验和 =="
python3 source_manifest.py 2>/dev/null \
  | awk '{print $1"  distfiles/"$4}' | sort -u > /tmp/lb.sha256
N=$(wc -l < /tmp/lb.sha256)
sha256sum -c /tmp/lb.sha256 2>&1 | grep FAILED && {
  echo "校验失败，中止" >&2; exit 1;
} || true
echo "  ${N} 个 distfiles 校验通过"

echo "== [4/4] chroot 端到端自举 =="
rm -rf target && mkdir -p target
echo "START=$(date -u +%FT%TZ)" | tee "${LAB_DIR}/p1-start.txt"
set +e
(time python3 rootfs.py -c --external-sources -t target \
      --cores "${CORES}" -m "${MIRROR}") > "${LAB_DIR}/p1-run.log" 2>&1
RC=$?
set -e
echo "P1_EXIT=${RC}" | tee -a "${LAB_DIR}/p1-run.log"
echo "END=$(date -u +%FT%TZ)" | tee -a "${LAB_DIR}/p1-run.log"

echo "== 产物哈希清单 =="
{
  echo "# AOS Task #6 P1 产物 sha256 — $(date -u +%FT%TZ)"
  echo "# 源码树: ${LB_DIR}/target"
  find target/external -maxdepth 2 -type f \( -name 'gcc' -o -name '*.tar.*' \) 2>/dev/null | head -50 \
    | xargs -r sha256sum
  if [ -f target/external/distfiles/sha256sums ]; then
    cat target/external/distfiles/sha256sums
  fi
} | tee "${LAB_DIR}/p1-artifacts.sha256"

tail -20 "${LAB_DIR}/p1-run.log"
exit "${RC}"
