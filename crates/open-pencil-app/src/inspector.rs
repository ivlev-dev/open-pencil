//! Pure inspector value helpers: parse/format colors and numbers, summarize a node's paint and
//! typography, and build updated graph values for editor commands.

use std::fmt;

use open_pencil_graph::{
    Color, GradientStop, Node, Paint, PaintKind, Point, Stroke, StrokeAlign, StrokeCap, StrokeJoin,
    TextAlign, TextPayload, VerticalAlign,
};

use crate::error::AppError;

/// Default stroke width applied when enabling a stroke on a node without one.
pub const DEFAULT_STROKE_WIDTH: f32 = 1.0;
/// Fallback fill color used when converting an unfilled node to a gradient.
fn default_fill_color() -> Color {
    Color::from_rgb8(0x60, 0xa5, 0xfa)
}

/// Default stroke color applied when enabling a stroke on a node without one.
pub fn default_stroke_color() -> Color {
    Color::from_rgb8(0x1f, 0x29, 0x37)
}

/// Paint family currently shown in the Fill inspector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillMode {
    /// Solid color fill.
    Solid,
    /// Linear gradient fill.
    Linear,
    /// Radial gradient fill.
    Radial,
}

/// Summary of the primary fill shown in the inspector.
#[derive(Debug, Clone, PartialEq)]
pub struct FillSummary {
    /// Current fill mode.
    pub mode: FillMode,
    /// Hex color for the solid color field (empty for gradients or no fill).
    pub solid_hex: String,
    /// Swatch color for the primary fill.
    pub swatch: Color,
    /// Gradient stops (the first 3 are exposed in the UI; extra stops stay untouched).
    pub stops: Vec<GradientStop>,
    /// Linear gradient angle in degrees.
    pub angle: f32,
    /// Radial gradient center X as a percentage of node width.
    pub center_x_percent: f32,
    /// Radial gradient center Y as a percentage of node height.
    pub center_y_percent: f32,
    /// Radial gradient radius in node-local pixels.
    pub radius: f32,
}

/// Summary of the primary stroke shown in the inspector.
#[derive(Debug, Clone, PartialEq)]
pub struct StrokeSummary {
    /// Whether any stroke is currently visible.
    pub enabled: bool,
    /// Stroke color.
    pub color: Color,
    /// Stroke color formatted as `#RRGGBB`.
    pub color_hex: String,
    /// Stroke width in logical pixels.
    pub width: f32,
}

/// Summary of text payload fields shown in the inspector.
#[derive(Debug, Clone, PartialEq)]
pub struct TextSummary {
    /// Font size in logical pixels.
    pub size: f32,
    /// Font weight `100..=900`.
    pub weight: u16,
    /// Font family name.
    pub family: String,
    /// Display label for horizontal alignment.
    pub align: &'static str,
    /// Display label for vertical alignment.
    pub vertical_align: &'static str,
    /// Whether italic styling is enabled.
    pub italic: bool,
    /// Letter spacing in logical pixels.
    pub letter_spacing: f32,
    /// Display label for line height.
    pub line_height: String,
}

fn write_number(value: f32, out: &mut dyn fmt::Write) -> fmt::Result {
    if !value.is_finite() {
        return out.write_str("0");
    }
    let rounded = (value * 100.0).round() / 100.0;
    if (rounded - rounded.round()).abs() < 1e-4 {
        write!(out, "{rounded:.0}")
    } else {
        write!(out, "{rounded}")
    }
}

/// Formats a finite number with at most two decimal places.
#[must_use]
pub fn format_number(value: f32) -> String {
    let mut out = String::with_capacity(16);
    let _ = write_number(value, &mut out);
    out
}

pub(crate) fn format_number_shared(value: f32) -> slint::SharedString {
    crate::model::shared_fmt(|out| write_number(value, out))
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the channel is clamped to 0.0..=1.0 before scaling to 0..=255"
)]
fn channel_u8(value: f32) -> u8 {
    if !value.is_finite() {
        return 0;
    }
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn write_color_hex(color: Color, out: &mut dyn fmt::Write) -> fmt::Result {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    let channels = [
        channel_u8(color.r),
        channel_u8(color.g),
        channel_u8(color.b),
    ];
    let mut bytes = [b'#'; 7];
    for (index, channel) in channels.into_iter().enumerate() {
        bytes[1 + index * 2] = DIGITS[usize::from(channel >> 4)];
        bytes[2 + index * 2] = DIGITS[usize::from(channel & 0x0f)];
    }
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return Err(fmt::Error);
    };
    out.write_str(text)
}

/// Formats an sRGB color as uppercase `#RRGGBB`.
#[must_use]
pub fn color_hex(color: Color) -> String {
    let mut out = String::with_capacity(7);
    let _ = write_color_hex(color, &mut out);
    out
}

pub(crate) fn color_hex_shared(color: Color) -> slint::SharedString {
    crate::model::shared_fmt(|out| write_color_hex(color, out))
}

/// Converts a graph color to a Slint color for swatches.
#[must_use]
pub fn color_to_slint(color: Color) -> slint::Color {
    slint::Color::from_argb_u8(
        channel_u8(color.a),
        channel_u8(color.r),
        channel_u8(color.g),
        channel_u8(color.b),
    )
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Parses `#RRGGBB` (the leading `#` is optional) into an opaque sRGB color.
pub fn parse_hex_color(value: &str, field: &str) -> Result<Color, AppError> {
    let trimmed = value.trim();
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    let bytes = hex.as_bytes();
    let (pairs, remainder) = bytes.as_chunks::<2>();
    if !remainder.is_empty() || pairs.len() != 3 {
        return Err(AppError::Message(format!(
            "{field} must be a hex color like #4F6BFF."
        )));
    }
    let mut channels = [0_u8; 3];
    for (channel, pair) in channels.iter_mut().zip(pairs) {
        let (Some(high), Some(low)) = (hex_nibble(pair[0]), hex_nibble(pair[1])) else {
            return Err(AppError::Message(format!(
                "{field} must be a hex color like #4F6BFF."
            )));
        };
        *channel = (high << 4) | low;
    }
    Ok(Color::from_rgb8(channels[0], channels[1], channels[2]))
}

/// Parses a font weight from user input.
pub fn parse_weight(value: &str) -> Result<u16, AppError> {
    let trimmed = value.trim();
    let weight = trimmed
        .parse::<u16>()
        .map_err(|_| AppError::Message("Font weight must be a whole number.".to_owned()))?;
    if !(1..=1000).contains(&weight) {
        return Err(AppError::Message(
            "Font weight must be between 1 and 1000.".to_owned(),
        ));
    }
    Ok(weight)
}

/// Returns the primary fill paint: the first visible paint, or the first paint if none is visible.
#[must_use]
pub fn primary_fill(node: &Node) -> Option<&Paint> {
    node.fills
        .iter()
        .find(|paint| paint.visible)
        .or_else(|| node.fills.first())
}

/// Returns the primary stroke: the first visible stroke, or the first stroke if none is visible.
#[must_use]
pub fn primary_stroke(node: &Node) -> Option<&Stroke> {
    node.strokes
        .iter()
        .find(|stroke| stroke.visible)
        .or_else(|| node.strokes.first())
}

fn stroke_color(stroke: &Stroke) -> Color {
    match &stroke.paint.kind {
        PaintKind::Solid(color) => *color,
        PaintKind::LinearGradient { stops, .. } | PaintKind::RadialGradient { stops, .. } => stops
            .first()
            .map_or_else(default_stroke_color, |stop| stop.color),
        PaintKind::Image(_) | PaintKind::MeshGradient(_) | PaintKind::Shader(_) => {
            default_stroke_color()
        }
    }
}

fn first_gradient_stop(paint: &Paint) -> Option<GradientStop> {
    match &paint.kind {
        PaintKind::LinearGradient { stops, .. } | PaintKind::RadialGradient { stops, .. } => {
            stops.first().copied()
        }
        PaintKind::Solid(_)
        | PaintKind::Image(_)
        | PaintKind::MeshGradient(_)
        | PaintKind::Shader(_) => None,
    }
}

/// Summarizes the stroke field values for the inspector.
#[must_use]
pub fn summarize_stroke(node: &Node) -> StrokeSummary {
    let primary = primary_stroke(node);
    let enabled = node.strokes.iter().any(|stroke| stroke.visible);
    let color = primary.map_or_else(default_stroke_color, stroke_color);
    let width = primary.map_or(DEFAULT_STROKE_WIDTH, |stroke| stroke.weight);
    StrokeSummary {
        enabled,
        color,
        color_hex: color_hex(color),
        width,
    }
}

/// Builds the stroke list for toggling stroke visibility while preserving existing stroke fields.
#[must_use]
pub fn set_stroke_enabled(node: &Node, enabled: bool) -> Vec<Stroke> {
    if enabled {
        if node.strokes.is_empty() {
            return vec![Stroke::solid(default_stroke_color(), DEFAULT_STROKE_WIDTH)];
        }
        node.strokes
            .iter()
            .cloned()
            .map(|mut stroke| {
                stroke.visible = true;
                stroke
            })
            .collect()
    } else {
        node.strokes
            .iter()
            .cloned()
            .map(|mut stroke| {
                stroke.visible = false;
                stroke
            })
            .collect()
    }
}

/// Builds an updated solid stroke, preserving alignment, cap, join, dash pattern, and paint
/// opacity from the existing stroke when present.
#[must_use]
pub fn updated_stroke(existing: Option<&Stroke>, color: Color, weight: f32) -> Stroke {
    let (opacity, align, cap, join, dash_pattern) = match existing {
        Some(stroke) => (
            if stroke.paint.opacity.is_finite() {
                stroke.paint.opacity.clamp(0.0, 1.0)
            } else {
                1.0
            },
            stroke.align,
            stroke.cap,
            stroke.join,
            stroke.dash_pattern.clone(),
        ),
        None => (
            1.0,
            StrokeAlign::Center,
            StrokeCap::Butt,
            StrokeJoin::Miter,
            Vec::new(),
        ),
    };
    Stroke {
        paint: Paint {
            kind: PaintKind::Solid(color),
            opacity,
            visible: true,
        },
        weight,
        align,
        cap,
        join,
        dash_pattern,
        visible: true,
    }
}

/// Returns the current fill mode of the primary fill.
#[must_use]
pub fn fill_mode(node: &Node) -> FillMode {
    match primary_fill(node).map(|paint| &paint.kind) {
        Some(PaintKind::LinearGradient { .. }) => FillMode::Linear,
        Some(PaintKind::RadialGradient { .. }) => FillMode::Radial,
        Some(
            PaintKind::Solid(_)
            | PaintKind::Image(_)
            | PaintKind::MeshGradient(_)
            | PaintKind::Shader(_),
        )
        | None => FillMode::Solid,
    }
}

/// Returns the solid color of the primary fill if it is a solid paint.
#[must_use]
pub fn solid_fill_color(node: &Node) -> Option<Color> {
    match primary_fill(node).map(|paint| &paint.kind) {
        Some(PaintKind::Solid(color)) => Some(*color),
        _ => None,
    }
}

fn node_size(node: &Node) -> (f32, f32) {
    let width = if node.transform.width.is_finite() {
        node.transform.width.max(0.0)
    } else {
        0.0
    };
    let height = if node.transform.height.is_finite() {
        node.transform.height.max(0.0)
    } else {
        0.0
    };
    (width, height)
}

/// Computes the linear gradient start/end points in node-local coordinates for an angle.
///
/// Angle `0` runs left to right; `90` runs top to bottom.
#[must_use]
pub fn linear_points(width: f32, height: f32, angle_degrees: f32) -> (Point, Point) {
    let width = if width.is_finite() {
        width.max(0.0)
    } else {
        0.0
    };
    let height = if height.is_finite() {
        height.max(0.0)
    } else {
        0.0
    };
    let angle = if angle_degrees.is_finite() {
        angle_degrees
    } else {
        return (
            Point::new(0.0, height * 0.5),
            Point::new(width, height * 0.5),
        );
    };
    let radians = angle.to_radians();
    let dx = radians.cos();
    let dy = radians.sin();
    let half_extent = (dx.abs() * width + dy.abs() * height) * 0.5;
    let center = Point::new(width * 0.5, height * 0.5);
    (
        Point::new(center.x - dx * half_extent, center.y - dy * half_extent),
        Point::new(center.x + dx * half_extent, center.y + dy * half_extent),
    )
}

/// Computes the linear gradient angle in degrees from its start/end points.
#[must_use]
pub fn linear_angle_degrees(from: Point, to: Point) -> f32 {
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    if !dx.is_finite() || !dy.is_finite() || (dx.abs() < 1e-6 && dy.abs() < 1e-6) {
        return 0.0;
    }
    let mut degrees = dy.atan2(dx).to_degrees();
    if degrees < 0.0 {
        degrees += 360.0;
    }
    if degrees >= 360.0 - 1e-4 {
        degrees = 0.0;
    }
    degrees
}

fn gradient_stops(paint: &Paint) -> Option<Vec<GradientStop>> {
    match &paint.kind {
        PaintKind::LinearGradient { stops, .. } | PaintKind::RadialGradient { stops, .. } => {
            Some(stops.clone())
        }
        PaintKind::Solid(_)
        | PaintKind::Image(_)
        | PaintKind::MeshGradient(_)
        | PaintKind::Shader(_) => None,
    }
}

fn default_stops_from(base: Color) -> Vec<GradientStop> {
    let second = if base == Color::WHITE {
        Color::BLACK
    } else {
        Color::WHITE
    };
    vec![
        GradientStop {
            position: 0.0,
            color: base,
        },
        GradientStop {
            position: 1.0,
            color: second,
        },
    ]
}

/// Summarizes the primary fill including gradient controls for the inspector.
#[must_use]
pub fn summarize_fill(node: &Node) -> FillSummary {
    let primary = primary_fill(node);
    let mode = match primary.map(|paint| &paint.kind) {
        Some(PaintKind::LinearGradient { .. }) => FillMode::Linear,
        Some(PaintKind::RadialGradient { .. }) => FillMode::Radial,
        Some(
            PaintKind::Solid(_)
            | PaintKind::Image(_)
            | PaintKind::MeshGradient(_)
            | PaintKind::Shader(_),
        )
        | None => FillMode::Solid,
    };
    let (width, height) = node_size(node);
    let solid_color = match primary.map(|paint| &paint.kind) {
        Some(PaintKind::Solid(color)) => Some(*color),
        _ => None,
    };
    let first_stop = primary.and_then(first_gradient_stop);
    let swatch = solid_color
        .or_else(|| first_stop.map(|stop| stop.color))
        .unwrap_or(Color::TRANSPARENT);
    let stops = match primary.and_then(gradient_stops) {
        Some(stops) => stops,
        None => {
            let base = solid_color
                .or_else(|| first_stop.map(|stop| stop.color))
                .unwrap_or_else(default_fill_color);
            default_stops_from(base)
        }
    };
    let solid_hex = solid_color.map_or_else(String::new, color_hex);
    let (angle, center_x_percent, center_y_percent, radius) = match primary.map(|paint| &paint.kind)
    {
        Some(PaintKind::LinearGradient { from, to, .. }) => {
            (linear_angle_degrees(*from, *to), 50.0, 50.0, 0.0)
        }
        Some(PaintKind::RadialGradient { center, radius, .. }) => {
            let x_percent = if width > 0.0 {
                center.x / width * 100.0
            } else {
                50.0
            };
            let y_percent = if height > 0.0 {
                center.y / height * 100.0
            } else {
                50.0
            };
            (0.0, x_percent, y_percent, *radius)
        }
        Some(
            PaintKind::Solid(_)
            | PaintKind::Image(_)
            | PaintKind::MeshGradient(_)
            | PaintKind::Shader(_),
        )
        | None => (0.0, 50.0, 50.0, (width.max(height) * 0.5).max(1.0)),
    };
    FillSummary {
        mode,
        solid_hex,
        swatch,
        stops,
        angle,
        center_x_percent,
        center_y_percent,
        radius,
    }
}

/// Returns the color of gradient stop `index` or `fallback` when absent.
#[must_use]
pub fn stop_color(stops: &[GradientStop], index: usize, fallback: Color) -> Color {
    stops.get(index).map_or(fallback, |stop| stop.color)
}

/// Returns the position (0..=1) of gradient stop `index` or `fallback` when absent.
#[must_use]
pub fn stop_position(stops: &[GradientStop], index: usize, fallback: f32) -> f32 {
    stops.get(index).map_or(fallback, |stop| stop.position)
}

/// Converts the node's primary fill to the requested paint mode, preserving stops when possible.
#[must_use]
pub fn convert_fill_mode(node: &Node, mode: FillMode) -> Paint {
    let primary = primary_fill(node);
    let opacity = primary.map_or(1.0, |paint| paint.opacity);
    let visible = primary.is_none_or(|paint| paint.visible);
    let (width, height) = node_size(node);
    let solid_color = match primary.map(|paint| &paint.kind) {
        Some(PaintKind::Solid(color)) => Some(*color),
        _ => None,
    };
    let gradient_base =
        solid_color.or_else(|| primary.and_then(first_gradient_stop).map(|stop| stop.color));
    let kind = match mode {
        FillMode::Solid => PaintKind::Solid(gradient_base.unwrap_or_else(default_fill_color)),
        FillMode::Linear => {
            let stops = primary.and_then(gradient_stops).unwrap_or_else(|| {
                default_stops_from(gradient_base.unwrap_or_else(default_fill_color))
            });
            let (from, to) = linear_points(width, height, 0.0);
            PaintKind::LinearGradient { stops, from, to }
        }
        FillMode::Radial => {
            let stops = primary.and_then(gradient_stops).unwrap_or_else(|| {
                default_stops_from(gradient_base.unwrap_or_else(default_fill_color))
            });
            PaintKind::RadialGradient {
                stops,
                center: Point::new(width * 0.5, height * 0.5),
                radius: (width.max(height) * 0.5).max(1.0),
            }
        }
    };
    Paint {
        kind,
        opacity,
        visible,
    }
}

fn gradient_paint_mut(node: &Node, message: &str) -> Result<Paint, AppError> {
    let paint = primary_fill(node)
        .cloned()
        .ok_or_else(|| AppError::Message("Select a node with a gradient fill first.".to_owned()))?;
    match &paint.kind {
        PaintKind::LinearGradient { .. } | PaintKind::RadialGradient { .. } => Ok(paint),
        PaintKind::Solid(_)
        | PaintKind::Image(_)
        | PaintKind::MeshGradient(_)
        | PaintKind::Shader(_) => Err(AppError::Message(message.to_owned())),
    }
}

/// Updates one gradient stop color and position (0..=1).
pub fn update_gradient_stop(
    node: &Node,
    index: usize,
    color: Color,
    position: f32,
) -> Result<Paint, AppError> {
    if index >= 3 {
        return Err(AppError::Message(
            "Only the first three gradient stops are editable.".to_owned(),
        ));
    }
    if !position.is_finite() || !(0.0..=1.0).contains(&position) {
        return Err(AppError::Message(
            "Gradient stop position must be between 0 and 100.".to_owned(),
        ));
    }
    let mut paint = gradient_paint_mut(node, "Stop editing requires a gradient fill.")?;
    let stops = match &mut paint.kind {
        PaintKind::LinearGradient { stops, .. } | PaintKind::RadialGradient { stops, .. } => stops,
        PaintKind::Solid(_)
        | PaintKind::Image(_)
        | PaintKind::MeshGradient(_)
        | PaintKind::Shader(_) => {
            return Err(AppError::Message(
                "Stop editing requires a gradient fill.".to_owned(),
            ));
        }
    };
    if index > stops.len() {
        return Err(AppError::Message(
            "Gradient stop is not enabled.".to_owned(),
        ));
    }
    let stop = GradientStop { position, color };
    if index == stops.len() {
        stops.push(stop);
    } else {
        stops[index] = stop;
    }
    Ok(paint)
}

/// Adds or removes the third gradient stop, preserving other stops.
pub fn set_gradient_stop_enabled(
    node: &Node,
    index: usize,
    enabled: bool,
) -> Result<Paint, AppError> {
    if index != 2 {
        return Err(AppError::Message(
            "Only the third gradient stop can be toggled.".to_owned(),
        ));
    }
    let mut paint = gradient_paint_mut(node, "Gradient stops require a gradient fill.")?;
    let stops = match &mut paint.kind {
        PaintKind::LinearGradient { stops, .. } | PaintKind::RadialGradient { stops, .. } => stops,
        PaintKind::Solid(_)
        | PaintKind::Image(_)
        | PaintKind::MeshGradient(_)
        | PaintKind::Shader(_) => {
            return Err(AppError::Message(
                "Gradient stops require a gradient fill.".to_owned(),
            ));
        }
    };
    if enabled {
        if stops.len() < 3 {
            while stops.len() < 3 {
                let position = 1.0;
                let color = Color::WHITE;
                stops.push(GradientStop { position, color });
            }
        }
    } else if stops.len() >= 3 {
        let _removed = stops.remove(2);
    }
    Ok(paint)
}

/// Updates the angle of a linear gradient.
pub fn update_linear_angle(node: &Node, degrees: f32) -> Result<Paint, AppError> {
    if !degrees.is_finite() {
        return Err(AppError::Message(
            "Gradient angle must be a finite number.".to_owned(),
        ));
    }
    let mut paint = gradient_paint_mut(node, "Angle applies to linear gradient fills.")?;
    let (width, height) = node_size(node);
    let PaintKind::LinearGradient { stops, .. } = paint.kind else {
        return Err(AppError::Message(
            "Angle applies to linear gradient fills.".to_owned(),
        ));
    };
    let (from, to) = linear_points(width, height, degrees);
    paint.kind = PaintKind::LinearGradient { stops, from, to };
    Ok(paint)
}

/// Updates the radial gradient center from percentages of the node width and height.
pub fn update_radial_center(
    node: &Node,
    x_percent: f32,
    y_percent: f32,
) -> Result<Paint, AppError> {
    if !x_percent.is_finite()
        || !y_percent.is_finite()
        || !(0.0..=100.0).contains(&x_percent)
        || !(0.0..=100.0).contains(&y_percent)
    {
        return Err(AppError::Message(
            "Gradient center must be between 0 and 100 percent.".to_owned(),
        ));
    }
    let mut paint = gradient_paint_mut(node, "Center applies to radial gradient fills.")?;
    let (width, height) = node_size(node);
    let PaintKind::RadialGradient { stops, radius, .. } = paint.kind else {
        return Err(AppError::Message(
            "Center applies to radial gradient fills.".to_owned(),
        ));
    };
    paint.kind = PaintKind::RadialGradient {
        stops,
        center: Point::new(width * x_percent / 100.0, height * y_percent / 100.0),
        radius,
    };
    Ok(paint)
}

/// Updates the radius of a radial gradient in node-local pixels.
pub fn update_radial_radius(node: &Node, radius: f32) -> Result<Paint, AppError> {
    if !radius.is_finite() || radius <= 0.0 {
        return Err(AppError::Message(
            "Gradient radius must be greater than 0.".to_owned(),
        ));
    }
    let mut paint = gradient_paint_mut(node, "Radius applies to radial gradient fills.")?;
    let PaintKind::RadialGradient { stops, center, .. } = paint.kind else {
        return Err(AppError::Message(
            "Radius applies to radial gradient fills.".to_owned(),
        ));
    };
    paint.kind = PaintKind::RadialGradient {
        stops,
        center,
        radius,
    };
    Ok(paint)
}

/// Human-readable label for a text alignment.
#[must_use]
pub const fn text_align_label(align: TextAlign) -> &'static str {
    match align {
        TextAlign::Left => "Left",
        TextAlign::Center => "Center",
        TextAlign::Right => "Right",
        TextAlign::Justified => "Justify",
    }
}

/// Human-readable label for a vertical text alignment.
#[must_use]
pub const fn vertical_align_label(align: VerticalAlign) -> &'static str {
    match align {
        VerticalAlign::Top => "Top",
        VerticalAlign::Center => "Center",
        VerticalAlign::Bottom => "Bottom",
    }
}

fn write_line_height(line_height: Option<f32>, out: &mut dyn fmt::Write) -> fmt::Result {
    match line_height {
        Some(value) if value.is_finite() && value > 0.0 => {
            write_number(value, out)?;
            out.write_str(" px")
        }
        _ => out.write_str("Auto"),
    }
}

/// Human-readable label for an optional line height.
#[must_use]
pub fn line_height_label(line_height: Option<f32>) -> String {
    let Some(value) = line_height.filter(|value| value.is_finite() && *value > 0.0) else {
        return "Auto".to_owned();
    };
    let number = format_number(value);
    let mut out = String::with_capacity(number.len() + 3);
    out.push_str(&number);
    out.push_str(" px");
    out
}

pub(crate) fn line_height_shared(line_height: Option<f32>) -> slint::SharedString {
    crate::model::shared_fmt(|out| write_line_height(line_height, out))
}

/// Summarizes a text payload for the inspector.
#[must_use]
pub fn summarize_text(payload: &TextPayload) -> TextSummary {
    TextSummary {
        size: payload.font_size,
        weight: payload.font_weight,
        family: payload.font_family.to_string(),
        align: text_align_label(payload.align),
        vertical_align: vertical_align_label(payload.vertical_align),
        italic: payload.italic,
        letter_spacing: payload.letter_spacing,
        line_height: line_height_label(payload.line_height),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_pencil_graph::{
        Document, DocumentKind, NodeKind, StrokeAlign, StrokeCap, StrokeJoin, Transform,
    };

    fn rectangle() -> (Document, open_pencil_graph::NodeId) {
        let mut document = Document::new(DocumentKind::Design);
        let page = document.default_page().unwrap();
        let (id, _) = document
            .create_node(Some(page), NodeKind::Rectangle, "Box")
            .unwrap();
        document
            .set_transform(id, Transform::new(10.0, 20.0, 200.0, 100.0))
            .unwrap();
        document
            .set_fills(id, vec![Paint::solid(Color::from_rgb8(0x60, 0xa5, 0xfa))])
            .unwrap();
        (document, id)
    }

    #[test]
    fn color_parsing_and_formatting_round_trip() {
        let color = parse_hex_color("#ff8800", "Fill").unwrap();
        assert_eq!(color_hex(color), "#FF8800");
        assert_eq!(
            parse_hex_color("00aaff", "Stroke").unwrap(),
            color_hex_parse("#00AAFF")
        );
        assert!(
            parse_hex_color("nope", "Fill")
                .unwrap_err()
                .to_string()
                .contains("hex color")
        );
        assert!(parse_hex_color("#12345", "Fill").is_err());
        assert_eq!(format_number(3.0), "3");
        assert_eq!(format_number(1.23456), "1.23");
        assert_eq!(format_number_shared(3.0).as_str(), "3");
        assert_eq!(format_number_shared(1.23456).as_str(), "1.23");
        assert_eq!(format_number_shared(f32::NAN).as_str(), "0");
        assert_eq!(color_hex_shared(color).as_str(), "#FF8800");
        assert_eq!(
            line_height_shared(Some(24.0)).as_str(),
            line_height_label(Some(24.0))
        );
        assert_eq!(line_height_shared(None).as_str(), "Auto");
    }

    fn color_hex_parse(value: &str) -> Color {
        parse_hex_color(value, "Test").unwrap()
    }

    #[test]
    fn stroke_helpers_preserve_other_fields() {
        let (mut document, id) = rectangle();
        let node = document.get(id).unwrap().clone();
        assert!(!summarize_stroke(&node).enabled);
        assert_eq!(summarize_stroke(&node).color_hex, "#1F2937");

        let added = set_stroke_enabled(&node, true);
        assert_eq!(added.len(), 1);
        assert!(added[0].visible);
        assert_eq!(added[0].weight, DEFAULT_STROKE_WIDTH);

        let mut existing = Stroke::solid(Color::from_rgb8(0, 0, 0), 2.0);
        existing.align = StrokeAlign::Inside;
        existing.cap = StrokeCap::Round;
        existing.join = StrokeJoin::Bevel;
        existing.dash_pattern = vec![4.0, 2.0];
        existing.paint.opacity = 0.75;
        let updated = updated_stroke(Some(&existing), Color::from_rgb8(255, 0, 0), 4.0);
        assert_eq!(updated.weight, 4.0);
        assert_eq!(updated.align, StrokeAlign::Inside);
        assert_eq!(updated.cap, StrokeCap::Round);
        assert_eq!(updated.join, StrokeJoin::Bevel);
        assert_eq!(updated.dash_pattern, vec![4.0, 2.0]);
        assert_eq!(updated.paint.opacity, 0.75);
        assert!(updated.visible);
        assert!(matches!(
            updated.paint.kind,
            PaintKind::Solid(color) if color_hex(color) == "#FF0000"
        ));

        document.set_strokes(id, added).unwrap();
        let node = document.get(id).unwrap().clone();
        let disabled = set_stroke_enabled(&node, false);
        assert_eq!(disabled.len(), 1);
        assert!(!disabled[0].visible);
        assert!(!summarize_stroke(&with_strokes(&node, disabled)).enabled);
    }

    fn with_strokes(node: &Node, strokes: Vec<Stroke>) -> Node {
        let mut copy = node.clone();
        copy.strokes = strokes;
        copy
    }

    #[test]
    fn linear_points_and_angles_round_trip() {
        let (from, to) = linear_points(200.0, 100.0, 0.0);
        assert!((from.x - 0.0).abs() < 1e-3);
        assert!((from.y - 50.0).abs() < 1e-3);
        assert!((to.x - 200.0).abs() < 1e-3);
        assert!((linear_angle_degrees(from, to) - 0.0).abs() < 1e-3);

        let (from, to) = linear_points(200.0, 100.0, 90.0);
        assert!((from.y - 0.0).abs() < 1e-3);
        assert!((to.y - 100.0).abs() < 1e-3);
        assert!((linear_angle_degrees(from, to) - 90.0).abs() < 1e-3);

        let (from, to) = linear_points(200.0, 100.0, 45.0);
        assert!((linear_angle_degrees(from, to) - 45.0).abs() < 1e-2);
    }

    #[test]
    fn gradient_conversion_and_editing_update_paint() {
        let (document, id) = rectangle();
        let node = document.get(id).unwrap().clone();
        assert_eq!(fill_mode(&node), FillMode::Solid);
        assert_eq!(summarize_fill(&node).solid_hex, "#60A5FA");

        let linear = convert_fill_mode(&node, FillMode::Linear);
        assert!(matches!(linear.kind, PaintKind::LinearGradient { .. }));
        let mut node = node;
        node.fills = vec![linear];
        assert_eq!(fill_mode(&node), FillMode::Linear);
        let summary = summarize_fill(&node);
        assert_eq!(summary.stops.len(), 2);
        assert_eq!(color_hex(summary.stops[0].color), "#60A5FA");
        assert!((summary.angle - 0.0).abs() < 1e-3);

        let rotated = update_linear_angle(&node, 90.0).unwrap();
        node.fills = vec![rotated];
        assert!((summarize_fill(&node).angle - 90.0).abs() < 1e-2);

        let updated =
            update_gradient_stop(&node, 1, parse_hex_color("#FF0000", "Stop").unwrap(), 0.75)
                .unwrap();
        node.fills = vec![updated];
        let summary = summarize_fill(&node);
        assert_eq!(color_hex(summary.stops[1].color), "#FF0000");
        assert!((summary.stops[1].position - 0.75).abs() < 1e-6);

        let with_third = set_gradient_stop_enabled(&node, 2, true).unwrap();
        node.fills = vec![with_third];
        assert_eq!(summarize_fill(&node).stops.len(), 3);
        let removed = set_gradient_stop_enabled(&node, 2, false).unwrap();
        node.fills = vec![removed];
        assert_eq!(summarize_fill(&node).stops.len(), 2);

        let radial = convert_fill_mode(&node, FillMode::Radial);
        node.fills = vec![radial];
        assert_eq!(fill_mode(&node), FillMode::Radial);
        let summary = summarize_fill(&node);
        assert!((summary.center_x_percent - 50.0).abs() < 1e-3);
        assert!((summary.center_y_percent - 50.0).abs() < 1e-3);
        assert!((summary.radius - 100.0).abs() < 1e-3);

        let moved = update_radial_center(&node, 25.0, 75.0).unwrap();
        node.fills = vec![moved];
        let summary = summarize_fill(&node);
        assert!((summary.center_x_percent - 25.0).abs() < 1e-3);
        assert!((summary.center_y_percent - 75.0).abs() < 1e-3);
        let resized = update_radial_radius(&node, 42.0).unwrap();
        node.fills = vec![resized];
        assert!((summarize_fill(&node).radius - 42.0).abs() < 1e-3);

        let solid = convert_fill_mode(&node, FillMode::Solid);
        assert!(matches!(solid.kind, PaintKind::Solid(_)));
        node.fills = vec![solid];
        assert_eq!(fill_mode(&node), FillMode::Solid);

        assert!(update_linear_angle(&node, 30.0).is_err());
        assert!(update_radial_center(&node, 120.0, 50.0).is_err());
        assert!(update_gradient_stop(&node, 0, Color::WHITE, 0.5).is_err());
    }

    #[test]
    fn weight_parsing_and_text_summary() {
        assert_eq!(parse_weight("600").unwrap(), 600);
        assert!(parse_weight("0").is_err());
        assert!(parse_weight("1001").is_err());
        assert!(parse_weight("abc").is_err());
        let payload = TextPayload::with_content("Hi");
        let summary = summarize_text(&payload);
        assert_eq!(summary.size, 16.0);
        assert_eq!(summary.weight, 400);
        assert_eq!(summary.family, "Inter");
        assert_eq!(summary.align, "Left");
        assert_eq!(summary.line_height, "Auto");
        assert!(line_height_label(Some(24.0)).contains("24"));
    }
}
