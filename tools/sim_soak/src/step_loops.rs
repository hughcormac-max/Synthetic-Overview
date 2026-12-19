//! Daily simulation stepping loops for Slice 0, Slice 1, and Slice 2+ headless soak runs.

use bevy_ecs::prelude::World;
use sim_core::{
    CommodityId, CommodityTier, HOURLY_TICK_SEC, NodeEconomy, NodeSociety, ResourceCategory,
    SimClock, SoakAcceptanceBounds, SoakStepMetrics, UtilitySolverConfig, compute_world_state_hash,
    step_daily_economy, step_daily_logistics, step_ephemeris, step_hourly_utilities,
};

use crate::runner::SoakConfig;
use crate::slice2_checks::{Slice2RunTelemetry, compute_total_world_mass_kt};
use crate::utility_checks::UtilityRunTelemetry;

struct DayMetricsInput {
    max_power_residual_gw: f64,
    max_compute_overuse: f64,
    weighted_power_fulfillment: f64,
    p0_power_fulfillment: f64,
    mass_residual_kt: f64,
    life_support_fulfillment: f64,
    median_price_ratio: f64,
}

struct UtilityDayExtrema {
    max_res: f64,
    max_overuse: f64,
    min_weighted: f64,
    min_p0: f64,
    fuel_burned_kt: f64,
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
            let input = DayMetricsInput {
                max_power_residual_gw: 0.0,
                max_compute_overuse: 0.0,
                weighted_power_fulfillment: 1.0,
                p0_power_fulfillment: 1.0,
                mass_residual_kt: 0.0,
                life_support_fulfillment: 1.0,
                median_price_ratio: 1.0,
            };
            daily.push(build_day_metrics(
                world,
                day,
                config.record_daily_hashes || day == config.days,
                &input,
            ));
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
            let current_fuel_kt = sum_commodities_kt(world, &fuel_ids);
            let mass_residual_kt = ((telemetry.initial_fuel_kt - current_fuel_kt)
                - telemetry.reported_fuel_burned_kt)
                .abs();
            let input = DayMetricsInput {
                max_power_residual_gw: ext.max_res,
                max_compute_overuse: ext.max_overuse,
                weighted_power_fulfillment: ext.min_weighted,
                p0_power_fulfillment: ext.min_p0,
                mass_residual_kt,
                life_support_fulfillment: 1.0,
                median_price_ratio: 1.0,
            };
            daily.push(build_day_metrics(
                world,
                day,
                config.record_daily_hashes || day == config.days,
                &input,
            ));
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
        compute_total_world_mass_kt(world),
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
            let cur_mass_kt = compute_total_world_mass_kt(world);
            let mass_res = s2.record_day(day, ext.fuel_burned_kt, &econ, &logi, cur_mass_kt);
            let input = DayMetricsInput {
                max_power_residual_gw: ext.max_res,
                max_compute_overuse: ext.max_overuse,
                weighted_power_fulfillment: ext.min_weighted,
                p0_power_fulfillment: ext.min_p0,
                mass_residual_kt: mass_res,
                life_support_fulfillment: econ.mean_life_support_fulfillment,
                median_price_ratio: econ.median_price_ratio,
            };
            daily.push(build_day_metrics(
                world,
                day,
                config.record_daily_hashes || day == config.days,
                &input,
            ));
        }
    }

    util.finish(sum_commodities_kt(world, &fuel_ids));
    s2.finish(compute_total_world_mass_kt(world));
    Ok((daily, util, s2))
}

fn build_day_metrics(
    world: &mut World,
    day: u32,
    compute_hash: bool,
    input: &DayMetricsInput,
) -> SoakStepMetrics {
    let sim_time_sec = world.resource::<SimClock>().sim_time_sec;
    let state_hash = if compute_hash {
        compute_world_state_hash(world)
    } else {
        0
    };
    SoakStepMetrics {
        day,
        sim_time_sec,
        state_hash,
        max_power_residual_gw: input.max_power_residual_gw,
        max_compute_overuse: input.max_compute_overuse,
        mass_residual_kt: input.mass_residual_kt,
        weighted_power_fulfillment: input.weighted_power_fulfillment,
        p0_power_fulfillment: input.p0_power_fulfillment,
        life_support_fulfillment: input.life_support_fulfillment,
        median_price_ratio: input.median_price_ratio,
        total_population: sum_population(world),
        unemployment_rate: 0.0,
    }
}

fn step_one_utility_day(
    world: &mut World,
    day: u32,
    utility_hours_per_day: u32,
    telemetry: &mut UtilityRunTelemetry,
) -> Result<UtilityDayExtrema, String> {
    let mut ext = UtilityDayExtrema {
        max_res: 0.0,
        max_overuse: 0.0,
        min_weighted: 1.0,
        min_p0: 1.0,
        fuel_burned_kt: 0.0,
    };

    for hour in 0..utility_hours_per_day {
        step_ephemeris(world, HOURLY_TICK_SEC)
            .map_err(|e| format!("ephemeris step failed at day {day} hour {hour}: {e}"))?;
        let summary = step_hourly_utilities(world)
            .map_err(|e| format!("utility step failed at day {day} hour {hour}: {e}"))?;
        let overuse = summary.compute.overuse();
        let burned_kt: f64 = summary.fuel_burned_kt_this_hour.iter().sum();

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
        ext.fuel_burned_kt += burned_kt;
    }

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
            if let Some(cid) = spec.fuel_commodity
                && !ids.contains(&cid)
            {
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
    let mut total = 0.0_f64;
    let mut q = world.query::<&NodeEconomy>();
    for econ in q.iter(world) {
        for &cid in ids {
            total += econ.stockpiles.total_mass_kt(cid);
        }
    }
    total
}

fn sum_population(world: &mut World) -> u64 {
    let mut total = 0u64;
    let mut q = world.query::<&NodeSociety>();
    for soc in q.iter(world) {
        total += soc.cohort.total_headcount();
    }
    total
}
