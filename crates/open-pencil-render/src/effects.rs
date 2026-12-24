use open_pencil_graph::DitherPattern;
use tiny_skia as sk;

use crate::simd;

const BAYER_2X2: [[u8; 2]; 2] = [[0, 2], [3, 1]];
const BAYER_4X4: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

fn mix_u32(mut value: u32) -> u32 {
    value ^= value >> 16;
    value = value.wrapping_mul(0x7feb_352d);
    value ^= value >> 15;
    value = value.wrapping_mul(0x846c_a68b);
    value ^ (value >> 16)
}

pub(crate) fn hash_unit(x: u32, y: u32, seed: u32) -> f32 {
    let mixed = mix_u32(
        mix_u32(x.wrapping_add(seed))
            ^ y.rotate_left(16)
                .wrapping_mul(0x9e37_79b9)
                .wrapping_add(seed),
    );
    f32::from(u8::try_from(mixed >> 24).unwrap_or(0)) / 255.0
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "pixel coordinates are bounded by the canvas size and cell size is validated above zero"
)]
pub(crate) fn cell_index(pixel: u32, cell_size: f32) -> u32 {
    if !cell_size.is_finite() || cell_size <= 0.0 {
        return pixel;
    }
    let index = (pixel as f32 / cell_size).floor();
    if !index.is_finite() || index <= 0.0 {
        0
    } else if index >= u32::MAX as f32 {
        u32::MAX
    } else {
        index as u32
    }
}

pub(crate) fn dither_threshold(pattern: DitherPattern, cell_x: u32, cell_y: u32, seed: u32) -> f32 {
    let x = cell_x.wrapping_add(seed);
    let y = cell_y.wrapping_add(seed.rotate_left(13));
    match pattern {
        DitherPattern::Checker => {
            if (x ^ y) & 1 == 0 {
                0.25
            } else {
                0.75
            }
        }
        DitherPattern::Bayer2x2 => {
            let row = usize::try_from(y % 2).unwrap_or(0);
            let column = usize::try_from(x % 2).unwrap_or(0);
            (f32::from(BAYER_2X2[row][column]) + 0.5) / 4.0
        }
        DitherPattern::Bayer4x4 => {
            let row = usize::try_from(y % 4).unwrap_or(0);
            let column = usize::try_from(x % 4).unwrap_or(0);
            (f32::from(BAYER_4X4[row][column]) + 0.5) / 16.0
        }
    }
}

pub(crate) fn ramp_weight(position: f32, start: f32, end: f32) -> f32 {
    if !position.is_finite() || !start.is_finite() || !end.is_finite() {
        return 0.0;
    }
    let range = end - start;
    if range <= f32::EPSILON {
        return if position >= end { 1.0 } else { 0.0 };
    }
    let t = ((position - start) / range).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub(crate) fn sigma_from_radius(radius: f32) -> f32 {
    if radius.is_finite() && radius > 0.0 {
        radius * 0.5
    } else {
        0.0
    }
}

pub(crate) fn blur_pixmap(pixmap: &mut sk::Pixmap, sigma: f32, clamp_edges: bool) {
    if !sigma.is_finite() || sigma <= 0.001 {
        return;
    }
    let width = usize::try_from(pixmap.width()).unwrap_or(0);
    let height = usize::try_from(pixmap.height()).unwrap_or(0);
    if width == 0 || height == 0 {
        return;
    }
    for radius in box_radii(sigma) {
        if radius > 0 {
            box_blur_rgba(pixmap.data_mut(), width, height, radius, clamp_edges);
        }
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "box blur widths are small integers derived from a finite sigma"
)]
fn box_radii(sigma: f32) -> [usize; 3] {
    let n = 3.0_f32;
    let ideal = (12.0 * sigma * sigma / n + 1.0).sqrt();
    let mut lower = ideal.floor() as i32;
    if lower % 2 == 0 {
        lower -= 1;
    }
    let lower = lower.max(1);
    let upper = lower + 2;
    let lower_f = lower as f32;
    let count = ((12.0 * sigma * sigma - n * lower_f * lower_f - 4.0 * n * lower_f - 3.0 * n)
        / (-4.0 * lower_f - 4.0))
        .round() as i32;
    let mut radii = [0_usize; 3];
    for (index, slot) in radii.iter_mut().enumerate() {
        let width = if i32::try_from(index).unwrap_or(0) < count {
            lower
        } else {
            upper
        };
        *slot = usize::try_from((width - 1) / 2).unwrap_or(0);
    }
    radii
}

fn box_blur_rgba(data: &mut [u8], width: usize, height: usize, radius: usize, clamp_edges: bool) {
    if radius == 0 || width == 0 || height == 0 {
        return;
    }
    let Some(expected_len) = width
        .checked_mul(height)
        .and_then(|value| value.checked_mul(4))
    else {
        return;
    };
    if data.len() != expected_len {
        return;
    }
    let window = u32::try_from(radius * 2 + 1).unwrap_or(u32::MAX);
    let half = window / 2;
    let mut horizontal = vec![0_u8; data.len()];
    let span = isize::try_from(radius).unwrap_or(0);
    let mut row_sums = vec![[0_u32; 4]; width];
    for y in 0..height {
        let row = y * width * 4;
        let mut sums = [0_u32; 4];
        for offset in -span..=span {
            if let Some(x) = sample_coord(offset, width, clamp_edges) {
                let index = row + x * 4;
                for channel in 0..4 {
                    sums[channel] += u32::from(data[index + channel]);
                }
            }
        }
        for (x, slot) in row_sums.iter_mut().enumerate() {
            *slot = sums;
            let position = isize::try_from(x).unwrap_or(0);
            if let Some(column) = sample_coord(position - span, width, clamp_edges) {
                let index = row + column * 4;
                for channel in 0..4 {
                    sums[channel] -= u32::from(data[index + channel]);
                }
            }
            if let Some(column) = sample_coord(position + span + 1, width, clamp_edges) {
                let index = row + column * 4;
                for channel in 0..4 {
                    sums[channel] += u32::from(data[index + channel]);
                }
            }
        }
        simd::box_blur_means(
            &row_sums,
            &mut horizontal[row..row + width * 4],
            window,
            half,
        );
    }
    let mut column_sums = vec![[0_u32; 4]; width];
    for offset in -span..=span {
        if let Some(y) = sample_coord(offset, height, clamp_edges) {
            let row = y * width * 4;
            for (x, column) in column_sums.iter_mut().enumerate() {
                let index = row + x * 4;
                for channel in 0..4 {
                    column[channel] += u32::from(horizontal[index + channel]);
                }
            }
        }
    }
    for y in 0..height {
        let row = y * width * 4;
        simd::box_blur_means(&column_sums, &mut data[row..row + width * 4], window, half);
        let position = isize::try_from(y).unwrap_or(0);
        if let Some(source) = sample_coord(position - span, height, clamp_edges) {
            let row = source * width * 4;
            for (x, column) in column_sums.iter_mut().enumerate() {
                let index = row + x * 4;
                for channel in 0..4 {
                    column[channel] -= u32::from(horizontal[index + channel]);
                }
            }
        }
        if let Some(source) = sample_coord(position + span + 1, height, clamp_edges) {
            let row = source * width * 4;
            for (x, column) in column_sums.iter_mut().enumerate() {
                let index = row + x * 4;
                for channel in 0..4 {
                    column[channel] += u32::from(horizontal[index + channel]);
                }
            }
        }
    }
}

fn sample_coord(index: isize, len: usize, clamp_edges: bool) -> Option<usize> {
    if index < 0 {
        if clamp_edges && len > 0 {
            Some(0)
        } else {
            None
        }
    } else if usize::try_from(index).map_or(true, |value| value >= len) {
        if clamp_edges && len > 0 {
            Some(len - 1)
        } else {
            None
        }
    } else {
        usize::try_from(index).ok()
    }
}
