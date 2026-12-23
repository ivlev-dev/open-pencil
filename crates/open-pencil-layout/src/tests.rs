use open_pencil_text::{TextEngine, TextStyle};

use super::*;

const INTER: &[u8] = include_bytes!("../../../packages/core/assets/Inter-SemiBold.ttf");

fn node(id_value: u64) -> LayoutNodeId {
    LayoutNodeId::new(id_value)
}

fn fixed(width: f32, height: f32) -> LayoutStyle {
    LayoutStyle {
        width: LayoutDimension::Fixed(width),
        height: LayoutDimension::Fixed(height),
        ..LayoutStyle::default()
    }
}

fn assert_rect(result: &LayoutResult, id_value: u64, x: f32, y: f32, width: f32, height: f32) {
    let layout = result.get(node(id_value)).expect("node is in result");
    let epsilon = 0.01;
    assert!(
        (layout.x - x).abs() < epsilon
            && (layout.y - y).abs() < epsilon
            && (layout.width - width).abs() < epsilon
            && (layout.height - height).abs() < epsilon,
        "node {id_value}: expected ({x}, {y}, {width}, {height}), got ({}, {}, {}, {})",
        layout.x,
        layout.y,
        layout.width,
        layout.height
    );
}

fn request(root: u64, width: f32, height: f32) -> LayoutRequest {
    LayoutRequest {
        root: node(root),
        available_width: Some(width),
        available_height: Some(height),
    }
}

#[test]
fn flex_row_layout_with_gap_and_padding() {
    let root_style = LayoutStyle {
        display: Display::Flex,
        flex_direction: FlexDirection::Row,
        align_items: AlignItems::FlexStart,
        gap: Gap::new(5.0, 10.0),
        padding: Edges::all(LayoutLength::Px(20.0)),
        ..fixed(300.0, 100.0)
    };
    let mut tree = LayoutTree::from_nodes(&[
        LayoutNode {
            id: node(1),
            style: root_style,
            children: vec![node(2), node(3)],
            text: None,
        },
        LayoutNode::new(node(2), fixed(50.0, 30.0)),
        LayoutNode::new(node(3), fixed(60.0, 40.0)),
    ])
    .unwrap();

    let result = tree
        .compute_layout_without_text(&request(1, 300.0, 100.0))
        .unwrap();

    assert_rect(&result, 1, 0.0, 0.0, 300.0, 100.0);
    assert_rect(&result, 2, 20.0, 20.0, 50.0, 30.0);
    assert_rect(&result, 3, 80.0, 20.0, 60.0, 40.0);
    assert_eq!(result.root(), node(1));
    assert_eq!(result.root_layout().unwrap().width, 300.0);
}

#[test]
fn flex_column_layout_and_justify_content() {
    let root_style = LayoutStyle {
        display: Display::Flex,
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::FlexStart,
        justify_content: JustifyContent::SpaceBetween,
        gap: Gap::new(10.0, 0.0),
        padding: Edges::all(LayoutLength::Px(10.0)),
        ..fixed(200.0, 300.0)
    };
    let mut tree = LayoutTree::from_nodes(&[
        LayoutNode {
            id: node(1),
            style: root_style,
            children: vec![node(2), node(3)],
            text: None,
        },
        LayoutNode::new(node(2), fixed(50.0, 20.0)),
        LayoutNode::new(node(3), fixed(60.0, 30.0)),
    ])
    .unwrap();

    let result = tree
        .compute_layout_without_text(&request(1, 200.0, 300.0))
        .unwrap();

    // Free vertical space is 300 - 20 (padding) - 20 - 30 = 230, distributed between the two items.
    assert_rect(&result, 2, 10.0, 10.0, 50.0, 20.0);
    assert_rect(&result, 3, 10.0, 260.0, 60.0, 30.0);
}

#[test]
fn fill_hug_and_percent_sizing() {
    let root_style = LayoutStyle {
        display: Display::Flex,
        flex_direction: FlexDirection::Row,
        align_items: AlignItems::Center,
        ..fixed(300.0, 100.0)
    };
    let fill_child = LayoutStyle {
        width: LayoutDimension::Fill,
        height: LayoutDimension::Fill,
        ..LayoutStyle::default()
    };
    let percent_child = LayoutStyle {
        width: LayoutDimension::Percent(50.0),
        height: LayoutDimension::Percent(25.0),
        min_width: LayoutDimension::Fixed(80.0),
        ..LayoutStyle::default()
    };
    let mut tree = LayoutTree::from_nodes(&[
        LayoutNode {
            id: node(1),
            style: root_style,
            children: vec![node(2), node(3), node(4)],
            text: None,
        },
        LayoutNode::new(node(2), fixed(50.0, 40.0)),
        LayoutNode::new(node(3), fill_child),
        LayoutNode::new(node(4), percent_child),
    ])
    .unwrap();

    let result = tree
        .compute_layout_without_text(&request(1, 300.0, 100.0))
        .unwrap();

    assert_rect(&result, 2, 0.0, 30.0, 50.0, 40.0);
    // Fill width in a row takes the space left after the fixed sibling; fill height stretches.
    assert_rect(&result, 3, 50.0, 0.0, 100.0, 100.0);
    // Percent width is 50% of 300 = 150, height is 25% of 100 = 25 (rounded y = 38).
    assert_rect(&result, 4, 150.0, 38.0, 150.0, 25.0);

    // A hugging child in a row uses its measured content size.
    let mut measurer = CallbackMeasurer(|request: &TextMeasureRequest<'_>| {
        Ok(TextMeasurement {
            width: request.text.chars().count() as f32 * 10.0,
            height: 18.0,
            baseline: Some(14.0),
        })
    });
    let text_style = TextStyle::default();
    let mut hug_tree = LayoutTree::from_nodes(&[
        LayoutNode {
            id: node(10),
            style: LayoutStyle {
                display: Display::Flex,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::FlexStart,
                ..fixed(300.0, 100.0)
            },
            children: vec![node(11)],
            text: None,
        },
        LayoutNode {
            id: node(11),
            style: LayoutStyle {
                width: LayoutDimension::Hug,
                height: LayoutDimension::Hug,
                ..LayoutStyle::default()
            },
            children: Vec::new(),
            text: Some(TextContent::new("hello", text_style)),
        },
    ])
    .unwrap();
    let result = hug_tree
        .compute_layout(&request(10, 300.0, 100.0), &mut measurer)
        .unwrap();
    assert_rect(&result, 11, 0.0, 0.0, 50.0, 18.0);
}

#[test]
fn min_and_max_size_constraints() {
    let root_style = LayoutStyle {
        display: Display::Flex,
        flex_direction: FlexDirection::Row,
        align_items: AlignItems::FlexStart,
        ..fixed(200.0, 100.0)
    };
    let constrained = LayoutStyle {
        width: LayoutDimension::Fixed(300.0),
        height: LayoutDimension::Fixed(10.0),
        max_width: LayoutDimension::Fixed(120.0),
        min_height: LayoutDimension::Fixed(40.0),
        ..LayoutStyle::default()
    };
    let stretched_min = LayoutStyle {
        width: LayoutDimension::Fixed(30.0),
        min_width: LayoutDimension::Fixed(80.0),
        height: LayoutDimension::Fixed(20.0),
        max_height: LayoutDimension::Fixed(300.0),
        ..LayoutStyle::default()
    };
    let mut tree = LayoutTree::from_nodes(&[
        LayoutNode {
            id: node(1),
            style: root_style,
            children: vec![node(2), node(3)],
            text: None,
        },
        LayoutNode::new(node(2), constrained),
        LayoutNode::new(node(3), stretched_min),
    ])
    .unwrap();
    let result = tree
        .compute_layout_without_text(&request(1, 200.0, 100.0))
        .unwrap();
    assert_rect(&result, 2, 0.0, 0.0, 120.0, 40.0);
    assert_rect(&result, 3, 120.0, 0.0, 80.0, 20.0);
}

#[test]
fn grid_layout_with_columns_rows_and_placement() {
    let root_style = LayoutStyle {
        display: Display::Grid,
        grid_template_columns: vec![Track::Fixed(100.0), Track::Flex(1.0)],
        grid_template_rows: vec![
            Track::Fixed(50.0),
            Track::MinMax {
                min: TrackMin::Auto,
                max: TrackMax::Fixed(50.0),
            },
        ],
        gap: Gap::new(10.0, 10.0),
        ..fixed(300.0, 200.0)
    };
    let spanning = LayoutStyle {
        grid_column: GridLine {
            start: GridPlacement::Line(1),
            end: GridPlacement::Line(3),
        },
        grid_row: GridLine {
            start: GridPlacement::Line(1),
            end: GridPlacement::Line(2),
        },
        ..LayoutStyle::default()
    };
    let mut tree = LayoutTree::from_nodes(&[
        LayoutNode {
            id: node(1),
            style: root_style,
            children: vec![node(2), node(3), node(4), node(5)],
            text: None,
        },
        LayoutNode::new(node(2), LayoutStyle::default()),
        LayoutNode::new(node(3), LayoutStyle::default()),
        LayoutNode::new(node(4), LayoutStyle::default()),
        LayoutNode::new(node(5), LayoutStyle::default()),
    ])
    .unwrap();
    let result = tree
        .compute_layout_without_text(&request(1, 300.0, 200.0))
        .unwrap();

    // Columns: 100px and 190px (300 - 100 - 10 gap). Rows: 50px each with a 10px gap.
    assert_rect(&result, 2, 0.0, 0.0, 100.0, 50.0);
    assert_rect(&result, 3, 110.0, 0.0, 190.0, 50.0);
    assert_rect(&result, 4, 0.0, 60.0, 100.0, 50.0);
    assert_rect(&result, 5, 110.0, 60.0, 190.0, 50.0);

    // Explicit placement on row 1 spanning both columns.
    let root_style = LayoutStyle {
        display: Display::Grid,
        grid_template_columns: vec![Track::Fixed(100.0), Track::Flex(1.0)],
        grid_template_rows: vec![Track::Fixed(50.0), Track::Fixed(50.0)],
        gap: Gap::new(10.0, 10.0),
        ..fixed(300.0, 200.0)
    };
    let mut explicit = LayoutTree::from_nodes(&[
        LayoutNode {
            id: node(1),
            style: root_style,
            children: vec![node(6)],
            text: None,
        },
        LayoutNode::new(node(6), spanning),
    ])
    .unwrap();
    let explicit_result = explicit
        .compute_layout_without_text(&request(1, 300.0, 200.0))
        .unwrap();
    assert_rect(&explicit_result, 6, 0.0, 0.0, 300.0, 50.0);
}

#[test]
fn grid_repeat_and_auto_flow() {
    let root_style = LayoutStyle {
        display: Display::Grid,
        grid_template_columns: vec![Track::Repeat {
            count: RepeatCount::Count(3),
            tracks: vec![Track::Flex(1.0)],
        }],
        grid_auto_flow: GridAutoFlow::Column,
        ..fixed(300.0, 100.0)
    };
    let mut tree = LayoutTree::from_nodes(&[
        LayoutNode {
            id: node(1),
            style: root_style,
            children: vec![node(2), node(3), node(4)],
            text: None,
        },
        LayoutNode::new(node(2), LayoutStyle::default()),
        LayoutNode::new(node(3), LayoutStyle::default()),
        LayoutNode::new(node(4), LayoutStyle::default()),
    ])
    .unwrap();
    let result = tree
        .compute_layout_without_text(&request(1, 300.0, 100.0))
        .unwrap();
    assert_rect(&result, 2, 0.0, 0.0, 100.0, 100.0);
    assert_rect(&result, 3, 100.0, 0.0, 100.0, 100.0);
    assert_rect(&result, 4, 200.0, 0.0, 100.0, 100.0);
}

#[test]
fn nested_containers_compose_positions() {
    let root_style = LayoutStyle {
        display: Display::Flex,
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::FlexStart,
        padding: Edges::all(LayoutLength::Px(10.0)),
        ..fixed(200.0, 200.0)
    };
    let inner_style = LayoutStyle {
        display: Display::Flex,
        flex_direction: FlexDirection::Row,
        align_items: AlignItems::FlexStart,
        gap: Gap::new(0.0, 5.0),
        padding: Edges::all(LayoutLength::Px(5.0)),
        width: LayoutDimension::Fill,
        height: LayoutDimension::Fixed(80.0),
        ..LayoutStyle::default()
    };
    let mut tree = LayoutTree::from_nodes(&[
        LayoutNode {
            id: node(1),
            style: root_style,
            children: vec![node(2)],
            text: None,
        },
        LayoutNode {
            id: node(2),
            style: inner_style,
            children: vec![node(3), node(4)],
            text: None,
        },
        LayoutNode::new(node(3), fixed(30.0, 20.0)),
        LayoutNode::new(
            node(4),
            LayoutStyle {
                width: LayoutDimension::Fill,
                height: LayoutDimension::Fixed(20.0),
                ..LayoutStyle::default()
            },
        ),
    ])
    .unwrap();
    let result = tree
        .compute_layout_without_text(&request(1, 200.0, 200.0))
        .unwrap();

    assert_rect(&result, 2, 10.0, 10.0, 180.0, 80.0);
    assert_rect(&result, 3, 15.0, 15.0, 30.0, 20.0);
    // Inner content box is 170 wide; after 30px child + 5px gap, fill takes 135px.
    assert_rect(&result, 4, 50.0, 15.0, 135.0, 20.0);
}

#[test]
fn root_fill_uses_available_space() {
    let root_style = LayoutStyle {
        width: LayoutDimension::Fill,
        height: LayoutDimension::Fill,
        ..LayoutStyle::default()
    };
    let mut tree = LayoutTree::from_nodes(&[LayoutNode::new(node(1), root_style)]).unwrap();
    let result = tree
        .compute_layout_without_text(&request(1, 320.0, 180.0))
        .unwrap();
    assert_rect(&result, 1, 0.0, 0.0, 320.0, 180.0);
}

#[test]
fn absolute_positioning_is_relative_to_containing_block() {
    let root_style = LayoutStyle {
        display: Display::Flex,
        flex_direction: FlexDirection::Row,
        align_items: AlignItems::FlexStart,
        position: Position::Relative,
        ..fixed(200.0, 100.0)
    };
    let absolute = LayoutStyle {
        position: Position::Absolute,
        inset: Edges {
            top: AutoLength::Auto,
            right: AutoLength::Px(10.0),
            bottom: AutoLength::Px(10.0),
            left: AutoLength::Auto,
        },
        ..fixed(20.0, 30.0)
    };
    let mut tree = LayoutTree::from_nodes(&[
        LayoutNode {
            id: node(1),
            style: root_style,
            children: vec![node(2), node(3)],
            text: None,
        },
        LayoutNode::new(node(2), fixed(50.0, 40.0)),
        LayoutNode::new(node(3), absolute),
    ])
    .unwrap();
    let result = tree
        .compute_layout_without_text(&request(1, 200.0, 100.0))
        .unwrap();
    assert_rect(&result, 2, 0.0, 0.0, 50.0, 40.0);
    assert_rect(&result, 3, 170.0, 60.0, 20.0, 30.0);

    // Out-of-flow descendants resolve against their nearest positioned ancestor.
    let outer = LayoutStyle {
        display: Display::Flex,
        flex_direction: FlexDirection::Row,
        align_items: AlignItems::FlexStart,
        position: Position::Relative,
        ..fixed(200.0, 100.0)
    };
    let inner = LayoutStyle {
        position: Position::Relative,
        margin: Edges {
            top: AutoLength::Px(0.0),
            right: AutoLength::Px(0.0),
            bottom: AutoLength::Px(0.0),
            left: AutoLength::Px(50.0),
        },
        ..fixed(100.0, 100.0)
    };
    let nested_absolute = LayoutStyle {
        position: Position::Absolute,
        inset: Edges {
            top: AutoLength::Auto,
            right: AutoLength::Px(0.0),
            bottom: AutoLength::Px(0.0),
            left: AutoLength::Auto,
        },
        ..fixed(10.0, 10.0)
    };
    let mut nested = LayoutTree::from_nodes(&[
        LayoutNode {
            id: node(10),
            style: outer,
            children: vec![node(11)],
            text: None,
        },
        LayoutNode {
            id: node(11),
            style: inner,
            children: vec![node(12)],
            text: None,
        },
        LayoutNode::new(node(12), nested_absolute),
    ])
    .unwrap();
    let nested_result = nested
        .compute_layout_without_text(&request(10, 200.0, 100.0))
        .unwrap();
    assert_rect(&nested_result, 11, 50.0, 0.0, 100.0, 100.0);
    assert_rect(&nested_result, 12, 140.0, 90.0, 10.0, 10.0);
}

#[test]
fn layout_result_lookup_and_iteration_follow_identifier_order() {
    let mut tree = LayoutTree::from_nodes(&[
        LayoutNode {
            id: node(50),
            style: LayoutStyle {
                display: Display::Flex,
                flex_direction: FlexDirection::Row,
                ..fixed(300.0, 100.0)
            },
            children: vec![node(3), node(20), node(10)],
            text: None,
        },
        LayoutNode::new(node(3), fixed(50.0, 30.0)),
        LayoutNode::new(node(20), fixed(60.0, 40.0)),
        LayoutNode::new(node(10), fixed(70.0, 50.0)),
    ])
    .unwrap();
    let result = tree
        .compute_layout_without_text(&request(50, 300.0, 100.0))
        .unwrap();
    let ids: Vec<u64> = result.iter().map(|(id, _)| id.value()).collect();
    assert_eq!(ids, vec![3, 10, 20, 50]);
    for id in [3, 10, 20, 50, 999] {
        if id == 999 {
            assert!(result.get(node(id)).is_none());
        } else {
            assert_eq!(result.get(node(id)).map(|layout| layout.id), Some(node(id)));
        }
    }
    assert_eq!(result.root_layout().map(|layout| layout.id), Some(node(50)));
    assert_eq!(result.len(), 4);
    assert!(!result.is_empty());
    assert_eq!(
        tree.children(node(50)).unwrap(),
        vec![node(3), node(20), node(10)]
    );
}

#[test]
fn text_measure_integrates_with_text_engine() {
    let mut text_engine = TextEngine::new_without_system_fonts();
    let families = text_engine.register_font_bytes(INTER, None).unwrap();
    let family = families[0].name.clone();
    let style = TextStyle::default().with_family(family).with_size(16.0);
    let text = "Hello OpenPencil";
    let unbounded_metrics = text_engine.measure(text, &style, None).unwrap();
    let wrapped_metrics = text_engine.measure(text, &style, Some(80.0)).unwrap();
    assert!(wrapped_metrics.height > unbounded_metrics.height);

    let text_content = TextContent::new(text, style.clone());
    let mut tree = LayoutTree::from_nodes(&[
        LayoutNode {
            id: node(1),
            style: LayoutStyle {
                display: Display::Flex,
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::FlexStart,
                ..fixed(200.0, 200.0)
            },
            children: vec![node(2)],
            text: None,
        },
        LayoutNode {
            id: node(2),
            style: LayoutStyle {
                width: LayoutDimension::Hug,
                height: LayoutDimension::Hug,
                ..LayoutStyle::default()
            },
            children: Vec::new(),
            text: Some(text_content.clone()),
        },
    ])
    .unwrap();
    let result = tree
        .compute_layout(&request(1, 200.0, 200.0), &mut text_engine)
        .unwrap();
    let text_layout = result.get(node(2)).unwrap();
    // Taffy rounds final geometry to whole pixels by default.
    assert!((text_layout.width - unbounded_metrics.width).abs() <= 1.0);
    assert!((text_layout.height - unbounded_metrics.height).abs() <= 1.0);

    // Constrain the text node's width so the measurer wraps it.
    let mut wrapped_tree = LayoutTree::from_nodes(&[
        LayoutNode {
            id: node(1),
            style: LayoutStyle {
                display: Display::Flex,
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::FlexStart,
                ..fixed(200.0, 200.0)
            },
            children: vec![node(2)],
            text: None,
        },
        LayoutNode {
            id: node(2),
            style: LayoutStyle {
                width: LayoutDimension::Fixed(80.0),
                height: LayoutDimension::Hug,
                ..LayoutStyle::default()
            },
            children: Vec::new(),
            text: Some(text_content),
        },
    ])
    .unwrap();
    let wrapped_result = wrapped_tree
        .compute_layout(&request(1, 200.0, 200.0), &mut text_engine)
        .unwrap();
    let wrapped_layout = wrapped_result.get(node(2)).unwrap();
    assert!((wrapped_layout.width - 80.0).abs() < 0.01);
    assert!((wrapped_layout.height - wrapped_metrics.height).abs() <= 1.0);
}

#[test]
fn layout_is_deterministic_and_supports_relayout() {
    let nodes = vec![
        LayoutNode {
            id: node(1),
            style: LayoutStyle {
                display: Display::Flex,
                flex_direction: FlexDirection::Row,
                gap: Gap::new(0.0, 6.0),
                padding: Edges::all(LayoutLength::Px(4.0)),
                ..fixed(220.0, 80.0)
            },
            children: vec![node(2), node(3)],
            text: None,
        },
        LayoutNode::new(node(2), fixed(40.0, 30.0)),
        LayoutNode::new(node(3), fixed(60.0, 30.0)),
    ];
    let mut tree = LayoutTree::from_nodes(&nodes).unwrap();
    let first = tree
        .compute_layout_without_text(&request(1, 220.0, 80.0))
        .unwrap();
    let second = tree
        .compute_layout_without_text(&request(1, 220.0, 80.0))
        .unwrap();
    assert_eq!(first, second);
    let mut other_tree = LayoutTree::from_nodes(&nodes).unwrap();
    let other = other_tree
        .compute_layout_without_text(&request(1, 220.0, 80.0))
        .unwrap();
    assert_eq!(first, other);
    assert_eq!(
        first.iter().map(|(id, _)| id).collect::<Vec<_>>(),
        vec![node(1), node(2), node(3)]
    );

    tree.set_style(node(2), fixed(80.0, 30.0)).unwrap();
    let updated = tree
        .compute_layout_without_text(&request(1, 220.0, 80.0))
        .unwrap();
    assert_rect(&updated, 2, 4.0, 4.0, 80.0, 30.0);
    assert_rect(&updated, 3, 90.0, 4.0, 60.0, 30.0);

    // Reordering children updates positions.
    tree.set_children(node(1), &[node(3), node(2)]).unwrap();
    let reordered = tree
        .compute_layout_without_text(&request(1, 220.0, 80.0))
        .unwrap();
    assert_rect(&reordered, 3, 4.0, 4.0, 60.0, 30.0);
    assert_rect(&reordered, 2, 70.0, 4.0, 80.0, 30.0);
}

#[test]
fn handles_empty_broken_and_invalid_trees_without_panicking() {
    let mut empty = LayoutTree::new();
    assert!(empty.is_empty());
    assert!(matches!(
        empty.compute_layout_without_text(&request(1, 100.0, 100.0)),
        Err(LayoutError::UnknownNode(_))
    ));

    let mut tree = LayoutTree::new();
    tree.insert_node(node(1), fixed(100.0, 100.0)).unwrap();
    assert!(matches!(
        tree.insert_node(node(1), LayoutStyle::default()),
        Err(LayoutError::DuplicateNode(_))
    ));
    assert!(matches!(
        tree.set_children(node(1), &[node(2)]),
        Err(LayoutError::UnknownNode(_))
    ));
    tree.insert_node(node(2), LayoutStyle::default()).unwrap();
    assert!(matches!(
        tree.set_children(node(1), &[node(2), node(2)]),
        Err(LayoutError::DuplicateChild(_))
    ));
    assert!(matches!(
        tree.set_children(node(1), &[node(1)]),
        Err(LayoutError::Cycle { .. })
    ));
    tree.set_children(node(1), &[node(2)]).unwrap();
    assert!(matches!(
        tree.set_children(node(2), &[node(1)]),
        Err(LayoutError::Cycle { .. })
    ));

    // Invalid styles and available space are reported, not panicked on.
    let invalid = LayoutStyle {
        width: LayoutDimension::Fixed(f32::NAN),
        ..LayoutStyle::default()
    };
    let mut invalid_tree = LayoutTree::new();
    assert!(matches!(
        invalid_tree.insert_node(node(1), invalid),
        Err(LayoutError::InvalidStyle(_))
    ));
    assert!(matches!(
        tree.compute_layout_without_text(&LayoutRequest {
            root: node(1),
            available_width: Some(-10.0),
            available_height: None,
        }),
        Err(LayoutError::InvalidAvailableSpace(_))
    ));

    // A failing measurer aborts layout with an error instead of swallowing it.
    let mut text_tree = LayoutTree::from_nodes(&[
        LayoutNode {
            id: node(1),
            style: LayoutStyle {
                display: Display::Flex,
                flex_direction: FlexDirection::Row,
                ..fixed(100.0, 100.0)
            },
            children: vec![node(2)],
            text: None,
        },
        LayoutNode {
            id: node(2),
            style: LayoutStyle::default(),
            children: Vec::new(),
            text: Some(TextContent::new("text", TextStyle::default())),
        },
    ])
    .unwrap();
    let mut failing = CallbackMeasurer(|_: &TextMeasureRequest<'_>| {
        Err(MeasureError::Other(String::from("boom")))
    });
    assert!(matches!(
        text_tree.compute_layout(&request(1, 100.0, 100.0), &mut failing),
        Err(LayoutError::Measure(MeasureError::Other(_)))
    ));
    let mut nan = CallbackMeasurer(|_: &TextMeasureRequest<'_>| {
        Ok(TextMeasurement {
            width: f32::NAN,
            height: 10.0,
            baseline: None,
        })
    });
    assert!(matches!(
        text_tree.compute_layout(&request(1, 100.0, 100.0), &mut nan),
        Err(LayoutError::InvalidMeasurement(_))
    ));

    // Removing a subtree detaches it from the layout and frees its identifiers.
    tree.set_style(node(1), fixed(100.0, 100.0)).unwrap();
    let result = tree
        .compute_layout_without_text(&request(1, 100.0, 100.0))
        .unwrap();
    assert_eq!(result.len(), 2);
    tree.remove_node(node(2)).unwrap();
    assert!(!tree.contains(node(2)));
    let after_remove = tree
        .compute_layout_without_text(&request(1, 100.0, 100.0))
        .unwrap();
    assert_eq!(after_remove.len(), 1);
    assert!(after_remove.get(node(2)).is_none());
    assert!(matches!(
        tree.remove_node(node(99)),
        Err(LayoutError::UnknownNode(_))
    ));
}

#[test]
fn display_none_hides_subtree() {
    let root_style = LayoutStyle {
        display: Display::Flex,
        flex_direction: FlexDirection::Row,
        ..fixed(200.0, 100.0)
    };
    let hidden_style = LayoutStyle {
        display: Display::None,
        ..fixed(50.0, 50.0)
    };
    let mut tree = LayoutTree::from_nodes(&[
        LayoutNode {
            id: node(1),
            style: root_style,
            children: vec![node(2), node(3)],
            text: None,
        },
        LayoutNode::new(node(2), hidden_style),
        LayoutNode::new(node(3), fixed(40.0, 20.0)),
    ])
    .unwrap();
    let result = tree
        .compute_layout_without_text(&request(1, 200.0, 100.0))
        .unwrap();
    assert_rect(&result, 2, 0.0, 0.0, 0.0, 0.0);
    // The visible sibling starts at the origin because the hidden node takes no flex space.
    assert_rect(&result, 3, 0.0, 0.0, 40.0, 20.0);
}

#[test]
fn constraints_resolve_edges_center_and_scale() {
    let old_parent = ConstraintRect::new(10.0, 20.0, 100.0, 50.0);
    let new_parent = ConstraintRect::new(30.0, 40.0, 200.0, 100.0);
    let child = ConstraintRect::new(20.0, 30.0, 40.0, 20.0);
    let resolved = Constraints::new(
        HorizontalConstraint::LeftRight,
        VerticalConstraint::TopBottom,
    )
    .apply(child, old_parent, new_parent);
    assert!((resolved.x - 40.0).abs() < 0.01);
    assert!((resolved.y - 50.0).abs() < 0.01);
    assert!((resolved.width - 140.0).abs() < 0.01);
    assert!((resolved.height - 70.0).abs() < 0.01);

    let scaled = Constraints::new(HorizontalConstraint::Scale, VerticalConstraint::Scale)
        .apply(child, old_parent, new_parent);
    assert!((scaled.x - 50.0).abs() < 0.01);
    assert!((scaled.y - 60.0).abs() < 0.01);
    assert!((scaled.width - 80.0).abs() < 0.01);
    assert!((scaled.height - 40.0).abs() < 0.01);

    let centered = Constraints::new(HorizontalConstraint::Center, VerticalConstraint::Center)
        .apply(
            ConstraintRect::new(30.0, 25.0, 40.0, 20.0),
            old_parent,
            new_parent,
        );
    assert!((centered.x - 100.0).abs() < 0.01);
    assert!((centered.y - 70.0).abs() < 0.01);
    assert!((centered.width - 40.0).abs() < 0.01);
    assert!((centered.height - 20.0).abs() < 0.01);
}

#[test]
fn incremental_layout_mutations_update_geometry_and_validate_children() {
    let root_style = LayoutStyle {
        display: Display::Flex,
        flex_direction: FlexDirection::Row,
        align_items: AlignItems::FlexStart,
        gap: Gap::new(4.0, 8.0),
        ..fixed(240.0, 80.0)
    };
    let mut tree = LayoutTree::from_nodes(&[
        LayoutNode {
            id: node(1),
            style: root_style,
            children: vec![node(2), node(3)],
            text: None,
        },
        LayoutNode::new(node(2), fixed(40.0, 20.0)),
        LayoutNode::new(node(3), fixed(60.0, 20.0)),
    ])
    .unwrap();
    let first = tree
        .compute_layout_without_text(&request(1, 240.0, 80.0))
        .unwrap();
    assert_rect(&first, 2, 0.0, 0.0, 40.0, 20.0);
    assert_rect(&first, 3, 48.0, 0.0, 60.0, 20.0);

    tree.update_style(node(2), |style| {
        style.width = LayoutDimension::Fixed(80.0);
    })
    .unwrap();
    tree.invalidate_node(node(2)).unwrap();
    assert!(tree.is_dirty(node(2)).unwrap());
    let second = tree
        .compute_layout_without_text(&request(1, 240.0, 80.0))
        .unwrap();
    assert_rect(&second, 2, 0.0, 0.0, 80.0, 20.0);
    assert_rect(&second, 3, 88.0, 0.0, 60.0, 20.0);

    tree.insert_node(node(4), fixed(30.0, 20.0)).unwrap();
    tree.append_child(node(1), node(4)).unwrap();
    assert_eq!(
        tree.children(node(1)).unwrap(),
        vec![node(2), node(3), node(4)]
    );
    let third = tree
        .compute_layout_without_text(&request(1, 240.0, 80.0))
        .unwrap();
    assert_rect(&third, 4, 156.0, 0.0, 30.0, 20.0);

    tree.remove_child(node(1), node(3)).unwrap();
    assert_eq!(tree.children(node(1)).unwrap(), vec![node(2), node(4)]);
    let fourth = tree
        .compute_layout_without_text(&request(1, 240.0, 80.0))
        .unwrap();
    assert_rect(&fourth, 4, 88.0, 0.0, 30.0, 20.0);

    assert!(matches!(
        tree.insert_child(node(1), 99, node(3)),
        Err(LayoutError::ChildIndexOutOfBounds { .. })
    ));
    assert!(matches!(
        tree.remove_child(node(1), node(3)),
        Err(LayoutError::ChildNotFound { .. })
    ));
}

fn text_leaf_style() -> LayoutStyle {
    LayoutStyle {
        width: LayoutDimension::Hug,
        height: LayoutDimension::Hug,
        ..LayoutStyle::default()
    }
}

#[test]
fn baseline_alignment_aligns_text_nodes_with_different_font_sizes() {
    let mut text_engine = TextEngine::new_without_system_fonts();
    let families = text_engine.register_font_bytes(INTER, None).unwrap();
    let family = families[0].name.clone();
    let small_style = TextStyle::default()
        .with_family(family.clone())
        .with_size(16.0);
    let large_style = TextStyle::default().with_family(family).with_size(32.0);
    let small_metrics = text_engine.measure("small", &small_style, None).unwrap();
    let large_metrics = text_engine.measure("large", &large_style, None).unwrap();
    let small_baseline = small_metrics
        .first_baseline
        .expect("small text has a baseline");
    let large_baseline = large_metrics
        .first_baseline
        .expect("large text has a baseline");
    assert!(large_baseline > small_baseline);

    let root_style = LayoutStyle {
        display: Display::Flex,
        flex_direction: FlexDirection::Row,
        align_items: AlignItems::Baseline,
        ..fixed(400.0, 120.0)
    };
    let mut tree = LayoutTree::from_nodes(&[
        LayoutNode {
            id: node(1),
            style: root_style,
            children: vec![node(2), node(3)],
            text: None,
        },
        LayoutNode {
            id: node(2),
            style: text_leaf_style(),
            children: Vec::new(),
            text: Some(TextContent::new("small", small_style)),
        },
        LayoutNode {
            id: node(3),
            style: text_leaf_style(),
            children: Vec::new(),
            text: Some(TextContent::new("large", large_style)),
        },
    ])
    .unwrap();
    let result = tree
        .compute_layout(&request(1, 400.0, 120.0), &mut text_engine)
        .unwrap();

    let small = result.get(node(2)).unwrap();
    let large = result.get(node(3)).unwrap();
    let small_baseline_y = small.y + small_baseline;
    let large_baseline_y = large.y + large_baseline;
    assert!(
        (small_baseline_y - large_baseline_y).abs() <= 1.5,
        "expected aligned baselines, got small baseline {small_baseline_y} and large baseline {large_baseline_y}"
    );
    assert!(large.y < small.y);
}

#[test]
fn baseline_alignment_respects_fixed_container_height_and_padding() {
    let root_style = LayoutStyle {
        display: Display::Flex,
        flex_direction: FlexDirection::Row,
        align_items: AlignItems::Baseline,
        padding: Edges::all(LayoutLength::Px(10.0)),
        ..fixed(320.0, 100.0)
    };
    let mut tree = LayoutTree::from_nodes(&[
        LayoutNode {
            id: node(1),
            style: root_style,
            children: vec![node(2), node(3)],
            text: None,
        },
        LayoutNode {
            id: node(2),
            style: text_leaf_style(),
            children: Vec::new(),
            text: Some(TextContent::new("small", TextStyle::default())),
        },
        LayoutNode {
            id: node(3),
            style: text_leaf_style(),
            children: Vec::new(),
            text: Some(TextContent::new("large", TextStyle::default())),
        },
    ])
    .unwrap();
    let mut measurer = CallbackMeasurer(|request: &TextMeasureRequest<'_>| {
        if request.text == "large" {
            Ok(TextMeasurement {
                width: 80.0,
                height: 24.0,
                baseline: Some(18.0),
            })
        } else {
            Ok(TextMeasurement {
                width: 40.0,
                height: 12.0,
                baseline: Some(9.0),
            })
        }
    });
    let result = tree
        .compute_layout(&request(1, 320.0, 100.0), &mut measurer)
        .unwrap();

    assert_rect(&result, 1, 0.0, 0.0, 320.0, 100.0);
    assert_rect(&result, 2, 10.0, 19.0, 40.0, 12.0);
    assert_rect(&result, 3, 50.0, 10.0, 80.0, 24.0);
}

#[test]
fn baseline_alignment_handles_mixed_text_and_shape() {
    let root_style = LayoutStyle {
        display: Display::Flex,
        flex_direction: FlexDirection::Row,
        align_items: AlignItems::Baseline,
        ..fixed(300.0, 100.0)
    };
    let mut tree = LayoutTree::from_nodes(&[
        LayoutNode {
            id: node(1),
            style: root_style,
            children: vec![node(2), node(3)],
            text: None,
        },
        LayoutNode {
            id: node(2),
            style: text_leaf_style(),
            children: Vec::new(),
            text: Some(TextContent::new("text", TextStyle::default())),
        },
        LayoutNode::new(node(3), fixed(30.0, 40.0)),
    ])
    .unwrap();
    let mut measurer = CallbackMeasurer(|_: &TextMeasureRequest<'_>| {
        Ok(TextMeasurement {
            width: 60.0,
            height: 20.0,
            baseline: Some(14.0),
        })
    });
    let result = tree
        .compute_layout(&request(1, 300.0, 100.0), &mut measurer)
        .unwrap();

    assert_rect(&result, 2, 0.0, 26.0, 60.0, 20.0);
    assert_rect(&result, 3, 60.0, 0.0, 30.0, 40.0);
}

#[test]
fn baseline_alignment_without_baselines_or_with_empty_text_does_not_panic() {
    let root_style = LayoutStyle {
        display: Display::Flex,
        flex_direction: FlexDirection::Row,
        align_items: AlignItems::Baseline,
        ..fixed(200.0, 60.0)
    };
    let mut tree = LayoutTree::from_nodes(&[
        LayoutNode {
            id: node(1),
            style: root_style,
            children: vec![node(2), node(3)],
            text: None,
        },
        LayoutNode {
            id: node(2),
            style: text_leaf_style(),
            children: Vec::new(),
            text: Some(TextContent::new("first", TextStyle::default())),
        },
        LayoutNode {
            id: node(3),
            style: text_leaf_style(),
            children: Vec::new(),
            text: Some(TextContent::new("second", TextStyle::default())),
        },
    ])
    .unwrap();
    let mut missing_baseline = CallbackMeasurer(|request: &TextMeasureRequest<'_>| {
        Ok(TextMeasurement {
            width: if request.text == "first" { 20.0 } else { 30.0 },
            height: if request.text == "first" { 18.0 } else { 10.0 },
            baseline: None,
        })
    });
    let result = tree
        .compute_layout(&request(1, 200.0, 60.0), &mut missing_baseline)
        .unwrap();
    assert_rect(&result, 2, 0.0, 0.0, 20.0, 18.0);
    assert_rect(&result, 3, 20.0, 8.0, 30.0, 10.0);

    let mut text_engine = TextEngine::new_without_system_fonts();
    let families = text_engine.register_font_bytes(INTER, None).unwrap();
    let family = families[0].name.clone();
    let style = TextStyle::default().with_family(family).with_size(16.0);
    let mut empty_tree = LayoutTree::from_nodes(&[
        LayoutNode {
            id: node(10),
            style: LayoutStyle {
                display: Display::Flex,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Baseline,
                ..fixed(200.0, 60.0)
            },
            children: vec![node(11), node(12)],
            text: None,
        },
        LayoutNode {
            id: node(11),
            style: text_leaf_style(),
            children: Vec::new(),
            text: Some(TextContent::new("", style.clone())),
        },
        LayoutNode {
            id: node(12),
            style: text_leaf_style(),
            children: Vec::new(),
            text: Some(TextContent::new("text", style)),
        },
    ])
    .unwrap();
    let empty_result = empty_tree
        .compute_layout(&request(10, 200.0, 60.0), &mut text_engine)
        .unwrap();
    for (_, layout) in empty_result.iter() {
        assert!(layout.x.is_finite() && layout.y.is_finite());
        assert!(layout.width.is_finite() && layout.height.is_finite());
    }

    tree.invalidate_subtree(node(1)).unwrap();
    let mut negative_baseline = CallbackMeasurer(|_: &TextMeasureRequest<'_>| {
        Ok(TextMeasurement {
            width: 10.0,
            height: 10.0,
            baseline: Some(-1.0),
        })
    });
    assert!(matches!(
        tree.compute_layout(&request(1, 200.0, 60.0), &mut negative_baseline),
        Err(LayoutError::InvalidMeasurement(_))
    ));
}

#[test]
fn baseline_variants_and_align_self_align_flex_row_items() {
    for alignment in [
        AlignItems::Baseline,
        AlignItems::FirstBaseline,
        AlignItems::LastBaseline,
    ] {
        let root_style = LayoutStyle {
            display: Display::Flex,
            flex_direction: FlexDirection::Row,
            align_items: alignment,
            ..fixed(200.0, 60.0)
        };
        let mut tree = LayoutTree::from_nodes(&[
            LayoutNode {
                id: node(1),
                style: root_style,
                children: vec![node(2), node(3)],
                text: None,
            },
            LayoutNode {
                id: node(2),
                style: text_leaf_style(),
                children: Vec::new(),
                text: Some(TextContent::new("small", TextStyle::default())),
            },
            LayoutNode {
                id: node(3),
                style: text_leaf_style(),
                children: Vec::new(),
                text: Some(TextContent::new("large", TextStyle::default())),
            },
        ])
        .unwrap();
        let mut measurer = CallbackMeasurer(|request: &TextMeasureRequest<'_>| {
            if request.text == "large" {
                Ok(TextMeasurement {
                    width: 50.0,
                    height: 30.0,
                    baseline: Some(24.0),
                })
            } else {
                Ok(TextMeasurement {
                    width: 30.0,
                    height: 15.0,
                    baseline: Some(10.0),
                })
            }
        });
        let result = tree
            .compute_layout(&request(1, 200.0, 60.0), &mut measurer)
            .unwrap();
        assert_rect(&result, 2, 0.0, 14.0, 30.0, 15.0);
        assert_rect(&result, 3, 30.0, 0.0, 50.0, 30.0);
    }

    let root_style = LayoutStyle {
        display: Display::Flex,
        flex_direction: FlexDirection::Row,
        align_items: AlignItems::FlexStart,
        ..fixed(200.0, 60.0)
    };
    let baseline_leaf = LayoutStyle {
        align_self: Some(AlignItems::Baseline),
        ..text_leaf_style()
    };
    let mut tree = LayoutTree::from_nodes(&[
        LayoutNode {
            id: node(1),
            style: root_style,
            children: vec![node(2), node(3)],
            text: None,
        },
        LayoutNode {
            id: node(2),
            style: baseline_leaf.clone(),
            children: Vec::new(),
            text: Some(TextContent::new("small", TextStyle::default())),
        },
        LayoutNode {
            id: node(3),
            style: baseline_leaf,
            children: Vec::new(),
            text: Some(TextContent::new("large", TextStyle::default())),
        },
    ])
    .unwrap();
    let mut measurer = CallbackMeasurer(|request: &TextMeasureRequest<'_>| {
        if request.text == "large" {
            Ok(TextMeasurement {
                width: 50.0,
                height: 30.0,
                baseline: Some(24.0),
            })
        } else {
            Ok(TextMeasurement {
                width: 30.0,
                height: 15.0,
                baseline: Some(10.0),
            })
        }
    });
    let result = tree
        .compute_layout(&request(1, 200.0, 60.0), &mut measurer)
        .unwrap();
    assert_rect(&result, 2, 0.0, 14.0, 30.0, 15.0);
    assert_rect(&result, 3, 30.0, 0.0, 50.0, 30.0);
}
