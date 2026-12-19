//! Human-readable console table, JSON, and CSV reporting for `tools/sim_soak`.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use sim_core::SoakReport;

/// Formats a compact console summary of a completed soak report.
pub fn format_console_summary(report: &SoakReport) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "sim_soak | fixture={} | profile={} | gate={:?} | days={} | elapsed={:.2} ms",
        report.fixture_name, report.profile_name, report.slice_gate, report.days_run, report.elapsed_ms
    );
    let _ = writeln!(out, "  final_state_hash : 0x{:016x}", report.final_state_hash);
    if let Some(replay) = report.replay_state_hash {
        let _ = writeln!(out, "  replay_state_hash: 0x{replay:016x}");
    }
    let _ = writeln!(out, "  checks:");
    for check in &report.checks {
        let tag = if check.passed { "PASS" } else { "FAIL" };
        let _ = writeln!(
            out,
            "    [{tag}] {:34} observed={} (bound: {})",
            check.name, check.observed, check.bound
        );
    }
    out
}

/// Writes the full structured `SoakReport` as pretty JSON.
pub fn write_json(path: &Path, report: &SoakReport) -> Result<(), String> {
    ensure_parent(path)?;
    let text = serde_json::to_string_pretty(report)
        .map_err(|e| format!("JSON serialize error: {e}"))?;
    fs::write(path, text).map_err(|e| format!("failed to write '{}': {e}", path.display()))
}

/// Writes daily soak metrics as CSV.
pub fn write_csv(path: &Path, report: &SoakReport) -> Result<(), String> {
    ensure_parent(path)?;
    let mut out = String::from(
        "day,sim_time_sec,state_hash,total_population,max_power_residual_gw,max_compute_overuse,weighted_power_fulfillment,p0_power_fulfillment,mass_residual_kt,life_support_fulfillment,median_price_ratio\n",
    );
    for m in &report.daily_metrics {
        let _ = writeln!(
            out,
            "{},{},{:#018x},{},{},{},{},{},{},{},{}",
            m.day,
            m.sim_time_sec,
            m.state_hash,
            m.total_population,
            m.max_power_residual_gw,
            m.max_compute_overuse,
            m.weighted_power_fulfillment,
            m.p0_power_fulfillment,
            m.mass_residual_kt,
            m.life_support_fulfillment,
            m.median_price_ratio
        );
    }
    fs::write(path, out).map_err(|e| format!("failed to write '{}': {e}", path.display()))
}

fn ensure_parent(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create '{}': {e}", parent.display()))?;
    }
    Ok(())
}
