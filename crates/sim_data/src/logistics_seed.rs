//! Shared deterministic helpers for `TerminalTier` buffer sizing, balanced
//! `StockpileGrid` provisioning, and power/compute pre-sizing.

use sim_core::{
    AssetPresetId, ClassBCorridorKind, ClassCFleetKind, CommodityId, CommodityTier, NodeEconomy,
    PotentialCurveParams, PowerSourceKind, ResourceCategory, TerminalTier, TransportMode,
    evaluate_potential_curve,
};

use crate::balance::BalanceCatalog;

/// Returns the configured buffer multiplier for a `TerminalTier` from `BalanceCatalog`.
pub(crate) fn hub_buffer_multiplier(tier: TerminalTier, catalog: &BalanceCatalog) -> f64 {
    match tier {
        TerminalTier::Regional => catalog.terminal_buffer_multipliers.regional,
        TerminalTier::Major => catalog.terminal_buffer_multipliers.major,
        TerminalTier::MegaportGateway => catalog.terminal_buffer_multipliers.megaport,
    }
}

/// Returns `(speed_km_day, default_capacity_kt_day)` from `BalanceCatalog` for `mode`.
pub(crate) fn corridor_mode_spec(catalog: &BalanceCatalog, mode: TransportMode) -> (f64, f64) {
    match mode {
        TransportMode::LocalFeeder => (400.0, 200.0),
        TransportMode::Rail => catalog
            .corridors
            .iter()
            .find(|c| c.kind == ClassBCorridorKind::Rail)
            .map_or((900.0, 120.0), |c| (c.speed_km_day, c.default_capacity_kt_day)),
        TransportMode::Pipeline => catalog
            .corridors
            .iter()
            .find(|c| c.kind == ClassBCorridorKind::Pipeline)
            .map_or((450.0, 180.0), |c| (c.speed_km_day, c.default_capacity_kt_day)),
        TransportMode::Maritime => catalog
            .fleet_pools
            .iter()
            .find(|f| f.kind == ClassCFleetKind::MerchantFleetPool)
            .map_or((650.0, 1_200.0), |f| (f.speed_km_day, 1_200.0)),
        TransportMode::AirCargo => catalog
            .fleet_pools
            .iter()
            .find(|f| f.kind == ClassCFleetKind::AirCargoFleetPool)
            .map_or((8_000.0, 120.0), |f| (f.speed_km_day, 120.0)),
    }
}

/// Extracts the `13 x 4` baseline potential matrix (`p_base`) from `catalog.commodities`.
pub(crate) fn p_base_matrix(catalog: &BalanceCatalog) -> [[f64; 4]; 13] {
    let mut mat = [[100.0_f64; 4]; 13];
    for cat_bal in &catalog.commodities.categories {
        mat[cat_bal.category.index()] = cat_bal.p_base;
    }
    mat
}

/// Computes worst-case peak `power_draw_gw` (skipping `EnergyStorage`) and net
/// `local_compute_load - local_compute_gen` deficit across a node's candidate stacks.
pub(crate) fn sum_power_and_compute_demand(
    stacks: &[(AssetPresetId, u32)],
    catalog: &BalanceCatalog,
) -> (f64, f64) {
    let diurnal_max = catalog.utilities.diurnal_urban_curve.max_multiplier.max(1.0);
    let mut peak_gw = 0.0_f64;
    let mut compute_deficit = 0.0_f64;
    for &(preset_id, count) in stacks {
        let Some(preset) = catalog.preset_by_id(preset_id) else {
            continue;
        };
        let n = f64::from(count);
        if preset.archetype != sim_core::ClassAArchetype::EnergyStorage {
            let mult = if preset.applies_diurnal_curve { diurnal_max } else { 1.0 };
            peak_gw += preset.power_draw_gw.max(0.0) * n * mult;
        }
        if !preset.exportable_compute {
            let deficit = (preset.local_compute_load - preset.local_compute_gen).max(0.0);
            compute_deficit += deficit * n;
        }
    }
    (peak_gw, compute_deficit)
}

/// Returns `gwh_e_per_kt` from `catalog.utilities.fuel_densities` for a thermal source.
pub(crate) fn fuel_gwh_per_kt(catalog: &BalanceCatalog, source: PowerSourceKind) -> f64 {
    catalog
        .utilities
        .fuel_densities
        .iter()
        .find(|f| f.source == source)
        .map_or(match source {
            PowerSourceKind::Coal => 2.3,
            PowerSourceKind::OilPeaker => 4.8,
            PowerSourceKind::GasCcgt => 8.0,
            PowerSourceKind::NuclearFission => 400_000.0,
            _ => 1.0,
        }, |f| f.gwh_e_per_kt)
}

/// Provisions balanced `StockpileGrid` cells for all enabled commodities using `catalog`
/// `p_base` potentials, hub buffer multipliers, mild regional surplus/deficit diversity,
/// and a minimum 120-day thermal fuel safety reserve.
pub(crate) fn seed_balanced_stockpiles(
    econ: &mut NodeEconomy,
    catalog: &BalanceCatalog,
    hub_mult: f64,
    pop: u64,
    node_seed: u64,
    fuel_gw: &[f64; 4],
) {
    let p_base = p_base_matrix(catalog);
    let pop_scale = ((pop as f64) / 500_000.0).clamp(0.5, 20.0);
    let p_min_r = catalog.commodities.p_min_ratio;
    let p_max_r = catalog.commodities.p_max_ratio;
    let eps = catalog.commodities.eps_deadband;

    for cat in ResourceCategory::ALL {
        let cat_idx = cat.index();
        for tier in CommodityTier::ALL {
            if !tier.is_enabled_in(catalog.stage) {
                continue;
            }
            let tier_idx = tier.index();
            let base_t = base_target_kt(cat, tier);
            let target_kt = (base_t * pop_scale * hub_mult).max(1.0);
            let max_cap_kt = 2.0 * target_kt;

            // Deterministic mild tilt in [0.78, 1.22] around target so trade flows
            // while keeping spot price ratios well inside [0.40, 2.50].
            let hash = splitmix64(node_seed ^ ((cat_idx as u64) << 8) ^ (tier_idx as u64));
            let unit = (hash & 0xFFFF) as f64 / 65_535.0;
            let fill_factor = 0.78 + 0.44 * unit;
            let current_kt = (target_kt * fill_factor).clamp(0.0, max_cap_kt);

            let pb = p_base[cat_idx][tier_idx];
            let params = PotentialCurveParams {
                p_base: pb,
                p_min: pb * p_min_r,
                p_max: pb * p_max_r,
                eps_deadband: eps,
            };
            let pot = evaluate_potential_curve(current_kt, max_cap_kt, target_kt, params)
                .unwrap_or(pb);

            let cell = econ.stockpiles.get_mut(CommodityId::new(cat, tier));
            cell.target_buffer_kt = target_kt;
            cell.max_cap_kt = max_cap_kt;
            cell.current_kt = current_kt;
            cell.incoming_in_transit_kt = 0.0;
            cell.potential_spot = pot;
            cell.potential_pipeline = pot;
        }
    }

    ensure_fuel_reserves(econ, catalog, fuel_gw);
}

fn ensure_fuel_reserves(econ: &mut NodeEconomy, catalog: &BalanceCatalog, fuel_gw: &[f64; 4]) {
    // 120 days (2,880 hours) at rated thermal output guarantees generous soak safety margin.
    let specs = [
        (ResourceCategory::Fuel, CommodityTier::T1, fuel_gw[0], PowerSourceKind::Coal),
        (ResourceCategory::Fuel, CommodityTier::T2, fuel_gw[1], PowerSourceKind::OilPeaker),
        (ResourceCategory::Volatiles, CommodityTier::T2, fuel_gw[2], PowerSourceKind::GasCcgt),
        (ResourceCategory::Fuel, CommodityTier::T4, fuel_gw[3], PowerSourceKind::NuclearFission),
    ];
    let p_base = p_base_matrix(catalog);
    for (cat, tier, gw, source) in specs {
        if gw <= 0.0 || !tier.is_enabled_in(catalog.stage) {
            continue;
        }
        let gwh_per_kt = fuel_gwh_per_kt(catalog, source);
        let min_reserve_kt = (gw * 2_880.0 / gwh_per_kt).max(0.05);
        let cell = econ.stockpiles.get_mut(CommodityId::new(cat, tier));
        if cell.target_buffer_kt < min_reserve_kt {
            cell.target_buffer_kt = min_reserve_kt;
            cell.max_cap_kt = min_reserve_kt * 2.0;
        }
        if cell.current_kt < min_reserve_kt {
            cell.current_kt = min_reserve_kt;
        }
        cell.current_kt = cell.current_kt.min(cell.max_cap_kt);
        let pb = p_base[cat.index()][tier.index()];
        let params = PotentialCurveParams {
            p_base: pb,
            p_min: pb * catalog.commodities.p_min_ratio,
            p_max: pb * catalog.commodities.p_max_ratio,
            eps_deadband: catalog.commodities.eps_deadband,
        };
        let pot = evaluate_potential_curve(cell.current_kt, cell.max_cap_kt, cell.target_buffer_kt, params)
            .unwrap_or(pb);
        cell.potential_spot = pot;
        cell.potential_pipeline = pot;
    }
}

fn base_target_kt(cat: ResourceCategory, tier: CommodityTier) -> f64 {
    let cat_base = match cat {
        ResourceCategory::Volatiles | ResourceCategory::Ore | ResourceCategory::Fuel => 2_500.0,
        ResourceCategory::Crop | ResourceCategory::Food | ResourceCategory::Structures => 1_800.0,
        ResourceCategory::Livestock | ResourceCategory::Synthetics | ResourceCategory::Metal => 1_200.0,
        ResourceCategory::Components | ResourceCategory::Goods => 900.0,
        ResourceCategory::Aid | ResourceCategory::Electronics => 600.0,
    };
    let tier_scale = match tier {
        CommodityTier::T1 => 1.0,
        CommodityTier::T2 => 0.65,
        CommodityTier::T3 => 0.40,
        CommodityTier::T4 => 0.15,
    };
    cat_base * tier_scale
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}
