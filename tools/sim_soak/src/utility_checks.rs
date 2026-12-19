//! Slice 1 hourly power, compute, and fuel conservation invariant checks for `tools/sim_soak`.

use sim_core::{InvariantCheckResult, SliceGate, SoakAcceptanceBounds};

/// Neumaier compensated floating-point accumulator preventing `O(N * eps)` drift.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct NeumaierSum {
    sum: f64,
    comp: f64,
}

impl NeumaierSum {
    /// Adds `value` into the compensated sum.
    pub fn add(&mut self, value: f64) {
        let t = self.sum + value;
        if self.sum.abs() >= value.abs() {
            self.comp += (self.sum - t) + value;
        } else {
            self.comp += (value - t) + self.sum;
        }
        self.sum = t;
    }

    /// Returns the compensated total.
    pub fn total(self) -> f64 {
        self.sum + self.comp
    }

    /// Returns `(self - other)` preserving both `sum` and `comp` terms before rounding.
    pub fn diff(self, other: Self) -> f64 {
        (self.sum - other.sum) + (self.comp - other.comp)
    }

    /// Constructs a `NeumaierSum` from a single scalar value.
    #[cfg(test)]
    pub fn from_scalar(value: f64) -> Self {
        Self { sum: value, comp: 0.0 }
    }
}

/// Aggregated hourly Stage 0 utility telemetry collected over a Slice 1+ soak run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UtilityRunTelemetry {
    pub hours_simulated: u32,
    pub max_power_residual_gw: f64,
    pub max_compute_overuse: f64,
    pub air_gap_violations: u64,
    pub min_weighted_power_fulfillment: f64,
    pub min_p0_power_fulfillment: f64,
    pub initial_fuel_kt: f64,
    pub final_fuel_kt: f64,
    pub reported_fuel_burned_kt: f64,
    fuel_burned_acc: NeumaierSum,
}

impl UtilityRunTelemetry {
    /// Initializes an empty accumulator before stepping hourly utility ticks.
    pub fn begin(initial_fuel_kt: f64) -> Self {
        Self {
            hours_simulated: 0,
            max_power_residual_gw: 0.0,
            max_compute_overuse: 0.0,
            air_gap_violations: 0,
            min_weighted_power_fulfillment: f64::INFINITY,
            min_p0_power_fulfillment: f64::INFINITY,
            initial_fuel_kt,
            final_fuel_kt: initial_fuel_kt,
            reported_fuel_burned_kt: 0.0,
            fuel_burned_acc: NeumaierSum::default(),
        }
    }

    /// Records one completed hourly utility tick into the run-wide extrema.
    pub fn record_hour(
        &mut self,
        power_residual_gw: f64,
        compute_overuse: f64,
        air_gap_violations: u32,
        weighted_power_fulfillment: f64,
        p0_power_fulfillment: f64,
        fuel_burned_kt: f64,
    ) {
        self.hours_simulated = self.hours_simulated.saturating_add(1);
        self.max_power_residual_gw = max_propagating_nan(self.max_power_residual_gw, power_residual_gw);
        self.max_compute_overuse = max_propagating_nan(self.max_compute_overuse, compute_overuse);
        self.air_gap_violations = self.air_gap_violations.saturating_add(u64::from(air_gap_violations));
        self.min_weighted_power_fulfillment =
            min_propagating_nan(self.min_weighted_power_fulfillment, weighted_power_fulfillment);
        self.min_p0_power_fulfillment =
            min_propagating_nan(self.min_p0_power_fulfillment, p0_power_fulfillment);
        self.fuel_burned_acc.add(fuel_burned_kt);
        self.reported_fuel_burned_kt = self.fuel_burned_acc.total();
    }

    /// Finalizes the accumulator with end-of-run total fuel stockpile mass.
    pub fn finish(&mut self, final_fuel_kt: f64) {
        self.final_fuel_kt = final_fuel_kt;
    }

    /// Returns the absolute fuel mass conservation residual in `kt`.
    pub fn fuel_mass_residual_kt(&self) -> f64 {
        ((self.initial_fuel_kt - self.final_fuel_kt) - self.reported_fuel_burned_kt).abs()
    }
}

/// Appends all Slice 1+ utility conservation, isolation, and fulfillment checks.
pub fn append_slice1_utility_checks(
    checks: &mut Vec<InvariantCheckResult>,
    slice_gate: SliceGate,
    bounds: &SoakAcceptanceBounds,
    telemetry: Option<UtilityRunTelemetry>,
) {
    if slice_gate == SliceGate::Slice0Contract {
        return;
    }

    let Some(t) = telemetry.filter(|t| t.hours_simulated > 0) else {
        checks.push(InvariantCheckResult {
            name: "slice1_utility_hours_executed".to_string(),
            passed: false,
            observed: "0 hours simulated".to_string(),
            bound: ">=1 hourly utility step".to_string(),
        });
        return;
    };

    checks.push(check_power_residual(&t, bounds));
    checks.push(check_compute_overuse(&t, bounds));
    checks.push(check_air_gap_isolation(&t, bounds));
    checks.push(check_weighted_fulfillment(&t, bounds));
    checks.push(check_p0_fulfillment(&t, bounds));
    if slice_gate == SliceGate::Slice1Utility30d {
        checks.push(check_fuel_conservation(&t, bounds));
    }
}

fn check_power_residual(
    t: &UtilityRunTelemetry,
    bounds: &SoakAcceptanceBounds,
) -> InvariantCheckResult {
    let passed = t.max_power_residual_gw.is_finite()
        && t.max_power_residual_gw >= 0.0
        && t.max_power_residual_gw <= bounds.max_power_residual_gw;
    InvariantCheckResult {
        name: "power_conservation_residual".to_string(),
        passed,
        observed: format!("{:.3e} GW ({} h)", t.max_power_residual_gw, t.hours_simulated),
        bound: format!("<= {:.1e} GW", bounds.max_power_residual_gw),
    }
}

fn check_compute_overuse(
    t: &UtilityRunTelemetry,
    bounds: &SoakAcceptanceBounds,
) -> InvariantCheckResult {
    let passed = t.max_compute_overuse.is_finite()
        && t.max_compute_overuse >= 0.0
        && t.max_compute_overuse <= bounds.max_compute_overuse;
    InvariantCheckResult {
        name: "compute_zero_storage_overuse".to_string(),
        passed,
        observed: format!("{:.3e}", t.max_compute_overuse),
        bound: format!("<= {:.1e}", bounds.max_compute_overuse),
    }
}

fn check_air_gap_isolation(
    t: &UtilityRunTelemetry,
    bounds: &SoakAcceptanceBounds,
) -> InvariantCheckResult {
    let passed = !bounds.require_zero_airgap_leaks || t.air_gap_violations == 0;
    InvariantCheckResult {
        name: "compute_air_gap_isolation".to_string(),
        passed,
        observed: format!("{} violations", t.air_gap_violations),
        bound: "0 air-gap leaks".to_string(),
    }
}

fn check_weighted_fulfillment(
    t: &UtilityRunTelemetry,
    bounds: &SoakAcceptanceBounds,
) -> InvariantCheckResult {
    let passed = t.min_weighted_power_fulfillment.is_finite()
        && t.min_weighted_power_fulfillment >= bounds.min_weighted_power_fulfillment;
    InvariantCheckResult {
        name: "weighted_power_fulfillment".to_string(),
        passed,
        observed: format!("{:.4}", t.min_weighted_power_fulfillment),
        bound: format!(">= {:.2}", bounds.min_weighted_power_fulfillment),
    }
}

fn check_p0_fulfillment(
    t: &UtilityRunTelemetry,
    bounds: &SoakAcceptanceBounds,
) -> InvariantCheckResult {
    let passed = t.min_p0_power_fulfillment.is_finite()
        && t.min_p0_power_fulfillment >= bounds.min_p0_power_fulfillment;
    InvariantCheckResult {
        name: "p0_power_fulfillment".to_string(),
        passed,
        observed: format!("{:.4}", t.min_p0_power_fulfillment),
        bound: format!(">= {:.2}", bounds.min_p0_power_fulfillment),
    }
}

fn check_fuel_conservation(
    t: &UtilityRunTelemetry,
    bounds: &SoakAcceptanceBounds,
) -> InvariantCheckResult {
    let delta_kt = t.initial_fuel_kt - t.final_fuel_kt;
    let residual_kt = t.fuel_mass_residual_kt();
    let finite_nonneg = t.initial_fuel_kt.is_finite()
        && t.initial_fuel_kt >= 0.0
        && t.final_fuel_kt.is_finite()
        && t.final_fuel_kt >= 0.0
        && t.reported_fuel_burned_kt.is_finite()
        && t.reported_fuel_burned_kt >= 0.0
        && delta_kt >= -bounds.max_mass_residual_kt;
    let passed = finite_nonneg && residual_kt.is_finite() && residual_kt <= bounds.max_mass_residual_kt;
    InvariantCheckResult {
        name: "fuel_stockpile_conservation".to_string(),
        passed,
        observed: format!(
            "delta={delta_kt:.6} kt, burned={:.6} kt, residual={residual_kt:.3e} kt",
            t.reported_fuel_burned_kt
        ),
        bound: format!("<= {:.1e} kt", bounds.max_mass_residual_kt),
    }
}

fn max_propagating_nan(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

fn min_propagating_nan(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}
