//! Unit tests for the document graph.

use std::sync::Arc;
use std::time::Instant;

use smol_str::SmolStr;

use crate::*;

fn page_of(doc: &Document) -> NodeId {
    doc.default_page().unwrap()
}

#[derive(Debug, PartialEq)]
struct LogicalState {
    kind: DocumentKind,
    name: String,
    pages: Vec<NodeId>,
    nodes: Vec<Node>,
}

fn logical_state(doc: &Document) -> LogicalState {
    let mut nodes: Vec<Node> = doc.nodes().cloned().collect();
    nodes.sort_by_key(|node| node.id);
    LogicalState {
        kind: doc.kind(),
        name: doc.name().to_owned(),
        pages: doc.pages().to_vec(),
        nodes,
    }
}

fn rich_document() -> Document {
    let mut doc = Document::new_named(DocumentKind::Design, "Rich");
    let page = page_of(&doc);
    let mut tx = doc.transaction();
    let frame = tx
        .create_node(Some(page), NodeKind::Frame, "Frame")
        .unwrap();
    tx.set_transform(frame, Transform::new(10.0, 20.0, 300.0, 200.0))
        .unwrap();
    tx.set_fills(
        frame,
        vec![
            Paint {
                kind: PaintKind::LinearGradient {
                    stops: vec![
                        GradientStop {
                            position: 0.0,
                            color: Color::from_rgb8(255, 0, 0),
                        },
                        GradientStop {
                            position: 1.0,
                            color: Color::from_rgb8(0, 0, 255),
                        },
                    ],
                    from: Point::new(0.0, 0.0),
                    to: Point::new(1.0, 0.0),
                },
                opacity: 0.8,
                visible: true,
            },
            Paint {
                kind: PaintKind::RadialGradient {
                    stops: vec![GradientStop {
                        position: 0.5,
                        color: Color::WHITE,
                    }],
                    center: Point::new(0.5, 0.5),
                    radius: 0.5,
                },
                opacity: 1.0,
                visible: true,
            },
            Paint {
                kind: PaintKind::Image(ImagePaint {
                    image_ref: "sha256:abc".into(),
                    scale_mode: ImageScaleMode::Fill,
                    adjustments: Default::default(),
                }),
                opacity: 1.0,
                visible: true,
            },
        ],
    )
    .unwrap();
    tx.set_strokes(frame, vec![Stroke::solid(Color::BLACK, 2.0)])
        .unwrap();
    tx.set_effects(
        frame,
        vec![
            Effect::DropShadow(BoxShadow {
                color: Color::from_rgba8(0, 0, 0, 64),
                offset: Point::new(0.0, 4.0),
                blur: 8.0,
                spread: 0.0,
                visible: true,
            }),
            Effect::LayerBlur(Blur {
                radius: 2.0,
                visible: true,
            }),
            Effect::BackgroundBlur(Blur {
                radius: 12.0,
                visible: true,
            }),
        ],
    )
    .unwrap();
    tx.set_corner_radius(frame, CornerRadii::uniform(8.0))
        .unwrap();
    tx.set_opacity(frame, 0.75).unwrap();
    tx.set_blend_mode(frame, BlendMode::Multiply).unwrap();
    tx.set_layout(
        frame,
        AutoLayout {
            mode: LayoutMode::Grid,
            gap: 4.0,
            row_gap: 6.0,
            column_gap: 8.0,
            padding: Padding::uniform(12.0),
            primary_align: PrimaryAxisAlign::Center,
            counter_align: CounterAxisAlign::Stretch,
            wrap: true,
            horizontal_sizing: SizingMode::Fill,
            vertical_sizing: SizingMode::Hug,
            grid_columns: 3,
            grid_rows: 2,
        },
    )
    .unwrap();
    tx.set_clip_content(frame, true).unwrap();
    tx.set_plugin_value(
        frame,
        "openpencil:meta",
        DataValue::Object(
            [(SmolStr::new("version"), DataValue::Number(2.0))]
                .into_iter()
                .collect(),
        ),
    )
    .unwrap();
    tx.set_source(
        frame,
        Some(SourceMetadata {
            format: "fig".into(),
            external_id: Some("1:2".into()),
            raw: Some(Box::new(DataValue::Array(vec![
                DataValue::Bool(true),
                DataValue::Null,
                DataValue::String("raw".to_owned()),
            ]))),
        }),
    )
    .unwrap();

    let text = tx
        .create_node(Some(frame), NodeKind::Text, "Label")
        .unwrap();
    tx.set_text(
        text,
        TextPayload {
            content: Arc::from("Hello"),
            font_size: 18.0,
            font_weight: 600,
            italic: true,
            letter_spacing: 0.5,
            line_height: Some(24.0),
            align: TextAlign::Center,
            vertical_align: VerticalAlign::Center,
            wrap: TextWrap::Word,
            auto_resize: TextAutoResize::Height,
            ..TextPayload::default()
        },
    )
    .unwrap();

    let sticky = tx
        .create_node(Some(page), NodeKind::Sticky, "Note")
        .unwrap();
    tx.set_text(sticky, TextPayload::with_content("Remember the milk"))
        .unwrap();

    let component_set = tx
        .create_node(Some(page), NodeKind::ComponentSet, "Buttons")
        .unwrap();
    let component = tx
        .create_node(Some(component_set), NodeKind::Component, "Primary")
        .unwrap();
    tx.set_component_set_id(component, Some(component_set))
        .unwrap();
    let instance = tx
        .create_node(Some(page), NodeKind::Instance, "Primary Instance")
        .unwrap();
    tx.set_component_id(instance, Some(component)).unwrap();
    let second_page = tx.create_page("Second").unwrap();
    let slide = tx
        .create_node(Some(second_page), NodeKind::Slide, "Slide 1")
        .unwrap();
    tx.resize(slide, 1280.0, 720.0).unwrap();
    tx.commit().unwrap();
    doc.validate().unwrap();
    doc
}

#[test]
fn node_id_and_document_kind_round_trip() {
    let id = NodeId {
        index: 42,
        generation: 7,
    };
    assert_eq!(id.index(), 42);
    assert_eq!(id.generation(), 7);
    assert_eq!(id.to_string(), "n42(g7)");
    let json = serde_json::to_string(&id).unwrap();
    assert_eq!(json, r#"{"index":42,"generation":7}"#);
    let decoded: NodeId = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, id);
    let postcard = postcard::to_allocvec(&id).unwrap();
    assert_eq!(postcard::from_bytes::<NodeId>(&postcard).unwrap(), id);

    for (kind, expected) in [
        (DocumentKind::Design, "\"design\""),
        (DocumentKind::Board, "\"board\""),
        (DocumentKind::Slides, "\"slides\""),
    ] {
        let json = serde_json::to_string(&kind).unwrap();
        assert_eq!(json, expected);
        let decoded: DocumentKind = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, kind);
    }
    assert_eq!(DocumentKind::default(), DocumentKind::Design);
}

#[test]
fn document_starts_with_a_valid_page() {
    let doc = Document::new(DocumentKind::Design);
    assert_eq!(doc.kind(), DocumentKind::Design);
    assert_eq!(doc.name(), "Untitled");
    assert_eq!(doc.revision(), 0);
    assert_eq!(doc.pages().len(), 1);
    let page = page_of(&doc);
    let node = doc.get(page).unwrap();
    assert_eq!(node.kind, NodeKind::Canvas);
    assert_eq!(node.name, "Page 1");
    assert!(node.is_page());
    assert_eq!(doc.node_count(), 1);
    doc.validate().unwrap();
}

#[test]
fn create_query_and_properties() {
    let mut doc = Document::new(DocumentKind::Design);
    let page = page_of(&doc);
    let mut tx = doc.transaction();
    let frame = tx
        .create_node(Some(page), NodeKind::Frame, "Frame")
        .unwrap();
    let first = tx
        .create_node(Some(frame), NodeKind::Rectangle, "First")
        .unwrap();
    let second = tx
        .create_node(Some(frame), NodeKind::Ellipse, "Second")
        .unwrap();
    let text = tx.create_node(Some(page), NodeKind::Text, "Text").unwrap();
    let changes = tx.commit().unwrap();
    assert_eq!(changes.len(), 4);
    assert_eq!(doc.node_count(), 5);

    assert_eq!(doc.parent(frame), Some(page));
    assert_eq!(doc.children(page).unwrap(), &[frame, text]);
    assert_eq!(doc.children(frame).unwrap(), &[first, second]);
    assert_eq!(doc.ancestors(first), vec![frame, page]);
    assert_eq!(doc.page_of(first), Some(page));
    assert_eq!(doc.page_of(text), Some(page));
    assert_eq!(doc.page_of(page), Some(page));
    assert!(doc.is_ancestor(frame, first));
    assert!(!doc.is_ancestor(first, frame));
    assert_eq!(
        doc.subtree_ids(page),
        vec![page, frame, first, second, text]
    );
    assert_eq!(doc.subtree_ids(frame), vec![frame, first, second]);

    let text_node = doc.get(text).unwrap();
    assert_eq!(text_node.kind, NodeKind::Text);
    assert!(text_node.text.is_some());
    assert_eq!(text_node.transform.width, 100.0);
    assert_eq!(text_node.transform.height, 24.0);
    assert_eq!(doc.get(second).unwrap().transform.width, 100.0);
    assert_eq!(doc.get(first).unwrap().kind.default_name(), "Rectangle");
    doc.validate().unwrap();

    let renamed = doc.rename(first, "Renamed").unwrap();
    assert_eq!(renamed.len(), 1);
    assert_eq!(doc.get(first).unwrap().name, "Renamed");
    let moved = doc.move_by(first, 15.0, -5.0).unwrap();
    assert_eq!(moved.len(), 1);
    assert_eq!(doc.get(first).unwrap().transform.x, 15.0);
    assert_eq!(doc.get(first).unwrap().transform.y, -5.0);
    let resized = doc.resize(first, 200.0, 80.0).unwrap();
    assert_eq!(resized.len(), 1);
    assert_eq!(doc.get(first).unwrap().transform.width, 200.0);
    assert_eq!(doc.get(first).unwrap().transform.height, 80.0);
    let hidden = doc.set_visible(first, false).unwrap();
    assert_eq!(hidden.len(), 1);
    assert!(!doc.get(first).unwrap().visible);
    let locked = doc.set_locked(first, true).unwrap();
    assert_eq!(locked.len(), 1);
    assert!(doc.get(first).unwrap().locked);
    doc.set_text_content(text, "Updated").unwrap();
    assert_eq!(
        doc.get(text)
            .unwrap()
            .text
            .as_ref()
            .unwrap()
            .content
            .as_ref(),
        "Updated"
    );
    doc.validate().unwrap();
}

#[test]
fn no_op_updates_produce_empty_changesets() {
    let mut doc = Document::new(DocumentKind::Design);
    let page = page_of(&doc);
    let (node, _) = doc
        .create_node(Some(page), NodeKind::Rectangle, "Rect")
        .unwrap();
    assert!(doc.rename(node, "Rect").unwrap().is_empty());
    assert!(doc.move_by(node, 0.0, 0.0).unwrap().is_empty());
    assert!(doc.set_visible(node, true).unwrap().is_empty());
    assert!(doc.set_locked(node, false).unwrap().is_empty());
    assert!(doc.resize(node, 100.0, 100.0).unwrap().is_empty());
    assert!(doc.set_fills(node, Vec::new()).unwrap().is_empty());
    assert!(doc.set_strokes(node, Vec::new()).unwrap().is_empty());
    assert!(doc.set_effects(node, Vec::new()).unwrap().is_empty());
    let mut tx = doc.transaction();
    tx.set_plugin_data(node, PluginData::new()).unwrap();
    assert!(tx.commit().unwrap().is_empty());
    assert!(doc.set_source(node, None).unwrap().is_empty());
    assert_eq!(doc.revision(), 1);
    let (text, _) = doc
        .create_node(Some(page), NodeKind::Text, "Label")
        .unwrap();
    let revision = doc.revision();
    assert!(doc.set_text_content(text, "").unwrap().is_empty());
    assert_eq!(doc.revision(), revision);
    assert!(!doc.set_text_content(text, "Hello").unwrap().is_empty());
    assert!(doc.set_text_content(text, "Hello").unwrap().is_empty());
}

#[test]
fn transaction_rollback_and_drop_revert_everything() {
    let mut doc = Document::new(DocumentKind::Design);
    let page = page_of(&doc);
    let (frame, _) = doc
        .create_node(Some(page), NodeKind::Frame, "Frame")
        .unwrap();
    let (child, _) = doc
        .create_node(Some(frame), NodeKind::Frame, "Child")
        .unwrap();
    let revision_before = doc.revision();
    let before = logical_state(&doc);

    let mut tx = doc.transaction();
    let extra = tx
        .create_node(Some(page), NodeKind::Rectangle, "Extra")
        .unwrap();
    tx.rename(extra, "Extra 2").unwrap();
    assert_eq!(tx.pending_changes().len(), 2);
    assert!(tx.document().contains(extra));
    tx.rollback().unwrap();
    assert!(!doc.contains(extra));
    assert_eq!(doc.revision(), revision_before);
    assert_eq!(logical_state(&doc), before);

    {
        let mut tx = doc.transaction();
        let dropped = tx
            .create_node(Some(page), NodeKind::Ellipse, "Dropped")
            .unwrap();
        tx.resize(dropped, 5.0, 5.0).unwrap();
        // dropped without commit
    }
    assert_eq!(logical_state(&doc), before);
    assert_eq!(doc.revision(), revision_before);

    let result: Result<NodeId, DocumentError> = {
        let mut tx = doc.transaction();
        let temp = tx
            .create_node(Some(page), NodeKind::Rectangle, "Temp")
            .unwrap();
        tx.rename(temp, "Temp 2").unwrap();
        let error = tx.reparent(frame, child, 0).unwrap_err();
        assert_eq!(
            error,
            DocumentError::CycleDetected {
                node: frame,
                new_parent: child
            }
        );
        Err(error)
    };
    assert!(result.is_err());
    assert_eq!(logical_state(&doc), before);
    doc.validate().unwrap();
}

#[test]
fn changeset_apply_and_revert_restore_state() {
    let mut doc = Document::new(DocumentKind::Design);
    let page = page_of(&doc);
    let initial = logical_state(&doc);

    let mut tx = doc.transaction();
    let frame = tx
        .create_node(Some(page), NodeKind::Frame, "Frame")
        .unwrap();
    tx.resize(frame, 320.0, 180.0).unwrap();
    let child = tx
        .create_node(Some(frame), NodeKind::Rectangle, "Child")
        .unwrap();
    tx.set_fills(child, vec![Paint::solid(Color::from_rgb8(10, 20, 30))])
        .unwrap();
    tx.set_plugin_value(child, "k", DataValue::String("v".to_owned()))
        .unwrap();
    tx.set_source(
        child,
        Some(SourceMetadata {
            format: "fig".into(),
            external_id: None,
            raw: None,
        }),
    )
    .unwrap();
    let changes = tx.commit().unwrap();
    assert!(!changes.is_empty());
    let after = logical_state(&doc);
    let affected = changes.affected_nodes();
    assert!(affected.contains(&frame));
    assert!(affected.contains(&child));
    assert_eq!(doc.get(child).unwrap().fills.len(), 1);

    doc.revert(&changes).unwrap();
    assert_eq!(logical_state(&doc), initial);
    assert!(!doc.contains(frame));
    assert!(!doc.contains(child));

    doc.apply(&changes).unwrap();
    assert_eq!(logical_state(&doc), after);
    assert_eq!(doc.get(child).unwrap().fills.len(), 1);
    assert_eq!(
        doc.get(child).unwrap().plugin_data.get("k"),
        Some(&DataValue::String("v".to_owned()))
    );
    doc.validate().unwrap();

    // A changeset serialized to JSON and postcard applies identically after a revert.
    let json = serde_json::to_string(&changes).unwrap();
    let decoded: ChangeSet = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, changes);
    let bytes = postcard::to_allocvec(&changes).unwrap();
    let decoded: ChangeSet = postcard::from_bytes(&bytes).unwrap();
    assert_eq!(decoded, changes);
    doc.revert(&decoded).unwrap();
    assert_eq!(logical_state(&doc), initial);
    doc.apply(&decoded).unwrap();
    assert_eq!(logical_state(&doc), after);
}

#[test]
fn field_deltas_hold_only_affected_fields() {
    let mut doc = Document::new(DocumentKind::Design);
    let page = page_of(&doc);
    let (a, _) = doc
        .create_node(Some(page), NodeKind::Rectangle, "A")
        .unwrap();
    let (b, _) = doc
        .create_node(Some(page), NodeKind::Rectangle, "B")
        .unwrap();
    let changes = doc.rename(a, "A2").unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes.affected_nodes(), vec![a]);
    match &changes.changes[0] {
        Change::Field(field) => {
            assert_eq!(field.node, a);
            assert_eq!(field.before, NodeField::Name("A".into()));
            assert_eq!(field.after, NodeField::Name("A2".into()));
            assert!(
                field
                    .before
                    .matches(&Node::new(b, NodeKind::Rectangle, "A"))
            );
        }
        other => panic!("unexpected change {other:?}"),
    }
    doc.validate().unwrap();
}

#[test]
fn delete_subtree_is_reversible_with_same_ids() {
    let mut doc = Document::new(DocumentKind::Design);
    let page = page_of(&doc);
    let (frame, _) = doc
        .create_node(Some(page), NodeKind::Frame, "Frame")
        .unwrap();
    let (c1, _) = doc
        .create_node(Some(frame), NodeKind::Rectangle, "A")
        .unwrap();
    let (c2, _) = doc
        .create_node(Some(frame), NodeKind::Rectangle, "B")
        .unwrap();
    let before = logical_state(&doc);
    let (deleted, changes) = doc.delete_subtree(frame).unwrap();
    assert_eq!(deleted, 3);
    assert!(!doc.contains(frame));
    assert!(!doc.contains(c1));
    assert!(!doc.contains(c2));
    assert_eq!(doc.children(page).unwrap(), &[] as &[NodeId]);
    doc.validate().unwrap();

    doc.revert(&changes).unwrap();
    assert_eq!(logical_state(&doc), before);
    assert_eq!(doc.children(frame).unwrap(), &[c1, c2]);
    doc.validate().unwrap();

    doc.apply(&changes).unwrap();
    assert!(!doc.contains(frame));
    assert_eq!(doc.node_count(), 1);
    doc.validate().unwrap();
}

#[test]
fn reparent_reorder_and_validation_errors() {
    let mut doc = Document::new(DocumentKind::Design);
    let page = page_of(&doc);
    let mut tx = doc.transaction();
    let frame_a = tx.create_node(Some(page), NodeKind::Frame, "A").unwrap();
    let frame_b = tx.create_node(Some(page), NodeKind::Frame, "B").unwrap();
    let x = tx
        .create_node(Some(frame_a), NodeKind::Rectangle, "X")
        .unwrap();
    let y = tx
        .create_node(Some(frame_a), NodeKind::Rectangle, "Y")
        .unwrap();
    let z = tx
        .create_node(Some(frame_a), NodeKind::Rectangle, "Z")
        .unwrap();
    tx.commit().unwrap();
    let before = logical_state(&doc);

    let move_changes = doc.reparent(x, frame_b, 0).unwrap();
    assert_eq!(doc.parent(x), Some(frame_b));
    assert_eq!(doc.children(frame_a).unwrap(), &[y, z]);
    assert_eq!(doc.children(frame_b).unwrap(), &[x]);

    let reorder_changes = doc.reorder(z, 0).unwrap();
    assert_eq!(doc.children(frame_a).unwrap(), &[z, y]);

    doc.revert(&reorder_changes).unwrap();
    doc.revert(&move_changes).unwrap();
    assert_eq!(logical_state(&doc), before);

    let combined = {
        let mut tx = doc.transaction();
        tx.reparent(x, frame_b, 0).unwrap();
        tx.reorder(z, 0).unwrap();
        tx.reparent(y, frame_b, 1).unwrap();
        tx.commit().unwrap()
    };
    assert_eq!(doc.children(frame_a).unwrap(), &[z]);
    assert_eq!(doc.children(frame_b).unwrap(), &[x, y]);
    let after = logical_state(&doc);
    doc.revert(&combined).unwrap();
    assert_eq!(logical_state(&doc), before);
    doc.apply(&combined).unwrap();
    assert_eq!(logical_state(&doc), after);

    assert!(matches!(
        doc.reparent(frame_a, frame_a, 0),
        Err(DocumentError::CycleDetected { .. })
    ));
    let (nested, _) = doc
        .create_node(Some(frame_a), NodeKind::Frame, "Nested")
        .unwrap();
    assert!(matches!(
        doc.reparent(frame_a, nested, 0),
        Err(DocumentError::CycleDetected { .. })
    ));
    assert!(matches!(
        doc.reparent(frame_a, z, 0),
        Err(DocumentError::NotAContainer { .. })
    ));
    assert!(matches!(
        doc.reparent(page, frame_a, 0),
        Err(DocumentError::CannotReparentPage(_))
    ));
    assert!(matches!(
        doc.reparent(x, z, 0),
        Err(DocumentError::NotAContainer { .. })
    ));
    assert!(matches!(
        doc.reparent(x, frame_b, 99),
        Err(DocumentError::InvalidChildIndex { .. })
    ));
    let missing = NodeId::new(9999, 7);
    assert_eq!(
        doc.reparent(missing, frame_b, 0).unwrap_err(),
        DocumentError::NodeNotFound(missing)
    );
    assert!(matches!(
        doc.reparent(page, frame_b, 0),
        Err(DocumentError::CannotReparentPage(_))
    ));
    doc.validate().unwrap();
}

#[test]
fn top_level_moves_do_not_mutate_pages() {
    let mut doc = Document::new(DocumentKind::Design);
    let page = page_of(&doc);
    let (a, _) = doc
        .create_node(Some(page), NodeKind::Rectangle, "A")
        .unwrap();
    let (b, _) = doc
        .create_node(Some(page), NodeKind::Rectangle, "B")
        .unwrap();
    doc.reparent(a, page, 1).unwrap();
    assert_eq!(doc.children(page).unwrap(), &[b, a]);
    let changed = doc.bring_to_front(b).unwrap();
    assert_eq!(doc.children(page).unwrap(), &[a, b]);
    doc.revert(&changed).unwrap();
    assert_eq!(doc.children(page).unwrap(), &[b, a]);
    let changed = doc.send_to_back(a).unwrap();
    assert_eq!(doc.children(page).unwrap(), &[a, b]);
    doc.revert(&changed).unwrap();
    assert_eq!(doc.children(page).unwrap(), &[b, a]);
    doc.validate().unwrap();
}

#[test]
fn arena_reuses_slots_with_new_generations() {
    let mut doc = Document::new(DocumentKind::Design);
    let page = page_of(&doc);
    let (old, _) = doc
        .create_node(Some(page), NodeKind::Rectangle, "Old")
        .unwrap();
    doc.delete_subtree(old).unwrap();
    let (replacement, _) = doc
        .create_node(Some(page), NodeKind::Rectangle, "New")
        .unwrap();
    assert_eq!(replacement.index, old.index);
    assert_eq!(replacement.generation, old.generation.wrapping_add(1));
    assert!(!doc.contains(old));
    assert!(doc.contains(replacement));
    assert_eq!(
        doc.delete_subtree(old).unwrap_err(),
        DocumentError::NodeNotFound(old)
    );

    // Undo in the right order restores the old generation.
    let mut history: History<()> = History::new();
    let mut doc = Document::new(DocumentKind::Design);
    let page = page_of(&doc);
    let (node, create) = doc
        .create_node(Some(page), NodeKind::Rectangle, "Node")
        .unwrap();
    history.record("Create", create, None, (), ());
    let (_, delete) = doc.delete_subtree(node).unwrap();
    history.record("Delete", delete, None, (), ());
    let (replacement, create_replacement) = doc
        .create_node(Some(page), NodeKind::Rectangle, "Replacement")
        .unwrap();
    assert_eq!(replacement.index, node.index);
    history.record("Create replacement", create_replacement, None, (), ());
    texture_check(&doc);
    history.undo(&mut doc).unwrap();
    assert!(!doc.contains(replacement));
    assert!(!doc.contains(node));
    history.undo(&mut doc).unwrap();
    assert!(doc.contains(node));
    assert_eq!(doc.get(node).unwrap().name, "Node");
    history.undo(&mut doc).unwrap();
    assert!(!doc.contains(node));
    doc.validate().unwrap();
}

fn texture_check(doc: &Document) {
    doc.validate().unwrap();
}

#[test]
fn history_limit_coalesce_and_selection_context() {
    let mut doc = Document::new(DocumentKind::Design);
    let page = page_of(&doc);
    let (node, _) = doc
        .create_node(Some(page), NodeKind::Rectangle, "Node")
        .unwrap();
    let mut history: History<u32> = History::with_limit(3);
    assert_eq!(history.limit(), 3);
    assert_eq!(DEFAULT_HISTORY_LIMIT, 200);
    for step in 0..5u32 {
        let changes = doc.rename(node, format!("Name {step}")).unwrap();
        assert!(history.record("Rename", changes, None, step, step + 1));
        assert_eq!(history.redo_len(), 0);
    }
    assert_eq!(history.undo_len(), 3);
    assert_eq!(doc.get(node).unwrap().name, "Name 4");
    assert_eq!(history.undo(&mut doc).unwrap(), Some(4));
    assert_eq!(doc.get(node).unwrap().name, "Name 3");
    assert_eq!(history.undo(&mut doc).unwrap(), Some(3));
    assert_eq!(doc.get(node).unwrap().name, "Name 2");
    assert_eq!(history.undo(&mut doc).unwrap(), Some(2));
    assert_eq!(doc.get(node).unwrap().name, "Name 1");
    assert_eq!(history.undo(&mut doc).unwrap(), None);
    assert_eq!(history.redo_len(), 3);
    assert_eq!(history.redo(&mut doc).unwrap(), Some(3));
    assert_eq!(doc.get(node).unwrap().name, "Name 2");
    assert_eq!(history.redo(&mut doc).unwrap(), Some(4));
    assert_eq!(doc.get(node).unwrap().name, "Name 3");
    assert_eq!(history.redo(&mut doc).unwrap(), Some(5));
    assert_eq!(doc.get(node).unwrap().name, "Name 4");
    assert_eq!(history.redo(&mut doc).unwrap(), None);

    // Coalescing merges consecutive changes with the same key.
    let mut coalesced: History<u32> = History::new();
    let c1 = doc.rename(node, "Typed a").unwrap();
    assert!(coalesced.record("Rename", c1, Some(SmolStr::new("rename:node")), 10, 11));
    let c2 = doc.rename(node, "Typed ab").unwrap();
    assert!(coalesced.record("Rename", c2, Some(SmolStr::new("rename:node")), 11, 12));
    assert_eq!(coalesced.undo_len(), 1);
    assert_eq!(doc.get(node).unwrap().name, "Typed ab");
    assert_eq!(coalesced.undo(&mut doc).unwrap(), Some(10));
    assert_eq!(doc.get(node).unwrap().name, "Name 4");
    assert_eq!(coalesced.redo(&mut doc).unwrap(), Some(12));
    assert_eq!(doc.get(node).unwrap().name, "Typed ab");

    let c3 = doc.rename(node, "Typed abc").unwrap();
    coalesced.record("Rename", c3, Some(SmolStr::new("other-key")), 12, 13);
    assert_eq!(coalesced.undo_len(), 2);

    // Undo then a new edit clears redo and does not merge into the previous branch.
    coalesced.undo(&mut doc).unwrap();
    assert!(coalesced.can_redo());
    let c4 = doc.rename(node, "Fresh").unwrap();
    coalesced.record("Rename", c4, Some(SmolStr::new("rename:node")), 13, 14);
    assert!(!coalesced.can_redo());
    assert_eq!(coalesced.undo_len(), 2);
    assert!(!coalesced.record("Empty", ChangeSet::new(), None, 0, 0));
    assert_eq!(doc.get(node).unwrap().name, "Fresh");

    // set_limit trims the oldest steps.
    coalesced.set_limit(1);
    assert_eq!(coalesced.undo_len(), 1);
    coalesced.set_limit(0);
    assert_eq!(coalesced.undo_len(), 0);
    assert!(!coalesced.can_undo());
}

#[test]
fn snapshot_json_and_postcard_round_trip() {
    let doc = rich_document();
    let snapshot = doc.snapshot();
    assert_eq!(snapshot.schema_version, SNAPSHOT_SCHEMA_VERSION);

    let json = doc.to_json().unwrap();
    assert_eq!(json, serde_json::to_string(&snapshot).unwrap());
    let from_json = Document::from_json(&json).unwrap();
    assert_eq!(from_json.snapshot(), snapshot);
    assert_eq!(from_json.name(), "Rich");
    from_json.validate().unwrap();

    let bytes = doc.to_postcard().unwrap();
    assert_eq!(bytes, postcard::to_allocvec(&snapshot).unwrap());
    let from_postcard = Document::from_postcard(&bytes).unwrap();
    assert_eq!(from_postcard.snapshot(), snapshot);
    assert_eq!(from_postcard, doc);
    from_postcard.validate().unwrap();

    // IDs are stable across the round trip.
    for node in doc.nodes() {
        let decoded = from_json.get(node.id).unwrap();
        assert_eq!(decoded, node);
    }
    assert_eq!(from_json.pages().len(), 2);
    let text_node = doc
        .nodes()
        .find(|node| node.kind == NodeKind::Text)
        .unwrap();
    assert_eq!(
        from_json
            .get(text_node.id)
            .unwrap()
            .text
            .as_ref()
            .unwrap()
            .content
            .as_ref(),
        "Hello"
    );
    let frame = doc
        .nodes()
        .find(|node| node.kind == NodeKind::Frame)
        .unwrap();
    let decoded_frame = from_json.get(frame.id).unwrap();
    assert!(decoded_frame.plugin_data.contains_key("openpencil:meta"));
    assert!(decoded_frame.source.is_some());
    assert_eq!(decoded_frame.strokes.len(), 1);
    assert_eq!(decoded_frame.effects.len(), 3);
}

#[test]
fn snapshot_validation_rejects_invalid_graphs() {
    let doc = rich_document();
    let snapshot = doc.snapshot();

    let mut wrong_version = snapshot.clone();
    wrong_version.schema_version += 1;
    assert!(matches!(
        Document::from_snapshot(wrong_version),
        Err(DocumentError::InvalidSnapshot { .. })
    ));

    let mut wrong_page_kind = snapshot.clone();
    let page_index = usize::try_from(wrong_page_kind.pages[0].index).unwrap();
    wrong_page_kind.slots[page_index]
        .node
        .as_mut()
        .unwrap()
        .kind = NodeKind::Rectangle;
    assert!(matches!(
        Document::from_snapshot(wrong_page_kind),
        Err(DocumentError::Invariant { .. })
    ));

    let mut slot_mismatch = snapshot.clone();
    let node = slot_mismatch.slots[1].node.as_mut().unwrap();
    node.id.index = node.id.index.wrapping_add(3);
    assert!(matches!(
        Document::from_snapshot(slot_mismatch),
        Err(DocumentError::InvalidSnapshot { .. })
    ));

    let mut orphan = snapshot.clone();
    let next_index = u32::try_from(orphan.slots.len()).unwrap();
    orphan.slots.push(SlotSnapshot {
        generation: 1,
        node: Some(Node::new(
            NodeId::new(next_index, 1),
            NodeKind::Rectangle,
            "Orphan",
        )),
    });
    assert!(matches!(
        Document::from_snapshot(orphan),
        Err(DocumentError::Invariant { .. })
    ));

    let mut cycle = snapshot.clone();
    for slot in &mut cycle.slots {
        if let Some(node) = slot.node.as_mut()
            && node.kind == NodeKind::Frame
        {
            let own_id = node.id;
            node.children.push(own_id);
            break;
        }
    }
    assert!(matches!(
        Document::from_snapshot(cycle),
        Err(DocumentError::Invariant { .. })
    ));

    let mut nested_page = snapshot.clone();
    for slot in &mut nested_page.slots {
        if let Some(node) = slot.node.as_mut()
            && node.kind == NodeKind::Frame
        {
            node.kind = NodeKind::Canvas;
            break;
        }
    }
    assert!(matches!(
        Document::from_snapshot(nested_page),
        Err(DocumentError::Invariant { .. })
    ));

    let mut bad_values = snapshot.clone();
    for slot in &mut bad_values.slots {
        if let Some(node) = slot.node.as_mut()
            && !node.kind.is_page()
        {
            node.opacity = 2.0;
            break;
        }
    }
    assert!(matches!(
        Document::from_snapshot(bad_values),
        Err(DocumentError::InvalidSnapshot { .. })
    ));

    assert!(matches!(
        Document::from_json("{not json"),
        Err(DocumentError::Serialization { .. })
    ));
    assert!(matches!(
        Document::from_postcard(&[0xff, 0x00]),
        Err(DocumentError::Serialization { .. })
    ));
}

#[test]
fn property_validation_rejects_bad_values_without_mutation() {
    let mut doc = Document::new(DocumentKind::Design);
    let page = page_of(&doc);
    let (rect, _) = doc
        .create_node(Some(page), NodeKind::Rectangle, "Rect")
        .unwrap();
    let (text, _) = doc.create_node(Some(page), NodeKind::Text, "Text").unwrap();
    let (component, _) = doc
        .create_node(Some(page), NodeKind::Component, "Comp")
        .unwrap();
    let (set, _) = doc
        .create_node(Some(page), NodeKind::ComponentSet, "Set")
        .unwrap();
    let (instance, _) = doc
        .create_node(Some(page), NodeKind::Instance, "Inst")
        .unwrap();
    let before = logical_state(&doc);

    assert!(matches!(
        doc.set_transform(rect, Transform::new(0.0, 0.0, -1.0, 10.0)),
        Err(DocumentError::InvalidValue { .. })
    ));
    assert!(matches!(
        doc.set_transform(rect, Transform::new(f32::NAN, 0.0, 10.0, 10.0)),
        Err(DocumentError::InvalidValue { .. })
    ));
    assert!(matches!(
        doc.move_by(rect, f32::INFINITY, 0.0),
        Err(DocumentError::InvalidValue { .. })
    ));
    assert!(matches!(
        doc.set_fills(
            rect,
            vec![Paint {
                kind: PaintKind::Solid(Color::BLACK),
                opacity: 1.5,
                visible: true,
            }]
        ),
        Err(DocumentError::InvalidValue { .. })
    ));
    assert!(matches!(
        doc.set_strokes(rect, vec![Stroke::solid(Color::BLACK, -1.0)]),
        Err(DocumentError::InvalidValue { .. })
    ));
    assert!(matches!(
        doc.set_text(
            text,
            TextPayload {
                font_size: 0.0,
                ..TextPayload::default()
            }
        ),
        Err(DocumentError::InvalidValue { .. })
    ));
    assert!(matches!(
        {
            let mut tx = doc.transaction();
            tx.set_text(rect, TextPayload::default())
        },
        Err(DocumentError::UnsupportedForKind { .. })
    ));
    assert!(matches!(
        {
            let mut tx = doc.transaction();
            tx.set_layout(
                rect,
                AutoLayout {
                    grid_columns: 0,
                    ..AutoLayout::default()
                },
            )
        },
        Err(DocumentError::InvalidValue { .. })
    ));
    assert!(matches!(
        {
            let mut tx = doc.transaction();
            tx.set_component_id(instance, Some(rect))
        },
        Err(DocumentError::UnsupportedForKind { .. })
    ));
    assert!(matches!(
        {
            let mut tx = doc.transaction();
            tx.set_component_id(instance, Some(instance))
        },
        Err(DocumentError::InvalidValue { .. })
    ));
    assert!(matches!(
        {
            let mut tx = doc.transaction();
            tx.set_component_id(instance, Some(NodeId::new(999, 1)))
        },
        Err(DocumentError::NodeNotFound(_))
    ));
    assert_eq!(logical_state(&doc), before);

    // Valid references and mutations work.
    let mut tx = doc.transaction();
    tx.set_component_id(instance, Some(component)).unwrap();
    tx.set_component_set_id(component, Some(set)).unwrap();
    tx.set_opacity(rect, 0.5).unwrap();
    tx.set_corner_radius(rect, CornerRadii::uniform(4.0))
        .unwrap();
    tx.set_blend_mode(rect, BlendMode::Screen).unwrap();
    tx.set_plugin_value(rect, "a", DataValue::Bool(true))
        .unwrap();
    tx.remove_plugin_value(rect, "a").unwrap();
    tx.commit().unwrap();
    assert_eq!(doc.get(instance).unwrap().component_id, Some(component));
    assert_eq!(doc.get(component).unwrap().component_set_id, Some(set));
    assert_eq!(doc.get(rect).unwrap().opacity, 0.5);
    assert!(doc.get(rect).unwrap().plugin_data.is_empty());
    doc.validate().unwrap();
}

#[test]
fn page_operations_preserve_invariants() {
    let mut doc = Document::new(DocumentKind::Design);
    let first = page_of(&doc);
    let (second, _created) = doc.create_page("Second").unwrap();
    assert_eq!(doc.pages(), &[first, second]);
    let (frame, _) = doc
        .create_node(Some(second), NodeKind::Frame, "Frame")
        .unwrap();
    let (count, deleted) = doc.delete_page(second).unwrap();
    assert_eq!(count, 2);
    assert_eq!(doc.pages(), &[first]);
    assert!(!doc.contains(second));
    assert!(!doc.contains(frame));
    doc.validate().unwrap();

    doc.revert(&deleted).unwrap();
    assert_eq!(doc.pages(), &[first, second]);
    assert!(doc.contains(frame));
    doc.apply(&deleted).unwrap();
    assert_eq!(doc.pages(), &[first]);
    let (extra_page, page_created) = doc.create_page("Extra").unwrap();
    assert_eq!(doc.pages(), &[first, extra_page]);
    doc.revert(&page_created).unwrap();
    assert_eq!(doc.pages(), &[first]);
    assert!(!doc.contains(extra_page));
    assert!(matches!(
        doc.delete_page(first),
        Err(DocumentError::CannotDeleteLastPage)
    ));
    assert!(matches!(
        doc.delete_subtree(frame),
        Err(DocumentError::NodeNotFound(_))
    ));
    let (frame2, _) = doc
        .create_node(Some(first), NodeKind::Frame, "Frame 2")
        .unwrap();
    assert!(matches!(
        doc.delete_subtree(first),
        Err(DocumentError::CannotDeletePageWithSubtree(_))
    ));
    assert!(matches!(
        doc.create_node(Some(first), NodeKind::Canvas, "Nested"),
        Err(DocumentError::CannotNestPage)
    ));
    assert!(matches!(
        doc.create_node(None, NodeKind::Rectangle, "Root"),
        Err(DocumentError::InvalidRootKind(_))
    ));
    assert!(doc.contains(frame2));
    doc.validate().unwrap();
}

#[test]
fn clone_subtree_assigns_fresh_ids_and_preserves_structure() {
    let mut doc = Document::new(DocumentKind::Design);
    let page = page_of(&doc);
    let mut tx = doc.transaction();
    let frame = tx
        .create_node(Some(page), NodeKind::Frame, "Frame")
        .unwrap();
    let child_a = tx
        .create_node(Some(frame), NodeKind::Rectangle, "A")
        .unwrap();
    let child_b = tx.create_node(Some(frame), NodeKind::Ellipse, "B").unwrap();
    tx.set_fills(child_a, vec![Paint::solid(Color::WHITE)])
        .unwrap();
    tx.commit().unwrap();

    let (copy, changes) = doc.clone_subtree(frame, Some(page), None).unwrap();
    assert_ne!(copy, frame);
    assert_eq!(doc.children(page).unwrap(), &[frame, copy]);
    let copy_children = doc.children(copy).unwrap().to_vec();
    assert_eq!(copy_children.len(), 2);
    assert_ne!(copy_children[0], child_a);
    assert_ne!(copy_children[1], child_b);
    assert_eq!(doc.get(copy).unwrap().name, "Frame");
    assert_eq!(doc.get(copy_children[0]).unwrap().name, "A");
    assert_eq!(doc.get(copy_children[0]).unwrap().fills.len(), 1);
    assert_eq!(doc.get(copy_children[1]).unwrap().kind, NodeKind::Ellipse);
    doc.validate().unwrap();
    doc.revert(&changes).unwrap();
    assert!(!doc.contains(copy));
    assert_eq!(doc.node_count(), 4);
    doc.apply(&changes).unwrap();
    assert!(doc.contains(copy_children[0]));
    doc.validate().unwrap();
}

#[test]
fn ten_thousand_nodes_create_traverse_undo_redo() {
    let started = Instant::now();
    let mut doc = Document::new(DocumentKind::Design);
    let page = page_of(&doc);
    let mut tx = doc.transaction();
    for index in 0..10_000u32 {
        tx.create_node(Some(page), NodeKind::Rectangle, format!("Node {index}"))
            .unwrap();
    }
    let changes = tx.commit().unwrap();
    assert_eq!(changes.len(), 10_000);
    assert_eq!(doc.node_count(), 10_001);
    assert_eq!(doc.subtree_preorder(page).count(), 10_001);
    assert_eq!(doc.subtree_ids(page).len(), 10_001);
    assert_eq!(doc.children(page).unwrap().len(), 10_000);
    doc.validate().unwrap();

    let mut history: History<()> = History::new();
    assert!(history.record("Bulk create", changes, None, (), ()));
    assert!(history.undo(&mut doc).unwrap().is_some());
    assert_eq!(doc.node_count(), 1);
    assert!(doc.children(page).unwrap().is_empty());
    assert!(history.redo(&mut doc).unwrap().is_some());
    assert_eq!(doc.node_count(), 10_001);
    assert_eq!(doc.subtree_preorder(page).count(), 10_001);
    doc.validate().unwrap();
    let elapsed = started.elapsed();
    assert!(
        elapsed.as_secs_f64() < 20.0,
        "10k node smoke test took {elapsed:?}"
    );
}

#[test]
fn embedded_images_survive_snapshots_json_and_postcard() {
    let mut doc = Document::new(DocumentKind::Design);
    doc.insert_image("img-a", vec![1, 2, 3, 4]);
    doc.insert_image("img-b", vec![5, 6, 7]);
    assert_eq!(doc.image("img-a"), Some(&[1, 2, 3, 4][..]));
    assert_eq!(doc.images().count(), 2);
    assert!(doc.insert_image("img-a", vec![9]));
    assert_eq!(doc.image("img-a"), Some(&[9][..]));
    assert_eq!(doc.remove_image("missing"), None);

    let snapshot = doc.snapshot();
    let restored = Document::from_snapshot(snapshot).unwrap();
    assert_eq!(restored.image("img-a"), Some(&[9][..]));
    assert_eq!(restored.image("img-b"), Some(&[5, 6, 7][..]));
    let json = doc.to_json().unwrap();
    let json_doc = Document::from_json(&json).unwrap();
    assert_eq!(json_doc.image("img-b"), Some(&[5, 6, 7][..]));
    let postcard = doc.to_postcard().unwrap();
    let postcard_doc = Document::from_postcard(&postcard).unwrap();
    assert_eq!(postcard_doc.image("img-a"), Some(&[9][..]));
    assert_eq!(doc.snapshot(), restored.snapshot());
}

#[test]
fn graph_change_mismatch_is_rejected() {
    let mut doc = Document::new(DocumentKind::Design);
    let page = page_of(&doc);
    let (node, _) = doc
        .create_node(Some(page), NodeKind::Rectangle, "Original")
        .unwrap();
    let changes = doc.rename(node, "Renamed").unwrap();
    // Mutate the document behind the change set's back.
    doc.rename(node, "Other").unwrap();
    let error = doc.revert(&changes).unwrap_err();
    assert!(matches!(error, DocumentError::ChangeMismatch { .. }));
    // Failed revert leaves the document unchanged.
    assert_eq!(doc.get(node).unwrap().name, "Other");
    doc.validate().unwrap();
}

#[test]
fn move_page_reorders_pages_and_change_set_round_trips() {
    let mut doc = Document::new(DocumentKind::Design);
    let first = page_of(&doc);
    let (second, _) = doc.create_page("Second").unwrap();
    let (third, _) = doc.create_page("Third").unwrap();
    assert_eq!(doc.pages(), &[first, second, third]);

    let changes = doc.move_page(third, 0).unwrap();
    assert_eq!(doc.pages(), &[third, first, second]);
    assert!(
        changes
            .iter()
            .any(|change| matches!(change, Change::PageReordered { page, .. } if *page == third))
    );
    doc.validate().unwrap();

    doc.revert(&changes).unwrap();
    assert_eq!(doc.pages(), &[first, second, third]);
    doc.validate().unwrap();
    doc.apply(&changes).unwrap();
    assert_eq!(doc.pages(), &[third, first, second]);
    doc.validate().unwrap();

    assert!(doc.move_page(second, 2).unwrap().is_empty());
    assert!(matches!(
        doc.move_page(first, 3),
        Err(DocumentError::InvalidChildIndex {
            parent,
            index: 3,
            len: 3
        }) if parent == first
    ));
    let frame = doc
        .create_node(Some(first), NodeKind::Rectangle, "Rect")
        .unwrap()
        .0;
    assert!(matches!(
        doc.move_page(frame, 0),
        Err(DocumentError::NotAPageRoot(id)) if id == frame
    ));
    assert_eq!(doc.pages(), &[third, first, second]);
    doc.validate().unwrap();
}

#[test]
fn clone_page_subtree_inserts_at_index_and_undo_removes_copy() {
    let mut doc = Document::new(DocumentKind::Design);
    let first = page_of(&doc);
    let (second, _) = doc.create_page("Second").unwrap();
    let (frame, _) = doc
        .create_node(Some(first), NodeKind::Frame, "Frame")
        .unwrap();
    let (child, _) = doc
        .create_node(Some(frame), NodeKind::Rectangle, "Child")
        .unwrap();

    let (copy, changes) = doc.clone_subtree(first, None, Some(1)).unwrap();
    assert_ne!(copy, first);
    assert_eq!(doc.pages(), &[first, copy, second]);
    assert_eq!(doc.children(copy).unwrap().len(), 1);
    let copied_frame = doc.children(copy).unwrap()[0];
    assert_ne!(copied_frame, frame);
    assert_eq!(doc.children(copied_frame).unwrap().len(), 1);
    assert_ne!(doc.children(copied_frame).unwrap()[0], child);
    doc.validate().unwrap();

    doc.revert(&changes).unwrap();
    assert_eq!(doc.pages(), &[first, second]);
    assert!(!doc.contains(copy));
    assert!(!doc.contains(copied_frame));
    assert_eq!(doc.children(first).unwrap(), &[frame]);
    doc.validate().unwrap();
    doc.apply(&changes).unwrap();
    assert_eq!(doc.pages(), &[first, copy, second]);
    doc.validate().unwrap();

    let (appended, _) = doc.clone_subtree(first, None, None).unwrap();
    assert_eq!(doc.pages(), &[first, copy, second, appended]);
    assert!(matches!(
        doc.clone_subtree(first, None, Some(5)),
        Err(DocumentError::InvalidChildIndex { .. })
    ));
}

#[test]
fn text_payload_rich_fields_validate_and_default_from_serde() {
    let mut payload = TextPayload::with_content("Hello world");
    payload.runs.push(TextRun {
        start: 0,
        end: 5,
        font_family: Some(SmolStr::new("Inter")),
        font_size: Some(24.0),
        font_weight: Some(700),
        italic: Some(true),
        letter_spacing: Some(0.5),
        line_height: Some(30.0),
        color: Some(Color::from_rgb8(255, 0, 0)),
        decoration: Some(TextDecoration::Underline),
        letter_case: LetterCase::Uppercase,
        baseline_shift: BaselineShift::Superscript,
    });
    payload.inline_objects.push(InlineObject {
        offset: 5,
        width: 20.0,
        height: 16.0,
        baseline: Some(12.0),
        node_id: None,
        asset_ref: Some(SmolStr::new("asset:badge")),
    });
    payload.list = Some(ListStyle {
        kind: ListKind::Ordered,
        indent: 18.0,
        start: 2,
    });
    payload.on_path = Some(TextOnPath {
        node_id: None,
        path: vec![TextPathSegment::Linear {
            from: Point::new(0.0, 0.0),
            to: Point::new(100.0, 0.0),
        }],
        start_offset: 4.0,
    });
    assert!(payload.is_valid());

    let json = serde_json::to_value(&payload).unwrap();
    let roundtrip: TextPayload = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(roundtrip, payload);

    let mut legacy = json;
    let object = legacy.as_object_mut().unwrap();
    object.remove("runs");
    object.remove("inline_objects");
    object.remove("list");
    object.remove("on_path");
    let deserialized: TextPayload = serde_json::from_value(legacy).unwrap();
    assert!(deserialized.runs.is_empty());
    assert!(deserialized.inline_objects.is_empty());
    assert!(deserialized.list.is_none());
    assert!(deserialized.on_path.is_none());

    let mut invalid = TextPayload::with_content("Hello");
    invalid.runs.push(TextRun {
        start: 2,
        end: 9,
        ..TextRun::default()
    });
    assert!(!invalid.is_valid());
    invalid.runs[0] = TextRun {
        start: 0,
        end: 4,
        ..TextRun::default()
    };
    invalid.runs.push(TextRun {
        start: 3,
        end: 5,
        ..TextRun::default()
    });
    assert!(!invalid.is_valid());
    invalid.runs[0] = TextRun {
        start: 0,
        end: 5,
        font_weight: Some(1200),
        ..TextRun::default()
    };
    invalid.runs.truncate(1);
    assert!(!invalid.is_valid());

    let mut too_many = TextPayload::with_content("x".repeat(MAX_TEXT_RUNS + 1));
    too_many.runs = (0..=MAX_TEXT_RUNS)
        .map(|index| TextRun {
            start: index,
            end: index + 1,
            ..TextRun::default()
        })
        .collect();
    assert!(!too_many.is_valid());

    let mut duplicate_object = TextPayload::with_content("abc");
    for _ in 0..2 {
        duplicate_object.inline_objects.push(InlineObject {
            offset: 1,
            width: 10.0,
            height: 10.0,
            baseline: None,
            node_id: None,
            asset_ref: None,
        });
    }
    assert!(!duplicate_object.is_valid());

    let mut invalid_list = TextPayload::with_content("abc");
    invalid_list.list = Some(ListStyle {
        kind: ListKind::Bullet,
        indent: -4.0,
        start: 1,
    });
    assert!(!invalid_list.is_valid());

    let mut invalid_path = TextPayload::with_content("abc");
    invalid_path.on_path = Some(TextOnPath {
        node_id: None,
        path: vec![TextPathSegment::Linear {
            from: Point::new(f32::NAN, 0.0),
            to: Point::new(1.0, 1.0),
        }],
        start_offset: 0.0,
    });
    assert!(!invalid_path.is_valid());

    let mut doc = Document::new_named(DocumentKind::Design, "Rich text");
    let page = doc.default_page().unwrap();
    let mut tx = doc.transaction();
    let text = tx.create_node(Some(page), NodeKind::Text, "Text").unwrap();
    tx.set_text(text, payload).unwrap();
    assert!(matches!(
        tx.set_text(text, invalid),
        Err(DocumentError::InvalidValue { .. })
    ));
    tx.commit().unwrap();
}
