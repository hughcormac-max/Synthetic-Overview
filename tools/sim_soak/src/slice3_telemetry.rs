//! Aggregated Slice 3 daily society, macro, and governance telemetry accumulator.

use sim_core::{GovernanceStepSummary, MacroStepSummary, SocietyStepSummary};

/// Aggregated Slice 3 society, macro, and governance telemetry across a soak run.
#[derive(Debug, Clone, PartialEq)]
pub struct Slice3RunTelemetry {
    pub days_simulated: u32,
    pub settling_days: u32,
    pub settled_days_count: u32,
    pub initial_population: u64,
    pub final_population: u64,
    pub total_births: u64,
    pub total_deaths: u64,
    pub daily_cpi: Vec<f64>,
    pub min_cpi: f64,
    pub max_cpi: f64,
    pub last_global_base_rate: f64,
    pub all_peak_unemployment_rate: f64,
    pub settled_peak_unemployment_rate: f64,
    pub final_unemployment_rate: f64,
    pub final_megacorp_rent_seeking: f64,
    pub final_nation_rent_seeking: f64,
    pub final_megacorp_buffer: f64,
    pub final_nation_buffer: f64,
    pub total_builds_queued: u32,
    pub total_fleet_upgrades: u32,
    pub total_proposals_evaluated: u32,
    pub total_proposals_passed: u32,
    pub any_non_finite: bool,
}

impl Slice3RunTelemetry {
    /// Initializes an empty Slice 3 telemetry accumulator before stepping daily ticks.
    pub fn begin(initial_population: u64, settling_days: u32) -> Self {
        Self {
            days_simulated: 0,
            settling_days,
            settled_days_count: 0,
            initial_population,
            final_population: initial_population,
            total_births: 0,
            total_deaths: 0,
            daily_cpi: Vec::new(),
            min_cpi: f64::INFINITY,
            max_cpi: f64::NEG_INFINITY,
            last_global_base_rate: 0.0,
            all_peak_unemployment_rate: 0.0,
            settled_peak_unemployment_rate: 0.0,
            final_unemployment_rate: 0.0,
            final_megacorp_rent_seeking: 0.0,
            final_nation_rent_seeking: 0.0,
            final_megacorp_buffer: 0.0,
            final_nation_buffer: 0.0,
            total_builds_queued: 0,
            total_fleet_upgrades: 0,
            total_proposals_evaluated: 0,
            total_proposals_passed: 0,
            any_non_finite: false,
        }
    }

    /// Records one completed Slice 3 daily society, macro, and governance tick.
    pub fn record_day(
        &mut self,
        day: u32,
        soc: &SocietyStepSummary,
        mac: &MacroStepSummary,
        gov: &GovernanceStepSummary,
    ) {
        self.days_simulated = self.days_simulated.saturating_add(1);
        self.final_population = soc.total_population;
        self.total_births = self.total_births.saturating_add(soc.births_this_step);
        self.total_deaths = self.total_deaths.saturating_add(soc.deaths_this_step);
        self.record_macro_day(day, soc.unemployment_rate, mac);
        self.record_governance_day(gov);
    }

    fn record_macro_day(&mut self, day: u32, unemp: f64, mac: &MacroStepSummary) {
        let finite = unemp.is_finite()
            && mac.cpi.is_finite()
            && mac.cpi > 0.0
            && mac.global_base_rate.is_finite()
            && mac.global_base_rate > 0.0;
        self.any_non_finite |= !finite;
        self.daily_cpi.push(mac.cpi);
        self.min_cpi = min_nan(self.min_cpi, mac.cpi);
        self.max_cpi = max_nan(self.max_cpi, mac.cpi);
        self.last_global_base_rate = mac.global_base_rate;
        self.all_peak_unemployment_rate = max_nan(self.all_peak_unemployment_rate, unemp);
        self.final_unemployment_rate = unemp;
        if day > self.settling_days {
            self.settled_days_count = self.settled_days_count.saturating_add(1);
            self.settled_peak_unemployment_rate =
                max_nan(self.settled_peak_unemployment_rate, unemp);
        }
    }

    fn record_governance_day(&mut self, gov: &GovernanceStepSummary) {
        self.final_megacorp_rent_seeking = gov.mean_megacorp_rent_seeking;
        self.final_nation_rent_seeking = gov.mean_nation_rent_seeking;
        self.final_megacorp_buffer = gov.mean_megacorp_buffer;
        self.final_nation_buffer = gov.mean_nation_buffer;
        self.total_builds_queued = self.total_builds_queued.saturating_add(gov.builds_queued);
        self.total_fleet_upgrades = self.total_fleet_upgrades.saturating_add(gov.fleet_upgrades);
        self.total_proposals_evaluated =
            self.total_proposals_evaluated.saturating_add(gov.proposals_evaluated);
        self.total_proposals_passed =
            self.total_proposals_passed.saturating_add(gov.proposals_passed);
    }

    /// Finalizes the accumulator with end-of-run global population.
    pub fn finish(&mut self, final_population: u64) {
        self.final_population = final_population;
    }

    /// Returns absolute fractional population drift `|final - initial| / initial`.
    pub fn pop_drift_frac(&self) -> f64 {
        if self.initial_population == 0 {
            return f64::NAN;
        }
        ((self.final_population as f64) - (self.initial_population as f64)).abs()
            / (self.initial_population as f64)
    }

    /// Returns `(annual_drift_frac, ref_cpi, final_cpi, used_annual_window)` over post-settling CPI.
    pub fn cpi_annual_drift_frac(&self) -> (f64, f64, f64, bool) {
        if self.daily_cpi.is_empty() || self.any_non_finite {
            return (f64::NAN, 0.0, 0.0, false);
        }
        let start = if self.daily_cpi.len() > self.settling_days as usize {
            self.settling_days as usize
        } else {
            0
        };
        let slice = &self.daily_cpi[start..];
        let ref_cpi = slice[0];
        let final_cpi = slice[slice.len() - 1];
        if !ref_cpi.is_finite() || ref_cpi <= 0.0 || !final_cpi.is_finite() || final_cpi <= 0.0 {
            return (f64::NAN, ref_cpi, final_cpi, false);
        }
        if slice.len() > 365 {
            let mut max_yoy = 0.0_f64;
            for i in 0..(slice.len() - 365) {
                let rel = (slice[i + 365] - slice[i]).abs() / slice[i];
                max_yoy = max_nan(max_yoy, rel);
            }
            let years = (slice.len() - 1) as f64 / 365.0;
            let cagr = ((final_cpi / ref_cpi).powf(1.0 / years) - 1.0).abs();
            (max_nan(max_yoy, cagr), ref_cpi, final_cpi, true)
        } else {
            let max_rel = slice
                .iter()
                .map(|&c| (c - ref_cpi).abs() / ref_cpi)
                .fold(0.0_f64, max_nan);
            (max_rel, ref_cpi, final_cpi, false)
        }
    }
}

fn max_nan(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() { f64::NAN } else { a.max(b) }
}

fn min_nan(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() { f64::NAN } else { a.min(b) }
}
