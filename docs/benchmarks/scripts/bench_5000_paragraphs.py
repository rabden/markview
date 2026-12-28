#!/usr/bin/env python3
"""Standalone 5,000-paragraph internet/Reddit benchmark harness for Markview.

Measures cold load time, idle/loaded/peak RSS (/proc/<pid>/status VmRSS/VmHWM),
throughput, and per-paragraph latency (p50, mean, p95, p99, max, plus size
buckets: short 220-349, medium 350-599, long 600+ chars) by driving Markview's
exact `--spell-worker` subprocess over newline-delimited JSON IPC — one
paragraph per request, mirroring Markview's block editor.

Usage:
  # 1. Build a 5,000-paragraph real Reddit corpus from Hugging Face:
  python3 docs/benchmarks/scripts/bench_5000_paragraphs.py --build-corpus ./data/internet_5000_paragraphs.jsonl

  # 2. Benchmark Markview's `--spell-worker` binary against all 5,000 paragraphs:
  python3 docs/benchmarks/scripts/bench_5000_paragraphs.py \
      --binary ./target/release/markview \
      --corpus ./data/internet_5000_paragraphs.jsonl \
      --limit 5000 \
      --out ./results/markview_5000_run.json
"""

import argparse
import json
import os
import statistics
import subprocess
import time
from pathlib import Path
from typing import Dict, List, Optional, Tuple


def read_proc_rss_mib(pid: int) -> Tuple[float, float]:
    """Return (VmRSS_MiB, VmHWM_MiB) from Linux /proc/<pid>/status."""
    rss_kb = 0.0
    hwm_kb = 0.0
    try:
        with open(f"/proc/{pid}/status", encoding="utf-8") as f:
            for line in f:
                if line.startswith("VmRSS:"):
                    rss_kb = float(line.split()[1])
                elif line.startswith("VmHWM:"):
                    hwm_kb = float(line.split()[1])
    except OSError:
        pass
    return rss_kb / 1024.0, hwm_kb / 1024.0


def percentile(sorted_vals: List[float], p: float) -> float:
    if not sorted_vals:
        return 0.0
    idx = min(len(sorted_vals) - 1, max(0, int(round((p / 100.0) * (len(sorted_vals) - 1)))))
    return sorted_vals[idx]


def summarize_latencies(ms_list: List[float]) -> Dict[str, float]:
    if not ms_list:
        return {"n": 0, "p50_ms": 0.0, "mean_ms": 0.0, "p95_ms": 0.0, "p99_ms": 0.0, "max_ms": 0.0}
    s = sorted(ms_list)
    return {
        "n": len(s),
        "p50_ms": round(percentile(s, 50), 2),
        "mean_ms": round(statistics.fmean(s), 2),
        "p95_ms": round(percentile(s, 95), 2),
        "p99_ms": round(percentile(s, 99), 2),
        "max_ms": round(s[-1], 2),
    }


def build_reddit_corpus(out_path: Path, count: int = 5000, min_chars: int = 220, max_chars: int = 1600) -> None:
    """Stream real human-written multi-sentence Reddit paragraphs into JSONL."""
    try:
        from datasets import load_dataset
    except ImportError as exc:
        raise SystemExit("Install Hugging Face datasets first: pip install datasets") from exc

    out_path.parent.mkdir(parents=True, exist_ok=True)
    ds = load_dataset("webis/tldr-17", split="train", streaming=True)
    written = 0
    seen = set()

    with out_path.open("w", encoding="utf-8") as out:
        for row in ds:
            body = (row.get("content") or row.get("body") or "").strip()
            for para in body.split("\n\n"):
                para = " ".join(para.split())
                if not (min_chars <= len(para) <= max_chars):
                    continue
                if para.count(".") + para.count("!") + para.count("?") < 2:
                    continue
                if "http://" in para or "https://" in para:
                    continue
                key = para[:80]
                if key in seen:
                    continue
                seen.add(key)
                out.write(json.dumps({"id": written, "text": para}, ensure_ascii=False) + "\n")
                written += 1
                if written >= count:
                    print(f"Wrote {written} paragraphs to {out_path}")
                    return
    print(f"Wrote {written} paragraphs to {out_path}")


def load_corpus(path: Path, limit: Optional[int] = None) -> List[str]:
    texts: List[str] = []
    with path.open(encoding="utf-8") as f:
        for line in f:
            obj = json.loads(line)
            txt = obj["text"] if isinstance(obj, dict) else str(obj)
            texts.append(txt)
            if limit and len(texts) >= limit:
                break
    return texts


def bench_worker(
    binary: Path,
    paragraphs: List[str],
    language: str = "en-US",
    grammar: bool = True,
    threads: int = 2,
) -> Dict:
    env = os.environ.copy()
    env["OMP_NUM_THREADS"] = str(threads)

    proc = subprocess.Popen(
        [str(binary), "--spell-worker"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        text=True,
        bufsize=1,
        env=env,
    )
    assert proc.stdin is not None and proc.stdout is not None

    time.sleep(0.05)
    idle_rss, _ = read_proc_rss_mib(proc.pid)

    def send_check(text: str) -> Tuple[float, List[dict]]:
        req = {
            "Check": {
                "options": {"language": language, "grammar": grammar},
                "text": text,
                "skip": [],
            }
        }
        t0 = time.perf_counter()
        proc.stdin.write(json.dumps(req) + "\n")
        proc.stdin.flush()
        while True:
            line = proc.stdout.readline()
            if not line:
                raise RuntimeError("markview --spell-worker exited unexpectedly")
            line = line.strip()
            if not line.startswith("{"):
                # Guard against stray library stdout prints (e.g. legacy harper-core).
                continue
            resp = json.loads(line)
            dt_ms = (time.perf_counter() - t0) * 1000.0
            return dt_ms, resp.get("Issues", [])

    # Cold load measurement on first paragraph
    cold_ms, _ = send_check("This is a quick warm-up sentence to measure cold model load.")
    loaded_rss, peak_rss = read_proc_rss_mib(proc.pid)

    lat_all: List[float] = []
    buckets: Dict[str, List[float]] = {"short_220_349": [], "medium_350_599": [], "long_600_plus": []}
    total_issues = 0
    flagged_paras = 0

    wall_start = time.perf_counter()
    for i, para in enumerate(paragraphs):
        dt_ms, issues = send_check(para)
        lat_all.append(dt_ms)
        n_chars = len(para)
        if n_chars < 350:
            buckets["short_220_349"].append(dt_ms)
        elif n_chars < 600:
            buckets["medium_350_599"].append(dt_ms)
        else:
            buckets["long_600_plus"].append(dt_ms)
        total_issues += len(issues)
        if issues:
            flagged_paras += 1
        if (i + 1) % 250 == 0:
            _, hwm = read_proc_rss_mib(proc.pid)
            peak_rss = max(peak_rss, hwm)
    wall_s = time.perf_counter() - wall_start

    final_rss, final_hwm = read_proc_rss_mib(proc.pid)
    peak_rss = max(peak_rss, final_hwm)

    try:
        proc.stdin.write(json.dumps("Shutdown") + "\n")
        proc.stdin.flush()
        proc.wait(timeout=5)
    except Exception:
        proc.kill()

    avg_chars = statistics.fmean(len(p) for p in paragraphs) if paragraphs else 0.0
    avg_words = statistics.fmean(len(p.split()) for p in paragraphs) if paragraphs else 0.0

    return {
        "binary": str(binary),
        "language": language,
        "grammar": grammar,
        "threads": threads,
        "paragraphs": len(paragraphs),
        "avg_chars": round(avg_chars, 1),
        "avg_words": round(avg_words, 1),
        "cold_load_ms": round(cold_ms, 1),
        "idle_rss_mib": round(idle_rss, 2),
        "loaded_rss_mib": round(loaded_rss, 2),
        "final_rss_mib": round(final_rss, 2),
        "peak_rss_mib": round(peak_rss, 2),
        "wall_s": round(wall_s, 2),
        "throughput_para_per_s": round(len(paragraphs) / wall_s, 2) if wall_s > 0 else 0.0,
        "flagged_paragraphs": flagged_paras,
        "flagged_rate_pct": round(100.0 * flagged_paras / max(1, len(paragraphs)), 2),
        "total_issues": total_issues,
        "latency_all": summarize_latencies(lat_all),
        "latency_by_size": {k: summarize_latencies(v) for k, v in buckets.items()},
    }


def main() -> None:
    ap = argparse.ArgumentParser(description="Markview 5,000-paragraph spell-worker benchmark")
    ap.add_argument("--build-corpus", type=Path, help="Build a 5,000-paragraph Reddit JSONL corpus at this path")
    ap.add_argument("--binary", type=Path, help="Path to markview binary (supports --spell-worker)")
    ap.add_argument("--corpus", type=Path, help="Path to paragraph JSONL corpus")
    ap.add_argument("--limit", type=int, default=5000, help="Number of paragraphs to evaluate")
    ap.add_argument("--language", default="en-US", help="Language code (default: en-US)")
    ap.add_argument("--no-grammar", action="store_true", help="Disable grammar checking (spelling only)")
    ap.add_argument("--threads", type=int, default=2, help="OMP_NUM_THREADS for worker")
    ap.add_argument("--out", type=Path, help="Optional JSON output path")
    args = ap.parse_args()

    if args.build_corpus:
        build_reddit_corpus(args.build_corpus, count=args.limit)
        if not args.binary:
            return

    if not args.binary or not args.corpus:
        ap.error("Provide --binary and --corpus (or --build-corpus)")

    paragraphs = load_corpus(args.corpus, limit=args.limit)
    res = bench_worker(
        binary=args.binary,
        paragraphs=paragraphs,
        language=args.language,
        grammar=not args.no_grammar,
        threads=args.threads,
    )
    print(json.dumps(res, indent=2))
    if args.out:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(json.dumps(res, indent=2) + "\n", encoding="utf-8")
        print(f"Saved results to {args.out}")


if __name__ == "__main__":
    main()
