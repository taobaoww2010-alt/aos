#!/usr/bin/env bash
# 构建期一次性下载并校验严格链 pinned GGUF，落 provenance.json；运行期零联网。
#
# 纪律：
#   * 只从 pins.env 读取 HF repo / commit / 文件名 / 预期 SHA256 / 字节数，禁止手写散落值
#   * SHA256 或字节数不符立即 fail-closed（删除坏文件，绝不产出伪证据）
#   * 构建机若无法直连 huggingface.co，可经 AOS_MODEL_LOCAL_FILE 传入已核实来源的文件，
#     provenance.json 会如实记录 retrieval_method=local-file 与原始来源 URL/commit
#
# 用法：
#   MODEL_VARIANT=default|fallback \
#   OUT_DIR=/glibc-lab/work/strict-inference/model-cache \
#   ./fetch-strict-model.sh
set -euo pipefail

SCRIPT_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
# shellcheck source=strict-inference/pins.env
source "$SCRIPT_DIR/strict-inference/pins.env"

MODEL_VARIANT=${MODEL_VARIANT:-default}
OUT_DIR=${OUT_DIR:-/tmp/aos-strict-model-cache}
AOS_MODEL_LOCAL_FILE=${AOS_MODEL_LOCAL_FILE:-}
MODEL_SOURCE_URL=${MODEL_SOURCE_URL:-}
CURL_CONNECT_TIMEOUT=${CURL_CONNECT_TIMEOUT:-20}

case "$MODEL_VARIANT" in
  default)
    MODEL_ID=$MODEL_DEFAULT_ID
    HF_REPO=$MODEL_HF_REPO
    HF_COMMIT=$MODEL_HF_COMMIT
    MODEL_FILE=$MODEL_FILE
    EXPECT_SHA=$MODEL_SHA256
    EXPECT_BYTES=$MODEL_BYTES
    LICENSE=$MODEL_LICENSE
    QUANT=$MODEL_QUANT
    BASE_MODEL=$MODEL_BASE_MODEL
    ;;
  fallback)
    MODEL_ID=$MODEL_FALLBACK_ID
    HF_REPO=$MODEL_FALLBACK_HF_REPO
    HF_COMMIT=$MODEL_FALLBACK_HF_COMMIT
    MODEL_FILE=$MODEL_FALLBACK_FILE
    EXPECT_SHA=$MODEL_FALLBACK_SHA256
    EXPECT_BYTES=$MODEL_FALLBACK_BYTES
    LICENSE=$MODEL_FALLBACK_LICENSE
    QUANT=$MODEL_FALLBACK_QUANT
    BASE_MODEL=${MODEL_FALLBACK_BASE_MODEL:-HuggingFaceTB/SmolLM2-135M-Instruct}
    ;;
  *)
    echo "FETCH_MODEL_FAIL: unknown MODEL_VARIANT=$MODEL_VARIANT" >&2
    exit 1
    ;;
esac

die(){ echo "FETCH_MODEL_FAIL: $*" >&2; exit 1; }
ok(){ echo "FETCH_MODEL_OK: $*"; }

SOURCE_URL=${MODEL_SOURCE_URL:-https://huggingface.co/${HF_REPO}/resolve/${HF_COMMIT}/${MODEL_FILE}}
mkdir -p "$OUT_DIR"
DEST="$OUT_DIR/$MODEL_FILE"
PROVENANCE="$OUT_DIR/provenance.json"

verify_file(){
  local path=$1 sha size
  [ -f "$path" ] || die "model file missing: $path"
  sha=$(sha256sum "$path" | awk '{print $1}')
  size=$(stat -c %s "$path" 2>/dev/null || stat -f %z "$path")
  [ "$sha" = "$EXPECT_SHA" ] || die "SHA256 mismatch: got $sha expected $EXPECT_SHA"
  [ "$size" = "$EXPECT_BYTES" ] || die "bytes mismatch: got $size expected $EXPECT_BYTES"
  echo "$sha $size"
}

write_provenance(){
  local method=$1 sha=$2 size=$3
  python3 - "$PROVENANCE" "$MODEL_ID" "$HF_REPO" "$BASE_MODEL" "$HF_COMMIT" \
    "$MODEL_FILE" "$SOURCE_URL" "$sha" "$size" "$LICENSE" "$QUANT" "$method" \
    "$LLAMA_COMMIT" "$GCC_VERSION" <<'PY'
import json, sys, datetime
(path, model_id, hf_repo, base_model, hf_commit, model_file, source_url,
 sha, size, license_, quant, method, llama_commit, gcc_version) = sys.argv[1:15]
doc = {
    "schema": 1,
    "model_id": model_id,
    "hf_repo": hf_repo,
    "base_model": base_model,
    "hf_commit": hf_commit,
    "file": model_file,
    "source_url": source_url,
    "bytes": int(size),
    "sha256": sha,
    "sha256_verified": True,
    "license": license_,
    "quant": quant,
    "retrieval_method": method,
    "llama_commit": llama_commit,
    "toolchain_gcc_version": gcc_version,
    "downloaded_at_utc": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    "runtime_network_required": False,
}
with open(path, "w", encoding="utf-8") as f:
    json.dump(doc, f, ensure_ascii=False, indent=2)
    f.write("\n")
PY
}

method=""
if [ -n "$AOS_MODEL_LOCAL_FILE" ]; then
  [ -f "$AOS_MODEL_LOCAL_FILE" ] || die "AOS_MODEL_LOCAL_FILE not found: $AOS_MODEL_LOCAL_FILE"
  method="local-file"
  if [ "$(readlink -f "$AOS_MODEL_LOCAL_FILE" 2>/dev/null || true)" != "$(readlink -f "$DEST" 2>/dev/null || true)" ]; then
    cp -f "$AOS_MODEL_LOCAL_FILE" "$DEST.tmp"
    mv -f "$DEST.tmp" "$DEST"
  fi
else
  if [ -f "$DEST" ]; then
    if sha=$(verify_file "$DEST" 2>/dev/null); then
      method="cache-hit-verified"
    else
      echo "FETCH_MODEL_WARN: cached file mismatch, redownloading" >&2
      rm -f "$DEST"
    fi
  fi
  if [ -z "$method" ]; then
    echo "FETCH_MODEL: downloading $SOURCE_URL"
    curl -fL --retry 3 --connect-timeout "$CURL_CONNECT_TIMEOUT" \
      -o "$DEST.tmp" "$SOURCE_URL" || die "curl failed for $SOURCE_URL"
    mv -f "$DEST.tmp" "$DEST"
    method="hf-resolve-pinned-commit"
  fi
fi

read -r sha size < <(verify_file "$DEST")
write_provenance "$method" "$sha" "$size"
ok "variant=$MODEL_VARIANT id=$MODEL_ID file=$DEST bytes=$size sha256=$sha"
cat "$PROVENANCE"
