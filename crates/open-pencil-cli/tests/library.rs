#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::process::{Command, Output};

    use open_pencil_store::{DesignKind, Store};
    use serde_json::Value;

    fn bin() -> &'static str {
        env!("CARGO_BIN_EXE_open-pencil")
    }

    fn run(args: &[&str]) -> Output {
        Command::new(bin())
            .args(args)
            .output()
            .expect("open-pencil binary runs")
    }

    fn stdout_text(output: &Output) -> String {
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn stderr_text(output: &Output) -> String {
        String::from_utf8_lossy(&output.stderr).into_owned()
    }

    fn seed_library(dir: &Path) -> (String, String) {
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
        let slides = catalog
            .create_design(project.id, "Pitch deck", DesignKind::Slides)
            .unwrap();
        (
            project.id.to_string(),
            format!("{}|{}|{}", design.id, board.id, slides.id),
        )
    }

    #[test]
    fn documents_lists_empty_library() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().to_str().unwrap();
        let json = run(&["documents", "--data-dir", data_dir, "--json"]);
        assert!(json.status.success(), "stderr: {}", stderr_text(&json));
        assert!(stderr_text(&json).is_empty());
        let value: Value = serde_json::from_str(&stdout_text(&json)).unwrap();
        assert_eq!(value["projects"].as_array().unwrap().len(), 0);
        assert_eq!(value["documents"].as_array().unwrap().len(), 0);
        assert_eq!(value["data_dir"], data_dir);

        let human = run(&["documents", "--data-dir", data_dir]);
        assert!(human.status.success(), "stderr: {}", stderr_text(&human));
        let text = stdout_text(&human);
        assert!(text.contains("Projects:"));
        assert!(text.contains("Documents:"));
    }

    #[test]
    fn documents_lists_project_designs_and_filters_by_project() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().to_str().unwrap();
        let (project_id, design_ids) = seed_library(dir.path());
        let design_id = design_ids.split('|').next().unwrap();

        let json = run(&["documents", "--data-dir", data_dir, "--json"]);
        assert!(json.status.success(), "stderr: {}", stderr_text(&json));
        let value: Value = serde_json::from_str(&stdout_text(&json)).unwrap();
        let projects = value["projects"].as_array().unwrap();
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0]["id"], project_id);
        assert_eq!(projects[0]["name"], "Alpha project");
        assert_eq!(projects[0]["document_count"], 3);
        let documents = value["documents"].as_array().unwrap();
        assert_eq!(documents.len(), 3);
        let landing = documents
            .iter()
            .find(|entry| entry["name"] == "Landing page")
            .unwrap();
        assert_eq!(landing["id"], design_id);
        assert_eq!(landing["project"], "Alpha project");
        assert_eq!(landing["project_id"], project_id);
        assert_eq!(landing["kind"], "design");
        assert_eq!(landing["size"], 0);
        assert!(landing["updated_at"].is_u64());
        assert!(
            documents
                .iter()
                .any(|entry| entry["name"] == "Sprint board" && entry["kind"] == "board")
        );
        assert!(
            documents
                .iter()
                .any(|entry| entry["name"] == "Pitch deck" && entry["kind"] == "slides")
        );

        let by_name = run(&[
            "documents",
            "--data-dir",
            data_dir,
            "--project",
            "alpha project",
            "--json",
        ]);
        assert!(
            by_name.status.success(),
            "stderr: {}",
            stderr_text(&by_name)
        );
        let value: Value = serde_json::from_str(&stdout_text(&by_name)).unwrap();
        assert_eq!(value["projects"].as_array().unwrap().len(), 1);
        assert_eq!(value["documents"].as_array().unwrap().len(), 3);

        let by_id = run(&[
            "documents",
            "--data-dir",
            data_dir,
            "--project",
            &project_id,
            "--json",
        ]);
        assert!(by_id.status.success(), "stderr: {}", stderr_text(&by_id));
        let value: Value = serde_json::from_str(&stdout_text(&by_id)).unwrap();
        assert_eq!(value["documents"].as_array().unwrap().len(), 3);

        let human = run(&["documents", "--data-dir", data_dir]);
        assert!(human.status.success(), "stderr: {}", stderr_text(&human));
        let text = stdout_text(&human);
        assert!(text.contains("Alpha project"));
        assert!(text.contains("Landing page"));
        assert!(text.contains("kind=design"));
        assert!(text.contains("kind=board"));
        assert!(text.contains("kind=slides"));
        assert!(text.contains("size=0"));
    }

    #[test]
    fn documents_rejects_unknown_project() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().to_str().unwrap();
        let missing_name = run(&[
            "documents",
            "--data-dir",
            data_dir,
            "--project",
            "No such project",
        ]);
        assert!(!missing_name.status.success());
        assert_eq!(missing_name.status.code(), Some(1));
        assert!(stdout_text(&missing_name).is_empty());
        let stderr = stderr_text(&missing_name);
        assert!(stderr.contains("project not found"));
        assert!(!stderr.contains("panicked"));

        let missing_id = run(&[
            "documents",
            "--data-dir",
            data_dir,
            "--project",
            "00000000-0000-4000-8000-000000000000",
        ]);
        assert!(!missing_id.status.success());
        assert_eq!(missing_id.status.code(), Some(1));
        assert!(stderr_text(&missing_id).contains("project not found"));
    }

    #[test]
    fn settings_list_get_and_set_theme() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().to_str().unwrap();

        let empty_list = run(&["settings", "--data-dir", data_dir, "--json"]);
        assert!(
            empty_list.status.success(),
            "stderr: {}",
            stderr_text(&empty_list)
        );
        let value: Value = serde_json::from_str(&stdout_text(&empty_list)).unwrap();
        assert_eq!(value["settings"].as_object().unwrap().len(), 0);

        let default_theme = run(&["settings", "--data-dir", data_dir, "get", "ui.theme"]);
        assert!(
            default_theme.status.success(),
            "stderr: {}",
            stderr_text(&default_theme)
        );
        assert_eq!(stdout_text(&default_theme).trim(), "system");

        let set = run(&[
            "settings",
            "--data-dir",
            data_dir,
            "set",
            "ui.theme",
            "dark",
            "--json",
        ]);
        assert!(set.status.success(), "stderr: {}", stderr_text(&set));
        let value: Value = serde_json::from_str(&stdout_text(&set)).unwrap();
        assert_eq!(value["key"], "ui.theme");
        assert_eq!(value["value"], "dark");

        let get = run(&[
            "settings",
            "--data-dir",
            data_dir,
            "get",
            "ui.theme",
            "--json",
        ]);
        assert!(get.status.success(), "stderr: {}", stderr_text(&get));
        let value: Value = serde_json::from_str(&stdout_text(&get)).unwrap();
        assert_eq!(value["key"], "ui.theme");
        assert_eq!(value["value"], "dark");

        let list = run(&["settings", "--data-dir", data_dir, "--json"]);
        assert!(list.status.success(), "stderr: {}", stderr_text(&list));
        let value: Value = serde_json::from_str(&stdout_text(&list)).unwrap();
        assert_eq!(value["settings"]["ui.theme"], "dark");

        let human_list = run(&["settings", "--data-dir", data_dir]);
        assert!(
            human_list.status.success(),
            "stderr: {}",
            stderr_text(&human_list)
        );
        assert_eq!(stdout_text(&human_list).trim(), "ui.theme=dark");

        let stored = Store::open(dir.path()).unwrap();
        assert_eq!(
            stored.catalog().get_setting("ui.theme").unwrap().unwrap(),
            serde_json::json!("dark")
        );
    }

    #[test]
    fn settings_validates_known_keys_and_values() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().to_str().unwrap();
        let (project_id, _) = seed_library(dir.path());

        let unknown = run(&[
            "settings",
            "--data-dir",
            data_dir,
            "set",
            "ui.unknown",
            "value",
        ]);
        assert_eq!(unknown.status.code(), Some(2));
        assert!(stdout_text(&unknown).is_empty());
        assert!(stderr_text(&unknown).contains("unknown setting key"));

        let unknown_get = run(&["settings", "--data-dir", data_dir, "get", "ui.unknown"]);
        assert_eq!(unknown_get.status.code(), Some(2));
        assert!(stderr_text(&unknown_get).contains("unknown setting key"));

        let invalid_theme = run(&[
            "settings",
            "--data-dir",
            data_dir,
            "set",
            "ui.theme",
            "purple",
        ]);
        assert_eq!(invalid_theme.status.code(), Some(2));
        assert!(stderr_text(&invalid_theme).contains("invalid value"));
        {
            let stored = Store::open(dir.path()).unwrap();
            assert_eq!(stored.catalog().get_setting("ui.theme").unwrap(), None);
        }

        let set_last_project = run(&[
            "settings",
            "--data-dir",
            data_dir,
            "set",
            "ui.last_project",
            &project_id,
        ]);
        assert!(
            set_last_project.status.success(),
            "stderr: {}",
            stderr_text(&set_last_project)
        );
        let get_last_project = run(&["settings", "--data-dir", data_dir, "get", "ui.last_project"]);
        assert!(
            get_last_project.status.success(),
            "stderr: {}",
            stderr_text(&get_last_project)
        );
        assert_eq!(stdout_text(&get_last_project).trim(), project_id);

        let invalid_uuid = run(&[
            "settings",
            "--data-dir",
            data_dir,
            "set",
            "ui.last_project",
            "not-a-uuid",
        ]);
        assert_eq!(invalid_uuid.status.code(), Some(2));
        assert!(stderr_text(&invalid_uuid).contains("invalid value"));

        let invalid_design = run(&[
            "settings",
            "--data-dir",
            data_dir,
            "set",
            "ui.last_opened_design",
            "not-a-uuid",
        ]);
        assert_eq!(invalid_design.status.code(), Some(2));
        assert!(stderr_text(&invalid_design).contains("invalid value"));
    }
}
