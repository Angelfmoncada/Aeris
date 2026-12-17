//! Binary media frames: magic "AM" | version u8 = 1 | kind u8 | header_len u32 BE | JSON header | payload.

use serde::Serialize;
use serde::de::DeserializeOwned;

pub const MAGIC: &[u8; 2] = b"AM";
pub const VERSION: u8 = 1;
pub const PREFIX_LEN: usize = 8;
pub const MAX_HEADER_BYTES: usize = 16 * 1024;
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum MediaKind {
    ScreenFrame = 1,
    AudioIn = 2,
    AudioOut = 3,
}

impl MediaKind {
    pub fn from_u8(value: u8) -> Option<Self> {
        match value {
            1 => Some(Self::ScreenFrame),
            2 => Some(Self::AudioIn),
            3 => Some(Self::AudioOut),
            _ => None,
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum MediaError {
    #[error("media frame too short")]
    TooShort,
    #[error("media frame too large")]
    TooLarge,
    #[error("bad media magic")]
    BadMagic,
    #[error("unsupported media version {0}")]
    Version(u8),
    #[error("unknown media kind {0}")]
    Kind(u8),
    #[error("bad media header length")]
    HeaderLength,
    #[error("media header too large")]
    HeaderTooLarge,
    #[error("invalid media header: {0}")]
    Header(String),
}

/// Encode a frame. The header is any serializable value (one of the `*Header` types).
pub fn encode<H: Serialize>(
    kind: MediaKind,
    header: &H,
    payload: &[u8],
) -> Result<Vec<u8>, MediaError> {
    let raw = serde_json::to_vec(header).map_err(|e| MediaError::Header(e.to_string()))?;
    if raw.len() > MAX_HEADER_BYTES {
        return Err(MediaError::HeaderTooLarge);
    }
    let total = PREFIX_LEN + raw.len() + payload.len();
    if total > MAX_FRAME_BYTES {
        return Err(MediaError::TooLarge);
    }
    let header_len = u32::try_from(raw.len()).map_err(|_| MediaError::HeaderTooLarge)?;
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(MAGIC);
    out.push(VERSION);
    out.push(kind as u8);
    out.extend_from_slice(&header_len.to_be_bytes());
    out.extend_from_slice(&raw);
    out.extend_from_slice(payload);
    Ok(out)
}

/// A decoded frame borrowing its payload from the input buffer.
#[derive(Debug)]
pub struct Frame<'a, H> {
    pub kind: MediaKind,
    pub header: H,
    pub payload: &'a [u8],
}

pub fn decode<H: DeserializeOwned>(data: &[u8]) -> Result<Frame<'_, H>, MediaError> {
    if data.len() < PREFIX_LEN {
        return Err(MediaError::TooShort);
    }
    if data.len() > MAX_FRAME_BYTES {
        return Err(MediaError::TooLarge);
    }
    if &data[0..2] != MAGIC {
        return Err(MediaError::BadMagic);
    }
    if data[2] != VERSION {
        return Err(MediaError::Version(data[2]));
    }
    let kind = MediaKind::from_u8(data[3]).ok_or(MediaError::Kind(data[3]))?;
    let header_len = u32::from_be_bytes([data[4], data[5], data[6], data[7]]) as usize;
    if header_len > MAX_HEADER_BYTES || PREFIX_LEN + header_len > data.len() {
        return Err(MediaError::HeaderLength);
    }
    let header = serde_json::from_slice(&data[PREFIX_LEN..PREFIX_LEN + header_len])
        .map_err(|e| MediaError::Header(e.to_string()))?;
    Ok(Frame {
        kind,
        header,
        payload: &data[PREFIX_LEN + header_len..],
    })
}

/// Peek at the kind of a frame without decoding the header.
pub fn peek_kind(data: &[u8]) -> Option<MediaKind> {
    if data.len() >= PREFIX_LEN && &data[0..2] == MAGIC && data[2] == VERSION {
        MediaKind::from_u8(data[3])
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::AudioOutHeader;

    #[test]
    fn roundtrip() {
        let header = AudioOutHeader {
            stream_id: "tts1".into(),
            seq: 3,
            sample_rate: 24000,
            channels: 1,
            encoding: "pcm_s16le".into(),
            last: true,
        };
        let bytes = encode(MediaKind::AudioOut, &header, &[1, 2, 3]).unwrap_or_default();
        assert_eq!(peek_kind(&bytes), Some(MediaKind::AudioOut));
        let frame = decode::<AudioOutHeader>(&bytes);
        assert!(
            matches!(&frame, Ok(f) if f.payload == [1, 2, 3] && f.header.seq == 3 && f.header.last)
        );
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(
            decode::<serde_json::Value>(b"AM").err(),
            Some(MediaError::TooShort)
        );
        assert_eq!(
            decode::<serde_json::Value>(b"XX\x01\x01\0\0\0\x02{}").err(),
            Some(MediaError::BadMagic)
        );
        assert_eq!(
            decode::<serde_json::Value>(b"AM\x09\x01\0\0\0\x02{}").err(),
            Some(MediaError::Version(9))
        );
        assert_eq!(
            decode::<serde_json::Value>(b"AM\x01\x07\0\0\0\x02{}").err(),
            Some(MediaError::Kind(7))
        );
        assert_eq!(
            decode::<serde_json::Value>(b"AM\x01\x01\0\0\xff\xff{}").err(),
            Some(MediaError::HeaderLength)
        );
    }
}
