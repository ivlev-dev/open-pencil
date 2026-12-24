//! Headless Slint tests: instantiate the Material gallery and the application window through
//! `i-slint-backend-testing` and exercise properties, accessible actions, and controller wiring.

use std::path::Path;
use std::time::{Duration, Instant};

use i_slint_backend_testing::ElementHandle;
use open_pencil_acp::{
    ElicitationField, ElicitationFieldKind, ElicitationForm, ElicitationOption, JsonRpcId,
    PermissionOption, PermissionOptionKind, Question, QuestionId, QuestionRequest, ToolCallInfo,
};
use open_pencil_store::Store;
use serde_json::Value;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, Model};

use crate::{
    AppActions, AppController, AppState, AppWindow, DocKind, FillKind as UiFillKind,
    MaterialGalleryWindow, Theme, ThemePreference, ThemeSeed,
};

fn init_no_event_loop() {
    i_slint_backend_testing::init_no_event_loop();
}

fn create_gallery() -> MaterialGalleryWindow {
    init_no_event_loop();
    let gallery = MaterialGalleryWindow::new().unwrap();
    gallery
        .window()
        .set_size(slint::LogicalSize::new(760.0, 640.0));
    gallery.show().unwrap();
    gallery
}

#[test]
fn material_components_reflect_properties_and_accessible_actions() {
    let gallery = create_gallery();

    // Basic properties of the Material gallery.
    assert_eq!(gallery.get_button_label().as_str(), "Primary action");

    assert_eq!(gallery.get_field_text().as_str(), "Hello");
    gallery.set_field_text("Library".into());
    assert_eq!(gallery.get_field_text().as_str(), "Library");

    assert!(gallery.get_chip_selected());
    gallery.set_chip_selected(false);
    assert!(!gallery.get_chip_selected());

    assert_eq!(gallery.get_tab_index(), 1);
    gallery.set_tab_index(2);
    assert_eq!(gallery.get_tab_index(), 2);

    assert_eq!(gallery.get_snackbar_message().as_str(), "Saved locally");
    gallery.set_snackbar_error(true);
    assert!(gallery.get_snackbar_error());

    // Clicking the real M3Button through its accessible label increments the callback counter.
    let button = ElementHandle::find_by_accessible_label(&gallery, "Primary action")
        .next()
        .unwrap();
    button.mock_single_click(PointerEventButton::Left);
    assert_eq!(gallery.get_button_clicks(), 1);
    gallery.set_button_label("New label".into());
    assert_eq!(gallery.get_button_label().as_str(), "New label");
    // The old label no longer finds the button; the new one does.
    assert!(
        ElementHandle::find_by_accessible_label(&gallery, "Primary action")
            .next()
            .is_none()
    );
    let button = ElementHandle::find_by_accessible_label(&gallery, "New label")
        .next()
        .unwrap();
    button.mock_single_click(PointerEventButton::Left);
    assert_eq!(gallery.get_button_clicks(), 2);

    // Icon button and list item callbacks.
    let icon_button = ElementHandle::find_by_accessible_label(&gallery, "Rename")
        .next()
        .unwrap();
    icon_button.mock_single_click(PointerEventButton::Left);
    assert_eq!(gallery.get_icon_button_clicks(), 1);

    let list_item = ElementHandle::find_by_accessible_label(&gallery, "Project row")
        .next()
        .unwrap();
    list_item.mock_single_click(PointerEventButton::Left);
    assert_eq!(gallery.get_list_item_clicks(), 1);

    // Two-way text field editing through the accessible value action.
    let field = ElementHandle::find_by_accessible_label(&gallery, "Type something")
        .next()
        .unwrap();
    field.set_accessible_value("Board");
    assert_eq!(gallery.get_field_text().as_str(), "Board");
    assert_eq!(gallery.get_field_edited().as_str(), "Board");

    // Tabs select through the accessible action.
    let tab = ElementHandle::find_by_accessible_label(&gallery, "Variables")
        .next()
        .unwrap();
    tab.invoke_accessible_default_action();
    assert_eq!(gallery.get_tab_index(), 2);
    assert_eq!(gallery.get_tab_selected_index(), 2);

    // Menu items report their index.
    let menu_item = ElementHandle::find_by_accessible_label(&gallery, "Delete item")
        .next()
        .unwrap();
    menu_item.mock_single_click(PointerEventButton::Left);
    assert_eq!(gallery.get_menu_selected_index(), 1);

    // Dialog confirm and cancel actions update state through callbacks.
    gallery.set_dialog_open(true);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
    let confirm = ElementHandle::find_by_accessible_label(&gallery, "Confirm")
        .next()
        .unwrap();
    confirm.mock_single_click(PointerEventButton::Left);
    assert_eq!(gallery.get_dialog_confirms(), 1);
    assert!(!gallery.get_dialog_open());

    gallery.set_dialog_open(true);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
    let cancel = ElementHandle::find_by_accessible_label(&gallery, "Cancel")
        .next()
        .unwrap();
    cancel.mock_single_click(PointerEventButton::Left);
    assert_eq!(gallery.get_dialog_cancels(), 1);
    assert!(!gallery.get_dialog_open());
}

#[test]
fn theme_global_switches_between_light_and_dark() {
    init_no_event_loop();
    let gallery = MaterialGalleryWindow::new().unwrap();
    let theme = gallery.global::<Theme>();

    theme.set_preference(ThemePreference::Light);
    assert!(!theme.get_dark());
    theme.set_preference(ThemePreference::Dark);
    assert!(theme.get_dark());
    theme.set_preference(ThemePreference::Light);
    assert!(!theme.get_dark());
    theme.set_seed(ThemeSeed::Blue);
    assert_eq!(
        theme.get_primary(),
        slint::Color::from_rgb_u8(0x00, 0x61, 0xA4)
    );
    theme.set_seed(ThemeSeed::Teal);
    assert_eq!(
        theme.get_primary(),
        slint::Color::from_rgb_u8(0x00, 0x6A, 0x6A)
    );
    theme.set_seed(ThemeSeed::Violet);
    // The testing backend's unknown color scheme resolves to the light default.
    theme.set_preference(ThemePreference::System);
    assert!(!theme.get_dark());
}

fn new_controller(dir: &Path) -> AppController {
    AppController::new_inline(dir).unwrap()
}

#[test]
fn library_controller_callbacks_create_select_open_and_close() {
    init_no_event_loop();
    let dir = tempfile::tempdir().unwrap();
    let app = new_controller(dir.path());
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();

    assert_eq!(state.get_section_title().as_str(), "Recent files");
    assert_eq!(state.get_projects().row_count(), 0);
    assert!(!state.get_editor_open());

    // Create a project through the UI callback.
    actions.invoke_create_project("Alpha".into());
    let snapshot = app.snapshot().unwrap();
    assert_eq!(snapshot.projects.len(), 1);
    assert_eq!(snapshot.projects[0].name, "Alpha");
    assert_eq!(state.get_projects().row_count(), 1);
    let project = state.get_projects().row_data(0).unwrap();
    assert_eq!(project.name.as_str(), "Alpha");
    assert!(project.active);
    assert_eq!(state.get_section_title().as_str(), "Alpha");
    assert!(state.get_has_projects());

    // Create a design in the selected project.
    actions.invoke_create_design("Landing".into(), DocKind::Design);
    assert_eq!(state.get_designs().row_count(), 1);
    let design = state.get_designs().row_data(0).unwrap();
    assert_eq!(design.name.as_str(), "Landing");
    assert_eq!(design.kind, DocKind::Design);
    assert_eq!(design.kind_label.as_str(), "Design");
    assert_eq!(design.project_name.as_str(), "Alpha");
    assert!(!design.active);
    assert_eq!(state.get_projects().row_data(0).unwrap().count, 1);

    // Open the design: editor state and navigation update.
    actions.invoke_open_design(design.id.clone());
    assert!(state.get_editor_open());
    assert_eq!(state.get_editor_design_name().as_str(), "Landing");
    assert_eq!(state.get_editor_kind(), DocKind::Design);
    assert_eq!(state.get_editor_project_name().as_str(), "Alpha");
    assert_eq!(state.get_editor_design_id().as_str(), design.id.as_str());
    assert!(app.snapshot().unwrap().designs[0].active);
    // Navigating back returns to the library and clears the persisted last design.
    actions.invoke_close_editor();
    assert!(!state.get_editor_open());
    assert!(app.snapshot().unwrap().editor.is_none());
}

#[test]
fn library_controller_handles_rename_move_delete_search_and_errors() {
    init_no_event_loop();
    let dir = tempfile::tempdir().unwrap();
    let app = new_controller(dir.path());
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();

    actions.invoke_create_project("Alpha".into());
    actions.invoke_create_design("Landing".into(), DocKind::Design);
    let alpha_id = state.get_projects().row_data(0).unwrap().id;
    let design_id = state.get_designs().row_data(0).unwrap().id;

    actions.invoke_create_project("Beta".into());
    let beta_id = state
        .get_projects()
        .iter()
        .find(|project| project.name.as_str() == "Beta")
        .unwrap()
        .id;

    // Rename project and design; select Alpha to see its design again.
    actions.invoke_select_section(alpha_id.clone());
    actions.invoke_rename_project(alpha_id.clone(), "Alpha renamed".into());
    actions.invoke_rename_design(design_id.clone(), "Landing v2".into());
    let snapshot = app.snapshot().unwrap();
    let alpha = snapshot
        .move_targets
        .iter()
        .find(|project| project.id.to_string() == alpha_id.as_str())
        .unwrap();
    assert_eq!(alpha.name, "Alpha renamed");
    assert_eq!(state.get_section_title().as_str(), "Alpha renamed");
    assert_eq!(
        state.get_designs().row_data(0).unwrap().name.as_str(),
        "Landing v2"
    );

    // The created design lives in Alpha; switch to Beta and move the design there.
    actions.invoke_select_section(beta_id.clone());
    assert_eq!(state.get_section_title().as_str(), "Beta");
    actions.invoke_move_design(design_id.clone(), beta_id.clone());
    assert_eq!(state.get_designs().row_count(), 1);
    assert_eq!(
        state.get_designs().row_data(0).unwrap().name.as_str(),
        "Landing v2"
    );
    assert_eq!(
        state
            .get_designs()
            .row_data(0)
            .unwrap()
            .project_name
            .as_str(),
        "Beta"
    );

    // Search across projects and filter by kind.
    actions.invoke_search_changed("Landing".into());
    assert_eq!(state.get_section_title().as_str(), "Search results");
    assert_eq!(state.get_designs().row_count(), 1);
    assert!(state.get_projects().row_count() == 0);
    assert!(state.get_search_active());
    actions.invoke_search_changed("".into());
    assert_eq!(state.get_section_title().as_str(), "Beta");
    assert!(!state.get_search_active());

    actions.invoke_kind_filter_changed(crate::DesignFilter::Board);
    assert_eq!(state.get_designs().row_count(), 0);
    actions.invoke_kind_filter_changed(crate::DesignFilter::All);
    assert_eq!(state.get_designs().row_count(), 1);

    // Sort option and direction round-trip.
    actions.invoke_sort_changed(crate::SortOption::Name);
    assert_eq!(state.get_sort_label().as_str(), "Name");
    let before = state.get_sort_descending();
    actions.invoke_toggle_sort_direction();
    assert_eq!(state.get_sort_descending(), !before);

    // Store validation errors are shown in the snackbar instead of panicking.
    actions.invoke_create_project("   ".into());
    assert_eq!(state.get_status_message().as_str(), "Name is required.");
    assert!(state.get_status_error());
    actions.invoke_dismiss_status();
    assert_eq!(state.get_status_message().as_str(), "");
    assert!(!state.get_status_error());

    // Invalid and missing IDs produce user-facing errors.
    actions.invoke_open_design("not-a-uuid".into());
    assert_eq!(state.get_status_message().as_str(), "Unknown design.");
    actions.invoke_dismiss_status();
    actions.invoke_open_design("00000000-0000-0000-0000-000000000000".into());
    assert_eq!(
        state.get_status_message().as_str(),
        "That design no longer exists."
    );
    actions.invoke_dismiss_status();
    actions.invoke_delete_project("00000000-0000-0000-0000-000000000000".into());
    assert_eq!(
        state.get_status_message().as_str(),
        "That project no longer exists."
    );
    actions.invoke_dismiss_status();

    // Delete the design, then the beta project; the selection falls back to recent/library.
    actions.invoke_delete_design(design_id);
    assert_eq!(state.get_designs().row_count(), 0);
    actions.invoke_delete_project(beta_id);
    let snapshot = app.snapshot().unwrap();
    assert_eq!(snapshot.projects.len(), 1);
    assert!(snapshot.recent_selected);
    // Sort was changed to Name above, so the all-designs heading is shown.
    assert_eq!(state.get_section_title().as_str(), "All designs");
}

#[test]
fn theme_and_last_opened_design_persist_across_sessions() {
    init_no_event_loop();
    let dir = tempfile::tempdir().unwrap();
    let design_id;
    {
        let app = new_controller(dir.path());
        let window = app.window();
        let actions = window.global::<AppActions>();
        let state = window.global::<AppState>();

        actions.invoke_create_project("Persisted".into());
        actions.invoke_create_design("Deck".into(), DocKind::Slides);
        design_id = state.get_designs().row_data(0).unwrap().id;
        actions.invoke_open_design(design_id.clone());

        actions.invoke_theme_mode_changed(ThemePreference::Dark);
        actions.invoke_theme_seed_changed(ThemeSeed::Teal);
        assert_eq!(state.get_theme_mode(), ThemePreference::Dark);
        assert_eq!(state.get_theme_seed(), ThemeSeed::Teal);
        assert_eq!(
            window.global::<Theme>().get_preference(),
            ThemePreference::Dark
        );
        assert_eq!(window.global::<Theme>().get_seed(), ThemeSeed::Teal);
        assert!(window.global::<Theme>().get_dark());
        assert_eq!(app.snapshot().unwrap().theme, crate::ThemeMode::Dark);
        assert_eq!(
            app.snapshot().unwrap().theme_seed,
            crate::model::ThemeSeed::Teal
        );

        app.set_canvas_image(slint::Image::default(), true);
        assert!(state.get_canvas_ready());
    }

    // Reopening restores the theme, selected project, and last opened design.
    {
        let app = new_controller(dir.path());
        let window = app.window();
        let actions = window.global::<AppActions>();
        let state = window.global::<AppState>();
        assert_eq!(state.get_theme_mode(), ThemePreference::Dark);
        assert_eq!(state.get_theme_seed(), ThemeSeed::Teal);
        assert_eq!(
            window.global::<Theme>().get_preference(),
            ThemePreference::Dark
        );
        assert_eq!(window.global::<Theme>().get_seed(), ThemeSeed::Teal);
        assert_eq!(state.get_projects().row_count(), 1);
        assert_eq!(state.get_designs().row_count(), 1);
        assert_eq!(
            state.get_designs().row_data(0).unwrap().kind,
            DocKind::Slides
        );
        assert!(state.get_editor_open());
        assert_eq!(state.get_editor_design_id().as_str(), design_id.as_str());
        assert_eq!(state.get_editor_kind(), DocKind::Slides);

        // Closing the editor clears the last-opened setting.
        actions.invoke_close_editor();
        assert!(!state.get_editor_open());
    }

    let app = new_controller(dir.path());
    let state = app.window().global::<AppState>();
    assert!(!state.get_editor_open());
    assert_eq!(state.get_projects().row_count(), 1);
}

#[test]
fn background_worker_controller_does_not_block_and_polls_events() {
    let dir = tempfile::tempdir().unwrap();
    init_no_event_loop();
    let app = AppController::with_data_dir(dir.path()).unwrap();
    let actions = app.window().global::<AppActions>();
    let state = app.window().global::<AppState>();
    assert!(state.get_loading());

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        app.poll_backend();
        if app.snapshot().is_some() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "worker did not load the library in time"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!state.get_loading());
    assert_eq!(state.get_projects().row_count(), 0);

    actions.invoke_create_project("Worker project".into());
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        app.poll_backend();
        if app
            .snapshot()
            .is_some_and(|snapshot| snapshot.projects.len() == 1)
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "worker did not apply the command in time"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(state.get_projects().row_count(), 1);
    assert_eq!(
        state.get_projects().row_data(0).unwrap().name.as_str(),
        "Worker project"
    );

    // Worker errors surface through the same snackbar path.
    actions.invoke_create_project("  ".into());
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        app.poll_backend();
        if state.get_status_message().as_str() == "Name is required." {
            break;
        }
        assert!(Instant::now() < deadline, "worker error was not delivered");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(state.get_status_error());
}

#[test]
fn library_ui_flow_creates_opens_renames_and_deletes_through_dialogs() {
    init_no_event_loop();
    let dir = tempfile::tempdir().unwrap();
    let app = new_controller(dir.path());
    app.show().unwrap();
    let window = app.window();
    let state = window.global::<AppState>();
    let settle = || i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
    settle();

    // Open the "New project" dialog from the sidebar and create a project.
    let new_project = ElementHandle::find_by_accessible_label(window, "New project")
        .next()
        .unwrap();
    new_project.mock_single_click(PointerEventButton::Left);
    settle();
    let name_field = ElementHandle::find_by_accessible_label(window, "Project name")
        .next()
        .unwrap();
    assert_eq!(
        name_field.accessible_value().unwrap().as_str(),
        "Untitled project"
    );
    name_field.set_accessible_value("Studio");
    let create_project = ElementHandle::find_by_accessible_label(window, "Create project")
        .next()
        .unwrap();
    create_project.mock_single_click(PointerEventButton::Left);
    settle();
    assert_eq!(state.get_projects().row_count(), 1);
    assert_eq!(
        state.get_projects().row_data(0).unwrap().name.as_str(),
        "Studio"
    );

    // Create a design through the "Design" dialog.
    let new_design = ElementHandle::find_by_accessible_label(window, "Design")
        .next()
        .unwrap();
    new_design.mock_single_click(PointerEventButton::Left);
    settle();
    let design_field = ElementHandle::find_by_accessible_label(window, "Design name")
        .next()
        .unwrap();
    design_field.set_accessible_value("Spec sheet");
    let create_design = ElementHandle::find_by_accessible_label(window, "Create design")
        .next()
        .unwrap();
    create_design.mock_single_click(PointerEventButton::Left);
    settle();
    assert_eq!(state.get_designs().row_count(), 1);
    assert_eq!(
        state.get_designs().row_data(0).unwrap().name.as_str(),
        "Spec sheet"
    );

    // Rename the project from its sidebar row.
    let rename_project = ElementHandle::find_by_accessible_label(window, "Rename project")
        .next()
        .unwrap();
    rename_project.mock_single_click(PointerEventButton::Left);
    settle();
    let rename_field = ElementHandle::find_by_accessible_label(window, "Project name")
        .next()
        .unwrap();
    assert_eq!(rename_field.accessible_value().unwrap().as_str(), "Studio");
    rename_field.set_accessible_value("Studio 2");
    let confirm_rename = ElementHandle::find_by_accessible_label(window, "Rename")
        .last()
        .unwrap();
    confirm_rename.mock_single_click(PointerEventButton::Left);
    settle();
    assert_eq!(state.get_section_title().as_str(), "Studio 2");

    // Click the design card to open the editor, then navigate back.
    let card = ElementHandle::find_by_accessible_label(window, "Spec sheet")
        .next()
        .unwrap();
    card.mock_single_click(PointerEventButton::Left);
    settle();
    assert!(state.get_editor_open());
    assert_eq!(state.get_editor_design_name().as_str(), "Spec sheet");
    let back = ElementHandle::find_by_accessible_label(window, "Home")
        .next()
        .unwrap();
    back.mock_single_click(PointerEventButton::Left);
    settle();
    assert!(!state.get_editor_open());

    // Delete the project with confirmation. "Delete project" is both the sidebar row action and
    // the dialog confirm label; the row action appears first in document order.
    let row_delete = ElementHandle::find_by_accessible_label(window, "Delete project")
        .next()
        .unwrap();
    row_delete.mock_single_click(PointerEventButton::Left);
    settle();
    let confirm_delete = ElementHandle::find_by_accessible_label(window, "Delete project")
        .last()
        .unwrap();
    confirm_delete.mock_single_click(PointerEventButton::Left);
    settle();
    assert_eq!(state.get_projects().row_count(), 0);
    assert_eq!(state.get_section_title().as_str(), "Recent files");
}

fn press_key(window: &AppWindow, text: impl Into<slint::SharedString>) {
    let text = text.into();
    window
        .window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window
        .window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}

fn press_shortcut(window: &AppWindow, key: &str) {
    window.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    press_key(window, key);
    window.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
}

#[test]
fn command_palette_opens_filters_executes_commands_and_closes_on_escape() {
    init_no_event_loop();
    let dir = tempfile::tempdir().unwrap();
    let app = new_controller(dir.path());
    app.show().unwrap();
    let window = app.window();
    window
        .window()
        .set_size(slint::LogicalSize::new(1280.0, 800.0));
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();
    let settle = || i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
    settle();

    actions.invoke_create_project("Alpha".into());
    actions.invoke_create_design("Landing".into(), DocKind::Design);
    let design_id = state.get_designs().row_data(0).unwrap().id;
    settle();

    press_shortcut(window, "k");
    settle();
    assert!(state.get_command_palette_open());
    let home_labels: Vec<String> = state
        .get_command_palette_commands()
        .iter()
        .map(|command| command.label.to_string())
        .collect();
    assert!(home_labels.iter().any(|label| label == "New design"));
    assert!(!home_labels.iter().any(|label| label == "Back to library"));
    press_key(window, Key::Escape);
    settle();
    assert!(!state.get_command_palette_open());

    actions.invoke_open_design(design_id);
    settle();
    assert!(state.get_editor_open());
    assert!(!state.get_command_palette_open());

    press_shortcut(window, "k");
    settle();
    assert!(state.get_command_palette_open());
    assert_eq!(state.get_command_palette_query().as_str(), "");
    assert_eq!(state.get_command_palette_selected(), 0);

    let labels: Vec<String> = state
        .get_command_palette_commands()
        .iter()
        .map(|command| command.label.to_string())
        .collect();
    for expected in [
        "New design",
        "New board",
        "New slides",
        "Open",
        "Save",
        "Undo",
        "Redo",
        "Duplicate",
        "Delete",
        "Group",
        "Ungroup",
        "Bring to front",
        "Send to back",
        "Zoom in",
        "Zoom out",
        "Zoom to fit",
        "Toggle light/dark theme",
        "Back to library",
    ] {
        assert!(
            labels.iter().any(|label| label == expected),
            "missing command {expected}: {labels:?}"
        );
    }
    assert!(
        ElementHandle::find_by_accessible_label(window, "Command palette")
            .next()
            .is_some()
    );
    assert!(
        ElementHandle::find_by_accessible_label(window, "New design")
            .next()
            .is_some()
    );

    let search = ElementHandle::find_by_accessible_label(window, "Search commands")
        .next()
        .unwrap();
    search.set_accessible_value("zoom");
    settle();
    let filtered: Vec<String> = state
        .get_command_palette_commands()
        .iter()
        .map(|command| command.label.to_string())
        .collect();
    assert_eq!(filtered, ["Zoom in", "Zoom out", "Zoom to fit"]);
    assert_eq!(state.get_command_palette_selected(), 0);

    press_key(window, Key::DownArrow);
    settle();
    assert_eq!(state.get_command_palette_selected(), 1);

    press_key(window, Key::Return);
    settle();
    assert!(!state.get_command_palette_open());
    assert_eq!(state.get_command_palette_query().as_str(), "");
    assert_eq!(state.get_editor_zoom_label().as_str(), "83%");

    press_shortcut(window, "k");
    settle();
    assert!(state.get_command_palette_open());

    press_key(window, Key::Escape);
    settle();
    assert!(!state.get_command_palette_open());

    press_shortcut(window, "k");
    settle();
    assert!(state.get_command_palette_open());
    let search = ElementHandle::find_by_accessible_label(window, "Search commands")
        .next()
        .unwrap();
    search.set_accessible_value("theme");
    settle();
    let theme_command = ElementHandle::find_by_accessible_label(window, "Toggle light/dark theme")
        .next()
        .unwrap();
    let dark_before = window.global::<Theme>().get_dark();
    theme_command.invoke_accessible_default_action();
    settle();
    assert!(!state.get_command_palette_open());
    assert_eq!(window.global::<Theme>().get_dark(), !dark_before);
}

// ---- Headless screenshot rendering (WGPU-free software backend) ----

fn init_snapshot_backend() {
    let backend = i_slint_backend_testing::TestingBackend::new(
        i_slint_backend_testing::TestingBackendOptions {
            mock_time: true,
            threading: false,
            renderer_name: Some("software".into()),
        },
    );
    slint::platform::set_platform(Box::new(backend)).unwrap();
}

fn seed_library(dir: &Path) {
    let store = Store::open(dir).unwrap();
    let catalog = store.catalog();
    let metadata = Value::Object(serde_json::Map::new());

    let marketing = catalog
        .create_project("Marketing site", metadata.clone())
        .unwrap();
    let mobile = catalog
        .create_project("Mobile app", metadata.clone())
        .unwrap();
    let _personal = catalog
        .create_project("Personal", metadata.clone())
        .unwrap();

    let landing = catalog
        .create_design(
            marketing.id,
            "Landing page",
            open_pencil_store::DesignKind::Design,
        )
        .unwrap();
    let launch = catalog
        .create_design(
            marketing.id,
            "Launch board",
            open_pencil_store::DesignKind::Board,
        )
        .unwrap();
    let q4 = catalog
        .create_design(
            marketing.id,
            "Q4 review deck",
            open_pencil_store::DesignKind::Slides,
        )
        .unwrap();
    let onboarding = catalog
        .create_design(
            mobile.id,
            "Onboarding flow",
            open_pencil_store::DesignKind::Design,
        )
        .unwrap();
    let app_deck = catalog
        .create_design(
            mobile.id,
            "Feature deck",
            open_pencil_store::DesignKind::Slides,
        )
        .unwrap();

    let fixture_bytes = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/circle-text.fig"),
    )
    .unwrap();
    let _ = store.save_document(landing.id, &fixture_bytes).unwrap();
    let _ = store
        .save_document(launch.id, &vec![0u8; 12 * 1024])
        .unwrap();
    let _ = store.save_document(q4.id, &vec![0u8; 240 * 1024]).unwrap();
    let _ = store
        .save_document(onboarding.id, &vec![0u8; 64 * 1024])
        .unwrap();
    let _ = store
        .save_document(app_deck.id, &vec![0u8; 96 * 1024])
        .unwrap();

    catalog.touch_design(landing.id).unwrap();
    catalog.touch_design(q4.id).unwrap();
    catalog.touch_design(launch.id).unwrap();
    catalog.touch_design(onboarding.id).unwrap();
}

fn write_ppm(
    dir: &Path,
    name: &str,
    buffer: &slint::SharedPixelBuffer<slint::Rgba8Pixel>,
) -> std::io::Result<()> {
    let header = format!("P6\n{} {}\n255\n", buffer.width(), buffer.height());
    let mut output = Vec::with_capacity(header.len() + buffer.as_bytes().len() / 4 * 3);
    output.extend_from_slice(header.as_bytes());
    for pixel in buffer.as_bytes().as_chunks::<4>().0 {
        output.extend_from_slice(&pixel[..3]);
    }
    std::fs::write(dir.join(format!("{name}.ppm")), output)
}

#[test]
fn headless_screenshots_render_for_library_and_editor() {
    init_snapshot_backend();
    let dir = tempfile::tempdir().unwrap();
    seed_library(dir.path());

    let app = AppController::new_inline(dir.path()).unwrap();
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();
    window.show().unwrap();
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));

    let snapshot_dir = std::env::var_os("OPEN_PENCIL_SNAPSHOT_DIR").map(std::path::PathBuf::from);

    // Light library view.
    actions.invoke_theme_mode_changed(ThemePreference::Light);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
    assert_eq!(state.get_projects().row_count(), 3);
    assert_eq!(state.get_designs().row_count(), 5);
    let light_library = window.window().take_snapshot().unwrap();
    assert!(light_library.width() > 600 && light_library.height() > 400);
    assert!(
        light_library
            .as_bytes()
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[3] > 0)
    );
    if let Some(out_dir) = &snapshot_dir {
        write_ppm(out_dir, "ui-library-light", &light_library).unwrap();
    }

    if let Some(list_view) = ElementHandle::find_by_accessible_label(window, "List view").next() {
        list_view.invoke_accessible_default_action();
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
        let list_shot = window.window().take_snapshot().unwrap();
        if let Some(out_dir) = &snapshot_dir {
            write_ppm(out_dir, "ui-library-list-light", &list_shot).unwrap();
        }
        if let Some(grid_view) = ElementHandle::find_by_accessible_label(window, "Grid view").next()
        {
            grid_view.invoke_accessible_default_action();
            i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
        }
    }

    // Dark library view.
    actions.invoke_theme_mode_changed(ThemePreference::Dark);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
    let dark_library = window.window().take_snapshot().unwrap();
    assert_ne!(light_library.as_bytes(), dark_library.as_bytes());
    if let Some(out_dir) = &snapshot_dir {
        write_ppm(out_dir, "ui-library-dark", &dark_library).unwrap();
    }

    // Editor shell (dark) and light variant.
    let landing_id = state
        .get_designs()
        .iter()
        .find(|design| design.name.as_str() == "Landing page")
        .map(|design| design.id.clone())
        .unwrap();
    actions.invoke_open_design(landing_id);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
    assert!(state.get_editor_open());
    assert_eq!(state.get_editor_design_name().as_str(), "Landing page");

    let editor_empty_dark = window.window().take_snapshot().unwrap();
    if let Some(out_dir) = &snapshot_dir {
        write_ppm(out_dir, "ui-editor-empty-dark", &editor_empty_dark).unwrap();
    }
    actions.invoke_theme_mode_changed(ThemePreference::Light);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
    let editor_empty_light = window.window().take_snapshot().unwrap();
    if let Some(out_dir) = &snapshot_dir {
        write_ppm(out_dir, "ui-editor-empty-light", &editor_empty_light).unwrap();
    }
    actions.invoke_theme_mode_changed(ThemePreference::Dark);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));

    // Create a shape in the editor so the screenshot shows a live edited document.
    actions.invoke_set_tool(4);
    actions.invoke_canvas_pressed(300.0, 220.0, 0);
    actions.invoke_canvas_dragged(380.0, 290.0);
    actions.invoke_canvas_released(460.0, 320.0, 0);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
    assert!(state.get_has_selection());
    assert_eq!(state.get_active_tool(), 0);
    let editor_dark = window.window().take_snapshot().unwrap();
    assert!(
        editor_dark.width() > 600
            && editor_dark
                .as_bytes()
                .as_chunks::<4>()
                .0
                .iter()
                .any(|px| px[3] > 0)
    );
    if let Some(out_dir) = &snapshot_dir {
        write_ppm(out_dir, "ui-editor-dark", &editor_dark).unwrap();
    }

    actions.invoke_theme_mode_changed(ThemePreference::Light);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
    let editor_light = window.window().take_snapshot().unwrap();
    assert_ne!(editor_dark.as_bytes(), editor_light.as_bytes());
    if let Some(out_dir) = &snapshot_dir {
        write_ppm(out_dir, "ui-editor-light", &editor_light).unwrap();
    }

    // Dark project view for the side-by-side dark screenshot of a selected project with cards.
    actions.invoke_close_editor();
    actions.invoke_theme_mode_changed(ThemePreference::Dark);
    let projects = state.get_projects();
    let marketing_id = projects
        .iter()
        .find(|project| project.name.as_str() == "Marketing site")
        .map(|project| project.id.clone())
        .unwrap();
    actions.invoke_select_section(marketing_id);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
    let project_dark = window.window().take_snapshot().unwrap();
    if let Some(out_dir) = &snapshot_dir {
        write_ppm(out_dir, "ui-project-dark", &project_dark).unwrap();
    }

    // Material component gallery and a modal dialog for visual review of the design system.
    let gallery = MaterialGalleryWindow::new().unwrap();
    gallery
        .window()
        .set_size(slint::LogicalSize::new(760.0, 640.0));
    gallery.show().unwrap();
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
    let gallery_shot = gallery.window().take_snapshot().unwrap();
    assert!(gallery_shot.width() > 500);
    if let Some(out_dir) = &snapshot_dir {
        write_ppm(out_dir, "ui-gallery-light", &gallery_shot).unwrap();
    }

    gallery.set_dialog_open(true);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
    let dialog_shot = gallery.window().take_snapshot().unwrap();
    if let Some(out_dir) = &snapshot_dir {
        write_ppm(out_dir, "ui-dialog-light", &dialog_shot).unwrap();
    }
}

#[test]
fn headless_screenshots_render_gradient_stroke_and_text_inspector() {
    init_snapshot_backend();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path()).unwrap();
    let window = app.window();
    window
        .window()
        .set_size(slint::LogicalSize::new(1440.0, 1100.0));
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();
    window.show().unwrap();
    let settle = || i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
    settle();

    let snapshot_dir = std::env::var_os("OPEN_PENCIL_SNAPSHOT_DIR").map(std::path::PathBuf::from);
    actions.invoke_create_project("Visual".into());
    actions.invoke_create_design("Inspector".into(), DocKind::Design);
    let design_id = state.get_designs().row_data(0).unwrap().id;
    actions.invoke_open_design(design_id);
    actions.invoke_theme_mode_changed(ThemePreference::Dark);
    settle();

    // A rounded rectangle with a linear gradient, three stops, and a thick stroke.
    actions.invoke_set_tool(4);
    actions.invoke_canvas_pressed(140.0, 160.0, 0);
    actions.invoke_canvas_dragged(280.0, 250.0);
    actions.invoke_canvas_dragged(460.0, 360.0);
    actions.invoke_canvas_released(460.0, 360.0, 0);
    actions.invoke_rename_selected("Hero card".into());
    actions.invoke_set_selected_corner_radius("20".into());
    actions.invoke_set_selected_fill_kind(UiFillKind::Linear);
    actions.invoke_set_selected_gradient_stop(0, "#ff6b6b".into(), "0".into());
    actions.invoke_set_selected_gradient_stop(1, "#4f6bff".into(), "100".into());
    actions.invoke_set_selected_gradient_stop_enabled(2, true);
    actions.invoke_set_selected_gradient_stop(2, "#ffd166".into(), "55".into());
    actions.invoke_set_selected_gradient_angle("35".into());
    actions.invoke_set_selected_stroke_enabled(true);
    actions.invoke_set_selected_stroke_color("#1f2937".into());
    actions.invoke_set_selected_stroke_width("5".into());
    actions.invoke_set_selected_rotation("12".into());
    settle();
    assert!(
        (state.get_selection_overlay_rotation() - 12.0).abs() < 0.01,
        "overlay rotation was {}",
        state.get_selection_overlay_rotation()
    );

    let dark_shot = window.window().take_snapshot().unwrap();
    assert!(dark_shot.width() > 1000 && dark_shot.height() > 900);
    assert!(
        dark_shot
            .as_bytes()
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[3] > 0)
    );
    if let Some(out_dir) = &snapshot_dir {
        write_ppm(out_dir, "ui-inspector-gradient-dark", &dark_shot).unwrap();
    }

    // Multi-line typography node selected in the light theme.
    actions.invoke_set_tool(9);
    actions.invoke_canvas_pressed(140.0, 470.0, 0);
    actions.invoke_canvas_dragged(300.0, 520.0);
    actions.invoke_canvas_released(460.0, 560.0, 0);
    actions.invoke_rename_selected("Headline".into());
    actions.invoke_set_selected_text("OpenPencil\nGradient & Stroke".into());
    actions.invoke_set_selected_text_style("34".into(), "700".into());
    actions.invoke_theme_mode_changed(ThemePreference::Light);
    settle();

    let light_shot = window.window().take_snapshot().unwrap();
    assert!(light_shot.width() > 1000 && light_shot.height() > 900);
    assert!(
        light_shot
            .as_bytes()
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[3] > 0)
    );
    if let Some(out_dir) = &snapshot_dir {
        write_ppm(out_dir, "ui-inspector-text-light", &light_shot).unwrap();
    }
}

#[test]
fn headless_screenshot_renders_inline_text_editor() {
    init_snapshot_backend();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path()).unwrap();
    let window = app.window();
    window
        .window()
        .set_size(slint::LogicalSize::new(1280.0, 900.0));
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();
    window.show().unwrap();
    let settle = || i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
    settle();

    actions.invoke_create_project("Inline".into());
    actions.invoke_create_design("Overlay".into(), DocKind::Design);
    let design_id = state.get_designs().row_data(0).unwrap().id;
    actions.invoke_open_design(design_id);
    actions.invoke_theme_mode_changed(ThemePreference::Light);
    actions.invoke_set_tool(9);
    actions.invoke_canvas_pressed(320.0, 280.0, 0);
    actions.invoke_canvas_released(320.0, 280.0, 0);
    actions.invoke_set_selected_text("Inline editing".into());
    actions.invoke_set_selected_text_style("28".into(), "600".into());
    actions.invoke_set_selected_text_align("Center".into());
    actions.invoke_set_selected_text_letter_spacing("1".into());
    actions.invoke_start_inline_edit();
    actions.invoke_inline_edit_selection_changed(0, 6);
    settle();
    assert!(state.get_inline_edit_active());
    assert!(state.get_inline_edit_selection_rects().row_count() >= 1);
    let editor = ElementHandle::find_by_accessible_label(window, "Inline text editor")
        .next()
        .unwrap();
    assert_eq!(
        editor.accessible_value().unwrap().as_str(),
        "Inline editing"
    );

    let editing = window.window().take_snapshot().unwrap();
    assert!(editing.width() > 1000 && editing.height() > 700);
    assert!(
        editing
            .as_bytes()
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel[3] > 0)
    );

    window
        .window()
        .dispatch_event(WindowEvent::KeyPressed { text: "X".into() });
    window
        .window()
        .dispatch_event(WindowEvent::KeyReleased { text: "X".into() });
    settle();
    assert_eq!(state.get_inline_edit_text().as_str(), "X editing");
    window.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Escape.into(),
    });
    window.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Escape.into(),
    });
    settle();
    assert!(!state.get_inline_edit_active());
    assert_eq!(state.get_selection_text_edit().as_str(), "Inline editing");
    let idle = window.window().take_snapshot().unwrap();
    let changed_pixels = editing
        .as_bytes()
        .as_chunks::<4>()
        .0
        .iter()
        .zip(idle.as_bytes().as_chunks::<4>().0.iter())
        .filter(|(left, right)| left != right)
        .count();
    assert!(
        changed_pixels > 200,
        "inline editor overlay should change rendered pixels, changed {changed_pixels}"
    );

    if let Some(out_dir) =
        std::env::var_os("OPEN_PENCIL_SNAPSHOT_DIR").map(std::path::PathBuf::from)
    {
        write_ppm(&out_dir, "ui-inline-text-light", &editing).unwrap();
    }
}

#[test]
fn headless_screenshot_renders_question_dialog() {
    init_snapshot_backend();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path()).unwrap();
    let window = app.window();
    window
        .window()
        .set_size(slint::LogicalSize::new(1280.0, 800.0));
    window.show().unwrap();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();
    actions.invoke_theme_mode_changed(ThemePreference::Dark);
    actions.invoke_create_project("Question".into());
    actions.invoke_create_design("Inline".into(), DocKind::Design);
    let design_id = state.get_designs().row_data(0).unwrap().id;
    actions.invoke_open_design(design_id);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
    let ai_tab = ElementHandle::find_by_accessible_label(window, "AI")
        .next()
        .expect("AI tab");
    ai_tab.invoke_accessible_default_action();
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
    app.enqueue_question(QuestionRequest {
        id: QuestionId::new(1),
        turn: 0,
        question: Question::ToolPermission {
            session_id: "session-1".to_owned(),
            request_id: JsonRpcId::Number(1),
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
    });
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
    assert!(state.get_question_open());
    assert!(
        ElementHandle::find_by_accessible_label(window, "Allow once")
            .next()
            .is_some()
    );
    let shot = window.window().take_snapshot().unwrap();
    if let Some(out_dir) =
        std::env::var_os("OPEN_PENCIL_SNAPSHOT_DIR").map(std::path::PathBuf::from)
    {
        write_ppm(&out_dir, "ui-question-dark", &shot).unwrap();
    }
}

#[test]
fn inline_elicitation_wizard_groups_fields_and_advances() {
    init_snapshot_backend();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path()).unwrap();
    let window = app.window();
    window
        .window()
        .set_size(slint::LogicalSize::new(1280.0, 800.0));
    window.show().unwrap();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();
    actions.invoke_theme_mode_changed(ThemePreference::Dark);
    actions.invoke_create_project("Question".into());
    actions.invoke_create_design("Wizard".into(), DocKind::Design);
    let design_id = state.get_designs().row_data(0).unwrap().id;
    actions.invoke_open_design(design_id);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
    let ai_tab = ElementHandle::find_by_accessible_label(window, "AI")
        .next()
        .expect("AI tab");
    ai_tab.invoke_accessible_default_action();
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
    let option_field =
        |key: &str, label: &str, id: &str, options: &[(&str, &str)]| ElicitationField {
            id: id.to_owned(),
            key: key.to_owned(),
            label: label.to_owned(),
            description: None,
            required: true,
            secret: false,
            kind: ElicitationFieldKind::String {
                min_length: 0,
                max_length: 4096,
                format: None,
                options: Some(
                    options
                        .iter()
                        .map(|(value, title)| ElicitationOption {
                            value: (*value).to_owned(),
                            title: (*title).to_owned(),
                            description: None,
                        })
                        .collect(),
                ),
                default: None,
            },
        };
    let other_field = |key: &str, label: &str, id: &str| ElicitationField {
        id: id.to_owned(),
        key: key.to_owned(),
        label: label.to_owned(),
        description: Some("Type your own answer".to_owned()),
        required: false,
        secret: false,
        kind: ElicitationFieldKind::String {
            min_length: 0,
            max_length: 4096,
            format: None,
            options: None,
            default: None,
        },
    };
    app.enqueue_question(QuestionRequest {
        id: QuestionId::new(9),
        turn: 0,
        question: Question::Elicitation {
            request_id: JsonRpcId::Number(9),
            session_id: "session-1".to_owned(),
            tool_call_id: None,
            message: "Questions".to_owned(),
            schema: ElicitationForm {
                title: Some("Additional information requested".to_owned()),
                description: Some(
                    "Choose the scope and interface language for the mockup.".to_owned(),
                ),
                fields: vec![
                    option_field(
                        "scope",
                        "Design scope",
                        "f0",
                        &[
                            ("recommended", "3 breakpoints + design system (Recommended)"),
                            ("desktop-mobile", "Desktop + Mobile"),
                        ],
                    ),
                    other_field("scope_other", "Design scope (other)", "f1"),
                    option_field(
                        "language",
                        "Interface language",
                        "f2",
                        &[("ru", "Русский (Recommended)"), ("en", "English")],
                    ),
                    other_field("language_other", "Interface language (other)", "f3"),
                ],
            },
            schema_hash: String::new(),
        },
    });
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
    assert_eq!(state.get_question_group_count(), 2);
    assert!(
        ElementHandle::find_by_accessible_label(
            window,
            "3 breakpoints + design system (Recommended)"
        )
        .next()
        .is_some()
    );
    assert!(
        ElementHandle::find_by_accessible_label(window, "English")
            .next()
            .is_none()
    );
    let shot = window.window().take_snapshot().unwrap();
    if let Some(out_dir) =
        std::env::var_os("OPEN_PENCIL_SNAPSHOT_DIR").map(std::path::PathBuf::from)
    {
        write_ppm(&out_dir, "ui-question-elicitation-dark", &shot).unwrap();
    }
    let first = ElementHandle::find_by_accessible_label(
        window,
        "3 breakpoints + design system (Recommended)",
    )
    .next()
    .unwrap();
    first.invoke_accessible_default_action();
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
    assert!(
        ElementHandle::find_by_accessible_label(window, "English")
            .next()
            .is_some()
    );
    assert!(
        ElementHandle::find_by_accessible_label(
            window,
            "3 breakpoints + design system (Recommended)"
        )
        .next()
        .is_none()
    );
}

#[test]
fn headless_screenshot_renders_selection_handles() {
    init_snapshot_backend();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path()).unwrap();
    let window = app.window();
    window
        .window()
        .set_size(slint::LogicalSize::new(1280.0, 900.0));
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();
    window.show().unwrap();
    let settle = || i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
    settle();

    actions.invoke_create_project("Selection".into());
    actions.invoke_create_design("Handles".into(), DocKind::Design);
    let design_id = state.get_designs().row_data(0).unwrap().id;
    actions.invoke_open_design(design_id);
    actions.invoke_theme_mode_changed(ThemePreference::Light);
    actions.invoke_set_tool(4);
    actions.invoke_canvas_pressed(320.0, 240.0, 0);
    actions.invoke_canvas_dragged(440.0, 320.0);
    actions.invoke_canvas_released(560.0, 400.0, 0);
    actions.invoke_set_selected_rotation("24".into());
    settle();
    assert!(state.get_selection_overlay_active());
    assert!((state.get_selection_overlay_rotation() - 24.0).abs() < 0.01);

    let selected = window.window().take_snapshot().unwrap();
    assert!(selected.width() > 1000 && selected.height() > 700);
    assert!(
        selected
            .as_bytes()
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel[3] > 0)
    );

    actions.invoke_select_none();
    settle();
    let deselected = window.window().take_snapshot().unwrap();
    let changed_pixels = selected
        .as_bytes()
        .as_chunks::<4>()
        .0
        .iter()
        .zip(deselected.as_bytes().as_chunks::<4>().0.iter())
        .filter(|(left, right)| left != right)
        .count();
    assert!(
        changed_pixels > 200,
        "selection handles should draw visibly, changed {changed_pixels} pixels"
    );

    if let Some(out_dir) =
        std::env::var_os("OPEN_PENCIL_SNAPSHOT_DIR").map(std::path::PathBuf::from)
    {
        write_ppm(&out_dir, "ui-selection-handles-light", &selected).unwrap();
    }
}

#[test]
fn canvas_pans_with_mouse_drag_space_and_wheel() {
    init_no_event_loop();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path()).unwrap();
    let window = app.window();
    window
        .window()
        .set_size(slint::LogicalSize::new(1280.0, 800.0));
    window.show().unwrap();
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();
    actions.invoke_create_design("Pan".into(), DocKind::Design);
    let design_id = state.get_designs().row_data(0).unwrap().id;
    actions.invoke_open_design(design_id);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));

    let tick_x = || {
        state
            .get_ruler_ticks_x()
            .iter()
            .map(|tick| (tick.label.to_string(), tick.offset))
            .collect::<Vec<_>>()
    };
    let app_window = window.window();
    let drag = |from: (f32, f32), to: (f32, f32)| {
        app_window.dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(from.0, from.1),
        });
        app_window.dispatch_event(slint::platform::WindowEvent::PointerPressed {
            position: slint::LogicalPosition::new(from.0, from.1),
            button: PointerEventButton::Left,
        });
        app_window.dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(to.0, to.1),
        });
        app_window.dispatch_event(slint::platform::WindowEvent::PointerReleased {
            position: slint::LogicalPosition::new(to.0, to.1),
            button: PointerEventButton::Left,
        });
        app.poll_backend();
    };

    actions.invoke_set_tool(16);
    let before = tick_x();
    drag((700.0, 400.0), (760.0, 430.0));
    let after_hand = tick_x();
    assert_ne!(after_hand, before, "hand tool should pan the canvas");

    actions.invoke_set_tool(0);
    app_window.dispatch_event(slint::platform::WindowEvent::KeyPressed {
        text: Key::Space.into(),
    });
    drag((700.0, 400.0), (740.0, 400.0));
    app_window.dispatch_event(slint::platform::WindowEvent::KeyReleased {
        text: Key::Space.into(),
    });
    let after_space = tick_x();
    assert_ne!(after_space, after_hand, "space drag should pan the canvas");

    app_window.dispatch_event(slint::platform::WindowEvent::PointerScrolled {
        position: slint::LogicalPosition::new(700.0, 400.0),
        delta_x: -40.0,
        delta_y: 0.0,
    });
    app.poll_backend();
    let after_wheel = tick_x();
    assert_ne!(after_wheel, after_space, "wheel should pan the canvas");

    let zoom_percent = || -> f32 {
        state
            .get_editor_zoom_label()
            .trim_end_matches('%')
            .parse()
            .unwrap_or_default()
    };
    let before_zoom = zoom_percent();
    actions.invoke_canvas_scrolled(700.0, 400.0, 0.0, -120.0, true, false);
    app.poll_backend();
    let zoomed_in = zoom_percent();
    assert!(zoomed_in > before_zoom, "ctrl+scroll up should zoom in");
    actions.invoke_canvas_scrolled(700.0, 400.0, 0.0, 120.0, true, false);
    app.poll_backend();
    let zoomed_out = zoom_percent();
    assert!(zoomed_out < zoomed_in, "ctrl+scroll down should zoom out");
}

#[test]
fn tab_bar_plus_creates_and_opens_design() {
    init_no_event_loop();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path()).unwrap();
    let window = app.window();
    window.show().unwrap();
    let state = window.global::<AppState>();
    let plus = ElementHandle::find_by_accessible_label(window, "New tab")
        .next()
        .expect("new tab button");
    plus.mock_single_click(PointerEventButton::Left);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
    assert_eq!(state.get_designs().row_count(), 1);
    assert_eq!(
        state.get_designs().row_data(0).unwrap().name.as_str(),
        "Untitled design"
    );
    assert!(state.get_editor_open());
}

#[test]
fn tab_bar_keeps_multiple_open_tabs_and_switches_closes() {
    init_no_event_loop();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path()).unwrap();
    let window = app.window();
    window.show().unwrap();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();
    actions.invoke_new_design_tab();
    let first_id = state.get_designs().row_data(0).unwrap().id;
    actions.invoke_new_design_tab();
    assert_eq!(state.get_designs().row_count(), 2);
    assert_eq!(state.get_open_tabs().row_count(), 2);
    let active_id = state.get_editor_design_id();
    assert_ne!(active_id.as_str(), first_id.as_str());
    assert_eq!(state.get_open_tabs().row_data(1).unwrap().id, active_id);

    actions.invoke_open_tab(first_id.clone());
    assert_eq!(state.get_editor_design_id().as_str(), first_id.as_str());
    assert_eq!(state.get_open_tabs().row_count(), 2);
    assert!(state.get_open_tabs().row_data(0).unwrap().active);

    actions.invoke_close_tab(first_id.clone());
    assert_eq!(state.get_open_tabs().row_count(), 1);
    assert_eq!(state.get_editor_design_id(), active_id);
    actions.invoke_close_tab(active_id);
    assert_eq!(state.get_open_tabs().row_count(), 0);
    assert!(!state.get_editor_open());
}

#[test]
fn tab_bar_plus_pointer_click_opens_new_design_in_worker_mode() {
    init_no_event_loop();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::with_data_dir(dir.path()).unwrap();
    let window = app.window();
    window
        .window()
        .set_size(slint::LogicalSize::new(1280.0, 800.0));
    window.show().unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        app.poll_backend();
        if app.snapshot().is_some() {
            break;
        }
        assert!(Instant::now() < deadline, "worker did not load in time");
        std::thread::sleep(Duration::from_millis(5));
    }
    let state = window.global::<AppState>();
    let app_window = window.window();
    let position = slint::LogicalPosition::new(59.0, 17.0);
    app_window.dispatch_event(WindowEvent::PointerMoved { position });
    app_window.dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    app_window.dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        app.poll_backend();
        if state.get_editor_open() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "plus click did not open a new design"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(state.get_designs().row_count(), 1);
    assert_eq!(
        state.get_designs().row_data(0).unwrap().name.as_str(),
        "Untitled design"
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        app.poll_backend();
        if state.get_canvas_ready() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "background render did not finish"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn worker_mode_opens_psd_and_renders_in_background() {
    use open_pencil_graph::{Color, Document, DocumentKind, NodeKind, Paint, Transform};

    init_no_event_loop();
    let dir = tempfile::tempdir().unwrap();
    let mut document = Document::new_named(DocumentKind::Design, "PSD source");
    let page = document.default_page().unwrap();
    let frame = document
        .create_node(Some(page), NodeKind::Frame, "Canvas")
        .unwrap()
        .0;
    document
        .set_transform(frame, Transform::new(0.0, 0.0, 64.0, 48.0))
        .unwrap();
    let card = document
        .create_node(Some(frame), NodeKind::Rectangle, "Card")
        .unwrap()
        .0;
    document
        .set_transform(card, Transform::new(8.0, 8.0, 32.0, 24.0))
        .unwrap();
    document
        .set_fills(card, vec![Paint::solid(Color::from_rgb8(30, 80, 200))])
        .unwrap();
    let psd =
        crate::LibraryCore::export_document_data(&document, open_pencil_io::DocumentFormat::Psd)
            .unwrap();
    let psd_path = dir.path().join("sample.psd");
    std::fs::write(&psd_path, psd).unwrap();

    let app = AppController::with_data_dir(dir.path().join("library")).unwrap();
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.poll_backend();
        if app.snapshot().is_some() {
            break;
        }
        assert!(Instant::now() < deadline, "worker did not load in time");
        std::thread::sleep(Duration::from_millis(5));
    }
    actions.invoke_open_document_path(psd_path.to_string_lossy().as_ref().into());
    loop {
        app.poll_backend();
        if state.get_editor_open() && state.get_canvas_ready() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "PSD document did not open and render in time"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(state.get_editor_design_name().as_str(), "sample");
    assert!(state.get_layers().row_count() > 1);
    assert!(state.get_canvas_image().size().width > 0);
}

#[test]
fn layer_rows_toggle_children_visibility() {
    init_no_event_loop();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path()).unwrap();
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();
    actions.invoke_create_design("Layers".into(), DocKind::Design);
    let design_id = state.get_designs().row_data(0).unwrap().id;
    actions.invoke_open_design(design_id);
    for (x, y) in [(20.0, 20.0), (80.0, 80.0)] {
        actions.invoke_set_tool(4);
        actions.invoke_canvas_pressed(x, y, 0);
        actions.invoke_canvas_dragged(x + 40.0, y + 40.0);
        actions.invoke_canvas_released(x + 40.0, y + 40.0, 0);
    }
    actions.invoke_select_all_nodes();
    actions.invoke_group_selection();
    let layers = state.get_layers();
    let group = layers
        .iter()
        .find(|layer| !layer.is_page && layer.has_children)
        .expect("group layer");
    assert!(group.expanded);
    let before = layers.row_count();
    actions.invoke_toggle_layer_expanded(group.id.clone());
    let collapsed = state.get_layers();
    assert!(collapsed.row_count() < before);
    let group = collapsed
        .iter()
        .find(|layer| layer.id == group.id)
        .expect("collapsed group");
    assert!(!group.expanded);
    actions.invoke_toggle_layer_expanded(group.id.clone());
    assert_eq!(state.get_layers().row_count(), before);
}

#[test]
fn design_system_panel_collects_and_edits_document_assets() {
    init_no_event_loop();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path()).unwrap();
    let window = app.window();
    window.show().unwrap();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();
    actions.invoke_create_design("System".into(), DocKind::Design);
    let design_id = state.get_designs().row_data(0).unwrap().id;
    actions.invoke_open_design(design_id);
    actions.invoke_set_tool(4);
    actions.invoke_canvas_pressed(20.0, 20.0, 0);
    actions.invoke_canvas_dragged(120.0, 100.0);
    actions.invoke_canvas_released(120.0, 100.0, 0);
    actions.invoke_set_selected_fill("#2563EB".into());
    actions.invoke_set_tool(9);
    actions.invoke_canvas_pressed(40.0, 140.0, 0);
    actions.invoke_canvas_released(40.0, 140.0, 0);
    actions.invoke_set_design_system_open(true);
    assert!(
        state
            .get_design_colors()
            .iter()
            .any(|color| color.hex == "#2563EB")
    );
    assert!(state.get_design_fonts().row_count() > 0);

    actions.invoke_select_all_nodes();
    actions.invoke_create_component_from_selection();
    assert!(state.get_design_components().row_count() >= 1);
    let component = state.get_design_components().row_data(0).unwrap();
    let before = state.get_layers().row_count();
    actions.invoke_insert_component_instance(component.id.clone());
    assert!(state.get_layers().row_count() > before);

    actions.invoke_create_variable_collection("Tokens".into());
    actions.invoke_create_variable("Brand".into(), 0);
    assert_eq!(state.get_variables().row_count(), 1);
    let variable = state.get_variables().row_data(0).unwrap();
    assert_eq!(variable.name.as_str(), "Brand");
    actions.invoke_set_variable_value(variable.id.clone(), "#FF0000".into());
    let variable = state.get_variables().row_data(0).unwrap();
    assert_eq!(variable.value.as_str(), "#FF0000");
    actions.invoke_select_all_nodes();
    actions.invoke_apply_variable(variable.id.clone());
    let selected = app.active_selected_node().expect("selected layer");
    assert!(selected.bound_variables.contains_key("fills.0.color"));
    actions.invoke_delete_variable(variable.id);
    assert_eq!(state.get_variables().row_count(), 0);
}
