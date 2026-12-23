//! CSS style declarations projected from document nodes.

use open_pencil_graph::{
    BlendMode, BoxShadow, Color, CounterAxisAlign, Document, Effect, GradientStop, ImageScaleMode,
    LayoutMode, Node, NodeKind, Paint, PaintKind, PrimaryAxisAlign, Stroke, StrokeAlign, TextAlign,
    TextPayload, TextRun, VariableId, VariableValue, fill_color_key, stroke_color_key,
};

use crate::svg::export_image_href;
use crate::{IoError, IoLimits};

const BLUR_SIGMA_PER_RADIUS: f32 = 0.43;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PositionMode {
    Absolute,
    AutoChild,
    Root,
}

pub(crate) fn number_text(value: f32) -> String {
    crate::svg::format_number(f64::from(value))
}

pub(crate) fn px(value: f32) -> String {
    format!("{}px", number_text(value))
}

pub(crate) fn color_css(color: Color) -> String {
    if !color.is_finite() {
        return String::from("transparent");
    }
    let r = channel(color.r);
    let g = channel(color.g);
    let b = channel(color.b);
    let a = color.a.clamp(0.0, 1.0);
    if a >= 1.0 {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!(
            "rgba({r}, {g}, {b}, {})",
            crate::svg::format_number(f64::from(a))
        )
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the channel is clamped to 0..=1 before scaling and rounding into u8"
)]
fn channel(value: f32) -> u8 {
    (f64::from(value.clamp(0.0, 1.0)) * 255.0).round() as u8
}

fn with_alpha(color: Color, alpha: f32) -> Color {
    Color::new(color.r, color.g, color.b, (color.a * alpha).clamp(0.0, 1.0))
}

pub(crate) fn variable_name(document: &Document, id: &VariableId) -> Option<String> {
    let variable = document.get_variable(id)?;
    let base = variable.name.trim();
    if base.is_empty() {
        return None;
    }
    let mut slug = String::new();
    let mut previous_dash = false;
    for character in base.chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
            previous_dash = false;
        } else if !previous_dash && !slug.is_empty() {
            slug.push('-');
            previous_dash = true;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        None
    } else {
        Some(format!("--{slug}"))
    }
}

fn bound_value(document: &Document, node: &Node, key: &str) -> Option<String> {
    let id = node.bound_variables.get(key)?;
    variable_name(document, id).map(|name| format!("var({name})"))
}

pub(crate) fn variable_value_css(value: VariableValue) -> Option<String> {
    match value {
        VariableValue::Color(color) => Some(color_css(color)),
        VariableValue::Float(value) => Some(number_text(value)),
        VariableValue::String(value) => Some(value.as_str().to_owned()),
        VariableValue::Boolean(value) => Some(value.to_string()),
        VariableValue::Alias(_) => None,
    }
}

pub(crate) fn css_variables(document: &Document) -> Vec<(String, String)> {
    let mut entries = Vec::new();
    for id in document.variables().keys() {
        let Some(name) = variable_name(document, id) else {
            continue;
        };
        let Ok(value) = document.resolve_variable(id.clone(), None) else {
            continue;
        };
        let Some(css) = variable_value_css(value) else {
            continue;
        };
        entries.push((name, css));
    }
    entries
}

fn push_decl(declarations: &mut Vec<(String, String)>, property: &str, value: String) {
    if value.trim().is_empty() {
        return;
    }
    if let Some(existing) = declarations.iter_mut().find(|(name, _)| name == property) {
        existing.1 = value;
    } else {
        declarations.push((property.to_owned(), value));
    }
}

fn paint_color(paint: &Paint) -> Option<Color> {
    if !paint.visible || !paint.opacity.is_finite() || paint.opacity <= 0.0 {
        return None;
    }
    match &paint.kind {
        PaintKind::Solid(color) if color.is_finite() => Some(with_alpha(*color, paint.opacity)),
        _ => None,
    }
}

fn gradient_stops_css(stops: &[GradientStop], opacity: f32) -> Option<String> {
    let mut parts = Vec::new();
    for stop in stops {
        if !stop.position.is_finite() || !stop.color.is_finite() {
            return None;
        }
        let color = with_alpha(stop.color, opacity);
        let position = (stop.position.clamp(0.0, 1.0) * 100.0).round();
        parts.push(format!("{} {}%", color_css(color), number_text(position)));
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

fn paint_background_image(paint: &Paint, width: f32, height: f32) -> Option<String> {
    if !paint.visible || !paint.opacity.is_finite() || paint.opacity <= 0.0 {
        return None;
    }
    let opacity = paint.opacity.clamp(0.0, 1.0);
    match &paint.kind {
        PaintKind::LinearGradient { stops, from, to } => {
            if !from.is_finite() || !to.is_finite() {
                return None;
            }
            let stops = gradient_stops_css(stops, opacity)?;
            let dx = to.x - from.x;
            let dy = to.y - from.y;
            let angle = if dx.abs() < 1.0e-6 && dy.abs() < 1.0e-6 {
                180.0
            } else {
                (dx.atan2(-dy).to_degrees() + 360.0).rem_euclid(360.0)
            };
            Some(format!(
                "linear-gradient({}deg, {stops})",
                number_text(angle)
            ))
        }
        PaintKind::RadialGradient {
            stops,
            center,
            radius,
        } => {
            if !center.is_finite() || !radius.is_finite() || *radius < 0.0 {
                return None;
            }
            let stops = gradient_stops_css(stops, opacity)?;
            let cx = if width > 0.0 {
                (center.x / width * 100.0).clamp(-100.0, 200.0)
            } else {
                50.0
            };
            let cy = if height > 0.0 {
                (center.y / height * 100.0).clamp(-100.0, 200.0)
            } else {
                50.0
            };
            Some(format!(
                "radial-gradient(circle at {}% {}%, {stops})",
                number_text(cx),
                number_text(cy)
            ))
        }
        _ => None,
    }
}

fn image_fill(paint: &Paint) -> Option<(&open_pencil_graph::ImagePaint, f32)> {
    if !paint.visible || !paint.opacity.is_finite() || paint.opacity <= 0.0 {
        return None;
    }
    match &paint.kind {
        PaintKind::Image(image) => Some((image, paint.opacity.clamp(0.0, 1.0))),
        _ => None,
    }
}

pub(crate) fn node_declarations(
    document: &Document,
    node: &Node,
    mode: PositionMode,
    limits: &IoLimits,
) -> Result<Vec<(String, String)>, IoError> {
    let mut declarations = Vec::new();
    let transform = node.transform;
    let width = transform.width.max(0.0);
    let height = transform.height.max(0.0);
    match mode {
        PositionMode::Root => {
            push_decl(&mut declarations, "position", String::from("relative"));
            push_decl(&mut declarations, "width", px(width));
            push_decl(&mut declarations, "height", px(height));
        }
        PositionMode::Absolute => {
            push_decl(&mut declarations, "position", String::from("absolute"));
            push_decl(
                &mut declarations,
                "left",
                bound_value(document, node, "x").unwrap_or_else(|| px(transform.x)),
            );
            push_decl(
                &mut declarations,
                "top",
                bound_value(document, node, "y").unwrap_or_else(|| px(transform.y)),
            );
            push_decl(
                &mut declarations,
                "width",
                bound_value(document, node, "width").unwrap_or_else(|| px(width)),
            );
            push_decl(
                &mut declarations,
                "height",
                bound_value(document, node, "height").unwrap_or_else(|| px(height)),
            );
        }
        PositionMode::AutoChild => {
            push_decl(&mut declarations, "width", px(width));
            push_decl(&mut declarations, "height", px(height));
        }
    }
    if transform.rotation.is_finite() && transform.rotation != 0.0 {
        push_decl(
            &mut declarations,
            "transform",
            format!("rotate({}deg)", number_text(transform.rotation)),
        );
    }
    let opacity = bound_value(document, node, "opacity")
        .unwrap_or_else(|| number_text(node.opacity.clamp(0.0, 1.0)));
    if opacity != "1" {
        push_decl(&mut declarations, "opacity", opacity);
    }
    if let Some(blend) = blend_mode_css(node.blend_mode) {
        push_decl(&mut declarations, "mix-blend-mode", String::from(blend));
    }
    let is_text = node.kind == NodeKind::Text;
    if is_text {
        apply_text_declarations(&mut declarations, node, document);
    } else {
        apply_fill_declarations(document, node, &mut declarations, limits)?;
        apply_stroke_declarations(document, node, &mut declarations);
    }
    apply_effect_declarations(node, &mut declarations);
    let radii = node.corner_radius;
    if radii.top_left > 0.0
        || radii.top_right > 0.0
        || radii.bottom_right > 0.0
        || radii.bottom_left > 0.0
    {
        let bound = bound_value(document, node, "cornerRadius");
        let value = if radii.top_left == radii.top_right
            && radii.top_right == radii.bottom_right
            && radii.bottom_right == radii.bottom_left
        {
            bound.unwrap_or_else(|| px(radii.top_left))
        } else {
            format!(
                "{} {} {} {}",
                px(radii.top_left),
                px(radii.top_right),
                px(radii.bottom_right),
                px(radii.bottom_left)
            )
        };
        push_decl(&mut declarations, "border-radius", value);
    }
    apply_layout_declarations(node, &mut declarations);
    if node.clip_content {
        push_decl(&mut declarations, "overflow", String::from("hidden"));
    }
    if node.is_mask {
        push_decl(&mut declarations, "isolation", String::from("isolate"));
    }
    Ok(declarations)
}

fn blend_mode_css(mode: BlendMode) -> Option<&'static str> {
    Some(match mode {
        BlendMode::Normal | BlendMode::PassThrough => return None,
        BlendMode::Multiply => "multiply",
        BlendMode::Screen => "screen",
        BlendMode::Overlay => "overlay",
        BlendMode::Darken => "darken",
        BlendMode::Lighten => "lighten",
        BlendMode::ColorDodge => "color-dodge",
        BlendMode::ColorBurn => "color-burn",
        BlendMode::HardLight => "hard-light",
        BlendMode::SoftLight => "soft-light",
        BlendMode::Difference => "difference",
        BlendMode::Exclusion => "exclusion",
        BlendMode::Hue => "hue",
        BlendMode::Saturation => "saturation",
        BlendMode::Color => "color",
        BlendMode::Luminosity => "luminosity",
    })
}

fn apply_fill_declarations(
    document: &Document,
    node: &Node,
    declarations: &mut Vec<(String, String)>,
    limits: &IoLimits,
) -> Result<(), IoError> {
    let mut background_color = None;
    let mut background_images = Vec::new();
    let mut background_sizes = Vec::new();
    let mut background_repeats = Vec::new();
    let mut image_opacity = 1.0_f32;
    for (index, paint) in node.fills.iter().enumerate() {
        if !paint.visible || !paint.opacity.is_finite() || paint.opacity <= 0.0 {
            continue;
        }
        if let Some(color) = paint_color(paint) {
            if background_color.is_none() {
                if let Some(bound) = bound_value(document, node, &fill_color_key(index)) {
                    background_color = Some(bound);
                } else {
                    background_color = Some(color_css(color));
                }
            }
            continue;
        }
        if let Some(image) =
            paint_background_image(paint, node.transform.width, node.transform.height)
        {
            background_images.push(image);
            background_sizes.push(String::from("auto"));
            background_repeats.push(String::from("no-repeat"));
            continue;
        }
        if let Some((image, opacity)) = image_fill(paint)
            && let Some(href) = export_image_href(image.image_ref.as_str(), limits)?
        {
            if opacity < 1.0 {
                image_opacity = image_opacity.min(opacity);
            }
            background_images.push(format!("url(\"{}\")", href.replace('"', "%22")));
            let (size, repeat) = match image.scale_mode {
                ImageScaleMode::Fill => ("cover", "no-repeat"),
                ImageScaleMode::Fit => ("contain", "no-repeat"),
                ImageScaleMode::Crop => ("100% 100%", "no-repeat"),
                ImageScaleMode::Tile => ("auto", "repeat"),
            };
            background_sizes.push(String::from(size));
            background_repeats.push(String::from(repeat));
        }
    }
    if let Some(color) = background_color {
        push_decl(declarations, "background-color", color);
    }
    if !background_images.is_empty() {
        let images = background_images.join(", ");
        push_decl(declarations, "background-image", images);
        push_decl(declarations, "background-size", background_sizes.join(", "));
        push_decl(
            declarations,
            "background-repeat",
            background_repeats.join(", "),
        );
        push_decl(declarations, "background-position", String::from("center"));
    }
    if image_opacity < 1.0 {
        let combined = (node.opacity * image_opacity).clamp(0.0, 1.0);
        if combined < 1.0 {
            push_decl(declarations, "opacity", number_text(combined));
        }
    }
    Ok(())
}

fn apply_stroke_declarations(
    document: &Document,
    node: &Node,
    declarations: &mut Vec<(String, String)>,
) {
    if let Some((index, stroke)) = node
        .strokes
        .iter()
        .enumerate()
        .find(|(_, stroke)| stroke.visible && stroke.weight > 0.0)
    {
        let color = stroke_color_value(stroke);
        if let Some(color) = color {
            let style = if stroke.dash_pattern.is_empty() {
                "solid"
            } else {
                "dashed"
            };
            let color_text = bound_value(document, node, &stroke_color_key(index))
                .unwrap_or_else(|| color_css(color));
            push_decl(
                declarations,
                "border",
                format!("{} {style} {color_text}", px(stroke.weight)),
            );
            if stroke.align == StrokeAlign::Outside {
                push_decl(declarations, "box-sizing", String::from("border-box"));
            }
        }
    }
}

pub(crate) fn stroke_color_value(stroke: &Stroke) -> Option<Color> {
    paint_color(&stroke.paint)
}

fn apply_effect_declarations(node: &Node, declarations: &mut Vec<(String, String)>) {
    let mut shadows = Vec::new();
    let mut filters = Vec::new();
    let mut backdrops = Vec::new();
    for effect in &node.effects {
        match effect {
            Effect::DropShadow(shadow) if shadow.visible => {
                if let Some(text) = shadow_css(*shadow, false) {
                    shadows.push(text);
                }
            }
            Effect::InnerShadow(shadow) if shadow.visible => {
                if let Some(text) = shadow_css(*shadow, true) {
                    shadows.push(text);
                }
            }
            Effect::LayerBlur(blur) if blur.visible && blur.radius > 0.0 => {
                filters.push(format!("blur({})", px(blur.radius * BLUR_SIGMA_PER_RADIUS)));
            }
            Effect::BackgroundBlur(blur) if blur.visible && blur.radius > 0.0 => {
                backdrops.push(format!("blur({})", px(blur.radius * BLUR_SIGMA_PER_RADIUS)));
            }
            _ => {}
        }
    }
    if !shadows.is_empty() {
        push_decl(declarations, "box-shadow", shadows.join(", "));
    }
    if !filters.is_empty() {
        push_decl(declarations, "filter", filters.join(" "));
    }
    if !backdrops.is_empty() {
        push_decl(declarations, "backdrop-filter", backdrops.join(" "));
    }
}

fn shadow_css(shadow: BoxShadow, inset: bool) -> Option<String> {
    if !shadow.color.is_finite() || !shadow.offset.is_finite() || !shadow.blur.is_finite() {
        return None;
    }
    let mut parts = Vec::new();
    if inset {
        parts.push(String::from("inset"));
    }
    parts.push(px(shadow.offset.x));
    parts.push(px(shadow.offset.y));
    parts.push(px(shadow.blur.max(0.0) * 2.0 * BLUR_SIGMA_PER_RADIUS));
    parts.push(px(shadow.spread));
    parts.push(color_css(shadow.color));
    Some(parts.join(" "))
}

fn apply_layout_declarations(node: &Node, declarations: &mut Vec<(String, String)>) {
    let layout = node.layout;
    match layout.mode {
        LayoutMode::Horizontal | LayoutMode::Vertical => {
            push_decl(declarations, "display", String::from("flex"));
            push_decl(
                declarations,
                "flex-direction",
                String::from(match layout.mode {
                    LayoutMode::Vertical => "column",
                    _ => "row",
                }),
            );
            if layout.wrap {
                push_decl(declarations, "flex-wrap", String::from("wrap"));
            }
            if layout.gap > 0.0 {
                push_decl(declarations, "gap", px(layout.gap));
            }
        }
        LayoutMode::Grid => {
            push_decl(declarations, "display", String::from("grid"));
            if layout.column_gap > 0.0 || layout.row_gap > 0.0 {
                push_decl(declarations, "column-gap", px(layout.column_gap));
                push_decl(declarations, "row-gap", px(layout.row_gap));
            }
            let columns = layout.grid_columns.max(1);
            push_decl(
                declarations,
                "grid-template-columns",
                format!("repeat({columns}, minmax(0, 1fr))"),
            );
        }
        LayoutMode::None => {}
    }
    if layout.mode != LayoutMode::None {
        let padding = layout.padding;
        if padding.top > 0.0 || padding.right > 0.0 || padding.bottom > 0.0 || padding.left > 0.0 {
            let value = if padding.top == padding.right
                && padding.right == padding.bottom
                && padding.bottom == padding.left
            {
                px(padding.top)
            } else {
                format!(
                    "{} {} {} {}",
                    px(padding.top),
                    px(padding.right),
                    px(padding.bottom),
                    px(padding.left)
                )
            };
            push_decl(declarations, "padding", value);
        }
        let items = match layout.counter_align {
            CounterAxisAlign::Min => "flex-start",
            CounterAxisAlign::Center => "center",
            CounterAxisAlign::Max => "flex-end",
            CounterAxisAlign::Stretch => "stretch",
        };
        push_decl(declarations, "align-items", String::from(items));
        let justify = match layout.primary_align {
            PrimaryAxisAlign::Min => "flex-start",
            PrimaryAxisAlign::Center => "center",
            PrimaryAxisAlign::Max => "flex-end",
            PrimaryAxisAlign::SpaceBetween => "space-between",
        };
        push_decl(declarations, "justify-content", String::from(justify));
    }
}

pub(crate) fn apply_text_declarations(
    declarations: &mut Vec<(String, String)>,
    node: &Node,
    document: &Document,
) {
    let Some(payload) = node.text.as_deref() else {
        apply_text_color(declarations, node, document);
        return;
    };
    let mut font = Vec::new();
    font.push(format!("\"{}\"", payload.font_family.replace('"', "")));
    font.push(String::from("sans-serif"));
    push_decl(declarations, "font-family", font.join(", "));
    push_decl(declarations, "font-size", px(payload.font_size.max(1.0)));
    push_decl(
        declarations,
        "font-weight",
        payload.font_weight.clamp(1, 1000).to_string(),
    );
    if payload.italic {
        push_decl(declarations, "font-style", String::from("italic"));
    }
    if let Some(line_height) = payload.line_height {
        push_decl(declarations, "line-height", px(line_height));
    }
    if payload.letter_spacing != 0.0 {
        push_decl(declarations, "letter-spacing", px(payload.letter_spacing));
    }
    let align = match payload.align {
        TextAlign::Left => "left",
        TextAlign::Center => "center",
        TextAlign::Right => "right",
        TextAlign::Justified => "justify",
    };
    push_decl(declarations, "text-align", String::from(align));
    if payload.wrap == open_pencil_graph::TextWrap::NoWrap {
        push_decl(declarations, "white-space", String::from("nowrap"));
    }
    apply_text_color(declarations, node, document);
}

fn apply_text_color(declarations: &mut Vec<(String, String)>, node: &Node, document: &Document) {
    for (index, paint) in node.fills.iter().enumerate() {
        if let Some(color) = paint_color(paint) {
            let value = bound_value(document, node, &fill_color_key(index))
                .unwrap_or_else(|| color_css(color));
            push_decl(declarations, "color", value);
            return;
        }
    }
}

pub(crate) fn inline_style(declarations: &[(String, String)]) -> String {
    declarations
        .iter()
        .map(|(property, value)| format!("{property}: {value}"))
        .collect::<Vec<_>>()
        .join("; ")
}

pub(crate) fn run_declarations(payload: &TextPayload, run: &TextRun) -> Vec<(String, String)> {
    let mut declarations = Vec::new();
    if let Some(family) = &run.font_family {
        push_decl(
            &mut declarations,
            "font-family",
            format!("\"{}\", sans-serif", family.replace('"', "")),
        );
    }
    if let Some(size) = run.font_size {
        push_decl(&mut declarations, "font-size", px(size));
    }
    if let Some(weight) = run.font_weight {
        push_decl(&mut declarations, "font-weight", weight.to_string());
    }
    if run.italic == Some(true) {
        push_decl(&mut declarations, "font-style", String::from("italic"));
    }
    if let Some(spacing) = run.letter_spacing {
        push_decl(&mut declarations, "letter-spacing", px(spacing));
    }
    if let Some(line_height) = run.line_height.or(payload.line_height) {
        push_decl(&mut declarations, "line-height", px(line_height));
    }
    if let Some(decoration) = run.decoration {
        let text = match decoration {
            open_pencil_graph::TextDecoration::None => None,
            open_pencil_graph::TextDecoration::Underline => Some("underline"),
            open_pencil_graph::TextDecoration::Strikethrough => Some("line-through"),
        };
        if let Some(text) = text {
            push_decl(&mut declarations, "text-decoration", String::from(text));
        }
    }
    let case = match run.letter_case {
        open_pencil_graph::LetterCase::None => None,
        open_pencil_graph::LetterCase::Uppercase => Some("uppercase"),
        open_pencil_graph::LetterCase::Lowercase => Some("lowercase"),
        open_pencil_graph::LetterCase::Title => Some("capitalize"),
    };
    if let Some(case) = case {
        push_decl(&mut declarations, "text-transform", String::from(case));
    }
    if let Some(color) = run.color {
        push_decl(&mut declarations, "color", color_css(color));
    }
    declarations
}
