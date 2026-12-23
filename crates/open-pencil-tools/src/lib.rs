//! Tool definitions, schemas, validation, and execution for OpenPencil.
//!
//! The crate exposes a headless [`ToolRegistry`] over [`ToolContext`], which owns an
//! `open-pencil-editor` document and editor state plus a [`PathPolicy`] and resource limits.
//! Every built-in tool has a typed argument schema generated with `schemars`, rejects unknown
//! fields, validates values and limits, and returns a `serde_json::Value`.
#![forbid(unsafe_code)]

mod context;
mod error;
mod layout_engine;
mod policy;
mod registry;
mod rendering;
mod tools;
mod values;

#[cfg(test)]
mod tests;

pub use context::{
    ContextSnapshot, DEFAULT_MAX_EXECUTION_MS, DEFAULT_MAX_FIND_RESULTS, DEFAULT_MAX_HISTORY,
    DEFAULT_MAX_IDEMPOTENT_ENTRIES, DEFAULT_MAX_IDEMPOTENT_RESULT_BYTES, DEFAULT_MAX_NAME_BYTES,
    DEFAULT_MAX_OPERATIONS, DEFAULT_MAX_QUERY_BYTES, DEFAULT_MAX_RENDER_PIXELS,
    DEFAULT_MAX_TEXT_BYTES, DEFAULT_MAX_TREE_DEPTH, DEFAULT_MAX_TREE_NODES, HistoryOutcome,
    ToolContext, ToolLimits,
};
pub use error::{
    TOOL_ACCESS_DENIED, TOOL_BUDGET_EXCEEDED, TOOL_EXECUTION_ERROR, TOOL_INVALID_PARAMS,
    TOOL_LIMIT_EXCEEDED, TOOL_TIMEOUT, ToolError,
};
pub use layout_engine::{LayoutApplyResult, apply_layout_in_transaction};
pub use policy::{PathPolicy, write_atomic};
pub use registry::{
    FileAccess, ToolAccess, ToolCategory, ToolDef, ToolExecutionOptions, ToolHandler, ToolInfo,
    ToolPolicy, ToolRegistry,
};
pub use rendering::{
    EMPTY_PAGE_HEIGHT, EMPTY_PAGE_WIDTH, MAX_RENDER_SCALE, MIN_RENDER_SCALE, RenderOptions,
    RenderedImage, node_bounds, page_content_bounds, render_document_png, resolve_render_bounds,
};
pub use values::{
    ToolNodeKind, format_color, format_node_id, node_summary, node_to_json, parse_color,
    parse_node_id, parse_page_ref, resolve_page_arg,
};
