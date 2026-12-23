//! Human-readable table and SVG report formatting.

use std::fmt::Write as _;

use crate::ScenarioResult;

/// Formats results as an aligned plain-text table.
#[must_use]
pub fn format_table(results: &[ScenarioResult]) -> String {
    let mut output = String::new();
    let header = format!(
        "{:<20} {:>4} {:>10} {:>10} {:>10} {:>10} {:>11}  {}\n",
        "scenario", "iter", "mean_ms", "median_ms", "min_ms", "max_ms", "peak_rss_kb", "notes"
    );
    output.push_str(&header);
    output.push_str(&"-".repeat(header.len()));
    output.push('\n');
    for result in results {
        let notes = result.skipped.clone().unwrap_or_default();
        let row = format!(
            "{:<20} {:>4} {:>10.3} {:>10.3} {:>10.3} {:>10.3} {:>11}  {}\n",
            result.scenario,
            result.iterations,
            result.mean_ms,
            result.median_ms,
            result.min_ms,
            result.max_ms,
            result.peak_rss_kb,
            notes
        );
        output.push_str(&row);
    }
    output
}

/// Formats results as a standalone SVG bar chart of mean durations and peak RSS.
#[must_use]
pub fn format_svg(results: &[ScenarioResult]) -> String {
    let row_height = 34.0_f64;
    let top = 46.0_f64;
    let width = 980.0_f64;
    let height = top + row_height * results.len() as f64 + 24.0;
    let label_width = 190.0_f64;
    let bar_width = 470.0_f64;
    let max_mean = results
        .iter()
        .map(|result| result.mean_ms)
        .fold(0.0_f64, f64::max)
        .max(0.001);
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" viewBox=\"0 0 {width} {height}\">\n\
         <rect width=\"100%\" height=\"100%\" fill=\"#ffffff\"/>\n\
         <text x=\"16\" y=\"28\" font-family=\"monospace\" font-size=\"16\" font-weight=\"700\" fill=\"#111827\">OpenPencil Rust benchmarks (mean ms, peak RSS)</text>\n"
    );
    for (index, result) in results.iter().enumerate() {
        let y = top + row_height * index as f64;
        let length = if result.skipped.is_some() {
            0.0
        } else {
            (result.mean_ms / max_mean * bar_width).clamp(0.0, bar_width)
        };
        let label = escape_xml(&result.scenario);
        let value = if result.skipped.is_some() {
            "skipped".to_owned()
        } else {
            format!(
                "{:.2} ms  {:.1} MB",
                result.mean_ms,
                result.peak_rss_kb as f64 / 1024.0
            )
        };
        let _ = writeln!(
            svg,
            "<text x=\"16\" y=\"{:.1}\" font-family=\"monospace\" font-size=\"12\" fill=\"#111827\">{label}</text>",
            y + 18.0
        );
        let _ = writeln!(
            svg,
            "<rect x=\"{label_width:.1}\" y=\"{:.1}\" width=\"{length:.2}\" height=\"18\" rx=\"3\" fill=\"#2563eb\"/>",
            y + 4.0
        );
        let _ = writeln!(
            svg,
            "<text x=\"{:.1}\" y=\"{:.1}\" font-family=\"monospace\" font-size=\"11\" fill=\"#374151\">{value}</text>",
            label_width + bar_width + 16.0,
            y + 18.0
        );
    }
    svg.push_str("</svg>\n");
    svg
}

fn escape_xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
