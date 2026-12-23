//! Baseline path flattening and glyph placement sampling for text on a path.

use std::f32::consts::PI;

/// A point in layout coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PathPoint {
    /// Horizontal coordinate.
    pub x: f32,
    /// Vertical coordinate.
    pub y: f32,
}

impl PathPoint {
    /// Creates a point.
    #[must_use]
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    /// Returns whether both coordinates are finite.
    #[must_use]
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }

    fn distance(self, other: Self) -> f32 {
        ((other.x - self.x).powi(2) + (other.y - self.y).powi(2)).sqrt()
    }

    fn lerp(self, other: Self, t: f32) -> Self {
        Self {
            x: self.x + (other.x - self.x) * t,
            y: self.y + (other.y - self.y) * t,
        }
    }
}

/// A straight or cubic baseline segment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TextPathSegment {
    /// A straight segment.
    Linear {
        /// Segment start.
        from: PathPoint,
        /// Segment end.
        to: PathPoint,
    },
    /// A cubic Bézier segment.
    Cubic {
        /// Segment start.
        from: PathPoint,
        /// First control point.
        c1: PathPoint,
        /// Second control point.
        c2: PathPoint,
        /// Segment end.
        to: PathPoint,
    },
}

impl TextPathSegment {
    /// Returns whether all segment points are finite.
    #[must_use]
    pub fn is_finite(self) -> bool {
        match self {
            Self::Linear { from, to } => from.is_finite() && to.is_finite(),
            Self::Cubic { from, c1, c2, to } => {
                from.is_finite() && c1.is_finite() && c2.is_finite() && to.is_finite()
            }
        }
    }
}

/// Text placement along a baseline path.
#[derive(Debug, Clone, PartialEq)]
pub struct TextPathSpec {
    /// Baseline segments in visual order.
    pub segments: Vec<TextPathSegment>,
    /// Distance along the path where the first glyph starts.
    pub start_offset: f32,
}

/// A sampled position and tangent angle on a flattened path.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PathSample {
    /// Point on the path.
    pub point: PathPoint,
    /// Clockwise tangent angle in degrees.
    pub angle_degrees: f32,
}

/// Polyline approximation of a baseline path with cumulative arc lengths.
#[derive(Debug, Clone, PartialEq)]
pub struct FlattenedPath {
    points: Vec<PathPoint>,
    cumulative: Vec<f32>,
    total_length: f32,
}

impl FlattenedPath {
    /// Flattens path segments into equal-length polyline steps.
    ///
    /// Returns `None` when the path has no segments, non-finite points, or zero length.
    #[must_use]
    pub fn from_segments(segments: &[TextPathSegment]) -> Option<Self> {
        if segments.is_empty() || segments.iter().any(|segment| !segment.is_finite()) {
            return None;
        }
        let mut points = Vec::new();
        for segment in segments {
            match *segment {
                TextPathSegment::Linear { from, to } => {
                    push_point(&mut points, from);
                    push_point(&mut points, to);
                }
                TextPathSegment::Cubic { from, c1, c2, to } => {
                    push_point(&mut points, from);
                    let control_length = from.distance(c1) + c1.distance(c2) + c2.distance(to);
                    let steps = (control_length / 4.0).ceil().clamp(8.0, 64.0);
                    #[expect(
                        clippy::cast_possible_truncation,
                        clippy::cast_sign_loss,
                        reason = "the step count is clamped to an 8..=64 integer range"
                    )]
                    let steps = steps as usize;
                    for step in 1..=steps {
                        #[expect(
                            clippy::cast_precision_loss,
                            reason = "step indices are bounded by the clamped step count"
                        )]
                        let t = step as f32 / steps as f32;
                        let point = cubic_point(from, c1, c2, to, t);
                        push_point(&mut points, point);
                    }
                }
            }
        }
        if points.len() < 2 {
            return None;
        }
        let mut cumulative = Vec::with_capacity(points.len());
        cumulative.push(0.0_f32);
        let mut total_length = 0.0_f32;
        for pair in points.windows(2) {
            let length = pair[0].distance(pair[1]);
            if !length.is_finite() {
                return None;
            }
            total_length += length;
            cumulative.push(total_length);
        }
        if total_length <= f32::EPSILON {
            return None;
        }
        Some(Self {
            points,
            cumulative,
            total_length,
        })
    }

    /// Total arc length of the flattened path.
    #[must_use]
    pub fn total_length(&self) -> f32 {
        self.total_length
    }

    /// Samples the point and tangent angle at the given arc length.
    #[must_use]
    pub fn sample(&self, distance: f32) -> Option<PathSample> {
        if !distance.is_finite() || self.points.len() < 2 {
            return None;
        }
        let distance = distance.clamp(0.0, self.total_length);
        for index in 0..self.points.len() - 1 {
            let start = self.cumulative[index];
            let end = self.cumulative[index + 1];
            if distance <= end || index + 2 == self.points.len() {
                let span = end - start;
                let t = if span > f32::EPSILON {
                    ((distance - start) / span).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let from = self.points[index];
                let to = self.points[index + 1];
                let dx = to.x - from.x;
                let dy = to.y - from.y;
                let angle_degrees = if dx.abs() <= f32::EPSILON && dy.abs() <= f32::EPSILON {
                    0.0
                } else {
                    dy.atan2(dx) * 180.0 / PI
                };
                return Some(PathSample {
                    point: from.lerp(to, t),
                    angle_degrees,
                });
            }
        }
        None
    }
}

fn push_point(points: &mut Vec<PathPoint>, point: PathPoint) {
    if points
        .last()
        .is_none_or(|last| (*last - point).length_squared() > 1e-8)
    {
        points.push(point);
    }
}

impl std::ops::Sub for PathPoint {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self::Output {
        Self::new(self.x - rhs.x, self.y - rhs.y)
    }
}

impl PathPoint {
    fn length_squared(self) -> f32 {
        self.x * self.x + self.y * self.y
    }
}

fn cubic_point(from: PathPoint, c1: PathPoint, c2: PathPoint, to: PathPoint, t: f32) -> PathPoint {
    let one_minus_t = 1.0 - t;
    let a = one_minus_t * one_minus_t * one_minus_t;
    let b = 3.0 * one_minus_t * one_minus_t * t;
    let c = 3.0 * one_minus_t * t * t;
    let d = t * t * t;
    PathPoint::new(
        a * from.x + b * c1.x + c * c2.x + d * to.x,
        a * from.y + b * c1.y + c * c2.y + d * to.y,
    )
}
