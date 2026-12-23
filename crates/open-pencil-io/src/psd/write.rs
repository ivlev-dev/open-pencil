//! PSD/PSB export from an `open-pencil-graph::Document`.

use ag_psd::psd::{
    self as psd, BlendMode as PsdBlendMode, Layer, LayerAdditionalInfo, LayerEffectsInfo,
    LayerVectorMask, PixelData, Psd, WriteOptions,
};
use ag_psd::write_psd_to_writer;
use ag_psd::writer::{create_writer_default, get_writer_buffer_no_copy};
use open_pencil_graph::{
    BlendMode, Color, Document, Node, NodeId, NodeKind, PaintKind, Rect, Transform,
};
use open_pencil_render::{RgbaImage, Viewport, render_cpu, render_node_cpu};
use rayon::prelude::*;

use super::assets;
use super::convert;
use super::{PsdCompression, PsdExportOptions, PsdPageSelector};
use crate::{IoError, IoLimits, SVG_PATH_PLUGIN_KEY};

const DEFAULT_WIDTH: f32 = 640.0;
const DEFAULT_HEIGHT: f32 = 480.0;
const MAX_PSD_DIMENSION: u32 = 30_000;
const MAX_PSB_DIMENSION: u32 = 300_000;

/// Exports one page of a document as PSD or PSB bytes.
pub(crate) fn export_psd(
    document: &Document,
    options: &PsdExportOptions,
    limits: &IoLimits,
) -> Result<Vec<u8>, IoError> {
    document.validate()?;
    if !options.scale.is_finite() || options.scale <= 0.0 {
        return Err(IoError::InvalidValue(
            "psd scale must be finite and positive",
        ));
    }
    let page = resolve_page(document, options.page.as_ref())?;
    let page_node = document
        .get(page)
        .ok_or(IoError::InvalidValue("document page is missing"))?;
    let page_children: Vec<NodeId> = page_node.children.clone();
    let root_canvas = detect_imported_canvas(document, &page_children);
    let bounds = page_content_bounds(document, page, options.include_hidden).unwrap_or(Rect::new(
        0.0,
        0.0,
        DEFAULT_WIDTH,
        DEFAULT_HEIGHT,
    ));
    let bounds = Rect::new(
        bounds.x,
        bounds.y,
        bounds.width.max(1.0),
        bounds.height.max(1.0),
    );
    let viewport = Viewport::new(
        bounds.x,
        bounds.y,
        bounds.width,
        bounds.height,
        options.scale,
    );
    let (canvas_width, canvas_height) = viewport
        .pixel_size()
        .map_err(|_| IoError::InvalidValue("psd canvas dimensions exceed render limits"))?;
    let pixel_count = u64::from(canvas_width) * u64::from(canvas_height);
    if pixel_count > limits.max_psd_pixels {
        return Err(IoError::LimitExceeded {
            kind: "psd pixels",
            limit: limits.max_psd_pixels,
            actual: pixel_count,
        });
    }
    let psb = options.psb || canvas_width > MAX_PSD_DIMENSION || canvas_height > MAX_PSD_DIMENSION;
    let max_dimension = if psb {
        MAX_PSB_DIMENSION
    } else {
        MAX_PSD_DIMENSION
    };
    if canvas_width > max_dimension || canvas_height > max_dimension {
        return Err(IoError::InvalidValue(
            "psd dimensions exceed the format limit",
        ));
    }
    let background = options.background.unwrap_or(Color::TRANSPARENT);
    let composite = render_cpu(document, page, viewport, background).map_err(render_error)?;
    let composite = to_pixel_data(&composite);

    let top_level_nodes: &[NodeId] = root_canvas
        .as_ref()
        .map_or(page_children.as_slice(), |canvas| {
            canvas.children.as_slice()
        });
    let origin_x = root_canvas
        .as_ref()
        .map_or(bounds.x, |canvas| canvas.transform.x);
    let origin_y = root_canvas
        .as_ref()
        .map_or(bounds.y, |canvas| canvas.transform.y);
    let results: Vec<Result<Option<Layer>, IoError>> = top_level_nodes
        .par_iter()
        .map(|child| build_layer(document, page, *child, origin_x, origin_y, options, limits))
        .collect();
    let layers: Vec<Layer> = results
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .flatten()
        .collect();
    let record_count = count_layer_records(&layers);
    if record_count > 30_000 {
        return Err(IoError::InvalidValue("psd contains too many layers"));
    }
    if u64::try_from(record_count).unwrap_or(u64::MAX)
        > u64::try_from(limits.max_psd_layers).unwrap_or(u64::MAX)
    {
        return Err(IoError::LimitExceeded {
            kind: "psd layers",
            limit: u64::try_from(limits.max_psd_layers).unwrap_or(u64::MAX),
            actual: u64::try_from(record_count).unwrap_or(u64::MAX),
        });
    }
    let children = if layers.is_empty() {
        None
    } else {
        Some(layers)
    };
    let psd = Psd {
        width: f64::from(canvas_width),
        height: f64::from(canvas_height),
        channels: Some(if has_alpha(&composite) { 4.0 } else { 3.0 }),
        bits_per_channel: Some(8.0),
        color_mode: Some(psd::ColorMode::Rgb),
        image_data: Some(composite),
        children,
        ..Default::default()
    };
    let write_options = WriteOptions {
        no_background: Some(true),
        compress: Some(options.compression == PsdCompression::Zip),
        psb: Some(psb),
        invalidate_text_layers: Some(false),
        trim_image_data: Some(false),
        ..Default::default()
    };
    let mut writer = create_writer_default();
    write_psd_to_writer(&mut writer, &psd, &write_options);
    let bytes = get_writer_buffer_no_copy(&writer);
    let actual = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if actual > limits.max_output_bytes {
        return Err(IoError::OutputTooLarge {
            actual,
            limit: limits.max_output_bytes,
        });
    }
    Ok(bytes.to_vec())
}

fn psd_layer_name(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return String::from("Layer");
    }
    trimmed.chars().take(255).collect()
}

fn count_layer_records(layers: &[Layer]) -> usize {
    layers
        .iter()
        .map(|layer| match &layer.children {
            Some(children) => 2usize.saturating_add(count_layer_records(children)),
            None => 1,
        })
        .fold(0usize, usize::saturating_add)
}

fn resolve_page(
    document: &Document,
    selector: Option<&PsdPageSelector>,
) -> Result<NodeId, IoError> {
    let page = match selector {
        None => document
            .default_page()
            .ok_or(IoError::InvalidValue("document has no pages"))?,
        Some(PsdPageSelector::Id(id)) => {
            if document.is_page(*id) && document.get(*id).is_some_and(|node| node.kind.is_page()) {
                *id
            } else {
                return Err(IoError::InvalidValue("page selector does not match a page"));
            }
        }
        Some(PsdPageSelector::Index(index)) => *document
            .pages()
            .get(*index)
            .ok_or(IoError::InvalidValue("page index is out of range"))?,
        Some(PsdPageSelector::Name(name)) => document
            .pages()
            .iter()
            .copied()
            .find(|page| document.get(*page).is_some_and(|node| node.name == *name))
            .ok_or(IoError::InvalidValue("page name does not match a page"))?,
    };
    if !document.get(page).is_some_and(|node| node.kind.is_page()) {
        return Err(IoError::InvalidValue("page selector does not match a page"));
    }
    Ok(page)
}

fn detect_imported_canvas(document: &Document, children: &[NodeId]) -> Option<Node> {
    let [only] = children else {
        return None;
    };
    let node = document.get(*only)?;
    let meta = convert::psd_meta(node)?;
    convert::meta_str(&meta, "format")
        .is_some_and(|format| format == "psd")
        .then(|| node.clone())
}

fn page_content_bounds(document: &Document, page: NodeId, include_hidden: bool) -> Option<Rect> {
    let children = document.children(page)?;
    let mut union: Option<Rect> = None;
    for child in children {
        let node = document.get(*child)?;
        if !node.visible && !include_hidden {
            continue;
        }
        let Some(bounds) = node_bounds(document, *child) else {
            continue;
        };
        if bounds.width < 0.0 || bounds.height < 0.0 {
            continue;
        }
        union = Some(match union {
            Some(existing) => existing.union(bounds),
            None => bounds,
        });
    }
    union
}

fn node_bounds(document: &Document, node: NodeId) -> Option<Rect> {
    let transform = document.absolute_transform(node)?;
    let bounds = rotated_bounds(transform);
    (bounds.x.is_finite()
        && bounds.y.is_finite()
        && bounds.width.is_finite()
        && bounds.height.is_finite())
    .then_some(bounds)
}

fn rotated_bounds(transform: Transform) -> Rect {
    if transform.rotation.abs() < f32::EPSILON {
        return transform.bounds();
    }
    let center_x = transform.x + transform.width * 0.5;
    let center_y = transform.y + transform.height * 0.5;
    let radians = transform.rotation.to_radians();
    let (sin, cos) = radians.sin_cos();
    let half_w = transform.width * 0.5;
    let half_h = transform.height * 0.5;
    let corners = [
        (half_w, half_h),
        (-half_w, half_h),
        (-half_w, -half_h),
        (half_w, -half_h),
    ];
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for (x, y) in corners {
        let rx = center_x + x * cos - y * sin;
        let ry = center_y + x * sin + y * cos;
        min_x = min_x.min(rx);
        min_y = min_y.min(ry);
        max_x = max_x.max(rx);
        max_y = max_y.max(ry);
    }
    Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
}

fn render_error(error: open_pencil_render::RenderError) -> IoError {
    match error {
        open_pencil_render::RenderError::InvalidViewport(_) => {
            IoError::InvalidValue("psd canvas dimensions exceed render limits")
        }
        _ => IoError::InvalidValue("could not rasterize a PSD layer"),
    }
}

fn build_layer(
    document: &Document,
    page: NodeId,
    node_id: NodeId,
    origin_x: f32,
    origin_y: f32,
    options: &PsdExportOptions,
    limits: &IoLimits,
) -> Result<Option<Layer>, IoError> {
    let Some(node) = document.get(node_id) else {
        return Ok(None);
    };
    if !node.visible && !options.include_hidden {
        return Ok(None);
    }
    let meta = convert::psd_meta(node);
    let meta = meta.as_ref();
    let name = psd_layer_name(node.name.as_str());
    let bounds =
        node_bounds(document, node_id).ok_or(IoError::InvalidValue("node has invalid bounds"))?;
    let left = f64::from(((bounds.x - origin_x) * options.scale).round());
    let top = f64::from(((bounds.y - origin_y) * options.scale).round());
    let blend = blend_mode_for_export(node, meta);
    let opacity = f64::from(node.opacity.clamp(0.0, 1.0));
    let clipping = meta
        .and_then(|meta| convert::meta_bool(meta, "clipping"))
        .unwrap_or(false);
    let layer_id = meta.and_then(|meta| meta_number(meta, "layer_id"));

    let is_group =
        matches!(node.kind, NodeKind::Group | NodeKind::Frame) && !node.children.is_empty();

    if is_group {
        let results: Vec<Result<Option<Layer>, IoError>> = node
            .children
            .par_iter()
            .map(|child| build_layer(document, page, *child, origin_x, origin_y, options, limits))
            .collect();
        let children: Vec<Layer> = results
            .into_iter()
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .flatten()
            .collect();
        if children.is_empty() {
            return Ok(None);
        }
        return Ok(Some(Layer {
            additional_info: LayerAdditionalInfo {
                name: Some(name),
                id: layer_id,
                fill_opacity: meta.and_then(|meta| meta_number(meta, "fill_opacity")),
                effects: effects_for_export(node, meta, options.scale),
                ..Default::default()
            },
            top: Some(top),
            left: Some(left),
            bottom: Some(f64::from((bounds.bottom() - origin_y) * options.scale)),
            right: Some(f64::from((bounds.right() - origin_x) * options.scale)),
            blend_mode: Some(blend),
            opacity: Some(opacity),
            hidden: Some(!node.visible),
            clipping: Some(clipping),
            opened: Some(true),
            children: Some(children),
            ..Default::default()
        }));
    }

    let mut additional = LayerAdditionalInfo {
        name: Some(name),
        id: layer_id,
        fill_opacity: meta.and_then(|meta| meta_number(meta, "fill_opacity")),
        ..Default::default()
    };
    if let Some(open_pencil_graph::DataValue::Object(map)) = meta {
        if let Some(vector) = map.get("vector").and_then(convert::vector_from_data) {
            additional.vector_mask = Some(convert::vector_mask_to_canvas(
                &vector,
                left,
                top,
                f64::from(options.scale),
            ));
        }
        if let Some(adjustment) = map
            .get("adjustment_data")
            .and_then(super::adjustment_meta::adjustment_from_data)
        {
            additional.adjustment = Some(adjustment);
        }
        if let Some(placed) = map
            .get("placed")
            .and_then(super::placed_meta::placed_from_data)
        {
            additional.placed_layer = Some(placed);
        }
    }
    if additional.placed_layer.is_none()
        && let Some(meta) = meta
        && convert::meta_str(meta, "kind") == Some("smart_object")
        && let Some(id) = convert::meta_str(meta, "placed_id")
        && !id.is_empty()
        && let Some(transform) = meta_number_array(meta, "placed_transform")
        && transform.len() == 8
    {
        additional.placed_layer = Some(psd::PlacedLayer {
            id: id.to_owned(),
            transform,
            width: meta_number(meta, "placed_width"),
            height: meta_number(meta, "placed_height"),
            layer_type: Some(psd::PlacedLayerType::Raster),
            ..Default::default()
        });
    }

    let preserved_mask =
        preserved_mask_for_export(document, node, meta, left, top, options, limits)?;
    let mut image_data: Option<PixelData> = None;
    let mut editable_leaf = false;
    if let Some((pixels, mask)) = preserved_mask {
        image_data = Some(pixels);
        additional.mask = Some(mask);
        editable_leaf = true;
    }
    let is_adjustment = additional.adjustment.is_some();
    if options.preserve_editability && !is_adjustment && !editable_leaf {
        match node.kind {
            NodeKind::Text => {
                if let Some(mut text) = convert::text_to_psd(
                    node,
                    left,
                    top,
                    f64::from(((bounds.right() - origin_x) * options.scale).round()),
                    f64::from(((bounds.bottom() - origin_y) * options.scale).round()),
                    options.scale,
                ) {
                    if let Some(open_pencil_graph::DataValue::Object(map)) = meta
                        && let Some(extras) = map.get("text")
                    {
                        super::text_meta::apply_text_extras(&mut text, extras);
                    }
                    additional.text = Some(text);
                    image_data = Some(rasterize_node(document, page, node_id, bounds, options)?);
                    editable_leaf = true;
                }
            }
            NodeKind::Vector => {
                let path =
                    node.plugin_data
                        .get(SVG_PATH_PLUGIN_KEY)
                        .and_then(|value| match value {
                            open_pencil_graph::DataValue::String(text) => Some(text.as_str()),
                            _ => None,
                        });
                if let Some(path) = path
                    && additional.vector_mask.is_none()
                {
                    additional.vector_mask =
                        convert::vector_from_svg_path(path).map(|mut paths| {
                            convert::vector_paths_to_canvas(
                                &mut paths,
                                left,
                                top,
                                f64::from(options.scale),
                            );
                            LayerVectorMask {
                                invert: Some(false),
                                not_link: Some(false),
                                disable: Some(false),
                                paths,
                                ..Default::default()
                            }
                        });
                }
                if let Some(fill) = convert::vector_color_from_paints(&node.fills) {
                    additional.vector_fill = Some(fill);
                }
                if let Some(stroke) =
                    convert::vector_stroke_from_strokes(&node.strokes, options.scale)
                {
                    additional.vector_stroke = Some(stroke);
                }
                image_data = Some(rasterize_node(document, page, node_id, bounds, options)?);
                editable_leaf = true;
            }
            _ => {}
        }
    }

    let is_vector = additional.vector_mask.is_some() || additional.vector_fill.is_some();
    if !editable_leaf && !is_adjustment {
        image_data = Some(
            if let Some(pixels) = direct_image_pixels(document, node, bounds, options, limits)? {
                pixels
            } else {
                rasterize_node(document, page, node_id, bounds, options)?
            },
        );
    }

    let effect_node = if is_vector && !node.strokes.is_empty() {
        let mut clone = node.clone();
        clone.strokes.clear();
        clone
    } else {
        node.clone()
    };
    additional.effects = effects_for_export(&effect_node, meta, options.scale);
    if additional.adjustment.is_some() {
        image_data = None;
    }

    Ok(Some(Layer {
        additional_info: additional,
        top: Some(top),
        left: Some(left),
        bottom: Some(completion_bottom(
            top,
            image_data.as_ref(),
            bounds,
            origin_y,
            options,
        )),
        right: Some(completion_right(
            left,
            image_data.as_ref(),
            bounds,
            origin_x,
            options,
        )),
        blend_mode: Some(blend),
        opacity: Some(opacity),
        hidden: Some(!node.visible),
        clipping: Some(clipping),
        image_data,
        ..Default::default()
    }))
}

fn completion_bottom(
    top: f64,
    image: Option<&PixelData>,
    bounds: Rect,
    origin_y: f32,
    options: &PsdExportOptions,
) -> f64 {
    image.map_or(
        f64::from((bounds.bottom() - origin_y) * options.scale),
        |pixels| top + f64::from(pixels.height),
    )
}

fn completion_right(
    left: f64,
    image: Option<&PixelData>,
    bounds: Rect,
    origin_x: f32,
    options: &PsdExportOptions,
) -> f64 {
    image.map_or(
        f64::from((bounds.right() - origin_x) * options.scale),
        |pixels| left + f64::from(pixels.width),
    )
}

fn blend_mode_for_export(node: &Node, meta: Option<&open_pencil_graph::DataValue>) -> PsdBlendMode {
    if let Some(meta) = meta
        && let Some(code) = convert::meta_str(meta, "blend_code")
        && let Some(original) = convert::psd_blend_from_code(code)
        && convert::graph_blend(original) == node.blend_mode
    {
        return original;
    }
    match node.blend_mode {
        BlendMode::PassThrough if matches!(node.kind, NodeKind::Group | NodeKind::Frame) => {
            PsdBlendMode::PassThrough
        }
        BlendMode::PassThrough => PsdBlendMode::Normal,
        mode => convert::psd_blend(mode),
    }
}

fn effects_for_export(
    node: &Node,
    meta: Option<&open_pencil_graph::DataValue>,
    scale: f32,
) -> Option<LayerEffectsInfo> {
    let graph_effects = convert::effects_to_psd(node, scale);
    let original = meta.and_then(|meta| match meta {
        open_pencil_graph::DataValue::Object(map) => map
            .get("effects")
            .and_then(super::effects_meta::effects_from_data),
        _ => None,
    });
    match original {
        None => graph_effects,
        Some(mut original) => {
            if let Some(graph) = graph_effects {
                if graph.drop_shadow.is_some() {
                    original.drop_shadow = graph.drop_shadow;
                }
                if graph.inner_shadow.is_some() {
                    original.inner_shadow = graph.inner_shadow;
                }
                if graph.stroke.is_some() {
                    original.stroke = graph.stroke;
                }
            }
            Some(original)
        }
    }
}

fn meta_number_array(meta: &open_pencil_graph::DataValue, key: &str) -> Option<Vec<f64>> {
    let open_pencil_graph::DataValue::Object(map) = meta else {
        return None;
    };
    let open_pencil_graph::DataValue::Array(items) = map.get(key)? else {
        return None;
    };
    items
        .iter()
        .map(|item| match item {
            open_pencil_graph::DataValue::Number(value) if value.is_finite() => Some(*value),
            _ => None,
        })
        .collect()
}

fn meta_number(meta: &open_pencil_graph::DataValue, key: &str) -> Option<f64> {
    let open_pencil_graph::DataValue::Object(map) = meta else {
        return None;
    };
    match map.get(key)? {
        open_pencil_graph::DataValue::Number(value) => Some(*value),
        _ => None,
    }
}

fn rasterize_node(
    document: &Document,
    page: NodeId,
    node_id: NodeId,
    bounds: Rect,
    options: &PsdExportOptions,
) -> Result<PixelData, IoError> {
    let viewport = Viewport::new(
        bounds.x,
        bounds.y,
        bounds.width,
        bounds.height,
        options.scale,
    );
    let image = render_node_cpu(document, page, node_id, viewport, Color::TRANSPARENT)
        .map_err(render_error)?;
    let mut pixels = to_pixel_data(&image);
    if pixels.width == 0 || pixels.height == 0 {
        pixels = PixelData {
            width: 1,
            height: 1,
            data: vec![0, 0, 0, 0],
        };
    }
    Ok(pixels)
}

fn preserved_mask_for_export(
    document: &Document,
    node: &Node,
    meta: Option<&open_pencil_graph::DataValue>,
    left: f64,
    top: f64,
    options: &PsdExportOptions,
    limits: &IoLimits,
) -> Result<Option<(PixelData, psd::LayerMaskData)>, IoError> {
    if (options.scale - 1.0).abs() > f32::EPSILON {
        return Ok(None);
    }
    let Some(meta) = meta else {
        return Ok(None);
    };
    let (Some(raw_ref), Some(mask_ref), Some(baked_ref)) = (
        convert::meta_str(meta, "mask_raw_ref"),
        convert::meta_str(meta, "mask_ref"),
        convert::meta_str(meta, "mask_baked_ref"),
    ) else {
        return Ok(None);
    };
    let unchanged = node.fills.iter().any(|paint| match &paint.kind {
        PaintKind::Image(image) => image.image_ref.as_str() == baked_ref,
        _ => false,
    });
    if !unchanged {
        return Ok(None);
    }
    let Some(raw_bytes) = document.image(raw_ref) else {
        return Ok(None);
    };
    let Some(mask_bytes) = document.image(mask_ref) else {
        return Ok(None);
    };
    let (raw_width, raw_height, raw_pixels) = assets::decode_png(raw_bytes, limits)?;
    let (mask_width, mask_height, mask_pixels) = assets::decode_png(mask_bytes, limits)?;
    let rel_left = meta_number(meta, "mask_rel_left").unwrap_or(0.0);
    let rel_top = meta_number(meta, "mask_rel_top").unwrap_or(0.0);
    let mask_rect_width = meta_number(meta, "mask_width").unwrap_or(f64::from(mask_width));
    let mask_rect_height = meta_number(meta, "mask_height").unwrap_or(f64::from(mask_height));
    let default_color = meta_number(meta, "mask_default").unwrap_or(0.0);
    let density = meta_number(meta, "mask_density").unwrap_or(1.0);
    let mask_left = left + rel_left;
    let mask_top = top + rel_top;
    let mask = psd::LayerMaskData {
        top: Some(mask_top),
        left: Some(mask_left),
        bottom: Some(mask_top + mask_rect_height),
        right: Some(mask_left + mask_rect_width),
        default_color: Some(default_color),
        disabled: Some(false),
        user_mask_density: Some(density),
        image_data: Some(PixelData {
            width: mask_width,
            height: mask_height,
            data: mask_pixels,
        }),
        ..Default::default()
    };
    let pixels = PixelData {
        width: raw_width,
        height: raw_height,
        data: raw_pixels,
    };
    Ok(Some((pixels, mask)))
}

fn direct_image_pixels(
    document: &Document,
    node: &Node,
    bounds: Rect,
    options: &PsdExportOptions,
    limits: &IoLimits,
) -> Result<Option<PixelData>, IoError> {
    if node.transform.rotation.abs() > f32::EPSILON
        || !node.effects.is_empty()
        || node.strokes.iter().any(|stroke| stroke.visible)
    {
        return Ok(None);
    }
    let [paint] = node.fills.as_slice() else {
        return Ok(None);
    };
    if !paint.visible || paint.opacity < 1.0 {
        return Ok(None);
    }
    let PaintKind::Image(image) = &paint.kind else {
        return Ok(None);
    };
    let Some(bytes) = document.image(image.image_ref.as_str()) else {
        return Ok(None);
    };
    let (width, height, rgba) = assets::decode_png(bytes, limits)?;
    let expected_width = (bounds.width * options.scale).round() as u32;
    let expected_height = (bounds.height * options.scale).round() as u32;
    if image.scale_mode != open_pencil_graph::ImageScaleMode::Fill
        || width != expected_width
        || height != expected_height
    {
        return Ok(None);
    }
    Ok(Some(PixelData {
        width,
        height,
        data: rgba,
    }))
}

fn to_pixel_data(image: &RgbaImage) -> PixelData {
    PixelData {
        width: image.width(),
        height: image.height(),
        data: image.pixels().to_vec(),
    }
}

fn has_alpha(pixels: &PixelData) -> bool {
    pixels
        .data
        .as_chunks::<4>()
        .0
        .iter()
        .any(|pixel| pixel[3] != 255)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_default_page() {
        let document = Document::new(open_pencil_graph::DocumentKind::Design);
        let page = resolve_page(&document, None).expect("default page");
        assert_eq!(Some(page), document.default_page());
    }

    #[test]
    fn rejects_unknown_page_name() {
        let document = Document::new(open_pencil_graph::DocumentKind::Design);
        let error = resolve_page(
            &document,
            Some(&PsdPageSelector::Name(String::from("Missing"))),
        )
        .expect_err("unknown page");
        assert!(matches!(error, IoError::InvalidValue(_)));
    }
}
