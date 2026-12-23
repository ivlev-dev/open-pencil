//! Performance and memory benchmarks for the Rust OpenPencil rewrite.

mod memory;
mod report;
mod scenarios;

use std::fmt;
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

pub use memory::{current_rss_kb, peak_rss_kb, reset_peak_rss};
pub use report::{format_svg, format_table};
pub use scenarios::{run_scenario, scenario_names};

/// Error raised while running a benchmark scenario.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BenchError {
    message: String,
}

impl BenchError {
    /// Creates an error with a human-readable message.
    #[must_use]
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for BenchError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for BenchError {}

impl From<std::io::Error> for BenchError {
    fn from(error: std::io::Error) -> Self {
        Self::new(error.to_string())
    }
}

impl From<serde_json::Error> for BenchError {
    fn from(error: serde_json::Error) -> Self {
        Self::new(error.to_string())
    }
}

/// One benchmark scenario result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScenarioResult {
    /// Scenario identifier.
    pub scenario: String,
    /// Number of measured iterations.
    pub iterations: usize,
    /// Arithmetic mean duration in milliseconds.
    pub mean_ms: f64,
    /// Median duration in milliseconds.
    pub median_ms: f64,
    /// Minimum duration in milliseconds.
    pub min_ms: f64,
    /// Maximum duration in milliseconds.
    pub max_ms: f64,
    /// Peak resident set size in kilobytes.
    pub peak_rss_kb: u64,
    /// Resident set size before the measured iterations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rss_start_kb: Option<u64>,
    /// Resident set size after the measured iterations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rss_end_kb: Option<u64>,
    /// Resident set size change across the scenario in kilobytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rss_growth_kb: Option<i64>,
    /// Least-squares RSS growth per iteration in kilobytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rss_slope_kb_per_cycle: Option<f64>,
    /// Reason the scenario was skipped, when it could not run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<String>,
}

/// Performance and memory ceilings for one scenario.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScenarioBudget {
    /// Scenario identifier.
    pub scenario: &'static str,
    /// Maximum accepted mean duration in milliseconds.
    pub max_mean_ms: f64,
    /// Maximum accepted peak RSS in kilobytes.
    pub max_peak_rss_kb: u64,
    /// Maximum accepted RSS growth in kilobytes, when tracked.
    pub max_rss_growth_kb: Option<u64>,
    /// Maximum accepted least-squares RSS slope in kilobytes per cycle.
    pub max_rss_slope_kb_per_cycle: Option<f64>,
}

const BUDGETS: &[ScenarioBudget] = &[
    ScenarioBudget {
        scenario: "fig_create",
        max_mean_ms: 500.0,
        max_peak_rss_kb: 512 * 1024,
        max_rss_growth_kb: None,
        max_rss_slope_kb_per_cycle: None,
    },
    ScenarioBudget {
        scenario: "fig_write",
        max_mean_ms: 500.0,
        max_peak_rss_kb: 512 * 1024,
        max_rss_growth_kb: None,
        max_rss_slope_kb_per_cycle: None,
    },
    ScenarioBudget {
        scenario: "fig_open",
        max_mean_ms: 500.0,
        max_peak_rss_kb: 512 * 1024,
        max_rss_growth_kb: None,
        max_rss_slope_kb_per_cycle: None,
    },
    ScenarioBudget {
        scenario: "fig_open_fixture",
        max_mean_ms: 500.0,
        max_peak_rss_kb: 512 * 1024,
        max_rss_growth_kb: None,
        max_rss_slope_kb_per_cycle: None,
    },
    ScenarioBudget {
        scenario: "layout_flex_grid",
        max_mean_ms: 500.0,
        max_peak_rss_kb: 512 * 1024,
        max_rss_growth_kb: None,
        max_rss_slope_kb_per_cycle: None,
    },
    ScenarioBudget {
        scenario: "render_png_1000",
        max_mean_ms: 5_000.0,
        max_peak_rss_kb: 1024 * 1024,
        max_rss_growth_kb: None,
        max_rss_slope_kb_per_cycle: None,
    },
    ScenarioBudget {
        scenario: "render_png_2000",
        max_mean_ms: 8_000.0,
        max_peak_rss_kb: 1536 * 1024,
        max_rss_growth_kb: None,
        max_rss_slope_kb_per_cycle: None,
    },
    ScenarioBudget {
        scenario: "svg_export",
        max_mean_ms: 3_000.0,
        max_peak_rss_kb: 768 * 1024,
        max_rss_growth_kb: None,
        max_rss_slope_kb_per_cycle: None,
    },
    ScenarioBudget {
        scenario: "svg_export_fixture",
        max_mean_ms: 3_000.0,
        max_peak_rss_kb: 768 * 1024,
        max_rss_growth_kb: None,
        max_rss_slope_kb_per_cycle: None,
    },
    ScenarioBudget {
        scenario: "vector_effects",
        max_mean_ms: 5_000.0,
        max_peak_rss_kb: 1024 * 1024,
        max_rss_growth_kb: None,
        max_rss_slope_kb_per_cycle: None,
    },
    ScenarioBudget {
        scenario: "cli_startup",
        max_mean_ms: 2_000.0,
        max_peak_rss_kb: 512 * 1024,
        max_rss_growth_kb: None,
        max_rss_slope_kb_per_cycle: None,
    },
    ScenarioBudget {
        scenario: "acp_streaming",
        max_mean_ms: 2_000.0,
        max_peak_rss_kb: 256 * 1024,
        max_rss_growth_kb: None,
        max_rss_slope_kb_per_cycle: None,
    },
    ScenarioBudget {
        scenario: "memory_leak",
        max_mean_ms: 2_000.0,
        max_peak_rss_kb: 786 * 1024,
        max_rss_growth_kb: Some(32 * 1024),
        max_rss_slope_kb_per_cycle: Some(512.0),
    },
];

/// Returns the default budgets for every scenario.
#[must_use]
pub fn budgets() -> &'static [ScenarioBudget] {
    BUDGETS
}

/// Returns the budget for one scenario.
#[must_use]
pub fn budget_for(scenario: &str) -> Option<&'static ScenarioBudget> {
    BUDGETS.iter().find(|budget| budget.scenario == scenario)
}

/// Options controlling one benchmark run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOptions {
    /// Number of measured iterations per scenario.
    pub iterations: usize,
    /// Optional substring filter for scenario names.
    pub filter: Option<String>,
    /// Whether to evaluate budgets and report violations.
    pub check: bool,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            iterations: 3,
            filter: None,
            check: false,
        }
    }
}

/// Results and budget violations from one run.
#[derive(Debug, Clone, PartialEq)]
pub struct RunReport {
    /// Measured scenarios in execution order.
    pub results: Vec<ScenarioResult>,
    /// Budget violations, empty when every check passed or checking was disabled.
    pub violations: Vec<String>,
}

/// Whether checks are enabled through `OPEN_PENCIL_BENCH_CHECK`.
#[must_use]
pub fn check_enabled_from_env() -> bool {
    std::env::var("OPEN_PENCIL_BENCH_CHECK")
        .is_ok_and(|value| matches!(value.as_str(), "1" | "true" | "TRUE" | "yes"))
}

/// Runs the selected benchmark scenarios.
pub fn run(options: &RunOptions) -> Result<RunReport, BenchError> {
    if options.iterations == 0 {
        return Err(BenchError::new("iterations must be at least 1"));
    }
    let selected: Vec<&str> = scenario_names()
        .iter()
        .copied()
        .filter(|name| {
            options
                .filter
                .as_deref()
                .is_none_or(|filter| name.contains(filter))
        })
        .collect();
    if selected.is_empty() {
        return Err(BenchError::new(format!(
            "no scenarios match filter {:?}",
            options.filter
        )));
    }
    let mut results = Vec::with_capacity(selected.len());
    for name in selected {
        results.push(run_scenario(name, options.iterations)?);
    }
    let violations = if options.check {
        evaluate_budgets(&results)
    } else {
        Vec::new()
    };
    Ok(RunReport {
        results,
        violations,
    })
}

/// Evaluates measured results against budgets and environment overrides.
#[must_use]
pub fn evaluate_budgets(results: &[ScenarioResult]) -> Vec<String> {
    let max_mean_override = env_f64("OPEN_PENCIL_BENCH_MAX_MEAN_MS");
    let max_rss_override = env_u64("OPEN_PENCIL_BENCH_MAX_RSS_KB");
    let max_growth_override = env_u64("OPEN_PENCIL_BENCH_MAX_RSS_GROWTH_KB");
    let max_slope_override = env_f64("OPEN_PENCIL_BENCH_MAX_RSS_SLOPE_KB");
    let mut violations = Vec::new();
    for result in results {
        if result.skipped.is_some() {
            continue;
        }
        let Some(budget) = budget_for(&result.scenario) else {
            violations.push(format!("{}: no budget is defined", result.scenario));
            continue;
        };
        let max_mean = max_mean_override.unwrap_or(budget.max_mean_ms);
        if result.mean_ms > max_mean {
            violations.push(format!(
                "{}: mean {:.3} ms exceeds {:.3} ms",
                result.scenario, result.mean_ms, max_mean
            ));
        }
        let max_rss = max_rss_override.unwrap_or(budget.max_peak_rss_kb);
        if result.peak_rss_kb > max_rss {
            violations.push(format!(
                "{}: peak RSS {} kB exceeds {} kB",
                result.scenario, result.peak_rss_kb, max_rss
            ));
        }
        if let Some(limit) = budget.max_rss_growth_kb {
            let limit = max_growth_override.unwrap_or(limit);
            let growth = result.rss_growth_kb.unwrap_or(0).max(0);
            let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
            if growth > limit_i64 {
                violations.push(format!(
                    "{}: RSS grew {} kB, over {} kB",
                    result.scenario, growth, limit_i64
                ));
            }
        }
        if let Some(limit) = budget.max_rss_slope_kb_per_cycle {
            let limit = max_slope_override.unwrap_or(limit);
            if let Some(slope) = result.rss_slope_kb_per_cycle
                && slope > limit
            {
                violations.push(format!(
                    "{}: RSS slope {:.1} kB/cycle exceeds {:.1} kB/cycle",
                    result.scenario, slope, limit
                ));
            }
        }
    }
    violations
}

fn env_f64(name: &str) -> Option<f64> {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value >= 0.0)
}

fn env_u64(name: &str) -> Option<u64> {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
}

#[expect(
    clippy::too_many_arguments,
    reason = "benchmark aggregation receives the RSS samples alongside timing samples"
)]
pub(crate) fn finish_result(
    scenario: &str,
    iterations: usize,
    mut samples: Vec<f64>,
    peak_rss_kb: u64,
    rss_start_kb: Option<u64>,
    rss_end_kb: Option<u64>,
    rss_growth_kb: Option<i64>,
    rss_slope_kb_per_cycle: Option<f64>,
) -> ScenarioResult {
    let mean_ms = if samples.is_empty() {
        0.0
    } else {
        samples.iter().sum::<f64>() / samples.len() as f64
    };
    samples.sort_by(f64::total_cmp);
    let min_ms = samples.first().copied().unwrap_or(0.0);
    let max_ms = samples.last().copied().unwrap_or(0.0);
    let median_ms = if samples.is_empty() {
        0.0
    } else if samples.len() % 2 == 1 {
        samples[samples.len() / 2]
    } else {
        (samples[samples.len() / 2 - 1] + samples[samples.len() / 2]) / 2.0
    };
    ScenarioResult {
        scenario: scenario.to_owned(),
        iterations,
        mean_ms,
        median_ms,
        min_ms,
        max_ms,
        peak_rss_kb,
        rss_start_kb,
        rss_end_kb,
        rss_growth_kb,
        rss_slope_kb_per_cycle,
        skipped: None,
    }
}

/// Returns the current Unix timestamp in seconds for report metadata.
#[must_use]
pub fn unix_timestamp() -> u64 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}
