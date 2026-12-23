//! PDF path construction, transforms, number formatting, and color helpers.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use open_pencil_graph::{Color, CornerRadii, DataValue, Node, NodeKind, Transform};

use crate::svg::path::{Segment, parse_path};
use crate::svg::{SVG_FILL_RULE_KEY, SVG_PATH_KEY};

const KAPPA: f64 = 0.552_284_749_830_793_6;
const MAX_POLYGON_SIDES: u32 = 1024;
const DEFAULT_POLYGON_SIDES: u32 = 3;
const DEFAULT_STAR_POINTS: u32 = 5;
const DEFAULT_STAR_INNER_RATIO: f64 = 0.382;
const MAX_STAR_POINTS: u32 = 256;
const MAX_PATH_SEGMENTS: usize = 500_000;

#[derive(Debug, Clone)]
pub(crate) struct PdfPath {
    pub(crate) data: String,
    pub(crate) evenodd: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Matrix {
    pub(crate) a: f64,
    pub(crate) b: f64,
    pub(crate) c: f64,
    pub(crate) d: f64,
    pub(crate) e: f64,
    pub(crate) f: f64,
}

impl Matrix {
    pub(crate) const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };

    pub(crate) fn multiply(self, other: Self) -> Self {
        Self {
            a: self.a * other.a + self.c * other.b,
            b: self.b * other.a + self.d * other.b,
            c: self.a * other.c + self.c * other.d,
            d: self.b * other.c + self.d * other.d,
            e: self.a * other.e + self.c * other.f + self.e,
            f: self.b * other.e + self.d * other.f + self.f,
        }
    }

    pub(crate) fn point(self, x: f64, y: f64) -> (f64, f64) {
        (
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }

    pub(crate) fn is_identity(self) -> bool {
        (self.a - 1.0).abs() < 1.0e-9
            && self.b.abs() < 1.0e-9
            && self.c.abs() < 1.0e-9
            && (self.d - 1.0).abs() < 1.0e-9
            && self.e.abs() < 1.0e-9
            && self.f.abs() < 1.0e-9
    }

    pub(crate) fn to_pdf_operators(self) -> String {
        format!(
            "{} {} {} {} {} {} cm",
            format_number(self.a),
            format_number(self.b),
            format_number(self.c),
            format_number(self.d),
            format_number(self.e),
            format_number(self.f),
        )
    }
}

pub(crate) fn node_matrix(transform: Transform) -> Option<Matrix> {
    if !transform.is_valid() {
        return None;
    }
    let x = f64::from(transform.x);
    let y = f64::from(transform.y);
    let width = f64::from(transform.width);
    let height = f64::from(transform.height);
    let rotation = f64::from(transform.rotation);
    let (sin, cos) = rotation.to_radians().sin_cos();
    if rotation == 0.0 {
        return Some(Matrix {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: x,
            f: y,
        });
    }
    let cx = width * 0.5;
    let cy = height * 0.5;
    Some(Matrix {
        a: cos,
        b: sin,
        c: -sin,
        d: cos,
        e: x + cx - cos * cx + sin * cy,
        f: y + cy - sin * cx - cos * cy,
    })
}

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

pub(crate) fn sanitize_color(color: Color) -> Color {
    let channel = |value: f32| {
        if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    Color::new(
        channel(color.r),
        channel(color.g),
        channel(color.b),
        channel(color.a),
    )
}

pub(crate) fn color_components(color: Color) -> (f64, f64, f64, f64) {
    let color = sanitize_color(color);
    (
        f64::from(color.r),
        f64::from(color.g),
        f64::from(color.b),
        f64::from(color.a),
    )
}

pub(crate) fn node_path(node: &Node) -> Option<PdfPath> {
    let width = f64::from(node.transform.width);
    let height = f64::from(node.transform.height);
    match node.kind {
        NodeKind::Vector => {
            if let Some(DataValue::String(data)) = node.plugin_data.get(SVG_PATH_KEY)
                && !data.trim().is_empty()
                && let Ok(segments) = parse_path(data, MAX_PATH_SEGMENTS)
                && !segments.is_empty()
            {
                let evenodd = node.plugin_data.get(SVG_FILL_RULE_KEY).is_some_and(
                    |value| matches!(value, DataValue::String(text) if text == "evenodd"),
                );
                let rendered = segments_to_pdf(&segments)?;
                return Some(PdfPath {
                    data: rendered,
                    evenodd,
                });
            }
            if width > 0.0 && height > 0.0 {
                Some(PdfPath {
                    data: rounded_rect_path(width, height, node.corner_radius),
                    evenodd: false,
                })
            } else {
                None
            }
        }
        NodeKind::Rectangle
        | NodeKind::Frame
        | NodeKind::Component
        | NodeKind::ComponentSet
        | NodeKind::Instance
        | NodeKind::Section
        | NodeKind::Slide
        | NodeKind::SlideRow
        | NodeKind::SlideGrid
        | NodeKind::Sticky
        | NodeKind::ShapeWithText => {
            if width > 0.0 && height > 0.0 {
                Some(PdfPath {
                    data: rounded_rect_path(width, height, node.corner_radius),
                    evenodd: false,
                })
            } else {
                None
            }
        }
        NodeKind::Ellipse => {
            if width > 0.0 && height > 0.0 {
                Some(PdfPath {
                    data: ellipse_path(width, height),
                    evenodd: false,
                })
            } else {
                None
            }
        }
        NodeKind::Line => {
            if width != 0.0 || height != 0.0 {
                Some(PdfPath {
                    data: format!("0 0 m {} {} l", format_number(width), format_number(height)),
                    evenodd: false,
                })
            } else {
                None
            }
        }
        NodeKind::Polygon => {
            if width > 0.0 && height > 0.0 {
                let points = polygon_points(width, height, DEFAULT_POLYGON_SIDES);
                Some(PdfPath {
                    data: polygon_path(&points),
                    evenodd: false,
                })
            } else {
                None
            }
        }
        NodeKind::Star => {
            if width > 0.0 && height > 0.0 {
                let points =
                    star_points(width, height, DEFAULT_STAR_POINTS, DEFAULT_STAR_INNER_RATIO);
                Some(PdfPath {
                    data: polygon_path(&points),
                    evenodd: false,
                })
            } else {
                None
            }
        }
        NodeKind::Group
        | NodeKind::Text
        | NodeKind::Spec
        | NodeKind::Canvas
        | NodeKind::BooleanOperation
        | NodeKind::Connector => None,
    }
}

fn segments_to_pdf(segments: &[Segment]) -> Option<String> {
    let mut data = String::new();
    for segment in segments {
        match *segment {
            Segment::Move(x, y) => {
                data.push_str(&format!("{} {} m\n", format_number(x), format_number(y)));
            }
            Segment::Line(x, y) => {
                data.push_str(&format!("{} {} l\n", format_number(x), format_number(y)));
            }
            Segment::Cubic(x1, y1, x2, y2, x3, y3) => {
                data.push_str(&format!(
                    "{} {} {} {} {} {} c\n",
                    format_number(x1),
                    format_number(y1),
                    format_number(x2),
                    format_number(y2),
                    format_number(x3),
                    format_number(y3),
                ));
            }
            Segment::Close => data.push_str("h\n"),
        }
    }
    (!data.is_empty()).then_some(data)
}

fn rounded_rect_path(width: f64, height: f64, radii: CornerRadii) -> String {
    let limit = width.min(height) * 0.5;
    let clamp = |radius: f32| {
        if radius.is_finite() {
            f64::from(radius).clamp(0.0, limit.max(0.0))
        } else {
            0.0
        }
    };
    let tl = clamp(radii.top_left);
    let tr = clamp(radii.top_right);
    let br = clamp(radii.bottom_right);
    let bl = clamp(radii.bottom_left);
    if tl == 0.0 && tr == 0.0 && br == 0.0 && bl == 0.0 {
        return format!(
            "0 0 {} {} re\n",
            format_number(width),
            format_number(height)
        );
    }
    let number = format_number;
    let mut path = format!("{} 0 m\n{} 0 l\n", number(tl), number(width - tr));
    if tr > 0.0 {
        path.push_str(&format!(
            "{} 0 {} {} {} {} c\n",
            number(width - tr + tr * KAPPA),
            number(width),
            number(tr - tr * KAPPA),
            number(width),
            number(tr),
        ));
    }
    path.push_str(&format!("{} {} l\n", number(width), number(height - br)));
    if br > 0.0 {
        path.push_str(&format!(
            "{} {} {} {} {} {} c\n",
            number(width),
            number(height - br + br * KAPPA),
            number(width - br + br * KAPPA),
            number(height),
            number(width - br),
            number(height),
        ));
    }
    path.push_str(&format!("{} {} l\n", number(bl), number(height)));
    if bl > 0.0 {
        path.push_str(&format!(
            "{} {} {} {} 0 {} c\n",
            number(bl - bl * KAPPA),
            number(height),
            number(0.0),
            number(height - bl + bl * KAPPA),
            number(height - bl),
        ));
    }
    path.push_str(&format!("0 {} l\n", number(tl)));
    if tl > 0.0 {
        path.push_str(&format!(
            "0 {} {} {} {} 0 c\n",
            number(tl - tl * KAPPA),
            number(tl - tl * KAPPA),
            number(0.0),
            number(tl),
        ));
    }
    path.push_str("h\n");
    path
}

fn ellipse_path(width: f64, height: f64) -> String {
    let cx = width * 0.5;
    let cy = height * 0.5;
    let rx = width * 0.5;
    let ry = height * 0.5;
    let number = format_number;
    format!(
        "{} {} m\n{} {} {} {} {} {} c\n{} {} {} {} {} {} c\n{} {} {} {} {} {} c\n{} {} {} {} {} {} c\nh\n",
        number(cx + rx),
        number(cy),
        number(cx + rx),
        number(cy + ry * KAPPA),
        number(cx + rx * KAPPA),
        number(cy + ry),
        number(cx),
        number(cy + ry),
        number(cx - rx * KAPPA),
        number(cy + ry),
        number(cx - rx),
        number(cy + ry * KAPPA),
        number(cx - rx),
        number(cy),
        number(cx - rx),
        number(cy - ry * KAPPA),
        number(cx - rx * KAPPA),
        number(cy - ry),
        number(cx),
        number(cy - ry),
        number(cx + rx * KAPPA),
        number(cy - ry),
        number(cx + rx),
        number(cy - ry * KAPPA),
        number(cx + rx),
        number(cy),
    )
}

fn polygon_points(width: f64, height: f64, sides: u32) -> Vec<(f64, f64)> {
    let sides = sides.clamp(3, MAX_POLYGON_SIDES);
    let cx = width * 0.5;
    let cy = height * 0.5;
    (0..sides)
        .map(|index| {
            let angle = -FRAC_PI_2 + TAU * f64::from(index) / f64::from(sides);
            (cx + cx * angle.cos(), cy + cy * angle.sin())
        })
        .collect()
}

fn star_points(width: f64, height: f64, points: u32, inner_ratio: f64) -> Vec<(f64, f64)> {
    let points = points.clamp(1, MAX_STAR_POINTS);
    let ratio = if inner_ratio.is_finite() {
        inner_ratio.clamp(0.0, 1.0)
    } else {
        0.382
    };
    let cx = width * 0.5;
    let cy = height * 0.5;
    let total = points.saturating_mul(2);
    (0..total)
        .map(|index| {
            let angle = -FRAC_PI_2 + PI * f64::from(index) / f64::from(points);
            let scale = if index % 2 == 0 { 1.0 } else { ratio };
            (cx + cx * scale * angle.cos(), cy + cy * scale * angle.sin())
        })
        .collect()
}

fn polygon_path(points: &[(f64, f64)]) -> String {
    let mut data = String::new();
    for (index, (x, y)) in points.iter().enumerate() {
        data.push_str(&format!(
            "{} {} {}\n",
            format_number(*x),
            format_number(*y),
            if index == 0 { "m" } else { "l" }
        ));
    }
    data.push_str("h\n");
    data
}

pub(crate) fn rect_path(width: f64, height: f64) -> String {
    format!(
        "0 0 {} {} re\n",
        format_number(width),
        format_number(height)
    )
}
