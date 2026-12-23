//! Command-line runner for the OpenPencil Rust benchmarks.

use std::io::{self, Write as _};
use std::process::ExitCode;

use open_pencil_bench::{
    RunOptions, budgets, check_enabled_from_env, format_svg, format_table, run, scenario_names,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputFormat {
    Table,
    Json,
    Svg,
}

#[derive(Debug)]
struct Cli {
    options: RunOptions,
    format: OutputFormat,
    list: bool,
    budgets: bool,
    help: bool,
}

fn main() -> ExitCode {
    let cli = match parse_args(std::env::args().skip(1)) {
        Ok(cli) => cli,
        Err(message) => {
            let _ = writeln!(io::stderr(), "error: {message}");
            return ExitCode::from(2);
        }
    };
    if cli.help {
        let _ = writeln!(io::stdout(), "{}", usage());
        return ExitCode::SUCCESS;
    }
    if cli.list {
        let mut stdout = io::stdout().lock();
        for name in scenario_names() {
            let _ = writeln!(stdout, "{name}");
        }
        return ExitCode::SUCCESS;
    }
    if cli.budgets {
        let mut stdout = io::stdout().lock();
        for budget in budgets() {
            let _ = writeln!(
                stdout,
                "{}: max_mean_ms={} max_peak_rss_kb={} max_rss_growth_kb={:?} max_rss_slope_kb_per_cycle={:?}",
                budget.scenario,
                budget.max_mean_ms,
                budget.max_peak_rss_kb,
                budget.max_rss_growth_kb,
                budget.max_rss_slope_kb_per_cycle
            );
        }
        return ExitCode::SUCCESS;
    }
    let report = match run(&cli.options) {
        Ok(report) => report,
        Err(error) => {
            let _ = writeln!(io::stderr(), "error: {error}");
            return ExitCode::from(1);
        }
    };
    let rendered = match cli.format {
        OutputFormat::Table => format_table(&report.results),
        OutputFormat::Json => match serde_json::to_string_pretty(&report.results) {
            Ok(json) => format!("{json}\n"),
            Err(error) => {
                let _ = writeln!(io::stderr(), "error: {error}");
                return ExitCode::from(1);
            }
        },
        OutputFormat::Svg => format_svg(&report.results),
    };
    let mut stdout = io::stdout().lock();
    if stdout.write_all(rendered.as_bytes()).is_err() {
        return ExitCode::from(1);
    }
    if !report.violations.is_empty() {
        let mut stderr = io::stderr().lock();
        let _ = writeln!(stderr, "budget violations ({}):", report.violations.len());
        for violation in &report.violations {
            let _ = writeln!(stderr, "  - {violation}");
        }
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Cli, String> {
    let mut options = RunOptions {
        check: check_enabled_from_env(),
        ..RunOptions::default()
    };
    let mut format = OutputFormat::Table;
    let mut list = false;
    let mut budgets_requested = false;
    let mut help = false;
    let mut arguments = args.into_iter();
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--iterations" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--iterations requires a value".to_owned())?;
                options.iterations = parse_iterations(&value)?;
            }
            "--filter" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--filter requires a value".to_owned())?;
                options.filter = Some(value);
            }
            "--json" => format = OutputFormat::Json,
            "--svg" => format = OutputFormat::Svg,
            "--table" => format = OutputFormat::Table,
            "--check" => options.check = true,
            "--list" => list = true,
            "--help" | "-h" => help = true,
            "--budgets" => budgets_requested = true,
            other if other.starts_with("--iterations=") => {
                let value = &other["--iterations=".len()..];
                options.iterations = parse_iterations(value)?;
            }
            other if other.starts_with("--filter=") => {
                options.filter = Some(other["--filter=".len()..].to_owned());
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(Cli {
        options,
        format,
        list,
        budgets: budgets_requested,
        help,
    })
}

fn parse_iterations(value: &str) -> Result<usize, String> {
    let iterations = value
        .parse::<usize>()
        .map_err(|_| format!("invalid iteration count: {value}"))?;
    if iterations == 0 {
        return Err("iterations must be at least 1".to_owned());
    }
    Ok(iterations)
}

fn usage() -> &'static str {
    "open-pencil-bench [--iterations N] [--filter NAME] [--json|--table|--svg] [--check]\n\
     \n\
     Options:\n\
       --iterations N   measured iterations per scenario (default 3)\n\
       --filter NAME    run scenarios whose name contains NAME\n\
       --json           emit a JSON array of scenario results\n\
       --svg            emit an SVG bar chart report\n\
       --table          emit the default aligned text table\n\
       --check          fail when a budget is exceeded (also OPEN_PENCIL_BENCH_CHECK=1)\n\
       --list           list scenario names\n\
       --budgets        list default budgets\n\
       --help           show this help\n\
     \n\
     Environment:\n\
       OPEN_PENCIL_BENCH_CHECK=1            enable budget checks\n\
       OPEN_PENCIL_BENCH_MAX_MEAN_MS=N      override every mean-time ceiling\n\
       OPEN_PENCIL_BENCH_MAX_RSS_KB=N       override every peak-RSS ceiling\n\
       OPEN_PENCIL_BENCH_MAX_RSS_GROWTH_KB=N override the memory-leak growth ceiling\n\
       OPEN_PENCIL_BENCH_MAX_RSS_SLOPE_KB=N override the leak slope ceiling\n\
       OPEN_PENCIL_BENCH_CLI_BIN=PATH       open-pencil binary used by cli_startup\n"
}
