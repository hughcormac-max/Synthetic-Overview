//! Daily simulation stepping loops for Slice 0, Slice 1, Slice 2, and Slice 3 headless soak runs.

use bevy_ecs::prelude::World;
use sim_core::{
    CommodityId, CommodityTier, HOURLY_TICK_SEC, NodeEconomy, NodeSociety, ResourceCategory,
    SimClock, SoakAcceptanceBounds, SoakStepMetrics, UtilitySolverConfig, compute_world_state_hash,
    step_daily_economy, step_daily_governance, step_daily_logistics, step_daily_macro,
    step_daily_society, step_ephemeris, step_hourly_utilities,
};

use crate::runner::SoakConfig;
use crate::slice2_checks::{Slice2RunTelemetry, compute_total_world_mass_compensated};
use crate::slice3_checks::Slice3RunTelemetry;
use crate::utility_checks::{NeumaierSum, UtilityRunTelemetry};

pub type Slice3StepOutput = (
    Vec<SoakStepMetrics>,
    UtilityRunTelemetry,
    Slice2RunTelemetry,
    Slice3RunTelemetry,
);

#[derive(Clone, Copy)]
struct UtilityDayExtrema {
    max_res: f64,
    max_overuse: f64,
    min_weighted: f64,
    min_p0: f64,
    fuel_burned_kt: f64,
}

impl Default for UtilityDayExtrema {
    fn default() -> Self {
        Self { max_res: 0.0, max_overuse: 0.0, min_weighted: 1.0, min_p0: 1.0, fuel_burned_kt: 0.0 }
    }
}

pub fn step_contract_days(
    world: &mut World,
    config: &SoakConfig<'_>,
    record_daily: bool,
) -> Result<Vec<SoakStepMetrics>, String> {
    let mut daily = Vec::with_capacity(if record_daily { config.days as usize } else { 0 });
    for day in 1..=config.days {
        step_ephemeris(world, 86_400.0)
            .map_err(|e| format!("ephemeris step failed at day {day}: {e}"))?;
        if record_daily {
            let hash = config.record_daily_hashes || day == config.days;
            daily.push(build_day_metrics(world, day, hash, UtilityDayExtrema::default(), 0.0, 1.0, 1.0, 0.0));
        }
    }
    Ok(daily)
}

pub fn step_utility_days(
    world: &mut World,
    config: &SoakConfig<'_>,
    record_daily: bool,
) -> Result<(Vec<SoakStepMetrics>, UtilityRunTelemetry), String> {
    let fuel_ids = collect_utility_fuel_commodities(world);
    let mut telemetry = UtilityRunTelemetry::begin(sum_commodities_kt(world, &fuel_ids));
    let mut daily = Vec::with_capacity(if record_daily { config.days as usize } else { 0 });
    for day in 1..=config.days {
        let ext = step_one_utility_day(world, day, config.utility_hours_per_day, &mut telemetry)?;
        if record_daily {
            let cur_fuel = sum_commodities_kt(world, &fuel_ids);
            let mass_res = ((telemetry.initial_fuel_kt - cur_fuel) - telemetry.reported_fuel_burned_kt).abs();
            let hash = config.record_daily_hashes || day == config.days;
            daily.push(build_day_metrics(world, day, hash, ext, mass_res, 1.0, 1.0, 0.0));
        }
    }
    telemetry.finish(sum_commodities_kt(world, &fuel_ids));
    Ok((daily, telemetry))
}

pub fn step_slice2_days(
    world: &mut World,
    config: &SoakConfig<'_>,
    bounds: &SoakAcceptanceBounds,
    record_daily: bool,
) -> Result<(Vec<SoakStepMetrics>, UtilityRunTelemetry, Slice2RunTelemetry), String> {
    let fuel_ids = collect_utility_fuel_commodities(world);
    let mut util = UtilityRunTelemetry::begin(sum_commodities_kt(world, &fuel_ids));
    let mut s2 = Slice2RunTelemetry::begin(
        compute_total_world_mass_compensated(world),
        config.utility_hours_per_day,
        bounds.settling_days,
    );
    let mut daily = Vec::with_capacity(if record_daily { config.days as usize } else { 0 });
    for day in 1..=config.days {
        let ext = step_one_utility_day(world, day, config.utility_hours_per_day, &mut util)?;
        let econ = step_daily_economy(world)
            .map_err(|e| format!("daily economy step failed at day {day}: {e}"))?;
        let logi = step_daily_logistics(world)
            .map_err(|e| format!("daily logistics step failed at day {day}: {e}"))?;
        if record_daily {
            let cur_mass = compute_total_world_mass_compensated(world);
            let mass_res = s2.record_day(day, ext.fuel_burned_kt, &econ, &logi, cur_mass);
            let hash = config.record_daily_hashes || day == config.days;
            daily.push(build_day_metrics(
                world, day, hash, ext, mass_res, econ.mean_life_support_fulfillment, econ.median_price_ratio, 0.0,
            ));
        }
    }
    util.finish(sum_commodities_kt(world, &fuel_ids));
    s2.finish(compute_total_world_mass_compensated(world));
    Ok((daily, util, s2))
}

pub fn step_slice3_days(
    world: &mut World,
    config: &SoakConfig<'_>,
    bounds: &SoakAcceptanceBounds,
    record_daily: bool,
) -> Result<Slice3StepOutput, String> {
    let fuel_ids = collect_utility_fuel_commodities(world);
    let mut util = UtilityRunTelemetry::begin(sum_commodities_kt(world, &fuel_ids));
    let mut s2 = Slice2RunTelemetry::begin(
        compute_total_world_mass_compensated(world),
        config.utility_hours_per_day,
        bounds.settling_days,
    );
    let mut s3 = Slice3RunTelemetry::begin(sum_population(world), bounds.settling_days);
    let mut daily = Vec::with_capacity(if record_daily { config.days as usize } else { 0 });
    for day in 1..=config.days {
        if let Some(m) = step_one_slice3_day(world, day, config, record_daily, &mut util, &mut s2, &mut s3)? {
            daily.push(m);
        }
    }
    util.finish(sum_commodities_kt(world, &fuel_ids));
    s2.finish(compute_total_world_mass_compensated(world));
    s3.finish(sum_population(world));
    Ok((daily, util, s2, s3))
}

fn step_one_slice3_day(
    world: &mut World,
    day: u32,
    config: &SoakConfig<'_>,
    record_daily: bool,
    util: &mut UtilityRunTelemetry,
    s2: &mut Slice2RunTelemetry,
    s3: &mut Slice3RunTelemetry,
) -> Result<Option<SoakStepMetrics>, String> {
    let ext = step_one_utility_day(world, day, config.utility_hours_per_day, util)?;
    let econ = step_daily_economy(world)
        .map_err(|e| format!("daily economy step failed at day {day}: {e}"))?;
    let logi = step_daily_logistics(world)
        .map_err(|e| format!("daily logistics step failed at day {day}: {e}"))?;
    let soc = step_daily_society(world)
        .map_err(|e| format!("daily society step failed at day {day}: {e}"))?;
    let mac = step_daily_macro(world)
        .map_err(|e| format!("daily macro step failed at day {day}: {e}"))?;
    let gov = step_daily_governance(world)
        .map_err(|e| format!("daily governance step failed at day {day}: {e}"))?;
    if !record_daily {
        return Ok(None);
    }
    let cur_mass = compute_total_world_mass_compensated(world);
    let mass_res = s2.record_day(day, ext.fuel_burned_kt, &econ, &logi, cur_mass);
    s3.record_day(day, &soc, &mac, &gov);
    let hash = config.record_daily_hashes || day == config.days;
    Ok(Some(build_day_metrics(
        world,
        day,
        hash,
        ext,
        mass_res,
        econ.mean_life_support_fulfillment,
        econ.median_price_ratio,
        soc.unemployment_rate,
    )))
}

#[allow(clippy::too_many_arguments)]
fn build_day_metrics(
    world: &mut World,
    day: u32,
    compute_hash: bool,
    ext: UtilityDayExtrema,
    mass_residual_kt: f64,
    life_support_fulfillment: f64,
    median_price_ratio: f64,
    unemployment_rate: f64,
) -> SoakStepMetrics {
    let sim_time_sec = world.resource::<SimClock>().sim_time_sec;
    let state_hash = if compute_hash { compute_world_state_hash(world) } else { 0 };
    SoakStepMetrics {
        day,
        sim_time_sec,
        state_hash,
        max_power_residual_gw: ext.max_res,
        max_compute_overuse: ext.max_overuse,
        mass_residual_kt,
        weighted_power_fulfillment: ext.min_weighted,
        p0_power_fulfillment: ext.min_p0,
        life_support_fulfillment,
        median_price_ratio,
        total_population: sum_population(world),
        unemployment_rate,
    }
}

fn step_one_utility_day(
    world: &mut World,
    day: u32,
    utility_hours_per_day: u32,
    telemetry: &mut UtilityRunTelemetry,
) -> Result<UtilityDayExtrema, String> {
    let mut ext = UtilityDayExtrema::default();
    let mut fuel_acc = NeumaierSum::default();
    for hour in 0..utility_hours_per_day {
        step_ephemeris(world, HOURLY_TICK_SEC)
            .map_err(|e| format!("ephemeris step failed at day {day} hour {hour}: {e}"))?;
        let summary = step_hourly_utilities(world)
            .map_err(|e| format!("utility step failed at day {day} hour {hour}: {e}"))?;
        let overuse = summary.compute.overuse();
        let mut hour_fuel = NeumaierSum::default();
        for &b in &summary.fuel_burned_kt_this_hour {
            hour_fuel.add(b);
        }
        let burned_kt = hour_fuel.total();
        telemetry.record_hour(
            summary.max_power_residual_gw,
            overuse,
            summary.compute.air_gap_violations,
            summary.weighted_power_fulfillment,
            summary.p0_power_fulfillment,
            burned_kt,
        );
        ext.max_res = ext.max_res.max(summary.max_power_residual_gw);
        ext.max_overuse = ext.max_overuse.max(overuse);
        ext.min_weighted = ext.min_weighted.min(summary.weighted_power_fulfillment);
        ext.min_p0 = ext.min_p0.min(summary.p0_power_fulfillment);
        fuel_acc.add(burned_kt);
    }
    ext.fuel_burned_kt = fuel_acc.total();
    if utility_hours_per_day < 24 {
        let remaining_sec = f64::from(24 - utility_hours_per_day) * HOURLY_TICK_SEC;
        step_ephemeris(world, remaining_sec)
            .map_err(|e| format!("ephemeris remainder failed at day {day}: {e}"))?;
    }
    Ok(ext)
}

fn collect_utility_fuel_commodities(world: &World) -> Vec<CommodityId> {
    let mut ids = Vec::new();
    if let Some(cfg) = world.get_resource::<UtilitySolverConfig>() {
        for spec in &cfg.fuel_specs {
            if let Some(cid) = spec.fuel_commodity && !ids.contains(&cid) {
                ids.push(cid);
            }
        }
    }
    if ids.is_empty() {
        ids.extend([
            CommodityId::new(ResourceCategory::Fuel, CommodityTier::T1),
            CommodityId::new(ResourceCategory::Fuel, CommodityTier::T2),
            CommodityId::new(ResourceCategory::Volatiles, CommodityTier::T2),
            CommodityId::new(ResourceCategory::Fuel, CommodityTier::T4),
        ]);
    }
    ids
}

fn sum_commodities_kt(world: &mut World, ids: &[CommodityId]) -> f64 {
    let mut acc = NeumaierSum::default();
    for econ in world.query::<&NodeEconomy>().iter(world) {
        for &cid in ids {
            acc.add(econ.stockpiles.total_mass_kt(cid));
        }
    }
    acc.total()
}

fn sum_population(world: &mut World) -> u64 {
    world.query::<&NodeSociety>().iter(world).map(|s| s.cohort.total_headcount()).sum()
}
