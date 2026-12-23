// @author kongweiguang

//! Per-session authentication tokens with fixed-width hex transport encoding.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::time::{SystemTime, UNIX_EPOCH};

/// One 256-bit local inspection session credential.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionToken([u8; 32]);

impl SessionToken {
    /// Combines four independently seeded standard-library hashers with process-local entropy.
    #[must_use]
    pub fn generate() -> Self {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        let address_marker = timestamp as u64;
        let address = (&address_marker as *const u64) as usize;
        let mut bytes = [0_u8; 32];
        for draw in 0..4 {
            let mut hasher = RandomState::new().build_hasher();
            hasher.write_u128(timestamp);
            hasher.write_usize(address.rotate_left(draw as u32 * 7));
            hasher.write_u64(draw as u64);
            let start = draw * 8;
            bytes[start..start + 8].copy_from_slice(&hasher.finish().to_le_bytes());
        }
        Self(bytes)
    }

    /// Encodes all token bytes as 64 lowercase hexadecimal characters.
    #[must_use]
    pub fn to_hex(&self) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut encoded = String::with_capacity(64);
        for byte in self.0 {
            encoded.push(HEX[usize::from(byte >> 4)] as char);
            encoded.push(HEX[usize::from(byte & 0x0f)] as char);
        }
        encoded
    }

    /// Parses exactly 64 hexadecimal characters without accepting separators or whitespace.
    #[must_use]
    pub fn from_hex(value: &str) -> Option<Self> {
        if value.len() != 64 || !value.is_ascii() {
            return None;
        }
        let source = value.as_bytes();
        let mut bytes = [0_u8; 32];
        for (index, byte) in bytes.iter_mut().enumerate() {
            let high = decode_hex(source[index * 2])?;
            let low = decode_hex(source[index * 2 + 1])?;
            *byte = (high << 4) | low;
        }
        Some(Self(bytes))
    }

    /// Compares every byte before returning so the first mismatch does not shorten the loop.
    #[must_use]
    pub fn constant_time_eq(&self, other: &Self) -> bool {
        let mut difference = 0_u8;
        for index in 0..self.0.len() {
            difference |= self.0[index] ^ other.0[index];
        }
        difference == 0
    }
}

fn decode_hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
