use std::sync::Arc;

use super::*;

const INTER: &[u8] = include_bytes!("../../../packages/core/assets/Inter-SemiBold.ttf");
const INTER_VARIABLE: &[u8] =
    include_bytes!("../../../tests/fixtures/fonts/InterVariable-Latin.ttf");
const NOTO_ARABIC: &[u8] =
    include_bytes!("../../../packages/core/assets/NotoNaskhArabic-Regular.ttf");
const EMOJI_METRICS: &[u8] =
    include_bytes!("../../../packages/core/assets/OpenPencilEmojiMetrics-Regular.ttf");
const CJK_TEST: &[u8] = include_bytes!("../../../tests/fixtures/fonts/NotoSansCJK-Test.otf");

fn inter_engine() -> (TextEngine, String) {
    let mut engine = TextEngine::new_without_system_fonts();
    let families = engine
        .register_font_bytes(INTER, None)
        .expect("Inter-SemiBold.ttf registers");
    let name = families
        .iter()
        .find(|family| !family.name.is_empty())
        .map(|family| family.name.clone())
        .expect("a registered family has a name");
    (engine, name)
}

#[test]
fn measures_text_and_scales_with_font_size() {
    let (mut engine, family) = inter_engine();
    let style16 = TextStyle::default()
        .with_family(family.clone())
        .with_size(16.0);
    let style32 = style16.clone().with_size(32.0);

    let small = engine.layout("Hello, OpenPencil!", &style16, None).unwrap();
    let large = engine.layout("Hello, OpenPencil!", &style32, None).unwrap();

    assert!(small.width > 0.0);
    assert!(small.height > 0.0);
    assert!(small.first_baseline.is_some());
    assert_eq!(small.line_count(), 1);
    assert!(large.width > small.width);
    let ratio = large.width / small.width;
    assert!((ratio - 2.0).abs() < 0.05, "unexpected width ratio {ratio}");

    let metrics = engine
        .measure("Hello, OpenPencil!", &style16, None)
        .unwrap();
    assert_eq!(metrics.width, small.width);
    assert_eq!(metrics.height, small.height);
    assert_eq!(metrics.line_count, 1);

    let glyph_runs: Vec<&GlyphRun> = small.glyph_runs().collect();
    assert!(!glyph_runs.is_empty());
    assert!(glyph_runs.iter().any(|run| !run.glyphs.is_empty()));
    assert!(!glyph_runs[0].font.bytes().is_empty());
}

#[test]
fn wraps_lines_at_max_width() {
    let (mut engine, family) = inter_engine();
    let style = TextStyle::default().with_family(family).with_size(16.0);
    let text = "The quick brown fox jumps over the lazy dog repeatedly and carefully.";
    let unbounded = engine.layout(text, &style, None).unwrap();
    let wrapped = engine.layout(text, &style, Some(80.0)).unwrap();

    assert_eq!(unbounded.line_count(), 1);
    assert!(wrapped.line_count() > 1);
    assert!(wrapped.height > unbounded.height * 1.5);
    let from_style = engine
        .layout(text, &style.clone().with_max_width(Some(80.0)), None)
        .unwrap();
    assert_eq!(from_style.line_count(), wrapped.line_count());
    assert_eq!(from_style.width, wrapped.width);
    for line in wrapped.lines() {
        assert!(
            line.width <= 80.5,
            "line is wider than the available width: {}",
            line.width
        );
        assert!(line.height > 0.0);
        assert!(line.baseline > line.y);
    }
    let mut covered = 0usize;
    for line in wrapped.lines() {
        covered += line.range.end.saturating_sub(line.range.start);
    }
    assert_eq!(covered, text.len());
}

#[test]
fn letter_spacing_changes_width() {
    let (mut engine, family) = inter_engine();
    let style = TextStyle::default().with_family(family).with_size(32.0);
    let spaced = style.clone().with_letter_spacing(5.0);
    let plain = engine.layout("AVAVA", &style, None).unwrap();
    let wide = engine.layout("AVAVA", &spaced, None).unwrap();

    assert!(
        wide.width > plain.width + 15.0,
        "{} vs {}",
        wide.width,
        plain.width
    );
}

#[test]
fn empty_text_layout_is_safe() {
    let (mut engine, family) = inter_engine();
    let style = TextStyle::default().with_family(family);
    let layout = engine.layout("", &style, Some(100.0)).unwrap();

    assert_eq!(layout.width, 0.0);
    assert!(layout.height >= 0.0);
    assert_eq!(layout.text(), "");
    assert!(layout.line_count() <= 1);
    assert_eq!(layout.glyph_runs().count(), 0);
    // Hit-testing an empty layout may return the start position or nothing, but must not panic.
    let _ = layout.hit_test(10.0, 10.0);
    let _ = layout.caret_position(0);
}

#[test]
fn wraps_long_word() {
    let (mut engine, family) = inter_engine();
    let style = TextStyle::default().with_family(family).with_size(16.0);
    let word = "Supercalifragilisticexpialidocious";
    let layout = engine.layout(word, &style, Some(60.0)).unwrap();

    assert!(layout.line_count() > 1);
    for line in layout.lines() {
        assert!(
            line.width <= 60.5,
            "long word line exceeds width: {}",
            line.width
        );
    }
}

#[test]
fn shapes_cyrillic_text() {
    let (mut engine, family) = inter_engine();
    let style = TextStyle::default().with_family(family).with_size(20.0);
    let text = "Привет, мир! Проверка кириллицы.";
    let layout = engine.layout(text, &style, Some(120.0)).unwrap();

    assert!(!layout.is_rtl);
    assert!(layout.width > 0.0);
    assert!(layout.line_count() > 1);
    assert!(
        layout
            .glyph_runs()
            .flat_map(|run| run.glyphs.iter())
            .all(|glyph| glyph.glyph_id != 0)
    );
}

#[test]
fn aligns_lines_within_available_width() {
    let (mut engine, family) = inter_engine();
    let base = TextStyle::default().with_family(family).with_size(16.0);
    let left = engine
        .layout("Hi", &base.clone().with_align(TextAlign::Left), Some(200.0))
        .unwrap();
    let center = engine
        .layout(
            "Hi",
            &base.clone().with_align(TextAlign::Center),
            Some(200.0),
        )
        .unwrap();
    let right = engine
        .layout(
            "Hi",
            &base.clone().with_align(TextAlign::Right),
            Some(200.0),
        )
        .unwrap();

    let left_x = left.lines()[0].x;
    let center_x = center.lines()[0].x;
    let right_x = right.lines()[0].x;
    assert!(center_x > left_x + 50.0, "{left_x} {center_x}");
    assert!(right_x > center_x + 50.0, "{center_x} {right_x}");
    assert!((right_x - (left_x + 200.0 - right.width)).abs() < 1.0);
}

#[test]
fn respects_line_height_modes() {
    let (mut engine, family) = inter_engine();
    let style = TextStyle::default()
        .with_family(family)
        .with_size(20.0)
        .with_line_height(LineHeight::Pixels(40.0));
    let layout = engine.layout("first\nsecond", &style, None).unwrap();
    assert_eq!(layout.line_count(), 2);
    assert!(
        (layout.height - 80.0).abs() < 0.5,
        "height {}",
        layout.height
    );

    let multiple = style
        .clone()
        .with_size(10.0)
        .with_line_height(LineHeight::Multiple(3.0));
    let layout = engine.layout("first\nsecond", &multiple, None).unwrap();
    assert_eq!(layout.line_count(), 2);
    assert!(
        (layout.height - 60.0).abs() < 0.5,
        "height {}",
        layout.height
    );
}

#[test]
fn hit_test_and_caret_positions_round_trip() {
    let (mut engine, family) = inter_engine();
    let style = TextStyle::default().with_family(family).with_size(24.0);
    let text = "Hello world";
    let layout = engine.layout(text, &style, None).unwrap();

    let start = layout.caret_position(0).unwrap();
    let end = layout.caret_position(text.len()).unwrap();
    assert!(end.x > start.x + 50.0);
    assert_eq!(start.line, 0);
    assert_eq!(end.line, 0);
    assert!(start.y <= start.baseline);
    assert!(start.baseline <= start.y + start.height);

    let middle = layout.caret_position(5).unwrap();
    assert!(middle.x > start.x);
    let hit = layout.hit_test(middle.x, middle.baseline).unwrap();
    assert_eq!(hit.line, 0);
    assert!(text.is_char_boundary(hit.byte_index));
    assert!(
        hit.byte_index.abs_diff(5) <= 1,
        "hit byte {} for caret at 5",
        hit.byte_index
    );

    let past_end = layout.hit_test(10_000.0, 10_000.0).unwrap();
    assert_eq!(past_end.byte_index, text.len());
}

#[test]
fn registers_font_files_and_metadata_override() {
    let _ = INTER;
    let mut engine = TextEngine::new_without_system_fonts();
    let families = engine
        .register_font_bytes(
            INTER,
            Some(&FontRegistration {
                family_name: Some(String::from("Custom Inter")),
                weight: Some(700),
                italic: Some(false),
            }),
        )
        .unwrap();
    assert!(families.iter().any(|family| family.name == "Custom Inter"));
    assert!(engine.has_family("Custom Inter"));
    let style = TextStyle::default()
        .with_family("Custom Inter")
        .with_weight(700);
    let layout = engine.layout("Custom", &style, None).unwrap();
    assert!(layout.width > 0.0);

    let missing = engine.register_font_file("/definitely/missing/font.ttf", None);
    assert!(matches!(missing, Err(TextError::FontFileIo { .. })));
    assert!(matches!(
        engine.register_font_bytes([], None),
        Err(TextError::NoFontsInData)
    ));
    assert!(matches!(
        engine.register_font_bytes([0_u8; 32], None),
        Err(TextError::NoFontsInData)
    ));
}

#[test]
fn registers_font_file_from_disk() {
    let path =
        std::env::temp_dir().join(format!("open-pencil-text-{}-font.ttf", std::process::id()));
    std::fs::write(&path, INTER).unwrap();
    let mut engine = TextEngine::new_without_system_fonts();
    let families = engine.register_font_file(&path, None).unwrap();
    let empty_path =
        std::env::temp_dir().join(format!("open-pencil-text-{}-empty.ttf", std::process::id()));
    std::fs::write(&empty_path, []).unwrap();
    let empty = engine.register_font_file(&empty_path, None);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(&empty_path);
    assert!(matches!(empty, Err(TextError::NoFontsInData)));
    let family = families
        .iter()
        .find(|family| !family.name.is_empty())
        .map(|family| family.name.clone())
        .unwrap();
    let style = TextStyle::default().with_family(family);
    assert!(engine.layout("Disk font", &style, None).unwrap().width > 0.0);
}

#[test]
fn rejects_invalid_styles_and_widths() {
    let (mut engine, family) = inter_engine();
    let style = TextStyle::default().with_family(family);

    assert!(matches!(
        engine.layout("test", &style.clone().with_size(0.0), None),
        Err(TextError::InvalidStyle(_))
    ));
    assert!(matches!(
        engine.layout("test", &style.clone().with_size(f32::NAN), None),
        Err(TextError::InvalidStyle(_))
    ));
    assert!(matches!(
        engine.layout("test", &style.clone().with_weight(0), None),
        Err(TextError::InvalidStyle(_))
    ));
    assert!(matches!(
        engine.layout("test", &style.clone(), Some(-1.0)),
        Err(TextError::InvalidWidth(_))
    ));
    assert!(matches!(
        engine.layout("test", &style, Some(f32::INFINITY)),
        Err(TextError::InvalidWidth(_))
    ));
}

#[test]
fn caches_layouts_per_style_text_and_width() {
    let (mut engine, family) = inter_engine();
    let style = TextStyle::default().with_family(family).with_size(18.0);
    let first = engine.layout("Cache me", &style, Some(200.0)).unwrap();
    let second = engine.layout("Cache me", &style, Some(200.0)).unwrap();
    assert!(Arc::ptr_eq(&first, &second));
    let stats = engine.cache_stats();
    assert_eq!(stats.misses, 1);
    assert_eq!(stats.hits, 1);
    assert_eq!(stats.entries, 1);

    let other_width = engine.layout("Cache me", &style, Some(120.0)).unwrap();
    assert!(!Arc::ptr_eq(&first, &other_width));
    assert_eq!(engine.cache_stats().misses, 2);

    engine.set_cache_limits(1, 1024 * 1024);
    assert_eq!(engine.cache_stats().entries, 1);
    engine.clear_cache();
    assert_eq!(engine.cache_stats().entries, 0);
}

#[test]
fn cache_evicts_least_recently_used_layout() {
    let (mut engine, family) = inter_engine();
    let style = TextStyle::default().with_family(family).with_size(18.0);
    engine.set_cache_limits(2, 8 * 1024 * 1024);
    let alpha = engine.layout("alpha", &style, None).unwrap();
    let beta = engine.layout("beta", &style, None).unwrap();
    let alpha_hit = engine.layout("alpha", &style, None).unwrap();
    assert!(Arc::ptr_eq(&alpha, &alpha_hit));
    let gamma = engine.layout("gamma", &style, None).unwrap();
    assert_eq!(engine.cache_stats().entries, 2);
    let beta_again = engine.layout("beta", &style, None).unwrap();
    assert!(!Arc::ptr_eq(&beta, &beta_again));
    assert_eq!(engine.cache_stats().misses, 4);
    let gamma_again = engine.layout("gamma", &style, None).unwrap();
    assert!(Arc::ptr_eq(&gamma, &gamma_again));
    assert_eq!(engine.cache_stats().hits, 2);
}

#[test]
fn cache_keys_distinguish_features_variations_and_fallbacks() {
    let mut engine = TextEngine::new_without_system_fonts();
    let families = engine.register_font_bytes(INTER_VARIABLE, None).unwrap();
    let family = families[0].name.clone();
    let base = TextStyle::default().with_family(family).with_size(24.0);
    let plain = engine.layout("Hello", &base, None).unwrap();
    let plain_hit = engine.layout("Hello", &base, None).unwrap();
    assert!(Arc::ptr_eq(&plain, &plain_hit));
    let featured_style = base
        .clone()
        .with_features(vec![FontFeatureSetting::new("liga", 0).unwrap()])
        .with_variations(vec![FontVariationSetting::new("wght", 700.0).unwrap()]);
    let featured = engine.layout("Hello", &featured_style, None).unwrap();
    let featured_hit = engine.layout("Hello", &featured_style, None).unwrap();
    assert!(!Arc::ptr_eq(&plain, &featured));
    assert!(Arc::ptr_eq(&featured, &featured_hit));
    let fallback_style = base.clone().with_fallbacks(["Missing Font"]);
    let fallback = engine.layout("Hello", &fallback_style, None).unwrap();
    assert!(!Arc::ptr_eq(&plain, &fallback));
    assert_eq!(engine.cache_stats().hits, 2);
    assert_eq!(engine.cache_stats().misses, 3);
}

#[test]
fn supports_features_and_variable_axes() {
    let mut engine = TextEngine::new_without_system_fonts();
    let families = engine.register_font_bytes(INTER_VARIABLE, None).unwrap();
    let family = families
        .iter()
        .find(|family| !family.name.is_empty())
        .map(|family| family.name.clone())
        .unwrap();
    let base = TextStyle::default().with_family(family).with_size(32.0);
    let features = vec![FontFeatureSetting::new("liga", 0).unwrap()];
    let variations = vec![FontVariationSetting::new("wght", 700.0).unwrap()];
    let regular = engine.layout("Hello", &base, None).unwrap();
    let styled = engine
        .layout(
            "Hello",
            &base
                .clone()
                .with_features(features)
                .with_variations(variations),
            None,
        )
        .unwrap();

    assert!(regular.width > 0.0);
    assert!(styled.width > 0.0);
    let runs: Vec<&GlyphRun> = styled.glyph_runs().collect();
    assert!(!runs.is_empty());
    assert!(!runs[0].normalized_coords.is_empty());
    assert!(FontFeatureSetting::new("toolong", 1).is_none());
    assert!(FontVariationSetting::new("wght", f32::NAN).is_none());
}

#[test]
fn falls_back_for_arabic_and_emoji_scripts() {
    let mut engine = TextEngine::new_without_system_fonts();
    let inter = engine.register_font_bytes(INTER, None).unwrap();
    let arabic = engine.register_font_bytes(NOTO_ARABIC, None).unwrap();
    let emoji = engine.register_font_bytes(EMOJI_METRICS, None).unwrap();
    let cjk = engine.register_font_bytes(CJK_TEST, None).unwrap();
    let inter_family = inter[0].name.clone();
    let _ = (&arabic, &emoji, &cjk);
    assert!(
        engine
            .family_names()
            .iter()
            .any(|name| name == &inter_family)
    );

    engine.set_fallback_families(vec![
        arabic[0].name.clone(),
        emoji[0].name.clone(),
        cjk[0].name.clone(),
        inter_family.clone(),
    ]);
    assert_eq!(engine.fallback_families().len(), 4);

    let style = TextStyle::default()
        .with_family(inter_family)
        .with_size(24.0);
    let arabic_layout = engine.layout("مرحبا بالعالم", &style, None).unwrap();
    assert!(arabic_layout.width > 0.0);
    assert!(arabic_layout.is_rtl);
    assert!(
        arabic_layout
            .glyph_runs()
            .flat_map(|run| run.glyphs.iter())
            .any(|glyph| glyph.glyph_id != 0)
    );

    let mixed = engine.layout("Hello 😀 世界", &style, None).unwrap();
    assert!(mixed.width > 0.0);
    assert!(
        mixed
            .glyph_runs()
            .flat_map(|run| run.glyphs.iter())
            .any(|glyph| glyph.glyph_id != 0)
    );

    let generation = engine.font_generation();
    assert!(generation > 0);
}

#[test]
fn truncates_lines_at_max_lines_without_ellipsis() {
    let (mut engine, family) = inter_engine();
    let style = TextStyle::default().with_family(family).with_size(16.0);
    let text = "one two three four five six seven eight";
    let full = engine.layout(text, &style, Some(80.0)).unwrap();
    assert!(full.line_count() > 2);

    let limited = engine
        .layout(text, &style.clone().with_max_lines(Some(2)), Some(80.0))
        .unwrap();
    assert_eq!(limited.line_count(), 2);
    assert_eq!(limited.text(), text);
    assert!(limited.height < full.height);
    for line in limited.lines() {
        assert!(line.width <= 80.5, "line width {}", line.width);
    }

    let different = engine
        .layout(
            text,
            &style.clone().with_max_lines(Some(2)).with_ellipsis(true),
            Some(80.0),
        )
        .unwrap();
    assert!(!Arc::ptr_eq(&limited, &different));
}

#[test]
fn ellipsis_truncates_to_max_lines_within_width() {
    let (mut engine, family) = inter_engine();
    let style = TextStyle::default().with_family(family).with_size(16.0);
    let text = "The quick brown fox jumps over the lazy dog repeatedly and carefully.";
    let full = engine.layout(text, &style, Some(100.0)).unwrap();
    assert!(full.line_count() > 2);

    let trimmed = engine
        .layout(
            text,
            &style.clone().with_max_lines(Some(2)).with_ellipsis(true),
            Some(100.0),
        )
        .unwrap();
    assert_eq!(trimmed.line_count(), 2);
    assert!(trimmed.text().ends_with('…'));
    assert!(trimmed.text().len() < text.len());
    for line in trimmed.lines() {
        assert!(line.width <= 100.5, "line width {}", line.width);
    }
    let last = trimmed.lines().last().unwrap();
    assert_eq!(
        last.clusters.last().unwrap().range.end,
        trimmed.text().len()
    );
    assert!(
        trimmed
            .glyph_runs()
            .flat_map(|run| run.glyphs.iter())
            .any(|glyph| glyph.glyph_id != 0)
    );

    let single = engine
        .layout(
            text,
            &style.clone().with_max_lines(Some(1)).with_ellipsis(true),
            Some(60.0),
        )
        .unwrap();
    assert_eq!(single.line_count(), 1);
    assert!(single.text().ends_with('…'));
    assert!(single.lines()[0].width <= 60.5);
    assert!(!single.selection_rects(0, single.text().len()).is_empty());

    let no_ellipsis = engine
        .layout(
            text,
            &style.clone().with_max_lines(Some(1)).with_ellipsis(false),
            Some(60.0),
        )
        .unwrap();
    assert_eq!(no_ellipsis.line_count(), 1);
    assert_eq!(no_ellipsis.text(), text);
    assert!(!no_ellipsis.text().ends_with('…'));

    let explicit = "first line\nsecond line\nthird line";
    let explicit_style = style.clone().with_max_lines(Some(2)).with_ellipsis(true);
    let explicit_layout = engine.layout(explicit, &explicit_style, None).unwrap();
    assert_eq!(explicit_layout.line_count(), 2);
    assert!(explicit_layout.text().starts_with("first line\n"));
    assert!(explicit_layout.text().ends_with('…'));
    assert!(!explicit_layout.text().contains("third"));
}

#[test]
fn ellipsis_handles_empty_short_and_zero_line_layouts() {
    let (mut engine, family) = inter_engine();
    let style = TextStyle::default().with_family(family).with_size(16.0);

    let empty = engine
        .layout(
            "",
            &style.clone().with_max_lines(Some(1)).with_ellipsis(true),
            Some(40.0),
        )
        .unwrap();
    assert!(empty.line_count() <= 1);
    assert_eq!(empty.text(), "");
    assert!(empty.selection_rects(0, 0).is_empty());

    let short = engine
        .layout(
            "Hi",
            &style.clone().with_max_lines(Some(3)).with_ellipsis(true),
            Some(200.0),
        )
        .unwrap();
    assert_eq!(short.line_count(), 1);
    assert_eq!(short.text(), "Hi");

    let zero = engine
        .layout(
            "Hello world",
            &style.clone().with_max_lines(Some(0)).with_ellipsis(true),
            Some(80.0),
        )
        .unwrap();
    assert_eq!(zero.line_count(), 0);
    assert_eq!(zero.width, 0.0);
    assert_eq!(zero.height, 0.0);
    assert!(zero.first_baseline.is_none());
    assert_eq!(zero.glyph_runs().count(), 0);
    assert!(zero.hit_test(10.0, 10.0).is_none());
    assert!(zero.caret_position(0).is_none());
    assert!(zero.selection_rects(0, 5).is_empty());
    assert_eq!(zero.word_boundaries(3), 0..5);

    let zero_plain = engine
        .layout("Hello world", &style.with_max_lines(Some(0)), Some(80.0))
        .unwrap();
    assert_eq!(zero_plain.line_count(), 0);
    assert_eq!(zero_plain.height, 0.0);
}

#[test]
fn word_boundaries_and_hit_test_cover_unicode_words() {
    let (mut engine, family) = inter_engine();
    let style = TextStyle::default().with_family(family).with_size(24.0);
    let text = "Привет, мир!";
    let layout = engine.layout(text, &style, None).unwrap();

    assert_eq!(layout.word_boundaries(1), 0..12);
    assert_eq!(layout.word_boundaries(4), 0..12);
    assert_eq!(layout.word_boundaries(16), 14..20);
    assert_eq!(layout.word_boundaries(usize::MAX), 20..21);

    let start = layout.caret_position(0).unwrap();
    let middle = layout.caret_position(4).unwrap();
    let inside_x = (start.x + middle.x) * 0.5;
    let hit = layout.hit_test(inside_x, middle.baseline).unwrap();
    let word_hit = layout.word_hit_test(inside_x, middle.baseline).unwrap();
    assert_eq!(word_hit.byte_index, hit.byte_index);
    assert_eq!(word_hit.line, 0);
    assert_eq!(word_hit.caret_x, hit.caret_x);
    assert_eq!(word_hit.range, 0..12);

    let empty = engine.layout("", &style, None).unwrap();
    assert_eq!(empty.word_boundaries(10), 0..0);
}

#[test]
fn selection_rects_handle_range_direction_and_wrapping() {
    let (mut engine, family) = inter_engine();
    let style = TextStyle::default().with_family(family).with_size(20.0);
    let text = "Hello world";
    let layout = engine.layout(text, &style, None).unwrap();

    assert!(layout.selection_rects(2, 2).is_empty());
    let word = layout.selection_rects(0, 5);
    assert_eq!(word.len(), 1);
    assert_eq!(word[0].line, 0);
    assert!(word[0].width > 0.0);
    assert!(word[0].height > 0.0);
    assert_eq!(word, layout.selection_rects(5, 0));

    let all = layout.selection_rects(0, usize::MAX);
    assert_eq!(all.len(), 1);
    assert!(all[0].width > word[0].width);
    assert!(!layout.selection_rects(6, text.len()).is_empty());
    assert!(layout.selection_rects(text.len(), text.len()).is_empty());

    let wrapped_text = "The quick brown fox jumps over the lazy dog";
    let wrapped = engine.layout(wrapped_text, &style, Some(90.0)).unwrap();
    assert!(wrapped.line_count() > 1);
    let multi = wrapped.selection_rects(0, wrapped_text.len());
    assert!(multi.len() >= 2);
    assert!(multi.iter().any(|rect| rect.line > 0));
    assert!(multi.iter().all(|rect| rect.height > 0.0));
    assert!(multi.windows(2).all(|pair| pair[0].line <= pair[1].line));
    for rect in &multi {
        let line = &wrapped.lines()[rect.line];
        assert!(rect.x >= line.x - 0.5);
        assert!(rect.x + rect.width <= line.x + line.width + line.hanging_advance + 0.5);
    }

    let cyrillic = "Привет мир";
    let cyr_layout = engine.layout(cyrillic, &style, Some(60.0)).unwrap();
    assert!(!cyr_layout.selection_rects(1, 5).is_empty());
    assert_eq!(
        cyr_layout.selection_rects(1, 5),
        cyr_layout.selection_rects(0, 4)
    );
    assert!(
        cyr_layout
            .selection_rects(cyrillic.len(), usize::MAX)
            .is_empty()
    );
}

#[test]
fn selection_rects_and_word_boundaries_handle_rtl() {
    let (mut engine, family) = inter_engine();
    let arabic = engine.register_font_bytes(NOTO_ARABIC, None).unwrap();
    let arabic_name = arabic[0].name.clone();
    engine.set_fallback_families(vec![arabic_name]);
    let style = TextStyle::default().with_family(family).with_size(24.0);
    let text = "مرحبا بالعالم";
    let layout = engine.layout(text, &style, Some(200.0)).unwrap();
    assert!(layout.is_rtl);

    let full = layout.selection_rects(0, text.len());
    assert!(!full.is_empty());
    assert!(
        full.iter()
            .all(|rect| rect.line == 0 && rect.width > 0.0 && rect.height > 0.0)
    );

    assert_eq!(layout.word_boundaries(0), 0..10);
    let first_word = layout.selection_rects(0, 10);
    let second_word = layout.selection_rects(11, text.len());
    assert!(!first_word.is_empty());
    assert!(!second_word.is_empty());
    assert!(first_word[0].x > second_word[0].x);
    assert!(first_word[0].width < full[0].width);
    assert_eq!(first_word, layout.selection_rects(10, 0));
}

#[test]
fn styled_runs_mix_sizes_weights_colors_and_decorations() {
    let (mut engine, family) = inter_engine();
    let style = TextStyle::default().with_family(family).with_size(16.0);
    let text = "Hello World";
    let base = engine.layout(text, &style, None).unwrap();
    let color = TextColor::new(1.0, 0.0, 0.0, 1.0);
    let mut run = StyleRun::new(6..11)
        .with_size(32.0)
        .with_weight(700)
        .with_color(color)
        .with_decoration(TextDecoration::Underline);
    run.italic = Some(true);
    let options = RichTextOptions {
        runs: vec![run],
        ..RichTextOptions::default()
    };
    let layout = engine.layout_rich(text, &style, None, &options).unwrap();

    assert_eq!(layout.text(), text);
    assert_eq!(layout.line_count(), 1);
    assert!(layout.width > base.width);
    let runs: Vec<&GlyphRun> = layout.glyph_runs().collect();
    assert!(runs.iter().any(|run| {
        (run.font_size - 32.0).abs() < 0.01
            && run.underline
            && run.color == Some(color)
            && !run.glyphs.is_empty()
    }));
    assert!(runs.iter().any(|run| (run.font_size - 16.0).abs() < 0.01));

    let caret = layout.caret_position(8).unwrap();
    let hit = layout.hit_test(caret.x, caret.baseline).unwrap();
    assert!(hit.byte_index.abs_diff(8) <= 2);
    let selected = layout.selection_rects(6, 11);
    assert_eq!(selected.len(), 1);
    assert!(selected[0].width > 0.0);
    let word = layout.word_boundaries(7);
    assert!(word.start <= 7 && 7 <= word.end);
}

#[test]
fn run_letter_case_and_baseline_shift_change_shaped_glyphs() {
    let (mut engine, family) = inter_engine();
    let style = TextStyle::default().with_family(family).with_size(20.0);
    let text = "hello world";
    let base = engine.layout(text, &style, None).unwrap();
    let base_line_baseline = base.lines()[0].baseline;
    let base_y = base.glyph_runs().next().unwrap().glyphs[0].y - base_line_baseline;
    let base_glyph_count = base.glyph_runs().flat_map(|run| run.glyphs.iter()).count();

    let mut upper = StyleRun::new(0..5).with_letter_case(LetterCase::Uppercase);
    upper.baseline_shift = BaselineShift::Superscript;
    let options = RichTextOptions {
        runs: vec![upper],
        ..RichTextOptions::default()
    };
    let layout = engine.layout_rich(text, &style, None, &options).unwrap();
    assert_eq!(layout.text(), text);
    assert_eq!(
        layout
            .glyph_runs()
            .flat_map(|run| run.glyphs.iter())
            .count(),
        base_glyph_count
    );
    let first_y = layout.glyph_runs().next().unwrap().glyphs[0].y - layout.lines()[0].baseline;
    assert!(
        first_y < base_y - 1.0,
        "superscript glyph should shift upward: {first_y} vs {base_y}"
    );

    let mut sub = StyleRun::new(6..11);
    sub.baseline_shift = BaselineShift::Subscript;
    let options = RichTextOptions {
        runs: vec![sub],
        ..RichTextOptions::default()
    };
    let sub_layout = engine.layout_rich(text, &style, None, &options).unwrap();
    let last_run = sub_layout.glyph_runs().last().unwrap();
    let sub_y = last_run.glyphs[0].y - sub_layout.lines()[0].baseline;
    assert!(
        sub_y > base_y + 1.0,
        "subscript glyph should shift downward: {sub_y} vs {base_y}"
    );

    let title_options = RichTextOptions {
        runs: vec![StyleRun::new(0..text.len()).with_letter_case(LetterCase::Title)],
        ..RichTextOptions::default()
    };
    let title = engine
        .layout_rich(text, &style, None, &title_options)
        .unwrap();
    assert!(title.width > 0.0);
}

#[test]
fn rich_layout_validates_runs_objects_lists_and_paths() {
    let (mut engine, family) = inter_engine();
    let style = TextStyle::default().with_family(family).with_size(16.0);

    let invalid_start = 4;
    let invalid_end = 2;
    let invalid_range = RichTextOptions {
        runs: vec![StyleRun::new(invalid_start..invalid_end)],
        ..RichTextOptions::default()
    };
    assert!(matches!(
        engine.layout_rich("hello", &style, None, &invalid_range),
        Err(TextError::InvalidRuns(_))
    ));
    let out_of_bounds = RichTextOptions {
        runs: vec![StyleRun::new(0..8)],
        ..RichTextOptions::default()
    };
    assert!(matches!(
        engine.layout_rich("hello", &style, None, &out_of_bounds),
        Err(TextError::InvalidRuns(_))
    ));
    let overlapping = RichTextOptions {
        runs: vec![StyleRun::new(0..3), StyleRun::new(2..4)],
        ..RichTextOptions::default()
    };
    assert!(matches!(
        engine.layout_rich("hello", &style, None, &overlapping),
        Err(TextError::InvalidRuns(_))
    ));
    let too_many = RichTextOptions {
        runs: (0..=MAX_LAYOUT_RUNS)
            .map(|index| StyleRun::new(index..index + 1))
            .collect(),
        ..RichTextOptions::default()
    };
    let text = "a".repeat(MAX_LAYOUT_RUNS + 2);
    assert!(matches!(
        engine.layout_rich(&text, &style, None, &too_many),
        Err(TextError::InvalidRuns(_))
    ));
    let bad_object = RichTextOptions {
        inline_objects: vec![InlineObjectSpec {
            offset: 10,
            width: 10.0,
            height: 10.0,
            baseline: None,
        }],
        ..RichTextOptions::default()
    };
    assert!(matches!(
        engine.layout_rich("hello", &style, None, &bad_object),
        Err(TextError::InvalidInlineObject(_))
    ));
    let bad_list = RichTextOptions {
        list: Some(ListSpec {
            kind: ListKind::Bullet,
            indent: -1.0,
            start: 1,
        }),
        ..RichTextOptions::default()
    };
    assert!(matches!(
        engine.layout_rich("hello", &style, None, &bad_list),
        Err(TextError::InvalidList(_))
    ));
    let bad_path = RichTextOptions {
        on_path: Some(TextPathSpec {
            segments: vec![TextPathSegment::Linear {
                from: PathPoint::new(f32::NAN, 0.0),
                to: PathPoint::new(10.0, 0.0),
            }],
            start_offset: 0.0,
        }),
        ..RichTextOptions::default()
    };
    assert!(matches!(
        engine.layout_rich("hello", &style, None, &bad_path),
        Err(TextError::InvalidPath(_))
    ));
}

#[test]
fn inline_objects_affect_width_wrap_hit_testing_and_selection() {
    let (mut engine, family) = inter_engine();
    let style = TextStyle::default().with_family(family).with_size(16.0);
    let text = "ab cd";
    let base = engine.layout(text, &style, None).unwrap();
    let options = RichTextOptions {
        inline_objects: vec![InlineObjectSpec {
            offset: 2,
            width: 40.0,
            height: 20.0,
            baseline: Some(16.0),
        }],
        ..RichTextOptions::default()
    };
    let layout = engine.layout_rich(text, &style, None, &options).unwrap();
    assert_eq!(layout.text(), text);
    assert!(layout.width > base.width + 30.0);
    let objects: Vec<_> = layout.inline_objects().collect();
    assert_eq!(objects.len(), 1);
    let object = *objects[0];
    assert_eq!(object.offset, 2);
    assert_eq!(object.end, 2);
    assert!((object.width - 40.0).abs() < 0.01);
    assert!((object.height - 20.0).abs() < 0.01);
    assert!(object.x > 0.0);

    let wrapped = engine
        .layout_rich(text, &style, Some(60.0), &options)
        .unwrap();
    assert!(wrapped.line_count() > 1);
    for line in wrapped.lines() {
        assert!(line.width <= 60.5, "line width {}", line.width);
    }

    let hit = layout
        .hit_test(
            object.x + object.width * 0.25,
            object.y + object.height * 0.5,
        )
        .unwrap();
    assert_eq!(hit.byte_index, 2);
    let caret = layout.caret_position(2).unwrap();
    assert!(caret.x <= object.x + 0.5);

    let rects = layout.selection_rects(0, text.len());
    assert!(rects.iter().any(|rect| {
        rect.x <= object.x + 0.5 && rect.x + rect.width >= object.x + object.width - 0.5
    }));

    let explicit = "a\u{FFFC}b";
    let explicit_options = RichTextOptions {
        inline_objects: vec![InlineObjectSpec {
            offset: 1,
            width: 24.0,
            height: 18.0,
            baseline: None,
        }],
        ..RichTextOptions::default()
    };
    let explicit_layout = engine
        .layout_rich(explicit, &style, None, &explicit_options)
        .unwrap();
    let explicit_object = *explicit_layout.inline_objects().next().unwrap();
    assert_eq!(explicit_object.offset, 1);
    assert_eq!(explicit_object.end, 4);
    assert!(!explicit_layout.selection_rects(1, 4).is_empty());
}

#[test]
fn lists_add_markers_indent_and_respect_wrapping() {
    let (mut engine, family) = inter_engine();
    let style = TextStyle::default().with_family(family).with_size(16.0);
    let text = "one two three four five six seven";
    let plain = engine.layout(text, &style, Some(120.0)).unwrap();
    let options = RichTextOptions {
        list: Some(ListSpec {
            kind: ListKind::Bullet,
            indent: 20.0,
            start: 1,
        }),
        ..RichTextOptions::default()
    };
    let bullet = engine
        .layout_rich(text, &style, Some(120.0), &options)
        .unwrap();
    assert!(bullet.line_count() >= plain.line_count());
    assert!(bullet.line_count() > 1);
    for line in bullet.lines() {
        assert!(line.width <= 120.5, "line width {}", line.width);
        assert!(line.x >= 20.0 - 0.01, "line x {}", line.x);
    }
    let marker_runs = bullet
        .glyph_runs()
        .filter(|run| run.range.is_empty())
        .count();
    assert_eq!(marker_runs, 1);
    assert!(bullet.width > plain.width);

    let paragraphs = "alpha beta\ngamma delta epsilon";
    let ordered_options = RichTextOptions {
        list: Some(ListSpec {
            kind: ListKind::Ordered,
            indent: 24.0,
            start: 3,
        }),
        ..RichTextOptions::default()
    };
    let ordered = engine
        .layout_rich(paragraphs, &style, Some(110.0), &ordered_options)
        .unwrap();
    assert!(ordered.line_count() > 2);
    let ordered_markers = ordered
        .glyph_runs()
        .filter(|run| run.range.is_empty())
        .count();
    assert_eq!(ordered_markers, 2);
    for line in ordered.lines() {
        assert!(line.width <= 110.5, "line width {}", line.width);
        assert!(line.x >= 24.0 - 0.01);
    }
}

#[test]
fn text_on_path_places_rotates_offsets_clips_and_falls_back() {
    let (mut engine, family) = inter_engine();
    let style = TextStyle::default().with_family(family).with_size(20.0);
    let text = "ABCDE";
    let straight = TextPathSpec {
        segments: vec![TextPathSegment::Linear {
            from: PathPoint::new(0.0, 100.0),
            to: PathPoint::new(200.0, 100.0),
        }],
        start_offset: 0.0,
    };
    let options = RichTextOptions {
        on_path: Some(straight.clone()),
        ..RichTextOptions::default()
    };
    let layout = engine.layout_rich(text, &style, None, &options).unwrap();
    let glyphs: Vec<_> = layout
        .glyph_runs()
        .flat_map(|run| run.glyphs.iter())
        .copied()
        .collect();
    assert_eq!(glyphs.len(), text.len());
    assert!(glyphs.iter().all(|glyph| (glyph.y - 100.0).abs() < 0.5));
    assert!(glyphs.windows(2).all(|pair| pair[1].x > pair[0].x));
    assert!(
        glyphs
            .iter()
            .all(|glyph| glyph.rotation_degrees.abs() < 0.5)
    );

    let offset_path = TextPathSpec {
        start_offset: 30.0,
        ..straight.clone()
    };
    let offset_layout = engine
        .layout_rich(
            text,
            &style,
            None,
            &RichTextOptions {
                on_path: Some(offset_path),
                ..RichTextOptions::default()
            },
        )
        .unwrap();
    let first_x = offset_layout.glyph_runs().next().unwrap().glyphs[0].x;
    assert!((first_x - 30.0).abs() < 0.5, "first x {first_x}");

    let curve = TextPathSpec {
        segments: vec![TextPathSegment::Cubic {
            from: PathPoint::new(0.0, 100.0),
            c1: PathPoint::new(50.0, 0.0),
            c2: PathPoint::new(150.0, 200.0),
            to: PathPoint::new(200.0, 100.0),
        }],
        start_offset: 0.0,
    };
    let curved = engine
        .layout_rich(
            text,
            &style,
            None,
            &RichTextOptions {
                on_path: Some(curve),
                ..RichTextOptions::default()
            },
        )
        .unwrap();
    let rotations: Vec<f32> = curved
        .glyph_runs()
        .flat_map(|run| run.glyphs.iter())
        .map(|glyph| glyph.rotation_degrees)
        .collect();
    assert!(rotations.len() == text.len());
    assert!(rotations.iter().any(|angle| angle.abs() > 5.0));
    let max_rotation = rotations
        .iter()
        .fold(f32::MIN, |acc, angle| acc.max(*angle));
    let min_rotation = rotations
        .iter()
        .fold(f32::MAX, |acc, angle| acc.min(*angle));
    assert!(max_rotation - min_rotation > 10.0);

    let short = TextPathSpec {
        segments: vec![TextPathSegment::Linear {
            from: PathPoint::new(0.0, 50.0),
            to: PathPoint::new(35.0, 50.0),
        }],
        start_offset: 0.0,
    };
    let clipped = engine
        .layout_rich(
            "ABCDEFGHIJ",
            &style,
            None,
            &RichTextOptions {
                on_path: Some(short.clone()),
                ..RichTextOptions::default()
            },
        )
        .unwrap();
    let clipped_glyphs = clipped
        .glyph_runs()
        .flat_map(|run| run.glyphs.iter())
        .count();
    assert!(clipped_glyphs > 0);
    assert!(clipped_glyphs < text.len());
    for glyph in clipped.glyph_runs().flat_map(|run| run.glyphs.iter()) {
        assert!(glyph.x >= -0.01 && glyph.x <= 35.01);
    }

    let beyond = TextPathSpec {
        start_offset: 1000.0,
        ..short
    };
    let empty = engine
        .layout_rich(
            text,
            &style,
            None,
            &RichTextOptions {
                on_path: Some(beyond),
                ..RichTextOptions::default()
            },
        )
        .unwrap();
    assert_eq!(
        empty.glyph_runs().flat_map(|run| run.glyphs.iter()).count(),
        0
    );

    let empty_path = engine
        .layout_rich(
            text,
            &style,
            None,
            &RichTextOptions {
                on_path: Some(TextPathSpec {
                    segments: Vec::new(),
                    start_offset: 0.0,
                }),
                ..RichTextOptions::default()
            },
        )
        .unwrap();
    assert!(empty_path.width > 0.0);
    assert!(
        empty_path
            .glyph_runs()
            .flat_map(|run| run.glyphs.iter())
            .count()
            == text.len()
    );
}
