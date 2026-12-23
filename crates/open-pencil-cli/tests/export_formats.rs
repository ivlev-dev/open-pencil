#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};

    use open_pencil_io::{
        export_dotlottie, read_design_markdown_bytes, read_document, read_dotlottie_bytes,
        read_lottie_bytes, read_spec_bundle,
    };
    use serde_json::Value;

    const PNG_SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];

    const SYNTHETIC_MARKDOWN: &str = r##"---
version: alpha
name: Heritage
description: Architectural minimalism
colors:
  primary: "#1A1C1E"
  accent: "#B8422E"
spacing:
  sm: 8px
  lg: 1.5rem
---

# Heritage

## Overview

Architectural minimalism meets journalistic gravitas.

- Fast motion
- Soft corners
"##;

    fn bin() -> &'static str {
        env!("CARGO_BIN_EXE_open-pencil")
    }

    fn run(args: &[&str]) -> std::process::Output {
        Command::new(bin())
            .args(args)
            .output()
            .expect("open-pencil binary runs")
    }

    fn run_with_stdin(args: &[&str], input: &[u8]) -> std::process::Output {
        let mut child = Command::new(bin())
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("open-pencil binary runs");
        child
            .stdin
            .as_mut()
            .expect("stdin")
            .write_all(input)
            .unwrap();
        drop(child.stdin.take());
        child.wait_with_output().expect("command finishes")
    }

    fn stdout_text(output: &std::process::Output) -> String {
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn stderr_text(output: &std::process::Output) -> String {
        String::from_utf8_lossy(&output.stderr).into_owned()
    }

    fn path_str(path: &std::path::Path) -> String {
        path.to_string_lossy().into_owned()
    }

    fn synthetic_fig(dir: &tempfile::TempDir) -> (PathBuf, PathBuf) {
        let markdown = dir.path().join("heritage.md");
        std::fs::write(&markdown, SYNTHETIC_MARKDOWN).unwrap();
        let fig = dir.path().join("heritage.fig");
        let converted = run(&["convert", &path_str(&markdown), "--output", &path_str(&fig)]);
        assert!(
            converted.status.success(),
            "stderr: {}",
            stderr_text(&converted)
        );
        (markdown, fig)
    }

    #[test]
    fn export_all_document_formats_from_synthetic_fig() {
        let dir = tempfile::tempdir().unwrap();
        let (_markdown, fig) = synthetic_fig(&dir);
        let fig_arg = path_str(&fig);

        let pdf = dir.path().join("out.pdf");
        let exported = run(&[
            "export",
            &fig_arg,
            "--output",
            &path_str(&pdf),
            "--compress",
            "--title",
            "Heritage Doc",
            "--page",
            "0",
            "--background",
            "#ffffff",
            "--padding",
            "4",
        ]);
        assert!(
            exported.status.success(),
            "stderr: {}",
            stderr_text(&exported)
        );
        let pdf_bytes = std::fs::read(&pdf).unwrap();
        assert!(pdf_bytes.starts_with(b"%PDF-"));
        assert!(pdf_bytes.ends_with(b"%%EOF\n"));
        assert!(
            pdf_bytes
                .windows(b"Heritage Doc".len())
                .any(|w| w == b"Heritage Doc")
        );

        let paged_pdf = dir.path().join("pages.pdf");
        let pages = run(&[
            "export",
            &fig_arg,
            "--output",
            &path_str(&paged_pdf),
            "--pages",
            "0",
        ]);
        assert!(pages.status.success(), "stderr: {}", stderr_text(&pages));
        assert!(std::fs::read(&paged_pdf).unwrap().starts_with(b"%PDF-"));

        let pptx = dir.path().join("out.pptx");
        let exported = run(&["export", &fig_arg, "--output", &path_str(&pptx)]);
        assert!(
            exported.status.success(),
            "stderr: {}",
            stderr_text(&exported)
        );
        assert!(std::fs::read(&pptx).unwrap().starts_with(b"PK\x03\x04"));

        let lottie = dir.path().join("out.json");
        let exported = run(&[
            "export",
            &fig_arg,
            "--format",
            "lottie",
            "--output",
            &path_str(&lottie),
        ]);
        assert!(
            exported.status.success(),
            "stderr: {}",
            stderr_text(&exported)
        );
        let lottie_bytes = std::fs::read(&lottie).unwrap();
        let lottie_json: Value = serde_json::from_slice(&lottie_bytes).unwrap();
        assert!(lottie_json["v"].is_string());
        assert!(lottie_json["layers"].is_array());
        assert!(read_lottie_bytes(&lottie_bytes).is_ok());

        let dotlottie = dir.path().join("out.lottie");
        let exported = run(&["export", &fig_arg, "--output", &path_str(&dotlottie)]);
        assert!(
            exported.status.success(),
            "stderr: {}",
            stderr_text(&exported)
        );
        let dotlottie_bytes = std::fs::read(&dotlottie).unwrap();
        assert!(dotlottie_bytes.starts_with(b"PK\x03\x04"));
        assert!(read_dotlottie_bytes(&dotlottie_bytes).is_ok());
        assert!(export_dotlottie(&read_document(&std::fs::read(&fig).unwrap()).unwrap()).is_ok());

        let markdown = dir.path().join("out.md");
        let exported = run(&["export", &fig_arg, "--output", &path_str(&markdown)]);
        assert!(
            exported.status.success(),
            "stderr: {}",
            stderr_text(&exported)
        );
        let markdown_text = std::fs::read_to_string(&markdown).unwrap();
        assert!(markdown_text.contains("# Heritage"));
        assert!(read_design_markdown_bytes(markdown_text.as_bytes()).is_ok());

        let tokens = dir.path().join("out.design-tokens");
        let exported = run(&["export", &fig_arg, "--output", &path_str(&tokens)]);
        assert!(
            exported.status.success(),
            "stderr: {}",
            stderr_text(&exported)
        );
        let tokens_value: Value = serde_json::from_slice(&std::fs::read(&tokens).unwrap()).unwrap();
        assert!(tokens_value.is_object());

        let spec_bundle = dir.path().join("out.spec-bundle");
        let exported = run(&["export", &fig_arg, "--output", &path_str(&spec_bundle)]);
        assert!(
            exported.status.success(),
            "stderr: {}",
            stderr_text(&exported)
        );
        let spec_bytes = std::fs::read(&spec_bundle).unwrap();
        assert!(spec_bytes.starts_with(b"PK\x03\x04"));
        let bundle = read_spec_bundle(&spec_bytes).unwrap();
        assert_eq!(bundle.format, "openpencil.spec/1");

        let spec_json = dir.path().join("out.spec.json");
        let exported = run(&["export", &fig_arg, "--output", &path_str(&spec_json)]);
        assert!(
            exported.status.success(),
            "stderr: {}",
            stderr_text(&exported)
        );
        let spec_json_bytes = std::fs::read(&spec_json).unwrap();
        let spec_value: Value = serde_json::from_slice(&spec_json_bytes).unwrap();
        assert_eq!(spec_value["format"], "openpencil.spec/1");
        assert!(read_spec_bundle(&spec_json_bytes).is_ok());

        let png = dir.path().join("out.png");
        let exported = run(&[
            "export",
            &fig_arg,
            "--output",
            &path_str(&png),
            "--scale",
            "0.1",
        ]);
        assert!(
            exported.status.success(),
            "stderr: {}",
            stderr_text(&exported)
        );
        assert!(std::fs::read(&png).unwrap().starts_with(&PNG_SIGNATURE));
    }

    #[test]
    fn export_binary_formats_to_stdout_and_rejects_bad_options() {
        let dir = tempfile::tempdir().unwrap();
        let (markdown, fig) = synthetic_fig(&dir);
        let fig_arg = path_str(&fig);

        let spec_stdout = run(&[
            "export",
            &fig_arg,
            "--format",
            "spec-bundle",
            "--output",
            "-",
        ]);
        assert!(
            spec_stdout.status.success(),
            "stderr: {}",
            stderr_text(&spec_stdout)
        );
        assert!(stderr_text(&spec_stdout).is_empty());
        assert!(spec_stdout.stdout.starts_with(b"PK\x03\x04"));
        assert!(read_spec_bundle(&spec_stdout.stdout).is_ok());

        let dotlottie_stdout = run(&["export", &fig_arg, "--format", "dotlottie", "--output", "-"]);
        assert!(
            dotlottie_stdout.status.success(),
            "stderr: {}",
            stderr_text(&dotlottie_stdout)
        );
        assert!(stderr_text(&dotlottie_stdout).is_empty());
        assert!(dotlottie_stdout.stdout.starts_with(b"PK\x03\x04"));
        assert!(read_dotlottie_bytes(&dotlottie_stdout.stdout).is_ok());

        let tokens_stdout = run(&[
            "export",
            &path_str(&markdown),
            "--format",
            "dtcg",
            "--output",
            "-",
        ]);
        assert!(
            tokens_stdout.status.success(),
            "stderr: {}",
            stderr_text(&tokens_stdout)
        );
        let tokens_value: Value = serde_json::from_slice(&tokens_stdout.stdout).unwrap();
        assert!(tokens_value.to_string().contains("$value"));

        let pdf_stdout = run(&["export", &fig_arg, "--format", "pdf", "--output", "-"]);
        assert!(
            pdf_stdout.status.success(),
            "stderr: {}",
            stderr_text(&pdf_stdout)
        );
        assert!(pdf_stdout.stdout.starts_with(b"%PDF-"));

        let ambiguous_json = dir.path().join("ambiguous.json");
        let ambiguous = run(&["export", &fig_arg, "--output", &path_str(&ambiguous_json)]);
        assert_eq!(ambiguous.status.code(), Some(2));
        assert!(stdout_text(&ambiguous).is_empty());
        assert!(stderr_text(&ambiguous).contains("cannot infer output format"));
        assert!(!ambiguous_json.exists());

        let missing_format = run(&["export", &fig_arg, "--output", "-"]);
        assert_eq!(missing_format.status.code(), Some(2));
        assert!(stderr_text(&missing_format).contains("--format"));

        let bad_compress = run(&[
            "export",
            &fig_arg,
            "--output",
            &path_str(&dir.path().join("bad.md")),
            "--compress",
        ]);
        assert_eq!(bad_compress.status.code(), Some(2));
        assert!(stderr_text(&bad_compress).contains("--compress"));

        let conflict = run(&[
            "export",
            &fig_arg,
            "--output",
            &path_str(&dir.path().join("conflict.pdf")),
            "--page",
            "0",
            "--pages",
            "0",
        ]);
        assert_eq!(conflict.status.code(), Some(2));
        assert!(stderr_text(&conflict).contains("--page"));
        assert!(!stderr_text(&conflict).contains("panicked"));
    }

    #[test]
    fn convert_roundtrips_across_supported_formats() {
        let dir = tempfile::tempdir().unwrap();
        let (markdown, fig) = synthetic_fig(&dir);
        let fig_arg = path_str(&fig);

        let svg = dir.path().join("out.svg");
        let converted = run(&["convert", &fig_arg, "--output", &path_str(&svg)]);
        assert!(
            converted.status.success(),
            "stderr: {}",
            stderr_text(&converted)
        );
        let svg_text = std::fs::read_to_string(&svg).unwrap();
        assert!(svg_text.contains("<svg"));

        let pdf = dir.path().join("out.pdf");
        let converted = run(&["convert", &fig_arg, "--output", &path_str(&pdf)]);
        assert!(
            converted.status.success(),
            "stderr: {}",
            stderr_text(&converted)
        );
        assert!(std::fs::read(&pdf).unwrap().starts_with(b"%PDF-"));

        let md_out = dir.path().join("out.md");
        let converted = run(&["convert", &fig_arg, "--output", &path_str(&md_out)]);
        assert!(
            converted.status.success(),
            "stderr: {}",
            stderr_text(&converted)
        );
        assert!(
            std::fs::read_to_string(&md_out)
                .unwrap()
                .contains("# Heritage")
        );

        let png = dir.path().join("out.png");
        let converted = run(&[
            "convert",
            &fig_arg,
            "--output",
            &path_str(&png),
            "--scale",
            "0.1",
        ]);
        assert!(
            converted.status.success(),
            "stderr: {}",
            stderr_text(&converted)
        );
        assert!(std::fs::read(&png).unwrap().starts_with(&PNG_SIGNATURE));

        let pptx = dir.path().join("out.pptx");
        let converted = run(&["convert", &fig_arg, "--output", &path_str(&pptx)]);
        assert!(
            converted.status.success(),
            "stderr: {}",
            stderr_text(&converted)
        );
        assert!(std::fs::read(&pptx).unwrap().starts_with(b"PK\x03\x04"));

        let lottie = dir.path().join("out.json");
        let converted = run(&[
            "convert",
            &fig_arg,
            "--format",
            "lottie",
            "--output",
            &path_str(&lottie),
        ]);
        assert!(
            converted.status.success(),
            "stderr: {}",
            stderr_text(&converted)
        );
        let lottie_fig = dir.path().join("from-lottie.fig");
        let converted = run(&[
            "convert",
            &path_str(&lottie),
            "--output",
            &path_str(&lottie_fig),
        ]);
        assert!(
            converted.status.success(),
            "stderr: {}",
            stderr_text(&converted)
        );
        assert!(
            read_document(&std::fs::read(&lottie_fig).unwrap())
                .unwrap()
                .node_count()
                > 1
        );

        let dotlottie = dir.path().join("out.lottie");
        let converted = run(&["convert", &fig_arg, "--output", &path_str(&dotlottie)]);
        assert!(
            converted.status.success(),
            "stderr: {}",
            stderr_text(&converted)
        );
        let dotlottie_svg = dir.path().join("from-dotlottie.svg");
        let converted = run(&[
            "convert",
            &path_str(&dotlottie),
            "--output",
            &path_str(&dotlottie_svg),
        ]);
        assert!(
            converted.status.success(),
            "stderr: {}",
            stderr_text(&converted)
        );
        assert!(
            std::fs::read_to_string(&dotlottie_svg)
                .unwrap()
                .contains("<svg")
        );

        let spec_bundle = dir.path().join("out.spec-bundle");
        let converted = run(&["convert", &fig_arg, "--output", &path_str(&spec_bundle)]);
        assert!(
            converted.status.success(),
            "stderr: {}",
            stderr_text(&converted)
        );
        let spec_fig = dir.path().join("from-spec.fig");
        let converted = run(&[
            "convert",
            &path_str(&spec_bundle),
            "--output",
            &path_str(&spec_fig),
        ]);
        assert!(
            converted.status.success(),
            "stderr: {}",
            stderr_text(&converted)
        );
        assert!(
            read_document(&std::fs::read(&spec_fig).unwrap())
                .unwrap()
                .node_count()
                > 1
        );

        let tokens = dir.path().join("direct.design-tokens");
        let converted = run(&[
            "convert",
            &path_str(&markdown),
            "--output",
            &path_str(&tokens),
        ]);
        assert!(
            converted.status.success(),
            "stderr: {}",
            stderr_text(&converted)
        );
        let tokens_value: Value = serde_json::from_slice(&std::fs::read(&tokens).unwrap()).unwrap();
        assert!(tokens_value.to_string().contains("$value"));
        let from_tokens = dir.path().join("from-tokens.md");
        let converted = run(&[
            "convert",
            &path_str(&tokens),
            "--output",
            &path_str(&from_tokens),
        ]);
        assert!(
            converted.status.success(),
            "stderr: {}",
            stderr_text(&converted)
        );
        let from_tokens_text = std::fs::read_to_string(&from_tokens).unwrap();
        assert!(from_tokens_text.contains("colors:"));
        assert!(from_tokens_text.contains("primary"));

        let fig_from_stdin = dir.path().join("from-stdin.fig");
        let spec_bytes = std::fs::read(&spec_bundle).unwrap();
        let converted = run_with_stdin(
            &["convert", "-", "--output", &path_str(&fig_from_stdin)],
            &spec_bytes,
        );
        assert!(
            converted.status.success(),
            "stderr: {}",
            stderr_text(&converted)
        );
        assert!(read_document(&std::fs::read(&fig_from_stdin).unwrap()).is_ok());

        let mermaid = dir.path().join("flow.mmd");
        std::fs::write(&mermaid, "flowchart LR\n  A --> B\n").unwrap();
        let mermaid_svg = dir.path().join("flow.svg");
        let converted = run(&[
            "convert",
            &path_str(&mermaid),
            "--output",
            &path_str(&mermaid_svg),
        ]);
        assert!(
            converted.status.success(),
            "stderr: {}",
            stderr_text(&converted)
        );
        assert!(
            std::fs::read_to_string(&mermaid_svg)
                .unwrap()
                .contains("<svg")
        );
    }

    #[test]
    fn convert_rejects_read_only_and_unknown_formats() {
        let dir = tempfile::tempdir().unwrap();
        let (_, fig) = synthetic_fig(&dir);
        let fig_arg = path_str(&fig);

        let fake_pdf = dir.path().join("fake.pdf");
        std::fs::write(&fake_pdf, b"%PDF-1.4\n").unwrap();
        let pdf_input = run(&[
            "convert",
            &path_str(&fake_pdf),
            "--output",
            &path_str(&dir.path().join("x.svg")),
        ]);
        assert_eq!(pdf_input.status.code(), Some(2));
        assert!(stdout_text(&pdf_input).is_empty());
        let stderr = stderr_text(&pdf_input);
        assert!(stderr.contains("PDF"));
        assert!(stderr.contains("export-only"));
        assert!(!stderr.contains("panicked"));

        let fake_pptx = dir.path().join("fake.pptx");
        std::fs::write(&fake_pptx, b"PK\x03\x04").unwrap();
        let pptx_input = run(&[
            "convert",
            &path_str(&fake_pptx),
            "--output",
            &path_str(&dir.path().join("x.svg")),
        ]);
        assert_eq!(pptx_input.status.code(), Some(2));
        let stderr = stderr_text(&pptx_input);
        assert!(stderr.contains("PPTX"));
        assert!(stderr.contains("export-only"));

        let unknown = dir.path().join("out.unknown");
        let bad_output = run(&["convert", &fig_arg, "--output", &path_str(&unknown)]);
        assert_eq!(bad_output.status.code(), Some(2));
        assert!(stderr_text(&bad_output).contains("cannot infer"));
        assert!(!unknown.exists());

        let bad_format = run(&[
            "convert",
            &fig_arg,
            "--format",
            "bogus",
            "--output",
            &path_str(&dir.path().join("x.svg")),
        ]);
        assert_eq!(bad_format.status.code(), Some(2));
        assert!(!stderr_text(&bad_format).contains("panicked"));

        let invalid_markdown = dir.path().join("bad.design-tokens");
        std::fs::write(&invalid_markdown, b"{\"not\":\"tokens\"}").unwrap();
        let invalid_input = run(&[
            "convert",
            &path_str(&invalid_markdown),
            "--output",
            &path_str(&dir.path().join("y.svg")),
        ]);
        assert_eq!(invalid_input.status.code(), Some(1));
        assert!(!stderr_text(&invalid_input).contains("panicked"));
        assert!(stdout_text(&invalid_input).is_empty());
    }

    #[test]
    fn exports_html_css_tailwind_jsx_and_imports_html() {
        let dir = tempfile::tempdir().unwrap();
        let (_markdown, fig) = synthetic_fig(&dir);
        let fig_arg = path_str(&fig);

        let html = dir.path().join("out.html");
        let exported = run(&["export", &fig_arg, "--output", &path_str(&html)]);
        assert!(
            exported.status.success(),
            "stderr: {}",
            stderr_text(&exported)
        );
        let html_text = std::fs::read_to_string(&html).unwrap();
        assert!(html_text.starts_with("<!DOCTYPE html>"));
        assert!(html_text.contains("Heritage"));

        let css = dir.path().join("out.css");
        let exported = run(&["export", &fig_arg, "--output", &path_str(&css)]);
        assert!(
            exported.status.success(),
            "stderr: {}",
            stderr_text(&exported)
        );
        let css_text = std::fs::read_to_string(&css).unwrap();
        assert!(css_text.contains(".layer-"));
        assert!(css_text.contains("{"));

        let tailwind = dir.path().join("tailwind.html");
        let exported = run(&[
            "export",
            &fig_arg,
            "--format",
            "tailwind",
            "--output",
            &path_str(&tailwind),
        ]);
        assert!(
            exported.status.success(),
            "stderr: {}",
            stderr_text(&exported)
        );
        let tailwind_text = std::fs::read_to_string(&tailwind).unwrap();
        assert!(tailwind_text.contains("className=") || tailwind_text.contains("class="));

        let jsx = dir.path().join("out.jsx");
        let exported = run(&["export", &fig_arg, "--output", &path_str(&jsx)]);
        assert!(
            exported.status.success(),
            "stderr: {}",
            stderr_text(&exported)
        );
        let jsx_text = std::fs::read_to_string(&jsx).unwrap();
        assert!(jsx_text.contains("export default function Design()"));

        let tailwind_jsx = dir.path().join("tailwind.jsx");
        let exported = run(&[
            "export",
            &fig_arg,
            "--format",
            "tailwind-jsx",
            "--output",
            &path_str(&tailwind_jsx),
        ]);
        assert!(
            exported.status.success(),
            "stderr: {}",
            stderr_text(&exported)
        );
        let tailwind_jsx_text = std::fs::read_to_string(&tailwind_jsx).unwrap();
        assert!(tailwind_jsx_text.contains("export default function Design()"));

        let imported_html_fig = dir.path().join("from-html.fig");
        let converted = run(&[
            "convert",
            &path_str(&html),
            "--output",
            &path_str(&imported_html_fig),
        ]);
        assert!(
            converted.status.success(),
            "stderr: {}",
            stderr_text(&converted)
        );
        assert!(std::fs::read(&imported_html_fig).unwrap().len() > 8);

        let imported_jsx_fig = dir.path().join("from-jsx.fig");
        let converted = run(&[
            "convert",
            &path_str(&jsx),
            "--output",
            &path_str(&imported_jsx_fig),
        ]);
        assert!(
            converted.status.success(),
            "stderr: {}",
            stderr_text(&converted)
        );
        assert!(std::fs::read(&imported_jsx_fig).unwrap().len() > 8);
    }
}
