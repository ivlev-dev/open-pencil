//! Undoable editor tests for variables and components/instances.

use open_pencil_graph::{
    Color, DocumentKind, NodeKind, Paint, Point, Rect, VariableType, VariableValue,
};

use crate::{Editor, EditorError};

fn snapshot_without_revision(editor: &Editor) -> open_pencil_graph::DocumentSnapshot {
    let mut snapshot = editor.document().snapshot();
    snapshot.revision = 0;
    snapshot
}

#[test]
fn variable_commands_undo_redo_and_binding_resolution() {
    let mut editor = Editor::new(DocumentKind::Design);
    let page = editor.current_page().unwrap();
    let collection = editor.create_variable_collection("Theme").unwrap();
    let default_mode = editor
        .document()
        .get_variable_collection(&collection)
        .unwrap()
        .default_mode
        .clone();
    let dark = editor.add_variable_mode(&collection, "Dark").unwrap();
    let brand = editor
        .create_variable(&collection, "brand", VariableType::Color)
        .unwrap();
    let opacity = editor
        .create_variable(&collection, "opacity", VariableType::Float)
        .unwrap();
    editor
        .set_variable_value(
            &brand,
            &dark,
            VariableValue::Color(Color::from_rgb8(255, 0, 0)),
        )
        .unwrap();
    editor
        .set_variable_value(
            &brand,
            &default_mode,
            VariableValue::Color(Color::from_rgb8(0, 0, 255)),
        )
        .unwrap();
    editor
        .set_variable_alias(&opacity, &dark, &opacity)
        .unwrap_err();
    editor.rename_variable(&brand, "primary").unwrap();

    let node = editor
        .add_shape(NodeKind::Rectangle, Rect::new(0.0, 0.0, 100.0, 100.0))
        .unwrap();
    editor.bind_variable(node, "fills.0.color", &brand).unwrap();
    editor.bind_variable(node, "opacity", &opacity).unwrap();
    editor
        .set_variable_value(&opacity, &default_mode, VariableValue::Float(0.5))
        .unwrap();
    editor
        .set_variable_value(&opacity, &dark, VariableValue::Float(0.25))
        .unwrap();
    editor
        .set_node_variable_mode(node, &collection, Some(&dark))
        .unwrap();
    let resolved = editor.document().resolve_node(node).unwrap();
    assert_eq!(
        resolved.fills[0].kind,
        open_pencil_graph::PaintKind::Solid(Color::from_rgb8(255, 0, 0))
    );
    assert!((resolved.opacity - 0.25).abs() < f32::EPSILON);
    editor.document().validate().unwrap();

    let before = snapshot_without_revision(&editor);
    let dirty_before = editor.state().dirty;
    assert!(dirty_before);
    // Undo node mode, two variable value writes, and both bindings.
    for _ in 0..5 {
        assert!(editor.undo().unwrap());
    }
    assert!(
        editor
            .document()
            .get(node)
            .unwrap()
            .bound_variables
            .is_empty()
    );
    editor.document().validate().unwrap();
    for _ in 0..5 {
        assert!(editor.redo().unwrap());
    }
    assert_eq!(snapshot_without_revision(&editor), before);
    editor.document().validate().unwrap();

    // Deleting a variable is undoable and removes bindings.
    editor.delete_variable(&brand).unwrap();
    assert!(
        !editor
            .document()
            .get(node)
            .unwrap()
            .bound_variables
            .contains_key("fills.0.color")
    );
    editor.undo().unwrap();
    assert!(
        editor
            .document()
            .get(node)
            .unwrap()
            .bound_variables
            .contains_key("fills.0.color")
    );
    editor.document().validate().unwrap();

    let page_still = editor.current_page().unwrap();
    assert_eq!(page_still, page);
    let json = editor.to_json().unwrap();
    let restored = Editor::from_json(&json).unwrap();
    assert_eq!(
        snapshot_without_revision(&restored),
        snapshot_without_revision(&editor)
    );
    let postcard = editor.to_postcard().unwrap();
    let restored = Editor::from_postcard(&postcard).unwrap();
    assert_eq!(
        snapshot_without_revision(&restored),
        snapshot_without_revision(&editor)
    );
    restored.document().validate().unwrap();
}

#[test]
fn component_instance_overrides_sync_reset_swap_detach_and_sets() {
    let mut editor = Editor::new(DocumentKind::Design);
    let frame = editor
        .add_shape(NodeKind::Frame, Rect::new(0.0, 0.0, 200.0, 100.0))
        .unwrap();
    let component = editor.create_component_from_selection().unwrap();
    assert_eq!(component, frame);
    assert_eq!(
        editor.document().get(component).unwrap().kind,
        NodeKind::Component
    );

    let master_child = editor
        .add_shape_in(
            component,
            NodeKind::Rectangle,
            Rect::new(10.0, 10.0, 50.0, 50.0),
        )
        .unwrap();
    editor.set_node_opacity(master_child, 0.75).unwrap();
    editor.document().validate().unwrap();

    let instance = editor
        .create_instance_on_current_page(component, Point::new(300.0, 0.0))
        .unwrap();
    assert_eq!(
        editor.document().get(instance).unwrap().kind,
        NodeKind::Instance
    );
    let instance_child = editor
        .document()
        .get(instance)
        .unwrap()
        .children
        .first()
        .copied()
        .unwrap();
    assert_eq!(
        editor.document().get(instance_child).unwrap().source_id,
        Some(master_child)
    );

    // Editing inside the instance records overrides without touching the master.
    editor.set_node_opacity(instance_child, 0.25).unwrap();
    editor
        .set_node_fills(
            instance_child,
            vec![Paint::solid(Color::from_rgb8(255, 0, 0))],
        )
        .unwrap();
    editor
        .rename_node(instance_child, "Instance child")
        .unwrap();
    assert_eq!(editor.document().get(master_child).unwrap().opacity, 0.75);
    assert_eq!(
        editor.document().get(master_child).unwrap().name,
        "Rectangle"
    );
    assert_eq!(editor.document().get(instance_child).unwrap().opacity, 0.25);
    let overrides = &editor.document().get(instance).unwrap().instance_overrides;
    let stored = overrides.get(&master_child).expect("child override");
    assert_eq!(stored.opacity, Some(0.25));
    assert_eq!(stored.name.as_deref(), Some("Instance child"));
    editor.document().validate().unwrap();

    // Undo and redo the override edits together.
    editor.undo().unwrap();
    assert_eq!(
        editor.document().get(instance_child).unwrap().name,
        "Rectangle"
    );
    editor.redo().unwrap();
    assert_eq!(
        editor.document().get(instance_child).unwrap().name,
        "Instance child"
    );
    editor.document().validate().unwrap();

    // Master edit plus sync: non-overridden properties propagate, overrides stick.
    editor.rename_node(master_child, "Master renamed").unwrap();
    editor.set_node_opacity(master_child, 0.6).unwrap();
    editor.sync_instance(instance).unwrap();
    let synced_child = editor
        .document()
        .get(instance)
        .unwrap()
        .children
        .first()
        .copied()
        .unwrap();
    assert_eq!(
        editor.document().get(synced_child).unwrap().name,
        "Instance child"
    );
    assert_eq!(editor.document().get(synced_child).unwrap().opacity, 0.25);
    assert_eq!(
        editor.document().get(master_child).unwrap().name,
        "Master renamed"
    );
    editor.document().validate().unwrap();

    let before_reset = snapshot_without_revision(&editor);
    editor.reset_overrides(instance).unwrap();
    let reset_child = editor
        .document()
        .get(instance)
        .unwrap()
        .children
        .first()
        .copied()
        .unwrap();
    assert!(
        editor
            .document()
            .get(instance)
            .unwrap()
            .instance_overrides
            .is_empty()
    );
    assert_eq!(
        editor.document().get(reset_child).unwrap().name,
        "Master renamed"
    );
    assert_eq!(editor.document().get(reset_child).unwrap().opacity, 0.6);
    editor.document().validate().unwrap();
    editor.undo().unwrap();
    assert_eq!(snapshot_without_revision(&editor), before_reset);
    editor.redo().unwrap();
    editor.document().validate().unwrap();

    // Second component for swap and component set.
    let second_frame = editor
        .add_shape(NodeKind::Frame, Rect::new(0.0, 200.0, 120.0, 80.0))
        .unwrap();
    let second = editor.create_component_from_selection().unwrap();
    assert_eq!(second, second_frame);
    let second_child = editor
        .add_shape_in(second, NodeKind::Ellipse, Rect::new(0.0, 0.0, 20.0, 20.0))
        .unwrap();
    editor.document().validate().unwrap();

    // Cycle errors through editor.
    let cycle = editor.create_instance(component, component, Point::ZERO);
    assert!(matches!(
        cycle,
        Err(EditorError::Document(
            open_pencil_graph::DocumentError::ComponentCycle { .. }
        ))
    ));

    let swapped_instance = editor
        .create_instance_on_current_page(component, Point::new(400.0, 0.0))
        .unwrap();
    editor.swap_instance(swapped_instance, second).unwrap();
    let swapped = editor.document().get(swapped_instance).unwrap();
    assert_eq!(swapped.component_id, Some(second));
    assert_eq!(swapped.children.len(), 1);
    assert_eq!(
        editor
            .document()
            .get(swapped.children[0])
            .unwrap()
            .source_id,
        Some(second_child)
    );
    editor.document().validate().unwrap();

    // Component set from selection.
    editor.select(&[component, second]).unwrap();
    let set_id = editor.create_component_set_from_selection().unwrap();
    assert_eq!(
        editor.document().get(set_id).unwrap().kind,
        NodeKind::ComponentSet
    );
    assert_eq!(
        editor.document().get(component).unwrap().component_set_id,
        Some(set_id)
    );
    assert_eq!(
        editor.document().get(second).unwrap().component_set_id,
        Some(set_id)
    );
    editor.document().validate().unwrap();
    editor.undo().unwrap();
    assert_eq!(
        editor.document().get(component).unwrap().component_set_id,
        None
    );
    editor.redo().unwrap();
    editor.document().validate().unwrap();

    // Detach converts the instance into ordinary nodes.
    editor.detach_instance(swapped_instance).unwrap();
    let detached = editor.document().get(swapped_instance).unwrap();
    assert_eq!(detached.kind, NodeKind::Frame);
    assert!(detached.component_id.is_none());
    assert!(detached.source_id.is_none());
    assert!(detached.instance_overrides.is_empty());
    assert!(
        editor
            .document()
            .get(detached.children[0])
            .unwrap()
            .source_id
            .is_none()
    );
    editor.document().validate().unwrap();
    editor.undo().unwrap();
    assert_eq!(
        editor.document().get(swapped_instance).unwrap().kind,
        NodeKind::Instance
    );
    editor.document().validate().unwrap();

    // Editor snapshot round trip preserves component data and overrides.
    let json = editor.to_json().unwrap();
    let restored = Editor::from_json(&json).unwrap();
    assert_eq!(
        snapshot_without_revision(&restored),
        snapshot_without_revision(&editor)
    );
    let postcard = editor.to_postcard().unwrap();
    let restored = Editor::from_postcard(&postcard).unwrap();
    assert_eq!(
        snapshot_without_revision(&restored),
        snapshot_without_revision(&editor)
    );
    restored.document().validate().unwrap();
}
