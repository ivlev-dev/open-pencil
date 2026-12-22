//! UI-side editor session helpers: layer tree projection, tool mapping, and node kind metadata.

use open_pencil_editor::{Editor, Tool};
use open_pencil_graph::{Document, NodeId, NodeKind};
use open_pencil_store::{DesignId, DesignKind, ProjectId};

use open_pencil_editor::EditorError;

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
        })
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
        let Some(page) = self.editor.state().current_page else {
            return Vec::new();
        };
        let document = self.editor.document();
        let selection = self.editor.selection();
        let mut rows = Vec::new();
        let Some(page_node) = document.get(page) else {
            return rows;
        };
        rows.push(LayerEntry {
            id: page.to_string(),
            name: page_node.name.to_string(),
            depth: 0,
            kind: page_node.kind,
            selected: false,
            visible: page_node.visible,
            locked: page_node.locked,
            page: true,
        });
        for child in &page_node.children {
            collect_layer(document, *child, 0, selection, &mut rows);
        }
        rows
    }

    /// Page rows for the Pages section.
    #[must_use]
    pub fn pages(&self) -> Vec<(String, String, bool)> {
        let document = self.editor.document();
        let current = self.editor.state().current_page;
        document
            .pages()
            .iter()
            .filter_map(|id| {
                let node = document.get(*id)?;
                Some((id.to_string(), node.name.to_string(), Some(*id) == current))
            })
            .collect()
    }
}

fn collect_layer(
    document: &Document,
    id: NodeId,
    depth: usize,
    selection: &[NodeId],
    rows: &mut Vec<LayerEntry>,
) {
    let Some(node) = document.get(id) else {
        return;
    };
    rows.push(LayerEntry {
        id: id.to_string(),
        name: node.name.to_string(),
        depth,
        kind: node.kind,
        selected: selection.contains(&id),
        visible: node.visible,
        locked: node.locked,
        page: false,
    });
    for child in &node.children {
        collect_layer(document, *child, depth + 1, selection, rows);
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
        Tool::Connector => Some(NodeKind::Connector),
        Tool::Pen | Tool::Pencil => Some(NodeKind::Vector),
        Tool::Select | Tool::Scale | Tool::Hand | Tool::Comment | Tool::Eyedropper | Tool::Zoom => {
            None
        }
    }
}

/// Human-readable label for a node kind.
#[must_use]
pub const fn node_kind_label(kind: NodeKind) -> &'static str {
    match kind {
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
    }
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
        assert_eq!(
            creation_kind_for_tool(Tool::Rectangle),
            Some(NodeKind::Rectangle)
        );
        assert_eq!(creation_kind_for_tool(Tool::Hand), None);
    }
}
