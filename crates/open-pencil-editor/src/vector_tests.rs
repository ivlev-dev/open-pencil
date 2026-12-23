//! Tests for vector editing commands, hit testing, and pen tool state.

use open_pencil_graph::{
    DataValue, DocumentKind, NodeKind, Point, Rect, SegmentKind, VectorNetwork, VectorSegment,
    VectorSegmentControls, VertexType,
};

use crate::*;

#[test]
fn vector_network_commands_validate_and_undo() {
    let mut editor = Editor::new(DocumentKind::Design);
    let id = editor
        .create_vector_path_from_svg("Path", "M 0 0 L 40 0 L 40 40 Z")
        .unwrap();
    assert_eq!(editor.selection(), &[id]);
    let node = editor.document().get(id).unwrap();
    assert_eq!(node.kind, NodeKind::Vector);
    assert_eq!(node.transform.width, 40.0);
    assert_eq!(node.transform.height, 40.0);
    assert!(matches!(
        node.plugin_data.get("svg.path"),
        Some(DataValue::String(_))
    ));

    editor.move_vector_vertex(id, 1, 60.0, 10.0).unwrap();
    assert_eq!(
        editor.vector_network(id).unwrap().vertices[1].point(),
        Point::new(60.0, 10.0)
    );
    assert!(editor.undo().unwrap());
    assert_eq!(
        editor.vector_network(id).unwrap().vertices[1].point(),
        Point::new(40.0, 0.0)
    );
    assert!(editor.redo().unwrap());

    let vertex = editor.add_vector_vertex(id, 10.0, 20.0).unwrap();
    editor
        .add_vector_segment(id, VectorSegment::line(0, vertex))
        .unwrap();
    editor
        .set_vector_vertex_handles(
            id,
            vertex,
            Some(Point::new(-5.0, 0.0)),
            Some(Point::new(5.0, 0.0)),
            Some(VertexType::Mirrored),
        )
        .unwrap();
    assert_eq!(
        editor.vector_network(id).unwrap().vertices[vertex].handle_out,
        Some(Point::new(5.0, 0.0))
    );
    editor
        .set_vector_segment_controls(
            id,
            0,
            VectorSegmentControls::Cubic {
                control1: Point::new(10.0, 0.0),
                control2: Point::new(20.0, 0.0),
            },
        )
        .unwrap();
    assert!(matches!(
        editor.vector_network(id).unwrap().segments[0].controls,
        VectorSegmentControls::Cubic { .. }
    ));
    editor.convert_vector_path(id, SegmentKind::Line).unwrap();
    assert!(
        editor
            .vector_network(id)
            .unwrap()
            .segments
            .iter()
            .all(|segment| segment.controls == VectorSegmentControls::Line)
    );

    editor
        .scale_vector_network(id, 2.0, 2.0, Point::ZERO)
        .unwrap();
    assert_eq!(
        editor.vector_network(id).unwrap().vertices[1].point(),
        Point::new(120.0, 20.0)
    );
    editor.rotate_vector_network(id, 90.0, Point::ZERO).unwrap();
    editor.translate_vector_network(id, 10.0, 5.0).unwrap();
    editor.remove_vector_vertex(id, vertex).unwrap();
    editor.set_vector_path(id, "M 0 0 L 30 0 L 30 30").unwrap();
    assert!(editor.close_vector_path(id).unwrap());
    assert!(!editor.close_vector_path(id).unwrap());
    assert!(editor.undo().unwrap());
    let network = editor.vector_network(id).unwrap().clone();
    assert_eq!(network.segments.len(), 2);
    assert_eq!(
        editor
            .document()
            .get(id)
            .unwrap()
            .plugin_data
            .get("svg.path")
            .cloned()
            .unwrap(),
        DataValue::String(network.to_svg_path())
    );
    let parsed = VectorNetwork::from_svg_path("M 0 0 L 10 10").unwrap();
    editor.set_vector_network(id, parsed).unwrap();
    editor.clear_vector_network(id).unwrap();
    assert!(editor.vector_network(id).is_none());
    editor.undo().unwrap();
    assert!(editor.vector_network(id).is_some());
    editor.document().validate().unwrap();
}

#[test]
fn vector_commands_report_invalid_indices_and_networks() {
    let mut editor = Editor::new(DocumentKind::Design);
    let id = editor
        .create_vector_path_from_svg("Path", "M 0 0 L 10 0")
        .unwrap();
    assert!(matches!(
        editor.remove_vector_vertex(id, 9),
        Err(EditorError::Document(
            open_pencil_graph::DocumentError::InvalidValue { .. }
        ))
    ));
    assert!(matches!(
        editor.move_vector_vertex(id, 0, f32::NAN, 0.0),
        Err(EditorError::Document(
            open_pencil_graph::DocumentError::InvalidValue { .. }
        ))
    ));
    assert!(matches!(
        editor.create_vector_path_from_svg("Bad", "not a path"),
        Err(EditorError::InvalidValue { .. })
    ));
    assert!(matches!(
        editor.set_vector_path(id, "M 1"),
        Err(EditorError::InvalidValue { .. })
    ));
    let rect = editor
        .add_shape(NodeKind::Rectangle, Rect::new(0.0, 0.0, 10.0, 10.0))
        .unwrap();
    assert!(
        editor
            .set_vector_network(rect, VectorNetwork::new())
            .is_err()
    );
}

#[test]
fn hit_testing_and_path_point_use_local_and_world_space() {
    let mut editor = Editor::new(DocumentKind::Design);
    let id = editor
        .create_vector_path_from_svg("Path", "M 0 0 C 10 0 20 10 20 20")
        .unwrap();
    editor.move_node_to(id, 50.0, 30.0).unwrap();
    editor.resize_node(id, 20.0, 20.0).unwrap();
    let local = Point::new(20.0, 20.0);
    let hit = editor.hit_test_vector_local(id, local, 1.0).unwrap();
    assert_eq!(hit.kind, open_pencil_graph::VectorHitKind::Vertex(1));
    let world = editor
        .document()
        .get(id)
        .unwrap()
        .transform
        .local_to_world_point(local);
    let world_hit = editor.hit_test_vector_world(id, world, 1.0).unwrap();
    assert_eq!(world_hit.kind, hit.kind);
    let point = editor
        .vector_path_point_local(id, Point::new(10.0, 10.0))
        .expect("nearest point");
    assert!(point.distance.is_finite());
    assert_eq!(point.segment, 0);
}

#[test]
fn pen_tool_builds_curved_closed_paths() {
    let mut editor = Editor::new(DocumentKind::Design);
    editor.set_tool(Tool::Pen);
    let id = editor.pen_click(Point::new(0.0, 0.0)).unwrap();
    assert!(editor.pen_state().is_active());
    editor.pen_drag(Point::new(10.0, 0.0)).unwrap();
    let same = editor.pen_click(Point::new(40.0, 20.0)).unwrap();
    assert_eq!(id, same);
    editor.pen_drag(Point::new(50.0, 30.0)).unwrap();
    editor.pen_click(Point::new(0.0, 40.0)).unwrap();
    let closed = editor.pen_close().unwrap();
    assert_eq!(closed, Some(id));
    assert!(!editor.pen_state().is_active());
    let network = editor.vector_network(id).unwrap();
    assert_eq!(network.vertices.len(), 3);
    assert_eq!(network.segments.len(), 3);
    assert!(matches!(
        network.segments[0].controls,
        VectorSegmentControls::Cubic { .. }
    ));
    assert_eq!(network.vertices[0].vertex_type, VertexType::Mirrored);
    assert!(editor.undo().unwrap());
    assert_eq!(editor.vector_network(id).unwrap().segments.len(), 2);
    editor.pen_cancel();
    assert!(!editor.pen_state().is_active());
    editor.document().validate().unwrap();
}
