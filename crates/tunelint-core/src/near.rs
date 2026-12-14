//! Near-duplicate detection: MinHash signatures (one-permutation hashing with
//! densification) over word shingles, with
//! locality-sensitive hashing to find candidates without comparing all pairs.
//!
//! Two records count as near-duplicates when they are similar as a whole and
//! what the model is trained to say is similar too. The second condition keeps
//! apart records that share a long context but ask and answer different
//! things.
//!
//! Each record costs a fixed amount of memory (two signatures of 120 and 32
//! bytes plus up to `BANDS` bucket entries), whatever its length.

use std::collections::HashMap;

use serde_json::{Map, Value};
use xxhash_rust::xxh3::xxh3_64;

use crate::{schema, Loc};

const BANDS: usize = 12;
const ROWS: usize = 5;
const PERMS: usize = BANDS * ROWS;
/// Words per shingle.
const SHINGLE: usize = 3;
/// Shorter records are left to the exact and normalized duplicate rules:
/// with so few shingles a similarity estimate means little.
const MIN_TOKENS: usize = 8;

const fn splitmix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Size of the signature of the target text.
const TARGET_PERMS: usize = 32;
/// Share of the target signature that must agree. Lower than the usual
/// threshold for the whole record: this is a coarse veto, not the measure.
const TARGET_AGREEMENT: usize = TARGET_PERMS / 2;

pub(crate) struct Signature {
    whole: [u32; PERMS],
    /// Signature of the words the model is trained to produce, if any.
    target: Option<[u8; TARGET_PERMS]>,
}

/// Builds the signature of a record, or `None` if it has too little text.
pub(crate) fn signature(record: &Map<String, Value>) -> Option<Signature> {
    let mut tokens = Vec::new();
    let mut word = String::new();
    for (key, value) in record {
        collect_tokens(key, value, &mut tokens, &mut word);
    }
    if tokens.len() < MIN_TOKENS {
        return None;
    }
    let shingles = tokens
        .windows(SHINGLE)
        .map(|window| window.iter().fold(0, |acc, token| splitmix(acc ^ token)));
    let whole = min_hash(shingles)?;

    tokens.clear();
    schema::targets(record, &mut |text| tokenize(text, &mut tokens, &mut word));
    // Single words rather than shingles: answers are often a few words long.
    let target = min_hash::<TARGET_PERMS>(tokens.iter().map(|token| splitmix(*token)))
        .map(|mins| mins.map(|hash| hash as u8));

    Some(Signature { whole, target })
}

/// One-permutation MinHash: each item is hashed once and lands in one of `N`
/// buckets, which keeps its minimum. This is about `N` times cheaper than
/// running a separate hash function per signature slot. `None` if there are
/// no items.
fn min_hash<const N: usize>(items: impl Iterator<Item = u64>) -> Option<[u32; N]> {
    let mut mins = [u32::MAX; N];
    let mut filled = [false; N];
    for item in items {
        let bucket = (((item >> 32) * N as u64) >> 32) as usize;
        mins[bucket] = mins[bucket].min(item as u32);
        filled[bucket] = true;
    }
    if !filled.contains(&true) {
        return None;
    }

    // Densification: an empty bucket borrows from the nearest filled one to its
    // right (wrapping), offset by the distance so borrowed values stay distinct.
    // Two inputs with the same items still get the same signature.
    Some(std::array::from_fn(|bucket| {
        let distance = (0..N)
            .find(|d| filled[(bucket + d) % N])
            .expect("a bucket is filled");
        mins[(bucket + distance) % N].wrapping_add((distance as u32).wrapping_mul(0x9E37_79B1))
    }))
}

/// Hashes every word of `text`, lowercased.
fn tokenize(text: &str, tokens: &mut Vec<u64>, word: &mut String) {
    for part in text.split(|c: char| !c.is_alphanumeric()) {
        if part.is_empty() {
            continue;
        }
        word.clear();
        word.extend(part.chars().flat_map(char::to_lowercase));
        tokens.push(xxh3_64(word.as_bytes()));
    }
}

/// Collects the words of every string under `value`.
///
/// Role names are skipped, and so are system messages: a system prompt shared
/// by a whole dataset would otherwise make all of its records look alike.
fn collect_tokens(key: &str, value: &Value, tokens: &mut Vec<u64>, word: &mut String) {
    match value {
        Value::String(text) => {
            if !matches!(key, "role" | "from") {
                tokenize(text, tokens, word);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_tokens(key, item, tokens, word);
            }
        }
        Value::Object(map) => {
            let role = map.get("role").or_else(|| map.get("from"));
            if role
                .and_then(Value::as_str)
                .and_then(schema::canonical_role)
                == Some("system")
            {
                return;
            }
            for (key, item) in map {
                collect_tokens(key, item, tokens, word);
            }
        }
        _ => {}
    }
}

#[derive(Default)]
pub(crate) struct NearIndex {
    /// Band key -> index of the first record that produced it.
    buckets: HashMap<u64, u32>,
    /// Signatures truncated to 16 bits per hash; enough to estimate similarity.
    signatures: Vec<[u16; PERMS]>,
    targets: Vec<Option<[u8; TARGET_PERMS]>>,
    locations: Vec<Loc>,
}

impl NearIndex {
    /// The most similar indexed record that shares a band with `signature`
    /// and has a similar target, with its estimated Jaccard similarity.
    pub(crate) fn best_match(&self, signature: &Signature) -> Option<(Loc, f64)> {
        let short = truncate(signature);
        let mut best: Option<(u32, usize)> = None;
        for key in band_keys(signature) {
            let Some(&candidate) = self.buckets.get(&key) else {
                continue;
            };
            if best.is_some_and(|(seen, _)| seen == candidate) {
                continue;
            }
            let targets_agree = match (&self.targets[candidate as usize], &signature.target) {
                (Some(a), Some(b)) => {
                    a.iter().zip(b).filter(|(a, b)| a == b).count() >= TARGET_AGREEMENT
                }
                (None, None) => true,
                _ => false,
            };
            if !targets_agree {
                continue;
            }
            let agree = self.signatures[candidate as usize]
                .iter()
                .zip(&short)
                .filter(|(a, b)| a == b)
                .count();
            if best.is_none_or(|(_, most)| agree > most) {
                best = Some((candidate, agree));
            }
        }
        best.map(|(index, agree)| (self.locations[index as usize], agree as f64 / PERMS as f64))
    }

    pub(crate) fn insert(&mut self, signature: &Signature, location: Loc) {
        let index = self.signatures.len() as u32;
        self.signatures.push(truncate(signature));
        self.targets.push(signature.target);
        self.locations.push(location);
        for key in band_keys(signature) {
            self.buckets.entry(key).or_insert(index);
        }
    }
}

fn truncate(signature: &Signature) -> [u16; PERMS] {
    signature.whole.map(|hash| hash as u16)
}

fn band_keys(signature: &Signature) -> impl Iterator<Item = u64> + '_ {
    signature
        .whole
        .chunks_exact(ROWS)
        .enumerate()
        .map(|(band, rows)| {
            rows.iter()
                .fold(band as u64, |key, &hash| splitmix(key ^ u64::from(hash)))
        })
}
