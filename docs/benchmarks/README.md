# Markview Spellcheck & Grammar Engine Benchmarks

This folder documents the full benchmark methodology, reproducible scripts, and verified results across all three generations of Markview's offline English spelling and grammar engine:

1. **Gen 1 — Harper (`harper-core`)**: Markview's original rule-based Rust engine (up through `v53.4`).
2. **Gen 2 — ELECTRA-Small INT8 + Selective Hybrid 1+2 (`v53.5` / `v53.6`)**: First neural replacement pairing `manasrpandya/gec-detector-onnx` with a flat-CSR SymSpell dictionary, QWERTY-weighted edit distance, phonetic matching, 243k English bigrams, and zero-extra-RAM batched ELECTRA reranking.
3. **Gen 3 (Current) — `NeuroEdit-Apex v3`**: Pure-Rust 3-tier mixed-precision Seq2Edit Transformer (`INT4 b32` backbone + `INT8` 5k tag head + `FP32` detection head, transitive-closure 21k vocab) with morphology-guarded SymSpell, batched FP32 detection-head self-verification, 21 homophone confusion sets, and surgical syntactic clause hypotheses — shipped as an optional on-demand GitHub Releases pack (`models-neuroedit-apex-v3`) so the main Markview installer stays small.

Everything in `docs/benchmarks/` is dormant documentation and tooling; it is not compiled into the `markview` binary.

---

## 1. Benchmark Methodology

All engines were evaluated under Markview's actual desktop editor constraints (**CPU-only, 2 threads, `< 100 MiB` peak worker RAM target**, isolated `--spell-worker` subprocess):

| Suite | Size | What It Measures |
| :--- | :--- | :--- |
| **5,000 Real Reddit / Internet Paragraphs** | 5,000 multi-sentence paragraphs (avg **396.8 chars / 73.4 words**; buckets: 2,658 short `220–349`, 1,793 medium `350–599`, 549 long `600+` chars) | Real-world unorganized human prose. Each paragraph is sent as a separate `--spell-worker` request (matching Markview's block editor). Tracks cold load time, `/proc/<pid>/status` `VmRSS` & `VmHWM` (peak RSS), throughput, and p50/mean/p95/p99/max latency. |
| **BEA-2019 W&I+LOCNESS Dev** | 350 full essays (~7,963 labeled error spans) for Detection F0.5; 300 & 500 clean sentence pairs for exact word-span Correction P / R / F0.5 | Standard GEC benchmark on natural, untokenized prose. **F0.5** weights precision 2× over recall so false positives are heavily penalized. |
| **JFLEG Test** | 748 error sentences + 4 human references (exact Napoles et al. 2015 GLEU); plus 400 isolated single-word errors (200 non-word typos + 200 real-word confusions) for suggestion Top-1 / Top-3 ranking | Fluency & end-to-end rewrite quality (GLEU) and right-click suggestion ranking accuracy. |
| **Stress-30** | 30 targeted sentences: 8 OOV typos, 12 homophones & grammar traps (`their/they're/there`, `your/you're`, `affect/effect`, double comparatives, 3rd conditionals), 10 clean sentences (including technical prose like Kubernetes/O(n log n)) | Zero-false-positive discipline on clean technical writing alongside real-world writer traps. |

---

## 2. Generation-by-Generation Comparison

### A. 5,000 Real Reddit Paragraphs — Speed & Memory (2 CPU Cores)

| Engine | Model Disk | Cold Load | Loaded RSS | Peak RSS | Latency p50 / Mean | Latency p95 / Max | Throughput |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Gen 1: Harper (Full: Spell + Grammar)** | 0 MiB (in binary) | 958.2 ms | 163.61 MiB | 340.07 MiB | 18.97 / 22.89 ms | 46.31 / 1,565.2 ms | 43.7 para/s |
| **Gen 1b: Harper (Spelling Only)** | 0 MiB (in binary) | 927.0 ms | 163.20 MiB | 339.40 MiB | 18.60 / 22.50 ms | 45.40 / 1,565.0 ms | 44.5 para/s |
| *Rejected: DeBERTa-v3-xsmall INT8* | 94.7 MiB | 742.0 ms | 249.80 MiB | 322.60 MiB | 27.60 / 32.20 ms | 62.50 / 305.0 ms | 31.0 para/s |
| **Gen 2a: ELECTRA-Small + CSR SymSpell (`v53.5` proto)** | 14.0 MiB | 240.1 ms | 73.94 MiB | 87.08 MiB | 13.77 / 16.83 ms | 35.37 / 516.5 ms | 59.4 para/s |
| **Gen 2b: ELECTRA-Small + Lazy Edit-2 (`v53.5`, 1k run)** | 14.0 MiB | 224.8 ms | 74.25 MiB | **81.60 MiB** | **10.04 / 11.81 ms** | **23.21 / 41.42 ms** | **84.7 para/s** |
| **Gen 2c: ELECTRA-Small + Selective Hybrid 1+2 (`v53.6`, 1k run)** | 18.9 MiB | — | 82.42 MiB | 89.99 MiB | 18.86 / 25.01 ms | 60.83 / 172.99 ms | 39.98 para/s |
| **Gen 3 (Current): `NeuroEdit-Apex v3`** | **67.72 MiB** (66.3 MiB `.tar.gz`) | ~280 ms | ~88 MiB | **97.48 MiB** (native C++ ORT) | 64.73 ms / sent (`200.1 ms` / full Reddit para) | 605.6 / 895.2 ms (full para) | ~5 para/s (debounced 500ms in editor) |

**Per-paragraph latency by size bucket on the 5,000-paragraph Reddit corpus (mean / p95):**
- **Short (220–349 chars, n=2,658):** ELECTRA-small Python ORT **9.7 / 14.0 ms** vs Harper Full **16.6 / 25.5 ms** vs DeBERTa-v3-xsmall **24.2 / 34.4 ms**
- **Medium (350–599 chars, n=1,793):** ELECTRA-small Python ORT **14.5 / 21.3 ms** vs Harper Full **25.6 / 40.0 ms** vs DeBERTa-v3-xsmall **34.2 / 52.3 ms**
- **Long (600+ chars, n=549):** ELECTRA-small Python ORT **25.9 / 40.5 ms** vs Harper Full **44.5 / 68.5 ms** vs DeBERTa-v3-xsmall **64.6 / 119.3 ms**

---

### B. Error Detection & End-to-End Grammar Correction Accuracy

#### 1. Detection Quality (Gen 1 vs. Gen 2 vs. Gen 3)

| Engine | W&I+LOCNESS Detection P | W&I+LOCNESS Detection R | W&I+LOCNESS Detection F0.5 | One-Click Grammar Fixes? |
| :--- | ---: | ---: | ---: | :--- |
| **Gen 1: Harper (Full)** | 48.31% | 18.11% | 36.23 | Rule-based only |
| **Gen 1b: Harper (Spelling Only)** | 51.92% | 9.15% | 26.84 | Spelling only |
| **Gen 2: ELECTRA-Small (`v53.5` Rust, `p >= 0.70`)** | 74.27% | 24.65% | 52.95 | Single-word spelling/rerank only (no structural grammar rewrites) |
| **Gen 2: ELECTRA-Small (`p >= 0.50` Python)** | 58.36% | 44.14% | 54.83 | Detection only |
| **Gen 3 (Current): `NeuroEdit-Apex v3` (Precision)** | **65.24%** (span corr P) | **33.78%** (span corr R) | **62.92** (W&I-300) / **59.62** (W&I-500) | **Full Seq2Edit grammar + spelling + homophones + deletions + insertions** |

#### 2. Suggestion Ranking on 400 Real JFLEG Single-Word Errors (Gen 2 Evaluation)

| Strategy | Non-Word Typos (Top-1 / Top-3) | Real-Word Confusions (Top-1 / Top-3) | Extra Disk | Extra RAM |
| :--- | ---: | ---: | ---: | ---: |
| Plain SymSpell Baseline | 83.5% / 95.0% | 40.5% / 63.0% | 0 MiB | 0 MiB |
| Layer 1 (QWERTY + Phonetic + 243k Bigrams) | **83.5%** / **96.0%** | 54.0% / 69.0% | +4.9 MiB | ~4 MiB |
| **Selective Hybrid 1+2 (`v53.6`)** | **83.5%** / **96.0%** | **54.5%** / **69.5%** | +4.9 MiB | ~4 MiB (0 neural) |
| *Rejected: T5-small INT8 (`gec-corrector-onnx`)* | 69.0% / 69.0% | 53.5% / 53.5% | +92.1 MiB | +168.6 MiB |

#### 3. End-to-End GEC Benchmarks — Sub-100 MiB Architectures (Gen 3 Research & Final Results)

Raw outputs are archived in `docs/benchmarks/results/`:

| Model / Engine | W&I-300 Corr F0.5 | W&I-500 Corr F0.5 | W&I-500 Det F0.5 | JFLEG-748 GLEU | Stress-30 (OOV / Gram / Clean / Tech) |
| :--- | ---: | ---: | ---: | ---: | :--- |
| No-Op Baseline (`wave1_results.json`) | 0.00 | — | 0.00 | 36.07 *(200)* | — |
| SymSpell Only (`wave1_results.json`) | 8.39 | — | 14.39 | 41.04 *(200)* | — |
| Proofbird INT4 (`wave1_results.json`) | 9.72 | — | 16.74 | 38.81 *(200)* | — |
| T5-Tiny INT8 (`final_results.json`) | 25.81 | 25.38 | 36.33 | 48.28 | 7/8 · 7/12 · 5/10 · 0/1 |
| RoBERTa-5k INT4 raw (`final_results.json`) | 41.91 | 48.86 | 59.19 | 55.97 | 4/8 · 7/12 · 9/10 · 1/1 |
| NeuroEdit-100 Final (`final_results.json`) | — | 49.36 | 59.93 | **58.11** | 8/8 · 7/12 · 9/10 · 1/1 |
| NeuroEdit-Apex v1 (`apex_final_results.json`) | 54.43 | 50.47 | 58.50 | 54.98 | 8/8 · 7/12 · 9/10 · 1/1 |
| **NeuroEdit-Apex v3 — Fluency Mode** (`apex_v3_results.json`) | 52.01 | 50.58 | **60.22** | **57.27** | 8/8 · **12/12** · 9/10 · 1/1 |
| **NeuroEdit-Apex v3 — Precision Mode (Shipped in Markview)** | **55.00** | **51.49** | 59.62 | 55.48 | **8/8 · 12/12 · 10/10 · 1/1 (30/30)** |

---

## 3. Why `NeuroEdit-Apex v3` Replaced Harper & ELECTRA-Small

1. **4× lower peak RAM than Harper (`97.5 MiB` vs. `340.1 MiB`)**: Harper's in-memory dictionary and fuzzy matcher ballooned to `340 MiB` over 5,000 messy paragraphs and spiked up to `1.56 s` on unusual strings.
2. **True end-to-end grammar fixes (unlike ELECTRA-Small)**: ELECTRA-Small was a token *detector* — it could underline a grammar mistake in blue, but could only suggest single-word SymSpell/reranked swaps. `NeuroEdit-Apex v3` is a **Seq2Edit Transformer** that handles missing articles, subject-verb agreement, tense shifts, word deletions (e.g. double comparatives like *"more taller"*), 21 homophone confusion sets (*their/they're/there*, *affect/effect*, *your/you're*), and multi-edit sentences in one pass, while scoring **10/10 zero false positives** on clean technical prose.
3. **Zero installer bloat**: Shipped as an optional ~66.3 MiB `.tar.gz` pack on GitHub Releases (`models-neuroedit-apex-v3`), downloaded on demand from **Settings → Writing** with SHA-256 verification and atomic install. Without it, Markview's installer stays tiny and falls back cleanly to system Hunspell.

---

## 4. Files & How to Reproduce

```text
docs/benchmarks/
├── README.md                                  # This report & methodology
├── scripts/
│   ├── bench_5000_paragraphs.py               # 5,000-paragraph Reddit corpus builder & --spell-worker harness
│   ├── eval_gec.py                            # W&I+LOCNESS exact word-span F0.5, JFLEG 4-ref GLEU, Stress-30
│   ├── build_apex_model.py                    # 21k transitive-closure vocab pruning + 3-tier INT4/INT8/FP32 ONNX export
│   └── run_apex_v3.py                         # Python reference evaluator for NeuroEdit-Apex v3 (Precision & Fluency)
└── results/
    ├── reddit_5000_generations_summary.json   # Consolidated Gen 1 / Gen 2 / Gen 3 comparison
    ├── wave1_results.json                     # Early baseline sweep (NoOp, SymSpell, Proofbird, T5-Tiny, RoBERTa-5k)
    ├── final_results.json                     # NeuroEdit-100 vs RoBERTa-5k INT4 vs T5-Tiny INT8
    ├── apex_final_results.json                # NeuroEdit-Apex v1 (Precision)
    ├── apex_balanced_results.json             # NeuroEdit-Apex v1 (Balanced)
    └── apex_v3_results.json                   # NeuroEdit-Apex v3 (Precision & Fluency + full Stress-30 outputs)
```

### Reproduce the 5,000-Paragraph Worker Benchmark

```bash
# 1. Build Markview in release mode
cargo build --release -p markview

# 2. Generate the 5,000 real Reddit paragraphs corpus (requires: pip install datasets)
python3 docs/benchmarks/scripts/bench_5000_paragraphs.py \
  --build-corpus ./data/internet_5000_paragraphs.jsonl \
  --limit 5000

# 3. Run Markview's --spell-worker across all 5,000 paragraphs (2 CPU threads)
python3 docs/benchmarks/scripts/bench_5000_paragraphs.py \
  --binary ./target/release/markview \
  --corpus ./data/internet_5000_paragraphs.jsonl \
  --limit 5000 \
  --threads 2 \
  --out ./results/markview_5000_run.json
```

### Reproduce the `NeuroEdit-Apex v3` GEC Benchmarks

```bash
# Optional: rebuild the 67.72 MiB 3-tier INT4/INT8/FP32 ONNX model from Hugging Face
pip install onnx onnxruntime transformers torch
python3 docs/benchmarks/scripts/build_apex_model.py

# Run W&I+LOCNESS (300 & 500), JFLEG-748 GLEU, Stress-30, and Reddit latency
python3 docs/benchmarks/scripts/run_apex_v3.py
```
