use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DiagramKind {
    Flowchart,
    Sequence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FlowDirection {
    Tb,
    Bt,
    Lr,
    Rl,
}

impl FlowDirection {
    pub(crate) const fn is_vertical(self) -> bool {
        matches!(self, Self::Tb | Self::Bt)
    }

    pub(crate) const fn is_reversed(self) -> bool {
        matches!(self, Self::Bt | Self::Rl)
    }

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Tb => "TB",
            Self::Bt => "BT",
            Self::Lr => "LR",
            Self::Rl => "RL",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LabelFormat {
    Text,
    Markdown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FlowLabel {
    pub(crate) text: String,
    pub(crate) format: LabelFormat,
}

impl FlowLabel {
    pub(crate) fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            format: LabelFormat::Text,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FlowShape {
    Rect,
    Rounded,
    Stadium,
    Subroutine,
    Cylinder,
    Circle,
    DoubleCircle,
    Diamond,
    Hexagon,
    Odd,
    TrapezoidBottom,
    TrapezoidTop,
    LeanRight,
    LeanLeft,
    Ellipse,
    Text,
    Document,
}

impl FlowShape {
    pub(crate) const fn canonical_name(self) -> &'static str {
        match self {
            Self::Rect => "rect",
            Self::Rounded => "rounded",
            Self::Stadium => "stadium",
            Self::Subroutine => "fr-rect",
            Self::Cylinder => "cyl",
            Self::Circle => "circle",
            Self::DoubleCircle => "dbl-circ",
            Self::Diamond => "diam",
            Self::Hexagon => "hex",
            Self::Odd => "odd",
            Self::TrapezoidBottom => "trap-b",
            Self::TrapezoidTop => "trap-t",
            Self::LeanRight => "lean-r",
            Self::LeanLeft => "lean-l",
            Self::Ellipse => "ellipse",
            Self::Text => "text",
            Self::Document => "doc",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FlowArrowhead {
    None,
    Arrow,
    Circle,
    Cross,
}

impl FlowArrowhead {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Arrow => "arrow",
            Self::Circle => "circle",
            Self::Cross => "cross",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FlowStroke {
    Normal,
    Thick,
    Dotted,
    Invisible,
}

impl FlowStroke {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Thick => "thick",
            Self::Dotted => "dotted",
            Self::Invisible => "invisible",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct FlowNode {
    pub(crate) id: String,
    pub(crate) label: FlowLabel,
    pub(crate) shape: FlowShape,
    pub(crate) classes: Vec<String>,
    pub(crate) styles: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct FlowEdge {
    pub(crate) id: String,
    pub(crate) from: String,
    pub(crate) to: String,
    pub(crate) label: Option<FlowLabel>,
    pub(crate) start_arrow: FlowArrowhead,
    pub(crate) end_arrow: FlowArrowhead,
    pub(crate) stroke: FlowStroke,
    pub(crate) length: usize,
    pub(crate) styles: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct FlowSubgraph {
    pub(crate) id: String,
    pub(crate) title: FlowLabel,
    pub(crate) members: Vec<String>,
    pub(crate) direction: Option<FlowDirection>,
    pub(crate) classes: Vec<String>,
    pub(crate) styles: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct Flowchart {
    pub(crate) direction: FlowDirection,
    pub(crate) nodes: Vec<FlowNode>,
    pub(crate) edges: Vec<FlowEdge>,
    pub(crate) subgraphs: Vec<FlowSubgraph>,
    pub(crate) class_defs: BTreeMap<String, Vec<String>>,
    pub(crate) title: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ParticipantKind {
    Participant,
    Actor,
}

#[derive(Debug, Clone)]
pub(crate) struct SequenceParticipant {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) kind: ParticipantKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SequenceEndArrow {
    Arrow,
    Open,
    Cross,
    Async,
}

impl SequenceEndArrow {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Arrow => "arrow",
            Self::Open => "open",
            Self::Cross => "cross",
            Self::Async => "async",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct SequenceMessage {
    pub(crate) from: String,
    pub(crate) to: String,
    pub(crate) label: String,
    pub(crate) arrow: String,
    pub(crate) dashed: bool,
    pub(crate) start_arrow: bool,
    pub(crate) end_arrow: SequenceEndArrow,
}

#[derive(Debug, Clone)]
pub(crate) struct SequenceDiagram {
    pub(crate) participants: Vec<SequenceParticipant>,
    pub(crate) messages: Vec<SequenceMessage>,
    pub(crate) title: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) enum ParsedDiagram {
    Flowchart(Flowchart),
    Sequence(SequenceDiagram),
}
