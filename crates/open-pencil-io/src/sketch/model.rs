use serde::Deserialize;

fn default_true() -> bool {
    true
}

fn default_one() -> f64 {
    1.0
}

#[derive(Debug, Clone, Deserialize)]
pub(super) struct MetaFile {
    pub version: f64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DocumentFile {
    #[serde(default)]
    pub color_space: Option<i64>,
    pub pages: Vec<PageReference>,
    #[serde(default)]
    pub font_references: Vec<FontReference>,
    #[serde(default)]
    pub foreign_symbols: Vec<ForeignSymbol>,
    #[serde(default)]
    pub layer_styles: Option<ObjectContainer<SharedStyle>>,
    #[serde(default)]
    pub layer_text_styles: Option<ObjectContainer<SharedStyle>>,
    #[serde(default)]
    pub foreign_layer_styles: Vec<ForeignStyle>,
    #[serde(default)]
    pub foreign_text_styles: Vec<ForeignStyle>,
    #[serde(default)]
    pub shared_swatches: Option<ObjectContainer<Swatch>>,
    #[serde(default)]
    pub foreign_swatches: Vec<ForeignSwatch>,
}

#[derive(Debug, Clone, Deserialize)]
pub(super) struct PageReference {
    #[serde(rename = "_ref")]
    pub reference: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct FontReference {
    pub font_family_name: String,
    pub postscript_names: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub(super) struct ObjectContainer<T> {
    pub objects: Vec<T>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ForeignSymbol {
    pub symbol_master: RawLayer,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ForeignStyle {
    pub local_shared_style: SharedStyle,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ForeignSwatch {
    pub local_swatch: Swatch,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SharedStyle {
    #[serde(rename = "_class")]
    pub class: String,
    #[serde(rename = "do_objectID")]
    pub do_object_id: String,
    pub value: Style,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Swatch {
    #[serde(rename = "_class")]
    pub class: String,
    #[serde(rename = "do_objectID")]
    pub do_object_id: String,
    pub name: String,
    pub value: ColorValue,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ColorValue {
    #[serde(default)]
    pub red: f64,
    #[serde(default)]
    pub green: f64,
    #[serde(default)]
    pub blue: f64,
    #[serde(default = "default_one")]
    pub alpha: f64,
    #[serde(rename = "swatchID", default)]
    pub swatch_id: Option<String>,
}

impl Default for ColorValue {
    fn default() -> Self {
        Self {
            red: 0.0,
            green: 0.0,
            blue: 0.0,
            alpha: 1.0,
            swatch_id: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub(super) struct Frame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RawLayer {
    #[serde(rename = "_class")]
    pub class: String,
    #[serde(rename = "do_objectID")]
    pub do_object_id: String,
    #[serde(default)]
    pub name: Option<String>,
    pub frame: Frame,
    #[serde(default)]
    pub layers: Option<Vec<Self>>,
    #[serde(default)]
    pub rotation: Option<f64>,
    #[serde(default)]
    pub is_visible: Option<bool>,
    #[serde(default)]
    pub is_locked: Option<bool>,
    #[serde(default)]
    pub horizontal_sizing: Option<i64>,
    #[serde(default)]
    pub vertical_sizing: Option<i64>,
    #[serde(default)]
    pub group_behavior: Option<i64>,
    #[serde(default)]
    pub clipping_behavior: Option<i64>,
    #[serde(default)]
    pub has_background_color: Option<bool>,
    #[serde(default)]
    pub background_color: Option<ColorValue>,
    #[serde(default)]
    pub include_background_color_in_instance: Option<bool>,
    #[serde(default)]
    pub style: Option<Style>,
    #[serde(rename = "sharedStyleID", default)]
    pub shared_style_id: Option<String>,
    #[serde(default)]
    pub group_layout: Option<GroupLayout>,
    #[serde(default)]
    pub left_padding: Option<f64>,
    #[serde(default)]
    pub top_padding: Option<f64>,
    #[serde(default)]
    pub right_padding: Option<f64>,
    #[serde(default)]
    pub bottom_padding: Option<f64>,
    #[serde(default)]
    pub fixed_radius: Option<f64>,
    #[serde(default)]
    pub points: Option<Vec<CurvePoint>>,
    #[serde(default)]
    pub edited: Option<bool>,
    #[serde(default)]
    pub image: Option<ImageReference>,
    #[serde(default)]
    pub top_left_corner_radius: Option<f64>,
    #[serde(default)]
    pub top_right_corner_radius: Option<f64>,
    #[serde(default)]
    pub bottom_right_corner_radius: Option<f64>,
    #[serde(default)]
    pub bottom_left_corner_radius: Option<f64>,
    #[serde(default)]
    pub attributed_string: Option<AttributedString>,
    #[serde(default)]
    pub text_behaviour: Option<i64>,
    #[serde(rename = "symbolID", default)]
    pub symbol_id: Option<String>,
    #[serde(default)]
    pub override_values: Vec<OverrideValue>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct Style {
    #[serde(default)]
    pub fills: Vec<Fill>,
    #[serde(default)]
    pub borders: Vec<Border>,
    #[serde(default)]
    pub shadows: Vec<Shadow>,
    #[serde(default)]
    pub inner_shadows: Vec<Shadow>,
    #[serde(default)]
    pub blur: Option<Blur>,
    #[serde(default)]
    pub blurs: Vec<Blur>,
    #[serde(default)]
    pub border_options: Option<BorderOptions>,
    #[serde(default)]
    pub context_settings: Option<ContextSettings>,
    #[serde(default)]
    pub corners: Option<StyleCorners>,
    #[serde(default)]
    pub text_style: Option<TextStyle>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Fill {
    #[serde(default = "default_true")]
    pub is_enabled: bool,
    #[serde(default)]
    pub fill_type: i64,
    #[serde(default)]
    pub color: Option<ColorValue>,
    #[serde(default)]
    pub gradient: Option<Gradient>,
    #[serde(default)]
    pub context_settings: Option<ContextSettings>,
    #[serde(default)]
    pub image: Option<ImageReference>,
    #[serde(default)]
    pub pattern_fill_type: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Border {
    #[serde(default = "default_true")]
    pub is_enabled: bool,
    #[serde(default)]
    pub fill_type: i64,
    #[serde(default)]
    pub color: Option<ColorValue>,
    #[serde(default)]
    pub gradient: Option<Gradient>,
    #[serde(default)]
    pub context_settings: Option<ContextSettings>,
    #[serde(default)]
    pub image: Option<ImageReference>,
    #[serde(default)]
    pub pattern_fill_type: Option<i64>,
    #[serde(default = "default_one")]
    pub thickness: f64,
    #[serde(default)]
    pub position: Option<i64>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct Gradient {
    #[serde(default)]
    pub gradient_type: i64,
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub to: String,
    #[serde(default)]
    pub stops: Vec<GradientStop>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GradientStop {
    #[serde(default)]
    pub position: f64,
    #[serde(default)]
    pub color: Option<ColorValue>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct ContextSettings {
    #[serde(default)]
    pub blend_mode: i64,
    #[serde(default)]
    pub opacity: Option<f64>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct BorderOptions {
    #[serde(default)]
    pub dash_pattern: Vec<f64>,
    #[serde(default)]
    pub line_cap_style: Option<i64>,
    #[serde(default)]
    pub line_join_style: Option<i64>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct StyleCorners {
    #[serde(default)]
    pub radii: Vec<f64>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct TextStyle {
    #[serde(default)]
    pub encoded_attributes: Option<TextAttributes>,
    #[serde(default)]
    pub vertical_alignment: Option<i64>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct TextAttributes {
    #[serde(rename = "MSAttributedStringFontAttribute", default)]
    pub font_attribute: Option<FontAttribute>,
    #[serde(rename = "MSAttributedStringColorAttribute", default)]
    pub color_attribute: Option<ColorValue>,
    #[serde(default)]
    pub kerning: Option<f64>,
    #[serde(default)]
    pub paragraph_style: Option<ParagraphStyle>,
    #[serde(rename = "textStyleVerticalAlignmentKey", default)]
    pub vertical_alignment_key: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
pub(super) struct FontAttribute {
    pub attributes: FontDescriptorAttributes,
}

#[derive(Debug, Clone, Deserialize)]
pub(super) struct FontDescriptorAttributes {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub size: Option<f64>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct ParagraphStyle {
    #[serde(default)]
    pub alignment: Option<i64>,
    #[serde(default)]
    pub maximum_line_height: Option<f64>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub(super) struct AttributedString {
    #[serde(default)]
    pub string: String,
    #[serde(default)]
    pub attributes: Vec<StringAttribute>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub(super) struct StringAttribute {
    #[serde(default)]
    pub attributes: TextAttributes,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Shadow {
    #[serde(default)]
    pub is_enabled: Option<bool>,
    #[serde(default)]
    pub color: Option<ColorValue>,
    #[serde(default)]
    pub offset_x: Option<f64>,
    #[serde(default)]
    pub offset_y: Option<f64>,
    #[serde(default)]
    pub blur_radius: Option<f64>,
    #[serde(default)]
    pub spread: Option<f64>,
    #[serde(default)]
    pub is_inner_shadow: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct Blur {
    #[serde(default)]
    pub is_enabled: Option<bool>,
    #[serde(default)]
    pub radius: Option<f64>,
    #[serde(default)]
    pub r#type: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GroupLayout {
    #[serde(rename = "_class")]
    pub class: String,
    #[serde(default)]
    pub flex_direction: Option<i64>,
    #[serde(default)]
    pub justify_content: Option<i64>,
    #[serde(default)]
    pub align_items: Option<i64>,
    #[serde(default)]
    pub align_content: Option<i64>,
    #[serde(default)]
    pub all_gutters_gap: Option<f64>,
    #[serde(default)]
    pub cross_axis_gutter_gap: Option<f64>,
    #[serde(default)]
    pub wrapping_enabled: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CurvePoint {
    #[serde(default)]
    pub corner_radius: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ImageReference {
    #[serde(rename = "_ref", default)]
    pub reference: Option<String>,
    #[serde(default)]
    pub data: Option<InlineData>,
}

#[derive(Debug, Clone, Deserialize)]
pub(super) struct InlineData {
    #[serde(rename = "_data", default)]
    pub data: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct OverrideValue {
    pub override_name: String,
    #[serde(default)]
    pub value: Option<OverrideValueData>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub(super) enum OverrideValueData {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Object(OverrideObject),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct OverrideObject {
    #[serde(rename = "_class")]
    pub class: String,
    #[serde(default)]
    pub red: f64,
    #[serde(default)]
    pub green: f64,
    #[serde(default)]
    pub blue: f64,
    #[serde(default = "default_one")]
    pub alpha: f64,
    #[serde(rename = "swatchID", default)]
    pub swatch_id: Option<String>,
    #[serde(rename = "_ref", default)]
    pub reference: Option<String>,
    #[serde(default)]
    pub data: Option<InlineData>,
}
