//! A record batch's codec (fit's `compress.go`): gzip from akio-deflate, Snappy from akio-snappy
//! (xerial's framing written, as the Java client writes it; raw or framed read), LZ4 from
//! akio-lz4 (its frame format) and zstd from akio-zstd, each decompression bounded before it
//! allocates.

use std::fmt;

/// A record batch's codec, as its attributes number it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Compression {
    /// None.
    #[default]
    None,
    /// gzip.
    Gzip,
    /// Snappy (xerial's framing, as the Java client writes it).
    Snappy,
    /// LZ4 (its frame format).
    Lz4,
    /// zstd.
    Zstd,
}

const NAMES: [&str; 5] = ["none", "gzip", "snappy", "lz4", "zstd"];

impl Compression {
    /// The codec of a batch's attributes' low three bits.
    #[must_use]
    pub fn of(bits: i16) -> Option<Compression> {
        Some(match bits & 0x07 {
            0 => Compression::None,
            1 => Compression::Gzip,
            2 => Compression::Snappy,
            3 => Compression::Lz4,
            4 => Compression::Zstd,
            _ => return None,
        })
    }

    /// The codec's number in a batch's attributes.
    #[must_use]
    pub fn bits(self) -> i16 {
        match self {
            Compression::None => 0,
            Compression::Gzip => 1,
            Compression::Snappy => 2,
            Compression::Lz4 => 3,
            Compression::Zstd => 4,
        }
    }

    /// A codec's name: `none` (or empty), `gzip`, `snappy`, `lz4` or `zstd`.
    ///
    /// # Errors
    ///
    /// Another name.
    pub fn parse(s: &str) -> Result<Compression, String> {
        if s.is_empty() {
            return Ok(Compression::None);
        }
        NAMES
            .iter()
            .position(|n| n.eq_ignore_ascii_case(s))
            .and_then(|i| Compression::of(i16::try_from(i).unwrap_or(-1)))
            .ok_or_else(|| {
                format!("kafka: unknown compression {s:?} (none, gzip, snappy, lz4, zstd)")
            })
    }
}

impl fmt::Display for Compression {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(
            NAMES
                .get(usize::from(self.bits().unsigned_abs()))
                .copied()
                .unwrap_or("?"),
        )
    }
}

/// A batch whose records, decompressed, pass the limit.
pub(crate) const TOO_LARGE: &str = "decompressed records past the limit";

/// `src` compressed with `c` at `level` (0 for the codec's default; gzip 1 to 9, zstd 1 to 22;
/// Snappy and LZ4 have one level).
///
/// # Errors
///
/// None today; the signature keeps room for a codec that can refuse.
pub fn compress(c: Compression, level: i32, src: &[u8]) -> Result<Vec<u8>, String> {
    let level = u32::try_from(level).unwrap_or(0);
    match c {
        Compression::None => Ok(src.to_vec()),
        Compression::Gzip => {
            let l = if level == 0 {
                akio_deflate::Level::DEFAULT
            } else {
                akio_deflate::Level::new(level)
            };
            Ok(akio_deflate::compress(akio_deflate::Format::Gzip, l, src))
        }
        Compression::Zstd => {
            let l = if level == 0 {
                akio_zstd::Level::DEFAULT
            } else {
                akio_zstd::Level::new(level)
            };
            Ok(akio_zstd::compress(l, src))
        }
        Compression::Snappy => Ok(akio_snappy::compress_xerial(src)),
        Compression::Lz4 => Ok(akio_lz4::compress_frame(src)),
    }
}

/// `src` decompressed, at most `limit` bytes.
///
/// # Errors
///
/// Data that does not decompress, or more than `limit` bytes.
pub(crate) fn decompress(c: Compression, src: &[u8], limit: usize) -> Result<Vec<u8>, String> {
    let out = match c {
        Compression::None => src.to_vec(),
        Compression::Gzip => akio_deflate::decompress(akio_deflate::Format::Gzip, src, limit)
            .map_err(|e| e.to_string())?,
        Compression::Zstd => akio_zstd::decompress(src, limit).map_err(|e| e.to_string())?,
        Compression::Snappy => {
            akio_snappy::decompress_any(src, limit).map_err(|e| e.to_string())?
        }
        Compression::Lz4 => akio_lz4::decompress_frame(src, limit).map_err(|e| e.to_string())?,
    };
    if out.len() > limit {
        return Err(TOO_LARGE.to_owned());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn codecs() {
        let data = b"the quick brown fox ".repeat(500);
        for c in [
            Compression::None,
            Compression::Gzip,
            Compression::Snappy,
            Compression::Lz4,
            Compression::Zstd,
        ] {
            for level in [0, 1, 9] {
                let z = compress(c, level, &data).unwrap();
                assert_eq!(decompress(c, &z, data.len()).unwrap(), data, "{c} {level}");
                if c != Compression::None {
                    assert!(decompress(c, &z, data.len() - 1).is_err(), "{c}: the limit");
                    assert!(z.len() < data.len() / 10);
                }
            }
        }
        // Raw Snappy, as some clients write it, is read too.
        let raw = akio_snappy::compress(&data);
        assert_eq!(
            decompress(Compression::Snappy, &raw, data.len()).unwrap(),
            data
        );
        for c in [Compression::Snappy, Compression::Lz4] {
            assert!(decompress(c, b"not compressed", 100).is_err(), "{c}");
        }
        assert!(decompress(Compression::Gzip, b"not gzip", 100).is_err());
        assert_eq!(Compression::parse("LZ4"), Ok(Compression::Lz4));
        assert_eq!(Compression::parse(""), Ok(Compression::None));
        assert!(Compression::parse("brotli").is_err());
        assert_eq!(Compression::of(7), None);
        assert_eq!(Compression::Zstd.to_string(), "zstd");
    }
}
