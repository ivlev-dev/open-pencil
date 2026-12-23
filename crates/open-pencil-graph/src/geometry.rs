//! Basic geometry primitives shared by the graph and later stages.

use serde::{Deserialize, Serialize};

/// A point in two-dimensional space.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Point {
    /// Horizontal coordinate.
    pub x: f32,
    /// Vertical coordinate.
    pub y: f32,
}

impl Point {
    /// Origin at `(0, 0)`.
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };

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
}

/// A width and height pair.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Size {
    /// Width.
    pub width: f32,
    /// Height.
    pub height: f32,
}

impl Size {
    /// Creates a size.
    #[must_use]
    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }
}

/// An axis-aligned rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Rect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub width: f32,
    /// Height.
    pub height: f32,
}

impl Rect {
    /// Creates a rectangle.
    #[must_use]
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Right edge.
    #[must_use]
    pub fn right(self) -> f32 {
        self.x + self.width
    }

    /// Bottom edge.
    #[must_use]
    pub fn bottom(self) -> f32 {
        self.y + self.height
    }

    /// Returns the smallest rectangle containing both inputs.
    #[must_use]
    pub fn union(self, other: Self) -> Self {
        let min_x = self.x.min(other.x);
        let min_y = self.y.min(other.y);
        let max_x = self.right().max(other.right());
        let max_y = self.bottom().max(other.bottom());
        Self::new(min_x, min_y, max_x - min_x, max_y - min_y)
    }

    /// Returns whether a point lies inside the rectangle.
    #[must_use]
    pub fn contains_point(self, point: Point) -> bool {
        point.x >= self.x
            && point.x <= self.right()
            && point.y >= self.y
            && point.y <= self.bottom()
    }
}

/// A node transform stored relative to the parent.
///
/// Coordinates are logical pixels and rotation is stored in degrees clockwise around the center.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Transform {
    /// Horizontal position relative to the parent.
    pub x: f32,
    /// Vertical position relative to the parent.
    pub y: f32,
    /// Width in logical pixels.
    pub width: f32,
    /// Height in logical pixels.
    pub height: f32,
    /// Rotation in degrees clockwise.
    pub rotation: f32,
}

impl Transform {
    /// Identity transform at the origin with zero size.
    pub const IDENTITY: Self = Self {
        x: 0.0,
        y: 0.0,
        width: 0.0,
        height: 0.0,
        rotation: 0.0,
    };

    /// Creates a transform with no rotation.
    #[must_use]
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
            rotation: 0.0,
        }
    }

    /// Sets the rotation in degrees.
    #[must_use]
    pub const fn with_rotation(mut self, rotation: f32) -> Self {
        self.rotation = rotation;
        self
    }

    /// Returns a copy translated by the given delta.
    #[must_use]
    pub fn translated(self, dx: f32, dy: f32) -> Self {
        Self {
            x: self.x + dx,
            y: self.y + dy,
            ..self
        }
    }

    /// Returns a copy positioned at the given point while preserving size and rotation.
    #[must_use]
    pub const fn positioned(self, x: f32, y: f32) -> Self {
        Self { x, y, ..self }
    }

    /// Returns a copy resized while preserving position and rotation.
    #[must_use]
    pub const fn resized(self, width: f32, height: f32) -> Self {
        Self {
            width,
            height,
            ..self
        }
    }

    /// Returns whether all fields are finite and the size is non-negative.
    #[must_use]
    pub fn is_valid(self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.rotation.is_finite()
            && self.width >= 0.0
            && self.height >= 0.0
    }

    /// Returns the unrotated bounds relative to the parent.
    #[must_use]
    pub const fn bounds(self) -> Rect {
        Rect::new(self.x, self.y, self.width, self.height)
    }

    /// Converts a node-local point into parent coordinates, applying rotation around the center.
    #[must_use]
    pub fn local_to_world_point(self, point: Point) -> Point {
        let half_w = self.width * 0.5;
        let half_h = self.height * 0.5;
        let radians = self.rotation.to_radians();
        let (sin, cos) = radians.sin_cos();
        let dx = point.x - half_w;
        let dy = point.y - half_h;
        Point::new(
            self.x + half_w + dx * cos - dy * sin,
            self.y + half_h + dx * sin + dy * cos,
        )
    }

    /// Converts a parent-space point into node-local coordinates, inverting node rotation.
    #[must_use]
    pub fn world_to_local_point(self, point: Point) -> Point {
        let half_w = self.width * 0.5;
        let half_h = self.height * 0.5;
        let radians = -self.rotation.to_radians();
        let (sin, cos) = radians.sin_cos();
        let dx = point.x - self.x - half_w;
        let dy = point.y - self.y - half_h;
        Point::new(half_w + dx * cos - dy * sin, half_h + dx * sin + dy * cos)
    }
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}
