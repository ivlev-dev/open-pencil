//! Vector networks: vertices, segments, SVG path conversion, editing, and hit testing.

use std::f64::consts::PI;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    DataValue, Document, DocumentError, NodeField, NodeId, NodeKind, Point, Rect, Transaction,
};

/// Maximum number of vertices accepted in one vector network.
pub const MAX_VECTOR_VERTICES: usize = 10_000;
/// Maximum number of segments accepted in one vector network.
pub const MAX_VECTOR_SEGMENTS: usize = 20_000;
/// Maximum accepted SVG path data length in bytes.
pub const MAX_VECTOR_PATH_BYTES: usize = 4 * 1024 * 1024;
/// Plugin data key storing node-local SVG path data.
pub const SVG_PATH_PLUGIN_KEY: &str = "svg.path";

/// Errors produced by vector network validation, parsing, and editing.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum VectorError {
    /// SVG path data could not be parsed.
    #[error("invalid SVG path data")]
    InvalidPath,
    /// SVG path data exceeded the byte limit.
    #[error("SVG path data exceeds {MAX_VECTOR_PATH_BYTES} bytes")]
    PathTooLong,
    /// The network has too many vertices.
    #[error("vector network exceeds {MAX_VECTOR_VERTICES} vertices")]
    TooManyVertices,
    /// The network has too many segments.
    #[error("vector network exceeds {MAX_VECTOR_SEGMENTS} segments")]
    TooManySegments,
    /// A vertex has non-finite coordinates or handles.
    #[error("vertex {index} has non-finite coordinates")]
    NonFiniteVertex {
        /// Index of the invalid vertex.
        index: usize,
    },
    /// A segment has non-finite control points.
    #[error("segment {index} has non-finite control points")]
    NonFiniteSegment {
        /// Index of the invalid segment.
        index: usize,
    },
    /// A segment references a vertex outside the network.
    #[error("segment {index} references vertex {vertex} out of range {count}")]
    VertexOutOfRange {
        /// Index of the invalid segment.
        index: usize,
        /// Referenced vertex index.
        vertex: usize,
        /// Number of vertices in the network.
        count: usize,
    },
    /// A segment starts and ends at the same vertex.
    #[error("segment {index} connects vertex {vertex} to itself")]
    SelfLoop {
        /// Index of the invalid segment.
        index: usize,
        /// The repeated vertex index.
        vertex: usize,
    },
    /// A vertex index does not exist.
    #[error("vertex {0} does not exist")]
    VertexNotFound(usize),
    /// A segment index does not exist.
    #[error("segment {0} does not exist")]
    SegmentNotFound(usize),
}

/// How a vertex's incoming and outgoing handles relate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VertexType {
    /// Handles move independently.
    #[default]
    Corner,
    /// Handles stay collinear while lengths may differ.
    Smooth,
    /// Handles are opposite and equal in length.
    Mirrored,
}

/// A vertex in a vector network, with optional relative control handles.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct VectorVertex {
    /// Optional stable vertex identifier.
    #[serde(default)]
    pub id: Option<u32>,
    /// Horizontal position in node-local coordinates.
    pub x: f32,
    /// Vertical position in node-local coordinates.
    pub y: f32,
    /// Incoming handle offset relative to the vertex.
    #[serde(default)]
    pub handle_in: Option<Point>,
    /// Outgoing handle offset relative to the vertex.
    #[serde(default)]
    pub handle_out: Option<Point>,
    /// Handle relationship of the vertex.
    #[serde(default)]
    pub vertex_type: VertexType,
}

impl Default for VectorVertex {
    fn default() -> Self {
        Self {
            id: None,
            x: 0.0,
            y: 0.0,
            handle_in: None,
            handle_out: None,
            vertex_type: VertexType::Corner,
        }
    }
}

impl VectorVertex {
    /// Creates a corner vertex at the given position.
    #[must_use]
    pub const fn new(x: f32, y: f32) -> Self {
        Self {
            id: None,
            x,
            y,
            handle_in: None,
            handle_out: None,
            vertex_type: VertexType::Corner,
        }
    }

    /// Returns the vertex position as a point.
    #[must_use]
    pub const fn point(self) -> Point {
        Point::new(self.x, self.y)
    }

    /// Returns whether coordinates and handles are finite.
    #[must_use]
    pub fn is_finite(self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.handle_in.is_none_or(Point::is_finite)
            && self.handle_out.is_none_or(Point::is_finite)
    }
}

/// Control geometry of a vector segment.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum VectorSegmentControls {
    /// A straight line between the endpoints.
    #[default]
    Line,
    /// A quadratic Bézier with one control point.
    Quadratic {
        /// Control point in node-local coordinates.
        control: Point,
    },
    /// A cubic Bézier with two control points.
    Cubic {
        /// First control point in node-local coordinates.
        control1: Point,
        /// Second control point in node-local coordinates.
        control2: Point,
    },
}

impl VectorSegmentControls {
    /// Returns whether all control points are finite.
    #[must_use]
    pub fn is_finite(self) -> bool {
        match self {
            Self::Line => true,
            Self::Quadratic { control } => control.is_finite(),
            Self::Cubic { control1, control2 } => control1.is_finite() && control2.is_finite(),
        }
    }

    /// Returns the target kind of these controls.
    #[must_use]
    pub const fn kind(self) -> SegmentKind {
        match self {
            Self::Line => SegmentKind::Line,
            Self::Quadratic { .. } => SegmentKind::Quadratic,
            Self::Cubic { .. } => SegmentKind::Cubic,
        }
    }
}

/// Segment representation target used when converting geometry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SegmentKind {
    /// Straight line.
    Line,
    /// Quadratic Bézier.
    Quadratic,
    /// Cubic Bézier.
    Cubic,
}

/// A directed segment connecting two vertices.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct VectorSegment {
    /// Start vertex index.
    pub start: usize,
    /// End vertex index.
    pub end: usize,
    /// Segment control geometry.
    #[serde(default)]
    pub controls: VectorSegmentControls,
}

impl VectorSegment {
    /// Creates a line segment between two vertex indices.
    #[must_use]
    pub const fn line(start: usize, end: usize) -> Self {
        Self {
            start,
            end,
            controls: VectorSegmentControls::Line,
        }
    }

    /// Creates a segment with explicit controls.
    #[must_use]
    pub const fn new(start: usize, end: usize, controls: VectorSegmentControls) -> Self {
        Self {
            start,
            end,
            controls,
        }
    }
}

/// A vector network made of vertices and connecting segments.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct VectorNetwork {
    /// Network vertices.
    #[serde(default)]
    pub vertices: Vec<VectorVertex>,
    /// Directed connecting segments.
    #[serde(default)]
    pub segments: Vec<VectorSegment>,
}

/// A traversal command derived from a vector network.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VectorPathCommand {
    /// Starts a new subpath.
    Move {
        /// X coordinate.
        x: f32,
        /// Y coordinate.
        y: f32,
    },
    /// Straight line to a point.
    Line {
        /// X coordinate.
        x: f32,
        /// Y coordinate.
        y: f32,
    },
    /// Cubic Bézier curve.
    Cubic {
        /// First control x.
        x1: f32,
        /// First control y.
        y1: f32,
        /// Second control x.
        x2: f32,
        /// Second control y.
        y2: f32,
        /// End x.
        x: f32,
        /// End y.
        y: f32,
    },
    /// Closes the current subpath.
    Close,
}

/// Kind of vector element returned by a hit test.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VectorHitKind {
    /// A vertex anchor.
    Vertex(usize),
    /// An incoming handle.
    HandleIn(usize),
    /// An outgoing handle.
    HandleOut(usize),
    /// A segment curve.
    Segment(usize),
}

/// Result of hit testing a vector network.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VectorHit {
    /// The hit element.
    pub kind: VectorHitKind,
    /// Closest point on the element.
    pub point: Point,
    /// Distance from the queried point.
    pub distance: f32,
    /// Curve parameter for segment hits.
    pub parameter: Option<f32>,
}

/// Closest point on one segment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VectorSegmentHit {
    /// Segment index.
    pub segment: usize,
    /// Curve parameter in `0.0..=1.0`.
    pub t: f32,
    /// Closest point on the segment.
    pub point: Point,
    /// Distance from the queried point.
    pub distance: f32,
}

impl VectorNetwork {
    /// Creates an empty vector network.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            vertices: Vec::new(),
            segments: Vec::new(),
        }
    }

    /// Returns whether the network has no vertices.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.vertices.is_empty()
    }

    /// Returns the number of vertices.
    #[must_use]
    pub fn vertex_count(&self) -> usize {
        self.vertices.len()
    }

    /// Returns the number of segments.
    #[must_use]
    pub fn segment_count(&self) -> usize {
        self.segments.len()
    }

    /// Validates limits, finiteness, indices, and segment connectivity.
    pub fn validate(&self) -> Result<(), VectorError> {
        if self.vertices.len() > MAX_VECTOR_VERTICES {
            return Err(VectorError::TooManyVertices);
        }
        if self.segments.len() > MAX_VECTOR_SEGMENTS {
            return Err(VectorError::TooManySegments);
        }
        for (index, vertex) in self.vertices.iter().enumerate() {
            if !vertex.is_finite() {
                return Err(VectorError::NonFiniteVertex { index });
            }
        }
        let count = self.vertices.len();
        for (index, segment) in self.segments.iter().enumerate() {
            for vertex in [segment.start, segment.end] {
                if vertex >= count {
                    return Err(VectorError::VertexOutOfRange {
                        index,
                        vertex,
                        count,
                    });
                }
            }
            if segment.start == segment.end {
                return Err(VectorError::SelfLoop {
                    index,
                    vertex: segment.start,
                });
            }
            if !segment.controls.is_finite() {
                return Err(VectorError::NonFiniteSegment { index });
            }
        }
        Ok(())
    }

    /// Returns whether the network passes validation.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.validate().is_ok()
    }

    /// Returns the bounding box of vertices and control points.
    #[must_use]
    pub fn bounds(&self) -> Option<Rect> {
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut include = |point: Point| {
            if point.is_finite() {
                min_x = min_x.min(point.x);
                min_y = min_y.min(point.y);
                max_x = max_x.max(point.x);
                max_y = max_y.max(point.y);
            }
        };
        for vertex in &self.vertices {
            include(vertex.point());
        }
        for segment in &self.segments {
            match segment.controls {
                VectorSegmentControls::Line => {}
                VectorSegmentControls::Quadratic { control } => include(control),
                VectorSegmentControls::Cubic { control1, control2 } => {
                    include(control1);
                    include(control2);
                }
            }
        }
        if min_x.is_finite() && min_y.is_finite() && max_x.is_finite() && max_y.is_finite() {
            Some(Rect::new(
                min_x,
                min_y,
                (max_x - min_x).max(0.0),
                (max_y - min_y).max(0.0),
            ))
        } else {
            None
        }
    }

    /// Appends a vertex and returns its index.
    pub fn add_vertex(&mut self, vertex: VectorVertex) -> Result<usize, VectorError> {
        if self.vertices.len() >= MAX_VECTOR_VERTICES {
            return Err(VectorError::TooManyVertices);
        }
        let index = self.vertices.len();
        if !vertex.is_finite() {
            return Err(VectorError::NonFiniteVertex { index });
        }
        self.vertices.push(vertex);
        Ok(index)
    }

    /// Removes a vertex and all segments attached to it.
    pub fn remove_vertex(&mut self, index: usize) -> Result<(), VectorError> {
        if index >= self.vertices.len() {
            return Err(VectorError::VertexNotFound(index));
        }
        self.vertices.remove(index);
        self.segments
            .retain(|segment| segment.start != index && segment.end != index);
        for segment in &mut self.segments {
            if segment.start > index {
                segment.start -= 1;
            }
            if segment.end > index {
                segment.end -= 1;
            }
        }
        self.sync_handles_from_segments();
        Ok(())
    }

    /// Moves a vertex and translates incident segment controls with it.
    pub fn move_vertex(&mut self, index: usize, point: Point) -> Result<(), VectorError> {
        if index >= self.vertices.len() {
            return Err(VectorError::VertexNotFound(index));
        }
        if !point.is_finite() {
            return Err(VectorError::NonFiniteVertex { index });
        }
        let old = self.vertices[index].point();
        let dx = point.x - old.x;
        let dy = point.y - old.y;
        {
            let vertex = &mut self.vertices[index];
            vertex.x = point.x;
            vertex.y = point.y;
        }
        for segment in &mut self.segments {
            let affects_start = segment.start == index;
            let affects_end = segment.end == index;
            match &mut segment.controls {
                VectorSegmentControls::Line => {}
                VectorSegmentControls::Quadratic { control } => {
                    if affects_start || affects_end {
                        control.x += dx;
                        control.y += dy;
                    }
                }
                VectorSegmentControls::Cubic { control1, control2 } => {
                    if affects_start {
                        control1.x += dx;
                        control1.y += dy;
                    }
                    if affects_end {
                        control2.x += dx;
                        control2.y += dy;
                    }
                }
            }
        }
        Ok(())
    }

    /// Appends a segment and returns its index.
    pub fn add_segment(&mut self, segment: VectorSegment) -> Result<usize, VectorError> {
        if self.segments.len() >= MAX_VECTOR_SEGMENTS {
            return Err(VectorError::TooManySegments);
        }
        let index = self.segments.len();
        self.validate_segment(segment, index)?;
        self.segments.push(segment);
        self.sync_handles_from_segments();
        Ok(index)
    }

    /// Removes a segment.
    pub fn remove_segment(&mut self, index: usize) -> Result<(), VectorError> {
        if index >= self.segments.len() {
            return Err(VectorError::SegmentNotFound(index));
        }
        self.segments.remove(index);
        self.sync_handles_from_segments();
        Ok(())
    }

    /// Replaces the control geometry of one segment.
    pub fn set_segment_controls(
        &mut self,
        index: usize,
        controls: VectorSegmentControls,
    ) -> Result<(), VectorError> {
        if index >= self.segments.len() {
            return Err(VectorError::SegmentNotFound(index));
        }
        if !controls.is_finite() {
            return Err(VectorError::NonFiniteSegment { index });
        }
        self.segments[index].controls = controls;
        self.sync_handles_from_segments();
        Ok(())
    }

    /// Sets vertex handles and optional handle behavior, updating incident segments.
    pub fn set_vertex_handles(
        &mut self,
        index: usize,
        handle_in: Option<Point>,
        handle_out: Option<Point>,
        vertex_type: Option<VertexType>,
    ) -> Result<(), VectorError> {
        if index >= self.vertices.len() {
            return Err(VectorError::VertexNotFound(index));
        }
        if handle_in.is_some_and(|point| !point.is_finite())
            || handle_out.is_some_and(|point| !point.is_finite())
        {
            return Err(VectorError::NonFiniteVertex { index });
        }
        let mut next_in = handle_in;
        let mut next_out = handle_out;
        let kind = vertex_type.unwrap_or(self.vertices[index].vertex_type);
        match kind {
            VertexType::Mirrored => match (next_in, next_out) {
                (Some(input), None) => next_out = Some(Point::new(-input.x, -input.y)),
                (None, Some(output)) => next_in = Some(Point::new(-output.x, -output.y)),
                _ => {}
            },
            VertexType::Smooth => match (next_in, next_out) {
                (Some(input), None) => {
                    next_out = Some(opposite_with_length(
                        input,
                        handle_length(self.vertices[index].handle_out),
                    ));
                }
                (None, Some(output)) => {
                    next_in = Some(opposite_with_length(
                        output,
                        handle_length(self.vertices[index].handle_in),
                    ));
                }
                _ => {}
            },
            VertexType::Corner => {}
        }
        {
            let vertex = &mut self.vertices[index];
            vertex.handle_in = next_in;
            vertex.handle_out = next_out;
            vertex.vertex_type = kind;
        }
        self.apply_vertex_handles_to_segments(index);
        Ok(())
    }

    /// Sets the handle behavior of a vertex and normalizes its handles.
    pub fn set_vertex_type(
        &mut self,
        index: usize,
        vertex_type: VertexType,
    ) -> Result<(), VectorError> {
        let vertex = self
            .vertices
            .get(index)
            .ok_or(VectorError::VertexNotFound(index))?;
        self.set_vertex_handles(
            index,
            vertex.handle_in,
            vertex.handle_out,
            Some(vertex_type),
        )
    }

    /// Converts one segment to a different representation.
    pub fn convert_segment(
        &mut self,
        index: usize,
        target: SegmentKind,
    ) -> Result<(), VectorError> {
        let segment = *self
            .segments
            .get(index)
            .ok_or(VectorError::SegmentNotFound(index))?;
        let start = self.vertex_point(segment.start)?;
        let end = self.vertex_point(segment.end)?;
        let controls = match target {
            SegmentKind::Line => VectorSegmentControls::Line,
            SegmentKind::Quadratic => {
                let control = match segment.controls {
                    VectorSegmentControls::Line => midpoint(start, end),
                    VectorSegmentControls::Quadratic { control } => control,
                    VectorSegmentControls::Cubic { control1, control2 } => {
                        let x = (3.0 * (control1.x + control2.x) - start.x - end.x) * 0.25;
                        let y = (3.0 * (control1.y + control2.y) - start.y - end.y) * 0.25;
                        Point::new(x, y)
                    }
                };
                VectorSegmentControls::Quadratic { control }
            }
            SegmentKind::Cubic => match segment.controls {
                VectorSegmentControls::Line => VectorSegmentControls::Cubic {
                    control1: lerp(start, end, 1.0 / 3.0),
                    control2: lerp(start, end, 2.0 / 3.0),
                },
                VectorSegmentControls::Quadratic { control } => {
                    let (x1, y1, x2, y2) = quadratic_to_cubic(start, control, end);
                    VectorSegmentControls::Cubic {
                        control1: Point::new(x1, y1),
                        control2: Point::new(x2, y2),
                    }
                }
                VectorSegmentControls::Cubic { control1, control2 } => {
                    VectorSegmentControls::Cubic { control1, control2 }
                }
            },
        };
        self.set_segment_controls(index, controls)
    }

    /// Converts every segment to the target representation.
    pub fn convert_segments(&mut self, target: SegmentKind) -> Result<(), VectorError> {
        for index in 0..self.segments.len() {
            self.convert_segment(index, target)?;
        }
        Ok(())
    }

    /// Connects the dangling end of an open path back to its start.
    pub fn close_path(&mut self) -> Result<bool, VectorError> {
        if self.segments.is_empty() || self.vertices.is_empty() {
            return Ok(false);
        }
        let start = self.segments[0].start;
        let Some(last) = self.segments.last() else {
            return Ok(false);
        };
        let end = last.end;
        if start == end {
            return Ok(false);
        }
        let exists = self.segments.iter().any(|segment| {
            (segment.start == end && segment.end == start)
                || (segment.start == start && segment.end == end)
        });
        if exists {
            return Ok(false);
        }
        self.add_segment(VectorSegment::line(end, start))?;
        Ok(true)
    }

    /// Scales vertices, handles, and control points around a pivot.
    pub fn scale(&mut self, sx: f32, sy: f32, pivot: Point) -> Result<(), VectorError> {
        if !sx.is_finite() || !sy.is_finite() || !pivot.is_finite() {
            return Err(VectorError::NonFiniteVertex { index: 0 });
        }
        for vertex in &mut self.vertices {
            vertex.x = pivot.x + (vertex.x - pivot.x) * sx;
            vertex.y = pivot.y + (vertex.y - pivot.y) * sy;
            vertex.handle_in = vertex
                .handle_in
                .map(|handle| Point::new(handle.x * sx, handle.y * sy));
            vertex.handle_out = vertex
                .handle_out
                .map(|handle| Point::new(handle.x * sx, handle.y * sy));
        }
        for segment in &mut self.segments {
            match &mut segment.controls {
                VectorSegmentControls::Line => {}
                VectorSegmentControls::Quadratic { control } => {
                    control.x = pivot.x + (control.x - pivot.x) * sx;
                    control.y = pivot.y + (control.y - pivot.y) * sy;
                }
                VectorSegmentControls::Cubic { control1, control2 } => {
                    control1.x = pivot.x + (control1.x - pivot.x) * sx;
                    control1.y = pivot.y + (control1.y - pivot.y) * sy;
                    control2.x = pivot.x + (control2.x - pivot.x) * sx;
                    control2.y = pivot.y + (control2.y - pivot.y) * sy;
                }
            }
        }
        self.validate()
    }

    /// Rotates vertices, handles, and control points clockwise by degrees around a pivot.
    pub fn rotate(&mut self, degrees: f32, pivot: Point) -> Result<(), VectorError> {
        if !degrees.is_finite() || !pivot.is_finite() {
            return Err(VectorError::NonFiniteVertex { index: 0 });
        }
        let radians = degrees.to_radians();
        let (sin, cos) = radians.sin_cos();
        let rotate = |point: Point| {
            let x = point.x - pivot.x;
            let y = point.y - pivot.y;
            Point::new(pivot.x + x * cos - y * sin, pivot.y + x * sin + y * cos)
        };
        let rotate_vector =
            |point: Point| Point::new(point.x * cos - point.y * sin, point.x * sin + point.y * cos);
        for vertex in &mut self.vertices {
            let rotated = rotate(vertex.point());
            vertex.x = rotated.x;
            vertex.y = rotated.y;
            vertex.handle_in = vertex.handle_in.map(rotate_vector);
            vertex.handle_out = vertex.handle_out.map(rotate_vector);
        }
        for segment in &mut self.segments {
            match &mut segment.controls {
                VectorSegmentControls::Line => {}
                VectorSegmentControls::Quadratic { control } => *control = rotate(*control),
                VectorSegmentControls::Cubic { control1, control2 } => {
                    *control1 = rotate(*control1);
                    *control2 = rotate(*control2);
                }
            }
        }
        self.validate()
    }

    /// Translates every vertex and control point.
    pub fn translate(&mut self, dx: f32, dy: f32) -> Result<(), VectorError> {
        if !dx.is_finite() || !dy.is_finite() {
            return Err(VectorError::NonFiniteVertex { index: 0 });
        }
        for vertex in &mut self.vertices {
            vertex.x += dx;
            vertex.y += dy;
        }
        for segment in &mut self.segments {
            match &mut segment.controls {
                VectorSegmentControls::Line => {}
                VectorSegmentControls::Quadratic { control } => {
                    control.x += dx;
                    control.y += dy;
                }
                VectorSegmentControls::Cubic { control1, control2 } => {
                    control1.x += dx;
                    control1.y += dy;
                    control2.x += dx;
                    control2.y += dy;
                }
            }
        }
        self.validate()
    }

    /// Returns the closest point on any segment to the query point.
    #[must_use]
    pub fn nearest_segment(&self, point: Point) -> Option<VectorSegmentHit> {
        if !point.is_finite() {
            return None;
        }
        let mut best: Option<VectorSegmentHit> = None;
        for index in 0..self.segments.len() {
            let Some((t, closest)) = self.closest_on_segment(index, point) else {
                continue;
            };
            let distance = distance(closest, point);
            if best.is_none_or(|current| distance < current.distance) {
                best = Some(VectorSegmentHit {
                    segment: index,
                    t,
                    point: closest,
                    distance,
                });
            }
        }
        best
    }

    /// Finds the nearest vertex, handle, or segment within tolerance.
    #[must_use]
    pub fn hit_test(&self, point: Point, tolerance: f32) -> Option<VectorHit> {
        if !point.is_finite() || !tolerance.is_finite() || tolerance < 0.0 {
            return None;
        }
        let mut best: Option<VectorHit> = None;
        let mut consider = |candidate: VectorHit| {
            if candidate.distance > tolerance {
                return;
            }
            let better = match best {
                None => true,
                Some(current) => {
                    candidate.distance < current.distance - 1.0e-6
                        || ((candidate.distance - current.distance).abs() <= 1.0e-6
                            && priority(candidate.kind) < priority(current.kind))
                }
            };
            if better {
                best = Some(candidate);
            }
        };
        for (index, vertex) in self.vertices.iter().enumerate() {
            let position = vertex.point();
            consider(VectorHit {
                kind: VectorHitKind::Vertex(index),
                point: position,
                distance: distance(position, point),
                parameter: None,
            });
            if let Some(handle) = vertex.handle_out {
                let handle_point = add(position, handle);
                consider(VectorHit {
                    kind: VectorHitKind::HandleOut(index),
                    point: handle_point,
                    distance: distance(handle_point, point),
                    parameter: None,
                });
            }
            if let Some(handle) = vertex.handle_in {
                let handle_point = add(position, handle);
                consider(VectorHit {
                    kind: VectorHitKind::HandleIn(index),
                    point: handle_point,
                    distance: distance(handle_point, point),
                    parameter: None,
                });
            }
        }
        if let Some(hit) = self.nearest_segment(point)
            && hit.distance <= tolerance
        {
            consider(VectorHit {
                kind: VectorHitKind::Segment(hit.segment),
                point: hit.point,
                distance: hit.distance,
                parameter: Some(hit.t),
            });
        }
        best
    }

    /// Flattens curves into polylines, one per subpath.
    #[must_use]
    pub fn flatten(&self, tolerance: f32) -> Vec<Vec<Point>> {
        let tolerance = if tolerance.is_finite() && tolerance > 0.0 {
            tolerance
        } else {
            0.25
        };
        let mut polylines: Vec<Vec<Point>> = Vec::new();
        let mut active: Option<Vec<Point>> = None;
        for command in self.to_path_commands() {
            match command {
                VectorPathCommand::Move { x, y } => {
                    if let Some(polyline) = active.take() {
                        polylines.push(polyline);
                    }
                    active = Some(vec![Point::new(x, y)]);
                }
                VectorPathCommand::Line { x, y } => {
                    if let Some(polyline) = active.as_mut() {
                        polyline.push(Point::new(x, y));
                    }
                }
                VectorPathCommand::Cubic {
                    x1,
                    y1,
                    x2,
                    y2,
                    x,
                    y,
                } => {
                    if let Some(polyline) = active.as_mut() {
                        push_cubic_samples(
                            polyline,
                            polyline.last().copied().unwrap_or(Point::ZERO),
                            Point::new(x1, y1),
                            Point::new(x2, y2),
                            Point::new(x, y),
                            tolerance,
                        );
                    }
                }
                VectorPathCommand::Close => {
                    if let Some(polyline) = active.take() {
                        polylines.push(polyline);
                    }
                }
            }
        }
        if let Some(polyline) = active {
            polylines.push(polyline);
        }
        polylines
    }

    /// Converts the network into normalized path traversal commands.
    #[must_use]
    pub fn to_path_commands(&self) -> Vec<VectorPathCommand> {
        let mut remaining: Vec<usize> = (0..self.segments.len()).collect();
        let mut commands = Vec::new();
        while !remaining.is_empty() {
            let start_segment = self.pick_start_segment(&remaining);
            let Some(start_segment) = start_segment else {
                break;
            };
            let start_vertex = self.segments[start_segment].start;
            let Some(start_point) = self.vertex_point_or_zero(start_vertex) else {
                break;
            };
            commands.push(VectorPathCommand::Move {
                x: start_point.x,
                y: start_point.y,
            });
            let mut current = start_vertex;
            while let Some(position) = remaining
                .iter()
                .position(|index| self.segments[*index].start == current)
            {
                let segment_index = remaining.remove(position);
                let segment = self.segments[segment_index];
                current = segment.end;
                if current == start_vertex {
                    if !matches!(segment.controls, VectorSegmentControls::Line) {
                        self.push_segment_command(&mut commands, segment);
                    }
                    commands.push(VectorPathCommand::Close);
                    break;
                }
                self.push_segment_command(&mut commands, segment);
            }
        }
        commands
    }

    /// Writes the network as SVG path data using line and cubic commands.
    #[must_use]
    pub fn to_svg_path(&self) -> String {
        let mut output = String::new();
        for command in self.to_path_commands() {
            if !output.is_empty() {
                output.push(' ');
            }
            match command {
                VectorPathCommand::Move { x, y } => {
                    let _ = write!(output, "M {} {}", format_number(x), format_number(y));
                }
                VectorPathCommand::Line { x, y } => {
                    let _ = write!(output, "L {} {}", format_number(x), format_number(y));
                }
                VectorPathCommand::Cubic {
                    x1,
                    y1,
                    x2,
                    y2,
                    x,
                    y,
                } => {
                    let _ = write!(
                        output,
                        "C {} {} {} {} {} {}",
                        format_number(x1),
                        format_number(y1),
                        format_number(x2),
                        format_number(y2),
                        format_number(x),
                        format_number(y)
                    );
                }
                VectorPathCommand::Close => output.push('Z'),
            }
        }
        output
    }

    /// Parses SVG path data into a vector network, approximating arcs with cubics.
    pub fn from_svg_path(data: &str) -> Result<Self, VectorError> {
        if data.len() > MAX_VECTOR_PATH_BYTES {
            return Err(VectorError::PathTooLong);
        }
        let mut parser = PathParser::new(data);
        let mut builder = NetworkBuilder::default();
        parser.parse(&mut builder)?;
        builder.network.validate()?;
        Ok(builder.network)
    }

    fn validate_segment(&self, segment: VectorSegment, index: usize) -> Result<(), VectorError> {
        let count = self.vertices.len();
        for vertex in [segment.start, segment.end] {
            if vertex >= count {
                return Err(VectorError::VertexOutOfRange {
                    index,
                    vertex,
                    count,
                });
            }
        }
        if segment.start == segment.end {
            return Err(VectorError::SelfLoop {
                index,
                vertex: segment.start,
            });
        }
        if !segment.controls.is_finite() {
            return Err(VectorError::NonFiniteSegment { index });
        }
        Ok(())
    }

    fn vertex_point(&self, index: usize) -> Result<Point, VectorError> {
        self.vertices
            .get(index)
            .map(|vertex| vertex.point())
            .ok_or(VectorError::VertexNotFound(index))
    }

    fn vertex_point_or_zero(&self, index: usize) -> Option<Point> {
        self.vertices.get(index).map(|vertex| vertex.point())
    }

    fn pick_start_segment(&self, remaining: &[usize]) -> Option<usize> {
        for &index in remaining {
            let start = self.segments[index].start;
            let has_incoming = remaining
                .iter()
                .any(|other| self.segments[*other].end == start);
            if !has_incoming {
                return Some(index);
            }
        }
        remaining.first().copied()
    }

    fn push_segment_command(&self, commands: &mut Vec<VectorPathCommand>, segment: VectorSegment) {
        let Some(start) = self.vertex_point_or_zero(segment.start) else {
            return;
        };
        let Some(end) = self.vertex_point_or_zero(segment.end) else {
            return;
        };
        match segment.controls {
            VectorSegmentControls::Line => {
                commands.push(VectorPathCommand::Line { x: end.x, y: end.y });
            }
            VectorSegmentControls::Quadratic { control } => {
                let (x1, y1, x2, y2) = quadratic_to_cubic(start, control, end);
                commands.push(VectorPathCommand::Cubic {
                    x1,
                    y1,
                    x2,
                    y2,
                    x: end.x,
                    y: end.y,
                });
            }
            VectorSegmentControls::Cubic { control1, control2 } => {
                commands.push(VectorPathCommand::Cubic {
                    x1: control1.x,
                    y1: control1.y,
                    x2: control2.x,
                    y2: control2.y,
                    x: end.x,
                    y: end.y,
                });
            }
        }
    }

    fn sync_handles_from_segments(&mut self) {
        let count = self.vertices.len();
        let mut incoming: Vec<Option<Point>> = vec![None; count];
        let mut outgoing: Vec<Option<Point>> = vec![None; count];
        for segment in &self.segments {
            let Some(start) = self.vertex_point_or_zero(segment.start) else {
                continue;
            };
            let Some(end) = self.vertex_point_or_zero(segment.end) else {
                continue;
            };
            match segment.controls {
                VectorSegmentControls::Line => {}
                VectorSegmentControls::Quadratic { control } => {
                    if outgoing[segment.start].is_none() {
                        outgoing[segment.start] = Some(subtract(control, start));
                    }
                    if incoming[segment.end].is_none() {
                        incoming[segment.end] = Some(subtract(control, end));
                    }
                }
                VectorSegmentControls::Cubic { control1, control2 } => {
                    if outgoing[segment.start].is_none() {
                        outgoing[segment.start] = Some(subtract(control1, start));
                    }
                    if incoming[segment.end].is_none() {
                        incoming[segment.end] = Some(subtract(control2, end));
                    }
                }
            }
        }
        for (index, vertex) in self.vertices.iter_mut().enumerate() {
            vertex.handle_in = incoming[index];
            vertex.handle_out = outgoing[index];
        }
    }

    fn apply_vertex_handles_to_segments(&mut self, vertex_index: usize) {
        let Some(vertex) = self.vertices.get(vertex_index).copied() else {
            return;
        };
        let position = vertex.point();
        for segment in &mut self.segments {
            let start_here = segment.start == vertex_index;
            let end_here = segment.end == vertex_index;
            if !start_here && !end_here {
                continue;
            }
            match segment.controls {
                VectorSegmentControls::Line => {
                    let needs_curve = (start_here && vertex.handle_out.is_some())
                        || (end_here && vertex.handle_in.is_some());
                    if !needs_curve {
                        continue;
                    }
                    let Some(start) = self.vertices.get(segment.start).map(|v| v.point()) else {
                        continue;
                    };
                    let Some(end) = self.vertices.get(segment.end).map(|v| v.point()) else {
                        continue;
                    };
                    let control1 = self
                        .vertices
                        .get(segment.start)
                        .and_then(|v| v.handle_out)
                        .map_or_else(|| lerp(start, end, 1.0 / 3.0), |h| add(start, h));
                    let control2 = self
                        .vertices
                        .get(segment.end)
                        .and_then(|v| v.handle_in)
                        .map_or_else(|| lerp(start, end, 2.0 / 3.0), |h| add(end, h));
                    segment.controls = VectorSegmentControls::Cubic { control1, control2 };
                }
                VectorSegmentControls::Quadratic { control } => {
                    let Some(start) = self.vertices.get(segment.start).map(|v| v.point()) else {
                        continue;
                    };
                    let Some(end) = self.vertices.get(segment.end).map(|v| v.point()) else {
                        continue;
                    };
                    let (x1, y1, x2, y2) = quadratic_to_cubic(start, control, end);
                    let mut control1 = Point::new(x1, y1);
                    let mut control2 = Point::new(x2, y2);
                    if start_here && let Some(handle) = vertex.handle_out {
                        control1 = add(position, handle);
                    }
                    if end_here && let Some(handle) = vertex.handle_in {
                        control2 = add(position, handle);
                    }
                    segment.controls = VectorSegmentControls::Cubic { control1, control2 };
                }
                VectorSegmentControls::Cubic {
                    mut control1,
                    mut control2,
                } => {
                    if start_here {
                        control1 = vertex
                            .handle_out
                            .map_or(position, |handle| add(position, handle));
                    }
                    if end_here {
                        control2 = vertex
                            .handle_in
                            .map_or(position, |handle| add(position, handle));
                    }
                    segment.controls = VectorSegmentControls::Cubic { control1, control2 };
                }
            }
        }
    }

    fn closest_on_segment(&self, index: usize, point: Point) -> Option<(f32, Point)> {
        let segment = self.segments.get(index)?;
        let start = self.vertex_point_or_zero(segment.start)?;
        let end = self.vertex_point_or_zero(segment.end)?;
        match segment.controls {
            VectorSegmentControls::Line => Some(closest_on_line(start, end, point)),
            VectorSegmentControls::Quadratic { control } => {
                let evaluate = |t: f32| {
                    let mt = 1.0 - t;
                    Point::new(
                        mt * mt * start.x + 2.0 * mt * t * control.x + t * t * end.x,
                        mt * mt * start.y + 2.0 * mt * t * control.y + t * t * end.y,
                    )
                };
                Some(closest_on_curve(evaluate, point))
            }
            VectorSegmentControls::Cubic { control1, control2 } => {
                let evaluate = |t: f32| cubic_point(start, control1, control2, end, t);
                Some(closest_on_curve(evaluate, point))
            }
        }
    }
}

impl Transaction<'_> {
    /// Sets or clears a vector network on a vector node and syncs `svg.path` plugin data.
    pub fn set_vector_network(
        &mut self,
        id: NodeId,
        network: Option<VectorNetwork>,
    ) -> Result<(), DocumentError> {
        let kind = self.node(id)?.kind;
        if kind != NodeKind::Vector {
            return Err(DocumentError::UnsupportedForKind {
                node: id,
                kind,
                operation: "vector network",
            });
        }
        if let Some(network) = &network {
            network
                .validate()
                .map_err(|error| DocumentError::InvalidValue {
                    field: "vector_network",
                    reason: error.to_string(),
                })?;
        }
        let before_network = self.node(id)?.vector_network.clone();
        if before_network == network {
            return Ok(());
        }
        let before_plugin = self.node(id)?.plugin_data.clone();
        let mut after_plugin = before_plugin.clone();
        match &network {
            Some(network) => {
                after_plugin.insert(
                    SVG_PATH_PLUGIN_KEY.into(),
                    DataValue::String(network.to_svg_path()),
                );
            }
            None => {
                after_plugin.remove(SVG_PATH_PLUGIN_KEY);
            }
        }
        {
            let node = self.doc.node_mut(id)?;
            node.vector_network = network.clone();
            node.plugin_data = after_plugin.clone();
        }
        self.record_field(
            id,
            NodeField::VectorNetwork(before_network),
            NodeField::VectorNetwork(network),
        )?;
        self.record_field(
            id,
            NodeField::PluginData(before_plugin),
            NodeField::PluginData(after_plugin),
        )
    }

    fn edit_vector_network<T>(
        &mut self,
        id: NodeId,
        action: impl FnOnce(&mut VectorNetwork) -> Result<T, VectorError>,
    ) -> Result<T, DocumentError> {
        let mut network = self.node(id)?.vector_network.clone().unwrap_or_default();
        let output = action(&mut network).map_err(|error| DocumentError::InvalidValue {
            field: "vector_network",
            reason: error.to_string(),
        })?;
        self.set_vector_network(id, Some(network))?;
        Ok(output)
    }

    /// Appends a vertex to a vector node and returns its index.
    pub fn add_vector_vertex(
        &mut self,
        id: NodeId,
        x: f32,
        y: f32,
    ) -> Result<usize, DocumentError> {
        self.edit_vector_network(id, |network| network.add_vertex(VectorVertex::new(x, y)))
    }

    /// Removes a vertex and attached segments from a vector node.
    pub fn remove_vector_vertex(&mut self, id: NodeId, index: usize) -> Result<(), DocumentError> {
        self.edit_vector_network(id, |network| network.remove_vertex(index))
    }

    /// Moves one vertex of a vector node.
    pub fn move_vector_vertex(
        &mut self,
        id: NodeId,
        index: usize,
        point: Point,
    ) -> Result<(), DocumentError> {
        self.edit_vector_network(id, |network| network.move_vertex(index, point))
    }

    /// Adds a segment to a vector node and returns its index.
    pub fn add_vector_segment(
        &mut self,
        id: NodeId,
        segment: VectorSegment,
    ) -> Result<usize, DocumentError> {
        self.edit_vector_network(id, |network| network.add_segment(segment))
    }

    /// Removes a segment from a vector node.
    pub fn remove_vector_segment(&mut self, id: NodeId, index: usize) -> Result<(), DocumentError> {
        self.edit_vector_network(id, |network| network.remove_segment(index))
    }

    /// Sets handles and optionally the behavior of one vertex.
    pub fn set_vector_vertex_handles(
        &mut self,
        id: NodeId,
        index: usize,
        handle_in: Option<Point>,
        handle_out: Option<Point>,
        vertex_type: Option<VertexType>,
    ) -> Result<(), DocumentError> {
        self.edit_vector_network(id, |network| {
            network.set_vertex_handles(index, handle_in, handle_out, vertex_type)
        })
    }

    /// Sets the handle behavior of one vertex.
    pub fn set_vector_vertex_type(
        &mut self,
        id: NodeId,
        index: usize,
        vertex_type: VertexType,
    ) -> Result<(), DocumentError> {
        self.edit_vector_network(id, |network| network.set_vertex_type(index, vertex_type))
    }

    /// Replaces the controls of one segment.
    pub fn set_vector_segment_controls(
        &mut self,
        id: NodeId,
        index: usize,
        controls: VectorSegmentControls,
    ) -> Result<(), DocumentError> {
        self.edit_vector_network(id, |network| network.set_segment_controls(index, controls))
    }

    /// Converts one segment to the target representation.
    pub fn convert_vector_segment(
        &mut self,
        id: NodeId,
        index: usize,
        target: SegmentKind,
    ) -> Result<(), DocumentError> {
        self.edit_vector_network(id, |network| network.convert_segment(index, target))
    }

    /// Converts every segment of a vector node to the target representation.
    pub fn convert_vector_segments(
        &mut self,
        id: NodeId,
        target: SegmentKind,
    ) -> Result<(), DocumentError> {
        self.edit_vector_network(id, |network| network.convert_segments(target))
    }

    /// Closes an open vector path and returns whether a segment was added.
    pub fn close_vector_path(&mut self, id: NodeId) -> Result<bool, DocumentError> {
        self.edit_vector_network(id, VectorNetwork::close_path)
    }

    /// Scales a vector network around a pivot.
    pub fn scale_vector_network(
        &mut self,
        id: NodeId,
        sx: f32,
        sy: f32,
        pivot: Point,
    ) -> Result<(), DocumentError> {
        self.edit_vector_network(id, |network| network.scale(sx, sy, pivot))
    }

    /// Rotates a vector network clockwise by degrees around a pivot.
    pub fn rotate_vector_network(
        &mut self,
        id: NodeId,
        degrees: f32,
        pivot: Point,
    ) -> Result<(), DocumentError> {
        self.edit_vector_network(id, |network| network.rotate(degrees, pivot))
    }

    /// Translates a vector network.
    pub fn translate_vector_network(
        &mut self,
        id: NodeId,
        dx: f32,
        dy: f32,
    ) -> Result<(), DocumentError> {
        self.edit_vector_network(id, |network| network.translate(dx, dy))
    }
}

impl Document {
    /// Returns the vector network of a node, if present.
    #[must_use]
    pub fn vector_network(&self, id: NodeId) -> Option<&VectorNetwork> {
        self.get(id)?.vector_network.as_ref()
    }

    /// Sets or clears a vector network and commits the transaction.
    pub fn set_vector_network(
        &mut self,
        id: NodeId,
        network: Option<VectorNetwork>,
    ) -> Result<crate::ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_vector_network(id, network)?;
        tx.commit()
    }

    /// Applies an edit to a vector network and commits the transaction.
    pub fn edit_vector_network<T>(
        &mut self,
        id: NodeId,
        action: impl FnOnce(&mut VectorNetwork) -> Result<T, VectorError>,
    ) -> Result<(T, crate::ChangeSet), DocumentError> {
        let mut tx = self.transaction();
        let output = tx.edit_vector_network(id, action)?;
        let changes = tx.commit()?;
        Ok((output, changes))
    }

    /// Creates a vector node with the network fitted to its bounding box.
    pub fn create_vector_path(
        &mut self,
        parent: NodeId,
        name: impl Into<smol_str::SmolStr>,
        network: VectorNetwork,
    ) -> Result<(NodeId, crate::ChangeSet), DocumentError> {
        network
            .validate()
            .map_err(|error| DocumentError::InvalidValue {
                field: "vector_network",
                reason: error.to_string(),
            })?;
        let mut network = network;
        let bounds = network.bounds().unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0));
        if bounds.x != 0.0 || bounds.y != 0.0 {
            network.translate(-bounds.x, -bounds.y).map_err(|error| {
                DocumentError::InvalidValue {
                    field: "vector_network",
                    reason: error.to_string(),
                }
            })?;
        }
        let mut tx = self.transaction();
        let id = tx.create_node(Some(parent), NodeKind::Vector, name)?;
        tx.set_transform(
            id,
            crate::Transform::new(
                bounds.x,
                bounds.y,
                bounds.width.max(1.0),
                bounds.height.max(1.0),
            ),
        )?;
        tx.set_vector_network(id, Some(network))?;
        let changes = tx.commit()?;
        Ok((id, changes))
    }

    /// Creates a vector node from SVG path data.
    pub fn create_vector_path_from_svg(
        &mut self,
        parent: NodeId,
        name: impl Into<smol_str::SmolStr>,
        data: &str,
    ) -> Result<(NodeId, crate::ChangeSet), DocumentError> {
        let network =
            VectorNetwork::from_svg_path(data).map_err(|error| DocumentError::InvalidValue {
                field: "vector_network",
                reason: error.to_string(),
            })?;
        self.create_vector_path(parent, name, network)
    }

    /// Moves one vertex of a vector node and commits the transaction.
    pub fn move_vector_vertex(
        &mut self,
        id: NodeId,
        index: usize,
        point: Point,
    ) -> Result<crate::ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.move_vector_vertex(id, index, point)?;
        tx.commit()
    }

    /// Adds a vertex to a vector node and commits the transaction.
    pub fn add_vector_vertex(
        &mut self,
        id: NodeId,
        x: f32,
        y: f32,
    ) -> Result<(usize, crate::ChangeSet), DocumentError> {
        let mut tx = self.transaction();
        let index = tx.add_vector_vertex(id, x, y)?;
        let changes = tx.commit()?;
        Ok((index, changes))
    }

    /// Removes a vertex from a vector node and commits the transaction.
    pub fn remove_vector_vertex(
        &mut self,
        id: NodeId,
        index: usize,
    ) -> Result<crate::ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.remove_vector_vertex(id, index)?;
        tx.commit()
    }

    /// Adds a segment to a vector node and commits the transaction.
    pub fn add_vector_segment(
        &mut self,
        id: NodeId,
        segment: VectorSegment,
    ) -> Result<(usize, crate::ChangeSet), DocumentError> {
        let mut tx = self.transaction();
        let index = tx.add_vector_segment(id, segment)?;
        let changes = tx.commit()?;
        Ok((index, changes))
    }

    /// Removes a segment from a vector node and commits the transaction.
    pub fn remove_vector_segment(
        &mut self,
        id: NodeId,
        index: usize,
    ) -> Result<crate::ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.remove_vector_segment(id, index)?;
        tx.commit()
    }

    /// Closes a vector path and commits the transaction.
    pub fn close_vector_path(
        &mut self,
        id: NodeId,
    ) -> Result<(bool, crate::ChangeSet), DocumentError> {
        let mut tx = self.transaction();
        let closed = tx.close_vector_path(id)?;
        let changes = tx.commit()?;
        Ok((closed, changes))
    }

    /// Sets handles and optionally the behavior of one vertex and commits the transaction.
    pub fn set_vector_vertex_handles(
        &mut self,
        id: NodeId,
        index: usize,
        handle_in: Option<Point>,
        handle_out: Option<Point>,
        vertex_type: Option<VertexType>,
    ) -> Result<crate::ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_vector_vertex_handles(id, index, handle_in, handle_out, vertex_type)?;
        tx.commit()
    }

    /// Sets the handle behavior of one vertex and commits the transaction.
    pub fn set_vector_vertex_type(
        &mut self,
        id: NodeId,
        index: usize,
        vertex_type: VertexType,
    ) -> Result<crate::ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_vector_vertex_type(id, index, vertex_type)?;
        tx.commit()
    }

    /// Replaces the controls of one segment and commits the transaction.
    pub fn set_vector_segment_controls(
        &mut self,
        id: NodeId,
        index: usize,
        controls: VectorSegmentControls,
    ) -> Result<crate::ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_vector_segment_controls(id, index, controls)?;
        tx.commit()
    }

    /// Converts one segment to the target representation and commits the transaction.
    pub fn convert_vector_segment(
        &mut self,
        id: NodeId,
        index: usize,
        target: SegmentKind,
    ) -> Result<crate::ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.convert_vector_segment(id, index, target)?;
        tx.commit()
    }

    /// Converts every segment of a vector node and commits the transaction.
    pub fn convert_vector_segments(
        &mut self,
        id: NodeId,
        target: SegmentKind,
    ) -> Result<crate::ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.convert_vector_segments(id, target)?;
        tx.commit()
    }

    /// Scales a vector network around a pivot and commits the transaction.
    pub fn scale_vector_network(
        &mut self,
        id: NodeId,
        sx: f32,
        sy: f32,
        pivot: Point,
    ) -> Result<crate::ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.scale_vector_network(id, sx, sy, pivot)?;
        tx.commit()
    }

    /// Rotates a vector network clockwise around a pivot and commits the transaction.
    pub fn rotate_vector_network(
        &mut self,
        id: NodeId,
        degrees: f32,
        pivot: Point,
    ) -> Result<crate::ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.rotate_vector_network(id, degrees, pivot)?;
        tx.commit()
    }

    /// Hit tests a vector node in its local coordinate space.
    #[must_use]
    pub fn hit_test_vector_local(
        &self,
        id: NodeId,
        point: Point,
        tolerance: f32,
    ) -> Option<VectorHit> {
        self.vector_network(id)?.hit_test(point, tolerance)
    }

    /// Hit tests a vector node using world coordinates.
    #[must_use]
    pub fn hit_test_vector_world(
        &self,
        id: NodeId,
        point: Point,
        tolerance: f32,
    ) -> Option<VectorHit> {
        let network = self.vector_network(id)?;
        let transform = self.absolute_transform(id)?;
        let local = transform.world_to_local_point(point);
        network.hit_test(local, tolerance)
    }

    /// Finds the closest point on a vector node using local coordinates.
    #[must_use]
    pub fn vector_path_point_local(&self, id: NodeId, point: Point) -> Option<VectorSegmentHit> {
        self.vector_network(id)?.nearest_segment(point)
    }

    /// Finds the closest point on a vector node using world coordinates.
    #[must_use]
    pub fn vector_path_point_world(&self, id: NodeId, point: Point) -> Option<VectorSegmentHit> {
        let network = self.vector_network(id)?;
        let transform = self.absolute_transform(id)?;
        let local = transform.world_to_local_point(point);
        network.nearest_segment(local)
    }
}

#[derive(Default)]
struct NetworkBuilder {
    network: VectorNetwork,
    current: Option<usize>,
    subpath_start: Option<usize>,
    last_cubic: Option<(f32, f32)>,
    last_quad: Option<(f32, f32)>,
}

impl NetworkBuilder {
    fn move_to(&mut self, x: f32, y: f32) -> Result<(), VectorError> {
        let index = self.network.add_vertex(VectorVertex::new(x, y))?;
        self.current = Some(index);
        self.subpath_start = Some(index);
        self.last_cubic = None;
        self.last_quad = None;
        Ok(())
    }

    fn add_line_to(&mut self, x: f32, y: f32) -> Result<(), VectorError> {
        let Some(current) = self.current else {
            return self.move_to(x, y);
        };
        let end = self.network.add_vertex(VectorVertex::new(x, y))?;
        self.network
            .add_segment(VectorSegment::line(current, end))?;
        self.current = Some(end);
        self.last_cubic = None;
        self.last_quad = None;
        Ok(())
    }

    fn add_cubic_to(
        &mut self,
        c1: (f32, f32),
        c2: (f32, f32),
        x: f32,
        y: f32,
    ) -> Result<(), VectorError> {
        let Some(current) = self.current else {
            return Err(VectorError::InvalidPath);
        };
        let start = self.network.vertices[current].point();
        let end = self.network.add_vertex(VectorVertex::new(x, y))?;
        let control1 = Point::new(c1.0, c1.1);
        let control2 = Point::new(c2.0, c2.1);
        let end_point = Point::new(x, y);
        let out = subtract(control1, start);
        let input = subtract(control2, end_point);
        {
            let start_vertex = &mut self.network.vertices[current];
            if start_vertex.handle_out.is_none() {
                start_vertex.handle_out = Some(out);
            }
        }
        {
            let end_vertex = &mut self.network.vertices[end];
            if end_vertex.handle_in.is_none() {
                end_vertex.handle_in = Some(input);
            }
        }
        self.network.add_segment(VectorSegment::new(
            current,
            end,
            VectorSegmentControls::Cubic { control1, control2 },
        ))?;
        self.current = Some(end);
        Ok(())
    }

    fn close(&mut self) -> Result<(), VectorError> {
        let Some(current) = self.current else {
            return Ok(());
        };
        let Some(start) = self.subpath_start else {
            return Ok(());
        };
        if current != start {
            let exists = self.network.segments.iter().any(|segment| {
                (segment.start == current && segment.end == start)
                    || (segment.start == start && segment.end == current)
            });
            if !exists {
                self.network
                    .add_segment(VectorSegment::line(current, start))?;
            }
        }
        self.current = Some(start);
        self.last_cubic = None;
        self.last_quad = None;
        Ok(())
    }
}

struct PathParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> PathParser<'a> {
    fn new(data: &'a str) -> Self {
        Self {
            bytes: data.as_bytes(),
            pos: 0,
        }
    }

    fn parse(&mut self, builder: &mut NetworkBuilder) -> Result<(), VectorError> {
        let mut command: Option<u8> = None;
        let mut current = (0.0_f64, 0.0_f64);
        let mut subpath_start = (0.0_f64, 0.0_f64);
        let mut has_subpath = false;
        loop {
            if self.is_eof() {
                break;
            }
            let byte = self.peek_byte().ok_or(VectorError::InvalidPath)?;
            if byte.is_ascii_alphabetic() {
                self.take_byte();
                if !matches!(
                    byte,
                    b'M' | b'm'
                        | b'L'
                        | b'l'
                        | b'H'
                        | b'h'
                        | b'V'
                        | b'v'
                        | b'C'
                        | b'c'
                        | b'S'
                        | b's'
                        | b'Q'
                        | b'q'
                        | b'T'
                        | b't'
                        | b'A'
                        | b'a'
                        | b'Z'
                        | b'z'
                ) {
                    return Err(VectorError::InvalidPath);
                }
                command = Some(byte);
            } else if command.is_none() {
                return Err(VectorError::InvalidPath);
            }
            let Some(cmd) = command else {
                return Err(VectorError::InvalidPath);
            };
            if matches!(cmd, b'Z' | b'z') {
                if !has_subpath {
                    return Err(VectorError::InvalidPath);
                }
                builder.close()?;
                current = subpath_start;
                command = None;
                continue;
            }
            if !self.has_more_numbers() {
                return Err(VectorError::InvalidPath);
            }
            let relative = cmd.is_ascii_lowercase();
            match cmd {
                b'M' | b'm' => {
                    let mut first = true;
                    loop {
                        let x = self.parse_number().ok_or(VectorError::InvalidPath)?;
                        let y = self.parse_number().ok_or(VectorError::InvalidPath)?;
                        let point = if relative {
                            (current.0 + x, current.1 + y)
                        } else {
                            (x, y)
                        };
                        let (px, py) = coordinates(point.0, point.1)?;
                        if first {
                            builder.move_to(px, py)?;
                            subpath_start = point;
                            has_subpath = true;
                            first = false;
                        } else {
                            builder.add_line_to(px, py)?;
                        }
                        current = point;
                        if !self.has_more_numbers() {
                            break;
                        }
                    }
                }
                b'L' | b'l' => loop {
                    let x = self.parse_number().ok_or(VectorError::InvalidPath)?;
                    let y = self.parse_number().ok_or(VectorError::InvalidPath)?;
                    let point = if relative {
                        (current.0 + x, current.1 + y)
                    } else {
                        (x, y)
                    };
                    let (px, py) = coordinates(point.0, point.1)?;
                    builder.add_line_to(px, py)?;
                    current = point;
                    if !self.has_more_numbers() {
                        break;
                    }
                },
                b'H' | b'h' => loop {
                    let x = self.parse_number().ok_or(VectorError::InvalidPath)?;
                    let point = if relative {
                        (current.0 + x, current.1)
                    } else {
                        (x, current.1)
                    };
                    let (px, py) = coordinates(point.0, point.1)?;
                    builder.add_line_to(px, py)?;
                    current = point;
                    if !self.has_more_numbers() {
                        break;
                    }
                },
                b'V' | b'v' => loop {
                    let y = self.parse_number().ok_or(VectorError::InvalidPath)?;
                    let point = if relative {
                        (current.0, current.1 + y)
                    } else {
                        (current.0, y)
                    };
                    let (px, py) = coordinates(point.0, point.1)?;
                    builder.add_line_to(px, py)?;
                    current = point;
                    if !self.has_more_numbers() {
                        break;
                    }
                },
                b'C' | b'c' => loop {
                    let mut values = [0.0_f64; 6];
                    for value in &mut values {
                        *value = self.parse_number().ok_or(VectorError::InvalidPath)?;
                    }
                    let (x1, y1, x2, y2, x, y) = if relative {
                        (
                            current.0 + values[0],
                            current.1 + values[1],
                            current.0 + values[2],
                            current.1 + values[3],
                            current.0 + values[4],
                            current.1 + values[5],
                        )
                    } else {
                        (
                            values[0], values[1], values[2], values[3], values[4], values[5],
                        )
                    };
                    builder.add_cubic_to(
                        coordinates(x1, y1)?,
                        coordinates(x2, y2)?,
                        coordinates(x, y)?.0,
                        coordinates(x, y)?.1,
                    )?;
                    builder.last_cubic = Some((coordinate(x2), coordinate(y2)));
                    builder.last_quad = None;
                    current = (x, y);
                    if !self.has_more_numbers() {
                        break;
                    }
                },
                b'S' | b's' => loop {
                    let mut values = [0.0_f64; 4];
                    for value in &mut values {
                        *value = self.parse_number().ok_or(VectorError::InvalidPath)?;
                    }
                    let (x1, y1) = match builder.last_cubic {
                        Some((px, py)) => (
                            2.0 * current.0 - f64::from(px),
                            2.0 * current.1 - f64::from(py),
                        ),
                        None => current,
                    };
                    let (x2, y2, x, y) = if relative {
                        (
                            current.0 + values[0],
                            current.1 + values[1],
                            current.0 + values[2],
                            current.1 + values[3],
                        )
                    } else {
                        (values[0], values[1], values[2], values[3])
                    };
                    builder.add_cubic_to(
                        coordinates(x1, y1)?,
                        coordinates(x2, y2)?,
                        coordinates(x, y)?.0,
                        coordinates(x, y)?.1,
                    )?;
                    builder.last_cubic = Some((coordinate(x2), coordinate(y2)));
                    builder.last_quad = None;
                    current = (x, y);
                    if !self.has_more_numbers() {
                        break;
                    }
                },
                b'Q' | b'q' => loop {
                    let mut values = [0.0_f64; 4];
                    for value in &mut values {
                        *value = self.parse_number().ok_or(VectorError::InvalidPath)?;
                    }
                    let (qx, qy, x, y) = if relative {
                        (
                            current.0 + values[0],
                            current.1 + values[1],
                            current.0 + values[2],
                            current.1 + values[3],
                        )
                    } else {
                        (values[0], values[1], values[2], values[3])
                    };
                    let (c1x, c1y, c2x, c2y) = quadratic_to_cubic_f64(current, (qx, qy), (x, y));
                    builder.add_cubic_to(
                        coordinates(c1x, c1y)?,
                        coordinates(c2x, c2y)?,
                        coordinates(x, y)?.0,
                        coordinates(x, y)?.1,
                    )?;
                    builder.last_quad = Some((coordinate(qx), coordinate(qy)));
                    builder.last_cubic = None;
                    current = (x, y);
                    if !self.has_more_numbers() {
                        break;
                    }
                },
                b'T' | b't' => loop {
                    let x = self.parse_number().ok_or(VectorError::InvalidPath)?;
                    let y = self.parse_number().ok_or(VectorError::InvalidPath)?;
                    let (qx, qy) = match builder.last_quad {
                        Some((px, py)) => (
                            2.0 * current.0 - f64::from(px),
                            2.0 * current.1 - f64::from(py),
                        ),
                        None => current,
                    };
                    let point = if relative {
                        (current.0 + x, current.1 + y)
                    } else {
                        (x, y)
                    };
                    let (c1x, c1y, c2x, c2y) = quadratic_to_cubic_f64(current, (qx, qy), point);
                    builder.add_cubic_to(
                        coordinates(c1x, c1y)?,
                        coordinates(c2x, c2y)?,
                        coordinates(point.0, point.1)?.0,
                        coordinates(point.0, point.1)?.1,
                    )?;
                    builder.last_quad = Some((coordinate(qx), coordinate(qy)));
                    builder.last_cubic = None;
                    current = point;
                    if !self.has_more_numbers() {
                        break;
                    }
                },
                b'A' | b'a' => loop {
                    let rx = self.parse_number().ok_or(VectorError::InvalidPath)?;
                    let ry = self.parse_number().ok_or(VectorError::InvalidPath)?;
                    let rotation = self.parse_number().ok_or(VectorError::InvalidPath)?;
                    let large_arc = self.parse_flag().ok_or(VectorError::InvalidPath)?;
                    let sweep = self.parse_flag().ok_or(VectorError::InvalidPath)?;
                    let x = self.parse_number().ok_or(VectorError::InvalidPath)?;
                    let y = self.parse_number().ok_or(VectorError::InvalidPath)?;
                    let end = if relative {
                        (current.0 + x, current.1 + y)
                    } else {
                        (x, y)
                    };
                    let cubics = arc_to_cubics(current, (rx, ry, rotation), large_arc, sweep, end)?;
                    for (c1, c2, p) in cubics {
                        builder.add_cubic_to(
                            coordinates(c1.0, c1.1)?,
                            coordinates(c2.0, c2.1)?,
                            coordinates(p.0, p.1)?.0,
                            coordinates(p.0, p.1)?.1,
                        )?;
                    }
                    builder.last_cubic = None;
                    builder.last_quad = None;
                    current = end;
                    if !self.has_more_numbers() {
                        break;
                    }
                },
                _ => return Err(VectorError::InvalidPath),
            }
        }
        Ok(())
    }

    fn skip_separators(&mut self) {
        while let Some(byte) = self.bytes.get(self.pos) {
            if byte.is_ascii_whitespace() || *byte == b',' {
                self.pos = self.pos.saturating_add(1);
            } else {
                break;
            }
        }
    }

    fn peek_byte(&mut self) -> Option<u8> {
        self.skip_separators();
        self.bytes.get(self.pos).copied()
    }

    fn take_byte(&mut self) -> Option<u8> {
        self.skip_separators();
        let byte = self.bytes.get(self.pos).copied()?;
        self.pos = self.pos.saturating_add(1);
        Some(byte)
    }

    fn is_eof(&mut self) -> bool {
        self.skip_separators();
        self.pos >= self.bytes.len()
    }

    fn has_more_numbers(&mut self) -> bool {
        matches!(self.peek_byte(), Some(byte) if !byte.is_ascii_alphabetic())
    }

    fn parse_flag(&mut self) -> Option<bool> {
        self.skip_separators();
        match self.bytes.get(self.pos) {
            Some(b'0') => {
                self.pos = self.pos.saturating_add(1);
                Some(false)
            }
            Some(b'1') => {
                self.pos = self.pos.saturating_add(1);
                Some(true)
            }
            _ => None,
        }
    }

    fn parse_number(&mut self) -> Option<f64> {
        self.skip_separators();
        let start = self.pos;
        let mut index = start;
        if matches!(self.bytes.get(index), Some(b'+' | b'-')) {
            index = index.saturating_add(1);
        }
        let mut digits = 0usize;
        while matches!(self.bytes.get(index), Some(byte) if byte.is_ascii_digit()) {
            index = index.saturating_add(1);
            digits = digits.saturating_add(1);
        }
        if self.bytes.get(index) == Some(&b'.') {
            index = index.saturating_add(1);
            while matches!(self.bytes.get(index), Some(byte) if byte.is_ascii_digit()) {
                index = index.saturating_add(1);
                digits = digits.saturating_add(1);
            }
        }
        if digits == 0 {
            return None;
        }
        if matches!(self.bytes.get(index), Some(b'e' | b'E')) {
            let exponent_start = index;
            index = index.saturating_add(1);
            if matches!(self.bytes.get(index), Some(b'+' | b'-')) {
                index = index.saturating_add(1);
            }
            let mut exponent_digits = 0usize;
            while matches!(self.bytes.get(index), Some(byte) if byte.is_ascii_digit()) {
                index = index.saturating_add(1);
                exponent_digits = exponent_digits.saturating_add(1);
            }
            if exponent_digits == 0 {
                index = exponent_start;
            }
        }
        let slice = self.bytes.get(start..index)?;
        let text = std::str::from_utf8(slice).ok()?;
        let value: f64 = text.parse().ok()?;
        if !value.is_finite() {
            return None;
        }
        self.pos = index;
        Some(value)
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "finite values are clamped to the f32 coordinate range before casting"
)]
fn coordinate(value: f64) -> f32 {
    value.clamp(-1.0e8, 1.0e8) as f32
}

fn coordinates(x: f64, y: f64) -> Result<(f32, f32), VectorError> {
    if !x.is_finite() || !y.is_finite() {
        return Err(VectorError::InvalidPath);
    }
    Ok((coordinate(x), coordinate(y)))
}

fn quadratic_to_cubic(p0: Point, q: Point, p1: Point) -> (f32, f32, f32, f32) {
    let c1 = (
        p0.x + 2.0 / 3.0 * (q.x - p0.x),
        p0.y + 2.0 / 3.0 * (q.y - p0.y),
    );
    let c2 = (
        p1.x + 2.0 / 3.0 * (q.x - p1.x),
        p1.y + 2.0 / 3.0 * (q.y - p1.y),
    );
    (c1.0, c1.1, c2.0, c2.1)
}

fn quadratic_to_cubic_f64(p0: (f64, f64), q: (f64, f64), p1: (f64, f64)) -> (f64, f64, f64, f64) {
    let c1 = (
        p0.0 + 2.0 / 3.0 * (q.0 - p0.0),
        p0.1 + 2.0 / 3.0 * (q.1 - p0.1),
    );
    let c2 = (
        p1.0 + 2.0 / 3.0 * (q.0 - p1.0),
        p1.1 + 2.0 / 3.0 * (q.1 - p1.1),
    );
    (c1.0, c1.1, c2.0, c2.1)
}

type CubicArc = ((f64, f64), (f64, f64), (f64, f64));

fn arc_to_cubics(
    start: (f64, f64),
    radii: (f64, f64, f64),
    large_arc: bool,
    sweep: bool,
    end: (f64, f64),
) -> Result<Vec<CubicArc>, VectorError> {
    if (start.0 - end.0).abs() < 1.0e-9 && (start.1 - end.1).abs() < 1.0e-9 {
        return Ok(Vec::new());
    }
    let rx = radii.0.abs();
    let ry = radii.1.abs();
    if rx < 1.0e-9 || ry < 1.0e-9 {
        return Ok(vec![(start, end, end)]);
    }
    let phi = radii.2.to_radians();
    let (sin_phi, cos_phi) = phi.sin_cos();
    let dx2 = (start.0 - end.0) * 0.5;
    let dy2 = (start.1 - end.1) * 0.5;
    let x1p = cos_phi * dx2 + sin_phi * dy2;
    let y1p = -sin_phi * dx2 + cos_phi * dy2;
    let mut rx = rx;
    let mut ry = ry;
    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        let scale = lambda.sqrt();
        rx *= scale;
        ry *= scale;
    }
    let rx2 = rx * rx;
    let ry2 = ry * ry;
    let x1p2 = x1p * x1p;
    let y1p2 = y1p * y1p;
    let denominator = rx2 * y1p2 + ry2 * x1p2;
    let mut factor = if denominator > 0.0 {
        ((rx2 * ry2 - rx2 * y1p2 - ry2 * x1p2) / denominator)
            .max(0.0)
            .sqrt()
    } else {
        0.0
    };
    if large_arc == sweep {
        factor = -factor;
    }
    let cxp = factor * rx * y1p / ry;
    let cyp = -factor * ry * x1p / rx;
    let cx = cos_phi * cxp - sin_phi * cyp + (start.0 + end.0) * 0.5;
    let cy = sin_phi * cxp + cos_phi * cyp + (start.1 + end.1) * 0.5;
    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;
    let theta1 = uy.atan2(ux);
    let mut delta = (ux * vy - uy * vx).atan2(ux * vx + uy * vy);
    if sweep && delta < 0.0 {
        delta += 2.0 * PI;
    } else if !sweep && delta > 0.0 {
        delta -= 2.0 * PI;
    }
    let mut count = 1usize;
    while delta.abs() > count as f64 * (PI * 0.5) && count < 8 {
        count = count.saturating_add(1);
    }
    let step = delta / count as f64;
    let kappa_factor = 4.0 / 3.0 * (step * 0.25).tan();
    let mut result = Vec::with_capacity(count);
    for index in 0..count {
        let angle_start = theta1 + step * index as f64;
        let angle_end = angle_start + step;
        let (s1, c1) = angle_start.sin_cos();
        let (s2, c2) = angle_end.sin_cos();
        let unit = [
            (c1, s1),
            (c1 - kappa_factor * s1, s1 + kappa_factor * c1),
            (c2 + kappa_factor * s2, s2 - kappa_factor * c2),
            (c2, s2),
        ];
        let map = |point: (f64, f64)| -> (f64, f64) {
            let x = cx + rx * cos_phi * point.0 - ry * sin_phi * point.1;
            let y = cy + rx * sin_phi * point.0 + ry * cos_phi * point.1;
            (x, y)
        };
        result.push((map(unit[1]), map(unit[2]), map(unit[3])));
    }
    Ok(result)
}

fn format_number(value: f32) -> String {
    if !value.is_finite() {
        return "0".to_owned();
    }
    let text = format!("{value:.4}");
    let trimmed = text.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "-0" {
        "0".to_owned()
    } else {
        trimmed.to_owned()
    }
}

const fn priority(kind: VectorHitKind) -> u8 {
    match kind {
        VectorHitKind::Vertex(_) => 0,
        VectorHitKind::HandleIn(_) | VectorHitKind::HandleOut(_) => 1,
        VectorHitKind::Segment(_) => 2,
    }
}

fn distance(a: Point, b: Point) -> f32 {
    (a.x - b.x).hypot(a.y - b.y)
}

const fn add(a: Point, b: Point) -> Point {
    Point::new(a.x + b.x, a.y + b.y)
}

const fn subtract(a: Point, b: Point) -> Point {
    Point::new(a.x - b.x, a.y - b.y)
}

fn lerp(a: Point, b: Point, t: f32) -> Point {
    Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
}

fn midpoint(a: Point, b: Point) -> Point {
    Point::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5)
}

fn handle_length(handle: Option<Point>) -> f32 {
    handle.map_or(1.0, |point| {
        let length = point.x.hypot(point.y);
        if length > 1.0e-6 { length } else { 1.0 }
    })
}

fn opposite_with_length(direction: Point, length: f32) -> Point {
    let current = direction.x.hypot(direction.y);
    if current <= 1.0e-6 {
        Point::new(-length, 0.0)
    } else {
        Point::new(
            -direction.x / current * length,
            -direction.y / current * length,
        )
    }
}

fn cubic_point(p0: Point, c1: Point, c2: Point, p1: Point, t: f32) -> Point {
    let mt = 1.0 - t;
    let a = mt * mt * mt;
    let b = 3.0 * mt * mt * t;
    let c = 3.0 * mt * t * t;
    let d = t * t * t;
    Point::new(
        a * p0.x + b * c1.x + c * c2.x + d * p1.x,
        a * p0.y + b * c1.y + c * c2.y + d * p1.y,
    )
}

fn closest_on_line(start: Point, end: Point, point: Point) -> (f32, Point) {
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    let length_squared = dx * dx + dy * dy;
    if length_squared <= 1.0e-12 {
        return (0.0, start);
    }
    let t =
        (((point.x - start.x) * dx + (point.y - start.y) * dy) / length_squared).clamp(0.0, 1.0);
    (t, Point::new(start.x + dx * t, start.y + dy * t))
}

fn closest_on_curve(evaluate: impl Fn(f32) -> Point, point: Point) -> (f32, Point) {
    const SAMPLES: usize = 64;
    let mut best_t = 0.0_f32;
    let mut best_point = evaluate(0.0);
    let mut best_distance = distance(best_point, point);
    for index in 1..=SAMPLES {
        let t = index as f32 / SAMPLES as f32;
        let candidate = evaluate(t);
        let candidate_distance = distance(candidate, point);
        if candidate_distance < best_distance {
            best_distance = candidate_distance;
            best_point = candidate;
            best_t = t;
        }
    }
    let step = 1.0 / SAMPLES as f32;
    let mut low = (best_t - step).max(0.0);
    let mut high = (best_t + step).min(1.0);
    for _ in 0..24 {
        let left = low + (high - low) / 3.0;
        let right = high - (high - low) / 3.0;
        let left_distance = distance(evaluate(left), point);
        let right_distance = distance(evaluate(right), point);
        if left_distance < right_distance {
            high = right;
        } else {
            low = left;
        }
    }
    let t = (low + high) * 0.5;
    let candidate = evaluate(t);
    if distance(candidate, point) < best_distance {
        (t, candidate)
    } else {
        (best_t, best_point)
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the quotient is clamped to a small positive step count before casting"
)]
fn subdivision_steps(approx: f32, tolerance: f32) -> usize {
    ((approx / tolerance.max(0.01)).ceil() as usize).clamp(1, 256)
}

fn push_cubic_samples(
    output: &mut Vec<Point>,
    p0: Point,
    c1: Point,
    c2: Point,
    p1: Point,
    tolerance: f32,
) {
    let approx = distance(p0, c1) + distance(c1, c2) + distance(c2, p1);
    let steps = subdivision_steps(approx, tolerance);
    for index in 1..=steps {
        let t = index as f32 / steps as f32;
        output.push(cubic_point(p0, c1, c2, p1, t));
    }
}
