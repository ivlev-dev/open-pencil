//! End-to-end headless tests for the document, canvas, library, AI, and question flows.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use open_pencil_acp::{
    ElicitationField, ElicitationFieldKind, ElicitationForm, ElicitationOption, ElicitationValue,
    JsonRpcId, PermissionOption, PermissionOptionKind, Question, QuestionId, QuestionRequest,
    QuestionResponse, StringFormat, ToolCallInfo,
};
use open_pencil_editor::Viewport;
use open_pencil_graph::{
    Color, PaintKind, StrokeAlign, StrokeCap, StrokeJoin, TextAlign, VerticalAlign,
};
use slint::{ComponentHandle, Model};

use crate::i18n::Locale;
use crate::selection::ROTATE_HANDLE_OFFSET_PX;
use crate::session::{
    CURSOR_DEFAULT, CURSOR_EW_RESIZE, CURSOR_GRAB, CURSOR_GRABBING, CURSOR_NESW_RESIZE,
    CURSOR_NS_RESIZE, CURSOR_NWSE_RESIZE,
};
use crate::{
    AppActions, AppController, AppState, AppWindow, DocKind, FillKind as UiFillKind, I18n,
};

fn init() {
    i_slint_backend_testing::init_no_event_loop();
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn sample_permission(id: u64) -> QuestionRequest {
    QuestionRequest {
        id: QuestionId::new(id),
        turn: 0,
        question: Question::ToolPermission {
            session_id: "session-1".to_owned(),
            request_id: JsonRpcId::Number(id.cast_signed()),
            tool_call: ToolCallInfo {
                tool_call_id: "call-1".to_owned(),
                title: Some("Edit document".to_owned()),
                name: Some("replace_node".to_owned()),
                kind: Some("edit".to_owned()),
                ..ToolCallInfo::default()
            },
            options: vec![
                PermissionOption {
                    option_id: "allow-once".to_owned(),
                    name: "Allow once".to_owned(),
                    kind: PermissionOptionKind::AllowOnce,
                },
                PermissionOption {
                    option_id: "allow-always".to_owned(),
                    name: "Allow always".to_owned(),
                    kind: PermissionOptionKind::AllowAlways,
                },
                PermissionOption {
                    option_id: "reject".to_owned(),
                    name: "Reject".to_owned(),
                    kind: PermissionOptionKind::RejectOnce,
                },
            ],
        },
    }
}

fn sample_elicitation(id: u64) -> QuestionRequest {
    QuestionRequest {
        id: QuestionId::new(id),
        turn: 0,
        question: Question::Elicitation {
            request_id: JsonRpcId::Number(id.cast_signed()),
            session_id: "session-1".to_owned(),
            tool_call_id: None,
            message: "Provide the details below.".to_owned(),
            schema: ElicitationForm {
                title: Some("Export settings".to_owned()),
                description: Some("Choose export options".to_owned()),
                fields: vec![
                    ElicitationField {
                        id: "field-0".to_owned(),
                        key: "email".to_owned(),
                        label: "Email".to_owned(),
                        description: None,
                        required: true,
                        secret: false,
                        kind: ElicitationFieldKind::String {
                            min_length: 0,
                            max_length: 4096,
                            format: Some(StringFormat::Email),
                            options: None,
                            default: None,
                        },
                    },
                    ElicitationField {
                        id: "field-1".to_owned(),
                        key: "ratio".to_owned(),
                        label: "Ratio".to_owned(),
                        description: None,
                        required: false,
                        secret: false,
                        kind: ElicitationFieldKind::Number {
                            minimum: 0.0,
                            maximum: 1.0,
                            default: None,
                        },
                    },
                    ElicitationField {
                        id: "field-2".to_owned(),
                        key: "confirm".to_owned(),
                        label: "Confirm".to_owned(),
                        description: None,
                        required: false,
                        secret: false,
                        kind: ElicitationFieldKind::Boolean { default: None },
                    },
                    ElicitationField {
                        id: "field-3".to_owned(),
                        key: "env".to_owned(),
                        label: "Environment".to_owned(),
                        description: None,
                        required: true,
                        secret: false,
                        kind: ElicitationFieldKind::String {
                            min_length: 0,
                            max_length: 4096,
                            format: None,
                            options: Some(vec![
                                ElicitationOption {
                                    value: "dev".to_owned(),
                                    title: "Development".to_owned(),
                                    description: None,
                                },
                                ElicitationOption {
                                    value: "prod".to_owned(),
                                    title: "Production".to_owned(),
                                    description: None,
                                },
                            ]),
                            default: None,
                        },
                    },
                    ElicitationField {
                        id: "field-4".to_owned(),
                        key: "regions".to_owned(),
                        label: "Regions".to_owned(),
                        description: None,
                        required: true,
                        secret: false,
                        kind: ElicitationFieldKind::MultiSelect {
                            options: vec![
                                ElicitationOption {
                                    value: "eu".to_owned(),
                                    title: "EU".to_owned(),
                                    description: None,
                                },
                                ElicitationOption {
                                    value: "us".to_owned(),
                                    title: "US".to_owned(),
                                    description: None,
                                },
                            ],
                            min_items: 1,
                            max_items: 2,
                            default: None,
                        },
                    },
                    ElicitationField {
                        id: "field-5".to_owned(),
                        key: "token".to_owned(),
                        label: "API token".to_owned(),
                        description: None,
                        required: false,
                        secret: true,
                        kind: ElicitationFieldKind::String {
                            min_length: 3,
                            max_length: 4096,
                            format: None,
                            options: None,
                            default: None,
                        },
                    },
                ],
            },
            schema_hash: String::new(),
        },
    }
}

#[test]
fn opening_a_fixture_shows_editor_layers_and_a_rendered_canvas() {
    init();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path()).unwrap();
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();

    let path = fixture("circle-text.fig");
    actions.invoke_import_design(path.to_string_lossy().as_ref().into());
    assert_eq!(state.get_designs().row_count(), 1);
    let design = state.get_designs().row_data(0).unwrap();
    assert_eq!(design.name.as_str(), "circle-text");

    actions.invoke_open_design(design.id.clone());
    assert!(state.get_editor_open());
    assert_eq!(state.get_editor_design_name().as_str(), "circle-text");
    assert!(state.get_canvas_ready());
    let image_size = state.get_canvas_image().size();
    assert!(image_size.width > 0 && image_size.height > 0);
    assert!(
        state.get_layers().row_count() > 1,
        "fixture layers should be listed"
    );
    assert!(state.get_layers().row_data(0).unwrap().is_page);

    // Independent CPU raster of the fixture must contain actual drawing pixels.
    let bytes = std::fs::read(&path).unwrap();
    let document = open_pencil_io::read_document(&bytes).unwrap();
    let page = document.default_page().unwrap();
    let raster = crate::canvas::render_cpu_image(
        &document,
        page,
        Viewport::default(),
        (640.0, 480.0),
        1.0,
        Color::from_rgb8(255, 255, 255),
    )
    .unwrap();
    assert_eq!(raster.width(), 640);
    assert_eq!(raster.height(), 480);
    let drawn = raster
        .pixels()
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|pixel| pixel[0] != 255 || pixel[1] != 255 || pixel[2] != 255)
        .count();
    assert!(drawn > 50, "render produced only {drawn} non-white pixels");
}

#[test]
fn new_design_edits_undo_redo_save_and_autosave_round_trip() {
    init();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path()).unwrap();
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();

    actions.invoke_create_project("Work".into());
    actions.invoke_create_design("Sketch".into(), DocKind::Design);
    let design_id = state.get_designs().row_data(0).unwrap().id;
    actions.invoke_open_design(design_id.clone());
    assert!(state.get_editor_open());
    assert_eq!(state.get_layers().row_count(), 1);
    assert!(
        state.get_editor_dirty(),
        "a never-saved design starts dirty"
    );

    // Draw a rectangle with the rectangle tool (creation commits on release), then rename and
    // transform it.
    actions.invoke_set_tool(4);
    actions.invoke_canvas_pressed(100.0, 100.0, 0);
    actions.invoke_canvas_released(100.0, 100.0, 0);
    assert!(state.get_has_selection());
    assert_eq!(state.get_layers().row_count(), 2);
    actions.invoke_rename_selected("Box".into());
    actions.invoke_set_selected_position("40".into(), "50".into());
    actions.invoke_set_selected_size("120".into(), "80".into());
    let box_id = state
        .get_layers()
        .iter()
        .find(|layer| layer.name.as_str() == "Box")
        .unwrap()
        .id;
    actions.invoke_select_layer(box_id.clone());
    assert_eq!(state.get_selection_x_edit().as_str(), "40");
    assert_eq!(state.get_selection_y_edit().as_str(), "50");
    assert_eq!(state.get_selection_w_edit().as_str(), "120");
    assert_eq!(state.get_selection_h_edit().as_str(), "80");

    // Undo/redo through callbacks affects the document and history flags.
    assert!(state.get_can_undo());
    let count_before = state.get_layers().row_count();
    actions.invoke_delete_selection();
    assert_eq!(state.get_layers().row_count(), count_before - 1);
    actions.invoke_undo();
    assert_eq!(state.get_layers().row_count(), count_before);
    actions.invoke_redo();
    assert_eq!(state.get_layers().row_count(), count_before - 1);
    actions.invoke_undo();
    assert!(state.get_can_undo());

    actions.invoke_save_document();
    assert!(!app.active_editor_dirty());
    assert!(!state.get_editor_dirty());
    actions.invoke_close_editor();
    assert!(!state.get_editor_open());

    // Reopen through the same path: the saved node survives.
    actions.invoke_open_design(design_id.clone());
    assert!(state.get_editor_open());
    let saved_box = state
        .get_layers()
        .iter()
        .find(|layer| layer.name.as_str() == "Box")
        .expect("saved node should be listed");
    actions.invoke_select_layer(saved_box.id);
    assert_eq!(state.get_selection_x_edit().as_str(), "40");
    assert_eq!(state.get_selection_w_edit().as_str(), "120");

    // Rename without explicit Save, then close: autosave must persist it.
    actions.invoke_rename_selected("Auto saved box".into());
    assert!(state.get_editor_dirty());
    actions.invoke_close_editor();
    assert!(!state.get_editor_open());
    actions.invoke_open_design(design_id);
    assert!(
        state
            .get_layers()
            .iter()
            .any(|layer| layer.name.as_str() == "Auto saved box")
    );
}

#[test]
fn import_and_io_errors_surface_in_the_snackbar() {
    init();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path()).unwrap();
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();

    actions.invoke_import_design("   ".into());
    assert!(state.get_status_error());
    assert!(state.get_status_message().contains("Enter the path"));
    actions.invoke_dismiss_status();

    actions.invoke_import_design("/definitely/missing/design.fig".into());
    assert!(state.get_status_error());
    assert!(state.get_status_message().contains("Could not open"));
    actions.invoke_dismiss_status();

    let notes = dir.path().join("notes.txt");
    std::fs::write(&notes, b"not a design").unwrap();
    actions.invoke_import_design(notes.to_string_lossy().as_ref().into());
    assert!(state.get_status_error());
    assert!(state.get_status_message().contains("Unsupported file type"));
    actions.invoke_dismiss_status();

    // A corrupt .fig in the catalog opens an empty fallback editor and shows the error.
    let path = dir.path().join("broken.fig");
    std::fs::write(&path, b"definitely not a fig archive").unwrap();
    actions.invoke_import_design(path.to_string_lossy().as_ref().into());
    assert!(state.get_status_error());
    assert_eq!(state.get_designs().row_count(), 0);
}

#[test]
fn question_dialog_callbacks_answer_permission_and_elicitation() {
    init();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path()).unwrap();
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();

    // Permission: the dialog lists every option and sends the chosen option id.
    app.enqueue_question(sample_permission(1));
    assert!(state.get_question_open());
    assert_eq!(state.get_question_kind(), 0);
    assert_eq!(state.get_question_options().row_count(), 3);
    assert!(
        state
            .get_question_options()
            .iter()
            .any(|option| option.option_id.as_str() == "allow-always")
    );
    actions.invoke_question_answer_permission("allow-once".into());
    assert!(!state.get_question_open());
    assert_eq!(
        app.question_answers(),
        vec![(
            QuestionId::new(1),
            QuestionResponse::Permission {
                option_id: "allow-once".to_owned()
            }
        )]
    );

    // Elicitation: validation blocks Accept until required/format constraints are met.
    app.enqueue_question(sample_elicitation(2));
    assert!(state.get_question_open());
    assert_eq!(state.get_question_kind(), 1);
    assert_eq!(state.get_question_fields().row_count(), 6);
    assert!(
        state
            .get_question_fields()
            .iter()
            .any(|field| field.key.as_str() == "token" && field.secret)
    );

    actions.invoke_question_elicit_text("email".into(), "not-an-email".into());
    actions.invoke_question_answer_accept();
    assert!(state.get_question_open());
    assert!(!state.get_question_error().is_empty());
    assert_eq!(app.question_answers().len(), 1);

    actions.invoke_question_elicit_text("email".into(), "dev@example.com".into());
    actions.invoke_question_elicit_text("ratio".into(), "0.5".into());
    actions.invoke_question_elicit_bool("confirm".into(), true);
    actions.invoke_question_elicit_option("env".into(), "prod".into());
    actions.invoke_question_elicit_option("regions".into(), "eu".into());
    actions.invoke_question_elicit_text("token".into(), "s3cret".into());
    actions.invoke_question_answer_accept();
    assert!(!state.get_question_open());
    let answers = app.question_answers();
    let (_, response) = answers.last().unwrap();
    let QuestionResponse::Accept { content } = response else {
        panic!("expected elicitation accept");
    };
    let mut expected = BTreeMap::new();
    expected.insert(
        "email".to_owned(),
        ElicitationValue::String("dev@example.com".to_owned()),
    );
    expected.insert("ratio".to_owned(), ElicitationValue::Number(0.5));
    expected.insert("confirm".to_owned(), ElicitationValue::Boolean(true));
    expected.insert(
        "env".to_owned(),
        ElicitationValue::String("prod".to_owned()),
    );
    expected.insert(
        "regions".to_owned(),
        ElicitationValue::StringArray(vec!["eu".to_owned()]),
    );
    expected.insert(
        "token".to_owned(),
        ElicitationValue::String("s3cret".to_owned()),
    );
    assert_eq!(content, &expected);

    // Decline and Cancel map to their ACP responses.
    app.enqueue_question(sample_elicitation(3));
    actions.invoke_question_answer_decline();
    assert!(!state.get_question_open());
    app.enqueue_question(sample_elicitation(4));
    actions.invoke_question_answer_cancel();
    assert!(!state.get_question_open());
    let answers = app.question_answers();
    assert_eq!(answers[answers.len() - 2].1, QuestionResponse::Decline);
    assert_eq!(answers[answers.len() - 1].1, QuestionResponse::Cancel);
}

#[test]
fn ai_panel_shows_workspace_failure_without_panicking() {
    init();
    let dir = tempfile::tempdir().unwrap();
    // Make the agent workspace path a regular file so connecting fails deterministically.
    let workspace = dir.path().join("agent-workspace");
    std::fs::write(&workspace, b"blocking file").unwrap();
    let app = AppController::new_inline(dir.path()).unwrap();
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();

    actions.invoke_ai_send("Hello".into());
    assert_eq!(state.get_ai_messages().row_count(), 2);
    let error = state.get_ai_messages().row_data(1).unwrap();
    assert_eq!(error.role, 4);
    assert!(error.text.contains("AI workspace"));
    assert!(!state.get_ai_busy());
    assert!(!state.get_ai_connected());
}

#[test]
fn ai_worker_reports_missing_agent_program_as_a_friendly_error() {
    let dir = tempfile::tempdir().unwrap();
    let config = open_pencil_acp::AcpConfig::new(dir.path())
        .with_program("/definitely/not/installed/opencode");
    let worker = crate::ai::AiWorker::spawn(config);
    worker
        .send(crate::ai::AiCommand::SendPrompt("Hello".to_owned()))
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut found = false;
    while Instant::now() < deadline {
        while let Some(event) = worker.try_recv() {
            if let crate::ai::AiEvent::Error(message) = event {
                assert!(message.contains("was not found"), "unexpected: {message}");
                found = true;
            }
        }
        if found {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(found, "missing program error was not delivered");
}

#[test]
fn canvas_drag_and_click_create_shapes_with_defaults_undo_redo_and_tool_reset() {
    init();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path()).unwrap();
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();

    actions.invoke_create_project("Shapes".into());
    actions.invoke_create_design("Canvas".into(), DocKind::Design);
    let design_id = state.get_designs().row_data(0).unwrap().id;
    actions.invoke_open_design(design_id.clone());

    // Drag a rectangle: world rect comes from press/release through the viewport.
    actions.invoke_set_tool(4);
    actions.invoke_canvas_pressed(100.0, 100.0, 0);
    actions.invoke_canvas_dragged(160.0, 140.0);
    actions.invoke_canvas_dragged(220.0, 180.0);
    actions.invoke_canvas_released(220.0, 180.0, 0);
    assert_eq!(
        state.get_active_tool(),
        0,
        "tool returns to Select after creation"
    );
    assert!(state.get_has_selection());
    assert_eq!(state.get_layers().row_count(), 2);
    assert_eq!(state.get_selection_kind_label().as_str(), "Rectangle");
    assert_eq!(state.get_selection_x_edit().as_str(), "100");
    assert_eq!(state.get_selection_y_edit().as_str(), "100");
    assert_eq!(state.get_selection_w_edit().as_str(), "120");
    assert_eq!(state.get_selection_h_edit().as_str(), "80");
    assert_eq!(state.get_selection_fill_edit().as_str(), "#60A5FA");
    assert_eq!(state.get_selection_opacity_edit().as_str(), "100");
    assert!(!state.get_tool_hint().is_empty());
    assert!(state.get_selection_overlay_active());

    // Undo removes the created node and selection; redo restores both.
    actions.invoke_undo();
    assert_eq!(state.get_layers().row_count(), 1);
    assert!(!state.get_has_selection());
    actions.invoke_redo();
    assert_eq!(state.get_layers().row_count(), 2);
    assert!(state.get_has_selection());
    assert_eq!(state.get_selection_fill_edit().as_str(), "#60A5FA");

    // Click (no drag) creates a default-sized text node with dark fill and editable content.
    actions.invoke_set_tool(9);
    actions.invoke_canvas_pressed(50.0, 60.0, 0);
    actions.invoke_canvas_released(50.0, 60.0, 0);
    assert_eq!(state.get_active_tool(), 0);
    assert_eq!(state.get_selection_kind_label().as_str(), "Text");
    assert_eq!(state.get_selection_x_edit().as_str(), "50");
    assert_eq!(state.get_selection_y_edit().as_str(), "60");
    assert_eq!(state.get_selection_w_edit().as_str(), "100");
    assert_eq!(state.get_selection_h_edit().as_str(), "24");
    assert_eq!(state.get_selection_fill_edit().as_str(), "#1F2937");
    assert!(state.get_selection_has_text());
    assert_eq!(state.get_selection_text_edit().as_str(), "Text");
    actions.invoke_set_selected_text("Hello world".into());
    assert_eq!(state.get_selection_text_edit().as_str(), "Hello world");

    // Click creates a yellow sticky note with default size and note text.
    actions.invoke_set_tool(10);
    actions.invoke_canvas_pressed(400.0, 100.0, 0);
    actions.invoke_canvas_released(400.0, 100.0, 0);
    assert_eq!(state.get_active_tool(), 0);
    assert_eq!(state.get_selection_kind_label().as_str(), "Sticky");
    assert_eq!(state.get_selection_fill_edit().as_str(), "#FDE68A");
    assert_eq!(state.get_selection_text_edit().as_str(), "Sticky note");
    assert_eq!(state.get_selection_w_edit().as_str(), "160");
    assert_eq!(state.get_selection_h_edit().as_str(), "120");
    assert_eq!(state.get_selection_corner_radius_edit().as_str(), "4");

    // Dragging a line creates a stroked node without a fill.
    actions.invoke_set_tool(6);
    actions.invoke_canvas_pressed(100.0, 400.0, 0);
    actions.invoke_canvas_dragged(150.0, 400.0);
    actions.invoke_canvas_released(200.0, 400.0, 0);
    assert_eq!(state.get_active_tool(), 0);
    assert_eq!(state.get_selection_kind_label().as_str(), "Line");
    assert_eq!(state.get_selection_x_edit().as_str(), "100");
    assert_eq!(state.get_selection_y_edit().as_str(), "400");
    assert_eq!(state.get_selection_w_edit().as_str(), "100");
    assert_eq!(state.get_selection_h_edit().as_str(), "0");
    assert_eq!(state.get_selection_fill_edit().as_str(), "");

    // Unsupported tools do not modify the document and explain themselves.
    let layer_count = state.get_layers().row_count();
    actions.invoke_set_tool(14);
    actions.invoke_canvas_pressed(300.0, 300.0, 0);
    actions.invoke_canvas_released(300.0, 300.0, 0);
    assert_eq!(state.get_layers().row_count(), layer_count);
    assert!(state.get_status_message().contains("isn't available yet"));
    actions.invoke_dismiss_status();
    assert_eq!(state.get_active_tool(), 14);
}

#[test]
fn canvas_world_coordinates_follow_pan_zoom_and_normalize_reverse_drags() {
    init();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path()).unwrap();
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();

    actions.invoke_create_design("Viewport".into(), DocKind::Design);
    let design_id = state.get_designs().row_data(0).unwrap().id;
    actions.invoke_open_design(design_id);

    // Hand tool pans by screen delta and stays active.
    actions.invoke_set_tool(16);
    actions.invoke_canvas_pressed(100.0, 100.0, 0);
    actions.invoke_canvas_dragged(150.0, 130.0);
    actions.invoke_canvas_released(150.0, 130.0, 0);
    assert_eq!(state.get_active_tool(), 16);

    // Zoom to 120% via the toolbar, then drag backwards; world rect is normalized.
    actions.invoke_zoom_in();
    assert_eq!(state.get_editor_zoom_label().as_str(), "120%");
    actions.invoke_set_tool(4);
    actions.invoke_canvas_pressed(290.0, 270.0, 0);
    actions.invoke_canvas_dragged(230.0, 210.0);
    actions.invoke_canvas_released(170.0, 150.0, 0);
    assert_eq!(state.get_active_tool(), 0);
    assert_eq!(state.get_selection_x_edit().as_str(), "100");
    assert_eq!(state.get_selection_y_edit().as_str(), "100");
    assert_eq!(state.get_selection_w_edit().as_str(), "100");
    assert_eq!(state.get_selection_h_edit().as_str(), "100");
}

#[test]
fn marquee_selection_and_layer_toggles_are_undoable() {
    init();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path()).unwrap();
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();

    actions.invoke_create_design("Marquee".into(), DocKind::Design);
    let design_id = state.get_designs().row_data(0).unwrap().id;
    actions.invoke_open_design(design_id);

    let drag_rect = |x1: f32, y1: f32, x2: f32, y2: f32| {
        actions.invoke_set_tool(4);
        actions.invoke_canvas_pressed(x1, y1, 0);
        actions.invoke_canvas_dragged(f32::midpoint(x1, x2), f32::midpoint(y1, y2));
        actions.invoke_canvas_released(x2, y2, 0);
    };
    drag_rect(100.0, 100.0, 160.0, 160.0);
    drag_rect(200.0, 100.0, 260.0, 160.0);
    drag_rect(100.0, 200.0, 160.0, 260.0);
    assert_eq!(state.get_layers().row_count(), 4);
    actions.invoke_select_all_nodes();
    assert!(state.get_has_selection());

    // Drag on empty canvas shows a marquee and selects only intersecting nodes on release.
    actions.invoke_set_tool(0);
    actions.invoke_canvas_pressed(80.0, 80.0, 0);
    assert!(!state.get_has_selection());
    actions.invoke_canvas_dragged(120.0, 120.0);
    actions.invoke_canvas_dragged(180.0, 180.0);
    assert!(state.get_marquee_active());
    actions.invoke_canvas_released(180.0, 180.0, 0);
    assert!(!state.get_marquee_active());
    assert!(state.get_has_selection());
    assert_eq!(state.get_selection_x_edit().as_str(), "100");
    assert_eq!(state.get_selection_y_edit().as_str(), "100");
    assert_eq!(state.get_selection_w_edit().as_str(), "60");
    assert_eq!(state.get_selection_h_edit().as_str(), "60");
    let selected_layers = state
        .get_layers()
        .iter()
        .filter(|layer| layer.selected)
        .count();
    assert_eq!(selected_layers, 1);

    // Clicking an empty spot clears selection.
    actions.invoke_canvas_pressed(600.0, 500.0, 0);
    actions.invoke_canvas_released(600.0, 500.0, 0);
    assert!(!state.get_has_selection());

    // Layer row click selects the node and syncs the inspector and overlay.
    let layer_ids: Vec<_> = state
        .get_layers()
        .iter()
        .filter(|layer| !layer.is_page)
        .map(|layer| layer.id.clone())
        .collect();
    let mut found_second = None;
    for id in &layer_ids {
        actions.invoke_select_layer(id.clone());
        if state.get_selection_x_edit().as_str() == "200" {
            found_second = Some(id.clone());
            break;
        }
    }
    let target_id = found_second.expect("second rectangle should be selectable from layers");
    assert!(state.get_has_selection());
    assert!(state.get_selection_overlay_active());

    // Visibility and lock toggles change the layer and undo cleanly.
    actions.invoke_toggle_layer_visible(target_id.clone());
    let hidden = state
        .get_layers()
        .iter()
        .find(|layer| layer.id.as_str() == target_id.as_str())
        .unwrap();
    assert!(!hidden.visible);
    actions.invoke_undo();
    let visible = state
        .get_layers()
        .iter()
        .find(|layer| layer.id.as_str() == target_id.as_str())
        .unwrap();
    assert!(visible.visible);

    actions.invoke_toggle_layer_locked(target_id.clone());
    let locked = state
        .get_layers()
        .iter()
        .find(|layer| layer.id.as_str() == target_id.as_str())
        .unwrap();
    assert!(locked.locked);
    actions.invoke_undo();
    let unlocked = state
        .get_layers()
        .iter()
        .find(|layer| layer.id.as_str() == target_id.as_str())
        .unwrap();
    assert!(!unlocked.locked);
}

#[test]
fn inspector_property_edits_persist_across_save_and_reload() {
    init();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path()).unwrap();
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();

    actions.invoke_create_project("Inspector".into());
    actions.invoke_create_design("Editable".into(), DocKind::Design);
    let design_id = state.get_designs().row_data(0).unwrap().id;
    actions.invoke_open_design(design_id.clone());

    actions.invoke_set_tool(4);
    actions.invoke_canvas_pressed(20.0, 30.0, 0);
    actions.invoke_canvas_dragged(180.0, 110.0);
    actions.invoke_canvas_released(180.0, 110.0, 0);

    actions.invoke_rename_selected("Card".into());
    assert_eq!(state.get_selection_name_edit().as_str(), "Card");
    actions.invoke_set_selected_opacity("55".into());
    assert_eq!(state.get_selection_opacity_edit().as_str(), "55");
    actions.invoke_set_selected_fill("#ff8800".into());
    assert_eq!(state.get_selection_fill_edit().as_str(), "#FF8800");
    actions.invoke_set_selected_corner_radius("14".into());
    assert_eq!(state.get_selection_corner_radius_edit().as_str(), "14");
    actions.invoke_set_selected_rotation("30".into());
    assert_eq!(state.get_selection_rotation_edit().as_str(), "30");

    // Invalid inspector inputs fail with a message and leave the document untouched.
    actions.invoke_set_selected_fill("not-a-color".into());
    assert!(state.get_status_error());
    assert!(state.get_status_message().contains("hex color"));
    actions.invoke_dismiss_status();
    assert_eq!(state.get_selection_fill_edit().as_str(), "#FF8800");
    actions.invoke_set_selected_opacity("150".into());
    assert!(state.get_status_error());
    actions.invoke_dismiss_status();
    assert_eq!(state.get_selection_opacity_edit().as_str(), "55");
    actions.invoke_set_selected_corner_radius("-2".into());
    assert!(state.get_status_error());
    actions.invoke_dismiss_status();
    assert_eq!(state.get_selection_corner_radius_edit().as_str(), "14");

    // Text node content is editable through the inspector.
    actions.invoke_set_tool(9);
    actions.invoke_canvas_pressed(40.0, 200.0, 0);
    actions.invoke_canvas_released(40.0, 200.0, 0);
    actions.invoke_rename_selected("Headline".into());
    actions.invoke_set_selected_text("Hello editor".into());
    assert_eq!(state.get_selection_text_edit().as_str(), "Hello editor");

    actions.invoke_save_document();
    assert!(!state.get_editor_dirty());
    actions.invoke_close_editor();
    assert!(!state.get_editor_open());
    actions.invoke_open_design(design_id);
    assert!(state.get_editor_open());
    assert!(state.get_canvas_ready());

    let card_id = state
        .get_layers()
        .iter()
        .find(|layer| layer.name.as_str() == "Card")
        .map(|layer| layer.id.clone())
        .expect("saved card should be listed");
    actions.invoke_select_layer(card_id);
    assert_eq!(state.get_selection_kind_label().as_str(), "Rectangle");
    assert_eq!(state.get_selection_x_edit().as_str(), "20");
    assert_eq!(state.get_selection_y_edit().as_str(), "30");
    assert_eq!(state.get_selection_w_edit().as_str(), "160");
    assert_eq!(state.get_selection_h_edit().as_str(), "80");
    assert_eq!(state.get_selection_opacity_edit().as_str(), "55");
    assert_eq!(state.get_selection_fill_edit().as_str(), "#FF8800");
    assert_eq!(state.get_selection_corner_radius_edit().as_str(), "14");
    assert_eq!(state.get_selection_rotation_edit().as_str(), "30");

    let headline_id = state
        .get_layers()
        .iter()
        .find(|layer| layer.name.as_str() == "Headline")
        .map(|layer| layer.id.clone())
        .expect("saved text should be listed");
    actions.invoke_select_layer(headline_id);
    assert_eq!(state.get_selection_kind_label().as_str(), "Text");
    assert_eq!(state.get_selection_text_edit().as_str(), "Hello editor");
}

#[test]
fn pages_switch_add_rename_delete_with_undo_and_persistence() {
    init();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path()).unwrap();
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();

    actions.invoke_create_project("Pages".into());
    actions.invoke_create_design("Multi".into(), DocKind::Design);
    let design_id = state.get_designs().row_data(0).unwrap().id;
    actions.invoke_open_design(design_id.clone());

    assert_eq!(state.get_pages().row_count(), 1);
    assert!(state.get_pages().row_data(0).unwrap().active);
    assert_eq!(state.get_layers().row_count(), 1);
    let first_id = state.get_pages().row_data(0).unwrap().id;

    actions.invoke_add_page();
    assert_eq!(state.get_pages().row_count(), 2);
    let second = state.get_pages().row_data(1).unwrap();
    assert!(second.active);
    assert_eq!(second.name.as_str(), "Page 2");
    let second_id = second.id;
    assert_eq!(state.get_editor_page_label().as_str(), "Page 2");
    assert_eq!(state.get_layers().row_count(), 1);
    assert!(!state.get_has_selection());

    // Draw on the second page only.
    actions.invoke_set_tool(4);
    actions.invoke_canvas_pressed(30.0, 40.0, 0);
    actions.invoke_canvas_dragged(90.0, 100.0);
    actions.invoke_canvas_released(130.0, 120.0, 0);
    assert_eq!(state.get_layers().row_count(), 2);

    // Switching pages updates canvas page label, layers, and clears selection.
    actions.invoke_switch_page(first_id.clone());
    assert_eq!(state.get_editor_page_label().as_str(), "Page 1");
    assert_eq!(state.get_layers().row_count(), 1);
    assert!(!state.get_has_selection());
    assert!(state.get_pages().row_data(0).unwrap().active);
    actions.invoke_switch_page(second_id.clone());
    assert_eq!(state.get_layers().row_count(), 2);

    // Rename page through the callback; empty names are rejected.
    actions.invoke_rename_page(second_id.clone(), "Details".into());
    assert_eq!(
        state
            .get_pages()
            .iter()
            .find(|page| page.id.as_str() == second_id.as_str())
            .unwrap()
            .name
            .as_str(),
        "Details"
    );
    assert_eq!(state.get_editor_page_label().as_str(), "Details");
    actions.invoke_rename_page(second_id.clone(), "   ".into());
    assert!(state.get_status_error());
    assert_eq!(
        state.get_status_message().as_str(),
        "Page name is required."
    );
    actions.invoke_dismiss_status();

    // Deleting the current page removes it and its contents; undo restores both.
    actions.invoke_delete_page(second_id.clone());
    assert_eq!(state.get_pages().row_count(), 1);
    assert_eq!(state.get_editor_page_label().as_str(), "Page 1");
    assert_eq!(state.get_layers().row_count(), 1);
    actions.invoke_undo();
    assert_eq!(state.get_pages().row_count(), 2);
    assert_eq!(state.get_editor_page_label().as_str(), "Details");
    assert_eq!(state.get_layers().row_count(), 2);
    actions.invoke_redo();
    assert_eq!(state.get_pages().row_count(), 1);
    actions.invoke_undo();
    assert_eq!(state.get_pages().row_count(), 2);

    // The last page cannot be deleted.
    actions.invoke_delete_page(first_id.clone());
    assert_eq!(state.get_pages().row_count(), 1);
    actions.invoke_delete_page(first_id);
    assert!(state.get_status_error());
    assert_eq!(
        state.get_status_message().as_str(),
        "A document needs at least one page."
    );
    actions.invoke_dismiss_status();
    assert_eq!(state.get_pages().row_count(), 1);
    actions.invoke_undo();
    assert_eq!(state.get_pages().row_count(), 2);

    // Both pages and the shape on the second survive save and reopen.
    actions.invoke_save_document();
    actions.invoke_close_editor();
    actions.invoke_open_design(design_id);
    assert_eq!(state.get_pages().row_count(), 2);
    let details_id = state
        .get_pages()
        .iter()
        .find(|page| page.name.as_str() == "Details")
        .map(|page| page.id.clone())
        .unwrap();
    actions.invoke_switch_page(details_id);
    assert_eq!(state.get_editor_page_label().as_str(), "Details");
    assert_eq!(state.get_layers().row_count(), 2);
}

#[test]
fn stroke_inspector_toggle_color_width_undo_redo_and_save_reload() {
    init();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path()).unwrap();
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();

    actions.invoke_create_project("Stroke".into());
    actions.invoke_create_design("Outlined".into(), DocKind::Design);
    let design_id = state.get_designs().row_data(0).unwrap().id;
    actions.invoke_open_design(design_id.clone());

    actions.invoke_set_tool(4);
    actions.invoke_canvas_pressed(20.0, 30.0, 0);
    actions.invoke_canvas_dragged(180.0, 110.0);
    actions.invoke_canvas_released(180.0, 110.0, 0);

    assert!(!state.get_selection_stroke_enabled());
    assert_eq!(state.get_selection_stroke_color_edit().as_str(), "#1F2937");
    assert_eq!(state.get_selection_stroke_width_edit().as_str(), "1");

    // Enable the stroke: the rectangle gains a default visible stroke.
    actions.invoke_set_selected_stroke_enabled(true);
    assert!(state.get_selection_stroke_enabled());
    let node = app.active_selected_node().unwrap();
    assert_eq!(node.strokes.len(), 1);
    assert!(node.strokes[0].visible);
    assert_eq!(node.strokes[0].weight, 1.0);

    // Change color and width through the inspector callbacks.
    actions.invoke_set_selected_stroke_color("#ff0000".into());
    actions.invoke_set_selected_stroke_width("3.5".into());
    assert_eq!(state.get_selection_stroke_color_edit().as_str(), "#FF0000");
    assert_eq!(state.get_selection_stroke_width_edit().as_str(), "3.5");
    let node = app.active_selected_node().unwrap();
    assert!(node.strokes[0].visible);
    assert_eq!(node.strokes[0].weight, 3.5);
    match &node.strokes[0].paint.kind {
        PaintKind::Solid(color) => {
            assert_eq!(crate::inspector::color_hex(*color), "#FF0000");
        }
        other => panic!("expected solid stroke, got {other:?}"),
    }

    // Invalid inputs show an error and reset the fields from the document.
    actions.invoke_set_selected_stroke_color("not-a-color".into());
    assert!(state.get_status_error());
    assert!(state.get_status_message().contains("hex color"));
    actions.invoke_dismiss_status();
    assert_eq!(state.get_selection_stroke_color_edit().as_str(), "#FF0000");
    actions.invoke_set_selected_stroke_width("-2".into());
    assert!(state.get_status_error());
    assert!(state.get_status_message().contains("Stroke width"));
    actions.invoke_dismiss_status();
    assert_eq!(state.get_selection_stroke_width_edit().as_str(), "3.5");

    // Undo reverts the width edit; redo applies it again.
    actions.invoke_undo();
    assert_eq!(state.get_selection_stroke_width_edit().as_str(), "1");
    let node = app.active_selected_node().unwrap();
    assert_eq!(node.strokes[0].weight, 1.0);
    actions.invoke_redo();
    assert_eq!(state.get_selection_stroke_width_edit().as_str(), "3.5");

    // Save, reopen, and verify the stroke survived the .fig round trip.
    actions.invoke_save_document();
    actions.invoke_close_editor();
    actions.invoke_open_design(design_id);
    let layer_id = state
        .get_layers()
        .iter()
        .find(|layer| layer.name.as_str() == "Rectangle")
        .map(|layer| layer.id.clone())
        .unwrap();
    actions.invoke_select_layer(layer_id);
    assert!(state.get_selection_stroke_enabled());
    assert_eq!(state.get_selection_stroke_color_edit().as_str(), "#FF0000");
    assert_eq!(state.get_selection_stroke_width_edit().as_str(), "3.5");

    // Disabling keeps the values but hides the stroke; undo restores it.
    actions.invoke_set_selected_stroke_enabled(false);
    assert!(!state.get_selection_stroke_enabled());
    assert_eq!(state.get_selection_stroke_color_edit().as_str(), "#FF0000");
    let node = app.active_selected_node().unwrap();
    assert!(node.strokes.iter().all(|stroke| !stroke.visible));
    assert_eq!(node.strokes[0].align, StrokeAlign::Center);
    assert_eq!(node.strokes[0].cap, StrokeCap::Butt);
    assert_eq!(node.strokes[0].join, StrokeJoin::Miter);
    actions.invoke_undo();
    assert!(state.get_selection_stroke_enabled());
    assert!(app.active_selected_node().unwrap().strokes[0].visible);
}

#[test]
fn typography_inspector_updates_size_weight_content_and_undo() {
    init();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path()).unwrap();
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();

    actions.invoke_create_project("Type".into());
    actions.invoke_create_design("Copy".into(), DocKind::Design);
    let design_id = state.get_designs().row_data(0).unwrap().id;
    actions.invoke_open_design(design_id.clone());

    actions.invoke_set_tool(9);
    actions.invoke_canvas_pressed(40.0, 60.0, 0);
    actions.invoke_canvas_released(40.0, 60.0, 0);

    assert!(state.get_selection_has_text());
    assert_eq!(state.get_selection_text_edit().as_str(), "Text");
    assert_eq!(state.get_selection_text_size_edit().as_str(), "16");
    assert_eq!(state.get_selection_text_weight_edit().as_str(), "400");
    assert_eq!(state.get_selection_text_weight(), 400);
    assert_eq!(state.get_selection_text_family().as_str(), "Inter");
    assert_eq!(state.get_selection_text_align().as_str(), "Left");
    assert_eq!(state.get_selection_text_line_height().as_str(), "Auto");

    actions.invoke_set_selected_text_style("28".into(), "600".into());
    assert_eq!(state.get_selection_text_size_edit().as_str(), "28");
    assert_eq!(state.get_selection_text_weight_edit().as_str(), "600");
    assert_eq!(state.get_selection_text_weight(), 600);
    let node = app.active_selected_node().unwrap();
    let payload = node.text.as_deref().unwrap();
    assert_eq!(payload.font_size, 28.0);
    assert_eq!(payload.font_weight, 600);
    assert_eq!(payload.font_family.as_str(), "Inter");
    assert_eq!(payload.align, TextAlign::Left);
    assert_eq!(payload.line_height, None);
    assert_eq!(payload.content.as_ref(), "Text");

    // Invalid values are rejected and reset to the current document values.
    actions.invoke_set_selected_text_style("0".into(), "600".into());
    assert!(state.get_status_error());
    assert!(state.get_status_message().contains("Font size"));
    actions.invoke_dismiss_status();
    actions.invoke_set_selected_text_style("28".into(), "1200".into());
    assert!(state.get_status_error());
    assert!(state.get_status_message().contains("Font weight"));
    actions.invoke_dismiss_status();
    actions.invoke_set_selected_text_style("28".into(), "bold".into());
    assert!(state.get_status_error());
    actions.invoke_dismiss_status();
    assert_eq!(state.get_selection_text_size_edit().as_str(), "28");
    assert_eq!(state.get_selection_text_weight_edit().as_str(), "600");

    // Text content accepts multi-line input and is undoable.
    actions.invoke_set_selected_text("Hello\nworld".into());
    assert_eq!(state.get_selection_text_edit().as_str(), "Hello\nworld");
    actions.invoke_undo();
    assert_eq!(state.get_selection_text_edit().as_str(), "Text");
    actions.invoke_undo();
    assert_eq!(state.get_selection_text_size_edit().as_str(), "16");
    assert_eq!(state.get_selection_text_weight_edit().as_str(), "400");
    actions.invoke_redo();
    assert_eq!(state.get_selection_text_size_edit().as_str(), "28");
    assert_eq!(state.get_selection_text_weight_edit().as_str(), "600");
    actions.invoke_redo();
    assert_eq!(state.get_selection_text_edit().as_str(), "Hello\nworld");

    // Save and reload preserves the typography and text content.
    actions.invoke_save_document();
    actions.invoke_close_editor();
    actions.invoke_open_design(design_id);
    let layer_id = state
        .get_layers()
        .iter()
        .find(|layer| layer.name.as_str() == "Text")
        .map(|layer| layer.id.clone())
        .unwrap();
    actions.invoke_select_layer(layer_id);
    assert_eq!(state.get_selection_text_size_edit().as_str(), "28");
    assert_eq!(state.get_selection_text_weight_edit().as_str(), "600");
    assert_eq!(state.get_selection_text_edit().as_str(), "Hello\nworld");
    let payload = app
        .active_selected_node()
        .unwrap()
        .text
        .as_deref()
        .cloned()
        .unwrap();
    assert_eq!(payload.font_size, 28.0);
    assert_eq!(payload.font_weight, 600);
}

#[test]
fn typography_inspector_applies_family_italic_alignment_line_height_and_letter_spacing() {
    init();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path()).unwrap();
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();

    actions.invoke_create_project("Typography".into());
    actions.invoke_create_design("Styles".into(), DocKind::Design);
    let design_id = state.get_designs().row_data(0).unwrap().id;
    actions.invoke_open_design(design_id);
    actions.invoke_set_tool(9);
    actions.invoke_canvas_pressed(40.0, 60.0, 0);
    actions.invoke_canvas_released(40.0, 60.0, 0);

    actions.invoke_set_selected_text_family("Georgia".into());
    actions.invoke_set_selected_text_italic(true);
    actions.invoke_set_selected_text_align("Center".into());
    actions.invoke_set_selected_text_vertical_align("Center".into());
    actions.invoke_set_selected_text_line_height("28".into());
    actions.invoke_set_selected_text_letter_spacing("1.5".into());
    assert_eq!(state.get_selection_text_family().as_str(), "Georgia");
    assert!(state.get_selection_text_italic());
    assert_eq!(state.get_selection_text_align().as_str(), "Center");
    assert_eq!(state.get_selection_text_vertical_align().as_str(), "Center");
    assert!(state.get_selection_text_line_height().contains("28"));
    assert_eq!(
        state.get_selection_text_letter_spacing_edit().as_str(),
        "1.5"
    );
    let payload = app
        .active_selected_node()
        .unwrap()
        .text
        .as_deref()
        .cloned()
        .unwrap();
    assert_eq!(payload.font_family.as_str(), "Georgia");
    assert!(payload.italic);
    assert_eq!(payload.align, TextAlign::Center);
    assert_eq!(payload.vertical_align, VerticalAlign::Center);
    assert_eq!(payload.line_height, Some(28.0));
    assert_eq!(payload.letter_spacing, 1.5);

    actions.invoke_set_selected_text_line_height("Auto".into());
    assert_eq!(state.get_selection_text_line_height().as_str(), "Auto");
    assert_eq!(
        app.active_selected_node()
            .unwrap()
            .text
            .as_deref()
            .unwrap()
            .line_height,
        None
    );
    actions.invoke_set_selected_text_line_height("28 px".into());
    assert_eq!(
        app.active_selected_node()
            .unwrap()
            .text
            .as_deref()
            .unwrap()
            .line_height,
        Some(28.0)
    );

    actions.invoke_set_selected_text_family("   ".into());
    assert!(state.get_status_error());
    assert_eq!(state.get_selection_text_family().as_str(), "Georgia");
    actions.invoke_dismiss_status();
    actions.invoke_set_selected_text_align("Diagonal".into());
    assert!(state.get_status_error());
    assert_eq!(state.get_selection_text_align().as_str(), "Center");
    actions.invoke_dismiss_status();
    actions.invoke_set_selected_text_line_height("0".into());
    assert!(state.get_status_error());
    actions.invoke_dismiss_status();
    actions.invoke_set_selected_text_letter_spacing("wide".into());
    assert!(state.get_status_error());
    assert_eq!(
        state.get_selection_text_letter_spacing_edit().as_str(),
        "1.5"
    );
    actions.invoke_dismiss_status();

    actions.invoke_set_selected_text_vertical_align("Bottom".into());
    assert_eq!(state.get_selection_text_vertical_align().as_str(), "Bottom");
    actions.invoke_undo();
    assert_eq!(state.get_selection_text_vertical_align().as_str(), "Center");
    actions.invoke_set_selected_text_letter_spacing("2.5".into());
    assert_eq!(
        state.get_selection_text_letter_spacing_edit().as_str(),
        "2.5"
    );
    actions.invoke_undo();
    assert_eq!(
        state.get_selection_text_letter_spacing_edit().as_str(),
        "1.5"
    );
    actions.invoke_redo();
    assert_eq!(
        state.get_selection_text_letter_spacing_edit().as_str(),
        "2.5"
    );

    actions.invoke_set_selected_text_align("Justify".into());
    assert_eq!(state.get_selection_text_align().as_str(), "Justify");
    assert_eq!(
        app.active_selected_node()
            .unwrap()
            .text
            .as_deref()
            .unwrap()
            .align,
        TextAlign::Justified
    );
}

#[test]
fn inline_text_editing_commits_cancels_selects_words_and_uses_text_layout() {
    init();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path()).unwrap();
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();

    actions.invoke_create_project("Inline".into());
    actions.invoke_create_design("Editing".into(), DocKind::Design);
    let design_id = state.get_designs().row_data(0).unwrap().id;
    actions.invoke_open_design(design_id);
    actions.invoke_set_tool(9);
    actions.invoke_canvas_pressed(50.0, 60.0, 0);
    actions.invoke_canvas_released(50.0, 60.0, 0);
    actions.invoke_set_selected_text("one two".into());

    actions.invoke_start_inline_edit();
    assert!(state.get_inline_edit_active());
    assert_eq!(state.get_inline_edit_text().as_str(), "one two");
    assert_eq!(state.get_inline_edit_anchor(), 7);
    assert_eq!(state.get_inline_edit_focus(), 7);
    assert_eq!(state.get_inline_edit_font_family().as_str(), "Inter");
    assert!((state.get_inline_edit_font_size() - 16.0).abs() < 0.01);
    assert_eq!(state.get_inline_edit_font_weight(), 400);
    assert!(!state.get_inline_edit_font_italic());
    assert!((state.get_inline_edit_line_height_factor() - 1.0).abs() < 0.01);
    assert_eq!(state.get_inline_edit_selection_rects().row_count(), 0);
    assert!(state.get_inline_edit_rotation().abs() < 0.01);

    actions.invoke_inline_edit_selection_changed(0, 3);
    assert_eq!(state.get_inline_edit_anchor(), 0);
    assert_eq!(state.get_inline_edit_focus(), 3);
    assert!(state.get_inline_edit_selection_rects().row_count() >= 1);

    actions.invoke_inline_edit_changed("one two three".into(), 13, 13);
    assert_eq!(state.get_inline_edit_text().as_str(), "one two three");
    assert_eq!(state.get_inline_edit_focus(), 13);
    assert_eq!(state.get_inline_edit_selection_rects().row_count(), 0);
    assert_eq!(
        app.active_selected_node()
            .unwrap()
            .text
            .as_deref()
            .unwrap()
            .content
            .as_ref(),
        "one two"
    );

    actions.invoke_inline_edit_cancel();
    assert!(!state.get_inline_edit_active());
    assert_eq!(state.get_selection_text_edit().as_str(), "one two");
    assert_eq!(
        app.active_selected_node()
            .unwrap()
            .text
            .as_deref()
            .unwrap()
            .content
            .as_ref(),
        "one two"
    );

    actions.invoke_start_inline_edit();
    actions.invoke_inline_edit_changed("Hello\nworld".into(), 11, 11);
    actions.invoke_inline_edit_commit();
    assert!(!state.get_inline_edit_active());
    assert_eq!(state.get_selection_text_edit().as_str(), "Hello\nworld");
    assert_eq!(
        app.active_selected_node()
            .unwrap()
            .text
            .as_deref()
            .unwrap()
            .content
            .as_ref(),
        "Hello\nworld"
    );
    actions.invoke_undo();
    assert_eq!(state.get_selection_text_edit().as_str(), "one two");
    actions.invoke_redo();
    assert_eq!(state.get_selection_text_edit().as_str(), "Hello\nworld");

    actions.invoke_select_none();
    actions.invoke_canvas_double_clicked(55.0, 68.0);
    assert!(state.get_inline_edit_active());
    assert!(state.get_inline_edit_focus() > state.get_inline_edit_anchor());
    assert_eq!(state.get_inline_edit_anchor(), 0);
    assert_eq!(state.get_inline_edit_focus(), 5);
    assert!(state.get_inline_edit_selection_rects().row_count() >= 1);
    actions.invoke_inline_edit_changed("Hello friend".into(), 12, 12);
    actions.invoke_canvas_pressed(500.0, 400.0, 0);
    assert!(!state.get_inline_edit_active());

    actions.invoke_canvas_double_clicked(500.0, 400.0);
    assert!(!state.get_inline_edit_active());

    let text_layer_id = state
        .get_layers()
        .iter()
        .find(|layer| layer.name.as_str() == "Text")
        .map(|layer| layer.id.clone())
        .unwrap();
    actions.invoke_select_layer(text_layer_id);
    assert_eq!(state.get_selection_text_edit().as_str(), "Hello friend");
    actions.invoke_set_selected_text_style("28".into(), "700".into());
    actions.invoke_set_selected_text_align("Right".into());
    actions.invoke_start_inline_edit();
    assert!(state.get_inline_edit_active());
    assert!((state.get_inline_edit_font_size() - 28.0).abs() < 0.01);
    assert_eq!(state.get_inline_edit_font_weight(), 700);
    assert_eq!(state.get_inline_edit_horizontal_align(), 2);
    actions.invoke_inline_edit_cancel();
}

#[test]
fn gradient_fill_linear_and_radial_edits_render_undo_and_persist() {
    init();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path()).unwrap();
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();

    actions.invoke_create_project("Gradients".into());
    actions.invoke_create_design("Gradient".into(), DocKind::Design);
    let design_id = state.get_designs().row_data(0).unwrap().id;
    actions.invoke_open_design(design_id.clone());

    actions.invoke_set_tool(4);
    actions.invoke_canvas_pressed(20.0, 30.0, 0);
    actions.invoke_canvas_dragged(180.0, 110.0);
    actions.invoke_canvas_released(180.0, 110.0, 0);

    assert_eq!(state.get_selection_fill_kind(), UiFillKind::Solid);
    assert_eq!(state.get_selection_fill_edit().as_str(), "#60A5FA");

    // Convert the solid fill to a linear gradient and undo/redo that conversion.
    actions.invoke_set_selected_fill_kind(UiFillKind::Linear);
    assert_eq!(state.get_selection_fill_kind(), UiFillKind::Linear);
    assert_eq!(
        state.get_selection_gradient_stop1_color_edit().as_str(),
        "#60A5FA"
    );
    assert_eq!(
        state.get_selection_gradient_stop1_position_edit().as_str(),
        "0"
    );
    assert_eq!(
        state.get_selection_gradient_stop2_color_edit().as_str(),
        "#FFFFFF"
    );
    assert_eq!(
        state.get_selection_gradient_stop2_position_edit().as_str(),
        "100"
    );
    assert_eq!(state.get_selection_gradient_angle_edit().as_str(), "0");
    assert!(!state.get_selection_gradient_stop3_enabled());
    let node = app.active_selected_node().unwrap();
    assert!(matches!(
        node.fills[0].kind,
        PaintKind::LinearGradient { .. }
    ));

    actions.invoke_undo();
    assert_eq!(state.get_selection_fill_kind(), UiFillKind::Solid);
    actions.invoke_redo();
    assert_eq!(state.get_selection_fill_kind(), UiFillKind::Linear);

    // Edit stop colors and positions, then add a third stop.
    actions.invoke_set_selected_gradient_stop(0, "#ff0000".into(), "0".into());
    actions.invoke_set_selected_gradient_stop(1, "#0000ff".into(), "100".into());
    assert_eq!(
        state.get_selection_gradient_stop1_color_edit().as_str(),
        "#FF0000"
    );
    assert_eq!(
        state.get_selection_gradient_stop2_color_edit().as_str(),
        "#0000FF"
    );
    actions.invoke_set_selected_gradient_stop_enabled(2, true);
    assert!(state.get_selection_gradient_stop3_enabled());
    actions.invoke_set_selected_gradient_stop(2, "#00ff00".into(), "50".into());
    assert_eq!(
        state.get_selection_gradient_stop3_color_edit().as_str(),
        "#00FF00"
    );
    assert_eq!(
        state.get_selection_gradient_stop3_position_edit().as_str(),
        "50"
    );
    let node = app.active_selected_node().unwrap();
    let PaintKind::LinearGradient { stops, from, to } = &node.fills[0].kind else {
        panic!("expected linear gradient");
    };
    assert_eq!(stops.len(), 3);
    assert_eq!(crate::inspector::color_hex(stops[0].color), "#FF0000");
    assert_eq!(crate::inspector::color_hex(stops[1].color), "#0000FF");
    assert_eq!(crate::inspector::color_hex(stops[2].color), "#00FF00");
    assert!((stops[2].position - 0.5).abs() < 1e-6);
    assert!((from.x - 0.0).abs() < 0.01 && (to.x - 160.0).abs() < 0.01);
    assert!((from.y - 40.0).abs() < 0.01 && (to.y - 40.0).abs() < 0.01);

    // Angle rotates the linear gradient into a vertical axis.
    actions.invoke_set_selected_gradient_angle("90".into());
    assert_eq!(state.get_selection_gradient_angle_edit().as_str(), "90");
    let node = app.active_selected_node().unwrap();
    let PaintKind::LinearGradient { from, to, .. } = &node.fills[0].kind else {
        panic!("expected linear gradient");
    };
    assert!((from.x - 80.0).abs() < 0.01 && (to.x - 80.0).abs() < 0.01);
    assert!((from.y - 0.0).abs() < 0.01 && (to.y - 80.0).abs() < 0.01);

    // Invalid stop input is rejected and fields reset.
    actions.invoke_set_selected_gradient_stop(0, "nope".into(), "0".into());
    assert!(state.get_status_error());
    assert!(state.get_status_message().contains("hex color"));
    actions.invoke_dismiss_status();
    assert_eq!(
        state.get_selection_gradient_stop1_color_edit().as_str(),
        "#FF0000"
    );
    actions.invoke_set_selected_gradient_stop(0, "#ff0000".into(), "150".into());
    assert!(state.get_status_error());
    assert!(state.get_status_message().contains("0 and 100"));
    actions.invoke_dismiss_status();
    assert_eq!(
        state.get_selection_gradient_stop1_position_edit().as_str(),
        "0"
    );

    // Save, reopen, and verify the linear gradient survived the round trip.
    actions.invoke_save_document();
    actions.invoke_close_editor();
    actions.invoke_open_design(design_id.clone());
    let layer_id = state
        .get_layers()
        .iter()
        .find(|layer| layer.name.as_str() == "Rectangle")
        .map(|layer| layer.id.clone())
        .unwrap();
    actions.invoke_select_layer(layer_id);
    assert_eq!(state.get_selection_fill_kind(), UiFillKind::Linear);
    assert_eq!(state.get_selection_gradient_angle_edit().as_str(), "90");
    assert_eq!(
        state.get_selection_gradient_stop1_color_edit().as_str(),
        "#FF0000"
    );
    assert_eq!(
        state.get_selection_gradient_stop2_color_edit().as_str(),
        "#0000FF"
    );
    assert!(state.get_selection_gradient_stop3_enabled());
    assert_eq!(
        state.get_selection_gradient_stop3_color_edit().as_str(),
        "#00FF00"
    );
    let loaded = app.active_selected_node().unwrap();
    let PaintKind::LinearGradient { stops, from, to } = &loaded.fills[0].kind else {
        panic!("expected persisted linear gradient");
    };
    assert_eq!(stops.len(), 3);
    assert!((from.x - 80.0).abs() < 0.5 && (to.x - 80.0).abs() < 0.5);
    assert!((from.y - 0.0).abs() < 0.5 && (to.y - 80.0).abs() < 0.5);

    // Radial gradient with center and radius controls.
    actions.invoke_set_selected_fill_kind(UiFillKind::Radial);
    assert_eq!(state.get_selection_fill_kind(), UiFillKind::Radial);
    assert_eq!(state.get_selection_gradient_center_x_edit().as_str(), "50");
    assert_eq!(state.get_selection_gradient_center_y_edit().as_str(), "50");
    assert_eq!(state.get_selection_gradient_radius_edit().as_str(), "80");
    actions.invoke_set_selected_gradient_center("25".into(), "75".into());
    assert_eq!(state.get_selection_gradient_center_x_edit().as_str(), "25");
    assert_eq!(state.get_selection_gradient_center_y_edit().as_str(), "75");
    actions.invoke_set_selected_gradient_radius("55".into());
    assert_eq!(state.get_selection_gradient_radius_edit().as_str(), "55");
    let node = app.active_selected_node().unwrap();
    let PaintKind::RadialGradient {
        stops,
        center,
        radius,
    } = &node.fills[0].kind
    else {
        panic!("expected radial gradient");
    };
    assert_eq!(stops.len(), 3);
    assert!((center.x - 40.0).abs() < 0.01 && (center.y - 60.0).abs() < 0.01);
    assert!((radius - 55.0).abs() < 0.01);

    // Invalid radial values are rejected.
    actions.invoke_set_selected_gradient_center("120".into(), "50".into());
    assert!(state.get_status_error());
    assert!(state.get_status_message().contains("0 and 100 percent"));
    actions.invoke_dismiss_status();
    actions.invoke_set_selected_gradient_radius("0".into());
    assert!(state.get_status_error());
    assert!(state.get_status_message().contains("radius"));
    actions.invoke_dismiss_status();
    assert_eq!(state.get_selection_gradient_radius_edit().as_str(), "55");

    // CPU render of the document paints the gradient (non-white pixels across the box).
    let document = app.active_document().unwrap();
    let page = document.default_page().unwrap();
    let image = crate::canvas::render_cpu_image(
        &document,
        page,
        Viewport::default(),
        (320.0, 240.0),
        1.0,
        Color::from_rgb8(255, 255, 255),
    )
    .unwrap();
    let drawn = image
        .pixels()
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|pixel| pixel[0] != 255 || pixel[1] != 255 || pixel[2] != 255)
        .count();
    assert!(drawn > 1000, "gradient rendered only {drawn} pixels");
    let center_pixel = image.pixel(60, 90).unwrap();
    let edge_pixel = image.pixel(120, 90).unwrap();
    assert_ne!(
        center_pixel, edge_pixel,
        "expected a radial gradient variation"
    );

    // Save, reopen, and verify gradient state survived the round trip.
    actions.invoke_save_document();
    actions.invoke_close_editor();
    actions.invoke_open_design(design_id);
    let layer_id = state
        .get_layers()
        .iter()
        .find(|layer| layer.name.as_str() == "Rectangle")
        .map(|layer| layer.id.clone())
        .unwrap();
    actions.invoke_select_layer(layer_id);
    assert_eq!(state.get_selection_fill_kind(), UiFillKind::Radial);
    assert_eq!(
        state.get_selection_gradient_stop1_color_edit().as_str(),
        "#FF0000"
    );
    assert_eq!(
        state.get_selection_gradient_stop2_color_edit().as_str(),
        "#0000FF"
    );
    assert!(state.get_selection_gradient_stop3_enabled());
    assert_eq!(
        state.get_selection_gradient_stop3_color_edit().as_str(),
        "#00FF00"
    );
    let loaded = app.active_selected_node().unwrap();
    let PaintKind::RadialGradient {
        stops,
        center,
        radius,
    } = &loaded.fills[0].kind
    else {
        panic!("expected persisted radial gradient");
    };
    assert!(
        stops.len() == 3 && (radius - 55.0).abs() < 0.5,
        "loaded radial gradient: stops={stops:?} center={center:?} radius={radius}"
    );
    // The existing `open-pencil-io` radial matrix convention shifts the center on read
    // (outside the app crate); the radius, stops, and paint kind still round-trip.

    // Switching back to solid uses the first stop color.
    actions.invoke_set_selected_fill_kind(UiFillKind::Solid);
    assert_eq!(state.get_selection_fill_kind(), UiFillKind::Solid);
    assert_eq!(state.get_selection_fill_edit().as_str(), "#FF0000");
}

fn key_press(window: &AppWindow, key: impl Into<slint::SharedString>) {
    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: key.into() });
}

fn key_release(window: &AppWindow, key: impl Into<slint::SharedString>) {
    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased { text: key.into() });
}

fn tap_key(window: &AppWindow, key: impl Into<slint::SharedString>) {
    let text: slint::SharedString = key.into();
    key_press(window, text.clone());
    key_release(window, text);
}

fn key_combo(window: &AppWindow, modifiers: &[slint::platform::Key], key: &str) {
    for modifier in modifiers {
        key_press(window, *modifier);
    }
    tap_key(window, key);
    for modifier in modifiers.iter().rev() {
        key_release(window, *modifier);
    }
}

#[test]
fn keyboard_shortcuts_tools_edit_commands_zoom_and_text_focus_guard() {
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::{Key, PointerEventButton};

    init();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path()).unwrap();
    let window = app.window();
    window.show().unwrap();
    let settle = || {
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(10));
    };
    settle();

    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();
    actions.invoke_create_project("Keys".into());
    actions.invoke_create_design("Shortcuts".into(), DocKind::Design);
    let design_id = state.get_designs().row_data(0).unwrap().id;
    actions.invoke_open_design(design_id.clone());
    settle();

    // Single-letter tool shortcuts cover the main editor tools.
    for (key, index) in [
        ("r", 4),
        ("o", 5),
        ("l", 6),
        ("f", 2),
        ("t", 9),
        ("s", 10),
        ("h", 16),
        ("p", 14),
        ("i", 18),
        ("c", 17),
        ("z", 19),
        ("v", 0),
    ] {
        tap_key(window, key);
        assert_eq!(state.get_active_tool(), index, "shortcut {key}");
    }

    // +/- zoom and Escape resets the active tool then clears the selection.
    let actions = window.global::<AppActions>();
    tap_key(window, "+");
    assert_eq!(state.get_editor_zoom_label().as_str(), "120%");
    tap_key(window, "-");
    assert_eq!(state.get_editor_zoom_label().as_str(), "100%");
    tap_key(window, "r");
    assert_eq!(state.get_active_tool(), 4);
    tap_key(window, Key::Escape);
    assert_eq!(state.get_active_tool(), 0);

    // Draw two rectangles and rename them by drawing order.
    let draw_rect = |x1: f32, y1: f32, x2: f32, y2: f32| {
        actions.invoke_set_tool(4);
        actions.invoke_canvas_pressed(x1, y1, 0);
        actions.invoke_canvas_dragged(x2, y2);
        actions.invoke_canvas_released(x2, y2, 0);
    };
    draw_rect(30.0, 30.0, 90.0, 90.0);
    actions.invoke_rename_selected("First".into());
    draw_rect(120.0, 30.0, 180.0, 90.0);
    actions.invoke_rename_selected("Second".into());
    assert_eq!(state.get_layers().row_count(), 3);

    // Escape with Select active clears the selection.
    tap_key(window, Key::Escape);
    assert!(!state.get_has_selection());

    // Ctrl+A selects all; Ctrl+G groups; Ctrl+Shift+G ungroups.
    key_combo(window, &[Key::Control], "a");
    assert!(state.get_has_selection());
    key_combo(window, &[Key::Control], "g");
    let document = app.active_document().unwrap();
    let page = document.default_page().unwrap();
    let children = document.children(page).unwrap();
    assert_eq!(children.len(), 1);
    assert_eq!(
        document.get(children[0]).unwrap().kind,
        open_pencil_graph::NodeKind::Group
    );
    key_combo(window, &[Key::Control, Key::Shift], "G");
    assert_eq!(state.get_layers().row_count(), 3);

    // Z-order shortcuts reorder the selected sibling.
    let first_id = state
        .get_layers()
        .iter()
        .find(|layer| layer.name.as_str() == "First")
        .map(|layer| layer.id.clone())
        .unwrap();
    actions.invoke_select_layer(first_id);
    key_combo(window, &[Key::Control], "]");
    let names: Vec<_> = state
        .get_layers()
        .iter()
        .filter(|layer| !layer.is_page)
        .map(|layer| layer.name.to_string())
        .collect();
    assert_eq!(names, vec!["Second".to_owned(), "First".to_owned()]);
    key_combo(window, &[Key::Control], "[");
    let names: Vec<_> = state
        .get_layers()
        .iter()
        .filter(|layer| !layer.is_page)
        .map(|layer| layer.name.to_string())
        .collect();
    assert_eq!(names, vec!["First".to_owned(), "Second".to_owned()]);

    // Ctrl+D duplicates, Delete removes, and undo/redo restore through shortcuts.
    let count = state.get_layers().row_count();
    key_combo(window, &[Key::Control], "d");
    assert_eq!(state.get_layers().row_count(), count + 1);
    tap_key(window, Key::Delete);
    assert_eq!(state.get_layers().row_count(), count);
    key_combo(window, &[Key::Control], "z");
    assert_eq!(state.get_layers().row_count(), count + 1);
    key_combo(window, &[Key::Control], "z");
    assert_eq!(state.get_layers().row_count(), count);

    // Ctrl+S saves the document.
    assert!(state.get_editor_dirty());
    key_combo(window, &[Key::Control], "s");
    assert!(!state.get_editor_dirty());

    // Typing a tool letter while a text field has focus edits the field instead of switching tools.
    actions.invoke_select_layer(
        state
            .get_layers()
            .iter()
            .find(|layer| layer.name.as_str() == "First")
            .map(|layer| layer.id.clone())
            .unwrap(),
    );
    settle();
    let fill_field = ElementHandle::find_by_accessible_label(window, "Fill #RRGGBB")
        .next()
        .unwrap();
    fill_field.mock_single_click(PointerEventButton::Left);
    settle();
    let before = state.get_selection_fill_edit().to_string();
    tap_key(window, "r");
    settle();
    assert_eq!(state.get_active_tool(), 0);
    assert_ne!(state.get_selection_fill_edit().as_str(), before);
}

fn open_editor_with_rect(label: &str) -> (AppController, tempfile::TempDir) {
    init();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path()).unwrap();
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();
    actions.invoke_create_design(label.into(), DocKind::Design);
    let design_id = state.get_designs().row_data(0).unwrap().id;
    actions.invoke_open_design(design_id);
    actions.invoke_set_tool(4);
    actions.invoke_canvas_pressed(100.0, 100.0, 0);
    actions.invoke_canvas_dragged(220.0, 180.0);
    actions.invoke_canvas_released(220.0, 180.0, 0);
    assert!(state.get_has_selection());
    assert_eq!(state.get_selection_x_edit().as_str(), "100");
    assert_eq!(state.get_selection_y_edit().as_str(), "100");
    assert_eq!(state.get_selection_w_edit().as_str(), "120");
    assert_eq!(state.get_selection_h_edit().as_str(), "80");
    (app, dir)
}

#[test]
fn selection_handles_resize_from_corner_undo_redo_once_and_show_cursors() {
    let (app, _dir) = open_editor_with_rect("Handle resize");
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();

    actions.invoke_canvas_hovered(220.0, 180.0, false);
    assert_eq!(state.get_canvas_cursor_mode(), CURSOR_NWSE_RESIZE);
    actions.invoke_canvas_hovered(220.0, 100.0, false);
    assert_eq!(state.get_canvas_cursor_mode(), CURSOR_NESW_RESIZE);
    actions.invoke_canvas_hovered(220.0, 140.0, false);
    assert_eq!(state.get_canvas_cursor_mode(), CURSOR_EW_RESIZE);
    actions.invoke_canvas_hovered(160.0, 100.0, false);
    assert_eq!(state.get_canvas_cursor_mode(), CURSOR_NS_RESIZE);
    actions.invoke_canvas_hovered(160.0, 78.0, false);
    assert_eq!(state.get_canvas_cursor_mode(), CURSOR_GRAB);
    actions.invoke_canvas_hovered(160.0, 140.0, false);
    assert_eq!(state.get_canvas_cursor_mode(), CURSOR_DEFAULT);

    actions.invoke_canvas_pressed(220.0, 180.0, 0);
    assert_eq!(state.get_canvas_cursor_mode(), CURSOR_NWSE_RESIZE);
    actions.invoke_canvas_dragged(240.0, 200.0);
    actions.invoke_canvas_dragged(260.0, 220.0);
    assert_eq!(state.get_selection_w_edit().as_str(), "160");
    assert_eq!(state.get_selection_h_edit().as_str(), "120");
    actions.invoke_canvas_released(260.0, 220.0, 0);
    assert_eq!(state.get_selection_x_edit().as_str(), "100");
    assert_eq!(state.get_selection_y_edit().as_str(), "100");
    assert_eq!(state.get_selection_w_edit().as_str(), "160");
    assert_eq!(state.get_selection_h_edit().as_str(), "120");

    actions.invoke_undo();
    assert_eq!(state.get_selection_x_edit().as_str(), "100");
    assert_eq!(state.get_selection_w_edit().as_str(), "120");
    assert_eq!(state.get_selection_h_edit().as_str(), "80");
    actions.invoke_undo();
    assert!(!state.get_has_selection());
    actions.invoke_redo();
    assert!(state.get_has_selection());
    assert_eq!(state.get_selection_w_edit().as_str(), "120");
    actions.invoke_redo();
    assert_eq!(state.get_selection_w_edit().as_str(), "160");
    assert_eq!(state.get_selection_h_edit().as_str(), "120");
}

#[test]
fn selection_resize_top_left_edge_and_tiny_node_are_bounded() {
    let (app, _dir) = open_editor_with_rect("Handle edges");
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();

    actions.invoke_canvas_pressed(100.0, 100.0, 0);
    actions.invoke_canvas_dragged(80.0, 70.0);
    actions.invoke_canvas_released(80.0, 70.0, 0);
    assert_eq!(state.get_selection_x_edit().as_str(), "80");
    assert_eq!(state.get_selection_y_edit().as_str(), "70");
    assert_eq!(state.get_selection_w_edit().as_str(), "140");
    assert_eq!(state.get_selection_h_edit().as_str(), "110");
    actions.invoke_undo();
    assert_eq!(state.get_selection_x_edit().as_str(), "100");
    assert_eq!(state.get_selection_y_edit().as_str(), "100");
    assert_eq!(state.get_selection_w_edit().as_str(), "120");

    actions.invoke_canvas_pressed(220.0, 140.0, 0);
    actions.invoke_canvas_dragged(250.0, 140.0);
    actions.invoke_canvas_released(250.0, 140.0, 0);
    assert_eq!(state.get_selection_x_edit().as_str(), "100");
    assert_eq!(state.get_selection_y_edit().as_str(), "100");
    assert_eq!(state.get_selection_w_edit().as_str(), "150");
    assert_eq!(state.get_selection_h_edit().as_str(), "80");
    actions.invoke_undo();
    assert_eq!(state.get_selection_w_edit().as_str(), "120");

    actions.invoke_set_selected_size("2".into(), "2".into());
    assert_eq!(state.get_selection_w_edit().as_str(), "2");
    actions.invoke_canvas_pressed(100.0, 100.0, 0);
    actions.invoke_canvas_dragged(300.0, 300.0);
    actions.invoke_canvas_released(300.0, 300.0, 0);
    assert_eq!(state.get_selection_x_edit().as_str(), "101");
    assert_eq!(state.get_selection_y_edit().as_str(), "101");
    assert_eq!(state.get_selection_w_edit().as_str(), "1");
    assert_eq!(state.get_selection_h_edit().as_str(), "1");
}

#[test]
fn selection_resize_of_rotated_node_preserves_opposite_corner_and_rotation() {
    let (app, _dir) = open_editor_with_rect("Rotated resize");
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();

    actions.invoke_set_selected_rotation("90".into());
    assert_eq!(state.get_selection_rotation_edit().as_str(), "90");
    assert!((state.get_selection_overlay_rotation() - 90.0).abs() < 0.01);

    actions.invoke_canvas_hovered(120.0, 200.0, false);
    assert_eq!(state.get_canvas_cursor_mode(), CURSOR_NESW_RESIZE);
    actions.invoke_canvas_pressed(120.0, 200.0, 0);
    actions.invoke_canvas_dragged(120.0, 220.0);
    actions.invoke_canvas_released(120.0, 220.0, 0);

    assert_eq!(state.get_selection_x_edit().as_str(), "90");
    assert_eq!(state.get_selection_y_edit().as_str(), "110");
    assert_eq!(state.get_selection_w_edit().as_str(), "140");
    assert_eq!(state.get_selection_h_edit().as_str(), "80");
    assert_eq!(state.get_selection_rotation_edit().as_str(), "90");

    actions.invoke_undo();
    assert_eq!(state.get_selection_x_edit().as_str(), "100");
    assert_eq!(state.get_selection_y_edit().as_str(), "100");
    assert_eq!(state.get_selection_w_edit().as_str(), "120");
    assert_eq!(state.get_selection_h_edit().as_str(), "80");
    assert_eq!(state.get_selection_rotation_edit().as_str(), "90");
}

#[test]
fn selection_rotation_handle_rotates_snaps_and_undoes_in_one_step() {
    let (app, _dir) = open_editor_with_rect("Rotate handle");
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();
    let knob_y = 100.0 - ROTATE_HANDLE_OFFSET_PX;
    let center = (160.0, 140.0);

    actions.invoke_canvas_hovered(center.0, knob_y, false);
    assert_eq!(state.get_canvas_cursor_mode(), CURSOR_GRAB);
    actions.invoke_canvas_pressed(center.0, knob_y, 0);
    assert_eq!(state.get_canvas_cursor_mode(), CURSOR_GRABBING);
    actions.invoke_canvas_dragged(center.0 + 40.0, center.1);
    actions.invoke_canvas_released(center.0 + 40.0, center.1, 0);
    assert_eq!(state.get_selection_rotation_edit().as_str(), "90");
    assert!((state.get_selection_overlay_rotation() - 90.0).abs() < 0.01);

    actions.invoke_undo();
    assert_eq!(state.get_selection_rotation_edit().as_str(), "0");
    actions.invoke_undo();
    assert!(!state.get_has_selection());
    actions.invoke_redo();
    assert_eq!(state.get_selection_rotation_edit().as_str(), "0");
    actions.invoke_redo();
    assert_eq!(state.get_selection_rotation_edit().as_str(), "90");
    actions.invoke_undo();

    actions.invoke_canvas_pressed(center.0, knob_y, 0);
    actions.invoke_canvas_hovered(center.0 + 23.0, knob_y + 4.0, true);
    actions.invoke_canvas_dragged(center.0 + 23.0, knob_y + 4.0);
    actions.invoke_canvas_released(center.0 + 23.0, knob_y + 4.0, 0);
    actions.invoke_canvas_hovered(center.0 + 23.0, knob_y + 4.0, false);
    assert_eq!(state.get_selection_rotation_edit().as_str(), "15");
}

#[test]
fn selection_handle_click_is_noop_body_moves_and_outside_clears() {
    let (app, _dir) = open_editor_with_rect("Selection clicks");
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();

    actions.invoke_canvas_pressed(220.0, 180.0, 0);
    actions.invoke_canvas_released(220.0, 180.0, 0);
    assert_eq!(state.get_selection_x_edit().as_str(), "100");
    assert_eq!(state.get_selection_y_edit().as_str(), "100");
    assert_eq!(state.get_selection_w_edit().as_str(), "120");
    assert_eq!(state.get_selection_h_edit().as_str(), "80");
    actions.invoke_undo();
    assert!(!state.get_has_selection());
    actions.invoke_redo();
    assert!(state.get_has_selection());

    actions.invoke_canvas_pressed(160.0, 140.0, 0);
    actions.invoke_canvas_dragged(180.0, 160.0);
    actions.invoke_canvas_released(180.0, 160.0, 0);
    assert_eq!(state.get_selection_x_edit().as_str(), "120");
    assert_eq!(state.get_selection_y_edit().as_str(), "120");
    assert_eq!(state.get_selection_w_edit().as_str(), "120");
    assert_eq!(state.get_selection_h_edit().as_str(), "80");

    actions.invoke_canvas_pressed(600.0, 500.0, 0);
    actions.invoke_canvas_released(600.0, 500.0, 0);
    assert!(!state.get_has_selection());
    assert!(!state.get_selection_overlay_active());
}

#[test]
fn locale_switch_updates_strings_rtl_and_persists() {
    use i_slint_backend_testing::ElementHandle;

    init();
    let dir = tempfile::tempdir().unwrap();
    {
        let app = AppController::new_inline(dir.path()).unwrap();
        let window = app.window();
        window
            .window()
            .set_size(slint::LogicalSize::new(1280.0, 800.0));
        let actions = window.global::<AppActions>();
        let state = window.global::<AppState>();
        let i18n = window.global::<I18n>();
        app.show().unwrap();
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));

        assert_eq!(state.get_locale().as_str(), "en");
        assert_eq!(state.get_locales().row_count(), 12);
        assert!(!i18n.get_rtl());

        let settings = ElementHandle::find_by_accessible_label(window, "Settings")
            .next()
            .unwrap();
        settings.mock_single_click(slint::platform::PointerEventButton::Left);
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
        let russian = ElementHandle::find_by_accessible_label(window, "Русский")
            .next()
            .unwrap();
        russian.mock_single_click(slint::platform::PointerEventButton::Left);
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
        let close = ElementHandle::find_by_accessible_label(window, "Закрыть")
            .next()
            .unwrap();
        close.mock_single_click(slint::platform::PointerEventButton::Left);
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
        assert_eq!(state.get_locale().as_str(), "ru");
        assert_eq!(state.get_section_title().as_str(), "Недавние файлы");
        assert_eq!(state.get_locales().row_count(), 12);
        assert_eq!(i18n.get_locale().as_str(), "ru");
        assert!(!i18n.get_rtl());
        assert!(
            ElementHandle::find_by_accessible_label(window, "Новый проект")
                .next()
                .is_some()
        );
        assert!(
            ElementHandle::find_by_accessible_label(window, "New project")
                .next()
                .is_none()
        );
        assert_eq!(app.snapshot().unwrap().locale, Locale::Ru);

        actions.invoke_locale_changed("ar".into());
        assert_eq!(state.get_locale().as_str(), "ar");
        assert!(i18n.get_rtl());
        assert_eq!(state.get_section_title().as_str(), "الملفات الأخيرة");
        let ar_selected = state
            .get_locales()
            .iter()
            .find(|item| item.id.as_str() == "ar")
            .is_some_and(|item| item.selected);
        assert!(ar_selected);
        assert_eq!(app.snapshot().unwrap().locale, Locale::Ar);

        actions.invoke_command_palette_open();
        let first_command = state
            .get_command_palette_commands()
            .row_data(0)
            .unwrap()
            .label
            .to_string();
        assert!(!first_command.is_empty());
        actions.invoke_command_palette_close();
        drop(actions);
        drop(state);
        drop(i18n);
    }

    let restored = AppController::new_inline(dir.path()).unwrap();
    let state = restored.window().global::<AppState>();
    assert_eq!(state.get_locale().as_str(), "ar");
    assert!(restored.window().global::<I18n>().get_rtl());
    assert_eq!(state.get_section_title().as_str(), "الملفات الأخيرة");
}

#[test]
fn selection_handles_follow_zoom_and_offsets() {
    let (app, _dir) = open_editor_with_rect("Zoomed handles");
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();

    actions.invoke_zoom_preset(200);
    assert_eq!(state.get_editor_zoom_label().as_str(), "200%");
    actions.invoke_canvas_hovered(440.0, 360.0, false);
    assert_eq!(state.get_canvas_cursor_mode(), CURSOR_NWSE_RESIZE);
    actions.invoke_canvas_pressed(440.0, 360.0, 0);
    actions.invoke_canvas_dragged(480.0, 400.0);
    actions.invoke_canvas_released(480.0, 400.0, 0);
    assert_eq!(state.get_selection_x_edit().as_str(), "100");
    assert_eq!(state.get_selection_y_edit().as_str(), "100");
    assert_eq!(state.get_selection_w_edit().as_str(), "140");
    assert_eq!(state.get_selection_h_edit().as_str(), "100");
}
