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
