#!/bin/sh
# 可复现地下载、校验、配置、编译 linux-6.18.67。
#
# 用法：build-kernel.sh
# 可调环境变量：
#   VERSION=6.18.67  JOBS=10  WORK=$HOME/kernel-build
#
# 产物：$WORK/src/linux-<VERSION>/arch/x86/boot/bzImage 与各 .ko 模块
set -eu

VERSION=${VERSION:-6.18.67}
JOBS=${JOBS:-10}
WORK=${WORK:-$HOME/kernel-build}
SRC_DIR=$WORK/src
TARBALL=linux-$VERSION.tar.xz
TREE=$SRC_DIR/linux-$VERSION
TUNA=https://mirrors.tuna.tsinghua.edu.cn/kernel/v6.x
KORG=https://cdn.kernel.org/pub/linux/kernel/v6.x
HERE=$(cd "$(dirname "$0")" && pwd)

mkdir -p "$SRC_DIR"
cd "$SRC_DIR"

# 1) 下载（优先 TUNA 镜像，失败回退 kernel.org）
if [ ! -f "$TARBALL" ]; then
    echo "[1/6] 下载 $TARBALL"
    curl -fL --retry 3 -o "$TARBALL" "$TUNA/$TARBALL" ||
        curl -fL --retry 3 -o "$TARBALL" "$KORG/$TARBALL"
else
    echo "[1/6] 复用已下载的 $TARBALL"
fi

# 2) sha256 校验（有官方清单则比对，没有则如实告警）
echo "[2/6] 校验 sha256"
LOCAL_SHA=$(sha256sum "$TARBALL" | cut -d' ' -f1)
echo "      本地 sha256 = $LOCAL_SHA"
if curl -fsSL -o "$SRC_DIR/sha256sums.asc" "$KORG/sha256sums.asc"; then
    OFFICIAL=$(awk -v t="$TARBALL" '$2 == t { print $1 }' "$SRC_DIR/sha256sums.asc" | head -n 1)
    if [ -n "$OFFICIAL" ]; then
        if [ "$OFFICIAL" != "$LOCAL_SHA" ]; then
            echo "sha256 与 kernel.org 公布值不一致：$OFFICIAL" >&2
            exit 1
        fi
        echo "      sha256 与 kernel.org 公布值一致"
    else
        echo "      警告：官方清单未包含 $TARBALL，未做官方比对（仅记录本地 sha256）"
    fi
else
    echo "      警告：无法获取 sha256sums.asc，未做官方比对（仅记录本地 sha256）"
fi

# 3) 解压
if [ ! -d "$TREE" ]; then
    echo "[3/6] 解压 $TARBALL"
    tar -xJf "$TARBALL"
else
    echo "[3/6] 复用已解压的 $TREE"
fi

# 4) 生成 .config
echo "[4/6] 生成 .config"
"$HERE/gen-config.sh" "$TREE"

# 5) 编译
echo "[5/6] 编译 make -j$JOBS bzImage modules"
cd "$TREE"
START=$(date +%s)
make -j"$JOBS" bzImage modules
END=$(date +%s)
ELAPSED=$((END - START))

# 6) 断言
echo "[6/6] 断言关键配置"
"$HERE/verify-config.sh" "$TREE/.config"

# 摘要
echo "----------------------------------------"
echo "编译完成：$((ELAPSED / 60)) 分 $((ELAPSED % 60)) 秒（make -j$JOBS）"
echo "内核镜像：$(ls -lh arch/x86/boot/bzImage | awk '{print $5}')  $TREE/arch/x86/boot/bzImage"
echo "模块数量：$(find "$TREE" -name '*.ko' | wc -l) 个"
echo "源码树占用：$(du -sh "$TREE" | cut -f1)"
echo ".config 行数：$(wc -l < .config)"
