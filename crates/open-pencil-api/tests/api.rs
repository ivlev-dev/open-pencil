#[cfg(test)]
mod tests {
    use open_pencil_api::{
        ApiError, Color, DocumentError, DocumentKind, EditorError, IoError, NodeId, NodeKind,
        NodeQuery, NodeUpdate, OpenPencilApi, Paint, PaintKind, Point, Rect, Stroke, TextStyle,
        ToolError, VariableCollectionId, VariableId, VariableType, VariableValue,
    };

    #[test]
    fn full_document_api_scenario() {
        let mut api = OpenPencilApi::new(DocumentKind::Design);
        assert_eq!(api.document().kind(), DocumentKind::Design);
        assert_eq!(api.list_pages().len(), 1);
        let first_page = api.current_page().unwrap();
        assert_eq!(api.list_pages()[0].id, first_page);
        assert!(api.list_pages()[0].is_current);
        assert_eq!(api.page_ids(), &[first_page]);

        let second = api.create_page("Second").unwrap();
        assert_eq!(api.current_page().unwrap(), second);
        api.rename_page(second, "Renamed").unwrap();
        api.move_page(second, 0).unwrap();
        assert_eq!(api.list_pages()[0].id, second);
        assert_eq!(api.list_pages()[0].name, "Renamed");
        api.switch_page(first_page).unwrap();
        let copy = api.duplicate_page(first_page, None).unwrap();
        assert_eq!(api.current_page().unwrap(), copy);
        api.delete_page(copy).unwrap();
        api.switch_page(first_page).unwrap();
        assert_eq!(api.list_pages().len(), 2);

        let frame = api
            .create_shape(NodeKind::Frame, Rect::new(0.0, 0.0, 400.0, 300.0))
            .unwrap();
        assert_eq!(api.selection(), &[frame]);
        let rect = api
            .create_shape_in(
                frame,
                NodeKind::Rectangle,
                Rect::new(10.0, 20.0, 100.0, 50.0),
            )
            .unwrap();
        assert_eq!(api.children(frame).unwrap(), &[rect]);
        let ellipse = api
            .create_shape_in(frame, NodeKind::Ellipse, Rect::new(0.0, 0.0, 20.0, 20.0))
            .unwrap();
        api.reorder_node(ellipse, 0).unwrap();
        assert_eq!(api.children(frame).unwrap(), &[ellipse, rect]);
        let text = api
            .create_shape(NodeKind::Text, Rect::new(20.0, 40.0, 200.0, 30.0))
            .unwrap();

        let update = NodeUpdate {
            name: Some("Label".to_owned()),
            x: Some(30.0),
            y: None,
            width: Some(240.0),
            height: None,
            opacity: Some(0.5),
            fills: Some(vec![Paint::solid(Color::WHITE)]),
            strokes: Some(vec![Stroke::solid(Color::BLACK, 2.0)]),
            rotation: Some(15.0),
            corner_radius: Some(6.0),
            visible: Some(true),
            locked: Some(false),
            text_content: Some("Hello".to_owned()),
            text_style: Some(TextStyle::new(18.0, 600)),
        };
        api.update_node(text, update).unwrap();
        let label = api.node(text).unwrap();
        assert_eq!(label.name, "Label");
        assert_eq!(label.transform.x, 30.0);
        assert_eq!(label.transform.y, 40.0);
        assert_eq!(label.transform.width, 240.0);
        assert_eq!(label.transform.height, 30.0);
        assert_eq!(label.opacity, 0.5);
        assert_eq!(label.transform.rotation, 15.0);
        assert_eq!(label.corner_radius.top_left, 6.0);
        assert!(label.visible);
        assert!(!label.locked);
        let text_payload = label.text.as_deref().unwrap();
        assert_eq!(&*text_payload.content, "Hello");
        assert_eq!(text_payload.font_size, 18.0);
        assert_eq!(text_payload.font_weight, 600);

        api.set_opacity(rect, 0.25).unwrap();
        api.set_fill(rect, Color::from_rgb8(0x11, 0x22, 0x33))
            .unwrap();
        api.set_stroke(rect, Color::WHITE, 3.0).unwrap();
        api.set_rotation(rect, 45.0).unwrap();
        api.set_corner_radius(rect, 8.0).unwrap();
        api.set_visible(rect, false).unwrap();
        api.set_locked(rect, true).unwrap();
        let styled = api.node(rect).unwrap();
        assert_eq!(styled.opacity, 0.25);
        assert_eq!(styled.transform.rotation, 45.0);
        assert_eq!(styled.corner_radius.top_left, 8.0);
        assert_eq!(styled.corner_radius.bottom_right, 8.0);
        assert!(!styled.visible);
        assert!(styled.locked);
        assert_eq!(styled.strokes.len(), 1);
        assert_eq!(styled.strokes[0].weight, 3.0);
        match styled.fills[0].kind {
            PaintKind::Solid(color) => {
                assert_eq!(color, Color::from_rgb8(0x11, 0x22, 0x33));
            }
            ref other => panic!("expected solid fill, got {other:?}"),
        }

        api.select(&[rect, text]).unwrap();
        assert_eq!(api.primary_selection(), Some(text));
        api.select_none();
        assert!(api.selection().is_empty());
        api.select_single(frame).unwrap();
        api.select_children();
        assert_eq!(api.selection(), &[ellipse, rect]);
        api.select_all().unwrap();
        assert_eq!(api.selection().len(), 2);
        api.select_single(ellipse).unwrap();
        api.select_parent();
        assert_eq!(api.selection(), &[frame]);
        api.select_single(text).unwrap();
        let duplicate = api.duplicate_node_with_offset(text, 5.0).unwrap();
        assert_ne!(duplicate, text);
        assert_eq!(api.selection(), &[duplicate]);
        assert_eq!(api.node(duplicate).unwrap().transform.x, 35.0);
        assert_eq!(api.delete_node(duplicate).unwrap(), 1);
        assert!(api.node(duplicate).is_err());

        let group = api.group_nodes(&[ellipse, rect]).unwrap().unwrap();
        assert_eq!(api.node(group).unwrap().kind, NodeKind::Group);
        assert_eq!(api.children(group).unwrap().len(), 2);
        let released = api.ungroup_nodes(&[group]).unwrap();
        assert_eq!(released.len(), 2);
        assert!(api.node(group).is_err());
        assert!(api.children(frame).unwrap().contains(&rect));

        let collection = api.create_variable_collection("Theme").unwrap();
        assert_eq!(api.variable_collections().len(), 1);
        let default_mode = api.modes(&collection).unwrap()[0].id.clone();
        let dark_mode = api.add_variable_mode(&collection, "Dark").unwrap();
        api.rename_variable_mode(&collection, &dark_mode, "Night")
            .unwrap();
        api.set_default_variable_mode(&collection, &default_mode)
            .unwrap();
        let primary = api
            .create_variable(&collection, "Opacity", VariableType::Float)
            .unwrap();
        api.set_variable_value(&primary, &default_mode, VariableValue::Float(0.8))
            .unwrap();
        api.set_variable_value(&primary, &dark_mode, VariableValue::Float(0.4))
            .unwrap();
        assert_eq!(
            api.variable_value(&primary, Some(&default_mode)).unwrap(),
            VariableValue::Float(0.8)
        );
        assert_eq!(
            api.variable_value(&primary, Some(&dark_mode)).unwrap(),
            VariableValue::Float(0.4)
        );
        assert_eq!(api.variable_values(&primary).unwrap().len(), 2);
        let alias = api
            .create_variable(&collection, "Alias", VariableType::Float)
            .unwrap();
        api.set_variable_alias(&alias, &default_mode, &primary)
            .unwrap();
        assert_eq!(
            api.variable_value_active(&alias).unwrap(),
            VariableValue::Float(0.8)
        );
        api.set_active_variable_mode(&collection, Some(&dark_mode))
            .unwrap();
        assert_eq!(
            api.active_variable_mode(&collection).unwrap(),
            Some(&dark_mode)
        );
        assert_eq!(
            api.variable_value_active(&alias).unwrap(),
            VariableValue::Float(0.4)
        );
        assert_eq!(api.collection_variables(&collection).unwrap().len(), 2);
        api.bind_variable(rect, "opacity", &primary).unwrap();
        assert_eq!(api.resolved_node(rect).unwrap().opacity, 0.4);
        api.set_node_variable_mode(rect, &collection, Some(&default_mode))
            .unwrap();
        assert_eq!(api.resolved_node(rect).unwrap().opacity, 0.8);
        api.unbind_variable(rect, "opacity").unwrap();
        assert_eq!(api.resolved_node(rect).unwrap().opacity, 0.25);

        let component_shape = api
            .create_shape(NodeKind::Rectangle, Rect::new(500.0, 0.0, 80.0, 40.0))
            .unwrap();
        api.select_single(component_shape).unwrap();
        let component_a = api.create_component_from_selection_named("Button").unwrap();
        assert_eq!(api.node(component_a).unwrap().kind, NodeKind::Component);
        assert_eq!(api.node(component_a).unwrap().name, "Button");
        let component_b_shape = api
            .create_shape(NodeKind::Rectangle, Rect::new(600.0, 0.0, 80.0, 40.0))
            .unwrap();
        api.select_single(component_b_shape).unwrap();
        let component_b = api.create_component_from_selection_named("Chip").unwrap();
        let instance = api
            .create_instance(component_a, Point::new(10.0, 20.0))
            .unwrap();
        assert_eq!(api.node(instance).unwrap().kind, NodeKind::Instance);
        assert_eq!(api.node(instance).unwrap().component_id, Some(component_a));
        api.swap_instance(instance, component_b).unwrap();
        assert_eq!(api.node(instance).unwrap().component_id, Some(component_b));
        api.sync_instance(instance).unwrap();
        api.rename_component(component_b, "Chip v2").unwrap();
        assert_eq!(api.node(component_b).unwrap().name, "Chip v2");
        assert_eq!(api.sync_component_instances(component_b).unwrap(), 1);
        api.detach_instance(instance).unwrap();
        assert_eq!(api.node(instance).unwrap().kind, NodeKind::Frame);
        assert!(api.can_undo());
        assert!(api.undo().unwrap());
        assert_eq!(api.node(instance).unwrap().kind, NodeKind::Instance);
        assert!(api.can_redo());
        assert!(api.redo().unwrap());
        assert_eq!(api.node(instance).unwrap().kind, NodeKind::Frame);
        assert!(api.undo_label().is_some());
        api.clear_history();
        assert!(!api.can_undo());
        assert!(!api.can_redo());

        let snapshot_json = api.snapshot_json().unwrap();
        let restored = OpenPencilApi::from_snapshot_json(&snapshot_json).unwrap();
        assert_eq!(
            restored.document().node_count(),
            api.document().node_count()
        );
        assert_eq!(
            restored.current_page().unwrap(),
            api.current_page().unwrap()
        );
        assert!(api.snapshot_value().unwrap().is_object());

        let document_json = api.document_json().unwrap();
        let document_restored = OpenPencilApi::from_document_json(&document_json).unwrap();
        assert_eq!(
            document_restored.document().node_count(),
            api.document().node_count()
        );

        let query = NodeQuery {
            kind: Some(NodeKind::Text),
            name_contains: Some("Lab".to_owned()),
            page: Some(first_page),
            ..NodeQuery::default()
        };
        let found = api.query_nodes(&query).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, text);
        assert_eq!(api.query_node_ids(&query).unwrap(), vec![text]);
        assert_eq!(api.query_json(&query).unwrap().as_array().unwrap().len(), 1);
        assert_eq!(api.node_json(text).unwrap()["name"], "Label");

        let bytes = api.to_bytes().unwrap();
        let reopened = OpenPencilApi::from_bytes(&bytes).unwrap();
        assert_eq!(reopened.document().kind(), DocumentKind::Design);
        assert_eq!(reopened.list_pages().len(), api.list_pages().len());
    }

    #[test]
    fn errors_are_unified_and_reported() {
        let mut api = OpenPencilApi::new(DocumentKind::Design);
        let page = api.current_page().unwrap();
        let shape = api
            .create_shape(NodeKind::Rectangle, Rect::new(0.0, 0.0, 10.0, 10.0))
            .unwrap();
        let missing = NodeId::new(9999, 0);

        let err = OpenPencilApi::from_bytes(&[]).unwrap_err();
        assert!(matches!(err, ApiError::Io(IoError::EmptyInput)));
        let err = OpenPencilApi::from_bytes(b"not a document").unwrap_err();
        assert!(matches!(err, ApiError::Io(_)));

        let err = api.node(missing).unwrap_err();
        assert!(matches!(
            err,
            ApiError::Document(DocumentError::NodeNotFound(id)) if id == missing
        ));

        let err = api.set_opacity(shape, 2.0).unwrap_err();
        assert!(matches!(
            err,
            ApiError::Editor(EditorError::InvalidValue {
                field: "opacity",
                ..
            })
        ));
        let err = api.set_corner_radius(shape, -1.0).unwrap_err();
        assert!(matches!(
            err,
            ApiError::Editor(EditorError::InvalidValue {
                field: "corner_radius",
                ..
            })
        ));
        let err = api.rename_page(shape, "Nope").unwrap_err();
        assert!(matches!(
            err,
            ApiError::Editor(EditorError::InvalidOperation(_))
        ));
        let err = api.duplicate_page(shape, None).unwrap_err();
        assert!(matches!(
            err,
            ApiError::Editor(EditorError::InvalidOperation(_))
        ));
        let err = api.select_single(page).unwrap_err();
        assert!(matches!(
            err,
            ApiError::Editor(EditorError::InvalidOperation(_))
        ));
        let err = api.delete_page(page).unwrap_err();
        assert!(matches!(
            err,
            ApiError::Editor(EditorError::Document(DocumentError::CannotDeleteLastPage))
        ));
        let err = api
            .set_text_style(shape, TextStyle::new(16.0, 400))
            .unwrap_err();
        assert!(matches!(
            err,
            ApiError::Editor(EditorError::Document(
                DocumentError::UnsupportedForKind { .. }
            ))
        ));
        let err = api.set_text_content(shape, "Nope").unwrap_err();
        assert!(matches!(
            err,
            ApiError::Editor(EditorError::Document(
                DocumentError::UnsupportedForKind { .. }
            ))
        ));

        let collection = api.create_variable_collection("Vars").unwrap();
        let missing_variable = VariableId::from("v404");
        let err = api.variable(&missing_variable).unwrap_err();
        assert!(matches!(
            err,
            ApiError::Document(DocumentError::VariableNotFound(_))
        ));
        let missing_collection = VariableCollectionId::from("c404");
        let err = api.variable_collection(&missing_collection).unwrap_err();
        assert!(matches!(
            err,
            ApiError::Document(DocumentError::VariableCollectionNotFound(_))
        ));
        let err = api.modes(&missing_collection).unwrap_err();
        assert!(matches!(
            err,
            ApiError::Document(DocumentError::VariableCollectionNotFound(_))
        ));
        let float_variable = api
            .create_variable(&collection, "Opacity", VariableType::Float)
            .unwrap();
        let mode = api.modes(&collection).unwrap()[0].id.clone();
        let err = api
            .set_variable_value(
                &float_variable,
                &mode,
                open_pencil_api::VariableValue::Boolean(true),
            )
            .unwrap_err();
        assert!(matches!(
            err,
            ApiError::Editor(EditorError::Document(DocumentError::InvalidValue { .. }))
        ));

        let err = api.create_instance(shape, Point::ZERO).unwrap_err();
        assert!(matches!(
            err,
            ApiError::Editor(EditorError::Document(
                DocumentError::InvalidInstanceOperation { .. }
            ))
        ));

        let err = api
            .query_nodes(&NodeQuery {
                page: Some(shape),
                ..NodeQuery::default()
            })
            .unwrap_err();
        assert!(matches!(
            err,
            ApiError::Document(DocumentError::NotAPageRoot(id)) if id == shape
        ));
        let err = OpenPencilApi::from_snapshot_json("{").unwrap_err();
        assert!(matches!(
            err,
            ApiError::Editor(EditorError::Serialization { .. })
        ));

        let converted: ApiError = IoError::EmptyInput.into();
        assert!(matches!(converted, ApiError::Io(_)));
        let converted: ApiError = DocumentError::NodeNotFound(missing).into();
        assert!(matches!(converted, ApiError::Document(_)));
        let converted: ApiError = EditorError::EmptySelection.into();
        assert!(matches!(converted, ApiError::Editor(_)));
        let converted: ApiError = ToolError::InvalidInput("bad".to_owned()).into();
        assert!(matches!(converted, ApiError::Tool(_)));
    }
}
