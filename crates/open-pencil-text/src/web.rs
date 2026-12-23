//! Web font decoding and container validation.

use std::error::Error;
use std::io::{self, Read};
use std::path::Path;

use crate::error::TextError;

/// Limits applied while decoding and validating font data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FontDataLimits {
    /// Maximum accepted input size in bytes.
    pub max_input_bytes: usize,
    /// Maximum decompressed font size in bytes.
    pub max_decoded_bytes: usize,
    /// Maximum number of tables in one font face.
    pub max_tables: usize,
    /// Maximum number of faces in one collection.
    pub max_faces: usize,
}

impl Default for FontDataLimits {
    fn default() -> Self {
        Self {
            max_input_bytes: 64 * 1024 * 1024,
            max_decoded_bytes: 128 * 1024 * 1024,
            max_tables: 4096,
            max_faces: 256,
        }
    }
}

/// Font container format detected from the leading magic bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FontFormat {
    /// TrueType (`sfnt` version 1.0).
    TrueType,
    /// OpenType with CFF outlines (`OTTO`).
    OpenType,
    /// TrueType collection (`ttcf`).
    Collection,
    /// WOFF 1 web font.
    Woff,
    /// WOFF 2 web font.
    Woff2,
}

impl FontFormat {
    /// Detects the container format from the supplied bytes.
    #[must_use]
    pub fn detect(bytes: &[u8]) -> Option<Self> {
        let magic = bytes.get(..4)?;
        match magic {
            [0, 1, 0, 0] | b"true" => Some(Self::TrueType),
            b"OTTO" => Some(Self::OpenType),
            b"ttcf" => Some(Self::Collection),
            b"wOFF" => Some(Self::Woff),
            b"wOF2" => Some(Self::Woff2),
            _ => None,
        }
    }

    /// Returns whether this format is a compressed web font container.
    #[must_use]
    pub const fn is_web(self) -> bool {
        matches!(self, Self::Woff | Self::Woff2)
    }
}

/// Decoded font data with its original container format and face count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedFont {
    bytes: Vec<u8>,
    format: FontFormat,
    face_count: usize,
}

impl DecodedFont {
    /// Returns the decoded `sfnt` or collection bytes.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Consumes the decoded font and returns its bytes.
    #[must_use]
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    /// Returns the format of the input container.
    #[must_use]
    pub const fn format(&self) -> FontFormat {
        self.format
    }

    /// Returns the number of font faces in the decoded container.
    #[must_use]
    pub const fn face_count(&self) -> usize {
        self.face_count
    }
}

/// Decodes a TrueType, OpenType, WOFF, WOFF2, or TTC container into `sfnt` bytes.
///
/// Decompression is bounded by [`FontDataLimits::max_input_bytes`] and
/// [`FontDataLimits::max_decoded_bytes`], so malformed compressed data cannot force an
/// unbounded allocation.
pub fn decode_font_data(data: &[u8], limits: &FontDataLimits) -> Result<DecodedFont, TextError> {
    if data.is_empty() {
        return Err(TextError::NoFontsInData);
    }
    if data.len() > limits.max_input_bytes {
        return Err(TextError::InvalidFont("font data exceeds input size limit"));
    }
    let format =
        FontFormat::detect(data).ok_or(TextError::InvalidFont("unrecognized font container"))?;
    let bytes = match format {
        FontFormat::Woff => decode_woff(data, limits)?,
        FontFormat::Woff2 => decode_woff2(data, limits)?,
        FontFormat::TrueType | FontFormat::OpenType | FontFormat::Collection => data.to_vec(),
    };
    if bytes.len() > limits.max_decoded_bytes {
        return Err(TextError::InvalidFont(
            "font data exceeds decoded size limit",
        ));
    }
    let (_, face_count) = validate_container(&bytes, limits)?;
    Ok(DecodedFont {
        bytes,
        format,
        face_count,
    })
}

/// Returns whether the bytes start with a WOFF or WOFF2 signature.
#[must_use]
pub(crate) fn is_web_font(data: &[u8]) -> bool {
    matches!(
        FontFormat::detect(data),
        Some(FontFormat::Woff | FontFormat::Woff2)
    )
}

/// Validated web font ready to be registered in a font collection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebFont {
    family: String,
    bytes: Vec<u8>,
    format: FontFormat,
    face_count: usize,
}

impl WebFont {
    /// Decodes and validates a web font with default limits.
    pub fn new(family: impl Into<String>, data: impl AsRef<[u8]>) -> Result<Self, TextError> {
        Self::with_limits(family, data, &FontDataLimits::default())
    }

    /// Decodes and validates a web font with explicit limits.
    pub fn with_limits(
        family: impl Into<String>,
        data: impl AsRef<[u8]>,
        limits: &FontDataLimits,
    ) -> Result<Self, TextError> {
        let family = family.into();
        if family.trim().is_empty() {
            return Err(TextError::InvalidFont("web font family must not be empty"));
        }
        let decoded = decode_font_data(data.as_ref(), limits)?;
        Ok(Self {
            family,
            bytes: decoded.bytes,
            format: decoded.format,
            face_count: decoded.face_count,
        })
    }

    /// Reads, decodes, and validates a web font file.
    pub fn from_file(family: impl Into<String>, path: impl AsRef<Path>) -> Result<Self, TextError> {
        let path = path.as_ref();
        let data = std::fs::read(path).map_err(|source| TextError::FontFileIo {
            path: path.to_path_buf(),
            source,
        })?;
        Self::new(family, data)
    }

    /// Returns the family name that will be exposed by the font collection.
    #[must_use]
    pub fn family(&self) -> &str {
        &self.family
    }

    /// Returns the decoded `sfnt` or collection bytes.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Returns the format of the original input container.
    #[must_use]
    pub const fn format(&self) -> FontFormat {
        self.format
    }

    /// Returns the number of faces in the font.
    #[must_use]
    pub const fn face_count(&self) -> usize {
        self.face_count
    }

    pub(crate) fn into_parts(self) -> (String, Vec<u8>, FontFormat, usize) {
        (self.family, self.bytes, self.format, self.face_count)
    }
}

pub(crate) fn validate_container(
    bytes: &[u8],
    limits: &FontDataLimits,
) -> Result<(FontFormat, usize), TextError> {
    if bytes.len() > limits.max_decoded_bytes {
        return Err(TextError::InvalidFont(
            "font data exceeds decoded size limit",
        ));
    }
    if bytes.starts_with(b"ttcf") {
        let num_fonts = be_u32(bytes, 8)
            .and_then(|value| usize::try_from(value).ok())
            .ok_or(TextError::InvalidFont("truncated collection header"))?;
        if num_fonts == 0 {
            return Err(TextError::InvalidFont("font collection has no faces"));
        }
        if num_fonts > limits.max_faces {
            return Err(TextError::InvalidFont("font collection has too many faces"));
        }
        let offsets_start = 12usize;
        let offsets_end = num_fonts
            .checked_mul(4)
            .and_then(|size| offsets_start.checked_add(size))
            .ok_or(TextError::InvalidFont("collection offset table overflow"))?;
        if offsets_end > bytes.len() {
            return Err(TextError::InvalidFont("truncated collection offsets"));
        }
        for index in 0..num_fonts {
            let entry_offset = offsets_start + index * 4;
            let face_offset = be_u32(bytes, entry_offset)
                .and_then(|value| usize::try_from(value).ok())
                .ok_or(TextError::InvalidFont("invalid collection face offset"))?;
            validate_sfnt_directory(bytes, face_offset, limits)?;
        }
        Ok((FontFormat::Collection, num_fonts))
    } else {
        let format = match bytes.get(..4) {
            Some([0, 1, 0, 0] | b"true") => FontFormat::TrueType,
            Some(b"OTTO") => FontFormat::OpenType,
            _ => return Err(TextError::InvalidFont("unrecognized sfnt header")),
        };
        validate_sfnt_directory(bytes, 0, limits)?;
        Ok((format, 1))
    }
}

fn validate_sfnt_directory(
    bytes: &[u8],
    offset: usize,
    limits: &FontDataLimits,
) -> Result<(), TextError> {
    let header_end = offset
        .checked_add(12)
        .ok_or(TextError::InvalidFont("font header overflow"))?;
    let header = bytes
        .get(offset..header_end)
        .ok_or(TextError::InvalidFont("truncated font header"))?;
    match &header[..4] {
        [0, 1, 0, 0] | b"true" | b"OTTO" => {}
        _ => return Err(TextError::InvalidFont("unrecognized sfnt header")),
    }
    let num_tables = usize::from(u16::from_be_bytes([header[4], header[5]]));
    if num_tables == 0 {
        return Err(TextError::InvalidFont("font has no tables"));
    }
    if num_tables > limits.max_tables {
        return Err(TextError::InvalidFont("font has too many tables"));
    }
    let directory_start = offset
        .checked_add(12)
        .ok_or(TextError::InvalidFont("font directory overflow"))?;
    let directory_size = num_tables
        .checked_mul(16)
        .ok_or(TextError::InvalidFont("font directory overflow"))?;
    let directory_end = directory_start
        .checked_add(directory_size)
        .ok_or(TextError::InvalidFont("font directory overflow"))?;
    if directory_end > bytes.len() {
        return Err(TextError::InvalidFont("truncated font table directory"));
    }
    for index in 0..num_tables {
        let entry_start = directory_start + index * 16;
        let table_offset = be_u32(bytes, entry_start + 8)
            .and_then(|value| usize::try_from(value).ok())
            .ok_or(TextError::InvalidFont("invalid table offset"))?;
        let table_length = be_u32(bytes, entry_start + 12)
            .and_then(|value| usize::try_from(value).ok())
            .ok_or(TextError::InvalidFont("invalid table length"))?;
        let table_end = table_offset
            .checked_add(table_length)
            .ok_or(TextError::InvalidFont("font table extent overflow"))?;
        if table_end > bytes.len() {
            return Err(TextError::InvalidFont(
                "font table extends past end of data",
            ));
        }
    }
    Ok(())
}

fn decode_woff(data: &[u8], limits: &FontDataLimits) -> Result<Vec<u8>, TextError> {
    let header = data
        .get(..44)
        .ok_or(TextError::InvalidFont("truncated WOFF header"))?;
    let num_tables = usize::from(u16::from_be_bytes([header[12], header[13]]));
    if num_tables == 0 || num_tables > limits.max_tables {
        return Err(TextError::InvalidFont("invalid WOFF table count"));
    }
    let total_sfnt_size = be_u32(data, 16)
        .and_then(|value| usize::try_from(value).ok())
        .ok_or(TextError::InvalidFont("truncated WOFF header"))?;
    if total_sfnt_size > limits.max_decoded_bytes {
        return Err(TextError::InvalidFont(
            "WOFF font exceeds decoded size limit",
        ));
    }
    let max_decoded = limits.max_decoded_bytes;
    wuff::decompress_woff1_with_custom_z(data, &mut |input, expected_size| {
        decompress_zlib(input, expected_size, max_decoded)
    })
    .map_err(|_| TextError::InvalidFont("failed to decode WOFF font"))
}

fn decode_woff2(data: &[u8], limits: &FontDataLimits) -> Result<Vec<u8>, TextError> {
    let header = data
        .get(..48)
        .ok_or(TextError::InvalidFont("truncated WOFF2 header"))?;
    let num_tables = usize::from(u16::from_be_bytes([header[12], header[13]]));
    if num_tables == 0 || num_tables > limits.max_tables {
        return Err(TextError::InvalidFont("invalid WOFF2 table count"));
    }
    let total_sfnt_size = be_u32(data, 16)
        .and_then(|value| usize::try_from(value).ok())
        .ok_or(TextError::InvalidFont("truncated WOFF2 header"))?;
    if total_sfnt_size > limits.max_decoded_bytes {
        return Err(TextError::InvalidFont(
            "WOFF2 font exceeds decoded size limit",
        ));
    }
    let max_decoded = limits.max_decoded_bytes;
    wuff::decompress_woff2_with_custom_brotli(data, &mut |input, expected_size| {
        decompress_brotli(input, expected_size, max_decoded)
    })
    .map_err(|_| TextError::InvalidFont("failed to decode WOFF2 font"))
}

fn decompress_zlib(
    input: &[u8],
    expected_size: usize,
    max_output: usize,
) -> Result<Vec<u8>, Box<dyn Error>> {
    if expected_size > max_output {
        return Err(Box::new(io::Error::new(
            io::ErrorKind::InvalidData,
            "WOFF table exceeds decoded size limit",
        )));
    }
    let decoder = flate2::read::ZlibDecoder::new(input);
    let limit = u64::try_from(expected_size).map_or(u64::MAX, |size| size.saturating_add(1));
    let mut output = Vec::with_capacity(expected_size);
    decoder.take(limit).read_to_end(&mut output)?;
    if output.len() != expected_size {
        return Err(Box::new(io::Error::new(
            io::ErrorKind::InvalidData,
            "WOFF table size mismatch",
        )));
    }
    Ok(output)
}

fn decompress_brotli(
    input: &[u8],
    expected_size: usize,
    max_output: usize,
) -> Result<Vec<u8>, Box<dyn Error>> {
    use brotli_decompressor::{BrotliDecompressStream, BrotliResult, BrotliState, StandardAlloc};

    if expected_size > max_output {
        return Err(Box::new(io::Error::new(
            io::ErrorKind::InvalidData,
            "WOFF2 font exceeds decoded size limit",
        )));
    }
    let mut output = vec![0_u8; expected_size];
    let mut available_in = input.len();
    let mut input_offset = 0usize;
    let mut available_out = output.len();
    let mut output_offset = 0usize;
    let mut total_out = 0usize;
    let mut state = BrotliState::new(
        StandardAlloc::default(),
        StandardAlloc::default(),
        StandardAlloc::default(),
    );
    let result = BrotliDecompressStream(
        &mut available_in,
        &mut input_offset,
        input,
        &mut available_out,
        &mut output_offset,
        &mut output,
        &mut total_out,
        &mut state,
    );
    if !matches!(result, BrotliResult::ResultSuccess) || output_offset != expected_size {
        return Err(Box::new(io::Error::new(
            io::ErrorKind::InvalidData,
            "WOFF2 brotli stream invalid",
        )));
    }
    Ok(output)
}

fn be_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let end = offset.checked_add(4)?;
    let slice = bytes.get(offset..end)?;
    <[u8; 4]>::try_from(slice).ok().map(u32::from_be_bytes)
}
