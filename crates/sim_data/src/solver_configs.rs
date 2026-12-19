//! Pure builders mapping a validated `BalanceCatalog` into `sim_core`
//! `EconomySolverConfig` and `LogisticsSolverConfig` ECS resources.

use std::collections::HashMap;

use sim_core::{
    AssetPresetId, COMMODITY_TIER_COUNT, ClassBCorridorKind, ClassCFleetKind,
    EconomyPresetSpec, EconomyRecipeInput, EconomySolverConfig, LogisticsSolverConfig,
    ModeTransportSpec, RESOURCE_CATEGORY_COUNT,
};

use crate::balance::{BalanceCatalog, CorridorBalance, FleetPoolBalance};
use crate::micro_earth::MICRO_EARTH_BODY_ID;
use crate::solar_system::EARTH_ID;

/// Builds a deterministic `EconomySolverConfig` resource from a validated `BalanceCatalog`.
pub fn build_economy_solver_config(catalog: &BalanceCatalog) -> EconomySolverConfig {
    let presets: HashMap<AssetPresetId, EconomyPresetSpec> = catalog
        .presets
        .iter()
        .map(|p| {
            let inputs = p
                .inputs
                .iter()
                .map(|r| EconomyRecipeInput {
                    commodity: r.commodity,
                    rate_kt_day: r.rate_kt_day,
                })
                .collect();
            (
                p.id,
                EconomyPresetSpec {
                    preset_id: p.id,
                    archetype: p.archetype,
                    output: p.output,
                    output_rate: p.output_rate,
                    inputs,
                    ocean_adjacency_bonus: p.ocean_adjacency_bonus,
                    build_cap_cost: p.build_cap_cost,
                    is_network_gateway: p.is_network_gateway,
                    has_civil_kyc_registry: p.has_civil_kyc_registry,
                    has_kyc_banking: p.has_kyc_banking,
                },
            )
        })
        .collect();

    let tbm = catalog.terminal_buffer_multipliers;
    EconomySolverConfig {
        stage: catalog.stage,
        eps_deadband: catalog.commodities.eps_deadband,
        p_min_ratio: catalog.commodities.p_min_ratio,
        p_max_ratio: catalog.commodities.p_max_ratio,
        t1_self_build_floor_per_day: catalog.t1_self_build_floor_per_day,
        terminal_buffer_multipliers: [tbm.regional, tbm.major, tbm.megaport],
        p_base: extract_p_base(catalog),
        presets,
        daily_wear_rate: 0.0005,
    }
}

/// Builds a deterministic `LogisticsSolverConfig` resource from a validated `BalanceCatalog`.
pub fn build_logistics_solver_config(catalog: &BalanceCatalog) -> LogisticsSolverConfig {
    let mut has_implicit_local_feeder = HashMap::new();
    has_implicit_local_feeder.insert(EARTH_ID, true);
    has_implicit_local_feeder.insert(MICRO_EARTH_BODY_ID, true);

    let rail = corridor_spec(catalog, ClassBCorridorKind::Rail, 900.0, 120.0, 0.04);
    let pipeline = corridor_spec(catalog, ClassBCorridorKind::Pipeline, 450.0, 180.0, 0.015);
    let maritime = fleet_spec(catalog, ClassCFleetKind::MerchantFleetPool, 650.0, 4_500.0);
    let air_cargo = fleet_spec(catalog, ClassCFleetKind::AirCargoFleetPool, 8_000.0, 25.0);

    LogisticsSolverConfig {
        stage: catalog.stage,
        current_day: 0,
        eps_deadband: catalog.commodities.eps_deadband,
        p_min_ratio: catalog.commodities.p_min_ratio,
        p_max_ratio: catalog.commodities.p_max_ratio,
        p_base: extract_p_base(catalog),
        pipeline_eligible: extract_pipeline_eligible(catalog),
        local_feeder: ModeTransportSpec {
            speed_km_day: 350.0,
            default_capacity_kt_day: 40.0,
            fuel_commodity: None,
            fuel_kt_per_kt_km: 0.0,
            loss_per_1000km: 0.0,
            freight_credits_per_kt_km: 0.06,
        },
        rail,
        pipeline,
        maritime,
        air_cargo,
        cryospheric_feeder_penalty: 0.25,
        has_implicit_local_feeder,
        min_dispatch_gradient_ratio: 0.03,
        max_daily_export_fraction: 0.25,
    }
}

fn extract_p_base(
    catalog: &BalanceCatalog,
) -> [[f64; COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT] {
    let mut mat = [[100.0_f64; COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT];
    for cat_bal in &catalog.commodities.categories {
        mat[cat_bal.category.index()] = cat_bal.p_base;
    }
    mat
}

fn extract_pipeline_eligible(
    catalog: &BalanceCatalog,
) -> [[bool; COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT] {
    let mut mat = [[false; COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT];
    for cat_bal in &catalog.commodities.categories {
        mat[cat_bal.category.index()] = cat_bal.pipeline_eligible;
    }
    mat
}

fn corridor_spec(
    catalog: &BalanceCatalog,
    kind: ClassBCorridorKind,
    fallback_speed: f64,
    fallback_cap: f64,
    freight_credits: f64,
) -> ModeTransportSpec {
    let found: Option<&CorridorBalance> = catalog.corridors.iter().find(|c| c.kind == kind);
    match found {
        Some(c) => ModeTransportSpec {
            speed_km_day: c.speed_km_day,
            default_capacity_kt_day: c.default_capacity_kt_day,
            fuel_commodity: c.fuel_commodity,
            fuel_kt_per_kt_km: c.fuel_kt_per_kt_km,
            loss_per_1000km: c.loss_per_1000km,
            freight_credits_per_kt_km: freight_credits,
        },
        None => ModeTransportSpec {
            speed_km_day: fallback_speed,
            default_capacity_kt_day: fallback_cap,
            fuel_commodity: None,
            fuel_kt_per_kt_km: 0.0,
            loss_per_1000km: 0.0,
            freight_credits_per_kt_km: freight_credits,
        },
    }
}

fn fleet_spec(
    catalog: &BalanceCatalog,
    kind: ClassCFleetKind,
    fallback_speed: f64,
    default_cap: f64,
) -> ModeTransportSpec {
    let found: Option<&FleetPoolBalance> = catalog.fleet_pools.iter().find(|f| f.kind == kind);
    match found {
        Some(f) => ModeTransportSpec {
            speed_km_day: f.speed_km_day,
            default_capacity_kt_day: default_cap,
            fuel_commodity: Some(f.fuel_commodity),
            fuel_kt_per_kt_km: f.fuel_kt_per_kt_km,
            loss_per_1000km: 0.0,
            freight_credits_per_kt_km: f.freight_credits_per_kt_km,
        },
        None => ModeTransportSpec {
            speed_km_day: fallback_speed,
            default_capacity_kt_day: default_cap,
            fuel_commodity: None,
            fuel_kt_per_kt_km: 0.0,
            loss_per_1000km: 0.0,
            freight_credits_per_kt_km: 0.025,
        },
    }
}
