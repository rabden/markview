//! Ultra-compact, zero-dependency English spelling & contextual ranking engine:
//! - 82k-word English frequency dictionary (`exact` + `words`)
//! - Flat CSR 1-delete index (40k words, zero per-bucket Vec allocations)
//! - Flat CSR phonetic skeleton index (catches 2-edit phonetic typos in O(1))
//! - Compact hashed bigram table (`HashMap<u64, u32>`, ~4 MiB RAM) for context scoring
//! - QWERTY keyboard-weighted Damerau-Levenshtein ranking

use std::collections::{HashMap, HashSet};
use std::path::Path;

use super::Fix;

const MAX_EDIT_DISTANCE: usize = 2;
const INDEXED_WORDS: usize = 40_000;

pub struct SymSpellDict {
    words: Vec<(String, u64)>,
    exact: HashMap<String, u32>,
    /// Flat CSR 1-delete index: `fnv1a_64(delete_str)` -> `(offset, len)` into `csr_ids`.
    del1_index: HashMap<u64, (u32, u16)>,
    csr_ids: Vec<u32>,
    /// Flat CSR phonetic index: `fnv1a_64(phonetic_key)` -> `(offset, len)` into `phon_ids`.
    phon_index: HashMap<u64, (u32, u16)>,
    phon_ids: Vec<u32>,
    /// Compact hashed bigram frequency table: `fnv1a_64("w1 w2")` -> frequency (saturated u32).
    bigrams: HashMap<u64, u32>,
}

impl SymSpellDict {
    pub fn from_files(freq_path: &Path, bigram_path: Option<&Path>) -> std::io::Result<Self> {
        let content = std::fs::read_to_string(freq_path)?;
        let mut words = Vec::with_capacity(84_000);
        let mut exact = HashMap::with_capacity(84_000);
        let mut del_pairs: Vec<(u64, u32)> = Vec::with_capacity(260_000);
        let mut phon_pairs: Vec<(u64, u32)> = Vec::with_capacity(INDEXED_WORDS);

        for line in content.lines() {
            let line = line.trim_start_matches('\u{feff}').trim();
            if line.is_empty() {
                continue;
            }
            let mut parts = line.split_whitespace();
            let Some(term) = parts.next() else { continue };
            let freq: u64 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(1);
            let lower = term.to_ascii_lowercase();
            if exact.contains_key(&lower) {
                continue;
            }
            let id = words.len() as u32;
            exact.insert(lower.clone(), id);
            words.push((lower.clone(), freq));

            if (id as usize) < INDEXED_WORDS && lower.len() >= 2 && lower.is_ascii() {
                let bytes = lower.as_bytes();
                let mut buf = Vec::with_capacity(bytes.len());
                for i in 0..bytes.len() {
                    buf.clear();
                    buf.extend_from_slice(&bytes[..i]);
                    buf.extend_from_slice(&bytes[i + 1..]);
                    del_pairs.push((fnv1a_64(&buf), id));
                }
                let pk = phonetic_key(&lower);
                if !pk.is_empty() {
                    phon_pairs.push((fnv1a_64(pk.as_bytes()), id));
                }
            }
        }

        let (del1_index, csr_ids) = build_csr(del_pairs, u16::MAX);
        let (phon_index, phon_ids) = build_csr(phon_pairs, 24);

        let mut bigrams = HashMap::new();
        if let Some(bg_path) = bigram_path {
            if let Ok(bg_text) = std::fs::read_to_string(bg_path) {
                bigrams.reserve(250_000);
                for line in bg_text.lines() {
                    let line = line.trim_start_matches('\u{feff}').trim();
                    let mut parts = line.split_whitespace();
                    let (Some(w1), Some(w2), Some(f)) = (parts.next(), parts.next(), parts.next()) else {
                        continue;
                    };
                    if let Ok(freq) = f.parse::<u64>() {
                        let h = bigram_hash(w1, w2);
                        bigrams.insert(h, freq.min(u32::MAX as u64) as u32);
                    }
                }
            }
        }

        words.shrink_to_fit();
        exact.shrink_to_fit();
        bigrams.shrink_to_fit();

        Ok(Self { words, exact, del1_index, csr_ids, phon_index, phon_ids, bigrams })
    }

    /// True if `word` is a known English word, standard contraction, or possessive.
    pub fn contains(&self, word: &str) -> bool {
        let normalized = word.replace('’', "'").to_ascii_lowercase();
        if self.exact.contains_key(&normalized) {
            return true;
        }
        if let Some(stem) = normalized.strip_suffix("'s").or_else(|| normalized.strip_suffix('\'')) {
            if !stem.is_empty() && self.exact.contains_key(stem) {
                return true;
            }
        }
        if let Some((left, right)) = normalized.split_once('\'') {
            if matches!(right, "t" | "re" | "ve" | "ll" | "d" | "m" | "s") {
                if self.exact.contains_key(left)
                    || matches!(
                        normalized.as_str(),
                        "don't" | "doesn't" | "didn't" | "won't" | "wouldn't" | "can't"
                            | "couldn't" | "shouldn't" | "isn't" | "aren't" | "wasn't"
                            | "weren't" | "hasn't" | "haven't" | "hadn't" | "mustn't"
                            | "ain't" | "let's" | "y'all" | "o'clock"
                    )
                {
                    return true;
                }
            }
        }
        if matches!(
            normalized.as_str(),
            "app" | "apps" | "blog" | "blogs" | "wifi" | "emoji" | "emojis" | "markdown"
                | "github" | "linux" | "macos" | "fedora" | "ubuntu" | "rust" | "python"
                | "async" | "frontend" | "backend" | "fullscreen" | "dropdown" | "tooltip"
                | "plugin" | "plugins" | "hotkey" | "hotkeys" | "subreddit" | "reddit"
                | "upvote" | "downvote" | "podcast" | "podcasts" | "smartphone" | "smartphones"
                | "screenshot" | "screenshots" | "workflow" | "workflows" | "codebase"
                | "refactor" | "refactored" | "refactoring" | "onboarding" | "selfie"
                | "livestream" | "cryptocurrency" | "blockchain" | "cybersecurity"
                | "spellcheck" | "spellchecker" | "markview" | "okay" | "ok"
                | "colour" | "colours" | "favour" | "favours" | "favourite" | "favourites"
                | "behaviour" | "behaviours" | "neighbour" | "neighbours" | "honour"
                | "labour" | "humour" | "centre" | "centres" | "theatre" | "theatres"
                | "metre" | "litre" | "programme" | "programmes" | "catalogue" | "catalogues"
                | "dialogue" | "dialogues" | "defence" | "defences" | "offence" | "offences"
                | "licence" | "licences" | "practise" | "grey" | "tyre" | "cheque"
                | "jewellery" | "travelling" | "travelled" | "cancelled" | "amongst"
                | "whilst" | "towards" | "afterwards" | "learnt" | "dreamt" | "burnt"
                | "spelt" | "smelt" | "spoilt" | "judgement" | "acknowledgement"
                | "ageing" | "fulfil" | "skilful" | "wilful" | "enrol" | "enrolment"
                | "kubernetes" | "microservice" | "microservices" | "quantized"
        ) {
            return true;
        }
        self.is_valid_uk_variant(&normalized) || self.is_valid_derivation(&normalized)
    }

    pub fn freq_of(&self, lower: &str) -> u64 {
        self.exact.get(lower).map_or(0, |&id| self.words[id as usize].1)
    }

    /// Preserve British `-ise`/`-our` variants whose US stem exists in the dictionary.
    fn is_valid_uk_variant(&self, wl: &str) -> bool {
        for (suf_uk, suf_us) in [
            ("ise", "ize"),
            ("ised", "ized"),
            ("ising", "izing"),
            ("our", "or"),
            ("ours", "ors"),
        ] {
            if let Some(stem) = wl.strip_suffix(suf_uk) {
                if stem.len() >= 3 {
                    let us = format!("{stem}{suf_us}");
                    if self.exact.contains_key(&us) {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Productive English derivational morphology guard: prevents false positives on
    /// valid derived/technical words like `liveness`, `readiness`, `unpinned`, `subword`.
    fn is_valid_derivation(&self, wl: &str) -> bool {
        if wl.len() < 6 || !wl.is_ascii() {
            return false;
        }
        const PROD_SUFFIXES: &[&str] = &[
            "ness", "less", "able", "ible", "ment", "ity", "ize", "ise",
            "ization", "isation", "ful", "ish", "ship", "hood", "ward",
            "wards", "like", "wise", "ingly", "edly",
        ];
        for suf in PROD_SUFFIXES {
            if let Some(stem) = wl.strip_suffix(suf) {
                if stem.len() >= 3 {
                    if self.freq_of(stem) >= 30_000 {
                        return true;
                    }
                    let with_e = format!("{stem}e");
                    if self.freq_of(&with_e) >= 30_000 {
                        return true;
                    }
                    if let Some(y_stem) = stem.strip_suffix('i') {
                        let with_y = format!("{y_stem}y");
                        if self.freq_of(&with_y) >= 30_000 {
                            return true;
                        }
                    }
                }
            }
        }
        const PROD_PREFIXES: &[&str] = &[
            "un", "re", "pre", "post", "non", "sub", "super", "inter", "multi",
            "auto", "micro", "macro", "over", "under", "anti", "co", "de",
            "dis", "mis", "out", "hyper", "ultra", "meta", "pseudo", "semi",
        ];
        for pre in PROD_PREFIXES {
            if let Some(rest) = wl.strip_prefix(pre) {
                if rest.len() >= 4 && self.freq_of(rest) >= 20_000 {
                    return true;
                }
            }
        }
        false
    }

    /// Fast O(len) contextual Layer-1 suggestions (QWERTY + Phonetic + Bigrams, no edit-2 scan).
    /// Returns `(fixes, is_close_tie)`.
    pub fn suggest_fast_contextual(
        &self,
        word: &str,
        prev_word: Option<&str>,
        next_word: Option<&str>,
        max_results: usize,
    ) -> (Vec<Fix>, bool) {
        self.suggest_inner(word, prev_word, next_word, max_results, false)
    }

    /// Full ranked suggestions (Pass 1 + phonetic + length-filtered edit-2 scan).
    /// Called lazily on right-click via `spell::suggest()`.
    pub fn suggest(&self, word: &str, max_results: usize) -> Vec<Fix> {
        self.suggest_inner(word, None, None, max_results, true).0
    }

    fn suggest_inner(
        &self,
        word: &str,
        prev_word: Option<&str>,
        next_word: Option<&str>,
        max_results: usize,
        allow_edit2_scan: bool,
    ) -> (Vec<Fix>, bool) {
        let lower = word.replace('’', "'").to_ascii_lowercase();
        if lower.is_empty() || lower.len() > 48 {
            return (Vec::new(), false);
        }

        let input_chars: Vec<char> = lower.chars().collect();
        let mut seen_ids: HashSet<u32> = HashSet::new();
        let mut raw_cands: Vec<(usize, u64, u32)> = Vec::new();

        // Pass 1: O(len) CSR 1-delete + adjacent transpositions + O(1) phonetic bucket.
        let bytes = lower.as_bytes();
        let mut queries: Vec<u64> = Vec::with_capacity(bytes.len() * 2 + 2);
        queries.push(fnv1a_64(bytes));
        let mut buf = Vec::with_capacity(bytes.len());
        for i in 0..bytes.len() {
            buf.clear();
            buf.extend_from_slice(&bytes[..i]);
            buf.extend_from_slice(&bytes[i + 1..]);
            if let Ok(s) = std::str::from_utf8(&buf) {
                if let Some(&id) = self.exact.get(s) {
                    if seen_ids.insert(id) {
                        raw_cands.push((1, self.words[id as usize].1, id));
                    }
                }
            }
            queries.push(fnv1a_64(&buf));
        }
        if bytes.len() >= 2 {
            let mut trans = bytes.to_vec();
            for i in 0..bytes.len() - 1 {
                trans.swap(i, i + 1);
                if let Ok(s) = std::str::from_utf8(&trans) {
                    if let Some(&id) = self.exact.get(s) {
                        if seen_ids.insert(id) && s != lower {
                            raw_cands.push((1, self.words[id as usize].1, id));
                        }
                    }
                }
                trans.swap(i, i + 1);
            }
        }

        for h in queries {
            let Some(&(start, count)) = self.del1_index.get(&h) else { continue };
            let slice = &self.csr_ids[start as usize..start as usize + count as usize];
            for &id in slice {
                if !seen_ids.insert(id) {
                    continue;
                }
                let (ref cand, freq) = self.words[id as usize];
                if cand == &lower {
                    continue;
                }
                let dist = damerau_levenshtein(&input_chars, cand);
                if dist <= MAX_EDIT_DISTANCE {
                    raw_cands.push((dist, freq, id));
                }
            }
        }

        // O(1) phonetic lookup (catches 2-edit phonetic typos like recieve/definately/seperate).
        let pk_in = phonetic_key(&lower);
        if !pk_in.is_empty() {
            let ph_hash = fnv1a_64(pk_in.as_bytes());
            if let Some(&(start, count)) = self.phon_index.get(&ph_hash) {
                let slice = &self.phon_ids[start as usize..start as usize + count as usize];
                for &id in slice {
                    if !seen_ids.insert(id) {
                        continue;
                    }
                    let (ref cand, freq) = self.words[id as usize];
                    if cand == &lower {
                        continue;
                    }
                    let dist = damerau_levenshtein(&input_chars, cand);
                    if dist <= MAX_EDIT_DISTANCE {
                        raw_cands.push((dist, freq, id));
                    }
                }
            }
        }

        // Pass 2 (lazy only): length-filtered edit-2 scan when sparse.
        let edit1_count = raw_cands.iter().filter(|x| x.0 == 1).count();
        if allow_edit2_scan && edit1_count < 2 && input_chars.len() >= 3 {
            let limit = self.words.len().min(25_000);
            for id in 0..limit {
                let id_u32 = id as u32;
                if seen_ids.contains(&id_u32) {
                    continue;
                }
                let (ref cand, freq) = self.words[id];
                if cand.len().abs_diff(lower.len()) > 2 || cand == &lower {
                    continue;
                }
                let dist = damerau_levenshtein(&input_chars, cand);
                if dist <= MAX_EDIT_DISTANCE {
                    seen_ids.insert(id_u32);
                    raw_cands.push((dist, freq, id_u32));
                }
            }
        }

        // Layer 1 scoring: QWERTY keyboard distance + phonetic match + unigram + bigram context.
        let prev_l = prev_word.map(|w| w.replace('’', "'").to_ascii_lowercase());
        let next_l = next_word.map(|w| w.replace('’', "'").to_ascii_lowercase());

        let mut scored: Vec<(f32, u32)> = Vec::with_capacity(raw_cands.len());
        for (_dl, freq, id) in raw_cands {
            let cand = &self.words[id as usize].0;
            let qw = qwerty_damerau(&input_chars, cand);
            let phon_bonus = if !pk_in.is_empty() && phonetic_key(cand) == pk_in { 0.55 } else { 0.0 };
            let uni = ((freq as f64) + 10.0).log10() as f32 * 0.22;
            let bg_prev = prev_l
                .as_deref()
                .and_then(|p| self.bigrams.get(&bigram_hash(p, cand)))
                .map(|&f| ((f as f64) + 1.0).log10() as f32 * 0.35)
                .unwrap_or(0.0);
            let bg_next = next_l
                .as_deref()
                .and_then(|n| self.bigrams.get(&bigram_hash(cand, n)))
                .map(|&f| ((f as f64) + 1.0).log10() as f32 * 0.35)
                .unwrap_or(0.0);
            let score = qw * 1.45 - phon_bonus - uni - bg_prev - bg_next;
            scored.push((score, id));
        }

        scored.sort_by(|a, b| a.0.total_cmp(&b.0));

        let is_close_tie = scored.len() >= 2 && (scored[1].0 - scored[0].0) < 0.45;

        let is_all_upper =
            word.len() > 1 && word.chars().filter(|c| c.is_alphabetic()).all(|c| c.is_uppercase());
        let is_title = word.chars().next().is_some_and(|c| c.is_uppercase());

        let fixes = scored
            .into_iter()
            .take(max_results)
            .map(|(_, id)| {
                let base = &self.words[id as usize].0;
                let formatted = if is_all_upper {
                    base.to_uppercase()
                } else if is_title {
                    capitalize_first(base)
                } else {
                    base.clone()
                };
                Fix { label: formatted.clone(), replacement: formatted }
            })
            .collect();

        (fixes, is_close_tie)
    }
}

fn build_csr(mut pairs: Vec<(u64, u32)>, max_per_bucket: u16) -> (HashMap<u64, (u32, u16)>, Vec<u32>) {
    pairs.sort_unstable_by_key(|&(h, id)| (h, id));
    pairs.dedup();

    let mut index = HashMap::with_capacity(pairs.len() / 2);
    let mut ids = Vec::with_capacity(pairs.len());
    let mut i = 0;
    while i < pairs.len() {
        let h = pairs[i].0;
        let start = ids.len() as u32;
        let mut count = 0u16;
        while i < pairs.len() && pairs[i].0 == h {
            if count < max_per_bucket {
                ids.push(pairs[i].1);
                count += 1;
            }
            i += 1;
        }
        index.insert(h, (start, count));
    }
    index.shrink_to_fit();
    ids.shrink_to_fit();
    (index, ids)
}

#[inline]
fn bigram_hash(w1: &str, w2: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in w1.bytes().map(|c| c.to_ascii_lowercase()) {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h ^= b' ' as u64;
    h = h.wrapping_mul(0x100000001b3);
    for b in w2.bytes().map(|c| c.to_ascii_lowercase()) {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

#[inline]
fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Compact Metaphone-style English phonetic skeleton.
fn phonetic_key(word: &str) -> String {
    let mut w: String = word.bytes().filter(|b| b.is_ascii_alphabetic()).map(|b| (b.to_ascii_lowercase()) as char).collect();
    if w.is_empty() {
        return String::new();
    }
    for (pat, rep) in [
        ("ph", "f"), ("gh", ""), ("kn", "n"), ("wr", "r"), ("wh", "w"),
        ("ck", "k"), ("qu", "kw"), ("tion", "shn"), ("sion", "shn"),
        ("cie", "se"), ("ei", "ie"), ("ie", "i"), ("ee", "i"), ("ea", "i"),
        ("oo", "u"), ("ou", "u"), ("ow", "o"), ("aw", "o"), ("c", "k"),
        ("z", "s"), ("x", "ks"), ("y", "i"),
    ] {
        if w.contains(pat) {
            w = w.replace(pat, rep);
        }
    }
    let mut dedup = String::with_capacity(w.len());
    let mut last = '\0';
    for ch in w.chars() {
        if ch != last {
            dedup.push(ch);
            last = ch;
        }
    }
    let mut out = String::with_capacity(dedup.len());
    for (i, ch) in dedup.chars().enumerate() {
        if i == 0 || !matches!(ch, 'a' | 'e' | 'i' | 'o' | 'u') {
            out.push(ch);
        }
    }
    out
}

#[inline]
fn qwerty_pos(c: char) -> Option<(f32, f32)> {
    match c {
        'q' => Some((0.0, 0.0)), 'w' => Some((0.0, 1.0)), 'e' => Some((0.0, 2.0)),
        'r' => Some((0.0, 3.0)), 't' => Some((0.0, 4.0)), 'y' => Some((0.0, 5.0)),
        'u' => Some((0.0, 6.0)), 'i' => Some((0.0, 7.0)), 'o' => Some((0.0, 8.0)),
        'p' => Some((0.0, 9.0)),
        'a' => Some((1.0, 0.3)), 's' => Some((1.0, 1.3)), 'd' => Some((1.0, 2.3)),
        'f' => Some((1.0, 3.3)), 'g' => Some((1.0, 4.3)), 'h' => Some((1.0, 5.3)),
        'j' => Some((1.0, 6.3)), 'k' => Some((1.0, 7.3)), 'l' => Some((1.0, 8.3)),
        'z' => Some((2.0, 0.8)), 'x' => Some((2.0, 1.8)), 'c' => Some((2.0, 2.8)),
        'v' => Some((2.0, 3.8)), 'b' => Some((2.0, 4.8)), 'n' => Some((2.0, 5.8)),
        'm' => Some((2.0, 6.8)),
        _ => None,
    }
}

#[inline]
fn key_sub_cost(a: char, b: char) -> f32 {
    if a == b {
        return 0.0;
    }
    if let (Some((r1, c1)), Some((r2, c2))) = (qwerty_pos(a), qwerty_pos(b)) {
        let d = ((r1 - r2).powi(2) + (c1 - c2).powi(2)).sqrt();
        if d <= 1.25 {
            return 0.45;
        }
        if d <= 2.1 {
            return 0.75;
        }
    }
    1.0
}

fn qwerty_damerau(a: &[char], b_str: &str) -> f32 {
    let b: Vec<char> = b_str.chars().collect();
    let m = a.len();
    let n = b.len();
    if m == 0 {
        return n as f32;
    }
    if n == 0 {
        return m as f32;
    }
    let mut prev2 = vec![0.0f32; n + 1];
    let mut prev1: Vec<f32> = (0..=n).map(|x| x as f32).collect();
    let mut curr = vec![0.0f32; n + 1];

    for i in 1..=m {
        curr[0] = i as f32;
        for j in 1..=n {
            let sub = key_sub_cost(a[i - 1], b[j - 1]);
            let mut val = (prev1[j] + 1.0).min(curr[j - 1] + 1.0).min(prev1[j - 1] + sub);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                val = val.min(prev2[j - 2] + 0.55);
            }
            curr[j] = val;
        }
        std::mem::swap(&mut prev2, &mut prev1);
        std::mem::swap(&mut prev1, &mut curr);
    }
    prev1[n]
}

/// Optimal String Alignment (restricted Damerau-Levenshtein) distance with transpositions.
fn damerau_levenshtein(a: &[char], b_str: &str) -> usize {
    let b: Vec<char> = b_str.chars().collect();
    let m = a.len();
    let n = b.len();
    if m == 0 {
        return n;
    }
    if n == 0 {
        return m;
    }
    let mut prev2 = vec![0usize; n + 1];
    let mut prev1: Vec<usize> = (0..=n).collect();
    let mut curr = vec![0usize; n + 1];

    for i in 1..=m {
        curr[0] = i;
        let mut row_min = i;
        for j in 1..=n {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut val = (prev1[j] + 1).min(curr[j - 1] + 1).min(prev1[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                val = val.min(prev2[j - 2] + 1);
            }
            curr[j] = val;
            if val < row_min {
                row_min = val;
            }
        }
        if row_min > MAX_EDIT_DISTANCE {
            return MAX_EDIT_DISTANCE + 1;
        }
        std::mem::swap(&mut prev2, &mut prev1);
        std::mem::swap(&mut prev1, &mut curr);
    }
    prev1[n]
}

fn capitalize_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}
