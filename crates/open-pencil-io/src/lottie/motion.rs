use std::collections::BTreeMap;

use open_pencil_graph::{Behavior, DataValue};
use smol_str::SmolStr;

use super::{LOTTIE_MOTION_ACTION, LOTTIE_MOTION_BEHAVIOR_ID};
use crate::{IoError, IoLimits};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum MotionProperty {
    Opacity,
    X,
    Y,
    Rotation,
    Scale,
    Width,
    Height,
}

impl MotionProperty {
    fn from_name(name: &str) -> Vec<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "opacity" | "o" => vec![Self::Opacity],
            "x" | "positionx" | "position.x" | "left" => vec![Self::X],
            "y" | "positiony" | "position.y" | "top" => vec![Self::Y],
            "rotation" | "r" | "rotate" => vec![Self::Rotation],
            "scale" | "s" => vec![Self::Scale],
            "width" | "w" => vec![Self::Width],
            "height" | "h" => vec![Self::Height],
            "position" | "p" => vec![Self::X, Self::Y],
            _ => Vec::new(),
        }
    }

    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::Opacity => "opacity",
            Self::X => "x",
            Self::Y => "y",
            Self::Rotation => "rotation",
            Self::Scale => "scale",
            Self::Width => "width",
            Self::Height => "height",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Easing {
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    Cubic([f32; 4]),
}

impl Easing {
    pub(super) fn parse(value: &DataValue) -> Self {
        match value {
            DataValue::String(text) => Self::parse_name(text),
            DataValue::Array(items) => {
                let numbers: Vec<f32> = items
                    .iter()
                    .filter_map(data_number)
                    .map(|value| {
                        #[expect(
                            clippy::cast_possible_truncation,
                            reason = "easing control points are bounded unit values"
                        )]
                        let value = value as f32;
                        value
                    })
                    .collect();
                if numbers.len() == 4 {
                    Self::Cubic([numbers[0], numbers[1], numbers[2], numbers[3]])
                } else {
                    Self::Linear
                }
            }
            DataValue::Object(object) => {
                let values = [
                    object.get("x1").and_then(data_number),
                    object.get("y1").and_then(data_number),
                    object.get("x2").and_then(data_number),
                    object.get("y2").and_then(data_number),
                ];
                if let [Some(x1), Some(y1), Some(x2), Some(y2)] = values {
                    #[expect(
                        clippy::cast_possible_truncation,
                        reason = "easing control points are bounded unit values"
                    )]
                    let cubic = [x1 as f32, y1 as f32, x2 as f32, y2 as f32];
                    Self::Cubic(cubic)
                } else {
                    Self::Linear
                }
            }
            _ => Self::Linear,
        }
    }

    pub(super) fn parse_name(text: &str) -> Self {
        match text.trim().to_ascii_lowercase().as_str() {
            "linear" => Self::Linear,
            "ease" | "ease-in-out" | "easeinout" => Self::EaseInOut,
            "ease-in" | "easein" => Self::EaseIn,
            "ease-out" | "easeout" => Self::EaseOut,
            other if other.starts_with("cubic-bezier(") && other.ends_with(')') => {
                let inner = &other["cubic-bezier(".len()..other.len() - 1];
                let numbers: Vec<f32> = inner
                    .split(',')
                    .filter_map(|part| part.trim().parse::<f32>().ok())
                    .collect();
                if numbers.len() == 4 {
                    Self::Cubic([numbers[0], numbers[1], numbers[2], numbers[3]])
                } else {
                    Self::Linear
                }
            }
            _ => Self::Linear,
        }
    }

    pub(super) fn name(self) -> String {
        match self {
            Self::Linear => String::from("linear"),
            Self::EaseIn => String::from("ease-in"),
            Self::EaseOut => String::from("ease-out"),
            Self::EaseInOut => String::from("ease"),
            Self::Cubic(values) => {
                if (values[0] - 0.42).abs() < 0.01
                    && values[1].abs() < 0.01
                    && (values[2] - 1.0).abs() < 0.01
                    && (values[3] - 1.0).abs() < 0.01
                {
                    String::from("ease-in")
                } else if values[0].abs() < 0.01
                    && values[1].abs() < 0.01
                    && (values[2] - 0.58).abs() < 0.01
                    && (values[3] - 1.0).abs() < 0.01
                {
                    String::from("ease-out")
                } else if (values[0] - 0.42).abs() < 0.01
                    && values[1].abs() < 0.01
                    && (values[2] - 0.58).abs() < 0.01
                    && (values[3] - 1.0).abs() < 0.01
                {
                    String::from("ease")
                } else {
                    format!(
                        "cubic-bezier({}, {}, {}, {})",
                        values[0], values[1], values[2], values[3]
                    )
                }
            }
        }
    }

    pub(super) const fn out_tangent(self) -> (f32, f32) {
        match self {
            Self::Linear => (0.333, 0.333),
            Self::EaseIn => (0.42, 0.0),
            Self::EaseOut => (0.0, 0.0),
            Self::EaseInOut => (0.42, 0.0),
            Self::Cubic(values) => (values[0], values[1]),
        }
    }

    pub(super) const fn in_tangent(self) -> (f32, f32) {
        match self {
            Self::Linear => (0.667, 0.667),
            Self::EaseIn => (1.0, 1.0),
            Self::EaseOut => (0.58, 1.0),
            Self::EaseInOut => (0.58, 1.0),
            Self::Cubic(values) => (values[2], values[3]),
        }
    }

    pub(super) fn from_tangents(out_x: f32, out_y: f32, in_x: f32, in_y: f32) -> Self {
        let cubic = Self::Cubic([out_x, out_y, in_x, in_y]);
        match cubic.name().as_str() {
            "ease" => Self::EaseInOut,
            "ease-in" => Self::EaseIn,
            "ease-out" => Self::EaseOut,
            "linear" => Self::Linear,
            _ => cubic,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Keyframe {
    pub frame: f32,
    pub value: f32,
    pub easing: Easing,
}

pub(super) fn data_number(value: &DataValue) -> Option<f64> {
    match value {
        DataValue::Number(number) if number.is_finite() => Some(*number),
        _ => None,
    }
}

fn number_to_f32(value: f64) -> f32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "behavior numbers come from finite 32-bit document values"
    )]
    let result = value as f32;
    result
}

pub(super) fn is_motion_behavior(behavior: &Behavior) -> bool {
    behavior.enabled
        && (behavior.action.eq_ignore_ascii_case(LOTTIE_MOTION_ACTION)
            || behavior.trigger.eq_ignore_ascii_case(LOTTIE_MOTION_ACTION)
            || behavior
                .name
                .to_ascii_lowercase()
                .contains(LOTTIE_MOTION_ACTION)
            || behavior.parameters.contains_key("keyframes")
            || behavior.parameters.contains_key("tracks"))
}

pub(super) fn parse_behavior_tracks(
    behaviors: &[Behavior],
    frame_rate: f32,
    limits: &IoLimits,
) -> Result<BTreeMap<MotionProperty, Vec<Keyframe>>, IoError> {
    let mut tracks: BTreeMap<MotionProperty, Vec<Keyframe>> = BTreeMap::new();
    for behavior in behaviors {
        if !is_motion_behavior(behavior) {
            continue;
        }
        if behavior.id.len() > limits.max_string_bytes
            || behavior.name.len() > limits.max_string_bytes
            || behavior.trigger.len() > limits.max_string_bytes
            || behavior.action.len() > limits.max_string_bytes
        {
            return Err(IoError::LimitExceeded {
                kind: "string bytes",
                limit: u64::try_from(limits.max_string_bytes).unwrap_or(u64::MAX),
                actual: u64::try_from(
                    behavior
                        .id
                        .len()
                        .max(behavior.name.len())
                        .max(behavior.trigger.len())
                        .max(behavior.action.len()),
                )
                .unwrap_or(u64::MAX),
            });
        }
        if let Some(DataValue::Object(track_map)) = behavior.parameters.get("tracks") {
            for (name, value) in track_map {
                let properties = MotionProperty::from_name(name);
                if properties.is_empty() {
                    continue;
                }
                if let DataValue::Array(items) = value {
                    parse_frame_list(items, &properties, frame_rate, &mut tracks);
                }
            }
        }
        for key in ["keyframes", "frames"] {
            if let Some(DataValue::Array(items)) = behavior.parameters.get(key) {
                parse_frame_list(items, &[], frame_rate, &mut tracks);
            }
        }
    }
    for frames in tracks.values_mut() {
        frames.sort_by(|left, right| {
            left.frame
                .partial_cmp(&right.frame)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    }
    Ok(tracks)
}

fn parse_frame_list(
    items: &[DataValue],
    default_properties: &[MotionProperty],
    frame_rate: f32,
    tracks: &mut BTreeMap<MotionProperty, Vec<Keyframe>>,
) {
    for item in items {
        let DataValue::Object(object) = item else {
            continue;
        };
        let property_name = object
            .get("property")
            .or_else(|| object.get("name"))
            .and_then(|value| match value {
                DataValue::String(text) => Some(text.as_str()),
                _ => None,
            });
        let properties: Vec<MotionProperty> = match property_name {
            Some(name) => MotionProperty::from_name(name),
            None => default_properties.to_vec(),
        };
        if properties.is_empty() {
            continue;
        }
        let frame = if let Some(value) = object
            .get("t")
            .or_else(|| object.get("frame"))
            .and_then(data_number)
        {
            number_to_f32(value)
        } else if let Some(seconds) = object.get("time").and_then(data_number) {
            number_to_f32(seconds * f64::from(frame_rate))
        } else {
            0.0
        };
        let easing = object
            .get("easing")
            .or_else(|| object.get("ease"))
            .map(Easing::parse)
            .unwrap_or(Easing::Linear);
        let value = object.get("value").or_else(|| object.get("v"));
        let Some(value) = value else {
            continue;
        };
        let numbers: Vec<f32> = match value {
            DataValue::Number(number) if number.is_finite() => {
                vec![number_to_f32(*number)]
            }
            DataValue::Array(values) => values
                .iter()
                .filter_map(data_number)
                .map(number_to_f32)
                .collect(),
            _ => Vec::new(),
        };
        if numbers.is_empty() {
            continue;
        }
        for property in properties {
            let raw = match (property, numbers.len()) {
                (MotionProperty::Y, 2) => numbers[1],
                _ => numbers[0],
            };
            tracks.entry(property).or_default().push(Keyframe {
                frame,
                value: raw,
                easing,
            });
        }
    }
}

pub(super) fn build_behavior(tracks: &BTreeMap<MotionProperty, Vec<Keyframe>>) -> Option<Behavior> {
    if tracks.is_empty() {
        return None;
    }
    let mut track_map = BTreeMap::new();
    for (property, frames) in tracks {
        if frames.is_empty() {
            continue;
        }
        let items: Vec<DataValue> = frames
            .iter()
            .map(|frame| {
                let mut object = BTreeMap::new();
                object.insert(SmolStr::new("t"), DataValue::Number(f64::from(frame.frame)));
                object.insert(
                    SmolStr::new("value"),
                    DataValue::Number(f64::from(frame.value)),
                );
                object.insert(
                    SmolStr::new("easing"),
                    DataValue::String(frame.easing.name()),
                );
                DataValue::Object(object)
            })
            .collect();
        track_map.insert(SmolStr::new(property.name()), DataValue::Array(items));
    }
    if track_map.is_empty() {
        return None;
    }
    let mut behavior = Behavior::new(
        LOTTIE_MOTION_BEHAVIOR_ID,
        "Motion",
        "motion",
        LOTTIE_MOTION_ACTION,
    );
    behavior
        .parameters
        .insert(SmolStr::new("tracks"), DataValue::Object(track_map));
    Some(behavior)
}

pub(super) fn sample_track(frames: &[Keyframe], base: f32, time: f32) -> f32 {
    if frames.is_empty() {
        return base;
    }
    let first = frames.first().map(|frame| frame.value).unwrap_or(base);
    if time <= frames.first().map(|frame| frame.frame).unwrap_or(time) {
        return first;
    }
    let last = frames.last().map(|frame| frame.value).unwrap_or(base);
    if time >= frames.last().map(|frame| frame.frame).unwrap_or(time) {
        return last;
    }
    for pair in frames.windows(2) {
        let [left, right] = pair else {
            continue;
        };
        if time >= left.frame && time <= right.frame {
            let span = right.frame - left.frame;
            if span <= 0.0 {
                return right.value;
            }
            let factor = (time - left.frame) / span;
            return left.value + (right.value - left.value) * factor;
        }
    }
    last
}
