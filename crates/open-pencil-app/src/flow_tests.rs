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
use open_pencil_graph::Color;
use slint::{ComponentHandle, Model};

use crate::{AppActions, AppController, AppState, DocKind};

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

    // Draw a rectangle with the rectangle tool, then rename and transform it.
    actions.invoke_set_tool(4);
    actions.invoke_canvas_pressed(100.0, 100.0, 0);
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
