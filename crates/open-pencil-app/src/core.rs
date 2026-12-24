//! Synchronous library controller on top of [`open_pencil_store::Store`].
//!
//! `LibraryCore` owns the store, selection, filters, persisted preferences, and the open editor
//! session. Every operation is a small typed method returning `Result`; the UI never calls the
//! store directly. In the desktop app a [`crate::worker::StoreWorker`] owns this type on a
//! background thread, while tests drive it directly.

use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};

use open_pencil_graph::{Document, DocumentKind as GraphDocumentKind};
use open_pencil_io::{DocumentFormat, IoRegistry};
use open_pencil_store::{
    CatalogQuery, Design, DesignId, DesignKind, DesignSort, DocumentStatus, Project, ProjectId,
    ProjectSort, RecoveryReport, Store, StoreError,
};
use serde_json::Value;

use crate::error::AppError;
use crate::i18n::{self, Locale};
use crate::model::{
    self, DesignFilter, DesignRow, EditorSession, LibrarySnapshot, ProjectRow, ThemeMode, ThemeSeed,
};

/// Catalog setting key for the persisted theme preference (`"system" | "light" | "dark"`).
pub const SETTING_THEME: &str = "ui.theme";
/// Catalog setting key for the persisted Material You accent seed.
pub const SETTING_THEME_SEED: &str = "ui.theme_seed";
/// Catalog setting key for the persisted interface locale.
pub const SETTING_LOCALE: &str = "ui.locale";
/// Catalog setting key for the last selected project (UUID string, removed for Recent).
pub const SETTING_SELECTED_PROJECT: &str = "ui.last_project";
/// Catalog setting key for the last opened design (UUID string, removed when closed).
pub const SETTING_LAST_DESIGN: &str = "ui.last_opened_design";

/// Default project name used when a design is created before any project exists.
pub const DEFAULT_PROJECT_NAME: &str = "My project";
/// Maximum number of designs returned when browsing all designs without a search query.
const BROWSE_LIMIT: Option<usize> = Some(60);

/// Commands sent from the UI thread to the store worker.
#[derive(Debug, Clone)]
pub enum Command {
    /// Selects a project section, or Recent when `None`.
    SelectSection(Option<ProjectId>),
    /// Replaces the library search query.
    SearchChanged(String),
    /// Replaces the document kind filter.
    KindFilterChanged(DesignFilter),
    /// Replaces the sort key (direction is preserved).
    SortChanged(DesignSort),
    /// Flips ascending/descending order.
    ToggleSortDirection,
    /// Selects and persists the theme preference.
    SetTheme(ThemeMode),
    /// Selects and persists the Material You accent seed.
    SetThemeSeed(ThemeSeed),
    /// Selects and persists the interface locale.
    SetLocale(Locale),
    /// Creates a project and selects it.
    CreateProject {
        /// Requested project name.
        name: String,
    },
    /// Renames a project.
    RenameProject {
        /// Project to rename.
        id: ProjectId,
        /// New display name.
        name: String,
    },
    /// Deletes a project and its designs.
    DeleteProject(ProjectId),
    /// Creates a design, defaulting to the selected (or first/new) project.
    CreateDesign {
        /// Explicit target project; `None` uses the current section or a sensible default.
        project_id: Option<ProjectId>,
        /// Display name.
        name: String,
        /// Document kind.
        kind: DesignKind,
        /// Open the new design in the editor immediately.
        open: bool,
    },
    /// Opens a design in the editor and records it as recent.
    OpenDesign(DesignId),
    /// Returns to the library and clears the last-opened design setting.
    CloseEditor,
    /// Renames a design.
    RenameDesign {
        /// Design to rename.
        id: DesignId,
        /// New display name.
        name: String,
    },
    /// Deletes a design and its document file.
    DeleteDesign(DesignId),
    /// Moves a design to another project.
    MoveDesign {
        /// Design to move.
        id: DesignId,
        /// Destination project.
        target_project_id: ProjectId,
    },
    /// Serializes and stores the open document in the background.
    SaveDocument {
        /// Design being saved.
        design_id: DesignId,
        /// Immutable document snapshot taken on the UI thread.
        document: Box<Document>,
    },
    /// Imports a `.fig`, `.jam`, or `.deck` file from disk into the library.
    ImportDesign {
        /// Absolute path of the file to import.
        path: PathBuf,
    },
    /// Imports a document file from disk and opens it in the editor.
    OpenDocument {
        /// Path of the file to import and open.
        path: PathBuf,
    },
}

/// Library controller with a synchronous `Store` handle.
pub struct LibraryCore {
    store: Store,
    section: Option<ProjectId>,
    search: String,
    kind_filter: DesignFilter,
    sort: DesignSort,
    descending: bool,
    theme: ThemeMode,
    theme_seed: ThemeSeed,
    locale: Locale,
    editor_design: Option<DesignId>,
}

impl LibraryCore {
    /// Opens the store at `data_dir` and runs crash recovery.
    pub fn open(data_dir: impl AsRef<Path>) -> Result<(Self, RecoveryReport), AppError> {
        let (store, report) = Store::open_and_recover(data_dir)?;
        let core = Self::from_store(store)?;
        Ok((core, report))
    }

    /// Builds a controller from an already opened store, restoring persisted settings.
    pub fn from_store(store: Store) -> Result<Self, AppError> {
        let catalog = store.catalog();

        let theme = match read_setting_string(&store, SETTING_THEME)? {
            Some(value) => ThemeMode::parse(&value).unwrap_or_default(),
            None => ThemeMode::default(),
        };
        let theme_seed = match read_setting_string(&store, SETTING_THEME_SEED)? {
            Some(value) => ThemeSeed::parse(&value).unwrap_or_default(),
            None => ThemeSeed::default(),
        };
        let locale = match read_setting_string(&store, SETTING_LOCALE)? {
            Some(value) => Locale::parse(&value).unwrap_or_default(),
            None => Locale::default(),
        };

        let mut section = None;
        if let Some(value) = read_setting_string(&store, SETTING_SELECTED_PROJECT)? {
            match value.parse::<ProjectId>() {
                Ok(id) if catalog.get_project(id)?.is_some() => section = Some(id),
                _ => {
                    let _removed = catalog.remove_setting(SETTING_SELECTED_PROJECT)?;
                }
            }
        }

        let mut editor_design = None;
        if let Some(value) = read_setting_string(&store, SETTING_LAST_DESIGN)? {
            match value.parse::<DesignId>() {
                Ok(id) if catalog.get_design(id)?.is_some() => editor_design = Some(id),
                _ => {
                    let _removed = catalog.remove_setting(SETTING_LAST_DESIGN)?;
                }
            }
        }

        Ok(Self {
            store,
            section,
            search: String::new(),
            kind_filter: DesignFilter::All,
            sort: DesignSort::LastOpenedAt,
            descending: true,
            theme,
            theme_seed,
            locale,
            editor_design,
        })
    }

    /// Access the underlying store (for the future document/editor stage and tests).
    pub const fn store(&self) -> &Store {
        &self.store
    }

    /// Current theme preference.
    pub const fn theme(&self) -> ThemeMode {
        self.theme
    }

    /// Current Material You accent seed.
    pub const fn theme_seed(&self) -> ThemeSeed {
        self.theme_seed
    }

    /// Current interface locale.
    pub const fn locale(&self) -> Locale {
        self.locale
    }

    /// Applies one command and returns the new presentation snapshot.
    pub fn apply(&mut self, command: Command) -> Result<LibrarySnapshot, AppError> {
        match command {
            Command::SelectSection(section) => self.select_section(section)?,
            Command::SearchChanged(query) => self.set_search(query),
            Command::KindFilterChanged(filter) => self.kind_filter = filter,
            Command::SortChanged(sort) => self.sort = sort,
            Command::ToggleSortDirection => self.descending = !self.descending,
            Command::SetTheme(mode) => self.set_theme(mode)?,
            Command::SetThemeSeed(seed) => self.set_theme_seed(seed)?,
            Command::SetLocale(locale) => self.set_locale(locale)?,
            Command::CreateProject { name } => {
                self.create_project(&name)?;
            }
            Command::RenameProject { id, name } => {
                self.rename_project(id, &name)?;
            }
            Command::DeleteProject(id) => self.delete_project(id)?,
            Command::CreateDesign {
                project_id,
                name,
                kind,
                open,
            } => {
                let design = self.create_design(project_id, &name, kind)?;
                if open {
                    self.open_design(design.id)?;
                }
            }
            Command::OpenDesign(id) => self.open_design(id)?,
            Command::CloseEditor => self.close_editor()?,
            Command::RenameDesign { id, name } => {
                self.rename_design(id, &name)?;
            }
            Command::DeleteDesign(id) => self.delete_design(id)?,
            Command::MoveDesign {
                id,
                target_project_id,
            } => {
                self.move_design(id, target_project_id)?;
            }
            Command::SaveDocument {
                design_id,
                document,
            } => {
                self.save_document_data(design_id, &document)?;
            }
            Command::ImportDesign { path } => {
                let design = self.import_document(&path)?;
                if self.section != Some(design.project_id) {
                    self.persist_setting(SETTING_SELECTED_PROJECT, &design.project_id.to_string())?;
                    self.section = Some(design.project_id);
                }
            }
            Command::OpenDocument { path } => {
                let design = self.import_document(&path)?;
                self.open_design(design.id)?;
            }
        }
        self.snapshot()
    }

    /// Replaces the search query without touching persisted state.
    pub fn set_search(&mut self, query: String) {
        self.search = query;
    }

    /// Selects a project section (`Some`) or Recent (`None`), persisting the choice.
    pub fn select_section(&mut self, project: Option<ProjectId>) -> Result<(), AppError> {
        match project {
            Some(id) => {
                let project = self
                    .store
                    .catalog()
                    .get_project(id)?
                    .ok_or(StoreError::ProjectNotFound(id))?;
                self.persist_setting(SETTING_SELECTED_PROJECT, &project.id.to_string())?;
                self.section = Some(project.id);
            }
            None => {
                self.clear_setting(SETTING_SELECTED_PROJECT)?;
                self.section = None;
            }
        }
        Ok(())
    }

    /// Creates a project, selects it, and returns the record.
    pub fn create_project(&mut self, name: &str) -> Result<Project, AppError> {
        let project = self
            .store
            .catalog()
            .create_project(name, empty_metadata())?;
        self.persist_setting(SETTING_SELECTED_PROJECT, &project.id.to_string())?;
        self.section = Some(project.id);
        Ok(project)
    }

    /// Renames a project.
    pub fn rename_project(&mut self, id: ProjectId, new_name: &str) -> Result<Project, AppError> {
        Ok(self.store.catalog().rename_project(id, new_name)?)
    }

    /// Deletes a project and its designs, closing or resetting affected state.
    pub fn delete_project(&mut self, id: ProjectId) -> Result<(), AppError> {
        let removed = self.store.delete_project(id)?;
        if self.section == Some(id) {
            self.section = None;
            self.clear_setting(SETTING_SELECTED_PROJECT)?;
        }
        if let Some(editor_id) = self.editor_design
            && (removed.contains(&editor_id)
                || self.store.catalog().get_design(editor_id)?.is_none())
        {
            self.editor_design = None;
            self.clear_setting(SETTING_LAST_DESIGN)?;
        }
        Ok(())
    }

    /// Creates a design in `project_id`, or in the selected/first/default project.
    pub fn create_design(
        &mut self,
        project_id: Option<ProjectId>,
        name: &str,
        kind: DesignKind,
    ) -> Result<Design, AppError> {
        let target_id = match project_id {
            Some(id) => id,
            None => self.resolve_design_target()?,
        };
        let design = self.store.catalog().create_design(target_id, name, kind)?;
        if self.section != Some(target_id) {
            self.persist_setting(SETTING_SELECTED_PROJECT, &target_id.to_string())?;
            self.section = Some(target_id);
        }
        Ok(design)
    }

    /// Loads the document bytes for a design and parses them into a graph document.
    ///
    /// A design that was never saved yields a fresh document with one Canvas page; a saved `.fig`
    /// family file is decoded through the IO layer. The document name follows the catalog name.
    pub fn load_document_for_editor(&mut self, id: DesignId) -> Result<Document, AppError> {
        let design = self
            .store
            .catalog()
            .get_design(id)?
            .ok_or(StoreError::DesignNotFound(id))?;
        match self.store.document_status(id)? {
            DocumentStatus::NeverSaved => Ok(Document::new_named(
                graph_document_kind(design.kind),
                design.name,
            )),
            DocumentStatus::Missing => Err(StoreError::DocumentNotFound(id).into()),
            DocumentStatus::InSync | DocumentStatus::ModifiedExternally { .. } => {
                let bytes = self.store.load_document(id)?;
                let format = DocumentFormat::from_document_kind(graph_document_kind(design.kind));
                let mut document = open_pencil_io::read_document_with_format(&bytes, format)?;
                document.set_name(design.name);
                Ok(document)
            }
        }
    }

    /// Whether the design has never been saved (no file exists yet).
    pub fn design_is_new(&self, id: DesignId) -> Result<bool, AppError> {
        Ok(matches!(
            self.store.document_status(id)?,
            DocumentStatus::NeverSaved
        ))
    }

    /// Serializes a document for export in an explicit format.
    pub fn export_document_data(
        document: &Document,
        format: DocumentFormat,
    ) -> Result<Vec<u8>, AppError> {
        Ok(IoRegistry::new().write_document_as(document, format)?)
    }

    /// Serializes a document in the format matching the design kind and stores it atomically.
    pub fn save_document_data(
        &mut self,
        id: DesignId,
        document: &Document,
    ) -> Result<Design, AppError> {
        let design = self
            .store
            .catalog()
            .get_design(id)?
            .ok_or(StoreError::DesignNotFound(id))?;
        let format = DocumentFormat::from_document_kind(graph_document_kind(design.kind));
        let bytes = open_pencil_io::write_document_as(document, format)?;
        Ok(self.store.save_document(id, &bytes)?)
    }

    /// Imports a `.fig`/`.jam`/`.deck`/`.svg`/`.psd`/`.psb` file into the selected (or default) project.
    ///
    /// The file is bounded by the IO limits, parsed before any catalog record is created, and
    /// written back in canonical form through the store. A failed store write rolls back the
    /// catalog entry so a broken import never leaves a dangling design behind.
    pub fn import_document(&mut self, path: &Path) -> Result<Design, AppError> {
        let format = DocumentFormat::from_path(path).ok_or_else(|| {
            AppError::Message(
                i18n::t(
                    self.locale,
                    "Unsupported file type. Choose a .fig, .jam, .deck, .svg, or .psd design file.",
                )
                .to_owned(),
            )
        })?;
        if !format.is_supported() {
            let extension = format.extension().to_owned();
            return Err(AppError::Message(i18n::format(
                self.locale,
                "Unsupported file type .{0}. Choose a .fig, .jam, .deck, .svg, or .psd design file.",
                &[&extension],
            )));
        }
        let file = File::open(path).map_err(|error| {
            AppError::Message(i18n::format(
                self.locale,
                "Could not open the selected file: {0}",
                &[&error.to_string()],
            ))
        })?;
        let registry = IoRegistry::new();
        let document = registry.read_reader(file, Some(format)).map_err(|error| {
            AppError::Message(i18n::format(
                self.locale,
                "Could not import the design: {0}",
                &[&error.to_string()],
            ))
        })?;
        let kind = design_kind_from_graph(document.kind());
        let raw_name = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .map(str::trim)
            .filter(|stem| !stem.is_empty())
            .unwrap_or_else(|| i18n::t(self.locale, "Imported design"));
        let mut name = String::with_capacity(raw_name.len().min(255));
        name.extend(raw_name.chars().take(255));
        let target = self.resolve_design_target()?;
        let target_format = DocumentFormat::from_document_kind(document.kind());
        let canonical = registry.write_document_as(&document, target_format)?;
        let design = self.store.catalog().create_design(target, &name, kind)?;
        match self.store.save_document(design.id, &canonical) {
            Ok(saved) => Ok(saved),
            Err(error) => {
                drop_result(self.store.catalog().delete_design(design.id));
                Err(error.into())
            }
        }
    }

    fn resolve_design_target(&mut self) -> Result<ProjectId, AppError> {
        if let Some(id) = self.section
            && self.store.catalog().get_project(id)?.is_some()
        {
            return Ok(id);
        }
        if let Some(project) = self
            .store
            .catalog()
            .list_projects_sorted(ProjectSort::Name, false)?
            .into_iter()
            .next()
        {
            return Ok(project.id);
        }
        let created = self
            .store
            .catalog()
            .create_project(DEFAULT_PROJECT_NAME, empty_metadata())?;
        Ok(created.id)
    }

    /// Opens a design in the editor, updates recency, and persists the selection.
    pub fn open_design(&mut self, id: DesignId) -> Result<(), AppError> {
        let design = self
            .store
            .catalog()
            .get_design(id)?
            .ok_or(StoreError::DesignNotFound(id))?;
        self.store.catalog().touch_design(id)?;
        self.persist_setting(SETTING_LAST_DESIGN, &id.to_string())?;
        if self.section != Some(design.project_id) {
            self.persist_setting(SETTING_SELECTED_PROJECT, &design.project_id.to_string())?;
            self.section = Some(design.project_id);
        }
        self.editor_design = Some(id);
        Ok(())
    }

    /// Closes the editor and clears the persisted last-opened design.
    pub fn close_editor(&mut self) -> Result<(), AppError> {
        self.editor_design = None;
        self.clear_setting(SETTING_LAST_DESIGN)?;
        Ok(())
    }

    /// Renames a design.
    pub fn rename_design(&mut self, id: DesignId, new_name: &str) -> Result<Design, AppError> {
        Ok(self.store.catalog().rename_design(id, new_name)?)
    }

    /// Deletes a design and its document file.
    pub fn delete_design(&mut self, id: DesignId) -> Result<(), AppError> {
        self.store.delete_design(id)?;
        if self.editor_design == Some(id) {
            self.editor_design = None;
            self.clear_setting(SETTING_LAST_DESIGN)?;
        }
        Ok(())
    }

    /// Moves a design to another project.
    pub fn move_design(
        &mut self,
        id: DesignId,
        target_project_id: ProjectId,
    ) -> Result<Design, AppError> {
        Ok(self.store.move_design(id, target_project_id)?)
    }

    /// Sets and persists the theme preference.
    pub fn set_theme(&mut self, mode: ThemeMode) -> Result<(), AppError> {
        if self.theme != mode {
            self.persist_setting(SETTING_THEME, mode.as_str())?;
            self.theme = mode;
        }
        Ok(())
    }

    /// Sets and persists the Material You accent seed.
    pub fn set_theme_seed(&mut self, seed: ThemeSeed) -> Result<(), AppError> {
        if self.theme_seed != seed {
            self.persist_setting(SETTING_THEME_SEED, seed.as_str())?;
            self.theme_seed = seed;
        }
        Ok(())
    }

    /// Sets and persists the interface locale.
    pub fn set_locale(&mut self, locale: Locale) -> Result<(), AppError> {
        if self.locale != locale {
            self.persist_setting(SETTING_LOCALE, locale.code())?;
            self.locale = locale;
        }
        Ok(())
    }

    /// Builds the presentation snapshot for the current state.
    pub fn snapshot(&self) -> Result<LibrarySnapshot, AppError> {
        struct ProjectMeta<'a> {
            name: &'a str,
            count: usize,
        }

        let now = model::now_millis();
        let catalog = self.store.catalog();
        let all_projects = catalog.list_projects_sorted(ProjectSort::Name, false)?;

        let mut meta: HashMap<ProjectId, ProjectMeta<'_>> =
            HashMap::with_capacity(all_projects.len());
        for project in &all_projects {
            let count = catalog.list_designs(project.id)?.len();
            meta.insert(
                project.id,
                ProjectMeta {
                    name: project.name.as_str(),
                    count,
                },
            );
        }

        let effective_section = self.section.filter(|id| meta.contains_key(id));
        let needle = self.search.trim();
        let search_lower = (!needle.is_empty()).then(|| needle.to_lowercase());
        let search_active = search_lower.is_some();

        let projects = all_projects
            .iter()
            .filter(|project| {
                search_lower
                    .as_deref()
                    .is_none_or(|lower| name_matches_lowercase(&project.name, lower))
            })
            .map(|project| ProjectRow {
                id: project.id,
                name: project.name.clone(),
                count: meta.get(&project.id).map_or(0, |meta| meta.count),
                updated_label: model::format_relative_time(self.locale, project.updated_at, now),
                active: effective_section == Some(project.id),
            })
            .collect();

        let move_targets = all_projects
            .iter()
            .map(|project| ProjectRow {
                id: project.id,
                name: project.name.clone(),
                count: meta.get(&project.id).map_or(0, |meta| meta.count),
                updated_label: model::format_relative_time(self.locale, project.updated_at, now),
                active: false,
            })
            .collect();

        let query = CatalogQuery {
            project_id: if search_active {
                None
            } else {
                effective_section
            },
            kind: self.kind_filter.kind(),
            search: if search_active {
                Some(needle.to_owned())
            } else {
                None
            },
            sort: self.sort,
            descending: self.descending,
            limit: if search_active || effective_section.is_some() {
                None
            } else {
                BROWSE_LIMIT
            },
        };
        let designs = catalog.query_designs(&query)?;
        let design_rows: Vec<DesignRow> = designs
            .into_iter()
            .map(|design| DesignRow {
                id: design.id,
                name: design.name,
                kind: design.kind,
                project_id: design.project_id,
                project_name: meta.get(&design.project_id).map_or_else(
                    || i18n::t(self.locale, "Unknown project").to_owned(),
                    |meta| meta.name.to_owned(),
                ),
                updated_label: model::format_relative_time(self.locale, design.updated_at, now),
                size_label: model::format_size(design.size),
                active: self.editor_design == Some(design.id),
            })
            .collect();

        let editor = match self.editor_design {
            Some(id) => catalog.get_design(id)?.map(|design| EditorSession {
                design_id: design.id,
                project_id: design.project_id,
                name: design.name,
                kind: design.kind,
                project_name: meta.get(&design.project_id).map_or_else(
                    || i18n::t(self.locale, "Unknown project").to_owned(),
                    |meta| meta.name.to_owned(),
                ),
            }),
            None => None,
        };

        let locale = self.locale;
        let count = design_rows.len().to_string();
        let sort_label = model::sort_label(locale, self.sort);
        let selected_project_name =
            effective_section.and_then(|id| meta.get(&id).map(|meta| meta.name.to_owned()));
        let (section_title, section_subtitle) = if search_active {
            (
                i18n::t(locale, "Search results").to_owned(),
                i18n::format(locale, "{0} matching “{1}”", &[&count, needle]),
            )
        } else if let Some(name) = selected_project_name {
            (
                name,
                if design_rows.is_empty() {
                    i18n::t(locale, "No designs in this project yet").to_owned()
                } else {
                    i18n::format(locale, "{0} in this project", &[&count])
                },
            )
        } else if self.sort == DesignSort::LastOpenedAt && self.descending {
            (
                i18n::t(locale, "Recent files").to_owned(),
                if design_rows.is_empty() {
                    i18n::t(locale, "No designs yet").to_owned()
                } else {
                    i18n::format(locale, "{0} across all projects", &[&count])
                },
            )
        } else {
            (
                i18n::t(locale, "All designs").to_owned(),
                if design_rows.is_empty() {
                    i18n::t(locale, "No designs yet").to_owned()
                } else {
                    i18n::format(locale, "{0} sorted by {1}", &[&count, sort_label])
                },
            )
        };

        Ok(LibrarySnapshot {
            projects,
            move_targets,
            designs: design_rows,
            section_title,
            section_subtitle,
            selected_project_id: effective_section,
            recent_selected: effective_section.is_none(),
            search: self.search.clone(),
            kind_filter: self.kind_filter,
            sort: self.sort,
            descending: self.descending,
            sort_label,
            theme: self.theme,
            theme_seed: self.theme_seed,
            locale,
            editor,
            has_projects: !all_projects.is_empty(),
        })
    }

    fn persist_setting(&self, key: &str, value: &str) -> Result<(), AppError> {
        self.store
            .catalog()
            .set_setting(key, &Value::String(value.to_owned()))?;
        Ok(())
    }

    fn clear_setting(&self, key: &str) -> Result<(), AppError> {
        let _removed = self.store.catalog().remove_setting(key)?;
        Ok(())
    }
}

fn name_matches_lowercase(name: &str, lower_needle: &str) -> bool {
    if lower_needle.is_empty() {
        return true;
    }
    if lower_needle.is_ascii() && name.is_ascii() {
        let haystack = name.as_bytes();
        let needle = lower_needle.as_bytes();
        return haystack
            .windows(needle.len())
            .any(|window| window.eq_ignore_ascii_case(needle));
    }
    name.to_lowercase().contains(lower_needle)
}

/// Maps a catalog design kind to the graph document kind.
pub const fn graph_document_kind(kind: DesignKind) -> GraphDocumentKind {
    match kind {
        DesignKind::Design => GraphDocumentKind::Design,
        DesignKind::Board => GraphDocumentKind::Board,
        DesignKind::Slides => GraphDocumentKind::Slides,
    }
}

/// Maps a graph document kind back to the catalog design kind.
pub const fn design_kind_from_graph(kind: GraphDocumentKind) -> DesignKind {
    match kind {
        GraphDocumentKind::Design => DesignKind::Design,
        GraphDocumentKind::Board => DesignKind::Board,
        GraphDocumentKind::Slides => DesignKind::Slides,
    }
}

fn drop_result<T>(_result: T) {}

fn empty_metadata() -> Value {
    Value::Object(serde_json::Map::new())
}

fn read_setting_string(store: &Store, key: &str) -> Result<Option<String>, AppError> {
    Ok(match store.catalog().get_setting(key)? {
        Some(Value::String(text)) => Some(text),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_pencil_store::{DesignKind, DesignSort};

    fn open_core() -> (tempfile::TempDir, LibraryCore) {
        let dir = tempfile::tempdir().unwrap();
        let (core, report) = LibraryCore::open(dir.path()).unwrap();
        assert!(report.is_clean());
        (dir, core)
    }

    #[test]
    fn creating_a_project_and_design_updates_the_snapshot() {
        let (_dir, mut core) = open_core();
        let snapshot = core.snapshot().unwrap();
        assert!(snapshot.designs.is_empty());
        assert!(!snapshot.has_projects);
        assert!(snapshot.recent_selected);

        let project = core.create_project("Product").unwrap();
        let snapshot = core.snapshot().unwrap();
        assert!(snapshot.has_projects);
        assert_eq!(snapshot.projects.len(), 1);
        assert_eq!(snapshot.projects[0].name, "Product");
        assert!(snapshot.projects[0].active);
        assert_eq!(snapshot.selected_project_id, Some(project.id));
        assert_eq!(snapshot.section_title, "Product");

        let design = core
            .create_design(Some(project.id), "Landing page", DesignKind::Design)
            .unwrap();
        let snapshot = core.snapshot().unwrap();
        assert_eq!(snapshot.designs.len(), 1);
        assert_eq!(snapshot.designs[0].id, design.id);
        assert_eq!(snapshot.designs[0].kind, DesignKind::Design);
        assert_eq!(snapshot.designs[0].project_name, "Product");
        assert_eq!(snapshot.designs[0].size_label, "0 B");
        assert_eq!(snapshot.projects[0].count, 1);
    }

    #[test]
    fn creating_a_design_without_projects_creates_a_default_project() {
        let (_dir, mut core) = open_core();
        core.set_search("nothing".to_owned());
        core.select_section(None).unwrap();
        let design = core
            .create_design(None, "Board one", DesignKind::Board)
            .unwrap();
        core.set_search(String::new());
        let snapshot = core.snapshot().unwrap();
        assert_eq!(snapshot.move_targets.len(), 1);
        assert_eq!(snapshot.move_targets[0].name, DEFAULT_PROJECT_NAME);
        assert_eq!(snapshot.designs.len(), 1);
        assert_eq!(snapshot.designs[0].id, design.id);
    }

    #[test]
    fn opening_and_closing_a_design_restores_editor_state() {
        let (dir, mut core) = open_core();
        let project = core.create_project("Work").unwrap();
        let design = core
            .create_design(Some(project.id), "Deck", DesignKind::Slides)
            .unwrap();
        core.open_design(design.id).unwrap();
        let snapshot = core.snapshot().unwrap();
        let editor = snapshot.editor.as_ref().unwrap();
        assert_eq!(editor.design_id, design.id);
        assert_eq!(editor.kind, DesignKind::Slides);
        assert_eq!(editor.project_name, "Work");
        assert!(snapshot.designs[0].active);

        drop(core);
        let (restored, report) = LibraryCore::open(dir.path()).unwrap();
        assert!(report.is_clean());
        let snapshot = restored.snapshot().unwrap();
        assert_eq!(
            snapshot.editor.as_ref().map(|session| session.design_id),
            Some(design.id)
        );
        assert_eq!(snapshot.selected_project_id, Some(project.id));

        let mut restored = restored;
        restored.close_editor().unwrap();
        assert!(restored.snapshot().unwrap().editor.is_none());

        drop(restored);
        let (after_close, _) = LibraryCore::open(dir.path()).unwrap();
        assert!(after_close.snapshot().unwrap().editor.is_none());
    }

    #[test]
    fn rename_move_delete_and_validation_errors_propagate() {
        let (_dir, mut core) = open_core();
        let first = core.create_project("First").unwrap();
        let second = core.create_project("Second").unwrap();
        let design = core
            .create_design(Some(first.id), "Wireframe", DesignKind::Design)
            .unwrap();

        let renamed_project = core.rename_project(first.id, "Renamed").unwrap();
        assert_eq!(renamed_project.name, "Renamed");
        let renamed_design = core.rename_design(design.id, "Hi-fi").unwrap();
        assert_eq!(renamed_design.name, "Hi-fi");

        let empty = core.rename_design(design.id, "   ").unwrap_err();
        assert_eq!(empty.user_message(), "Name is required.");

        core.move_design(design.id, second.id).unwrap();
        core.select_section(Some(second.id)).unwrap();
        let snapshot = core.snapshot().unwrap();
        assert_eq!(snapshot.selected_project_id, Some(second.id));
        assert_eq!(snapshot.designs.len(), 1);
        assert_eq!(snapshot.designs[0].project_name, "Second");

        core.open_design(design.id).unwrap();
        core.delete_design(design.id).unwrap();
        let snapshot = core.snapshot().unwrap();
        assert!(snapshot.designs.is_empty());
        assert!(snapshot.editor.is_none());

        core.delete_project(second.id).unwrap();
        let snapshot = core.snapshot().unwrap();
        assert_eq!(snapshot.selected_project_id, None);
        assert_eq!(snapshot.projects.len(), 1);
    }

    #[test]
    fn search_filter_sort_and_theme_persist() {
        let (dir, mut core) = open_core();
        let alpha = core.create_project("Alpha").unwrap();
        let beta = core.create_project("Beta").unwrap();
        let _a = core
            .create_design(Some(alpha.id), "Alpha design", DesignKind::Design)
            .unwrap();
        let _b = core
            .create_design(Some(beta.id), "Beta board", DesignKind::Board)
            .unwrap();
        let _s = core
            .create_design(Some(beta.id), "Slides", DesignKind::Slides)
            .unwrap();

        // Search is global across projects and filters both sidebar and designs.
        core.set_search("beta".to_owned());
        let snapshot = core.snapshot().unwrap();
        assert_eq!(snapshot.section_title, "Search results");
        assert_eq!(snapshot.projects.len(), 1);
        assert_eq!(snapshot.projects[0].id, beta.id);
        assert_eq!(snapshot.designs.len(), 1);
        assert_eq!(snapshot.designs[0].name, "Beta board");

        core.set_search("slides".to_owned());
        let snapshot = core.snapshot().unwrap();
        assert!(snapshot.projects.is_empty());
        assert_eq!(snapshot.designs.len(), 1);
        assert_eq!(snapshot.designs[0].name, "Slides");

        core.set_search(String::new());
        core.select_section(Some(beta.id)).unwrap();
        core.apply(Command::KindFilterChanged(DesignFilter::Slides))
            .unwrap();
        let snapshot = core.snapshot().unwrap();
        assert_eq!(snapshot.designs.len(), 1);
        assert_eq!(snapshot.designs[0].name, "Slides");

        core.apply(Command::KindFilterChanged(DesignFilter::All))
            .unwrap();
        core.apply(Command::SortChanged(DesignSort::Name)).unwrap();
        core.apply(Command::ToggleSortDirection).unwrap();
        let snapshot = core.snapshot().unwrap();
        assert!(!snapshot.descending);
        assert_eq!(snapshot.designs[0].name, "Beta board");
        assert_eq!(snapshot.designs[1].name, "Slides");

        core.set_theme(ThemeMode::Dark).unwrap();
        assert_eq!(core.theme(), ThemeMode::Dark);
        core.set_theme_seed(ThemeSeed::Teal).unwrap();
        assert_eq!(core.theme_seed(), ThemeSeed::Teal);
        core.set_locale(Locale::Ru).unwrap();
        assert_eq!(core.locale(), Locale::Ru);
        drop(core);
        let (restored, _) = LibraryCore::open(dir.path()).unwrap();
        assert_eq!(restored.theme(), ThemeMode::Dark);
        assert_eq!(restored.theme_seed(), ThemeSeed::Teal);
        assert_eq!(restored.locale(), Locale::Ru);
        let snapshot = restored.snapshot().unwrap();
        assert_eq!(snapshot.theme, ThemeMode::Dark);
        assert_eq!(snapshot.theme_seed, ThemeSeed::Teal);
        assert_eq!(snapshot.locale, Locale::Ru);
        // Selected project and sort/filter were restored/kept as expected.
        assert_eq!(snapshot.selected_project_id, Some(beta.id));
    }

    #[test]
    fn new_design_edit_save_and_reload_round_trip() {
        use open_pencil_graph::{NodeKind, Transform};

        let (_dir, mut core) = open_core();
        let project = core.create_project("Work").unwrap();
        let design = core
            .create_design(Some(project.id), "Canvas test", DesignKind::Design)
            .unwrap();
        assert!(core.design_is_new(design.id).unwrap());

        let document = core.load_document_for_editor(design.id).unwrap();
        assert_eq!(document.pages().len(), 1);
        let page = document.default_page().unwrap();
        let page_node = document.get(page).unwrap();
        assert_eq!(page_node.kind, NodeKind::Canvas);
        assert_eq!(document.name(), "Canvas test");

        let mut editor = open_pencil_editor::Editor::with_document(document).unwrap();
        let card = editor.create_node(NodeKind::Rectangle).unwrap();
        editor.rename_node(card, "Hero card").unwrap();
        editor.move_node_to(card, 24.0, 48.0).unwrap();
        editor.resize_node(card, 180.0, 90.0).unwrap();
        let saved = core
            .save_document_data(design.id, editor.document())
            .unwrap();
        assert!(saved.content_hash.is_some());
        assert!(!core.design_is_new(design.id).unwrap());

        let reloaded = core.load_document_for_editor(design.id).unwrap();
        let found = reloaded
            .nodes()
            .find(|node| node.name.as_str() == "Hero card")
            .expect("saved node should survive reload");
        assert_eq!(found.kind, NodeKind::Rectangle);
        assert_eq!(found.transform, Transform::new(24.0, 48.0, 180.0, 90.0));
    }

    #[test]
    fn import_fig_file_creates_a_design_in_the_selected_project() {
        let (_dir, mut core) = open_core();
        let project = core.create_project("Imports").unwrap();
        core.select_section(Some(project.id)).unwrap();
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/circle-text.fig");
        let design = core.import_document(&fixture).unwrap();
        assert_eq!(design.name, "circle-text");
        assert_eq!(design.kind, DesignKind::Design);
        assert_eq!(design.project_id, project.id);
        let snapshot = core.snapshot().unwrap();
        assert_eq!(snapshot.designs.len(), 1);
        assert_eq!(snapshot.designs[0].id, design.id);
        assert!(snapshot.designs[0].size_label != "0 B");

        let document = core.load_document_for_editor(design.id).unwrap();
        assert!(document.node_count() > 1);

        let missing = core
            .import_document(Path::new("/definitely/missing/file.fig"))
            .unwrap_err();
        assert!(missing.user_message().contains("Could not open"));

        let unsupported = Path::new("notes.txt");
        let err = core.import_document(unsupported).unwrap_err();
        assert!(err.user_message().contains("Unsupported file type"));
    }

    #[test]
    fn import_psd_creates_design_with_image_assets_and_exports_psd() {
        use open_pencil_graph::{Color, NodeKind, Paint, Transform};

        let (_library_dir, mut core) = open_core();
        let input_dir = tempfile::tempdir().unwrap();
        let mut document = Document::new_named(GraphDocumentKind::Design, "PSD source");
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

        let psd = LibraryCore::export_document_data(&document, DocumentFormat::Psd).unwrap();
        assert!(psd.starts_with(b"8BPS"));
        let psd_document = open_pencil_io::read_document(&psd).unwrap();
        assert_eq!(psd_document.kind(), GraphDocumentKind::Design);
        assert!(psd_document.images().next().is_some());

        let psd_path = input_dir.path().join("sample.psd");
        std::fs::write(&psd_path, &psd).unwrap();
        let design = core.import_document(&psd_path).unwrap();
        assert_eq!(design.name, "sample");
        assert_eq!(design.kind, DesignKind::Design);
        let snapshot = core.snapshot().unwrap();
        assert_eq!(snapshot.designs.len(), 1);
        assert_eq!(snapshot.designs[0].id, design.id);

        let loaded = core.load_document_for_editor(design.id).unwrap();
        assert_eq!(loaded.kind(), GraphDocumentKind::Design);
        assert!(loaded.node_count() > 1);
        assert!(loaded.nodes().any(|node| node.name.as_str() == "Card"));
        assert!(loaded.images().next().is_some());

        let stored = core.store().load_document(design.id).unwrap();
        assert_eq!(DocumentFormat::detect(&stored), DocumentFormat::Fig);
        let reread = open_pencil_io::read_document(&stored).unwrap();
        assert_eq!(
            reread
                .images()
                .map(|(key, bytes)| (key.to_owned(), bytes.to_vec()))
                .collect::<Vec<_>>(),
            loaded
                .images()
                .map(|(key, bytes)| (key.to_owned(), bytes.to_vec()))
                .collect::<Vec<_>>()
        );
        let stored_card = reread
            .nodes()
            .find(|node| node.name.as_str() == "Card")
            .expect("Card layer survives");
        assert!(stored_card.fills.iter().any(|paint| matches!(
            &paint.kind,
            open_pencil_graph::PaintKind::Image(image)
                if reread.image(image.image_ref.as_str()).is_some()
        )));

        let psb_path = input_dir.path().join("other.psb");
        std::fs::write(&psb_path, &psd).unwrap();
        let psb_design = core.import_document(&psb_path).unwrap();
        assert_eq!(psb_design.name, "other");
        assert_eq!(psb_design.kind, DesignKind::Design);
    }

    #[test]
    fn save_reload_and_import_errors_are_user_facing() {
        let (_dir, mut core) = open_core();
        let project = core.create_project("Errors").unwrap();
        let design = core
            .create_design(Some(project.id), "Broken", DesignKind::Design)
            .unwrap();
        core.store()
            .save_document(design.id, b"not a real fig file")
            .unwrap();
        let err = core.load_document_for_editor(design.id).unwrap_err();
        assert!(
            err.user_message()
                .starts_with("Could not read or write the design:"),
            "unexpected message: {}",
            err.user_message()
        );

        let err = core
            .import_document(Path::new("/definitely/missing/file.fig"))
            .unwrap_err();
        assert!(err.user_message().contains("Could not open"));
    }

    #[test]
    fn project_name_matching_preserves_case_insensitive_search() {
        assert!(name_matches_lowercase("Product Design", "design"));
        assert!(name_matches_lowercase("PRODUCT", "product"));
        assert!(!name_matches_lowercase("Product", "board"));
        assert!(name_matches_lowercase("Über", "über"));
        assert!(name_matches_lowercase("\u{212A}elvin", "kelvin"));
        assert!(name_matches_lowercase("Product", ""));
    }

    #[test]
    fn opening_a_missing_design_returns_a_store_error() {
        let (_dir, mut core) = open_core();
        let missing = DesignId::nil();
        let err = core.open_design(missing).unwrap_err();
        assert!(matches!(
            err,
            AppError::Store(StoreError::DesignNotFound(_))
        ));
        assert_eq!(err.user_message(), "That design no longer exists.");
    }
}
