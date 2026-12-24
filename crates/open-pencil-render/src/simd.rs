use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Tier {
    Scalar,
    #[cfg(target_arch = "x86_64")]
    Sse2,
    #[cfg(target_arch = "x86_64")]
    Sse41,
    #[cfg(target_arch = "x86_64")]
    Avx,
    #[cfg(target_arch = "x86_64")]
    AvxFma,
    #[cfg(target_arch = "x86_64")]
    Avx2,
    #[cfg(target_arch = "x86_64")]
    Avx2Fma,
}

fn detect_tier() -> Tier {
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            if std::arch::is_x86_feature_detected!("fma") {
                return Tier::Avx2Fma;
            }
            return Tier::Avx2;
        }
        if std::arch::is_x86_feature_detected!("avx") {
            if std::arch::is_x86_feature_detected!("fma") {
                return Tier::AvxFma;
            }
            return Tier::Avx;
        }
        if std::arch::is_x86_feature_detected!("sse4.1") {
            return Tier::Sse41;
        }
        if std::arch::is_x86_feature_detected!("sse2") {
            return Tier::Sse2;
        }
    }
    Tier::Scalar
}

pub(crate) fn selected_tier() -> Tier {
    static CACHE: OnceLock<Tier> = OnceLock::new();
    *CACHE.get_or_init(detect_tier)
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ColorTransform {
    pub(crate) brightness: f32,
    pub(crate) contrast_factor: f32,
    pub(crate) saturation_factor: f32,
    pub(crate) matrix: [f32; 9],
}

fn premultiply_scalar(src: &[u8], dst: &mut [u8]) {
    let n = src.len().min(dst.len()) & !3;
    let mut i = 0;
    while i < n {
        let alpha = u32::from(src[i + 3]);
        for channel in 0..3 {
            let product = u32::from(src[i + channel]) * alpha + 128;
            dst[i + channel] = u8::try_from((product + (product >> 8)) >> 8).unwrap_or(255);
        }
        dst[i + 3] = src[i + 3];
        i += 4;
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "demultiplication matches tiny-skia's f64 channel conversion into u8"
)]
fn demultiply_scalar(src: &[u8], dst: &mut [u8]) {
    let n = src.len().min(dst.len()) & !3;
    let mut i = 0;
    while i < n {
        let alpha = src[i + 3];
        if alpha == 255 {
            dst[i..i + 4].copy_from_slice(&src[i..i + 4]);
        } else {
            let scaled = f64::from(alpha) / 255.0;
            for channel in 0..3 {
                dst[i + channel] = (f64::from(src[i + channel]) / scaled + 0.5) as u8;
            }
            dst[i + 3] = alpha;
        }
        i += 4;
    }
}

fn extract_alpha_scalar(src: &[u8], dst: &mut [u8]) {
    let pixels = (src.len() / 4).min(dst.len());
    for (index, slot) in dst.iter_mut().take(pixels).enumerate() {
        *slot = src[index * 4 + 3];
    }
}

fn luminance_mask_scalar(src: &[u8], dst: &mut [u8]) {
    let pixels = (src.len() / 4).min(dst.len());
    for (index, slot) in dst.iter_mut().take(pixels).enumerate() {
        let offset = index * 4;
        let luma = (u32::from(src[offset]) * 2126
            + u32::from(src[offset + 1]) * 7152
            + u32::from(src[offset + 2]) * 722)
            / 10_000;
        let alpha = u32::from(src[offset + 3]);
        *slot = u8::try_from(luma * alpha / 255).unwrap_or(255);
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "adjusted channels are clamped to 0..=1 and rounded into u8"
)]
fn unit_channel(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn adjust_straight_scalar(src: &[u8], dst: &mut [u8], transform: &ColorTransform) {
    let n = src.len().min(dst.len()) & !3;
    let mut i = 0;
    while i < n {
        let alpha = src[i + 3];
        let red = f32::from(src[i]) / 255.0 + transform.brightness;
        let green = f32::from(src[i + 1]) / 255.0 + transform.brightness;
        let blue = f32::from(src[i + 2]) / 255.0 + transform.brightness;
        let red = (red - 0.5) * transform.contrast_factor + 0.5;
        let green = (green - 0.5) * transform.contrast_factor + 0.5;
        let blue = (blue - 0.5) * transform.contrast_factor + 0.5;
        let luma = 0.2126 * red + 0.7152 * green + 0.0722 * blue;
        let red = luma + (red - luma) * transform.saturation_factor;
        let green = luma + (green - luma) * transform.saturation_factor;
        let blue = luma + (blue - luma) * transform.saturation_factor;
        let matrix = transform.matrix;
        let rotated_red = red * matrix[0] + green * matrix[1] + blue * matrix[2];
        let rotated_green = red * matrix[3] + green * matrix[4] + blue * matrix[5];
        let rotated_blue = red * matrix[6] + green * matrix[7] + blue * matrix[8];
        dst[i] = unit_channel(rotated_red);
        dst[i + 1] = unit_channel(rotated_green);
        dst[i + 2] = unit_channel(rotated_blue);
        dst[i + 3] = alpha;
        i += 4;
    }
}

fn mean_scalar(sum: u32, window: u32, half: u32) -> u8 {
    if window == 0 {
        return 0;
    }
    u8::try_from((sum + half) / window).unwrap_or(255)
}

fn box_blur_means_scalar(sums: &[[u32; 4]], dst: &mut [u8], window: u32, half: u32) {
    let pixels = sums.len().min(dst.len() / 4);
    for (index, sum) in sums.iter().take(pixels).enumerate() {
        let sum = *sum;
        let offset = index * 4;
        dst[offset] = mean_scalar(sum[0], window, half);
        dst[offset + 1] = mean_scalar(sum[1], window, half);
        dst[offset + 2] = mean_scalar(sum[2], window, half);
        dst[offset + 3] = mean_scalar(sum[3], window, half);
    }
}

pub(crate) fn premultiply(src: &[u8], dst: &mut [u8]) {
    premultiply_at(selected_tier(), src, dst);
}

pub(crate) fn demultiply(src: &[u8], dst: &mut [u8]) {
    demultiply_at(selected_tier(), src, dst);
}

pub(crate) fn extract_alpha(src: &[u8], dst: &mut [u8]) {
    extract_alpha_at(selected_tier(), src, dst);
}

pub(crate) fn luminance_mask(src: &[u8], dst: &mut [u8]) {
    luminance_mask_at(selected_tier(), src, dst);
}

pub(crate) fn adjust_straight(src: &[u8], dst: &mut [u8], transform: &ColorTransform) {
    adjust_straight_at(selected_tier(), src, dst, transform);
}

pub(crate) fn box_blur_means(sums: &[[u32; 4]], dst: &mut [u8], window: u32, half: u32) {
    box_blur_means_at(selected_tier(), sums, dst, window, half);
}

fn premultiply_at(tier: Tier, src: &[u8], dst: &mut [u8]) {
    let n = src.len().min(dst.len()) & !3;
    if n == 0 {
        return;
    }
    match tier {
        Tier::Scalar => premultiply_scalar(&src[..n], &mut dst[..n]),
        #[cfg(target_arch = "x86_64")]
        tier => unsafe { x86::premultiply_kernel(tier, src, dst, n) },
    }
}

fn demultiply_at(tier: Tier, src: &[u8], dst: &mut [u8]) {
    let n = src.len().min(dst.len()) & !3;
    if n == 0 {
        return;
    }
    match tier {
        Tier::Scalar => demultiply_scalar(&src[..n], &mut dst[..n]),
        #[cfg(target_arch = "x86_64")]
        tier => unsafe { x86::demultiply_kernel(tier, src, dst, n) },
    }
}

fn extract_alpha_at(tier: Tier, src: &[u8], dst: &mut [u8]) {
    let pixels = (src.len() / 4).min(dst.len());
    if pixels == 0 {
        return;
    }
    match tier {
        Tier::Scalar => extract_alpha_scalar(src, dst),
        #[cfg(target_arch = "x86_64")]
        tier => unsafe { x86::extract_alpha_kernel(tier, src, dst, pixels) },
    }
}

fn luminance_mask_at(tier: Tier, src: &[u8], dst: &mut [u8]) {
    let pixels = (src.len() / 4).min(dst.len());
    if pixels == 0 {
        return;
    }
    match tier {
        Tier::Scalar => luminance_mask_scalar(src, dst),
        #[cfg(target_arch = "x86_64")]
        tier => unsafe { x86::luminance_mask_kernel(tier, src, dst, pixels) },
    }
}

fn adjust_straight_at(tier: Tier, src: &[u8], dst: &mut [u8], transform: &ColorTransform) {
    let n = src.len().min(dst.len()) & !3;
    if n == 0 {
        return;
    }
    match tier {
        Tier::Scalar => adjust_straight_scalar(&src[..n], &mut dst[..n], transform),
        #[cfg(target_arch = "x86_64")]
        tier => unsafe { x86::adjust_straight_kernel(tier, src, dst, n, transform) },
    }
}

fn box_blur_means_at(tier: Tier, sums: &[[u32; 4]], dst: &mut [u8], window: u32, half: u32) {
    let pixels = sums.len().min(dst.len() / 4);
    if pixels == 0 {
        return;
    }
    if window == 0 || window > 65_535 {
        box_blur_means_scalar(sums, dst, window, half);
        return;
    }
    match tier {
        Tier::Scalar => box_blur_means_scalar(sums, dst, window, half),
        #[cfg(target_arch = "x86_64")]
        tier => unsafe { x86::box_blur_means_kernel(tier, sums, dst, pixels, window, half) },
    }
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use super::{
        ColorTransform, Tier, adjust_straight_scalar, box_blur_means_scalar, demultiply_scalar,
        extract_alpha_scalar, luminance_mask_scalar, premultiply_scalar,
    };
    use std::arch::x86_64::*;

    #[target_feature(enable = "sse2")]
    #[inline]
    fn premultiply_lanes_128(
        lanes: __m128i,
        keep_alpha: __m128i,
        alpha_full: __m128i,
        c128: __m128i,
    ) -> __m128i {
        let shuffled = _mm_shufflehi_epi16::<0xFF>(_mm_shufflelo_epi16::<0xFF>(lanes));
        let alpha = _mm_or_si128(_mm_andnot_si128(keep_alpha, shuffled), alpha_full);
        let product = _mm_mullo_epi16(lanes, alpha);
        let adjusted = _mm_add_epi16(product, c128);
        _mm_srli_epi16::<8>(_mm_add_epi16(adjusted, _mm_srli_epi16::<8>(adjusted)))
    }

    #[target_feature(enable = "sse2")]
    #[inline]
    fn premultiply_16(bytes: __m128i, zero: __m128i) -> __m128i {
        let c128 = _mm_set1_epi16(128);
        let keep_alpha = _mm_setr_epi16(0, 0, 0, -1, 0, 0, 0, -1);
        let alpha_full = _mm_setr_epi16(0, 0, 0, 255, 0, 0, 0, 255);
        let low = _mm_unpacklo_epi8(bytes, zero);
        let high = _mm_unpackhi_epi8(bytes, zero);
        let low = premultiply_lanes_128(low, keep_alpha, alpha_full, c128);
        let high = premultiply_lanes_128(high, keep_alpha, alpha_full, c128);
        _mm_packus_epi16(low, high)
    }

    #[target_feature(enable = "sse2")]
    fn premultiply_sse2(src: &[u8], dst: &mut [u8], n: usize) {
        let zero = _mm_setzero_si128();
        let mut i = 0;
        while i + 16 <= n {
            let bytes = unsafe { _mm_loadu_si128(src[i..].as_ptr().cast::<__m128i>()) };
            let output = premultiply_16(bytes, zero);
            unsafe { _mm_storeu_si128(dst[i..].as_mut_ptr().cast::<__m128i>(), output) };
            i += 16;
        }
        if i < n {
            premultiply_scalar(&src[i..n], &mut dst[i..n]);
        }
    }

    #[target_feature(enable = "sse4.1,sse2")]
    fn premultiply_sse41(src: &[u8], dst: &mut [u8], n: usize) {
        premultiply_sse2(src, dst, n);
    }

    #[target_feature(enable = "avx,sse2")]
    fn premultiply_avx(src: &[u8], dst: &mut [u8], n: usize) {
        premultiply_sse2(src, dst, n);
    }

    #[target_feature(enable = "avx,fma,sse2")]
    fn premultiply_avx_fma(src: &[u8], dst: &mut [u8], n: usize) {
        premultiply_sse2(src, dst, n);
    }

    #[target_feature(enable = "avx2,sse2")]
    #[inline]
    fn premultiply_lanes_256(
        lanes: __m256i,
        keep_alpha: __m256i,
        alpha_full: __m256i,
        c128: __m256i,
    ) -> __m256i {
        let shuffled = _mm256_shufflehi_epi16::<0xFF>(_mm256_shufflelo_epi16::<0xFF>(lanes));
        let alpha = _mm256_or_si256(_mm256_andnot_si256(keep_alpha, shuffled), alpha_full);
        let product = _mm256_mullo_epi16(lanes, alpha);
        let adjusted = _mm256_add_epi16(product, c128);
        _mm256_srli_epi16::<8>(_mm256_add_epi16(adjusted, _mm256_srli_epi16::<8>(adjusted)))
    }

    #[target_feature(enable = "avx2,sse2")]
    fn premultiply_avx2(src: &[u8], dst: &mut [u8], n: usize) {
        let zero = _mm256_setzero_si256();
        let c128 = _mm256_set1_epi16(128);
        let keep_alpha = _mm256_setr_epi16(0, 0, 0, -1, 0, 0, 0, -1, 0, 0, 0, -1, 0, 0, 0, -1);
        let alpha_full = _mm256_setr_epi16(0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255);
        let mut i = 0;
        while i + 32 <= n {
            let bytes = unsafe { _mm256_loadu_si256(src[i..].as_ptr().cast::<__m256i>()) };
            let low = _mm256_unpacklo_epi8(bytes, zero);
            let high = _mm256_unpackhi_epi8(bytes, zero);
            let low = premultiply_lanes_256(low, keep_alpha, alpha_full, c128);
            let high = premultiply_lanes_256(high, keep_alpha, alpha_full, c128);
            let output = _mm256_packus_epi16(low, high);
            unsafe { _mm256_storeu_si256(dst[i..].as_mut_ptr().cast::<__m256i>(), output) };
            i += 32;
        }
        if i < n {
            premultiply_scalar(&src[i..n], &mut dst[i..n]);
        }
    }

    #[target_feature(enable = "avx2,fma,sse2")]
    fn premultiply_avx2_fma(src: &[u8], dst: &mut [u8], n: usize) {
        premultiply_avx2(src, dst, n);
    }

    pub(super) unsafe fn premultiply_kernel(tier: Tier, src: &[u8], dst: &mut [u8], n: usize) {
        unsafe {
            match tier {
                Tier::Sse2 => premultiply_sse2(src, dst, n),
                Tier::Sse41 => premultiply_sse41(src, dst, n),
                Tier::Avx => premultiply_avx(src, dst, n),
                Tier::AvxFma => premultiply_avx_fma(src, dst, n),
                Tier::Avx2 => premultiply_avx2(src, dst, n),
                Tier::Avx2Fma => premultiply_avx2_fma(src, dst, n),
                Tier::Scalar => premultiply_scalar(&src[..n], &mut dst[..n]),
            }
        }
    }

    #[target_feature(enable = "sse2")]
    fn demultiply_sse2(src: &[u8], dst: &mut [u8], n: usize) {
        let zero = _mm_setzero_si128();
        let c255 = _mm_set1_pd(255.0);
        let half = _mm_set1_pd(0.5);
        let mut i = 0;
        while i + 4 <= n {
            let alpha = src[i + 3];
            if alpha == 0 {
                dst[i] = if src[i] == 0 { 0 } else { 255 };
                dst[i + 1] = if src[i + 1] == 0 { 0 } else { 255 };
                dst[i + 2] = if src[i + 2] == 0 { 0 } else { 255 };
                dst[i + 3] = 0;
                i += 4;
                continue;
            }
            let word = i32::from_le_bytes([src[i], src[i + 1], src[i + 2], src[i + 3]]);
            let bytes = _mm_cvtsi32_si128(word);
            let widened = _mm_unpacklo_epi16(_mm_unpacklo_epi8(bytes, zero), zero);
            let red_green = _mm_cvtepi32_pd(widened);
            let blue_alpha = _mm_cvtepi32_pd(_mm_srli_si128::<8>(widened));
            let alpha = _mm_unpackhi_pd(blue_alpha, blue_alpha);
            let scaled = _mm_div_pd(alpha, c255);
            let red_green = _mm_add_pd(_mm_div_pd(red_green, scaled), half);
            let blue = _mm_add_pd(_mm_div_pd(blue_alpha, scaled), half);
            let blue_alpha = _mm_unpacklo_pd(blue, alpha);
            let red_green = _mm_cvttpd_epi32(red_green);
            let blue_alpha = _mm_cvttpd_epi32(blue_alpha);
            let combined = _mm_or_si128(_mm_move_epi64(red_green), _mm_slli_si128::<8>(blue_alpha));
            let packed = _mm_packus_epi16(
                _mm_packs_epi32(combined, combined),
                _mm_packs_epi32(combined, combined),
            );
            dst[i..i + 4].copy_from_slice(&_mm_cvtsi128_si32(packed).to_le_bytes());
            i += 4;
        }
        if i < n {
            demultiply_scalar(&src[i..n], &mut dst[i..n]);
        }
    }

    #[target_feature(enable = "sse4.1,sse2")]
    fn demultiply_sse41(src: &[u8], dst: &mut [u8], n: usize) {
        demultiply_sse2(src, dst, n);
    }

    #[target_feature(enable = "avx,sse2")]
    fn demultiply_avx(src: &[u8], dst: &mut [u8], n: usize) {
        let zero = _mm_setzero_si128();
        let c255 = _mm256_set1_pd(255.0);
        let half = _mm256_set1_pd(0.5);
        let mut i = 0;
        while i + 4 <= n {
            let alpha = src[i + 3];
            if alpha == 0 {
                dst[i] = if src[i] == 0 { 0 } else { 255 };
                dst[i + 1] = if src[i + 1] == 0 { 0 } else { 255 };
                dst[i + 2] = if src[i + 2] == 0 { 0 } else { 255 };
                dst[i + 3] = 0;
                i += 4;
                continue;
            }
            let word = i32::from_le_bytes([src[i], src[i + 1], src[i + 2], src[i + 3]]);
            let bytes = _mm_cvtsi32_si128(word);
            let widened = _mm_unpacklo_epi16(_mm_unpacklo_epi8(bytes, zero), zero);
            let values = _mm256_cvtepi32_pd(widened);
            let alpha = unsafe { _mm256_permute4x64_pd::<0xFF>(values) };
            let scaled = _mm256_div_pd(alpha, c255);
            let divided = _mm256_add_pd(_mm256_div_pd(values, scaled), half);
            let result = _mm256_blend_pd::<0b1000>(divided, alpha);
            let packed_i32 = _mm256_cvttpd_epi32(result);
            let low = _mm_packs_epi32(packed_i32, packed_i32);
            let packed = _mm_packus_epi16(low, low);
            dst[i..i + 4].copy_from_slice(&_mm_cvtsi128_si32(packed).to_le_bytes());
            i += 4;
        }
        if i < n {
            demultiply_scalar(&src[i..n], &mut dst[i..n]);
        }
    }

    #[target_feature(enable = "avx,fma,sse2")]
    fn demultiply_avx_fma(src: &[u8], dst: &mut [u8], n: usize) {
        demultiply_avx(src, dst, n);
    }

    #[target_feature(enable = "avx2,sse2")]
    fn demultiply_avx2(src: &[u8], dst: &mut [u8], n: usize) {
        demultiply_avx(src, dst, n);
    }

    #[target_feature(enable = "avx2,fma,sse2")]
    fn demultiply_avx2_fma(src: &[u8], dst: &mut [u8], n: usize) {
        demultiply_avx(src, dst, n);
    }

    pub(super) unsafe fn demultiply_kernel(tier: Tier, src: &[u8], dst: &mut [u8], n: usize) {
        unsafe {
            match tier {
                Tier::Sse2 => demultiply_sse2(src, dst, n),
                Tier::Sse41 => demultiply_sse41(src, dst, n),
                Tier::Avx => demultiply_avx(src, dst, n),
                Tier::AvxFma => demultiply_avx_fma(src, dst, n),
                Tier::Avx2 => demultiply_avx2(src, dst, n),
                Tier::Avx2Fma => demultiply_avx2_fma(src, dst, n),
                Tier::Scalar => demultiply_scalar(&src[..n], &mut dst[..n]),
            }
        }
    }

    #[target_feature(enable = "sse2")]
    fn extract_alpha_sse2(src: &[u8], dst: &mut [u8], pixels: usize) {
        let mut i = 0;
        while i + 16 <= pixels {
            let offset = i * 4;
            let v0 = unsafe { _mm_loadu_si128(src[offset..].as_ptr().cast::<__m128i>()) };
            let v1 = unsafe { _mm_loadu_si128(src[offset + 16..].as_ptr().cast::<__m128i>()) };
            let v2 = unsafe { _mm_loadu_si128(src[offset + 32..].as_ptr().cast::<__m128i>()) };
            let v3 = unsafe { _mm_loadu_si128(src[offset + 48..].as_ptr().cast::<__m128i>()) };
            let a0 = _mm_srli_epi32::<24>(v0);
            let a1 = _mm_srli_epi32::<24>(v1);
            let a2 = _mm_srli_epi32::<24>(v2);
            let a3 = _mm_srli_epi32::<24>(v3);
            let low = _mm_packs_epi32(a0, a1);
            let high = _mm_packs_epi32(a2, a3);
            let output = _mm_packus_epi16(low, high);
            unsafe { _mm_storeu_si128(dst[i..].as_mut_ptr().cast::<__m128i>(), output) };
            i += 16;
        }
        if i < pixels {
            extract_alpha_scalar(&src[i * 4..pixels * 4], &mut dst[i..pixels]);
        }
    }

    #[target_feature(enable = "sse4.1,sse2")]
    fn extract_alpha_sse41(src: &[u8], dst: &mut [u8], pixels: usize) {
        extract_alpha_sse2(src, dst, pixels);
    }

    #[target_feature(enable = "avx,sse2")]
    fn extract_alpha_avx(src: &[u8], dst: &mut [u8], pixels: usize) {
        extract_alpha_sse2(src, dst, pixels);
    }

    #[target_feature(enable = "avx,fma,sse2")]
    fn extract_alpha_avx_fma(src: &[u8], dst: &mut [u8], pixels: usize) {
        extract_alpha_sse2(src, dst, pixels);
    }

    #[target_feature(enable = "avx2,sse2")]
    fn extract_alpha_avx2(src: &[u8], dst: &mut [u8], pixels: usize) {
        let mut i = 0;
        while i + 8 <= pixels {
            let bytes = unsafe { _mm256_loadu_si256(src[i * 4..].as_ptr().cast::<__m256i>()) };
            let shifted = _mm256_srli_epi32::<24>(bytes);
            let low = _mm256_castsi256_si128(shifted);
            let high = _mm256_extracti128_si256::<1>(shifted);
            let packed16 = _mm_packs_epi32(low, high);
            let packed8 = _mm_packus_epi16(packed16, packed16);
            unsafe { _mm_storel_epi64(dst[i..].as_mut_ptr().cast::<__m128i>(), packed8) };
            i += 8;
        }
        if i < pixels {
            extract_alpha_scalar(&src[i * 4..pixels * 4], &mut dst[i..pixels]);
        }
    }

    #[target_feature(enable = "avx2,fma,sse2")]
    fn extract_alpha_avx2_fma(src: &[u8], dst: &mut [u8], pixels: usize) {
        extract_alpha_avx2(src, dst, pixels);
    }

    pub(super) unsafe fn extract_alpha_kernel(
        tier: Tier,
        src: &[u8],
        dst: &mut [u8],
        pixels: usize,
    ) {
        unsafe {
            match tier {
                Tier::Sse2 => extract_alpha_sse2(src, dst, pixels),
                Tier::Sse41 => extract_alpha_sse41(src, dst, pixels),
                Tier::Avx => extract_alpha_avx(src, dst, pixels),
                Tier::AvxFma => extract_alpha_avx_fma(src, dst, pixels),
                Tier::Avx2 => extract_alpha_avx2(src, dst, pixels),
                Tier::Avx2Fma => extract_alpha_avx2_fma(src, dst, pixels),
                Tier::Scalar => extract_alpha_scalar(src, dst),
            }
        }
    }

    #[target_feature(enable = "sse2")]
    #[inline]
    fn div_exact_epi32_4(numerator: __m128i, inv: __m128, divisor: __m128) -> __m128i {
        let values = _mm_cvtepi32_ps(numerator);
        let quotient = _mm_cvttps_epi32(_mm_mul_ps(values, inv));
        let quotient_f = _mm_cvtepi32_ps(quotient);
        let remainder = _mm_sub_ps(values, _mm_mul_ps(quotient_f, divisor));
        let one = _mm_set1_epi32(1);
        let negative = _mm_castps_si128(_mm_cmplt_ps(remainder, _mm_setzero_ps()));
        let large = _mm_castps_si128(_mm_cmpge_ps(remainder, divisor));
        let quotient = _mm_sub_epi32(quotient, _mm_and_si128(negative, one));
        _mm_add_epi32(quotient, _mm_and_si128(large, one))
    }

    #[target_feature(enable = "sse2")]
    fn luminance_mask_sse2(src: &[u8], dst: &mut [u8], pixels: usize) {
        let zero = _mm_setzero_si128();
        let weights = _mm_setr_epi16(2126, 7152, 722, 0, 2126, 7152, 722, 0);
        let inv_10000 = _mm_set1_ps(1.0 / 10_000.0);
        let div_10000 = _mm_set1_ps(10_000.0);
        let inv_255 = _mm_set1_ps(1.0 / 255.0);
        let div_255 = _mm_set1_ps(255.0);
        let mut i = 0;
        while i + 4 <= pixels {
            let bytes = unsafe { _mm_loadu_si128(src[i * 4..].as_ptr().cast::<__m128i>()) };
            let low16 = _mm_unpacklo_epi8(bytes, zero);
            let high16 = _mm_unpackhi_epi8(bytes, zero);
            let low_weighted = _mm_madd_epi16(low16, weights);
            let high_weighted = _mm_madd_epi16(high16, weights);
            let low_sums = _mm_add_epi32(low_weighted, _mm_shuffle_epi32::<0xB1>(low_weighted));
            let high_sums = _mm_add_epi32(high_weighted, _mm_shuffle_epi32::<0xB1>(high_weighted));
            let sums = _mm_castps_si128(_mm_shuffle_ps::<0x88>(
                _mm_castsi128_ps(low_sums),
                _mm_castsi128_ps(high_sums),
            ));
            let luma = div_exact_epi32_4(sums, inv_10000, div_10000);
            let alpha = _mm_srli_epi32::<24>(bytes);
            let product =
                _mm_mullo_epi16(_mm_packs_epi32(luma, luma), _mm_packs_epi32(alpha, alpha));
            let product = _mm_unpacklo_epi16(product, zero);
            let result = div_exact_epi32_4(product, inv_255, div_255);
            let packed16 = _mm_packs_epi32(result, result);
            let packed8 = _mm_packus_epi16(packed16, packed16);
            dst[i..i + 4].copy_from_slice(&_mm_cvtsi128_si32(packed8).to_le_bytes());
            i += 4;
        }
        if i < pixels {
            luminance_mask_scalar(&src[i * 4..pixels * 4], &mut dst[i..pixels]);
        }
    }

    #[target_feature(enable = "sse4.1,sse2")]
    fn luminance_mask_sse41(src: &[u8], dst: &mut [u8], pixels: usize) {
        luminance_mask_sse2(src, dst, pixels);
    }

    #[target_feature(enable = "avx,sse2")]
    fn luminance_mask_avx(src: &[u8], dst: &mut [u8], pixels: usize) {
        luminance_mask_sse2(src, dst, pixels);
    }

    #[target_feature(enable = "avx,fma,sse2")]
    fn luminance_mask_avx_fma(src: &[u8], dst: &mut [u8], pixels: usize) {
        luminance_mask_sse2(src, dst, pixels);
    }

    #[target_feature(enable = "avx2,sse2")]
    fn luminance_mask_avx2(src: &[u8], dst: &mut [u8], pixels: usize) {
        luminance_mask_sse2(src, dst, pixels);
    }

    #[target_feature(enable = "avx2,fma,sse2")]
    fn luminance_mask_avx2_fma(src: &[u8], dst: &mut [u8], pixels: usize) {
        luminance_mask_sse2(src, dst, pixels);
    }

    pub(super) unsafe fn luminance_mask_kernel(
        tier: Tier,
        src: &[u8],
        dst: &mut [u8],
        pixels: usize,
    ) {
        unsafe {
            match tier {
                Tier::Sse2 => luminance_mask_sse2(src, dst, pixels),
                Tier::Sse41 => luminance_mask_sse41(src, dst, pixels),
                Tier::Avx => luminance_mask_avx(src, dst, pixels),
                Tier::AvxFma => luminance_mask_avx_fma(src, dst, pixels),
                Tier::Avx2 => luminance_mask_avx2(src, dst, pixels),
                Tier::Avx2Fma => luminance_mask_avx2_fma(src, dst, pixels),
                Tier::Scalar => luminance_mask_scalar(src, dst),
            }
        }
    }

    #[target_feature(enable = "sse2")]
    #[inline]
    fn load_rgba4_f32(src: &[u8]) -> (__m128, __m128, __m128, __m128) {
        let zero = _mm_setzero_si128();
        let bytes = unsafe { _mm_loadu_si128(src.as_ptr().cast::<__m128i>()) };
        let low16 = _mm_unpacklo_epi8(bytes, zero);
        let high16 = _mm_unpackhi_epi8(bytes, zero);
        let p0 = _mm_unpacklo_epi16(low16, zero);
        let p1 = _mm_unpackhi_epi16(low16, zero);
        let p2 = _mm_unpacklo_epi16(high16, zero);
        let p3 = _mm_unpackhi_epi16(high16, zero);
        let t0 = _mm_unpacklo_epi32(p0, p1);
        let t1 = _mm_unpacklo_epi32(p2, p3);
        let t2 = _mm_unpackhi_epi32(p0, p1);
        let t3 = _mm_unpackhi_epi32(p2, p3);
        let red = _mm_unpacklo_epi64(t0, t1);
        let green = _mm_unpackhi_epi64(t0, t1);
        let blue = _mm_unpacklo_epi64(t2, t3);
        let alpha = _mm_unpackhi_epi64(t2, t3);
        (
            _mm_cvtepi32_ps(red),
            _mm_cvtepi32_ps(green),
            _mm_cvtepi32_ps(blue),
            _mm_cvtepi32_ps(alpha),
        )
    }

    #[target_feature(enable = "sse2")]
    #[inline]
    fn store_rgba4_u8(dst: &mut [u8], red: __m128i, green: __m128i, blue: __m128i, alpha: __m128i) {
        let t0 = _mm_unpacklo_epi32(red, green);
        let t1 = _mm_unpackhi_epi32(red, green);
        let t2 = _mm_unpacklo_epi32(blue, alpha);
        let t3 = _mm_unpackhi_epi32(blue, alpha);
        let p0 = _mm_unpacklo_epi64(t0, t2);
        let p1 = _mm_unpackhi_epi64(t0, t2);
        let p2 = _mm_unpacklo_epi64(t1, t3);
        let p3 = _mm_unpackhi_epi64(t1, t3);
        let low16 = _mm_packs_epi32(p0, p1);
        let high16 = _mm_packs_epi32(p2, p3);
        let output = _mm_packus_epi16(low16, high16);
        unsafe { _mm_storeu_si128(dst.as_mut_ptr().cast::<__m128i>(), output) };
    }

    #[target_feature(enable = "sse2")]
    #[inline]
    fn channel_to_u8_128(value: __m128) -> __m128i {
        let clamped = _mm_min_ps(_mm_max_ps(value, _mm_setzero_ps()), _mm_set1_ps(1.0));
        _mm_cvttps_epi32(_mm_add_ps(
            _mm_mul_ps(clamped, _mm_set1_ps(255.0)),
            _mm_set1_ps(0.5),
        ))
    }

    #[target_feature(enable = "sse2")]
    #[inline]
    fn apply_transform_128(
        red: __m128,
        green: __m128,
        blue: __m128,
        brightness: __m128,
        contrast: __m128,
        saturation: __m128,
        matrix: &[__m128; 9],
    ) -> (__m128i, __m128i, __m128i) {
        let c255 = _mm_set1_ps(255.0);
        let half = _mm_set1_ps(0.5);
        let red = _mm_add_ps(_mm_div_ps(red, c255), brightness);
        let green = _mm_add_ps(_mm_div_ps(green, c255), brightness);
        let blue = _mm_add_ps(_mm_div_ps(blue, c255), brightness);
        let red = _mm_add_ps(_mm_mul_ps(_mm_sub_ps(red, half), contrast), half);
        let green = _mm_add_ps(_mm_mul_ps(_mm_sub_ps(green, half), contrast), half);
        let blue = _mm_add_ps(_mm_mul_ps(_mm_sub_ps(blue, half), contrast), half);
        let luma = _mm_add_ps(
            _mm_add_ps(
                _mm_mul_ps(_mm_set1_ps(0.2126), red),
                _mm_mul_ps(_mm_set1_ps(0.7152), green),
            ),
            _mm_mul_ps(_mm_set1_ps(0.0722), blue),
        );
        let red = _mm_add_ps(luma, _mm_mul_ps(_mm_sub_ps(red, luma), saturation));
        let green = _mm_add_ps(luma, _mm_mul_ps(_mm_sub_ps(green, luma), saturation));
        let blue = _mm_add_ps(luma, _mm_mul_ps(_mm_sub_ps(blue, luma), saturation));
        let rotated_red = _mm_add_ps(
            _mm_add_ps(_mm_mul_ps(red, matrix[0]), _mm_mul_ps(green, matrix[1])),
            _mm_mul_ps(blue, matrix[2]),
        );
        let rotated_green = _mm_add_ps(
            _mm_add_ps(_mm_mul_ps(red, matrix[3]), _mm_mul_ps(green, matrix[4])),
            _mm_mul_ps(blue, matrix[5]),
        );
        let rotated_blue = _mm_add_ps(
            _mm_add_ps(_mm_mul_ps(red, matrix[6]), _mm_mul_ps(green, matrix[7])),
            _mm_mul_ps(blue, matrix[8]),
        );
        (
            channel_to_u8_128(rotated_red),
            channel_to_u8_128(rotated_green),
            channel_to_u8_128(rotated_blue),
        )
    }

    #[target_feature(enable = "sse2")]
    fn adjust_straight_sse2(src: &[u8], dst: &mut [u8], n: usize, transform: &ColorTransform) {
        let brightness = _mm_set1_ps(transform.brightness);
        let contrast = _mm_set1_ps(transform.contrast_factor);
        let saturation = _mm_set1_ps(transform.saturation_factor);
        let matrix = [
            _mm_set1_ps(transform.matrix[0]),
            _mm_set1_ps(transform.matrix[1]),
            _mm_set1_ps(transform.matrix[2]),
            _mm_set1_ps(transform.matrix[3]),
            _mm_set1_ps(transform.matrix[4]),
            _mm_set1_ps(transform.matrix[5]),
            _mm_set1_ps(transform.matrix[6]),
            _mm_set1_ps(transform.matrix[7]),
            _mm_set1_ps(transform.matrix[8]),
        ];
        let mut i = 0;
        while i + 16 <= n {
            let (red, green, blue, alpha) = load_rgba4_f32(&src[i..i + 16]);
            let (red, green, blue) =
                apply_transform_128(red, green, blue, brightness, contrast, saturation, &matrix);
            let alpha = _mm_cvttps_epi32(alpha);
            store_rgba4_u8(&mut dst[i..i + 16], red, green, blue, alpha);
            i += 16;
        }
        if i < n {
            adjust_straight_scalar(&src[i..n], &mut dst[i..n], transform);
        }
    }

    #[target_feature(enable = "sse4.1,sse2")]
    fn adjust_straight_sse41(src: &[u8], dst: &mut [u8], n: usize, transform: &ColorTransform) {
        adjust_straight_sse2(src, dst, n, transform);
    }

    #[target_feature(enable = "avx,sse2")]
    #[inline]
    fn load_rgba8_f32(src: &[u8]) -> (__m256, __m256, __m256, __m256) {
        let (r0, g0, b0, a0) = load_rgba4_f32(&src[..16]);
        let (r1, g1, b1, a1) = load_rgba4_f32(&src[16..32]);
        (
            _mm256_set_m128(r1, r0),
            _mm256_set_m128(g1, g0),
            _mm256_set_m128(b1, b0),
            _mm256_set_m128(a1, a0),
        )
    }

    #[target_feature(enable = "avx,sse2")]
    #[inline]
    fn channel_to_u8_256(value: __m256) -> __m256i {
        let clamped = _mm256_min_ps(
            _mm256_max_ps(value, _mm256_setzero_ps()),
            _mm256_set1_ps(1.0),
        );
        _mm256_cvttps_epi32(_mm256_add_ps(
            _mm256_mul_ps(clamped, _mm256_set1_ps(255.0)),
            _mm256_set1_ps(0.5),
        ))
    }

    #[target_feature(enable = "avx,sse2")]
    #[inline]
    fn apply_transform_256(
        red: __m256,
        green: __m256,
        blue: __m256,
        brightness: __m256,
        contrast: __m256,
        saturation: __m256,
        matrix: &[__m256; 9],
    ) -> (__m256, __m256, __m256) {
        let c255 = _mm256_set1_ps(255.0);
        let half = _mm256_set1_ps(0.5);
        let red = _mm256_add_ps(_mm256_div_ps(red, c255), brightness);
        let green = _mm256_add_ps(_mm256_div_ps(green, c255), brightness);
        let blue = _mm256_add_ps(_mm256_div_ps(blue, c255), brightness);
        let red = _mm256_add_ps(_mm256_mul_ps(_mm256_sub_ps(red, half), contrast), half);
        let green = _mm256_add_ps(_mm256_mul_ps(_mm256_sub_ps(green, half), contrast), half);
        let blue = _mm256_add_ps(_mm256_mul_ps(_mm256_sub_ps(blue, half), contrast), half);
        let luma = _mm256_add_ps(
            _mm256_add_ps(
                _mm256_mul_ps(_mm256_set1_ps(0.2126), red),
                _mm256_mul_ps(_mm256_set1_ps(0.7152), green),
            ),
            _mm256_mul_ps(_mm256_set1_ps(0.0722), blue),
        );
        let red = _mm256_add_ps(luma, _mm256_mul_ps(_mm256_sub_ps(red, luma), saturation));
        let green = _mm256_add_ps(luma, _mm256_mul_ps(_mm256_sub_ps(green, luma), saturation));
        let blue = _mm256_add_ps(luma, _mm256_mul_ps(_mm256_sub_ps(blue, luma), saturation));
        let rotated_red = _mm256_add_ps(
            _mm256_add_ps(
                _mm256_mul_ps(red, matrix[0]),
                _mm256_mul_ps(green, matrix[1]),
            ),
            _mm256_mul_ps(blue, matrix[2]),
        );
        let rotated_green = _mm256_add_ps(
            _mm256_add_ps(
                _mm256_mul_ps(red, matrix[3]),
                _mm256_mul_ps(green, matrix[4]),
            ),
            _mm256_mul_ps(blue, matrix[5]),
        );
        let rotated_blue = _mm256_add_ps(
            _mm256_add_ps(
                _mm256_mul_ps(red, matrix[6]),
                _mm256_mul_ps(green, matrix[7]),
            ),
            _mm256_mul_ps(blue, matrix[8]),
        );
        (rotated_red, rotated_green, rotated_blue)
    }

    #[target_feature(enable = "avx,fma,sse2")]
    #[inline]
    fn apply_transform_256_fma(
        red: __m256,
        green: __m256,
        blue: __m256,
        brightness: __m256,
        contrast: __m256,
        saturation: __m256,
        matrix: &[__m256; 9],
    ) -> (__m256, __m256, __m256) {
        let c255 = _mm256_set1_ps(255.0);
        let half = _mm256_set1_ps(0.5);
        let red = _mm256_add_ps(_mm256_div_ps(red, c255), brightness);
        let green = _mm256_add_ps(_mm256_div_ps(green, c255), brightness);
        let blue = _mm256_add_ps(_mm256_div_ps(blue, c255), brightness);
        let red = _mm256_add_ps(_mm256_mul_ps(_mm256_sub_ps(red, half), contrast), half);
        let green = _mm256_add_ps(_mm256_mul_ps(_mm256_sub_ps(green, half), contrast), half);
        let blue = _mm256_add_ps(_mm256_mul_ps(_mm256_sub_ps(blue, half), contrast), half);
        let luma = _mm256_fmadd_ps(
            _mm256_set1_ps(0.0722),
            blue,
            _mm256_fmadd_ps(
                _mm256_set1_ps(0.7152),
                green,
                _mm256_mul_ps(_mm256_set1_ps(0.2126), red),
            ),
        );
        let red = _mm256_fmadd_ps(_mm256_sub_ps(red, luma), saturation, luma);
        let green = _mm256_fmadd_ps(_mm256_sub_ps(green, luma), saturation, luma);
        let blue = _mm256_fmadd_ps(_mm256_sub_ps(blue, luma), saturation, luma);
        let rotated_red = _mm256_fmadd_ps(
            red,
            matrix[0],
            _mm256_fmadd_ps(green, matrix[1], _mm256_mul_ps(blue, matrix[2])),
        );
        let rotated_green = _mm256_fmadd_ps(
            red,
            matrix[3],
            _mm256_fmadd_ps(green, matrix[4], _mm256_mul_ps(blue, matrix[5])),
        );
        let rotated_blue = _mm256_fmadd_ps(
            red,
            matrix[6],
            _mm256_fmadd_ps(green, matrix[7], _mm256_mul_ps(blue, matrix[8])),
        );
        (rotated_red, rotated_green, rotated_blue)
    }

    #[target_feature(enable = "avx,sse2")]
    #[inline]
    fn store_adjusted_8(dst: &mut [u8], red: __m256, green: __m256, blue: __m256, alpha: __m256) {
        let red = channel_to_u8_256(red);
        let green = channel_to_u8_256(green);
        let blue = channel_to_u8_256(blue);
        let alpha = _mm256_cvttps_epi32(alpha);
        let (low_dst, high_dst) = dst.split_at_mut(16);
        store_rgba4_u8(
            low_dst,
            _mm256_castsi256_si128(red),
            _mm256_castsi256_si128(green),
            _mm256_castsi256_si128(blue),
            _mm256_castsi256_si128(alpha),
        );
        store_rgba4_u8(
            high_dst,
            _mm256_extractf128_si256::<1>(red),
            _mm256_extractf128_si256::<1>(green),
            _mm256_extractf128_si256::<1>(blue),
            _mm256_extractf128_si256::<1>(alpha),
        );
    }

    #[target_feature(enable = "avx,sse2")]
    fn adjust_straight_avx(src: &[u8], dst: &mut [u8], n: usize, transform: &ColorTransform) {
        let brightness = _mm256_set1_ps(transform.brightness);
        let contrast = _mm256_set1_ps(transform.contrast_factor);
        let saturation = _mm256_set1_ps(transform.saturation_factor);
        let matrix = [
            _mm256_set1_ps(transform.matrix[0]),
            _mm256_set1_ps(transform.matrix[1]),
            _mm256_set1_ps(transform.matrix[2]),
            _mm256_set1_ps(transform.matrix[3]),
            _mm256_set1_ps(transform.matrix[4]),
            _mm256_set1_ps(transform.matrix[5]),
            _mm256_set1_ps(transform.matrix[6]),
            _mm256_set1_ps(transform.matrix[7]),
            _mm256_set1_ps(transform.matrix[8]),
        ];
        let mut i = 0;
        while i + 32 <= n {
            let (red, green, blue, alpha) = load_rgba8_f32(&src[i..i + 32]);
            let (red, green, blue) =
                apply_transform_256(red, green, blue, brightness, contrast, saturation, &matrix);
            store_adjusted_8(&mut dst[i..i + 32], red, green, blue, alpha);
            i += 32;
        }
        if i < n {
            adjust_straight_scalar(&src[i..n], &mut dst[i..n], transform);
        }
    }

    #[target_feature(enable = "avx,fma,sse2")]
    fn adjust_straight_avx_fma(src: &[u8], dst: &mut [u8], n: usize, transform: &ColorTransform) {
        let brightness = _mm256_set1_ps(transform.brightness);
        let contrast = _mm256_set1_ps(transform.contrast_factor);
        let saturation = _mm256_set1_ps(transform.saturation_factor);
        let matrix = [
            _mm256_set1_ps(transform.matrix[0]),
            _mm256_set1_ps(transform.matrix[1]),
            _mm256_set1_ps(transform.matrix[2]),
            _mm256_set1_ps(transform.matrix[3]),
            _mm256_set1_ps(transform.matrix[4]),
            _mm256_set1_ps(transform.matrix[5]),
            _mm256_set1_ps(transform.matrix[6]),
            _mm256_set1_ps(transform.matrix[7]),
            _mm256_set1_ps(transform.matrix[8]),
        ];
        let mut i = 0;
        while i + 32 <= n {
            let (red, green, blue, alpha) = load_rgba8_f32(&src[i..i + 32]);
            let (red, green, blue) = apply_transform_256_fma(
                red, green, blue, brightness, contrast, saturation, &matrix,
            );
            store_adjusted_8(&mut dst[i..i + 32], red, green, blue, alpha);
            i += 32;
        }
        if i < n {
            adjust_straight_scalar(&src[i..n], &mut dst[i..n], transform);
        }
    }

    #[target_feature(enable = "avx2,sse2")]
    fn adjust_straight_avx2(src: &[u8], dst: &mut [u8], n: usize, transform: &ColorTransform) {
        adjust_straight_avx(src, dst, n, transform);
    }

    #[target_feature(enable = "avx2,fma,sse2")]
    fn adjust_straight_avx2_fma(src: &[u8], dst: &mut [u8], n: usize, transform: &ColorTransform) {
        adjust_straight_avx_fma(src, dst, n, transform);
    }

    pub(super) unsafe fn adjust_straight_kernel(
        tier: Tier,
        src: &[u8],
        dst: &mut [u8],
        n: usize,
        transform: &ColorTransform,
    ) {
        unsafe {
            match tier {
                Tier::Sse2 => adjust_straight_sse2(src, dst, n, transform),
                Tier::Sse41 => adjust_straight_sse41(src, dst, n, transform),
                Tier::Avx => adjust_straight_avx(src, dst, n, transform),
                Tier::AvxFma => adjust_straight_avx_fma(src, dst, n, transform),
                Tier::Avx2 => adjust_straight_avx2(src, dst, n, transform),
                Tier::Avx2Fma => adjust_straight_avx2_fma(src, dst, n, transform),
                Tier::Scalar => adjust_straight_scalar(&src[..n], &mut dst[..n], transform),
            }
        }
    }

    #[target_feature(enable = "sse2")]
    fn box_blur_means_sse2(
        sums: &[[u32; 4]],
        dst: &mut [u8],
        pixels: usize,
        window: u32,
        half: u32,
    ) {
        let inv = _mm_set1_ps(1.0 / (window as f32));
        let divisor = _mm_set1_ps(window as f32);
        let half_value = _mm_set1_epi32(i32::try_from(half).unwrap_or(i32::MAX));
        let mut i = 0;
        while i < pixels {
            let loaded = unsafe { _mm_loadu_si128(sums[i..].as_ptr().cast::<__m128i>()) };
            let numerator = _mm_add_epi32(loaded, half_value);
            let quotient = div_exact_epi32_4(numerator, inv, divisor);
            let packed16 = _mm_packs_epi32(quotient, quotient);
            let packed8 = _mm_packus_epi16(packed16, packed16);
            dst[i * 4..i * 4 + 4].copy_from_slice(&_mm_cvtsi128_si32(packed8).to_le_bytes());
            i += 1;
        }
    }

    #[target_feature(enable = "sse4.1,sse2")]
    fn box_blur_means_sse41(
        sums: &[[u32; 4]],
        dst: &mut [u8],
        pixels: usize,
        window: u32,
        half: u32,
    ) {
        box_blur_means_sse2(sums, dst, pixels, window, half);
    }

    #[target_feature(enable = "avx,sse2")]
    fn box_blur_means_avx(
        sums: &[[u32; 4]],
        dst: &mut [u8],
        pixels: usize,
        window: u32,
        half: u32,
    ) {
        box_blur_means_sse2(sums, dst, pixels, window, half);
    }

    #[target_feature(enable = "avx,fma,sse2")]
    fn box_blur_means_avx_fma(
        sums: &[[u32; 4]],
        dst: &mut [u8],
        pixels: usize,
        window: u32,
        half: u32,
    ) {
        box_blur_means_sse2(sums, dst, pixels, window, half);
    }

    #[target_feature(enable = "avx2,sse2")]
    #[inline]
    fn div_exact_epi32_8(numerator: __m256i, inv: __m256, divisor: __m256) -> __m256i {
        let values = _mm256_cvtepi32_ps(numerator);
        let quotient = _mm256_cvttps_epi32(_mm256_mul_ps(values, inv));
        let quotient_f = _mm256_cvtepi32_ps(quotient);
        let remainder = _mm256_sub_ps(values, _mm256_mul_ps(quotient_f, divisor));
        let one = _mm256_set1_epi32(1);
        let negative = _mm256_castps_si256(_mm256_cmp_ps::<0x01>(remainder, _mm256_setzero_ps()));
        let large = _mm256_castps_si256(_mm256_cmp_ps::<0x0D>(remainder, divisor));
        let quotient = _mm256_sub_epi32(quotient, _mm256_and_si256(negative, one));
        _mm256_add_epi32(quotient, _mm256_and_si256(large, one))
    }

    #[target_feature(enable = "avx2,sse2")]
    fn box_blur_means_avx2(
        sums: &[[u32; 4]],
        dst: &mut [u8],
        pixels: usize,
        window: u32,
        half: u32,
    ) {
        let inv = _mm256_set1_ps(1.0 / (window as f32));
        let divisor = _mm256_set1_ps(window as f32);
        let half_value = _mm256_set1_epi32(i32::try_from(half).unwrap_or(i32::MAX));
        let mut i = 0;
        while i + 2 <= pixels {
            let loaded = unsafe { _mm256_loadu_si256(sums[i..].as_ptr().cast::<__m256i>()) };
            let numerator = _mm256_add_epi32(loaded, half_value);
            let quotient = div_exact_epi32_8(numerator, inv, divisor);
            let low = _mm256_castsi256_si128(quotient);
            let high = _mm256_extractf128_si256::<1>(quotient);
            let packed16 = _mm_packs_epi32(low, high);
            let packed8 = _mm_packus_epi16(packed16, packed16);
            unsafe { _mm_storel_epi64(dst[i * 4..].as_mut_ptr().cast::<__m128i>(), packed8) };
            i += 2;
        }
        if i < pixels {
            box_blur_means_sse2(&sums[i..], &mut dst[i * 4..], pixels - i, window, half);
        }
    }

    #[target_feature(enable = "avx2,fma,sse2")]
    fn box_blur_means_avx2_fma(
        sums: &[[u32; 4]],
        dst: &mut [u8],
        pixels: usize,
        window: u32,
        half: u32,
    ) {
        box_blur_means_avx2(sums, dst, pixels, window, half);
    }

    pub(super) unsafe fn box_blur_means_kernel(
        tier: Tier,
        sums: &[[u32; 4]],
        dst: &mut [u8],
        pixels: usize,
        window: u32,
        half: u32,
    ) {
        unsafe {
            match tier {
                Tier::Sse2 => box_blur_means_sse2(sums, dst, pixels, window, half),
                Tier::Sse41 => box_blur_means_sse41(sums, dst, pixels, window, half),
                Tier::Avx => box_blur_means_avx(sums, dst, pixels, window, half),
                Tier::AvxFma => box_blur_means_avx_fma(sums, dst, pixels, window, half),
                Tier::Avx2 => box_blur_means_avx2(sums, dst, pixels, window, half),
                Tier::Avx2Fma => box_blur_means_avx2_fma(sums, dst, pixels, window, half),
                Tier::Scalar => box_blur_means_scalar(sums, dst, window, half),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn available_tiers() -> Vec<Tier> {
        let mut tiers = vec![Tier::Scalar];
        #[cfg(target_arch = "x86_64")]
        {
            if std::arch::is_x86_feature_detected!("sse2") {
                tiers.push(Tier::Sse2);
            }
            if std::arch::is_x86_feature_detected!("sse4.1") {
                tiers.push(Tier::Sse41);
            }
            if std::arch::is_x86_feature_detected!("avx") {
                tiers.push(Tier::Avx);
                if std::arch::is_x86_feature_detected!("fma") {
                    tiers.push(Tier::AvxFma);
                }
            }
            if std::arch::is_x86_feature_detected!("avx2") {
                tiers.push(Tier::Avx2);
                if std::arch::is_x86_feature_detected!("fma") {
                    tiers.push(Tier::Avx2Fma);
                }
            }
        }
        tiers
    }

    const PIXEL_LENGTHS: [usize; 13] = [0, 1, 3, 7, 8, 15, 16, 17, 31, 32, 33, 1000, 167];

    fn pattern(len: usize, seed: usize) -> Vec<u8> {
        (0..len)
            .map(|index| {
                let value = index.wrapping_mul(37).wrapping_add(seed.wrapping_mul(101));
                if index % 17 == 0 {
                    0
                } else if index % 13 == 0 {
                    255
                } else {
                    u8::try_from(value % 256).unwrap_or(0)
                }
            })
            .collect()
    }

    fn edge_pixels(pixels: usize) -> Vec<u8> {
        let edges: [[u8; 4]; 10] = [
            [0, 0, 0, 0],
            [255, 255, 255, 255],
            [0, 0, 0, 255],
            [255, 255, 255, 0],
            [128, 64, 32, 16],
            [1, 1, 1, 1],
            [1, 2, 3, 254],
            [200, 100, 50, 128],
            [66, 33, 55, 66],
            [10, 20, 30, 40],
        ];
        let mut data = Vec::with_capacity(pixels * 4);
        for index in 0..pixels {
            let pixel = edges[index % edges.len()];
            data.extend_from_slice(&pixel);
        }
        data
    }

    fn transform(seed: usize) -> ColorTransform {
        if seed == 0 {
            ColorTransform {
                brightness: 0.0,
                contrast_factor: 1.0,
                saturation_factor: 1.0,
                matrix: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            }
        } else if seed == 1 {
            ColorTransform {
                brightness: -0.25,
                contrast_factor: 1.4,
                saturation_factor: 0.6,
                matrix: [0.6, 0.3, 0.1, 0.1, 0.7, 0.2, 0.2, 0.1, 0.7],
            }
        } else {
            ColorTransform {
                brightness: f32::NAN,
                contrast_factor: 1.2,
                saturation_factor: 1.1,
                matrix: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            }
        }
    }

    #[test]
    fn premultiply_matches_scalar_on_all_tiers_and_lengths() {
        for pixels in PIXEL_LENGTHS {
            for seed in 0..4 {
                let mut src = pattern(pixels * 4 + 3, seed);
                if seed == 2 {
                    src = edge_pixels(pixels);
                    src.extend_from_slice(&[9, 8, 7]);
                }
                let mut reference = vec![0xA5_u8; src.len()];
                premultiply_scalar(&src, &mut reference);
                for tier in available_tiers() {
                    let mut output = vec![0xA5_u8; src.len()];
                    premultiply_at(tier, &src, &mut output);
                    assert_eq!(
                        output, reference,
                        "tier {tier:?} pixels {pixels} seed {seed}"
                    );
                }
                let mut dispatched = vec![0xA5_u8; src.len()];
                premultiply(&src, &mut dispatched);
                assert_eq!(
                    dispatched, reference,
                    "dispatched pixels {pixels} seed {seed}"
                );
            }
        }
    }

    #[test]
    fn demultiply_matches_scalar_and_tiny_skia() {
        let mut valid = Vec::new();
        for alpha in 0..=255_u8 {
            for channel in 0..=alpha {
                valid.extend_from_slice(&[channel, channel / 2, channel, alpha]);
            }
        }
        let mut reference = vec![0_u8; valid.len()];
        demultiply_scalar(&valid, &mut reference);
        for (index, pixel) in valid.as_chunks::<4>().0.iter().enumerate() {
            let color =
                tiny_skia::PremultipliedColorU8::from_rgba(pixel[0], pixel[1], pixel[2], pixel[3])
                    .expect("valid premultiplied pixel");
            let expected = color.demultiply();
            assert_eq!(
                &reference[index * 4..index * 4 + 4],
                &[
                    expected.red(),
                    expected.green(),
                    expected.blue(),
                    expected.alpha()
                ]
            );
        }
        for tier in available_tiers() {
            let mut output = vec![0_u8; valid.len()];
            demultiply_at(tier, &valid, &mut output);
            assert_eq!(output, reference, "valid tier {tier:?}");
        }
        for pixels in PIXEL_LENGTHS {
            let src = pattern(pixels * 4 + 1, 5);
            let mut expected = vec![0xA5_u8; src.len()];
            demultiply_scalar(&src, &mut expected);
            for tier in available_tiers() {
                let mut output = vec![0xA5_u8; src.len()];
                demultiply_at(tier, &src, &mut output);
                assert_eq!(output, expected, "tier {tier:?} pixels {pixels}");
            }
        }
        let mut dispatched = vec![0_u8; valid.len()];
        demultiply(&valid, &mut dispatched);
        assert_eq!(dispatched, reference);
    }

    #[test]
    fn extract_alpha_matches_scalar_on_all_tiers_and_lengths() {
        for pixels in PIXEL_LENGTHS {
            for seed in 0..3 {
                let src = if seed == 0 {
                    pattern(pixels * 4, seed)
                } else {
                    edge_pixels(pixels)
                };
                let mut reference = vec![0x5A_u8; pixels + 2];
                extract_alpha_scalar(&src, &mut reference);
                for tier in available_tiers() {
                    let mut output = vec![0x5A_u8; pixels + 2];
                    extract_alpha_at(tier, &src, &mut output);
                    assert_eq!(output, reference, "tier {tier:?} pixels {pixels}");
                }
                let mut dispatched = vec![0x5A_u8; pixels + 2];
                extract_alpha(&src, &mut dispatched);
                assert_eq!(dispatched, reference);
            }
        }
    }

    #[test]
    fn luminance_mask_matches_scalar_on_all_tiers_and_lengths() {
        for pixels in PIXEL_LENGTHS {
            for seed in 0..5 {
                let src = if seed == 0 {
                    pattern(pixels * 4, seed)
                } else if seed == 1 {
                    edge_pixels(pixels)
                } else {
                    pattern(pixels * 4, seed)
                };
                let mut reference = vec![0x33_u8; pixels + 1];
                luminance_mask_scalar(&src, &mut reference);
                for tier in available_tiers() {
                    let mut output = vec![0x33_u8; pixels + 1];
                    luminance_mask_at(tier, &src, &mut output);
                    assert_eq!(
                        output, reference,
                        "tier {tier:?} pixels {pixels} seed {seed}"
                    );
                }
                let mut dispatched = vec![0x33_u8; pixels + 1];
                luminance_mask(&src, &mut dispatched);
                assert_eq!(dispatched, reference);
            }
        }
    }

    #[test]
    fn adjust_straight_matches_scalar_within_fma_tolerance() {
        for pixels in PIXEL_LENGTHS {
            for seed in 0..4 {
                let src = if seed == 3 {
                    let mut data = edge_pixels(pixels);
                    data.truncate(pixels * 4);
                    data
                } else {
                    pattern(pixels * 4, seed)
                };
                for transform_seed in 0..3 {
                    let transform = transform(transform_seed);
                    let mut reference = vec![0x77_u8; src.len() + 3];
                    adjust_straight_scalar(&src, &mut reference, &transform);
                    for tier in available_tiers() {
                        let mut output = vec![0x77_u8; src.len() + 3];
                        adjust_straight_at(tier, &src, &mut output, &transform);
                        if matches!(tier, Tier::AvxFma | Tier::Avx2Fma) {
                            for (actual, expected) in output.iter().zip(&reference) {
                                assert!(
                                    actual.abs_diff(*expected) <= 1,
                                    "tier {tier:?} seed {transform_seed}"
                                );
                            }
                        } else {
                            assert_eq!(
                                output, reference,
                                "tier {tier:?} pixels {pixels} seed {transform_seed}"
                            );
                        }
                    }
                    let mut dispatched = vec![0x77_u8; src.len() + 3];
                    adjust_straight(&src, &mut dispatched, &transform);
                    let tier = selected_tier();
                    if matches!(tier, Tier::AvxFma | Tier::Avx2Fma) {
                        for (actual, expected) in dispatched.iter().zip(&reference) {
                            assert!(actual.abs_diff(*expected) <= 1);
                        }
                    } else {
                        assert_eq!(dispatched, reference);
                    }
                }
            }
        }
    }

    #[test]
    fn box_blur_means_matches_scalar_on_all_tiers_and_lengths() {
        let cases = [(3_u32, 1_u32), (5, 2), (17, 8), (255, 127), (1023, 511)];
        for pixels in PIXEL_LENGTHS {
            for (window, half) in cases {
                let mut sums = Vec::with_capacity(pixels);
                for index in 0..pixels {
                    let base = u32::try_from(index).unwrap_or(0) * 37 + window * 13;
                    let max = window * 255;
                    sums.push([base % (max + 1), max, 0, (base * 17) % (max + 1)]);
                }
                let mut reference = vec![0x11_u8; pixels * 4 + 1];
                box_blur_means_scalar(&sums, &mut reference, window, half);
                for tier in available_tiers() {
                    let mut output = vec![0x11_u8; pixels * 4 + 1];
                    box_blur_means_at(tier, &sums, &mut output, window, half);
                    assert_eq!(
                        output, reference,
                        "tier {tier:?} pixels {pixels} window {window}"
                    );
                }
                let mut dispatched = vec![0x11_u8; pixels * 4 + 1];
                box_blur_means(&sums, &mut dispatched, window, half);
                assert_eq!(dispatched, reference);
            }
        }
    }

    #[test]
    fn box_blur_means_large_window_matches_scalar() {
        let window = 70_001_u32;
        let half = window / 2;
        let sums = vec![
            [0, 255 * window, 1, 1234],
            [255 * window, 0, window * 100, window * 255 - half],
        ];
        let mut reference = vec![0_u8; sums.len() * 4];
        box_blur_means_scalar(&sums, &mut reference, window, half);
        let mut output = vec![1_u8; sums.len() * 4];
        box_blur_means(&sums, &mut output, window, half);
        assert_eq!(output, reference);
    }
}
