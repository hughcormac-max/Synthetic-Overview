//! Pure builders mapping a validated `BalanceCatalog` into `sim_core`
//! Slice 2 and Slice 3 solver configuration and default permit ECS resources.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};

use bevy_ecs::prelude::World;
use sim_core::{
    AssetOutput, AssetPresetId, AssetStack, COMMODITY_TIER_COUNT, ClassAArchetype,
    ClassBCorridorKind, ClassCFleetKind, CommodityTier, EconomyPresetSpec, EconomyRecipeInput,
    EconomySolverConfig, GovernanceSolverConfig, LogisticsSolverConfig, MacroPresetSpec,
    MacroSolverConfig, ModeTransportSpec, NodeSociety, NodeSpatial, OperatingPermit,
    OperatingPermitTable, OrganisationId, Qualification, RESOURCE_CATEGORY_COUNT,
    SocietyLaborDemand, SocietyPresetSpec, SocietySolverConfig, SurfaceNodeId,
};

use crate::balance::{
    AssetPresetSpec, BalanceCatalog, CorridorBalance, FleetPoolBalance, LaborDemand,
};
use crate::micro_earth::MICRO_EARTH_BODY_ID;
use crate::solar_system::EARTH_ID;

const DAILY_WEAR_RATE: f64 = 0.0005;
const BOOK_VALUE_PER_BUILD_CAP: f64 = 1_000.0;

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
        daily_wear_rate: DAILY_WEAR_RATE,
    }
}

/// Builds a deterministic `SocietySolverConfig` deriving labor demand from `catalog.presets`.
pub fn build_society_solver_config(catalog: &BalanceCatalog) -> SocietySolverConfig {
    let presets = catalog
        .presets
        .iter()
        .map(|p| {
            let labor = p
                .labor
                .iter()
                .map(|l| SocietyLaborDemand { qualification: l.qualification, count: l.count })
                .collect();
            (p.id, SocietyPresetSpec { preset_id: p.id, archetype: p.archetype, sector: p.sector, labor })
        })
        .collect();
    SocietySolverConfig { presets, ..SocietySolverConfig::default() }
}

/// Builds a deterministic `MacroSolverConfig` with wages, maintenance, and book values
/// calibrated coherently against `labor`, `build_cap_cost`, `DAILY_WEAR_RATE`, and `p_base`.
pub fn build_macro_solver_config(catalog: &BalanceCatalog) -> MacroSolverConfig {
    let presets = catalog
        .presets
        .iter()
        .map(|p| {
            let inputs = p
                .inputs
                .iter()
                .map(|r| EconomyRecipeInput { commodity: r.commodity, rate_kt_day: r.rate_kt_day })
                .collect();
            let book_value_per_unit = p.build_cap_cost.max(1.0) * BOOK_VALUE_PER_BUILD_CAP;
            let spec = MacroPresetSpec {
                preset_id: p.id,
                archetype: p.archetype,
                output: p.output,
                output_rate: p.output_rate,
                inputs,
                daily_wage_bill_per_unit: compute_daily_wage_bill(&p.labor),
                daily_maintenance_per_unit: book_value_per_unit * DAILY_WEAR_RATE,
                book_value_per_unit,
            };
            (p.id, spec)
        })
        .collect();
    MacroSolverConfig {
        stage: catalog.stage,
        p_base: extract_p_base(catalog),
        presets,
        ..MacroSolverConfig::default()
    }
}

/// Builds a deterministic `GovernanceSolverConfig` selecting the lowest-cost T1..T3 preset
/// for each `ClassAArchetype` present in `catalog.presets`.
pub fn build_governance_solver_config(catalog: &BalanceCatalog) -> GovernanceSolverConfig {
    let mut candidate_presets: HashMap<ClassAArchetype, (AssetPresetId, f64)> = HashMap::new();
    for p in &catalog.presets {
        if is_t4_preset(p) {
            continue;
        }
        let cost = p.build_cap_cost.max(1.0);
        let replace = candidate_presets
            .get(&p.archetype)
            .is_none_or(|&(cur_id, cur_cost)| {
                cost.total_cmp(&cur_cost).then_with(|| p.id.cmp(&cur_id)) == Ordering::Less
            });
        if replace {
            candidate_presets.insert(p.archetype, (p.id, cost));
        }
    }
    GovernanceSolverConfig { candidate_presets, ..GovernanceSolverConfig::default() }
}

/// Builds a clean baseline `OperatingPermitTable` granting `Open` permits for all
/// foreign-owned `AssetStack` host/owner pairs present in `world`.
pub fn build_default_operating_permits(world: &mut World) -> OperatingPermitTable {
    let mut host_by_node: BTreeMap<SurfaceNodeId, OrganisationId> = BTreeMap::new();
    for (spatial, soc) in world.query::<(&NodeSpatial, &NodeSociety)>().iter(world) {
        if let Some(sov) = soc.sovereign_org_id {
            host_by_node.insert(spatial.id, sov);
        }
    }
    let mut permits: BTreeMap<(OrganisationId, OrganisationId), OperatingPermit> = BTreeMap::new();
    for stack in world.query::<&AssetStack>().iter(world) {
        if let Some(&host) = host_by_node.get(&stack.key.node_id)
            && host != stack.key.owner_org_id
        {
            permits.entry((host, stack.key.owner_org_id)).or_insert(OperatingPermit::Open);
        }
    }
    OperatingPermitTable { permits }
}

fn compute_daily_wage_bill(labor: &[LaborDemand]) -> f64 {
    labor
        .iter()
        .map(|l| f64::from(l.count) * daily_wage_per_worker(l.qualification))
        .sum()
}

const fn daily_wage_per_worker(qual: Qualification) -> f64 {
    match qual {
        Qualification::Unskilled => 0.0015,
        Qualification::Operative => 0.0025,
        Qualification::Technician => 0.0040,
        Qualification::Specialist => 0.0060,
        Qualification::Apex => 0.0100,
    }
}

fn is_t4_preset(p: &AssetPresetSpec) -> bool {
    matches!(p.output, AssetOutput::Stockpile(cid) if cid.tier == CommodityTier::T4)
        || p.inputs.iter().any(|i| i.commodity.tier == CommodityTier::T4)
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
