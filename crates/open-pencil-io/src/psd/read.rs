//! PSD/PSB import into an `open-pencil-graph::Document`.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use ag_psd::psd::{
    self as psd, BlendMode as PsdBlendMode, Layer, LayerVectorMask, PixelData, ReadOptions,
    VectorContent,
};
use ag_psd::{get_layer_image_data, get_layer_mask_image_data, read_psd as read_ag_psd};
use open_pencil_graph::{
    BlendMode, Color, DataValue, Document, DocumentKind, ImagePaint, ImageScaleMode, NodeKind,
    Paint, PaintKind, Stroke, TextAlign, TextAutoResize, TextPayload, TextWrap, Transform,
    VerticalAlign,
};
use rayon::prelude::*;
use smol_str::SmolStr;

use super::assets;
use super::convert::{self, PSD_META_KEY};
use crate::{IoError, IoLimits, SVG_FILL_RULE_PLUGIN_KEY, SVG_PATH_PLUGIN_KEY};

const PSD_SIGNATURE: &[u8; 4] = b"8BPS";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Header {
    version: u16,
    width: u32,
    height: u32,
    depth: u16,
    color_mode: u16,
}

fn parse_header(bytes: &[u8], limits: &IoLimits) -> Result<Header, IoError> {
    if bytes.len() < 26 {
        return Err(IoError::InvalidPsd("truncated header"));
    }
    if bytes.get(..4) != Some(PSD_SIGNATURE.as_slice()) {
        return Err(IoError::InvalidPsd("missing 8BPS signature"));
    }
    let version = u16::from_be_bytes([bytes[4], bytes[5]]);
    if !matches!(version, 1 | 2) {
        return Err(IoError::InvalidPsd("unsupported PSD version"));
    }
    let height = u32::from_be_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]);
    let width = u32::from_be_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]);
    let depth = u16::from_be_bytes([bytes[22], bytes[23]]);
    let color_mode = u16::from_be_bytes([bytes[24], bytes[25]]);
    let max_dimension = if version == 1 { 30_000 } else { 300_000 };
    if width == 0 || height == 0 || width > max_dimension || height > max_dimension {
        return Err(IoError::InvalidPsd("invalid canvas size"));
    }
    let pixels = u64::from(width) * u64::from(height);
    if pixels > limits.max_psd_pixels {
        return Err(IoError::LimitExceeded {
            kind: "psd pixels",
            limit: limits.max_psd_pixels,
            actual: pixels,
        });
    }
    if !matches!(depth, 1 | 8 | 16 | 32) {
        return Err(IoError::InvalidPsd("unsupported bit depth"));
    }
    Ok(Header {
        version,
        width,
        height,
        depth,
        color_mode,
    })
}

/// Reads PSD/PSB bytes into a document.
pub(crate) fn read_psd(bytes: &[u8], limits: &IoLimits) -> Result<Document, IoError> {
    let header = parse_header(bytes, limits)?;
    if matches!(header.color_mode, 0..=3) {
        read_with_ag_psd(bytes, header, limits)
    } else {
        read_with_effectcraft(bytes, header, limits)
    }
}

fn ag_error(error: ag_psd::ReadError) -> IoError {
    match error {
        ag_psd::ReadError::ExceededMemoryLimit { .. } => IoError::LimitExceeded {
            kind: "psd decoded bitmap bytes",
            limit: 0,
            actual: 0,
        },
        ag_psd::ReadError::InvalidBoxSize { .. } => IoError::InvalidPsd("invalid layer bounds"),
        ag_psd::ReadError::UnexpectedEndOfBuffer
        | ag_psd::ReadError::ReadingPastEndOfFile
        | ag_psd::ReadError::SectionExceedsFileSize => IoError::InvalidPsd("truncated PSD data"),
        ag_psd::ReadError::InvalidSignature { .. } => IoError::InvalidPsd("invalid PSD signature"),
        ag_psd::ReadError::SizeTooLarge => IoError::InvalidPsd("PSD section is too large"),
        ag_psd::ReadError::StrictViolation(_) => {
            IoError::InvalidPsd("malformed or unsupported PSD content")
        }
    }
}

fn normalize_ag_psd_input(bytes: &[u8]) -> Cow<'_, [u8]> {
    const PATTERN: &[u8; 8] = b"8BIMvmsk";
    if !bytes.windows(PATTERN.len()).any(|window| window == PATTERN) {
        return Cow::Borrowed(bytes);
    }
    let mut owned = bytes.to_vec();
    let mut search_from = 0usize;
    while let Some(relative) = owned.get(search_from..).and_then(|tail| {
        tail.windows(PATTERN.len())
            .position(|window| window == PATTERN)
    }) {
        let position = search_from.saturating_add(relative);
        if let Some(key) = owned.get_mut(position + 4..position + 8) {
            key.copy_from_slice(b"vsms");
        }
        search_from = position.saturating_add(PATTERN.len());
    }
    Cow::Owned(owned)
}

fn read_with_ag_psd(bytes: &[u8], header: Header, limits: &IoLimits) -> Result<Document, IoError> {
    let memory_limit = usize::try_from(limits.max_total_assets_bytes).unwrap_or(usize::MAX);
    let options = ReadOptions {
        use_raw_data: Some(true),
        skip_thumbnail: Some(true),
        total_memory_limit: Some(memory_limit),
        ..ReadOptions::default()
    };
    let normalized = normalize_ag_psd_input(bytes);
    let psd_bytes = normalized.as_ref();
    let psd = read_ag_psd(psd_bytes, &options).map_err(ag_error)?;
    let width = psd.width.round();
    let height = psd.height.round();
    let channels = psd.channels;
    let has_layers = psd.children.is_some();
    if !width.is_finite()
        || !height.is_finite()
        || width <= 0.0
        || height <= 0.0
        || width > f64::from(header.width)
        || height > f64::from(header.height)
    {
        return Err(IoError::InvalidPsd("invalid document dimensions"));
    }
    let root_layers = psd.children.unwrap_or_default();
    let mut layer_count = 0usize;
    validate_layer_tree(&root_layers, 1, limits, &mut layer_count)?;
    let mut pixel_layers = Vec::new();
    collect_pixel_layers(&root_layers, &mut pixel_layers);
    let prepared: Vec<Result<Option<EncodedLayerPixels>, IoError>> = pixel_layers
        .par_iter()
        .map(|layer| decode_layer_pixels_encoded(layer, limits))
        .collect();
    let mut state = BuildState::new(limits);
    let mut pixel_keys: HashMap<usize, PreparedPixels> = HashMap::with_capacity(pixel_layers.len());
    for (layer, prepared) in pixel_layers.iter().zip(prepared) {
        if let Some(encoded) = prepared? {
            let pixels = u64::from(encoded.prepared.width) * u64::from(encoded.prepared.height);
            state.add_prepared_asset(encoded.prepared.key.clone(), encoded.png, pixels)?;
            for (extra_key, extra_png) in encoded.extras {
                state.add_prepared_asset(extra_key, extra_png, 0)?;
            }
            pixel_keys.insert(*layer as *const Layer as usize, encoded.prepared);
        }
    }
    let mut children = build_ag_layers(&root_layers, &mut state, &pixel_keys)?;
    if children.is_empty()
        && let Some(pixels) = read_ag_composite(psd_bytes, limits, memory_limit)?
    {
        children.push(composite_layer(&pixels, &mut state)?);
    }
    let built = BuiltDocument {
        name: SmolStr::new("PSD"),
        width: width as f32,
        height: height as f32,
        children,
        document_meta: convert::meta_object([
            ("format", DataValue::String(String::from("psd"))),
            ("version", DataValue::Number(f64::from(header.version))),
            (
                "bits_per_channel",
                DataValue::Number(f64::from(header.depth)),
            ),
            (
                "color_mode",
                DataValue::String(
                    match header.color_mode {
                        0 => "bitmap",
                        1 => "grayscale",
                        2 => "indexed",
                        3 => "rgb",
                        _ => "unknown",
                    }
                    .to_owned(),
                ),
            ),
            ("channels", DataValue::Number(channels.unwrap_or(3.0))),
            ("has_layers", DataValue::Bool(has_layers)),
        ]),
        assets: state.assets,
    };
    materialize(built)
}

fn read_ag_composite(
    bytes: &[u8],
    limits: &IoLimits,
    memory_limit: usize,
) -> Result<Option<PixelData>, IoError> {
    let options = ReadOptions {
        skip_layer_image_data: Some(true),
        use_image_data: Some(true),
        skip_thumbnail: Some(true),
        total_memory_limit: Some(memory_limit),
        ..ReadOptions::default()
    };
    let psd = read_ag_psd(bytes, &options).map_err(ag_error)?;
    let pixels = psd.image_data.or(psd.canvas);
    if let Some(pixels) = &pixels {
        let count = u64::from(pixels.width) * u64::from(pixels.height);
        if count > limits.max_psd_pixels {
            return Err(IoError::LimitExceeded {
                kind: "psd pixels",
                limit: limits.max_psd_pixels,
                actual: count,
            });
        }
    }
    Ok(pixels)
}

fn composite_layer(pixels: &PixelData, state: &mut BuildState<'_>) -> Result<BuiltLayer, IoError> {
    let key = state.add_asset(pixels.width, pixels.height, &pixels.data)?;
    Ok(BuiltLayer {
        name: SmolStr::new("Composite"),
        kind: NodeKind::Rectangle,
        bounds: Bounds {
            left: 0.0,
            top: 0.0,
            right: pixels.width as f32,
            bottom: pixels.height as f32,
        },
        visible: true,
        locked: false,
        opacity: 1.0,
        blend: BlendMode::Normal,
        fills: vec![Paint {
            kind: PaintKind::Image(ImagePaint {
                image_ref: key,
                scale_mode: ImageScaleMode::Fill,
                adjustments: open_pencil_graph::ImageAdjustments::IDENTITY,
            }),
            opacity: 1.0,
            visible: true,
        }],
        strokes: Vec::new(),
        effects: Vec::new(),
        text: None,
        plugin_data: plugin_map(vec![
            ("source", DataValue::String(String::from("psd"))),
            ("kind", DataValue::String(String::from("raster"))),
        ]),
        source_id: None,
        rotation: 0.0,
        children: Vec::new(),
    })
}

fn validate_layer_tree(
    layers: &[Layer],
    depth: usize,
    limits: &IoLimits,
    count: &mut usize,
) -> Result<(), IoError> {
    let depth_limit = u64::try_from(limits.max_psd_depth).unwrap_or(u64::MAX);
    if u64::try_from(depth).unwrap_or(u64::MAX) > depth_limit {
        return Err(IoError::LimitExceeded {
            kind: "psd layer depth",
            limit: depth_limit,
            actual: u64::try_from(depth).unwrap_or(u64::MAX),
        });
    }
    for layer in layers {
        *count = count.saturating_add(1);
        if *count > limits.max_psd_layers {
            return Err(IoError::LimitExceeded {
                kind: "psd layers",
                limit: u64::try_from(limits.max_psd_layers).unwrap_or(u64::MAX),
                actual: u64::try_from(*count).unwrap_or(u64::MAX),
            });
        }
        if let Some(children) = &layer.children {
            validate_layer_tree(children, depth + 1, limits, count)?;
        }
    }
    Ok(())
}

struct BuildState<'a> {
    limits: &'a IoLimits,
    assets: Vec<(SmolStr, Vec<u8>)>,
    asset_names: HashMap<String, ()>,
    total_asset_bytes: u64,
    decoded_pixels: u64,
}

impl<'a> BuildState<'a> {
    fn new(limits: &'a IoLimits) -> Self {
        Self {
            limits,
            assets: Vec::new(),
            asset_names: HashMap::new(),
            total_asset_bytes: 0,
            decoded_pixels: 0,
        }
    }

    fn add_prepared_asset(
        &mut self,
        key: SmolStr,
        png: Vec<u8>,
        pixels: u64,
    ) -> Result<(), IoError> {
        let count = self.decoded_pixels.saturating_add(pixels);
        if count > self.limits.max_psd_pixels {
            return Err(IoError::LimitExceeded {
                kind: "psd total pixels",
                limit: self.limits.max_psd_pixels,
                actual: count,
            });
        }
        self.decoded_pixels = count;
        if self.asset_names.contains_key(key.as_str()) {
            return Ok(());
        }
        if self.assets.len() >= self.limits.max_assets {
            return Err(IoError::LimitExceeded {
                kind: "assets",
                limit: u64::try_from(self.limits.max_assets).unwrap_or(u64::MAX),
                actual: u64::try_from(self.assets.len().saturating_add(1)).unwrap_or(u64::MAX),
            });
        }
        let len = u64::try_from(png.len()).unwrap_or(u64::MAX);
        if len > u64::try_from(self.limits.max_asset_bytes).unwrap_or(u64::MAX) {
            return Err(IoError::LimitExceeded {
                kind: "asset bytes",
                limit: u64::try_from(self.limits.max_asset_bytes).unwrap_or(u64::MAX),
                actual: len,
            });
        }
        let total = self.total_asset_bytes.saturating_add(len);
        if total > self.limits.max_total_assets_bytes {
            return Err(IoError::LimitExceeded {
                kind: "total assets bytes",
                limit: self.limits.max_total_assets_bytes,
                actual: total,
            });
        }
        self.total_asset_bytes = total;
        self.asset_names.insert(key.to_string(), ());
        self.assets.push((key, png));
        Ok(())
    }

    fn add_asset(&mut self, width: u32, height: u32, pixels: &[u8]) -> Result<SmolStr, IoError> {
        let (key, png) = assets::encode_png(width, height, pixels)?;
        let key_string = key.clone();
        let pixel_count = u64::from(width) * u64::from(height);
        self.add_prepared_asset(SmolStr::new(key.as_str()), png, pixel_count)?;
        Ok(SmolStr::new(key_string.as_str()))
    }
}

#[derive(Debug)]
struct BuiltLayer {
    name: SmolStr,
    kind: NodeKind,
    bounds: Bounds,
    visible: bool,
    locked: bool,
    opacity: f32,
    blend: BlendMode,
    fills: Vec<Paint>,
    strokes: Vec<Stroke>,
    effects: Vec<open_pencil_graph::Effect>,
    text: Option<Box<TextPayload>>,
    plugin_data: open_pencil_graph::PluginData,
    source_id: Option<String>,
    rotation: f32,
    children: Vec<Self>,
}

#[derive(Debug, Clone, Copy)]
struct Bounds {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl Bounds {
    fn width(self) -> f32 {
        (self.right - self.left).max(0.0)
    }

    fn height(self) -> f32 {
        (self.bottom - self.top).max(0.0)
    }

    fn union(self, other: Self) -> Self {
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }
}

struct BuiltDocument {
    name: SmolStr,
    width: f32,
    height: f32,
    children: Vec<BuiltLayer>,
    document_meta: DataValue,
    assets: Vec<(SmolStr, Vec<u8>)>,
}

fn build_ag_layers(
    layers: &[Layer],
    state: &mut BuildState<'_>,
    pixel_keys: &HashMap<usize, PreparedPixels>,
) -> Result<Vec<BuiltLayer>, IoError> {
    let mut output = Vec::with_capacity(layers.len());
    for layer in layers {
        output.push(build_ag_layer(layer, state, pixel_keys)?);
    }
    Ok(output)
}

fn layer_bounds(layer: &Layer) -> Result<Bounds, IoError> {
    let left = layer.left.unwrap_or(0.0);
    let top = layer.top.unwrap_or(0.0);
    let right = layer.right.unwrap_or(left);
    let bottom = layer.bottom.unwrap_or(top);
    if !left.is_finite() || !top.is_finite() || !right.is_finite() || !bottom.is_finite() {
        return Err(IoError::InvalidPsd("non-finite layer bounds"));
    }
    Ok(Bounds {
        left: left as f32,
        top: top as f32,
        right: right.max(left) as f32,
        bottom: bottom.max(top) as f32,
    })
}

fn build_ag_layer(
    layer: &Layer,
    state: &mut BuildState<'_>,
    pixel_keys: &HashMap<usize, PreparedPixels>,
) -> Result<BuiltLayer, IoError> {
    let info = &layer.additional_info;
    let name = info.name.clone().unwrap_or_else(|| String::from("Layer"));
    let mut bounds = layer_bounds(layer)?;
    let opacity = layer.opacity.unwrap_or(1.0).clamp(0.0, 1.0) as f32;
    let visible = !layer.hidden.unwrap_or(false);
    let locked = info.protected_info.as_ref().is_some_and(|protected| {
        protected.position.unwrap_or(false) || protected.composite.unwrap_or(false)
    });
    let psd_blend_mode = layer.blend_mode.unwrap_or(PsdBlendMode::Normal);
    let blend = convert::graph_blend(psd_blend_mode);
    let mut meta = vec![
        ("source", DataValue::String(String::from("psd"))),
        (
            "blend_code",
            DataValue::String(convert::psd_blend_code(psd_blend_mode).to_owned()),
        ),
        ("clipping", DataValue::Bool(layer.clipping.unwrap_or(false))),
        (
            "fill_opacity",
            DataValue::Number(info.fill_opacity.unwrap_or(1.0)),
        ),
    ];
    if let Some(id) = info.id {
        meta.push(("layer_id", DataValue::Number(id)));
    }
    let source_id = info.id.map(|id| format!("psd:{id}"));
    let converted_effects = info.effects.as_ref().map_or_else(
        || convert::ConvertedEffects {
            fills: Vec::new(),
            strokes: Vec::new(),
            effects: Vec::new(),
        },
        convert::effects_from_psd,
    );
    let effect_fills = converted_effects.fills;
    let effect_strokes = converted_effects.strokes;
    let effects = converted_effects.effects;
    if let Some(original_effects) = &info.effects
        && let Some(data) = super::effects_meta::effects_to_data(original_effects)
    {
        meta.push(("effects", data));
    }

    if let Some(children) = &layer.children {
        let built_children = build_ag_layers(children, state, pixel_keys)?;
        if bounds.width() <= 0.0 || bounds.height() <= 0.0 {
            if let Some(first) = built_children.first() {
                let mut union = first.bounds;
                for child in built_children.iter().skip(1) {
                    union = union.union(child.bounds);
                }
                bounds = union;
            }
        }
        meta.push(("kind", DataValue::String(String::from("group"))));
        return Ok(BuiltLayer {
            name: SmolStr::new(name),
            kind: NodeKind::Group,
            bounds,
            visible,
            locked,
            opacity,
            blend,
            fills: Vec::new(),
            strokes: Vec::new(),
            effects,
            text: None,
            plugin_data: plugin_map(meta),
            source_id,
            rotation: 0.0,
            children: built_children,
        });
    }

    if let Some(text) = &info.text {
        let (payload, fill) = convert::text_from_psd(text);
        meta.push(("kind", DataValue::String(String::from("text"))));
        if let Some(extras) = super::text_meta::text_extras_to_data(text) {
            meta.push(("text", extras));
        }
        let mut fills: Vec<Paint> = fill.into_iter().collect();
        fills.extend(effect_fills.clone());
        let bounds = text_bounds_fallback(bounds, text);
        return Ok(BuiltLayer {
            name: SmolStr::new(name),
            kind: NodeKind::Text,
            bounds,
            visible,
            locked,
            opacity,
            blend,
            fills,
            strokes: effect_strokes,
            effects,
            text: Some(Box::new(payload)),
            plugin_data: plugin_map(meta),
            source_id,
            rotation: text_rotation(text.transform.as_deref()),
            children: Vec::new(),
        });
    }

    if let Some(adjustment) = &info.adjustment {
        meta.push(("kind", DataValue::String(String::from("adjustment"))));
        meta.push((
            "adjustment",
            DataValue::String(
                format!("{adjustment:?}")
                    .split('(')
                    .next()
                    .unwrap_or("Adjustment")
                    .to_owned(),
            ),
        ));
        if let Some(data) = super::adjustment_meta::adjustment_to_data(adjustment) {
            meta.push(("adjustment_data", data));
        }
        return Ok(BuiltLayer {
            name: SmolStr::new(name),
            kind: NodeKind::Rectangle,
            bounds,
            visible,
            locked,
            opacity,
            blend,
            fills: Vec::new(),
            strokes: Vec::new(),
            effects,
            text: None,
            plugin_data: plugin_map(meta),
            source_id,
            rotation: 0.0,
            children: Vec::new(),
        });
    }

    let has_vector =
        info.vector_mask.is_some() && (info.vector_fill.is_some() || info.vector_stroke.is_some());
    if has_vector {
        if (bounds.width() <= 0.0 || bounds.height() <= 0.0)
            && let Some(path_bounds) = info.vector_mask.as_ref().and_then(vector_mask_bounds)
        {
            bounds = path_bounds;
        }
        let local_mask = info.vector_mask.as_ref().map(|mask| {
            convert::vector_mask_relative_to(mask, f64::from(bounds.left), f64::from(bounds.top))
        });
        let path = local_mask
            .as_ref()
            .map(convert::svg_path_from_vector)
            .unwrap_or_default();
        if let Some(path) = &local_mask {
            meta.push(("vector", convert::vector_to_data(path)));
        }
        let mask = local_mask.as_ref();
        let mut fills: Vec<Paint> = info
            .vector_fill
            .as_ref()
            .map(convert::paints_from_vector)
            .unwrap_or_default();
        fills.extend(effect_fills.clone());
        let mut strokes: Vec<Stroke> = info
            .vector_stroke
            .as_ref()
            .and_then(convert::stroke_from_vector)
            .into_iter()
            .collect();
        if strokes.is_empty() {
            strokes = effect_strokes.clone();
        }
        if !path.is_empty() {
            meta.push(("kind", DataValue::String(String::from("shape"))));
            let mut plugin_data = plugin_map(meta);
            plugin_data.insert(SmolStr::new(SVG_PATH_PLUGIN_KEY), DataValue::String(path));
            if mask.is_some_and(|mask| {
                mask.paths
                    .first()
                    .is_some_and(|path| matches!(path.fill_rule, psd::FillRule::EvenOdd))
            }) {
                plugin_data.insert(
                    SmolStr::new(SVG_FILL_RULE_PLUGIN_KEY),
                    DataValue::String(String::from("evenodd")),
                );
            }
            if let Some(color) = info.vector_fill.as_ref().and_then(vector_color)
                && fills.is_empty()
            {
                fills.push(Paint::solid(color));
            }
            return Ok(BuiltLayer {
                name: SmolStr::new(name),
                kind: NodeKind::Vector,
                bounds,
                visible,
                locked,
                opacity,
                blend,
                fills,
                strokes,
                effects,
                text: None,
                plugin_data,
                source_id,
                rotation: 0.0,
                children: Vec::new(),
            });
        }
    }

    let mut fills: Vec<Paint> = Vec::new();
    let strokes: Vec<Stroke> = effect_strokes;
    let mut pixel_layer: Option<(SmolStr, u32, u32)> = pixel_keys
        .get(&(layer as *const Layer as usize))
        .map(|prepared| (prepared.key.clone(), prepared.width, prepared.height));
    if let Some(prepared) = pixel_keys.get(&(layer as *const Layer as usize))
        && let Some(mask) = &prepared.mask
    {
        meta.push(("mask_raw_ref", DataValue::String(mask.raw_key.to_string())));
        meta.push(("mask_ref", DataValue::String(mask.mask_key.to_string())));
        meta.push((
            "mask_baked_ref",
            DataValue::String(mask.baked_key.to_string()),
        ));
        meta.push(("mask_rel_left", DataValue::Number(mask.rel_left)));
        meta.push(("mask_rel_top", DataValue::Number(mask.rel_top)));
        meta.push(("mask_width", DataValue::Number(mask.width)));
        meta.push(("mask_height", DataValue::Number(mask.height)));
        meta.push(("mask_default", DataValue::Number(mask.default_color)));
        meta.push(("mask_density", DataValue::Number(mask.density)));
    }
    if pixel_layer.is_none()
        && let Some((width, height, rgba)) = decode_layer_rgba(layer, state.limits)?
    {
        let key = state.add_asset(width, height, &rgba)?;
        pixel_layer = Some((key, width, height));
    }
    if let Some((key, pixel_width, pixel_height)) = pixel_layer {
        if bounds.width() <= 0.0 || bounds.height() <= 0.0 {
            bounds = Bounds {
                left: bounds.left,
                top: bounds.top,
                right: bounds.left + pixel_width as f32,
                bottom: bounds.top + pixel_height as f32,
            };
        }
        fills.push(Paint {
            kind: PaintKind::Image(ImagePaint {
                image_ref: key,
                scale_mode: ImageScaleMode::Fill,
                adjustments: open_pencil_graph::ImageAdjustments::IDENTITY,
            }),
            opacity: 1.0,
            visible: true,
        });
        meta.push(("kind", DataValue::String(String::from("raster"))));
    } else if let Some(fill) = info.vector_fill.as_ref().and_then(vector_color) {
        fills.push(Paint::solid(fill));
        meta.push(("kind", DataValue::String(String::from("fill"))));
    } else if info.placed_layer.is_some() {
        meta.push(("kind", DataValue::String(String::from("smart_object"))));
    } else {
        meta.push(("kind", DataValue::String(String::from("empty"))));
    }
    fills.extend(effect_fills);

    if let Some(placed) = &info.placed_layer {
        meta.push((
            "placed_transform",
            DataValue::Array(
                placed
                    .transform
                    .iter()
                    .map(|value| DataValue::Number(*value))
                    .collect(),
            ),
        ));
        if let Some(placed_width) = placed.width {
            meta.push(("placed_width", DataValue::Number(placed_width)));
        }
        if let Some(placed_height) = placed.height {
            meta.push(("placed_height", DataValue::Number(placed_height)));
        }
        meta.push(("placed_id", DataValue::String(placed.id.clone())));
        if let Some(data) = super::placed_meta::placed_to_data(placed) {
            meta.push(("placed", data));
        }
    }
    if let Some(mask) = &info.mask {
        meta.push((
            "mask_default",
            DataValue::Number(mask.default_color.unwrap_or(0.0)),
        ));
        meta.push((
            "mask_disabled",
            DataValue::Bool(mask.disabled.unwrap_or(false)),
        ));
        if let Some(top) = mask.top {
            meta.push(("mask_top", DataValue::Number(top)));
        }
        if let Some(left) = mask.left {
            meta.push(("mask_left", DataValue::Number(left)));
        }
        if let Some(bottom) = mask.bottom {
            meta.push(("mask_bottom", DataValue::Number(bottom)));
        }
        if let Some(right) = mask.right {
            meta.push(("mask_right", DataValue::Number(right)));
        }
    }

    Ok(BuiltLayer {
        name: SmolStr::new(name),
        kind: NodeKind::Rectangle,
        bounds,
        visible,
        locked,
        opacity,
        blend,
        fills,
        strokes,
        effects,
        text: None,
        plugin_data: plugin_map(meta),
        source_id,
        rotation: 0.0,
        children: Vec::new(),
    })
}

fn text_bounds_fallback(bounds: Bounds, text: &psd::LayerTextData) -> Bounds {
    if bounds.width() > 0.0 && bounds.height() > 0.0 {
        return bounds;
    }
    let transform = text
        .transform
        .as_deref()
        .unwrap_or(&[1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    let origin_x = transform.get(4).copied().unwrap_or(0.0) as f32;
    let origin_y = transform.get(5).copied().unwrap_or(0.0) as f32;
    let text_width = text
        .right
        .zip(text.left)
        .map(|(right, left)| right - left)
        .filter(|width| width.is_finite() && *width > 0.0)
        .map(|width| width as f32)
        .or_else(|| {
            text.bounds
                .map(|bounds| (bounds.right.value - bounds.left.value).max(0.0) as f32)
        })
        .unwrap_or_else(|| {
            let font_size = text
                .style
                .as_ref()
                .and_then(|style| style.font_size)
                .unwrap_or(16.0) as f32;
            let longest = text
                .text
                .lines()
                .map(|line| line.chars().count())
                .max()
                .unwrap_or(1) as f32;
            (longest * font_size * 0.6).max(font_size)
        });
    let text_height = text
        .bottom
        .zip(text.top)
        .map(|(bottom, top)| bottom - top)
        .filter(|height| height.is_finite() && *height > 0.0)
        .map(|height| height as f32)
        .or_else(|| {
            text.bounds
                .map(|bounds| (bounds.bottom.value - bounds.top.value).max(0.0) as f32)
        })
        .unwrap_or_else(|| {
            let font_size = text
                .style
                .as_ref()
                .and_then(|style| style.font_size)
                .unwrap_or(16.0) as f32;
            let leading = text
                .style
                .as_ref()
                .and_then(|style| style.leading)
                .filter(|leading| leading.is_finite() && *leading > 0.0)
                .map_or(font_size * 1.2, |leading| leading as f32);
            let lines = text.text.lines().count().max(1) as f32;
            lines * leading
        });
    Bounds {
        left: origin_x,
        top: origin_y,
        right: origin_x + text_width.max(1.0),
        bottom: origin_y + text_height.max(1.0),
    }
}

fn vector_mask_bounds(mask: &LayerVectorMask) -> Option<Bounds> {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut count = 0usize;
    for path in &mask.paths {
        for knot in &path.knots {
            for pair in knot.points.as_chunks::<2>().0 {
                let x = pair[0] as f32;
                let y = pair[1] as f32;
                if x.is_finite() && y.is_finite() {
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                    count = count.saturating_add(1);
                }
            }
        }
    }
    (count > 0).then_some(Bounds {
        left: min_x,
        top: min_y,
        right: max_x,
        bottom: max_y,
    })
}

fn vector_color(content: &VectorContent) -> Option<Color> {
    match content {
        VectorContent::Color(color) => Some(convert::graph_color(color)),
        _ => None,
    }
}

fn text_rotation(transform: Option<&[f64]>) -> f32 {
    let Some(transform) = transform else {
        return 0.0;
    };
    let xx = transform.first().copied().unwrap_or(1.0);
    let xy = transform.get(1).copied().unwrap_or(0.0);
    if !xx.is_finite() || !xy.is_finite() {
        return 0.0;
    }
    if xx.abs() < f64::EPSILON && xy.abs() < f64::EPSILON {
        return 0.0;
    }
    (xy.atan2(xx).to_degrees()) as f32
}

fn collect_pixel_layers<'a>(layers: &'a [Layer], output: &mut Vec<&'a Layer>) {
    for layer in layers {
        if let Some(children) = &layer.children {
            collect_pixel_layers(children, output);
            continue;
        }
        let info = &layer.additional_info;
        if info.text.is_some() || info.adjustment.is_some() {
            continue;
        }
        let has_vector_path = info.vector_mask.is_some()
            && (info.vector_fill.is_some() || info.vector_stroke.is_some())
            && info
                .vector_mask
                .as_ref()
                .is_some_and(|mask| !convert::svg_path_from_vector(mask).is_empty());
        if !has_vector_path {
            output.push(layer);
        }
    }
}

#[derive(Debug, Clone)]
struct PreservedMask {
    raw_key: SmolStr,
    mask_key: SmolStr,
    baked_key: SmolStr,
    rel_left: f64,
    rel_top: f64,
    width: f64,
    height: f64,
    default_color: f64,
    density: f64,
}

#[derive(Debug, Clone)]
struct PreparedPixels {
    key: SmolStr,
    width: u32,
    height: u32,
    mask: Option<PreservedMask>,
}

struct EncodedLayerPixels {
    prepared: PreparedPixels,
    png: Vec<u8>,
    extras: Vec<(SmolStr, Vec<u8>)>,
}

fn decode_layer_pixels_encoded(
    layer: &Layer,
    limits: &IoLimits,
) -> Result<Option<EncodedLayerPixels>, IoError> {
    let Some((width, height, raw)) = decode_layer_raw_rgba(layer, limits)? else {
        return Ok(None);
    };
    if let Some(mask) = layer.additional_info.mask.as_ref()
        && !mask.disabled.unwrap_or(false)
        && let Some(mask_pixels) = decode_mask_pixels(layer, mask, limits)?
    {
        let mut baked = PixelData {
            width,
            height,
            data: raw.clone(),
        };
        apply_mask(layer, mask, &mask_pixels, &mut baked);
        let (baked_key, baked_png) = assets::encode_png(width, height, &baked.data)?;
        let (raw_key, raw_png) = assets::encode_png(width, height, &raw)?;
        let (mask_key, mask_png) =
            assets::encode_png(mask_pixels.width, mask_pixels.height, &mask_pixels.data)?;
        let layer_left = layer.left.unwrap_or(0.0);
        let layer_top = layer.top.unwrap_or(0.0);
        let mask_left = mask.left.unwrap_or(layer_left);
        let mask_top = mask.top.unwrap_or(layer_top);
        let mask_right = mask.right.unwrap_or(mask_left);
        let mask_bottom = mask.bottom.unwrap_or(mask_top);
        let mask_info = PreservedMask {
            raw_key: SmolStr::new(raw_key.as_str()),
            mask_key: SmolStr::new(mask_key.as_str()),
            baked_key: SmolStr::new(baked_key.as_str()),
            rel_left: mask_left - layer_left,
            rel_top: mask_top - layer_top,
            width: mask_right - mask_left,
            height: mask_bottom - mask_top,
            default_color: mask.default_color.unwrap_or(0.0),
            density: mask.user_mask_density.unwrap_or(1.0),
        };
        return Ok(Some(EncodedLayerPixels {
            prepared: PreparedPixels {
                key: SmolStr::new(baked_key.as_str()),
                width,
                height,
                mask: Some(mask_info),
            },
            png: baked_png,
            extras: vec![
                (SmolStr::new(raw_key.as_str()), raw_png),
                (SmolStr::new(mask_key.as_str()), mask_png),
            ],
        }));
    }
    let (key, png) = assets::encode_png(width, height, &raw)?;
    Ok(Some(EncodedLayerPixels {
        prepared: PreparedPixels {
            key: SmolStr::new(key.as_str()),
            width,
            height,
            mask: None,
        },
        png,
        extras: Vec::new(),
    }))
}

fn decode_layer_raw_rgba(
    layer: &Layer,
    limits: &IoLimits,
) -> Result<Option<(u32, u32, Vec<u8>)>, IoError> {
    let layer_width = (layer.right.unwrap_or(0.0) - layer.left.unwrap_or(0.0)).max(0.0);
    let layer_height = (layer.bottom.unwrap_or(0.0) - layer.top.unwrap_or(0.0)).max(0.0);
    if layer_width.is_finite() && layer_height.is_finite() {
        let bounds_pixels = layer_width.ceil() as u64 * layer_height.ceil() as u64;
        if bounds_pixels > limits.max_psd_pixels {
            return Err(IoError::LimitExceeded {
                kind: "psd layer pixels",
                limit: limits.max_psd_pixels,
                actual: bounds_pixels,
            });
        }
    }
    let Some(pixels) = get_layer_image_data(layer).map_err(ag_error)? else {
        return Ok(None);
    };
    if pixels.width == 0 || pixels.height == 0 {
        return Ok(None);
    }
    let count = u64::from(pixels.width) * u64::from(pixels.height);
    if count > limits.max_psd_pixels {
        return Err(IoError::LimitExceeded {
            kind: "psd layer pixels",
            limit: limits.max_psd_pixels,
            actual: count,
        });
    }
    Ok(Some((pixels.width, pixels.height, pixels.data)))
}

fn decode_mask_pixels(
    layer: &Layer,
    mask: &psd::LayerMaskData,
    limits: &IoLimits,
) -> Result<Option<PixelData>, IoError> {
    let mask_width = (mask.right.unwrap_or(0.0) - mask.left.unwrap_or(0.0)).max(0.0);
    let mask_height = (mask.bottom.unwrap_or(0.0) - mask.top.unwrap_or(0.0)).max(0.0);
    if mask_width.is_finite() && mask_height.is_finite() {
        let mask_pixels_count = mask_width.ceil() as u64 * mask_height.ceil() as u64;
        if mask_pixels_count > limits.max_psd_pixels {
            return Err(IoError::LimitExceeded {
                kind: "psd mask pixels",
                limit: limits.max_psd_pixels,
                actual: mask_pixels_count,
            });
        }
    }
    let Some(mask_pixels) = get_layer_mask_image_data(layer).map_err(ag_error)? else {
        return Ok(None);
    };
    let mask_count = u64::from(mask_pixels.width) * u64::from(mask_pixels.height);
    if mask_count > limits.max_psd_pixels {
        return Err(IoError::LimitExceeded {
            kind: "psd mask pixels",
            limit: limits.max_psd_pixels,
            actual: mask_count,
        });
    }
    Ok(Some(mask_pixels))
}

fn decode_layer_rgba(
    layer: &Layer,
    limits: &IoLimits,
) -> Result<Option<(u32, u32, Vec<u8>)>, IoError> {
    let Some((width, height, data)) = decode_layer_raw_rgba(layer, limits)? else {
        return Ok(None);
    };
    let mut pixels = PixelData {
        width,
        height,
        data,
    };
    if let Some(mask) = layer.additional_info.mask.as_ref()
        && !mask.disabled.unwrap_or(false)
        && let Some(mask_pixels) = decode_mask_pixels(layer, mask, limits)?
    {
        apply_mask(layer, mask, &mask_pixels, &mut pixels);
    }
    Ok(Some((pixels.width, pixels.height, pixels.data)))
}

fn apply_mask(
    layer: &Layer,
    mask: &psd::LayerMaskData,
    mask_pixels: &PixelData,
    pixels: &mut PixelData,
) {
    let layer_left = layer.left.unwrap_or(0.0);
    let layer_top = layer.top.unwrap_or(0.0);
    let mask_left = mask.left.unwrap_or(0.0);
    let mask_top = mask.top.unwrap_or(0.0);
    let mask_right = mask.right.unwrap_or(mask_left);
    let mask_bottom = mask.bottom.unwrap_or(mask_top);
    let default_value = mask.default_color.unwrap_or(0.0).clamp(0.0, 255.0) as f32;
    let density = mask.user_mask_density.unwrap_or(1.0).clamp(0.0, 1.0) as f32;
    let stride = usize::try_from(mask_pixels.width).unwrap_or(0);
    if stride == 0 {
        return;
    }
    let mask_height = mask_pixels.height;
    let width = usize::try_from(pixels.width).unwrap_or(0);
    let height = usize::try_from(pixels.height).unwrap_or(0);
    for y in 0..height {
        let doc_y = layer_top + y as f64;
        let mask_y = (doc_y - mask_top).floor() as i64;
        for x in 0..width {
            let doc_x = layer_left + x as f64;
            let mask_x = (doc_x - mask_left).floor() as i64;
            let value = if doc_x >= mask_left
                && doc_x < mask_right
                && doc_y >= mask_top
                && doc_y < mask_bottom
                && mask_x >= 0
                && mask_y >= 0
                && u32::try_from(mask_y).is_ok_and(|value| value < mask_height)
            {
                let index = usize::try_from(mask_y)
                    .unwrap_or(0)
                    .saturating_mul(stride)
                    .saturating_add(usize::try_from(mask_x).unwrap_or(0));
                mask_pixels
                    .data
                    .get(index.saturating_mul(4))
                    .copied()
                    .unwrap_or(0) as f32
            } else {
                default_value
            };
            let factor = value / 255.0 * density;
            let alpha_index = y
                .saturating_mul(width)
                .saturating_add(x)
                .saturating_mul(4)
                .saturating_add(3);
            if let Some(alpha) = pixels.data.get_mut(alpha_index) {
                *alpha = (f32::from(*alpha) * factor).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

fn plugin_map(entries: Vec<(&'static str, DataValue)>) -> open_pencil_graph::PluginData {
    let mut data = open_pencil_graph::PluginData::new();
    let mut meta = std::collections::BTreeMap::new();
    for (key, value) in entries {
        meta.insert(SmolStr::new(key), value);
    }
    data.insert(
        SmolStr::new(PSD_META_KEY),
        convert::meta_to_plugin_value(&DataValue::Object(meta)),
    );
    data
}

fn materialize(built: BuiltDocument) -> Result<Document, IoError> {
    let mut document = Document::new_named(DocumentKind::Design, built.name.as_str());
    let page = document
        .default_page()
        .ok_or(IoError::InvalidValue("document has no pages"))?;
    {
        let mut tx = document.transaction();
        let root = tx
            .create_node(Some(page), NodeKind::Frame, "Canvas")
            .map_err(IoError::Document)?;
        tx.set_transform(root, Transform::new(0.0, 0.0, built.width, built.height))
            .map_err(IoError::Document)?;
        tx.set_clip_content(root, true).map_err(IoError::Document)?;
        tx.set_plugin_value(
            root,
            PSD_META_KEY,
            convert::meta_to_plugin_value(&built.document_meta),
        )
        .map_err(IoError::Document)?;
        for layer in &built.children {
            insert_layer(&mut tx, Some(root), layer, 0.0, 0.0)?;
        }
        tx.commit().map_err(IoError::Document)?;
    }
    for (key, png) in built.assets {
        document.insert_image(key, png);
    }
    document.validate()?;
    Ok(document)
}

fn insert_layer(
    tx: &mut open_pencil_graph::Transaction<'_>,
    parent: Option<open_pencil_graph::NodeId>,
    layer: &BuiltLayer,
    origin_x: f32,
    origin_y: f32,
) -> Result<(), IoError> {
    let node = tx
        .create_node(parent, layer.kind, layer.name.as_str())
        .map_err(IoError::Document)?;
    let width = layer.bounds.width();
    let height = layer.bounds.height();
    let transform = Transform {
        x: layer.bounds.left - origin_x,
        y: layer.bounds.top - origin_y,
        width,
        height,
        rotation: layer.rotation,
    };
    tx.set_transform(node, transform)
        .map_err(IoError::Document)?;
    tx.set_visible(node, layer.visible)
        .map_err(IoError::Document)?;
    tx.set_locked(node, layer.locked)
        .map_err(IoError::Document)?;
    tx.set_opacity(node, layer.opacity)
        .map_err(IoError::Document)?;
    tx.set_blend_mode(node, layer.blend)
        .map_err(IoError::Document)?;
    if !layer.fills.is_empty() {
        tx.set_fills(node, layer.fills.clone())
            .map_err(IoError::Document)?;
    }
    if !layer.strokes.is_empty() {
        tx.set_strokes(node, layer.strokes.clone())
            .map_err(IoError::Document)?;
    }
    if !layer.effects.is_empty() {
        tx.set_effects(node, layer.effects.clone())
            .map_err(IoError::Document)?;
    }
    if let Some(text) = &layer.text {
        tx.set_text(node, (**text).clone())
            .map_err(IoError::Document)?;
    }
    if !layer.plugin_data.is_empty() {
        tx.set_plugin_data(node, layer.plugin_data.clone())
            .map_err(IoError::Document)?;
    }
    if let Some(source_id) = &layer.source_id {
        tx.set_source(
            node,
            Some(open_pencil_graph::SourceMetadata {
                format: SmolStr::new("psd"),
                external_id: Some(SmolStr::new(source_id.as_str())),
                raw: None,
            }),
        )
        .map_err(IoError::Document)?;
    }
    let child_origin_x = origin_x + transform.x;
    let child_origin_y = origin_y + transform.y;
    for child in &layer.children {
        insert_layer(tx, Some(node), child, child_origin_x, child_origin_y)?;
    }
    Ok(())
}

fn read_with_effectcraft(
    bytes: &[u8],
    _header: Header,
    limits: &IoLimits,
) -> Result<Document, IoError> {
    let psd = effectcraft_psd::Psd::parse(Arc::<[u8]>::from(bytes.to_vec()))
        .map_err(effectcraft_error)?;
    let width = psd.width;
    let height = psd.height;
    if u64::from(width) * u64::from(height) > limits.max_psd_pixels {
        return Err(IoError::LimitExceeded {
            kind: "psd pixels",
            limit: limits.max_psd_pixels,
            actual: u64::from(width) * u64::from(height),
        });
    }
    let tree = psd.tree();
    let mut count = 0usize;
    validate_effectcraft_tree(&tree, 1, limits, &mut count)?;
    let mut state = BuildState::new(limits);
    let mut children = build_effectcraft_tree(&psd, &tree, &mut state)?;
    if children.is_empty()
        && let Ok(pixels) = psd.composite()
    {
        let mut data = Vec::with_capacity(pixels.data.len().saturating_mul(4));
        for pixel in &pixels.data {
            data.push((pixel[0].clamp(0.0, 1.0) * 255.0).round() as u8);
            data.push((pixel[1].clamp(0.0, 1.0) * 255.0).round() as u8);
            data.push((pixel[2].clamp(0.0, 1.0) * 255.0).round() as u8);
            data.push((pixel[3].clamp(0.0, 1.0) * 255.0).round() as u8);
        }
        let composite = PixelData {
            width: pixels.width,
            height: pixels.height,
            data,
        };
        children.push(composite_layer(&composite, &mut state)?);
    }
    let built = BuiltDocument {
        name: SmolStr::new("PSD"),
        width: width as f32,
        height: height as f32,
        children,
        document_meta: convert::meta_object([
            ("format", DataValue::String(String::from("psd"))),
            ("psb", DataValue::Bool(psd.psb)),
            ("bits_per_channel", DataValue::Number(f64::from(psd.depth))),
            (
                "color_mode",
                DataValue::String(format!("{:?}", psd.mode).to_ascii_lowercase()),
            ),
            ("channels", DataValue::Number(f64::from(psd.channels))),
            ("has_layers", DataValue::Bool(!psd.layers.is_empty())),
        ]),
        assets: state.assets,
    };
    materialize(built)
}

fn effectcraft_error(error: effectcraft_psd::Error) -> IoError {
    match error {
        effectcraft_psd::Error::NotPsd => IoError::InvalidPsd("missing 8BPS signature"),
        effectcraft_psd::Error::Truncated => IoError::InvalidPsd("truncated PSD data"),
        effectcraft_psd::Error::Unsupported(_) => {
            IoError::InvalidPsd("malformed or unsupported PSD content")
        }
        effectcraft_psd::Error::Invalid(_) => IoError::InvalidPsd("invalid PSD data"),
    }
}

fn validate_effectcraft_tree(
    nodes: &[effectcraft_psd::Node],
    depth: usize,
    limits: &IoLimits,
    count: &mut usize,
) -> Result<(), IoError> {
    if u64::try_from(depth).unwrap_or(u64::MAX)
        > u64::try_from(limits.max_psd_depth).unwrap_or(u64::MAX)
    {
        return Err(IoError::LimitExceeded {
            kind: "psd layer depth",
            limit: u64::try_from(limits.max_psd_depth).unwrap_or(u64::MAX),
            actual: u64::try_from(depth).unwrap_or(u64::MAX),
        });
    }
    for node in nodes {
        *count = count.saturating_add(1);
        if *count > limits.max_psd_layers {
            return Err(IoError::LimitExceeded {
                kind: "psd layers",
                limit: u64::try_from(limits.max_psd_layers).unwrap_or(u64::MAX),
                actual: u64::try_from(*count).unwrap_or(u64::MAX),
            });
        }
        if let effectcraft_psd::Node::Group { children, .. } = node {
            validate_effectcraft_tree(children, depth + 1, limits, count)?;
        }
    }
    Ok(())
}

fn build_effectcraft_tree(
    psd: &effectcraft_psd::Psd,
    nodes: &[effectcraft_psd::Node],
    state: &mut BuildState<'_>,
) -> Result<Vec<BuiltLayer>, IoError> {
    let mut output = Vec::with_capacity(nodes.len());
    for node in nodes {
        output.push(build_effectcraft_node(psd, node, state)?);
    }
    output.reverse();
    Ok(output)
}

fn build_effectcraft_node(
    psd: &effectcraft_psd::Psd,
    node: &effectcraft_psd::Node,
    state: &mut BuildState<'_>,
) -> Result<BuiltLayer, IoError> {
    match node {
        effectcraft_psd::Node::Group { layer, children } => {
            let owner = &psd.layers[*layer];
            let bounds = Bounds {
                left: owner.rect.left as f32,
                top: owner.rect.top as f32,
                right: owner.rect.right as f32,
                bottom: owner.rect.bottom as f32,
            };
            let mut built_children = build_effectcraft_tree(psd, children, state)?;
            let mut bounds = bounds;
            if bounds.width() <= 0.0 || bounds.height() <= 0.0 {
                if let Some(first) = built_children.first() {
                    let mut union = first.bounds;
                    for child in built_children.iter().skip(1) {
                        union = union.union(child.bounds);
                    }
                    bounds = union;
                }
            }
            let psd_blend = psd_blend_from_effectcraft(owner.blend_key());
            let mut meta = vec![
                ("source", DataValue::String(String::from("psd"))),
                ("kind", DataValue::String(String::from("group"))),
                (
                    "blend_code",
                    DataValue::String(convert::psd_blend_code(psd_blend).to_owned()),
                ),
                ("clipping", DataValue::Bool(owner.clipping)),
            ];
            if let Some(id) = owner.id {
                meta.push(("layer_id", DataValue::Number(f64::from(id))));
            }
            built_children.shrink_to_fit();
            Ok(BuiltLayer {
                name: SmolStr::new(owner.name.as_str()),
                kind: NodeKind::Group,
                bounds,
                visible: !owner.hidden,
                locked: owner.protect_transparency,
                opacity: f32::from(owner.opacity) / 255.0,
                blend: convert::graph_blend(psd_blend),
                fills: Vec::new(),
                strokes: Vec::new(),
                effects: Vec::new(),
                text: None,
                plugin_data: plugin_map(meta),
                source_id: owner.id.map(|id| format!("psd:{id}")),
                rotation: 0.0,
                children: built_children,
            })
        }
        effectcraft_psd::Node::Layer(index) => {
            let layer = &psd.layers[*index];
            let mut bounds = Bounds {
                left: layer.rect.left as f32,
                top: layer.rect.top as f32,
                right: layer.rect.right as f32,
                bottom: layer.rect.bottom as f32,
            };
            let psd_blend = psd_blend_from_effectcraft(layer.blend_key());
            let mut meta = vec![
                ("source", DataValue::String(String::from("psd"))),
                (
                    "blend_code",
                    DataValue::String(convert::psd_blend_code(psd_blend).to_owned()),
                ),
                ("clipping", DataValue::Bool(layer.clipping)),
            ];
            if let Some(id) = layer.id {
                meta.push(("layer_id", DataValue::Number(f64::from(id))));
            }
            if layer.adjustment.is_some() {
                meta.push(("kind", DataValue::String(String::from("adjustment"))));
                return Ok(BuiltLayer {
                    name: SmolStr::new(layer.name.as_str()),
                    kind: NodeKind::Rectangle,
                    bounds,
                    visible: !layer.hidden,
                    locked: layer.protect_transparency,
                    opacity: f32::from(layer.opacity) / 255.0,
                    blend: convert::graph_blend(psd_blend),
                    fills: Vec::new(),
                    strokes: Vec::new(),
                    effects: Vec::new(),
                    text: None,
                    plugin_data: plugin_map(meta),
                    source_id: layer.id.map(|id| format!("psd:{id}")),
                    rotation: 0.0,
                    children: Vec::new(),
                });
            }
            if let Some(text) = &layer.text {
                let (payload, fill) = effectcraft_text_payload(text);
                meta.push(("kind", DataValue::String(String::from("text"))));
                return Ok(BuiltLayer {
                    name: SmolStr::new(layer.name.as_str()),
                    kind: NodeKind::Text,
                    bounds,
                    visible: !layer.hidden,
                    locked: layer.protect_transparency,
                    opacity: f32::from(layer.opacity) / 255.0,
                    blend: convert::graph_blend(psd_blend),
                    fills: fill.into_iter().collect(),
                    strokes: Vec::new(),
                    effects: Vec::new(),
                    text: Some(Box::new(payload)),
                    plugin_data: plugin_map(meta),
                    source_id: layer.id.map(|id| format!("psd:{id}")),
                    rotation: 0.0,
                    children: Vec::new(),
                });
            }
            if let Some(mask) = &layer.vector_mask {
                if (bounds.width() <= 0.0 || bounds.height() <= 0.0)
                    && let Some(path_bounds) =
                        vector_mask_bounds(&effectcraft_vector_mask(mask, 0.0, 0.0))
                {
                    bounds = path_bounds;
                }
                let local_mask =
                    effectcraft_vector_mask(mask, f64::from(bounds.left), f64::from(bounds.top));
                let path = convert::svg_path_from_vector(&local_mask);
                if !path.is_empty() {
                    meta.push(("kind", DataValue::String(String::from("shape"))));
                    meta.push(("vector", convert::vector_to_data(&local_mask)));
                    let mut plugin_data = plugin_map(meta);
                    plugin_data.insert(SmolStr::new(SVG_PATH_PLUGIN_KEY), DataValue::String(path));
                    let fills = layer
                        .fill
                        .map(|[r, g, b]| {
                            vec![Paint::solid(Color::new(r as f32, g as f32, b as f32, 1.0))]
                        })
                        .unwrap_or_default();
                    return Ok(BuiltLayer {
                        name: SmolStr::new(layer.name.as_str()),
                        kind: NodeKind::Vector,
                        bounds,
                        visible: !layer.hidden,
                        locked: layer.protect_transparency,
                        opacity: f32::from(layer.opacity) / 255.0,
                        blend: convert::graph_blend(psd_blend),
                        fills,
                        strokes: Vec::new(),
                        effects: Vec::new(),
                        text: None,
                        plugin_data,
                        source_id: layer.id.map(|id| format!("psd:{id}")),
                        rotation: 0.0,
                        children: Vec::new(),
                    });
                }
            }
            let mut fills = Vec::new();
            if layer.has_pixels() {
                let bounds_pixels =
                    bounds.width().max(0.0).ceil() as u64 * bounds.height().max(0.0).ceil() as u64;
                if bounds_pixels > state.limits.max_psd_pixels {
                    return Err(IoError::LimitExceeded {
                        kind: "psd layer pixels",
                        limit: state.limits.max_psd_pixels,
                        actual: bounds_pixels,
                    });
                }
                let pixels = psd.layer_pixels(*index, false).map_err(effectcraft_error)?;
                let count = u64::from(pixels.width) * u64::from(pixels.height);
                if count > state.limits.max_psd_pixels {
                    return Err(IoError::LimitExceeded {
                        kind: "psd layer pixels",
                        limit: state.limits.max_psd_pixels,
                        actual: count,
                    });
                }
                let mut rgba = Vec::with_capacity(pixels.data.len().saturating_mul(4));
                for pixel in &pixels.data {
                    rgba.push((pixel[0].clamp(0.0, 1.0) * 255.0).round() as u8);
                    rgba.push((pixel[1].clamp(0.0, 1.0) * 255.0).round() as u8);
                    rgba.push((pixel[2].clamp(0.0, 1.0) * 255.0).round() as u8);
                    rgba.push((pixel[3].clamp(0.0, 1.0) * 255.0).round() as u8);
                }
                let key = state.add_asset(pixels.width, pixels.height, &rgba)?;
                let mut bounds = bounds;
                if bounds.width() <= 0.0 || bounds.height() <= 0.0 {
                    bounds = Bounds {
                        left: bounds.left,
                        top: bounds.top,
                        right: bounds.left + pixels.width as f32,
                        bottom: bounds.top + pixels.height as f32,
                    };
                }
                fills.push(Paint {
                    kind: PaintKind::Image(ImagePaint {
                        image_ref: key,
                        scale_mode: ImageScaleMode::Fill,
                        adjustments: open_pencil_graph::ImageAdjustments::IDENTITY,
                    }),
                    opacity: 1.0,
                    visible: true,
                });
                meta.push(("kind", DataValue::String(String::from("raster"))));
                return Ok(BuiltLayer {
                    name: SmolStr::new(layer.name.as_str()),
                    kind: NodeKind::Rectangle,
                    bounds,
                    visible: !layer.hidden,
                    locked: layer.protect_transparency,
                    opacity: f32::from(layer.opacity) / 255.0,
                    blend: convert::graph_blend(psd_blend),
                    fills,
                    strokes: Vec::new(),
                    effects: Vec::new(),
                    text: None,
                    plugin_data: plugin_map(meta),
                    source_id: layer.id.map(|id| format!("psd:{id}")),
                    rotation: 0.0,
                    children: Vec::new(),
                });
            }
            if let Some([r, g, b]) = layer.fill {
                fills.push(Paint::solid(Color::new(r as f32, g as f32, b as f32, 1.0)));
                meta.push(("kind", DataValue::String(String::from("fill"))));
            } else {
                meta.push(("kind", DataValue::String(String::from("empty"))));
            }
            Ok(BuiltLayer {
                name: SmolStr::new(layer.name.as_str()),
                kind: NodeKind::Rectangle,
                bounds,
                visible: !layer.hidden,
                locked: layer.protect_transparency,
                opacity: f32::from(layer.opacity) / 255.0,
                blend: convert::graph_blend(psd_blend),
                fills,
                strokes: Vec::new(),
                effects: Vec::new(),
                text: None,
                plugin_data: plugin_map(meta),
                source_id: layer.id.map(|id| format!("psd:{id}")),
                rotation: 0.0,
                children: Vec::new(),
            })
        }
    }
}

fn psd_blend_from_effectcraft(code: &str) -> PsdBlendMode {
    ag_psd::helpers::to_blend_mode(code).unwrap_or(PsdBlendMode::Normal)
}

fn effectcraft_text_payload(text: &effectcraft_psd::TextInfo) -> (TextPayload, Option<Paint>) {
    let font_name = text
        .style
        .font
        .clone()
        .unwrap_or_else(|| String::from("Inter"));
    let font_size = text.style.size.unwrap_or(16.0).max(1.0) as f32;
    let italic = text.style.faux_italic
        || font_name.to_ascii_lowercase().contains("italic")
        || font_name.to_ascii_lowercase().contains("oblique");
    let bold = text.style.faux_bold || font_name.to_ascii_lowercase().contains("bold");
    let tracking = text.style.tracking.unwrap_or(0.0) as f32;
    let leading = text
        .style
        .leading
        .filter(|value| value.is_finite() && *value > 0.0)
        .map(|value| value as f32);
    let align = match text.style.justification.unwrap_or(0) {
        1 => TextAlign::Right,
        2 => TextAlign::Center,
        _ => TextAlign::Left,
    };
    let fill = Some(text.style.color.map_or_else(
        || Paint::solid(Color::BLACK),
        |[r, g, b]| {
            Paint::solid(Color::new(
                r.clamp(0.0, 1.0) as f32,
                g.clamp(0.0, 1.0) as f32,
                b.clamp(0.0, 1.0) as f32,
                1.0,
            ))
        },
    ));
    let payload = TextPayload {
        content: text.text.replace("\r\n", "\n").replace('\r', "\n").into(),
        font_family: SmolStr::new(font_name.as_str()),
        font_size,
        font_weight: if bold { 700 } else { 400 },
        italic,
        letter_spacing: tracking * font_size / 1000.0,
        line_height: leading,
        align,
        vertical_align: VerticalAlign::Top,
        wrap: if text.style.box_text {
            TextWrap::Word
        } else {
            TextWrap::NoWrap
        },
        auto_resize: if text.style.box_text {
            TextAutoResize::Height
        } else {
            TextAutoResize::WidthAndHeight
        },
        ..TextPayload::default()
    };
    (payload, fill)
}

fn effectcraft_vector_mask(
    mask: &effectcraft_psd::VectorMask,
    left: f64,
    top: f64,
) -> LayerVectorMask {
    let translate = |point: [f64; 2]| [point[0] - left, point[1] - top];
    LayerVectorMask {
        invert: Some(mask.inverted),
        disable: Some(mask.disabled),
        paths: mask
            .subpaths
            .iter()
            .map(|subpath| psd::BezierPath {
                open: !subpath.closed,
                operation: None,
                fill_rule: psd::FillRule::NonZero,
                knots: subpath
                    .knots
                    .iter()
                    .map(|knot| {
                        let incoming = translate(knot[0]);
                        let anchor = translate(knot[1]);
                        let outgoing = translate(knot[2]);
                        psd::BezierKnot {
                            linked: false,
                            points: vec![
                                incoming[0],
                                incoming[1],
                                anchor[0],
                                anchor[1],
                                outgoing[0],
                                outgoing[1],
                            ],
                        }
                    })
                    .collect(),
            })
            .collect(),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_psd_signature() {
        let error = parse_header(b"not-a-psd-file-with-enough-bytes", &IoLimits::default())
            .expect_err("signature check");
        assert!(matches!(error, IoError::InvalidPsd(_)));
    }

    #[test]
    fn parses_minimal_header() {
        let mut bytes = vec![0u8; 26];
        bytes[..4].copy_from_slice(b"8BPS");
        bytes[4..6].copy_from_slice(&1u16.to_be_bytes());
        bytes[14..18].copy_from_slice(&100u32.to_be_bytes());
        bytes[18..22].copy_from_slice(&200u32.to_be_bytes());
        bytes[22..24].copy_from_slice(&8u16.to_be_bytes());
        bytes[24..26].copy_from_slice(&3u16.to_be_bytes());
        let header = parse_header(&bytes, &IoLimits::default()).expect("header parses");
        assert_eq!(header.width, 200);
        assert_eq!(header.height, 100);
        assert_eq!(header.depth, 8);
        assert_eq!(header.color_mode, 3);
    }
}
