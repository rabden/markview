//! Selective Hybrid 1+2 neural spelling & grammar engine:
//! - Detection: ELECTRA-small GEC INT8 ONNX (`manasrpandya/gec-detector-onnx`)
//! - Layer 1 suggestions: QWERTY-weighted SymSpell + CSR phonetic index + compact hashed bigrams
//! - Layer 2 selective reranking: Batched ELECTRA-small forward pass on real-word grammar
//!   confusions (e.g. "car" -> "cars", "safe" -> "save") and close Layer-1 ties, using the
//!   already-loaded ELECTRA session (+0 MiB extra neural RAM).

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use ort::environment::Environment;
use ort::session::builder::GraphOptimizationLevel;
use ort::session::Session;
use ort::value::Tensor;

use super::symspell::SymSpellDict;
use super::wordpiece::WordPieceTokenizer;
use super::{words, Fix, Issue, IssueKind};

/// Probability threshold for flagging known-word grammar/word-choice issues.
/// Calibrated on W&I+LOCNESS (76.2% precision, 53.9% F0.5).
const GRAMMAR_THRESHOLD: f32 = 0.70;
/// Probability threshold for flagging unknown capitalized words (protects proper nouns).
const PROPER_NOUN_SPELL_THRESHOLD: f32 = 0.55;
/// Probability threshold for flagging unknown lowercase words.
const LOWER_SPELL_THRESHOLD: f32 = 0.25;

static ORT_ENV: OnceLock<Option<Environment>> = OnceLock::new();

pub struct NeuralEngine {
    session: Session,
    tokenizer: WordPieceTokenizer,
    symspell: SymSpellDict,
}

impl NeuralEngine {
    pub fn load() -> Option<Self> {
        let model_dir = find_model_dir()?;
        let onnx_path = find_onnx_file(&model_dir)?;
        let vocab_path = model_dir.join("vocab.txt");
        let freq_path = find_freq_file(&model_dir)?;
        let bigram_path = find_bigram_file(&model_dir);

        if !vocab_path.is_file() {
            return None;
        }

        let env = ort_env()?;

        let tokenizer = WordPieceTokenizer::from_vocab_file(&vocab_path, 512).ok()?;
        let symspell = SymSpellDict::from_files(&freq_path, bigram_path.as_deref()).ok()?;

        let session = Session::builder(env)
            .ok()?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .ok()?
            .with_intra_threads(2)
            .ok()?
            .with_inter_threads(1)
            .ok()?
            .commit_from_file(&onnx_path)
            .ok()?;

        Some(Self { session, tokenizer, symspell })
    }

    pub fn check(&mut self, grammar: bool, text: &str) -> Vec<Issue> {
        let enc = self.tokenizer.encode(text);
        let seq_len = enc.input_ids.len();
        if seq_len <= 2 {
            return Vec::new();
        }

        let probs = match self.run_single(&enc.input_ids, &enc.attention_mask, &enc.token_type_ids) {
            Some(p) => p,
            None => return Vec::new(),
        };

        let mut out = Vec::new();
        let word_ranges = words(text);
        // Cap batched reranking calls per paragraph so worst-case latency stays fast.
        let mut rerank_budget = 2usize;

        for (w_idx, range) in word_ranges.iter().enumerate() {
            let word = &text[range.clone()];
            let letters: Vec<char> = word.chars().filter(|c| c.is_alphabetic()).collect();

            if letters.is_empty()
                || word.chars().any(|c| c.is_numeric())
                || (letters.len() >= 2 && letters.iter().all(|c| c.is_uppercase()))
                || letters.iter().skip(1).any(|c| c.is_uppercase())
            {
                continue;
            }

            let mut max_prob: f32 = 0.0;
            for (ti, tok_off) in enc.offsets.iter().enumerate() {
                if tok_off.start < tok_off.end && tok_off.start < range.end && range.start < tok_off.end {
                    if let Some(&p) = probs.get(ti) {
                        if p > max_prob {
                            max_prob = p;
                        }
                    }
                }
            }

            let prev_word = w_idx.checked_sub(1).and_then(|i| word_ranges.get(i)).map(|r| &text[r.clone()]);
            let next_word = word_ranges.get(w_idx + 1).map(|r| &text[r.clone()]);

            let is_known = self.symspell.contains(word);
            let is_capitalized = word.chars().next().is_some_and(|c| c.is_uppercase());

            if !is_known && letters.len() >= 2 {
                let (mut fixes, is_close_tie) =
                    self.symspell.suggest_fast_contextual(word, prev_word, next_word, 5);
                let threshold = if is_capitalized { PROPER_NOUN_SPELL_THRESHOLD } else { LOWER_SPELL_THRESHOLD };
                let clear_typo = !is_capitalized && !fixes.is_empty();
                if max_prob >= threshold || clear_typo {
                    // Selective Layer 2: only rerank typos when Layer 1 has a close tie.
                    if is_close_tie && fixes.len() >= 2 && rerank_budget > 0 {
                        rerank_budget -= 1;
                        fixes = self.rerank_candidates(text, range, fixes, None);
                    }
                    out.push(Issue {
                        range: range.clone(),
                        kind: IssueKind::Spelling,
                        category: "Spelling".to_string(),
                        message: format!("“{word}” may be misspelled."),
                        fixes,
                    });
                }
            } else if grammar {
                if let Some((message, fixes)) = deterministic_grammar_fix(word, prev_word, next_word) {
                    out.push(Issue {
                        range: range.clone(),
                        kind: IssueKind::Grammar,
                        category: "Grammar".to_string(),
                        message,
                        fixes,
                    });
                } else if max_prob >= GRAMMAR_THRESHOLD {
                    // Selective Layer 2: for real-word grammar flags, test top edit-1 neighbors
                    // with ELECTRA-small and attach fixes that sharply reduce error probability.
                    let mut fixes = Vec::new();
                    if rerank_budget > 0 && letters.len() >= 2 {
                        let (cands, _) =
                            self.symspell.suggest_fast_contextual(word, prev_word, next_word, 4);
                        if !cands.is_empty() {
                            rerank_budget -= 1;
                            fixes = self.rerank_candidates(text, range, cands, Some(max_prob - 0.30));
                        }
                    }
                    out.push(Issue {
                        range: range.clone(),
                        kind: IssueKind::Grammar,
                        category: "Grammar".to_string(),
                        message: format!("Check grammar or word choice around “{word}”."),
                        fixes,
                    });
                }
            }
        }

        out
    }

    pub fn suggest(&self, word: &str) -> Vec<Fix> {
        self.symspell.suggest(word, 6)
    }

    /// Extract the containing sentence around `range` and run one batched ELECTRA-small
    /// forward pass (`batch_size <= 5`) to rank candidate replacements by lowest contextual
    /// error probability. If `max_accept_prob` is `Some(cap)`, only candidates scoring
    /// below `cap` are returned (used for real-word grammar suggestions).
    fn rerank_candidates(
        &mut self,
        text: &str,
        range: &Range<usize>,
        candidates: Vec<Fix>,
        max_accept_prob: Option<f32>,
    ) -> Vec<Fix> {
        if candidates.is_empty() {
            return candidates;
        }
        // Slice the containing sentence (up to ~240 bytes) so batched reranking stays <20 ms.
        let sent_start = text[..range.start]
            .rfind(['.', '!', '?', '\n'])
            .map(|p| p + 1)
            .unwrap_or(0);
        let sent_end = text[range.end..]
            .find(['.', '!', '?', '\n'])
            .map(|p| range.end + p + 1)
            .unwrap_or(text.len());
        let sent = &text[sent_start..sent_end];
        let rel_start = range.start - sent_start;
        let rel_end = range.end - sent_start;
        if sent.len() > 280 || rel_end > sent.len() {
            return if max_accept_prob.is_some() { Vec::new() } else { candidates };
        }

        let batch = candidates.len();
        let mut encs = Vec::with_capacity(batch);
        let mut max_len = 0usize;
        for fix in &candidates {
            let mut substituted = String::with_capacity(sent.len() + fix.replacement.len());
            substituted.push_str(&sent[..rel_start]);
            substituted.push_str(&fix.replacement);
            substituted.push_str(&sent[rel_end..]);
            let enc = self.tokenizer.encode(&substituted);
            max_len = max_len.max(enc.input_ids.len());
            encs.push(enc);
        }
        if max_len <= 2 {
            return candidates;
        }

        let mut flat_ids = vec![0i64; batch * max_len];
        let mut flat_mask = vec![0i64; batch * max_len];
        let mut flat_types = vec![0i64; batch * max_len];
        for (b, enc) in encs.iter().enumerate() {
            let base = b * max_len;
            let n = enc.input_ids.len();
            flat_ids[base..base + n].copy_from_slice(&enc.input_ids);
            flat_mask[base..base + n].copy_from_slice(&enc.attention_mask);
            flat_types[base..base + n].copy_from_slice(&enc.token_type_ids);
        }

        let Some(probs_flat) = self.run_batch(batch, max_len, flat_ids, flat_mask, flat_types) else {
            return if max_accept_prob.is_some() { Vec::new() } else { candidates };
        };

        let mut scored: Vec<(f32, f32, Fix)> = Vec::with_capacity(batch);
        for (b, (fix, enc)) in candidates.into_iter().zip(encs.iter()).enumerate() {
            let base = b * max_len;
            let cand_end = rel_start + fix.replacement.len();
            let mut local_max = 0.0f32;
            let mut sum_p = 0.0f32;
            let mut cnt = 0u32;
            for (ti, off) in enc.offsets.iter().enumerate() {
                if off.start >= off.end {
                    continue;
                }
                let p = probs_flat[base + ti];
                sum_p += p;
                cnt += 1;
                if off.start < cand_end + 6 && off.end > rel_start.saturating_sub(6) {
                    local_max = local_max.max(p);
                }
            }
            let mean_p = if cnt > 0 { sum_p / cnt as f32 } else { 0.5 };
            let combined = local_max * 0.70 + mean_p * 0.25 + (b as f32) * 0.04;
            scored.push((combined, local_max, fix));
        }

        scored.sort_by(|a, b| a.0.total_cmp(&b.0));

        if let Some(cap) = max_accept_prob {
            scored
                .into_iter()
                .filter(|&(_, local_p, _)| local_p < cap.min(0.35))
                .take(3)
                .map(|(_, _, fix)| fix)
                .collect()
        } else {
            scored.into_iter().map(|(_, _, fix)| fix).collect()
        }
    }

    fn run_single(
        &mut self,
        input_ids: &[i64],
        attention_mask: &[i64],
        token_type_ids: &[i64],
    ) -> Option<Vec<f32>> {
        self.run_batch(
            1,
            input_ids.len(),
            input_ids.to_vec(),
            attention_mask.to_vec(),
            token_type_ids.to_vec(),
        )
    }

    fn run_batch(
        &mut self,
        batch: usize,
        seq_len: usize,
        input_ids: Vec<i64>,
        attention_mask: Vec<i64>,
        token_type_ids: Vec<i64>,
    ) -> Option<Vec<f32>> {
        let ids_tensor = Tensor::from_array(([batch, seq_len], input_ids)).ok()?;
        let mask_tensor = Tensor::from_array(([batch, seq_len], attention_mask)).ok()?;
        let type_tensor = Tensor::from_array(([batch, seq_len], token_type_ids)).ok()?;

        let outputs = self
            .session
            .run(ort::inputs![
                "input_ids" => ids_tensor,
                "attention_mask" => mask_tensor,
                "token_type_ids" => type_tensor,
            ])
            .ok()?;

        let (_shape, data) = outputs[0].try_extract_tensor::<f32>().ok()?;
        let total = batch * seq_len;
        if data.len() < total * 2 {
            return None;
        }

        let mut probs = Vec::with_capacity(total);
        for i in 0..total {
            let l0 = data[i * 2];
            let l1 = data[i * 2 + 1];
            let m = l0.max(l1);
            let e0 = (l0 - m).exp();
            let e1 = (l1 - m).exp();
            probs.push(e1 / (e0 + e1));
        }
        Some(probs)
    }
}

/// High-precision deterministic grammar rules (a/an mismatch and immediate repeated words).
fn deterministic_grammar_fix(
    word: &str,
    prev_word: Option<&str>,
    next_word: Option<&str>,
) -> Option<(String, Vec<Fix>)> {
    let lower = word.to_ascii_lowercase();
    if let Some(prev) = prev_word {
        if prev.eq_ignore_ascii_case(word) && lower.len() >= 2 && !matches!(lower.as_str(), "that" | "had") {
            return Some((
                format!("Repeated word “{word}”."),
                vec![Fix { label: format!("Remove “{word}”"), replacement: String::new() }],
            ));
        }
    }
    if let Some(next) = next_word {
        let next_lower = next.to_ascii_lowercase();
        let starts_silent_h = matches!(
            next_lower.as_str(),
            "hour" | "hours" | "hourly" | "honest" | "honesty" | "honor" | "honour" | "heir" | "herb"
        );
        let starts_consonant_u = next_lower.starts_with("uni")
            || next_lower.starts_with("use")
            || next_lower.starts_with("usu")
            || next_lower.starts_with("eu")
            || next_lower.starts_with("one")
            || next_lower.starts_with("once");
        if lower == "an"
            && !starts_silent_h
            && next_lower
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() && !matches!(c, 'a' | 'e' | 'i' | 'o' | 'u'))
        {
            let rep = if word.starts_with('A') { "A" } else { "a" };
            return Some((
                format!("Use “{rep}” instead of “{word}” before “{next}”."),
                vec![Fix { label: rep.to_string(), replacement: rep.to_string() }],
            ));
        }
        if lower == "a"
            && !starts_consonant_u
            && next_lower
                .chars()
                .next()
                .is_some_and(|c| matches!(c, 'a' | 'e' | 'i' | 'o' | 'u'))
        {
            let rep = if word.starts_with('A') { "An" } else { "an" };
            return Some((
                format!("Use “{rep}” instead of “{word}” before “{next}”."),
                vec![Fix { label: rep.to_string(), replacement: rep.to_string() }],
            ));
        }
    }
    None
}

pub(super) fn shared_ort_env() -> Option<&'static Environment> {
    ort_env()
}

fn ort_env() -> Option<&'static Environment> {
    ORT_ENV
        .get_or_init(|| {
            if let Some(dylib) = find_ort_dylib() {
                if let Ok(builder) = ort::init_from(&dylib) {
                    if let Ok(env) = builder.with_name("markview-spell").build() {
                        return Some(env);
                    }
                }
            }
            ort::init().with_name("markview-spell").build().ok()
        })
        .as_ref()
}

fn find_model_dir() -> Option<PathBuf> {
    if let Ok(env_dir) = std::env::var("MARKVIEW_SPELL_MODEL_DIR") {
        let p = PathBuf::from(env_dir);
        if p.is_dir() {
            return Some(p);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            let p = parent.join("models").join("electra-spell");
            if p.is_dir() {
                return Some(p);
            }
        }
    }
    if let Some(data) = dirs::data_dir() {
        let p = data.join("markview").join("models").join("electra-spell");
        if p.is_dir() {
            return Some(p);
        }
    }
    for sys in [
        "/usr/share/markview/models/electra-spell",
        "/usr/local/share/markview/models/electra-spell",
    ] {
        let p = PathBuf::from(sys);
        if p.is_dir() {
            return Some(p);
        }
    }
    None
}

fn find_onnx_file(dir: &Path) -> Option<PathBuf> {
    for rel in ["model_quantized.onnx", "onnx/model_quantized.onnx", "model_int8.onnx"] {
        let p = dir.join(rel);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn find_freq_file(dir: &Path) -> Option<PathBuf> {
    for rel in ["en_freq_82k.txt", "frequency_dictionary_en_82_765.txt", "en_freq.txt"] {
        let p = dir.join(rel);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn find_bigram_file(dir: &Path) -> Option<PathBuf> {
    for rel in ["en_bigram_243k.txt", "frequency_bigramdictionary_en_243_342.txt", "en_bigram.txt"] {
        let p = dir.join(rel);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn find_ort_dylib() -> Option<PathBuf> {
    if let Ok(env_lib) = std::env::var("ORT_DYLIB_PATH") {
        let p = PathBuf::from(env_lib);
        if p.is_file() {
            return Some(p);
        }
    }
    let mut dirs_to_check = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            dirs_to_check.push(parent.to_path_buf());
        }
    }
    for d in [
        "/usr/lib64/markview",
        "/usr/lib/markview",
        "/usr/lib64",
        "/usr/lib",
        "/usr/local/lib",
        "/opt/spark/local/lib/python3.11/dist-packages/onnxruntime/capi",
    ] {
        dirs_to_check.push(PathBuf::from(d));
    }
    for dir in dirs_to_check {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name_s = name.to_string_lossy();
            if name_s == "libonnxruntime.so"
                || (name_s.starts_with("libonnxruntime.so.") && !name_s.contains("providers"))
            {
                return Some(entry.path());
            }
        }
    }
    None
}
