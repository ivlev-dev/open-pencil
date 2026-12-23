use open_pencil_graph::{Point, Rect, Transform};

pub const ROTATE_HANDLE_OFFSET_PX: f32 = 22.0;
pub const HANDLE_HIT_RADIUS_PX: f32 = 10.0;
pub const ROTATE_HANDLE_HIT_RADIUS_PX: f32 = 11.0;
pub const MIN_RESIZE_SIZE: f32 = 1.0;
pub const ROTATION_SNAP_DEGREES: f32 = 15.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResizeHandle {
    NorthWest,
    North,
    NorthEast,
    East,
    SouthEast,
    South,
    SouthWest,
    West,
}

impl ResizeHandle {
    pub const ALL: [Self; 8] = [
        Self::NorthWest,
        Self::North,
        Self::NorthEast,
        Self::East,
        Self::SouthEast,
        Self::South,
        Self::SouthWest,
        Self::West,
    ];

    pub const fn direction(self) -> (f32, f32) {
        match self {
            Self::NorthWest => (-1.0, -1.0),
            Self::North => (0.0, -1.0),
            Self::NorthEast => (1.0, -1.0),
            Self::East => (1.0, 0.0),
            Self::SouthEast => (1.0, 1.0),
            Self::South => (0.0, 1.0),
            Self::SouthWest => (-1.0, 1.0),
            Self::West => (-1.0, 0.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionHandle {
    Resize(ResizeHandle),
    Rotate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResizeCursor {
    Nwse,
    Nesw,
    Ns,
    Ew,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ParentOffset {
    pub x: f32,
    pub y: f32,
    pub rotation: f32,
}

fn rotate_xy(x: f32, y: f32, degrees: f32) -> Point {
    let radians = degrees.to_radians();
    let (sin, cos) = radians.sin_cos();
    Point::new(x * cos - y * sin, x * sin + y * cos)
}

fn distance_squared(a: Point, b: Point) -> f32 {
    let dx = a.x - b.x;
    let dy = a.y - b.y;
    dx * dx + dy * dy
}

pub fn handle_center(rect: Rect, rotation: f32, handle: ResizeHandle) -> Point {
    let (hx, hy) = handle.direction();
    let local = Point::new(hx * rect.width / 2.0, hy * rect.height / 2.0);
    let offset = rotate_xy(local.x, local.y, rotation);
    Point::new(
        rect.x + rect.width / 2.0 + offset.x,
        rect.y + rect.height / 2.0 + offset.y,
    )
}

pub fn rotate_handle_center(rect: Rect, rotation: f32) -> Point {
    let local = Point::new(0.0, -rect.height / 2.0 - ROTATE_HANDLE_OFFSET_PX);
    let offset = rotate_xy(local.x, local.y, rotation);
    Point::new(
        rect.x + rect.width / 2.0 + offset.x,
        rect.y + rect.height / 2.0 + offset.y,
    )
}

pub fn hit_test_handle(rect: Rect, rotation: f32, pointer: Point) -> Option<SelectionHandle> {
    let handle_radius_squared = HANDLE_HIT_RADIUS_PX * HANDLE_HIT_RADIUS_PX;
    let rotate_radius_squared = ROTATE_HANDLE_HIT_RADIUS_PX * ROTATE_HANDLE_HIT_RADIUS_PX;
    let mut best: Option<(f32, SelectionHandle)> = None;
    for handle in ResizeHandle::ALL {
        let center = handle_center(rect, rotation, handle);
        let distance = distance_squared(center, pointer);
        if distance <= handle_radius_squared && best.is_none_or(|(current, _)| distance < current) {
            best = Some((distance, SelectionHandle::Resize(handle)));
        }
    }
    let rotate_center = rotate_handle_center(rect, rotation);
    let distance = distance_squared(rotate_center, pointer);
    if distance <= rotate_radius_squared && best.is_none_or(|(current, _)| distance < current) {
        best = Some((distance, SelectionHandle::Rotate));
    }
    best.map(|(_, handle)| handle)
}

pub fn resize_transform(start: Transform, handle: ResizeHandle, delta: Point) -> Transform {
    let local_delta = rotate_xy(delta.x, delta.y, -start.rotation);
    let (hx, hy) = handle.direction();
    let width = if hx == 0.0 {
        start.width
    } else {
        (start.width + hx * local_delta.x).max(start.width.min(MIN_RESIZE_SIZE))
    };
    let height = if hy == 0.0 {
        start.height
    } else {
        (start.height + hy * local_delta.y).max(start.height.min(MIN_RESIZE_SIZE))
    };
    let center_shift_local = Point::new(
        hx * (width - start.width) / 2.0,
        hy * (height - start.height) / 2.0,
    );
    let center_shift = rotate_xy(center_shift_local.x, center_shift_local.y, start.rotation);
    let center_x = start.x + start.width / 2.0 + center_shift.x;
    let center_y = start.y + start.height / 2.0 + center_shift.y;
    Transform {
        x: center_x - width / 2.0,
        y: center_y - height / 2.0,
        width,
        height,
        rotation: start.rotation,
    }
}

pub fn normalize_degrees(degrees: f32) -> f32 {
    if !degrees.is_finite() {
        return 0.0;
    }
    let normalized = (degrees + 180.0).rem_euclid(360.0) - 180.0;
    if normalized <= -180.0 {
        180.0
    } else if normalized == 0.0 {
        0.0
    } else {
        normalized
    }
}

pub fn rotation_for_pointer_delta(
    center: Point,
    start_pointer: Point,
    pointer: Point,
    start_rotation: f32,
    snap: bool,
) -> Option<f32> {
    let start_dx = start_pointer.x - center.x;
    let start_dy = start_pointer.y - center.y;
    let dx = pointer.x - center.x;
    let dy = pointer.y - center.y;
    if (start_dx.abs() <= f32::EPSILON && start_dy.abs() <= f32::EPSILON)
        || (dx.abs() <= f32::EPSILON && dy.abs() <= f32::EPSILON)
    {
        return None;
    }
    let start_angle = start_dy.atan2(start_dx).to_degrees();
    let angle = dy.atan2(dx).to_degrees();
    let delta = normalize_degrees(angle - start_angle);
    if delta.abs() <= f32::EPSILON {
        return Some(start_rotation);
    }
    let raw = start_rotation + delta;
    let normalized = normalize_degrees(raw);
    let value = if snap {
        (normalized / ROTATION_SNAP_DEGREES).round() * ROTATION_SNAP_DEGREES
    } else {
        normalized
    };
    Some(normalize_degrees(value))
}

pub fn rotate_transform(
    start: Transform,
    center: Point,
    start_pointer: Point,
    pointer: Point,
    snap: bool,
) -> Transform {
    match rotation_for_pointer_delta(center, start_pointer, pointer, start.rotation, snap) {
        Some(rotation) => start.with_rotation(rotation),
        None => start,
    }
}

pub fn rotation_delta_degrees(from: f32, to: f32) -> f32 {
    normalize_degrees(to - from)
}

pub fn resize_cursor(handle: ResizeHandle, rotation: f32) -> ResizeCursor {
    let (hx, hy) = handle.direction();
    let direction = rotate_xy(hx, hy, rotation);
    let angle = direction
        .y
        .atan2(direction.x)
        .to_degrees()
        .rem_euclid(180.0);
    if angle < 22.5 || angle >= 157.5 {
        ResizeCursor::Ew
    } else if angle < 67.5 {
        ResizeCursor::Nwse
    } else if angle < 112.5 {
        ResizeCursor::Ns
    } else {
        ResizeCursor::Nesw
    }
}

pub fn absolute_to_local(absolute: Transform, parent: ParentOffset) -> Transform {
    Transform {
        x: absolute.x - parent.x,
        y: absolute.y - parent.y,
        width: absolute.width,
        height: absolute.height,
        rotation: absolute.rotation - parent.rotation,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handle_centers_follow_rotation() {
        let rect = Rect::new(100.0, 100.0, 120.0, 80.0);
        let center = Point::new(160.0, 140.0);
        let nw = handle_center(rect, 0.0, ResizeHandle::NorthWest);
        assert_eq!(nw, Point::new(100.0, 100.0));
        let se_rotated = handle_center(rect, 90.0, ResizeHandle::SouthEast);
        assert!((se_rotated.x - 120.0).abs() < 0.01);
        assert!((se_rotated.y - 200.0).abs() < 0.01);
        let rotate = rotate_handle_center(rect, 0.0);
        assert!((rotate.x - center.x).abs() < 0.01);
        assert!((rotate.y - (center.y - 40.0 - ROTATE_HANDLE_OFFSET_PX)).abs() < 0.01);
    }

    #[test]
    fn hit_test_distinguishes_handles_and_misses_outside_zone() {
        let rect = Rect::new(100.0, 100.0, 120.0, 80.0);
        assert_eq!(
            hit_test_handle(rect, 0.0, Point::new(220.0, 180.0)),
            Some(SelectionHandle::Resize(ResizeHandle::SouthEast))
        );
        assert_eq!(
            hit_test_handle(rect, 0.0, Point::new(160.0, 78.0)),
            Some(SelectionHandle::Rotate)
        );
        assert_eq!(hit_test_handle(rect, 0.0, Point::new(160.0, 140.0)), None);
    }

    #[test]
    fn resize_keeps_opposite_corner_fixed_when_rotated() {
        let start = Transform::new(100.0, 100.0, 120.0, 80.0).with_rotation(90.0);
        let next = resize_transform(start, ResizeHandle::SouthEast, Point::new(0.0, 20.0));
        assert!((next.x - 90.0).abs() < 0.01);
        assert!((next.y - 110.0).abs() < 0.01);
        assert!((next.width - 140.0).abs() < 0.01);
        assert!((next.height - 80.0).abs() < 0.01);
        assert!((next.rotation - 90.0).abs() < 0.01);
    }

    #[test]
    fn resize_clamps_to_minimum_without_jumping_small_nodes() {
        let start = Transform::new(100.0, 100.0, 20.0, 20.0);
        let next = resize_transform(start, ResizeHandle::NorthWest, Point::new(200.0, 200.0));
        assert!((next.width - MIN_RESIZE_SIZE).abs() < 0.01);
        assert!((next.height - MIN_RESIZE_SIZE).abs() < 0.01);
        let line = Transform::new(10.0, 10.0, 100.0, 0.0);
        let unchanged = resize_transform(line, ResizeHandle::SouthEast, Point::new(0.0, 0.0));
        assert_eq!(unchanged.height, 0.0);
    }

    #[test]
    fn rotation_normalizes_and_snaps() {
        let center = Point::new(0.0, 0.0);
        let top = Point::new(0.0, -10.0);
        let right = Point::new(10.0, 0.0);
        assert!(
            (rotation_for_pointer_delta(center, top, right, 0.0, false).unwrap() - 90.0).abs()
                < 0.01
        );
        assert!(
            (rotation_for_pointer_delta(center, top, right, 0.0, true).unwrap() - 90.0).abs()
                < 0.01
        );
        assert_eq!(normalize_degrees(270.0), -90.0);
        assert_eq!(normalize_degrees(-180.0), 180.0);
        assert_eq!(
            rotation_for_pointer_delta(center, top, top, 270.0, false),
            Some(270.0)
        );
        let snapped =
            rotation_for_pointer_delta(center, top, Point::new(10.0, -10.0), 0.0, true).unwrap();
        assert!((snapped / 15.0 - (snapped / 15.0).round()).abs() < 0.01);
    }

    #[test]
    fn cursor_switches_orientation_with_rotation() {
        assert_eq!(
            resize_cursor(ResizeHandle::SouthEast, 0.0),
            ResizeCursor::Nwse
        );
        assert_eq!(
            resize_cursor(ResizeHandle::NorthEast, 0.0),
            ResizeCursor::Nesw
        );
        assert_eq!(resize_cursor(ResizeHandle::East, 0.0), ResizeCursor::Ew);
        assert_eq!(resize_cursor(ResizeHandle::North, 0.0), ResizeCursor::Ns);
        assert_eq!(resize_cursor(ResizeHandle::East, 90.0), ResizeCursor::Ns);
    }
}
