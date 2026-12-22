//! Small hashing, randomness, and time helpers.

use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};
use uuid::{Builder, Uuid};

use crate::error::StoreError;
use crate::model::UnixMillis;

/// Returns the current UTC time as milliseconds since the Unix epoch.
pub(crate) fn now_millis() -> UnixMillis {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
        })
}

/// Converts a [`SystemTime`] to milliseconds since the Unix epoch.
pub(crate) fn system_time_millis(time: SystemTime) -> UnixMillis {
    time.duration_since(UNIX_EPOCH).map_or(0, |duration| {
        u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
    })
}

/// Lowercase hexadecimal encoding.
pub(crate) fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len().saturating_mul(2));
    for &byte in bytes {
        let high = usize::from(byte >> 4);
        let low = usize::from(byte & 0x0f);
        out.push(char::from(HEX[high]));
        out.push(char::from(HEX[low]));
    }
    out
}

/// SHA-256 of `bytes` as lowercase hex.
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    hex_encode(digest.as_slice())
}

/// Cryptographically random bytes from the operating system.
pub(crate) fn random_bytes<const N: usize>() -> Result<[u8; N], StoreError> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes)?;
    Ok(bytes)
}

/// Generates a random version-4 UUID without panicking if the OS RNG fails.
pub(crate) fn random_uuid() -> Result<Uuid, StoreError> {
    let bytes = random_bytes::<16>()?;
    Ok(Builder::from_random_bytes(bytes).into_uuid())
}

/// Generates a short random token for temp file names.
pub(crate) fn random_token() -> Result<String, StoreError> {
    let bytes = random_bytes::<8>()?;
    Ok(hex_encode(&bytes))
}
