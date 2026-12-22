//! Tests for variables, collections, modes, aliases, bindings, and resolution.

use crate::*;

fn page(doc: &Document) -> NodeId {
    doc.default_page().unwrap()
}

fn color(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgb8(r, g, b)
}

fn snapshot_without_revision(doc: &Document) -> DocumentSnapshot {
    let mut snapshot = doc.snapshot();
    snapshot.revision = 0;
    snapshot
}

#[test]
fn collections_modes_variable_values_and_resolution() {
    let mut doc = Document::new(DocumentKind::Design);
    let (collection, changes) = doc.create_variable_collection("Theme").expect("collection");
    assert_eq!(changes.len(), 1);
    let default_mode = doc
        .get_variable_collection(&collection)
        .and_then(|entry| entry.modes.first().cloned())
        .expect("default mode")
        .id;
    let (light, mode_changes) = doc.add_variable_mode(&collection, "Light").expect("mode");
    assert_eq!(mode_changes.len(), 1);
    let (brand, _) = doc
        .create_variable(&collection, "brand", VariableType::Color)
        .expect("variable");
    doc.rename_variable_collection(&collection, "Palette")
        .expect("rename collection");
    doc.rename_variable_mode(&collection, &light, "Day")
        .expect("rename mode");
    doc.set_default_variable_mode(&collection, &light)
        .expect("default mode");

    assert_eq!(
        doc.resolve_color(brand.clone(), None)
            .expect("default color"),
        Color::BLACK
    );
    doc.set_variable_value(&brand, &default_mode, VariableValue::Color(color(1, 2, 3)))
        .expect("dark value");
    doc.set_variable_value(&brand, &light, VariableValue::Color(color(250, 251, 252)))
        .expect("light value");
    assert_eq!(
        doc.resolve_color(brand.clone(), Some(&light))
            .expect("light"),
        color(250, 251, 252)
    );
    assert_eq!(
        doc.resolve_color(brand.clone(), None)
            .expect("default light"),
        color(250, 251, 252)
    );
    assert_eq!(
        doc.resolve_color(brand.clone(), Some(&default_mode))
            .expect("dark"),
        color(1, 2, 3)
    );
    doc.set_active_variable_mode(&collection, Some(&default_mode))
        .expect("active");
    assert_eq!(
        doc.resolve_color(brand.clone(), None).expect("active dark"),
        color(1, 2, 3)
    );
    doc.set_active_variable_mode(&collection, None)
        .expect("clear active");

    let (opacity, _) = doc
        .create_variable(&collection, "opacity", VariableType::Float)
        .expect("opacity variable");
    doc.set_variable_value(&opacity, &light, VariableValue::Float(0.25))
        .expect("opacity value");
    assert_eq!(doc.resolve_float(opacity.clone(), None).unwrap(), 0.25);
    let (visible, _) = doc
        .create_variable(&collection, "visible", VariableType::Boolean)
        .expect("bool variable");
    doc.set_variable_value(&visible, &light, VariableValue::Boolean(false))
        .expect("bool value");
    assert!(!doc.resolve_boolean(visible.clone(), None).unwrap());
    let (label, _) = doc
        .create_variable(&collection, "label", VariableType::String)
        .expect("string variable");
    doc.set_variable_value(&label, &light, VariableValue::String("hello".into()))
        .expect("string value");
    assert_eq!(doc.resolve_string(label.clone(), None).unwrap(), "hello");

    assert!(matches!(
        doc.resolve_color(opacity.clone(), None),
        Err(DocumentError::VariableTypeMismatch { .. })
    ));
    assert!(matches!(
        doc.set_variable_value(&label, &light, VariableValue::Float(1.0)),
        Err(DocumentError::InvalidValue { .. })
    ));
    assert!(matches!(
        doc.resolve_variable(brand.clone(), Some(&ModeId::new("missing"))),
        Err(DocumentError::VariableModeNotFound { .. })
    ));

    doc.set_variable_description(&brand, "Primary brand color")
        .expect("description");
    assert_eq!(
        doc.get_variable(&brand).unwrap().description,
        "Primary brand color"
    );
    doc.validate().unwrap();
}

#[test]
fn aliases_chains_cycles_and_missing_targets() {
    let mut doc = Document::new(DocumentKind::Design);
    let (collection, _) = doc.create_variable_collection("Tokens").unwrap();
    let mode = doc.variable_collections()[&collection].default_mode.clone();
    let (base, _) = doc
        .create_variable(&collection, "base", VariableType::Color)
        .unwrap();
    let (mid, _) = doc
        .create_variable(&collection, "mid", VariableType::Color)
        .unwrap();
    let (alias, _) = doc
        .create_variable(&collection, "alias", VariableType::Color)
        .unwrap();
    doc.set_variable_value(&base, &mode, VariableValue::Color(color(10, 20, 30)))
        .unwrap();
    doc.set_variable_alias(&mid, &mode, &base).unwrap();
    doc.set_variable_alias(&alias, &mode, &mid).unwrap();
    assert_eq!(
        doc.resolve_color(alias.clone(), None).unwrap(),
        color(10, 20, 30)
    );
    assert!(matches!(
        doc.set_variable_alias(&base, &mode, &alias),
        Err(DocumentError::VariableAliasCycle { .. })
    ));
    assert!(matches!(
        doc.set_variable_alias(&alias, &mode, &VariableId::new("missing")),
        Err(DocumentError::VariableNotFound(_))
    ));

    let (number, _) = doc
        .create_variable(&collection, "number", VariableType::Float)
        .unwrap();
    assert!(matches!(
        doc.set_variable_alias(&mid, &mode, &number),
        Err(DocumentError::InvalidValue { .. })
    ));

    // Cross-collection alias chain.
    let (other_collection, _) = doc.create_variable_collection("Other").unwrap();
    let other_mode = doc.variable_collections()[&other_collection]
        .default_mode
        .clone();
    let (other, _) = doc
        .create_variable(&other_collection, "other", VariableType::Color)
        .unwrap();
    doc.set_variable_value(&other, &other_mode, VariableValue::Color(color(9, 8, 7)))
        .unwrap();
    doc.set_variable_alias(&base, &mode, &other).unwrap();
    assert_eq!(
        doc.resolve_color(alias.clone(), None).unwrap(),
        color(9, 8, 7)
    );
    doc.validate().unwrap();

    // Tamper with stored variables to exercise validate() cycle detection.
    let mut broken = doc.clone();
    let variable = broken.variables.get_mut(&base).unwrap();
    variable.values_by_mode.insert(
        mode.clone(),
        VariableValue::Alias(VariableAlias {
            variable_id: alias.clone(),
        }),
    );
    assert!(matches!(
        broken.validate(),
        Err(DocumentError::Invariant { .. })
    ));
    let mut missing = doc.clone();
    missing
        .variables
        .get_mut(&base)
        .unwrap()
        .values_by_mode
        .insert(
            mode,
            VariableValue::Alias(VariableAlias {
                variable_id: VariableId::new("gone"),
            }),
        );
    assert!(matches!(
        missing.validate(),
        Err(DocumentError::Invariant { .. })
    ));
}

#[test]
fn node_bindings_resolve_fill_opacity_radius_and_visibility() {
    let mut doc = Document::new(DocumentKind::Design);
    let page = page(&doc);
    let (collection, _) = doc.create_variable_collection("Theme").unwrap();
    let default_mode = doc.variable_collections()[&collection].default_mode.clone();
    let (alt_mode, _) = doc.add_variable_mode(&collection, "Alt").unwrap();
    let (fill_var, _) = doc
        .create_variable(&collection, "fill", VariableType::Color)
        .unwrap();
    let (opacity_var, _) = doc
        .create_variable(&collection, "opacity", VariableType::Float)
        .unwrap();
    let (radius_var, _) = doc
        .create_variable(&collection, "radius", VariableType::Float)
        .unwrap();
    let (visible_var, _) = doc
        .create_variable(&collection, "visible", VariableType::Boolean)
        .unwrap();
    doc.set_variable_value(
        &fill_var,
        &default_mode,
        VariableValue::Color(color(1, 2, 3)),
    )
    .unwrap();
    doc.set_variable_value(&fill_var, &alt_mode, VariableValue::Color(color(4, 5, 6)))
        .unwrap();
    doc.set_variable_value(&opacity_var, &default_mode, VariableValue::Float(0.4))
        .unwrap();
    doc.set_variable_value(&radius_var, &default_mode, VariableValue::Float(12.0))
        .unwrap();
    doc.set_variable_value(&visible_var, &default_mode, VariableValue::Boolean(false))
        .unwrap();

    let (node, _) = doc
        .create_node(Some(page), NodeKind::Rectangle, "Rect")
        .unwrap();
    doc.set_fills(node, vec![Paint::solid(Color::WHITE)])
        .unwrap();
    doc.set_corner_radius(node, CornerRadii::uniform(2.0))
        .unwrap();
    doc.bind_variable(node, "fills.0.color", &fill_var).unwrap();
    doc.bind_variable(node, "fills.0.opacity", &opacity_var)
        .unwrap();
    doc.bind_variable(node, "opacity", &opacity_var).unwrap();
    doc.bind_variable(node, "cornerRadius", &radius_var)
        .unwrap();
    doc.bind_variable(node, "visible", &visible_var).unwrap();
    doc.validate().unwrap();

    let fills = doc.resolve_node_fills(node).unwrap();
    assert_eq!(fills.len(), 1);
    assert_eq!(fills[0].kind, PaintKind::Solid(color(1, 2, 3)));
    assert!((fills[0].opacity - 0.4).abs() < f32::EPSILON);
    assert!((doc.resolved_opacity(node).unwrap() - 0.4).abs() < f32::EPSILON);
    assert_eq!(
        doc.resolved_corner_radius(node).unwrap(),
        CornerRadii::uniform(12.0)
    );
    assert!(!doc.resolved_visible(node).unwrap());
    let resolved = doc.resolve_node(node).unwrap();
    assert_eq!(resolved.fills[0].kind, PaintKind::Solid(color(1, 2, 3)));
    assert!(!resolved.visible);

    doc.set_node_variable_mode(node, &collection, Some(&alt_mode))
        .unwrap();
    let fills = doc.resolve_node_paint(node, 0).unwrap().unwrap();
    assert_eq!(fills.kind, PaintKind::Solid(color(4, 5, 6)));
    // Other variables fall back to the default mode value.
    assert!((doc.resolved_opacity(node).unwrap() - 0.4).abs() < f32::EPSILON);

    doc.set_active_variable_mode(&collection, Some(&alt_mode))
        .unwrap();
    doc.set_node_variable_mode(node, &collection, None).unwrap();
    let fills = doc.resolve_node_fills(node).unwrap();
    assert_eq!(fills[0].kind, PaintKind::Solid(color(4, 5, 6)));

    doc.unbind_variable(node, "opacity").unwrap();
    assert!((doc.resolved_opacity(node).unwrap() - 1.0).abs() < f32::EPSILON);
    doc.set_fills(node, vec![Paint::solid(Color::WHITE)])
        .unwrap();
    // Setting node fields does not alter the binding itself.
    assert!(
        doc.get(node)
            .unwrap()
            .bound_variables
            .contains_key("fills.0.color")
    );

    assert!(matches!(
        doc.bind_variable(node, "opacity", &fill_var),
        Err(DocumentError::InvalidValue { .. })
    ));
    assert!(matches!(
        doc.bind_variable(node, "", &opacity_var),
        Err(DocumentError::InvalidValue { .. })
    ));

    // Deleting a variable removes bindings referencing it and is reversible.
    let source = doc.snapshot();
    let changes = doc.delete_variable(&opacity_var).unwrap();
    assert!(
        !doc.get(node)
            .unwrap()
            .bound_variables
            .contains_key("opacity")
    );
    assert!(
        !doc.get(node)
            .unwrap()
            .bound_variables
            .contains_key("fills.0.opacity")
    );
    doc.revert(&changes).unwrap();
    assert_eq!(
        snapshot_without_revision(&doc),
        snapshot_without_revision(&Document::from_snapshot(source).unwrap())
    );
    doc.validate().unwrap();
}

#[test]
fn deleting_collection_cleans_bindings_modes_and_restores_with_undo() {
    let mut doc = Document::new(DocumentKind::Design);
    let page = page(&doc);
    let (collection, _) = doc.create_variable_collection("Theme").unwrap();
    let mode = doc.variable_collections()[&collection].default_mode.clone();
    let (variable, _) = doc
        .create_variable(&collection, "color", VariableType::Color)
        .unwrap();
    let (node, _) = doc
        .create_node(Some(page), NodeKind::Rectangle, "Rect")
        .unwrap();
    doc.set_fills(node, vec![Paint::solid(Color::WHITE)])
        .unwrap();
    doc.bind_variable(node, "fills.0.color", &variable).unwrap();
    doc.set_node_variable_mode(node, &collection, Some(&mode))
        .unwrap();
    doc.set_active_variable_mode(&collection, Some(&mode))
        .unwrap();
    doc.validate().unwrap();
    let before = doc.snapshot();
    let changes = doc.delete_variable_collection(&collection).unwrap();
    assert!(doc.variables().is_empty());
    assert!(doc.variable_collections().is_empty());
    assert!(doc.get(node).unwrap().bound_variables.is_empty());
    assert!(doc.get(node).unwrap().variable_modes.is_empty());
    assert!(doc.active_variable_modes().is_empty());
    doc.validate().unwrap();
    doc.revert(&changes).unwrap();
    assert_eq!(
        snapshot_without_revision(&doc),
        snapshot_without_revision(&Document::from_snapshot(before.clone()).unwrap())
    );
    doc.apply(&changes).unwrap();
    assert!(doc.variables().is_empty());
    doc.revert(&changes).unwrap();
    assert_eq!(
        snapshot_without_revision(&doc),
        snapshot_without_revision(&Document::from_snapshot(before).unwrap())
    );
    doc.validate().unwrap();
}

#[test]
fn variable_snapshot_roundtrip_and_history() {
    let mut doc = Document::new(DocumentKind::Design);
    let page = page(&doc);
    let (collection, c1) = doc.create_variable_collection("Theme").unwrap();
    let mode = doc.variable_collections()[&collection].default_mode.clone();
    let (variable, c2) = doc
        .create_variable(&collection, "brand", VariableType::Color)
        .unwrap();
    let (node, _) = doc
        .create_node(Some(page), NodeKind::Rectangle, "Rect")
        .unwrap();
    let c3 = doc.bind_variable(node, "fills.0.color", &variable).unwrap();
    let mut history = History::<()>::new();
    history.record("theme", c1, None, (), ());
    history.record("variable", c2, None, (), ());
    history.record("bind", c3, None, (), ());
    let before = doc.snapshot();
    // Snapshot JSON and postcard preserve variables, modes, and bindings.
    let json = doc.to_json().unwrap();
    let restored = Document::from_json(&json).unwrap();
    assert_eq!(restored.snapshot(), before);
    let postcard = doc.to_postcard().unwrap();
    let restored = Document::from_postcard(&postcard).unwrap();
    assert_eq!(restored.snapshot(), before);
    assert_eq!(
        restored
            .resolve_color(variable.clone(), Some(&mode))
            .unwrap(),
        Color::BLACK
    );

    history.undo(&mut doc).unwrap();
    assert!(doc.get(node).unwrap().bound_variables.is_empty());
    history.undo(&mut doc).unwrap();
    assert!(doc.variables().is_empty());
    history.undo(&mut doc).unwrap();
    assert!(doc.variable_collections().is_empty());
    history.redo(&mut doc).unwrap();
    history.redo(&mut doc).unwrap();
    history.redo(&mut doc).unwrap();
    assert_eq!(
        snapshot_without_revision(&doc),
        snapshot_without_revision(&Document::from_snapshot(before).unwrap())
    );
    doc.validate().unwrap();

    // Old JSON snapshots without variable fields deserialize with empty defaults.
    let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
    let object = value.as_object_mut().unwrap();
    for key in [
        "variable_collections",
        "variables",
        "active_modes",
        "next_variable_id",
        "next_collection_id",
        "next_mode_id",
    ] {
        object.remove(key);
    }
    if let Some(slots) = object
        .get_mut("slots")
        .and_then(serde_json::Value::as_array_mut)
    {
        for slot in slots {
            if let Some(node) = slot
                .get_mut("node")
                .and_then(serde_json::Value::as_object_mut)
            {
                for key in [
                    "bound_variables",
                    "variable_modes",
                    "source_id",
                    "instance_overrides",
                ] {
                    node.remove(key);
                }
            }
        }
    }
    let old_json = serde_json::to_string(&value).unwrap();
    let old = Document::from_json(&old_json).unwrap();
    assert!(old.variables().is_empty());
    old.validate().unwrap();
}

#[test]
fn validate_reports_dangling_bindings_and_bad_modes() {
    let mut doc = Document::new(DocumentKind::Design);
    let page = page(&doc);
    let (variable, _) = {
        let (collection, _) = doc.create_variable_collection("Theme").unwrap();
        doc.create_variable(&collection, "color", VariableType::Color)
            .unwrap()
    };
    let (node, _) = doc
        .create_node(Some(page), NodeKind::Rectangle, "Rect")
        .unwrap();
    doc.bind_variable(node, "fills.0.color", &variable).unwrap();

    let mut dangling = doc.clone();
    dangling.variables.remove(&variable);
    assert!(matches!(
        dangling.validate(),
        Err(DocumentError::Invariant { .. })
    ));

    let mut wrong_type = doc.clone();
    let (float_var, _) = {
        let collection = wrong_type
            .variable_collections()
            .keys()
            .next()
            .unwrap()
            .clone();
        wrong_type
            .create_variable(&collection, "number", VariableType::Float)
            .unwrap()
    };
    wrong_type
        .node_mut(node)
        .unwrap()
        .bound_variables
        .insert("fills.0.color".into(), float_var);
    assert!(matches!(
        wrong_type.validate(),
        Err(DocumentError::Invariant { .. })
    ));

    let mut unknown_mode = doc.clone();
    let collection = unknown_mode
        .variable_collections()
        .keys()
        .next()
        .unwrap()
        .clone();
    unknown_mode
        .node_mut(node)
        .unwrap()
        .variable_modes
        .insert(collection, ModeId::new("nope"));
    assert!(matches!(
        unknown_mode.validate(),
        Err(DocumentError::Invariant { .. })
    ));
}
