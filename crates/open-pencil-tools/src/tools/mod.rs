//! Built-in tool registration.

mod analysis;
mod arrange;
mod calc;
mod components;
mod describe;
mod design;
mod file;
mod layout;
mod lint;
mod meta;
mod mutate;
mod pages;
mod paint;
mod read;
mod render;
mod structure;
mod svg_export;
mod text;
mod tokens;
mod variables;
mod variables_extra;
mod vector;
mod viewport;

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
        variables::list_variables_tool(),
        variables::create_variable_collection_tool(),
        variables::delete_variable_collection_tool(),
        variables::add_variable_mode_tool(),
        variables::create_variable_tool(),
        variables::delete_variable_tool(),
        variables::set_variable_value_tool(),
        variables::set_variable_alias_tool(),
        variables::resolve_variable_tool(),
        variables::bind_variable_tool(),
        variables::unbind_variable_tool(),
        components::list_components_tool(),
        components::create_component_tool(),
        components::create_instance_tool(),
        components::detach_instance_tool(),
        components::swap_instance_tool(),
        components::sync_instance_tool(),
        components::reset_instance_overrides_tool(),
        components::sync_component_instances_tool(),
        pages::create_page_tool(),
        pages::switch_page_tool(),
        pages::rename_page_tool(),
        pages::move_page_tool(),
        pages::duplicate_page_tool(),
        pages::delete_page_tool(),
        pages::copy_nodes_to_page_tool(),
        arrange::group_nodes_tool(),
        arrange::ungroup_nodes_tool(),
        arrange::reorder_node_tool(),
        arrange::bring_node_to_front_tool(),
        arrange::send_node_to_back_tool(),
        svg_export::export_svg_tool(),
        paint::set_fill_tool(),
        paint::set_image_fill_tool(),
        paint::set_stroke_tool(),
        paint::set_effects_tool(),
        paint::set_blend_mode_tool(),
        paint::set_mask_tool(),
        design::set_radius_tool(),
        design::set_opacity_tool(),
        design::set_rotation_tool(),
        design::set_visible_tool(),
        design::set_locked_tool(),
        design::set_clip_content_tool(),
        design::get_bounds_tool(),
        design::get_ancestors_tool(),
        design::arrange_tool(),
        viewport::get_viewport_tool(),
        viewport::set_viewport_tool(),
        viewport::zoom_to_fit_tool(),
        viewport::get_current_page_tool(),
        viewport::get_page_tree_tool(),
        viewport::select_all_tool(),
        text::set_text_tool(),
        text::set_font_tool(),
        text::set_text_properties_tool(),
        text::list_available_fonts_tool(),
        text::get_font_status_tool(),
        structure::clone_nodes_tool(),
        structure::delete_nodes_tool(),
        structure::flatten_nodes_tool(),
        structure::reparent_node_tool(),
        structure::replace_node_tool(),
        structure::batch_update_tool(),
        structure::convert_to_components_tool(),
        structure::combine_as_variants_tool(),
        structure::export_component_map_tool(),
        analysis::analyze_colors_tool(),
        analysis::analyze_typography_tool(),
        analysis::analyze_spacing_tool(),
        analysis::analyze_clusters_tool(),
        analysis::analyze_overlaps_tool(),
        lint::lint_tool(),
        lint::lint_fix_tool(),
        describe::describe_tool(),
        calc::calc_tool(),
        tokens::export_design_tokens_tool(),
        tokens::import_design_tokens_tool(),
        variables_extra::get_variable_tool(),
        variables_extra::get_collection_tool(),
        variables_extra::list_collections_tool(),
        variables_extra::get_variable_modes_tool(),
        variables_extra::set_variable_mode_tool(),
        variables_extra::set_variables_tool(),
        variables_extra::get_bindings_tool(),
        variables_extra::set_node_variable_mode_tool(),
        variables_extra::update_variable_tool(),
        variables_extra::update_collection_tool(),
        variables_extra::remove_variable_mode_tool(),
        variables_extra::set_default_variable_mode_tool(),
        vector::get_vector_network_tool(),
        vector::create_vector_path_tool(),
        vector::set_vector_network_tool(),
        vector::move_vertex_tool(),
        vector::add_vertex_tool(),
        vector::remove_vertex_tool(),
        vector::set_vertex_handles_tool(),
        vector::add_segment_tool(),
        vector::remove_segment_tool(),
        vector::close_path_tool(),
        vector::convert_path_tool(),
        vector::hit_test_vector_network_tool(),
        vector::path_point_tool(),
    ];
    for tool in tools {
        registry.register(tool);
    }
}
