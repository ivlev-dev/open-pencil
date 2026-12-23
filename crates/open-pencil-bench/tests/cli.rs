#[cfg(test)]
mod tests {
    use std::process::Command;

    use open_pencil_bench::{ScenarioResult, format_svg, format_table};

    const BIN: &str = env!("CARGO_BIN_EXE_open-pencil-bench");

    fn run(args: &[&str]) -> std::process::Output {
        Command::new(BIN)
            .args(args)
            .output()
            .expect("bench binary spawns")
    }

    fn parse_results(output: &std::process::Output) -> Vec<ScenarioResult> {
        assert!(
            output.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).expect("valid JSON results")
    }

    #[test]
    fn json_output_has_metrics_and_rss() {
        let output = run(&["--iterations", "1", "--filter", "fig_open", "--json"]);
        let results = parse_results(&output);
        assert_eq!(results.len(), 2);
        for result in &results {
            assert_eq!(result.iterations, 1);
            assert!(result.scenario.starts_with("fig_open"));
            assert!(result.mean_ms > 0.0);
            assert!(result.median_ms > 0.0);
            assert!(result.min_ms > 0.0);
            assert!(result.max_ms >= result.min_ms);
            assert!(result.peak_rss_kb > 0);
            assert!(result.skipped.is_none());
        }
        let json: serde_json::Value =
            serde_json::from_slice(&output.stdout).expect("valid JSON value");
        let first = json
            .as_array()
            .and_then(|items| items.first())
            .and_then(serde_json::Value::as_object)
            .expect("result object");
        for field in [
            "scenario",
            "iterations",
            "mean_ms",
            "median_ms",
            "min_ms",
            "max_ms",
            "peak_rss_kb",
        ] {
            assert!(first.contains_key(field), "missing field {field}");
        }
    }

    #[test]
    fn table_and_svg_reports_render() {
        let output = run(&["--iterations", "1", "--filter", "acp_streaming"]);
        assert!(output.status.success());
        let table = String::from_utf8_lossy(&output.stdout);
        assert!(table.contains("acp_streaming"));
        assert!(table.contains("mean_ms"));
        assert!(table.contains("peak_rss_kb"));
        let svg_output = run(&["--iterations", "1", "--filter", "acp_streaming", "--svg"]);
        assert!(svg_output.status.success());
        let svg = String::from_utf8_lossy(&svg_output.stdout);
        assert!(svg.contains("<svg"));
        assert!(svg.contains("acp_streaming"));
    }

    #[test]
    fn memory_leak_reports_rss_trend_fields() {
        let output = run(&["--iterations", "1", "--filter", "memory_leak", "--json"]);
        let results = parse_results(&output);
        assert_eq!(results.len(), 1);
        let result = &results[0];
        assert_eq!(result.scenario, "memory_leak");
        assert!(result.iterations >= 20);
        assert!(result.peak_rss_kb > 0);
        assert!(result.rss_start_kb.is_some());
        assert!(result.rss_end_kb.is_some());
        assert!(result.rss_growth_kb.is_some());
        assert!(result.rss_slope_kb_per_cycle.is_some());
    }

    #[test]
    fn check_passes_with_default_budgets_and_fails_with_low_threshold() {
        let passing = run(&[
            "--iterations",
            "1",
            "--filter",
            "acp_streaming",
            "--json",
            "--check",
        ]);
        assert!(
            passing.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&passing.stderr)
        );
        let failing = Command::new(BIN)
            .args([
                "--iterations",
                "1",
                "--filter",
                "acp_streaming",
                "--json",
                "--check",
            ])
            .env("OPEN_PENCIL_BENCH_MAX_MEAN_MS", "0.000001")
            .output()
            .expect("bench binary spawns");
        assert!(!failing.status.success());
        let stderr = String::from_utf8_lossy(&failing.stderr);
        assert!(stderr.contains("budget violations"));
        assert!(stderr.contains("acp_streaming"));
        let env_enabled = Command::new(BIN)
            .args(["--iterations", "1", "--filter", "acp_streaming", "--json"])
            .env("OPEN_PENCIL_BENCH_CHECK", "1")
            .env("OPEN_PENCIL_BENCH_MAX_MEAN_MS", "0.000001")
            .output()
            .expect("bench binary spawns");
        assert!(!env_enabled.status.success());
    }

    #[test]
    fn cli_startup_runs_or_reports_skip() {
        let output = run(&["--iterations", "1", "--filter", "cli_startup", "--json"]);
        let results = parse_results(&output);
        assert_eq!(results.len(), 1);
        let result = &results[0];
        if result.skipped.is_none() {
            assert_eq!(result.iterations, 1);
            assert!(result.mean_ms > 0.0);
        }
    }

    #[test]
    fn format_helpers_escape_and_format() {
        let result = ScenarioResult {
            scenario: "a<b".to_owned(),
            iterations: 1,
            mean_ms: 2.0,
            median_ms: 2.0,
            min_ms: 2.0,
            max_ms: 2.0,
            peak_rss_kb: 1024,
            rss_start_kb: None,
            rss_end_kb: None,
            rss_growth_kb: None,
            rss_slope_kb_per_cycle: None,
            skipped: None,
        };
        let table = format_table(std::slice::from_ref(&result));
        assert!(table.contains("a<b"));
        let svg = format_svg(std::slice::from_ref(&result));
        assert!(svg.contains("a&lt;b"));
    }
}
