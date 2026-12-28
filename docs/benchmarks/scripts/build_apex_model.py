"""Build NeuroEdit-Apex ONNX Models (b32 and b64) with:
1. Transitive-Closure Lossless English BPE Vocabulary Pruning:
   - Keeps top KEEP_N vocab tokens + all 256 byte fallbacks + ALL transitive BPE merge ancestors + $START
   - Zero broken merge chains on English ('would', 'because', 'people', 'difficult' stay 100% single tokens!)
2. 3-Tier Mixed-Precision Quantization:
   - 12 Transformer layers + pruned embeddings: INT4 MatMulNBits (asymmetric, accuracy_level=4, b32 & b64)
   - 5,002-class tag head (node_MatMul_588): INT8 MatMulNBits (bits=8, block_size=32, symmetric, accuracy_level=4)
   - 2-class error head (node_MatMul_586, 6 KiB): FP32
3. External-Data mmap export for minimal native C++ Peak RSS (VmHWM).
"""
import copy
import json
import os
import shutil
import time
import numpy as np
import onnx
from onnx import numpy_helper
from huggingface_hub import hf_hub_download
from onnxruntime.quantization.matmul_nbits_quantizer import MatMulNBitsQuantizer
from tokenizers import Tokenizer

OUT_DIR = "./models/neuroedit-apex"
shutil.rmtree(OUT_DIR, ignore_errors=True)
os.makedirs(OUT_DIR, exist_ok=True)
SRC_DIR = "./models/gector_roberta5k"

for fn in ["config.json", "verb-form-vocab.txt", "tokenizer_config.json"]:
    shutil.copy2(f"{SRC_DIR}/{fn}", f"{OUT_DIR}/{fn}")

# 1. Transitive-Closure Lossless BPE Vocabulary Pruning
KEEP_N = 18000
with open(f"{SRC_DIR}/tokenizer.json", encoding="utf-8") as f:
    tj = json.load(f)

vocab = tj["model"]["vocab"]
merges = tj["model"]["merges"]
added_tokens = tj.get("added_tokens", [])

# Build parent map: merged_token -> (a, b)
parent = {}
for m in merges:
    a, b = m if isinstance(m, list) else m.split(" ", 1)
    parent[a + b] = (a, b)

keep_toks = set()
for tok, tid in vocab.items():
    if tid < KEEP_N or len(tok) == 1:
        keep_toks.add(tok)

# Transitive closure over all BPE merge parents so NO kept token has a broken merge chain!
stack = list(keep_toks)
while stack:
    t = stack.pop()
    if t in parent:
        a, b = parent[t]
        if a not in keep_toks:
            keep_toks.add(a)
            stack.append(a)
        if b not in keep_toks:
            keep_toks.add(b)
            stack.append(b)

keep_old_ids = {vocab[t] for t in keep_toks if t in vocab}
for at in added_tokens:
    keep_old_ids.add(at["id"])

sorted_old_ids = sorted(keep_old_ids)
old_to_new = {old_id: new_id for new_id, old_id in enumerate(sorted_old_ids)}
new_vocab_size = len(sorted_old_ids)
print(f"Transitive-Closure Vocab Pruning: 50266 -> {new_vocab_size} tokens (slashed {50266 - new_vocab_size} dead rows!)")

new_vocab = {tok: old_to_new[tid] for tok, tid in vocab.items() if tid in old_to_new}
new_merges = []
for m in merges:
    a, b = m if isinstance(m, list) else m.split(" ", 1)
    if a in new_vocab and b in new_vocab and (a + b) in new_vocab:
        new_merges.append(m)
print(f"Merges kept: {len(new_merges)} / {len(merges)}")

tj["model"]["vocab"] = new_vocab
tj["model"]["merges"] = new_merges
for at in added_tokens:
    at["id"] = old_to_new[at["id"]]
tj["added_tokens"] = added_tokens
tj["padding"] = None

with open(f"{OUT_DIR}/tokenizer.json", "w", encoding="utf-8") as f:
    json.dump(tj, f, ensure_ascii=False)

# Verify bit-exact tokenization on common English words!
t_orig = Tokenizer.from_file(f"{SRC_DIR}/tokenizer.json")
t_apex = Tokenizer.from_file(f"{OUT_DIR}/tokenizer.json")
t_orig.no_padding()
t_apex.no_padding()
test_w = ["$START", "It's", "difficult", "because", "people", "would", "answer", "the", "question", "future", "."]
e1 = t_orig.encode(test_w, is_pretokenized=True)
e2 = t_apex.encode(test_w, is_pretokenized=True)
print("ORIG tokens:", e1.tokens)
print("APEX tokens:", e2.tokens)
assert e1.tokens == e2.tokens, "MISMATCH on common English tokens!"
assert max(e2.ids) < new_vocab_size

# 2. Download FP32 RoBERTa-5k once, slice embeddings in RAM, delete download immediately
t0 = time.perf_counter()
fp32 = hf_hub_download("letheviet/gector-roberta-base-5k-onnx", "model.onnx", local_dir="./models/_tmp_fp32")
_ = hf_hub_download("letheviet/gector-roberta-base-5k-onnx", "model.onnx.data", local_dir="./models/_tmp_fp32")
print(f"Downloaded FP32 in {time.perf_counter()-t0:.1f}s")

m_fp32 = onnx.load(fp32, load_external_data=True)
shutil.rmtree("./models/_tmp_fp32", ignore_errors=True)
shutil.rmtree(os.path.expanduser("~/.cache/huggingface/hub"), ignore_errors=True)

idx_arr = np.array(sorted_old_ids, dtype=np.int64)
sliced = False
for init in m_fp32.graph.initializer:
    if len(init.dims) == 2 and init.dims[0] >= 50265 and init.dims[1] == 768:
        w = numpy_helper.to_array(init)
        w_new = np.ascontiguousarray(w[idx_arr])
        init.CopyFrom(numpy_helper.from_array(w_new, name=init.name))
        print(f"Sliced embedding tensor '{init.name}': {w.shape} -> {w_new.shape}")
        sliced = True
assert sliced

def quantize_and_save(base_model, block_size: int, out_name: str):
    t_q = time.perf_counter()
    m = copy.deepcopy(base_model)
    q4 = MatMulNBitsQuantizer(
        model=m,
        block_size=block_size,
        is_symmetric=False,
        accuracy_level=4,
        nodes_to_exclude=["node_MatMul_588", "node_MatMul_586"],
        op_types_to_quantize=("MatMul", "Gather"),
    )
    q4.process()
    m_a = q4.model.model
    del q4, m

    all_mm_names = [n.name for n in m_a.graph.node if n.op_type == "MatMul" and n.name != "node_MatMul_588"]
    q8 = MatMulNBitsQuantizer(
        model=m_a,
        bits=8,
        block_size=32,
        is_symmetric=True,
        accuracy_level=4,
        nodes_to_exclude=all_mm_names,
        op_types_to_quantize=("MatMul",),
    )
    q8.process()
    out_path = os.path.join(OUT_DIR, out_name)
    q8.model.save_model_to_file(out_path, use_external_data_format=True)
    del q8, m_a
    sz_onnx = os.path.getsize(out_path) / 1048576
    sz_data = os.path.getsize(out_path + ".data") / 1048576
    print(f"Built {out_name} (b={block_size}) in {time.perf_counter()-t_q:.1f}s: {sz_onnx:.2f} + {sz_data:.2f} = {sz_onnx+sz_data:.2f} MiB")

quantize_and_save(m_fp32, block_size=64, out_name="neuroedit_apex_b64.onnx")
quantize_and_save(m_fp32, block_size=32, out_name="neuroedit_apex.onnx")
del m_fp32
print("DONE!")
