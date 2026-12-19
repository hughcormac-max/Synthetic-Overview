//! Dual demand-gradient potential updates (`P_spot` and `P_pipeline`),
//! stockpile invariant validation, and O(N) deterministic median price ratio.

use bevy_ecs::prelude::World;

use crate::resources::{
    COMMODITY_TIER_COUNT, CommodityTier, PotentialCurveParams, RESOURCE_CATEGORY_COUNT,
    StockpileGrid, evaluate_potential_curve,
};
use crate::types::SimError;
use crate::world::NodeEconomy;

use super::EconomySolverConfig;

/// Validates `EconomySolverConfig` potential curve ratios before stepping.
pub(super) fn validate_potential_config(config: &EconomySolverConfig) -> Result<(), SimError> {
    if !config.eps_deadband.is_finite() || config.eps_deadband < 0.0 {
        return Err(SimError::NegativeOrNonFiniteValue("config.eps_deadband"));
    }
    if !config.p_min_ratio.is_finite()
        || !config.p_max_ratio.is_finite()
        || config.p_min_ratio < 0.0
        || config.p_min_ratio > 1.0
        || config.p_max_ratio < 1.0
    {
        return Err(SimError::NegativeOrNonFiniteValue("config.price_ratios"));
    }
    Ok(())
}

/// Refreshes `potential_spot` and `potential_pipeline` on every configured cell (`max_cap_kt > 0`)
/// of a single `StockpileGrid`, optionally pushing `potential_spot / p_base` into `ratios_out`.
pub(super) fn refresh_grid_potentials(
    grid: &mut StockpileGrid,
    config: &EconomySolverConfig,
    mut ratios_out: Option<&mut Vec<f64>>,
) -> Result<(), SimError> {
    for cat in 0..RESOURCE_CATEGORY_COUNT {
        for tier_idx in 0..COMMODITY_TIER_COUNT {
            let cell = &mut grid.cells[cat][tier_idx];
            if cell.max_cap_kt <= 0.0 {
                continue;
            }
            let p_base = config.p_base[cat][tier_idx];
            if !p_base.is_finite() || p_base <= 0.0 {
                continue;
            }
            let params = PotentialCurveParams {
                p_base,
                p_min: p_base * config.p_min_ratio,
                p_max: p_base * config.p_max_ratio,
                eps_deadband: config.eps_deadband,
            };
            let spot = evaluate_potential_curve(
                cell.current_kt,
                cell.max_cap_kt,
                cell.target_buffer_kt,
                params,
            )?;
            let pipeline_stock = (cell.current_kt + cell.incoming_in_transit_kt)
                .clamp(0.0, cell.max_cap_kt);
            let pipeline = evaluate_potential_curve(
                pipeline_stock,
                cell.max_cap_kt,
                cell.target_buffer_kt,
                params,
            )?;
            cell.potential_spot = spot;
            cell.potential_pipeline = pipeline;

            if let Some(ratios) = ratios_out.as_deref_mut()
                && CommodityTier::ALL[tier_idx].is_enabled_in(config.stage)
            {
                ratios.push(spot / p_base);
            }
        }
    }
    grid.validate_invariants()
}

/// Public entry point: refreshes dual potentials across all `NodeEconomy` components in `world`.
pub(super) fn refresh_all_node_potentials(
    world: &mut World,
    config: &EconomySolverConfig,
    mut ratios_out: Option<&mut Vec<f64>>,
) -> Result<(), SimError> {
    validate_potential_config(config)?;
    let mut query = world.query::<&mut NodeEconomy>();
    for mut econ in query.iter_mut(world) {
        refresh_grid_potentials(&mut econ.stockpiles, config, ratios_out.as_deref_mut())?;
    }
    Ok(())
}

/// Computes exact deterministic median of `values` in O(N) average time without reallocating.
pub(super) fn compute_median_ratio(values: &mut [f64]) -> f64 {
    let n = values.len();
    if n == 0 {
        return 1.0;
    }
    let mid = n / 2;
    let (_, median_hi, _) = values.select_nth_unstable_by(mid, f64::total_cmp);
    let hi = *median_hi;
    if n % 2 == 1 {
        return hi;
    }
    let lo = values[..mid]
        .iter()
        .copied()
        .fold(f64::NEG_INFINITY, f64::max);
    0.5 * (lo + hi)
}
