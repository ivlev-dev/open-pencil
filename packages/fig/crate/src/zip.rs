use crate::container;
use crate::limits::{self, Budget, Limits};
use crate::{Error, Result};

pub(crate) struct ZipEntryMeta {
    pub(crate) name: Vec<u8>,
    pub(crate) size: u64,
    pub(crate) method: rawzip::CompressionMethod,
    pub(crate) wayfinder: rawzip::ZipArchiveEntryWayfinder,
    pub(crate) local_header_offset: u64,
}

pub(crate) fn collect_entries<'a>(
    file: &'a [u8],
    limits: &Limits,
) -> Result<(rawzip::ZipSliceArchive<&'a [u8]>, Vec<ZipEntryMeta>)> {
    let archive = rawzip::ZipArchive::from_slice(file).map_err(|_| Error::NotFig)?;
    let max_entries = u64::try_from(limits.max_entries).map_err(|_| Error::TooLarge)?;
    if archive.entries_hint() > max_entries {
        return Err(Error::TooLarge);
    }
    let mut entries = Vec::new();
    for entry in archive.entries() {
        if entries.len() >= limits.max_entries {
            return Err(Error::TooLarge);
        }
        let entry = entry.map_err(|_| Error::Archive)?;
        let name = limits::copy_bytes(entry.file_path().as_bytes())?;
        entries.push(ZipEntryMeta {
            name,
            size: entry.uncompressed_size_hint(),
            method: entry.compression_method(),
            wayfinder: entry.wayfinder(),
            local_header_offset: entry.local_header_offset(),
        });
    }
    validate_entries(&archive, &entries)?;
    Ok((archive, entries))
}

fn validate_entries(
    archive: &rawzip::ZipSliceArchive<&[u8]>,
    entries: &[ZipEntryMeta],
) -> Result<()> {
    let mut ranges = Vec::new();
    ranges
        .try_reserve_exact(entries.len())
        .map_err(|_| Error::TooLarge)?;
    let mut offsets = Vec::new();
    offsets
        .try_reserve_exact(entries.len())
        .map_err(|_| Error::TooLarge)?;
    for entry in entries {
        let slice = archive
            .get_entry(entry.wayfinder)
            .map_err(|_| Error::Archive)?;
        let (start, end) = slice.compressed_data_range();
        if start < end {
            ranges.push((start, end));
        }
        offsets.push(entry.local_header_offset);
    }
    offsets.sort_unstable();
    for pair in offsets.windows(2) {
        if pair[0] == pair[1] {
            return Err(Error::Archive);
        }
    }
    ranges.sort_unstable_by_key(|&(start, _)| start);
    for pair in ranges.windows(2) {
        if pair[0].1 > pair[1].0 {
            return Err(Error::Archive);
        }
    }
    Ok(())
}

pub(crate) fn choose_canvas(entries: &[ZipEntryMeta]) -> Option<usize> {
    let named = |wanted: &[u8]| entries.iter().position(|entry| entry.name == wanted);
    named(b"canvas.fig")
        .or_else(|| named(b"canvas"))
        .or_else(|| {
            let mut largest: Option<usize> = None;
            for (index, entry) in entries.iter().enumerate() {
                if container::is_likely_asset(&entry.name) {
                    continue;
                }
                if largest.is_none_or(|largest| entries[largest].size < entry.size) {
                    largest = Some(index);
                }
            }
            largest
        })
}

pub(crate) fn entry_bytes(
    archive: &rawzip::ZipSliceArchive<&[u8]>,
    entry: &ZipEntryMeta,
    limit: usize,
    budget: &mut Budget<'_>,
) -> Result<Vec<u8>> {
    let declared = budget.check_declared(entry.size, limit)?;
    let data = archive
        .get_entry(entry.wayfinder)
        .map_err(|_| Error::Archive)?
        .data();
    match entry.method {
        rawzip::CompressionMethod::STORE => {
            if data.len() > declared || data.len() > limit {
                return Err(Error::TooLarge);
            }
            limits::copy_within(data, budget)
        }
        rawzip::CompressionMethod::DEFLATE => {
            let output = container::inflate_within(data, declared)?;
            budget.charge(output.len())?;
            Ok(output)
        }
        _ => Err(Error::Archive),
    }
}
