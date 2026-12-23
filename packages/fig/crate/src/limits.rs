//! Resource limits for untrusted canvases and archives.

use crate::Error;

const MIB: usize = 1024 * 1024;

/// Limits applied while reading `.fig`, `.jam`, and `.deck` files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    /// Maximum decompressed Kiwi schema size in bytes.
    pub max_schema_bytes: usize,
    /// Maximum decompressed Kiwi message size in bytes.
    pub max_message_bytes: usize,
    /// Maximum decompressed `canvas.fig` size in bytes.
    pub max_canvas_bytes: usize,
    /// Maximum decompressed thumbnail size in bytes.
    pub max_thumbnail_bytes: usize,
    /// Maximum decompressed `meta.json` size in bytes.
    pub max_meta_bytes: usize,
    /// Maximum decompressed size of one image or video asset in bytes.
    pub max_asset_bytes: usize,
    /// Maximum total decompressed bytes across all entries and chunks.
    pub max_total_bytes: usize,
    /// Maximum number of entries in the ZIP directory.
    pub max_entries: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_schema_bytes: 8 * MIB,
            max_message_bytes: 256 * MIB,
            max_canvas_bytes: 512 * MIB,
            max_thumbnail_bytes: 16 * MIB,
            max_meta_bytes: MIB,
            max_asset_bytes: 128 * MIB,
            max_total_bytes: 512 * MIB,
            max_entries: 65_536,
        }
    }
}

impl Limits {
    /// Creates a copy of the default limits.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

pub(crate) struct Budget<'a> {
    limits: &'a Limits,
    used: usize,
}

impl<'a> Budget<'a> {
    pub(crate) const fn new(limits: &'a Limits) -> Self {
        Self { limits, used: 0 }
    }

    pub(crate) const fn remaining(&self) -> usize {
        self.limits.max_total_bytes.saturating_sub(self.used)
    }

    pub(crate) fn check_declared(&self, declared: u64, limit: usize) -> Result<usize, Error> {
        let declared = usize::try_from(declared).map_err(|_| Error::TooLarge)?;
        if declared > limit || declared > self.remaining() {
            return Err(Error::TooLarge);
        }
        Ok(declared)
    }

    pub(crate) fn allowed(&self, limit: usize) -> usize {
        limit.min(self.remaining())
    }

    pub(crate) fn charge(&mut self, amount: usize) -> Result<(), Error> {
        if amount > self.remaining() {
            return Err(Error::TooLarge);
        }
        self.used = self.used.checked_add(amount).ok_or(Error::TooLarge)?;
        Ok(())
    }
}

pub(crate) fn copy_bytes(bytes: &[u8]) -> Result<Vec<u8>, Error> {
    let mut output = Vec::new();
    output
        .try_reserve_exact(bytes.len())
        .map_err(|_| Error::TooLarge)?;
    output.extend_from_slice(bytes);
    Ok(output)
}

pub(crate) fn copy_within(bytes: &[u8], budget: &mut Budget<'_>) -> Result<Vec<u8>, Error> {
    budget.charge(bytes.len())?;
    copy_bytes(bytes)
}
