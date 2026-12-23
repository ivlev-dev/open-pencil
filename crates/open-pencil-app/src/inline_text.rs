//! Inline text-editing state backed by `open-pencil-text` layout, hit testing, and selection rects.

use std::ops::Range;
use std::sync::Arc;

use open_pencil_graph::{
    NodeId, Point, TextAlign as GraphTextAlign, TextAutoResize, TextPayload, TextWrap,
    VerticalAlign,
};
use open_pencil_text::{
    CaretPosition, LineHeight, SelectionRect, TextAlign as TextStyleAlign, TextEngine, TextError,
    TextLayout, TextStyle, WordBreak,
};

/// Caret movement command emitted by the inline editor overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineCaretMove {
    /// Move one grapheme (or word) left.
    Left,
    /// Move one grapheme (or word) right.
    Right,
    /// Move one visual line up.
    Up,
    /// Move one visual line down.
    Down,
    /// Move to the start of the current line.
    LineStart,
    /// Move to the end of the current line.
    LineEnd,
    /// Move to the start of the document.
    DocumentStart,
    /// Move to the end of the document.
    DocumentEnd,
}

/// Live text-editing session for one text node.
pub struct InlineTextSession {
    node: NodeId,
    text: String,
    anchor: usize,
    focus: usize,
    style: TextStyle,
    max_width: Option<f32>,
    width: f32,
    height: f32,
    align: GraphTextAlign,
    vertical_align: VerticalAlign,
    line_height_factor: f32,
    engine: TextEngine,
    layout: Arc<TextLayout>,
}

impl InlineTextSession {
    /// Creates an editing session from a text payload, node size, and layout engine.
    pub fn new(
        mut engine: TextEngine,
        node: NodeId,
        payload: &TextPayload,
        width: f32,
        height: f32,
    ) -> Result<Self, TextError> {
        let text = payload.content.to_string();
        let style = style_for_payload(payload);
        let max_width = max_width_for(payload, width);
        let layout = engine.layout(&text, &style, max_width)?;
        let line_height_factor =
            compute_line_height_factor(&mut engine, &text, &style, max_width, &layout, payload);
        let caret = text.len();
        Ok(Self {
            node,
            text,
            anchor: caret,
            focus: caret,
            style,
            max_width,
            width: width.max(0.0),
            height: height.max(0.0),
            align: payload.align,
            vertical_align: payload.vertical_align,
            line_height_factor,
            engine,
            layout,
        })
    }

    /// Node being edited.
    #[must_use]
    pub const fn node(&self) -> NodeId {
        self.node
    }

    /// Current editing text.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Selection anchor byte offset.
    #[must_use]
    pub const fn anchor(&self) -> usize {
        self.anchor
    }

    /// Selection focus (caret) byte offset.
    #[must_use]
    pub const fn focus(&self) -> usize {
        self.focus
    }

    /// Current shaped layout for overlay geometry and hit testing.
    #[must_use]
    pub fn layout(&self) -> &TextLayout {
        &self.layout
    }

    /// Slint line-height factor matching the payload's optional pixel line height.
    #[must_use]
    pub const fn line_height_factor(&self) -> f32 {
        self.line_height_factor
    }

    /// Horizontal alignment of the edited text box.
    #[must_use]
    pub const fn align(&self) -> GraphTextAlign {
        self.align
    }

    /// Vertical alignment of the edited text box.
    #[must_use]
    pub const fn vertical_align(&self) -> VerticalAlign {
        self.vertical_align
    }

    /// Node dimensions used for alignment offsets.
    #[must_use]
    pub const fn box_size(&self) -> (f32, f32) {
        (self.width, self.height)
    }

    /// Content offset applied by the renderer for alignment.
    #[must_use]
    pub fn content_offset(&self) -> (f32, f32) {
        let x_offset = if self.max_width.is_none() {
            match self.align {
                GraphTextAlign::Center => (self.width - self.layout.width) * 0.5,
                GraphTextAlign::Right => self.width - self.layout.width,
                GraphTextAlign::Left | GraphTextAlign::Justified => 0.0,
            }
        } else {
            0.0
        };
        let y_offset = match self.vertical_align {
            VerticalAlign::Top => 0.0,
            VerticalAlign::Center => (self.height - self.layout.height) * 0.5,
            VerticalAlign::Bottom => self.height - self.layout.height,
        };
        (x_offset, y_offset)
    }

    /// Normalized selected byte range.
    #[must_use]
    pub fn selection_range(&self) -> Range<usize> {
        if self.anchor <= self.focus {
            self.anchor..self.focus
        } else {
            self.focus..self.anchor
        }
    }

    /// Selects the word at a point in node-local coordinates.
    #[must_use]
    pub fn word_range_at(&self, x: f32, y: f32) -> Option<Range<usize>> {
        let layout_x = x - self.content_offset().0;
        let layout_y = y - self.content_offset().1;
        if let Some(hit) = self.layout.word_hit_test(layout_x, layout_y) {
            return Some(hit.range);
        }
        self.layout
            .hit_test(layout_x, layout_y)
            .map(|hit| self.layout.word_boundaries(hit.byte_index))
    }

    /// Places a caret at a point in node-local coordinates.
    #[must_use]
    pub fn caret_at(&self, x: f32, y: f32) -> Option<usize> {
        let (offset_x, offset_y) = self.content_offset();
        self.layout
            .hit_test(x - offset_x, y - offset_y)
            .map(|hit| self.clamp_index(hit.byte_index))
    }

    /// Selects the word at a point; returns whether the selection changed.
    pub fn select_word_at(&mut self, x: f32, y: f32) -> bool {
        let range = self.word_range_at(x, y).unwrap_or(0..self.text.len());
        self.set_selection(range.start, range.end)
    }

    /// Updates selection with clamped byte offsets; returns whether it changed.
    pub fn set_selection(&mut self, anchor: usize, focus: usize) -> bool {
        let anchor = self.clamp_index(anchor);
        let focus = self.clamp_index(focus);
        if self.anchor == anchor && self.focus == focus {
            return false;
        }
        self.anchor = anchor;
        self.focus = focus;
        true
    }

    /// Replaces the whole text from the native editor callback and moves the caret to the edit.
    pub fn apply_edited_text(&mut self, next: &str) -> Result<bool, TextError> {
        if next == self.text {
            return Ok(false);
        }
        let old = self.text.clone();
        let prefix = common_prefix(&old, next);
        let suffix = common_suffix(&old, next, prefix);
        let caret = next.len().saturating_sub(suffix);
        self.text = next.to_owned();
        self.relayout()?;
        self.anchor = caret;
        self.focus = caret;
        Ok(true)
    }

    /// Replaces the current selection with typed or composed text.
    pub fn insert_text(&mut self, insert: &str) -> Result<(), TextError> {
        let range = self.selection_range();
        let mut next =
            String::with_capacity(self.text.len() - range.len().saturating_sub(insert.len()));
        next.push_str(&self.text[..range.start]);
        next.push_str(insert);
        next.push_str(&self.text[range.end..]);
        self.text = next;
        self.relayout()?;
        let caret = range.start + insert.len();
        self.anchor = caret;
        self.focus = caret;
        Ok(())
    }

    /// Deletes the selection or the unit before the caret.
    pub fn delete_backward(&mut self, word: bool) -> Result<bool, TextError> {
        let range = self.selection_range();
        if !range.is_empty() {
            return self.delete_range(range);
        }
        if self.focus == 0 {
            return Ok(false);
        }
        let start = if word {
            self.previous_word_start(self.focus)
        } else {
            self.previous_boundary(self.focus)
        };
        self.delete_range(start..self.focus)
    }

    /// Deletes the selection or the unit after the caret.
    pub fn delete_forward(&mut self, word: bool) -> Result<bool, TextError> {
        let range = self.selection_range();
        if !range.is_empty() {
            return self.delete_range(range);
        }
        if self.focus >= self.text.len() {
            return Ok(false);
        }
        let end = if word {
            let next = self.next_boundary(self.focus);
            if next < self.text.len() {
                self.layout.word_boundaries(next).end
            } else {
                next
            }
        } else {
            self.next_boundary(self.focus)
        };
        self.delete_range(self.focus..end)
    }

    /// Selects the whole text.
    pub fn select_all(&mut self) -> bool {
        self.set_selection(0, self.text.len())
    }

    /// Moves the caret or extends the selection.
    pub fn move_caret(&mut self, command: InlineCaretMove, extend: bool, word: bool) -> bool {
        let range = self.selection_range();
        let collapsed_target = if extend {
            None
        } else if !range.is_empty() {
            match command {
                InlineCaretMove::Left | InlineCaretMove::LineStart => Some(range.start),
                InlineCaretMove::Right | InlineCaretMove::LineEnd => Some(range.end),
                InlineCaretMove::Up
                | InlineCaretMove::Down
                | InlineCaretMove::DocumentStart
                | InlineCaretMove::DocumentEnd => None,
            }
        } else {
            None
        };
        let target = if let Some(target) = collapsed_target {
            target
        } else {
            self.caret_target(command, word)
        };
        if extend {
            self.set_selection(self.anchor, target)
        } else {
            self.set_selection(target, target)
        }
    }

    /// Selection rectangles in node-local layout coordinates.
    #[must_use]
    pub fn selection_rects(&self) -> Vec<SelectionRect> {
        let range = self.selection_range();
        self.layout.selection_rects(range.start, range.end)
    }

    /// Caret geometry for the current focus.
    #[must_use]
    pub fn caret(&self) -> Option<CaretPosition> {
        self.layout.caret_position(self.focus)
    }

    fn caret_target(&self, command: InlineCaretMove, word: bool) -> usize {
        match command {
            InlineCaretMove::Left => {
                if word {
                    self.previous_word_start(self.focus)
                } else {
                    self.previous_boundary(self.focus)
                }
            }
            InlineCaretMove::Right => {
                if word {
                    self.layout
                        .word_boundaries(self.focus)
                        .end
                        .max(self.next_boundary(self.focus))
                } else {
                    self.next_boundary(self.focus)
                }
            }
            InlineCaretMove::Up | InlineCaretMove::Down => {
                let Some(caret) = self.layout.caret_position(self.focus) else {
                    return self.focus;
                };
                let target_y = match command {
                    InlineCaretMove::Up => caret.y - 1.0,
                    _ => caret.y + caret.height + 1.0,
                };
                self.layout
                    .hit_test(caret.x, target_y)
                    .map_or(self.focus, |hit| self.clamp_index(hit.byte_index))
            }
            InlineCaretMove::LineStart => {
                if word {
                    return 0;
                }
                self.current_line_range().map_or(0, |range| range.start)
            }
            InlineCaretMove::LineEnd => {
                if word {
                    return self.text.len();
                }
                self.current_line_range()
                    .map_or(self.text.len(), |range| range.end)
            }
            InlineCaretMove::DocumentStart => 0,
            InlineCaretMove::DocumentEnd => self.text.len(),
        }
    }

    fn current_line_range(&self) -> Option<Range<usize>> {
        let caret = self.layout.caret_position(self.focus)?;
        self.layout
            .lines()
            .get(caret.line)
            .map(|line| line.range.clone())
    }

    fn previous_word_start(&self, index: usize) -> usize {
        if index == 0 {
            return 0;
        }
        let boundary = self.previous_boundary(index);
        let word = self.layout.word_boundaries(boundary);
        if word.start == boundary && word.start > 0 {
            self.layout
                .word_boundaries(self.previous_boundary(word.start))
                .start
        } else {
            word.start
        }
    }

    fn previous_boundary(&self, index: usize) -> usize {
        let mut index = self.clamp_index(index);
        if index == 0 {
            return 0;
        }
        index -= 1;
        while index > 0 && !self.text.is_char_boundary(index) {
            index -= 1;
        }
        index
    }

    fn next_boundary(&self, index: usize) -> usize {
        let mut index = self.clamp_index(index);
        if index >= self.text.len() {
            return self.text.len();
        }
        index += 1;
        while index < self.text.len() && !self.text.is_char_boundary(index) {
            index += 1;
        }
        index
    }

    fn clamp_index(&self, index: usize) -> usize {
        let mut index = index.min(self.text.len());
        while index > 0 && !self.text.is_char_boundary(index) {
            index -= 1;
        }
        index
    }

    fn delete_range(&mut self, range: Range<usize>) -> Result<bool, TextError> {
        if range.is_empty() {
            return Ok(false);
        }
        let mut next = String::with_capacity(self.text.len() - range.len());
        next.push_str(&self.text[..range.start]);
        next.push_str(&self.text[range.end..]);
        self.text = next;
        self.relayout()?;
        self.anchor = range.start;
        self.focus = range.start;
        Ok(true)
    }

    fn relayout(&mut self) -> Result<(), TextError> {
        self.layout = self
            .engine
            .layout(&self.text, &self.style, self.max_width)?;
        Ok(())
    }
}

fn style_for_payload(payload: &TextPayload) -> TextStyle {
    let align = match payload.align {
        GraphTextAlign::Left => TextStyleAlign::Left,
        GraphTextAlign::Center => TextStyleAlign::Center,
        GraphTextAlign::Right => TextStyleAlign::Right,
        GraphTextAlign::Justified => TextStyleAlign::Justify,
    };
    let family = payload.font_family.trim();
    let mut style = TextStyle::default()
        .with_family(if family.is_empty() { "Inter" } else { family })
        .with_size(payload.font_size)
        .with_weight(payload.font_weight.clamp(1, 1000))
        .with_italic(payload.italic)
        .with_letter_spacing(payload.letter_spacing)
        .with_align(align);
    style.line_height = match payload.line_height {
        Some(px) if px.is_finite() && px > 0.0 => LineHeight::Pixels(px),
        _ => LineHeight::Normal,
    };
    style.word_break = match payload.wrap {
        TextWrap::Character => WordBreak::BreakAll,
        TextWrap::Word | TextWrap::NoWrap => WordBreak::Normal,
    };
    style
}

fn max_width_for(payload: &TextPayload, width: f32) -> Option<f32> {
    match (payload.wrap, payload.auto_resize) {
        (TextWrap::NoWrap, _) | (_, TextAutoResize::WidthAndHeight) => None,
        _ => Some(width.max(0.0)),
    }
}

fn compute_line_height_factor(
    engine: &mut TextEngine,
    text: &str,
    style: &TextStyle,
    max_width: Option<f32>,
    layout: &TextLayout,
    payload: &TextPayload,
) -> f32 {
    let Some(pixels) = payload
        .line_height
        .filter(|value| value.is_finite() && *value > 0.0)
    else {
        return 1.0;
    };
    let mut normal_style = style.clone();
    normal_style.line_height = LineHeight::Normal;
    let natural = engine
        .layout(text, &normal_style, max_width)
        .ok()
        .and_then(|normal| normal.lines().first().map(|line| line.line_height))
        .or_else(|| layout.lines().first().map(|line| line.line_height))
        .filter(|height| height.is_finite() && *height > 0.0)
        .unwrap_or(payload.font_size.max(1.0) * 1.2);
    let factor = pixels / natural;
    if factor.is_finite() {
        factor.clamp(0.1, 10.0)
    } else {
        payload.font_size.max(1.0) / natural
    }
}

fn common_prefix(old: &str, next: &str) -> usize {
    let mut prefix = old
        .as_bytes()
        .iter()
        .zip(next.as_bytes())
        .take_while(|(left, right)| left == right)
        .count();
    while prefix > 0 && (!old.is_char_boundary(prefix) || !next.is_char_boundary(prefix)) {
        prefix -= 1;
    }
    prefix
}

fn common_suffix(old: &str, next: &str, prefix: usize) -> usize {
    let max_suffix = old.len().min(next.len()).saturating_sub(prefix);
    let mut suffix = old
        .as_bytes()
        .iter()
        .rev()
        .zip(next.as_bytes().iter().rev())
        .take(max_suffix)
        .take_while(|(left, right)| left == right)
        .count();
    while suffix > 0
        && (!old.is_char_boundary(old.len() - suffix)
            || !next.is_char_boundary(next.len() - suffix))
    {
        suffix -= 1;
    }
    suffix
}

/// Inverse-rotates a world point into a node's local coordinate space.
#[must_use]
pub fn world_to_node_local(transform: open_pencil_graph::Transform, point: Point) -> Point {
    let center = Point::new(
        transform.x + transform.width * 0.5,
        transform.y + transform.height * 0.5,
    );
    let dx = point.x - center.x;
    let dy = point.y - center.y;
    let radians = (-transform.rotation).to_radians();
    let (sin, cos) = radians.sin_cos();
    Point::new(
        transform.width * 0.5 + dx * cos - dy * sin,
        transform.height * 0.5 + dx * sin + dy * cos,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_pencil_graph::Transform;
    use open_pencil_text::TextEngine;

    const INTER: &[u8] = include_bytes!("../../../packages/core/assets/Inter-SemiBold.ttf");

    fn test_engine() -> TextEngine {
        let mut engine = TextEngine::new_without_system_fonts();
        let _families = engine.register_font_bytes(INTER, None).unwrap();
        engine
    }

    fn session(text: &str) -> InlineTextSession {
        let mut engine = test_engine();
        let family = engine.family_names().into_iter().next().unwrap();
        let mut payload = TextPayload::with_content(text);
        payload.font_family = family.into();
        payload.font_size = 20.0;
        InlineTextSession::new(engine, NodeId::new(1, 0), &payload, 400.0, 100.0).unwrap()
    }

    #[test]
    fn word_hit_test_selects_unicode_word_and_selection_rects_follow_range() {
        let mut state = session("Привет, мир!");
        let caret = state.layout().caret_position(4).unwrap();
        let start = state.layout().caret_position(0).unwrap();
        let mid = (start.x + caret.x) * 0.5;
        assert!(state.select_word_at(mid, caret.baseline));
        assert_eq!(state.selection_range(), 0..12);
        let rects = state.selection_rects();
        assert_eq!(rects.len(), 1);
        assert!(rects[0].width > 0.0);
        let word_start = state.layout().caret_position(14).unwrap();
        let word_end = state.layout().caret_position(17).unwrap();
        assert!(state.select_word_at((word_start.x + word_end.x) * 0.5, word_start.baseline));
        assert_eq!(state.selection_range(), 14..20);
    }

    #[test]
    fn editing_operations_respect_selection_and_unicode_boundaries() {
        let mut state = session("one two");
        assert!(state.set_selection(0, 3));
        state.insert_text("1").unwrap();
        assert_eq!(state.text(), "1 two");
        assert_eq!(state.selection_range(), 1..1);
        assert!(state.move_caret(InlineCaretMove::DocumentEnd, false, true));
        assert_eq!(state.focus(), 5);
        assert!(state.move_caret(InlineCaretMove::Left, true, true));
        assert_eq!(state.selection_range(), 2..5);
        assert!(state.delete_backward(false).unwrap());
        assert_eq!(state.text(), "1 ");
        assert_eq!(state.focus(), 2);
        assert!(!state.delete_forward(false).unwrap());
        assert_eq!(state.text(), "1 ");
        assert!(state.set_selection(0, 0));
        assert!(!state.delete_backward(false).unwrap());
        state.insert_text("Я").unwrap();
        assert_eq!(state.text(), "Я1 ");
        assert!(state.move_caret(InlineCaretMove::Right, false, false));
        assert_eq!(state.focus(), "Я1".len());
    }

    #[test]
    fn edited_text_diff_tracks_ime_commit_and_caret() {
        let mut state = session("hello");
        assert!(!state.apply_edited_text("hello").unwrap());
        assert!(state.apply_edited_text("hello!").unwrap());
        assert_eq!(state.focus(), 6);
        assert!(state.apply_edited_text("hello? world").unwrap());
        assert_eq!(state.text(), "hello? world");
        assert_eq!(state.focus(), "hello? world".len());
        assert!(state.set_selection(0, 5));
        assert!(state.apply_edited_text("hi? world").unwrap());
        assert_eq!(state.selection_range(), 2..2);
    }

    #[test]
    fn movement_home_end_lines_word_jump_and_select_all() {
        let mut state = session("alpha beta\ngamma delta");
        assert!(state.set_selection(0, 0));
        assert!(state.move_caret(InlineCaretMove::Right, false, true));
        assert_eq!(state.focus(), 5);
        assert!(state.move_caret(InlineCaretMove::Right, true, true));
        assert_eq!(state.focus(), 6);
        assert!(state.move_caret(InlineCaretMove::Right, true, true));
        assert_eq!(state.selection_range(), 5..10);
        assert!(state.move_caret(InlineCaretMove::LineStart, false, false));
        assert_eq!(state.focus(), 5);
        assert!(state.move_caret(InlineCaretMove::LineStart, false, false));
        assert_eq!(state.focus(), 0);
        assert!(state.move_caret(InlineCaretMove::LineEnd, false, false));
        assert_eq!(state.focus(), 11);
        assert!(state.move_caret(InlineCaretMove::DocumentStart, false, false));
        assert_eq!(state.focus(), 0);
        assert!(state.move_caret(InlineCaretMove::Down, false, false));
        assert!(state.focus() > 0);
        assert!(state.move_caret(InlineCaretMove::DocumentEnd, false, false));
        assert_eq!(state.focus(), state.text().len());
        assert!(state.select_all());
        assert_eq!(state.selection_range(), 0..state.text().len());
    }

    #[test]
    fn alignment_offsets_match_renderer_rules() {
        let mut state = session("Hi");
        assert!((state.line_height_factor() - 1.0).abs() < 0.001);
        let (_, y_top) = state.content_offset();
        assert!(y_top.abs() < 0.001);
        let mut engine = test_engine();
        let family = engine.family_names().into_iter().next().unwrap();
        let mut payload = TextPayload::with_content("Hi");
        payload.font_family = family.into();
        payload.font_size = 20.0;
        payload.align = GraphTextAlign::Center;
        payload.vertical_align = VerticalAlign::Center;
        payload.line_height = Some(40.0);
        payload.wrap = TextWrap::NoWrap;
        state = InlineTextSession::new(engine, NodeId::new(1, 0), &payload, 200.0, 100.0).unwrap();
        let (x, y) = state.content_offset();
        assert!(x > 0.0);
        assert!((y - 50.0 + state.layout().height * 0.5).abs() < 0.01);
        assert!(state.line_height_factor() > 1.0);
    }

    #[test]
    fn world_to_node_local_rotates_around_center() {
        let transform = Transform::new(100.0, 50.0, 40.0, 20.0).with_rotation(90.0);
        let local = world_to_node_local(transform, Point::new(120.0, 60.0));
        assert!((local.x - 20.0).abs() < 0.01, "local {local:?}");
        assert!((local.y - 10.0).abs() < 0.01, "local {local:?}");
        let rotated = world_to_node_local(transform, Point::new(120.0, 70.0));
        assert!((rotated.x - 30.0).abs() < 0.01, "rotated {rotated:?}");
        assert!((rotated.y - 10.0).abs() < 0.01, "rotated {rotated:?}");
    }
}
