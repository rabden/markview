"""Unified GEC Benchmark Harness:
- BEA-2019 W&I+LOCNESS Dev (exact word-span Correction P/R/F0.5 + Detection F0.5)
- JFLEG Test (exact 4-reference GLEU, Napoles et al. 2015)
- OOV Spelling + Grammar + Clean-Negative Stress Test
"""
import collections
import difflib
import json
import math
import random
import re
import sys
import time
from typing import Callable, Dict, List, Tuple

TOKEN_RE = re.compile(r"\w+(?:'\w+)?|[^\w\s]")


def tokenize(s: str) -> List[str]:
    return TOKEN_RE.findall(s.replace("’", "'").replace("“", '"').replace("”", '"'))


def extract_edits(src_toks: List[str], tgt_toks: List[str]) -> List[Tuple[int, int, str]]:
    edits = []
    for op, i1, i2, j1, j2 in difflib.SequenceMatcher(a=src_toks, b=tgt_toks, autojunk=False).get_opcodes():
        if op == "equal":
            continue
        edits.append((i1, i2, " ".join(tgt_toks[j1:j2])))
    return edits


def apply_char_edits(text: str, edits: dict) -> str:
    starts = edits["start"]
    ends = edits["end"]
    texts = edits["text"]
    triples = sorted(zip(starts, ends, texts), key=lambda x: (x[0], x[1]), reverse=True)
    out = text
    for s, e, rep in triples:
        out = out[:s] + (rep or "") + out[e:]
    return out


def load_wi_locness_sentences(
    path: str = "./data/wi_locness_val.jsonl",
    max_sents: int = 350,
) -> List[Tuple[str, str]]:
    """Extract clean sentence pairs (src, gold) from wi_locness_val.jsonl preserving exact char edits."""
    pairs: List[Tuple[str, str]] = []
    sent_split_re = re.compile(r"(?<=[.!?])\s+(?=[A-Z\"'])")
    with open(path, encoding="utf-8") as f:
        for line in f:
            obj = json.loads(line)
            text = obj["text"]
            edits = obj["edits"]
            starts, ends, reps = edits["start"], edits["end"], edits["text"]
            # Find sentence boundaries
            boundaries = [0]
            for m in sent_split_re.finditer(text):
                boundaries.append(m.end())
            boundaries.append(len(text))
            for k in range(len(boundaries) - 1):
                s0, s1 = boundaries[k], boundaries[k + 1]
                sent = text[s0:s1].strip()
                if not (25 <= len(sent) <= 220):
                    continue
                # Find true start offset after lstrip
                lead = len(text[s0:s1]) - len(text[s0:s1].lstrip())
                real_s0 = s0 + lead
                real_s1 = real_s0 + len(sent)
                # Collect edits strictly inside [real_s0, real_s1]
                sub_s, sub_e, sub_r = [], [], []
                ok = True
                for es, ee, er in zip(starts, ends, reps):
                    if real_s0 <= es and ee <= real_s1:
                        sub_s.append(es - real_s0)
                        sub_e.append(ee - real_s0)
                        sub_r.append(er)
                    elif (es < real_s0 < ee) or (es < real_s1 < ee):
                        ok = False
                        break
                if not ok:
                    continue
                gold = apply_char_edits(sent, {"start": sub_s, "end": sub_e, "text": sub_r})
                pairs.append((sent, gold))
                if len(pairs) >= max_sents:
                    return pairs
    return pairs


def eval_f05(pairs: List[Tuple[str, str]], fn: Callable[[str], str]) -> Dict[str, float]:
    tp = fp = fn_cnt = 0
    det_tp = det_fp = det_fn = 0
    t0 = time.perf_counter()
    times = []
    for src, gold in pairs:
        ts = time.perf_counter()
        hyp = fn(src)
        times.append((time.perf_counter() - ts) * 1000.0)
        s_tok = tokenize(src)
        g_tok = tokenize(gold)
        h_tok = tokenize(hyp)
        g_edits = set(extract_edits(s_tok, g_tok))
        h_edits = set(extract_edits(s_tok, h_tok))
        tp += len(g_edits & h_edits)
        fp += len(h_edits - g_edits)
        fn_cnt += len(g_edits - h_edits)

        g_spans = {(a, b) for a, b, _ in g_edits}
        h_spans = {(a, b) for a, b, _ in h_edits}
        det_tp += len(g_spans & h_spans)
        det_fp += len(h_spans - g_spans)
        det_fn += len(g_spans - h_spans)

    p = tp / (tp + fp) if (tp + fp) else 0.0
    r = tp / (tp + fn_cnt) if (tp + fn_cnt) else 0.0
    f05 = 1.25 * p * r / (0.25 * p + r) if (0.25 * p + r) else 0.0
    dp = det_tp / (det_tp + det_fp) if (det_tp + det_fp) else 0.0
    dr = det_tp / (det_tp + det_fn) if (det_tp + det_fn) else 0.0
    df05 = 1.25 * dp * dr / (0.25 * dp + dr) if (0.25 * dp + dr) else 0.0
    times.sort()
    return {
        "n": len(pairs),
        "tp": tp, "fp": fp, "fn": fn_cnt,
        "P": round(p * 100, 2),
        "R": round(r * 100, 2),
        "F0.5": round(f05 * 100, 2),
        "Det_F0.5": round(df05 * 100, 2),
        "p50_ms": round(times[len(times) // 2], 2),
        "p95_ms": round(times[int(len(times) * 0.95)], 2),
        "total_s": round(time.perf_counter() - t0, 2),
    }


def _ngrams(toks: List[str], n: int) -> collections.Counter:
    return collections.Counter(tuple(toks[i : i + n]) for i in range(len(toks) - n + 1))


def compute_gleu(
    srcs: List[str], hyps: List[str], refs_list: List[List[str]], num_iters: int = 200, seed: int = 42
) -> float:
    """Standard JFLEG GLEU (Napoles et al. 2015)."""
    rng = random.Random(seed)
    src_toks = [tokenize(s.lower()) for s in srcs]
    hyp_toks = [tokenize(h.lower()) for h in hyps]
    ref_toks = [[tokenize(r.lower()) for r in refs] for refs in refs_list]

    # Precompute ngrams
    s_ng = [[_ngrams(t, n) for n in range(1, 5)] for t in src_toks]
    h_ng = [[_ngrams(t, n) for n in range(1, 5)] for t in hyp_toks]
    r_ng = [[[_ngrams(rt, n) for n in range(1, 5)] for rt in rts] for rts in ref_toks]

    scores = []
    for _ in range(num_iters):
        hyp_len = 0
        ref_len = 0
        stats = [[0, 0] for _ in range(4)]  # [match, total]
        for i in range(len(srcs)):
            ri = rng.randrange(len(ref_toks[i]))
            hyp_len += len(hyp_toks[i])
            ref_len += len(ref_toks[i][ri])
            for n in range(4):
                hn = h_ng[i][n]
                sn = s_ng[i][n]
                rn = r_ng[i][ri][n]
                # n-grams in hyp & ref minus n-grams in hyp & src not in ref
                s_not_r = sn - rn
                # standard GLEU count: sum(min(h, r)) - sum(min(h, s_not_r))
                match_hr = sum((hn & rn).values())
                match_hs = sum((hn & s_not_r).values())
                stats[n][0] += max(0, match_hr - match_hs)
                stats[n][1] += max(sum(hn.values()), sum(rn.values()))
        # Geometric mean of 1..4-gram precisions * brevity penalty
        log_p = 0.0
        for m, tot in stats:
            if tot == 0 or m <= 0:
                log_p = -999.0
                break
            log_p += math.log(m / tot)
        if log_p <= -900.0:
            scores.append(0.0)
        else:
            bp = 1.0 if hyp_len >= ref_len else math.exp(1.0 - ref_len / max(1, hyp_len))
            scores.append(bp * math.exp(log_p / 4.0))
    return round(100.0 * sum(scores) / len(scores), 2)


def eval_jfleg(
    fn: Callable[[str], str],
    path: str = "./data/jfleg_test.jsonl",
    max_sents: int = 200,
) -> Dict[str, float]:
    srcs, refs_list = [], []
    with open(path, encoding="utf-8") as f:
        for line in f:
            obj = json.loads(line)
            srcs.append(obj["sentence"])
            refs_list.append(obj["corrections"])
            if len(srcs) >= max_sents:
                break
    t0 = time.perf_counter()
    hyps = [fn(s) for s in srcs]
    gleu = compute_gleu(srcs, hyps, refs_list)
    return {"n": len(srcs), "GLEU": gleu, "total_s": round(time.perf_counter() - t0, 2)}


if __name__ == "__main__":
    from engines import GectorBaseEngine, NeuroEdit100Engine, SymSpellPrepass, T5TinyGecEngine

    # Quick sanity check on 5 tricky sentences first
    sanity = [
        "My brother have two cat and he go to school yesterday.",
        "I recieve the package on Wendsday, which was definitly a nice suprise.",
        "She dont like going to the store because their is always too many peoples.",
        "The algoritm runs in O(n log n) time on Linux servers with Kubernetes.",
        "We discussed the project timeline and agreed to ship the release on Friday.",
    ]

    print("=== SANITY CHECK ===")
    engines_to_test = {
        "SymSpell_Only": SymSpellPrepass(),
        "T5_Tiny_INT8": T5TinyGecEngine("./models/t5_tiny"),
        "Proofbird_INT4_def": GectorBaseEngine("./models/proofbird", keep_confidence=0.0, min_error_prob=0.75, max_passes=3, is_roberta=False),
        "RoBERTa5k_INT4_raw": GectorBaseEngine("./models/gector_roberta5k", keep_confidence=0.2, min_error_prob=0.5, max_passes=3, is_roberta=True),
    }
    for name, eng in engines_to_test.items():
        print(f"\n--- {name} ---")
        for s in sanity:
            print(f"  IN : {s}")
            print(f"  OUT: {eng.correct(s)}")
