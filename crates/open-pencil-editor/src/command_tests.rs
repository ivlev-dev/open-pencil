//! Tests for property, page, and shape commands.

use open_pencil_graph::{
    Color, CornerRadii, DocumentError, DocumentKind, InlineObject, ListKind, ListStyle, NodeId,
    NodeKind, Paint, PaintKind, Point, Rect, Stroke, TextAlign, TextOnPath, TextPathSegment,
    TextRun, Transform, VerticalAlign,
};

use crate::*;

fn page(editor: &Editor) -> NodeId {
    editor.current_page().unwrap()
}

#[test]
fn opacity_fill_stroke_rotation_and_radius_commands_undo_and_redo() {
    let mut editor = Editor::new(DocumentKind::Design);
    let rect = editor
        .add_shape(NodeKind::Rectangle, Rect::new(10.0, 20.0, 120.0, 80.0))
        .unwrap();
    editor.select_single(rect).unwrap();

    editor.set_opacity(0.5).unwrap();
    assert!((editor.document().get(rect).unwrap().opacity - 0.5).abs() < 1e-6);
    assert_eq!(editor.undo_label(), Some("Set opacity"));
    assert!(editor.undo().unwrap());
    assert!((editor.document().get(rect).unwrap().opacity - 1.0).abs() < 1e-6);
    assert!(editor.redo().unwrap());
    assert!((editor.document().get(rect).unwrap().opacity - 0.5).abs() < 1e-6);
    assert_eq!(editor.selection(), &[rect]);

    let red = Color::from_rgb8(0xff, 0x40, 0x20);
    editor.set_selection_fill(red).unwrap();
    let fills = editor.document().get(rect).unwrap().fills.clone();
    assert_eq!(fills, vec![Paint::solid(red)]);
    assert!(editor.undo().unwrap());
    assert!(!matches!(
        editor.document().get(rect).unwrap().fills[0].kind,
        PaintKind::Solid(color) if color == red
    ));
    assert!(editor.redo().unwrap());
    assert_eq!(
        editor.document().get(rect).unwrap().fills,
        vec![Paint::solid(red)]
    );

    let blue = Color::from_rgba8(0x20, 0x40, 0xff, 0x80);
    editor.set_selection_stroke(blue, 3.0).unwrap();
    let strokes = editor.document().get(rect).unwrap().strokes.clone();
    assert_eq!(strokes, vec![Stroke::solid(blue, 3.0)]);
    assert_eq!(editor.undo_label(), Some("Set stroke"));
    assert!(editor.undo().unwrap());
    assert!(editor.document().get(rect).unwrap().strokes.is_empty());
    assert!(editor.redo().unwrap());
    assert_eq!(
        editor.document().get(rect).unwrap().strokes,
        vec![Stroke::solid(blue, 3.0)]
    );

    editor.set_selection_rotation(30.0).unwrap();
    assert_eq!(
        editor.document().get(rect).unwrap().transform.rotation,
        30.0
    );
    assert!(editor.undo().unwrap());
    assert_eq!(editor.document().get(rect).unwrap().transform.rotation, 0.0);
    assert!(editor.redo().unwrap());

    editor.set_selection_corner_radius(12.0).unwrap();
    assert_eq!(
        editor.document().get(rect).unwrap().corner_radius,
        CornerRadii::uniform(12.0)
    );
    assert_eq!(editor.undo_label(), Some("Set corner radius"));
    assert!(editor.undo().unwrap());
    assert_eq!(
        editor.document().get(rect).unwrap().corner_radius,
        CornerRadii::default()
    );
    assert!(editor.redo().unwrap());
    assert_eq!(editor.selection(), &[rect]);
    editor.document().validate().unwrap();
}

#[test]
fn node_property_commands_validate_inputs_and_missing_nodes() {
    let mut editor = Editor::new(DocumentKind::Design);
    let rect = editor.create_node(NodeKind::Rectangle).unwrap();
    let missing = NodeId::new(999, 1);

    assert!(matches!(
        editor.set_selection_opacity(1.5),
        Err(EditorError::InvalidValue {
            field: "opacity",
            ..
        })
    ));
    assert!(matches!(
        editor.set_node_opacity(rect, f32::NAN),
        Err(EditorError::InvalidValue {
            field: "opacity",
            ..
        })
    ));
    assert!(matches!(
        editor.set_node_opacity(missing, 0.5),
        Err(EditorError::Document(DocumentError::NodeNotFound(id))) if id == missing
    ));
    assert!(matches!(
        editor.set_node_fill(rect, Color::new(f32::NAN, 0.0, 0.0, 1.0)),
        Err(EditorError::InvalidValue { field: "fill", .. })
    ));
    assert!(matches!(
        editor.set_node_stroke(rect, Color::BLACK, -1.0),
        Err(EditorError::InvalidValue {
            field: "stroke",
            ..
        })
    ));
    assert!(matches!(
        editor.set_node_rotation(rect, f32::INFINITY),
        Err(EditorError::InvalidValue {
            field: "rotation",
            ..
        })
    ));
    assert!(matches!(
        editor.set_node_corner_radius(rect, -2.0),
        Err(EditorError::InvalidValue {
            field: "corner_radius",
            ..
        })
    ));
    assert!(matches!(
        editor.set_node_fills(
            rect,
            vec![Paint::solid(Color::new(f32::NAN, 0.0, 0.0, 1.0))]
        ),
        Err(EditorError::InvalidValue { field: "fills", .. })
    ));
    assert!(matches!(
        editor.set_node_strokes(rect, vec![Stroke::solid(Color::BLACK, -1.0)]),
        Err(EditorError::InvalidValue {
            field: "strokes",
            ..
        })
    ));

    editor.select_none();
    let undo_len = editor.history().undo_len();
    editor.set_selection_opacity(0.5).unwrap();
    editor.set_selection_fill(Color::BLACK).unwrap();
    editor.set_selection_stroke(Color::BLACK, 1.0).unwrap();
    editor.set_selection_rotation(45.0).unwrap();
    editor.set_selection_corner_radius(4.0).unwrap();
    assert_eq!(editor.history().undo_len(), undo_len);
    editor.document().validate().unwrap();
}

#[test]
fn text_content_and_style_commands_preserve_style_and_undo() {
    let mut editor = Editor::new(DocumentKind::Design);
    let text = editor
        .add_shape(NodeKind::Text, Rect::new(0.0, 0.0, 200.0, 40.0))
        .unwrap();
    editor.select_single(text).unwrap();
    assert_eq!(
        editor
            .document()
            .get(text)
            .unwrap()
            .text
            .as_deref()
            .unwrap()
            .content
            .as_ref(),
        "Text"
    );

    editor.set_selection_text_content("Hello world").unwrap();
    let payload = editor.document().get(text).unwrap().text.clone().unwrap();
    assert_eq!(payload.content.as_ref(), "Hello world");
    assert_eq!(payload.font_size, 16.0);
    assert!(editor.undo().unwrap());
    assert_eq!(
        editor
            .document()
            .get(text)
            .unwrap()
            .text
            .as_deref()
            .unwrap()
            .content
            .as_ref(),
        "Text"
    );
    assert!(editor.redo().unwrap());

    editor.set_selection_text_style(24.0, 700).unwrap();
    let payload = editor.document().get(text).unwrap().text.clone().unwrap();
    assert_eq!(payload.content.as_ref(), "Hello world");
    assert_eq!(payload.font_size, 24.0);
    assert_eq!(payload.font_weight, 700);
    assert!(editor.undo().unwrap());
    let payload = editor.document().get(text).unwrap().text.clone().unwrap();
    assert_eq!(payload.font_size, 16.0);
    assert_eq!(payload.font_weight, 400);
    assert!(editor.redo().unwrap());

    assert!(matches!(
        editor.set_node_text_style(text, 0.0, 400),
        Err(EditorError::InvalidValue { field: "text", .. })
    ));
    assert!(matches!(
        editor.set_node_text_style(text, 16.0, 0),
        Err(EditorError::InvalidValue { field: "text", .. })
    ));

    let rect = editor.create_node(NodeKind::Rectangle).unwrap();
    assert!(matches!(
        editor.set_node_text_content(rect, "nope"),
        Err(EditorError::Document(
            DocumentError::UnsupportedForKind { .. }
        ))
    ));
    assert!(matches!(
        editor.set_node_text_style(rect, 16.0, 400),
        Err(EditorError::Document(
            DocumentError::UnsupportedForKind { .. }
        ))
    ));
    editor.document().validate().unwrap();
}

#[test]
fn text_typography_commands_update_every_field_and_undo() {
    let mut editor = Editor::new(DocumentKind::Design);
    let text = editor
        .add_shape(NodeKind::Text, Rect::new(0.0, 0.0, 200.0, 100.0))
        .unwrap();

    editor.set_selection_text_family("Georgia").unwrap();
    editor.set_selection_text_italic(true).unwrap();
    editor.set_selection_text_align(TextAlign::Center).unwrap();
    editor
        .set_selection_text_vertical_align(VerticalAlign::Bottom)
        .unwrap();
    editor.set_selection_text_line_height(Some(32.0)).unwrap();
    editor.set_selection_text_letter_spacing(-0.5).unwrap();

    let payload = editor.document().get(text).unwrap().text.clone().unwrap();
    assert_eq!(payload.content.as_ref(), "Text");
    assert_eq!(payload.font_family.as_str(), "Georgia");
    assert!(payload.italic);
    assert_eq!(payload.align, TextAlign::Center);
    assert_eq!(payload.vertical_align, VerticalAlign::Bottom);
    assert_eq!(payload.line_height, Some(32.0));
    assert_eq!(payload.letter_spacing, -0.5);
    assert_eq!(payload.font_size, 16.0);
    assert_eq!(payload.font_weight, 400);

    assert!(matches!(
        editor.set_selection_text_family("  "),
        Err(EditorError::InvalidValue { field: "text", .. })
    ));
    assert!(matches!(
        editor.set_selection_text_line_height(Some(0.0)),
        Err(EditorError::InvalidValue { field: "text", .. })
    ));
    assert!(matches!(
        editor.set_selection_text_letter_spacing(f32::NAN),
        Err(EditorError::InvalidValue { field: "text", .. })
    ));

    assert!(editor.undo().unwrap());
    assert_eq!(
        editor
            .document()
            .get(text)
            .unwrap()
            .text
            .as_deref()
            .unwrap()
            .letter_spacing,
        0.0
    );
    assert!(editor.undo().unwrap());
    assert_eq!(
        editor
            .document()
            .get(text)
            .unwrap()
            .text
            .as_deref()
            .unwrap()
            .line_height,
        None
    );
    assert!(editor.redo().unwrap());
    assert_eq!(
        editor
            .document()
            .get(text)
            .unwrap()
            .text
            .as_deref()
            .unwrap()
            .line_height,
        Some(32.0)
    );

    let rect = editor.create_node(NodeKind::Rectangle).unwrap();
    editor.select_single(rect).unwrap();
    assert!(matches!(
        editor.set_selection_text_family("Georgia"),
        Err(EditorError::Document(
            DocumentError::UnsupportedForKind { .. }
        ))
    ));
    editor.document().validate().unwrap();
}

#[test]
fn shape_defaults_cover_primary_kinds_and_selection() {
    let mut editor = Editor::new(DocumentKind::Design);
    let current = page(&editor);

    let rect = editor
        .add_shape(NodeKind::Rectangle, Rect::new(10.0, 20.0, 120.0, 80.0))
        .unwrap();
    assert_eq!(editor.selection(), &[rect]);
    let node = editor.document().get(rect).unwrap();
    assert_eq!(node.parent, Some(current));
    assert_eq!(node.transform, Transform::new(10.0, 20.0, 120.0, 80.0));
    assert!(matches!(
        node.fills.first().map(|paint| &paint.kind),
        Some(PaintKind::Solid(_))
    ));
    assert!(node.strokes.is_empty());

    let ellipse = editor
        .add_shape(NodeKind::Ellipse, Rect::new(0.0, 0.0, 50.0, 50.0))
        .unwrap();
    assert!(matches!(
        editor
            .document()
            .get(ellipse)
            .unwrap()
            .fills
            .first()
            .map(|paint| &paint.kind),
        Some(PaintKind::Solid(_))
    ));

    let frame = editor
        .add_shape(NodeKind::Frame, Rect::new(0.0, 0.0, 300.0, 200.0))
        .unwrap();
    let frame_node = editor.document().get(frame).unwrap();
    assert_eq!(
        frame_node.fills.first().map(|paint| &paint.kind),
        Some(&PaintKind::Solid(Color::WHITE))
    );
    assert_eq!(frame_node.strokes.len(), 1);
    assert_eq!(frame_node.strokes[0].weight, 1.0);

    let line = editor
        .add_shape(NodeKind::Line, Rect::new(0.0, 0.0, 80.0, 0.0))
        .unwrap();
    let line_node = editor.document().get(line).unwrap();
    assert!(line_node.fills.is_empty());
    assert_eq!(line_node.strokes.len(), 1);
    assert_eq!(line_node.strokes[0].weight, 2.0);

    let text = editor
        .add_shape(NodeKind::Text, Rect::new(5.0, 6.0, 100.0, 24.0))
        .unwrap();
    let text_node = editor.document().get(text).unwrap();
    assert_eq!(text_node.text.as_deref().unwrap().content.as_ref(), "Text");
    assert!(matches!(
        text_node.fills.first().map(|paint| &paint.kind),
        Some(PaintKind::Solid(color)) if color.r < 0.3 && color.g < 0.3 && color.b < 0.3
    ));

    let sticky = editor
        .add_shape(NodeKind::Sticky, Rect::new(0.0, 0.0, 160.0, 120.0))
        .unwrap();
    let sticky_node = editor.document().get(sticky).unwrap();
    assert_eq!(
        sticky_node.fills.first().map(|paint| &paint.kind),
        Some(&PaintKind::Solid(Color::from_rgb8(0xfd, 0xe6, 0x8a)))
    );
    assert_eq!(
        sticky_node.text.as_deref().unwrap().content.as_ref(),
        "Sticky note"
    );
    assert_eq!(sticky_node.corner_radius, CornerRadii::uniform(4.0));

    let count_before = editor.document().node_count();
    let undone = editor.undo().unwrap();
    assert!(undone);
    assert!(!editor.document().contains(sticky));
    assert_eq!(editor.document().node_count(), count_before - 1);
    assert_eq!(editor.selection(), &[text]);
    assert!(editor.redo().unwrap());
    assert!(editor.document().contains(sticky));
    assert_eq!(editor.selection(), &[sticky]);

    let default_rect = editor
        .create_node_with_defaults(NodeKind::Rectangle)
        .unwrap();
    assert_eq!(
        editor.document().get(default_rect).unwrap().transform,
        Transform::new(0.0, 0.0, 100.0, 100.0)
    );

    let nested = editor
        .add_shape_in(
            frame,
            NodeKind::Rectangle,
            Rect::new(10.0, 10.0, 40.0, 30.0),
        )
        .unwrap();
    assert_eq!(editor.document().parent(nested), Some(frame));
    assert_eq!(editor.selection(), &[nested]);

    assert!(matches!(
        editor.add_shape(NodeKind::Canvas, Rect::new(0.0, 0.0, 10.0, 10.0)),
        Err(EditorError::InvalidOperation(_))
    ));
    assert!(matches!(
        editor.add_shape(NodeKind::Rectangle, Rect::new(0.0, 0.0, -1.0, 10.0)),
        Err(EditorError::InvalidValue { field: "rect", .. })
    ));
    assert!(matches!(
        editor.add_shape(NodeKind::Rectangle, Rect::new(f32::NAN, 0.0, 10.0, 10.0)),
        Err(EditorError::InvalidValue { field: "rect", .. })
    ));
    editor.document().validate().unwrap();
}

#[test]
fn pages_switch_create_rename_delete_with_undo_and_events() {
    let mut editor = Editor::new(DocumentKind::Design);
    let first = page(&editor);
    let rect = editor
        .add_shape(NodeKind::Rectangle, Rect::new(0.0, 0.0, 50.0, 50.0))
        .unwrap();
    editor.rename_page(first, "Cover").unwrap();
    assert_eq!(editor.document().get(first).unwrap().name, "Cover");

    let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = std::rc::Rc::clone(&events);
    let _subscription = editor.subscribe(move |event| sink.borrow_mut().push(event.clone()));

    let second = editor.create_page("Page 2").unwrap();
    assert_eq!(editor.current_page().unwrap(), second);
    assert_eq!(editor.page_ids(), &[first, second]);
    assert!(editor.selection().is_empty());
    assert!(editor.state().dirty);
    {
        let captured = events.borrow();
        assert!(captured.iter().any(|event| matches!(
            event,
            EditorEvent::PageChanged { page } if *page == second
        )));
    }
    events.borrow_mut().clear();

    let shape_on_second = editor
        .add_shape(NodeKind::Ellipse, Rect::new(1.0, 2.0, 30.0, 40.0))
        .unwrap();
    assert_eq!(editor.document().page_of(shape_on_second), Some(second));

    // Switching pages is navigation only: selection clears, current page changes, no dirty mark.
    editor.mark_clean();
    editor.switch_page(first).unwrap();
    assert_eq!(editor.current_page().unwrap(), first);
    assert!(editor.selection().is_empty());
    assert!(!editor.state().dirty);
    assert_eq!(editor.document().children(first).unwrap(), &[rect]);
    assert!(matches!(
        editor.set_current_page(shape_on_second),
        Err(EditorError::InvalidOperation(_))
    ));
    assert!(matches!(
        editor.switch_page(shape_on_second),
        Err(EditorError::InvalidOperation(_))
    ));
    editor.switch_page(first).unwrap();

    // Undo page creation restores the previous page context and removes the page.
    assert_eq!(editor.undo_label(), Some("Create shape"));
    assert!(editor.undo().unwrap()); // ellipse creation
    assert!(!editor.document().contains(shape_on_second));
    assert!(editor.undo().unwrap()); // page creation
    assert_eq!(editor.current_page().unwrap(), first);
    assert_eq!(editor.page_ids(), &[first]);
    assert_eq!(editor.selection(), &[rect]);
    assert!(editor.redo().unwrap()); // page creation
    assert_eq!(editor.current_page().unwrap(), second);
    assert_eq!(editor.page_ids(), &[first, second]);
    assert!(editor.redo().unwrap()); // ellipse creation
    assert_eq!(editor.selection(), &[shape_on_second]);

    // Rename page is undoable.
    editor.rename_page(second, "Details").unwrap();
    assert_eq!(editor.document().get(second).unwrap().name, "Details");
    assert!(editor.undo().unwrap());
    assert_eq!(editor.document().get(second).unwrap().name, "Page 2");
    assert!(editor.redo().unwrap());
    assert!(matches!(
        editor.rename_page(second, "   "),
        Err(EditorError::InvalidValue { field: "name", .. })
    ));

    // Delete current page switches to the remaining page and can be undone.
    let deleted = editor.delete_page(second).unwrap();
    assert_eq!(deleted, 2); // page + ellipse
    assert_eq!(editor.page_ids(), &[first]);
    assert_eq!(editor.current_page().unwrap(), first);
    assert!(editor.selection().is_empty());
    assert!(editor.undo().unwrap());
    assert_eq!(editor.page_ids(), &[first, second]);
    assert_eq!(editor.current_page().unwrap(), second);
    assert!(editor.document().contains(shape_on_second));
    assert_eq!(editor.selection(), &[shape_on_second]);
    assert!(editor.redo().unwrap());
    assert_eq!(editor.page_ids(), &[first]);

    // Deleting the last remaining page fails and leaves state intact.
    assert!(matches!(
        editor.delete_page(first),
        Err(EditorError::Document(DocumentError::CannotDeleteLastPage))
    ));
    assert_eq!(editor.page_ids(), &[first]);
    editor.document().validate().unwrap();
}

#[test]
fn move_node_to_page_and_snapshot_round_trip_preserve_new_properties() {
    let mut editor = Editor::new(DocumentKind::Design);
    let first = page(&editor);
    let frame = editor
        .add_shape(NodeKind::Frame, Rect::new(100.0, 50.0, 200.0, 150.0))
        .unwrap();
    let child = editor
        .add_shape_in(
            frame,
            NodeKind::Rectangle,
            Rect::new(10.0, 20.0, 40.0, 30.0),
        )
        .unwrap();
    editor
        .set_selection_fill(Color::from_rgb8(0x11, 0x22, 0x33))
        .unwrap();
    editor.set_selection_rotation(15.0).unwrap();
    editor.set_selection_opacity(0.75).unwrap();
    let second = editor.create_page("Second").unwrap();

    editor.select_single(child).unwrap();
    editor.move_node_to_page(child, second).unwrap();
    assert_eq!(editor.document().parent(child), Some(second));
    let moved = editor.document().get(child).unwrap();
    assert_eq!(
        moved.transform,
        Transform::new(110.0, 70.0, 40.0, 30.0).with_rotation(15.0)
    );
    assert!(editor.undo().unwrap());
    assert_eq!(editor.document().parent(child), Some(frame));
    assert_eq!(editor.current_page().unwrap(), first);
    assert!(editor.redo().unwrap());
    assert_eq!(editor.document().parent(child), Some(second));

    let json = editor.to_json().unwrap();
    let restored = Editor::from_json(&json).unwrap();
    assert_eq!(restored.current_page().unwrap(), second);
    let node = restored.document().get(child).unwrap();
    assert_eq!(
        node.transform,
        Transform::new(110.0, 70.0, 40.0, 30.0).with_rotation(15.0)
    );
    assert_eq!(node.opacity, 0.75);
    assert_eq!(node.transform.rotation, 15.0);
    assert_eq!(
        node.fills,
        vec![Paint::solid(Color::from_rgb8(0x11, 0x22, 0x33))]
    );
    restored.document().validate().unwrap();

    let bytes = editor.to_postcard().unwrap();
    let restored = Editor::from_postcard(&bytes).unwrap();
    assert_eq!(restored.page_ids().len(), 2);
    restored.document().validate().unwrap();
}

#[test]
fn reparent_node_moves_into_container_and_undo_restores_parent() {
    let mut editor = Editor::new(DocumentKind::Design);
    let page_id = page(&editor);
    let frame = editor
        .add_shape(NodeKind::Frame, Rect::new(0.0, 0.0, 200.0, 120.0))
        .unwrap();
    let rect = editor
        .add_shape(NodeKind::Rectangle, Rect::new(20.0, 30.0, 40.0, 50.0))
        .unwrap();

    editor.reparent_node(rect, frame, 0).unwrap();
    assert_eq!(editor.document().parent(rect), Some(frame));
    assert_eq!(editor.document().children(frame).unwrap(), &[rect]);
    assert_eq!(editor.undo_label(), Some("Reparent"));
    assert!(editor.undo().unwrap());
    assert_eq!(editor.document().parent(rect), Some(page_id));
    assert_eq!(editor.document().children(page_id).unwrap(), &[frame, rect]);
    assert!(editor.redo().unwrap());
    assert_eq!(editor.document().parent(rect), Some(frame));
    editor.document().validate().unwrap();
}

#[test]
fn move_page_reorders_with_undo_and_preserves_context() {
    let mut editor = Editor::new(DocumentKind::Design);
    let first = page(&editor);
    editor
        .add_shape(NodeKind::Rectangle, Rect::new(0.0, 0.0, 20.0, 20.0))
        .unwrap();
    let second = editor.create_page("Second").unwrap();
    let shape = editor
        .add_shape(NodeKind::Ellipse, Rect::new(5.0, 5.0, 10.0, 10.0))
        .unwrap();
    let third = editor.create_page("Third").unwrap();
    editor.switch_page(second).unwrap();
    editor.select_single(shape).unwrap();

    editor.move_page(second, 0).unwrap();
    assert_eq!(editor.page_ids(), &[second, first, third]);
    assert_eq!(editor.current_page().unwrap(), second);
    assert_eq!(editor.selection(), &[shape]);
    assert_eq!(editor.undo_label(), Some("Move page"));
    assert!(editor.undo().unwrap());
    assert_eq!(editor.page_ids(), &[first, second, third]);
    assert_eq!(editor.current_page().unwrap(), second);
    assert_eq!(editor.selection(), &[shape]);
    assert!(editor.redo().unwrap());
    assert_eq!(editor.page_ids(), &[second, first, third]);
    assert_eq!(editor.current_page().unwrap(), second);
    assert_eq!(editor.selection(), &[shape]);

    editor.mark_clean();
    editor.move_page(second, 0).unwrap();
    assert!(!editor.state().dirty);
    assert_eq!(editor.undo_label(), Some("Move page"));
    assert!(matches!(
        editor.move_page(first, 3),
        Err(EditorError::Document(DocumentError::InvalidChildIndex {
            index: 3,
            len: 3,
            ..
        }))
    ));
    assert!(matches!(
        editor.move_page(shape, 0),
        Err(EditorError::InvalidOperation(_))
    ));
    assert_eq!(editor.page_ids(), &[second, first, third]);
    editor.document().validate().unwrap();
}

#[test]
fn duplicate_page_clones_subtree_with_undo_and_context() {
    let mut editor = Editor::new(DocumentKind::Design);
    let first = page(&editor);
    let frame = editor
        .add_shape(NodeKind::Frame, Rect::new(10.0, 20.0, 100.0, 80.0))
        .unwrap();
    let child = editor
        .add_shape_in(frame, NodeKind::Rectangle, Rect::new(5.0, 6.0, 20.0, 30.0))
        .unwrap();
    let second = editor.create_page("Second").unwrap();
    editor.switch_page(first).unwrap();
    editor.select_single(child).unwrap();

    let copy = editor.duplicate_page(first, Some(1)).unwrap();
    assert_eq!(editor.page_ids(), &[first, copy, second]);
    assert_eq!(editor.current_page().unwrap(), copy);
    assert!(editor.selection().is_empty());
    assert_eq!(editor.undo_label(), Some("Duplicate page"));
    let copied_children = editor.document().children(copy).unwrap();
    assert_eq!(copied_children.len(), 1);
    let copied_frame = copied_children[0];
    assert_ne!(copied_frame, frame);
    assert_eq!(
        editor.document().get(copied_frame).unwrap().transform,
        Transform::new(10.0, 20.0, 100.0, 80.0)
    );
    let copied_child = editor.document().children(copied_frame).unwrap()[0];
    assert_ne!(copied_child, child);
    assert_eq!(
        editor.document().get(copied_child).unwrap().transform,
        Transform::new(5.0, 6.0, 20.0, 30.0)
    );

    assert!(editor.undo().unwrap());
    assert_eq!(editor.page_ids(), &[first, second]);
    assert_eq!(editor.current_page().unwrap(), first);
    assert_eq!(editor.selection(), &[child]);
    assert!(!editor.document().contains(copy));
    assert!(editor.redo().unwrap());
    assert_eq!(editor.page_ids(), &[first, copy, second]);
    assert_eq!(editor.current_page().unwrap(), copy);
    assert!(editor.selection().is_empty());

    let appended = editor.duplicate_page(second, None).unwrap();
    assert_eq!(editor.page_ids(), &[first, copy, second, appended]);
    assert!(editor.selection().is_empty());
    assert!(matches!(
        editor.duplicate_page(first, Some(5)),
        Err(EditorError::Document(DocumentError::InvalidChildIndex {
            index: 5,
            len: 4,
            ..
        }))
    ));
    assert!(matches!(
        editor.duplicate_page(child, None),
        Err(EditorError::InvalidOperation(_))
    ));
    editor.document().validate().unwrap();
}

#[test]
fn copy_nodes_to_page_preserves_absolute_transform_and_undo() {
    let mut editor = Editor::new(DocumentKind::Design);
    let first = page(&editor);
    let frame = editor
        .add_shape(NodeKind::Frame, Rect::new(100.0, 50.0, 200.0, 150.0))
        .unwrap();
    editor.select_single(frame).unwrap();
    editor.set_selection_rotation(10.0).unwrap();
    let child = editor
        .add_shape_in(
            frame,
            NodeKind::Rectangle,
            Rect::new(10.0, 20.0, 40.0, 30.0),
        )
        .unwrap();
    editor.select_single(child).unwrap();
    editor.set_selection_rotation(15.0).unwrap();
    let second = editor.create_page("Second").unwrap();
    editor.switch_page(first).unwrap();
    editor.select_single(child).unwrap();

    let copies = editor.copy_nodes_to_page(&[child], second, 0.0).unwrap();
    assert_eq!(copies.len(), 1);
    let copy = copies[0];
    assert_eq!(editor.document().parent(copy), Some(second));
    assert_eq!(editor.current_page().unwrap(), second);
    assert_eq!(editor.selection(), &[copy]);
    assert_eq!(
        editor.document().get(copy).unwrap().transform,
        Transform::new(110.0, 70.0, 40.0, 30.0).with_rotation(25.0)
    );
    assert_eq!(editor.document().parent(child), Some(frame));
    assert_eq!(editor.undo_label(), Some("Copy to page"));

    assert!(editor.undo().unwrap());
    assert!(!editor.document().contains(copy));
    assert_eq!(editor.current_page().unwrap(), first);
    assert_eq!(editor.selection(), &[child]);
    assert!(editor.redo().unwrap());
    assert!(editor.document().contains(copy));
    assert_eq!(editor.current_page().unwrap(), second);
    assert_eq!(editor.selection(), &[copy]);

    let offset_copies = editor
        .copy_nodes_to_page(&[frame, child], second, 5.0)
        .unwrap();
    assert_eq!(offset_copies.len(), 1);
    let frame_copy = offset_copies[0];
    assert_eq!(
        editor.document().get(frame_copy).unwrap().transform,
        Transform::new(105.0, 55.0, 200.0, 150.0).with_rotation(10.0)
    );
    assert_eq!(editor.document().children(frame_copy).unwrap().len(), 1);

    assert!(matches!(
        editor.copy_nodes_to_page(&[child], frame, 0.0),
        Err(EditorError::InvalidOperation(_))
    ));
    assert!(matches!(
        editor.copy_nodes_to_page(&[NodeId::new(999, 1)], second, 0.0),
        Err(EditorError::Document(DocumentError::NodeNotFound(_)))
    ));
    assert!(matches!(
        editor.copy_nodes_to_page(&[first], second, 0.0),
        Err(EditorError::InvalidOperation(_))
    ));
    assert!(matches!(
        editor.copy_nodes_to_page(&[child], second, f32::NAN),
        Err(EditorError::InvalidValue {
            field: "offset",
            ..
        })
    ));
    assert!(
        editor
            .copy_nodes_to_page(&[], second, 0.0)
            .unwrap()
            .is_empty()
    );
    editor.document().validate().unwrap();
}

#[test]
fn text_rich_commands_set_runs_list_objects_and_path_with_undo() {
    let mut editor = Editor::new(DocumentKind::Design);
    let text = editor
        .add_shape(NodeKind::Text, Rect::new(0.0, 0.0, 200.0, 40.0))
        .unwrap();
    let runs = vec![TextRun {
        start: 0,
        end: 4,
        font_size: Some(22.0),
        font_weight: Some(700),
        color: Some(Color::from_rgb8(255, 0, 0)),
        ..TextRun::default()
    }];
    editor.set_node_text_runs(text, runs.clone()).unwrap();
    let payload = editor.document().get(text).unwrap().text.clone().unwrap();
    assert_eq!(payload.runs, runs);
    assert!(editor.undo().unwrap());
    assert!(
        editor
            .document()
            .get(text)
            .unwrap()
            .text
            .as_deref()
            .unwrap()
            .runs
            .is_empty()
    );
    assert!(editor.redo().unwrap());
    assert_eq!(
        editor
            .document()
            .get(text)
            .unwrap()
            .text
            .as_deref()
            .unwrap()
            .runs,
        runs
    );
    assert!(matches!(
        editor.set_node_text_runs(
            text,
            vec![TextRun {
                start: 0,
                end: 99,
                ..TextRun::default()
            }]
        ),
        Err(EditorError::Document(DocumentError::InvalidValue { .. }))
    ));

    let list = ListStyle {
        kind: ListKind::Ordered,
        indent: 16.0,
        start: 1,
    };
    editor.set_node_text_list(text, Some(list)).unwrap();
    assert_eq!(
        editor
            .document()
            .get(text)
            .unwrap()
            .text
            .as_deref()
            .unwrap()
            .list,
        Some(list)
    );
    assert!(editor.undo().unwrap());
    assert!(
        editor
            .document()
            .get(text)
            .unwrap()
            .text
            .as_deref()
            .unwrap()
            .list
            .is_none()
    );

    let objects = vec![InlineObject {
        offset: 1,
        width: 12.0,
        height: 12.0,
        baseline: None,
        node_id: None,
        asset_ref: None,
    }];
    editor
        .set_node_text_inline_objects(text, objects.clone())
        .unwrap();
    assert_eq!(
        editor
            .document()
            .get(text)
            .unwrap()
            .text
            .as_deref()
            .unwrap()
            .inline_objects,
        objects
    );
    assert!(editor.undo().unwrap());

    let path = TextOnPath {
        node_id: None,
        path: vec![TextPathSegment::Linear {
            from: Point::new(0.0, 0.0),
            to: Point::new(80.0, 0.0),
        }],
        start_offset: 4.0,
    };
    editor
        .set_node_text_on_path(text, Some(path.clone()))
        .unwrap();
    assert_eq!(
        editor
            .document()
            .get(text)
            .unwrap()
            .text
            .as_deref()
            .unwrap()
            .on_path,
        Some(path)
    );
    assert!(editor.undo().unwrap());
    editor.document().validate().unwrap();
}
