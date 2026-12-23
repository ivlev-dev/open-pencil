//! Tests for component auto-sync, properties, variants, slots, and behaviors.

use smol_str::SmolStr;

use crate::*;

fn page(doc: &Document) -> NodeId {
    doc.default_page().unwrap()
}

fn snapshot_without_revision(doc: &Document) -> DocumentSnapshot {
    let mut snapshot = doc.snapshot();
    snapshot.revision = 0;
    snapshot
}

fn child_with_source(doc: &Document, parent: NodeId, source: NodeId) -> NodeId {
    doc.subtree_preorder(parent)
        .skip(1)
        .find(|id| {
            doc.get(*id)
                .is_some_and(|node| node.source_id == Some(source))
        })
        .expect("child with source id")
}

fn build_button(doc: &mut Document) -> (NodeId, NodeId, NodeId) {
    let page = page(doc);
    let mut tx = doc.transaction();
    let component = tx
        .create_node(Some(page), NodeKind::Component, "Button")
        .unwrap();
    tx.set_transform(component, Transform::new(10.0, 20.0, 120.0, 40.0))
        .unwrap();
    tx.set_fills(component, vec![Paint::solid(Color::from_rgb8(10, 20, 30))])
        .unwrap();
    let background = tx
        .create_node(Some(component), NodeKind::Rectangle, "Background")
        .unwrap();
    tx.set_transform(background, Transform::new(0.0, 0.0, 120.0, 40.0))
        .unwrap();
    tx.set_opacity(background, 0.5).unwrap();
    let label = tx
        .create_node(Some(component), NodeKind::Text, "Label")
        .unwrap();
    tx.set_text_content(label, "Click").unwrap();
    tx.commit().unwrap();
    (component, background, label)
}

#[test]
fn master_mutations_auto_sync_instances_preserve_overrides_and_undo() {
    let mut doc = Document::new(DocumentKind::Design);
    let (component, background, label) = build_button(&mut doc);
    let page = page(&doc);
    let (instance, _) = doc
        .create_instance(component, page, Point::new(200.0, 300.0))
        .unwrap();
    let instance_background = child_with_source(&doc, instance, background);
    let mut tx = doc.transaction();
    tx.set_opacity(instance_background, 0.25).unwrap();
    tx.rename(instance_background, "Local background").unwrap();
    tx.set_fills(
        instance_background,
        vec![Paint::solid(Color::from_rgb8(255, 0, 0))],
    )
    .unwrap();
    tx.commit().unwrap();

    let before = snapshot_without_revision(&doc);
    let mut tx = doc.transaction();
    tx.set_fills(component, vec![Paint::solid(Color::from_rgb8(1, 2, 3))])
        .unwrap();
    tx.resize(component, 240.0, 80.0).unwrap();
    tx.set_text_content(label, "Updated").unwrap();
    tx.set_fills(label, vec![Paint::solid(Color::from_rgb8(0, 255, 0))])
        .unwrap();
    let changes = tx.commit().unwrap();
    let after = snapshot_without_revision(&doc);

    let instance_node = doc.get(instance).unwrap();
    assert_eq!(instance_node.transform.width, 240.0);
    assert_eq!(instance_node.transform.height, 80.0);
    assert_eq!(
        instance_node.fills[0],
        Paint::solid(Color::from_rgb8(1, 2, 3))
    );
    let synced_background = child_with_source(&doc, instance, background);
    assert_eq!(doc.get(synced_background).unwrap().opacity, 0.25);
    assert_eq!(doc.get(synced_background).unwrap().name, "Local background");
    assert_eq!(
        doc.get(synced_background).unwrap().fills[0],
        Paint::solid(Color::from_rgb8(255, 0, 0))
    );
    let synced_label = child_with_source(&doc, instance, label);
    assert_eq!(
        doc.get(synced_label)
            .unwrap()
            .text
            .as_ref()
            .unwrap()
            .content
            .as_ref(),
        "Updated"
    );
    assert_eq!(
        doc.get(synced_label).unwrap().fills[0],
        Paint::solid(Color::from_rgb8(0, 255, 0))
    );
    doc.validate().unwrap();

    doc.revert(&changes).unwrap();
    assert_eq!(snapshot_without_revision(&doc), before);
    assert_eq!(doc.get(instance).unwrap().transform.width, 120.0);
    doc.apply(&changes).unwrap();
    assert_eq!(snapshot_without_revision(&doc), after);
    doc.validate().unwrap();
}

#[test]
fn nested_instances_sync_cascade_and_keep_override_contexts() {
    let mut doc = Document::new(DocumentKind::Design);
    let page = page(&doc);
    let (inner, inner_label) = {
        let mut tx = doc.transaction();
        let inner = tx
            .create_node(Some(page), NodeKind::Component, "Inner")
            .unwrap();
        tx.set_transform(inner, Transform::new(0.0, 0.0, 60.0, 30.0))
            .unwrap();
        let label = tx
            .create_node(Some(inner), NodeKind::Text, "Inner label")
            .unwrap();
        tx.set_text_content(label, "Inner").unwrap();
        tx.commit().unwrap();
        (inner, label)
    };
    let (outer, nested_in_master) = {
        let mut tx = doc.transaction();
        let outer = tx
            .create_node(Some(page), NodeKind::Component, "Outer")
            .unwrap();
        tx.set_transform(outer, Transform::new(0.0, 100.0, 100.0, 60.0))
            .unwrap();
        let nested = tx
            .create_instance(inner, outer, Point::new(5.0, 5.0))
            .unwrap();
        tx.commit().unwrap();
        (outer, nested)
    };
    let (outer_instance, _) = doc
        .create_instance(outer, page, Point::new(300.0, 100.0))
        .unwrap();
    let nested_clone = child_with_source(&doc, outer_instance, nested_in_master);
    let nested_label = child_with_source(&doc, nested_clone, inner_label);
    let mut tx = doc.transaction();
    tx.set_opacity(nested_label, 0.4).unwrap();
    tx.rename(nested_label, "Nested override").unwrap();
    tx.commit().unwrap();

    let before = snapshot_without_revision(&doc);
    let mut tx = doc.transaction();
    tx.set_text_content(inner_label, "Inner changed").unwrap();
    tx.set_fills(inner, vec![Paint::solid(Color::from_rgb8(9, 8, 7))])
        .unwrap();
    let changes = tx.commit().unwrap();
    let after = snapshot_without_revision(&doc);

    let nested_clone = child_with_source(&doc, outer_instance, nested_in_master);
    assert_eq!(doc.get(nested_clone).unwrap().component_id, Some(inner));
    let synced_label = child_with_source(&doc, nested_clone, inner_label);
    assert_eq!(doc.get(synced_label).unwrap().opacity, 0.4);
    assert_eq!(doc.get(synced_label).unwrap().name, "Nested override");
    assert_eq!(
        doc.get(synced_label)
            .unwrap()
            .text
            .as_ref()
            .unwrap()
            .content
            .as_ref(),
        "Inner changed"
    );
    assert_eq!(
        doc.get(nested_clone).unwrap().fills[0],
        Paint::solid(Color::from_rgb8(9, 8, 7))
    );
    doc.validate().unwrap();

    doc.revert(&changes).unwrap();
    assert_eq!(snapshot_without_revision(&doc), before);
    doc.apply(&changes).unwrap();
    assert_eq!(snapshot_without_revision(&doc), after);
    doc.validate().unwrap();
}

#[test]
fn component_properties_text_boolean_swap_sync_and_undo() {
    let mut doc = Document::new(DocumentKind::Design);
    let page = page(&doc);
    let (swap_source, _) = {
        let mut tx = doc.transaction();
        let source = tx
            .create_node(Some(page), NodeKind::Component, "Swap source")
            .unwrap();
        tx.set_transform(source, Transform::new(0.0, 0.0, 20.0, 20.0))
            .unwrap();
        tx.create_node(Some(source), NodeKind::Ellipse, "Dot")
            .unwrap();
        tx.commit().unwrap();
        (source, ())
    };
    let (swap_target, _) = {
        let mut tx = doc.transaction();
        let target = tx
            .create_node(Some(page), NodeKind::Component, "Swap target")
            .unwrap();
        tx.set_transform(target, Transform::new(30.0, 0.0, 40.0, 40.0))
            .unwrap();
        tx.create_node(Some(target), NodeKind::Star, "Spark")
            .unwrap();
        tx.commit().unwrap();
        (target, ())
    };
    let (component, label, swappable, flag) = {
        let mut tx = doc.transaction();
        let component = tx
            .create_node(Some(page), NodeKind::Component, "Card")
            .unwrap();
        tx.set_transform(component, Transform::new(0.0, 100.0, 120.0, 80.0))
            .unwrap();
        let label = tx
            .create_node(Some(component), NodeKind::Text, "Label")
            .unwrap();
        tx.set_text_content(label, "Master").unwrap();
        let flag = tx
            .create_node(Some(component), NodeKind::Rectangle, "Flag")
            .unwrap();
        tx.set_transform(flag, Transform::new(0.0, 10.0, 10.0, 10.0))
            .unwrap();
        let swappable = tx
            .create_instance(swap_source, component, Point::new(10.0, 20.0))
            .unwrap();
        tx.commit().unwrap();
        (component, label, swappable, flag)
    };
    let (text_prop, _) = doc
        .create_component_property(
            component,
            "title",
            ComponentPropertyType::Text,
            Some(ComponentPropertyValue::Text("Default".into())),
            Some(label),
        )
        .unwrap();
    let (bool_prop, _) = doc
        .create_component_property(
            component,
            "flag visible",
            ComponentPropertyType::Boolean,
            Some(ComponentPropertyValue::Boolean(true)),
            Some(flag),
        )
        .unwrap();
    let (swap_prop, _) = doc
        .create_component_property(
            component,
            "icon",
            ComponentPropertyType::InstanceSwap,
            Some(ComponentPropertyValue::InstanceSwap(Some(swap_source))),
            Some(swappable),
        )
        .unwrap();
    assert_eq!(
        doc.component_property_definitions(component)
            .into_iter()
            .map(|definition| definition.id)
            .collect::<Vec<_>>(),
        vec![text_prop.clone(), bool_prop.clone(), swap_prop.clone()]
    );

    let (instance, _) = doc
        .create_instance(component, page, Point::new(300.0, 100.0))
        .unwrap();
    let instance_label = child_with_source(&doc, instance, label);
    assert_eq!(
        doc.get(instance_label)
            .unwrap()
            .text
            .as_ref()
            .unwrap()
            .content
            .as_ref(),
        "Default"
    );
    let instance_flag = child_with_source(&doc, instance, flag);
    assert!(doc.get(instance_flag).unwrap().visible);
    let nested = child_with_source(&doc, instance, swappable);
    assert_eq!(doc.get(nested).unwrap().component_id, Some(swap_source));

    let text_changes = doc
        .set_instance_property_value(
            instance,
            &text_prop,
            ComponentPropertyValue::Text("Hello".into()),
        )
        .unwrap();
    let instance_label = child_with_source(&doc, instance, label);
    assert_eq!(
        doc.get(instance_label)
            .unwrap()
            .text
            .as_ref()
            .unwrap()
            .content
            .as_ref(),
        "Hello"
    );
    doc.revert(&text_changes).unwrap();
    let instance_label = child_with_source(&doc, instance, label);
    assert_eq!(
        doc.get(instance_label)
            .unwrap()
            .text
            .as_ref()
            .unwrap()
            .content
            .as_ref(),
        "Default"
    );
    doc.apply(&text_changes).unwrap();
    let instance_label = child_with_source(&doc, instance, label);
    assert_eq!(
        doc.get(instance_label)
            .unwrap()
            .text
            .as_ref()
            .unwrap()
            .content
            .as_ref(),
        "Hello"
    );
    doc.set_instance_property_value(instance, &bool_prop, ComponentPropertyValue::Boolean(false))
        .unwrap();
    let instance_flag = child_with_source(&doc, instance, flag);
    assert!(!doc.get(instance_flag).unwrap().visible);
    doc.set_instance_property_value(
        instance,
        &swap_prop,
        ComponentPropertyValue::InstanceSwap(Some(swap_target)),
    )
    .unwrap();
    let nested = child_with_source(&doc, instance, swappable);
    assert_eq!(doc.get(nested).unwrap().component_id, Some(swap_target));
    assert_eq!(doc.get(nested).unwrap().children.len(), 1);

    let mut tx = doc.transaction();
    tx.resize(component, 180.0, 120.0).unwrap();
    tx.set_fills(component, vec![Paint::solid(Color::from_rgb8(5, 6, 7))])
        .unwrap();
    tx.commit().unwrap();
    let instance_label = child_with_source(&doc, instance, label);
    assert_eq!(
        doc.get(instance_label)
            .unwrap()
            .text
            .as_ref()
            .unwrap()
            .content
            .as_ref(),
        "Hello"
    );
    let nested = child_with_source(&doc, instance, swappable);
    assert_eq!(doc.get(nested).unwrap().component_id, Some(swap_target));
    assert_eq!(doc.get(instance).unwrap().transform.width, 180.0);
    doc.validate().unwrap();

    let mut definition = doc
        .component_property_definitions(component)
        .into_iter()
        .find(|definition| definition.id == text_prop)
        .unwrap();
    definition.name = "Heading".into();
    definition.default_value = Some(ComponentPropertyValue::Text("Renamed".into()));
    let update_changes = doc
        .update_component_property(component, definition)
        .unwrap();
    assert!(
        doc.component_property_definitions(component)
            .iter()
            .any(|definition| definition.name == "Heading")
    );
    doc.revert(&update_changes).unwrap();
    assert!(
        doc.component_property_definitions(component)
            .iter()
            .any(|definition| definition.name == "title")
    );
    doc.apply(&update_changes).unwrap();

    let delete_changes = doc
        .delete_component_property(component, &text_prop)
        .unwrap();
    assert!(
        !doc.component_property_definitions(component)
            .iter()
            .any(|definition| definition.id == text_prop)
    );
    assert!(
        !doc.get(instance)
            .unwrap()
            .component_property_values
            .contains_key(&text_prop)
    );
    doc.revert(&delete_changes).unwrap();
    assert!(
        doc.component_property_definitions(component)
            .iter()
            .any(|definition| definition.id == text_prop)
    );
    assert_eq!(
        doc.get(instance)
            .unwrap()
            .component_property_values
            .get(&text_prop),
        Some(&ComponentPropertyValue::Text("Hello".into()))
    );
    let instance_label = child_with_source(&doc, instance, label);
    assert_eq!(
        doc.get(instance_label)
            .unwrap()
            .text
            .as_ref()
            .unwrap()
            .content
            .as_ref(),
        "Hello"
    );
    doc.validate().unwrap();

    let json = doc.to_json().unwrap();
    let restored = Document::from_json(&json).unwrap();
    assert_eq!(restored.snapshot(), doc.snapshot());
    let postcard = doc.to_postcard().unwrap();
    let restored = Document::from_postcard(&postcard).unwrap();
    assert_eq!(restored.snapshot(), doc.snapshot());

    let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
    if let Some(slots) = value
        .get_mut("slots")
        .and_then(serde_json::Value::as_array_mut)
    {
        for slot in slots {
            if let Some(node) = slot
                .get_mut("node")
                .and_then(serde_json::Value::as_object_mut)
            {
                for key in [
                    "component_properties",
                    "component_property_values",
                    "variant_definitions",
                    "variant_properties",
                    "slot_name",
                    "behaviors",
                ] {
                    node.remove(key);
                }
            }
        }
    }
    let old_json = serde_json::to_string(&value).unwrap();
    let old = Document::from_json(&old_json).unwrap();
    old.validate().unwrap();
}

#[test]
fn component_set_variants_selection_swap_and_definitions() {
    let mut doc = Document::new(DocumentKind::Design);
    let page = page(&doc);
    let (small, _) = doc
        .create_node(Some(page), NodeKind::Component, "Button / Small")
        .unwrap();
    let (large, _) = doc
        .create_node(Some(page), NodeKind::Component, "Button / Large")
        .unwrap();
    doc.resize(small, 80.0, 30.0).unwrap();
    doc.move_to(small, 0.0, 200.0).unwrap();
    doc.resize(large, 160.0, 30.0).unwrap();
    doc.move_to(large, 200.0, 200.0).unwrap();
    doc.set_component_variant_property(small, "size", "small")
        .unwrap();
    doc.set_component_variant_property(large, "size", "large")
        .unwrap();
    let (set_id, _) = doc.create_component_set_from_ids(&[small, large]).unwrap();
    let set = doc.get(set_id).unwrap();
    assert_eq!(set.kind, NodeKind::ComponentSet);
    assert_eq!(doc.get(small).unwrap().component_set_id, Some(set_id));
    assert_eq!(doc.get(large).unwrap().component_set_id, Some(set_id));
    assert_eq!(set.variant_definitions.len(), 1);
    assert_eq!(set.variant_definitions[0].name, "size");
    assert!(
        set.variant_definitions[0]
            .values
            .contains(&SmolStr::new("small"))
    );
    assert!(
        set.variant_definitions[0]
            .values
            .contains(&SmolStr::new("large"))
    );

    let (instance, _) = doc
        .create_instance(small, page, Point::new(400.0, 200.0))
        .unwrap();
    assert_eq!(
        doc.get(instance).unwrap().variant_properties.get("size"),
        Some(&SmolStr::new("small"))
    );
    let mut wanted = std::collections::BTreeMap::new();
    wanted.insert(SmolStr::new("size"), SmolStr::new("large"));
    assert_eq!(doc.find_variant_component(small, &wanted), Some(large));
    let changes = doc
        .set_instance_variant_properties(instance, wanted.clone())
        .unwrap();
    let node = doc.get(instance).unwrap();
    assert_eq!(node.component_id, Some(large));
    assert_eq!(node.transform.width, 160.0);
    assert_eq!(
        node.variant_properties.get("size"),
        Some(&SmolStr::new("large"))
    );
    doc.revert(&changes).unwrap();
    let node = doc.get(instance).unwrap();
    assert_eq!(node.component_id, Some(small));
    assert_eq!(node.transform.width, 80.0);
    doc.apply(&changes).unwrap();
    assert_eq!(doc.get(instance).unwrap().component_id, Some(large));

    let mut missing = std::collections::BTreeMap::new();
    missing.insert(SmolStr::new("size"), SmolStr::new("missing"));
    assert!(matches!(
        doc.set_instance_variant_properties(instance, missing),
        Err(DocumentError::InvalidInstanceOperation { .. })
    ));
    let definitions = doc
        .add_component_set_variant_property(
            set_id,
            "tone",
            vec![SmolStr::new("neutral"), SmolStr::new("brand")],
            Some(SmolStr::new("neutral")),
        )
        .unwrap();
    assert!(
        doc.get(set_id)
            .unwrap()
            .variant_definitions
            .iter()
            .any(|definition| definition.name == "tone")
    );
    doc.revert(&definitions).unwrap();
    assert!(
        !doc.get(set_id)
            .unwrap()
            .variant_definitions
            .iter()
            .any(|definition| definition.name == "tone")
    );
    doc.apply(&definitions).unwrap();
    doc.validate().unwrap();
    let json = doc.to_json().unwrap();
    let restored = Document::from_json(&json).unwrap();
    assert_eq!(restored.snapshot(), doc.snapshot());
    let postcard = doc.to_postcard().unwrap();
    let restored = Document::from_postcard(&postcard).unwrap();
    assert_eq!(restored.snapshot(), doc.snapshot());
}

#[test]
fn instance_slots_accept_content_and_survive_sync_and_undo() {
    let mut doc = Document::new(DocumentKind::Design);
    let page = page(&doc);
    let (component, slot) = {
        let mut tx = doc.transaction();
        let component = tx
            .create_node(Some(page), NodeKind::Component, "Card")
            .unwrap();
        tx.set_transform(component, Transform::new(0.0, 0.0, 200.0, 120.0))
            .unwrap();
        let slot = tx
            .create_node(Some(component), NodeKind::Frame, "Content")
            .unwrap();
        tx.set_transform(slot, Transform::new(10.0, 10.0, 180.0, 100.0))
            .unwrap();
        tx.set_slot_name(slot, "content").unwrap();
        tx.commit().unwrap();
        (component, slot)
    };
    let (instance, _) = doc
        .create_instance(component, page, Point::new(300.0, 0.0))
        .unwrap();
    let instance_slot = doc.find_instance_slot(instance, "content").unwrap();
    assert_ne!(instance_slot, slot);
    assert_eq!(doc.get(instance_slot).unwrap().source_id, Some(slot));

    let (content, _) = doc
        .create_node(Some(page), NodeKind::Rectangle, "Inserted")
        .unwrap();
    doc.set_instance_slot_content(instance, "content", &[content])
        .unwrap();
    assert_eq!(doc.parent(content), Some(instance_slot));
    assert!(doc.get(content).unwrap().source_id.is_none());
    let (additional, _) = doc
        .create_node(Some(page), NodeKind::Ellipse, "Additional")
        .unwrap();
    doc.insert_into_instance_slot(instance, "content", additional)
        .unwrap();
    assert_eq!(doc.parent(additional), Some(instance_slot));
    assert_eq!(doc.children(instance_slot).unwrap().len(), 2);

    let before = snapshot_without_revision(&doc);
    let changes = doc.resize(component, 240.0, 140.0).unwrap();
    let new_slot = doc.find_instance_slot(instance, "content").unwrap();
    assert_ne!(new_slot, instance_slot);
    assert_eq!(doc.parent(content), Some(new_slot));
    assert_eq!(doc.parent(additional), Some(new_slot));
    assert_eq!(doc.children(new_slot).unwrap().len(), 2);
    assert_eq!(doc.get(instance).unwrap().transform.width, 240.0);
    doc.revert(&changes).unwrap();
    assert_eq!(snapshot_without_revision(&doc), before);
    assert_eq!(doc.parent(content), Some(instance_slot));
    doc.apply(&changes).unwrap();
    assert_eq!(doc.parent(content), Some(new_slot));
    doc.validate().unwrap();

    let (replacement, _) = doc
        .create_node(Some(page), NodeKind::Ellipse, "Replacement")
        .unwrap();
    doc.set_instance_slot_content(instance, "content", &[replacement])
        .unwrap();
    let current_slot = doc.find_instance_slot(instance, "content").unwrap();
    assert_eq!(doc.parent(replacement), Some(current_slot));
    assert_eq!(doc.children(current_slot).unwrap(), &[replacement]);
    assert!(!doc.contains(content));
    assert!(!doc.contains(additional));

    assert!(
        doc.set_instance_slot_content(instance, "missing", &[replacement])
            .is_err()
    );
    assert!(
        doc.insert_into_instance_slot(instance, "content", instance)
            .is_err()
    );
    doc.validate().unwrap();
}

#[test]
fn behaviors_round_trip_on_components_and_instances() {
    let mut doc = Document::new(DocumentKind::Design);
    let (component, _, _) = build_button(&mut doc);
    let page = page(&doc);
    let mut behavior = Behavior::new("b1", "Open modal", "click", "open_overlay");
    behavior.enabled = true;
    behavior.parameters.insert(
        SmolStr::new("target"),
        DataValue::String("modal".to_owned()),
    );
    doc.set_behaviors(component, vec![behavior.clone()])
        .unwrap();
    let (instance, _) = doc
        .create_instance(component, page, Point::new(300.0, 0.0))
        .unwrap();
    assert_eq!(
        doc.get(component).unwrap().behaviors,
        vec![behavior.clone()]
    );
    assert_eq!(doc.get(instance).unwrap().behaviors, vec![behavior.clone()]);

    let mut instance_behavior = Behavior::new("b2", "Hover", "hover", "scale");
    instance_behavior.enabled = false;
    doc.set_behaviors(instance, vec![instance_behavior.clone()])
        .unwrap();
    assert_eq!(
        doc.get(instance).unwrap().behaviors,
        vec![instance_behavior]
    );
    assert!(matches!(
        doc.set_behaviors(component, vec![Behavior::default()]),
        Err(DocumentError::InvalidValue { .. })
    ));

    let json = doc.to_json().unwrap();
    let restored = Document::from_json(&json).unwrap();
    assert_eq!(restored.snapshot(), doc.snapshot());
    let postcard = doc.to_postcard().unwrap();
    let restored = Document::from_postcard(&postcard).unwrap();
    assert_eq!(restored.snapshot(), doc.snapshot());
    restored.validate().unwrap();
}
