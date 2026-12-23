//! Unit tests for vector networks, SVG path conversion, editing, and hit testing.

use crate::*;

fn vector_doc() -> (Document, NodeId) {
    let mut doc = Document::new(DocumentKind::Design);
    let page = doc.default_page().unwrap();
    let network = VectorNetwork::from_svg_path("M 0 0 L 40 0 L 40 40 L 0 40 Z").unwrap();
    let (id, _) = doc.create_vector_path(page, "Vector", network).unwrap();
    (doc, id)
}

#[test]
fn parses_and_writes_svg_paths_with_curves_and_arcs() {
    let network = VectorNetwork::from_svg_path(
        "M 0 0 L 10 0 C 20 0 20 10 10 10 Q 0 10 0 0 Z M 30 0 A 10 10 0 0 1 50 0",
    )
    .unwrap();
    network.validate().unwrap();
    assert_eq!(network.vertices.len(), 7);
    assert_eq!(network.segments.len(), 6);
    let commands = network.to_path_commands();
    assert!(
        commands
            .iter()
            .any(|command| matches!(command, VectorPathCommand::Cubic { .. }))
    );
    assert!(
        commands
            .iter()
            .any(|command| matches!(command, VectorPathCommand::Close))
    );
    let svg = network.to_svg_path();
    assert!(svg.contains('M'));
    assert!(svg.contains('C'));
    assert!(svg.contains('Z'));
    let round_trip = VectorNetwork::from_svg_path(&svg).unwrap();
    assert_eq!(round_trip.vertices.len(), network.vertices.len());
    assert_eq!(round_trip.segments.len(), network.segments.len());
}

#[test]
fn rejects_invalid_svg_paths_and_out_of_range_segments() {
    assert!(matches!(
        VectorNetwork::from_svg_path("X 1 2"),
        Err(VectorError::InvalidPath)
    ));
    assert!(matches!(
        VectorNetwork::from_svg_path("M 1"),
        Err(VectorError::InvalidPath)
    ));
    let mut network = VectorNetwork::new();
    network.add_vertex(VectorVertex::new(0.0, 0.0)).unwrap();
    assert!(matches!(
        network.add_segment(VectorSegment::line(0, 1)),
        Err(VectorError::VertexOutOfRange { .. })
    ));
    assert!(matches!(
        network.add_segment(VectorSegment::line(0, 0)),
        Err(VectorError::SelfLoop { .. })
    ));
    let mut nan = VectorNetwork::new();
    assert!(matches!(
        nan.add_vertex(VectorVertex::new(f32::NAN, 0.0)),
        Err(VectorError::NonFiniteVertex { .. })
    ));
}

#[test]
fn editing_vertices_segments_handles_and_geometry_records_undo() {
    let (mut doc, id) = vector_doc();
    let initial = doc.vector_network(id).unwrap().clone();
    assert_eq!(initial.vertices.len(), 4);
    assert_eq!(initial.segments.len(), 4);
    let plugin = doc.get(id).unwrap().plugin_data.get("svg.path").cloned();
    assert!(matches!(plugin, Some(DataValue::String(_))));

    let changes = doc
        .move_vector_vertex(id, 1, Point::new(60.0, -10.0))
        .unwrap();
    assert!(!changes.is_empty());
    let moved_segments_len = doc.vector_network(id).unwrap().segments.len();
    assert_eq!(
        doc.vector_network(id).unwrap().vertices[1].point(),
        Point::new(60.0, -10.0)
    );
    assert!(doc.revert(&changes).is_ok());
    assert_eq!(
        doc.vector_network(id).unwrap().vertices[1].point(),
        Point::new(40.0, 0.0)
    );
    assert!(doc.apply(&changes).is_ok());
    assert_eq!(
        doc.vector_network(id).unwrap().vertices[1].point(),
        Point::new(60.0, -10.0)
    );
    let svg = doc
        .get(id)
        .unwrap()
        .plugin_data
        .get("svg.path")
        .cloned()
        .unwrap();
    let DataValue::String(text) = svg else {
        panic!("expected svg path string");
    };
    assert!(text.contains("60"));

    doc.add_vector_vertex(id, 20.0, 20.0).unwrap();
    let index = doc
        .add_vector_segment(id, VectorSegment::line(0, 4))
        .unwrap()
        .0;
    assert_eq!(index, moved_segments_len);
    doc.set_vector_vertex_handles(
        id,
        2,
        Some(Point::new(-5.0, 0.0)),
        Some(Point::new(5.0, 0.0)),
        Some(VertexType::Mirrored),
    )
    .unwrap();
    let with_handles = doc.vector_network(id).unwrap().clone();
    assert_eq!(with_handles.vertices[2].vertex_type, VertexType::Mirrored);
    assert_eq!(
        with_handles.vertices[2].handle_in,
        Some(Point::new(-5.0, 0.0))
    );
    assert!(
        with_handles
            .segments
            .iter()
            .any(|segment| matches!(segment.controls, VectorSegmentControls::Cubic { .. }))
    );

    doc.convert_vector_segment(id, 0, SegmentKind::Cubic)
        .unwrap();
    let converted = doc.vector_network(id).unwrap().clone();
    assert!(matches!(
        converted.segments[0].controls,
        VectorSegmentControls::Cubic { .. }
    ));
    doc.convert_vector_segment(id, 0, SegmentKind::Quadratic)
        .unwrap();
    assert!(matches!(
        doc.vector_network(id).unwrap().segments[0].controls,
        VectorSegmentControls::Quadratic { .. }
    ));
    doc.convert_vector_segment(id, 0, SegmentKind::Line)
        .unwrap();
    assert_eq!(
        doc.vector_network(id).unwrap().segments[0].controls,
        VectorSegmentControls::Line
    );

    assert!(doc.get(id).unwrap().vector_network.is_some());
    doc.validate().unwrap();
}

#[test]
fn close_scale_rotate_translate_and_bounds_work() {
    let mut network = VectorNetwork::from_svg_path("M 0 0 L 10 0 L 10 10").unwrap();
    assert_eq!(network.bounds(), Some(Rect::new(0.0, 0.0, 10.0, 10.0)));
    assert!(network.close_path().unwrap());
    assert!(!network.close_path().unwrap());
    assert_eq!(network.segments.len(), 3);
    network.scale(2.0, 3.0, Point::ZERO).unwrap();
    assert_eq!(network.vertices[1].point(), Point::new(20.0, 0.0));
    assert_eq!(network.vertices[2].point(), Point::new(20.0, 30.0));
    network.rotate(90.0, Point::ZERO).unwrap();
    assert!(network.vertices[1].point().x.abs() < 1.0e-3);
    assert!((network.vertices[1].point().y - 20.0).abs() < 1.0e-3);
    network.translate(5.0, -5.0).unwrap();
    assert!(network.vertices[0].point().x >= 4.0);
}

#[test]
fn hit_testing_and_nearest_point_cover_vertices_handles_and_curves() {
    let network = VectorNetwork::from_svg_path("M 0 0 C 10 0 20 10 20 20").unwrap();
    let exact_vertex = network.hit_test(Point::new(0.0, 0.0), 2.0).unwrap();
    assert_eq!(exact_vertex.kind, VectorHitKind::Vertex(0));
    let handle = network.vertices[1].handle_in.unwrap();
    let handle_point = Point::new(
        network.vertices[1].x + handle.x,
        network.vertices[1].y + handle.y,
    );
    let handle_hit = network.hit_test(handle_point, 2.0).unwrap();
    assert!(matches!(
        handle_hit.kind,
        VectorHitKind::HandleIn(1) | VectorHitKind::Vertex(1) | VectorHitKind::Segment(0)
    ));
    let nearest = network.nearest_segment(Point::new(10.0, 10.0)).unwrap();
    assert_eq!(nearest.segment, 0);
    assert!(nearest.distance.is_finite());
    let flattened = network.flatten(1.0);
    assert_eq!(flattened.len(), 1);
    assert!(flattened[0].len() > 2);
}

#[test]
fn document_world_hit_testing_applies_node_transform() {
    let (mut doc, id) = vector_doc();
    doc.set_transform(
        id,
        Transform::new(100.0, 50.0, 40.0, 40.0).with_rotation(90.0),
    )
    .unwrap();
    let node = doc.get(id).unwrap();
    let local = Point::new(40.0, 0.0);
    let world = node.transform.local_to_world_point(local);
    let hit = doc.hit_test_vector_world(id, world, 1.0).unwrap();
    assert!(matches!(hit.kind, VectorHitKind::Vertex(1)));
    let local_hit = doc.hit_test_vector_local(id, local, 1.0).unwrap();
    assert_eq!(local_hit.kind, VectorHitKind::Vertex(1));
    let point = doc
        .vector_path_point_world(id, world)
        .expect("nearest path point");
    assert!(point.distance < 1.0e-3);
}

#[test]
fn creates_normalized_vector_paths_and_rejects_non_vector_nodes() {
    let mut doc = Document::new(DocumentKind::Design);
    let page = doc.default_page().unwrap();
    let network = VectorNetwork::from_svg_path("M 10 20 L 30 20 L 30 50 Z").unwrap();
    let (id, changes) = doc.create_vector_path(page, "Normalized", network).unwrap();
    assert!(!changes.is_empty());
    let node = doc.get(id).unwrap();
    assert_eq!(node.kind, NodeKind::Vector);
    assert_eq!(node.transform.x, 10.0);
    assert_eq!(node.transform.y, 20.0);
    assert_eq!(node.transform.width, 20.0);
    assert_eq!(node.transform.height, 30.0);
    assert_eq!(
        doc.vector_network(id).unwrap().vertices[0].point(),
        Point::new(0.0, 0.0)
    );
    let rect = doc
        .create_node(Some(page), NodeKind::Rectangle, "Rect")
        .unwrap()
        .0;
    assert!(matches!(
        doc.set_vector_network(rect, Some(VectorNetwork::new())),
        Err(DocumentError::UnsupportedForKind { .. })
    ));
    let network_json = serde_json::to_string(&network_to_json(id, &doc)).unwrap();
    let decoded: VectorNetwork = serde_json::from_str(&network_json).unwrap();
    decoded.validate().unwrap();
}

fn network_to_json(id: NodeId, doc: &Document) -> VectorNetwork {
    doc.vector_network(id).unwrap().clone()
}
