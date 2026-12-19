#![forbid(unsafe_code)]

//! Headless deterministic soak harness for Synthetic Overview Earth Trial 1.

use std::path::PathBuf;

use clap::{Parser, ValueEnum};
use sim_core::{SliceGate, TrialStage};
use sim_soak::diagnostics::{
    TraceConfig, format_bisect_failure, format_profile_table, write_pretty_json, write_trace_csv,
};
use sim_soak::report::{format_console_summary, write_csv, write_json};
use sim_soak::runner::{FixtureKind, SoakConfig, run_soak_with_diagnostics};

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliFixture {
    MicroEarth,
    #[value(name = "earth-32k")]
    Earth32k,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliProfile {
    Trial1a,
    Trial1b,
}

#[derive(Debug, Parser)]
#[command(name = "sim_soak", about = "Headless deterministic soak harness")]
struct Args {
    #[arg(long, value_enum, default_value_t = CliFixture::MicroEarth)]
    fixture: CliFixture,

    #[arg(long, value_enum, default_value_t = CliProfile::Trial1a)]
    profile: CliProfile,

    #[arg(long)]
    balance_override: Option<PathBuf>,

    #[arg(long, default_value_t = 7)]
    days: u32,

    #[arg(long, default_value_t = 0)]
    slice_gate: u8,

    #[arg(long, default_value_t = 24)]
    utility_hours_per_day: u32,

    #[arg(long, default_value_t = false)]
    determinism_check: bool,

    #[arg(long)]
    json_out: Option<PathBuf>,

    #[arg(long)]
    csv_out: Option<PathBuf>,

    #[arg(long, default_value_t = false)]
    profile_stages: bool,

    #[arg(long)]
    profile_out: Option<PathBuf>,

    #[arg(long = "trace-node")]
    trace_nodes: Vec<u32>,

    #[arg(long = "trace-org")]
    trace_orgs: Vec<u32>,

    #[arg(long)]
    trace_out: Option<PathBuf>,

    #[arg(long, default_value_t = false)]
    bisect_on_fail: bool,
}

fn main() {
    let args = Args::parse();
    let gate = match args.slice_gate {
        0 => SliceGate::Slice0Contract,
        1 => SliceGate::Slice1Utility30d,
        2 => SliceGate::Slice2Logistics365d,
        3 => SliceGate::Slice3Equilibrium5yr,
        other => {
            eprintln!("sim_soak error: invalid --slice-gate {other} (expected 0..=3)");
            std::process::exit(2);
        }
    };

    if !(1..=24).contains(&args.utility_hours_per_day) {
        eprintln!(
            "sim_soak error: invalid --utility-hours-per-day {} (expected 1..=24)",
            args.utility_hours_per_day
        );
        std::process::exit(2);
    }

    let profile_enabled = args.profile_stages || args.profile_out.is_some();
    let config = SoakConfig {
        fixture: match args.fixture {
            CliFixture::MicroEarth => FixtureKind::MicroEarth,
            CliFixture::Earth32k => FixtureKind::Earth32k,
        },
        stage: match args.profile {
            CliProfile::Trial1a => TrialStage::Trial1a,
            CliProfile::Trial1b => TrialStage::Trial1b,
        },
        balance_override: args.balance_override.as_deref(),
        days: args.days,
        slice_gate: gate,
        utility_hours_per_day: args.utility_hours_per_day,
        determinism_check: args.determinism_check,
        record_daily_hashes: args.json_out.is_some() || args.csv_out.is_some(),
        profile: profile_enabled,
        trace: TraceConfig {
            node_indices: args.trace_nodes,
            org_ids: args.trace_orgs,
            out_path: args.trace_out.clone(),
        },
        bisect_on_fail: args.bisect_on_fail,
    };

    match run_soak_with_diagnostics(&config) {
        Ok(outcome) => {
            print!("{}", format_console_summary(&outcome.report));
            if let Some(ref prof) = outcome.profile {
                print!("{}", format_profile_table(prof));
                if let Some(ref p) = args.profile_out
                    && let Err(e) = write_pretty_json(p, prof)
                {
                    eprintln!("sim_soak error: {e}");
                    std::process::exit(1);
                }
            }
            if let Some(ref trace) = outcome.trace
                && let Some(ref p) = args.trace_out
            {
                let is_csv = p.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("csv"));
                let res = if is_csv {
                    write_trace_csv(p, trace)
                } else {
                    write_pretty_json(p, trace)
                };
                if let Err(e) = res {
                    eprintln!("sim_soak error: {e}");
                    std::process::exit(1);
                }
            }
            if let Some(ref fail) = outcome.bisect_failure {
                print!("{}", format_bisect_failure(fail));
            }
            if let Some(ref p) = args.json_out
                && let Err(e) = write_json(p, &outcome.report)
            {
                eprintln!("sim_soak error: {e}");
                std::process::exit(1);
            }
            if let Some(ref p) = args.csv_out
                && let Err(e) = write_csv(p, &outcome.report)
            {
                eprintln!("sim_soak error: {e}");
                std::process::exit(1);
            }
            if outcome.bisect_failure.is_some() || !outcome.report.all_passed() {
                std::process::exit(1);
            }
        }
        Err(err) => {
            eprintln!("sim_soak error: {err}");
            std::process::exit(1);
        }
    }
}
