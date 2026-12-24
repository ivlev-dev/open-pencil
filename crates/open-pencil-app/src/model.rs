//! UI-facing view models produced from the store and formatted for presentation.

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use open_pencil_store::{DesignId, DesignKind, DesignSort, ProjectId, UnixMillis};
use slint::SharedString;

use crate::i18n::{self, Locale};

/// User preference for the color scheme, persisted in catalog settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeMode {
    /// Follow the operating system color scheme.
    #[default]
    System,
    /// Always use the light scheme.
    Light,
    /// Always use the dark scheme.
    Dark,
}

impl ThemeMode {
    /// Stable string stored under [`crate::core::SETTING_THEME`].
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    /// Parses a persisted theme value, returning `None` for unknown strings.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "system" => Some(Self::System),
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            _ => None,
        }
    }
}

/// Material You accent seed persisted in catalog settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeSeed {
    /// Baseline Material 3 violet scheme.
    #[default]
    Violet,
    /// Blue tonal scheme.
    Blue,
    /// Green tonal scheme.
    Green,
    /// Amber tonal scheme.
    Amber,
    /// Rose tonal scheme.
    Rose,
    /// Teal tonal scheme.
    Teal,
}

impl ThemeSeed {
    /// Stable string stored under [`crate::core::SETTING_THEME_SEED`].
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Violet => "violet",
            Self::Blue => "blue",
            Self::Green => "green",
            Self::Amber => "amber",
            Self::Rose => "rose",
            Self::Teal => "teal",
        }
    }

    /// Parses a persisted accent seed, returning `None` for unknown strings.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "violet" => Some(Self::Violet),
            "blue" => Some(Self::Blue),
            "green" => Some(Self::Green),
            "amber" => Some(Self::Amber),
            "rose" => Some(Self::Rose),
            "teal" => Some(Self::Teal),
            _ => None,
        }
    }
}

/// Document kind filter shown in the library toolbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DesignFilter {
    /// Every kind.
    #[default]
    All,
    /// Design documents (`.fig`).
    Design,
    /// Boards (`.jam`).
    Board,
    /// Slide decks (`.deck`).
    Slides,
}

impl DesignFilter {
    /// Store kind filter for this selection.
    pub const fn kind(self) -> Option<DesignKind> {
        match self {
            Self::All => None,
            Self::Design => Some(DesignKind::Design),
            Self::Board => Some(DesignKind::Board),
            Self::Slides => Some(DesignKind::Slides),
        }
    }
}

/// Project row shown in the sidebar and in the move dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectRow {
    /// Stable project identifier.
    pub id: ProjectId,
    /// Display name.
    pub name: String,
    /// Number of designs in the project.
    pub count: usize,
    /// Formatted last-updated timestamp.
    pub updated_label: String,
    /// Whether the project is the active section.
    pub active: bool,
}

/// Design row shown in the library grid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesignRow {
    /// Stable design identifier.
    pub id: DesignId,
    /// Display name.
    pub name: String,
    /// Document kind.
    pub kind: DesignKind,
    /// Owning project identifier.
    pub project_id: ProjectId,
    /// Owning project display name.
    pub project_name: String,
    /// Formatted last-updated timestamp.
    pub updated_label: String,
    /// Human-readable document size.
    pub size_label: String,
    /// Whether this design is currently open in the editor.
    pub active: bool,
}

/// Currently open editor document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorSession {
    /// Open design identifier.
    pub design_id: DesignId,
    /// Owning project identifier.
    pub project_id: ProjectId,
    /// Design display name.
    pub name: String,
    /// Document kind.
    pub kind: DesignKind,
    /// Owning project display name.
    pub project_name: String,
}

/// Complete presentation snapshot the UI renders; produced only by [`crate::core::LibraryCore`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibrarySnapshot {
    /// Projects for the sidebar (filtered by the search query).
    pub projects: Vec<ProjectRow>,
    /// All projects, for the "move to project" dialog.
    pub move_targets: Vec<ProjectRow>,
    /// Designs for the main area (filtered and sorted).
    pub designs: Vec<DesignRow>,
    /// Heading of the main area.
    pub section_title: String,
    /// One-line description under the heading.
    pub section_subtitle: String,
    /// Selected project, if a project section is active.
    pub selected_project_id: Option<ProjectId>,
    /// Whether the "Recent designs" section is selected.
    pub recent_selected: bool,
    /// Current search query.
    pub search: String,
    /// Current document kind filter.
    pub kind_filter: DesignFilter,
    /// Current sort key.
    pub sort: DesignSort,
    /// Whether sorting is descending.
    pub descending: bool,
    /// Human-readable sort key label.
    pub sort_label: &'static str,
    /// Persisted theme preference.
    pub theme: ThemeMode,
    /// Persisted Material You accent seed.
    pub theme_seed: ThemeSeed,
    /// Persisted interface locale.
    pub locale: Locale,
    /// Open editor session, if any.
    pub editor: Option<EditorSession>,
    /// Whether at least one project exists in the catalog.
    pub has_projects: bool,
}

/// Human-readable label for a document kind.
#[must_use]
pub fn design_kind_label(locale: Locale, kind: DesignKind) -> &'static str {
    match kind {
        DesignKind::Design => i18n::t(locale, "Design"),
        DesignKind::Board => i18n::t(locale, "Board"),
        DesignKind::Slides => i18n::t(locale, "Slides"),
    }
}

/// Human-readable label for a sort option.
#[must_use]
pub fn sort_label(locale: Locale, sort: DesignSort) -> &'static str {
    match sort {
        DesignSort::Name => i18n::t(locale, "Name"),
        DesignSort::CreatedAt => i18n::t(locale, "Created"),
        DesignSort::UpdatedAt => i18n::t(locale, "Last updated"),
        DesignSort::LastOpenedAt => i18n::t(locale, "Last opened"),
    }
}

/// Current wall-clock time as Unix milliseconds.
pub fn now_millis() -> UnixMillis {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            UnixMillis::try_from(elapsed.as_millis()).unwrap_or(UnixMillis::MAX)
        })
}

struct StackString {
    bytes: [u8; 128],
    len: usize,
}

impl StackString {
    const fn new() -> Self {
        Self {
            bytes: [0; 128],
            len: 0,
        }
    }

    fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..self.len]).unwrap_or_default()
    }
}

impl fmt::Write for StackString {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let end = self
            .len
            .checked_add(text.len())
            .filter(|end| *end <= self.bytes.len())
            .ok_or(fmt::Error)?;
        self.bytes[self.len..end].copy_from_slice(text.as_bytes());
        self.len = end;
        Ok(())
    }
}

pub(crate) fn shared_fmt(
    mut write: impl FnMut(&mut dyn fmt::Write) -> fmt::Result,
) -> SharedString {
    let mut buffer = StackString::new();
    if write(&mut buffer).is_ok() {
        return SharedString::from(buffer.as_str());
    }
    let mut fallback = String::new();
    let _ = write(&mut fallback);
    SharedString::from(fallback.as_str())
}

pub(crate) fn shared_display(value: impl fmt::Display) -> SharedString {
    shared_fmt(|out| write!(out, "{value}"))
}

fn push_u64(out: &mut String, mut value: u64) {
    let mut digits = [0_u8; 20];
    let mut index = digits.len();
    loop {
        index -= 1;
        digits[index] = u8::try_from(value % 10).map_or(b'0', |digit| b'0' + digit);
        value /= 10;
        if value == 0 {
            break;
        }
    }
    if let Ok(text) = std::str::from_utf8(&digits[index..]) {
        out.push_str(text);
    }
}

fn push_padded_u64(out: &mut String, value: u64, width: usize) {
    let mut digits = [0_u8; 20];
    let mut index = digits.len();
    let mut remaining = value;
    loop {
        index -= 1;
        digits[index] = u8::try_from(remaining % 10).map_or(b'0', |digit| b'0' + digit);
        remaining /= 10;
        if remaining == 0 {
            break;
        }
    }
    for _ in 0..width.saturating_sub(digits.len() - index) {
        out.push('0');
    }
    if let Ok(text) = std::str::from_utf8(&digits[index..]) {
        out.push_str(text);
    }
}

/// Formats a timestamp relative to `now` for recent dates, or as `YYYY-MM-DD` otherwise.
pub fn format_relative_time(locale: Locale, timestamp: UnixMillis, now: UnixMillis) -> String {
    let elapsed = now.saturating_sub(timestamp);
    const MINUTE: u64 = 60_000;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;

    if elapsed < MINUTE {
        return i18n::t(locale, "Just now").to_owned();
    }
    if elapsed < HOUR {
        return i18n::format(locale, "{0} min ago", &[&(elapsed / MINUTE).to_string()]);
    }
    if elapsed < DAY {
        return i18n::format(locale, "{0} h ago", &[&(elapsed / HOUR).to_string()]);
    }
    if elapsed < 7 * DAY {
        return i18n::format(locale, "{0} d ago", &[&(elapsed / DAY).to_string()]);
    }
    format_date_utc(timestamp)
}

/// Formats a timestamp as `YYYY-MM-DD` in UTC.
pub fn format_date_utc(timestamp: UnixMillis) -> String {
    let seconds = timestamp / 1000;
    let days = i64::try_from(seconds / 86_400).unwrap_or(0);
    let (year, month, day) = civil_from_days(days);
    let mut out = String::with_capacity(10);
    push_padded_u64(&mut out, u64::try_from(year).unwrap_or(0), 4);
    out.push('-');
    push_padded_u64(&mut out, u64::from(month), 2);
    out.push('-');
    push_padded_u64(&mut out, u64::from(day), 2);
    out
}

/// Converts days since the Unix epoch to a proleptic Gregorian `(year, month, day)`.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days.saturating_add(719_468);
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = u32::try_from(doy - (153 * mp + 2) / 5 + 1).unwrap_or(1);
    let month = u32::try_from(if mp < 10 { mp + 3 } else { mp - 9 }).unwrap_or(1);
    (if month <= 2 { year + 1 } else { year }, month, day)
}

/// Formats a byte count as `512 B`, `12.4 KB`, `3 MB`, or `1.2 GB`.
pub fn format_size(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = KIB * KIB;
    const GIB: u64 = MIB * KIB;

    if bytes < KIB {
        let mut out = String::with_capacity(16);
        push_u64(&mut out, bytes);
        out.push_str(" B");
        return out;
    }
    let (divisor, unit) = if bytes < MIB {
        (KIB, "KB")
    } else if bytes < GIB {
        (MIB, "MB")
    } else {
        (GIB, "GB")
    };
    let whole = bytes / divisor;
    let fraction = (bytes % divisor) * 10 / divisor;
    let mut out = String::with_capacity(16);
    push_u64(&mut out, whole);
    if fraction != 0 {
        out.push('.');
        out.push(char::from(
            u8::try_from(fraction).map_or(b'0', |digit| b'0' + digit),
        ));
    }
    out.push(' ');
    out.push_str(unit);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_mode_round_trips() {
        for mode in [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark] {
            assert_eq!(ThemeMode::parse(mode.as_str()), Some(mode));
        }
        assert_eq!(ThemeMode::parse("sepia"), None);
        assert_eq!(ThemeMode::default(), ThemeMode::System);
    }

    #[test]
    fn theme_seed_round_trips() {
        for seed in [
            ThemeSeed::Violet,
            ThemeSeed::Blue,
            ThemeSeed::Green,
            ThemeSeed::Amber,
            ThemeSeed::Rose,
            ThemeSeed::Teal,
        ] {
            assert_eq!(ThemeSeed::parse(seed.as_str()), Some(seed));
        }
        assert_eq!(ThemeSeed::parse("neon"), None);
        assert_eq!(ThemeSeed::default(), ThemeSeed::Violet);
    }

    #[test]
    fn relative_time_uses_coarse_units_and_dates() {
        let now = 1_795_800_000_000; // 2026-11-27 UTC, precise date is not asserted below
        assert_eq!(
            format_relative_time(Locale::En, now - 5_000, now),
            "Just now"
        );
        assert_eq!(
            format_relative_time(Locale::En, now - 3 * 60_000, now),
            "3 min ago"
        );
        assert_eq!(
            format_relative_time(Locale::En, now - 5 * 3_600_000, now),
            "5 h ago"
        );
        assert_eq!(
            format_relative_time(Locale::En, now - 2 * 86_400_000, now),
            "2 d ago"
        );
        assert_eq!(
            format_relative_time(Locale::Ru, now - 5_000, now),
            "Только что"
        );
        assert_eq!(
            format_relative_time(Locale::En, now - 30 * 86_400_000, now).len(),
            10
        );
    }

    #[test]
    fn date_conversion_matches_known_epochs() {
        assert_eq!(format_date_utc(0), "1970-01-01");
        // 2024-02-29T00:00:00Z
        assert_eq!(format_date_utc(1_709_164_800_000), "2024-02-29");
        // 2000-01-01T00:00:00Z
        assert_eq!(format_date_utc(946_684_800_000), "2000-01-01");
    }

    #[test]
    fn size_formatting_uses_binary_units() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(1024), "1 KB");
        assert_eq!(format_size(12_700), "12.4 KB");
        assert_eq!(format_size(5 * 1024 * 1024), "5 MB");
        assert_eq!(format_size(3 * 1024 * 1024 * 1024), "3 GB");
    }

    #[test]
    fn shared_formatting_matches_string_outputs() {
        assert_eq!(shared_display(42_u32).as_str(), "42");
        assert_eq!(
            shared_display(format_args!("{:.0}%", 125.0_f32)).as_str(),
            "125%"
        );
        let long = "x".repeat(200);
        let formatted = shared_fmt(|out| out.write_str(&long));
        assert_eq!(formatted.as_str(), long);
    }

    #[test]
    fn filter_maps_to_store_kind() {
        assert_eq!(DesignFilter::All.kind(), None);
        assert_eq!(DesignFilter::Design.kind(), Some(DesignKind::Design));
        assert_eq!(DesignFilter::Board.kind(), Some(DesignKind::Board));
        assert_eq!(DesignFilter::Slides.kind(), Some(DesignKind::Slides));
    }
}
