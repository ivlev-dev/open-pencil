#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::path::Path;
    use std::process::{Command, Output, Stdio};

    use open_pencil_store::{CatalogQuery, DEFAULT_THUMBNAIL_SIZE, DesignKind, Store};
    use serde_json::Value;

    fn bin() -> &'static str {
        env!("CARGO_BIN_EXE_open-pencil")
    }

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures")
                .join(name),
        )
        .unwrap()
    }

    fn run(args: &[&str]) -> Output {
        Command::new(bin())
            .args(args)
            .output()
            .expect("open-pencil binary runs")
    }

    fn run_with_stdin(args: &[&str], input: &[u8]) -> Output {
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

    fn stdout_text(output: &Output) -> String {
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn stderr_text(output: &Output) -> String {
        String::from_utf8_lossy(&output.stderr).into_owned()
    }

    fn seed_project(dir: &Path) -> (String, String, String) {
        let store = Store::open(dir).unwrap();
        let catalog = store.catalog();
        let project = catalog
            .create_project("Alpha project", serde_json::json!({}))
            .unwrap();
        let design = catalog
            .create_design(project.id, "Landing page", DesignKind::Design)
            .unwrap();
        let board = catalog
            .create_design(project.id, "Sprint board", DesignKind::Board)
            .unwrap();
        (
            project.id.to_string(),
            design.id.to_string(),
            board.id.to_string(),
        )
    }

    fn seed_saved_design(dir: &Path) -> (String, String) {
        let store = Store::open(dir).unwrap();
        let catalog = store.catalog();
        let project = catalog
            .create_project("Bundle project", serde_json::json!({}))
            .unwrap();
        let design = catalog
            .create_design(project.id, "Saved design", DesignKind::Design)
            .unwrap();
        store
            .save_document(design.id, &fixture("slots.fig"))
            .unwrap();
        (project.id.to_string(), design.id.to_string())
    }

    #[test]
    fn recent_lists_opened_designs_with_limit() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().to_str().unwrap();

        let empty = run(&["recent", "--data-dir", data_dir, "--json"]);
        assert!(empty.status.success(), "stderr: {}", stderr_text(&empty));
        let value: Value = serde_json::from_str(&stdout_text(&empty)).unwrap();
        assert_eq!(value["recent"].as_array().unwrap().len(), 0);
        assert_eq!(value["data_dir"], data_dir);

        let (project_id, design_id, board_id) = seed_project(dir.path());
        {
            let store = Store::open(dir.path()).unwrap();
            let catalog = store.catalog();
            let designs = catalog.query_designs(&CatalogQuery::default()).unwrap();
            let design = designs
                .iter()
                .find(|d| d.id.to_string() == design_id)
                .unwrap();
            let board = designs
                .iter()
                .find(|d| d.id.to_string() == board_id)
                .unwrap();
            store.record_recent(design.id).unwrap();
            store.record_recent(board.id).unwrap();
        }

        let limited = run(&["recent", "--data-dir", data_dir, "--limit", "1", "--json"]);
        assert!(
            limited.status.success(),
            "stderr: {}",
            stderr_text(&limited)
        );
        let value: Value = serde_json::from_str(&stdout_text(&limited)).unwrap();
        let recent = value["recent"].as_array().unwrap();
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0]["id"], board_id);
        assert_eq!(recent[0]["name"], "Sprint board");

        let all = run(&["recent", "--data-dir", data_dir, "--json"]);
        assert!(all.status.success(), "stderr: {}", stderr_text(&all));
        let value: Value = serde_json::from_str(&stdout_text(&all)).unwrap();
        let recent = value["recent"].as_array().unwrap();
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0]["project"], "Alpha project");
        assert_eq!(recent[0]["project_id"], project_id);
        assert_eq!(recent[0]["kind"], "board");
        assert!(recent[0]["last_opened_at"].is_u64());

        let human = run(&["recent", "--data-dir", data_dir]);
        assert!(human.status.success(), "stderr: {}", stderr_text(&human));
        let text = stdout_text(&human);
        assert!(text.contains("Recent:"));
        assert!(text.contains("Landing page"));
        assert!(text.contains("Sprint board"));
    }

    #[test]
    fn bundle_export_import_roundtrip_and_remapping() {
        let source = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let source_dir = source.path().to_str().unwrap();
        let target_dir = target.path().to_str().unwrap();
        let (project_id, _design_id) = seed_saved_design(source.path());
        let bundle = source.path().join("bundle.zip");

        let exported = run(&[
            "bundle",
            "--data-dir",
            source_dir,
            "--json",
            "export",
            "Bundle project",
            "--output",
            bundle.to_str().unwrap(),
        ]);
        assert!(
            exported.status.success(),
            "stderr: {}",
            stderr_text(&exported)
        );
        let summary: Value = serde_json::from_str(&stdout_text(&exported)).unwrap();
        assert_eq!(summary["project_id"], project_id);
        assert_eq!(summary["project"], "Bundle project");
        assert_eq!(summary["designs"], 1);
        assert!(summary["bytes"].as_u64().unwrap() > 0);
        let bundle_bytes = std::fs::read(&bundle).unwrap();
        assert!(bundle_bytes.starts_with(b"PK\x03\x04"));

        let stdout_export = run(&[
            "bundle",
            "--data-dir",
            source_dir,
            "export",
            &project_id,
            "--output",
            "-",
        ]);
        assert!(
            stdout_export.status.success(),
            "stderr: {}",
            stderr_text(&stdout_export)
        );
        assert!(stdout_export.stdout.starts_with(b"PK\x03\x04"));

        let imported = run(&[
            "bundle",
            "--data-dir",
            target_dir,
            "--json",
            "import",
            bundle.to_str().unwrap(),
        ]);
        assert!(
            imported.status.success(),
            "stderr: {}",
            stderr_text(&imported)
        );
        let report: Value = serde_json::from_str(&stdout_text(&imported)).unwrap();
        assert_eq!(report["project_id"], project_id);
        assert_eq!(report["project"], "Bundle project");
        assert_eq!(report["designs"].as_array().unwrap().len(), 1);
        assert_eq!(report["designs"][0]["name"], "Saved design");
        assert_eq!(report["remapped_project"], false);
        assert_eq!(report["remapped_designs"], 0);

        {
            let store = Store::open(target.path()).unwrap();
            let designs = store
                .catalog()
                .query_designs(&CatalogQuery::default())
                .unwrap();
            let restored = designs
                .iter()
                .find(|design| design.name == "Saved design")
                .unwrap();
            assert_eq!(
                store.load_document(restored.id).unwrap(),
                fixture("slots.fig")
            );
        }

        let second = run(&[
            "bundle",
            "--data-dir",
            target_dir,
            "--json",
            "import",
            bundle.to_str().unwrap(),
        ]);
        assert!(second.status.success(), "stderr: {}", stderr_text(&second));
        let report: Value = serde_json::from_str(&stdout_text(&second)).unwrap();
        assert_eq!(report["remapped_project"], true);
        assert_eq!(report["remapped_designs"], 1);
        assert_ne!(report["project_id"], project_id);

        let stdin_import = run_with_stdin(
            &["bundle", "--data-dir", target_dir, "--json", "import", "-"],
            &bundle_bytes,
        );
        assert!(
            stdin_import.status.success(),
            "stderr: {}",
            stderr_text(&stdin_import)
        );
        let report: Value = serde_json::from_str(&stdout_text(&stdin_import)).unwrap();
        assert_eq!(report["designs"].as_array().unwrap().len(), 1);

        let human = run(&[
            "bundle",
            "--data-dir",
            target_dir,
            "import",
            bundle.to_str().unwrap(),
        ]);
        assert!(human.status.success(), "stderr: {}", stderr_text(&human));
        assert!(stdout_text(&human).contains("imported Bundle project"));

        let invalid_file = source.path().join("not-a-bundle.zip");
        std::fs::write(&invalid_file, b"not a zip").unwrap();
        let invalid = run(&[
            "bundle",
            "--data-dir",
            target_dir,
            "import",
            invalid_file.to_str().unwrap(),
        ]);
        assert_eq!(invalid.status.code(), Some(1));
        assert!(stdout_text(&invalid).is_empty());
        assert!(stderr_text(&invalid).contains("invalid bundle"));
        assert!(!stderr_text(&invalid).contains("panicked"));

        let missing = run(&[
            "bundle",
            "--data-dir",
            source_dir,
            "export",
            "Missing project",
            "--output",
            source.path().join("missing.zip").to_str().unwrap(),
        ]);
        assert_eq!(missing.status.code(), Some(1));
        assert!(stderr_text(&missing).contains("project not found"));

        let conflict = run(&[
            "bundle",
            "--data-dir",
            source_dir,
            "--json",
            "export",
            &project_id,
            "--output",
            "-",
        ]);
        assert_eq!(conflict.status.code(), Some(2));
        assert!(stderr_text(&conflict).contains("--json"));
    }

    #[test]
    fn thumbnails_generate_and_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().to_str().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let catalog = store.catalog();
        let project = catalog
            .create_project("Thumb project", serde_json::json!({}))
            .unwrap();
        let design = catalog
            .create_design(project.id, "Saved design", DesignKind::Design)
            .unwrap();
        catalog
            .create_design(project.id, "Empty design", DesignKind::Design)
            .unwrap();
        store
            .save_document(design.id, &fixture("slots.fig"))
            .unwrap();
        drop(store);

        let generated = run(&[
            "thumbnails",
            "--data-dir",
            data_dir,
            "--json",
            "generate",
            "--size",
            &DEFAULT_THUMBNAIL_SIZE.to_string(),
        ]);
        assert!(
            generated.status.success(),
            "stderr: {}",
            stderr_text(&generated)
        );
        let value: Value = serde_json::from_str(&stdout_text(&generated)).unwrap();
        let generated_entries = value["generated"].as_array().unwrap();
        assert_eq!(generated_entries.len(), 1);
        assert_eq!(generated_entries[0]["name"], "Saved design");
        assert!(generated_entries[0]["thumbnail"].is_string());
        let skipped = value["skipped"].as_array().unwrap();
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0]["name"], "Empty design");

        {
            let store = Store::open(dir.path()).unwrap();
            let thumbnail = store.load_thumbnail(design.id).unwrap().unwrap();
            assert!(thumbnail.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]));
        }

        let thumbnails_dir = dir.path().join("thumbnails");
        let orphan = thumbnails_dir.join("orphan.png");
        let temp = thumbnails_dir.join("stale.tmp-1");
        std::fs::write(&orphan, b"orphan").unwrap();
        std::fs::write(&temp, b"temp").unwrap();

        let cleanup = run(&["thumbnails", "--data-dir", data_dir, "--json", "cleanup"]);
        assert!(
            cleanup.status.success(),
            "stderr: {}",
            stderr_text(&cleanup)
        );
        let report: Value = serde_json::from_str(&stdout_text(&cleanup)).unwrap();
        assert!(
            report["removed_orphan_thumbnails"]
                .as_array()
                .unwrap()
                .iter()
                .any(|path| path.as_str().unwrap().ends_with("orphan.png"))
        );
        assert!(
            report["removed_temp_files"]
                .as_array()
                .unwrap()
                .iter()
                .any(|path| path.as_str().unwrap().ends_with("stale.tmp-1"))
        );
        assert!(!orphan.exists());
        assert!(!temp.exists());
        {
            let store = Store::open(dir.path()).unwrap();
            assert!(store.load_thumbnail(design.id).unwrap().is_some());
        }

        let small = run(&[
            "thumbnails",
            "--data-dir",
            data_dir,
            "--json",
            "cleanup",
            "--max-bytes",
            "1",
        ]);
        assert!(small.status.success(), "stderr: {}", stderr_text(&small));
        let report: Value = serde_json::from_str(&stdout_text(&small)).unwrap();
        assert!(
            !report["removed_oversized_thumbnails"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(report["bytes_freed"].as_u64().unwrap() > 0);
        {
            let store = Store::open(dir.path()).unwrap();
            assert!(store.load_thumbnail(design.id).unwrap().is_none());
        }

        let human = run(&[
            "thumbnails",
            "--data-dir",
            data_dir,
            "generate",
            "--project",
            "Thumb project",
            "--design",
            "Empty design",
        ]);
        assert!(human.status.success(), "stderr: {}", stderr_text(&human));
        let text = stdout_text(&human);
        assert!(text.contains("skipped"));
        assert!(text.contains("Empty design"));
        assert!(!text.contains("Saved design"));

        let bad_size = run(&[
            "thumbnails",
            "--data-dir",
            data_dir,
            "generate",
            "--size",
            "0",
        ]);
        assert_eq!(bad_size.status.code(), Some(2));
        assert!(stderr_text(&bad_size).contains("--size"));
    }
}
