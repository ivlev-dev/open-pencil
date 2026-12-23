//! PDF object writer, resources, fonts, shadings, and cross-reference table.

use std::collections::BTreeMap;

use open_pencil_graph::{GradientStop, Point};

use super::font::{self, BASE14_FONTS, EMBEDDED_BASE_FONT, EMBEDDED_FONT_NAME};
use super::geometry::{color_components, format_number, sanitize_color};
use super::image;
use crate::{IoError, IoLimits};

pub(crate) struct PdfWriter {
    objects: Vec<Vec<u8>>,
    queued_bytes: u64,
    max_output_bytes: u64,
}

impl PdfWriter {
    fn new(max_output_bytes: u64) -> Self {
        Self {
            objects: Vec::new(),
            queued_bytes: 0,
            max_output_bytes,
        }
    }

    fn check_bytes(&self, additional: u64) -> Result<(), IoError> {
        let actual = self.queued_bytes.saturating_add(additional);
        if actual > self.max_output_bytes {
            return Err(IoError::OutputTooLarge {
                actual,
                limit: self.max_output_bytes,
            });
        }
        Ok(())
    }

    fn reserve(&mut self) -> usize {
        self.objects.push(Vec::new());
        self.objects.len()
    }

    fn add_object(&mut self, body: Vec<u8>) -> Result<usize, IoError> {
        let length = u64::try_from(body.len()).unwrap_or(u64::MAX);
        self.check_bytes(length)?;
        self.queued_bytes = self.queued_bytes.saturating_add(length);
        self.objects.push(body);
        Ok(self.objects.len())
    }

    fn set_object(&mut self, id: usize, body: Vec<u8>) -> Result<(), IoError> {
        let length = u64::try_from(body.len()).unwrap_or(u64::MAX);
        let previous = self
            .objects
            .get(id.saturating_sub(1))
            .map_or(0, |existing| {
                u64::try_from(existing.len()).unwrap_or(u64::MAX)
            });
        let additional = length.saturating_sub(previous);
        self.check_bytes(additional)?;
        self.queued_bytes = self.queued_bytes.saturating_add(additional);
        let Some(slot) = self.objects.get_mut(id.saturating_sub(1)) else {
            return Err(IoError::InvalidPdf("missing PDF object slot"));
        };
        *slot = body;
        Ok(())
    }

    fn add_stream(
        &mut self,
        dictionary: &str,
        data: &[u8],
        compress: bool,
    ) -> Result<usize, IoError> {
        let compressed = if compress {
            let encoded = miniz_oxide::deflate::compress_to_vec_zlib(data, 6);
            (encoded.len() < data.len()).then_some(encoded)
        } else {
            None
        };
        let (payload, filter) = match compressed {
            Some(encoded) => (encoded, " /Filter /FlateDecode"),
            None => (data.to_vec(), ""),
        };
        let dictionary = dictionary.trim();
        let separator = if dictionary.is_empty() { "" } else { " " };
        let header = format!(
            "<< {dictionary}{separator}{filter} /Length {} >>\nstream\n",
            payload.len()
        );
        let header = header.replacen("<<  /", "<< /", 1);
        let mut body = Vec::with_capacity(header.len().saturating_add(payload.len() + 12));
        body.extend_from_slice(header.as_bytes());
        body.extend_from_slice(&payload);
        body.extend_from_slice(b"\nendstream");
        self.add_object(body)
    }

    fn finish(self, root: usize, info: usize) -> Result<Vec<u8>, IoError> {
        let mut output = Vec::new();
        output.extend_from_slice(b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n");
        let mut offsets = Vec::with_capacity(self.objects.len().saturating_add(1));
        offsets.push(0usize);
        for (index, body) in self.objects.iter().enumerate() {
            let id = index.saturating_add(1);
            offsets.push(output.len());
            output.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
            output.extend_from_slice(body);
            output.extend_from_slice(b"\nendobj\n");
        }
        let xref_offset = output.len();
        let count = self.objects.len().saturating_add(1);
        output.extend_from_slice(format!("xref\n0 {count}\n0000000000 65535 f \n").as_bytes());
        for offset in offsets.iter().skip(1) {
            output.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        output.extend_from_slice(
            format!(
                "trailer\n<< /Size {count} /Root {root} 0 R /Info {info} 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n"
            )
            .as_bytes(),
        );
        let actual = u64::try_from(output.len()).unwrap_or(u64::MAX);
        if actual > self.max_output_bytes {
            return Err(IoError::OutputTooLarge {
                actual,
                limit: self.max_output_bytes,
            });
        }
        Ok(output)
    }
}

struct PageData {
    content_id: usize,
    width: f64,
    height: f64,
}

pub(crate) struct PdfBuilder {
    writer: PdfWriter,
    catalog_id: usize,
    pages_id: usize,
    fonts: Vec<(&'static str, usize)>,
    gstates: BTreeMap<u64, String>,
    gstate_objects: BTreeMap<String, usize>,
    images: BTreeMap<String, Option<(String, u32, u32)>>,
    xobjects: Vec<(String, usize)>,
    shadings: Vec<(String, usize)>,
    embedded_glyphs: BTreeMap<u16, char>,
    embedded_widths: BTreeMap<u16, u16>,
    embedded_font_added: bool,
    pages: Vec<PageData>,
    max_pixels: u64,
}

impl PdfBuilder {
    pub(crate) fn new(limits: &IoLimits) -> Result<Self, IoError> {
        let mut writer = PdfWriter::new(limits.max_output_bytes);
        let catalog_id = writer.reserve();
        let pages_id = writer.reserve();
        let mut fonts = Vec::with_capacity(BASE14_FONTS.len().saturating_add(1));
        for (resource, base_font) in BASE14_FONTS {
            let body = format!(
                "<< /Type /Font /Subtype /Type1 /BaseFont /{base_font} /Encoding /WinAnsiEncoding >>"
            );
            let id = writer.add_object(body.into_bytes())?;
            fonts.push((resource, id));
        }
        Ok(Self {
            writer,
            catalog_id,
            pages_id,
            fonts,
            gstates: BTreeMap::new(),
            gstate_objects: BTreeMap::new(),
            images: BTreeMap::new(),
            xobjects: Vec::new(),
            shadings: Vec::new(),
            embedded_glyphs: BTreeMap::new(),
            embedded_widths: BTreeMap::new(),
            embedded_font_added: false,
            pages: Vec::new(),
            max_pixels: limits.max_pixels,
        })
    }

    pub(crate) fn add_page(
        &mut self,
        content: &str,
        width: f64,
        height: f64,
        compress: bool,
    ) -> Result<(), IoError> {
        let content_id = self.writer.add_stream("", content.as_bytes(), compress)?;
        self.pages.push(PageData {
            content_id,
            width,
            height,
        });
        Ok(())
    }

    pub(crate) fn extgstate(&mut self, alpha: f64) -> Result<Option<String>, IoError> {
        let alpha = alpha.clamp(0.0, 1.0);
        if alpha >= 0.9995 {
            return Ok(None);
        }
        let key = alpha.to_bits();
        if let Some(name) = self.gstates.get(&key) {
            return Ok(Some(name.clone()));
        }
        let name = format!("GS{}", self.gstates.len().saturating_add(1));
        let value = format_number(alpha);
        let body = format!("<< /Type /ExtGState /ca {value} /CA {value} >>");
        let id = self.writer.add_object(body.into_bytes())?;
        self.gstates.insert(key, name.clone());
        self.gstate_objects.insert(name.clone(), id);
        Ok(Some(name))
    }

    pub(crate) fn register_embedded_glyph(&mut self, glyph: u16, character: char, width: u16) {
        self.embedded_glyphs.entry(glyph).or_insert(character);
        self.embedded_widths.entry(glyph).or_insert(width);
    }

    pub(crate) fn shading_axial(
        &mut self,
        stops: &[GradientStop],
        from: Point,
        to: Point,
    ) -> Result<Option<String>, IoError> {
        let Some(stops) = normalized_stops(stops) else {
            return Ok(None);
        };
        let coords = [
            f64::from(from.x),
            f64::from(from.y),
            f64::from(to.x),
            f64::from(to.y),
        ];
        self.add_shading(2, &coords, &stops).map(Some)
    }

    pub(crate) fn shading_radial(
        &mut self,
        stops: &[GradientStop],
        center: Point,
        radius: f32,
    ) -> Result<Option<String>, IoError> {
        if !radius.is_finite() || radius <= 0.0 {
            return Ok(None);
        }
        let Some(stops) = normalized_stops(stops) else {
            return Ok(None);
        };
        let cx = f64::from(center.x);
        let cy = f64::from(center.y);
        let coords = [cx, cy, 0.0, cx, cy, f64::from(radius)];
        self.add_shading(3, &coords, &stops).map(Some)
    }

    fn add_shading(
        &mut self,
        shading_type: u8,
        coords: &[f64],
        stops: &[GradientStop],
    ) -> Result<String, IoError> {
        let function = self.build_gradient_function(stops)?;
        let coord_text: Vec<String> = coords.iter().map(|value| format_number(*value)).collect();
        let body = format!(
            "<< /ShadingType {shading_type} /ColorSpace /DeviceRGB /Coords [{}] /Function {function} /Extend [true true] >>",
            coord_text.join(" ")
        );
        let id = self.writer.add_object(body.into_bytes())?;
        let name = format!("Sh{}", self.shadings.len().saturating_add(1));
        self.shadings.push((name.clone(), id));
        Ok(name)
    }

    fn build_gradient_function(&mut self, stops: &[GradientStop]) -> Result<String, IoError> {
        if stops.len() <= 2 {
            let first = stops
                .first()
                .map_or(open_pencil_graph::Color::WHITE, |stop| {
                    sanitize_color(stop.color)
                });
            let last = stops
                .last()
                .map_or(first, |stop| sanitize_color(stop.color));
            let id = self.add_segment_function(first, last)?;
            return Ok(format!("{id} 0 R"));
        }
        let mut functions = Vec::with_capacity(stops.len().saturating_sub(1));
        for pair in stops.windows(2) {
            let Some((left, right)) = pair.first().zip(pair.get(1)) else {
                continue;
            };
            let id =
                self.add_segment_function(sanitize_color(left.color), sanitize_color(right.color))?;
            functions.push(format!("{id} 0 R"));
        }
        let bounds: Vec<String> = stops
            .iter()
            .skip(1)
            .take(stops.len().saturating_sub(2))
            .map(|stop| format_number(f64::from(stop.position)))
            .collect();
        let encode: Vec<String> = (0..functions.len()).map(|_| String::from("0 1")).collect();
        let body = format!(
            "<< /FunctionType 3 /Domain [0 1] /Functions [{}] /Bounds [{}] /Encode [{}] >>",
            functions.join(" "),
            bounds.join(" "),
            encode.join(" ")
        );
        let id = self.writer.add_object(body.into_bytes())?;
        Ok(format!("{id} 0 R"))
    }

    fn add_segment_function(
        &mut self,
        start: open_pencil_graph::Color,
        end: open_pencil_graph::Color,
    ) -> Result<usize, IoError> {
        let (r0, g0, b0, _) = color_components(start);
        let (r1, g1, b1, _) = color_components(end);
        let body = format!(
            "<< /FunctionType 2 /Domain [0 1] /C0 [{} {} {}] /C1 [{} {} {}] /N 1 >>",
            format_number(r0),
            format_number(g0),
            format_number(b0),
            format_number(r1),
            format_number(g1),
            format_number(b1),
        );
        self.writer.add_object(body.into_bytes())
    }

    pub(crate) fn image(
        &mut self,
        reference: &str,
        limits: &IoLimits,
    ) -> Result<Option<(String, u32, u32)>, IoError> {
        if let Some(cached) = self.images.get(reference) {
            return Ok(cached.clone());
        }
        let Some(decoded) = image::decode_image_reference(reference, limits)? else {
            self.images.insert(reference.to_owned(), None);
            return Ok(None);
        };
        let pixels = u64::from(decoded.width).saturating_mul(u64::from(decoded.height));
        if pixels > self.max_pixels {
            return Err(IoError::LimitExceeded {
                kind: "pixels",
                limit: self.max_pixels,
                actual: pixels,
            });
        }
        let pixel_count = usize::try_from(pixels).unwrap_or(0);
        let mut rgb = Vec::with_capacity(pixel_count.saturating_mul(3));
        let mut alpha = Vec::with_capacity(pixel_count);
        let mut has_alpha = false;
        for pixel in decoded.pixels.as_chunks::<4>().0 {
            let [red, green, blue, opacity] = *pixel;
            rgb.push(red);
            rgb.push(green);
            rgb.push(blue);
            alpha.push(opacity);
            has_alpha |= opacity != 255;
        }
        let smask = if has_alpha {
            let dict = format!(
                "/Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceGray /BitsPerComponent 8",
                decoded.width, decoded.height
            );
            Some(self.writer.add_stream(&dict, &alpha, true)?)
        } else {
            None
        };
        let mut dict = format!(
            "/Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8",
            decoded.width, decoded.height
        );
        if let Some(smask) = smask {
            dict.push_str(&format!(" /SMask {smask} 0 R"));
        }
        let id = self.writer.add_stream(&dict, &rgb, true)?;
        let name = format!("Im{}", self.xobjects.len().saturating_add(1));
        self.xobjects.push((name.clone(), id));
        let result = (name, decoded.width, decoded.height);
        self.images
            .insert(reference.to_owned(), Some(result.clone()));
        Ok(Some(result))
    }

    pub(crate) fn finish(mut self, title: &str) -> Result<Vec<u8>, IoError> {
        self.add_embedded_font()?;
        let resources_id = self.add_resources()?;
        let mut kid_ids = Vec::with_capacity(self.pages.len());
        for page in &self.pages {
            let page_id = self.writer.add_object(
                format!(
                    "<< /Type /Page /Parent {} 0 R /MediaBox [0 0 {} {}] /Resources {resources_id} 0 R /Contents {} 0 R >>",
                    self.pages_id,
                    format_number(page.width),
                    format_number(page.height),
                    page.content_id
                )
                .into_bytes(),
            )?;
            kid_ids.push(page_id);
        }
        let kids: Vec<String> = kid_ids.iter().map(|id| format!("{id} 0 R")).collect();
        let pages_body = format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            kid_ids.len()
        );
        self.writer
            .set_object(self.pages_id, pages_body.into_bytes())?;
        let catalog = format!("<< /Type /Catalog /Pages {} 0 R >>", self.pages_id);
        self.writer
            .set_object(self.catalog_id, catalog.into_bytes())?;
        let info_body = format!(
            "<< /Title {} /Producer (OpenPencil) /Creator (OpenPencil) /CreationDate (D:20240101000000Z) >>",
            pdf_string(title)
        );
        let info_id = self.writer.add_object(info_body.into_bytes())?;
        if self.pages.is_empty() {
            return Err(IoError::InvalidPdf("PDF export produced no pages"));
        }
        self.writer.finish(self.catalog_id, info_id)
    }

    fn add_embedded_font(&mut self) -> Result<(), IoError> {
        if self.embedded_glyphs.is_empty() || self.embedded_font_added {
            return Ok(());
        }
        let Some(ttf) = font::embedded_font() else {
            return Err(IoError::InvalidPdf("embedded font is unavailable"));
        };
        let font_file_id = self.writer.add_stream(
            &format!("/Length1 {}", ttf.bytes().len()),
            ttf.bytes(),
            true,
        )?;
        let bbox = ttf.bbox_1000();
        let descriptor = format!(
            "<< /Type /FontDescriptor /FontName /{EMBEDDED_BASE_FONT} /Flags 32 /FontBBox [{} {} {} {}] /ItalicAngle 0 /Ascent {} /Descent {} /CapHeight {} /StemV 80 /FontFile2 {font_file_id} 0 R >>",
            bbox[0],
            bbox[1],
            bbox[2],
            bbox[3],
            ttf.ascent_1000(),
            ttf.descent_1000(),
            ttf.ascent_1000(),
        );
        let descriptor_id = self.writer.add_object(descriptor.into_bytes())?;
        let widths: Vec<String> = self
            .embedded_widths
            .iter()
            .map(|(glyph, width)| format!("{glyph} [{width}]"))
            .collect();
        let cid_font = format!(
            "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /{EMBEDDED_BASE_FONT} /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor {descriptor_id} 0 R /CIDToGIDMap /Identity /DW 1000 /W [{}] >>",
            widths.join(" ")
        );
        let cid_font_id = self.writer.add_object(cid_font.into_bytes())?;
        let tounicode = font::build_to_unicode(&self.embedded_glyphs);
        let tounicode_id = self.writer.add_stream("", &tounicode, true)?;
        let type0 = format!(
            "<< /Type /Font /Subtype /Type0 /BaseFont /{EMBEDDED_BASE_FONT} /Encoding /Identity-H /DescendantFonts [{cid_font_id} 0 R] /ToUnicode {tounicode_id} 0 R >>"
        );
        let type0_id = self.writer.add_object(type0.into_bytes())?;
        self.fonts.push((EMBEDDED_FONT_NAME, type0_id));
        self.embedded_font_added = true;
        Ok(())
    }

    fn add_resources(&mut self) -> Result<usize, IoError> {
        let mut body = String::from("<< /ProcSet [/PDF /Text /ImageB /ImageC /ImageI] /Font <<");
        for (name, id) in &self.fonts {
            body.push_str(&format!(" /{name} {id} 0 R"));
        }
        body.push_str(" >>");
        if !self.gstate_objects.is_empty() {
            body.push_str(" /ExtGState <<");
            for (name, id) in &self.gstate_objects {
                body.push_str(&format!(" /{name} {id} 0 R"));
            }
            body.push_str(" >>");
        }
        if !self.xobjects.is_empty() {
            body.push_str(" /XObject <<");
            for (name, id) in &self.xobjects {
                body.push_str(&format!(" /{name} {id} 0 R"));
            }
            body.push_str(" >>");
        }
        if !self.shadings.is_empty() {
            body.push_str(" /Shading <<");
            for (name, id) in &self.shadings {
                body.push_str(&format!(" /{name} {id} 0 R"));
            }
            body.push_str(" >>");
        }
        body.push_str(" >>");
        self.writer.add_object(body.into_bytes())
    }
}

fn normalized_stops(stops: &[GradientStop]) -> Option<Vec<GradientStop>> {
    let mut output: Vec<GradientStop> = stops
        .iter()
        .filter_map(|stop| {
            if stop.position.is_finite() && stop.color.is_finite() {
                Some(GradientStop {
                    position: stop.position.clamp(0.0, 1.0),
                    color: sanitize_color(stop.color),
                })
            } else {
                None
            }
        })
        .collect();
    if output.is_empty() {
        return None;
    }
    output.sort_by(|left, right| left.position.total_cmp(&right.position));
    let first = *output.first()?;
    if first.position > 0.0 {
        output.insert(
            0,
            GradientStop {
                position: 0.0,
                color: first.color,
            },
        );
    }
    let last = *output.last()?;
    if last.position < 1.0 {
        output.push(GradientStop {
            position: 1.0,
            color: last.color,
        });
    }
    let mut deduped: Vec<GradientStop> = Vec::with_capacity(output.len());
    for stop in output {
        if let Some(previous) = deduped.last_mut()
            && (previous.position - stop.position).abs() < 1.0e-6
        {
            *previous = stop;
        } else {
            deduped.push(stop);
        }
    }
    Some(deduped)
}

fn pdf_string(text: &str) -> String {
    let mut encoded = Vec::with_capacity(text.len());
    let mut literal = true;
    for character in text.chars() {
        if character == '\n' || character == '\r' {
            encoded.push(b' ');
            continue;
        }
        if let Some(byte) = font::winansi_byte(character) {
            encoded.push(byte);
        } else {
            literal = false;
            break;
        }
    }
    if literal {
        let mut output = String::from("(");
        for byte in encoded {
            match byte {
                b'(' => output.push_str("\\("),
                b')' => output.push_str("\\)"),
                b'\\' => output.push_str("\\\\"),
                0x20..=0x7e => output.push(char::from(byte)),
                _ => output.push_str(&format!("\\{:03o}", byte)),
            }
        }
        output.push(')');
        return output;
    }
    let mut output = String::from("<FEFF");
    for character in text.chars() {
        font::push_utf16_hex(character, &mut output);
    }
    output.push('>');
    output
}
