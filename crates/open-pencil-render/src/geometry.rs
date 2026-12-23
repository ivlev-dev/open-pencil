//! Viewport and affine geometry helpers for the renderer.

use open_pencil_graph::{Point, Rect};

use crate::error::RenderError;
use crate::image::{MAX_IMAGE_DIMENSION, MAX_IMAGE_PIXELS};

/// A 2D affine transform mapping `(x, y)` to
/// `(a*x + c*y + tx, b*x + d*y + ty)`.
///
/// This matches the row-major convention of `tiny_skia::Transform`, with the linear part
/// `(a, c; b, d)` and translation `(tx, ty)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Affine2D {
    /// Horizontal scale / cosine term.
    pub a: f32,
    /// Vertical shear / sine term.
    pub b: f32,
    /// Horizontal shear / negative sine term.
    pub c: f32,
    /// Vertical scale / cosine term.
    pub d: f32,
    /// Horizontal translation.
    pub tx: f32,
    /// Vertical translation.
    pub ty: f32,
}

impl Affine2D {
    /// Identity transform.
    pub const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        tx: 0.0,
        ty: 0.0,
    };

    /// Translation transform.
    #[must_use]
    pub const fn translate(tx: f32, ty: f32) -> Self {
        Self {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            tx,
            ty,
        }
    }

    /// Uniform scale transform.
    #[must_use]
    pub const fn scale(scale: f32) -> Self {
        Self {
            a: scale,
            b: 0.0,
            c: 0.0,
            d: scale,
            tx: 0.0,
            ty: 0.0,
        }
    }

    /// Rotation transform in radians, clockwise in y-down coordinates.
    #[must_use]
    pub fn rotate_radians(angle: f32) -> Self {
        let (sin, cos) = angle.sin_cos();
        Self {
            a: cos,
            b: sin,
            c: -sin,
            d: cos,
            tx: 0.0,
            ty: 0.0,
        }
    }

    /// Returns the composition `self ∘ other`: apply `other` first, then `self`.
    #[must_use]
    pub fn concat(self, other: Self) -> Self {
        Self {
            a: self.a * other.a + self.c * other.b,
            b: self.b * other.a + self.d * other.b,
            c: self.a * other.c + self.c * other.d,
            d: self.b * other.c + self.d * other.d,
            tx: self.a * other.tx + self.c * other.ty + self.tx,
            ty: self.b * other.tx + self.d * other.ty + self.ty,
        }
    }

    /// Transforms a point.
    #[must_use]
    pub fn transform_point(self, point: Point) -> Point {
        Point::new(
            self.a * point.x + self.c * point.y + self.tx,
            self.b * point.x + self.d * point.y + self.ty,
        )
    }

    /// Transforms a vector, ignoring translation.
    #[must_use]
    pub fn transform_vector(self, vector: Point) -> Point {
        Point::new(
            self.a * vector.x + self.c * vector.y,
            self.b * vector.x + self.d * vector.y,
        )
    }

    /// Returns the inverse transform, or `None` when the transform is singular or not finite.
    #[must_use]
    pub fn invert(self) -> Option<Self> {
        if !self.is_finite() {
            return None;
        }
        let determinant = self.a * self.d - self.b * self.c;
        if !determinant.is_finite() || determinant.abs() <= f32::EPSILON {
            return None;
        }
        let a = self.d / determinant;
        let b = -self.b / determinant;
        let c = -self.c / determinant;
        let d = self.a / determinant;
        let tx = -(a * self.tx + c * self.ty);
        let ty = -(b * self.tx + d * self.ty);
        let inverse = Self { a, b, c, d, tx, ty };
        inverse.is_finite().then_some(inverse)
    }

    /// Returns whether all coefficients are finite.
    #[must_use]
    pub fn is_finite(self) -> bool {
        self.a.is_finite()
            && self.b.is_finite()
            && self.c.is_finite()
            && self.d.is_finite()
            && self.tx.is_finite()
            && self.ty.is_finite()
    }

    /// Extracts the normalized rotation angle in radians from a transform whose linear part is a
    /// similarity (rotation plus uniform scale).
    #[must_use]
    pub fn rotation_radians(self) -> f32 {
        self.b.atan2(self.a)
    }

    /// Extracts cosine and sine of the rotation from a similarity transform.
    #[must_use]
    pub fn rotation_cos_sin(self) -> (f32, f32) {
        let length = self.a.hypot(self.b);
        if length > f32::EPSILON && length.is_finite() {
            (self.a / length, self.b / length)
        } else {
            (1.0, 0.0)
        }
    }
}

/// A viewport in document (logical) coordinates plus a device pixel scale.
///
/// The rendered image is `round(width * scale)` by `round(height * scale)` pixels. The top-left
/// pixel corresponds to world point `(x, y)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    /// World-space x of the viewport's left edge.
    pub x: f32,
    /// World-space y of the viewport's top edge.
    pub y: f32,
    /// World-space viewport width.
    pub width: f32,
    /// World-space viewport height.
    pub height: f32,
    /// Device pixel scale factor (`1.0` = 1 px per logical unit).
    pub scale: f32,
}

impl Viewport {
    /// Creates a viewport.
    #[must_use]
    pub const fn new(x: f32, y: f32, width: f32, height: f32, scale: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
            scale,
        }
    }

    /// Creates a viewport anchored at the world origin.
    #[must_use]
    pub const fn from_origin(width: f32, height: f32, scale: f32) -> Self {
        Self::new(0.0, 0.0, width, height, scale)
    }

    /// Validates the viewport and returns the output pixel dimensions.
    pub fn pixel_size(&self) -> Result<(u32, u32), RenderError> {
        if !self.x.is_finite()
            || !self.y.is_finite()
            || !self.width.is_finite()
            || !self.height.is_finite()
            || !self.scale.is_finite()
        {
            return Err(RenderError::InvalidViewport("values must be finite"));
        }
        if self.width <= 0.0 || self.height <= 0.0 {
            return Err(RenderError::InvalidViewport(
                "width and height must be positive",
            ));
        }
        if self.scale <= 0.0 {
            return Err(RenderError::InvalidViewport("scale must be positive"));
        }
        let width = pixels_from_logical(self.width * self.scale, "width")?;
        let height = pixels_from_logical(self.height * self.scale, "height")?;
        let pixels = u64::from(width) * u64::from(height);
        if pixels > MAX_IMAGE_PIXELS {
            return Err(RenderError::InvalidViewport(
                "pixel count exceeds the renderer limit",
            ));
        }
        Ok((width, height))
    }

    /// Returns the transform from world coordinates to device pixels.
    #[must_use]
    pub fn device_matrix(&self) -> Affine2D {
        Affine2D {
            a: self.scale,
            b: 0.0,
            c: 0.0,
            d: self.scale,
            tx: -self.x * self.scale,
            ty: -self.y * self.scale,
        }
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is finite, rounded, and bounded by MAX_IMAGE_DIMENSION before the cast"
)]
fn pixels_from_logical(value: f32, axis: &'static str) -> Result<u32, RenderError> {
    let rounded = value.round();
    if !rounded.is_finite() || rounded < 1.0 {
        return Err(if axis == "width" {
            RenderError::InvalidViewport("width in pixels must be at least 1")
        } else {
            RenderError::InvalidViewport("height in pixels must be at least 1")
        });
    }
    if rounded > MAX_IMAGE_DIMENSION as f32 {
        return Err(if axis == "width" {
            RenderError::InvalidViewport("width exceeds the maximum image dimension")
        } else {
            RenderError::InvalidViewport("height exceeds the maximum image dimension")
        });
    }
    Ok(rounded as u32)
}

/// Intersects two rectangles, returning `None` when they do not overlap.
#[must_use]
pub fn intersect_rects(a: Rect, b: Rect) -> Option<Rect> {
    let left = a.x.max(b.x);
    let top = a.y.max(b.y);
    let right = a.right().min(b.right());
    let bottom = a.bottom().min(b.bottom());
    if right <= left || bottom <= top {
        return None;
    }
    Some(Rect::new(left, top, right - left, bottom - top))
}

/// Computes the axis-aligned world-space bounds of a local rectangle transformed by `transform`.
#[must_use]
pub fn transformed_bounds(transform: Affine2D, width: f32, height: f32) -> Rect {
    let corners = [
        transform.transform_point(Point::new(0.0, 0.0)),
        transform.transform_point(Point::new(width, 0.0)),
        transform.transform_point(Point::new(width, height)),
        transform.transform_point(Point::new(0.0, height)),
    ];
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for corner in corners {
        min_x = min_x.min(corner.x);
        min_y = min_y.min(corner.y);
        max_x = max_x.max(corner.x);
        max_y = max_y.max(corner.y);
    }
    if !min_x.is_finite() || !min_y.is_finite() || !max_x.is_finite() || !max_y.is_finite() {
        return Rect::default();
    }
    Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
}

/// A device-pixel scissor rectangle clipped to a canvas of `width` by `height` pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DeviceClip {
    /// Left pixel coordinate.
    pub x: u32,
    /// Top pixel coordinate.
    pub y: u32,
    /// Width in pixels (always at least 1).
    pub width: u32,
    /// Height in pixels (always at least 1).
    pub height: u32,
}

impl DeviceClip {
    /// Converts a world-space clip rectangle into a clipped device-pixel scissor rectangle.
    #[must_use]
    pub fn from_world(
        clip: Option<Rect>,
        viewport: Viewport,
        canvas_width: u32,
        canvas_height: u32,
    ) -> Option<Self> {
        let (left, top, right, bottom) = match clip {
            Some(rect) => (
                (rect.x - viewport.x) * viewport.scale,
                (rect.y - viewport.y) * viewport.scale,
                (rect.right() - viewport.x) * viewport.scale,
                (rect.bottom() - viewport.y) * viewport.scale,
            ),
            None => (0.0, 0.0, canvas_width as f32, canvas_height as f32),
        };
        if !left.is_finite() || !top.is_finite() || !right.is_finite() || !bottom.is_finite() {
            return None;
        }
        let x0 = floor_to_i64(left).clamp(0, i64::from(canvas_width));
        let y0 = floor_to_i64(top).clamp(0, i64::from(canvas_height));
        let x1 = ceil_to_i64(right).clamp(0, i64::from(canvas_width));
        let y1 = ceil_to_i64(bottom).clamp(0, i64::from(canvas_height));
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        Some(Self {
            x: u32::try_from(x0).ok()?,
            y: u32::try_from(y0).ok()?,
            width: u32::try_from(x1 - x0).ok()?,
            height: u32::try_from(y1 - y0).ok()?,
        })
    }

    /// Full-canvas clip.
    #[must_use]
    pub const fn full(width: u32, height: u32) -> Self {
        Self {
            x: 0,
            y: 0,
            width,
            height,
        }
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "the value is clamped to the canvas range before the cast"
)]
fn floor_to_i64(value: f32) -> i64 {
    value.floor() as i64
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "the value is clamped to the canvas range before the cast"
)]
fn ceil_to_i64(value: f32) -> i64 {
    value.ceil() as i64
}
