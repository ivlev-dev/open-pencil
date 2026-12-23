//! Editor tests for component auto-sync, properties, variants, slots, and behaviors.

use std::collections::BTreeMap;

use open_pencil_graph::{
    Behavior, Color, ComponentPropertyType, ComponentPropertyValue, DocumentKind, NodeId, NodeKind,
    Paint, Point, Rect,
};
use smol_str::SmolStr;

use crate::Editor;

fn snapshot_without_revision(editor: &Editor) -> open_pencil_graph::DocumentSnapshot {
    let mut snapshot = editor.document().snapshot();
    snapshot.revision = 0;
    snapshot
}

fn child_with_source(editor: &Editor, parent: NodeId, source: NodeId) -> NodeId {
    editor
        .document()
        .subtree_preorder(parent)
        .skip(1)
        .find(|id| {
            editor
                .document()
                .get(*id)
                .is_some_and(|node| node.source_id == Some(source))
        })
        .expect("child with source id")
}

#[test]
fn editor_auto_syncs_master_edits_and_undo_is_transactional() {
    let mut editor = Editor::new(DocumentKind::Design);
    let frame = editor
        .add_shape(NodeKind::Frame, Rect::new(0.0, 0.0, 120.0, 40.0))
        .unwrap();
    let component = editor.create_component_from_selection().unwrap();
    assert_eq!(component, frame);
    let label = editor
        .add_shape_in(component, NodeKind::Text, Rect::new(0.0, 0.0, 80.0, 20.0))
        .unwrap();
    editor.set_node_opacity(label, 0.5).unwrap();
    let instance = editor
        .create_instance_on_current_page(component, Point::new(200.0, 0.0))
        .unwrap();
    let instance_label = child_with_source(&editor, instance, label);
    editor.set_node_opacity(instance_label, 0.25).unwrap();
    editor
        .rename_node(instance_label, "Instance label")
        .unwrap();

    let before = snapshot_without_revision(&editor);
    editor
        .set_node_text_content(label, "Master updated")
        .unwrap();
    editor
        .set_node_fills(label, vec![Paint::solid(Color::from_rgb8(10, 200, 30))])
        .unwrap();
    editor.resize_node(component, 200.0, 80.0).unwrap();
    let after = snapshot_without_revision(&editor);

    let instance_label = child_with_source(&editor, instance, label);
    assert_eq!(
        editor
            .document()
            .get(instance_label)
            .unwrap()
            .text
            .as_ref()
            .unwrap()
            .content
            .as_ref(),
        "Master updated"
    );
    assert_eq!(
        editor.document().get(instance_label).unwrap().fills[0],
        Paint::solid(Color::from_rgb8(10, 200, 30))
    );
    assert_eq!(editor.document().get(instance_label).unwrap().opacity, 0.25);
    assert_eq!(
        editor.document().get(instance_label).unwrap().name,
        "Instance label"
    );
    assert_eq!(
        editor.document().get(instance).unwrap().transform.width,
        200.0
    );
    editor.document().validate().unwrap();

    for _ in 0..3 {
        assert!(editor.undo().unwrap());
    }
    assert_eq!(snapshot_without_revision(&editor), before);
    for _ in 0..3 {
        assert!(editor.redo().unwrap());
    }
    assert_eq!(snapshot_without_revision(&editor), after);
    editor.document().validate().unwrap();
}

#[test]
fn editor_component_properties_variants_slots_and_behaviors_round_trip() {
    let mut editor = Editor::new(DocumentKind::Design);
    let frame = editor
        .add_shape(NodeKind::Frame, Rect::new(0.0, 0.0, 160.0, 80.0))
        .unwrap();
    let component = editor.create_component_from_selection().unwrap();
    assert_eq!(component, frame);
    assert_eq!(
        editor.document().get(component).unwrap().kind,
        NodeKind::Component
    );
    let label = editor
        .add_shape_in(component, NodeKind::Text, Rect::new(0.0, 0.0, 120.0, 24.0))
        .unwrap();
    let slot = editor
        .add_shape_in(
            component,
            NodeKind::Frame,
            Rect::new(10.0, 30.0, 120.0, 30.0),
        )
        .unwrap();
    editor.set_slot_name(slot, "content").unwrap();
    let behavior = Behavior::new("b1", "Click", "click", "open");
    editor
        .set_behaviors(component, vec![behavior.clone()])
        .unwrap();
    let text_prop = editor
        .create_component_property(
            component,
            "title",
            ComponentPropertyType::Text,
            Some(ComponentPropertyValue::Text("Default".into())),
            Some(label),
        )
        .unwrap();
    let instance = editor
        .create_instance_on_current_page(component, Point::new(300.0, 0.0))
        .unwrap();
    let instance_label = child_with_source(&editor, instance, label);
    assert_eq!(
        editor
            .document()
            .get(instance_label)
            .unwrap()
            .text
            .as_ref()
            .unwrap()
            .content
            .as_ref(),
        "Default"
    );
    assert_eq!(
        editor.document().get(instance).unwrap().behaviors,
        vec![behavior]
    );
    editor
        .set_instance_property_value(
            instance,
            &text_prop,
            ComponentPropertyValue::Text("Hello".into()),
        )
        .unwrap();
    let instance_label = child_with_source(&editor, instance, label);
    assert_eq!(
        editor
            .document()
            .get(instance_label)
            .unwrap()
            .text
            .as_ref()
            .unwrap()
            .content
            .as_ref(),
        "Hello"
    );
    editor.undo().unwrap();
    let instance_label = child_with_source(&editor, instance, label);
    assert_eq!(
        editor
            .document()
            .get(instance_label)
            .unwrap()
            .text
            .as_ref()
            .unwrap()
            .content
            .as_ref(),
        "Default"
    );
    editor.redo().unwrap();

    let content = editor
        .add_shape(NodeKind::Rectangle, Rect::new(500.0, 0.0, 20.0, 20.0))
        .unwrap();
    editor
        .set_instance_slot_content(instance, "content", &[content])
        .unwrap();
    let instance_slot = editor
        .document()
        .find_instance_slot(instance, "content")
        .unwrap();
    assert_eq!(editor.document().parent(content), Some(instance_slot));
    let before_slot_sync = snapshot_without_revision(&editor);
    editor.resize_node(component, 180.0, 90.0).unwrap();
    let new_slot = editor
        .document()
        .find_instance_slot(instance, "content")
        .unwrap();
    assert_eq!(editor.document().parent(content), Some(new_slot));
    editor.undo().unwrap();
    assert_eq!(snapshot_without_revision(&editor), before_slot_sync);
    editor.redo().unwrap();

    editor
        .add_shape(NodeKind::Frame, Rect::new(0.0, 200.0, 80.0, 30.0))
        .unwrap();
    let small = editor.create_component_from_selection().unwrap();
    editor
        .add_shape(NodeKind::Frame, Rect::new(200.0, 200.0, 160.0, 30.0))
        .unwrap();
    let large = editor.create_component_from_selection().unwrap();
    editor
        .set_component_variant_property(small, "size", "small")
        .unwrap();
    editor
        .set_component_variant_property(large, "size", "large")
        .unwrap();
    editor.select(&[small, large]).unwrap();
    let set = editor.create_component_set_from_selection().unwrap();
    assert_eq!(
        editor.document().get(set).unwrap().kind,
        NodeKind::ComponentSet
    );
    assert!(
        editor
            .document()
            .get(set)
            .unwrap()
            .variant_definitions
            .iter()
            .any(|definition| definition.name == "size")
    );
    let variant_instance = editor
        .create_instance_on_current_page(small, Point::new(400.0, 200.0))
        .unwrap();
    editor
        .set_instance_variant_property(variant_instance, "size", "large")
        .unwrap();
    assert_eq!(
        editor
            .document()
            .get(variant_instance)
            .unwrap()
            .component_id,
        Some(large)
    );
    assert_eq!(
        editor
            .document()
            .get(variant_instance)
            .unwrap()
            .transform
            .width,
        160.0
    );
    editor.undo().unwrap();
    let variant_instance = editor
        .document()
        .get(variant_instance)
        .map(|node| node.id)
        .unwrap();
    assert_eq!(
        editor
            .document()
            .get(variant_instance)
            .unwrap()
            .component_id,
        Some(small)
    );
    editor.redo().unwrap();

    let mut wanted = BTreeMap::new();
    wanted.insert(SmolStr::new("size"), SmolStr::new("large"));
    editor
        .set_instance_variant_properties(variant_instance, wanted)
        .unwrap();
    editor
        .delete_component_property(component, &text_prop)
        .unwrap();
    assert!(
        !editor
            .document()
            .component_property_definitions(component)
            .iter()
            .any(|definition| definition.id == text_prop)
    );
    editor.undo().unwrap();
    assert!(
        editor
            .document()
            .component_property_definitions(component)
            .iter()
            .any(|definition| definition.id == text_prop)
    );
    editor.document().validate().unwrap();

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
