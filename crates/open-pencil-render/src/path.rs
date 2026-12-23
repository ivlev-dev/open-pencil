//! SVG path data parsing into normalized render path segments.

use std::f64::consts::PI;

use crate::scene::PathSegment;

/// Maximum accepted SVG path data length in bytes.
pub(crate) const MAX_PATH_DATA_BYTES: usize = 4 * 1024 * 1024;
/// Maximum normalized segments produced from one SVG path.
pub(crate) const MAX_PATH_SEGMENTS: usize = 100_000;

/// Why SVG path data could not be parsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PathError {
    Invalid,
    TooMany,
}

/// Parses SVG path data into normalized move, line, cubic, and close segments.
pub(crate) fn parse_svg_path(
    data: &str,
    max_segments: usize,
) -> Result<Vec<PathSegment>, PathError> {
    if data.len() > MAX_PATH_DATA_BYTES {
        return Err(PathError::TooMany);
    }
    let max_segments = max_segments.min(MAX_PATH_SEGMENTS);
    let mut scanner = NumberScanner::new(data);
    let mut segments = Vec::new();
    let mut command: Option<u8> = None;
    let mut current = (0.0, 0.0);
    let mut subpath_start = (0.0, 0.0);
    let mut last_cubic: Option<(f64, f64)> = None;
    let mut last_quad: Option<(f64, f64)> = None;

    loop {
        if scanner.is_eof() {
            break;
        }
        let byte = scanner.peek_byte().ok_or(PathError::Invalid)?;
        if byte.is_ascii_alphabetic() {
            scanner.take_byte();
            if !matches!(
                byte,
                b'M' | b'm'
                    | b'L'
                    | b'l'
                    | b'H'
                    | b'h'
                    | b'V'
                    | b'v'
                    | b'C'
                    | b'c'
                    | b'S'
                    | b's'
                    | b'Q'
                    | b'q'
                    | b'T'
                    | b't'
                    | b'A'
                    | b'a'
                    | b'Z'
                    | b'z'
            ) {
                return Err(PathError::Invalid);
            }
            command = Some(byte);
        } else if command.is_none() {
            return Err(PathError::Invalid);
        }

        let Some(cmd) = command else {
            return Err(PathError::Invalid);
        };
        if matches!(cmd, b'Z' | b'z') {
            push_segment(&mut segments, PathSegment::Close, max_segments)?;
            current = subpath_start;
            last_cubic = None;
            last_quad = None;
            command = None;
            continue;
        }
        if !has_more_numbers(&mut scanner) {
            return Err(PathError::Invalid);
        }
        let relative = cmd.is_ascii_lowercase();
        match cmd {
            b'M' | b'm' => {
                let mut first = true;
                loop {
                    let x = scanner.parse_number().ok_or(PathError::Invalid)?;
                    let y = scanner.parse_number().ok_or(PathError::Invalid)?;
                    let point = if relative {
                        (current.0 + x, current.1 + y)
                    } else {
                        (x, y)
                    };
                    if first {
                        push_segment(&mut segments, move_segment(point.0, point.1)?, max_segments)?;
                        subpath_start = point;
                        first = false;
                    } else {
                        push_segment(&mut segments, line_segment(point.0, point.1)?, max_segments)?;
                    }
                    current = point;
                    last_cubic = None;
                    last_quad = None;
                    if !has_more_numbers(&mut scanner) {
                        break;
                    }
                }
            }
            b'L' | b'l' => loop {
                let x = scanner.parse_number().ok_or(PathError::Invalid)?;
                let y = scanner.parse_number().ok_or(PathError::Invalid)?;
                let point = if relative {
                    (current.0 + x, current.1 + y)
                } else {
                    (x, y)
                };
                push_segment(&mut segments, line_segment(point.0, point.1)?, max_segments)?;
                current = point;
                last_cubic = None;
                last_quad = None;
                if !has_more_numbers(&mut scanner) {
                    break;
                }
            },
            b'H' | b'h' => loop {
                let x = scanner.parse_number().ok_or(PathError::Invalid)?;
                let point = if relative {
                    (current.0 + x, current.1)
                } else {
                    (x, current.1)
                };
                push_segment(&mut segments, line_segment(point.0, point.1)?, max_segments)?;
                current = point;
                last_cubic = None;
                last_quad = None;
                if !has_more_numbers(&mut scanner) {
                    break;
                }
            },
            b'V' | b'v' => loop {
                let y = scanner.parse_number().ok_or(PathError::Invalid)?;
                let point = if relative {
                    (current.0, current.1 + y)
                } else {
                    (current.0, y)
                };
                push_segment(&mut segments, line_segment(point.0, point.1)?, max_segments)?;
                current = point;
                last_cubic = None;
                last_quad = None;
                if !has_more_numbers(&mut scanner) {
                    break;
                }
            },
            b'C' | b'c' => loop {
                let mut values = [0.0_f64; 6];
                for value in &mut values {
                    *value = scanner.parse_number().ok_or(PathError::Invalid)?;
                }
                let (x1, y1, x2, y2, x, y) = if relative {
                    (
                        current.0 + values[0],
                        current.1 + values[1],
                        current.0 + values[2],
                        current.1 + values[3],
                        current.0 + values[4],
                        current.1 + values[5],
                    )
                } else {
                    (
                        values[0], values[1], values[2], values[3], values[4], values[5],
                    )
                };
                push_segment(
                    &mut segments,
                    cubic_segment(x1, y1, x2, y2, x, y)?,
                    max_segments,
                )?;
                last_cubic = Some((x2, y2));
                last_quad = None;
                current = (x, y);
                if !has_more_numbers(&mut scanner) {
                    break;
                }
            },
            b'S' | b's' => loop {
                let mut values = [0.0_f64; 4];
                for value in &mut values {
                    *value = scanner.parse_number().ok_or(PathError::Invalid)?;
                }
                let (x1, y1) = match last_cubic {
                    Some((px, py)) => (2.0 * current.0 - px, 2.0 * current.1 - py),
                    None => current,
                };
                let (x2, y2, x, y) = if relative {
                    (
                        current.0 + values[0],
                        current.1 + values[1],
                        current.0 + values[2],
                        current.1 + values[3],
                    )
                } else {
                    (values[0], values[1], values[2], values[3])
                };
                push_segment(
                    &mut segments,
                    cubic_segment(x1, y1, x2, y2, x, y)?,
                    max_segments,
                )?;
                last_cubic = Some((x2, y2));
                last_quad = None;
                current = (x, y);
                if !has_more_numbers(&mut scanner) {
                    break;
                }
            },
            b'Q' | b'q' => loop {
                let mut values = [0.0_f64; 4];
                for value in &mut values {
                    *value = scanner.parse_number().ok_or(PathError::Invalid)?;
                }
                let (qx, qy, x, y) = if relative {
                    (
                        current.0 + values[0],
                        current.1 + values[1],
                        current.0 + values[2],
                        current.1 + values[3],
                    )
                } else {
                    (values[0], values[1], values[2], values[3])
                };
                let (x1, y1, x2, y2) = quadratic_to_cubic(current, (qx, qy), (x, y));
                push_segment(
                    &mut segments,
                    cubic_segment(x1, y1, x2, y2, x, y)?,
                    max_segments,
                )?;
                last_quad = Some((qx, qy));
                last_cubic = None;
                current = (x, y);
                if !has_more_numbers(&mut scanner) {
                    break;
                }
            },
            b'T' | b't' => loop {
                let x = scanner.parse_number().ok_or(PathError::Invalid)?;
                let y = scanner.parse_number().ok_or(PathError::Invalid)?;
                let (qx, qy) = match last_quad {
                    Some((px, py)) => (2.0 * current.0 - px, 2.0 * current.1 - py),
                    None => current,
                };
                let point = if relative {
                    (current.0 + x, current.1 + y)
                } else {
                    (x, y)
                };
                let (x1, y1, x2, y2) = quadratic_to_cubic(current, (qx, qy), point);
                push_segment(
                    &mut segments,
                    cubic_segment(x1, y1, x2, y2, point.0, point.1)?,
                    max_segments,
                )?;
                last_quad = Some((qx, qy));
                last_cubic = None;
                current = point;
                if !has_more_numbers(&mut scanner) {
                    break;
                }
            },
            b'A' | b'a' => loop {
                let rx = scanner.parse_number().ok_or(PathError::Invalid)?;
                let ry = scanner.parse_number().ok_or(PathError::Invalid)?;
                let rotation = scanner.parse_number().ok_or(PathError::Invalid)?;
                let large_arc = scanner.parse_flag().ok_or(PathError::Invalid)?;
                let sweep = scanner.parse_flag().ok_or(PathError::Invalid)?;
                let x = scanner.parse_number().ok_or(PathError::Invalid)?;
                let y = scanner.parse_number().ok_or(PathError::Invalid)?;
                let end = if relative {
                    (current.0 + x, current.1 + y)
                } else {
                    (x, y)
                };
                arc_to_cubics(
                    &mut segments,
                    current,
                    (rx, ry, rotation),
                    large_arc,
                    sweep,
                    end,
                    max_segments,
                )?;
                current = end;
                last_cubic = None;
                last_quad = None;
                if !has_more_numbers(&mut scanner) {
                    break;
                }
            },
            _ => return Err(PathError::Invalid),
        }
    }
    Ok(segments)
}

struct NumberScanner<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> NumberScanner<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            bytes: text.as_bytes(),
            pos: 0,
        }
    }

    fn skip_separators(&mut self) {
        while let Some(byte) = self.bytes.get(self.pos) {
            if byte.is_ascii_whitespace() || *byte == b',' {
                self.pos = self.pos.saturating_add(1);
            } else {
                break;
            }
        }
    }

    fn peek_byte(&mut self) -> Option<u8> {
        self.skip_separators();
        self.bytes.get(self.pos).copied()
    }

    fn take_byte(&mut self) -> Option<u8> {
        self.skip_separators();
        let byte = self.bytes.get(self.pos).copied()?;
        self.pos = self.pos.saturating_add(1);
        Some(byte)
    }

    fn is_eof(&mut self) -> bool {
        self.skip_separators();
        self.pos >= self.bytes.len()
    }

    fn parse_flag(&mut self) -> Option<bool> {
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

    fn parse_number(&mut self) -> Option<f64> {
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
}

fn has_more_numbers(scanner: &mut NumberScanner<'_>) -> bool {
    matches!(scanner.peek_byte(), Some(byte) if !byte.is_ascii_alphabetic())
}

fn coordinate(value: f64) -> Result<f32, PathError> {
    if !value.is_finite() {
        return Err(PathError::Invalid);
    }
    Ok(clamp_coordinate(value))
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "finite values are clamped to the f32 coordinate range before casting"
)]
fn clamp_coordinate(value: f64) -> f32 {
    value.clamp(-1.0e8, 1.0e8) as f32
}

fn move_segment(x: f64, y: f64) -> Result<PathSegment, PathError> {
    Ok(PathSegment::Move {
        x: coordinate(x)?,
        y: coordinate(y)?,
    })
}

fn line_segment(x: f64, y: f64) -> Result<PathSegment, PathError> {
    Ok(PathSegment::Line {
        x: coordinate(x)?,
        y: coordinate(y)?,
    })
}

fn cubic_segment(
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    x: f64,
    y: f64,
) -> Result<PathSegment, PathError> {
    Ok(PathSegment::Cubic {
        x1: coordinate(x1)?,
        y1: coordinate(y1)?,
        x2: coordinate(x2)?,
        y2: coordinate(y2)?,
        x: coordinate(x)?,
        y: coordinate(y)?,
    })
}

fn push_segment(
    segments: &mut Vec<PathSegment>,
    segment: PathSegment,
    max_segments: usize,
) -> Result<(), PathError> {
    if segments.len() >= max_segments {
        return Err(PathError::TooMany);
    }
    segments.push(segment);
    Ok(())
}

fn quadratic_to_cubic(p0: (f64, f64), q: (f64, f64), p1: (f64, f64)) -> (f64, f64, f64, f64) {
    let c1 = (
        p0.0 + 2.0 / 3.0 * (q.0 - p0.0),
        p0.1 + 2.0 / 3.0 * (q.1 - p0.1),
    );
    let c2 = (
        p1.0 + 2.0 / 3.0 * (q.0 - p1.0),
        p1.1 + 2.0 / 3.0 * (q.1 - p1.1),
    );
    (c1.0, c1.1, c2.0, c2.1)
}

fn arc_to_cubics(
    segments: &mut Vec<PathSegment>,
    start: (f64, f64),
    radii: (f64, f64, f64),
    large_arc: bool,
    sweep: bool,
    end: (f64, f64),
    max_segments: usize,
) -> Result<(), PathError> {
    if (start.0 - end.0).abs() < 1.0e-9 && (start.1 - end.1).abs() < 1.0e-9 {
        return Ok(());
    }
    let rx = radii.0.abs();
    let ry = radii.1.abs();
    if rx < 1.0e-9 || ry < 1.0e-9 {
        return push_segment(segments, line_segment(end.0, end.1)?, max_segments);
    }
    let phi = radii.2.to_radians();
    let (sin_phi, cos_phi) = phi.sin_cos();
    let dx2 = (start.0 - end.0) * 0.5;
    let dy2 = (start.1 - end.1) * 0.5;
    let x1p = cos_phi * dx2 + sin_phi * dy2;
    let y1p = -sin_phi * dx2 + cos_phi * dy2;
    let mut rx = rx;
    let mut ry = ry;
    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        let scale = lambda.sqrt();
        rx *= scale;
        ry *= scale;
    }
    let rx2 = rx * rx;
    let ry2 = ry * ry;
    let x1p2 = x1p * x1p;
    let y1p2 = y1p * y1p;
    let denominator = rx2 * y1p2 + ry2 * x1p2;
    let mut factor = if denominator > 0.0 {
        ((rx2 * ry2 - rx2 * y1p2 - ry2 * x1p2) / denominator)
            .max(0.0)
            .sqrt()
    } else {
        0.0
    };
    if large_arc == sweep {
        factor = -factor;
    }
    let cxp = factor * rx * y1p / ry;
    let cyp = -factor * ry * x1p / rx;
    let cx = cos_phi * cxp - sin_phi * cyp + (start.0 + end.0) * 0.5;
    let cy = sin_phi * cxp + cos_phi * cyp + (start.1 + end.1) * 0.5;
    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;
    let theta1 = uy.atan2(ux);
    let mut delta = (ux * vy - uy * vx).atan2(ux * vx + uy * vy);
    if sweep && delta < 0.0 {
        delta += 2.0 * PI;
    } else if !sweep && delta > 0.0 {
        delta -= 2.0 * PI;
    }
    let mut count = 1usize;
    while delta.abs() > count as f64 * (PI * 0.5) && count < 8 {
        count = count.saturating_add(1);
    }
    let step = delta / count as f64;
    let kappa_factor = 4.0 / 3.0 * (step * 0.25).tan();
    for index in 0..count {
        let angle_start = theta1 + step * index as f64;
        let angle_end = angle_start + step;
        let (s1, c1) = angle_start.sin_cos();
        let (s2, c2) = angle_end.sin_cos();
        let unit = [
            (c1, s1),
            (c1 - kappa_factor * s1, s1 + kappa_factor * c1),
            (c2 + kappa_factor * s2, s2 - kappa_factor * c2),
            (c2, s2),
        ];
        let map = |point: (f64, f64)| -> (f64, f64) {
            let x = cx + rx * cos_phi * point.0 - ry * sin_phi * point.1;
            let y = cy + rx * sin_phi * point.0 + ry * cos_phi * point.1;
            (x, y)
        };
        let p1 = map(unit[1]);
        let p2 = map(unit[2]);
        let p3 = map(unit[3]);
        push_segment(
            segments,
            cubic_segment(p1.0, p1.1, p2.0, p2.1, p3.0, p3.1)?,
            max_segments,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{PathError, parse_svg_path};
    use crate::scene::PathSegment;

    #[test]
    fn parses_absolute_and_relative_commands() {
        let segments = parse_svg_path("M 1 2 L 3 4 H 5 V 6 Z", 64).unwrap();
        assert_eq!(
            segments,
            vec![
                PathSegment::Move { x: 1.0, y: 2.0 },
                PathSegment::Line { x: 3.0, y: 4.0 },
                PathSegment::Line { x: 5.0, y: 4.0 },
                PathSegment::Line { x: 5.0, y: 6.0 },
                PathSegment::Close,
            ]
        );

        let relative = parse_svg_path("m 10 10 l 5 0 v 5 h -5 z", 64).unwrap();
        assert_eq!(
            relative,
            vec![
                PathSegment::Move { x: 10.0, y: 10.0 },
                PathSegment::Line { x: 15.0, y: 10.0 },
                PathSegment::Line { x: 15.0, y: 15.0 },
                PathSegment::Line { x: 10.0, y: 15.0 },
                PathSegment::Close,
            ]
        );
    }

    #[test]
    fn converts_quadratic_smooth_and_arc_commands_to_cubics() {
        let segments = parse_svg_path(
            "M 0 0 Q 10 10 20 0 T 40 0 S 50 10 60 0 A 10 10 0 0 1 80 0",
            64,
        )
        .unwrap();
        assert!(segments.len() >= 5);
        assert!(matches!(segments[1], PathSegment::Cubic { .. }));
        assert!(matches!(segments[2], PathSegment::Cubic { .. }));
        assert!(matches!(segments[3], PathSegment::Cubic { .. }));
        let last = segments.last().copied().unwrap();
        let PathSegment::Cubic { x, y, .. } = last else {
            panic!("expected arc cubic, got {last:?}");
        };
        assert!((x - 80.0).abs() < 1.0e-3, "x={x}");
        assert!(y.abs() < 1.0e-3, "y={y}");
    }

    #[test]
    fn rejects_invalid_data_and_enforces_segment_limit() {
        assert_eq!(parse_svg_path("", 64).unwrap(), Vec::new());
        assert_eq!(parse_svg_path("X 1 2", 64), Err(PathError::Invalid));
        assert_eq!(parse_svg_path("M 1", 64), Err(PathError::Invalid));
        assert_eq!(parse_svg_path("M 0 0 L 1 1", 1), Err(PathError::TooMany));
        assert_eq!(
            parse_svg_path("M 0 0 A 10 10 0 1 1 20 0", 2),
            Err(PathError::TooMany)
        );
    }
}
