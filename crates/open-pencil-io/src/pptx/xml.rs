use open_pencil_graph::Color;

const EMU_PER_PIXEL: f64 = 9525.0;
const MAX_EMU: f64 = 9_000_000_000_000.0;

pub(super) fn escape_text(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    for character in input.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&apos;"),
            '\n' | '\r' | '\t' => output.push(character),
            character if character.is_control() => {}
            character => output.push(character),
        }
    }
    output
}

pub(super) fn escape_attr(input: &str) -> String {
    escape_text(input)
}

pub(super) fn px_to_emu(value: f32) -> i64 {
    let pixels = if value.is_finite() {
        f64::from(value)
    } else {
        0.0
    };
    let emu = (pixels * EMU_PER_PIXEL).round().clamp(-MAX_EMU, MAX_EMU);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the EMU value is clamped to the i64 range before conversion"
    )]
    let result = emu as i64;
    result
}

pub(super) fn rotation_value(degrees: f32) -> i32 {
    let value = if degrees.is_finite() {
        f64::from(degrees) * 60_000.0
    } else {
        0.0
    };
    let rounded = value.round().clamp(-2_147_483_648.0, 2_147_483_647.0);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "rotation is clamped to the i32 range before conversion"
    )]
    let result = rounded as i32;
    result
}

pub(super) fn color_hex(color: Color) -> String {
    let channel = |value: f32| -> u8 {
        let clamped = f64::from(value.clamp(0.0, 1.0));
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the channel was clamped to 0..=1 and scaled to 0..=255"
        )]
        let byte = (clamped * 255.0).round().clamp(0.0, 255.0) as u8;
        byte
    };
    format!(
        "{:02X}{:02X}{:02X}",
        channel(color.r),
        channel(color.g),
        channel(color.b)
    )
}

pub(super) fn hundredths_of_point(pixels: f32) -> i64 {
    let value = if pixels.is_finite() {
        (f64::from(pixels) * 75.0).round()
    } else {
        0.0
    };
    let clamped = value.clamp(-400_000.0, 400_000.0);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the point value is clamped to a small range before conversion"
    )]
    let result = clamped as i64;
    result
}

pub(super) fn alpha_percent(alpha: f32) -> u32 {
    let clamped = f64::from(alpha.clamp(0.0, 1.0));
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "alpha is clamped within 0..=1 and scaled to 0..=100000"
    )]
    let value = (clamped * 100_000.0).round() as u32;
    value.min(100_000)
}
