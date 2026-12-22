//! CSS/SVG color parsing for SVG import.

use open_pencil_graph::Color;

use super::math::{parse_number, to_f32};

/// Parses an SVG/CSS color value: hex, `rgb()`/`rgba()`, `transparent`, or a named color.
pub(crate) fn parse_color(text: &str) -> Option<Color> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(hex) = trimmed.strip_prefix('#') {
        return parse_hex(hex);
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(inner) = lower
        .strip_prefix("rgb(")
        .or_else(|| lower.strip_prefix("rgba("))
        .and_then(|rest| rest.strip_suffix(')'))
    {
        return parse_rgb(inner);
    }
    parse_named(&lower)
}

fn parse_hex(hex: &str) -> Option<Color> {
    let bytes = hex.as_bytes();
    let channel = |value: &str| u8::from_str_radix(value, 16).ok();
    match bytes.len() {
        3 | 4 => {
            let mut channels = [0u8; 4];
            for (index, byte) in bytes.iter().enumerate() {
                let digit = (*byte as char).to_digit(16)?;
                let expanded = digit * 17;
                let value = u8::try_from(expanded).ok()?;
                channels[index] = value;
            }
            Some(Color::from_rgba8(
                channels[0],
                channels[1],
                channels[2],
                if bytes.len() == 4 { channels[3] } else { 255 },
            ))
        }
        6 | 8 => {
            let red = channel(hex.get(0..2)?)?;
            let green = channel(hex.get(2..4)?)?;
            let blue = channel(hex.get(4..6)?)?;
            let alpha = if bytes.len() == 8 {
                channel(hex.get(6..8)?)?
            } else {
                255
            };
            Some(Color::from_rgba8(red, green, blue, alpha))
        }
        _ => None,
    }
}

fn parse_rgb(inner: &str) -> Option<Color> {
    let tokens: Vec<&str> = inner
        .split(|character: char| character == ',' || character == '/' || character.is_whitespace())
        .filter(|token| !token.is_empty())
        .collect();
    if tokens.len() != 3 && tokens.len() != 4 {
        return None;
    }
    let channel = |token: &str| -> Option<f64> {
        if let Some(percent) = token.strip_suffix('%') {
            let value = parse_number(percent)?;
            Some(value / 100.0)
        } else {
            let value = parse_number(token)?;
            Some(value / 255.0)
        }
    };
    let alpha = |token: &str| -> Option<f64> {
        if let Some(percent) = token.strip_suffix('%') {
            let value = parse_number(percent)?;
            Some(value / 100.0)
        } else {
            parse_number(token)
        }
    };
    let r = channel(tokens[0])?.clamp(0.0, 1.0);
    let g = channel(tokens[1])?.clamp(0.0, 1.0);
    let b = channel(tokens[2])?.clamp(0.0, 1.0);
    let a = if tokens.len() == 4 {
        alpha(tokens[3])?.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let color = Color::new(to_f32(r), to_f32(g), to_f32(b), to_f32(a));
    color.is_finite().then_some(color)
}

fn parse_named(name: &str) -> Option<Color> {
    let rgb = match name {
        "transparent" => return Some(Color::TRANSPARENT),
        "black" => (0, 0, 0),
        "white" => (255, 255, 255),
        "red" => (255, 0, 0),
        "green" => (0, 128, 0),
        "lime" => (0, 255, 0),
        "blue" => (0, 0, 255),
        "yellow" => (255, 255, 0),
        "cyan" | "aqua" => (0, 255, 255),
        "magenta" | "fuchsia" => (255, 0, 255),
        "gray" | "grey" => (128, 128, 128),
        "silver" => (192, 192, 192),
        "maroon" => (128, 0, 0),
        "olive" => (128, 128, 0),
        "purple" => (128, 0, 128),
        "teal" => (0, 128, 128),
        "navy" => (0, 0, 128),
        "orange" => (255, 165, 0),
        "pink" => (255, 192, 203),
        "brown" => (165, 42, 42),
        "gold" => (255, 215, 0),
        "indigo" => (75, 0, 130),
        "violet" => (238, 130, 238),
        "coral" => (255, 127, 80),
        "darkgray" | "darkgrey" => (169, 169, 169),
        "lightgray" | "lightgrey" => (211, 211, 211),
        "darkblue" => (0, 0, 139),
        "darkgreen" => (0, 100, 0),
        "darkred" => (139, 0, 0),
        "skyblue" => (135, 206, 235),
        "steelblue" => (70, 130, 180),
        "tomato" => (255, 99, 71),
        "turquoise" => (64, 224, 208),
        "whitesmoke" => (245, 245, 245),
        _ => return None,
    };
    Some(Color::from_rgb8(rgb.0, rgb.1, rgb.2))
}

/// Parses an SVG opacity value (`0.5` or `50%`), clamped to `0.0..=1.0`.
pub(crate) fn parse_opacity(text: &str) -> Option<f32> {
    let trimmed = text.trim();
    let value = if let Some(percent) = trimmed.strip_suffix('%') {
        parse_number(percent)? / 100.0
    } else {
        parse_number(trimmed)?
    };
    if !value.is_finite() {
        return None;
    }
    Some(to_f32(value.clamp(0.0, 1.0)))
}
