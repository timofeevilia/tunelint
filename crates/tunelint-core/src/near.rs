//! Near-duplicate detection: MinHash signatures (one-permutation hashing with
//! densification) over word shingles, with
//! locality-sensitive hashing to find candidates without comparing all pairs.
//!
//! Each record costs a fixed amount of memory (a 120-byte signature plus up to
//! `BANDS` bucket entries), whatever its length.

use std::collections::HashMap;

use serde_json::Value;
use xxhash_rust::xxh3::xxh3_64;

use crate::Loc;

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

pub(crate) struct Signature([u32; PERMS]);

/// Builds the signature of a record, or `None` if it has too little text.
pub(crate) fn signature(record: &Value) -> Option<Signature> {
    let mut tokens = Vec::new();
    let mut word = String::new();
    collect_tokens(record, &mut tokens, &mut word);
    if tokens.len() < MIN_TOKENS {
        return None;
    }

    // One-permutation hashing: each shingle is hashed once and lands in one
    // of `PERMS` buckets, which keeps its minimum. This is about `PERMS` times
    // cheaper than running a separate hash function per signature slot.
    let mut mins = [u32::MAX; PERMS];
    let mut filled = [false; PERMS];
    for window in tokens.windows(SHINGLE) {
        let shingle = window.iter().fold(0, |acc, token| splitmix(acc ^ token));
        let bucket = (((shingle >> 32) * PERMS as u64) >> 32) as usize;
        mins[bucket] = mins[bucket].min(shingle as u32);
        filled[bucket] = true;
    }

    // Densification: an empty bucket borrows from the nearest filled one to its
    // right (wrapping), offset by the distance so borrowed values stay distinct.
    // Two records with the same shingles still get the same signature.
    let dense = std::array::from_fn(|bucket| {
        let distance = (0..PERMS)
            .find(|d| filled[(bucket + d) % PERMS])
            .expect("at least one shingle, so at least one filled bucket");
        mins[(bucket + distance) % PERMS].wrapping_add((distance as u32).wrapping_mul(0x9E37_79B1))
    });
    Some(Signature(dense))
}

/// Hashes every word of every string in the record, lowercased.
///
/// Role names are skipped, and so are system and developer messages: a system
/// prompt shared by a whole dataset would otherwise make all of its records
/// look alike.
fn collect_tokens(value: &Value, tokens: &mut Vec<u64>, word: &mut String) {
    match value {
        Value::String(text) => {
            for part in text.split(|c: char| !c.is_alphanumeric()) {
                if part.is_empty() {
                    continue;
                }
                word.clear();
                word.extend(part.chars().flat_map(char::to_lowercase));
                tokens.push(xxh3_64(word.as_bytes()));
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_tokens(item, tokens, word);
            }
        }
        Value::Object(map) => {
            if matches!(
                map.get("role").and_then(Value::as_str),
                Some("system" | "developer")
            ) {
                return;
            }
            for (key, item) in map {
                if key != "role" {
                    collect_tokens(item, tokens, word);
                }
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
    locations: Vec<Loc>,
}

impl NearIndex {
    /// The most similar indexed record that shares a band with `signature`,
    /// with its estimated Jaccard similarity.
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
        self.locations.push(location);
        for key in band_keys(signature) {
            self.buckets.entry(key).or_insert(index);
        }
    }
}

fn truncate(signature: &Signature) -> [u16; PERMS] {
    signature.0.map(|hash| hash as u16)
}

fn band_keys(signature: &Signature) -> impl Iterator<Item = u64> + '_ {
    signature
        .0
        .chunks_exact(ROWS)
        .enumerate()
        .map(|(band, rows)| {
            rows.iter()
                .fold(band as u64, |key, &hash| splitmix(key ^ u64::from(hash)))
        })
}
