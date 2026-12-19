//! Opt-in profiling, per-entity trace recording, and early-stop failure bisection
//! data models for `tools/sim_soak`. Zero simulation mutation; `Instant` stays outside `sim_core`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::{Deserialize, Serialize};

/// Timed solver or audit stage inside a daily soak step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum SolverStage {
    Ephemeris,
    Utilities,
    Economy,
    Logistics,
    Society,
    Macro,
    Governance,
    MassAudit,
    StateHash,
}

impl SolverStage {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Ephemeris => "ephemeris",
            Self::Utilities => "utilities",
            Self::Economy => "economy",
            Self::Logistics => "logistics",
            Self::Society => "society",
            Self::Macro => "macro",
            Self::Governance => "governance",
            Self::MassAudit => "mass_audit",
            Self::StateHash => "state_hash",
        }
    }
}

/// Accumulated wall-clock metrics for one `SolverStage`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct StageTimingStats {
    pub total_ms: f64,
    pub calls: u64,
    pub max_ms: f64,
    pub worst_day: u32,
}

/// Extrema day marker for conservation residuals.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct ResidualPeak {
    pub day: u32,
    pub value: f64,
}

/// Serializable profile report produced when `--profile` is enabled.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ProfileReport {
    pub total_timed_ms: f64,
    pub days_recorded: u32,
    pub stages: BTreeMap<SolverStage, StageTimingStats>,
    pub worst_mass_residual: ResidualPeak,
    pub worst_power_residual: ResidualPeak,
    pub worst_compute_overuse: ResidualPeak,
}

/// Lightweight wall-clock profiler used exclusively inside `tools/sim_soak`.
#[derive(Debug, Default)]
pub struct SolverProfiler {
    enabled: bool,
    days_recorded: u32,
    stages: BTreeMap<SolverStage, StageTimingStats>,
    worst_mass_residual: ResidualPeak,
    worst_power_residual: ResidualPeak,
    worst_compute_overuse: ResidualPeak,
}

impl SolverProfiler {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            ..Self::default()
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Times closure `f` under `stage` and `day` when profiling is enabled.
    pub fn time<T, F: FnOnce() -> T>(&mut self, stage: SolverStage, day: u32, f: F) -> T {
        if !self.enabled {
            return f();
        }
        let start = Instant::now();
        let out = f();
        let ms = start.elapsed().as_secs_f64() * 1_000.0;
        let entry = self.stages.entry(stage).or_default();
        entry.total_ms += ms;
        entry.calls += 1;
        if ms >= entry.max_ms {
            entry.max_ms = ms;
            entry.worst_day = day;
        }
        out
    }

    /// Records daily conservation extrema when profiling is enabled.
    pub fn record_day_extrema(
        &mut self,
        day: u32,
        mass_residual_kt: f64,
        power_residual_gw: f64,
        compute_overuse: f64,
    ) {
        if !self.enabled {
            return;
        }
        self.days_recorded = self.days_recorded.max(day);
        if mass_residual_kt >= self.worst_mass_residual.value {
            self.worst_mass_residual = ResidualPeak {
                day,
                value: mass_residual_kt,
            };
        }
        if power_residual_gw >= self.worst_power_residual.value {
            self.worst_power_residual = ResidualPeak {
                day,
                value: power_residual_gw,
            };
        }
        if compute_overuse >= self.worst_compute_overuse.value {
            self.worst_compute_overuse = ResidualPeak {
                day,
                value: compute_overuse,
            };
        }
    }

    /// Builds a serializable `ProfileReport` snapshot.
    pub fn finish(&self) -> Option<ProfileReport> {
        if !self.enabled {
            return None;
        }
        let total_timed_ms = self.stages.values().map(|s| s.total_ms).sum();
        Some(ProfileReport {
            total_timed_ms,
            days_recorded: self.days_recorded,
            stages: self.stages.clone(),
            worst_mass_residual: self.worst_mass_residual,
            worst_power_residual: self.worst_power_residual,
            worst_compute_overuse: self.worst_compute_overuse,
        })
    }
}

/// Optional target entity selectors and output path for daily diagnostics traces.
#[derive(Debug, Clone, Default)]
pub struct TraceConfig {
    pub node_indices: Vec<u32>,
    pub org_ids: Vec<u32>,
    pub out_path: Option<PathBuf>,
}

impl TraceConfig {
    pub fn is_active(&self) -> bool {
        !self.node_indices.is_empty() || !self.org_ids.is_empty()
    }
}

/// Compact summary of one non-empty stockpile cell inside a traced `SurfaceNode`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TracedStockpile {
    pub category: String,
    pub tier: u8,
    pub mass_kt: f64,
    pub spot_price: f64,
}

/// Per-day read-only telemetry snapshot for one traced `SurfaceNode`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeTraceSample {
    pub day: u32,
    pub node_index: u32,
    pub sovereign_org_id: Option<u32>,
    pub population: u64,
    pub unrest: f32,
    pub cohesion: f32,
    pub life_support_fulfillment: f32,
    pub consumer_fulfillment: f32,
    pub local_grp: f64,
    pub local_logistics_throughput: f32,
    pub power_gen_gw: f32,
    pub power_load_gw: f32,
    pub compute_cap: f32,
    pub compute_load: f32,
    pub top_stockpiles: Vec<TracedStockpile>,
}

/// Per-day read-only telemetry snapshot for one traced `Organisation`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrgTraceSample {
    pub day: u32,
    pub org_id: u32,
    pub name: String,
    pub cash_balance: f64,
    pub debt_balance: f64,
    pub credit_limit: f64,
    pub rent_seeking: f32,
    pub utilization_floor: f32,
    pub target_buffer_ratio: f32,
    pub priority_sum: f32,
    pub seat_occupants: Vec<Option<u32>>,
    pub rollup_population: Option<u64>,
}

/// Complete JSON trace bundle saved by `--trace-out`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EntityTraceReport {
    pub fixture_name: String,
    pub days_recorded: u32,
    pub nodes: Vec<NodeTraceSample>,
    pub orgs: Vec<OrgTraceSample>,
}

/// First hard-fail tripwire captured when `--bisect-on-fail` is enabled.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BisectFailure {
    pub failing_day: u32,
    pub stage: SolverStage,
    pub check_name: String,
    pub observed: String,
    pub bound: String,
    pub offending_entities: Vec<String>,
    pub state_hash: String,
}

/// Formats a compact console table for `ProfileReport`.
pub fn format_profile_table(report: &ProfileReport) -> String {
    let mut out = String::new();
    let total = report.total_timed_ms.max(1.0e-9);
    let _ = writeln!(
        out,
        "  profile ({} days, total_timed={:.2} ms):",
        report.days_recorded, report.total_timed_ms
    );
    let mut ordered: Vec<(SolverStage, StageTimingStats)> =
        report.stages.iter().map(|(&k, &v)| (k, v)).collect();
    ordered.sort_by(|a, b| b.1.total_ms.total_cmp(&a.1.total_ms));
    for (stage, stats) in ordered {
        let avg = if stats.calls > 0 {
            stats.total_ms / stats.calls as f64
        } else {
            0.0
        };
        let pct = (stats.total_ms / total) * 100.0;
        let _ = writeln!(
            out,
            "    {:12} total={:8.2} ms ({:5.1}%) avg={:6.3} ms max={:7.2} ms (day {})",
            stage.label(),
            stats.total_ms,
            pct,
            avg,
            stats.max_ms,
            stats.worst_day
        );
    }
    let _ = writeln!(
        out,
        "    peaks        mass={:.3e} kt (day {}), power={:.3e} GW (day {}), overuse={:.3e} (day {})",
        report.worst_mass_residual.value,
        report.worst_mass_residual.day,
        report.worst_power_residual.value,
        report.worst_power_residual.day,
        report.worst_compute_overuse.value,
        report.worst_compute_overuse.day,
    );
    out
}

/// Formats a console summary for an early-stop bisect tripwire failure.
pub fn format_bisect_failure(fail: &BisectFailure) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "  [BISECT FAIL] day={} stage={} check={} observed={} (bound: {}) hash={}",
        fail.failing_day,
        fail.stage.label(),
        fail.check_name,
        fail.observed,
        fail.bound,
        fail.state_hash
    );
    if !fail.offending_entities.is_empty() {
        let _ = writeln!(out, "    offenders: {}", fail.offending_entities.join(", "));
    }
    out
}

/// Writes any serializable diagnostic report as pretty JSON, creating parent dirs.
pub fn write_pretty_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create '{}': {e}", parent.display()))?;
    }
    let text =
        serde_json::to_string_pretty(value).map_err(|e| format!("JSON serialize error: {e}"))?;
    fs::write(path, text).map_err(|e| format!("failed to write '{}': {e}", path.display()))
}

/// Writes single-entity trace CSV when `--trace-out` ends in `.csv`.
pub fn write_trace_csv(path: &Path, trace: &EntityTraceReport) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create '{}': {e}", parent.display()))?;
    }
    let mut out = String::new();
    if !trace.nodes.is_empty() && trace.orgs.is_empty() {
        out.push_str("day,node_index,sovereign_org_id,population,unrest,cohesion,life_support,consumer,local_grp,logistics_throughput,power_gen_gw,power_load_gw,compute_cap,compute_load\n");
        for n in &trace.nodes {
            let sov = n.sovereign_org_id.map_or_else(String::new, |id| id.to_string());
            let _ = writeln!(
                out,
                "{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
                n.day,
                n.node_index,
                sov,
                n.population,
                n.unrest,
                n.cohesion,
                n.life_support_fulfillment,
                n.consumer_fulfillment,
                n.local_grp,
                n.local_logistics_throughput,
                n.power_gen_gw,
                n.power_load_gw,
                n.compute_cap,
                n.compute_load
            );
        }
    } else {
        out.push_str("day,org_id,name,cash_balance,debt_balance,credit_limit,rent_seeking,utilization_floor,target_buffer_ratio,priority_sum,rollup_population\n");
        for o in &trace.orgs {
            let pop = o.rollup_population.map_or_else(String::new, |p| p.to_string());
            let safe_name = o.name.replace(',', ";");
            let _ = writeln!(
                out,
                "{},{},{},{},{},{},{},{},{},{},{}",
                o.day,
                o.org_id,
                safe_name,
                o.cash_balance,
                o.debt_balance,
                o.credit_limit,
                o.rent_seeking,
                o.utilization_floor,
                o.target_buffer_ratio,
                o.priority_sum,
                pop
            );
        }
    }
    fs::write(path, out).map_err(|e| format!("failed to write '{}': {e}", path.display()))
}
