#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};

    use open_pencil_graph::{Color, Document, DocumentKind, NodeKind, Paint, Transform};
    use open_pencil_io::{DocumentFormat, read_document, write_document_as};
    use serde_json::Value;

    const PNG_SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];

    fn bin() -> &'static str {
        env!("CARGO_BIN_EXE_open-pencil")
    }

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(name)
    }

    fn fixture_str(name: &str) -> String {
        fixture(name).to_string_lossy().into_owned()
    }

    fn run(args: &[&str]) -> std::process::Output {
        Command::new(bin())
            .args(args)
            .output()
            .expect("open-pencil binary runs")
    }

    fn stdout_text(output: &std::process::Output) -> String {
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn stderr_text(output: &std::process::Output) -> String {
        String::from_utf8_lossy(&output.stderr).into_owned()
    }

    fn png_dimensions(bytes: &[u8]) -> (u32, u32) {
        assert!(bytes.starts_with(&PNG_SIGNATURE), "missing PNG signature");
        assert!(bytes.len() >= 24, "PNG is too short");
        let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        (width, height)
    }

    fn psd_bytes() -> Vec<u8> {
        let mut document = Document::new_named(DocumentKind::Design, "PSD CLI test");
        let page = document.default_page().unwrap();
        let frame = document
            .create_node(Some(page), NodeKind::Frame, "Canvas")
            .unwrap()
            .0;
        document
            .set_transform(frame, Transform::new(0.0, 0.0, 64.0, 48.0))
            .unwrap();
        document.set_clip_content(frame, true).unwrap();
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
        write_document_as(&document, DocumentFormat::Psd).unwrap()
    }

    #[test]
    fn version_and_info_commands() {
        let version = run(&["--version"]);
        assert!(version.status.success());
        let text = stdout_text(&version);
        assert!(text.contains("open-pencil"));
        assert!(text.contains(env!("CARGO_PKG_VERSION")));
        assert!(stderr_text(&version).is_empty());

        let version_sub = run(&["version"]);
        assert!(version_sub.status.success());
        assert_eq!(
            stdout_text(&version_sub).trim().split(' ').next(),
            Some("open-pencil")
        );

        let info_json = run(&["info", "--json"]);
        assert!(info_json.status.success());
        let value: Value = serde_json::from_str(&stdout_text(&info_json)).unwrap();
        assert_eq!(value["name"], "open-pencil");
        assert_eq!(value["protocol_version"], 1);
        assert!(value["mcp_protocol_version"].is_string());

        let info = run(&["info"]);
        assert!(info.status.success());
        assert!(stdout_text(&info).contains("protocol_version"));
        let formats = value["document_formats"].as_array().unwrap();
        assert!(formats.iter().any(|format| format == "svg"));
        assert!(formats.iter().any(|format| format == "psd"));
    }

    #[test]
    fn tree_prints_fixture_layers() {
        let input = fixture_str("slots.fig");
        let json = run(&["tree", &input, "--json"]);
        assert!(json.status.success(), "stderr: {}", stderr_text(&json));
        assert!(stderr_text(&json).is_empty());
        let value: Value = serde_json::from_str(&stdout_text(&json)).unwrap();
        assert!(value["node_count"].as_u64().unwrap() > 1);
        assert_eq!(value["tree"]["kind"], "canvas");
        assert!(value["tree"]["children"].is_array());

        let human = run(&["tree", &input, "--depth", "2"]);
        assert!(human.status.success(), "stderr: {}", stderr_text(&human));
        let text = stdout_text(&human);
        assert!(text.contains("[canvas]"));
        assert!(!text.trim().is_empty());
    }

    #[test]
    fn tree_reads_document_from_stdin() {
        let bytes = std::fs::read(fixture("slots.fig")).unwrap();
        let mut child = Command::new(bin())
            .args(["tree", "-", "--json"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn tree");
        child.stdin.take().unwrap().write_all(&bytes).unwrap();
        let output = child.wait_with_output().expect("tree exits");
        assert!(output.status.success(), "stderr: {}", stderr_text(&output));
        let value: Value = serde_json::from_str(&stdout_text(&output)).unwrap();
        assert!(value["node_count"].as_u64().unwrap() > 1);
        assert_eq!(value["tree"]["kind"], "canvas");
    }

    #[test]
    fn export_and_render_png_are_valid() {
        let dir = tempfile::tempdir().unwrap();
        let input = fixture_str("slots.fig");
        let out = dir.path().join("out.png");
        let output = run(&[
            "export",
            &input,
            "--format",
            "png",
            "--output",
            out.to_str().unwrap(),
            "--scale",
            "0.1",
            "--page",
            "0",
        ]);
        assert!(output.status.success(), "stderr: {}", stderr_text(&output));
        assert!(stderr_text(&output).is_empty());
        assert!(stdout_text(&output).is_empty());
        let bytes = std::fs::read(&out).unwrap();
        let (width, height) = png_dimensions(&bytes);
        assert!(width > 0 && height > 0);
        assert!(width <= 16384 && height <= 16384);

        let render_out = dir.path().join("render.png");
        let render = run(&[
            "render",
            &input,
            "--output",
            render_out.to_str().unwrap(),
            "--scale",
            "0.05",
        ]);
        assert!(render.status.success(), "stderr: {}", stderr_text(&render));
        let render_bytes = std::fs::read(&render_out).unwrap();
        let (render_width, render_height) = png_dimensions(&render_bytes);
        assert!(render_width > 0 && render_height > 0);

        let stdout_png = run(&[
            "export", &input, "--format", "png", "--output", "-", "--scale", "0.05",
        ]);
        assert!(
            stdout_png.status.success(),
            "stderr: {}",
            stderr_text(&stdout_png)
        );
        assert!(stdout_png.stdout.starts_with(&PNG_SIGNATURE));
        assert!(stderr_text(&stdout_png).is_empty());
    }

    #[test]
    fn export_convert_render_and_tree_support_svg() {
        let dir = tempfile::tempdir().unwrap();
        let input = fixture_str("slots.fig");
        let svg_out = dir.path().join("slots.svg");
        let exported = run(&[
            "export",
            &input,
            "--format",
            "svg",
            "--output",
            svg_out.to_str().unwrap(),
            "--page",
            "0",
            "--padding",
            "4",
        ]);
        assert!(
            exported.status.success(),
            "stderr: {}",
            stderr_text(&exported)
        );
        assert!(stdout_text(&exported).is_empty());
        let svg_bytes = std::fs::read(&svg_out).unwrap();
        let svg_text = String::from_utf8(svg_bytes.clone()).unwrap();
        assert!(svg_text.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
        assert!(svg_text.contains("<svg xmlns=\"http://www.w3.org/2000/svg\""));
        assert!(svg_text.contains("viewBox="));
        let roundtrip = read_document(&svg_bytes).expect("exported SVG imports");
        assert!(roundtrip.node_count() > 1);

        let stdout_svg = run(&["export", &input, "--format", "svg", "--output", "-"]);
        assert!(
            stdout_svg.status.success(),
            "stderr: {}",
            stderr_text(&stdout_svg)
        );
        assert!(stdout_svg.stdout.starts_with(b"<?xml"));

        let svg_input = dir.path().join("inline.svg");
        std::fs::write(
            &svg_input,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80">
  <rect id="Box" x="10" y="10" width="100" height="60" rx="8" fill="#ff0000" stroke="#0000ff" stroke-width="2"/>
  <text x="20" y="40" font-size="14" fill="#ffffff">Hi</text>
</svg>"##,
        )
        .unwrap();
        let svg_input_str = svg_input.to_string_lossy().into_owned();

        let tree = run(&["tree", &svg_input_str, "--json"]);
        assert!(tree.status.success(), "stderr: {}", stderr_text(&tree));
        let tree_value: Value = serde_json::from_str(&stdout_text(&tree)).unwrap();
        assert!(tree_value["node_count"].as_u64().unwrap() > 1);
        assert_eq!(tree_value["tree"]["kind"], "canvas");

        let fig_out = dir.path().join("from-svg.fig");
        let converted = run(&[
            "convert",
            &svg_input_str,
            "--output",
            fig_out.to_str().unwrap(),
        ]);
        assert!(
            converted.status.success(),
            "stderr: {}",
            stderr_text(&converted)
        );
        let fig_doc = read_document(&std::fs::read(&fig_out).unwrap()).unwrap();
        assert_eq!(fig_doc.kind(), DocumentKind::Design);
        assert!(fig_doc.node_count() > 1);
        assert!(fig_doc.nodes().any(|node| node.name.as_str() == "Box"));

        let png_out = dir.path().join("svg.png");
        let png = run(&[
            "export",
            &svg_input_str,
            "--format",
            "png",
            "--output",
            png_out.to_str().unwrap(),
        ]);
        assert!(png.status.success(), "stderr: {}", stderr_text(&png));
        let (width, height) = png_dimensions(&std::fs::read(&png_out).unwrap());
        assert_eq!((width, height), (120, 80));

        let render_out = dir.path().join("svg-render.png");
        let render = run(&[
            "render",
            &svg_input_str,
            "--output",
            render_out.to_str().unwrap(),
        ]);
        assert!(render.status.success(), "stderr: {}", stderr_text(&render));
        let (width, height) = png_dimensions(&std::fs::read(&render_out).unwrap());
        assert!(width > 0 && height > 0);

        let converted_svg = dir.path().join("converted.svg");
        let convert_to_svg = run(&[
            "convert",
            &input,
            "--output",
            converted_svg.to_str().unwrap(),
        ]);
        assert!(
            convert_to_svg.status.success(),
            "stderr: {}",
            stderr_text(&convert_to_svg)
        );
        let converted_text = std::fs::read_to_string(&converted_svg).unwrap();
        assert!(converted_text.contains("<svg"));
    }

    #[test]
    fn convert_roundtrip_between_fig_and_jam() {
        let dir = tempfile::tempdir().unwrap();
        let input = fixture_str("slots.fig");
        let jam = dir.path().join("out.jam");
        let converted = run(&["convert", &input, "--output", jam.to_str().unwrap()]);
        assert!(
            converted.status.success(),
            "stderr: {}",
            stderr_text(&converted)
        );
        let jam_doc = read_document(&std::fs::read(&jam).unwrap()).unwrap();
        assert_eq!(jam_doc.kind(), DocumentKind::Board);
        let original_doc = read_document(&std::fs::read(fixture("slots.fig")).unwrap()).unwrap();
        assert_eq!(jam_doc.node_count(), original_doc.node_count());

        let fig = dir.path().join("back.fig");
        let back = run(&[
            "convert",
            jam.to_str().unwrap(),
            "--output",
            fig.to_str().unwrap(),
            "--format",
            "fig",
        ]);
        assert!(back.status.success(), "stderr: {}", stderr_text(&back));
        let fig_doc = read_document(&std::fs::read(&fig).unwrap()).unwrap();
        assert_eq!(fig_doc.kind(), DocumentKind::Design);
        assert_eq!(fig_doc.node_count(), original_doc.node_count());

        let deck = dir.path().join("out.deck");
        let export = run(&[
            "export",
            &input,
            "--format",
            "deck",
            "--output",
            deck.to_str().unwrap(),
        ]);
        assert!(export.status.success(), "stderr: {}", stderr_text(&export));
        let deck_doc = read_document(&std::fs::read(&deck).unwrap()).unwrap();
        assert_eq!(deck_doc.kind(), DocumentKind::Slides);
    }

    #[test]
    fn psd_convert_export_tree_and_format_detection() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = psd_bytes();
        assert!(bytes.starts_with(b"8BPS"));
        let psd_input = dir.path().join("input.psd");
        std::fs::write(&psd_input, &bytes).unwrap();
        let psd_input_str = psd_input.to_string_lossy().into_owned();

        let tree = run(&["tree", &psd_input_str, "--json"]);
        assert!(tree.status.success(), "stderr: {}", stderr_text(&tree));
        let tree_value: Value = serde_json::from_str(&stdout_text(&tree)).unwrap();
        assert!(tree_value["node_count"].as_u64().unwrap() > 1);
        assert_eq!(tree_value["tree"]["kind"], "canvas");
        assert!(stdout_text(&tree).contains("Card"));

        let fig_out = dir.path().join("from-psd.fig");
        let converted_fig = run(&[
            "convert",
            &psd_input_str,
            "--output",
            fig_out.to_str().unwrap(),
        ]);
        assert!(
            converted_fig.status.success(),
            "stderr: {}",
            stderr_text(&converted_fig)
        );
        let fig_doc = read_document(&std::fs::read(&fig_out).unwrap()).unwrap();
        assert_eq!(fig_doc.kind(), DocumentKind::Design);
        assert!(fig_doc.node_count() > 1);
        assert!(fig_doc.nodes().any(|node| node.name.as_str() == "Card"));

        let svg_out = dir.path().join("from-psd.svg");
        let converted_svg = run(&[
            "convert",
            &psd_input_str,
            "--output",
            svg_out.to_str().unwrap(),
        ]);
        assert!(
            converted_svg.status.success(),
            "stderr: {}",
            stderr_text(&converted_svg)
        );
        let svg_bytes = std::fs::read(&svg_out).unwrap();
        assert!(
            String::from_utf8(svg_bytes.clone())
                .unwrap()
                .starts_with("<?xml")
        );
        assert!(read_document(&svg_bytes).unwrap().node_count() > 1);

        let psd_out = dir.path().join("converted.psd");
        let converted_psd = run(&[
            "convert",
            &psd_input_str,
            "--output",
            psd_out.to_str().unwrap(),
        ]);
        assert!(
            converted_psd.status.success(),
            "stderr: {}",
            stderr_text(&converted_psd)
        );
        let psd_bytes_out = std::fs::read(&psd_out).unwrap();
        assert!(psd_bytes_out.starts_with(b"8BPS"));
        let reread_psd = read_document(&psd_bytes_out).unwrap();
        assert_eq!(reread_psd.kind(), DocumentKind::Design);
        assert!(reread_psd.nodes().any(|node| node.name.as_str() == "Card"));

        let psb_out = dir.path().join("converted.psb");
        let converted_psb = run(&[
            "convert",
            &psd_input_str,
            "--output",
            psb_out.to_str().unwrap(),
        ]);
        assert!(
            converted_psb.status.success(),
            "stderr: {}",
            stderr_text(&converted_psb)
        );
        assert!(std::fs::read(&psb_out).unwrap().starts_with(b"8BPS"));

        let psb_input = dir.path().join("input.psb");
        std::fs::write(&psb_input, &bytes).unwrap();
        let from_psb = dir.path().join("from-psb.fig");
        let converted_from_psb = run(&[
            "convert",
            psb_input.to_str().unwrap(),
            "--output",
            from_psb.to_str().unwrap(),
        ]);
        assert!(
            converted_from_psb.status.success(),
            "stderr: {}",
            stderr_text(&converted_from_psb)
        );
        let from_psb_doc = read_document(&std::fs::read(&from_psb).unwrap()).unwrap();
        assert_eq!(from_psb_doc.kind(), DocumentKind::Design);
        assert!(from_psb_doc.node_count() > 1);

        let exported_psd = dir.path().join("exported.psd");
        let exported = run(&[
            "export",
            &psd_input_str,
            "--output",
            exported_psd.to_str().unwrap(),
        ]);
        assert!(
            exported.status.success(),
            "stderr: {}",
            stderr_text(&exported)
        );
        assert!(std::fs::read(&exported_psd).unwrap().starts_with(b"8BPS"));

        let explicit_psd = dir.path().join("explicit.bin");
        let explicit = run(&[
            "export",
            &psd_input_str,
            "--format",
            "psd",
            "--output",
            explicit_psd.to_str().unwrap(),
        ]);
        assert!(
            explicit.status.success(),
            "stderr: {}",
            stderr_text(&explicit)
        );
        assert!(std::fs::read(&explicit_psd).unwrap().starts_with(b"8BPS"));

        let stdout_psd = run(&["export", &psd_input_str, "--format", "psd", "--output", "-"]);
        assert!(
            stdout_psd.status.success(),
            "stderr: {}",
            stderr_text(&stdout_psd)
        );
        assert!(stdout_psd.stdout.starts_with(b"8BPS"));
    }

    #[test]
    fn tools_lists_registry_with_schemas() {
        let text = run(&["tools"]);
        assert!(text.status.success());
        let listing = stdout_text(&text);
        let lines: Vec<&str> = listing.lines().collect();
        assert!(lines.len() >= 15);
        assert!(lines.iter().any(|line| line.starts_with("create_node\t")));
        assert!(lines.iter().any(|line| line.starts_with("render_png\t")));

        let json = run(&["tools", "--json"]);
        assert!(json.status.success());
        let value: Value = serde_json::from_str(&stdout_text(&json)).unwrap();
        assert!(value["count"].as_u64().unwrap() >= 15);
        let tools = value["tools"].as_array().unwrap();
        assert!(
            tools
                .iter()
                .all(|tool| tool["input_schema"]["type"] == "object")
        );
    }

    #[test]
    fn eval_is_explicitly_disabled() {
        let output = run(&["eval", "console.log(1)"]);
        assert!(!output.status.success());
        assert_eq!(output.status.code(), Some(2));
        assert!(stdout_text(&output).is_empty());
        let stderr = stderr_text(&output);
        assert!(stderr.contains("eval is not available"));
        assert!(!stderr.contains("panicked"));
    }

    #[test]
    fn errors_on_missing_files_and_bad_arguments_without_panics() {
        let missing = run(&["tree", "/definitely/missing/file.fig"]);
        assert!(!missing.status.success());
        assert_ne!(missing.status.code(), Some(0));
        let stderr = stderr_text(&missing);
        assert!(!stderr.is_empty());
        assert!(!stderr.contains("panicked"));
        assert!(stdout_text(&missing).is_empty());

        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("out.png");
        let invalid_scale = run(&[
            "export",
            &fixture_str("slots.fig"),
            "--format",
            "png",
            "--output",
            output.to_str().unwrap(),
            "--scale",
            "0",
        ]);
        assert!(!invalid_scale.status.success());
        let stderr = stderr_text(&invalid_scale);
        assert!(stderr.contains("scale"));
        assert!(!stderr.contains("panicked"));

        let bad_args = run(&["export", &fixture_str("slots.fig"), "--format", "png"]);
        assert_eq!(bad_args.status.code(), Some(2));
        assert!(!stderr_text(&bad_args).is_empty());

        let unknown = run(&["does-not-exist"]);
        assert_eq!(unknown.status.code(), Some(2));
        assert!(!stderr_text(&unknown).is_empty());
        assert!(!stderr_text(&unknown).contains("panicked"));

        let unsupported = run(&[
            "convert",
            &fixture_str("slots.fig"),
            "--output",
            "out.unknown",
        ]);
        assert!(!unsupported.status.success());
        assert!(!stderr_text(&unsupported).contains("panicked"));

        let unsupported_convert = run(&[
            "convert",
            &fixture_str("slots.fig"),
            "--output",
            dir.path().join("out.fig").to_str().unwrap(),
            "--format",
            "jam",
        ]);
        assert!(unsupported_convert.status.success());
    }

    #[test]
    fn mcp_stdio_handshake_uses_only_protocol_on_stdout() {
        let dir = tempfile::tempdir().unwrap();
        let mut child = Command::new(bin())
            .args(["mcp", "--root", dir.path().to_str().unwrap()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn mcp server");
        {
            let stdin = child.stdin.as_mut().expect("stdin");
            let messages = [
                r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}"#,
                r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
                r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
                r##"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"create_node","arguments":{"kind":"rectangle","name":"Box","width":20.0,"height":10.0,"fill":"#00ff00"}}}"##,
                r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"render_png","arguments":{"scale":1.0}}}"#,
                r#"{"jsonrpc":"2.0","id":5,"method":"ping"}"#,
            ];
            for message in messages {
                writeln!(stdin, "{message}").unwrap();
            }
        }
        drop(child.stdin.take());
        let output = child.wait_with_output().expect("mcp exits");
        assert!(
            output.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stderr.is_empty());
        let stdout = String::from_utf8(output.stdout).expect("utf8 stdout");
        let lines: Vec<&str> = stdout.lines().collect();
        assert_eq!(lines.len(), 5);
        let values: Vec<Value> = lines
            .iter()
            .map(|line| serde_json::from_str(line).expect("protocol line is JSON"))
            .collect();
        assert_eq!(values[0]["id"], 1);
        assert_eq!(values[0]["result"]["serverInfo"]["name"], "open-pencil");
        assert_eq!(values[1]["id"], 2);
        assert!(values[1]["result"]["tools"].as_array().unwrap().len() >= 15);
        assert_eq!(values[2]["id"], 3);
        assert!(values[2]["result"]["content"].is_array());
        assert_eq!(values[3]["id"], 4);
        let render_content = values[3]["result"]["content"].as_array().unwrap();
        assert!(render_content.iter().any(|item| item["type"] == "image"));
        assert_eq!(values[4]["id"], 5);
        assert_eq!(values[4]["result"], serde_json::json!({}));
    }

    #[test]
    fn mcp_stdio_opens_document_and_reports_errors() {
        let mut child = Command::new(bin())
            .args(["mcp", "--file", &fixture_str("slots.fig")])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn mcp server");
        {
            let stdin = child.stdin.as_mut().expect("stdin");
            let messages = [
                r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{}}}"#,
                r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
                r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"document_info","arguments":{}}}"#,
            ];
            for message in messages {
                writeln!(stdin, "{message}").unwrap();
            }
        }
        drop(child.stdin.take());
        let output = child.wait_with_output().expect("mcp exits");
        assert!(output.status.success());
        let stdout = String::from_utf8(output.stdout).unwrap();
        let lines: Vec<Value> = stdout
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(lines.len(), 2);
        let text = lines[1]["result"]["content"][0]["text"].as_str().unwrap();
        let info: Value = serde_json::from_str(text).unwrap();
        assert_eq!(info["kind"], "design");
        assert!(info["node_count"].as_u64().unwrap() > 1);

        let missing = run(&["mcp", "--file", "/definitely/missing/document.fig"]);
        assert!(!missing.status.success());
        assert!(!stderr_text(&missing).is_empty());
        assert!(stdout_text(&missing).is_empty());
        assert!(!stderr_text(&missing).contains("panicked"));
    }

    fn svg_fixture(dir: &tempfile::TempDir) -> String {
        let path = dir.path().join("inline.svg");
        std::fs::write(
            &path,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80">
  <rect id="Box" x="10" y="10" width="100" height="60" rx="8" fill="#ff0000"/>
  <circle id="Dot" cx="60" cy="40" r="12" fill="#00ff00"/>
</svg>"##,
        )
        .unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn tool_invokes_registered_tools_with_json_args() {
        let dir = tempfile::tempdir().unwrap();
        let input = svg_fixture(&dir);

        let info = run(&["tool", "document_info", "--json"]);
        assert!(info.status.success(), "stderr: {}", stderr_text(&info));
        assert!(stderr_text(&info).is_empty());
        let value: Value = serde_json::from_str(&stdout_text(&info)).unwrap();
        assert_eq!(value["kind"], "design");

        let found = run(&[
            "tool",
            "find_nodes",
            "--input",
            &input,
            "--args",
            r#"{"query":"box","kind":"rectangle"}"#,
            "--json",
        ]);
        assert!(found.status.success(), "stderr: {}", stderr_text(&found));
        let value: Value = serde_json::from_str(&stdout_text(&found)).unwrap();
        assert_eq!(value["count"], 1);
        assert_eq!(value["matches"][0]["name"], "Box");
        assert_eq!(value["matches"][0]["kind"], "rectangle");

        let human = run(&["tool", "document_info", "--args", "{}"]);
        assert!(human.status.success(), "stderr: {}", stderr_text(&human));
        let value: Value = serde_json::from_str(&stdout_text(&human)).unwrap();
        assert_eq!(value["kind"], "design");
    }

    #[test]
    fn tool_reports_json_rpc_errors_with_exit_codes() {
        let unknown = run(&["tool", "missing_tool", "--args", "{}", "--json"]);
        assert_eq!(unknown.status.code(), Some(2));
        assert!(stdout_text(&unknown).is_empty());
        let value: Value = serde_json::from_str(&stderr_text(&unknown)).unwrap();
        assert_eq!(value["jsonrpc"], "2.0");
        assert_eq!(value["error"]["code"], -32602);
        assert!(
            value["error"]["message"]
                .as_str()
                .unwrap()
                .contains("missing_tool")
        );

        let invalid_json = run(&["tool", "document_info", "--args", "{bad", "--json"]);
        assert_eq!(invalid_json.status.code(), Some(2));
        assert!(stdout_text(&invalid_json).is_empty());
        let value: Value = serde_json::from_str(&stderr_text(&invalid_json)).unwrap();
        assert_eq!(value["jsonrpc"], "2.0");
        assert_eq!(value["error"]["code"], -32700);

        let invalid_args = run(&[
            "tool",
            "get_node",
            "--args",
            r#"{"unexpected":true}"#,
            "--json",
        ]);
        assert_eq!(invalid_args.status.code(), Some(2));
        let value: Value = serde_json::from_str(&stderr_text(&invalid_args)).unwrap();
        assert_eq!(value["error"]["code"], -32602);
        assert!(
            value["error"]["message"]
                .as_str()
                .unwrap()
                .contains("get_node")
        );
    }

    #[test]
    fn find_searches_nodes_by_query_and_kind() {
        let dir = tempfile::tempdir().unwrap();
        let input = svg_fixture(&dir);

        let json = run(&["find", "box", "--input", &input, "--json"]);
        assert!(json.status.success(), "stderr: {}", stderr_text(&json));
        assert!(stderr_text(&json).is_empty());
        let value: Value = serde_json::from_str(&stdout_text(&json)).unwrap();
        assert_eq!(value["count"], 1);
        assert_eq!(value["matches"][0]["name"], "Box");

        let filtered = run(&[
            "find", "D", "--input", &input, "--kind", "ellipse", "--json",
        ]);
        assert!(
            filtered.status.success(),
            "stderr: {}",
            stderr_text(&filtered)
        );
        let value: Value = serde_json::from_str(&stdout_text(&filtered)).unwrap();
        assert!(
            value["matches"]
                .as_array()
                .unwrap()
                .iter()
                .all(|item| item["kind"] == "ellipse")
        );

        let human = run(&["find", "Box", "--input", &input]);
        assert!(human.status.success(), "stderr: {}", stderr_text(&human));
        let text = stdout_text(&human);
        assert!(text.contains("Box [rectangle]"));

        let empty = run(&["find", "   ", "--input", &input, "--json"]);
        assert_eq!(empty.status.code(), Some(2));
        let value: Value = serde_json::from_str(&stderr_text(&empty)).unwrap();
        assert_eq!(value["error"]["code"], -32602);

        let bad_kind = run(&[
            "find", "Box", "--input", &input, "--kind", "bogus", "--json",
        ]);
        assert_eq!(bad_kind.status.code(), Some(2));
        let value: Value = serde_json::from_str(&stderr_text(&bad_kind)).unwrap();
        assert_eq!(value["error"]["code"], -32602);

        let no_input = run(&["find", "Box", "--json"]);
        assert!(
            no_input.status.success(),
            "stderr: {}",
            stderr_text(&no_input)
        );
        let value: Value = serde_json::from_str(&stdout_text(&no_input)).unwrap();
        assert_eq!(value["count"], 0);
    }
}
