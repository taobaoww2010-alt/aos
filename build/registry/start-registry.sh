#!/bin/bash
# 启动 AOS 自建快照仓库（zot OCI registry）
#
# 用法（在构建服务器上运行）：./build/registry/start-registry.sh
# 数据目录：DATA，默认 /home/<builder-user>/aos-registry

set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
DATA=${DATA:-$HOME/aos-registry}
ENGINE=${ENGINE:-docker}

mkdir -p "$DATA"

"$ENGINE" rm -f aos-registry >/dev/null 2>&1 || true

"$ENGINE" run -d \
  --name aos-registry \
  --restart unless-stopped \
  -p 5000:5000 \
  -v "$ROOT/build/registry/zot-config.json:/etc/zot/config.json:ro" \
  -v "$DATA:/var/lib/registry" \
  ghcr.io/project-zot/zot:latest

echo "registry listening on :5000, data in $DATA"
