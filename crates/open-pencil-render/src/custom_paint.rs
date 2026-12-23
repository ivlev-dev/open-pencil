use open_pencil_graph::{Color, MAX_MESH_GRADIENT_POINTS, MeshGradientPoint, Point};
use tiny_skia as sk;

use crate::geometry::Affine2D;
use crate::scene::PaintSpec;
use crate::shader::ShaderProgram;

const MAX_MESH_PIXELS: u64 = 16_777_216;
const MAX_SHADER_PIXELS: u64 = 4_000_000;

#[expect(
    clippy::too_many_arguments,
    reason = "custom paint rendering takes the resolved shape mask and painter state"
)]
pub(crate) fn draw_custom_paint(
    target: &mut sk::Pixmap,
    paint: &PaintSpec,
    path: &sk::Path,
    device: Affine2D,
    stroke: Option<&sk::Stroke>,
    fill_rule: sk::FillRule,
    opacity: f32,
    blend_mode: sk::BlendMode,
    clip: Option<&sk::Mask>,
) -> bool {
    let (width, height) = (target.width(), target.height());
    let transform =
        sk::Transform::from_row(device.a, device.b, device.c, device.d, device.tx, device.ty);
    match paint {
        PaintSpec::MeshGradient { points } => {
            let Some(bounds) = path_bounds(path) else {
                return true;
            };
            let Some(coverage) = coverage_mask(path, transform, stroke, fill_rule, width, height)
            else {
                return true;
            };
            let Some((x0, y0, x1, y1)) = device_pixel_bounds(device, bounds, width, height) else {
                return true;
            };
            let area = u64::from(x1 - x0) * u64::from(y1 - y0);
            if area > MAX_MESH_PIXELS {
                draw_solid_fallback(
                    target,
                    path,
                    transform,
                    stroke,
                    fill_rule,
                    points
                        .first()
                        .map_or(Color::TRANSPARENT, |point| point.color),
                    opacity,
                    blend_mode,
                    clip,
                );
                return true;
            }
            let Some(inverse) = device.invert() else {
                return true;
            };
            let Some(mut layer) = sk::Pixmap::new(width, height) else {
                return true;
            };
            let size = (bounds.width(), bounds.height());
            for y in y0..y1 {
                for x in x0..x1 {
                    let index = pixel_index(x, y, width);
                    let Some(&sample_coverage) = coverage.data().get(index) else {
                        continue;
                    };
                    if sample_coverage == 0 {
                        continue;
                    }
                    let local = pixel_local(inverse, x, y);
                    let (u, v) = (
                        (local.x - bounds.x()) / size.0,
                        (local.y - bounds.y()) / size.1,
                    );
                    let color = sample_mesh(points, u, v);
                    write_pixel(
                        layer.data_mut(),
                        index * 4,
                        color,
                        opacity * f32::from(sample_coverage) / 255.0,
                    );
                }
            }
            composite_layer(target, &layer, blend_mode, clip);
            true
        }
        PaintSpec::Shader { paint } => {
            let Some(program) = ShaderProgram::compile(paint) else {
                draw_solid_fallback(
                    target,
                    path,
                    transform,
                    stroke,
                    fill_rule,
                    paint.fallback,
                    opacity,
                    blend_mode,
                    clip,
                );
                return true;
            };
            let Some(bounds) = path_bounds(path) else {
                return true;
            };
            let Some(coverage) = coverage_mask(path, transform, stroke, fill_rule, width, height)
            else {
                return true;
            };
            let Some((x0, y0, x1, y1)) = device_pixel_bounds(device, bounds, width, height) else {
                return true;
            };
            let area = u64::from(x1 - x0) * u64::from(y1 - y0);
            if area > MAX_SHADER_PIXELS {
                draw_solid_fallback(
                    target,
                    path,
                    transform,
                    stroke,
                    fill_rule,
                    paint.fallback,
                    opacity,
                    blend_mode,
                    clip,
                );
                return true;
            }
            let Some(inverse) = device.invert() else {
                return true;
            };
            let Some(mut layer) = sk::Pixmap::new(width, height) else {
                return true;
            };
            let size = [bounds.width(), bounds.height()];
            for y in y0..y1 {
                for x in x0..x1 {
                    let index = pixel_index(x, y, width);
                    let Some(&sample_coverage) = coverage.data().get(index) else {
                        continue;
                    };
                    if sample_coverage == 0 {
                        continue;
                    }
                    let local = pixel_local(inverse, x, y);
                    let uv = [
                        (local.x - bounds.x()) / size[0],
                        (local.y - bounds.y()) / size[1],
                    ];
                    let color = program
                        .sample(uv, [local.x, local.y], size)
                        .unwrap_or(paint.fallback);
                    write_pixel(
                        layer.data_mut(),
                        index * 4,
                        color,
                        opacity * f32::from(sample_coverage) / 255.0,
                    );
                }
            }
            composite_layer(target, &layer, blend_mode, clip);
            true
        }
        _ => false,
    }
}

pub(crate) fn shape_pixel_bounds(
    path: &sk::Path,
    device: Affine2D,
    width: u32,
    height: u32,
) -> Option<(u32, u32, u32, u32)> {
    let bounds = path_bounds(path)?;
    device_pixel_bounds(device, bounds, width, height)
}

fn path_bounds(path: &sk::Path) -> Option<sk::Rect> {
    let bounds = path.bounds();
    if !bounds.left().is_finite()
        || !bounds.top().is_finite()
        || !bounds.width().is_finite()
        || !bounds.height().is_finite()
        || bounds.width() <= 0.0
        || bounds.height() <= 0.0
    {
        return None;
    }
    Some(bounds)
}

fn coverage_mask(
    path: &sk::Path,
    transform: sk::Transform,
    stroke: Option<&sk::Stroke>,
    fill_rule: sk::FillRule,
    width: u32,
    height: u32,
) -> Option<sk::Mask> {
    let size = sk::IntSize::from_wh(width, height)?;
    if let Some(stroke) = stroke {
        let mut pixmap = sk::Pixmap::new(width, height)?;
        let mut paint = sk::Paint {
            anti_alias: true,
            ..sk::Paint::default()
        };
        paint.shader = sk::Shader::SolidColor(sk::Color::WHITE);
        pixmap.stroke_path(path, &paint, stroke, transform, None);
        let data: Vec<u8> = pixmap
            .data()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|pixel| pixel[3])
            .collect();
        sk::Mask::from_vec(data, size)
    } else {
        let mut mask = sk::Mask::new(width, height)?;
        mask.fill_path(path, fill_rule, true, transform);
        Some(mask)
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "coordinates are clamped to the canvas bounds before conversion"
)]
fn device_pixel_bounds(
    device: Affine2D,
    bounds: sk::Rect,
    width: u32,
    height: u32,
) -> Option<(u32, u32, u32, u32)> {
    let corners = [
        Point::new(bounds.left(), bounds.top()),
        Point::new(bounds.right(), bounds.top()),
        Point::new(bounds.right(), bounds.bottom()),
        Point::new(bounds.left(), bounds.bottom()),
    ];
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for corner in corners {
        let point = device.transform_point(corner);
        if !point.is_finite() {
            return None;
        }
        min_x = min_x.min(point.x);
        min_y = min_y.min(point.y);
        max_x = max_x.max(point.x);
        max_y = max_y.max(point.y);
    }
    let x0 = min_x.floor().clamp(0.0, width as f32) as u32;
    let y0 = min_y.floor().clamp(0.0, height as f32) as u32;
    let x1 = max_x.ceil().clamp(0.0, width as f32) as u32;
    let y1 = max_y.ceil().clamp(0.0, height as f32) as u32;
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some((x0, y0, x1, y1))
}

fn pixel_index(x: u32, y: u32, width: u32) -> usize {
    let width = usize::try_from(width).unwrap_or(0);
    let x = usize::try_from(x).unwrap_or(0);
    let y = usize::try_from(y).unwrap_or(0);
    y * width + x
}

fn pixel_local(inverse: Affine2D, x: u32, y: u32) -> Point {
    inverse.transform_point(Point::new(x as f32 + 0.5, y as f32 + 0.5))
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the channel is clamped to 0..=1 and scaled to 255 before conversion"
)]
fn channel_u8(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn write_pixel(data: &mut [u8], index: usize, color: Color, alpha: f32) {
    let Some(pixel) = data.get_mut(index..index + 4) else {
        return;
    };
    let alpha = if color.a.is_finite() && alpha.is_finite() {
        (color.a * alpha).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let channel = |value: f32| {
        if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    pixel[0] = channel_u8(channel(color.r) * alpha);
    pixel[1] = channel_u8(channel(color.g) * alpha);
    pixel[2] = channel_u8(channel(color.b) * alpha);
    pixel[3] = channel_u8(alpha);
}

fn composite_layer(
    target: &mut sk::Pixmap,
    layer: &sk::Pixmap,
    blend_mode: sk::BlendMode,
    clip: Option<&sk::Mask>,
) {
    let paint = sk::PixmapPaint {
        blend_mode,
        ..sk::PixmapPaint::default()
    };
    target.draw_pixmap(
        0,
        0,
        layer.as_ref(),
        &paint,
        sk::Transform::identity(),
        clip,
    );
}

#[expect(
    clippy::too_many_arguments,
    reason = "fallback fill mirrors the resolved shape mask and painter state"
)]
fn draw_solid_fallback(
    target: &mut sk::Pixmap,
    path: &sk::Path,
    transform: sk::Transform,
    stroke: Option<&sk::Stroke>,
    fill_rule: sk::FillRule,
    color: Color,
    opacity: f32,
    blend_mode: sk::BlendMode,
    clip: Option<&sk::Mask>,
) {
    if !opacity.is_finite() || opacity <= 0.0 || !color.is_finite() {
        return;
    }
    let alpha = color.a * opacity.clamp(0.0, 1.0);
    let sk_color = sk::Color::from_rgba(
        color.r.clamp(0.0, 1.0),
        color.g.clamp(0.0, 1.0),
        color.b.clamp(0.0, 1.0),
        alpha.clamp(0.0, 1.0),
    )
    .unwrap_or(sk::Color::TRANSPARENT);
    let mut paint = sk::Paint {
        anti_alias: true,
        blend_mode,
        ..sk::Paint::default()
    };
    paint.shader = sk::Shader::SolidColor(sk_color);
    if let Some(stroke) = stroke {
        target.stroke_path(path, &paint, stroke, transform, clip);
    } else {
        target.fill_path(path, &paint, fill_rule, transform, clip);
    }
}

fn sample_mesh(points: &[MeshGradientPoint], u: f32, v: f32) -> Color {
    let points = points
        .get(..points.len().min(MAX_MESH_GRADIENT_POINTS))
        .unwrap_or(points);
    let Some(first) = points.first() else {
        return Color::TRANSPARENT;
    };
    if points.len() == 1 {
        return first.color;
    }
    let mut weighted = [0.0_f32; 4];
    let mut total = 0.0_f32;
    for point in points {
        let dx = u - point.position.x;
        let dy = v - point.position.y;
        let distance_sq = dx * dx + dy * dy;
        if !distance_sq.is_finite() {
            continue;
        }
        let radius = if point.radius.is_finite() && point.radius > 0.0 {
            point.radius
        } else {
            0.001
        };
        let weight = 1.0 / (distance_sq / (radius * radius) + 0.0001);
        if !weight.is_finite() || weight <= 0.0 {
            continue;
        }
        weighted[0] += point.color.r * weight;
        weighted[1] += point.color.g * weight;
        weighted[2] += point.color.b * weight;
        weighted[3] += point.color.a * weight;
        total += weight;
    }
    if !total.is_finite() || total <= 0.0 {
        return first.color;
    }
    let inverse = 1.0 / total;
    let channel = |value: f32| {
        if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    Color::new(
        channel(weighted[0] * inverse),
        channel(weighted[1] * inverse),
        channel(weighted[2] * inverse),
        channel(weighted[3] * inverse),
    )
}
