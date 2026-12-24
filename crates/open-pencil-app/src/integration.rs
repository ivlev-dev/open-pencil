//! Desktop integrations: native file dialogs, deep links, drag-and-drop, and single instance.

use std::path::{Path, PathBuf};
use std::time::Duration;

use open_pencil_protocol::{
    IpcClient, IpcClientConfig, IpcDiscovery, IpcRequest, IpcResponse, default_discovery_path,
};

/// Environment variable forcing headless behavior (no native dialogs or OS integrations).
pub const HEADLESS_ENV: &str = "OPEN_PENCIL_HEADLESS";
/// Deep link scheme handled by the application.
pub const DEEP_LINK_SCHEME: &str = "open-pencil://";
/// File extensions accepted by the open dialog, including PSD/PSB and other supported formats.
pub const OPEN_DOCUMENT_EXTENSIONS: &[&str] = &[
    "fig",
    "jam",
    "deck",
    "pen",
    "sketch",
    "drawio",
    "dio",
    "mmd",
    "mermaid",
    "svg",
    "psd",
    "psb",
    "pdf",
    "pptx",
    "lottie",
    "json",
    "html",
    "htm",
    "jsx",
    "tsx",
    "md",
    "markdown",
    "design-tokens",
    "png",
];

/// Whether native desktop dialogs can be shown in this environment.
#[must_use]
pub fn dialogs_available() -> bool {
    if std::env::var_os(HEADLESS_ENV).is_some_and(|value| {
        let text = value.to_string_lossy();
        !text.is_empty() && text != "0" && !text.eq_ignore_ascii_case("false")
    }) {
        return false;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let has_display = std::env::var_os("DISPLAY").is_some_and(|value| !value.is_empty());
        let has_wayland =
            std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty());
        if !has_display && !has_wayland {
            return false;
        }
    }
    true
}

/// Shows a native open dialog and returns the chosen design file.
#[must_use]
pub fn pick_open_document() -> Option<PathBuf> {
    if !dialogs_available() {
        return None;
    }
    rfd::FileDialog::new()
        .add_filter("OpenPencil designs", OPEN_DOCUMENT_EXTENSIONS)
        .pick_file()
}

/// Shows a native save dialog and returns the chosen output path.
#[must_use]
pub fn pick_save_document(default_name: &str, extension: &str) -> Option<PathBuf> {
    if !dialogs_available() {
        return None;
    }
    let picked = rfd::FileDialog::new()
        .set_file_name(default_name)
        .add_filter(extension.to_ascii_uppercase(), &[extension])
        .save_file()?;
    if picked.extension().is_some() {
        Some(picked)
    } else {
        Some(picked.with_extension(extension))
    }
}

/// Extracts local files from a Slint drag-and-drop transfer.
#[must_use]
pub fn dropped_paths(transfer: &slint::DataTransfer) -> Vec<PathBuf> {
    transfer
        .file_paths()
        .map(|paths| paths.map(Path::to_path_buf).collect())
        .unwrap_or_default()
}

/// Parses an `open-pencil://` deep link into a local path.
#[must_use]
pub fn parse_deep_link(input: &str) -> Option<PathBuf> {
    let trimmed = input.trim();
    let rest = trimmed.strip_prefix(DEEP_LINK_SCHEME)?;
    let (without_fragment, _) = rest.split_once('#').unwrap_or((rest, ""));
    let (without_query, query) = without_fragment
        .split_once('?')
        .unwrap_or((without_fragment, ""));
    let (host, tail) = without_query.split_once('/').unwrap_or((without_query, ""));
    if host.eq_ignore_ascii_case("open") {
        for pair in query.split('&') {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            if key.eq_ignore_ascii_case("path") {
                let decoded = percent_decode(value)?;
                if !decoded.is_empty() {
                    return Some(PathBuf::from(decoded));
                }
            }
        }
        return None;
    }
    if host.eq_ignore_ascii_case("file") || host.is_empty() {
        let decoded = percent_decode(tail)?;
        if decoded.is_empty() {
            return None;
        }
        let path = if host.is_empty() && decoded.starts_with('/') {
            decoded
        } else {
            format!("/{decoded}")
        };
        return Some(PathBuf::from(path));
    }
    None
}

/// Parses one command-line launch argument into a path or deep link target.
#[must_use]
pub fn parse_launch_target(argument: &str) -> Option<PathBuf> {
    let trimmed = argument.trim();
    if trimmed.is_empty() || trimmed.starts_with('-') {
        return None;
    }
    if trimmed.starts_with(DEEP_LINK_SCHEME) {
        return parse_deep_link(trimmed);
    }
    Some(PathBuf::from(trimmed))
}

/// Parses all launch arguments into a deduplicated target list.
#[must_use]
pub fn launch_targets<I, S>(arguments: I) -> Vec<PathBuf>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut targets = Vec::new();
    for argument in arguments {
        if let Some(path) = parse_launch_target(argument.as_ref())
            && !targets.contains(&path)
        {
            targets.push(path);
        }
    }
    targets
}

/// Forwards open targets to an already running instance through the default discovery file.
///
/// Returns `Ok(true)` when an existing instance answered and accepted the request.
pub fn forward_to_running_instance(paths: &[PathBuf]) -> Result<bool, String> {
    forward_to_running_instance_at(paths, &default_discovery_path())
}

/// Forwards open targets to an already running instance through an explicit discovery file.
///
/// Returns `Ok(true)` when an existing instance answered and accepted the request.
pub fn forward_to_running_instance_at(
    paths: &[PathBuf],
    discovery_path: &Path,
) -> Result<bool, String> {
    let discovery = IpcDiscovery::load(discovery_path)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| String::from("no discovery"))?;
    let config = IpcClientConfig {
        connect_timeout: Duration::from_millis(300),
        read_timeout: Duration::from_secs(2),
        write_timeout: Duration::from_secs(2),
        ..IpcClientConfig::default()
    };
    let mut client =
        IpcClient::connect_with_config(discovery.address, Some(&discovery.token), config)
            .map_err(|error| error.to_string())?;
    match client.send(&IpcRequest::Ping) {
        Ok(IpcResponse::Pong { .. }) => {}
        _ => return Err(String::from("running instance did not answer")),
    }
    for path in paths {
        let response = client
            .send(&IpcRequest::OpenDocument {
                path: path.display().to_string(),
            })
            .map_err(|error| error.to_string())?;
        if let IpcResponse::Error { message, .. } = response {
            return Err(message);
        }
    }
    Ok(true)
}

fn percent_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'%' {
            let high = *bytes.get(index + 1)?;
            let low = *bytes.get(index + 2)?;
            output.push(hex_value(high)? << 4 | hex_value(low)?);
            index += 3;
        } else {
            output.push(if byte == b'+' { b' ' } else { byte });
            index += 1;
        }
    }
    String::from_utf8(output).ok()
}

const fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_deep_links_and_launch_targets() {
        assert_eq!(
            parse_deep_link("open-pencil://open?path=%2Ftmp%2Fdesign.fig"),
            Some(PathBuf::from("/tmp/design.fig"))
        );
        assert_eq!(
            parse_deep_link("open-pencil://file/tmp/my%20design.fig"),
            Some(PathBuf::from("/tmp/my design.fig"))
        );
        assert_eq!(parse_deep_link("https://example.com/x.fig"), None);
        assert_eq!(parse_deep_link("open-pencil://open?other=1"), None);
        let targets = launch_targets([
            "--flag",
            "design.fig",
            "open-pencil://open?path=%2Ftmp%2Fa.fig",
            "design.fig",
        ]);
        assert_eq!(
            targets,
            vec![PathBuf::from("design.fig"), PathBuf::from("/tmp/a.fig")]
        );
    }

    #[test]
    fn open_dialog_accepts_psd_and_other_supported_formats() {
        for extension in [
            "fig", "jam", "deck", "pen", "sketch", "svg", "psd", "psb", "pdf", "pptx",
        ] {
            assert!(
                OPEN_DOCUMENT_EXTENSIONS.contains(&extension),
                "missing open-dialog filter for {extension}"
            );
        }
    }

    #[test]
    fn extracts_dropped_file_paths() {
        let mut transfer = slint::DataTransfer::default();
        transfer.set_file_paths(["/tmp/a.fig", "/tmp/b.svg"]);
        assert_eq!(
            dropped_paths(&transfer),
            vec![PathBuf::from("/tmp/a.fig"), PathBuf::from("/tmp/b.svg")]
        );
        let mut text = slint::DataTransfer::default();
        text.set_plain_text("hello".into());
        assert!(dropped_paths(&text).is_empty());
    }
}
