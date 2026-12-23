use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use open_pencil_protocol::{
    IpcClient, IpcDiscovery, IpcRequest, IpcResponse, IpcServerConfig, UNAUTHORIZED,
};
use slint::{ComponentHandle, Model};

use crate::clipboard::{ClipboardBackend, ClipboardContent, InMemoryClipboard};
use crate::{AppActions, AppController, AppState, DocKind};

const WAIT: Duration = Duration::from_secs(5);

fn init() {
    i_slint_backend_testing::init_no_event_loop();
}

fn fixture(name: &str) -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn wait_until<F: FnMut() -> bool>(mut check: F) -> bool {
    let start = Instant::now();
    loop {
        if check() {
            return true;
        }
        if start.elapsed() > WAIT {
            return false;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn send_with_pump(
    app: &AppController,
    address: SocketAddr,
    token: Option<String>,
    request: IpcRequest,
) -> IpcResponse {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut client = IpcClient::connect(address, token.as_deref()).unwrap();
        let response = client.send(&request).unwrap();
        sender.send(response).unwrap();
    });
    let start = Instant::now();
    loop {
        app.poll_backend();
        if let Ok(response) = receiver.try_recv() {
            return response;
        }
        assert!(start.elapsed() < WAIT, "timed out waiting for IPC response");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn start_server(app: &AppController, dir: &std::path::Path) -> IpcDiscovery {
    let discovery_path = dir.join("ipc-discovery.json");
    app.start_ipc_with(
        IpcServerConfig::default()
            .with_address(SocketAddr::from(([127, 0, 0, 1], 0)))
            .with_discovery_path(&discovery_path),
    )
    .unwrap();
    assert_eq!(app.ipc_discovery_path(), Some(discovery_path.clone()));
    IpcDiscovery::load(&discovery_path).unwrap().unwrap()
}

fn open_sketch(app: &AppController) {
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();
    actions.invoke_create_project("Work".into());
    actions.invoke_create_design("Sketch".into(), DocKind::Design);
    let id = state.get_designs().row_data(0).unwrap().id;
    actions.invoke_open_design(id);
}

fn result_value(response: IpcResponse) -> serde_json::Value {
    match response {
        IpcResponse::Result { result } => result,
        other => panic!("expected result, got {other:?}"),
    }
}

#[test]
fn ipc_flow_serves_document_tree_selection_tools_history_save_and_export() {
    init();
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let app = AppController::new_inline(&data).unwrap();
    open_sketch(&app);
    let discovery = start_server(&app, dir.path());
    assert_eq!(app.ipc_address(), Some(discovery.address));

    let ping = send_with_pump(&app, discovery.address, None, IpcRequest::Ping);
    assert_eq!(
        ping,
        IpcResponse::Pong {
            protocol_version: open_pencil_protocol::PROTOCOL_VERSION
        }
    );

    let info = result_value(send_with_pump(
        &app,
        discovery.address,
        Some(discovery.token.clone()),
        IpcRequest::DocumentInfo,
    ));
    assert_eq!(info["name"], "Sketch");
    assert_eq!(info["kind"], "design");
    assert_eq!(info["page_count"], 1);
    assert_eq!(info["node_count"], 1);

    let created = result_value(send_with_pump(
        &app,
        discovery.address,
        Some(discovery.token.clone()),
        IpcRequest::ToolCall {
            name: "create_node".to_owned(),
            arguments: serde_json::json!({
                "kind": "rectangle",
                "name": "From IPC",
                "x": 10.0,
                "y": 20.0,
                "width": 80.0,
                "height": 40.0
            }),
        },
    ));
    let node_id = created["id"].as_str().unwrap().to_owned();
    assert_eq!(created["name"], "From IPC");
    let info = result_value(send_with_pump(
        &app,
        discovery.address,
        Some(discovery.token.clone()),
        IpcRequest::DocumentInfo,
    ));
    assert_eq!(info["node_count"], 2);
    assert_eq!(info["selection"][0], node_id.as_str());
    let layers = app.window().global::<AppState>().get_layers();
    assert!(layers.iter().any(|layer| layer.name == "From IPC"));

    let selection = result_value(send_with_pump(
        &app,
        discovery.address,
        Some(discovery.token.clone()),
        IpcRequest::Selection,
    ));
    assert_eq!(selection["ids"][0], node_id.as_str());
    let selected = result_value(send_with_pump(
        &app,
        discovery.address,
        Some(discovery.token.clone()),
        IpcRequest::SelectNodes {
            ids: vec![node_id.clone()],
        },
    ));
    assert_eq!(selected["ids"][0], node_id.as_str());

    let tool = result_value(send_with_pump(
        &app,
        discovery.address,
        Some(discovery.token.clone()),
        IpcRequest::SetTool { index: 4 },
    ));
    assert_eq!(tool["index"], 4);
    assert_eq!(app.window().global::<AppState>().get_active_tool(), 4);

    let tree = result_value(send_with_pump(
        &app,
        discovery.address,
        Some(discovery.token.clone()),
        IpcRequest::Tree {
            page: None,
            depth: Some(1),
        },
    ));
    assert_eq!(tree["node_count"], 2);
    assert_eq!(tree["tree"]["name"], "Page 1");

    let undo = result_value(send_with_pump(
        &app,
        discovery.address,
        Some(discovery.token.clone()),
        IpcRequest::Undo,
    ));
    assert!(undo["can_redo"].as_bool().unwrap());
    let info = result_value(send_with_pump(
        &app,
        discovery.address,
        Some(discovery.token.clone()),
        IpcRequest::DocumentInfo,
    ));
    assert_eq!(info["node_count"], 1);
    let layers = app.window().global::<AppState>().get_layers();
    assert!(!layers.iter().any(|layer| layer.name == "From IPC"));

    let redo = result_value(send_with_pump(
        &app,
        discovery.address,
        Some(discovery.token.clone()),
        IpcRequest::Redo,
    ));
    assert!(redo["can_undo"].as_bool().unwrap());
    let info = result_value(send_with_pump(
        &app,
        discovery.address,
        Some(discovery.token.clone()),
        IpcRequest::DocumentInfo,
    ));
    assert_eq!(info["node_count"], 2);

    let saved = result_value(send_with_pump(
        &app,
        discovery.address,
        Some(discovery.token.clone()),
        IpcRequest::Save,
    ));
    assert_eq!(saved["name"], "Sketch");
    assert_eq!(
        app.window()
            .global::<AppState>()
            .get_status_message()
            .as_str(),
        "Document saved."
    );

    let png_path = dir.path().join("export.png");
    let exported = result_value(send_with_pump(
        &app,
        discovery.address,
        Some(discovery.token.clone()),
        IpcRequest::Export {
            format: "png".to_owned(),
            path: Some(png_path.display().to_string()),
            page: None,
        },
    ));
    assert_eq!(exported["format"], "png");
    assert_eq!(exported["path"], png_path.display().to_string());
    assert!(std::fs::read(&png_path).unwrap().starts_with(b"\x89PNG"));
    app.poll_backend();
    assert_eq!(
        app.window()
            .global::<AppState>()
            .get_status_message()
            .as_str(),
        format!("Exported to {}.", png_path.display())
    );

    let svg_path = dir.path().join("export.svg");
    let exported = result_value(send_with_pump(
        &app,
        discovery.address,
        Some(discovery.token.clone()),
        IpcRequest::Export {
            format: "svg".to_owned(),
            path: Some(svg_path.display().to_string()),
            page: None,
        },
    ));
    assert_eq!(exported["format"], "svg");
    assert!(std::fs::read_to_string(&svg_path).unwrap().contains("<svg"));
}

#[test]
fn ipc_open_document_loads_fixture_and_rejects_bad_requests() {
    init();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path().join("data")).unwrap();
    let discovery = start_server(&app, dir.path());
    let token = Some(discovery.token.clone());
    let opened = result_value(send_with_pump(
        &app,
        discovery.address,
        token.clone(),
        IpcRequest::OpenDocument {
            path: fixture("circle-text.fig").display().to_string(),
        },
    ));
    assert_eq!(
        opened["path"],
        fixture("circle-text.fig").display().to_string()
    );
    assert_eq!(
        app.window()
            .global::<AppState>()
            .get_editor_design_name()
            .as_str(),
        "circle-text"
    );
    assert!(
        app.window().global::<AppState>().get_layers().row_count() > 1,
        "opened document layers should be available"
    );

    let missing = send_with_pump(
        &app,
        discovery.address,
        token.clone(),
        IpcRequest::OpenDocument {
            path: String::new(),
        },
    );
    assert!(matches!(missing, IpcResponse::Error { .. }));
    let bad_tool = send_with_pump(
        &app,
        discovery.address,
        token.clone(),
        IpcRequest::ToolCall {
            name: "no_such_tool".to_owned(),
            arguments: serde_json::json!({}),
        },
    );
    assert!(matches!(bad_tool, IpcResponse::Error { .. }));
    let bad_tree = send_with_pump(
        &app,
        discovery.address,
        token,
        IpcRequest::Tree {
            page: Some("missing page".to_owned()),
            depth: None,
        },
    );
    assert!(matches!(bad_tree, IpcResponse::Error { .. }));
}

#[test]
fn ipc_rejects_missing_or_wrong_tokens() {
    init();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path().join("data")).unwrap();
    let discovery = start_server(&app, dir.path());
    {
        let mut client = IpcClient::connect(discovery.address, None).unwrap();
        let response = client.send(&IpcRequest::DocumentInfo).unwrap();
        match response {
            IpcResponse::Error { code, .. } => assert_eq!(code, UNAUTHORIZED),
            other => panic!("expected unauthorized, got {other:?}"),
        }
    }
    {
        let mut client = IpcClient::connect(discovery.address, Some("wrong")).unwrap();
        let response = client.send(&IpcRequest::Selection).unwrap();
        match response {
            IpcResponse::Error { code, .. } => assert_eq!(code, UNAUTHORIZED),
            other => panic!("expected unauthorized, got {other:?}"),
        }
    }
    let info = send_with_pump(
        &app,
        discovery.address,
        Some(discovery.token.clone()),
        IpcRequest::DocumentInfo,
    );
    assert!(matches!(info, IpcResponse::Error { .. }));
}

#[test]
fn clipboard_flow_copies_and_pastes_selection_text_and_png_in_memory() {
    init();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path().join("data")).unwrap();
    let memory = InMemoryClipboard::new();
    app.set_clipboard_backend(Box::new(memory.clone()));
    app.open_document_path(fixture("circle-text.fig"));
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();
    assert!(state.get_editor_open());
    let before = app.active_document().unwrap().node_count();
    actions.invoke_select_all_nodes();
    actions.invoke_copy_selection();
    let content = memory
        .content()
        .expect("clipboard should contain selection");
    assert!(content.nodes_json.is_some());
    assert!(content.plain_text.is_some());
    assert!(content.html.is_some());
    assert!(content.svg.is_some());
    assert!(content.png.is_some());
    assert_eq!(state.get_status_message().as_str(), "Copied to clipboard.");

    actions.invoke_paste_clipboard();
    assert_eq!(
        state.get_status_message().as_str(),
        "Pasted from clipboard."
    );
    let after = app.active_document().unwrap().node_count();
    assert!(after > before, "pasting nodes should add nodes");

    let mut memory_writer = memory.clone();
    memory_writer
        .write(&ClipboardContent {
            plain_text: Some("Hello from clipboard".to_owned()),
            ..ClipboardContent::default()
        })
        .unwrap();
    actions.invoke_paste_clipboard();
    let document = app.active_document().unwrap();
    assert!(document.nodes().any(|node| {
        node.text
            .as_deref()
            .is_some_and(|text| text.content.as_ref() == "Hello from clipboard")
    }));

    let image = open_pencil_render::RgbaImage::from_pixels(3, 2, vec![255; 24]).unwrap();
    memory_writer
        .write(&ClipboardContent {
            png: Some(image.to_png().unwrap()),
            ..ClipboardContent::default()
        })
        .unwrap();
    actions.invoke_paste_clipboard();
    let document = app.active_document().unwrap();
    assert!(document.nodes().any(|node| node.name.as_str() == "Image"));

    actions.invoke_cut_selection();
    assert_eq!(state.get_status_message().as_str(), "Cut to clipboard.");
}

#[test]
fn single_instance_forwards_deep_link_open_to_running_app() {
    init();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path().join("data")).unwrap();
    let discovery = start_server(&app, dir.path());
    let discovery_path = dir.path().join("ipc-discovery.json");
    let target = fixture("circle-text.fig");
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let result = crate::integration::forward_to_running_instance_at(&[target], &discovery_path);
        sender.send(result).unwrap();
    });
    let start = Instant::now();
    loop {
        app.poll_backend();
        if let Ok(result) = receiver.try_recv() {
            assert_eq!(result, Ok(true));
            break;
        }
        assert!(start.elapsed() < WAIT, "timed out forwarding deep link");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(discovery.address, app.ipc_address().unwrap());
    assert!(app.window().global::<AppState>().get_editor_open());
    assert_eq!(
        app.window()
            .global::<AppState>()
            .get_editor_design_name()
            .as_str(),
        "circle-text"
    );
}

#[test]
fn dropped_file_opens_document_without_display() {
    init();
    let dir = tempfile::tempdir().unwrap();
    let app = AppController::new_inline(dir.path().join("data")).unwrap();
    let window = app.window();
    let actions = window.global::<AppActions>();
    let state = window.global::<AppState>();
    let mut transfer = slint::DataTransfer::default();
    transfer.set_file_paths([fixture("circle-text.fig")]);
    actions.invoke_files_dropped(transfer);
    assert!(state.get_editor_open());
    assert_eq!(state.get_editor_design_name().as_str(), "circle-text");
    assert!(wait_until(|| state.get_layers().row_count() > 1));
}
