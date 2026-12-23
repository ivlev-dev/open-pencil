//! Display-string transformation and source offset mapping for rich text layout.

use std::ops::Range;

use crate::rich::{LetterCase, RichTextOptions};

pub(crate) struct DisplayText {
    pub text: String,
    boundaries: Vec<usize>,
    source_to_display: Vec<usize>,
    object_positions: Vec<usize>,
    object_ranges: Vec<Range<usize>>,
}

impl DisplayText {
    pub fn build(source: &str, options: &RichTextOptions) -> Self {
        let mut runs: Vec<_> = options.runs.iter().collect();
        runs.sort_by_key(|run| run.range.start);
        let mut objects: Vec<(usize, usize)> = options
            .inline_objects
            .iter()
            .enumerate()
            .map(|(index, object)| (object.offset, index))
            .collect();
        objects.sort_by_key(|(offset, _)| *offset);

        let mut builder = Builder {
            text: String::with_capacity(source.len() + objects.len() * 3),
            boundaries: vec![0],
            source_to_display: vec![0; source.len() + 1],
            object_positions: vec![0; options.inline_objects.len()],
            object_ranges: vec![0..0; options.inline_objects.len()],
        };
        let mut object_cursor = 0usize;
        let mut run_cursor = 0usize;
        let mut title_word_start = true;
        for (position, character) in source.char_indices() {
            if let Some(slot) = builder.source_to_display.get_mut(position) {
                *slot = builder.text.len();
            }
            while run_cursor < runs.len() && runs[run_cursor].range.end <= position {
                run_cursor += 1;
            }
            while object_cursor < objects.len() && objects[object_cursor].0 == position {
                let (offset, index) = objects[object_cursor];
                if character == '\u{FFFC}' {
                    builder.record_object(index, offset, offset + character.len_utf8());
                } else {
                    let start = builder.text.len();
                    builder.append("\u{FFFC}", offset, offset);
                    builder.object_positions[index] = start;
                    builder.object_ranges[index] = offset..offset;
                }
                object_cursor += 1;
            }
            let case = runs
                .get(run_cursor)
                .filter(|run| run.range.start <= position && position < run.range.end)
                .map_or(LetterCase::None, |run| run.letter_case);
            let transformed = transform_character(character, case, &mut title_word_start);
            builder.append(&transformed, position, position + character.len_utf8());
        }
        if let Some(slot) = builder.source_to_display.get_mut(source.len()) {
            *slot = builder.text.len();
        }
        while object_cursor < objects.len() {
            let (offset, index) = objects[object_cursor];
            let start = builder.text.len();
            builder.append("\u{FFFC}", offset, offset);
            builder.object_positions[index] = start;
            builder.object_ranges[index] = offset..offset;
            object_cursor += 1;
        }
        debug_assert_eq!(builder.boundaries.len(), builder.text.len() + 1);
        Self {
            text: builder.text,
            boundaries: builder.boundaries,
            source_to_display: builder.source_to_display,
            object_positions: builder.object_positions,
            object_ranges: builder.object_ranges,
        }
    }

    pub fn to_source(&self, display_index: usize) -> usize {
        let index = display_index.min(self.boundaries.len().saturating_sub(1));
        self.boundaries.get(index).copied().unwrap_or(0)
    }

    pub fn source_range(&self, range: Range<usize>) -> Range<usize> {
        self.to_source(range.start)..self.to_source(range.end)
    }

    pub fn source_to_display(&self, source_index: usize) -> Option<usize> {
        self.source_to_display.get(source_index).copied()
    }

    pub fn object_position(&self, index: usize) -> Option<usize> {
        self.object_positions.get(index).copied()
    }

    pub fn object_range(&self, index: usize) -> Option<&Range<usize>> {
        self.object_ranges.get(index)
    }

    pub fn object_at_display_start(&self, display_index: usize) -> Option<usize> {
        self.object_positions
            .iter()
            .position(|position| *position == display_index)
    }
}

struct Builder {
    text: String,
    boundaries: Vec<usize>,
    source_to_display: Vec<usize>,
    object_positions: Vec<usize>,
    object_ranges: Vec<Range<usize>>,
}

impl Builder {
    fn record_object(&mut self, index: usize, start: usize, end: usize) {
        self.object_positions[index] = self.text.len();
        self.object_ranges[index] = start..end;
    }

    fn append(&mut self, output: &str, source_start: usize, source_end: usize) {
        if output.is_empty() {
            return;
        }
        self.text.push_str(output);
        let bytes = output.len();
        if bytes == 1 {
            self.boundaries.push(source_end);
        } else {
            for offset in 0..bytes {
                if offset + 1 == bytes {
                    self.boundaries.push(source_end);
                } else {
                    self.boundaries.push(source_start);
                }
            }
        }
    }
}

fn transform_character(character: char, case: LetterCase, title_word_start: &mut bool) -> String {
    match case {
        LetterCase::None => character.to_string(),
        LetterCase::Uppercase => character.to_uppercase().collect(),
        LetterCase::Lowercase => character.to_lowercase().collect(),
        LetterCase::Title => {
            if character.is_alphabetic() {
                if *title_word_start {
                    *title_word_start = false;
                    character.to_uppercase().collect()
                } else {
                    character.to_lowercase().collect()
                }
            } else {
                if character.is_whitespace() {
                    *title_word_start = true;
                }
                character.to_string()
            }
        }
    }
}
