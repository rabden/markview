//! Zero-dependency uncased WordPiece tokenizer compatible with ELECTRA/BERT
//! `vocab.txt` files, tracking exact UTF-8 byte offsets into the source text.

use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;

const CLS_TOKEN: &str = "[CLS]";
const SEP_TOKEN: &str = "[SEP]";
const UNK_TOKEN: &str = "[UNK]";
const MAX_INPUT_CHARS_PER_WORD: usize = 100;

pub struct WordPieceEncoding {
    pub input_ids: Vec<i64>,
    pub attention_mask: Vec<i64>,
    pub token_type_ids: Vec<i64>,
    /// UTF-8 byte range in the original text for each token (`0..0` for `[CLS]`/`[SEP]`).
    pub offsets: Vec<Range<usize>>,
}

pub struct WordPieceTokenizer {
    vocab: HashMap<String, i64>,
    cls_id: i64,
    sep_id: i64,
    unk_id: i64,
    max_len: usize,
}

impl WordPieceTokenizer {
    pub fn from_vocab_file(path: &Path, max_len: usize) -> std::io::Result<Self> {
        let content = std::fs::read_to_string(path)?;
        let mut vocab = HashMap::with_capacity(32_000);
        for (idx, line) in content.lines().enumerate() {
            let tok = line.trim_end_matches('\r');
            if !tok.is_empty() {
                vocab.insert(tok.to_string(), idx as i64);
            }
        }
        let cls_id = *vocab.get(CLS_TOKEN).unwrap_or(&101);
        let sep_id = *vocab.get(SEP_TOKEN).unwrap_or(&102);
        let unk_id = *vocab.get(UNK_TOKEN).unwrap_or(&100);
        Ok(Self { vocab, cls_id, sep_id, unk_id, max_len })
    }

    pub fn encode(&self, text: &str) -> WordPieceEncoding {
        let mut input_ids = Vec::with_capacity(128);
        let mut offsets = Vec::with_capacity(128);

        input_ids.push(self.cls_id);
        offsets.push(0..0);

        let limit = self.max_len.saturating_sub(1); // reserve 1 slot for [SEP]

        for span in basic_tokenize_spans(text) {
            if input_ids.len() >= limit {
                break;
            }
            let raw = &text[span.clone()];
            let norm = normalize_uncased(raw);
            if norm.is_empty() {
                continue;
            }
            let norm_chars: Vec<char> = norm.chars().collect();
            if norm_chars.len() > MAX_INPUT_CHARS_PER_WORD {
                input_ids.push(self.unk_id);
                offsets.push(span);
                continue;
            }

            let mut sub_ids = Vec::new();
            let mut is_bad = false;
            let mut start = 0;
            let mut buf = String::with_capacity(norm.len() + 2);

            while start < norm_chars.len() {
                let mut end = norm_chars.len();
                let mut cur_id: Option<i64> = None;
                while start < end {
                    buf.clear();
                    if start > 0 {
                        buf.push_str("##");
                    }
                    for &c in &norm_chars[start..end] {
                        buf.push(c);
                    }
                    if let Some(&id) = self.vocab.get(&buf) {
                        cur_id = Some(id);
                        break;
                    }
                    end -= 1;
                }
                match cur_id {
                    Some(id) => {
                        sub_ids.push(id);
                        start = end;
                    }
                    None => {
                        is_bad = true;
                        break;
                    }
                }
            }

            if is_bad {
                input_ids.push(self.unk_id);
                offsets.push(span);
            } else {
                for id in sub_ids {
                    if input_ids.len() >= limit {
                        break;
                    }
                    input_ids.push(id);
                    offsets.push(span.clone());
                }
            }
        }

        input_ids.push(self.sep_id);
        offsets.push(0..0);

        let n = input_ids.len();
        WordPieceEncoding {
            input_ids,
            attention_mask: vec![1i64; n],
            token_type_ids: vec![0i64; n],
            offsets,
        }
    }
}

/// Basic BERT/ELECTRA pre-tokenization: splits on whitespace and isolates
/// ASCII/Unicode punctuation into standalone tokens while preserving exact byte ranges.
fn basic_tokenize_spans(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut word_start: Option<usize> = None;

    for (idx, ch) in text.char_indices() {
        let next_idx = idx + ch.len_utf8();
        if ch.is_whitespace() || is_control(ch) {
            if let Some(s) = word_start.take() {
                out.push(s..idx);
            }
        } else if is_bert_punctuation(ch) {
            if let Some(s) = word_start.take() {
                out.push(s..idx);
            }
            out.push(idx..next_idx);
        } else if word_start.is_none() {
            word_start = Some(idx);
        }
    }
    if let Some(s) = word_start {
        out.push(s..text.len());
    }
    out
}

fn is_control(c: char) -> bool {
    if matches!(c, '\t' | '\n' | '\r') {
        return false;
    }
    c.is_control()
}

fn is_bert_punctuation(c: char) -> bool {
    let cp = c as u32;
    if (33..=47).contains(&cp)
        || (58..=64).contains(&cp)
        || (91..=96).contains(&cp)
        || (123..=126).contains(&cp)
    {
        return true;
    }
    // Common curly quotes, dashes, ellipsis
    matches!(c, '‘' | '’' | '“' | '”' | '—' | '–' | '…' | '«' | '»' | '·' | '•')
}

/// Lowercase and strip common Latin diacritics (matching HuggingFace uncased BertNormalizer).
fn normalize_uncased(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        for lc in ch.to_lowercase() {
            // Skip combining diacritical marks
            if (0x0300..=0x036F).contains(&(lc as u32)) {
                continue;
            }
            out.push(strip_latin_accent(lc));
        }
    }
    out
}

fn strip_latin_accent(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'ç' => 'c',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ý' | 'ÿ' => 'y',
        '’' | '‘' => '\'',
        '“' | '”' => '"',
        _ => c,
    }
}
