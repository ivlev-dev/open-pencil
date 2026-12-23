//! Unit tests for the editor layer.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use open_pencil_graph::{DocumentError, DocumentKind, NodeId, NodeKind, Point, Size, Transform};

use crate::*;

fn page(editor: &Editor) -> NodeId {
    editor.current_page().unwrap()
}

#[test]
fn initial_state_and_tool_catalog() {
    let editor = Editor::new(DocumentKind::Design);
    let current = editor.current_page().unwrap();
    assert_eq!(editor.state().current_page, Some(current));
    assert!(editor.selection().is_empty());
    assert_eq!(editor.active_tool(), Tool::Select);
    assert_eq!(editor.viewport().zoom, 1.0);
    assert_eq!(editor.viewport().pan, Point::ZERO);
    assert!(!editor.state().dirty);
    assert_eq!(editor.state().version, 0);
    assert_eq!(editor.state().document_version, 0);
    assert!(!editor.can_undo());
    assert!(!editor.can_redo());
    assert_eq!(editor.listener_count(), 0);
    assert_eq!(editor.document().kind(), DocumentKind::Design);
    assert!(editor.document().is_page(current));
    assert_eq!(
        Editor::new(DocumentKind::Board).document().kind(),
        DocumentKind::Board
    );
    assert_eq!(
        Editor::new(DocumentKind::Slides).document().kind(),
        DocumentKind::Slides
    );

    assert_eq!(Tool::ALL.len(), 20);
    let mut names = HashSet::new();
    for tool in Tool::ALL {
        assert!(names.insert(tool.name()));
        let json = serde_json::to_string(&tool).unwrap();
        let decoded: Tool = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, tool);
        let bytes = postcard::to_allocvec(&tool).unwrap();
        assert_eq!(postcard::from_bytes::<Tool>(&bytes).unwrap(), tool);
    }
}

#[test]
fn create_nested_nodes_selection_and_counters() {
    let mut editor = Editor::new(DocumentKind::Design);
    let current_page = page(&editor);
    let mut observed_versions = Vec::new();
    let frame = editor.create_node(NodeKind::Frame).unwrap();
    observed_versions.push(editor.state().version);
    assert_eq!(editor.selection(), &[frame]);
    assert_eq!(editor.primary_selection(), Some(frame));
    assert_eq!(editor.document().parent(frame), Some(current_page));
    assert_eq!(editor.document().get(frame).unwrap().name, "Frame");
    assert!(editor.state().dirty);
    assert_eq!(
        editor.state().document_version,
        editor.document().revision()
    );

    let rect = editor
        .create_node_in(frame, NodeKind::Rectangle, "Box")
        .unwrap();
    observed_versions.push(editor.state().version);
    assert_eq!(editor.selection(), &[rect]);
    assert_eq!(editor.document().parent(rect), Some(frame));
    assert_eq!(editor.document().get(rect).unwrap().name, "Box");
    assert_eq!(editor.document().children(frame).unwrap(), &[rect]);

    let text = editor.create_node(NodeKind::Text).unwrap();
    observed_versions.push(editor.state().version);
    let text_node = editor.document().get(text).unwrap();
    assert!(text_node.text.is_some());
    assert_eq!(text_node.text.as_ref().unwrap().font_size, 16.0);
    assert_eq!(editor.document().parent(text), Some(current_page));

    let sticky = editor.create_node(NodeKind::Sticky).unwrap();
    assert!(editor.document().get(sticky).unwrap().text.is_some());

    assert!(observed_versions.windows(2).all(|pair| pair[0] < pair[1]));

    editor.mark_clean();
    assert!(!editor.state().dirty);

    editor.select(&[frame, rect]).unwrap();
    assert_eq!(editor.selection(), &[frame, rect]);
    assert_eq!(editor.primary_selection(), Some(rect));

    let deleted = editor.delete_selection().unwrap();
    assert_eq!(deleted, 2);
    assert!(editor.selection().is_empty());
    assert!(!editor.document().contains(frame));
    assert!(!editor.document().contains(rect));
    assert!(editor.document().contains(text));
    assert!(editor.document().contains(sticky));
    editor.document().validate().unwrap();

    assert!(editor.undo().unwrap());
    assert!(editor.document().contains(frame));
    assert!(editor.document().contains(rect));
    assert_eq!(editor.selection(), &[frame, rect]);
    assert!(editor.state().dirty);
    editor.document().validate().unwrap();

    assert!(editor.redo().unwrap());
    assert!(!editor.document().contains(frame));
    assert!(editor.selection().is_empty());
}

#[test]
fn duplicate_selection_copies_subtree_with_offset() {
    let mut editor = Editor::new(DocumentKind::Design);
    let current_page = page(&editor);
    let frame = editor.create_node(NodeKind::Frame).unwrap();
    let a = editor
        .create_node_in(frame, NodeKind::Rectangle, "A")
        .unwrap();
    let b = editor
        .create_node_in(frame, NodeKind::Ellipse, "B")
        .unwrap();
    editor.select_single(frame).unwrap();
    let copies = editor.duplicate_selection().unwrap();
    assert_eq!(copies.len(), 1);
    let copy = copies[0];
    assert_ne!(copy, frame);
    assert_eq!(editor.selection(), &[copy]);
    assert_eq!(editor.document().parent(copy), Some(current_page));
    assert_eq!(editor.document().get(copy).unwrap().name, "Frame");
    assert_eq!(editor.document().get(copy).unwrap().transform.x, 10.0);
    assert_eq!(editor.document().get(copy).unwrap().transform.y, 10.0);
    let copy_children = editor.document().children(copy).unwrap().to_vec();
    assert_eq!(copy_children.len(), 2);
    assert_ne!(copy_children[0], a);
    assert_ne!(copy_children[1], b);
    assert_eq!(editor.document().get(copy_children[0]).unwrap().name, "A");
    assert_eq!(editor.document().get(copy_children[1]).unwrap().name, "B");
    assert_eq!(editor.document().children(frame).unwrap(), &[a, b]);
    editor.document().validate().unwrap();

    assert!(editor.undo().unwrap());
    assert!(!editor.document().contains(copy));
    assert_eq!(editor.selection(), &[frame]);
    assert!(editor.redo().unwrap());
    assert!(editor.document().contains(copy));
    assert_eq!(editor.selection(), &[copy]);

    let with_offset = editor.duplicate_selection_with_offset(-4.0).unwrap();
    assert_eq!(with_offset.len(), 1);
    assert_eq!(
        editor.document().get(with_offset[0]).unwrap().transform.x,
        6.0
    );
    editor.document().validate().unwrap();
}

#[test]
fn move_resize_rename_visibility_and_lock() {
    let mut editor = Editor::new(DocumentKind::Design);
    let rect = editor.create_node(NodeKind::Rectangle).unwrap();
    editor.rename_node(rect, "Box").unwrap();
    assert_eq!(editor.document().get(rect).unwrap().name, "Box");
    assert_eq!(editor.undo_label(), Some("Rename"));
    assert!(editor.undo().unwrap());
    assert_eq!(editor.document().get(rect).unwrap().name, "Rectangle");
    assert_eq!(editor.redo_label(), Some("Rename"));
    assert!(editor.redo().unwrap());
    assert_eq!(editor.document().get(rect).unwrap().name, "Box");

    editor.move_node_by(rect, 5.0, 7.0).unwrap();
    assert_eq!(editor.document().get(rect).unwrap().transform.x, 5.0);
    assert_eq!(editor.document().get(rect).unwrap().transform.y, 7.0);
    editor.move_node_to(rect, 20.0, 30.0).unwrap();
    assert_eq!(editor.document().get(rect).unwrap().transform.x, 20.0);
    assert_eq!(editor.document().get(rect).unwrap().transform.y, 30.0);
    editor.resize_node(rect, 50.0, 60.0).unwrap();
    assert_eq!(editor.document().get(rect).unwrap().transform.width, 50.0);
    assert_eq!(editor.document().get(rect).unwrap().transform.height, 60.0);

    editor.select_single(rect).unwrap();
    editor.set_selection_visible(false).unwrap();
    editor.set_selection_locked(true).unwrap();
    assert!(!editor.document().get(rect).unwrap().visible);
    assert!(editor.document().get(rect).unwrap().locked);
    editor.set_node_visible(rect, true).unwrap();
    editor.set_node_locked(rect, false).unwrap();
    assert!(editor.document().get(rect).unwrap().visible);
    assert!(!editor.document().get(rect).unwrap().locked);

    editor.move_selection_by(-5.0, -10.0).unwrap();
    assert_eq!(editor.document().get(rect).unwrap().transform.x, 15.0);
    assert_eq!(editor.document().get(rect).unwrap().transform.y, 20.0);
    editor.move_selection_to(100.0, 200.0).unwrap();
    assert_eq!(editor.document().get(rect).unwrap().transform.x, 100.0);
    assert_eq!(editor.document().get(rect).unwrap().transform.y, 200.0);
    editor.resize_selection(70.0, 80.0).unwrap();
    assert_eq!(editor.document().get(rect).unwrap().transform.width, 70.0);
    assert_eq!(editor.document().get(rect).unwrap().transform.height, 80.0);
    editor.rename_selected("Final").unwrap();
    assert_eq!(editor.document().get(rect).unwrap().name, "Final");
    assert_eq!(editor.selection(), &[rect]);
    editor.document().validate().unwrap();
}

#[test]
fn reorder_front_and_back_preserve_order() {
    let mut editor = Editor::new(DocumentKind::Design);
    let current_page = page(&editor);
    let a = editor
        .create_node_in(current_page, NodeKind::Rectangle, "A")
        .unwrap();
    let b = editor
        .create_node_in(current_page, NodeKind::Rectangle, "B")
        .unwrap();
    let c = editor
        .create_node_in(current_page, NodeKind::Rectangle, "C")
        .unwrap();
    assert_eq!(
        editor.document().children(current_page).unwrap(),
        &[a, b, c]
    );
    editor.select_single(a).unwrap();
    editor.bring_selection_to_front().unwrap();
    assert_eq!(
        editor.document().children(current_page).unwrap(),
        &[b, c, a]
    );
    assert!(editor.undo().unwrap());
    assert_eq!(
        editor.document().children(current_page).unwrap(),
        &[a, b, c]
    );
    editor.select_single(c).unwrap();
    editor.send_selection_to_back().unwrap();
    assert_eq!(
        editor.document().children(current_page).unwrap(),
        &[c, a, b]
    );
    assert!(editor.undo().unwrap());
    assert_eq!(
        editor.document().children(current_page).unwrap(),
        &[a, b, c]
    );

    editor.select(&[a, c]).unwrap();
    editor.bring_selection_to_front().unwrap();
    assert_eq!(
        editor.document().children(current_page).unwrap(),
        &[b, a, c]
    );
    assert_eq!(editor.selection(), &[a, c]);
    editor.select_single(a).unwrap();
    editor.send_node_to_back(a).unwrap();
    assert_eq!(
        editor.document().children(current_page).unwrap(),
        &[a, b, c]
    );
    editor.select_single(c).unwrap();
    editor.bring_node_to_front(c).unwrap();
    assert_eq!(
        editor.document().children(current_page).unwrap(),
        &[a, b, c]
    );
    editor.reorder_node(c, 1).unwrap();
    assert_eq!(
        editor.document().children(current_page).unwrap(),
        &[a, c, b]
    );
    editor.document().validate().unwrap();
}

#[test]
fn selection_commands() {
    let mut editor = Editor::new(DocumentKind::Design);
    let frame = editor.create_node(NodeKind::Frame).unwrap();
    let child_a = editor
        .create_node_in(frame, NodeKind::Rectangle, "Child A")
        .unwrap();
    let child_b = editor
        .create_node_in(frame, NodeKind::Ellipse, "Child B")
        .unwrap();
    let standalone = editor.create_node(NodeKind::Rectangle).unwrap();

    editor.select_none();
    assert!(editor.selection().is_empty());

    editor.select_single(frame).unwrap();
    editor.select_children();
    assert_eq!(editor.selection(), &[child_a, child_b]);
    editor.select_parent();
    assert_eq!(editor.selection(), &[frame]);
    editor.select_siblings();
    assert_eq!(editor.selection(), &[frame, standalone]);

    editor.select_none();
    editor.select_single(child_a).unwrap();
    editor.select_siblings();
    assert_eq!(editor.selection(), &[child_a, child_b]);
    editor.select_parent();
    assert_eq!(editor.selection(), &[frame]);
    editor.select_parent();
    assert!(editor.selection().is_empty());

    editor.select(&[frame, standalone]).unwrap();
    editor.select_children();
    assert_eq!(editor.selection(), &[child_a, child_b]);
    editor.select_none();
    editor.select(&[frame, standalone]).unwrap();
    editor.select_parent();
    assert!(editor.selection().is_empty());

    editor.select_none();
    editor.select_all().unwrap();
    assert_eq!(editor.selection(), &[frame, standalone]);

    let missing = NodeId::new(999, 1);
    assert!(matches!(
        editor.select(&[missing]),
        Err(EditorError::Document(DocumentError::NodeNotFound(id))) if id == missing
    ));
    let current_page = page(&editor);
    assert!(matches!(
        editor.select(&[current_page]),
        Err(EditorError::InvalidOperation(_))
    ));
    editor.document().validate().unwrap();
}

#[test]
fn selection_sanitizes_duplicates_and_tracks_top_level_nodes() {
    let mut editor = Editor::new(DocumentKind::Design);
    let frame = editor.create_node(NodeKind::Frame).unwrap();
    let child = editor
        .create_node_in(frame, NodeKind::Rectangle, "Child")
        .unwrap();
    let standalone = editor.create_node(NodeKind::Ellipse).unwrap();
    let sibling = editor
        .create_node_in(frame, NodeKind::Rectangle, "Sibling")
        .unwrap();

    editor.select(&[frame, child, frame, child]).unwrap();
    assert_eq!(editor.selection(), &[frame, child]);

    let page = page(&editor);
    let missing = NodeId::new(999, 1);
    assert!(editor.select(&[child, missing]).is_err());
    assert_eq!(editor.selection(), &[frame, child]);

    editor.select(&[frame, child, sibling, standalone]).unwrap();
    editor.move_selection_by(5.0, 7.0).unwrap();
    assert_eq!(editor.document().get(frame).unwrap().transform.x, 5.0);
    assert_eq!(editor.document().get(standalone).unwrap().transform.x, 5.0);
    assert_eq!(editor.document().get(child).unwrap().transform.x, 0.0);
    assert_eq!(editor.document().get(sibling).unwrap().transform.x, 0.0);
    editor.undo().unwrap();

    editor.select(&[frame, child, sibling]).unwrap();
    let deleted = editor.delete_selection().unwrap();
    assert_eq!(deleted, 3);
    assert!(editor.selection().is_empty());
    assert!(!editor.document().contains(frame));
    assert!(editor.document().contains(standalone));
    editor.undo().unwrap();
    assert!(editor.document().contains(frame));
    assert!(editor.document().contains(child));
    assert_eq!(editor.document().parent(child), Some(frame));
    assert_eq!(editor.document().children(page).unwrap().len(), 2);
    editor.document().validate().unwrap();
}

#[test]
fn group_and_ungroup_preserve_geometry_and_undo() {
    let mut editor = Editor::new(DocumentKind::Design);
    let a = editor.create_node(NodeKind::Rectangle).unwrap();
    editor.rename_node(a, "A").unwrap();
    editor.move_node_to(a, 10.0, 20.0).unwrap();
    editor.resize_node(a, 100.0, 50.0).unwrap();
    let b = editor.create_node(NodeKind::Ellipse).unwrap();
    editor.rename_node(b, "B").unwrap();
    editor.move_node_to(b, 50.0, 80.0).unwrap();
    editor.resize_node(b, 60.0, 40.0).unwrap();
    let c = editor.create_node(NodeKind::Rectangle).unwrap();
    editor.rename_node(c, "C").unwrap();
    editor.move_node_to(c, 200.0, 300.0).unwrap();

    editor.select(&[b, a]).unwrap();
    let group = editor.group_selection().unwrap().unwrap();
    let current_page = page(&editor);
    assert_eq!(editor.selection(), &[group]);
    assert_eq!(editor.document().parent(group), Some(current_page));
    assert_eq!(editor.document().get(group).unwrap().kind, NodeKind::Group);
    assert_eq!(editor.document().children(group).unwrap(), &[a, b]);
    let group_transform = editor.document().get(group).unwrap().transform;
    assert_eq!(group_transform.x, 10.0);
    assert_eq!(group_transform.y, 20.0);
    assert_eq!(group_transform.width, 100.0);
    assert_eq!(group_transform.height, 100.0);
    let a_transform = editor.document().get(a).unwrap().transform;
    assert_eq!((a_transform.x, a_transform.y), (0.0, 0.0));
    let b_transform = editor.document().get(b).unwrap().transform;
    assert_eq!((b_transform.x, b_transform.y), (40.0, 60.0));
    assert_eq!(
        editor.document().children(current_page).unwrap(),
        &[c, group]
    );
    editor.document().validate().unwrap();

    assert!(editor.undo().unwrap());
    assert!(!editor.document().contains(group));
    assert_eq!(editor.document().parent(a), Some(current_page));
    assert_eq!(editor.document().parent(b), Some(current_page));
    assert_eq!(
        editor.document().children(current_page).unwrap(),
        &[a, b, c]
    );
    let a_transform = editor.document().get(a).unwrap().transform;
    assert_eq!((a_transform.x, a_transform.y), (10.0, 20.0));
    let b_transform = editor.document().get(b).unwrap().transform;
    assert_eq!((b_transform.x, b_transform.y), (50.0, 80.0));
    assert_eq!(editor.selection(), &[b, a]);

    assert!(editor.redo().unwrap());
    assert!(editor.document().contains(group));
    assert_eq!(editor.selection(), &[group]);

    let released = editor.ungroup_selection().unwrap();
    assert_eq!(released, vec![a, b]);
    assert_eq!(editor.selection(), &[a, b]);
    assert!(!editor.document().contains(group));
    assert_eq!(editor.document().parent(a), Some(current_page));
    assert_eq!(editor.document().parent(b), Some(current_page));
    assert_eq!(
        editor.document().children(current_page).unwrap(),
        &[c, a, b]
    );
    let a_transform = editor.document().get(a).unwrap().transform;
    assert_eq!((a_transform.x, a_transform.y), (10.0, 20.0));
    let b_transform = editor.document().get(b).unwrap().transform;
    assert_eq!((b_transform.x, b_transform.y), (50.0, 80.0));
    editor.document().validate().unwrap();

    assert!(editor.undo().unwrap());
    assert!(editor.document().contains(group));
    assert_eq!(editor.selection(), &[group]);
    assert_eq!(editor.document().children(group).unwrap(), &[a, b]);
    editor.document().validate().unwrap();

    // Grouping across different parents lifts nodes into a group under the common ancestor.
    editor.clear_history();
    let mut editor = Editor::new(DocumentKind::Design);
    let parent_a = editor.create_node(NodeKind::Frame).unwrap();
    editor.move_node_to(parent_a, 100.0, 0.0).unwrap();
    let a = editor
        .create_node_in(parent_a, NodeKind::Rectangle, "A")
        .unwrap();
    editor.move_node_to(a, 10.0, 20.0).unwrap();
    editor.select_none();
    let parent_b = editor.create_node(NodeKind::Frame).unwrap();
    editor.move_node_to(parent_b, 300.0, 0.0).unwrap();
    let b = editor
        .create_node_in(parent_b, NodeKind::Ellipse, "B")
        .unwrap();
    editor.move_node_to(b, 5.0, 10.0).unwrap();
    editor.select(&[a, b]).unwrap();
    let group = editor.group_selection().unwrap().unwrap();
    let current_page = page(&editor);
    assert_eq!(editor.document().parent(group), Some(current_page));
    assert_eq!(editor.document().children(group).unwrap(), &[a, b]);
    let group_transform = editor.document().get(group).unwrap().transform;
    assert_eq!(group_transform.x, 110.0);
    assert_eq!(group_transform.y, 10.0);
    assert_eq!(group_transform.width, 295.0);
    assert_eq!(group_transform.height, 110.0);
    let a_transform = editor.document().get(a).unwrap().transform;
    assert_eq!((a_transform.x, a_transform.y), (0.0, 10.0));
    let b_transform = editor.document().get(b).unwrap().transform;
    assert_eq!((b_transform.x, b_transform.y), (195.0, 0.0));
    editor.document().validate().unwrap();
}

#[test]
fn tool_viewport_and_fit() {
    let mut editor = Editor::new(DocumentKind::Design);
    for tool in Tool::ALL {
        editor.set_tool(tool);
        assert_eq!(editor.active_tool(), tool);
    }
    assert_eq!(editor.active_tool(), Tool::Zoom);

    editor.set_viewport(Point::new(10.0, 20.0), 2.0).unwrap();
    let viewport = editor.viewport();
    assert_eq!(
        viewport.world_to_screen(Point::new(3.0, 4.0)),
        Point::new(16.0, 28.0)
    );
    assert_eq!(
        viewport.screen_to_world(Point::new(16.0, 28.0)),
        Point::new(3.0, 4.0)
    );
    editor.pan_by(5.0, -5.0).unwrap();
    assert_eq!(editor.viewport().pan, Point::new(15.0, 15.0));
    editor.set_pan(Point::new(0.0, 0.0)).unwrap();
    assert_eq!(editor.viewport().pan, Point::ZERO);
    editor.set_zoom(1000.0).unwrap();
    assert_eq!(editor.viewport().zoom, MAX_ZOOM);
    editor.set_zoom(0.00001).unwrap();
    assert_eq!(editor.viewport().zoom, MIN_ZOOM);
    editor.set_zoom(1.0).unwrap();
    editor.zoom_by(2.0).unwrap();
    assert_eq!(editor.viewport().zoom, 2.0);
    assert!(matches!(
        editor.set_zoom(0.0),
        Err(EditorError::InvalidValue { .. })
    ));
    assert!(matches!(
        editor.set_zoom(f32::NAN),
        Err(EditorError::InvalidValue { .. })
    ));
    assert!(matches!(
        editor.zoom_by(-1.0),
        Err(EditorError::InvalidValue { .. })
    ));
    assert!(matches!(
        editor.pan_by(f32::INFINITY, 0.0),
        Err(EditorError::InvalidValue { .. })
    ));

    let frame = editor.create_node(NodeKind::Frame).unwrap();
    editor.move_node_to(frame, 100.0, 100.0).unwrap();
    editor.resize_node(frame, 200.0, 100.0).unwrap();
    editor.select_none();
    assert!(matches!(
        editor.fit_to_selection(Size::new(800.0, 600.0), 0.0),
        Err(EditorError::EmptySelection)
    ));
    editor.select_single(frame).unwrap();
    editor
        .fit_to_selection(Size::new(800.0, 600.0), 0.0)
        .unwrap();
    assert!((editor.viewport().zoom - 4.0).abs() < 1e-4);
    assert!((editor.viewport().pan.x + 400.0).abs() < 1e-3);
    assert!((editor.viewport().pan.y + 300.0).abs() < 1e-3);
    let center = editor.viewport().world_to_screen(Point::new(200.0, 150.0));
    assert!((center.x - 400.0).abs() < 1e-3);
    assert!((center.y - 300.0).abs() < 1e-3);
    let world = editor.viewport().screen_to_world(Point::new(400.0, 300.0));
    assert!((world.x - 200.0).abs() < 1e-3);
    assert!((world.y - 150.0).abs() < 1e-3);

    editor.fit_to_page(Size::new(800.0, 600.0), 50.0).unwrap();
    assert!((editor.viewport().zoom - 3.5).abs() < 1e-4);
    assert!((editor.viewport().pan.x + 300.0).abs() < 1e-3);
    assert!((editor.viewport().pan.y + 225.0).abs() < 1e-3);

    editor.select_none();
    editor.fit(Size::new(800.0, 600.0), 0.0).unwrap();
    assert!((editor.viewport().zoom - 4.0).abs() < 1e-4);
    editor.pan_by(10.0, 10.0).unwrap();
    editor.fit_to_page(Size::new(800.0, 600.0), 0.0).unwrap();
    assert!((editor.viewport().zoom - 4.0).abs() < 1e-4);

    assert!(matches!(
        editor.fit(Size::new(0.0, 600.0), 0.0),
        Err(EditorError::InvalidValue { .. })
    ));
    assert!(matches!(
        editor.fit(Size::new(800.0, 600.0), -1.0),
        Err(EditorError::InvalidValue { .. })
    ));
}

#[test]
fn undo_redo_restores_selection_and_clears_redo_branch() {
    let mut editor = Editor::new(DocumentKind::Design);
    let a = editor.create_node(NodeKind::Rectangle).unwrap();
    editor.rename_node(a, "A").unwrap();
    editor.move_node_to(a, 10.0, 10.0).unwrap();
    let b = editor.create_node(NodeKind::Ellipse).unwrap();
    editor.rename_node(b, "B").unwrap();
    assert_eq!(editor.history().undo_len(), 5);
    assert_eq!(editor.undo_label(), Some("Rename"));
    assert_eq!(editor.selection(), &[b]);

    assert!(editor.undo().unwrap());
    assert_eq!(editor.document().get(b).unwrap().name, "Ellipse");
    assert_eq!(editor.selection(), &[b]);
    assert!(editor.undo().unwrap());
    assert!(!editor.document().contains(b));
    assert_eq!(editor.selection(), &[a]);
    assert_eq!(editor.document().get(a).unwrap().transform.x, 10.0);
    assert_eq!(editor.redo_label(), Some("Create node"));
    assert!(editor.redo().unwrap());
    assert!(editor.document().contains(b));
    assert_eq!(editor.selection(), &[b]);
    assert_eq!(editor.document().get(b).unwrap().name, "Ellipse");
    assert!(editor.redo().unwrap());
    assert_eq!(editor.document().get(b).unwrap().name, "B");
    assert_eq!(editor.selection(), &[b]);

    // Undo in the middle, then a new edit discards the redo branch.
    assert!(editor.undo().unwrap());
    assert!(editor.can_redo());
    editor.rename_node(a, "A2").unwrap();
    assert!(!editor.can_redo());
    assert!(!editor.redo().unwrap());
    assert_eq!(editor.selection(), &[b]);

    let mut guard = 0;
    while editor.undo().unwrap() {
        guard += 1;
        assert!(guard < 100);
    }
    assert!(!editor.can_undo());
    assert!(editor.selection().is_empty());
    assert!(!editor.undo().unwrap());
    assert!(editor.redo().unwrap());
    assert_eq!(editor.document().get(a).unwrap().name, "Rectangle");
    assert_eq!(editor.selection(), &[a]);
}

#[test]
fn listeners_receive_state_events() {
    let mut editor = Editor::new(DocumentKind::Design);
    let events = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&events);
    let subscription = editor.subscribe(move |event| sink.borrow_mut().push(event.clone()));
    assert_eq!(editor.listener_count(), 1);

    let node = editor.create_node(NodeKind::Rectangle).unwrap();
    {
        let captured = events.borrow();
        assert!(
            captured
                .iter()
                .any(|event| matches!(event, EditorEvent::DocumentChanged { .. }))
        );
        assert!(captured.iter().any(|event| matches!(
            event,
            EditorEvent::SelectionChanged { selection } if selection == &[node]
        )));
    }
    events.borrow_mut().clear();
    editor.set_tool(Tool::Rectangle);
    {
        let captured = events.borrow();
        assert_eq!(
            captured.as_slice(),
            &[EditorEvent::ToolChanged {
                tool: Tool::Rectangle
            }]
        );
    }
    events.borrow_mut().clear();
    editor.set_tool(Tool::Rectangle);
    assert!(events.borrow().is_empty());

    editor.set_zoom(2.0).unwrap();
    assert!(matches!(
        events.borrow().as_slice(),
        [EditorEvent::ViewportChanged { zoom, .. }] if (*zoom - 2.0).abs() < 1e-6
    ));
    events.borrow_mut().clear();
    editor.select_none();
    assert!(matches!(
        events.borrow().as_slice(),
        [EditorEvent::SelectionChanged { selection }] if selection.is_empty()
    ));
    events.borrow_mut().clear();
    editor.rename_node(node, "Renamed").unwrap();
    assert!(matches!(
        events.borrow().as_slice(),
        [EditorEvent::DocumentChanged { .. }]
    ));

    assert!(editor.unsubscribe(subscription));
    assert!(!editor.unsubscribe(subscription));
    assert_eq!(editor.listener_count(), 0);
    events.borrow_mut().clear();
    editor.set_tool(Tool::Text);
    assert!(events.borrow().is_empty());
}

#[test]
fn editor_snapshot_round_trip_json_and_postcard() {
    let mut editor = Editor::new(DocumentKind::Design);
    let frame = editor.create_node(NodeKind::Frame).unwrap();
    editor.rename_node(frame, "Root").unwrap();
    let rect = editor
        .create_node_in(frame, NodeKind::Rectangle, "Box")
        .unwrap();
    editor.resize_node(rect, 42.0, 24.0).unwrap();
    editor.select(&[frame, rect]).unwrap();
    editor.set_viewport(Point::new(12.0, 34.0), 1.5).unwrap();
    editor.set_tool(Tool::Hand);
    editor.mark_clean();
    editor.move_node_by(frame, 1.0, 2.0).unwrap();
    assert!(editor.state().dirty);

    let snapshot = editor.snapshot();
    let json = editor.to_json().unwrap();
    assert_eq!(json, serde_json::to_string(&snapshot).unwrap());
    let restored = Editor::from_json(&json).unwrap();
    assert_eq!(restored.snapshot(), snapshot);
    assert_eq!(restored.selection(), &[frame, rect]);
    assert_eq!(restored.state().viewport, editor.state().viewport);
    assert_eq!(restored.active_tool(), Tool::Hand);
    assert_eq!(restored.document().get(frame).unwrap().name, "Root");
    assert!(!restored.can_undo());
    restored.document().validate().unwrap();

    let bytes = editor.to_postcard().unwrap();
    assert_eq!(bytes, postcard::to_allocvec(&snapshot).unwrap());
    let restored = Editor::from_postcard(&bytes).unwrap();
    assert_eq!(restored.snapshot(), snapshot);
    restored.document().validate().unwrap();

    let mut invalid = snapshot.clone();
    let page = page(&editor);
    invalid.state.selection = vec![page];
    assert!(matches!(
        Editor::from_snapshot(invalid),
        Err(EditorError::InvalidSnapshot(_))
    ));
    let mut invalid = snapshot.clone();
    invalid.state.current_page = Some(frame);
    assert!(matches!(
        Editor::from_snapshot(invalid),
        Err(EditorError::InvalidSnapshot(_))
    ));
    let mut invalid = snapshot.clone();
    invalid.state.selection.push(frame);
    assert!(matches!(
        Editor::from_snapshot(invalid),
        Err(EditorError::InvalidSnapshot(_))
    ));
    assert!(matches!(
        Editor::from_json("{bad"),
        Err(EditorError::Serialization { .. })
    ));
    assert!(matches!(
        Editor::from_postcard(&[0xff]),
        Err(EditorError::Serialization { .. })
    ));
}

#[test]
fn editor_validation_errors_leave_state_unchanged() {
    let mut editor = Editor::new(DocumentKind::Design);
    let missing = NodeId::new(999, 1);
    assert!(matches!(
        editor.rename_node(missing, "x"),
        Err(EditorError::Document(DocumentError::NodeNotFound(id))) if id == missing
    ));
    assert!(matches!(
        editor.move_node_by(missing, 1.0, 1.0),
        Err(EditorError::Document(DocumentError::NodeNotFound(id))) if id == missing
    ));
    assert!(matches!(
        editor.resize_node(missing, 10.0, 10.0),
        Err(EditorError::Document(DocumentError::NodeNotFound(id))) if id == missing
    ));
    assert_eq!(editor.delete_selection().unwrap(), 0);
    assert!(editor.duplicate_selection().unwrap().is_empty());
    assert_eq!(editor.group_selection().unwrap(), None);
    assert!(editor.ungroup_selection().unwrap().is_empty());
    assert!(matches!(
        editor.rename_selected("x"),
        Err(EditorError::EmptySelection)
    ));
    assert!(matches!(
        editor.duplicate_selection_with_offset(f32::NAN),
        Err(EditorError::InvalidValue { .. })
    ));
    assert!(matches!(
        editor.resize_selection(-1.0, 10.0),
        Err(EditorError::InvalidValue { .. })
    ));
    let rect = editor.create_node(NodeKind::Rectangle).unwrap();
    assert!(matches!(
        editor.resize_node(rect, -1.0, 10.0),
        Err(EditorError::Document(DocumentError::InvalidValue { .. }))
    ));
    assert!(matches!(
        editor.move_selection_by(f32::NAN, 0.0),
        Err(EditorError::InvalidValue { .. })
    ));
    assert!(matches!(
        editor.move_node_to(rect, f32::NAN, 0.0),
        Err(EditorError::Document(DocumentError::InvalidValue { .. }))
    ));
    assert_eq!(
        editor.document().get(rect).unwrap().transform,
        Transform::new(0.0, 0.0, 100.0, 100.0)
    );
}
