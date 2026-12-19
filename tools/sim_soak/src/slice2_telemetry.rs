//! Aggregated Slice 2 daily economy/logistics telemetry and Neumaier global mass accumulator.

use bevy_ecs::prelude::World;
use sim_core::{EconomyStepSummary, LogisticsStepSummary, NodeEconomy, SurfaceLogisticsGraph};

use crate::utility_checks::NeumaierSum;

/// Aggregated daily economy and surface logistics telemetry collected over a Slice 2+ soak run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Slice2RunTelemetry {
    pub days_simulated: u32,
    pub utility_hours_per_day: u32,
    pub settling_days: u32,
    pub settled_days_count: u32,
    pub initial_total_mass_kt: f64,
    pub final_total_mass_kt: f64,
    initial_mass_acc: NeumaierSum,
    final_mass_acc: NeumaierSum,
    pub total_produced_kt: f64,
    pub total_consumed_kt: f64,
    pub total_utility_fuel_burned_kt: f64,
    pub total_logistics_fuel_burned_kt: f64,
    pub total_pipeline_loss_kt: f64,
    produced_acc: NeumaierSum,
    consumed_acc: NeumaierSum,
    utility_fuel_acc: NeumaierSum,
    logistics_fuel_acc: NeumaierSum,
    pipeline_loss_acc: NeumaierSum,
    expected_delta_acc: NeumaierSum,
    pub final_in_transit_kt: f64,
    pub final_stalled_kt: f64,
    pub max_daily_mass_residual_kt: f64,
    pub all_mean_ls_sum: f64,
    pub all_mean_ls_min: f64,
    pub all_node_ls_min: f64,
    pub settled_mean_ls_sum: f64,
    pub settled_mean_ls_min: f64,
    pub settled_node_ls_min: f64,
    pub all_min_price_ratio: f64,
    pub all_max_price_ratio: f64,
    pub settled_min_price_ratio: f64,
    pub settled_max_price_ratio: f64,
}

impl Slice2RunTelemetry {
    /// Initializes an empty accumulator preserving full `(sum, comp)` world mass precision.
    pub fn begin(
        initial_mass_acc: NeumaierSum,
        utility_hours_per_day: u32,
        settling_days: u32,
    ) -> Self {
        let initial_total_mass_kt = initial_mass_acc.total();
        Self {
            days_simulated: 0,
            utility_hours_per_day,
            settling_days,
            settled_days_count: 0,
            initial_total_mass_kt,
            final_total_mass_kt: initial_total_mass_kt,
            initial_mass_acc,
            final_mass_acc: initial_mass_acc,
            total_produced_kt: 0.0,
            total_consumed_kt: 0.0,
            total_utility_fuel_burned_kt: 0.0,
            total_logistics_fuel_burned_kt: 0.0,
            total_pipeline_loss_kt: 0.0,
            produced_acc: NeumaierSum::default(),
            consumed_acc: NeumaierSum::default(),
            utility_fuel_acc: NeumaierSum::default(),
            logistics_fuel_acc: NeumaierSum::default(),
            pipeline_loss_acc: NeumaierSum::default(),
            expected_delta_acc: NeumaierSum::default(),
            final_in_transit_kt: 0.0,
            final_stalled_kt: 0.0,
            max_daily_mass_residual_kt: 0.0,
            all_mean_ls_sum: 0.0,
            all_mean_ls_min: f64::INFINITY,
            all_node_ls_min: f64::INFINITY,
            settled_mean_ls_sum: 0.0,
            settled_mean_ls_min: f64::INFINITY,
            settled_node_ls_min: f64::INFINITY,
            all_min_price_ratio: f64::INFINITY,
            all_max_price_ratio: f64::NEG_INFINITY,
            settled_min_price_ratio: f64::INFINITY,
            settled_max_price_ratio: f64::NEG_INFINITY,
        }
    }

    /// Records one completed Slice 2 day using full `(sum, comp)` world mass precision.
    pub fn record_day(
        &mut self,
        day: u32,
        day_utility_fuel_kt: f64,
        econ: &EconomyStepSummary,
        logi: &LogisticsStepSummary,
        current_mass_acc: NeumaierSum,
    ) -> f64 {
        self.days_simulated = self.days_simulated.saturating_add(1);
        self.produced_acc.add(econ.total_produced_kt);
        self.consumed_acc.add(econ.total_consumed_kt);
        self.utility_fuel_acc.add(day_utility_fuel_kt);
        self.logistics_fuel_acc.add(logi.total_fuel_burned_kt);
        self.pipeline_loss_acc.add(logi.total_pipeline_loss_kt);
        self.expected_delta_acc.add(econ.total_produced_kt);
        self.expected_delta_acc.add(-econ.total_consumed_kt);
        self.expected_delta_acc.add(-day_utility_fuel_kt);
        self.expected_delta_acc.add(-logi.total_fuel_burned_kt);
        self.expected_delta_acc.add(-logi.total_pipeline_loss_kt);
        self.total_produced_kt = self.produced_acc.total();
        self.total_consumed_kt = self.consumed_acc.total();
        self.total_utility_fuel_burned_kt = self.utility_fuel_acc.total();
        self.total_logistics_fuel_burned_kt = self.logistics_fuel_acc.total();
        self.total_pipeline_loss_kt = self.pipeline_loss_acc.total();
        self.final_in_transit_kt = logi.in_transit_kt;
        self.final_stalled_kt = logi.stalled_kt;
        self.final_mass_acc = current_mass_acc;
        self.final_total_mass_kt = current_mass_acc.total();
        self.record_equilibrium_day(day, econ);
        let residual_kt = self.final_mass_residual_kt();
        self.max_daily_mass_residual_kt = max_nan(self.max_daily_mass_residual_kt, residual_kt);
        residual_kt
    }

    fn record_equilibrium_day(&mut self, day: u32, econ: &EconomyStepSummary) {
        self.all_mean_ls_sum += econ.mean_life_support_fulfillment;
        self.all_mean_ls_min = min_nan(self.all_mean_ls_min, econ.mean_life_support_fulfillment);
        self.all_node_ls_min = min_nan(self.all_node_ls_min, econ.min_life_support_fulfillment);
        self.all_min_price_ratio = min_nan(self.all_min_price_ratio, econ.median_price_ratio);
        self.all_max_price_ratio = max_nan(self.all_max_price_ratio, econ.median_price_ratio);

        if day > self.settling_days {
            self.settled_days_count = self.settled_days_count.saturating_add(1);
            self.settled_mean_ls_sum += econ.mean_life_support_fulfillment;
            self.settled_mean_ls_min =
                min_nan(self.settled_mean_ls_min, econ.mean_life_support_fulfillment);
            self.settled_node_ls_min =
                min_nan(self.settled_node_ls_min, econ.min_life_support_fulfillment);
            self.settled_min_price_ratio =
                min_nan(self.settled_min_price_ratio, econ.median_price_ratio);
            self.settled_max_price_ratio =
                max_nan(self.settled_max_price_ratio, econ.median_price_ratio);
        }
    }

    /// Finalizes the accumulator preserving full `(sum, comp)` world mass precision.
    pub fn finish(&mut self, final_mass_acc: NeumaierSum) {
        self.final_mass_acc = final_mass_acc;
        self.final_total_mass_kt = final_mass_acc.total();
        let residual_kt = self.final_mass_residual_kt();
        self.max_daily_mass_residual_kt = max_nan(self.max_daily_mass_residual_kt, residual_kt);
    }

    /// Expected net mass delta (`produced - consumed - utility_fuel - logistics_fuel - pipe_loss`).
    pub fn expected_mass_delta_kt(&self) -> f64 {
        self.expected_delta_acc.total()
    }

    /// Absolute global 52-commodity mass conservation residual in `kt`.
    pub fn final_mass_residual_kt(&self) -> f64 {
        let observed_delta = if self.final_total_mass_kt.to_bits() == self.final_mass_acc.total().to_bits() {
            self.final_mass_acc.diff(self.initial_mass_acc)
        } else {
            self.final_total_mass_kt - self.initial_total_mass_kt
        };
        (observed_delta - self.expected_mass_delta_kt()).abs()
    }

    /// Returns `(mean_avg, mean_min, node_min, used_settled)` for life-support fulfillment.
    pub fn effective_life_support(&self) -> (f64, f64, f64, bool) {
        if self.settled_days_count > 0 {
            let avg = self.settled_mean_ls_sum / f64::from(self.settled_days_count);
            (avg, self.settled_mean_ls_min, self.settled_node_ls_min, true)
        } else if self.days_simulated > 0 {
            let avg = self.all_mean_ls_sum / f64::from(self.days_simulated);
            (avg, self.all_mean_ls_min, self.all_node_ls_min, false)
        } else {
            (0.0, 0.0, 0.0, false)
        }
    }

    /// Returns `(min_ratio, max_ratio, used_settled)` for daily median price ratios.
    pub fn effective_price_ratio_range(&self) -> (f64, f64, bool) {
        if self.settled_days_count > 0 {
            (self.settled_min_price_ratio, self.settled_max_price_ratio, true)
        } else {
            (self.all_min_price_ratio, self.all_max_price_ratio, false)
        }
    }
}

/// Computes total physical mass (`kt`) across all 52 commodity cells on every node plus all
/// in-transit and stalled cargo batches in `SurfaceLogisticsGraph` as a compensated `NeumaierSum`.
pub fn compute_total_world_mass_compensated(world: &mut World) -> NeumaierSum {
    let mut acc = NeumaierSum::default();
    let mut q = world.query::<&NodeEconomy>();
    for econ in q.iter(world) {
        for row in &econ.stockpiles.cells {
            for cell in row {
                acc.add(cell.current_kt);
            }
        }
    }
    if let Some(graph) = world.get_resource::<SurfaceLogisticsGraph>() {
        for corridor in &graph.corridors {
            for (_, batch) in &corridor.in_transit {
                acc.add(batch.mass_kt);
            }
        }
        for entry in graph.stalled_cargo.values() {
            for batch in &entry.batches {
                acc.add(batch.mass_kt);
            }
        }
    }
    acc
}

fn max_nan(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() { f64::NAN } else { a.max(b) }
}

fn min_nan(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() { f64::NAN } else { a.min(b) }
}
