//! Conversion of basic SVG shape elements into normalized path segments.

use roxmltree::Node;

use super::css::DeclarationSet;
use super::math::{parse_length, parse_number_list};
use super::path::{PathError, Segment, parse_path};
use super::style;
use crate::IoError;

const MAX_PATH_SEGMENTS: usize = 500_000;

pub(crate) fn shape_segments(
    node: Node<'_, '_>,
    declarations: &DeclarationSet,
    viewport: (f64, f64),
    max_segments: usize,
) -> Result<Option<Vec<Segment>>, IoError> {
    let tag = node.tag_name().name().to_ascii_lowercase();
    let limit = max_segments.min(MAX_PATH_SEGMENTS);
    match tag.as_str() {
        "path" => {
            let Some(data) = style::lookup(node, declarations, "d") else {
                return Ok(None);
            };
            match parse_path(&data, limit) {
                Ok(segments) => Ok(Some(segments)),
                Err(PathError::TooMany) => Err(IoError::LimitExceeded {
                    kind: "svg path segments",
                    limit: u64::try_from(limit).unwrap_or(u64::MAX),
                    actual: u64::try_from(limit.saturating_add(1)).unwrap_or(u64::MAX),
                }),
                Err(PathError::Invalid) => Ok(None),
            }
        }
        "rect" => Ok(rect_segments(node, declarations, viewport)),
        "circle" => Ok(ellipse_segments(node, declarations, viewport, true)),
        "ellipse" => Ok(ellipse_segments(node, declarations, viewport, false)),
        "line" => Ok(line_segments(node, declarations, viewport)),
        "polyline" => Ok(point_segments(node, false)),
        "polygon" => Ok(point_segments(node, true)),
        _ => Ok(None),
    }
}

fn length(node: Node<'_, '_>, declarations: &DeclarationSet, name: &str, reference: f64) -> f64 {
    style::lookup(node, declarations, name)
        .and_then(|value| parse_length(&value, Some(reference)))
        .filter(|value| value.is_finite())
        .unwrap_or(0.0)
}

fn rect_segments(
    node: Node<'_, '_>,
    declarations: &DeclarationSet,
    viewport: (f64, f64),
) -> Option<Vec<Segment>> {
    let x = length(node, declarations, "x", viewport.0);
    let y = length(node, declarations, "y", viewport.1);
    let width = length(node, declarations, "width", viewport.0);
    let height = length(node, declarations, "height", viewport.1);
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    let rx = style::lookup(node, declarations, "rx")
        .and_then(|value| parse_length(&value, Some(viewport.0)));
    let ry = style::lookup(node, declarations, "ry")
        .and_then(|value| parse_length(&value, Some(viewport.1)));
    let radius_x = rx
        .unwrap_or_else(|| ry.unwrap_or(0.0))
        .clamp(0.0, width * 0.5);
    let radius_y = ry
        .unwrap_or_else(|| rx.unwrap_or(0.0))
        .clamp(0.0, height * 0.5);
    if radius_x <= 0.0 || radius_y <= 0.0 {
        return Some(vec![
            Segment::Move(x, y),
            Segment::Line(x + width, y),
            Segment::Line(x + width, y + height),
            Segment::Line(x, y + height),
            Segment::Close,
        ]);
    }
    let kappa = 0.552_284_749_830_793_6;
    let kx = radius_x * kappa;
    let ky = radius_y * kappa;
    let right = x + width;
    let bottom = y + height;
    Some(vec![
        Segment::Move(x + radius_x, y),
        Segment::Line(right - radius_x, y),
        Segment::Cubic(
            right - radius_x + kx,
            y,
            right,
            y + radius_y - ky,
            right,
            y + radius_y,
        ),
        Segment::Line(right, bottom - radius_y),
        Segment::Cubic(
            right,
            bottom - radius_y + ky,
            right - radius_x + kx,
            bottom,
            right - radius_x,
            bottom,
        ),
        Segment::Line(x + radius_x, bottom),
        Segment::Cubic(
            x + radius_x - kx,
            bottom,
            x,
            bottom - radius_y + ky,
            x,
            bottom - radius_y,
        ),
        Segment::Line(x, y + radius_y),
        Segment::Cubic(x, y + radius_y - ky, x + radius_x - kx, y, x + radius_x, y),
        Segment::Close,
    ])
}

fn ellipse_segments(
    node: Node<'_, '_>,
    declarations: &DeclarationSet,
    viewport: (f64, f64),
    circle: bool,
) -> Option<Vec<Segment>> {
    let cx = length(node, declarations, "cx", viewport.0);
    let cy = length(node, declarations, "cy", viewport.1);
    let (rx, ry) = if circle {
        let radius = style::lookup(node, declarations, "r")
            .and_then(|value| parse_length(&value, Some(viewport.1)))
            .filter(|value| value.is_finite())
            .unwrap_or(0.0);
        (radius, radius)
    } else {
        (
            length(node, declarations, "rx", viewport.0),
            length(node, declarations, "ry", viewport.1),
        )
    };
    if rx <= 0.0 || ry <= 0.0 {
        return None;
    }
    let kappa = 0.552_284_749_830_793_6;
    let kx = rx * kappa;
    let ky = ry * kappa;
    Some(vec![
        Segment::Move(cx + rx, cy),
        Segment::Cubic(cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry),
        Segment::Cubic(cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy),
        Segment::Cubic(cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry),
        Segment::Cubic(cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy),
        Segment::Close,
    ])
}

fn line_segments(
    node: Node<'_, '_>,
    declarations: &DeclarationSet,
    viewport: (f64, f64),
) -> Option<Vec<Segment>> {
    let x1 = length(node, declarations, "x1", viewport.0);
    let y1 = length(node, declarations, "y1", viewport.1);
    let x2 = length(node, declarations, "x2", viewport.0);
    let y2 = length(node, declarations, "y2", viewport.1);
    if (x1 - x2).abs() < 1.0e-9 && (y1 - y2).abs() < 1.0e-9 {
        return None;
    }
    Some(vec![Segment::Move(x1, y1), Segment::Line(x2, y2)])
}

fn point_segments(node: Node<'_, '_>, closed: bool) -> Option<Vec<Segment>> {
    let points = node.attribute("points")?;
    let numbers = parse_number_list(points)?;
    if numbers.len() < 4 || !numbers.len().is_multiple_of(2) {
        return None;
    }
    let mut segments = Vec::with_capacity(numbers.len() / 2 + 1);
    for (index, pair) in numbers.as_chunks::<2>().0.iter().enumerate() {
        let x = pair[0];
        let y = pair[1];
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        if index == 0 {
            segments.push(Segment::Move(x, y));
        } else {
            segments.push(Segment::Line(x, y));
        }
    }
    if closed {
        segments.push(Segment::Close);
    }
    Some(segments)
}
