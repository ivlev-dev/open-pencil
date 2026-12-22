//! Headless Slint tests: instantiate the Material gallery and the application window through
//! `i-slint-backend-testing` and exercise properties, accessible actions, and controller wiring.

use std::path::Path;
use std::time::{Duration, Instant};

use i_slint_backend_testing::ElementHandle;
use open_pencil_store::Store;
use serde_json::Value;
use slint::platform::PointerEventButton;
use slint::{ComponentHandle, Model};

use crate::{
    AppActions, AppController, AppState, DocKind, FillKind as UiFillKind, MaterialGalleryWindow,
    Theme, ThemePreference,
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
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(10));
    let confirm = ElementHandle::find_by_accessible_label(&gallery, "Confirm")
        .next()
        .unwrap();
    confirm.mock_single_click(PointerEventButton::Left);
    assert_eq!(gallery.get_dialog_confirms(), 1);
    assert!(!gallery.get_dialog_open());

    gallery.set_dialog_open(true);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(10));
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

    assert_eq!(state.get_section_title().as_str(), "Recent designs");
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
        assert_eq!(state.get_theme_mode(), ThemePreference::Dark);
        assert_eq!(
            window.global::<Theme>().get_preference(),
            ThemePreference::Dark
        );
        assert!(window.global::<Theme>().get_dark());
        assert_eq!(app.snapshot().unwrap().theme, crate::ThemeMode::Dark);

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
        assert_eq!(
            window.global::<Theme>().get_preference(),
            ThemePreference::Dark
        );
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
    let settle = || i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(10));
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

    // Create a design through the "New design" dialog.
    let new_design = ElementHandle::find_by_accessible_label(window, "New design")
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
    let back = ElementHandle::find_by_accessible_label(window, "Back to library")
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
    assert_eq!(state.get_section_title().as_str(), "Recent designs");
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
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(10));

    let snapshot_dir = std::env::var_os("OPEN_PENCIL_SNAPSHOT_DIR").map(std::path::PathBuf::from);

    // Light library view.
    actions.invoke_theme_mode_changed(ThemePreference::Light);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(10));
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

    // Dark library view.
    actions.invoke_theme_mode_changed(ThemePreference::Dark);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(10));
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
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(10));
    assert!(state.get_editor_open());
    assert_eq!(state.get_editor_design_name().as_str(), "Landing page");

    // Create a shape in the editor so the screenshot shows a live edited document.
    actions.invoke_set_tool(4);
    actions.invoke_canvas_pressed(300.0, 220.0, 0);
    actions.invoke_canvas_dragged(380.0, 290.0);
    actions.invoke_canvas_released(460.0, 320.0, 0);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(10));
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
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(10));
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
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(10));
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
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(10));
    let gallery_shot = gallery.window().take_snapshot().unwrap();
    assert!(gallery_shot.width() > 500);
    if let Some(out_dir) = &snapshot_dir {
        write_ppm(out_dir, "ui-gallery-light", &gallery_shot).unwrap();
    }

    gallery.set_dialog_open(true);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(10));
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
    let settle = || i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(10));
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
