use std::collections::BTreeMap;
use std::sync::Arc;

use open_pencil_graph::{
    AutoLayout, BlendMode, Blur, BoxShadow, Color, CornerRadii, CounterAxisAlign, DataValue,
    Document, DocumentKind, Effect, GradientStop, ImagePaint, ImageScaleMode, LayoutMode, NodeId,
    NodeKind, Padding, Paint, PaintKind, Point, PrimaryAxisAlign, SizingMode, SourceMetadata,
    Stroke, StrokeAlign, StrokeCap, StrokeJoin, TextAlign, TextAutoResize, TextPayload, TextWrap,
    Transaction, Transform, VariableId, VariableValue, VerticalAlign, fill_color_key,
    stroke_color_key,
};
use smol_str::SmolStr;

use super::archive::SketchArchive;
use super::model::{
    AttributedString, Blur as SketchBlur, Border, BorderOptions, ColorValue, ContextSettings,
    Gradient, ImageReference, OverrideObject, OverrideValue, OverrideValueData, RawLayer, Shadow,
    SharedStyle, Style, TextAttributes,
};
use crate::svg::{to_dimension, to_f32};
use crate::{IoError, IoLimits};

const SWATCH_COLLECTION: &str = "Color Variables";

pub(super) fn build_document(
    archive: &SketchArchive,
    limits: &IoLimits,
) -> Result<Document, IoError> {
    let mut document = Document::new_named(DocumentKind::Design, "Untitled");
    let default_page = document
        .default_page()
        .ok_or(IoError::InvalidValue("document has no pages"))?;
    let mut builder = Builder::new(archive, limits)?;
    {
        let mut transaction = document.transaction();
        builder.setup_swatches(&mut transaction)?;
        builder.build_pages(&mut transaction, default_page)?;
        let library = archive.library_symbols.clone();
        for (index, symbol) in library.iter().enumerate() {
            builder.build_layer(
                &mut transaction,
                default_page,
                symbol,
                1,
                u64::try_from(index).unwrap_or(u64::MAX),
            )?;
        }
        builder.resolve_pending(&mut transaction)?;
        transaction.commit()?;
    }
    document.validate()?;
    Ok(document)
}

struct PendingInstance {
    layer: RawLayer,
    parent: NodeId,
    index: u64,
}

struct Builder<'a> {
    limits: &'a IoLimits,
    archive: &'a SketchArchive,
    fonts: BTreeMap<String, String>,
    swatches: BTreeMap<String, VariableId>,
    layer_styles: BTreeMap<String, SharedStyle>,
    text_styles: BTreeMap<String, SharedStyle>,
    components: BTreeMap<String, NodeId>,
    include_background: BTreeMap<String, bool>,
    layer_nodes: BTreeMap<String, Vec<NodeId>>,
    pending: Vec<PendingInstance>,
    node_count: usize,
}

struct StylePaint {
    paint: Paint,
    swatch_id: Option<String>,
}

struct ConvertedStyle {
    fills: Vec<Paint>,
    fill_swatches: Vec<Option<String>>,
    strokes: Vec<Stroke>,
    stroke_swatches: Vec<Option<String>>,
    effects: Vec<Effect>,
    opacity: f32,
    blend: BlendMode,
}

struct TextConversion {
    payload: TextPayload,
    color: Option<StylePaint>,
}

struct PaintInput<'a> {
    fill_type: i64,
    is_enabled: bool,
    color: Option<&'a ColorValue>,
    gradient: Option<&'a Gradient>,
    context: Option<&'a ContextSettings>,
    image: Option<&'a ImageReference>,
    pattern_fill_type: Option<i64>,
}

impl<'a> Builder<'a> {
    fn new(archive: &'a SketchArchive, limits: &'a IoLimits) -> Result<Self, IoError> {
        let mut fonts = BTreeMap::new();
        for reference in &archive.font_references {
            for name in &reference.postscript_names {
                fonts
                    .entry(name.clone())
                    .or_insert_with(|| reference.font_family_name.clone());
            }
        }
        let mut layer_styles = BTreeMap::new();
        for style in &archive.layer_styles {
            layer_styles.insert(style.do_object_id.clone(), style.clone());
        }
        let mut text_styles = BTreeMap::new();
        for style in &archive.text_styles {
            text_styles.insert(style.do_object_id.clone(), style.clone());
        }
        Ok(Self {
            limits,
            archive,
            fonts,
            swatches: BTreeMap::new(),
            layer_styles,
            text_styles,
            components: BTreeMap::new(),
            include_background: BTreeMap::new(),
            layer_nodes: BTreeMap::new(),
            pending: Vec::new(),
            node_count: 1,
        })
    }

    fn setup_swatches(&mut self, transaction: &mut Transaction<'_>) -> Result<(), IoError> {
        if self.archive.swatches.is_empty() {
            return Ok(());
        }
        let collection = transaction.create_variable_collection(SWATCH_COLLECTION)?;
        let default_mode = transaction
            .document()
            .get_variable_collection(&collection)
            .map(|entry| entry.default_mode.clone())
            .ok_or(IoError::InvalidValue("variable collection is missing"))?;
        for swatch in &self.archive.swatches {
            let name = if swatch.name.trim().is_empty() {
                "Color"
            } else {
                swatch.name.as_str()
            };
            self.check_string_len(name)?;
            let variable = transaction.create_variable(
                &collection,
                name,
                open_pencil_graph::VariableType::Color,
            )?;
            transaction.set_variable_value(
                &variable,
                &default_mode,
                VariableValue::Color(graph_color(&swatch.value)),
            )?;
            self.swatches
                .entry(swatch.do_object_id.clone())
                .or_insert(variable);
        }
        Ok(())
    }

    fn claim_node(&mut self) -> Result<(), IoError> {
        let next = self.node_count.saturating_add(1);
        let limit = u64::try_from(self.limits.max_nodes).unwrap_or(u64::MAX);
        if next > self.limits.max_nodes {
            return Err(IoError::LimitExceeded {
                kind: "nodes",
                limit,
                actual: u64::try_from(next).unwrap_or(u64::MAX),
            });
        }
        self.node_count = next;
        Ok(())
    }

    fn check_depth(&self, depth: usize) -> Result<(), IoError> {
        if depth > self.limits.max_depth {
            return Err(IoError::LimitExceeded {
                kind: "depth",
                limit: u64::try_from(self.limits.max_depth).unwrap_or(u64::MAX),
                actual: u64::try_from(depth).unwrap_or(u64::MAX),
            });
        }
        Ok(())
    }

    fn check_string_len(&self, value: &str) -> Result<(), IoError> {
        if value.len() > self.limits.max_string_bytes {
            return Err(IoError::LimitExceeded {
                kind: "string bytes",
                limit: u64::try_from(self.limits.max_string_bytes).unwrap_or(u64::MAX),
                actual: u64::try_from(value.len()).unwrap_or(u64::MAX),
            });
        }
        Ok(())
    }

    fn check_style_len(&self, len: usize) -> Result<(), IoError> {
        if len > self.limits.max_style_entries {
            return Err(IoError::LimitExceeded {
                kind: "style entries",
                limit: u64::try_from(self.limits.max_style_entries).unwrap_or(u64::MAX),
                actual: u64::try_from(len).unwrap_or(u64::MAX),
            });
        }
        Ok(())
    }

    fn build_pages(
        &mut self,
        transaction: &mut Transaction<'_>,
        default_page: NodeId,
    ) -> Result<(), IoError> {
        let pages = &self.archive.pages;
        let page_limit = u64::try_from(self.limits.max_pages).unwrap_or(u64::MAX);
        let page_count = u64::try_from(pages.len()).unwrap_or(u64::MAX);
        if page_count > page_limit {
            return Err(IoError::LimitExceeded {
                kind: "pages",
                limit: page_limit,
                actual: page_count,
            });
        }
        for (index, page) in pages.iter().enumerate() {
            let name = page
                .name
                .clone()
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| format!("Page {}", index.saturating_add(1)));
            self.check_string_len(&name)?;
            self.check_string_len(&page.do_object_id)?;
            let page_id = if index == 0 {
                transaction.set_name(default_page, name.as_str())?;
                default_page
            } else {
                self.claim_node()?;
                transaction.create_page(name.as_str())?
            };
            transaction.set_source(page_id, Some(source_metadata(&page.do_object_id)))?;
            if self.archive.display_p3 {
                transaction.set_plugin_value(
                    page_id,
                    "sketch.colorSpace",
                    DataValue::String(String::from("display-p3")),
                )?;
            }
            let layers = page
                .layers
                .as_deref()
                .ok_or(IoError::InvalidSketch("page is missing layers"))?;
            self.build_children(transaction, page_id, layers, 1, false)?;
        }
        Ok(())
    }

    fn build_children(
        &mut self,
        transaction: &mut Transaction<'_>,
        parent: NodeId,
        layers: &[RawLayer],
        depth: usize,
        reverse: bool,
    ) -> Result<(), IoError> {
        let mut slot = 0_u64;
        if reverse {
            for layer in layers.iter().rev() {
                if self.build_layer(transaction, parent, layer, depth, slot)? {
                    slot = slot.saturating_add(1);
                }
            }
        } else {
            for layer in layers {
                if self.build_layer(transaction, parent, layer, depth, slot)? {
                    slot = slot.saturating_add(1);
                }
            }
        }
        Ok(())
    }

    fn build_layer(
        &mut self,
        transaction: &mut Transaction<'_>,
        parent: NodeId,
        layer: &RawLayer,
        depth: usize,
        slot: u64,
    ) -> Result<bool, IoError> {
        self.check_depth(depth)?;
        let class = layer.class.as_str();
        self.check_string_len(class)?;
        self.check_string_len(&layer.do_object_id)?;
        if matches!(class, "slice" | "MSImmutableHotspotLayer") {
            return Ok(false);
        }
        if class == "symbolInstance" {
            let symbol_id = layer.symbol_id.as_deref().ok_or(IoError::InvalidSketch(
                "symbol instance is missing symbolID",
            ))?;
            self.check_string_len(symbol_id)?;
            self.pending.push(PendingInstance {
                layer: layer.clone(),
                parent,
                index: slot,
            });
            return Ok(true);
        }
        let Some(kind) = layer_kind(layer) else {
            return Ok(false);
        };
        let name = layer
            .name
            .clone()
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| kind.default_name().to_owned());
        self.check_string_len(&name)?;
        let fallback_style = layer.shared_style_id.as_ref().and_then(|id| {
            self.layer_styles
                .get(id)
                .or_else(|| self.text_styles.get(id))
                .map(|entry| entry.value.clone())
        });
        let style = layer.style.clone().or(fallback_style);

        self.claim_node()?;
        let node_id = transaction.create_node(Some(parent), kind, name.as_str())?;
        self.layer_nodes
            .entry(layer.do_object_id.clone())
            .or_default()
            .push(node_id);
        transaction.set_source(node_id, Some(source_metadata(&layer.do_object_id)))?;

        if kind == NodeKind::Component {
            let symbol_id = layer
                .symbol_id
                .clone()
                .ok_or(IoError::InvalidSketch("symbol master is missing symbolID"))?;
            self.check_string_len(&symbol_id)?;
            self.components.insert(symbol_id.clone(), node_id);
            self.include_background.insert(
                symbol_id,
                layer.include_background_color_in_instance.unwrap_or(false),
            );
        }

        let frame = layer.frame;
        let transform = Transform::new(
            to_f32(frame.x),
            to_f32(frame.y),
            to_dimension(frame.width),
            to_dimension(frame.height),
        )
        .with_rotation(to_f32(-layer.rotation.unwrap_or(0.0)));
        transaction.set_transform(node_id, transform)?;
        let visible = layer.is_visible.unwrap_or(true);
        transaction.set_visible(node_id, visible)?;
        transaction.set_locked(node_id, layer.is_locked.unwrap_or(false))?;
        let clips = matches!(kind, NodeKind::Frame | NodeKind::Component)
            && layer.clipping_behavior != Some(2);
        if clips {
            transaction.set_clip_content(node_id, true)?;
        }

        let mut converted =
            self.convert_style(style.as_ref(), transform.width, transform.height)?;
        let is_frame = matches!(kind, NodeKind::Frame | NodeKind::Component);
        if is_frame
            && layer.has_background_color == Some(true)
            && let Some(background) = layer.background_color.as_ref()
        {
            let paint = solid_paint(background);
            converted.fills.insert(0, paint.paint);
            converted.fill_swatches.insert(0, None);
        }
        let layer_filled = style
            .as_ref()
            .is_some_and(|style| style.fills.iter().any(|fill| fill.is_enabled));

        if kind == NodeKind::Text {
            let mut converted_text = self.convert_text(layer, style.as_ref())?;
            if !layer_filled {
                if let Some(color) = converted_text.color.take() {
                    converted.fills = vec![color.paint];
                    converted.fill_swatches = vec![color.swatch_id];
                } else {
                    converted.fills.clear();
                    converted.fill_swatches.clear();
                }
            }
            transaction.set_text(node_id, converted_text.payload)?;
        }
        if class == "bitmap" {
            let image = layer
                .image
                .as_ref()
                .and_then(|reference| self.image_reference(reference));
            converted.fills.clear();
            converted.fill_swatches.clear();
            if let Some(image_ref) = image {
                converted.fills.push(Paint {
                    kind: PaintKind::Image(ImagePaint {
                        image_ref: SmolStr::new(image_ref),
                        scale_mode: ImageScaleMode::Crop,
                        adjustments: Default::default(),
                    }),
                    opacity: 1.0,
                    visible: true,
                });
            }
        }

        if !converted.fills.is_empty() {
            transaction.set_fills(node_id, converted.fills.clone())?;
        }
        if !converted.strokes.is_empty() {
            transaction.set_strokes(node_id, converted.strokes.clone())?;
        }
        if !converted.effects.is_empty() {
            transaction.set_effects(node_id, converted.effects.clone())?;
        }
        transaction.set_opacity(node_id, converted.opacity)?;
        if converted.blend != BlendMode::Normal {
            transaction.set_blend_mode(node_id, converted.blend)?;
        }
        let radii = corner_radii(layer, style.as_ref());
        if radii != CornerRadii::default() {
            transaction.set_corner_radius(node_id, radii)?;
        }
        let mut bindings = BTreeMap::new();
        for (index, swatch) in converted.fill_swatches.iter().enumerate() {
            self.bind_swatch(&mut bindings, fill_color_key(index), swatch.as_deref());
        }
        for (index, swatch) in converted.stroke_swatches.iter().enumerate() {
            self.bind_swatch(&mut bindings, stroke_color_key(index), swatch.as_deref());
        }
        if !bindings.is_empty() {
            transaction.set_bound_variables(node_id, bindings)?;
        }
        if let Some(id) = layer.shared_style_id.as_deref() {
            self.check_string_len(id)?;
            transaction.set_plugin_value(
                node_id,
                "sketch.sharedStyleID",
                DataValue::String(id.to_owned()),
            )?;
        }

        let layout = if configurable_container(class) {
            stack_layout(layer)
        } else {
            None
        };
        if let Some(layout) = layout {
            transaction.set_layout(node_id, layout)?;
        }

        if configurable_container(class) {
            let children = layer
                .layers
                .as_deref()
                .ok_or(IoError::InvalidSketch("container layer is missing layers"))?;
            self.build_children(
                transaction,
                node_id,
                children,
                depth.saturating_add(1),
                layout.is_some(),
            )?;
        } else if let Some(children) = layer.layers.as_deref()
            && !children.is_empty()
            && kind.can_have_children()
        {
            self.build_children(
                transaction,
                node_id,
                children,
                depth.saturating_add(1),
                false,
            )?;
        }
        Ok(true)
    }

    fn bind_swatch(
        &self,
        bindings: &mut BTreeMap<SmolStr, VariableId>,
        key: String,
        swatch: Option<&str>,
    ) {
        let Some(swatch) = swatch else {
            return;
        };
        let Some(variable) = self.swatches.get(swatch) else {
            return;
        };
        bindings.insert(SmolStr::new(key), variable.clone());
    }

    fn convert_style(
        &self,
        style: Option<&Style>,
        width: f32,
        height: f32,
    ) -> Result<ConvertedStyle, IoError> {
        let Some(style) = style else {
            return Ok(ConvertedStyle {
                fills: Vec::new(),
                fill_swatches: Vec::new(),
                strokes: Vec::new(),
                stroke_swatches: Vec::new(),
                effects: Vec::new(),
                opacity: 1.0,
                blend: BlendMode::Normal,
            });
        };
        self.check_style_len(style.fills.len())?;
        self.check_style_len(style.borders.len())?;
        let effect_count = style
            .shadows
            .len()
            .saturating_add(style.inner_shadows.len())
            .saturating_add(style.blurs.len())
            .saturating_add(usize::from(style.blur.is_some()));
        self.check_style_len(effect_count)?;
        let mut fills = Vec::new();
        let mut fill_swatches = Vec::new();
        for fill in &style.fills {
            let input = PaintInput {
                fill_type: fill.fill_type,
                is_enabled: fill.is_enabled,
                color: fill.color.as_ref(),
                gradient: fill.gradient.as_ref(),
                context: fill.context_settings.as_ref(),
                image: fill.image.as_ref(),
                pattern_fill_type: fill.pattern_fill_type,
            };
            if let Some(paint) = self.convert_paint(&input, width, height) {
                fills.push(paint.paint);
                fill_swatches.push(paint.swatch_id);
            }
        }
        let options = style.border_options.as_ref();
        let mut strokes = Vec::new();
        let mut stroke_swatches = Vec::new();
        for border in &style.borders {
            let Some(stroke) = self.convert_border(border, options, width, height) else {
                continue;
            };
            let swatch = border_swatch(border);
            strokes.push(stroke);
            stroke_swatches.push(swatch);
        }
        let effects = self.convert_effects(style);
        let context = style.context_settings.as_ref();
        let opacity = context
            .and_then(|context| context.opacity)
            .map_or(1.0, |opacity| clamp_unit(opacity, 1.0));
        let blend = context.map_or(BlendMode::Normal, |context| blend_mode(context.blend_mode));
        Ok(ConvertedStyle {
            fills,
            fill_swatches,
            strokes,
            stroke_swatches,
            effects,
            opacity,
            blend,
        })
    }

    fn convert_paint(&self, input: &PaintInput<'_>, width: f32, height: f32) -> Option<StylePaint> {
        match input.fill_type {
            0 => {
                let color = input.color.cloned().unwrap_or_default();
                let mut paint = solid_paint(&color);
                paint.paint.visible = input.is_enabled;
                Some(paint)
            }
            1 => {
                let gradient = input.gradient?;
                let stops: Vec<GradientStop> = gradient
                    .stops
                    .iter()
                    .map(|stop| GradientStop {
                        position: clamp_unit(stop.position, 0.0),
                        color: stop.color.as_ref().map_or(Color::BLACK, graph_color),
                    })
                    .collect();
                let opacity = input
                    .context
                    .and_then(|context| context.opacity)
                    .map_or(1.0, |opacity| clamp_unit(opacity, 1.0));
                let width_f = f64::from(width);
                let height_f = f64::from(height);
                let (from_x, from_y) = parse_point(&gradient.from);
                let (to_x, to_y) = parse_point(&gradient.to);
                let kind = match gradient.gradient_type {
                    1 => {
                        let center =
                            Point::new(to_f32(from_x * width_f), to_f32(from_y * height_f));
                        let radius = to_f32(
                            ((to_x - from_x).abs() * width_f)
                                .max((to_y - from_y).abs() * height_f)
                                .max(0.0),
                        );
                        PaintKind::RadialGradient {
                            stops,
                            center,
                            radius,
                        }
                    }
                    2 => PaintKind::RadialGradient {
                        stops,
                        center: Point::new(to_f32(width_f / 2.0), to_f32(height_f / 2.0)),
                        radius: to_f32(width_f.max(height_f) / 2.0),
                    },
                    _ => PaintKind::LinearGradient {
                        stops,
                        from: Point::new(to_f32(from_x * width_f), to_f32(from_y * height_f)),
                        to: Point::new(to_f32(to_x * width_f), to_f32(to_y * height_f)),
                    },
                };
                Some(StylePaint {
                    paint: Paint {
                        kind,
                        opacity,
                        visible: input.is_enabled,
                    },
                    swatch_id: None,
                })
            }
            4 => {
                let image = input.image?;
                let image_ref = self.image_reference(image)?;
                let scale_mode = match input.pattern_fill_type.unwrap_or(1) {
                    0 => ImageScaleMode::Tile,
                    2 => ImageScaleMode::Crop,
                    3 => ImageScaleMode::Fit,
                    _ => ImageScaleMode::Fill,
                };
                let opacity = input
                    .context
                    .and_then(|context| context.opacity)
                    .map_or(1.0, |opacity| clamp_unit(opacity, 1.0));
                Some(StylePaint {
                    paint: Paint {
                        kind: PaintKind::Image(ImagePaint {
                            image_ref: SmolStr::new(image_ref),
                            scale_mode,
                            adjustments: Default::default(),
                        }),
                        opacity,
                        visible: input.is_enabled,
                    },
                    swatch_id: None,
                })
            }
            _ => None,
        }
    }

    fn convert_border(
        &self,
        border: &Border,
        options: Option<&BorderOptions>,
        width: f32,
        height: f32,
    ) -> Option<Stroke> {
        let input = PaintInput {
            fill_type: border.fill_type,
            is_enabled: border.is_enabled,
            color: border.color.as_ref(),
            gradient: border.gradient.as_ref(),
            context: border.context_settings.as_ref(),
            image: border.image.as_ref(),
            pattern_fill_type: border.pattern_fill_type,
        };
        let source = self.convert_paint(&input, width, height)?;
        let align = match border.position.unwrap_or(0) {
            1 => StrokeAlign::Inside,
            2 => StrokeAlign::Outside,
            _ => StrokeAlign::Center,
        };
        let cap = match options.and_then(|options| options.line_cap_style) {
            Some(1) => StrokeCap::Round,
            Some(2) => StrokeCap::Square,
            _ => StrokeCap::Butt,
        };
        let join = match options.and_then(|options| options.line_join_style) {
            Some(1) => StrokeJoin::Round,
            Some(2) => StrokeJoin::Bevel,
            _ => StrokeJoin::Miter,
        };
        let dash_pattern = options
            .map(|options| {
                options
                    .dash_pattern
                    .iter()
                    .filter(|dash| dash.is_finite() && **dash >= 0.0)
                    .map(|dash| to_f32(*dash))
                    .collect()
            })
            .unwrap_or_default();
        let weight = if border.thickness.is_finite() {
            to_f32(border.thickness.max(0.0))
        } else {
            0.0
        };
        Some(Stroke {
            paint: source.paint,
            weight,
            align,
            cap,
            join,
            dash_pattern,
            visible: border.is_enabled,
        })
    }

    fn convert_effects(&self, style: &Style) -> Vec<Effect> {
        let mut effects = Vec::new();
        for shadow in &style.shadows {
            let inner = shadow.is_inner_shadow == Some(true);
            effects.push(shadow_effect(shadow, inner));
        }
        for shadow in &style.inner_shadows {
            effects.push(shadow_effect(shadow, true));
        }
        let blurs = if style.blurs.is_empty() {
            style.blur.iter().collect::<Vec<_>>()
        } else {
            style.blurs.iter().collect()
        };
        for blur in blurs {
            if let Some(effect) = blur_effect(blur) {
                effects.push(effect);
            }
        }
        effects
    }

    fn convert_text(
        &self,
        layer: &RawLayer,
        style: Option<&Style>,
    ) -> Result<TextConversion, IoError> {
        let attributed = layer
            .attributed_string
            .as_ref()
            .cloned()
            .unwrap_or_else(AttributedString::default);
        self.check_string_len(&attributed.string)?;
        let attributes = attributed
            .attributes
            .first()
            .map(|run| &run.attributes)
            .or_else(|| {
                style
                    .and_then(|style| style.text_style.as_ref())
                    .and_then(|text_style| text_style.encoded_attributes.as_ref())
            });
        let font_attributes = attributes.and_then(|attrs| attrs.font_attribute.as_ref());
        let postscript = font_attributes
            .and_then(|font| font.attributes.name.as_deref())
            .unwrap_or("Inter");
        let (font_family, font_weight, italic) = self.resolve_font(postscript);
        self.check_string_len(&font_family)?;
        let font_size = font_attributes
            .and_then(|font| font.attributes.size)
            .filter(|size| size.is_finite() && *size > 0.0)
            .map_or(16.0, to_f32);
        let letter_spacing = attributes
            .and_then(|attrs| attrs.kerning)
            .filter(|value| value.is_finite())
            .map_or(0.0, to_f32);
        let line_height = attributes
            .and_then(|attrs| attrs.paragraph_style.as_ref())
            .and_then(|paragraph| paragraph.maximum_line_height)
            .filter(|height| height.is_finite() && *height > 0.0)
            .map(to_f32);
        let align = match attributes
            .and_then(|attrs| attrs.paragraph_style.as_ref())
            .and_then(|paragraph| paragraph.alignment)
        {
            Some(1) => TextAlign::Right,
            Some(2) => TextAlign::Center,
            Some(3) => TextAlign::Justified,
            _ => TextAlign::Left,
        };
        let vertical_value = style
            .and_then(|style| style.text_style.as_ref())
            .and_then(|text_style| text_style.vertical_alignment)
            .or_else(|| attributes.and_then(|attrs| attrs.vertical_alignment_key));
        let vertical_align = match vertical_value {
            Some(1) => VerticalAlign::Center,
            Some(2) => VerticalAlign::Bottom,
            _ => VerticalAlign::Top,
        };
        let auto_resize = text_auto_resize(layer);
        let wrap = match auto_resize {
            TextAutoResize::WidthAndHeight => TextWrap::NoWrap,
            _ => TextWrap::Word,
        };
        let color = attributes.map(|attrs| {
            let value = attrs.color_attribute.clone().unwrap_or_default();
            solid_paint(&value)
        });
        Ok(TextConversion {
            payload: TextPayload {
                content: Arc::from(attributed.string),
                font_family: SmolStr::new(font_family),
                font_size,
                font_weight,
                italic,
                letter_spacing,
                line_height,
                align,
                vertical_align,
                wrap,
                auto_resize,
                ..TextPayload::default()
            },
            color,
        })
    }

    fn resolve_font(&self, postscript: &str) -> (String, u16, bool) {
        let Some(family) = self.fonts.get(postscript) else {
            return (postscript.to_owned(), 400, false);
        };
        let prefix = format!("{}-", family.replace(' ', ""));
        match postscript.strip_prefix(&prefix) {
            Some(style) => {
                let (weight, italic) = parse_font_style(style);
                (family.clone(), weight, italic)
            }
            None => (family.clone(), 400, false),
        }
    }

    fn image_reference(&self, reference: &ImageReference) -> Option<String> {
        if let Some(path) = reference
            .reference
            .as_deref()
            .filter(|path| !path.is_empty())
        {
            if self.archive.files.contains_key(path)
                || self.archive.files.contains_key(&format!("{path}.png"))
            {
                return Some(path.to_owned());
            }
            return None;
        }
        let inline = reference.data.as_ref()?;
        if inline.data.is_empty() {
            return None;
        }
        Some(format!(
            "data:application/octet-stream;base64,{}",
            inline.data
        ))
    }

    fn resolve_pending(&mut self, transaction: &mut Transaction<'_>) -> Result<(), IoError> {
        let mut slots: Vec<Option<PendingInstance>> = self.pending.drain(..).map(Some).collect();
        loop {
            let mut progressed = false;
            for index in 0..slots.len() {
                let Some(pending) = slots[index].as_ref() else {
                    continue;
                };
                let Some(component) = self.components.get(pending.symbol_id()).copied() else {
                    slots[index] = None;
                    progressed = true;
                    continue;
                };
                let blocked = slots.iter().enumerate().any(|(other_index, other)| {
                    if other_index == index {
                        return false;
                    }
                    other.as_ref().is_some_and(|other| {
                        other.parent == component
                            || transaction.document().is_ancestor(component, other.parent)
                    })
                });
                if blocked {
                    continue;
                }
                let Some(pending) = slots[index].take() else {
                    continue;
                };
                self.create_instance_node(transaction, &pending, component)?;
                progressed = true;
            }
            if !progressed {
                break;
            }
        }
        Ok(())
    }

    fn create_instance_node(
        &mut self,
        transaction: &mut Transaction<'_>,
        pending: &PendingInstance,
        component: NodeId,
    ) -> Result<(), IoError> {
        let layer = &pending.layer;
        let symbol_id = pending.symbol_id();
        let name = layer
            .name
            .clone()
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| String::from("Instance"));
        self.check_string_len(&name)?;
        self.claim_node()?;
        let position = Point::new(to_f32(layer.frame.x), to_f32(layer.frame.y));
        let instance = transaction.create_instance(component, pending.parent, position)?;
        self.layer_nodes
            .entry(layer.do_object_id.clone())
            .or_default()
            .push(instance);
        transaction.rename(instance, name.as_str())?;
        transaction.set_source(instance, Some(source_metadata(&layer.do_object_id)))?;
        let transform = Transform::new(
            to_f32(layer.frame.x),
            to_f32(layer.frame.y),
            to_dimension(layer.frame.width),
            to_dimension(layer.frame.height),
        )
        .with_rotation(to_f32(-layer.rotation.unwrap_or(0.0)));
        transaction.set_transform(instance, transform)?;
        transaction.set_visible(instance, layer.is_visible.unwrap_or(true))?;
        transaction.set_locked(instance, layer.is_locked.unwrap_or(false))?;
        transaction.set_clip_content(instance, false)?;
        let style = layer.style.as_ref();
        let context = style.and_then(|style| style.context_settings.as_ref());
        transaction.set_opacity(
            instance,
            context
                .and_then(|context| context.opacity)
                .map_or(1.0, |opacity| clamp_unit(opacity, 1.0)),
        )?;
        let blend = context.map_or(BlendMode::Normal, |context| blend_mode(context.blend_mode));
        if blend != BlendMode::Normal {
            transaction.set_blend_mode(instance, blend)?;
        }
        if !self
            .include_background
            .get(symbol_id)
            .copied()
            .unwrap_or(false)
        {
            transaction.set_fills(instance, Vec::new())?;
        }
        if let Some(shared) = layer.shared_style_id.as_deref() {
            transaction.set_plugin_value(
                instance,
                "sketch.sharedStyleID",
                DataValue::String(shared.to_owned()),
            )?;
        }
        self.apply_overrides(transaction, instance, &layer.override_values)?;
        let siblings = transaction
            .document()
            .children(pending.parent)
            .map_or(0, <[NodeId]>::len);
        let target = usize::try_from(pending.index).unwrap_or(usize::MAX);
        if target < siblings {
            transaction.reorder(instance, target)?;
        }
        Ok(())
    }

    fn apply_overrides(
        &mut self,
        transaction: &mut Transaction<'_>,
        instance: NodeId,
        overrides: &[OverrideValue],
    ) -> Result<(), IoError> {
        let mut parsed = Vec::new();
        for override_value in overrides {
            let Some((path, property)) = parse_override_name(&override_value.override_name) else {
                continue;
            };
            parsed.push((path, property, override_value));
        }
        parsed
            .sort_by_key(|(path, property, _)| (usize::from(*property != "symbolID"), path.len()));
        for (path, property, override_value) in parsed {
            let Some(value) = override_value.value.as_ref() else {
                continue;
            };
            let Some(target) =
                self.resolve_override_target(transaction.document(), instance, &path)
            else {
                continue;
            };
            self.apply_override(transaction, target, property, value)?;
        }
        Ok(())
    }

    fn resolve_override_target(
        &self,
        document: &Document,
        instance: NodeId,
        path: &[String],
    ) -> Option<NodeId> {
        let mut current = instance;
        for segment in path {
            let candidates = self.layer_nodes.get(segment)?;
            let found = document.subtree_preorder(current).skip(1).find(|id| {
                document.get(*id).is_some_and(|node| {
                    candidates.contains(id)
                        || node
                            .source_id
                            .is_some_and(|source| candidates.contains(&source))
                })
            })?;
            current = found;
        }
        Some(current)
    }

    fn apply_override(
        &mut self,
        transaction: &mut Transaction<'_>,
        target: NodeId,
        property: &str,
        value: &OverrideValueData,
    ) -> Result<(), IoError> {
        if let Some(index) = fill_override_index(property)
            && let OverrideValueData::Object(object) = value
            && let Some(color) = override_color(object)
        {
            self.apply_color_fill(transaction, target, index, &color)?;
            return Ok(());
        }
        match property {
            "stringValue" => {
                if let OverrideValueData::String(text) = value {
                    self.check_string_len(text)?;
                    let is_text = transaction
                        .document()
                        .get(target)
                        .is_some_and(|node| node.kind.supports_text());
                    if is_text {
                        transaction.set_text_content(target, text.as_str())?;
                    }
                }
            }
            "symbolID" => {
                if let OverrideValueData::String(symbol) = value {
                    if symbol.is_empty() {
                        transaction.set_visible(target, false)?;
                    } else if transaction
                        .document()
                        .get(target)
                        .is_some_and(|node| node.kind == NodeKind::Instance)
                        && let Some(component) = self.components.get(symbol).copied()
                    {
                        transaction.swap_instance(target, component)?;
                    }
                }
            }
            "image" => {
                if let OverrideValueData::Object(object) = value
                    && object.class != "color"
                {
                    let reference = ImageReference {
                        reference: object.reference.clone(),
                        data: object.data.clone(),
                    };
                    if let Some(image_ref) = self.image_reference(&reference) {
                        let current = transaction
                            .document()
                            .get(target)
                            .map(|node| node.fills.clone())
                            .unwrap_or_default();
                        let mut changed = false;
                        let fills = current
                            .into_iter()
                            .map(|mut paint| {
                                if let PaintKind::Image(image) = &mut paint.kind {
                                    image.image_ref = SmolStr::new(image_ref.as_str());
                                    changed = true;
                                }
                                paint
                            })
                            .collect();
                        if changed {
                            transaction.set_fills(target, fills)?;
                        }
                    }
                }
            }
            "fillColor" | "textColor" => {
                if let OverrideValueData::Object(object) = value
                    && let Some(color) = override_color(object)
                {
                    self.apply_color_fill(transaction, target, 0, &color)?;
                }
            }
            "layerStyle" => {
                if let OverrideValueData::String(style_id) = value
                    && let Some(shared) = self.layer_styles.get(style_id).cloned()
                {
                    self.apply_layer_style(transaction, target, &shared.value)?;
                }
            }
            "textStyle" => {
                if let OverrideValueData::String(style_id) = value
                    && let Some(shared) = self.text_styles.get(style_id).cloned()
                {
                    self.apply_text_style(transaction, target, &shared.value)?;
                }
            }
            "isVisible" => {
                let visible = match value {
                    OverrideValueData::Bool(flag) => Some(*flag),
                    OverrideValueData::String(text) => Some(text != "false"),
                    OverrideValueData::Number(number) => Some(*number != 0.0),
                    _ => None,
                };
                if let Some(visible) = visible {
                    transaction.set_visible(target, visible)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn apply_color_fill(
        &self,
        transaction: &mut Transaction<'_>,
        target: NodeId,
        index: usize,
        color: &ColorValue,
    ) -> Result<(), IoError> {
        let Some(node) = transaction.document().get(target) else {
            return Ok(());
        };
        let Some(existing) = node.fills.get(index) else {
            return Ok(());
        };
        let visible = existing.visible;
        let mut fills = node.fills.clone();
        let mut paint = solid_paint(color).paint;
        paint.visible = visible;
        fills[index] = paint;
        let key = fill_color_key(index);
        let mut bindings = node.bound_variables.clone();
        bindings.remove(key.as_str());
        if let Some(variable) = color
            .swatch_id
            .as_deref()
            .and_then(|swatch| self.swatches.get(swatch))
        {
            bindings.insert(SmolStr::new(key), variable.clone());
        }
        transaction.set_fills(target, fills)?;
        transaction.set_bound_variables(target, bindings)?;
        Ok(())
    }

    fn apply_layer_style(
        &self,
        transaction: &mut Transaction<'_>,
        target: NodeId,
        style: &Style,
    ) -> Result<(), IoError> {
        let Some(node) = transaction.document().get(target) else {
            return Ok(());
        };
        let width = node.transform.width;
        let height = node.transform.height;
        let mut converted = self.convert_style(Some(style), width, height)?;
        if !converted.fills.is_empty() {
            transaction.set_fills(target, std::mem::take(&mut converted.fills))?;
        }
        if !converted.strokes.is_empty() {
            transaction.set_strokes(target, std::mem::take(&mut converted.strokes))?;
        }
        if !converted.effects.is_empty() {
            transaction.set_effects(target, std::mem::take(&mut converted.effects))?;
        }
        transaction.set_opacity(target, converted.opacity)?;
        if converted.blend != BlendMode::Normal {
            transaction.set_blend_mode(target, converted.blend)?;
        }
        let mut bindings = BTreeMap::new();
        for (index, swatch) in converted.fill_swatches.iter().enumerate() {
            self.bind_swatch(&mut bindings, fill_color_key(index), swatch.as_deref());
        }
        for (index, swatch) in converted.stroke_swatches.iter().enumerate() {
            self.bind_swatch(&mut bindings, stroke_color_key(index), swatch.as_deref());
        }
        if !bindings.is_empty() {
            transaction.set_bound_variables(target, bindings)?;
        }
        Ok(())
    }

    fn apply_text_style(
        &self,
        transaction: &mut Transaction<'_>,
        target: NodeId,
        style: &Style,
    ) -> Result<(), IoError> {
        let (payload, old_bindings) = {
            let Some(node) = transaction.document().get(target) else {
                return Ok(());
            };
            if node.kind != NodeKind::Text {
                return Ok(());
            }
            let Some(text_style) = style.text_style.as_ref() else {
                return Ok(());
            };
            let Some(attributes) = text_style.encoded_attributes.as_ref() else {
                return Ok(());
            };
            let mut payload = node
                .text
                .as_deref()
                .cloned()
                .unwrap_or_else(|| TextPayload::with_content(String::new()));
            apply_text_attributes(
                &mut payload,
                attributes,
                &self.fonts,
                text_style.vertical_alignment,
            )?;
            let color = attributes.color_attribute.as_ref().map(solid_paint);
            (payload, (color, node.bound_variables.clone()))
        };
        let (color, old_bindings) = old_bindings;
        transaction.set_text(target, payload)?;
        if let Some(color) = color {
            transaction.set_fills(target, vec![color.paint])?;
            let mut bindings = old_bindings;
            bindings.remove("fills.0.color");
            if let Some(variable) = color
                .swatch_id
                .as_deref()
                .and_then(|swatch| self.swatches.get(swatch))
            {
                bindings.insert(SmolStr::new("fills.0.color"), variable.clone());
            }
            transaction.set_bound_variables(target, bindings)?;
        }
        Ok(())
    }
}

impl PendingInstance {
    fn symbol_id(&self) -> &str {
        self.layer.symbol_id.as_deref().unwrap_or("")
    }
}

fn configurable_container(class: &str) -> bool {
    matches!(
        class,
        "group" | "artboard" | "symbolMaster" | "shapeGroup" | "frame"
    )
}

fn source_metadata(external_id: &str) -> SourceMetadata {
    SourceMetadata {
        format: SmolStr::new("sketch"),
        external_id: Some(SmolStr::new(external_id)),
        raw: None,
    }
}

fn layer_kind(layer: &RawLayer) -> Option<NodeKind> {
    let kind = match layer.class.as_str() {
        "group" | "frame" => {
            if layer.group_behavior == Some(1) || layer.class == "frame" {
                NodeKind::Frame
            } else {
                NodeKind::Group
            }
        }
        "artboard" => NodeKind::Frame,
        "bitmap" | "rectangle" => NodeKind::Rectangle,
        "oval" => {
            if layer.edited == Some(true) {
                NodeKind::Vector
            } else {
                NodeKind::Ellipse
            }
        }
        "shapePath" | "star" | "polygon" | "triangle" => NodeKind::Vector,
        "shapeGroup" => NodeKind::BooleanOperation,
        "text" => NodeKind::Text,
        "symbolMaster" => NodeKind::Component,
        "symbolInstance" => NodeKind::Instance,
        _ => return None,
    };
    Some(kind)
}

fn solid_paint(color: &ColorValue) -> StylePaint {
    let alpha = clamp_unit(color.alpha, 1.0);
    let rgb = Color::new(
        clamp_unit(color.red, 0.0),
        clamp_unit(color.green, 0.0),
        clamp_unit(color.blue, 0.0),
        1.0,
    );
    StylePaint {
        paint: Paint {
            kind: PaintKind::Solid(rgb),
            opacity: alpha,
            visible: true,
        },
        swatch_id: color.swatch_id.clone(),
    }
}

fn graph_color(color: &ColorValue) -> Color {
    Color::new(
        clamp_unit(color.red, 0.0),
        clamp_unit(color.green, 0.0),
        clamp_unit(color.blue, 0.0),
        clamp_unit(color.alpha, 1.0),
    )
}

fn clamp_unit(value: f64, fallback: f64) -> f32 {
    if value.is_finite() {
        to_f32(value.clamp(0.0, 1.0))
    } else {
        to_f32(fallback.clamp(0.0, 1.0))
    }
}

fn blend_mode(mode: i64) -> BlendMode {
    match mode {
        1 => BlendMode::Darken,
        2 => BlendMode::Multiply,
        3 => BlendMode::ColorBurn,
        4 => BlendMode::Lighten,
        5 => BlendMode::Screen,
        6 => BlendMode::ColorDodge,
        7 => BlendMode::Overlay,
        8 => BlendMode::SoftLight,
        9 => BlendMode::HardLight,
        10 => BlendMode::Difference,
        11 => BlendMode::Exclusion,
        12 => BlendMode::Hue,
        13 => BlendMode::Saturation,
        14 => BlendMode::Color,
        15 => BlendMode::Luminosity,
        16 => BlendMode::ColorBurn,
        17 => BlendMode::ColorDodge,
        _ => BlendMode::Normal,
    }
}

fn parse_point(text: &str) -> (f64, f64) {
    let trimmed = text.trim();
    let Some(inner) = trimmed
        .strip_prefix('{')
        .and_then(|value| value.strip_suffix('}'))
    else {
        return (0.0, 0.0);
    };
    let mut parts = inner.split(',');
    let x = parts
        .next()
        .and_then(|part| part.trim().parse::<f64>().ok())
        .filter(|value| value.is_finite())
        .unwrap_or(0.0);
    let y = parts
        .next()
        .and_then(|part| part.trim().parse::<f64>().ok())
        .filter(|value| value.is_finite())
        .unwrap_or(0.0);
    (x, y)
}

fn shadow_effect(shadow: &Shadow, inner: bool) -> Effect {
    let color = shadow
        .color
        .as_ref()
        .map_or(Color::new(0.0, 0.0, 0.0, 1.0), graph_color);
    let box_shadow = BoxShadow {
        color,
        offset: Point::new(
            to_f32(shadow.offset_x.unwrap_or(0.0)),
            to_f32(shadow.offset_y.unwrap_or(0.0)),
        ),
        blur: non_negative(shadow.blur_radius, 0.0),
        spread: to_f32(shadow.spread.unwrap_or(0.0)),
        visible: shadow.is_enabled.unwrap_or(true),
    };
    if inner {
        Effect::InnerShadow(box_shadow)
    } else {
        Effect::DropShadow(box_shadow)
    }
}

fn blur_effect(blur: &SketchBlur) -> Option<Effect> {
    let kind = match blur.r#type.unwrap_or(0) {
        0 => Effect::LayerBlur(Blur {
            radius: non_negative(blur.radius, 0.0) * 2.0,
            visible: blur.is_enabled.unwrap_or(true),
        }),
        3 => Effect::BackgroundBlur(Blur {
            radius: non_negative(blur.radius, 0.0) * 2.0,
            visible: blur.is_enabled.unwrap_or(true),
        }),
        _ => return None,
    };
    Some(kind)
}

fn non_negative(value: Option<f64>, fallback: f32) -> f32 {
    match value {
        Some(value) if value.is_finite() => to_f32(value.max(0.0)),
        _ => fallback,
    }
}

fn corner_radii(layer: &RawLayer, style: Option<&Style>) -> CornerRadii {
    if layer.class == "bitmap" {
        return CornerRadii {
            top_left: non_negative(layer.top_left_corner_radius, 0.0),
            top_right: non_negative(layer.top_right_corner_radius, 0.0),
            bottom_right: non_negative(layer.bottom_right_corner_radius, 0.0),
            bottom_left: non_negative(layer.bottom_left_corner_radius, 0.0),
        };
    }
    if let Some(corners) = style.and_then(|style| style.corners.as_ref()) {
        return radii_from_slice(&corners.radii);
    }
    if layer.class == "rectangle" {
        if let Some(points) = layer.points.as_ref()
            && points.len() == 4
        {
            return CornerRadii {
                top_left: non_negative(points[0].corner_radius, 0.0),
                top_right: non_negative(points[1].corner_radius, 0.0),
                bottom_right: non_negative(points[2].corner_radius, 0.0),
                bottom_left: non_negative(points[3].corner_radius, 0.0),
            };
        }
        return CornerRadii::uniform(non_negative(layer.fixed_radius, 0.0));
    }
    CornerRadii::default()
}

fn radii_from_slice(radii: &[f64]) -> CornerRadii {
    if radii.len() >= 4 {
        CornerRadii {
            top_left: non_negative(radii.first().copied(), 0.0),
            top_right: non_negative(radii.get(1).copied(), 0.0),
            bottom_right: non_negative(radii.get(2).copied(), 0.0),
            bottom_left: non_negative(radii.get(3).copied(), 0.0),
        }
    } else if let Some(first) = radii.first().copied() {
        CornerRadii::uniform(non_negative(Some(first), 0.0))
    } else {
        CornerRadii::default()
    }
}

fn stack_layout(layer: &RawLayer) -> Option<AutoLayout> {
    let layout = layer.group_layout.as_ref()?;
    if layout.class != "MSImmutableFlexGroupLayout" {
        return None;
    }
    let horizontal = match layout.flex_direction.unwrap_or(0) {
        0 => true,
        1 => false,
        _ => return None,
    };
    let primary_align = match layout.justify_content.unwrap_or(0) {
        0 => PrimaryAxisAlign::Min,
        1 => PrimaryAxisAlign::Center,
        2 => PrimaryAxisAlign::Max,
        3 => PrimaryAxisAlign::SpaceBetween,
        _ => return None,
    };
    let counter_align = match layout.align_items.unwrap_or(0) {
        0 => CounterAxisAlign::Min,
        1 => CounterAxisAlign::Center,
        2 => CounterAxisAlign::Max,
        3 => CounterAxisAlign::Stretch,
        _ => return None,
    };
    let wraps = layout.wrapping_enabled.unwrap_or(false);
    let align_content = layout.align_content.unwrap_or(0);
    if wraps {
        let lines_follow = align_content == 3
            || match align_content {
                0 => matches!(
                    counter_align,
                    CounterAxisAlign::Min | CounterAxisAlign::Stretch
                ),
                1 => counter_align == CounterAxisAlign::Center,
                2 => counter_align == CounterAxisAlign::Max,
                _ => false,
            };
        if !lines_follow || layout.cross_axis_gutter_gap.unwrap_or(0.0) < 0.0 {
            return None;
        }
    }
    let mode = if horizontal {
        LayoutMode::Horizontal
    } else {
        LayoutMode::Vertical
    };
    let along = if horizontal {
        layer.horizontal_sizing
    } else {
        layer.vertical_sizing
    };
    let across = if horizontal {
        layer.vertical_sizing
    } else {
        layer.horizontal_sizing
    };
    let horizontal_sizing = if along == Some(1) {
        SizingMode::Hug
    } else {
        SizingMode::Fixed
    };
    let vertical_sizing = if across == Some(1) {
        SizingMode::Hug
    } else {
        SizingMode::Fixed
    };
    let cross_gap = if wraps {
        non_negative(layout.cross_axis_gutter_gap, 0.0)
    } else {
        0.0
    };
    Some(AutoLayout {
        mode,
        gap: non_negative(layout.all_gutters_gap, 0.0),
        row_gap: cross_gap,
        column_gap: cross_gap,
        padding: Padding {
            top: non_negative(layer.top_padding, 0.0),
            right: non_negative(layer.right_padding, 0.0),
            bottom: non_negative(layer.bottom_padding, 0.0),
            left: non_negative(layer.left_padding, 0.0),
        },
        primary_align,
        counter_align,
        wrap: wraps,
        horizontal_sizing,
        vertical_sizing,
        ..AutoLayout::default()
    })
}

fn text_auto_resize(layer: &RawLayer) -> TextAutoResize {
    if let Some(behaviour) = layer.text_behaviour {
        return match behaviour {
            0 => TextAutoResize::WidthAndHeight,
            1 => TextAutoResize::Height,
            _ => TextAutoResize::None,
        };
    }
    let fits_width = layer.horizontal_sizing == Some(1);
    let fits_height = layer.vertical_sizing == Some(1);
    if fits_width && fits_height {
        TextAutoResize::WidthAndHeight
    } else if fits_height {
        TextAutoResize::Height
    } else {
        TextAutoResize::None
    }
}

fn parse_font_style(style: &str) -> (u16, bool) {
    let lower = style.to_ascii_lowercase();
    let italic = lower.contains("italic") || lower.contains("oblique");
    let normalized: String = lower
        .replace("italic", "")
        .replace("oblique", "")
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    let weight = numeric_weight(&normalized).unwrap_or_else(|| {
        const ALIASES: &[(&str, u16)] = &[
            ("extrabold", 800),
            ("ultrabold", 800),
            ("semibold", 600),
            ("demibold", 600),
            ("extralight", 200),
            ("ultralight", 200),
            ("extrathin", 100),
            ("ultrathin", 100),
            ("hairline", 100),
            ("black", 900),
            ("heavy", 900),
            ("medium", 500),
            ("thin", 100),
            ("light", 300),
            ("bold", 700),
            ("regular", 400),
            ("normal", 400),
            ("book", 400),
            ("roman", 400),
            ("plain", 400),
        ];
        ALIASES
            .iter()
            .find(|(name, _)| normalized.contains(name))
            .map_or(400, |(_, weight)| *weight)
    });
    (weight, italic)
}

fn numeric_weight(normalized: &str) -> Option<u16> {
    let bytes = normalized.as_bytes();
    for window in bytes.windows(3) {
        if window[0].is_ascii_digit() && window[0] != b'0' && window[1] == b'0' && window[2] == b'0'
        {
            return Some(u16::from(window[0] - b'0') * 100);
        }
    }
    None
}

fn apply_text_attributes(
    payload: &mut TextPayload,
    attributes: &TextAttributes,
    fonts: &BTreeMap<String, String>,
    vertical_alignment: Option<i64>,
) -> Result<(), IoError> {
    let font = attributes.font_attribute.as_ref();
    let postscript = font
        .and_then(|font| font.attributes.name.as_deref())
        .unwrap_or("Inter");
    let (family, weight, italic) = resolve_font_from_map(fonts, postscript);
    payload.font_family = SmolStr::new(family);
    payload.font_weight = weight;
    payload.italic = italic;
    payload.font_size = font
        .and_then(|font| font.attributes.size)
        .filter(|size| size.is_finite() && *size > 0.0)
        .map_or(payload.font_size, to_f32);
    payload.letter_spacing = attributes
        .kerning
        .filter(|value| value.is_finite())
        .map_or(0.0, to_f32);
    payload.line_height = attributes
        .paragraph_style
        .as_ref()
        .and_then(|paragraph| paragraph.maximum_line_height)
        .filter(|height| height.is_finite() && *height > 0.0)
        .map(to_f32);
    payload.align = match attributes
        .paragraph_style
        .as_ref()
        .and_then(|paragraph| paragraph.alignment)
    {
        Some(1) => TextAlign::Right,
        Some(2) => TextAlign::Center,
        Some(3) => TextAlign::Justified,
        _ => TextAlign::Left,
    };
    payload.vertical_align = match vertical_alignment.or(attributes.vertical_alignment_key) {
        Some(1) => VerticalAlign::Center,
        Some(2) => VerticalAlign::Bottom,
        _ => VerticalAlign::Top,
    };
    Ok(())
}

fn resolve_font_from_map(
    fonts: &BTreeMap<String, String>,
    postscript: &str,
) -> (String, u16, bool) {
    let Some(family) = fonts.get(postscript) else {
        return (postscript.to_owned(), 400, false);
    };
    let prefix = format!("{}-", family.replace(' ', ""));
    match postscript.strip_prefix(&prefix) {
        Some(style) => {
            let (weight, italic) = parse_font_style(style);
            (family.clone(), weight, italic)
        }
        None => (family.clone(), 400, false),
    }
}

fn parse_override_name(name: &str) -> Option<(Vec<String>, &str)> {
    let split = name.find('_')?;
    if split == 0 {
        return None;
    }
    let path = name[..split]
        .split('/')
        .filter(|segment| !segment.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if path.is_empty() {
        return None;
    }
    Some((path, &name[split + 1..]))
}

fn fill_override_index(property: &str) -> Option<usize> {
    property
        .strip_prefix("color:fill-")
        .and_then(|index| index.parse::<usize>().ok())
}

fn override_color(object: &OverrideObject) -> Option<ColorValue> {
    if object.class != "color" {
        return None;
    }
    Some(ColorValue {
        red: object.red,
        green: object.green,
        blue: object.blue,
        alpha: object.alpha,
        swatch_id: object.swatch_id.clone(),
    })
}

fn border_swatch(border: &Border) -> Option<String> {
    if border.fill_type == 0 {
        border
            .color
            .as_ref()
            .and_then(|color| color.swatch_id.clone())
    } else {
        None
    }
}
