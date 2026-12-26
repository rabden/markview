//! Pure-Rust RoBERTa Byte-Level BPE tokenizer reading HuggingFace `tokenizer.json`.
//!
//! Designed for zero extra crate dependencies (uses only `serde_json` already in
//! `markview-markdown`) and bit-exact pre-tokenized encoding for NeuroEdit-Apex.

use std::collections::HashMap;
use std::path::Path;

use serde_json::Value;

pub struct BpeEncoding {
    pub input_ids: Vec<i64>,
    pub attention_mask: Vec<i64>,
    pub word_ids: Vec<Option<usize>>,
}

pub struct RobertaBpeTokenizer {
    vocab: HashMap<String, i64>,
    merges: HashMap<(String, String), usize>,
    added_tokens: HashMap<String, i64>,
    byte_encoder: [char; 256],
    pub bos_id: i64,
    pub pad_id: i64,
    pub eos_id: i64,
    pub unk_id: i64,
}

impl RobertaBpeTokenizer {
    pub fn from_file(path: &Path) -> std::io::Result<Self> {
        let raw = std::fs::read_to_string(path)?;
        let root: Value = serde_json::from_str(&raw)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;

        let mut vocab = HashMap::with_capacity(22_000);
        if let Some(obj) = root.pointer("/model/vocab").and_then(Value::as_object) {
            for (k, v) in obj {
                if let Some(id) = v.as_i64() {
                    vocab.insert(k.clone(), id);
                }
            }
        }

        let mut added_tokens = HashMap::new();
        if let Some(arr) = root.get("added_tokens").and_then(Value::as_array) {
            for item in arr {
                if let (Some(content), Some(id)) = (
                    item.get("content").and_then(Value::as_str),
                    item.get("id").and_then(Value::as_i64),
                ) {
                    added_tokens.insert(content.to_string(), id);
                    vocab.entry(content.to_string()).or_insert(id);
                }
            }
        }

        let mut merges = HashMap::with_capacity(22_000);
        if let Some(arr) = root.pointer("/model/merges").and_then(Value::as_array) {
            for (rank, entry) in arr.iter().enumerate() {
                if let Some(pair) = entry.as_array() {
                    if let (Some(a), Some(b)) = (
                        pair.first().and_then(Value::as_str),
                        pair.get(1).and_then(Value::as_str),
                    ) {
                        merges.insert((a.to_string(), b.to_string()), rank);
                    }
                } else if let Some(s) = entry.as_str() {
                    if let Some((a, b)) = s.split_once(' ') {
                        merges.insert((a.to_string(), b.to_string()), rank);
                    }
                }
            }
        }

        let bos_id = *vocab.get("<s>").unwrap_or(&0);
        let pad_id = *vocab.get("<pad>").unwrap_or(&1);
        let eos_id = *vocab.get("</s>").unwrap_or(&2);
        let unk_id = *vocab.get("<unk>").unwrap_or(&3);

        Ok(Self {
            vocab,
            merges,
            added_tokens,
            byte_encoder: build_bytes_to_unicode(),
            bos_id,
            pad_id,
            eos_id,
            unk_id,
        })
    }

    /// Encode pre-tokenized words `["$START", w1, w2, ...]` with RoBERTa `<s> ... </s>`
    /// framing and `ByteLevel(add_prefix_space=True)`, truncated to `max_len`.
    pub fn encode_pretokenized(&self, words: &[&str], max_len: usize) -> BpeEncoding {
        let cap = (words.len() * 2 + 2).min(max_len);
        let mut input_ids = Vec::with_capacity(cap);
        let mut attention_mask = Vec::with_capacity(cap);
        let mut word_ids = Vec::with_capacity(cap);

        input_ids.push(self.bos_id);
        attention_mask.push(1);
        word_ids.push(None);

        let body_limit = max_len.saturating_sub(1);
        for (wi, &word) in words.iter().enumerate() {
            if input_ids.len() >= body_limit {
                break;
            }
            if let Some(&special_id) = self.added_tokens.get(word) {
                input_ids.push(special_id);
                attention_mask.push(1);
                word_ids.push(Some(wi));
                continue;
            }

            // ByteLevel(add_prefix_space=True): prepend space and split with GPT-2 pattern
            // on contractions/punctuation inside a pretokenized piece (e.g. "n't" -> " n", "'t").
            let prefixed = format!(" {word}");
            for piece in gpt2_split_pieces(&prefixed) {
                let bpe_tokens = self.bpe_piece(piece);
                for tok in bpe_tokens {
                    if input_ids.len() >= body_limit {
                        break;
                    }
                    let id = *self.vocab.get(&tok).unwrap_or(&self.unk_id);
                    input_ids.push(id);
                    attention_mask.push(1);
                    word_ids.push(Some(wi));
                }
            }
        }

        if input_ids.len() < max_len {
            input_ids.push(self.eos_id);
            attention_mask.push(1);
            word_ids.push(None);
        }

        BpeEncoding { input_ids, attention_mask, word_ids }
    }

    fn bpe_piece(&self, piece: &str) -> Vec<String> {
        let mut symbols: Vec<String> = piece
            .as_bytes()
            .iter()
            .map(|&b| self.byte_encoder[b as usize].to_string())
            .collect();
        if symbols.len() <= 1 {
            return symbols;
        }

        loop {
            let mut best_rank = usize::MAX;
            let mut best_idx = None;
            for i in 0..symbols.len() - 1 {
                if let Some(&rank) = self.merges.get(&(symbols[i].clone(), symbols[i + 1].clone())) {
                    if rank < best_rank {
                        best_rank = rank;
                        best_idx = Some(i);
                    }
                }
            }
            let Some(idx) = best_idx else { break };
            let first = symbols[idx].clone();
            let second = symbols[idx + 1].clone();
            let mut merged = Vec::with_capacity(symbols.len() - 1);
            let mut i = 0;
            while i < symbols.len() {
                if i + 1 < symbols.len() && symbols[i] == first && symbols[i + 1] == second {
                    let mut combined = String::with_capacity(first.len() + second.len());
                    combined.push_str(&first);
                    combined.push_str(&second);
                    merged.push(combined);
                    i += 2;
                } else {
                    merged.push(symbols[i].clone());
                    i += 1;
                }
            }
            symbols = merged;
            if symbols.len() <= 1 {
                break;
            }
        }
        symbols
    }
}

/// Lightweight GPT-2 byte-level regex splitter for pre-tokenized words (handles
/// leading space + letters, digits, punctuation, and contractions like `'s`, `'t`, `'re`, `'ve`, `'m`, `'ll`, `'d`).
fn gpt2_split_pieces(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let n = bytes.len();
    let mut i = 0;

    while i < n {
        // Check English contraction suffixes at current position
        let rest = &s[i..];
        if let Some(clen) = match_contraction_prefix(rest) {
            out.push(&s[i..i + clen]);
            i += clen;
            continue;
        }

        let start = i;
        let has_leading_space = bytes[i] == b' ';
        if has_leading_space && i + 1 < n {
            let next_ch = s[i + 1..].chars().next().unwrap();
            if next_ch.is_alphabetic() {
                i += 1;
                while i < n {
                    let ch = s[i..].chars().next().unwrap();
                    if ch.is_alphabetic() {
                        i += ch.len_utf8();
                    } else {
                        break;
                    }
                }
                out.push(&s[start..i]);
                continue;
            } else if next_ch.is_numeric() {
                i += 1;
                while i < n {
                    let ch = s[i..].chars().next().unwrap();
                    if ch.is_numeric() {
                        i += ch.len_utf8();
                    } else {
                        break;
                    }
                }
                out.push(&s[start..i]);
                continue;
            } else if !next_ch.is_whitespace() {
                // Space + non-letter/non-number (punctuation)
                i += 1;
                while i < n {
                    let ch = s[i..].chars().next().unwrap();
                    if !ch.is_whitespace() && !ch.is_alphanumeric() {
                        i += ch.len_utf8();
                    } else {
                        break;
                    }
                }
                out.push(&s[start..i]);
                continue;
            }
        }

        let ch = s[i..].chars().next().unwrap();
        if ch.is_alphabetic() {
            while i < n {
                let c = s[i..].chars().next().unwrap();
                if c.is_alphabetic() {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
        } else if ch.is_numeric() {
            while i < n {
                let c = s[i..].chars().next().unwrap();
                if c.is_numeric() {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
        } else if ch.is_whitespace() {
            while i < n {
                let c = s[i..].chars().next().unwrap();
                if c.is_whitespace() {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
        } else {
            while i < n {
                let c = s[i..].chars().next().unwrap();
                if !c.is_whitespace() && !c.is_alphanumeric() {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
        }
        out.push(&s[start..i]);
    }
    out
}

fn match_contraction_prefix(rest: &str) -> Option<usize> {
    for pat in ["'re", "'ve", "'ll", "'s", "'t", "'m", "'d"] {
        if rest.len() >= pat.len() && rest[..pat.len()].eq_ignore_ascii_case(pat) {
            return Some(pat.len());
        }
    }
    None
}

/// Standard GPT-2 / RoBERTa `bytes_to_unicode()` mapping.
fn build_bytes_to_unicode() -> [char; 256] {
    let mut is_direct = [false; 256];
    for b in b'!'..=b'~' {
        is_direct[b as usize] = true;
    }
    for b in 0xA1u8..=0xACu8 {
        is_direct[b as usize] = true;
    }
    for b in 0xAEu8..=0xFFu8 {
        is_direct[b as usize] = true;
    }
    let mut table = ['\0'; 256];
    let mut extra: u32 = 0;
    for b in 0u16..256 {
        let idx = b as usize;
        if is_direct[idx] {
            table[idx] = char::from_u32(b as u32).unwrap();
        } else {
            table[idx] = char::from_u32(256 + extra).unwrap();
            extra += 1;
        }
    }
    table
}
