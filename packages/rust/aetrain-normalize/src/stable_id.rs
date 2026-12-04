//! Stable, explicitly specified hashing for persisted identifiers.
//!
//! City, station and service-pattern IDs are persisted and appear in URLs, so
//! the hash behind them must never change. They were originally minted with
//! `std::collections::hash_map::DefaultHasher`, whose algorithm the standard
//! library does not guarantee. This module pins the exact algorithm it
//! currently implements: SipHash-1-3 with keys `k0 = k1 = 0`, fed with the
//! UTF-8 bytes of the string followed by a single `0xFF` byte (what
//! `<str as Hash>::hash` writes).

/// SipHash-1-3 (1 compression round, 3 finalization rounds) over `data`.
pub fn siphash13(k0: u64, k1: u64, data: &[u8]) -> u64 {
    let mut v0 = k0 ^ 0x736f_6d65_7073_6575;
    let mut v1 = k1 ^ 0x646f_7261_6e64_6f6d;
    let mut v2 = k0 ^ 0x6c79_6765_6e65_7261;
    let mut v3 = k1 ^ 0x7465_6462_7974_6573;

    #[inline(always)]
    fn round(v0: &mut u64, v1: &mut u64, v2: &mut u64, v3: &mut u64) {
        *v0 = v0.wrapping_add(*v1);
        *v1 = v1.rotate_left(13);
        *v1 ^= *v0;
        *v0 = v0.rotate_left(32);
        *v2 = v2.wrapping_add(*v3);
        *v3 = v3.rotate_left(16);
        *v3 ^= *v2;
        *v0 = v0.wrapping_add(*v3);
        *v3 = v3.rotate_left(21);
        *v3 ^= *v0;
        *v2 = v2.wrapping_add(*v1);
        *v1 = v1.rotate_left(17);
        *v1 ^= *v2;
        *v2 = v2.rotate_left(32);
    }

    let mut chunks = data.chunks_exact(8);
    for chunk in &mut chunks {
        let mut word = [0u8; 8];
        word.copy_from_slice(chunk);
        let m = u64::from_le_bytes(word);
        v3 ^= m;
        round(&mut v0, &mut v1, &mut v2, &mut v3);
        v0 ^= m;
    }

    let remainder = chunks.remainder();
    let mut last = (data.len() as u64 & 0xff) << 56;
    for (index, byte) in remainder.iter().enumerate() {
        last |= u64::from(*byte) << (8 * index);
    }
    v3 ^= last;
    round(&mut v0, &mut v1, &mut v2, &mut v3);
    v0 ^= last;

    v2 ^= 0xff;
    for _ in 0..3 {
        round(&mut v0, &mut v1, &mut v2, &mut v3);
    }
    v0 ^ v1 ^ v2 ^ v3
}

/// Lower 32 bits of the pinned hash of `input`, as 8 lowercase hex digits.
///
/// Byte-for-byte equivalent to the historical
/// `DefaultHasher` + `str::hash` implementation.
pub fn stable_hash(input: &str) -> String {
    let mut bytes = Vec::with_capacity(input.len() + 1);
    bytes.extend_from_slice(input.as_bytes());
    bytes.push(0xff);
    let hash = siphash13(0, 0, &bytes);
    format!("{:08x}", (hash & 0xffff_ffff) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::{Hash, Hasher};

    fn legacy_default_hasher(input: &str) -> String {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        input.hash(&mut hasher);
        format!("{:08x}", (hasher.finish() & 0xffff_ffff) as u32)
    }

    const GOLDEN: &[(&str, &str)] = &[
        ("", "23c53def"),
        ("a", "a4f0e9f3"),
        ("paris", "fa4bd5b6"),
        ("paris-gare-de-lyon", "0fa0154b"),
        ("lyon part dieu", "584b62cb"),
        ("fr:87686006", "22b794cd"),
        ("Saint-Étienne-du-Rouvray", "b77d6180"),
        ("Zürich Hauptbahnhof", "2c294f4b"),
        ("東京駅", "cef10436"),
        ("København H / Copenhagen Central 🚆", "eb3c48c6"),
    ];

    /// Golden values captured from the historical `DefaultHasher` implementation
    /// before it was replaced. These must never change: IDs are persisted.
    #[test]
    fn matches_golden_values() {
        for (input, expected) in GOLDEN {
            assert_eq!(stable_hash(input), *expected, "input {input:?}");
        }
    }

    /// Guards the migration from `DefaultHasher` to the pinned SipHash-1-3.
    /// Can be removed if std ever changes `DefaultHasher`'s algorithm.
    #[test]
    fn equals_default_hasher_on_generated_strings() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let alphabet: Vec<char> = "abcdefghijklmnopqrstuvwxyz0123456789-: éüñ東京🚆"
            .chars()
            .collect();
        for case in 0..600 {
            let len = case % 41;
            let mut value = String::new();
            for _ in 0..len {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                value.push(alphabet[(state % alphabet.len() as u64) as usize]);
            }
            assert_eq!(
                stable_hash(&value),
                legacy_default_hasher(&value),
                "{value:?}"
            );
        }
    }
}
