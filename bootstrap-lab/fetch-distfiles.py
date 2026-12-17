#!/usr/bin/env python3
"""
Resumable, parallel, checksum-verified distfiles fetcher for live-bootstrap.
Runs on the build VM inside the live-bootstrap source tree.

Strategy per file (first candidate that downloads AND matches sha256 wins):
  1. TUNA-rewritten URL (fast domestic mirror) for gnu/kernel/python sources
  2. original manifest URL (if plain http(s))
  3. flat fallback mirror (samuelt.me / stikonas) by filename  <- has all 312 files

Parallel with a thread pool so slow per-connection overseas links aggregate.
Idempotent: files already present with correct sha256 are skipped -> crash-safe resume.
"""
import argparse, hashlib, os, subprocess, sys, threading, urllib.request, socket
from concurrent.futures import ThreadPoolExecutor, as_completed

TUNA = "https://mirrors.tuna.tsinghua.edu.cn"
FLAT_MIRRORS = [
    "https://samuelt.me/pub/live-bootstrap",
    "https://live-bootstrap.stikonas.eu",
]

def tuna_rewrite(url):
    """Return a TUNA URL if this source is mirrored by TUNA, else None."""
    # gnu
    for pre in ("https://mirrors.kernel.org/gnu/", "https://ftp.gnu.org/gnu/",
                "https://mirrors.edge.kernel.org/gnu/"):
        if url.startswith(pre):
            return TUNA + "/gnu/" + url[len(pre):]
    # linux kernel
    for pre in ("https://mirrors.kernel.org/pub/linux/kernel/",
                "https://cdn.kernel.org/pub/linux/kernel/",
                "https://mirrors.edge.kernel.org/pub/linux/kernel/"):
        if url.startswith(pre):
            return TUNA + "/kernel/" + url[len(pre):]
    # python
    if "python.org/ftp/python/" in url:
        return TUNA + "/python/" + url.split("/ftp/python/", 1)[1]
    return None

def manifest():
    """Return list of dicts {fname, sha256, urls:[...]} deduped by fname."""
    out = subprocess.run([sys.executable, "source_manifest.py"],
                         capture_output=True, text=True, check=True).stdout
    by = {}
    for line in out.splitlines():
        p = line.split()
        if len(p) < 4:
            continue
        sha, _dir, url, fname = p[0], p[1], p[2], p[-1]
        d = by.setdefault(fname, {"fname": fname, "sha256": sha, "urls": []})
        if url not in d["urls"]:
            d["urls"].append(url)
    return list(by.values())

def candidates(entry):
    c = []
    for u in entry["urls"]:
        t = tuna_rewrite(u)
        if t:
            c.append(t)
    for u in entry["urls"]:
        if u.startswith("http://") or u.startswith("https://"):
            c.append(u)
    for m in FLAT_MIRRORS:
        c.append(f"{m}/{entry['fname']}")
    # dedupe preserve order
    seen, out = set(), []
    for u in c:
        if u not in seen:
            seen.add(u); out.append(u)
    return out

def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()

def try_download(url, dest, timeout=120):
    tmp = dest + ".part"
    req = urllib.request.Request(url, headers={"User-Agent": "aos-bootstrap-fetch"})
    with urllib.request.urlopen(req, timeout=timeout) as r, open(tmp, "wb") as f:
        while True:
            b = r.read(1 << 20)
            if not b:
                break
            f.write(b)
    os.replace(tmp, dest)

def fetch_one(entry, distfiles, log):
    dest = os.path.join(distfiles, entry["fname"])
    if os.path.exists(dest) and sha256_file(dest) == entry["sha256"]:
        return (entry["fname"], "skip")
    for url in candidates(entry):
        try:
            try_download(url, dest)
            if sha256_file(dest) == entry["sha256"]:
                return (entry["fname"], f"ok<-{url.split('/')[2]}")
            else:
                log.append(f"[BADSUM] {entry['fname']} from {url}")
        except Exception as e:
            log.append(f"[FAIL] {entry['fname']} {url.split('/')[2]}: {e}")
    return (entry["fname"], "MISSING")

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--distfiles", required=True)
    ap.add_argument("--workers", type=int, default=20)
    args = ap.parse_args()
    os.makedirs(args.distfiles, exist_ok=True)
    entries = manifest()
    total = len(entries)
    print(f"manifest files: {total} -> {args.distfiles} (workers={args.workers})", flush=True)
    lock = threading.Lock(); log = []; done = 0; fail = []
    with ThreadPoolExecutor(max_workers=args.workers) as ex:
        futs = {ex.submit(fetch_one, e, args.distfiles, log): e for e in entries}
        for fut in as_completed(futs):
            name, st = fut.result()
            with lock:
                done += 1
                if st == "MISSING":
                    fail.append(name)
                print(f"[{done}/{total}] {name}: {st}", flush=True)
    if log:
        print("--- download notes ---"); [print(x) for x in log[-40:]]
    if fail:
        print(f"FAILED {len(fail)}: {fail[:20]}")
        sys.exit(1)
    print("ALL DISTFILES OK")

if __name__ == "__main__":
    main()
