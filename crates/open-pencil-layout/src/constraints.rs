//! Constraint-based child resizing relative to a parent frame.

/// Horizontal resize constraint of a child node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HorizontalConstraint {
    /// Keep the distance from the parent's left edge.
    #[default]
    Left,
    /// Keep the distance from the parent's right edge.
    Right,
    /// Keep both edge distances and resize the child horizontally.
    LeftRight,
    /// Keep the child centered relative to the parent's horizontal center.
    Center,
    /// Scale the horizontal offset and width with the parent's width.
    Scale,
}

/// Vertical resize constraint of a child node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VerticalConstraint {
    /// Keep the distance from the parent's top edge.
    #[default]
    Top,
    /// Keep the distance from the parent's bottom edge.
    Bottom,
    /// Keep both edge distances and resize the child vertically.
    TopBottom,
    /// Keep the child centered relative to the parent's vertical center.
    Center,
    /// Scale the vertical offset and height with the parent's height.
    Scale,
}

/// A rectangle in parent-relative coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ConstraintRect {
    /// Horizontal position of the rectangle's leading edge.
    pub x: f32,
    /// Vertical position of the rectangle's leading edge.
    pub y: f32,
    /// Rectangle width.
    pub width: f32,
    /// Rectangle height.
    pub height: f32,
}

impl ConstraintRect {
    /// Creates a rectangle from position and size.
    #[must_use]
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

/// Horizontal and vertical resize constraints of a child node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Constraints {
    /// Horizontal constraint.
    pub horizontal: HorizontalConstraint,
    /// Vertical constraint.
    pub vertical: VerticalConstraint,
}

impl Constraints {
    /// Creates constraints from horizontal and vertical values.
    #[must_use]
    pub const fn new(horizontal: HorizontalConstraint, vertical: VerticalConstraint) -> Self {
        Self {
            horizontal,
            vertical,
        }
    }

    /// Resolves the child rectangle after its parent resizes.
    #[must_use]
    pub fn apply(
        self,
        child: ConstraintRect,
        old_parent: ConstraintRect,
        new_parent: ConstraintRect,
    ) -> ConstraintRect {
        let (x, width) = apply_axis(
            self.horizontal,
            child.x,
            child.width,
            old_parent.x,
            old_parent.width,
            new_parent.x,
            new_parent.width,
        );
        let (y, height) = apply_axis(
            self.vertical,
            child.y,
            child.height,
            old_parent.y,
            old_parent.height,
            new_parent.y,
            new_parent.height,
        );
        ConstraintRect {
            x,
            y,
            width,
            height,
        }
    }
}

trait ConstraintAxis {
    fn apply(
        self,
        child_pos: f32,
        child_size: f32,
        old_parent_start: f32,
        old_parent_size: f32,
        new_parent_start: f32,
        new_parent_size: f32,
    ) -> (f32, f32);
}

impl ConstraintAxis for HorizontalConstraint {
    fn apply(
        self,
        child_pos: f32,
        child_size: f32,
        old_parent_start: f32,
        old_parent_size: f32,
        new_parent_start: f32,
        new_parent_size: f32,
    ) -> (f32, f32) {
        let start_offset = child_pos - old_parent_start;
        let old_parent_end = old_parent_start + old_parent_size;
        let new_parent_end = new_parent_start + new_parent_size;
        match self {
            Self::Left => (new_parent_start + start_offset, child_size),
            Self::Right => {
                let end_offset = old_parent_end - (child_pos + child_size);
                (new_parent_end - end_offset - child_size, child_size)
            }
            Self::LeftRight => (
                new_parent_start + start_offset,
                (child_size + (new_parent_size - old_parent_size)).max(0.0),
            ),
            Self::Center => {
                let center_offset =
                    child_pos + child_size / 2.0 - (old_parent_start + old_parent_size / 2.0);
                (
                    new_parent_start + new_parent_size / 2.0 + center_offset - child_size / 2.0,
                    child_size,
                )
            }
            Self::Scale => scale_axis(
                start_offset,
                child_size,
                old_parent_start,
                old_parent_size,
                new_parent_start,
                new_parent_size,
            ),
        }
    }
}

impl ConstraintAxis for VerticalConstraint {
    fn apply(
        self,
        child_pos: f32,
        child_size: f32,
        old_parent_start: f32,
        old_parent_size: f32,
        new_parent_start: f32,
        new_parent_size: f32,
    ) -> (f32, f32) {
        let start_offset = child_pos - old_parent_start;
        let old_parent_end = old_parent_start + old_parent_size;
        let new_parent_end = new_parent_start + new_parent_size;
        match self {
            Self::Top => (new_parent_start + start_offset, child_size),
            Self::Bottom => {
                let end_offset = old_parent_end - (child_pos + child_size);
                (new_parent_end - end_offset - child_size, child_size)
            }
            Self::TopBottom => (
                new_parent_start + start_offset,
                (child_size + (new_parent_size - old_parent_size)).max(0.0),
            ),
            Self::Center => {
                let center_offset =
                    child_pos + child_size / 2.0 - (old_parent_start + old_parent_size / 2.0);
                (
                    new_parent_start + new_parent_size / 2.0 + center_offset - child_size / 2.0,
                    child_size,
                )
            }
            Self::Scale => scale_axis(
                start_offset,
                child_size,
                old_parent_start,
                old_parent_size,
                new_parent_start,
                new_parent_size,
            ),
        }
    }
}

fn apply_axis<C: ConstraintAxis>(
    constraint: C,
    child_pos: f32,
    child_size: f32,
    old_parent_start: f32,
    old_parent_size: f32,
    new_parent_start: f32,
    new_parent_size: f32,
) -> (f32, f32) {
    constraint.apply(
        child_pos,
        child_size,
        old_parent_start,
        old_parent_size,
        new_parent_start,
        new_parent_size,
    )
}

fn scale_axis(
    start_offset: f32,
    child_size: f32,
    _old_parent_start: f32,
    old_parent_size: f32,
    new_parent_start: f32,
    new_parent_size: f32,
) -> (f32, f32) {
    if old_parent_size <= 0.0 || !old_parent_size.is_finite() {
        return (new_parent_start + start_offset, child_size);
    }
    let scale = new_parent_size / old_parent_size;
    (new_parent_start + start_offset * scale, child_size * scale)
}
