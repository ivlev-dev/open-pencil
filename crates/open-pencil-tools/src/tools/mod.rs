//! Built-in tool registration.

mod file;
mod layout;
mod meta;
mod mutate;
mod read;
mod render;

use crate::ToolRegistry;

/// Registers every built-in headless tool in deterministic order.
pub(crate) fn register_all(registry: &mut ToolRegistry) {
    let tools = [
        meta::server_info_tool(),
        meta::list_tools_tool(),
        read::document_info_tool(),
        read::list_pages_tool(),
        read::get_selection_tool(),
        read::get_tree_tool(),
        read::get_node_tool(),
        read::find_nodes_tool(),
        mutate::create_node_tool(),
        mutate::update_node_tool(),
        mutate::delete_node_tool(),
        mutate::duplicate_node_tool(),
        mutate::select_nodes_tool(),
        layout::apply_layout_tool(),
        render::render_png_tool(),
        render::export_png_tool(),
        file::import_document_tool(),
        file::export_document_tool(),
        mutate::undo_tool(),
        mutate::redo_tool(),
    ];
    for tool in tools {
        registry.register(tool);
    }
}
