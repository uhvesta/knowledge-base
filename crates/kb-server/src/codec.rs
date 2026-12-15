//! Compressing what goes between kb and a vault's server.
//!
//! Small bodies go as they are, since compressing them costs more than it
//! saves. Middling ones use LZ4, which is nearly free to pack and unpack.
//! Large ones use zstd, which packs far tighter for a little more work.
//! The CLI asks for both (`Accept-Encoding: zstd, lz4`); browsers ask for
//! zstd at most, and get it for anything worth compressing.

use std::io::{Read, Write};

/// Bodies smaller than this go as they are.
pub const SMALL: usize = 1024;

/// Bodies up to this size use LZ4 when the other side takes it.
pub const MIDDLING: usize = 256 * 1024;

/// The most a compressed body may unpack to, so a small request can't
/// fill the server's memory.
pub const MAX_UNPACKED: u64 = 256 * 1024 * 1024;

/// What `Accept-Encoding` asks for, as this module reads it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Accepts {
    pub zstd: bool,
    pub lz4: bool,
}

impl Accepts {
    /// Reads an `Accept-Encoding` header, such as `gzip, zstd;q=0.9, lz4`.
    pub fn parse(header: &str) -> Accepts {
        let mut accepts = Accepts::default();
        for part in header.split(',') {
            let mut bits = part.split(';');
            let name = bits.next().unwrap_or_default().trim().to_ascii_lowercase();
            let refused = bits.any(|b| {
                let b = b.trim();
                b.strip_prefix("q=").and_then(|q| q.trim().parse::<f32>().ok()) == Some(0.0)
            });
            if refused {
                continue;
            }
            match name.as_str() {
                "zstd" => accepts.zstd = true,
                "lz4" => accepts.lz4 = true,
                _ => {}
            }
        }
        accepts
    }

    /// The header kb sends.
    pub const HEADER: &'static str = "zstd, lz4";
}

/// The encoding for a body of `len` bytes, if it's worth one.
pub fn choose(len: usize, accepts: Accepts) -> Option<&'static str> {
    if len < SMALL {
        return None;
    }
    match (accepts.lz4, accepts.zstd) {
        (true, true) if len <= MIDDLING => Some("lz4"),
        (_, true) => Some("zstd"),
        (true, false) => Some("lz4"),
        (false, false) => None,
    }
}

/// Packs `body` as `encoding` (`zstd` or `lz4`).
pub fn encode(encoding: &str, body: &[u8]) -> std::io::Result<Vec<u8>> {
    match encoding {
        "zstd" => zstd::encode_all(body, 3),
        "lz4" => {
            let mut packer = lz4_flex::frame::FrameEncoder::new(Vec::with_capacity(body.len() / 2));
            packer.write_all(body)?;
            packer.finish().map_err(std::io::Error::other)
        }
        other => Err(std::io::Error::other(format!("kb doesn't pack {other}"))),
    }
}

/// Unpacks a body sent as `encoding`, or returns it as it is for none.
pub fn decode(encoding: Option<&str>, body: &[u8]) -> std::io::Result<Vec<u8>> {
    decode_within(encoding, body, MAX_UNPACKED)
}

fn decode_within(encoding: Option<&str>, body: &[u8], max: u64) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    match encoding.map(|e| e.trim().to_ascii_lowercase()).as_deref() {
        None | Some("") | Some("identity") => return Ok(body.to_vec()),
        Some("zstd") => {
            zstd::stream::read::Decoder::new(body)?
                .take(max + 1)
                .read_to_end(&mut out)?;
        }
        Some("lz4") => {
            lz4_flex::frame::FrameDecoder::new(body)
                .take(max + 1)
                .read_to_end(&mut out)?;
        }
        Some(other) => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("kb can't unpack a body sent as {other}"),
            ));
        }
    }
    if out.len() as u64 > max {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("the body unpacks to more than {} MB", max / (1024 * 1024)),
        ));
    }
    Ok(out)
}

/// Packs `body` for a peer that accepts `accepts`: the encoding used, if
/// any, and the bytes to send.
pub fn pack(body: Vec<u8>, accepts: Accepts) -> (Option<&'static str>, Vec<u8>) {
    match choose(body.len(), accepts) {
        Some(encoding) => match encode(encoding, &body) {
            // Already-packed data can come out bigger; then send it as it is.
            Ok(packed) if packed.len() < body.len() => (Some(encoding), packed),
            _ => (None, body),
        },
        None => (None, body),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(len: usize) -> Vec<u8> {
        "Each vault is a git repository. ".bytes().cycle().take(len).collect()
    }

    #[test]
    fn picks_by_size_and_what_the_peer_takes() {
        let both = Accepts::parse("zstd, lz4");
        assert_eq!(choose(100, both), None);
        assert_eq!(choose(10_000, both), Some("lz4"));
        assert_eq!(choose(1_000_000, both), Some("zstd"));
        let browser = Accepts::parse("gzip, deflate, br, zstd");
        assert_eq!(choose(10_000, browser), Some("zstd"));
        assert_eq!(choose(10_000, Accepts::parse("gzip")), None);
        assert_eq!(choose(10_000, Accepts::parse("lz4;q=0, zstd")), Some("zstd"));
    }

    #[test]
    fn round_trips_both_ways() {
        for (len, want) in [(10, None), (10_000, Some("lz4")), (2_000_000, Some("zstd"))] {
            let body = text(len);
            let (encoding, packed) = pack(body.clone(), Accepts::parse(Accepts::HEADER));
            assert_eq!(encoding, want);
            if encoding.is_some() {
                assert!(packed.len() < body.len() / 4, "{len}: {} bytes", packed.len());
            }
            assert_eq!(decode(encoding, &packed).unwrap(), body);
        }
        assert!(decode(Some("brotli"), b"x").is_err());
    }

    #[test]
    fn refuses_a_body_that_unpacks_too_far() {
        for encoding in ["zstd", "lz4"] {
            let bomb = encode(encoding, &vec![0u8; 3 * 1024 * 1024]).unwrap();
            assert!(decode_within(Some(encoding), &bomb, 2 * 1024 * 1024).is_err());
            assert_eq!(
                decode_within(Some(encoding), &bomb, 4 * 1024 * 1024).unwrap().len(),
                3 * 1024 * 1024
            );
        }
    }
}
