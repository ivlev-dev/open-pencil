//! Vector network commands, hit testing, and pen tool state.

use open_pencil_graph::{
    NodeId, NodeKind, Point, Rect, SegmentKind, Transform, VectorError, VectorHit, VectorNetwork,
    VectorSegment, VectorSegmentControls, VectorSegmentHit, VertexType,
};
use serde::{Deserialize, Serialize};

use crate::shapes::default_stroke_for_kind;
use crate::{Editor, EditorError};

/// Active pen tool construction state.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PenState {
    /// Vector node being built, when a pen path is open.
    pub active_node: Option<NodeId>,
    /// Most recently placed vertex index.
    pub last_vertex: Option<usize>,
}

impl PenState {
    /// Returns whether a pen path is open.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.active_node.is_some()
    }
}

impl Editor {
    /// Returns the active pen construction state.
    #[must_use]
    pub const fn pen_state(&self) -> &PenState {
        &self.pen
    }

    /// Returns a node's vector network when present.
    #[must_use]
    pub fn vector_network(&self, id: NodeId) -> Option<&VectorNetwork> {
        self.document.vector_network(id)
    }

    /// Creates a vector path node on the current page and selects it.
    pub fn create_vector_path(
        &mut self,
        name: impl Into<smol_str::SmolStr>,
        network: VectorNetwork,
    ) -> Result<NodeId, EditorError> {
        let page = self.current_page()?;
        self.create_vector_path_in(page, name, network)
    }

    /// Creates a vector path node inside a parent and selects it.
    pub fn create_vector_path_in(
        &mut self,
        parent: NodeId,
        name: impl Into<smol_str::SmolStr>,
        network: VectorNetwork,
    ) -> Result<NodeId, EditorError> {
        network.validate().map_err(|error| invalid_vector(&error))?;
        let mut network = network;
        let bounds = network.bounds().unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0));
        if bounds.x != 0.0 || bounds.y != 0.0 {
            network
                .translate(-bounds.x, -bounds.y)
                .map_err(|error| invalid_vector(&error))?;
        }
        let name = name.into();
        self.with_tx("Create vector path", None, |tx| {
            let id = tx.create_node(Some(parent), NodeKind::Vector, name)?;
            tx.set_transform(
                id,
                Transform::new(
                    bounds.x,
                    bounds.y,
                    bounds.width.max(1.0),
                    bounds.height.max(1.0),
                ),
            )?;
            if let Some(stroke) = default_stroke_for_kind(NodeKind::Vector) {
                tx.set_strokes(id, vec![stroke])?;
            }
            tx.set_vector_network(id, Some(network))?;
            Ok((id, Some(vec![id])))
        })
    }

    /// Creates a vector path node from SVG path data on the current page.
    pub fn create_vector_path_from_svg(
        &mut self,
        name: impl Into<smol_str::SmolStr>,
        data: &str,
    ) -> Result<NodeId, EditorError> {
        let network = VectorNetwork::from_svg_path(data).map_err(|error| invalid_vector(&error))?;
        self.create_vector_path(name, network)
    }

    /// Replaces a node's vector network.
    pub fn set_vector_network(
        &mut self,
        id: NodeId,
        network: VectorNetwork,
    ) -> Result<(), EditorError> {
        self.with_tx("Set vector network", None, |tx| {
            tx.set_vector_network(id, Some(network))?;
            Ok(((), None))
        })
    }

    /// Replaces a node's vector network from SVG path data.
    pub fn set_vector_path(&mut self, id: NodeId, data: &str) -> Result<(), EditorError> {
        let network = VectorNetwork::from_svg_path(data).map_err(|error| invalid_vector(&error))?;
        self.set_vector_network(id, network)
    }

    /// Clears a node's vector network.
    pub fn clear_vector_network(&mut self, id: NodeId) -> Result<(), EditorError> {
        self.with_tx("Clear vector network", None, |tx| {
            tx.set_vector_network(id, None)?;
            Ok(((), None))
        })
    }

    /// Appends a vertex to a vector node and returns its index.
    pub fn add_vector_vertex(&mut self, id: NodeId, x: f32, y: f32) -> Result<usize, EditorError> {
        self.with_tx("Add vector vertex", None, |tx| {
            let index = tx.add_vector_vertex(id, x, y)?;
            Ok((index, None))
        })
    }

    /// Removes a vertex and attached segments from a vector node.
    pub fn remove_vector_vertex(&mut self, id: NodeId, index: usize) -> Result<(), EditorError> {
        self.with_tx("Remove vector vertex", None, |tx| {
            tx.remove_vector_vertex(id, index)?;
            Ok(((), None))
        })
    }

    /// Moves a vector vertex to a local position.
    pub fn move_vector_vertex(
        &mut self,
        id: NodeId,
        index: usize,
        x: f32,
        y: f32,
    ) -> Result<(), EditorError> {
        self.with_tx("Move vector vertex", None, |tx| {
            tx.move_vector_vertex(id, index, Point::new(x, y))?;
            Ok(((), None))
        })
    }

    /// Adds a segment to a vector node and returns its index.
    pub fn add_vector_segment(
        &mut self,
        id: NodeId,
        segment: VectorSegment,
    ) -> Result<usize, EditorError> {
        self.with_tx("Add vector segment", None, |tx| {
            let index = tx.add_vector_segment(id, segment)?;
            Ok((index, None))
        })
    }

    /// Removes a segment from a vector node.
    pub fn remove_vector_segment(&mut self, id: NodeId, index: usize) -> Result<(), EditorError> {
        self.with_tx("Remove vector segment", None, |tx| {
            tx.remove_vector_segment(id, index)?;
            Ok(((), None))
        })
    }

    /// Sets vertex handles and optional handle behavior.
    pub fn set_vector_vertex_handles(
        &mut self,
        id: NodeId,
        index: usize,
        handle_in: Option<Point>,
        handle_out: Option<Point>,
        vertex_type: Option<VertexType>,
    ) -> Result<(), EditorError> {
        self.with_tx("Set vertex handles", None, |tx| {
            tx.set_vector_vertex_handles(id, index, handle_in, handle_out, vertex_type)?;
            Ok(((), None))
        })
    }

    /// Sets the handle behavior of one vertex.
    pub fn set_vector_vertex_type(
        &mut self,
        id: NodeId,
        index: usize,
        vertex_type: VertexType,
    ) -> Result<(), EditorError> {
        self.with_tx("Set vertex type", None, |tx| {
            tx.set_vector_vertex_type(id, index, vertex_type)?;
            Ok(((), None))
        })
    }

    /// Replaces the control geometry of one segment.
    pub fn set_vector_segment_controls(
        &mut self,
        id: NodeId,
        index: usize,
        controls: VectorSegmentControls,
    ) -> Result<(), EditorError> {
        self.with_tx("Set segment controls", None, |tx| {
            tx.set_vector_segment_controls(id, index, controls)?;
            Ok(((), None))
        })
    }

    /// Converts one segment to the target representation.
    pub fn convert_vector_segment(
        &mut self,
        id: NodeId,
        index: usize,
        target: SegmentKind,
    ) -> Result<(), EditorError> {
        self.with_tx("Convert vector segment", None, |tx| {
            tx.convert_vector_segment(id, index, target)?;
            Ok(((), None))
        })
    }

    /// Converts every segment of a vector node.
    pub fn convert_vector_path(
        &mut self,
        id: NodeId,
        target: SegmentKind,
    ) -> Result<(), EditorError> {
        self.with_tx("Convert vector path", None, |tx| {
            tx.convert_vector_segments(id, target)?;
            Ok(((), None))
        })
    }

    /// Closes an open vector path.
    pub fn close_vector_path(&mut self, id: NodeId) -> Result<bool, EditorError> {
        self.with_tx("Close vector path", None, |tx| {
            let closed = tx.close_vector_path(id)?;
            Ok((closed, None))
        })
    }

    /// Scales a vector network around a pivot.
    pub fn scale_vector_network(
        &mut self,
        id: NodeId,
        sx: f32,
        sy: f32,
        pivot: Point,
    ) -> Result<(), EditorError> {
        self.with_tx("Scale vector network", None, |tx| {
            tx.scale_vector_network(id, sx, sy, pivot)?;
            Ok(((), None))
        })
    }

    /// Rotates a vector network clockwise by degrees around a pivot.
    pub fn rotate_vector_network(
        &mut self,
        id: NodeId,
        degrees: f32,
        pivot: Point,
    ) -> Result<(), EditorError> {
        self.with_tx("Rotate vector network", None, |tx| {
            tx.rotate_vector_network(id, degrees, pivot)?;
            Ok(((), None))
        })
    }

    /// Translates a vector network in local coordinates.
    pub fn translate_vector_network(
        &mut self,
        id: NodeId,
        dx: f32,
        dy: f32,
    ) -> Result<(), EditorError> {
        self.with_tx("Translate vector network", None, |tx| {
            tx.translate_vector_network(id, dx, dy)?;
            Ok(((), None))
        })
    }

    /// Hit tests a vector node using local coordinates.
    #[must_use]
    pub fn hit_test_vector_local(
        &self,
        id: NodeId,
        point: Point,
        tolerance: f32,
    ) -> Option<VectorHit> {
        self.document.hit_test_vector_local(id, point, tolerance)
    }

    /// Hit tests a vector node using world coordinates.
    #[must_use]
    pub fn hit_test_vector_world(
        &self,
        id: NodeId,
        point: Point,
        tolerance: f32,
    ) -> Option<VectorHit> {
        self.document.hit_test_vector_world(id, point, tolerance)
    }

    /// Finds the closest segment point using local coordinates.
    #[must_use]
    pub fn vector_path_point_local(&self, id: NodeId, point: Point) -> Option<VectorSegmentHit> {
        self.document.vector_path_point_local(id, point)
    }

    /// Finds the closest segment point using world coordinates.
    #[must_use]
    pub fn vector_path_point_world(&self, id: NodeId, point: Point) -> Option<VectorSegmentHit> {
        self.document.vector_path_point_world(id, point)
    }

    /// Places a pen anchor at `point` and returns the active path node.
    pub fn pen_click(&mut self, point: Point) -> Result<NodeId, EditorError> {
        if !point.is_finite() {
            return Err(EditorError::InvalidValue {
                field: "point",
                reason: "pen point must be finite".to_owned(),
            });
        }
        let active = self
            .pen
            .active_node
            .filter(|id| self.document.contains(*id));
        if let Some(id) = active {
            let last = self.pen.last_vertex.unwrap_or(0);
            let new_index = self.with_tx("Pen add point", None, |tx| {
                let previous = tx
                    .document()
                    .vector_network(id)
                    .and_then(|network| network.vertices.get(last).copied());
                let new_index = tx.add_vector_vertex(id, point.x, point.y)?;
                let controls = match previous {
                    Some(vertex) => {
                        if let Some(handle) = vertex.handle_out
                            && handle.x.hypot(handle.y) > 1.0e-6
                        {
                            VectorSegmentControls::Cubic {
                                control1: Point::new(vertex.x + handle.x, vertex.y + handle.y),
                                control2: point,
                            }
                        } else {
                            VectorSegmentControls::Line
                        }
                    }
                    None => VectorSegmentControls::Line,
                };
                tx.add_vector_segment(id, VectorSegment::new(last, new_index, controls))?;
                if let Some(bounds) = tx
                    .document()
                    .vector_network(id)
                    .and_then(VectorNetwork::bounds)
                {
                    tx.resize(id, bounds.width.max(1.0), bounds.height.max(1.0))?;
                }
                Ok((new_index, None))
            })?;
            self.pen.last_vertex = Some(new_index);
            return Ok(id);
        }
        let mut network = VectorNetwork::new();
        let index = network
            .add_vertex(open_pencil_graph::VectorVertex::new(point.x, point.y))
            .map_err(|error| invalid_vector(&error))?;
        let page = self.current_page()?;
        let id = self.with_tx("Pen start path", None, |tx| {
            let id = tx.create_node(Some(page), NodeKind::Vector, "Vector")?;
            tx.set_transform(
                id,
                Transform::new(0.0, 0.0, point.x.max(1.0), point.y.max(1.0)),
            )?;
            if let Some(stroke) = default_stroke_for_kind(NodeKind::Vector) {
                tx.set_strokes(id, vec![stroke])?;
            }
            tx.set_vector_network(id, Some(network))?;
            Ok((id, Some(vec![id])))
        })?;
        self.pen = PenState {
            active_node: Some(id),
            last_vertex: Some(index),
        };
        Ok(id)
    }

    /// Sets the outgoing and incoming handles of the last pen anchor while dragging.
    pub fn pen_drag(&mut self, point: Point) -> Result<(), EditorError> {
        if !point.is_finite() {
            return Err(EditorError::InvalidValue {
                field: "point",
                reason: "pen drag point must be finite".to_owned(),
            });
        }
        let Some(id) = self.pen.active_node else {
            return Err(EditorError::InvalidOperation(
                "pen drag requires an active path".to_owned(),
            ));
        };
        let Some(index) = self.pen.last_vertex.filter(|vertex| {
            self.document
                .vector_network(id)
                .is_some_and(|network| *vertex < network.vertices.len())
        }) else {
            return Err(EditorError::InvalidOperation(
                "pen drag requires an active vertex".to_owned(),
            ));
        };
        let position = self
            .document
            .vector_network(id)
            .and_then(|network| network.vertices.get(index))
            .map(|vertex| vertex.point())
            .ok_or_else(|| EditorError::InvalidOperation("pen vertex is missing".to_owned()))?;
        let handle = Point::new(point.x - position.x, point.y - position.y);
        self.with_tx("Pen drag handle", None, |tx| {
            tx.set_vector_vertex_handles(
                id,
                index,
                Some(Point::new(-handle.x, -handle.y)),
                Some(handle),
                Some(VertexType::Mirrored),
            )?;
            Ok(((), None))
        })
    }

    /// Closes the active pen path, clears pen state, and returns its node.
    pub fn pen_close(&mut self) -> Result<Option<NodeId>, EditorError> {
        let Some(id) = self.pen.active_node else {
            return Ok(None);
        };
        if self.document.contains(id) {
            self.with_tx("Pen close path", None, |tx| {
                tx.close_vector_path(id)?;
                Ok(((), Some(vec![id])))
            })?;
        }
        self.pen = PenState::default();
        Ok(Some(id))
    }

    /// Cancels the active pen path without changing the document.
    pub fn pen_cancel(&mut self) {
        self.pen = PenState::default();
    }
}

fn invalid_vector(error: &VectorError) -> EditorError {
    EditorError::InvalidValue {
        field: "vector_network",
        reason: error.to_string(),
    }
}
