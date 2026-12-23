//! Behavioral tests for the catalog and document file store.

use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::time::Duration;

use serde_json::json;
use tempfile::tempdir;
use uuid::Uuid;

use super::*;
use crate::catalog::MAX_RECENTS;
use crate::files::resolve_data_dir_with;
use crate::hash::sha256_hex;

fn open_store(path: &Path) -> Store {
    Store::open(path).unwrap()
}

fn create_design(store: &Store, project: ProjectId, name: &str) -> Design {
    store
        .catalog()
        .create_design(project, name, DesignKind::Design)
        .unwrap()
}

#[test]
fn schema_version_is_recorded_and_future_versions_rejected() {
    let catalog = Catalog::open_in_memory().unwrap();
    assert_eq!(catalog.schema_version().unwrap(), Some(SCHEMA_VERSION));

    let dir = tempdir().unwrap();
    let path = dir.path().join("catalog.redb");
    {
        let catalog = Catalog::open(&path).unwrap();
        assert_eq!(catalog.schema_version().unwrap(), Some(SCHEMA_VERSION));
    }
    {
        let database = redb::Database::open(&path).unwrap();
        let tx = database.begin_write().unwrap();
        {
            let mut meta = tx.open_table(META_TABLE).unwrap();
            meta.insert("schema_version", 999u32.to_be_bytes().as_slice())
                .unwrap();
        }
        tx.commit().unwrap();
    }
    let error = match Catalog::open(&path) {
        Ok(_) => panic!("future schema version must be rejected"),
        Err(error) => error,
    };
    assert!(matches!(
        error,
        StoreError::UnsupportedSchemaVersion {
            found: 999,
            supported: SCHEMA_VERSION
        }
    ));

    {
        let database = redb::Database::open(&path).unwrap();
        let tx = database.begin_write().unwrap();
        {
            let mut meta = tx.open_table(META_TABLE).unwrap();
            meta.insert("schema_version", b"xx".as_slice()).unwrap();
        }
        tx.commit().unwrap();
    }
    assert!(matches!(
        Catalog::open(&path),
        Err(StoreError::InvalidSchemaVersion)
    ));
}

#[test]
fn schema_migrates_from_zero_and_creates_backup() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("catalog.redb");
    {
        let _catalog = Catalog::open(&path).unwrap();
    }
    {
        let database = redb::Database::open(&path).unwrap();
        let tx = database.begin_write().unwrap();
        {
            let mut meta = tx.open_table(META_TABLE).unwrap();
            meta.insert("schema_version", 0u32.to_be_bytes().as_slice())
                .unwrap();
        }
        tx.commit().unwrap();
    }
    let catalog = Catalog::open(&path).unwrap();
    assert_eq!(catalog.schema_version().unwrap(), Some(SCHEMA_VERSION));
    let backup = dir.path().join("catalog.redb.bak-v0");
    assert!(backup.exists());
    let project = catalog
        .create_project("after migration", json!({}))
        .unwrap();
    assert_eq!(
        catalog.get_project(project.id).unwrap().unwrap().name,
        "after migration"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&backup).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
}

#[test]
fn corrupt_catalog_file_returns_error_without_panicking() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("catalog.redb");
    fs::write(&path, b"this is definitely not a redb database file").unwrap();
    assert!(Catalog::open(&path).is_err());
}

#[test]
fn project_crud_search_sorting_and_cascade_delete() {
    let catalog = Catalog::open_in_memory().unwrap();
    let beta = catalog
        .create_project("  Beta  ", json!({"color": "red"}))
        .unwrap();
    assert_eq!(beta.name, "Beta");
    let alpha = catalog.create_project("alpha", json!({})).unwrap();

    let names: Vec<_> = catalog
        .list_projects()
        .unwrap()
        .into_iter()
        .map(|project| project.name)
        .collect();
    assert_eq!(names, vec!["alpha", "Beta"]);

    let found: Vec<_> = catalog
        .search_projects("ET")
        .unwrap()
        .into_iter()
        .map(|project| project.name)
        .collect();
    assert_eq!(found, vec!["Beta"]);
    assert_eq!(catalog.search_projects("ALP").unwrap().len(), 1);
    assert!(catalog.search_projects("").unwrap().len() == 2);

    let renamed = catalog.rename_project(beta.id, "Gamma").unwrap();
    assert_eq!(renamed.name, "Gamma");
    assert!(catalog.search_projects("beta").unwrap().is_empty());
    assert_eq!(catalog.search_projects("gam").unwrap()[0].id, beta.id);

    let updated = catalog
        .update_project_metadata(beta.id, json!({"color": "blue"}))
        .unwrap();
    assert_eq!(updated.metadata, json!({"color": "blue"}));

    std::thread::sleep(Duration::from_millis(25));
    let _ = catalog.rename_project(alpha.id, "alpha-2").unwrap();
    let by_updated: Vec<_> = catalog
        .list_projects_sorted(ProjectSort::UpdatedAt, true)
        .unwrap()
        .into_iter()
        .map(|project| project.id)
        .collect();
    assert_eq!(by_updated[0], alpha.id);

    assert!(matches!(
        catalog.create_project("   ", json!({})),
        Err(StoreError::InvalidInput { kind: "name", .. })
    ));
    assert!(matches!(
        catalog.rename_project(beta.id, "line\nbreak"),
        Err(StoreError::InvalidInput { .. })
    ));

    let design = catalog
        .create_design(beta.id, "Doc", DesignKind::Design)
        .unwrap();
    let deleted = catalog.delete_project(beta.id).unwrap();
    assert_eq!(deleted, vec![design.id]);
    assert!(catalog.get_project(beta.id).unwrap().is_none());
    assert!(catalog.get_design(design.id).unwrap().is_none());
    assert!(matches!(
        catalog.delete_project(beta.id),
        Err(StoreError::ProjectNotFound(_))
    ));
}

#[test]
fn design_crud_search_move_touch_and_recents() {
    let catalog = Catalog::open_in_memory().unwrap();
    let project = catalog.create_project("P1", json!({})).unwrap();
    let other = catalog.create_project("P2", json!({})).unwrap();

    let zebra = catalog
        .create_design(project.id, "Zebra", DesignKind::Design)
        .unwrap();
    let board = catalog
        .create_design(project.id, "Alpha Board", DesignKind::Board)
        .unwrap();
    let slides = catalog
        .create_design(project.id, "Slides", DesignKind::Slides)
        .unwrap();
    assert!(zebra.file_path.ends_with(".fig"));
    assert!(board.file_path.ends_with(".jam"));
    assert!(slides.file_path.ends_with(".deck"));
    assert!(
        zebra
            .file_path
            .starts_with(&format!("projects/{}/designs/", project.id))
    );

    let listed: Vec<_> = catalog
        .list_designs(project.id)
        .unwrap()
        .into_iter()
        .map(|design| design.name)
        .collect();
    assert_eq!(listed, vec!["Alpha Board", "Slides", "Zebra"]);

    let searched: Vec<_> = catalog
        .search_designs("EB", None)
        .unwrap()
        .into_iter()
        .map(|design| design.name)
        .collect();
    assert_eq!(searched, vec!["Zebra"]);
    assert_eq!(
        catalog
            .search_designs("board", Some(project.id))
            .unwrap()
            .len(),
        1
    );
    assert!(
        catalog
            .search_designs("board", Some(other.id))
            .unwrap()
            .is_empty()
    );

    let query = CatalogQuery {
        project_id: Some(project.id),
        kind: Some(DesignKind::Board),
        search: None,
        sort: DesignSort::Name,
        descending: false,
        limit: Some(10),
    };
    let only_boards = catalog.query_designs(&query).unwrap();
    assert_eq!(only_boards.len(), 1);
    assert_eq!(only_boards[0].id, board.id);

    let renamed = catalog.rename_design(zebra.id, "Renamed Zebra").unwrap();
    assert_eq!(renamed.name, "Renamed Zebra");
    assert_eq!(catalog.search_designs("zebra", None).unwrap().len(), 1);

    let moved = catalog.move_design(renamed.id, other.id).unwrap();
    assert_eq!(moved.project_id, other.id);
    assert!(
        moved
            .file_path
            .starts_with(&format!("projects/{}/designs/", other.id))
    );
    assert!(catalog.list_designs(project.id).unwrap().len() == 2);
    assert_eq!(catalog.list_designs(other.id).unwrap().len(), 1);
    assert_eq!(
        catalog
            .query_designs(&CatalogQuery {
                sort: DesignSort::UpdatedAt,
                ..CatalogQuery::default()
            })
            .unwrap()
            .len(),
        3
    );

    let touched = catalog.touch_design(zebra.id).unwrap();
    assert!(touched.last_opened_at.is_some());
    catalog.touch_design(board.id).unwrap();
    catalog.touch_design(zebra.id).unwrap();
    let recent: Vec<_> = catalog
        .recent_designs(10)
        .unwrap()
        .into_iter()
        .map(|design| design.id)
        .collect();
    assert_eq!(recent[0], zebra.id);
    assert_eq!(recent[1], board.id);
    assert_eq!(catalog.recent_designs(1).unwrap().len(), 1);

    catalog.delete_design(zebra.id).unwrap();
    let recent_after: Vec<_> = catalog
        .recent_designs(10)
        .unwrap()
        .into_iter()
        .map(|design| design.id)
        .collect();
    assert!(!recent_after.contains(&zebra.id));
    assert!(matches!(
        catalog.delete_design(zebra.id),
        Err(StoreError::DesignNotFound(_))
    ));
    let extra = catalog
        .create_design(project.id, "extra", DesignKind::Design)
        .unwrap();
    assert!(matches!(
        catalog.move_design(extra.id, Uuid::nil()),
        Err(StoreError::ProjectNotFound(_))
    ));
}

#[test]
fn design_indexes_follow_save_rename_and_move() {
    let dir = tempdir().unwrap();
    let store = open_store(dir.path());
    let project = store.catalog().create_project("P1", json!({})).unwrap();
    let other = store.catalog().create_project("P2", json!({})).unwrap();
    let first = create_design(&store, project.id, "Zebra");
    std::thread::sleep(Duration::from_millis(15));
    let second = create_design(&store, project.id, "Alpha");
    std::thread::sleep(Duration::from_millis(15));

    store.save_document(first.id, b"first").unwrap();
    assert_eq!(
        store.catalog().search_designs("zeb", None).unwrap()[0].id,
        first.id
    );
    assert_eq!(store.catalog().list_designs(project.id).unwrap().len(), 2);
    let updated: Vec<_> = store
        .catalog()
        .query_designs(&CatalogQuery {
            sort: DesignSort::UpdatedAt,
            descending: true,
            ..CatalogQuery::default()
        })
        .unwrap()
        .into_iter()
        .map(|design| design.id)
        .collect();
    assert_eq!(updated, vec![first.id, second.id]);

    store.catalog().rename_design(first.id, "Omega").unwrap();
    assert!(
        store
            .catalog()
            .search_designs("zeb", None)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        store.catalog().search_designs("ome", None).unwrap()[0].id,
        first.id
    );
    assert_eq!(store.catalog().list_designs(project.id).unwrap().len(), 2);

    store.catalog().move_design(first.id, other.id).unwrap();
    assert_eq!(store.catalog().list_designs(project.id).unwrap().len(), 1);
    assert_eq!(
        store.catalog().list_designs(other.id).unwrap()[0].id,
        first.id
    );
    let moved: Vec<_> = store
        .catalog()
        .query_designs(&CatalogQuery {
            project_id: Some(other.id),
            search: Some("ome".to_string()),
            ..CatalogQuery::default()
        })
        .unwrap()
        .into_iter()
        .map(|design| design.id)
        .collect();
    assert_eq!(moved, vec![first.id]);
}

#[test]
fn recents_are_trimmed_and_moved_to_front() {
    let catalog = Catalog::open_in_memory().unwrap();
    let project = catalog.create_project("P", json!({})).unwrap();
    let designs: Vec<_> = (0..MAX_RECENTS + 5)
        .map(|index| {
            catalog
                .create_design(project.id, &format!("Doc {index}"), DesignKind::Design)
                .unwrap()
        })
        .collect();
    for design in &designs {
        catalog.touch_design(design.id).unwrap();
    }
    let recent = catalog.recent_designs(MAX_RECENTS + 10).unwrap();
    assert_eq!(recent.len(), MAX_RECENTS);
    assert_eq!(recent[0].id, designs[MAX_RECENTS + 4].id);
    assert_eq!(recent[MAX_RECENTS - 1].id, designs[5].id);

    let touched = catalog.touch_design(designs[10].id).unwrap();
    assert!(touched.last_opened_at.is_some());
    let recent = catalog.recent_designs(3).unwrap();
    assert_eq!(
        recent
            .into_iter()
            .map(|design| design.id)
            .collect::<Vec<_>>(),
        vec![
            designs[10].id,
            designs[MAX_RECENTS + 4].id,
            designs[MAX_RECENTS + 3].id
        ]
    );
}

#[test]
fn settings_roundtrip_and_validation() {
    let catalog = Catalog::open_in_memory().unwrap();
    assert_eq!(catalog.get_setting("ui.theme").unwrap(), None);
    catalog
        .set_setting("ui.theme", &json!({"mode": "dark", "accent": 3}))
        .unwrap();
    catalog.set_setting("mcp/port", &json!(4123)).unwrap();
    assert_eq!(
        catalog.get_setting("ui.theme").unwrap(),
        Some(json!({"mode": "dark", "accent": 3}))
    );
    let all = catalog.list_settings().unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all["mcp/port"], json!(4123));
    assert!(catalog.remove_setting("ui.theme").unwrap());
    assert!(!catalog.remove_setting("ui.theme").unwrap());
    assert!(matches!(
        catalog.set_setting("", &json!(1)),
        Err(StoreError::InvalidInput { .. })
    ));
    assert!(matches!(
        catalog.set_setting("bad\nkey", &json!(1)),
        Err(StoreError::InvalidInput { .. })
    ));
}

#[test]
fn batch_is_atomic_and_rolls_back_on_error() {
    let catalog = Catalog::open_in_memory().unwrap();
    let (project, design) = catalog
        .batch(|batch| {
            let project = batch.create_project("Batch", json!({"a": 1}))?;
            let design = batch.create_design(project.id, "Design", DesignKind::Design)?;
            batch.set_setting("batch.flag", &json!(true))?;
            Ok((project, design))
        })
        .unwrap();
    assert_eq!(catalog.list_projects().unwrap().len(), 1);
    assert_eq!(
        catalog.get_setting("batch.flag").unwrap(),
        Some(json!(true))
    );

    let failing: Result<(), StoreError> = catalog.batch(|batch| {
        if let Some(existing) = catalog.get_project(project.id)? {
            let _ = existing;
        }
        batch.create_project("Rolled back", json!({}))?;
        batch.rename_design(design.id, "Changed")?;
        batch.remove_setting("batch.flag")?;
        Err(StoreError::invalid("test", "intentional failure"))
    });
    assert!(failing.is_err());
    assert_eq!(catalog.list_projects().unwrap().len(), 1);
    assert!(catalog.search_projects("rolled").unwrap().is_empty());
    assert_eq!(
        catalog.get_design(design.id).unwrap().unwrap().name,
        "Design"
    );
    assert_eq!(
        catalog.get_setting("batch.flag").unwrap(),
        Some(json!(true))
    );
}

#[test]
fn catalog_persists_across_reopen_and_prevents_second_writer() {
    let dir = tempdir().unwrap();
    let data_dir = dir.path().join("data");
    let design_id;
    let project_id;
    {
        let store = open_store(&data_dir);
        let project = store
            .catalog()
            .create_project("Persisted", json!({"k": "v"}))
            .unwrap();
        project_id = project.id;
        let design = create_design(&store, project.id, "Persisted design");
        design_id = design.id;
        store.save_document(design_id, b"hello persisted").unwrap();
        store.catalog().touch_design(design_id).unwrap();
        store
            .catalog()
            .set_setting("theme", &json!("light"))
            .unwrap();
        store.save_thumbnail(design_id, b"png-bytes").unwrap();

        let catalog_path = data_dir.join(CATALOG_FILE_NAME);
        let second = Catalog::open(&catalog_path);
        assert!(second.is_err());
    }
    {
        let store = open_store(&data_dir);
        let project = store.catalog().get_project(project_id).unwrap().unwrap();
        assert_eq!(project.name, "Persisted");
        assert_eq!(project.metadata, json!({"k": "v"}));
        let design = store.catalog().get_design(design_id).unwrap().unwrap();
        assert_eq!(design.name, "Persisted design");
        assert_eq!(store.load_document(design_id).unwrap(), b"hello persisted");
        assert_eq!(
            store.catalog().get_setting("theme").unwrap(),
            Some(json!("light"))
        );
        assert_eq!(
            store.load_thumbnail(design_id).unwrap(),
            Some(b"png-bytes".to_vec())
        );
        assert_eq!(store.catalog().recent_designs(5).unwrap()[0].id, design_id);
        assert_eq!(
            store.document_status(design_id).unwrap(),
            DocumentStatus::InSync
        );
    }
}

#[test]
fn atomic_save_load_delete_and_metadata_update() {
    let dir = tempdir().unwrap();
    let store = open_store(dir.path());
    let project = store.catalog().create_project("P", json!({})).unwrap();
    let design = create_design(&store, project.id, "Doc");
    assert_eq!(
        store.document_status(design.id).unwrap(),
        DocumentStatus::NeverSaved
    );
    assert!(matches!(
        store.load_document(design.id),
        Err(StoreError::DocumentNotFound(_))
    ));

    let first = b"first version";
    let saved = store.save_document(design.id, first).unwrap();
    assert_eq!(saved.size, u64::try_from(first.len()).unwrap());
    assert_eq!(
        saved.content_hash.as_deref(),
        Some(sha256_hex(first).as_str())
    );
    assert_eq!(saved.version, 1);
    assert_eq!(store.load_document(design.id).unwrap(), first);

    let second = b"second version with more bytes";
    let saved = store.save_document(design.id, second).unwrap();
    assert_eq!(saved.size, u64::try_from(second.len()).unwrap());
    assert_eq!(
        saved.content_hash.as_deref(),
        Some(sha256_hex(second).as_str())
    );
    assert_eq!(saved.version, 2);
    assert_eq!(store.load_document(design.id).unwrap(), second);
    assert!(store.catalog().pending_writes().unwrap().is_empty());

    let designs_dir = store
        .files()
        .root()
        .join(format!("projects/{}/designs", design.project_id));
    let leftovers: Vec<_> = fs::read_dir(&designs_dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".tmp-"))
        .collect();
    assert!(leftovers.is_empty());

    let deleted = store.delete_design(design.id).unwrap();
    assert_eq!(deleted.id, design.id);
    assert!(!store.files().exists(&design.file_path).unwrap());
    assert!(store.catalog().get_design(design.id).unwrap().is_none());
    assert!(matches!(
        store.load_document(design.id),
        Err(StoreError::DesignNotFound(_))
    ));
}

#[test]
fn external_modification_is_detected_and_guarded() {
    let dir = tempdir().unwrap();
    let store = open_store(dir.path());
    let project = store.catalog().create_project("P", json!({})).unwrap();
    let design = create_design(&store, project.id, "Doc");
    store.save_document(design.id, b"original").unwrap();
    assert_eq!(
        store.document_status(design.id).unwrap(),
        DocumentStatus::InSync
    );

    let full_path = store.files().root().join(&design.file_path);
    fs::write(&full_path, b"changed outside").unwrap();
    match store.document_status(design.id).unwrap() {
        DocumentStatus::ModifiedExternally {
            expected_hash,
            actual_hash,
            ..
        } => {
            assert_eq!(expected_hash, Some(sha256_hex(b"original")));
            assert_eq!(actual_hash, sha256_hex(b"changed outside"));
        }
        other => panic!("expected external modification, got {other:?}"),
    }
    assert!(matches!(
        store.save_document(design.id, b"overwrite attempt"),
        Err(StoreError::ExternalModification { .. })
    ));
    assert_eq!(fs::read(&full_path).unwrap(), b"changed outside");

    let forced = store
        .save_document_force(design.id, b"forced save")
        .unwrap();
    assert_eq!(
        forced.content_hash.as_deref(),
        Some(sha256_hex(b"forced save").as_str())
    );
    assert_eq!(
        store.document_status(design.id).unwrap(),
        DocumentStatus::InSync
    );

    fs::remove_file(&full_path).unwrap();
    assert_eq!(
        store.document_status(design.id).unwrap(),
        DocumentStatus::Missing
    );
}

#[test]
fn move_design_moves_file_and_delete_project_removes_files() {
    let dir = tempdir().unwrap();
    let store = open_store(dir.path());
    let p1 = store.catalog().create_project("P1", json!({})).unwrap();
    let p2 = store.catalog().create_project("P2", json!({})).unwrap();
    let design = create_design(&store, p1.id, "Doc");
    store.save_document(design.id, b"move me").unwrap();
    store.save_thumbnail(design.id, b"thumb").unwrap();
    let old_path = design.file_path.clone();

    let moved = store.move_design(design.id, p2.id).unwrap();
    assert_eq!(moved.project_id, p2.id);
    assert_ne!(moved.file_path, old_path);
    assert!(!store.files().exists(&old_path).unwrap());
    assert_eq!(store.load_document(design.id).unwrap(), b"move me");

    let deleted = store.delete_project(p2.id).unwrap();
    assert_eq!(deleted, vec![design.id]);
    assert!(!store.files().exists(&moved.file_path).unwrap());
    assert!(store.catalog().get_project(p2.id).unwrap().is_none());
    assert!(store.catalog().get_design(design.id).unwrap().is_none());
}

#[test]
fn recovery_rolls_forward_from_temp() {
    let dir = tempdir().unwrap();
    let design_id;
    let temp_path;
    let new_bytes = b"recovered from staged temp";
    {
        let store = open_store(dir.path());
        let project = store.catalog().create_project("P", json!({})).unwrap();
        let design = create_design(&store, project.id, "Doc");
        design_id = design.id;
        temp_path = store
            .files()
            .generate_temp_relative(&design.file_path)
            .unwrap();
        let pending = PendingWrite {
            design_id,
            project_id: project.id,
            temp_path: temp_path.clone(),
            final_path: design.file_path.clone(),
            new_hash: sha256_hex(new_bytes),
            new_size: u64::try_from(new_bytes.len()).unwrap(),
            previous_hash: None,
            started_at: crate::hash::now_millis(),
            state: PendingWriteState::Prepared,
        };
        store.catalog().put_pending_write(&pending).unwrap();
        store
            .files()
            .write_staged_at(&temp_path, new_bytes)
            .unwrap();
    }
    let store = open_store(dir.path());
    let report = store.recover().unwrap();
    assert!(
        report
            .events
            .contains(&RecoveryEvent::RolledForwardFromTemp { design_id })
    );
    assert!(store.catalog().pending_writes().unwrap().is_empty());
    assert_eq!(store.load_document(design_id).unwrap(), new_bytes);
    let design = store.catalog().get_design(design_id).unwrap().unwrap();
    assert_eq!(
        design.content_hash.as_deref(),
        Some(sha256_hex(new_bytes).as_str())
    );
    assert_eq!(design.size, u64::try_from(new_bytes.len()).unwrap());
    assert_eq!(design.version, 1);
    assert!(!store.files().exists(&temp_path).unwrap());
    assert!(store.recover().unwrap().is_clean());
}

#[test]
fn recovery_completes_final_file_and_discards_stale_state() {
    let dir = tempdir().unwrap();
    let store = open_store(dir.path());
    let project = store.catalog().create_project("P", json!({})).unwrap();
    let design = create_design(&store, project.id, "Doc");
    store.save_document(design.id, b"old version").unwrap();
    let stale_original = store.load_document(design.id).unwrap();

    // Final file already contains the new bytes, catalog metadata was not committed.
    let new_bytes = b"final already replaced";
    store
        .files()
        .write_atomic(&design.file_path, new_bytes)
        .unwrap();
    let pending = PendingWrite {
        design_id: design.id,
        project_id: project.id,
        temp_path: store
            .files()
            .generate_temp_relative(&design.file_path)
            .unwrap(),
        final_path: design.file_path.clone(),
        new_hash: sha256_hex(new_bytes),
        new_size: u64::try_from(new_bytes.len()).unwrap(),
        previous_hash: Some(sha256_hex(&stale_original)),
        started_at: crate::hash::now_millis(),
        state: PendingWriteState::Renamed,
    };
    store.catalog().put_pending_write(&pending).unwrap();
    let report = store.recover().unwrap();
    assert!(report.events.contains(&RecoveryEvent::CompletedFromFinal {
        design_id: design.id
    }));
    assert_eq!(store.load_document(design.id).unwrap(), new_bytes);
    assert_eq!(
        store
            .catalog()
            .get_design(design.id)
            .unwrap()
            .unwrap()
            .version,
        2
    );

    // Pending entry with a temp file whose hash does not match must be discarded.
    let previous = store.load_document(design.id).unwrap();
    let version_before = store
        .catalog()
        .get_design(design.id)
        .unwrap()
        .unwrap()
        .version;
    let bad_temp = store
        .files()
        .generate_temp_relative(&design.file_path)
        .unwrap();
    store
        .files()
        .write_staged_at(&bad_temp, b"unrelated bytes")
        .unwrap();
    let bad_pending = PendingWrite {
        design_id: design.id,
        project_id: project.id,
        temp_path: bad_temp.clone(),
        final_path: design.file_path.clone(),
        new_hash: sha256_hex(b"expected bytes never written"),
        new_size: 27,
        previous_hash: Some(sha256_hex(&previous)),
        started_at: crate::hash::now_millis(),
        state: PendingWriteState::Prepared,
    };
    store.catalog().put_pending_write(&bad_pending).unwrap();
    let report = store.recover().unwrap();
    assert!(report.events.contains(&RecoveryEvent::DiscardedPending {
        design_id: design.id
    }));
    assert!(!store.files().exists(&bad_temp).unwrap());
    assert_eq!(store.load_document(design.id).unwrap(), previous);
    assert_eq!(
        store
            .catalog()
            .get_design(design.id)
            .unwrap()
            .unwrap()
            .version,
        version_before
    );
}

#[test]
fn recovery_removes_stray_temp_files_without_journal() {
    let dir = tempdir().unwrap();
    let store = open_store(dir.path());
    let project = store.catalog().create_project("P", json!({})).unwrap();
    let design = create_design(&store, project.id, "Doc");
    let stray = store
        .files()
        .generate_temp_relative(&design.file_path)
        .unwrap();
    store
        .files()
        .write_staged_at(&stray, b"orphan temp")
        .unwrap();
    let report = store.recover().unwrap();
    assert!(report.events.contains(&RecoveryEvent::RemovedStrayTemp {
        path: stray.clone()
    }));
    assert!(!store.files().exists(&stray).unwrap());
}

#[test]
fn file_lock_blocks_second_writer_and_store_save() {
    let dir = tempdir().unwrap();
    let store = open_store(dir.path());
    let project = store.catalog().create_project("P", json!({})).unwrap();
    let design = create_design(&store, project.id, "Doc");
    store.save_document(design.id, b"locked test").unwrap();

    let lock = store.files().try_lock(&design.file_path).unwrap();
    assert!(lock.is_some());
    assert!(store.files().try_lock(&design.file_path).unwrap().is_none());
    assert!(matches!(
        store.save_document(design.id, b"blocked"),
        Err(StoreError::DocumentLocked { .. })
    ));
    drop(lock);
    let reacquired = store.files().try_lock(&design.file_path).unwrap();
    assert!(reacquired.is_some());
    drop(reacquired);
    store.save_document(design.id, b"now allowed").unwrap();
    let blocking = store.files().lock_exclusive(&design.file_path).unwrap();
    drop(blocking);
}

#[test]
fn large_document_roundtrip() {
    let dir = tempdir().unwrap();
    let store = open_store(dir.path());
    let project = store.catalog().create_project("P", json!({})).unwrap();
    let design = create_design(&store, project.id, "Large");
    let bytes: Vec<u8> = (0..6 * 1024 * 1024usize)
        .map(|index| u8::try_from((index * 31 + 7) % 251).unwrap())
        .collect();
    let saved = store.save_document(design.id, &bytes).unwrap();
    assert_eq!(saved.size, u64::try_from(bytes.len()).unwrap());
    assert_eq!(
        saved.content_hash.as_deref(),
        Some(sha256_hex(&bytes).as_str())
    );
    assert_eq!(store.load_document(design.id).unwrap(), bytes);
    store.delete_design(design.id).unwrap();
    assert!(!store.files().exists(&design.file_path).unwrap());
}

#[test]
fn path_traversal_is_rejected() {
    let dir = tempdir().unwrap();
    let files = DocumentFiles::new(dir.path()).unwrap();
    let bad_paths = [
        "",
        "../escape.txt",
        "/etc/passwd",
        "projects/../../escape.txt",
        "projects\\..\\escape.txt",
        "projects/./designs/a.fig",
        "C:/windows/evil",
        "bad\0name",
    ];
    for bad in bad_paths {
        assert!(validate_relative_path(bad).is_err(), "accepted {bad:?}");
        assert!(files.read(bad).is_err(), "read {bad:?}");
        assert!(files.write_atomic(bad, b"evil").is_err(), "wrote {bad:?}");
    }
    let escape = format!("../open-pencil-escape-{}", std::process::id());
    assert!(files.write_atomic(&escape, b"evil").is_err());
    let target = dir
        .path()
        .parent()
        .unwrap()
        .join(format!("open-pencil-escape-{}", std::process::id()));
    assert!(!target.exists());
}

#[cfg(unix)]
#[test]
fn symlink_targets_are_rejected() {
    use std::os::unix::fs::symlink;

    let dir = tempdir().unwrap();
    let outside = tempdir().unwrap();
    let files = DocumentFiles::new(dir.path()).unwrap();
    let outside_file = outside.path().join("outside.fig");
    fs::write(&outside_file, b"outside").unwrap();

    symlink(outside.path(), dir.path().join("linkdir")).unwrap();
    assert!(files.write_atomic("linkdir/evil.fig", b"evil").is_err());
    assert!(files.read("linkdir/outside.fig").is_err());
    assert!(!outside.path().join("evil.fig").exists());

    fs::create_dir_all(dir.path().join("projects/a/designs")).unwrap();
    symlink(
        &outside_file,
        dir.path().join("projects/a/designs/link.fig"),
    )
    .unwrap();
    assert!(
        files
            .write_atomic("projects/a/designs/link.fig", b"evil")
            .is_err()
    );
    assert!(matches!(
        files.read("projects/a/designs/link.fig"),
        Err(StoreError::SymlinkNotAllowed { .. })
    ));
    assert_eq!(fs::read(&outside_file).unwrap(), b"outside");

    let project_link = dir.path().join("projects/linkproject");
    symlink(outside.path(), &project_link).unwrap();
    assert!(
        files
            .write_atomic("projects/linkproject/designs/x.fig", b"evil")
            .is_err()
    );
    assert!(!outside.path().join("designs/x.fig").exists());
}

#[cfg(unix)]
#[test]
fn private_permissions_are_applied_on_unix() {
    use std::os::unix::fs::PermissionsExt;

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
    }

    let dir = tempdir().unwrap();
    let root = dir.path().join("data");
    let store = open_store(&root);
    let project = store.catalog().create_project("P", json!({})).unwrap();
    let design = create_design(&store, project.id, "Doc");
    store.save_document(design.id, b"secret bytes").unwrap();
    store.save_thumbnail(design.id, b"thumb").unwrap();

    assert_eq!(mode(&root), 0o700);
    assert_eq!(mode(&root.join(CATALOG_FILE_NAME)), 0o600);
    assert_eq!(mode(&root.join(format!("projects/{}", project.id))), 0o700);
    assert_eq!(
        mode(&root.join(format!("projects/{}/designs", project.id))),
        0o700
    );
    assert_eq!(mode(&root.join(&design.file_path)), 0o600);
    assert_eq!(
        mode(&root.join(format!("{}.lock", design.file_path))),
        0o600
    );
    assert_eq!(
        mode(&root.join(DocumentFiles::thumbnail_relative_path(design.id))),
        0o600
    );
}

#[test]
fn data_dir_resolution_honours_override_and_platform_defaults() {
    let override_path =
        resolve_data_dir_with(|key| (key == DATA_DIR_ENV).then(|| OsString::from("/custom/data")))
            .unwrap();
    assert_eq!(override_path, Path::new("/custom/data"));

    #[cfg(target_os = "linux")]
    {
        let default = resolve_data_dir_with(|key| match key {
            "HOME" => Some(OsString::from("/home/tester")),
            _ => None,
        })
        .unwrap();
        assert_eq!(default, Path::new("/home/tester/.local/share/open-pencil"));
        let xdg = resolve_data_dir_with(|key| match key {
            "HOME" => Some(OsString::from("/home/tester")),
            "XDG_DATA_HOME" => Some(OsString::from("/xdg")),
            _ => None,
        })
        .unwrap();
        assert_eq!(xdg, Path::new("/xdg/open-pencil"));
        assert!(matches!(
            resolve_data_dir_with(|_| None),
            Err(StoreError::DataDirUnavailable(_))
        ));
    }
}

#[test]
fn relative_path_helper_validates_generated_paths() {
    assert!(validate_relative_path("projects/abc/designs/def.fig").is_ok());
    assert!(validate_relative_path("a//b").is_ok());
    assert!(validate_relative_path("a/").is_ok());
    assert!(validate_relative_path("..").is_err());
    assert!(validate_relative_path(".").is_err());
}

fn sample_document() -> open_pencil_graph::Document {
    use open_pencil_graph::{Color, Document, DocumentKind, NodeKind, Paint, Transform};
    let mut document = Document::new(DocumentKind::Design);
    let page = document.default_page().unwrap();
    let (rect, _) = document
        .create_node(Some(page), NodeKind::Rectangle, "Rect")
        .unwrap();
    document
        .set_transform(rect, Transform::new(10.0, 20.0, 100.0, 50.0))
        .unwrap();
    document
        .set_fills(rect, vec![Paint::solid(Color::new(1.0, 0.0, 0.0, 1.0))])
        .unwrap();
    document
}

fn document_bytes(name: &str) -> Vec<u8> {
    format!("document:{name}").into_bytes()
}

fn zip_entries(entries: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write;
    let mut output = Vec::new();
    {
        let mut archive = rawzip::ZipArchiveWriter::new(&mut output);
        for (name, data) in entries {
            let (mut file, config) = archive
                .new_file(*name)
                .compression_method(rawzip::CompressionMethod::STORE)
                .start()
                .unwrap();
            let mut writer = config.wrap(&mut file);
            writer.write_all(data).unwrap();
            let (_, descriptor) = writer.finish().unwrap();
            file.finish(descriptor).unwrap();
        }
        archive.finish().unwrap();
    }
    output
}

#[test]
fn thumbnail_generation_validation_store_clear_and_invalidation() {
    let dir = tempdir().unwrap();
    let store = open_store(dir.path());
    let project = store.catalog().create_project("P", json!({})).unwrap();
    let design = create_design(&store, project.id, "Doc");
    let document = sample_document();

    let png = generate_design_thumbnail(&document, 64).unwrap();
    let dimensions = validate_thumbnail_png(&png).unwrap();
    assert!(dimensions.width > 0 && dimensions.width <= 64);
    assert!(dimensions.height > 0 && dimensions.height <= 64);

    let decoded = open_pencil_render::decode_image_bytes(&png).unwrap();
    assert_eq!(decoded.width(), dimensions.width);
    assert_eq!(decoded.height(), dimensions.height);

    assert!(matches!(
        generate_design_thumbnail(&document, 0),
        Err(StoreError::InvalidInput {
            kind: "thumbnail size",
            ..
        })
    ));
    assert!(matches!(
        generate_design_thumbnail(&document, MAX_THUMBNAIL_DIMENSION + 1),
        Err(StoreError::LimitExceeded {
            kind: "thumbnail size",
            ..
        })
    ));

    let saved = store
        .store_design_thumbnail(design.id, &document, 64)
        .unwrap();
    assert!(saved.thumbnail.is_some());
    assert_eq!(
        store.get_design_thumbnail(design.id).unwrap(),
        Some(png.clone())
    );

    let regenerated = store
        .regenerate_thumbnail(design.id, &document, 32)
        .unwrap();
    assert!(regenerated.thumbnail.is_some());
    let small =
        validate_thumbnail_png(&store.get_design_thumbnail(design.id).unwrap().unwrap()).unwrap();
    assert!(small.width <= 32 && small.height <= 32);

    store.save_document(design.id, b"new content").unwrap();
    assert_eq!(store.get_design_thumbnail(design.id).unwrap(), None);
    assert!(
        !store
            .files()
            .exists(&DocumentFiles::thumbnail_relative_path(design.id))
            .unwrap()
    );

    let stored = store.store_thumbnail_from_png(design.id, &png).unwrap();
    assert_eq!(
        stored.thumbnail.as_deref(),
        Some(DocumentFiles::thumbnail_relative_path(design.id).as_str())
    );
    let cleared = store.clear_design_thumbnail(design.id).unwrap();
    assert!(cleared.thumbnail.is_none());
    assert_eq!(store.get_design_thumbnail(design.id).unwrap(), None);

    assert!(matches!(
        store.store_thumbnail_from_png(design.id, b"not a png"),
        Err(StoreError::InvalidInput {
            kind: "thumbnail",
            ..
        })
    ));
    let oversized = vec![0u8; MAX_THUMBNAIL_BYTES + 1];
    assert!(matches!(
        store.store_thumbnail_from_png(design.id, &oversized),
        Err(StoreError::LimitExceeded {
            kind: "thumbnail bytes",
            ..
        })
    ));
    let mut bad_dimensions = png.clone();
    bad_dimensions[16..20].copy_from_slice(&5000u32.to_be_bytes());
    assert!(matches!(
        validate_thumbnail_png(&bad_dimensions),
        Err(StoreError::LimitExceeded {
            kind: "thumbnail dimension",
            ..
        })
    ));
}

#[test]
fn recent_files_record_limit_dedupe_clear_and_persist() {
    let dir = tempdir().unwrap();
    let design_id;
    {
        let store = open_store(dir.path());
        let project = store.catalog().create_project("P", json!({})).unwrap();
        let first = create_design(&store, project.id, "First");
        let second = create_design(&store, project.id, "Second");
        let third = create_design(&store, project.id, "Third");
        design_id = second.id;

        store.record_recent(first.id).unwrap();
        store.record_recent(second.id).unwrap();
        store.record_recent(first.id).unwrap();
        let recent: Vec<_> = store
            .list_recent(10)
            .unwrap()
            .into_iter()
            .map(|design| design.id)
            .collect();
        assert_eq!(recent, vec![first.id, second.id]);
        assert_eq!(store.list_recent(1).unwrap()[0].id, first.id);
        assert!(store.list_recent(0).unwrap().is_empty());

        store.record_recent(third.id).unwrap();
        let recent: Vec<_> = store
            .list_recent(10)
            .unwrap()
            .into_iter()
            .map(|design| design.id)
            .collect();
        assert_eq!(recent, vec![third.id, first.id, second.id]);

        store.clear_recent().unwrap();
        assert!(store.list_recent(10).unwrap().is_empty());
        store.record_recent(second.id).unwrap();
        assert_eq!(store.list_recent(10).unwrap()[0].id, second.id);
        assert!(matches!(
            store.record_recent(Uuid::nil()),
            Err(StoreError::DesignNotFound(_))
        ));
    }
    let store = open_store(dir.path());
    assert_eq!(store.list_recent(10).unwrap()[0].id, design_id);
}

#[test]
fn project_bundle_roundtrip_conflicts_limits_and_design_export() {
    let source_dir = tempdir().unwrap();
    let source = open_store(source_dir.path());
    let project = source
        .catalog()
        .create_project("Bundle", json!({"version": 1}))
        .unwrap();
    let first = create_design(&source, project.id, "First");
    let second = create_design(&source, project.id, "Second");
    let first_bytes = document_bytes("First");
    let second_bytes = document_bytes("Second");
    source.save_document(first.id, &first_bytes).unwrap();
    source.save_document(second.id, &second_bytes).unwrap();
    let thumbnail = generate_design_thumbnail(&sample_document(), 32).unwrap();
    source
        .store_thumbnail_from_png(first.id, &thumbnail)
        .unwrap();

    let bundle = source.export_project_bundle(project.id).unwrap();
    assert!(bundle.starts_with(b"PK"));

    let dest_dir = tempdir().unwrap();
    let dest = open_store(dest_dir.path());
    let report = dest.import_project_bundle(&bundle).unwrap();
    assert!(!report.remapped_project);
    assert_eq!(report.remapped_designs, 0);
    assert_eq!(report.project.id, project.id);
    assert_eq!(report.project.name, "Bundle");
    assert_eq!(report.project.metadata, json!({"version": 1}));
    assert_eq!(report.designs.len(), 2);
    let imported_first = report
        .designs
        .iter()
        .find(|design| design.name == "First")
        .unwrap();
    let imported_second = report
        .designs
        .iter()
        .find(|design| design.name == "Second")
        .unwrap();
    assert_eq!(imported_first.id, first.id);
    assert_eq!(imported_second.id, second.id);
    assert_eq!(dest.load_document(first.id).unwrap(), first_bytes);
    assert_eq!(dest.load_document(second.id).unwrap(), second_bytes);
    assert_eq!(
        dest.get_design_thumbnail(first.id).unwrap(),
        Some(thumbnail.clone())
    );

    let second_import = dest.import_project_bundle(&bundle).unwrap();
    assert!(second_import.remapped_project);
    assert_eq!(second_import.remapped_designs, 2);
    assert_ne!(second_import.project.id, project.id);
    for imported in &second_import.designs {
        assert!(
            !report
                .designs
                .iter()
                .any(|original| original.id == imported.id)
        );
    }
    assert_eq!(dest.catalog().list_projects().unwrap().len(), 2);
    assert_eq!(second_import.designs.len(), 2);
    assert_eq!(
        dest.load_document(second_import.designs[0].id).unwrap(),
        if second_import.designs[0].name == "First" {
            first_bytes.clone()
        } else {
            second_bytes.clone()
        }
    );

    let single_bundle = source.export_design_bundle(first.id).unwrap();
    let single_store_dir = tempdir().unwrap();
    let single_store = open_store(single_store_dir.path());
    let single = single_store.import_project_bundle(&single_bundle).unwrap();
    assert_eq!(single.designs.len(), 1);
    assert_eq!(single.designs[0].id, first.id);
    assert_eq!(single_store.load_document(first.id).unwrap(), first_bytes);
    assert_eq!(
        single_store.get_design_thumbnail(first.id).unwrap(),
        Some(thumbnail)
    );

    assert!(matches!(
        source.export_project_bundle(Uuid::nil()),
        Err(StoreError::ProjectNotFound(_))
    ));
    let design_limit = BundleLimits {
        max_designs: 1,
        ..BundleLimits::default()
    };
    assert!(matches!(
        source.export_project_bundle_with_limits(project.id, &design_limit),
        Err(StoreError::LimitExceeded {
            kind: "bundle designs",
            ..
        })
    ));
    let size_limit = BundleLimits {
        max_bundle_bytes: 16,
        ..BundleLimits::default()
    };
    assert!(matches!(
        dest.import_project_bundle_with_limits(&bundle, &size_limit),
        Err(StoreError::LimitExceeded {
            kind: "bundle bytes",
            ..
        })
    ));
}

#[test]
fn project_bundle_rejects_corrupt_and_unsafe_archives() {
    let dir = tempdir().unwrap();
    let store = open_store(dir.path());

    assert!(matches!(
        store.import_project_bundle(b"not a zip archive"),
        Err(StoreError::InvalidBundle { .. })
    ));
    assert!(matches!(
        store.import_project_bundle(b""),
        Err(StoreError::InvalidBundle { .. })
    ));

    let project_id = Uuid::new_v4();
    let design_id = Uuid::new_v4();
    let project_json = json!({
        "id": project_id,
        "name": "P",
        "metadata": {},
        "created_at": 1,
        "updated_at": 1
    });
    let wrong_format = json!({
        "format": "wrong",
        "exported_at": 1,
        "project": project_json,
        "designs": []
    });
    let wrong_manifest = serde_json::to_vec(&wrong_format).unwrap();
    let archive = zip_entries(&[("manifest.json", &wrong_manifest)]);
    assert!(matches!(
        store.import_project_bundle(&archive),
        Err(StoreError::InvalidBundle { .. })
    ));

    let missing_document = json!({
        "format": PROJECT_BUNDLE_FORMAT,
        "exported_at": 1,
        "project": project_json,
        "designs": [{
            "id": design_id,
            "name": "D",
            "kind": "Design",
            "created_at": 1,
            "updated_at": 1,
            "document": {
                "path": "documents/missing.fig",
                "size": 1,
                "sha256": sha256_hex(b"x")
            }
        }]
    });
    let missing_manifest = serde_json::to_vec(&missing_document).unwrap();
    let archive = zip_entries(&[("manifest.json", &missing_manifest)]);
    assert!(matches!(
        store.import_project_bundle(&archive),
        Err(StoreError::InvalidBundle { .. })
    ));

    let bad_hash = json!({
        "format": PROJECT_BUNDLE_FORMAT,
        "exported_at": 1,
        "project": project_json,
        "designs": [{
            "id": design_id,
            "name": "D",
            "kind": "Design",
            "created_at": 1,
            "updated_at": 1,
            "document": {
                "path": "documents/x.fig",
                "size": 1,
                "sha256": sha256_hex(b"different")
            }
        }]
    });
    let bad_hash_manifest = serde_json::to_vec(&bad_hash).unwrap();
    let archive = zip_entries(&[
        ("manifest.json", &bad_hash_manifest),
        ("documents/x.fig", b"y"),
    ]);
    assert!(matches!(
        store.import_project_bundle(&archive),
        Err(StoreError::InvalidBundle { .. })
    ));

    let archive = zip_entries(&[("../escape", b"evil")]);
    assert!(matches!(
        store.import_project_bundle(&archive),
        Err(StoreError::InvalidBundle { .. })
    ));
}

#[test]
fn cache_cleanup_prunes_stale_thumbnails_and_enforces_budget() {
    let dir = tempdir().unwrap();
    let store = open_store(dir.path());
    let project = store.catalog().create_project("P", json!({})).unwrap();
    let first = create_design(&store, project.id, "First");
    let second = create_design(&store, project.id, "Second");
    let thumbnail = generate_design_thumbnail(&sample_document(), 16).unwrap();
    store
        .store_thumbnail_from_png(first.id, &thumbnail)
        .unwrap();
    store
        .store_thumbnail_from_png(second.id, &thumbnail)
        .unwrap();
    let thumbnails_dir = store.files().root().join(THUMBNAILS_DIR);
    let temp_name = "stale.png.tmp-1-abc";
    fs::write(thumbnails_dir.join(temp_name), b"temp").unwrap();
    let report = store.recover().unwrap();
    assert!(report.events.contains(&RecoveryEvent::RemovedStrayTemp {
        path: format!("{THUMBNAILS_DIR}/{temp_name}"),
    }));
    assert!(!thumbnails_dir.join(temp_name).exists());

    fs::write(thumbnails_dir.join("orphan.png"), b"orphan").unwrap();
    fs::write(thumbnails_dir.join("other.png.tmp-2-def"), b"temp").unwrap();
    let report = store.cleanup_cache(u64::MAX).unwrap();
    assert_eq!(
        report.removed_temp_files,
        vec![format!("{THUMBNAILS_DIR}/other.png.tmp-2-def")]
    );
    assert_eq!(
        report.removed_orphan_thumbnails,
        vec![format!("{THUMBNAILS_DIR}/orphan.png")]
    );
    assert!(report.removed_oversized_thumbnails.is_empty());
    assert!(store.get_design_thumbnail(first.id).unwrap().is_some());
    assert!(store.get_design_thumbnail(second.id).unwrap().is_some());

    let report = store.cleanup_cache(0).unwrap();
    assert_eq!(report.removed_oversized_thumbnails.len(), 2);
    assert!(report.bytes_freed > 0);
    assert!(
        store
            .catalog()
            .get_design(first.id)
            .unwrap()
            .unwrap()
            .thumbnail
            .is_none()
    );
    assert!(
        store
            .catalog()
            .get_design(second.id)
            .unwrap()
            .unwrap()
            .thumbnail
            .is_none()
    );
    assert_eq!(store.get_design_thumbnail(first.id).unwrap(), None);
    assert!(store.cleanup_cache(u64::MAX).unwrap().is_clean());
}

#[test]
fn published_library_metadata_updates_and_cascades_with_design() {
    let dir = tempdir().unwrap();
    let store = open_store(dir.path());
    let project = store.catalog().create_project("P", json!({})).unwrap();
    let design = create_design(&store, project.id, "Library");

    let published = store
        .publish_library(
            design.id,
            "UI Kit",
            "1.0.0",
            vec![PublishedComponent {
                id: String::from("button"),
                name: String::from("Button"),
            }],
        )
        .unwrap();
    assert_eq!(published.design_id, design.id);
    assert_eq!(published.version, "1.0.0");
    assert_eq!(published.components.len(), 1);
    assert_eq!(
        store.get_published_library(published.id).unwrap(),
        Some(published.clone())
    );
    assert_eq!(
        store.published_library_for_design(design.id).unwrap(),
        Some(published.clone())
    );

    let updated = store
        .publish_library(
            design.id,
            "UI Kit",
            "1.1.0",
            vec![
                PublishedComponent {
                    id: String::from("button"),
                    name: String::from("Button"),
                },
                PublishedComponent {
                    id: String::from("input"),
                    name: String::from("Input"),
                },
            ],
        )
        .unwrap();
    assert_eq!(updated.id, published.id);
    assert_eq!(updated.published_at, published.published_at);
    assert_eq!(updated.version, "1.1.0");
    assert_eq!(updated.components.len(), 2);
    assert_eq!(store.list_published_libraries().unwrap().len(), 1);

    assert!(matches!(
        store.publish_library(design.id, "UI Kit", "", vec![]),
        Err(StoreError::InvalidInput {
            kind: "version",
            ..
        })
    ));
    assert!(matches!(
        store.publish_library(
            design.id,
            "UI Kit",
            "1.0.0",
            vec![PublishedComponent {
                id: String::new(),
                name: String::from("Bad"),
            }],
        ),
        Err(StoreError::InvalidInput {
            kind: "component id",
            ..
        })
    ));
    assert!(matches!(
        store.publish_library(Uuid::nil(), "Kit", "1.0.0", vec![]),
        Err(StoreError::DesignNotFound(_))
    ));

    store.unpublish_library(published.id).unwrap();
    assert!(store.get_published_library(published.id).unwrap().is_none());
    assert!(matches!(
        store.unpublish_library(published.id),
        Err(StoreError::LibraryNotFound(_))
    ));

    let republished = store
        .publish_library(design.id, "UI Kit", "2.0.0", vec![])
        .unwrap();
    store.delete_design(design.id).unwrap();
    assert!(
        store
            .published_library_for_design(design.id)
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .get_published_library(republished.id)
            .unwrap()
            .is_none()
    );
    assert!(store.list_published_libraries().unwrap().is_empty());
}
