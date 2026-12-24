//! UI-side editor session helpers: layer tree projection, tool mapping, and node kind metadata.

use std::collections::HashSet;

use open_pencil_editor::{Editor, Tool};
use open_pencil_graph::{Document, NodeId, NodeKind};
use open_pencil_store::{DesignId, DesignKind, ProjectId};

use open_pencil_editor::EditorError;

use crate::i18n::{self, Locale};

/// Width of the editor toolbar tool order (`Tool::ALL`).
pub const TOOL_COUNT: i32 = 20;

/// One row of the Layers panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerEntry {
    /// Node id formatted for Slint.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Indentation depth (page children start at 0).
    pub depth: usize,
    /// Node kind (for icon mapping in the controller).
    pub kind: NodeKind,
    /// Whether this layer is selected.
    pub selected: bool,
    /// Whether the layer is visible.
    pub visible: bool,
    /// Whether the layer is locked.
    pub locked: bool,
    /// Whether the row is a page root.
    pub page: bool,
    /// Whether the layer has child layers.
    pub has_children: bool,
    /// Whether the layer's children are shown in the tree.
    pub expanded: bool,
    /// Whether the layer is a component, component set, or instance.
    pub component: bool,
    /// Whether the layer is a component slot.
    pub slot: bool,
}

pub(crate) struct LayerRow<'a> {
    pub(crate) id: NodeId,
    pub(crate) name: &'a str,
    pub(crate) depth: usize,
    pub(crate) kind: NodeKind,
    pub(crate) selected: bool,
    pub(crate) visible: bool,
    pub(crate) locked: bool,
    pub(crate) page: bool,
    pub(crate) has_children: bool,
    pub(crate) expanded: bool,
    pub(crate) component: bool,
    pub(crate) slot: bool,
}

pub(crate) struct PageRow<'a> {
    pub(crate) id: NodeId,
    pub(crate) name: &'a str,
    pub(crate) active: bool,
}

/// Editor session owned by the UI thread.
pub struct ActiveEditor {
    /// Open design identifier.
    pub design_id: DesignId,
    /// Owning project identifier.
    pub project_id: ProjectId,
    /// Design display name.
    pub name: String,
    /// Document kind.
    pub kind: DesignKind,
    /// Owning project name.
    pub project_name: String,
    /// Graph editor with undo history.
    pub editor: Editor,
    /// Whether the catalog file has never been saved.
    pub is_new: bool,
    /// Load/parse error to surface while still keeping an empty editor usable.
    pub load_error: Option<String>,
    /// Nodes whose children are collapsed in the layers tree.
    collapsed: HashSet<NodeId>,
    /// Bumped when the layers tree expand/collapse state changes.
    pub tree_version: u64,
}

impl ActiveEditor {
    /// Wraps a parsed or fresh document in an editor session.
    pub fn new(
        design_id: DesignId,
        project_id: ProjectId,
        name: String,
        kind: DesignKind,
        project_name: String,
        document: Document,
        is_new: bool,
    ) -> Result<Self, EditorError> {
        let editor = Editor::with_document(document)?;
        Ok(Self {
            design_id,
            project_id,
            name,
            kind,
            project_name,
            editor,
            is_new,
            load_error: None,
            collapsed: HashSet::new(),
            tree_version: 0,
        })
    }

    pub fn toggle_layer_expanded(&mut self, id: NodeId) {
        if self.editor.document().is_page(id)
            || self
                .editor
                .document()
                .get(id)
                .is_none_or(|node| node.children.is_empty())
        {
            return;
        }
        if !self.collapsed.insert(id) {
            self.collapsed.remove(&id);
        }
        self.tree_version = self.tree_version.wrapping_add(1);
    }

    /// Whether the session has unsaved edits or was never saved.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.editor.state().dirty || self.is_new
    }

    /// Marks the session saved.
    pub fn mark_saved(&mut self) {
        self.is_new = false;
        self.editor.mark_clean();
    }

    /// Collects the layer tree for the current page in pre-order.
    #[must_use]
    pub fn layers(&self) -> Vec<LayerEntry> {
        let mut rows = Vec::with_capacity(self.editor.document().node_count());
        self.for_each_layer(|row| {
            rows.push(LayerEntry {
                id: row.id.to_string(),
                name: row.name.to_owned(),
                depth: row.depth,
                kind: row.kind,
                selected: row.selected,
                visible: row.visible,
                locked: row.locked,
                page: row.page,
                has_children: row.has_children,
                expanded: row.expanded,
                component: row.component,
                slot: row.slot,
            });
        });
        rows
    }

    pub(crate) fn for_each_layer(&self, mut visit: impl FnMut(LayerRow<'_>)) {
        let Some(page) = self.editor.state().current_page else {
            return;
        };
        let document = self.editor.document();
        let selection = self.editor.selection();
        let Some(page_node) = document.get(page) else {
            return;
        };
        visit(LayerRow {
            id: page,
            name: page_node.name.as_str(),
            depth: 0,
            kind: page_node.kind,
            selected: false,
            visible: page_node.visible,
            locked: page_node.locked,
            page: true,
            has_children: !page_node.children.is_empty(),
            expanded: true,
            component: false,
            slot: false,
        });
        for child in &page_node.children {
            collect_layer(document, *child, 0, selection, &self.collapsed, &mut visit);
        }
    }

    /// Page rows for the Pages section.
    #[must_use]
    pub fn pages(&self) -> Vec<(String, String, bool)> {
        let mut pages = Vec::with_capacity(self.editor.document().pages().len());
        self.for_each_page(|row| {
            pages.push((row.id.to_string(), row.name.to_owned(), row.active));
        });
        pages
    }

    pub(crate) fn for_each_page(&self, mut visit: impl FnMut(PageRow<'_>)) {
        let document = self.editor.document();
        let current = self.editor.state().current_page;
        for id in document.pages() {
            if let Some(node) = document.get(*id) {
                visit(PageRow {
                    id: *id,
                    name: node.name.as_str(),
                    active: Some(*id) == current,
                });
            }
        }
    }
}

fn collect_layer(
    document: &Document,
    id: NodeId,
    depth: usize,
    selection: &[NodeId],
    collapsed: &HashSet<NodeId>,
    visit: &mut impl FnMut(LayerRow<'_>),
) {
    let Some(node) = document.get(id) else {
        return;
    };
    let expanded = !collapsed.contains(&id);
    visit(LayerRow {
        id,
        name: node.name.as_str(),
        depth,
        kind: node.kind,
        selected: selection.contains(&id),
        visible: node.visible,
        locked: node.locked,
        page: false,
        has_children: !node.children.is_empty(),
        expanded,
        component: matches!(
            node.kind,
            NodeKind::Component | NodeKind::ComponentSet | NodeKind::Instance
        ),
        slot: false,
    });
    if expanded {
        for child in &node.children {
            collect_layer(document, *child, depth + 1, selection, collapsed, visit);
        }
    }
}

/// Index of a tool in `Tool::ALL`, as passed to Slint.
#[must_use]
pub fn tool_index(tool: Tool) -> i32 {
    Tool::ALL
        .iter()
        .position(|candidate| *candidate == tool)
        .and_then(|index| i32::try_from(index).ok())
        .unwrap_or(0)
}

/// Resolves a toolbar index back to a tool.
#[must_use]
pub fn tool_from_index(index: i32) -> Option<Tool> {
    usize::try_from(index)
        .ok()
        .and_then(|index| Tool::ALL.get(index).copied())
}

/// Node kind created by a drawing/insertion tool, if any.
#[must_use]
pub const fn creation_kind_for_tool(tool: Tool) -> Option<NodeKind> {
    match tool {
        Tool::Frame => Some(NodeKind::Frame),
        Tool::Section => Some(NodeKind::Section),
        Tool::Rectangle => Some(NodeKind::Rectangle),
        Tool::Ellipse => Some(NodeKind::Ellipse),
        Tool::Line => Some(NodeKind::Line),
        Tool::Polygon => Some(NodeKind::Polygon),
        Tool::Star => Some(NodeKind::Star),
        Tool::Text => Some(NodeKind::Text),
        Tool::Sticky => Some(NodeKind::Sticky),
        Tool::Spec => Some(NodeKind::Spec),
        Tool::ShapeWithText => Some(NodeKind::ShapeWithText),
        Tool::Select
        | Tool::Scale
        | Tool::Connector
        | Tool::Pen
        | Tool::Pencil
        | Tool::Hand
        | Tool::Comment
        | Tool::Eyedropper
        | Tool::Zoom => None,
    }
}

/// Short hint shown on the canvas for the active tool.
#[must_use]
pub fn tool_hint(locale: Locale, tool: Tool) -> &'static str {
    let key = match tool {
        Tool::Select => {
            "Select — click to select, drag to move; drag empty space to marquee-select"
        }
        Tool::Rectangle => "Rectangle — drag to draw, click to place default size",
        Tool::Ellipse => "Ellipse — drag to draw, click to place default size",
        Tool::Frame => "Frame — drag to draw, click to place default size",
        Tool::Line => "Line — drag from start to end",
        Tool::Text => "Text — click to place, drag to size",
        Tool::Sticky => "Sticky note — click to place, drag to size",
        Tool::Polygon => "Polygon — drag to draw, click to place default size",
        Tool::Star => "Star — drag to draw, click to place default size",
        Tool::Section => "Section — drag to draw, click to place default size",
        Tool::Spec => "Spec — drag to draw, click to place default size",
        Tool::ShapeWithText => "Shape with text — drag to draw, click to place default size",
        Tool::Hand => "Hand — drag to pan",
        Tool::Zoom => "Zoom — click the canvas to zoom in",
        Tool::Scale => "Scale isn't available yet — resize with the inspector",
        Tool::Connector => "Connector isn't available yet",
        Tool::Pen | Tool::Pencil => "Pen isn't available yet — use Line or Rectangle",
        Tool::Comment => "Comments aren't available yet",
        Tool::Eyedropper => "Eyedropper isn't available yet",
    };
    i18n::t(locale, key)
}

pub const CURSOR_DEFAULT: i32 = 0;
pub const CURSOR_CROSSHAIR: i32 = 1;
pub const CURSOR_GRAB: i32 = 2;
pub const CURSOR_GRABBING: i32 = 3;
pub const CURSOR_NWSE_RESIZE: i32 = 4;
pub const CURSOR_NESW_RESIZE: i32 = 5;
pub const CURSOR_NS_RESIZE: i32 = 6;
pub const CURSOR_EW_RESIZE: i32 = 7;

/// Canvas cursor mode for the active tool.
#[must_use]
pub const fn tool_cursor(tool: Tool) -> i32 {
    match tool {
        Tool::Hand => CURSOR_GRAB,
        Tool::Select | Tool::Scale | Tool::Comment | Tool::Eyedropper => CURSOR_DEFAULT,
        Tool::Zoom => CURSOR_CROSSHAIR,
        _ => CURSOR_CROSSHAIR,
    }
}

/// Human-readable label for a node kind.
#[must_use]
pub fn node_kind_label(locale: Locale, kind: NodeKind) -> &'static str {
    let key = match kind {
        NodeKind::Canvas => "Canvas",
        NodeKind::Frame => "Frame",
        NodeKind::Group => "Group",
        NodeKind::Section => "Section",
        NodeKind::Rectangle => "Rectangle",
        NodeKind::Ellipse => "Ellipse",
        NodeKind::Line => "Line",
        NodeKind::Polygon => "Polygon",
        NodeKind::Star => "Star",
        NodeKind::Vector => "Vector",
        NodeKind::Text => "Text",
        NodeKind::Component => "Component",
        NodeKind::ComponentSet => "Component set",
        NodeKind::Instance => "Instance",
        NodeKind::BooleanOperation => "Boolean operation",
        NodeKind::Connector => "Connector",
        NodeKind::Sticky => "Sticky",
        NodeKind::Slide => "Slide",
        NodeKind::SlideRow => "Slide row",
        NodeKind::SlideGrid => "Slide grid",
        NodeKind::Spec => "Spec",
        NodeKind::ShapeWithText => "Shape with text",
    };
    i18n::t(locale, key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_pencil_graph::{DocumentKind, Transform};

    #[test]
    fn tool_indices_round_trip() {
        for tool in Tool::ALL {
            let index = tool_index(tool);
            assert_eq!(tool_from_index(index), Some(tool));
        }
        assert_eq!(tool_from_index(-1), None);
        assert_eq!(tool_from_index(TOOL_COUNT), None);
    }

    #[test]
    fn layers_reflect_tree_depth_and_selection() {
        let mut document = Document::new(DocumentKind::Design);
        let page = document.default_page().unwrap();
        let (frame, _) = document
            .create_node(Some(page), NodeKind::Frame, "Card")
            .unwrap();
        let (child, _) = document
            .create_node(Some(frame), NodeKind::Text, "Title")
            .unwrap();
        document
            .set_transform(frame, Transform::new(0.0, 0.0, 200.0, 100.0))
            .unwrap();
        let mut editor = Editor::with_document(document).unwrap();
        editor.select_single(child).unwrap();

        let design = DesignId::nil();
        let session = ActiveEditor {
            design_id: design,
            project_id: ProjectId::nil(),
            name: "Test".to_owned(),
            kind: DesignKind::Design,
            project_name: "Project".to_owned(),
            editor,
            is_new: false,
            load_error: None,
            collapsed: HashSet::new(),
            tree_version: 0,
        };
        let layers = session.layers();
        assert_eq!(layers.len(), 3);
        assert!(layers[0].page);
        assert_eq!(layers[1].name, "Card");
        assert_eq!(layers[1].depth, 0);
        assert_eq!(layers[2].name, "Title");
        assert_eq!(layers[2].depth, 1);
        assert!(layers[2].selected);
        assert_eq!(session.pages().len(), 1);
        let mut visited = Vec::new();
        session.for_each_layer(|row| {
            visited.push((
                row.id,
                row.name.to_owned(),
                row.depth,
                row.selected,
                row.page,
            ));
        });
        assert_eq!(visited.len(), layers.len());
        for (row, expected) in visited.iter().zip(&layers) {
            assert_eq!(row.0.to_string(), expected.id);
            assert_eq!(row.1, expected.name);
            assert_eq!(row.2, expected.depth);
            assert_eq!(row.3, expected.selected);
            assert_eq!(row.4, expected.page);
        }
        let mut pages_visited = Vec::new();
        session.for_each_page(|row| pages_visited.push(row.id));
        assert_eq!(pages_visited.len(), 1);
        assert_eq!(
            creation_kind_for_tool(Tool::Rectangle),
            Some(NodeKind::Rectangle)
        );
        assert_eq!(creation_kind_for_tool(Tool::Hand), None);
        assert_eq!(creation_kind_for_tool(Tool::Pen), None);
        assert!(tool_hint(Locale::En, Tool::Rectangle).contains("Rectangle"));
        assert!(tool_hint(Locale::Ru, Tool::Rectangle).contains("Прямоугольник"));
        assert_eq!(tool_cursor(Tool::Hand), 2);
        assert_eq!(tool_cursor(Tool::Zoom), 1);
        assert_eq!(tool_cursor(Tool::Rectangle), 1);
        assert_eq!(tool_cursor(Tool::Select), 0);
    }
}
