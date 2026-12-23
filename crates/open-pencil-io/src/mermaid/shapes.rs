use super::model::FlowShape;

const RECT_NAMES: &[&str] = &[
    "notch-rect",
    "card",
    "notched-rectangle",
    "lin-rect",
    "lined-rectangle",
    "lined-process",
    "lin-proc",
    "shaded-process",
    "fork",
    "join",
    "forkJoin",
    "hourglass",
    "collate",
    "brace",
    "comment",
    "brace-l",
    "brace-r",
    "braces",
    "bolt",
    "com-link",
    "lightning-bolt",
    "bang",
    "cloud",
    "folder",
    "directory",
    "bucket",
    "console",
    "browser",
    "person",
    "delay",
    "half-rounded-rectangle",
    "curv-trap",
    "curved-trapezoid",
    "display",
    "div-rect",
    "div-proc",
    "divided-rectangle",
    "divided-process",
    "tri",
    "extract",
    "triangle",
    "win-pane",
    "internal-storage",
    "window-pane",
    "notch-pent",
    "loop-limit",
    "notched-pentagon",
    "flip-tri",
    "manual-file",
    "flipped-triangle",
    "sl-rect",
    "manual-input",
    "sloped-rectangle",
    "st-rect",
    "procs",
    "processes",
    "stacked-rectangle",
    "bow-rect",
    "stored-data",
    "bow-tie-rectangle",
    "tag-rect",
    "tagged-rectangle",
    "tag-proc",
    "tagged-process",
    "flag",
    "paper-tape",
    "rect_left_inv_arrow",
];

const CYLINDER_NAMES: &[&str] = &[
    "cyl",
    "db",
    "database",
    "cylinder",
    "datastore",
    "data-store",
    "h-cyl",
    "das",
    "horizontal-cylinder",
    "lin-cyl",
    "disk",
    "lined-cylinder",
];

const CIRCLE_NAMES: &[&str] = &[
    "circle",
    "circ",
    "sm-circ",
    "start",
    "small-circle",
    "stateStart",
    "fr-circ",
    "stop",
    "framed-circle",
    "stateEnd",
    "f-circ",
    "junction",
    "filled-circle",
];

const DOUBLE_CIRCLE_NAMES: &[&str] = &[
    "dbl-circ",
    "double-circle",
    "doublecircle",
    "cross-circ",
    "summary",
    "crossed-circle",
];

const DIAMOND_NAMES: &[&str] = &["diam", "decision", "diamond", "question"];

const HEXAGON_NAMES: &[&str] = &["hex", "hexagon", "prepare"];

const DOCUMENT_NAMES: &[&str] = &[
    "doc",
    "document",
    "docs",
    "documents",
    "st-doc",
    "stacked-document",
    "lin-doc",
    "lined-document",
    "tag-doc",
    "tagged-document",
];

const ROUNDED_NAMES: &[&str] = &["rounded", "event", "roundedRect"];

const STADIUM_NAMES: &[&str] = &["stadium", "terminal", "pill"];

const SUBROUTINE_NAMES: &[&str] = &[
    "fr-rect",
    "subprocess",
    "subproc",
    "framed-rectangle",
    "subroutine",
];

const LEAN_RIGHT_NAMES: &[&str] = &["lean-r", "lean-right", "in-out", "lean_right"];

const LEAN_LEFT_NAMES: &[&str] = &["lean-l", "lean-left", "out-in", "lean_left"];

const TRAPEZOID_BOTTOM_NAMES: &[&str] = &["trap-b", "priority", "trapezoid-bottom", "trapezoid"];

const TRAPEZOID_TOP_NAMES: &[&str] = &[
    "trap-t",
    "manual",
    "trapezoid-top",
    "inv-trapezoid",
    "inv_trapezoid",
];

const RECT_CANONICAL_NAMES: &[&str] = &["rect", "proc", "process", "rectangle", "squareRect"];

pub(crate) fn shape_by_name(name: &str) -> Option<FlowShape> {
    if RECT_CANONICAL_NAMES.contains(&name) || RECT_NAMES.contains(&name) {
        return Some(FlowShape::Rect);
    }
    if ROUNDED_NAMES.contains(&name) {
        return Some(FlowShape::Rounded);
    }
    if STADIUM_NAMES.contains(&name) {
        return Some(FlowShape::Stadium);
    }
    if SUBROUTINE_NAMES.contains(&name) {
        return Some(FlowShape::Subroutine);
    }
    if CYLINDER_NAMES.contains(&name) {
        return Some(FlowShape::Cylinder);
    }
    if CIRCLE_NAMES.contains(&name) {
        return Some(FlowShape::Circle);
    }
    if DOUBLE_CIRCLE_NAMES.contains(&name) {
        return Some(FlowShape::DoubleCircle);
    }
    if DIAMOND_NAMES.contains(&name) {
        return Some(FlowShape::Diamond);
    }
    if HEXAGON_NAMES.contains(&name) {
        return Some(FlowShape::Hexagon);
    }
    if LEAN_RIGHT_NAMES.contains(&name) {
        return Some(FlowShape::LeanRight);
    }
    if LEAN_LEFT_NAMES.contains(&name) {
        return Some(FlowShape::LeanLeft);
    }
    if TRAPEZOID_BOTTOM_NAMES.contains(&name) {
        return Some(FlowShape::TrapezoidBottom);
    }
    if TRAPEZOID_TOP_NAMES.contains(&name) {
        return Some(FlowShape::TrapezoidTop);
    }
    if DOCUMENT_NAMES.contains(&name) {
        return Some(FlowShape::Document);
    }
    match name {
        "ellipse" => Some(FlowShape::Ellipse),
        "text" => Some(FlowShape::Text),
        "odd" => Some(FlowShape::Odd),
        _ => None,
    }
}

pub(crate) const fn bracket_shape(kind: &str) -> FlowShape {
    match kind.as_bytes() {
        b"square" | b"rect" => FlowShape::Rect,
        b"round" => FlowShape::Rounded,
        b"ellipse" => FlowShape::Ellipse,
        b"stadium" => FlowShape::Stadium,
        b"subroutine" => FlowShape::Subroutine,
        b"cylinder" => FlowShape::Cylinder,
        b"circle" => FlowShape::Circle,
        b"doublecircle" => FlowShape::DoubleCircle,
        b"diamond" => FlowShape::Diamond,
        b"hexagon" => FlowShape::Hexagon,
        b"odd" => FlowShape::Odd,
        b"trapezoid" => FlowShape::TrapezoidBottom,
        b"inv_trapezoid" => FlowShape::TrapezoidTop,
        b"lean_right" => FlowShape::LeanRight,
        b"lean_left" => FlowShape::LeanLeft,
        _ => FlowShape::Rect,
    }
}
