//! SVG path data parsing, arc-to-cubic conversion, bounds, and serialization.

use std::f64::consts::PI;

use super::math::{Affine, NumberScanner, format_number};

/// A normalized path segment: only moves, lines, cubics, and closes remain.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Segment {
    Move(f64, f64),
    Line(f64, f64),
    Cubic(f64, f64, f64, f64, f64, f64),
    Close,
}

/// Why path data could not be parsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PathError {
    Invalid,
    TooMany,
}

/// Parses SVG path data into normalized segments.
pub(crate) fn parse_path(d: &str, max_segments: usize) -> Result<Vec<Segment>, PathError> {
    let mut scanner = NumberScanner::new(d);
    let mut segments = Vec::new();
    let mut command: Option<u8> = None;
    let mut current = (0.0, 0.0);
    let mut subpath_start = (0.0, 0.0);
    let mut last_cubic: Option<(f64, f64)> = None;
    let mut last_quad: Option<(f64, f64)> = None;

    let push = |segments: &mut Vec<Segment>, segment: Segment| -> Result<(), PathError> {
        if segments.len() >= max_segments {
            return Err(PathError::TooMany);
        }
        segments.push(segment);
        Ok(())
    };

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
            push(&mut segments, Segment::Close)?;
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
                        push(&mut segments, Segment::Move(point.0, point.1))?;
                        subpath_start = point;
                        first = false;
                    } else {
                        push(&mut segments, Segment::Line(point.0, point.1))?;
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
                push(&mut segments, Segment::Line(point.0, point.1))?;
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
                push(&mut segments, Segment::Line(point.0, point.1))?;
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
                push(&mut segments, Segment::Line(point.0, point.1))?;
                current = point;
                last_cubic = None;
                last_quad = None;
                if !has_more_numbers(&mut scanner) {
                    break;
                }
            },
            b'C' | b'c' => loop {
                let mut values = [0.0f64; 6];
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
                push(&mut segments, Segment::Cubic(x1, y1, x2, y2, x, y))?;
                last_cubic = Some((x2, y2));
                last_quad = None;
                current = (x, y);
                if !has_more_numbers(&mut scanner) {
                    break;
                }
            },
            b'S' | b's' => loop {
                let mut values = [0.0f64; 4];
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
                push(&mut segments, Segment::Cubic(x1, y1, x2, y2, x, y))?;
                last_cubic = Some((x2, y2));
                last_quad = None;
                current = (x, y);
                if !has_more_numbers(&mut scanner) {
                    break;
                }
            },
            b'Q' | b'q' => loop {
                let mut values = [0.0f64; 4];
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
                push(&mut segments, Segment::Cubic(x1, y1, x2, y2, x, y))?;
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
                push(
                    &mut segments,
                    Segment::Cubic(x1, y1, x2, y2, point.0, point.1),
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

fn has_more_numbers(scanner: &mut NumberScanner<'_>) -> bool {
    matches!(scanner.peek_byte(), Some(byte) if !byte.is_ascii_alphabetic())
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
    segments: &mut Vec<Segment>,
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
        if segments.len() >= max_segments {
            return Err(PathError::TooMany);
        }
        segments.push(Segment::Line(end.0, end.1));
        return Ok(());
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
        if segments.len() >= max_segments {
            return Err(PathError::TooMany);
        }
        segments.push(Segment::Cubic(p1.0, p1.1, p2.0, p2.1, p3.0, p3.1));
    }
    Ok(())
}

/// Applies an affine transform to every coordinate in a path.
pub(crate) fn transform_segments(segments: &[Segment], matrix: Affine) -> Vec<Segment> {
    segments
        .iter()
        .map(|segment| match *segment {
            Segment::Move(x, y) => {
                let (x, y) = matrix.apply(x, y);
                Segment::Move(x, y)
            }
            Segment::Line(x, y) => {
                let (x, y) = matrix.apply(x, y);
                Segment::Line(x, y)
            }
            Segment::Cubic(x1, y1, x2, y2, x, y) => {
                let (x1, y1) = matrix.apply(x1, y1);
                let (x2, y2) = matrix.apply(x2, y2);
                let (x, y) = matrix.apply(x, y);
                Segment::Cubic(x1, y1, x2, y2, x, y)
            }
            Segment::Close => Segment::Close,
        })
        .collect()
}

/// Translates a path by a delta.
pub(crate) fn translate_segments(segments: &[Segment], dx: f64, dy: f64) -> Vec<Segment> {
    let matrix = Affine::translate(-dx, -dy);
    transform_segments(segments, matrix)
}

/// Computes the tight axis-aligned bounds of normalized path segments.
pub(crate) fn segments_bounds(segments: &[Segment]) -> Option<(f64, f64, f64, f64)> {
    let mut bounds: Option<(f64, f64, f64, f64)> = None;
    let mut current = (0.0, 0.0);
    let mut include = |x: f64, y: f64| {
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        bounds = Some(match bounds {
            Some((min_x, min_y, max_x, max_y)) => {
                (min_x.min(x), min_y.min(y), max_x.max(x), max_y.max(y))
            }
            None => (x, y, x, y),
        });
    };
    for segment in segments {
        match *segment {
            Segment::Move(x, y) => {
                include(x, y);
                current = (x, y);
            }
            Segment::Line(x, y) => {
                include(x, y);
                current = (x, y);
            }
            Segment::Cubic(x1, y1, x2, y2, x, y) => {
                let (min_x, max_x) = cubic_extrema(current.0, x1, x2, x);
                let (min_y, max_y) = cubic_extrema(current.1, y1, y2, y);
                include(min_x, current.1.min(y));
                include(max_x, current.1.max(y));
                include(current.0.min(x), min_y);
                include(current.0.max(x), max_y);
                include(x, y);
                current = (x, y);
            }
            Segment::Close => {}
        }
    }
    bounds
}

fn cubic_extrema(p0: f64, p1: f64, p2: f64, p3: f64) -> (f64, f64) {
    let evaluate = |t: f64| -> f64 {
        let mt = 1.0 - t;
        mt * mt * mt * p0 + 3.0 * mt * mt * t * p1 + 3.0 * mt * t * t * p2 + t * t * t * p3
    };
    let mut min = p0.min(p3);
    let mut max = p0.max(p3);
    let a = -p0 + 3.0 * p1 - 3.0 * p2 + p3;
    let b = 2.0 * (p0 - 2.0 * p1 + p2);
    let c = p1 - p0;
    let mut roots = [0.0f64; 2];
    let mut root_count = 0usize;
    if a.abs() < 1.0e-12 {
        if b.abs() > 1.0e-12 {
            roots[0] = -c / b;
            root_count = 1;
        }
    } else {
        let discriminant = b * b - 4.0 * a * c;
        if discriminant >= 0.0 {
            let root = discriminant.sqrt();
            roots[0] = (-b + root) / (2.0 * a);
            roots[1] = (-b - root) / (2.0 * a);
            root_count = 2;
        }
    }
    for t in roots.iter().take(root_count) {
        if *t > 0.0 && *t < 1.0 {
            let value = evaluate(*t);
            if value.is_finite() {
                min = min.min(value);
                max = max.max(value);
            }
        }
    }
    (min, max)
}

/// Serializes normalized segments back to SVG path data.
pub(crate) fn segments_to_path(segments: &[Segment]) -> String {
    let mut out = String::new();
    for (index, segment) in segments.iter().enumerate() {
        if index > 0 {
            out.push(' ');
        }
        match *segment {
            Segment::Move(x, y) => {
                out.push_str("M ");
                out.push_str(&format_number(x));
                out.push(' ');
                out.push_str(&format_number(y));
            }
            Segment::Line(x, y) => {
                out.push_str("L ");
                out.push_str(&format_number(x));
                out.push(' ');
                out.push_str(&format_number(y));
            }
            Segment::Cubic(x1, y1, x2, y2, x, y) => {
                out.push_str("C ");
                for value in [x1, y1, x2, y2, x, y] {
                    out.push_str(&format_number(value));
                    out.push(' ');
                }
                out.pop();
            }
            Segment::Close => out.push('Z'),
        }
    }
    out
}
