//! SVG import and export.

mod color;
mod css;
mod export;
mod image;
mod import;
mod math;
pub(crate) mod path;
mod shapes;
mod style;

pub(crate) use color::parse_color;
pub use export::{SvgExportOptions, SvgPageSelector, export_svg, export_svg_with_limits};
pub(crate) use image::export_image_href;
pub(crate) use image::validate_data_url;
pub(crate) use import::read_svg;
pub(crate) use math::{format_number, to_dimension, to_f32};

/// Plugin-data key holding a node-local SVG path for imported vector nodes.
pub const SVG_PATH_PLUGIN_KEY: &str = "svg.path";
/// Plugin-data key holding `evenodd` when an imported vector uses the even-odd fill rule.
pub const SVG_FILL_RULE_PLUGIN_KEY: &str = "svg.fill_rule";
pub(crate) const SVG_PATH_KEY: &str = SVG_PATH_PLUGIN_KEY;
pub(crate) const SVG_FILL_RULE_KEY: &str = SVG_FILL_RULE_PLUGIN_KEY;
