//! Base-14 font metrics, `WinAnsi` encoding, and the embedded TrueType fallback font.

use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

use open_pencil_graph::TextPayload;

const EMBEDDED_FONT_BYTES: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../packages/core/assets/Inter-SemiBold.ttf"
));

pub(crate) const BASE14_FONTS: [(&str, &str); 12] = [
    ("F1", "Helvetica"),
    ("F2", "Helvetica-Bold"),
    ("F3", "Helvetica-Oblique"),
    ("F4", "Helvetica-BoldOblique"),
    ("F5", "Times-Roman"),
    ("F6", "Times-Bold"),
    ("F7", "Times-Italic"),
    ("F8", "Times-BoldItalic"),
    ("F9", "Courier"),
    ("F10", "Courier-Bold"),
    ("F11", "Courier-Oblique"),
    ("F12", "Courier-BoldOblique"),
];

pub(crate) const EMBEDDED_FONT_NAME: &str = "F13";
pub(crate) const EMBEDDED_BASE_FONT: &str = "Inter-SemiBold";

const HELVETICA_WIDTHS: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667,
    611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500,
    222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];

const TIMES_WIDTHS: [u16; 95] = [
    250, 333, 408, 500, 500, 833, 778, 180, 333, 333, 500, 564, 250, 333, 250, 278, 500, 500, 500,
    500, 500, 500, 500, 500, 500, 500, 278, 278, 564, 564, 564, 444, 921, 722, 667, 667, 722, 611,
    556, 722, 722, 333, 389, 722, 611, 889, 722, 722, 556, 722, 667, 556, 611, 722, 722, 944, 722,
    722, 611, 333, 278, 333, 469, 500, 333, 444, 500, 444, 500, 444, 333, 500, 500, 278, 278, 500,
    278, 778, 500, 500, 500, 500, 333, 389, 278, 500, 500, 722, 500, 500, 444, 480, 200, 480, 541,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Base14Family {
    Helvetica,
    Times,
    Courier,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Base14Choice {
    pub(crate) resource: &'static str,
    pub(crate) family: Base14Family,
    pub(crate) base_font: &'static str,
}

pub(crate) fn choose_base14(payload: &TextPayload) -> Base14Choice {
    let family = payload.font_family.to_ascii_lowercase();
    let kind = if family.contains("mono")
        || family.contains("courier")
        || family.contains("code")
        || family.contains("consolas")
    {
        Base14Family::Courier
    } else if family.contains("times")
        || family.contains("serif") && !family.contains("sans")
        || family.contains("georgia")
        || family.contains("garamond")
    {
        Base14Family::Times
    } else {
        Base14Family::Helvetica
    };
    let bold = payload.font_weight >= 600;
    let italic = payload.italic;
    let (resource, base_font) = match (kind, bold, italic) {
        (Base14Family::Helvetica, false, false) => ("F1", "Helvetica"),
        (Base14Family::Helvetica, true, false) => ("F2", "Helvetica-Bold"),
        (Base14Family::Helvetica, false, true) => ("F3", "Helvetica-Oblique"),
        (Base14Family::Helvetica, true, true) => ("F4", "Helvetica-BoldOblique"),
        (Base14Family::Times, false, false) => ("F5", "Times-Roman"),
        (Base14Family::Times, true, false) => ("F6", "Times-Bold"),
        (Base14Family::Times, false, true) => ("F7", "Times-Italic"),
        (Base14Family::Times, true, true) => ("F8", "Times-BoldItalic"),
        (Base14Family::Courier, false, false) => ("F9", "Courier"),
        (Base14Family::Courier, true, false) => ("F10", "Courier-Bold"),
        (Base14Family::Courier, false, true) => ("F11", "Courier-Oblique"),
        (Base14Family::Courier, true, true) => ("F12", "Courier-BoldOblique"),
    };
    Base14Choice {
        resource,
        family: kind,
        base_font,
    }
}

pub(crate) fn base14_width(family: Base14Family, byte: u8) -> f64 {
    if family == Base14Family::Courier {
        return 600.0;
    }
    if (0x20..=0x7e).contains(&byte) {
        let index = usize::from(byte - 0x20);
        let widths = match family {
            Base14Family::Helvetica => &HELVETICA_WIDTHS,
            Base14Family::Times => &TIMES_WIDTHS,
            Base14Family::Courier => return 600.0,
        };
        return f64::from(widths.get(index).copied().unwrap_or(556));
    }
    match family {
        Base14Family::Helvetica => 556.0,
        Base14Family::Times => 500.0,
        Base14Family::Courier => 600.0,
    }
}

pub(crate) fn base14_ascent_ratio() -> f64 {
    0.8
}

pub(crate) fn winansi_byte(character: char) -> Option<u8> {
    let code = u32::from(character);
    if (0x20..=0x7e).contains(&code) || (0xa0..=0xff).contains(&code) {
        return u8::try_from(code).ok();
    }
    let mapped = match character {
        '\u{20ac}' => 0x80,
        '\u{201a}' => 0x82,
        '\u{0192}' => 0x83,
        '\u{201e}' => 0x84,
        '\u{2026}' => 0x85,
        '\u{2020}' => 0x86,
        '\u{2021}' => 0x87,
        '\u{02c6}' => 0x88,
        '\u{2030}' => 0x89,
        '\u{0160}' => 0x8a,
        '\u{2039}' => 0x8b,
        '\u{0152}' => 0x8c,
        '\u{017d}' => 0x8e,
        '\u{2018}' => 0x91,
        '\u{2019}' => 0x92,
        '\u{201c}' => 0x93,
        '\u{201d}' => 0x94,
        '\u{2022}' => 0x95,
        '\u{2013}' => 0x96,
        '\u{2014}' => 0x97,
        '\u{02dc}' => 0x98,
        '\u{2122}' => 0x99,
        '\u{0161}' => 0x9a,
        '\u{203a}' => 0x9b,
        '\u{0153}' => 0x9c,
        '\u{017e}' => 0x9e,
        '\u{0178}' => 0x9f,
        _ => return None,
    };
    Some(mapped)
}

#[derive(Debug)]
pub(crate) struct TtfFont {
    bytes: &'static [u8],
    units_per_em: u16,
    ascent: i16,
    descent: i16,
    bbox: [i16; 4],
    glyphs: HashMap<char, u16>,
    advances: Vec<u16>,
}

impl TtfFont {
    fn parse(bytes: &'static [u8]) -> Option<Self> {
        let num_tables = usize::from(read_u16(bytes, 4)?);
        let mut head = None;
        let mut hhea = None;
        let mut maxp = None;
        let mut hmtx = None;
        let mut cmap = None;
        for index in 0..num_tables {
            let record = 12 + index.saturating_mul(16);
            let tag = bytes.get(record..record.saturating_add(4))?;
            let offset = usize::try_from(read_u32(bytes, record + 8)?).ok()?;
            let length = usize::try_from(read_u32(bytes, record + 12)?).ok()?;
            match tag {
                b"head" => head = Some(offset),
                b"hhea" => hhea = Some(offset),
                b"maxp" => maxp = Some(offset),
                b"hmtx" => hmtx = Some((offset, length)),
                b"cmap" => cmap = Some(offset),
                _ => {}
            }
        }
        let head = head?;
        let hhea = hhea?;
        let maxp = maxp?;
        let (hmtx_offset, hmtx_len) = hmtx?;
        let cmap = cmap?;
        let units_per_em = read_u16(bytes, head + 18)?;
        if units_per_em == 0 {
            return None;
        }
        let bbox = [
            read_i16(bytes, head + 36)?,
            read_i16(bytes, head + 38)?,
            read_i16(bytes, head + 40)?,
            read_i16(bytes, head + 42)?,
        ];
        let ascent = read_i16(bytes, hhea + 4)?;
        let descent = read_i16(bytes, hhea + 6)?;
        let num_hmetrics = usize::from(read_u16(bytes, hhea + 34)?);
        if num_hmetrics == 0 {
            return None;
        }
        let num_glyphs = usize::from(read_u16(bytes, maxp + 4)?);
        if num_glyphs == 0 || hmtx_len < num_hmetrics.saturating_mul(4) {
            return None;
        }
        let mut advances = Vec::with_capacity(num_glyphs);
        let mut last_advance = 0u16;
        for glyph in 0..num_glyphs {
            let advance = if glyph < num_hmetrics {
                let offset = hmtx_offset.checked_add(glyph.saturating_mul(4))?;
                let value = read_u16(bytes, offset)?;
                last_advance = value;
                value
            } else {
                last_advance
            };
            advances.push(advance);
        }
        let glyphs = parse_cmap(bytes, cmap)?;
        Some(Self {
            bytes,
            units_per_em,
            ascent,
            descent,
            bbox,
            glyphs,
            advances,
        })
    }

    pub(crate) fn bytes(&self) -> &'static [u8] {
        self.bytes
    }

    pub(crate) fn glyph_id(&self, character: char) -> u16 {
        self.glyphs.get(&character).copied().unwrap_or(0)
    }

    pub(crate) fn advance_1000(&self, glyph: u16) -> u16 {
        let advance = self.advances.get(usize::from(glyph)).copied().unwrap_or(0);
        let scaled = f64::from(advance) * 1000.0 / f64::from(self.units_per_em);
        round_u16(scaled)
    }

    pub(crate) fn ascent_ratio(&self) -> f64 {
        f64::from(self.ascent) / f64::from(self.units_per_em)
    }

    pub(crate) fn ascent_1000(&self) -> i32 {
        scale_i16(self.ascent, self.units_per_em)
    }

    pub(crate) fn descent_1000(&self) -> i32 {
        scale_i16(self.descent, self.units_per_em)
    }

    pub(crate) fn bbox_1000(&self) -> [i32; 4] {
        [
            scale_i16(self.bbox[0], self.units_per_em),
            scale_i16(self.bbox[1], self.units_per_em),
            scale_i16(self.bbox[2], self.units_per_em),
            scale_i16(self.bbox[3], self.units_per_em),
        ]
    }
}

pub(crate) fn embedded_font() -> Option<&'static TtfFont> {
    static FONT: OnceLock<Option<TtfFont>> = OnceLock::new();
    FONT.get_or_init(|| TtfFont::parse(EMBEDDED_FONT_BYTES))
        .as_ref()
}

fn parse_cmap(bytes: &[u8], cmap: usize) -> Option<HashMap<char, u16>> {
    let table_count = usize::from(read_u16(bytes, cmap.checked_add(2)?)?);
    let mut best: Option<(u8, usize, u16)> = None;
    for index in 0..table_count {
        let record = cmap.checked_add(4)?.checked_add(index.checked_mul(8)?)?;
        let platform = read_u16(bytes, record)?;
        let encoding = read_u16(bytes, record + 2)?;
        let offset = cmap.checked_add(usize::try_from(read_u32(bytes, record + 4)?).ok()?)?;
        let format = read_u16(bytes, offset)?;
        let score = match (format, platform, encoding) {
            (12, 3, 10) => 4,
            (12, 0, _) => 3,
            (4, 3, 1) => 2,
            (4, 0, _) => 1,
            _ => 0,
        };
        if score > 0 && best.is_none_or(|(current, _, _)| score > current) {
            best = Some((score, offset, format));
        }
    }
    let (_, offset, format) = best?;
    let mut glyphs = HashMap::new();
    match format {
        12 => {
            let groups = usize::try_from(read_u32(bytes, offset + 12)?).ok()?;
            for group in 0..groups {
                let base = offset
                    .checked_add(16)?
                    .checked_add(group.checked_mul(12)?)?;
                let start = read_u32(bytes, base)?;
                let end = read_u32(bytes, base + 4)?;
                let start_glyph = read_u32(bytes, base + 8)?;
                if end < start || end - start > 0x2_0000 {
                    continue;
                }
                for code in start..=end {
                    let Some(character) = char::from_u32(code) else {
                        continue;
                    };
                    let Some(glyph) = start_glyph.checked_add(code - start) else {
                        continue;
                    };
                    if let Ok(glyph) = u16::try_from(glyph) {
                        glyphs.insert(character, glyph);
                    }
                }
            }
        }
        4 => parse_cmap_format4(bytes, offset, &mut glyphs)?,
        _ => return None,
    }
    Some(glyphs)
}

fn parse_cmap_format4(bytes: &[u8], offset: usize, glyphs: &mut HashMap<char, u16>) -> Option<()> {
    let seg_count = usize::from(read_u16(bytes, offset + 6)?) / 2;
    if seg_count == 0 {
        return Some(());
    }
    let end_codes = offset.checked_add(14)?;
    let start_codes = end_codes
        .checked_add(seg_count.checked_mul(2)?)?
        .checked_add(2)?;
    let deltas = start_codes.checked_add(seg_count.checked_mul(2)?)?;
    let range_offsets = deltas.checked_add(seg_count.checked_mul(2)?)?;
    for segment in 0..seg_count {
        let end = read_u16(bytes, end_codes + segment * 2)?;
        let start = read_u16(bytes, start_codes + segment * 2)?;
        let delta = read_i16(bytes, deltas + segment * 2)?;
        let range_offset = read_u16(bytes, range_offsets + segment * 2)?;
        if start > end || start == 0xffff {
            continue;
        }
        for code in start..=end {
            let glyph = if range_offset == 0 {
                apply_delta(code, delta)
            } else {
                let index = usize::from(code - start);
                let address = range_offsets
                    .checked_add(segment.checked_mul(2)?)?
                    .checked_add(usize::from(range_offset))?
                    .checked_add(index.checked_mul(2)?)?;
                let glyph = read_u16(bytes, address)?;
                if glyph == 0 {
                    0
                } else {
                    apply_delta(glyph, delta)
                }
            };
            if glyph != 0
                && let Some(character) = char::from_u32(u32::from(code))
            {
                glyphs.insert(character, glyph);
            }
        }
    }
    Some(())
}

#[expect(
    clippy::cast_sign_loss,
    reason = "the TrueType idDelta addition is defined modulo 65536"
)]
fn apply_delta(code: u16, delta: i16) -> u16 {
    code.wrapping_add(delta as u16)
}

pub(crate) fn push_utf16_hex(character: char, output: &mut String) {
    let mut units = [0u16; 2];
    for unit in character.encode_utf16(&mut units) {
        output.push_str(&format!("{unit:04X}"));
    }
}

pub(crate) fn build_to_unicode(glyphs: &BTreeMap<u16, char>) -> Vec<u8> {
    let mut output = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    let entries: Vec<(u16, char)> = glyphs.iter().map(|(gid, ch)| (*gid, *ch)).collect();
    for chunk in entries.chunks(100) {
        output.push_str(&format!("{} beginbfchar\n", chunk.len()));
        for (gid, character) in chunk {
            output.push_str(&format!("<{gid:04X}> <"));
            push_utf16_hex(*character, &mut output);
            output.push_str(">\n");
        }
        output.push_str("endbfchar\n");
    }
    output.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    output.into_bytes()
}

fn read_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    let slice = bytes.get(offset..offset.checked_add(2)?)?;
    Some(u16::from_be_bytes([*slice.first()?, *slice.get(1)?]))
}

fn read_i16(bytes: &[u8], offset: usize) -> Option<i16> {
    let slice = bytes.get(offset..offset.checked_add(2)?)?;
    Some(i16::from_be_bytes([*slice.first()?, *slice.get(1)?]))
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_be_bytes([
        *slice.first()?,
        *slice.get(1)?,
        *slice.get(2)?,
        *slice.get(3)?,
    ]))
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the scaled value is non-negative and clamped to the u16 range"
)]
fn round_u16(value: f64) -> u16 {
    if !value.is_finite() || value <= 0.0 {
        0
    } else {
        value.round().clamp(0.0, f64::from(u16::MAX)) as u16
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "font metrics scaled to 1000 units fit comfortably in i32"
)]
fn scale_i16(value: i16, units_per_em: u16) -> i32 {
    (f64::from(value) * 1000.0 / f64::from(units_per_em)).round() as i32
}
