//! Resource budgets applied to untrusted documents.

/// Named limits that bound every read and write.
///
/// Defaults follow the security notes in `scratch/rewrite/security.md`: an input budget, a
/// decompressed-message budget, structural limits on pages, nodes, depth and strings, and budgets
/// on embedded assets and metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IoLimits {
    /// Maximum accepted input file size in bytes.
    pub max_input_bytes: u64,
    /// Maximum produced output file size in bytes.
    pub max_output_bytes: u64,
    /// Maximum decompressed Kiwi message size in bytes.
    pub max_message_bytes: usize,
    /// Maximum binary Kiwi schema size in bytes.
    pub max_schema_bytes: usize,
    /// Maximum archive metadata (`meta.json`) size in bytes.
    pub max_meta_bytes: usize,
    /// Maximum thumbnail size in bytes.
    pub max_thumbnail_bytes: usize,
    /// Maximum size of one image or video asset in bytes.
    pub max_asset_bytes: usize,
    /// Maximum total size of all embedded assets in bytes.
    pub max_total_assets_bytes: u64,
    /// Maximum number of image and video assets.
    pub max_assets: usize,
    /// Maximum number of graph nodes.
    pub max_nodes: usize,
    /// Maximum number of pages.
    pub max_pages: usize,
    /// Maximum pixel count of one exported page or decoded image.
    pub max_pixels: u64,
    /// Maximum node nesting depth.
    pub max_depth: usize,
    /// Maximum size of one string field (name, text content, plugin data, and similar) in bytes.
    pub max_string_bytes: usize,
    /// Maximum number of fills, strokes or effects on one node.
    pub max_style_entries: usize,
    /// Maximum number of plugin-data entries on one node.
    pub max_plugin_entries: usize,
    /// Maximum number of Kiwi records written into one message.
    pub max_records: usize,
    /// Maximum number of SVG elements parsed on import or visited on export.
    pub max_svg_elements: usize,
    /// Maximum SVG element nesting depth.
    pub max_svg_depth: usize,
    /// Maximum attributes accepted on one SVG element.
    pub max_svg_attributes: usize,
    /// Maximum number of PSD/PSB layers and groups.
    pub max_psd_layers: usize,
    /// Maximum PSD/PSB layer nesting depth.
    pub max_psd_depth: usize,
    /// Maximum pixel count of one PSD/PSB document or layer bitmap.
    pub max_psd_pixels: u64,
}

impl Default for IoLimits {
    fn default() -> Self {
        Self {
            max_input_bytes: 512 * 1024 * 1024,
            max_output_bytes: 512 * 1024 * 1024,
            max_message_bytes: 256 * 1024 * 1024,
            max_schema_bytes: 8 * 1024 * 1024,
            max_meta_bytes: 1024 * 1024,
            max_thumbnail_bytes: 16 * 1024 * 1024,
            max_asset_bytes: 128 * 1024 * 1024,
            max_total_assets_bytes: 512 * 1024 * 1024,
            max_assets: 10_000,
            max_nodes: 2_000_000,
            max_pages: 10_000,
            max_pixels: 33_554_432,
            max_depth: 256,
            max_string_bytes: 16 * 1024 * 1024,
            max_style_entries: 4096,
            max_plugin_entries: 4096,
            max_records: 2_000_000,
            max_svg_elements: 50_000,
            max_svg_depth: 128,
            max_svg_attributes: 128,
            max_psd_layers: 100_000,
            max_psd_depth: 64,
            max_psd_pixels: 1 << 28,
        }
    }
}

impl IoLimits {
    /// Creates a copy of the default limits.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}
