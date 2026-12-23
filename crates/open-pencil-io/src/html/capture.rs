//! Typed view of the Blitz layout capture JSON.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::IoError;

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Capture {
    #[expect(dead_code, reason = "capture metadata is kept for diagnostics")]
    pub(crate) engine: String,
    pub(crate) viewport: [f64; 2],
    #[serde(default)]
    pub(crate) initial: BTreeMap<String, String>,
    pub(crate) nodes: Vec<CapturedNode>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct CapturedNode {
    pub(crate) id: u64,
    #[serde(default)]
    pub(crate) parent: Option<usize>,
    #[serde(default)]
    pub(crate) text: Option<String>,
    #[serde(default)]
    pub(crate) tag: Option<String>,
    #[serde(default)]
    pub(crate) attrs: Option<BTreeMap<String, String>>,
    #[serde(rename = "box", default)]
    pub(crate) box_rect: Option<[f64; 4]>,
    #[serde(default)]
    pub(crate) style: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub(crate) computed: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub(crate) rects: Option<Vec<[f64; 5]>>,
    #[serde(default)]
    pub(crate) fragments: Option<Vec<[f64; 4]>>,
    #[serde(default)]
    pub(crate) lines: Option<Vec<CapturedLine>>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct CapturedLine {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct BoxRect {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
}

impl BoxRect {
    pub(crate) fn from_capture(values: Option<[f64; 4]>) -> Self {
        let Some([x, y, width, height]) = values else {
            return Self::default();
        };
        let finite = |value: f64| -> f32 {
            if value.is_finite() {
                crate::svg::to_f32(value)
            } else {
                0.0
            }
        };
        Self {
            x: finite(x),
            y: finite(y),
            width: finite(width).max(0.0),
            height: finite(height).max(0.0),
        }
    }

    pub(crate) fn right(self) -> f32 {
        self.x + self.width
    }

    pub(crate) fn bottom(self) -> f32 {
        self.y + self.height
    }
}

impl Capture {
    pub(crate) fn parse(json: &str) -> Result<Self, IoError> {
        let mut capture: Self = serde_json::from_str(json)
            .map_err(|_| IoError::InvalidHtml("malformed layout capture"))?;
        if capture.nodes.is_empty() {
            return Err(IoError::InvalidHtml("layout capture contains no nodes"));
        }
        let initial = capture.initial.clone();
        for node in &mut capture.nodes {
            let style = node.style.get_or_insert_with(BTreeMap::new);
            for (key, value) in &initial {
                style.entry(key.clone()).or_insert_with(|| value.clone());
            }
        }
        Ok(capture)
    }
}

impl CapturedNode {
    pub(crate) fn style(&self, name: &str) -> Option<&str> {
        self.style
            .as_ref()
            .and_then(|style| style.get(name))
            .map(String::as_str)
    }

    pub(crate) fn computed(&self, name: &str) -> Option<&str> {
        self.computed
            .as_ref()
            .and_then(|style| style.get(name))
            .map(String::as_str)
            .or_else(|| self.style(name))
    }

    pub(crate) fn attr(&self, name: &str) -> Option<&str> {
        let attrs = self.attrs.as_ref()?;
        if let Some(value) = attrs.get(name) {
            return Some(value.as_str());
        }
        attrs
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub(crate) fn rect(&self) -> BoxRect {
        BoxRect::from_capture(self.box_rect)
    }

    pub(crate) fn raw_text(&self) -> Option<&str> {
        self.text.as_deref()
    }

    pub(crate) fn tag_name(&self) -> Option<&str> {
        self.tag.as_deref()
    }

    pub(crate) fn text_bounds(&self) -> Option<BoxRect> {
        let mut bounds: Option<BoxRect> = None;
        let mut extend = |x: f64, y: f64, width: f64, height: f64| {
            if !x.is_finite() || !y.is_finite() || !width.is_finite() || !height.is_finite() {
                return;
            }
            let rect = BoxRect::from_capture(Some([x, y, width, height]));
            bounds = Some(match bounds {
                None => rect,
                Some(existing) => {
                    let left = existing.x.min(rect.x);
                    let top = existing.y.min(rect.y);
                    let right = existing.right().max(rect.right());
                    let bottom = existing.bottom().max(rect.bottom());
                    BoxRect {
                        x: left,
                        y: top,
                        width: right - left,
                        height: bottom - top,
                    }
                }
            });
        };
        if let Some(rects) = &self.rects {
            for rect in rects {
                if let [x, y, width, height, _] = rect.as_slice() {
                    extend(*x, *y, *width, *height);
                }
            }
        }
        if let Some(fragments) = &self.fragments {
            for rect in fragments {
                if let [x, y, width, height] = rect.as_slice() {
                    extend(*x, *y, *width, *height);
                }
            }
        }
        if let Some(lines) = &self.lines {
            for line in lines {
                extend(line.x, line.y, line.width, line.height);
            }
        }
        bounds
    }
}
