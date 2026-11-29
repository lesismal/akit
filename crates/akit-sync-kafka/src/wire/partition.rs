//! Where a keyed record goes (fit's `partition.go`): the Java client's default partitioner.

/// The partition of `key` among `n`, as Kafka's Java client's default partitioner places keyed
/// records: murmur2 of the key, its sign bit cleared, modulo `n`. Records written by akit, fit
/// and Java clients with the same key land together.
#[must_use]
pub fn partition_for(key: &[u8], n: i32) -> i32 {
    if n <= 0 {
        return 0;
    }
    (murmur2(key) & 0x7fff_ffff).rem_euclid(n)
}

/// Kafka's murmur2 (`org.apache.kafka.common.utils.Utils`).
#[must_use]
pub fn murmur2(data: &[u8]) -> i32 {
    const SEED: u32 = 0x9747_b28c;
    const M: u32 = 0x5bd1_e995;
    const R: u32 = 24;
    let n = data.len();
    #[allow(clippy::cast_possible_truncation)]
    let mut h = SEED ^ (n as u32);
    let mut chunks = data.chunks_exact(4);
    for c in &mut chunks {
        let mut k = u32::from_le_bytes(c.try_into().unwrap_or([0; 4]));
        k = k.wrapping_mul(M);
        k ^= k >> R;
        k = k.wrapping_mul(M);
        h = h.wrapping_mul(M);
        h ^= k;
    }
    let tail = chunks.remainder();
    if let Some(&b) = tail.get(2) {
        h ^= u32::from(b) << 16;
    }
    if let Some(&b) = tail.get(1) {
        h ^= u32::from(b) << 8;
    }
    if let Some(&b) = tail.first() {
        h ^= u32::from(b);
        h = h.wrapping_mul(M);
    }
    h ^= h >> 13;
    h = h.wrapping_mul(M);
    h ^= h >> 15;
    #[allow(clippy::cast_possible_wrap)]
    let out = h as i32;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Java client's values (`UtilsTest.testMurmur2`), as fit's test has them.
    #[test]
    fn java_vectors() {
        for (key, want) in [
            ("21", -973_932_308),
            ("foobar", -790_332_482),
            ("a-little-bit-long-string", -985_981_536),
            ("a-little-bit-longer-string", -1_486_304_829),
            (
                "lkjh234lh9fiuh90y23oiuhsafujhadof229phr9h19h89h8",
                -58_897_971,
            ),
            ("abc", 479_470_107),
        ] {
            assert_eq!(murmur2(key.as_bytes()), want, "{key}");
        }
        assert_eq!(partition_for(b"x", 0), 0);
        assert!((0..7).contains(&partition_for(b"foobar", 7)));
    }
}
