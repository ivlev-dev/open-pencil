//! Tailwind utility names for exported declarations and CSS expansion for imported classes.

use std::collections::BTreeSet;

use super::style::number_text;

pub(crate) fn declarations_to_utilities(
    declarations: &[(String, String)],
) -> (Vec<String>, Vec<(String, String)>) {
    let mut utilities = Vec::new();
    let mut leftover = Vec::new();
    for (property, value) in declarations {
        if let Some(class) = declaration_to_utility(property, value) {
            if !utilities.contains(&class) {
                utilities.push(class);
            }
        } else {
            leftover.push((property.clone(), value.clone()));
        }
    }
    (utilities, leftover)
}

fn arbitrary(value: &str) -> String {
    value.trim().replace(' ', "_")
}

fn spacing_scale(value: &str) -> Option<&'static str> {
    Some(match value {
        "0px" | "0" => "0",
        "2px" => "0.5",
        "4px" => "1",
        "6px" => "1.5",
        "8px" => "2",
        "10px" => "2.5",
        "12px" => "3",
        "14px" => "3.5",
        "16px" => "4",
        "20px" => "5",
        "24px" => "6",
        "28px" => "7",
        "32px" => "8",
        "36px" => "9",
        "40px" => "10",
        "44px" => "11",
        "48px" => "12",
        "56px" => "14",
        "64px" => "16",
        "80px" => "20",
        "96px" => "24",
        _ => return None,
    })
}

fn spacing_utility(prefix: &str, value: &str) -> String {
    if let Some(scale) = spacing_scale(value) {
        format!("{prefix}-{scale}")
    } else {
        format!("{prefix}-[{}]", arbitrary(value))
    }
}

fn slice_class(prefix: &str, value: &str) -> String {
    if let Some(scale) = spacing_scale(value) {
        format!("{prefix}-{scale}")
    } else {
        format!("{prefix}-[{}]", arbitrary(value))
    }
}

fn color_arbitrary(value: &str) -> String {
    let compact = value.trim().replace(' ', "");
    if compact == "#ffffff" {
        String::from("white")
    } else if compact == "#000000" {
        String::from("black")
    } else if compact == "transparent" {
        String::from("transparent")
    } else {
        format!("[{}]", arbitrary(&compact))
    }
}

fn radius_utility(value: &str) -> String {
    match value {
        "0px" => String::from("rounded-none"),
        "2px" => String::from("rounded-sm"),
        "4px" => String::from("rounded"),
        "6px" => String::from("rounded-md"),
        "8px" => String::from("rounded-lg"),
        "12px" => String::from("rounded-xl"),
        "16px" => String::from("rounded-2xl"),
        "24px" => String::from("rounded-3xl"),
        _ if value.ends_with("px") => {
            let numeric = value.trim_end_matches("px").parse::<f32>().unwrap_or(0.0);
            if numeric >= 9999.0 {
                String::from("rounded-full")
            } else {
                format!("rounded-[{}]", arbitrary(value))
            }
        }
        _ => format!("rounded-[{}]", arbitrary(value)),
    }
}

fn font_size_utility(value: &str) -> String {
    match value {
        "12px" => String::from("text-xs"),
        "14px" => String::from("text-sm"),
        "16px" => String::from("text-base"),
        "18px" => String::from("text-lg"),
        "20px" => String::from("text-xl"),
        "24px" => String::from("text-2xl"),
        "30px" => String::from("text-3xl"),
        "36px" => String::from("text-4xl"),
        "48px" => String::from("text-5xl"),
        "60px" => String::from("text-6xl"),
        _ => format!("text-[{}]", arbitrary(value)),
    }
}

fn font_weight_utility(value: &str) -> Option<&'static str> {
    Some(match value {
        "100" => "font-thin",
        "200" => "font-extralight",
        "300" => "font-light",
        "400" => "font-normal",
        "500" => "font-medium",
        "600" => "font-semibold",
        "700" => "font-bold",
        "800" => "font-extrabold",
        "900" => "font-black",
        _ => return None,
    })
}

fn align_utility(value: &str) -> Option<&'static str> {
    Some(match value {
        "flex-start" | "start" => "items-start",
        "center" => "items-center",
        "flex-end" | "end" => "items-end",
        "stretch" => "items-stretch",
        "baseline" => "items-baseline",
        _ => return None,
    })
}

fn justify_utility(value: &str) -> Option<&'static str> {
    Some(match value {
        "flex-start" | "start" => "justify-start",
        "center" => "justify-center",
        "flex-end" | "end" => "justify-end",
        "space-between" => "justify-between",
        "space-around" => "justify-around",
        "space-evenly" => "justify-evenly",
        _ => return None,
    })
}

fn display_utility(value: &str) -> Option<&'static str> {
    Some(match value {
        "flex" => "flex",
        "inline-flex" => "inline-flex",
        "grid" => "grid",
        "inline-grid" => "inline-grid",
        "block" => "block",
        "inline-block" => "inline-block",
        "inline" => "inline",
        "none" => "hidden",
        _ => return None,
    })
}

fn blend_utility(value: &str) -> Option<String> {
    let suffix = match value {
        "multiply" | "screen" | "overlay" | "darken" | "lighten" | "difference" | "exclusion"
        | "hue" | "saturation" | "color" | "luminosity" | "hard-light" | "soft-light"
        | "color-dodge" | "color-burn" | "plus-lighter" => value,
        _ => return None,
    };
    Some(format!("mix-blend-{suffix}"))
}

fn declaration_to_utility(property: &str, value: &str) -> Option<String> {
    let utility = match property {
        "position" => match value {
            "static" => String::from("static"),
            "relative" => String::from("relative"),
            "absolute" => String::from("absolute"),
            "fixed" => String::from("fixed"),
            "sticky" => String::from("sticky"),
            _ => return None,
        },
        "left" => slice_class("left", value),
        "top" => slice_class("top", value),
        "right" => slice_class("right", value),
        "bottom" => slice_class("bottom", value),
        "width" => {
            if value == "100%" {
                String::from("w-full")
            } else {
                format!("w-[{}]", arbitrary(value))
            }
        }
        "height" => {
            if value == "100%" {
                String::from("h-full")
            } else {
                format!("h-[{}]", arbitrary(value))
            }
        }
        "display" => String::from(display_utility(value)?),
        "object-fit" => match value {
            "cover" => String::from("object-cover"),
            "contain" => String::from("object-contain"),
            "fill" => String::from("object-fill"),
            "none" => String::from("object-none"),
            "scale-down" => String::from("object-scale-down"),
            _ => return None,
        },
        "flex-direction" => match value {
            "row" => String::from("flex-row"),
            "row-reverse" => String::from("flex-row-reverse"),
            "column" => String::from("flex-col"),
            "column-reverse" => String::from("flex-col-reverse"),
            _ => return None,
        },
        "flex-wrap" => match value {
            "wrap" => String::from("flex-wrap"),
            "wrap-reverse" => String::from("flex-wrap-reverse"),
            "nowrap" => String::from("flex-nowrap"),
            _ => return None,
        },
        "flex-grow" => format!("grow-[{}]", arbitrary(value)),
        "flex-shrink" => format!("shrink-[{}]", arbitrary(value)),
        "align-items" => String::from(align_utility(value)?),
        "justify-content" => String::from(justify_utility(value)?),
        "gap" => spacing_utility("gap", value),
        "column-gap" => spacing_utility("gap-x", value),
        "row-gap" => spacing_utility("gap-y", value),
        "padding" => padding_utilities(value).join(" "),
        "padding-top" => spacing_utility("pt", value),
        "padding-right" => spacing_utility("pr", value),
        "padding-bottom" => spacing_utility("pb", value),
        "padding-left" => spacing_utility("pl", value),
        "background-color" => format!("bg-{}", color_arbitrary(value)),
        "background-image" => format!("bg-[{}]", arbitrary(value)),
        "background-size" => match value {
            "cover" => String::from("bg-cover"),
            "contain" => String::from("bg-contain"),
            "auto" => String::from("bg-auto"),
            _ => format!("bg-[{}]", arbitrary(value)),
        },
        "background-repeat" => match value {
            "no-repeat" => String::from("bg-no-repeat"),
            "repeat" => String::from("bg-repeat"),
            _ => format!("bg-[{}]", arbitrary(value)),
        },
        "background-position" => match value {
            "center" => String::from("bg-center"),
            _ => format!("bg-[{}]", arbitrary(value)),
        },
        "border" => border_utilities(value)?,
        "border-radius" => radius_utility(value),
        "box-shadow" => format!("shadow-[{}]", arbitrary(value)),
        "filter" => filter_utilities(value)?,
        "backdrop-filter" => format!("backdrop-blur-[{}]", filter_value(value)?),
        "mix-blend-mode" => blend_utility(value)?,
        "opacity" => format!("opacity-[{}]", arbitrary(value)),
        "overflow" => match value {
            "hidden" => String::from("overflow-hidden"),
            "auto" => String::from("overflow-auto"),
            "scroll" => String::from("overflow-scroll"),
            "visible" => String::from("overflow-visible"),
            _ => return None,
        },
        "color" => format!("text-{}", color_arbitrary(value)),
        "font-family" => {
            let first = value
                .split(',')
                .next()
                .unwrap_or_default()
                .trim()
                .trim_matches('"');
            if first.eq_ignore_ascii_case("monospace") {
                String::from("font-mono")
            } else if first.eq_ignore_ascii_case("serif") {
                String::from("font-serif")
            } else {
                format!("font-[{}]", arbitrary(first))
            }
        }
        "font-size" => font_size_utility(value),
        "font-weight" => String::from(font_weight_utility(value)?),
        "font-style" => match value {
            "italic" => String::from("italic"),
            "normal" => String::from("not-italic"),
            _ => return None,
        },
        "letter-spacing" => format!("tracking-[{}]", arbitrary(value)),
        "line-height" => format!("leading-[{}]", arbitrary(value)),
        "text-align" => match value {
            "left" | "start" => String::from("text-left"),
            "center" => String::from("text-center"),
            "right" | "end" => String::from("text-right"),
            "justify" => String::from("text-justify"),
            _ => return None,
        },
        "text-decoration" => match value {
            "underline" => String::from("underline"),
            "line-through" => String::from("line-through"),
            _ => return None,
        },
        "text-transform" => match value {
            "uppercase" => String::from("uppercase"),
            "lowercase" => String::from("lowercase"),
            "capitalize" => String::from("capitalize"),
            _ => return None,
        },
        "white-space" => match value {
            "nowrap" => String::from("whitespace-nowrap"),
            "pre" => String::from("whitespace-pre"),
            "pre-wrap" => String::from("whitespace-pre-wrap"),
            _ => return None,
        },
        "transform" => transform_utilities(value)?,
        _ => return None,
    };
    Some(utility)
}

fn padding_utilities(value: &str) -> Vec<String> {
    let parts: Vec<&str> = value.split_whitespace().collect();
    match parts.as_slice() {
        [single] => vec![spacing_utility("p", single)],
        [top, right, bottom, left] => {
            if top == right && right == bottom && bottom == left {
                return vec![spacing_utility("p", top)];
            }
            if top == bottom && left == right {
                return vec![spacing_utility("py", top), spacing_utility("px", left)];
            }
            vec![
                spacing_utility("pt", top),
                spacing_utility("pr", right),
                spacing_utility("pb", bottom),
                spacing_utility("pl", left),
            ]
        }
        _ => vec![format!("p-[{}]", arbitrary(value))],
    }
}

fn border_utilities(value: &str) -> Option<String> {
    let mut color_start = None;
    let mut color_end = None;
    if let Some(start) = value.find("rgb")
        && let Some(close) = value.get(start..).and_then(|rest| rest.find(')'))
    {
        color_start = Some(start);
        color_end = Some(start.saturating_add(close).saturating_add(1));
    }
    let (color, rest) = if let (Some(start), Some(end)) = (color_start, color_end) {
        let color = value.get(start..end).unwrap_or("currentColor");
        let rest = format!(
            "{} {}",
            value.get(..start).unwrap_or(""),
            value.get(end..).unwrap_or("")
        );
        (color, rest)
    } else {
        let mut found = "currentColor";
        let mut rest = String::new();
        for token in value.split_whitespace() {
            if token.starts_with('#') {
                found = token;
            } else {
                rest.push_str(token);
                rest.push(' ');
            }
        }
        (found, rest)
    };
    let mut width = "1px";
    let mut style = "solid";
    for token in rest.split_whitespace() {
        if token.ends_with("px") {
            width = token;
        } else if matches!(token, "solid" | "dashed" | "dotted" | "double" | "none") {
            style = token;
        }
    }
    if style == "none" || width == "0px" {
        return Some(String::from("border-0"));
    }
    let mut parts = vec![match width {
        "1px" => String::from("border"),
        "2px" => String::from("border-2"),
        "4px" => String::from("border-4"),
        "8px" => String::from("border-8"),
        _ => format!("border-[{}]", arbitrary(width)),
    }];
    if style != "solid" {
        parts.push(format!("border-{style}"));
    }
    if color != "currentColor" {
        parts.push(format!("border-{}", color_arbitrary(color)));
    }
    Some(parts.join(" "))
}

fn filter_utilities(value: &str) -> Option<String> {
    let inner = value.trim().strip_prefix("blur(")?.strip_suffix(')')?;
    Some(format!("blur-[{}]", arbitrary(inner)))
}

fn filter_value(value: &str) -> Option<String> {
    Some(
        value
            .trim()
            .strip_prefix("blur(")?
            .strip_suffix(')')?
            .to_owned(),
    )
}

fn transform_utilities(value: &str) -> Option<String> {
    let inner = value.trim().strip_prefix("rotate(")?.strip_suffix(')')?;
    Some(format!("rotate-[{}]", arbitrary(inner)))
}

pub(crate) fn expand_classes(classes: &[String]) -> String {
    let mut unique = BTreeSet::new();
    for class in classes {
        for token in class.split_whitespace() {
            if !token.is_empty() {
                unique.insert(token.to_owned());
            }
        }
    }
    let mut css = String::new();
    for class in unique {
        let Some(rules) = rule_for_class(&class) else {
            continue;
        };
        for (selector_suffix, declarations) in rules {
            css.push('[');
            css.push_str("class~=\"");
            css.push_str(&class.replace('\\', "\\\\").replace('"', "\\\""));
            css.push_str("\"]");
            css.push_str(&selector_suffix);
            css.push_str(" { ");
            css.push_str(&declarations);
            css.push_str(" }\n");
        }
    }
    css
}

fn rule_for_class(class: &str) -> Option<Vec<(String, String)>> {
    if class.contains(':') && !class.starts_with('[') {
        return None;
    }
    if let Some(inner) = class
        .strip_prefix('[')
        .and_then(|value| value.strip_suffix(']'))
    {
        let (property, value) = inner.split_once(':')?;
        return Some(vec![(
            String::new(),
            format!("{}: {};", property.trim(), value.replace('_', " ")),
        )]);
    }
    let negative = class.starts_with('-');
    let positive = class.strip_prefix('-').unwrap_or(class);
    if let Some(value) = positive.strip_prefix("space-x-") {
        let length = scale_or_arbitrary(value, negative)?;
        return Some(vec![(
            String::from(" > * + *"),
            format!("margin-left: {length};"),
        )]);
    }
    if let Some(value) = positive.strip_prefix("space-y-") {
        let length = scale_or_arbitrary(value, negative)?;
        return Some(vec![(
            String::from(" > * + *"),
            format!("margin-top: {length};"),
        )]);
    }
    let declarations = class_declarations(positive, negative)?;
    Some(vec![(String::new(), declarations)])
}

fn length_value(raw: &str, negative: bool) -> Option<String> {
    let base = if let Some(inner) = raw.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
        inner.replace('_', " ")
    } else {
        let numeric = raw.parse::<f64>().ok()?;
        format!("{}px", crate::svg::format_number(numeric * 4.0))
    };
    if negative {
        if let Some(inner) = base.strip_prefix('-') {
            Some(inner.to_owned())
        } else {
            Some(format!("-{base}"))
        }
    } else {
        Some(base)
    }
}

fn scale_or_arbitrary(raw: &str, negative: bool) -> Option<String> {
    length_value(raw, negative)
}

fn length_px(raw: &str, negative: bool) -> Option<String> {
    let value = if let Some(inner) = raw.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
        inner.replace('_', " ")
    } else {
        let numeric: f64 = raw.parse().ok()?;
        format!("{}px", crate::svg::format_number(numeric))
    };
    if negative {
        Some(format!("-{value}"))
    } else {
        Some(value)
    }
}

fn color_value(raw: &str) -> Option<String> {
    if let Some(inner) = raw.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
        return Some(inner.replace('_', " "));
    }
    if let Some(color) = palette_color(raw) {
        return Some(color.to_owned());
    }
    None
}

fn palette_color(name: &str) -> Option<&'static str> {
    Some(match name {
        "white" => "#ffffff",
        "black" => "#000000",
        "transparent" => "transparent",
        "red-500" => "#ef4444",
        "red-600" => "#dc2626",
        "blue-500" => "#3b82f6",
        "blue-600" => "#2563eb",
        "green-500" => "#22c55e",
        "green-600" => "#16a34a",
        "gray-100" => "#f3f4f6",
        "gray-200" => "#e5e7eb",
        "gray-500" => "#6b7280",
        "gray-700" => "#374151",
        "gray-900" => "#111827",
        "slate-500" => "#64748b",
        "indigo-500" => "#6366f1",
        "amber-500" => "#f59e0b",
        "emerald-500" => "#10b981",
        "purple-500" => "#a855f7",
        "pink-500" => "#ec4899",
        "orange-500" => "#f97316",
        "teal-500" => "#14b8a6",
        "cyan-500" => "#06b6d4",
        "yellow-500" => "#eab308",
        _ => return None,
    })
}

fn radius_value(raw: &str) -> Option<String> {
    if let Some(inner) = raw.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
        return Some(inner.replace('_', " "));
    }
    Some(
        match raw {
            "none" => "0px",
            "sm" => "2px",
            "" => "4px",
            "md" => "6px",
            "lg" => "8px",
            "xl" => "12px",
            "2xl" => "16px",
            "3xl" => "24px",
            "full" => "9999px",
            _ => return None,
        }
        .to_owned(),
    )
}

fn font_size_value(raw: &str) -> Option<String> {
    if let Some(inner) = raw.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
        let value = inner.replace('_', " ");
        if value.starts_with('#') || value.starts_with("rgb") {
            return None;
        }
        return Some(value);
    }
    Some(
        match raw {
            "xs" => "12px",
            "sm" => "14px",
            "base" => "16px",
            "lg" => "18px",
            "xl" => "20px",
            "2xl" => "24px",
            "3xl" => "30px",
            "4xl" => "36px",
            "5xl" => "48px",
            "6xl" => "60px",
            _ => return None,
        }
        .to_owned(),
    )
}

fn class_declarations(class: &str, negative: bool) -> Option<String> {
    let fixed = match class {
        "flex" => "display: flex;",
        "inline-flex" => "display: inline-flex;",
        "grid" => "display: grid;",
        "inline-grid" => "display: inline-grid;",
        "block" => "display: block;",
        "inline-block" => "display: inline-block;",
        "inline" => "display: inline;",
        "hidden" => "display: none;",
        "flex-row" => "flex-direction: row;",
        "flex-row-reverse" => "flex-direction: row-reverse;",
        "flex-col" => "flex-direction: column;",
        "flex-col-reverse" => "flex-direction: column-reverse;",
        "flex-wrap" => "flex-wrap: wrap;",
        "flex-wrap-reverse" => "flex-wrap: wrap-reverse;",
        "flex-nowrap" => "flex-wrap: nowrap;",
        "flex-1" => "flex: 1 1 0%;",
        "flex-auto" => "flex: 1 1 auto;",
        "flex-initial" => "flex: 0 1 auto;",
        "flex-none" => "flex: none;",
        "grow" => "flex-grow: 1;",
        "shrink" => "flex-shrink: 1;",
        "items-start" => "align-items: flex-start;",
        "items-center" => "align-items: center;",
        "items-end" => "align-items: flex-end;",
        "items-stretch" => "align-items: stretch;",
        "items-baseline" => "align-items: baseline;",
        "justify-start" => "justify-content: flex-start;",
        "justify-center" => "justify-content: center;",
        "justify-end" => "justify-content: flex-end;",
        "justify-between" => "justify-content: space-between;",
        "justify-around" => "justify-content: space-around;",
        "justify-evenly" => "justify-content: space-evenly;",
        "static" => "position: static;",
        "relative" => "position: relative;",
        "absolute" => "position: absolute;",
        "fixed" => "position: fixed;",
        "sticky" => "position: sticky;",
        "inset-0" => "inset: 0px;",
        "overflow-hidden" => "overflow: hidden;",
        "overflow-visible" => "overflow: visible;",
        "overflow-auto" => "overflow: auto;",
        "overflow-scroll" => "overflow: scroll;",
        "round" | "rounded" => "border-radius: 4px;",
        "rounded-none" => "border-radius: 0px;",
        "rounded-sm" => "border-radius: 2px;",
        "rounded-md" => "border-radius: 6px;",
        "rounded-lg" => "border-radius: 8px;",
        "rounded-xl" => "border-radius: 12px;",
        "rounded-2xl" => "border-radius: 16px;",
        "rounded-3xl" => "border-radius: 24px;",
        "rounded-full" => "border-radius: 9999px;",
        "border" => "border: 1px solid #000000;",
        "border-0" => "border-width: 0px;",
        "border-2" => "border-width: 2px; border-style: solid;",
        "border-4" => "border-width: 4px; border-style: solid;",
        "border-8" => "border-width: 8px; border-style: solid;",
        "border-solid" => "border-style: solid;",
        "border-dashed" => "border-style: dashed;",
        "border-dotted" => "border-style: dotted;",
        "shadow" => "box-shadow: 0px 1px 3px rgba(0,0,0,0.2);",
        "shadow-sm" => "box-shadow: 0px 1px 2px rgba(0,0,0,0.1);",
        "shadow-md" => "box-shadow: 0px 4px 6px rgba(0,0,0,0.15);",
        "shadow-lg" => "box-shadow: 0px 10px 15px rgba(0,0,0,0.2);",
        "shadow-xl" => "box-shadow: 0px 20px 25px rgba(0,0,0,0.25);",
        "shadow-none" => "box-shadow: none;",
        "font-sans" => "font-family: sans-serif;",
        "font-serif" => "font-family: serif;",
        "font-mono" => "font-family: monospace;",
        "font-thin" => "font-weight: 100;",
        "font-extralight" => "font-weight: 200;",
        "font-light" => "font-weight: 300;",
        "font-normal" => "font-weight: 400;",
        "font-medium" => "font-weight: 500;",
        "font-semibold" => "font-weight: 600;",
        "font-bold" => "font-weight: 700;",
        "font-extrabold" => "font-weight: 800;",
        "font-black" => "font-weight: 900;",
        "italic" => "font-style: italic;",
        "not-italic" => "font-style: normal;",
        "text-left" => "text-align: left;",
        "text-center" => "text-align: center;",
        "text-right" => "text-align: right;",
        "text-justify" => "text-align: justify;",
        "uppercase" => "text-transform: uppercase;",
        "lowercase" => "text-transform: lowercase;",
        "capitalize" => "text-transform: capitalize;",
        "underline" => "text-decoration: underline;",
        "line-through" => "text-decoration: line-through;",
        "whitespace-nowrap" => "white-space: nowrap;",
        "whitespace-pre" => "white-space: pre;",
        "whitespace-pre-wrap" => "white-space: pre-wrap;",
        "leading-none" => "line-height: 1;",
        "leading-tight" => "line-height: 1.25;",
        "leading-normal" => "line-height: 1.5;",
        "leading-relaxed" => "line-height: 1.625;",
        "leading-loose" => "line-height: 2;",
        "tracking-tight" => "letter-spacing: -0.025em;",
        "tracking-normal" => "letter-spacing: 0em;",
        "tracking-wide" => "letter-spacing: 0.025em;",
        "tracking-wider" => "letter-spacing: 0.05em;",
        "blur-sm" => "filter: blur(4px);",
        "blur" => "filter: blur(8px);",
        "blur-md" => "filter: blur(12px);",
        "blur-lg" => "filter: blur(16px);",
        "backdrop-blur" => "backdrop-filter: blur(8px);",
        "list-disc" => "list-style-type: disc;",
        "list-decimal" => "list-style-type: decimal;",
        "object-cover" => "object-fit: cover;",
        "object-contain" => "object-fit: contain;",
        "object-fill" => "object-fit: fill;",
        "object-none" => "object-fit: none;",
        "object-scale-down" => "object-fit: scale-down;",
        "w-full" => "width: 100%;",
        "h-full" => "height: 100%;",
        "w-screen" => "width: 100vw;",
        "h-screen" => "height: 100vh;",
        "bg-gradient-to-r" => {
            "background-image: linear-gradient(to right, var(--tw-gradient-from), var(--tw-gradient-to));"
        }
        "bg-gradient-to-b" => {
            "background-image: linear-gradient(to bottom, var(--tw-gradient-from), var(--tw-gradient-to));"
        }
        _ => {
            return class_dynamic(class, negative).or_else(|| class_dynamic_with_negative(class));
        }
    };
    Some(fixed.to_owned())
}

fn class_dynamic(class: &str, negative: bool) -> Option<String> {
    for prefix in [
        "grid-cols-",
        "grid-rows-",
        "border-radius-",
        "rounded-tl-",
        "rounded-tr-",
        "rounded-br-",
        "rounded-bl-",
        "rounded-t-",
        "rounded-r-",
        "rounded-b-",
        "rounded-l-",
        "rounded-",
    ] {
        if let Some(raw) = class.strip_prefix(prefix) {
            if prefix == "grid-cols-" || prefix == "grid-rows-" {
                let count: u32 = raw.parse().ok()?;
                let property = if prefix == "grid-cols-" {
                    "grid-template-columns"
                } else {
                    "grid-template-rows"
                };
                return Some(format!("{property}: repeat({count}, minmax(0, 1fr));"));
            }
            let value = radius_value(raw)?;
            let property = match prefix {
                "rounded-tl-" => "border-top-left-radius",
                "rounded-tr-" => "border-top-right-radius",
                "rounded-br-" => "border-bottom-right-radius",
                "rounded-bl-" => "border-bottom-left-radius",
                "rounded-t-" => "border-top-left-radius",
                "rounded-r-" => "border-top-right-radius",
                "rounded-b-" => "border-bottom-right-radius",
                "rounded-l-" => "border-bottom-left-radius",
                _ => "border-radius",
            };
            return Some(format!("{property}: {value};"));
        }
    }
    if let Some(raw) = class.strip_prefix("p-") {
        return Some(format!("padding: {};", length_value(raw, negative)?));
    }
    if let Some(raw) = class.strip_prefix("px-") {
        let value = length_value(raw, negative)?;
        return Some(format!("padding-left: {value}; padding-right: {value};"));
    }
    if let Some(raw) = class.strip_prefix("py-") {
        let value = length_value(raw, negative)?;
        return Some(format!("padding-top: {value}; padding-bottom: {value};"));
    }
    for (prefix, property) in [
        ("pt-", "padding-top"),
        ("pr-", "padding-right"),
        ("pb-", "padding-bottom"),
        ("pl-", "padding-left"),
        ("gap-x-", "column-gap"),
        ("gap-y-", "row-gap"),
        ("gap-", "gap"),
        ("m-", "margin"),
        ("mt-", "margin-top"),
        ("mr-", "margin-right"),
        ("mb-", "margin-bottom"),
        ("ml-", "margin-left"),
        ("w-", "width"),
        ("h-", "height"),
        ("min-w-", "min-width"),
        ("max-w-", "max-width"),
        ("min-h-", "min-height"),
        ("max-h-", "max-height"),
        ("top-", "top"),
        ("right-", "right"),
        ("bottom-", "bottom"),
        ("left-", "left"),
    ] {
        if let Some(raw) = class.strip_prefix(prefix) {
            let value = match raw {
                "full" => String::from("100%"),
                "auto" => String::from("auto"),
                "screen" => String::from("100vw"),
                "min" => String::from("min-content"),
                "max" => String::from("max-content"),
                "fit" => String::from("fit-content"),
                "px" => String::from("1px"),
                _ => length_value(raw, negative)?,
            };
            return Some(format!("{property}: {value};"));
        }
    }
    if let Some(raw) = class.strip_prefix("bg-") {
        let color = color_value(raw)?;
        if color.starts_with("linear-gradient")
            || color.starts_with("radial-gradient")
            || color.starts_with("url(")
        {
            return Some(format!("background-image: {color};"));
        }
        return Some(format!("background-color: {color};"));
    }
    if let Some(raw) = class.strip_prefix("border-") {
        if let Some(color) = color_value(raw) {
            return Some(format!("border-color: {color};"));
        }
        if let Some(inner) = raw.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
            let value = inner.replace('_', " ");
            if value.ends_with("px") {
                return Some(format!("border-width: {value}; border-style: solid;"));
            }
            return Some(format!("border-color: {value};"));
        }
        if let Ok(width) = raw.parse::<f32>() {
            return Some(format!(
                "border-width: {}px; border-style: solid;",
                number_text(width)
            ));
        }
    }
    if let Some(raw) = class.strip_prefix("text-") {
        if let Some(size) = font_size_value(raw) {
            return Some(format!("font-size: {size};"));
        }
        if let Some(color) = color_value(raw) {
            return Some(format!("color: {color};"));
        }
        let trimmed = raw.trim_matches(|c| c == '[' || c == ']');
        if trimmed.ends_with("px") {
            return Some(format!("font-size: {};", trimmed.replace('_', " ")));
        }
    }
    if let Some(raw) = class.strip_prefix("leading-") {
        if let Some(inner) = raw.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
            return Some(format!("line-height: {};", inner.replace('_', " ")));
        }
        if let Ok(value) = raw.parse::<f32>() {
            return Some(format!("line-height: {};", number_text(value)));
        }
    }
    if let Some(raw) = class.strip_prefix("tracking-")
        && let Some(inner) = raw.strip_prefix('[').and_then(|v| v.strip_suffix(']'))
    {
        return Some(format!("letter-spacing: {};", inner.replace('_', " ")));
    }
    if let Some(raw) = class.strip_prefix("opacity-") {
        let value: f32 = raw.parse().ok()?;
        return Some(format!(
            "opacity: {};",
            number_text((value / 100.0).clamp(0.0, 1.0))
        ));
    }
    if let Some(raw) = class.strip_prefix("shadow-")
        && let Some(inner) = raw.strip_prefix('[').and_then(|v| v.strip_suffix(']'))
    {
        return Some(format!("box-shadow: {};", inner.replace('_', " ")));
    }
    if let Some(raw) = class.strip_prefix("blur-")
        && let Some(inner) = raw.strip_prefix('[').and_then(|v| v.strip_suffix(']'))
    {
        return Some(format!("filter: blur({});", inner.replace('_', " ")));
    }
    if let Some(raw) = class.strip_prefix("backdrop-blur-")
        && let Some(inner) = raw.strip_prefix('[').and_then(|v| v.strip_suffix(']'))
    {
        return Some(format!(
            "backdrop-filter: blur({});",
            inner.replace('_', " ")
        ));
    }
    if let Some(raw) = class.strip_prefix("z-") {
        let value: i32 = raw.parse().ok()?;
        return Some(format!("z-index: {value};"));
    }
    if let Some(raw) = class.strip_prefix("rotate-") {
        if let Some(inner) = raw.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
            let value = inner.replace('_', " ");
            let signed = if negative { format!("-{value}") } else { value };
            return Some(format!("rotate: {signed};"));
        }
        let degrees: f32 = raw.parse().ok()?;
        let signed = if negative { -degrees } else { degrees };
        return Some(format!("rotate: {}deg;", number_text(signed)));
    }
    if let Some(raw) = class.strip_prefix("font-")
        && let Some(inner) = raw.strip_prefix('[').and_then(|v| v.strip_suffix(']'))
    {
        let value = inner.replace('_', " ");
        if value.parse::<f32>().is_ok() {
            return Some(format!("font-weight: {value};"));
        }
        return Some(format!("font-family: {value};"));
    }
    if let Some(raw) = class.strip_prefix("rounded-") {
        let value = radius_value(raw)?;
        return Some(format!("border-radius: {value};"));
    }
    if let Some(raw) = class.strip_prefix("items-") {
        let value = match raw {
            "start" => "flex-start",
            "end" => "flex-end",
            "center" => "center",
            "stretch" => "stretch",
            "baseline" => "baseline",
            _ => return None,
        };
        return Some(format!("align-items: {value};"));
    }
    if let Some(raw) = class.strip_prefix("justify-") {
        let value = match raw {
            "start" => "flex-start",
            "end" => "flex-end",
            "center" => "center",
            "between" => "space-between",
            "around" => "space-around",
            "evenly" => "space-evenly",
            _ => return None,
        };
        return Some(format!("justify-content: {value};"));
    }
    if let Some(raw) = class.strip_prefix("mix-blend-") {
        return Some(format!("mix-blend-mode: {raw};"));
    }
    if let Some(raw) = class.strip_prefix("overflow-x-") {
        return Some(format!("overflow-x: {raw};"));
    }
    if let Some(raw) = class.strip_prefix("overflow-y-") {
        return Some(format!("overflow-y: {raw};"));
    }
    if let Some(raw) = class.strip_prefix("inset-x-") {
        let value = length_value(raw, negative)?;
        return Some(format!("left: {value}; right: {value};"));
    }
    if let Some(raw) = class.strip_prefix("inset-y-") {
        let value = length_value(raw, negative)?;
        return Some(format!("top: {value}; bottom: {value};"));
    }
    if let Some(raw) = class.strip_prefix("inset-") {
        let value = length_value(raw, negative)?;
        return Some(format!("inset: {value};"));
    }
    let _ = length_px;
    None
}

fn class_dynamic_with_negative(class: &str) -> Option<String> {
    let raw = class.strip_prefix("border-t-")?;
    let value = length_px(raw, false)?;
    Some(format!(
        "border-top-width: {value}; border-top-style: solid;"
    ))
}
