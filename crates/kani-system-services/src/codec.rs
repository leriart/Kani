// SPDX-License-Identifier: AGPL-3.0-only
//! Length-prefixed JSON framing shared by helper subprocess protocols.
//!
//! Every frame is a 4-byte big-endian payload length followed by a UTF-8 JSON
//! document. The decoder is incremental and tolerates arbitrary chunking
//! (including one byte at a time) and multiple frames in a single read.

use serde::Serialize;
use serde::de::DeserializeOwned;
use std::fmt;

/// Default maximum accepted frame payload (1 MiB).
pub const DEFAULT_MAX_FRAME_BYTES: usize = 1024 * 1024;

/// Errors produced while encoding, decoding or validating frames.
#[derive(Debug)]
pub enum FrameError {
    /// The encoded payload exceeds the configured limit.
    TooLarge { actual: usize, limit: usize },
    /// A length prefix of zero was received where a JSON document was expected.
    EmptyFrame,
    /// The payload is not valid UTF-8 or not valid JSON for the target type.
    Malformed(String),
    /// The buffer failed validation and must be discarded.
    Poisoned,
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FrameError::TooLarge { actual, limit } => {
                write!(f, "frame payload of {actual} bytes exceeds limit of {limit} bytes")
            }
            FrameError::EmptyFrame => f.write_str("empty frame payload"),
            FrameError::Malformed(message) => write!(f, "malformed frame: {message}"),
            FrameError::Poisoned => f.write_str("frame decoder is poisoned after a protocol error"),
        }
    }
}

impl std::error::Error for FrameError {}

/// Encodes `value` as a length-prefixed JSON frame.
pub fn encode_frame<T: Serialize>(value: &T) -> Result<Vec<u8>, FrameError> {
    encode_frame_with_limit(value, DEFAULT_MAX_FRAME_BYTES)
}

/// Encodes a frame and rejects payloads larger than `limit` bytes.
pub fn encode_frame_with_limit<T: Serialize>(
    value: &T,
    limit: usize,
) -> Result<Vec<u8>, FrameError> {
    let payload = serde_json::to_vec(value).map_err(|err| FrameError::Malformed(err.to_string()))?;
    if payload.len() > limit {
        return Err(FrameError::TooLarge {
            actual: payload.len(),
            limit,
        });
    }
    if payload.len() > u32::MAX as usize {
        return Err(FrameError::TooLarge {
            actual: payload.len(),
            limit: u32::MAX as usize,
        });
    }
    let mut frame = Vec::with_capacity(4 + payload.len());
    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    frame.extend_from_slice(&payload);
    Ok(frame)
}

/// Incremental decoder for length-prefixed JSON frames.
pub struct FrameDecoder {
    buffer: Vec<u8>,
    max_frame_bytes: usize,
    poisoned: bool,
}

impl Default for FrameDecoder {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_FRAME_BYTES)
    }
}

impl FrameDecoder {
    /// Creates a decoder that rejects payloads larger than `max_frame_bytes`.
    pub fn new(max_frame_bytes: usize) -> Self {
        Self {
            buffer: Vec::new(),
            max_frame_bytes,
            poisoned: false,
        }
    }

    /// Appends raw bytes read from the transport.
    ///
    /// Calling `push` on a poisoned decoder is a no-op; the caller must handle
    /// the error returned by the previous [`Self::next`] call and reset.
    pub fn push(&mut self, bytes: &[u8]) {
        if !self.poisoned {
            self.buffer.extend_from_slice(bytes);
        }
    }

    /// Number of buffered-but-not-yet-returned bytes.
    pub fn buffered_len(&self) -> usize {
        self.buffer.len()
    }

    /// True when the decoder hit a fatal framing error.
    pub fn is_poisoned(&self) -> bool {
        self.poisoned
    }

    /// Returns the next complete frame payload, or `None` when more bytes are
    /// needed. The payload bytes are validated as non-empty UTF-8 JSON only by
    /// [`Self::next`]; use [`Self::next_json`] to deserialize directly.
    pub fn next_frame(&mut self) -> Result<Option<&[u8]>, FrameError> {
        if self.poisoned {
            return Err(FrameError::Poisoned);
        }
        if self.buffer.len() < 4 {
            return Ok(None);
        }
        let length =
            u32::from_be_bytes([self.buffer[0], self.buffer[1], self.buffer[2], self.buffer[3]])
                as usize;
        if length == 0 {
            self.poisoned = true;
            return Err(FrameError::EmptyFrame);
        }
        if length > self.max_frame_bytes {
            self.poisoned = true;
            return Err(FrameError::TooLarge {
                actual: length,
                limit: self.max_frame_bytes,
            });
        }
        if self.buffer.len() < 4 + length {
            return Ok(None);
        }
        // Validate UTF-8 before handing the slice out; JSON is UTF-8.
        if std::str::from_utf8(&self.buffer[4..4 + length]).is_err() {
            self.poisoned = true;
            return Err(FrameError::Malformed("payload is not valid UTF-8".into()));
        }
        // We cannot return a borrow while mutating `self.buffer`; the caller
        // uses `next_json`, while this method is kept for inspection only.
        Ok(Some(&self.buffer[4..4 + length]))
    }

    /// Deserializes and removes the next complete frame from the buffer.
    pub fn next_json<T: DeserializeOwned>(&mut self) -> Result<Option<T>, FrameError> {
        if self.poisoned {
            return Err(FrameError::Poisoned);
        }
        if self.buffer.len() < 4 {
            return Ok(None);
        }
        let length =
            u32::from_be_bytes([self.buffer[0], self.buffer[1], self.buffer[2], self.buffer[3]])
                as usize;
        if length == 0 {
            self.poisoned = true;
            return Err(FrameError::EmptyFrame);
        }
        if length > self.max_frame_bytes {
            self.poisoned = true;
            return Err(FrameError::TooLarge {
                actual: length,
                limit: self.max_frame_bytes,
            });
        }
        if self.buffer.len() < 4 + length {
            return Ok(None);
        }
        let payload = self.buffer[4..4 + length].to_vec();
        // Consume the frame only after validation; a malformed frame poisons
        // the stream because boundaries can no longer be trusted.
        match serde_json::from_slice::<T>(&payload) {
            Ok(value) => {
                self.buffer.drain(..4 + length);
                Ok(Some(value))
            }
            Err(err) => {
                self.poisoned = true;
                Err(FrameError::Malformed(err.to_string()))
            }
        }
    }

    /// Clears buffered bytes and resets the poison flag.
    pub fn reset(&mut self) {
        self.buffer.clear();
        self.poisoned = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct Sample {
        id: u32,
        text: String,
    }

    #[test]
    fn roundtrip_single_and_multiple_frames() {
        let a = encode_frame(&Sample { id: 1, text: "hello".into() }).unwrap();
        let b = encode_frame(&Sample { id: 2, text: "world".into() }).unwrap();
        assert_eq!(&a[..4], &(a.len() as u32 - 4).to_be_bytes());

        let mut decoder = FrameDecoder::default();
        let mut combined = a.clone();
        combined.extend_from_slice(&b);
        decoder.push(&combined);
        let first: Sample = decoder.next_json().unwrap().unwrap();
        let second: Sample = decoder.next_json().unwrap().unwrap();
        assert_eq!(first, Sample { id: 1, text: "hello".into() });
        assert_eq!(second, Sample { id: 2, text: "world".into() });
        assert_eq!(decoder.buffered_len(), 0);
        assert!(decoder.next_json::<Sample>().unwrap().is_none());
    }

    #[test]
    fn partial_reads_one_byte_at_a_time() {
        let frame = encode_frame(&Sample { id: 7, text: "fragmented".into() }).unwrap();
        let mut decoder = FrameDecoder::default();
        for (index, byte) in frame.iter().enumerate() {
            decoder.push(&[*byte]);
            if index + 1 < frame.len() {
                let value: Option<Sample> = decoder.next_json().unwrap();
                assert!(value.is_none(), "frame completed too early at byte {index}");
            } else {
                let value: Sample = decoder.next_json().unwrap().unwrap();
                assert_eq!(value.text, "fragmented");
            }
        }
    }

    #[test]
    fn oversized_empty_and_malformed_frames_are_rejected() {
        let mut limit = FrameDecoder::new(8);
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&100u32.to_be_bytes());
        bytes.extend_from_slice(&[b'x'; 100]);
        limit.push(&bytes);
        assert!(matches!(
            limit.next_json::<Sample>(),
            Err(FrameError::TooLarge { actual: 100, limit: 8 })
        ));
        assert!(limit.is_poisoned());
        assert!(matches!(limit.next_json::<Sample>(), Err(FrameError::Poisoned)));

        let mut empty = FrameDecoder::default();
        empty.push(&0u32.to_be_bytes());
        assert!(matches!(empty.next_json::<Sample>(), Err(FrameError::EmptyFrame)));

        let mut malformed = FrameDecoder::default();
        let payload = b"{not json";
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        bytes.extend_from_slice(payload);
        malformed.push(&bytes);
        assert!(matches!(
            malformed.next_json::<Sample>(),
            Err(FrameError::Malformed(_))
        ));
        assert!(malformed.is_poisoned());
    }

    #[test]
    fn encode_respects_limit_and_invalid_utf8_is_rejected() {
        let err = encode_frame_with_limit(&Sample { id: 1, text: "too long".into() }, 4).unwrap_err();
        assert!(matches!(err, FrameError::TooLarge { limit: 4, .. }));

        let mut decoder = FrameDecoder::default();
        let payload = [0xff, 0xfe, 0xfd];
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        bytes.extend_from_slice(&payload);
        decoder.push(&bytes);
        assert!(matches!(decoder.next_frame(), Err(FrameError::Malformed(_))));
        decoder.reset();
        assert!(!decoder.is_poisoned());
    }
}
