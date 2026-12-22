//! Tests for components, instances, component sets, overrides, and sync operations.

use crate::*;

fn page(doc: &Document) -> NodeId {
    doc.default_page().unwrap()
}

fn parent(doc: &Document, id: NodeId) -> NodeId {
    doc.parent(id).unwrap()
}

fn snapshot_without_revision(doc: &Document) -> DocumentSnapshot {
    let mut snapshot = doc.snapshot();
    snapshot.revision = 0;
    snapshot
}

fn build_component(doc: &mut Document) -> (NodeId, NodeId, NodeId) {
    let page = page(doc);
    let mut tx = doc.transaction();
    let component = tx
        .create_node(Some(page), NodeKind::Component, "Button")
        .unwrap();
    tx.set_transform(component, Transform::new(10.0, 20.0, 120.0, 40.0))
        .unwrap();
    tx.set_fills(component, vec![Paint::solid(Color::from_rgb8(10, 20, 30))])
        .unwrap();
    let label = tx
        .create_node(Some(component), NodeKind::Rectangle, "Background")
        .unwrap();
    tx.set_transform(label, Transform::new(0.0, 0.0, 120.0, 40.0))
        .unwrap();
    tx.set_opacity(label, 0.5).unwrap();
    tx.set_fills(label, vec![Paint::solid(Color::WHITE)])
        .unwrap();
    let nested = tx
        .create_node(Some(component), NodeKind::Text, "Label")
        .unwrap();
    tx.set_text_content(nested, "Click").unwrap();
    tx.commit().unwrap();
    (component, label, nested)
}

#[test]
fn create_component_and_instance_clones_children_with_links() {
    let mut doc = Document::new(DocumentKind::Design);
    let (component, label, text) = build_component(&mut doc);
    let page = page(&doc);
    let (instance, changes) = doc
        .create_instance(component, page, Point::new(200.0, 300.0))
        .unwrap();
    assert!(!changes.is_empty());
    let node = doc.get(instance).unwrap();
    assert_eq!(node.kind, NodeKind::Instance);
    assert_eq!(node.component_id, Some(component));
    assert_eq!(node.source_id, Some(component));
    assert_eq!(node.transform.x, 200.0);
    assert_eq!(node.transform.y, 300.0);
    assert_eq!(node.transform.width, 120.0);
    assert_eq!(node.transform.height, 40.0);
    assert!(node.instance_overrides.is_empty());
    assert_eq!(node.children.len(), 2);
    let child_a = node.children[0];
    let child_b = node.children[1];
    let child_a_node = doc.get(child_a).unwrap();
    assert_eq!(child_a_node.source_id, Some(label));
    assert_eq!(child_a_node.fills[0], Paint::solid(Color::WHITE));
    let child_b_node = doc.get(child_b).unwrap();
    assert_eq!(child_b_node.source_id, Some(text));
    assert_eq!(
        child_b_node.text.as_ref().unwrap().content.as_ref(),
        "Click"
    );
    assert_ne!(child_a, label);
    assert_ne!(child_b, text);
    doc.validate().unwrap();

    let (single_rect, _) = doc
        .create_node(Some(page), NodeKind::Rectangle, "Card")
        .unwrap();
    let converted = doc.create_component_from_ids(&[single_rect]).unwrap();
    assert_eq!(converted.0, single_rect);
    assert_eq!(doc.get(single_rect).unwrap().kind, NodeKind::Component);

    let (first, _) = doc
        .create_node(Some(page), NodeKind::Rectangle, "First")
        .unwrap();
    let (second, _) = doc
        .create_node(Some(page), NodeKind::Rectangle, "Second")
        .unwrap();
    doc.move_to(first, 40.0, 50.0).unwrap();
    doc.move_to(second, 140.0, 50.0).unwrap();
    let (wrapped, _) = doc.create_component_from_ids(&[first, second]).unwrap();
    assert_eq!(doc.get(wrapped).unwrap().kind, NodeKind::Component);
    assert_eq!(parent(&doc, first), wrapped);
    assert_eq!(parent(&doc, second), wrapped);
    assert_eq!(doc.get(wrapped).unwrap().transform.x, 40.0);
    assert_eq!(doc.get(wrapped).unwrap().transform.width, 200.0);

    assert!(matches!(
        doc.create_instance(NodeId::new(999, 1), page, Point::ZERO),
        Err(DocumentError::NodeNotFound(_))
    ));
    assert!(matches!(
        doc.create_instance(converted.0, page, Point::new(f32::NAN, 0.0)),
        Err(DocumentError::InvalidValue { .. })
    ));
    assert!(matches!(
        doc.mark_as_component(converted.0),
        Err(DocumentError::InvalidInstanceOperation { .. })
    ));
}

#[test]
fn component_cycles_are_rejected() {
    let mut doc = Document::new(DocumentKind::Design);
    let (component, _, _) = build_component(&mut doc);
    // Placing an instance of a component inside its own subtree is a cycle.
    let result = doc.create_instance(component, component, Point::ZERO);
    assert!(matches!(result, Err(DocumentError::ComponentCycle { .. })));
    doc.validate().unwrap();

    // Swapping an instance nested inside a component to that component is also a cycle.
    let page = page(&doc);
    let (other, _) = doc
        .create_node(Some(page), NodeKind::Component, "Other")
        .unwrap();
    let (instance, _) = doc.create_instance(other, component, Point::ZERO).unwrap();
    assert!(matches!(
        doc.swap_instance(instance, component),
        Err(DocumentError::ComponentCycle { .. })
    ));
    doc.validate().unwrap();
}

#[test]
fn overrides_are_stored_on_instance_and_survive_sync_but_not_reset() {
    let mut doc = Document::new(DocumentKind::Design);
    let (component, label, text) = build_component(&mut doc);
    let page = page(&doc);
    let (instance, _) = doc
        .create_instance(component, page, Point::new(200.0, 300.0))
        .unwrap();
    let mut tx = doc.transaction();
    let child = tx.document().children(instance).unwrap()[0];
    tx.set_opacity(child, 0.9).unwrap();
    tx.set_fills(child, vec![Paint::solid(Color::from_rgb8(255, 0, 0))])
        .unwrap();
    tx.rename(child, "Override label").unwrap();
    tx.commit().unwrap();

    // Master is untouched, instance child changed, override stored on instance root.
    assert_eq!(doc.get(label).unwrap().opacity, 0.5);
    assert_eq!(doc.get(label).unwrap().name, "Background");
    assert_eq!(doc.get(child).unwrap().opacity, 0.9);
    assert_eq!(doc.get(child).unwrap().name, "Override label");
    let stored = doc
        .get(instance)
        .unwrap()
        .instance_overrides
        .get(&label)
        .expect("child override");
    assert_eq!(stored.opacity, Some(0.9));
    assert_eq!(stored.name.as_deref(), Some("Override label"));
    assert_eq!(
        stored.fills.as_ref().unwrap()[0],
        Paint::solid(Color::from_rgb8(255, 0, 0))
    );

    // Rename the master text and change its opacity; sync updates both children,
    // reapplying the override on the first child.
    let mut tx = doc.transaction();
    tx.set_opacity(label, 0.2).unwrap();
    tx.set_text_content(text, "Master changed").unwrap();
    tx.commit().unwrap();
    let changes = doc.sync_instance(instance).unwrap();
    assert!(!changes.is_empty());
    let children = doc.get(instance).unwrap().children.clone();
    assert_eq!(children.len(), 2);
    assert_eq!(doc.get(children[0]).unwrap().opacity, 0.9);
    assert_eq!(doc.get(children[0]).unwrap().name, "Override label");
    assert_eq!(
        doc.get(children[1])
            .unwrap()
            .text
            .as_ref()
            .unwrap()
            .content
            .as_ref(),
        "Master changed"
    );
    doc.validate().unwrap();

    // Reset drops overrides and rebuilds from the master.
    let before_reset = doc.snapshot();
    let reset_changes = doc.reset_instance_overrides(instance).unwrap();
    assert!(doc.get(instance).unwrap().instance_overrides.is_empty());
    let children = doc.get(instance).unwrap().children.clone();
    assert_eq!(doc.get(children[0]).unwrap().opacity, 0.2);
    assert_eq!(doc.get(children[0]).unwrap().name, "Background");
    doc.validate().unwrap();
    doc.revert(&reset_changes).unwrap();
    assert_eq!(
        snapshot_without_revision(&doc),
        snapshot_without_revision(&Document::from_snapshot(before_reset).unwrap())
    );
    doc.apply(&reset_changes).unwrap();
    assert!(doc.get(instance).unwrap().instance_overrides.is_empty());
    doc.validate().unwrap();
}

#[test]
fn root_overrides_and_instance_history_undo_redo() {
    let mut doc = Document::new(DocumentKind::Design);
    let (component, _, _) = build_component(&mut doc);
    let page = page(&doc);
    let (instance, create_changes) = doc
        .create_instance(component, page, Point::new(50.0, 60.0))
        .unwrap();
    let mut history = History::<()>::new();
    history.record("create instance", create_changes, None, (), ());

    let override_changes = doc.set_opacity(instance, 0.3).unwrap();
    let opacity_changes = {
        // set_opacity records both the node field and the instance override; construct a
        // ChangeSet from the returned changes to replay through history.
        override_changes
    };
    history.record("opacity", opacity_changes.clone(), None, (), ());
    let node = doc.get(instance).unwrap();
    assert_eq!(node.opacity, 0.3);
    let root_override = node
        .instance_overrides
        .get(&component)
        .expect("root override");
    assert_eq!(root_override.opacity, Some(0.3));
    assert_eq!(node.instance_overrides.len(), 1);

    let mut tx = doc.transaction();
    tx.set_fills(instance, vec![Paint::solid(Color::from_rgb8(1, 2, 3))])
        .unwrap();
    let fill_changes = tx.commit().unwrap();
    history.record("fills", fill_changes.clone(), None, (), ());
    assert_eq!(
        doc.get(component).unwrap().fills[0],
        Paint::solid(Color::from_rgb8(10, 20, 30))
    );
    assert_eq!(
        doc.get(instance).unwrap().fills[0],
        Paint::solid(Color::from_rgb8(1, 2, 3))
    );

    history.undo(&mut doc).unwrap();
    assert_eq!(
        doc.get(instance).unwrap().fills[0],
        Paint::solid(Color::from_rgb8(10, 20, 30))
    );
    assert_eq!(
        doc.get(instance).unwrap().instance_overrides[&component].opacity,
        Some(0.3)
    );
    history.undo(&mut doc).unwrap();
    assert_eq!(doc.get(instance).unwrap().opacity, 1.0);
    assert!(doc.get(instance).unwrap().instance_overrides.is_empty());
    history.undo(&mut doc).unwrap();
    assert!(!doc.contains(instance));
    history.redo(&mut doc).unwrap();
    history.redo(&mut doc).unwrap();
    history.redo(&mut doc).unwrap();
    assert_eq!(doc.get(instance).unwrap().opacity, 0.3);
    assert_eq!(
        doc.get(instance).unwrap().fills[0],
        Paint::solid(Color::from_rgb8(1, 2, 3))
    );
    doc.validate().unwrap();
}

#[test]
fn swap_detach_component_set_and_snapshot_roundtrip() {
    let mut doc = Document::new(DocumentKind::Design);
    let (component, _, _) = build_component(&mut doc);
    let (other, other_child) = {
        let page = page(&doc);
        let mut tx = doc.transaction();
        let other = tx
            .create_node(Some(page), NodeKind::Component, "Secondary")
            .unwrap();
        tx.set_transform(other, Transform::new(0.0, 0.0, 80.0, 80.0))
            .unwrap();
        tx.set_fills(other, vec![Paint::solid(Color::from_rgb8(0, 0, 255))])
            .unwrap();
        let child = tx
            .create_node(Some(other), NodeKind::Ellipse, "Dot")
            .unwrap();
        tx.resize(child, 20.0, 20.0).unwrap();
        tx.set_fills(child, vec![Paint::solid(Color::from_rgb8(0, 0, 255))])
            .unwrap();
        tx.commit().unwrap();
        (other, child)
    };
    assert_ne!(other, other_child);
    let page = page(&doc);
    let (instance, _) = doc
        .create_instance(component, page, Point::new(300.0, 400.0))
        .unwrap();
    let mut tx = doc.transaction();
    tx.set_opacity(instance, 0.8).unwrap();
    tx.commit().unwrap();
    let before_swap = doc.snapshot();
    let swap_changes = doc.swap_instance(instance, other).unwrap();
    let node = doc.get(instance).unwrap();
    assert_eq!(node.component_id, Some(other));
    assert_eq!(node.source_id, Some(other));
    assert!(node.instance_overrides.is_empty());
    assert_eq!(node.transform.x, 300.0);
    assert_eq!(node.transform.y, 400.0);
    assert_eq!(node.transform.width, 80.0);
    assert_eq!(node.transform.height, 80.0);
    assert_eq!(node.children.len(), 1);
    let child = node.children[0];
    assert_eq!(doc.get(child).unwrap().kind, NodeKind::Ellipse);
    assert_eq!(doc.get(child).unwrap().source_id, Some(other_child));
    assert_eq!(
        doc.get(child).unwrap().fills[0],
        Paint::solid(Color::from_rgb8(0, 0, 255))
    );
    doc.validate().unwrap();
    doc.revert(&swap_changes).unwrap();
    assert_eq!(
        snapshot_without_revision(&doc),
        snapshot_without_revision(&Document::from_snapshot(before_swap).unwrap())
    );
    doc.apply(&swap_changes).unwrap();

    let detected = doc.detach_instance(instance).unwrap();
    assert_eq!(doc.get(instance).unwrap().kind, NodeKind::Frame);
    assert!(doc.get(instance).unwrap().component_id.is_none());
    assert!(doc.get(instance).unwrap().source_id.is_none());
    assert!(doc.get(instance).unwrap().instance_overrides.is_empty());
    assert!(doc.get(child).unwrap().source_id.is_none());
    assert_eq!(doc.get(child).unwrap().kind, NodeKind::Ellipse);
    doc.validate().unwrap();
    doc.revert(&detected).unwrap();
    assert_eq!(doc.get(instance).unwrap().kind, NodeKind::Instance);
    doc.apply(&detected).unwrap();
    doc.validate().unwrap();

    // Component set wraps the two components.
    let (rect, _) = doc
        .create_node(Some(page), NodeKind::Rectangle, "Third")
        .unwrap();
    let (yet_another, _) = doc.create_component_from_ids(&[rect]).unwrap();
    assert_eq!(doc.get(yet_another).unwrap().kind, NodeKind::Component);
    let set_ids = [component, other, yet_another];
    let (set_id, _) = doc.create_component_set_from_ids(&set_ids).unwrap();
    assert_eq!(doc.get(set_id).unwrap().kind, NodeKind::ComponentSet);
    assert_eq!(doc.get(set_id).unwrap().children.len(), 3);
    for id in set_ids {
        assert_eq!(doc.get(id).unwrap().component_set_id, Some(set_id));
    }
    doc.validate().unwrap();

    // Snapshot JSON/postcard preserves components, instances, overrides, and sets.
    let json = doc.to_json().unwrap();
    let restored = Document::from_json(&json).unwrap();
    assert_eq!(restored.snapshot(), doc.snapshot());
    let postcard = doc.to_postcard().unwrap();
    let restored = Document::from_postcard(&postcard).unwrap();
    assert_eq!(restored.snapshot(), doc.snapshot());
    restored.validate().unwrap();
}

#[test]
fn instance_validation_rejects_bad_references_and_cycles() {
    let mut doc = Document::new(DocumentKind::Design);
    let (component, _, _) = build_component(&mut doc);
    let page = page(&doc);
    let (identity, _) = doc
        .create_node(Some(page), NodeKind::Rectangle, "Plain")
        .unwrap();
    let mut bad = doc.clone();
    bad.node_mut(identity).unwrap().component_id = Some(identity);
    assert!(matches!(
        bad.validate(),
        Err(DocumentError::Invariant { .. })
    ));

    let mut bad = doc.clone();
    bad.node_mut(identity).unwrap().component_id = Some(component);
    // Component target kind is valid; only instance nodes normally use it, but the graph
    // permits the reference as long as it is not a cycle.
    bad.validate().unwrap();

    // Build a cycle directly in stored state: component contains an instance of itself.
    let mut bad = doc.clone();
    let (inst, _) = bad.create_instance(component, page, Point::ZERO).unwrap();
    bad.reparent(inst, component, 0).unwrap();
    assert!(matches!(
        bad.validate(),
        Err(DocumentError::Invariant { .. })
    ));
}
