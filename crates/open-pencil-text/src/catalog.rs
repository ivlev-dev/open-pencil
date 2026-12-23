//! Thread-safe font catalog with system discovery, metadata listing, and resolution.

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock, RwLockWriteGuard};

use fontique::{
    Attributes, Blob, Collection, CollectionOptions, FamilyId, FontInfo, FontInfoOverride,
    FontStyle, FontWeight, FontWidth, GenericFamily, QueryFamily, QueryFont, SourceCache,
};

use crate::engine::{FontRegistration, RegisteredFamily};
use crate::error::TextError;
use crate::web::{FontDataLimits, WebFont, decode_font_data, validate_container};

/// Limits applied to fonts added through a catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogLimits {
    /// Maximum number of families exposed by the collection.
    pub max_families: usize,
    /// Maximum number of faces registered through catalog APIs.
    pub max_faces: usize,
    /// Maximum directory recursion depth for [`FontCatalog::add_font_dir`].
    pub max_directory_depth: u32,
    /// Maximum number of files visited by one directory scan.
    pub max_scanned_files: usize,
    /// Limits for decoding and validating individual font files.
    pub data: FontDataLimits,
}

impl Default for CatalogLimits {
    fn default() -> Self {
        Self {
            max_families: 4096,
            max_faces: 8192,
            max_directory_depth: 8,
            max_scanned_files: 4096,
            data: FontDataLimits::default(),
        }
    }
}

/// Options used to construct a [`FontCatalog`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogOptions {
    /// Whether the catalog discovers platform system fonts on construction and refresh.
    pub load_system_fonts: bool,
    /// Limits applied to fonts added through the catalog.
    pub limits: CatalogLimits,
}

impl Default for CatalogOptions {
    fn default() -> Self {
        Self {
            load_system_fonts: true,
            limits: CatalogLimits::default(),
        }
    }
}

/// Slant style of a font face.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum FontFaceStyle {
    /// Upright face.
    #[default]
    Normal,
    /// Italic face.
    Italic,
    /// Oblique face with an optional angle in degrees.
    Oblique(Option<f32>),
}

impl FontFaceStyle {
    /// Returns whether the face is italic or oblique.
    #[must_use]
    pub const fn is_italic(self) -> bool {
        !matches!(self, Self::Normal)
    }

    fn from_fontique(style: FontStyle) -> Self {
        match style {
            FontStyle::Normal => Self::Normal,
            FontStyle::Italic => Self::Italic,
            FontStyle::Oblique(angle) => Self::Oblique(angle),
        }
    }
}

/// Description of one variation axis of a font face.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FontAxisInfo {
    /// Four-byte OpenType axis tag.
    pub tag: [u8; 4],
    /// Minimum value.
    pub min: f32,
    /// Maximum value.
    pub max: f32,
    /// Default value.
    pub default: f32,
}

/// Description of one face inside a font family.
#[derive(Debug, Clone, PartialEq)]
pub struct FontFaceInfo {
    /// Family name exposed by the collection.
    pub family: String,
    /// Slant style.
    pub style: FontFaceStyle,
    /// Weight in the 1..=1000 range.
    pub weight: u16,
    /// Width as a CSS percentage (100 is normal).
    pub width: f32,
    /// Face index inside the source font collection.
    pub face_index: u32,
    /// Whether the face has variation axes.
    pub variable: bool,
    /// Variation axes of the face.
    pub axes: Vec<FontAxisInfo>,
}

/// Description of a font family and its faces.
#[derive(Debug, Clone, PartialEq)]
pub struct FontFamilyInfo {
    /// Family name.
    pub name: String,
    /// Available faces, in collection order.
    pub faces: Vec<FontFaceInfo>,
}

/// Family names mapped to one CSS generic family.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontGenericAlias {
    /// Generic family key.
    pub generic: GenericFamily,
    /// Resolved family names in fallback order.
    pub families: Vec<String>,
}

/// Resolved font face with its data, ready to be shaped or registered.
#[derive(Clone)]
pub struct ResolvedFont {
    family: String,
    style: FontFaceStyle,
    weight: u16,
    width: f32,
    face_index: u32,
    blob: Blob<u8>,
    fallback: bool,
}

impl std::fmt::Debug for ResolvedFont {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ResolvedFont")
            .field("family", &self.family)
            .field("style", &self.style)
            .field("weight", &self.weight)
            .field("width", &self.width)
            .field("face_index", &self.face_index)
            .field("bytes", &self.blob.as_ref().len())
            .field("fallback", &self.fallback)
            .finish()
    }
}

impl ResolvedFont {
    /// Returns the resolved family name.
    #[must_use]
    pub fn family(&self) -> &str {
        &self.family
    }

    /// Returns the decoded `sfnt` or collection bytes.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        self.blob.as_ref()
    }

    /// Returns the face index inside the source collection.
    #[must_use]
    pub const fn face_index(&self) -> u32 {
        self.face_index
    }

    /// Returns the resolved face style.
    #[must_use]
    pub const fn style(&self) -> FontFaceStyle {
        self.style
    }

    /// Returns the resolved face weight.
    #[must_use]
    pub const fn weight(&self) -> u16 {
        self.weight
    }

    /// Returns the resolved width percentage.
    #[must_use]
    pub const fn width(&self) -> f32 {
        self.width
    }

    /// Returns whether the requested family was unavailable and a fallback was chosen.
    #[must_use]
    pub const fn is_fallback(&self) -> bool {
        self.fallback
    }
}

/// Snapshot of catalog counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogStats {
    /// Number of family names currently exposed.
    pub families: usize,
    /// Number of faces registered through catalog APIs since the last reset.
    pub registered_faces: usize,
    /// Whether system fonts are enabled.
    pub system_fonts: bool,
    /// Monotonic catalog generation bumped on changes.
    pub generation: u64,
}

/// Source remembered so a refresh can restore explicitly added fonts.
#[derive(Clone)]
enum StoredSource {
    Bytes {
        bytes: Vec<u8>,
        registration: FontRegistration,
    },
    File {
        path: PathBuf,
        registration: FontRegistration,
    },
}

struct CatalogState {
    collection: Collection,
    source_cache: SourceCache,
    load_system_fonts: bool,
    stored: Vec<StoredSource>,
    dirs: Vec<PathBuf>,
    registered_faces: usize,
    generation: u64,
}

impl CatalogState {
    fn new(load_system_fonts: bool) -> Self {
        let collection = Collection::new(CollectionOptions {
            shared: false,
            system_fonts: load_system_fonts,
        });
        Self {
            collection,
            source_cache: SourceCache::default(),
            load_system_fonts,
            stored: Vec::new(),
            dirs: Vec::new(),
            registered_faces: 0,
            generation: 0,
        }
    }
}

const DEFAULT_FAMILY_NAMES: &[&str] = &["Inter"];

/// Thread-safe font catalog with system discovery, web font loading, and resolution.
///
/// Clones share one underlying collection behind an `Arc<RwLock<_>>`. System fonts come from
/// `fontique`'s platform backend (Fontconfig on Linux and BSD, DirectWrite on Windows,
/// CoreText on Apple platforms) and are loaded once on construction.
#[derive(Clone)]
pub struct FontCatalog {
    inner: Arc<RwLock<CatalogState>>,
    limits: CatalogLimits,
}

impl Default for FontCatalog {
    fn default() -> Self {
        Self::new()
    }
}

impl FontCatalog {
    /// Creates a catalog that discovers system fonts.
    #[must_use]
    pub fn new() -> Self {
        Self::with_options(CatalogOptions::default())
    }

    /// Creates a system font catalog with explicit limits.
    #[must_use]
    pub fn with_limits(limits: CatalogLimits) -> Self {
        Self::with_options(CatalogOptions {
            load_system_fonts: true,
            limits,
        })
    }

    /// Creates a catalog without scanning system fonts, for bundled fonts and deterministic tests.
    #[must_use]
    pub fn new_without_system_fonts() -> Self {
        Self::with_options(CatalogOptions {
            load_system_fonts: false,
            limits: CatalogLimits::default(),
        })
    }

    /// Creates a catalog with explicit options.
    #[must_use]
    pub fn with_options(options: CatalogOptions) -> Self {
        Self {
            inner: Arc::new(RwLock::new(CatalogState::new(options.load_system_fonts))),
            limits: options.limits,
        }
    }

    fn write_state(&self) -> RwLockWriteGuard<'_, CatalogState> {
        self.inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Returns the current catalog generation.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.write_state().generation
    }

    /// Returns a snapshot of catalog counters.
    #[must_use]
    pub fn stats(&self) -> CatalogStats {
        let mut state = self.write_state();
        stats_from_state(&mut state)
    }

    /// Lists all families and their faces, sorted by family name.
    #[must_use]
    pub fn families(&self) -> Vec<FontFamilyInfo> {
        let mut state = self.write_state();
        let mut names: Vec<String> = state.collection.family_names().map(str::to_owned).collect();
        names.sort();
        names
            .into_iter()
            .filter_map(|name| family_info_by_name(&mut state.collection, &name))
            .collect()
    }

    /// Returns one family by name or alias.
    #[must_use]
    pub fn family(&self, name: &str) -> Option<FontFamilyInfo> {
        let mut state = self.write_state();
        family_info_by_name(&mut state.collection, name)
    }

    /// Returns whether a family with the given name or alias is available.
    #[must_use]
    pub fn has_family(&self, name: &str) -> bool {
        self.write_state().collection.family_id(name).is_some()
    }

    /// Returns family names mapped to a generic family, in fallback order.
    #[must_use]
    pub fn generic_families(&self, generic: GenericFamily) -> Vec<String> {
        let mut state = self.write_state();
        generic_families_locked(&mut state, generic)
    }

    /// Returns every generic family alias table.
    #[must_use]
    pub fn generic_aliases(&self) -> Vec<FontGenericAlias> {
        let mut state = self.write_state();
        GenericFamily::all()
            .iter()
            .copied()
            .map(|generic| FontGenericAlias {
                generic,
                families: generic_families_locked(&mut state, generic),
            })
            .collect()
    }

    /// Replaces the names mapped to a generic family.
    ///
    /// Unknown family names are ignored. Returns the family names that were resolved.
    pub fn set_generic_families<I, S>(&self, generic: GenericFamily, families: I) -> Vec<String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut state = self.write_state();
        let mut ids: Vec<FamilyId> = Vec::new();
        let mut resolved = Vec::new();
        for family in families {
            let name = family.as_ref().trim();
            if name.is_empty() {
                continue;
            }
            let Some(id) = state.collection.family_id(name) else {
                continue;
            };
            if ids.contains(&id) {
                continue;
            }
            ids.push(id);
            resolved.push(
                state
                    .collection
                    .family_name(id)
                    .map_or_else(|| name.to_owned(), str::to_owned),
            );
        }
        state
            .collection
            .set_generic_families(generic, ids.into_iter());
        state.generation = state.generation.saturating_add(1);
        resolved
    }

    /// Resolves a family, weight, and slant to the best available face.
    ///
    /// Missing families and generic names fall back to the default family, then generic aliases,
    /// then the first available family. Returns `None` when the catalog has no usable fonts.
    #[must_use]
    pub fn resolve_font(&self, family: &str, weight: u16, italic: bool) -> Option<ResolvedFont> {
        let mut state = self.write_state();
        let weight = weight.clamp(1, 1000);
        let style = if italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        };
        let requested = family.trim();
        if !requested.is_empty() {
            let matched = if let Some(generic) = GenericFamily::parse(requested) {
                query_first(&mut state, &[QueryFamily::Generic(generic)], weight, style)
            } else {
                query_first(&mut state, &[QueryFamily::Named(requested)], weight, style)
            };
            if let Some(font) = matched {
                return Some(resolved_from_query(&mut state, font, false));
            }
        }
        for name in DEFAULT_FAMILY_NAMES {
            if let Some(font) = query_first(&mut state, &[QueryFamily::Named(name)], weight, style)
            {
                return Some(resolved_from_query(&mut state, font, true));
            }
        }
        for generic in [
            GenericFamily::SansSerif,
            GenericFamily::Serif,
            GenericFamily::Monospace,
            GenericFamily::SystemUi,
        ] {
            if let Some(font) =
                query_first(&mut state, &[QueryFamily::Generic(generic)], weight, style)
            {
                return Some(resolved_from_query(&mut state, font, true));
            }
        }
        let first_family = {
            let mut names: Vec<String> =
                state.collection.family_names().map(str::to_owned).collect();
            names.sort();
            names.first().cloned()
        };
        let first_family = first_family?;
        let font = query_first(
            &mut state,
            &[QueryFamily::Named(&first_family)],
            weight,
            style,
        )?;
        Some(resolved_from_query(&mut state, font, true))
    }

    /// Decodes and registers font bytes, including WOFF and WOFF2 containers.
    pub fn load_font_bytes(
        &self,
        data: impl AsRef<[u8]>,
        registration: Option<&FontRegistration>,
    ) -> Result<Vec<RegisteredFamily>, TextError> {
        let decoded = decode_font_data(data.as_ref(), &self.limits.data)?;
        let face_count = decoded.face_count();
        let bytes = decoded.into_bytes();
        let stored_bytes = bytes.clone();
        let registration = registration.cloned().unwrap_or_default();
        let mut state = self.write_state();
        register_decoded_locked(
            &mut state,
            &self.limits,
            bytes,
            face_count,
            &registration,
            Some(StoredSource::Bytes {
                bytes: stored_bytes,
                registration: registration.clone(),
            }),
        )
    }

    /// Reads, decodes, and registers a font file.
    pub fn add_font_file(
        &self,
        path: impl AsRef<Path>,
        registration: Option<&FontRegistration>,
    ) -> Result<Vec<RegisteredFamily>, TextError> {
        let path = path.as_ref();
        let registration = registration.cloned().unwrap_or_default();
        let mut state = self.write_state();
        state_register_file(&mut state, &self.limits, path, &registration, true)
    }

    /// Scans a directory for supported font files and registers every valid face.
    ///
    /// Files that are not valid fonts are skipped. Returns the number of registered faces.
    pub fn add_font_dir(&self, dir: impl AsRef<Path>) -> Result<usize, TextError> {
        let dir = dir.as_ref();
        let mut files = Vec::new();
        collect_font_files(dir, 0, &self.limits, &mut files)?;
        let mut state = self.write_state();
        let mut added = 0usize;
        for file in files {
            match state_register_file(
                &mut state,
                &self.limits,
                &file,
                &FontRegistration::default(),
                false,
            ) {
                Ok(families) => {
                    added = added.saturating_add(families.iter().map(|family| family.faces).sum());
                }
                Err(TextError::InvalidFont(_) | TextError::NoFontsInData) => continue,
                Err(TextError::FontLimitExceeded(_)) => break,
                Err(error) => return Err(error),
            }
        }
        let path = dir.to_path_buf();
        if !state.dirs.contains(&path) {
            state.dirs.push(path);
            state.generation = state.generation.saturating_add(1);
        }
        Ok(added)
    }

    /// Decodes and registers a web font under an explicit family name.
    ///
    /// Raw TrueType and OpenType data are accepted as well as WOFF and WOFF2. When container
    /// decoding or validation fails, the original bytes are tried as a raw font face before the
    /// decoding error is returned.
    pub fn register_web_font(
        &self,
        family: impl AsRef<str>,
        data: impl AsRef<[u8]>,
    ) -> Result<Vec<RegisteredFamily>, TextError> {
        let family_name = family.as_ref().trim();
        if family_name.is_empty() {
            return Err(TextError::InvalidFont("web font family must not be empty"));
        }
        let data = data.as_ref();
        let registration = FontRegistration {
            family_name: Some(family_name.to_owned()),
            ..FontRegistration::default()
        };
        let mut state = self.write_state();
        match WebFont::with_limits(family_name, data, &self.limits.data) {
            Ok(web_font) => {
                let (_, bytes, _, face_count) = web_font.into_parts();
                let stored_bytes = bytes.clone();
                register_decoded_locked(
                    &mut state,
                    &self.limits,
                    bytes,
                    face_count,
                    &registration,
                    Some(StoredSource::Bytes {
                        bytes: stored_bytes,
                        registration: registration.clone(),
                    }),
                )
            }
            Err(error) if matches!(error, TextError::InvalidFont(_)) => {
                let face_count =
                    validate_container(data, &self.limits.data).map_or(1, |(_, count)| count);
                match register_decoded_locked(
                    &mut state,
                    &self.limits,
                    data.to_vec(),
                    face_count,
                    &registration,
                    Some(StoredSource::Bytes {
                        bytes: data.to_vec(),
                        registration: registration.clone(),
                    }),
                ) {
                    Ok(families) => Ok(families),
                    Err(_) => Err(error),
                }
            }
            Err(error) => Err(error),
        }
    }

    /// Rebuilds the collection, rediscovering system fonts and replaying added fonts and dirs.
    pub fn refresh(&self) -> Result<CatalogStats, TextError> {
        let mut state = self.write_state();
        let stored = state.stored.clone();
        let dirs = state.dirs.clone();
        let mut next = CatalogState::new(state.load_system_fonts);
        for source in stored {
            match source {
                StoredSource::Bytes {
                    bytes,
                    registration,
                } => {
                    let decoded = decode_font_data(&bytes, &self.limits.data)?;
                    let face_count = decoded.face_count();
                    let decoded_bytes = decoded.into_bytes();
                    let stored_bytes = decoded_bytes.clone();
                    register_decoded_locked(
                        &mut next,
                        &self.limits,
                        decoded_bytes,
                        face_count,
                        &registration,
                        Some(StoredSource::Bytes {
                            bytes: stored_bytes,
                            registration: registration.clone(),
                        }),
                    )?;
                }
                StoredSource::File { path, registration } => {
                    let stored_registration = registration.clone();
                    state_register_file(&mut next, &self.limits, &path, &registration, false)?;
                    next.stored.push(StoredSource::File {
                        path,
                        registration: stored_registration,
                    });
                }
            }
        }
        for dir in dirs {
            let mut files = Vec::new();
            collect_font_files(&dir, 0, &self.limits, &mut files)?;
            for file in files {
                match state_register_file(
                    &mut next,
                    &self.limits,
                    &file,
                    &FontRegistration::default(),
                    false,
                ) {
                    Ok(_) => {}
                    Err(TextError::InvalidFont(_) | TextError::NoFontsInData) => continue,
                    Err(TextError::FontLimitExceeded(_)) => break,
                    Err(error) => return Err(error),
                }
            }
            next.dirs.push(dir);
        }
        next.generation = state.generation.saturating_add(1);
        *state = next;
        Ok(stats_from_state(&mut state))
    }

    /// Drops explicitly added fonts and directories and rebuilds the system collection.
    pub fn reset(&self) -> CatalogStats {
        let mut state = self.write_state();
        let mut next = CatalogState::new(state.load_system_fonts);
        next.generation = state.generation.saturating_add(1);
        *state = next;
        stats_from_state(&mut state)
    }

    /// Drops cached font file blobs kept for path-backed system fonts.
    pub fn clear_source_cache(&self) {
        let mut state = self.write_state();
        state.source_cache = SourceCache::default();
    }
}

/// Handle for a [`FontCatalog`] configured to discover system fonts.
#[derive(Clone)]
pub struct SystemFonts {
    catalog: FontCatalog,
}

impl Default for SystemFonts {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemFonts {
    /// Creates a system font handle with default limits.
    #[must_use]
    pub fn new() -> Self {
        Self {
            catalog: FontCatalog::new(),
        }
    }

    /// Creates a system font handle with explicit limits.
    #[must_use]
    pub fn with_limits(limits: CatalogLimits) -> Self {
        Self {
            catalog: FontCatalog::with_limits(limits),
        }
    }

    /// Creates a handle without system discovery, for tests and bundled-only sessions.
    #[must_use]
    pub fn without_system_fonts() -> Self {
        Self {
            catalog: FontCatalog::new_without_system_fonts(),
        }
    }

    /// Returns the underlying font catalog.
    #[must_use]
    pub const fn catalog(&self) -> &FontCatalog {
        &self.catalog
    }

    /// Lists all families and their faces.
    #[must_use]
    pub fn families(&self) -> Vec<FontFamilyInfo> {
        self.catalog.families()
    }

    /// Returns one family by name or alias.
    #[must_use]
    pub fn family(&self, name: &str) -> Option<FontFamilyInfo> {
        self.catalog.family(name)
    }

    /// Returns present family names for a generic family.
    #[must_use]
    pub fn generic_families(&self, generic: GenericFamily) -> Vec<String> {
        self.catalog.generic_families(generic)
    }

    /// Returns every generic family alias table.
    #[must_use]
    pub fn generic_aliases(&self) -> Vec<FontGenericAlias> {
        self.catalog.generic_aliases()
    }

    /// Resolves a font request with fallback.
    #[must_use]
    pub fn resolve_font(&self, family: &str, weight: u16, italic: bool) -> Option<ResolvedFont> {
        self.catalog.resolve_font(family, weight, italic)
    }

    /// Refreshes the catalog while keeping added fonts and directories.
    pub fn refresh(&self) -> Result<CatalogStats, TextError> {
        self.catalog.refresh()
    }

    /// Resets the catalog to system fonts only.
    pub fn reset(&self) -> CatalogStats {
        self.catalog.reset()
    }

    /// Returns catalog counters.
    #[must_use]
    pub fn stats(&self) -> CatalogStats {
        self.catalog.stats()
    }

    /// Adds a font directory.
    pub fn add_font_dir(&self, dir: impl AsRef<Path>) -> Result<usize, TextError> {
        self.catalog.add_font_dir(dir)
    }

    /// Adds a font file.
    pub fn add_font_file(
        &self,
        path: impl AsRef<Path>,
        registration: Option<&FontRegistration>,
    ) -> Result<Vec<RegisteredFamily>, TextError> {
        self.catalog.add_font_file(path, registration)
    }

    /// Loads font bytes, including WOFF and WOFF2 data.
    pub fn load_font_bytes(
        &self,
        data: impl AsRef<[u8]>,
        registration: Option<&FontRegistration>,
    ) -> Result<Vec<RegisteredFamily>, TextError> {
        self.catalog.load_font_bytes(data, registration)
    }

    /// Registers a web font under an explicit family name.
    pub fn register_web_font(
        &self,
        family: impl AsRef<str>,
        data: impl AsRef<[u8]>,
    ) -> Result<Vec<RegisteredFamily>, TextError> {
        self.catalog.register_web_font(family, data)
    }
}

fn info_override(registration: &FontRegistration) -> FontInfoOverride<'_> {
    let weight = registration
        .weight
        .map(|weight| FontWeight::new(f32::from(weight)));
    let style = registration.italic.map(|italic| {
        if italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        }
    });
    FontInfoOverride {
        family_name: registration.family_name.as_deref(),
        weight,
        style,
        ..FontInfoOverride::default()
    }
}

fn register_decoded_locked(
    state: &mut CatalogState,
    limits: &CatalogLimits,
    bytes: Vec<u8>,
    face_count: usize,
    registration: &FontRegistration,
    stored: Option<StoredSource>,
) -> Result<Vec<RegisteredFamily>, TextError> {
    let current_families = state.collection.family_names().count();
    if current_families.saturating_add(face_count) > limits.max_families {
        return Err(TextError::FontLimitExceeded("family limit reached"));
    }
    if state.registered_faces.saturating_add(face_count) > limits.max_faces {
        return Err(TextError::FontLimitExceeded("face limit reached"));
    }
    let blob = Blob::from(bytes);
    let registered = state
        .collection
        .register_fonts(blob, Some(info_override(registration)));
    if registered.is_empty() {
        return Err(TextError::NoFontsInData);
    }
    let mut families = Vec::with_capacity(registered.len());
    let mut actual_faces = 0usize;
    for (family_id, faces) in registered {
        let name = state
            .collection
            .family_name(family_id)
            .map_or_else(String::new, str::to_owned);
        actual_faces = actual_faces.saturating_add(faces.len());
        families.push(RegisteredFamily {
            name,
            faces: faces.len(),
        });
    }
    state.registered_faces = state
        .registered_faces
        .saturating_add(actual_faces.max(face_count));
    if let Some(stored) = stored {
        state.stored.push(stored);
    }
    state.generation = state.generation.saturating_add(1);
    Ok(families)
}

fn state_register_file(
    state: &mut CatalogState,
    limits: &CatalogLimits,
    path: &Path,
    registration: &FontRegistration,
    store_file: bool,
) -> Result<Vec<RegisteredFamily>, TextError> {
    let metadata = std::fs::metadata(path).map_err(|source| TextError::FontFileIo {
        path: path.to_path_buf(),
        source,
    })?;
    let max_input = u64::try_from(limits.data.max_input_bytes).unwrap_or(u64::MAX);
    if metadata.len() > max_input {
        return Err(TextError::InvalidFont("font file exceeds input size limit"));
    }
    let data = std::fs::read(path).map_err(|source| TextError::FontFileIo {
        path: path.to_path_buf(),
        source,
    })?;
    let decoded = decode_font_data(&data, &limits.data)?;
    let face_count = decoded.face_count();
    let bytes = decoded.into_bytes();
    let stored = store_file.then(|| StoredSource::File {
        path: path.to_path_buf(),
        registration: (*registration).clone(),
    });
    register_decoded_locked(state, limits, bytes, face_count, registration, stored)
}

fn collect_font_files(
    dir: &Path,
    depth: u32,
    limits: &CatalogLimits,
    out: &mut Vec<PathBuf>,
) -> Result<(), TextError> {
    let entries = std::fs::read_dir(dir).map_err(|source| TextError::FontFileIo {
        path: dir.to_path_buf(),
        source,
    })?;
    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    paths.sort();
    let max_input = u64::try_from(limits.data.max_input_bytes).unwrap_or(u64::MAX);
    for path in paths {
        if out.len() >= limits.max_scanned_files {
            break;
        }
        let Ok(metadata) = std::fs::metadata(&path) else {
            continue;
        };
        if metadata.is_dir() {
            if depth < limits.max_directory_depth {
                collect_font_files(&path, depth.saturating_add(1), limits, out)?;
            }
        } else if metadata.is_file() && metadata.len() <= max_input && is_font_path(&path) {
            out.push(path);
        }
    }
    Ok(())
}

fn is_font_path(path: &Path) -> bool {
    let Some(extension) = path.extension().and_then(|value| value.to_str()) else {
        return false;
    };
    ["ttf", "otf", "ttc", "otc", "woff", "woff2"]
        .iter()
        .any(|candidate| extension.eq_ignore_ascii_case(candidate))
}

fn family_info_by_name(collection: &mut Collection, name: &str) -> Option<FontFamilyInfo> {
    let id = collection.family_id(name)?;
    let family = collection.family(id)?;
    let name = family.name().to_owned();
    let faces = family
        .fonts()
        .iter()
        .map(|font| face_info(&name, font))
        .collect();
    Some(FontFamilyInfo { name, faces })
}

fn face_info(family: &str, font: &FontInfo) -> FontFaceInfo {
    let axes: Vec<FontAxisInfo> = font
        .axes()
        .iter()
        .map(|axis| FontAxisInfo {
            tag: axis.tag.to_be_bytes(),
            min: axis.min,
            max: axis.max,
            default: axis.default,
        })
        .collect();
    FontFaceInfo {
        family: family.to_owned(),
        style: FontFaceStyle::from_fontique(font.style()),
        weight: weight_from_fontique(font.weight().value()),
        width: font.width().percentage(),
        face_index: font.index(),
        variable: !axes.is_empty(),
        axes,
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "font weights are clamped to the 1..=1000 range before conversion"
)]
fn weight_from_fontique(weight: f32) -> u16 {
    weight.round().clamp(1.0, 1000.0) as u16
}

fn generic_families_locked(state: &mut CatalogState, generic: GenericFamily) -> Vec<String> {
    let ids: Vec<FamilyId> = state.collection.generic_families(generic).collect();
    ids.into_iter()
        .filter_map(|id| state.collection.family_name(id).map(str::to_owned))
        .collect()
}

fn query_first(
    state: &mut CatalogState,
    families: &[QueryFamily<'_>],
    weight: u16,
    style: FontStyle,
) -> Option<QueryFont> {
    let mut query = state.collection.query(&mut state.source_cache);
    query.set_families(families.iter().copied());
    query.set_attributes(Attributes::new(
        FontWidth::default(),
        style,
        FontWeight::new(f32::from(weight)),
    ));
    query.first_available_font()
}

fn resolved_from_query(state: &mut CatalogState, font: QueryFont, fallback: bool) -> ResolvedFont {
    let family = state
        .collection
        .family_name(font.family.0)
        .map_or_else(String::new, str::to_owned);
    let info = state
        .collection
        .family(font.family.0)
        .and_then(|family| family.fonts().get(font.family.1).cloned());
    let (style, weight, width) =
        info.as_ref()
            .map_or((FontFaceStyle::Normal, 400, 100.0), |info| {
                (
                    FontFaceStyle::from_fontique(info.style()),
                    weight_from_fontique(info.weight().value()),
                    info.width().percentage(),
                )
            });
    ResolvedFont {
        family,
        style,
        weight,
        width,
        face_index: font.index,
        blob: font.blob,
        fallback,
    }
}

fn stats_from_state(state: &mut CatalogState) -> CatalogStats {
    CatalogStats {
        families: state.collection.family_names().count(),
        registered_faces: state.registered_faces,
        system_fonts: state.load_system_fonts,
        generation: state.generation,
    }
}
