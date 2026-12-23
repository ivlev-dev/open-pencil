//! Numeric, unit, SVG transform, and affine helpers for SVG import.

/// Scanner for SVG number lists and path data.
pub(crate) struct NumberScanner<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> NumberScanner<'a> {
    pub(crate) fn new(text: &'a str) -> Self {
        Self {
            bytes: text.as_bytes(),
            pos: 0,
        }
    }

    pub(crate) fn skip_separators(&mut self) {
        while let Some(byte) = self.bytes.get(self.pos) {
            if byte.is_ascii_whitespace() || *byte == b',' {
                self.pos = self.pos.saturating_add(1);
            } else {
                break;
            }
        }
    }

    pub(crate) fn peek_byte(&mut self) -> Option<u8> {
        self.skip_separators();
        self.bytes.get(self.pos).copied()
    }

    pub(crate) fn take_byte(&mut self) -> Option<u8> {
        self.skip_separators();
        let byte = self.bytes.get(self.pos).copied()?;
        self.pos = self.pos.saturating_add(1);
        Some(byte)
    }

    pub(crate) fn is_eof(&mut self) -> bool {
        self.skip_separators();
        self.pos >= self.bytes.len()
    }

    pub(crate) fn parse_flag(&mut self) -> Option<bool> {
        self.skip_separators();
        match self.bytes.get(self.pos) {
            Some(b'0') => {
                self.pos = self.pos.saturating_add(1);
                Some(false)
            }
            Some(b'1') => {
                self.pos = self.pos.saturating_add(1);
                Some(true)
            }
            _ => None,
        }
    }

    pub(crate) fn parse_number(&mut self) -> Option<f64> {
        self.skip_separators();
        let start = self.pos;
        let mut index = start;
        if matches!(self.bytes.get(index), Some(b'+' | b'-')) {
            index = index.saturating_add(1);
        }
        let mut digits = 0usize;
        while matches!(self.bytes.get(index), Some(byte) if byte.is_ascii_digit()) {
            index = index.saturating_add(1);
            digits = digits.saturating_add(1);
        }
        if self.bytes.get(index) == Some(&b'.') {
            index = index.saturating_add(1);
            while matches!(self.bytes.get(index), Some(byte) if byte.is_ascii_digit()) {
                index = index.saturating_add(1);
                digits = digits.saturating_add(1);
            }
        }
        if digits == 0 {
            return None;
        }
        if matches!(self.bytes.get(index), Some(b'e' | b'E')) {
            let exponent_start = index;
            index = index.saturating_add(1);
            if matches!(self.bytes.get(index), Some(b'+' | b'-')) {
                index = index.saturating_add(1);
            }
            let mut exponent_digits = 0usize;
            while matches!(self.bytes.get(index), Some(byte) if byte.is_ascii_digit()) {
                index = index.saturating_add(1);
                exponent_digits = exponent_digits.saturating_add(1);
            }
            if exponent_digits == 0 {
                index = exponent_start;
            }
        }
        let slice = self.bytes.get(start..index)?;
        let text = std::str::from_utf8(slice).ok()?;
        let value: f64 = text.parse().ok()?;
        if !value.is_finite() {
            return None;
        }
        self.pos = index;
        Some(value)
    }

    pub(crate) fn parse_numbers(&mut self) -> Option<Vec<f64>> {
        let mut values = Vec::new();
        while !self.is_eof() {
            values.push(self.parse_number()?);
        }
        Some(values)
    }
}

/// Parses a single finite SVG number.
pub(crate) fn parse_number(text: &str) -> Option<f64> {
    let mut scanner = NumberScanner::new(text);
    let value = scanner.parse_number()?;
    if scanner.is_eof() { Some(value) } else { None }
}

/// Parses a list of SVG numbers separated by whitespace and/or commas.
pub(crate) fn parse_number_list(text: &str) -> Option<Vec<f64>> {
    let mut scanner = NumberScanner::new(text);
    let values = scanner.parse_numbers()?;
    if values.is_empty() {
        None
    } else {
        Some(values)
    }
}

/// Parses an SVG length with optional percentage reference and absolute CSS units.
pub(crate) fn parse_length(text: &str, reference: Option<f64>) -> Option<f64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(percent) = trimmed.strip_suffix('%') {
        let value = parse_number(percent)?;
        let reference = reference?;
        let result = value / 100.0 * reference;
        return result.is_finite().then_some(result);
    }
    let lower = trimmed.to_ascii_lowercase();
    let units: [(&str, f64); 8] = [
        ("px", 1.0),
        ("pt", 96.0 / 72.0),
        ("pc", 16.0),
        ("in", 96.0),
        ("cm", 96.0 / 2.54),
        ("mm", 96.0 / 25.4),
        ("em", 16.0),
        ("ex", 8.0),
    ];
    for (suffix, factor) in units {
        if let Some(number) = lower.strip_suffix(suffix) {
            let value = parse_number(number)?;
            let result = value * factor;
            return result.is_finite().then_some(result);
        }
    }
    parse_number(trimmed)
}

/// Casts a finite `f64` to `f32`, clamping extreme coordinates to a safe range.
#[expect(
    clippy::cast_possible_truncation,
    reason = "graph geometry is stored as f32; values are finite and clamped before casting"
)]
pub(crate) fn to_f32(value: f64) -> f32 {
    if !value.is_finite() {
        return 0.0;
    }
    value.clamp(-1.0e8, 1.0e8) as f32
}

/// Converts a finite number to a clamped positive `f32` dimension.
pub(crate) fn to_dimension(value: f64) -> f32 {
    if !value.is_finite() || value <= 0.0 {
        0.0
    } else {
        to_f32(value.min(1.0e8))
    }
}

/// Formats a finite number with at most four decimal places, deterministically.
pub(crate) fn format_number(value: f64) -> String {
    if !value.is_finite() {
        return String::from("0");
    }
    let rounded = (value * 10_000.0).round() / 10_000.0;
    if rounded == 0.0 {
        return String::from("0");
    }
    let mut text = format!("{rounded:.4}");
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    if text == "-0" || text.is_empty() {
        String::from("0")
    } else {
        text
    }
}

/// Converts a font weight to a clamped `u16`.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is clamped to the 1..=1000 range before conversion"
)]
pub(crate) fn to_font_weight(value: f64) -> u16 {
    if !value.is_finite() {
        return 400;
    }
    value.clamp(1.0, 1000.0).round() as u16
}

/// 2D affine matrix in SVG's `matrix(a b c d e f)` layout.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Affine {
    pub(crate) a: f64,
    pub(crate) b: f64,
    pub(crate) c: f64,
    pub(crate) d: f64,
    pub(crate) e: f64,
    pub(crate) f: f64,
}

impl Affine {
    pub(crate) const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };

    pub(crate) const fn translate(tx: f64, ty: f64) -> Self {
        Self {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: tx,
            f: ty,
        }
    }

    pub(crate) const fn scale(sx: f64, sy: f64) -> Self {
        Self {
            a: sx,
            b: 0.0,
            c: 0.0,
            d: sy,
            e: 0.0,
            f: 0.0,
        }
    }

    pub(crate) fn rotate(degrees: f64) -> Self {
        let radians = degrees.to_radians();
        let (sin, cos) = radians.sin_cos();
        Self {
            a: cos,
            b: sin,
            c: -sin,
            d: cos,
            e: 0.0,
            f: 0.0,
        }
    }

    pub(crate) fn concat(self, other: Self) -> Self {
        Self {
            a: self.a * other.a + self.c * other.b,
            b: self.b * other.a + self.d * other.b,
            c: self.a * other.c + self.c * other.d,
            d: self.b * other.c + self.d * other.d,
            e: self.a * other.e + self.c * other.f + self.e,
            f: self.b * other.e + self.d * other.f + self.f,
        }
    }

    pub(crate) fn apply(self, x: f64, y: f64) -> (f64, f64) {
        (
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }

    pub(crate) fn determinant(self) -> f64 {
        self.a * self.d - self.b * self.c
    }

    pub(crate) fn is_finite(self) -> bool {
        self.a.is_finite()
            && self.b.is_finite()
            && self.c.is_finite()
            && self.d.is_finite()
            && self.e.is_finite()
            && self.f.is_finite()
    }

    /// Returns scale and rotation when this matrix is a rotation plus uniform positive scale.
    pub(crate) fn similarity(self) -> Option<Similarity> {
        let first = self.a.hypot(self.b);
        let second = self.c.hypot(self.d);
        if !first.is_finite() || !second.is_finite() || first <= 1.0e-9 || second <= 1.0e-9 {
            return None;
        }
        let scale = first.max(second);
        if (first - second).abs() > scale * 1.0e-3 {
            return None;
        }
        let dot = self.a * self.c + self.b * self.d;
        if dot.abs() > first * second * 1.0e-3 {
            return None;
        }
        if self.determinant() <= 0.0 {
            return None;
        }
        let rotation = self.b.atan2(self.a).to_degrees();
        Some(Similarity {
            scale: (first + second) * 0.5,
            rotation,
        })
    }

    /// Average linear scale factor, used to scale strokes and text under arbitrary matrices.
    pub(crate) fn average_scale(self) -> f64 {
        let determinant = self.determinant().abs();
        let scale = determinant.sqrt();
        if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        }
    }
}

/// Uniform scale and rotation extracted from a similarity transform.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Similarity {
    pub(crate) scale: f64,
    pub(crate) rotation: f64,
}

/// Parses an SVG `transform` attribute.
pub(crate) fn parse_transform(text: &str) -> Result<Affine, ()> {
    let mut result = Affine::IDENTITY;
    let mut bytes = text.as_bytes();
    let mut index = 0usize;
    loop {
        while let Some(byte) = bytes.get(index) {
            if byte.is_ascii_whitespace() || *byte == b',' {
                index = index.saturating_add(1);
            } else {
                break;
            }
        }
        if index >= bytes.len() {
            break;
        }
        let name_start = index;
        while matches!(bytes.get(index), Some(byte) if byte.is_ascii_alphabetic()) {
            index = index.saturating_add(1);
        }
        if index == name_start {
            return Err(());
        }
        let name = std::str::from_utf8(bytes.get(name_start..index).ok_or(())?).map_err(|_| ())?;
        while matches!(bytes.get(index), Some(byte) if byte.is_ascii_whitespace()) {
            index = index.saturating_add(1);
        }
        if bytes.get(index) != Some(&b'(') {
            return Err(());
        }
        index = index.saturating_add(1);
        let args_start = index;
        let mut depth = 1usize;
        while index < bytes.len() && depth > 0 {
            match bytes[index] {
                b'(' => depth = depth.saturating_add(1),
                b')' => depth = depth.saturating_sub(1),
                _ => {}
            }
            if depth > 0 {
                index = index.saturating_add(1);
            }
        }
        if depth != 0 {
            return Err(());
        }
        let args_text =
            std::str::from_utf8(bytes.get(args_start..index).ok_or(())?).map_err(|_| ())?;
        index = index.saturating_add(1);
        let args = parse_transform_args(args_text, name).ok_or(())?;
        let function = match name {
            "matrix" => {
                let [a, b, c, d, e, f] = args.as_slice() else {
                    return Err(());
                };
                Affine {
                    a: *a,
                    b: *b,
                    c: *c,
                    d: *d,
                    e: *e,
                    f: *f,
                }
            }
            "translate" | "translateX" | "translateY" => match args.as_slice() {
                [tx] if name == "translateX" => Affine::translate(*tx, 0.0),
                [ty] if name == "translateY" => Affine::translate(0.0, *ty),
                [tx] if name == "translate" => Affine::translate(*tx, 0.0),
                [tx, ty] if name == "translate" || name == "translateX" => {
                    Affine::translate(*tx, *ty)
                }
                [tx, ty] if name == "translateY" => Affine::translate(*tx, *ty),
                _ => return Err(()),
            },
            "scale" | "scaleX" | "scaleY" => match args.as_slice() {
                [sx] if name == "scaleX" => Affine::scale(*sx, 1.0),
                [sy] if name == "scaleY" => Affine::scale(1.0, *sy),
                [sx] if name == "scale" => Affine::scale(*sx, *sx),
                [sx, sy] => Affine::scale(*sx, *sy),
                _ => return Err(()),
            },
            "rotate" => match args.as_slice() {
                [angle] => Affine::rotate(*angle),
                [angle, cx, cy] => Affine::translate(*cx, *cy)
                    .concat(Affine::rotate(*angle))
                    .concat(Affine::translate(-*cx, -*cy)),
                _ => return Err(()),
            },
            "skewX" => match args.as_slice() {
                [angle] => Affine {
                    a: 1.0,
                    b: 0.0,
                    c: angle.to_radians().tan(),
                    d: 1.0,
                    e: 0.0,
                    f: 0.0,
                },
                _ => return Err(()),
            },
            "skewY" => match args.as_slice() {
                [angle] => Affine {
                    a: 1.0,
                    b: angle.to_radians().tan(),
                    c: 0.0,
                    d: 1.0,
                    e: 0.0,
                    f: 0.0,
                },
                _ => return Err(()),
            },
            _ => return Err(()),
        };
        if !function.is_finite() {
            return Err(());
        }
        result = result.concat(function);
        bytes = bytes.get(index..).unwrap_or(&[]);
        index = 0;
    }
    Ok(result)
}

fn parse_transform_args(text: &str, name: &str) -> Option<Vec<f64>> {
    let mut scanner = NumberScanner::new(text);
    let mut values = Vec::new();
    loop {
        if scanner.is_eof() {
            break;
        }
        let value = scanner.parse_number()?;
        let unit_start = scanner.pos;
        let bytes = text.as_bytes();
        let mut unit_end = unit_start;
        while let Some(byte) = bytes.get(unit_end) {
            if byte.is_ascii_alphabetic() || *byte == b'%' {
                unit_end = unit_end.saturating_add(1);
            } else {
                break;
            }
        }
        let unit = text.get(unit_start..unit_end).unwrap_or("");
        scanner.pos = unit_end;
        let factor = if unit.is_empty() {
            1.0
        } else if matches!(name, "rotate" | "skewX" | "skewY") {
            match unit.to_ascii_lowercase().as_str() {
                "deg" => 1.0,
                "rad" => 180.0 / std::f64::consts::PI,
                "grad" => 0.9,
                "turn" => 360.0,
                _ => return None,
            }
        } else {
            match unit.to_ascii_lowercase().as_str() {
                "px" => 1.0,
                "pt" => 96.0 / 72.0,
                "pc" => 16.0,
                "in" => 96.0,
                "cm" => 96.0 / 2.54,
                "mm" => 96.0 / 25.4,
                "em" => 16.0,
                "ex" => 8.0,
                "%" => 0.01,
                _ => return None,
            }
        };
        let converted = value * factor;
        if !converted.is_finite() {
            return None;
        }
        values.push(converted);
    }
    if values.is_empty() {
        return None;
    }
    Some(values)
}
