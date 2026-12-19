//! Hermetic Slice 3 macroeconomic invariant tests:
//! Option C monopoly rent (and fair pricing when `rent_seeking == 0.0`),
//! two-tier host + domicile corporate taxation, pro-rata equity profit settlement,
//! corridor trade/tariff/freight settlement, household consumption & transfers,
//! endogenous credit & all 3 stability guardrails, zero physical stockpile mutation,
//! and bit-exact ECS spawn-order determinism.

use std::collections::{HashMap, VecDeque};

use bevy_ecs::prelude::World;
use glam::Vec3;
use sim_core::{
    ActorId, ActorLedger, AdminStatus, Agent, AgentCoords, AgentId, AssetOutput, AssetPresetId,
    AssetStack, AssetStackId, AssetStackKey, AstroNodeId, CargoBatch, ClassAArchetype,
    ClassCFleetKind, CohortGrid, CommsLayer, CommodityId, CommodityTier, CorridorId,
    EconomyRecipeInput, FleetPoolId, GovernanceSeat, GovernanceStructure, HouseholdCashPools,
    IdeologyVector, MacroPresetSpec, MacroSolverConfig, MacroStepSummary, NodeDeposits,
    NodeEconomy, NodeEnvironment, NodeInfrastructure, NodeSociety, NodeSpatial, Organisation,
    OrganisationId, OrganisationKind, PriorityWeights, ResourceCategory, ScalarFleetPool,
    SeatDomain, SelectorSource, StockpileGrid, SurfaceDomain, SurfaceLogisticsGraph,
    SurfaceNodeId, Temperament, TransportCorridor, TransportMode, TrialStage,
    compute_world_state_hash, step_daily_macro,
};
use smallvec::{SmallVec, smallvec};

const EARTH_ID: AstroNodeId = AstroNodeId(3);
const ORG_HOST: OrganisationId = OrganisationId(1);
const ORG_DOMICILE: OrganisationId = OrganisationId(2);
const ORG_CORP: OrganisationId = OrganisationId(3);
const ORG_RIVAL: OrganisationId = OrganisationId(4);
const ORG_FLEET: OrganisationId = OrganisationId(5);
const AGENT_1: AgentId = AgentId(101);
const AGENT_2: AgentId = AgentId(102);

fn cid(category: ResourceCategory, tier: CommodityTier) -> CommodityId {
    CommodityId::new(category, tier)
}

fn node_id(idx: u32) -> SurfaceNodeId {
    SurfaceNodeId { body_id: EARTH_ID, node_index: idx }
}

fn default_governance() -> GovernanceStructure {
    GovernanceStructure {
        seats: smallvec![GovernanceSeat {
            domain: SeatDomain::Executive,
            power_weight: 1.0,
            occupant: None,
            selector_source: SelectorSource::CohortMandate,
        }],
        proposer_seat_index: 0,
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_org(
    world: &mut World,
    id: OrganisationId,
    kind: OrganisationKind,
    home_nation_id: Option<OrganisationId>,
    cash: f64,
    debt: f64,
    credit_limit: f64,
    rent_seeking: f32,
    utilization_floor: f32,
    social_welfare_civic: f32,
) {
    let priorities = PriorityWeights { social_welfare_civic, ..PriorityWeights::default() };
    world.spawn(Organisation {
        id,
        iso_code: None,
        name: format!("Org-{}", id.0),
        kind,
        parent_org_id: None,
        home_nation_id,
        ledger: ActorLedger { cash_balance: cash, debt_balance: debt, credit_limit },
        equity_shares: SmallVec::new(),
        priorities,
        governance: default_governance(),
        rent_seeking,
        utilization_floor,
        target_buffer_ratio: 0.40,
    });
}

fn spawn_agent(world: &mut World, id: AgentId, home_idx: u32, cash: f64) {
    world.spawn(Agent {
        id,
        name: format!("Agent-{}", id.0),
        home_node: node_id(home_idx),
        coords: AgentCoords {
            emp_status: 1, sector: 5, qual: 4, edu: 4, wealth: 4,
            attitude: 2, health: 4, age: 2, legal: 0, integration: 2,
        },
        ideology: IdeologyVector::default(),
        temperament: Temperament::default(),
        ledger: ActorLedger { cash_balance: cash, debt_balance: 0.0, credit_limit: 0.0 },
    });
}

#[allow(clippy::too_many_arguments)]
fn spawn_node(
    world: &mut World,
    idx: u32,
    substrate: SurfaceDomain,
    sovereign: Option<OrganisationId>,
    pop: u64,
    emp_weights: [f64; 3],
    stockpiles: Box<StockpileGrid>,
    household_cash: [f64; 5],
) {
    let cohort = if pop > 0 {
        let (w5, w8, w3) = ([1.0; 5], [1.0; 8], [1.0; 3]);
        let slices: [&[f64]; 10] = [&emp_weights, &w8, &w5, &w5, &w5, &w5, &w5, &w5, &w5, &w3];
        CohortGrid::seed_from_marginals_product(pop, &slices).expect("cohort")
    } else {
        CohortGrid::boxed_zero()
    };
    world.spawn((
        NodeSpatial {
            id: node_id(idx), unit_pos: Vec3::X, lat_deg: 0.0, lon_deg: 0.0,
            area_km2: 1000.0, neighbors: SmallVec::new(),
        },
        NodeEnvironment {
            substrate, elevation_m: 100.0, ruggedness: 0.1, geo_rgb: [120, 120, 120],
            land_fraction: if substrate == SurfaceDomain::Hydrospheric { 0.0 } else { 1.0 },
            subsurface_shelter: 0.0, local_insolation_factor: 1.0, local_thermal_offset_k: 0.0,
            local_radiation_shielding: 1.0, geothermal_kinetic_potential: 0.2,
            wind_capacity_factor: 0.3, hydro_potential: 0.2, biosphere_fertility: 0.6,
        },
        NodeDeposits::default(),
        NodeInfrastructure::default(),
        NodeEconomy {
            stockpiles, assets: Vec::new(), local_logistics_throughput: 0.0, local_grp: 0.0,
            life_support_fulfillment: 1.0, consumer_fulfillment: 1.0,
            household_cash: HouseholdCashPools { by_wealth_bucket: household_cash },
        },
        NodeSociety {
            sovereign_org_id: sovereign, admin_status: AdminStatus::Core,
            primary_culture: None, culture_origins: SmallVec::new(), cohort,
            local_inequality: 0.3, local_cohesion: 0.7, local_unrest: 0.1, political_clout: 1.0,
        },
    ));
}

#[allow(clippy::too_many_arguments)]
fn spawn_stack(
    world: &mut World,
    stack_id: u32,
    node_idx: u32,
    archetype: ClassAArchetype,
    preset_id: u16,
    owner: OrganisationId,
    count: u32,
    utilization: f32,
    equity_shares: SmallVec<[(ActorId, f64); 4]>,
) {
    world.spawn(AssetStack {
        id: AssetStackId(stack_id),
        key: AssetStackKey {
            node_id: node_id(node_idx), archetype, preset_id: AssetPresetId(preset_id),
            owner_org_id: owner, comms_layer: CommsLayer::PublicWeb,
        },
        count, avg_condition_health: 1.0, utilization, power_fulfillment: 1.0,
        compute_fulfillment: 1.0, stored_energy_gwh: 0.0, equipment_stock: 0.0,
        equity_shares, is_network_gateway: false, has_civil_kyc_registry: false,
        has_kyc_banking: false,
    });
}

fn grid_with_spots(entries: &[(CommodityId, f64, f64)]) -> Box<StockpileGrid> {
    let mut grid = StockpileGrid::boxed_default();
    for &(c, kt, spot) in entries {
        let cell = grid.get_mut(c);
        cell.current_kt = kt;
        cell.max_cap_kt = (kt * 4.0).max(1000.0);
        cell.target_buffer_kt = (kt * 2.0).max(500.0);
        cell.potential_spot = spot;
        cell.potential_pipeline = spot;
    }
    grid
}

fn org_ledger(world: &mut World, id: OrganisationId) -> ActorLedger {
    world.query::<&Organisation>().iter(world).find(|o| o.id == id).expect("org").ledger
}

fn agent_cash(world: &mut World, id: AgentId) -> f64 {
    world.query::<&Agent>().iter(world).find(|a| a.id == id).expect("agent").ledger.cash_balance
}

fn stack_util(world: &mut World, id: AssetStackId) -> f32 {
    world.query::<&AssetStack>().iter(world).find(|s| s.id == id).expect("stack").utilization
}

fn snapshot_stocks(world: &mut World) -> Vec<(SurfaceNodeId, Vec<(f64, f64)>)> {
    let mut out = Vec::new();
    for (sp, econ) in world.query::<(&NodeSpatial, &NodeEconomy)>().iter(world) {
        let cells = econ.stockpiles.cells.iter().flatten().map(|c| (c.current_kt, c.incoming_in_transit_kt)).collect();
        out.push((sp.id, cells));
    }
    out.sort_by_key(|r| r.0);
    out
}

fn assert_close(actual: f64, expected: f64, tol: f64, label: &str) {
    assert!(
        (actual - expected).abs() <= tol,
        "{label}: actual={actual} expected={expected} diff={}",
        (actual - expected).abs()
    );
}

#[test]
fn option_c_monopoly_rent_exact_formula_and_fair_pricing() {
    let mut world = World::new();
    let goods_t1 = cid(ResourceCategory::Goods, CommodityTier::T1);
    let metal_t1 = cid(ResourceCategory::Metal, CommodityTier::T1);

    let mut presets = HashMap::new();
    presets.insert(AssetPresetId(810), MacroPresetSpec {
        preset_id: AssetPresetId(810), archetype: ClassAArchetype::Manufacturer,
        output: AssetOutput::Stockpile(goods_t1), output_rate: 10.0,
        inputs: smallvec![EconomyRecipeInput { commodity: metal_t1, rate_kt_day: 2.0 }],
        daily_wage_bill_per_unit: 100.0, daily_maintenance_per_unit: 50.0, book_value_per_unit: 5000.0,
    });
    world.insert_resource(MacroSolverConfig {
        presets, monopoly_rent_coeff: 0.30, host_corp_tax_rate: 0.0,
        domicile_repatriation_tax_rate: 0.0, ..MacroSolverConfig::default()
    });

    spawn_org(&mut world, ORG_HOST, OrganisationKind::NationState, None, 100_000.0, 0.0, 0.0, 0.0, 0.5, 0.0);
    spawn_org(&mut world, ORG_CORP, OrganisationKind::Megacorp, None, 100_000.0, 0.0, 0.0, 0.80, 0.2, 0.0);
    spawn_org(&mut world, ORG_RIVAL, OrganisationKind::Megacorp, None, 100_000.0, 0.0, 0.0, 1.0, 0.2, 0.0);

    let spots = [(goods_t1, 100.0, 260.0), (metal_t1, 100.0, 130.0)];
    spawn_node(&mut world, 0, SurfaceDomain::Lithic, Some(ORG_HOST), 0, [0.1, 0.7, 0.2], grid_with_spots(&spots), [0.0; 5]);
    spawn_node(&mut world, 1, SurfaceDomain::Lithic, Some(ORG_HOST), 0, [0.1, 0.7, 0.2], grid_with_spots(&spots), [0.0; 5]);

    spawn_stack(&mut world, 1, 0, ClassAArchetype::Manufacturer, 810, ORG_CORP, 3, 1.0, SmallVec::new());
    spawn_stack(&mut world, 2, 0, ClassAArchetype::Manufacturer, 810, ORG_RIVAL, 1, 1.0, SmallVec::new());
    spawn_stack(&mut world, 3, 1, ClassAArchetype::Manufacturer, 810, ORG_HOST, 2, 1.0, SmallVec::new());

    let summary = step_daily_macro(&mut world).expect("step");
    let corp_t = summary.org_telemetry.iter().find(|t| t.org_id == ORG_CORP).expect("corp");
    let rival_t = summary.org_telemetry.iter().find(|t| t.org_id == ORG_RIVAL).expect("rival");
    let host_t = summary.org_telemetry.iter().find(|t| t.org_id == ORG_HOST).expect("host");

    // ORG_CORP: share = 0.75 -> excess_share = 0.50 -> p_sale = 260 * (1 + 0.30 * 0.80 * 0.50)
    let expected_p_sale = 260.0 * (1.0 + 0.30 * f64::from(0.80_f32) * 0.50);
    let expected_rent = 30.0 * (expected_p_sale - 260.0);

    assert_close(corp_t.revenue, 30.0 * expected_p_sale, 1.0e-9, "corp revenue");
    assert_close(corp_t.monopoly_rent_collected, expected_rent, 1.0e-9, "corp monopoly rent");
    assert_close(rival_t.revenue, 10.0 * 260.0, 1.0e-9, "rival fair revenue");
    assert_close(rival_t.monopoly_rent_collected, 0.0, 1.0e-12, "rival zero rent");
    assert_close(host_t.revenue, 20.0 * 260.0, 1.0e-9, "host fair revenue (rent_seeking = 0)");
    assert_close(host_t.monopoly_rent_collected, 0.0, 1.0e-12, "host zero rent");
    assert_close(summary.total_monopoly_rent, expected_rent, 1.0e-9, "total monopoly rent");
}

#[test]
fn two_tier_taxation_and_pro_rata_equity_settlement() {
    let mut world = World::new();
    let goods_t1 = cid(ResourceCategory::Goods, CommodityTier::T1);
    let mut presets = HashMap::new();
    presets.insert(AssetPresetId(810), MacroPresetSpec {
        preset_id: AssetPresetId(810), archetype: ClassAArchetype::Manufacturer,
        output: AssetOutput::Stockpile(goods_t1), output_rate: 10.0, inputs: SmallVec::new(),
        daily_wage_bill_per_unit: 300.0, daily_maintenance_per_unit: 100.0, book_value_per_unit: 10_000.0,
    });
    world.insert_resource(MacroSolverConfig {
        presets, host_corp_tax_rate: 0.15, domicile_repatriation_tax_rate: 0.05,
        ..MacroSolverConfig::default()
    });

    spawn_org(&mut world, ORG_HOST, OrganisationKind::NationState, None, 10_000.0, 0.0, 0.0, 0.0, 0.5, 0.0);
    spawn_org(&mut world, ORG_DOMICILE, OrganisationKind::NationState, None, 10_000.0, 0.0, 0.0, 0.0, 0.5, 0.0);
    spawn_org(&mut world, ORG_CORP, OrganisationKind::Megacorp, Some(ORG_DOMICILE), 10_000.0, 0.0, 0.0, 0.0, 0.2, 0.0);
    spawn_org(&mut world, ORG_RIVAL, OrganisationKind::Megacorp, None, 10_000.0, 0.0, 0.0, 0.0, 0.2, 0.0);
    spawn_agent(&mut world, AGENT_1, 0, 500.0);

    spawn_node(&mut world, 0, SurfaceDomain::Lithic, Some(ORG_HOST), 0, [0.1, 0.7, 0.2], grid_with_spots(&[(goods_t1, 100.0, 240.0)]), [0.0; 5]);
    spawn_stack(&mut world, 1, 0, ClassAArchetype::Manufacturer, 810, ORG_CORP, 1, 1.0, smallvec![
        (ActorId::Organisation(ORG_CORP), 0.50),
        (ActorId::Organisation(ORG_RIVAL), 0.30),
        (ActorId::Agent(AGENT_1), 0.20),
    ]);

    let summary = step_daily_macro(&mut world).expect("step");
    let corp_t = summary.org_telemetry.iter().find(|t| t.org_id == ORG_CORP).expect("corp");

    let (gross, host_tax, repat_tax) = (2000.0, 300.0, 85.0);
    let net_profit = gross - host_tax - repat_tax;
    assert_close(corp_t.taxes_paid, host_tax + repat_tax, 1.0e-9, "two-tier total tax");
    assert_close(corp_t.net_profit, net_profit, 1.0e-9, "net profit");
    assert_close(org_ledger(&mut world, ORG_HOST).cash_balance, 10_000.0 + host_tax, 1.0e-9, "host tax");
    assert_close(org_ledger(&mut world, ORG_DOMICILE).cash_balance, 10_000.0 + repat_tax, 1.0e-9, "repat tax");
    assert_close(org_ledger(&mut world, ORG_CORP).cash_balance, 10_000.0 + 0.50 * net_profit, 1.0e-9, "corp 50%");
    assert_close(org_ledger(&mut world, ORG_RIVAL).cash_balance, 10_000.0 + 0.30 * net_profit, 1.0e-9, "rival 30%");
    assert_close(agent_cash(&mut world, AGENT_1), 500.0 + 0.20 * net_profit, 1.0e-9, "agent 20%");
}

#[test]
fn trade_tariff_and_pro_rata_freight_settlement_without_double_counting() {
    let mut world = World::new();
    let ore_t2 = cid(ResourceCategory::Ore, CommodityTier::T2);
    world.insert_resource(MacroSolverConfig { base_tariff_rate: 0.05, ..MacroSolverConfig::default() });

    spawn_org(&mut world, ORG_HOST, OrganisationKind::NationState, None, 50_000.0, 0.0, 0.0, 0.0, 0.5, 0.0);
    spawn_org(&mut world, ORG_DOMICILE, OrganisationKind::NationState, None, 50_000.0, 0.0, 0.0, 0.0, 0.5, 0.0);
    spawn_org(&mut world, ORG_FLEET, OrganisationKind::Megacorp, None, 10_000.0, 0.0, 0.0, 0.0, 0.2, 0.0);
    spawn_agent(&mut world, AGENT_2, 0, 1_000.0);

    spawn_node(&mut world, 0, SurfaceDomain::Lithic, Some(ORG_HOST), 0, [0.1, 0.7, 0.2], grid_with_spots(&[(ore_t2, 500.0, 100.0)]), [0.0; 5]);
    spawn_node(&mut world, 1, SurfaceDomain::Lithic, Some(ORG_DOMICILE), 0, [0.1, 0.7, 0.2], grid_with_spots(&[(ore_t2, 50.0, 180.0)]), [0.0; 5]);
    world.spawn(ScalarFleetPool {
        id: FleetPoolId(7), kind: ClassCFleetKind::MerchantFleetPool, owner_org_id: ORG_FLEET,
        body_id: EARTH_ID, medium_component_id: 1, capacity_kt_km_day: 500_000.0,
        locked_by_stalled_kt_km_day: 0.0,
        equity_shares: smallvec![(ActorId::Organisation(ORG_FLEET), 0.75), (ActorId::Agent(AGENT_2), 0.25)],
    });

    let mut graph = SurfaceLogisticsGraph::default();
    let mut in_transit = VecDeque::new();
    in_transit.push_back((3, CargoBatch {
        commodity: ore_t2, mass_kt: 50.0, origin_node: node_id(0), owner_org: ORG_HOST,
        fleet_pool_id: Some(FleetPoolId(7)), locked_fleet_kt_km_day: 1000.0,
    }));
    graph.insert_corridor(TransportCorridor {
        id: CorridorId(1), mode: TransportMode::Maritime, origin: node_id(0), destination: node_id(1),
        path: vec![node_id(0), node_id(1)], distance_km: 2_000.0, capacity_kt_day: 500.0,
        conductance_k: 1.0, delay_days: 3, transit_orgs: smallvec![ORG_HOST, ORG_DOMICILE],
        chokepoints_crossed: SmallVec::new(), in_transit,
    });
    world.insert_resource(graph);

    let day0 = step_daily_macro(&mut world).expect("day 0");
    assert_close(day0.total_trade_value, 9_000.0, 1.0e-9, "Q * P_B trade value");
    assert_close(day0.total_tariffs_collected, 250.0, 1.0e-9, "Q * P_A * tau tariff");
    assert_close(day0.total_freight_paid, 2_500.0, 1.0e-9, "Q * freight");
    assert_close(org_ledger(&mut world, ORG_HOST).cash_balance, 55_000.0, 1.0e-9, "seller cash");
    assert_close(org_ledger(&mut world, ORG_DOMICILE).cash_balance, 41_250.0, 1.0e-9, "buyer + tariff");
    assert_close(org_ledger(&mut world, ORG_FLEET).cash_balance, 11_875.0, 1.0e-9, "fleet org 75%");
    assert_close(agent_cash(&mut world, AGENT_2), 1_625.0, 1.0e-9, "fleet agent 25%");

    let day1 = step_daily_macro(&mut world).expect("day 1");
    assert_close(day1.total_trade_value, 0.0, 1.0e-12, "no double settlement on day 1");
}

#[test]
fn endogenous_credit_risk_spread_guardrails_and_utilization_floors() {
    let mut world = World::new();
    let (food_t1, goods_t1, aid_t1, fuel_t1) = (
        cid(ResourceCategory::Food, CommodityTier::T1),
        cid(ResourceCategory::Goods, CommodityTier::T1),
        cid(ResourceCategory::Aid, CommodityTier::T1),
        cid(ResourceCategory::Fuel, CommodityTier::T1),
    );
    let mut presets = HashMap::new();
    presets.insert(AssetPresetId(101), MacroPresetSpec {
        preset_id: AssetPresetId(101), archetype: ClassAArchetype::PowerPlant,
        output: AssetOutput::PowerGw, output_rate: 0.1, inputs: SmallVec::new(),
        daily_wage_bill_per_unit: 400.0, daily_maintenance_per_unit: 200.0, book_value_per_unit: 20_000.0,
    });
    presets.insert(AssetPresetId(810), MacroPresetSpec {
        preset_id: AssetPresetId(810), archetype: ClassAArchetype::Manufacturer,
        output: AssetOutput::Stockpile(goods_t1), output_rate: 0.1, inputs: SmallVec::new(),
        daily_wage_bill_per_unit: 500.0, daily_maintenance_per_unit: 300.0, book_value_per_unit: 10_000.0,
    });
    world.insert_resource(MacroSolverConfig { presets, ..MacroSolverConfig::default() });

    spawn_org(&mut world, ORG_CORP, OrganisationKind::Megacorp, None, 50.0, 0.0, 0.0, 0.0, 0.30, 0.0);
    spawn_org(&mut world, ORG_RIVAL, OrganisationKind::Megacorp, None, 100_000.0, 2_000.0, 10_000.0, 0.0, 0.30, 0.0);
    let grid = grid_with_spots(&[
        (food_t1, 100.0, 85.0 * 1.5), (goods_t1, 100.0, 260.0 * 1.5),
        (aid_t1, 100.0, 210.0 * 1.5), (fuel_t1, 100.0, 35.0 * 1.5),
    ]);
    spawn_node(&mut world, 0, SurfaceDomain::Lithic, None, 100_000, [0.10, 0.70, 0.20], grid, [100.0; 5]);
    spawn_stack(&mut world, 1, 0, ClassAArchetype::PowerPlant, 101, ORG_CORP, 1, 0.80, SmallVec::new());
    spawn_stack(&mut world, 2, 0, ClassAArchetype::Manufacturer, 810, ORG_CORP, 1, 0.80, SmallVec::new());

    let day0 = step_daily_macro(&mut world).expect("day 0");
    assert_close(day0.cpi, 1.50, 1.0e-9, "cpi = 1.50");
    assert_close(day0.global_base_rate, 0.20, 1.0e-12, "taylor rate clamp");
    assert_close(day0.wage_index, 1.0 + (0.035 / 30.0) * 0.50, 1.0e-12, "damped wage_index");
    assert_close(day0.unemployment_rate, 0.125, 1.0e-4, "cohort unemployment");

    let corp_l0 = org_ledger(&mut world, ORG_CORP);
    assert_close(corp_l0.credit_limit, 18_000.0, 1.0e-9, "collateral credit limit");
    assert!(corp_l0.debt_balance > 0.0, "deficit triggers endogenous borrowing");
    assert_close(corp_l0.cash_balance, 0.0, 1.0e-9, "borrowing covers deficit");

    let rival_l0 = org_ledger(&mut world, ORG_RIVAL);
    let spread = 0.01 + 0.12 * (2_000.0_f64 / 10_000.0).powi(2);
    let interest = 2_000.0 * (0.20 + spread) / 365.0;
    assert_close(rival_l0.debt_balance, 0.0, 1.0e-9, "excess cash repays debt");
    assert_close(rival_l0.cash_balance, 100_000.0 - interest - 2_000.0, 1.0e-9, "risk-spread interest + repayment");

    for _ in 0..600 {
        step_daily_macro(&mut world).expect("day");
    }
    assert!(stack_util(&mut world, AssetStackId(1)) >= 0.75 - 1.0e-6, "essential safety floor >= 0.75");
    assert!((stack_util(&mut world, AssetStackId(2)) - 0.30).abs() <= 1.0e-4, "non-essential floors at 0.30");
}

fn build_determinism_world(reverse_order: bool) -> World {
    let mut world = World::new();
    let (food_t1, goods_t1, aid_t1, fuel_t1) = (
        cid(ResourceCategory::Food, CommodityTier::T1),
        cid(ResourceCategory::Goods, CommodityTier::T1),
        cid(ResourceCategory::Aid, CommodityTier::T1),
        cid(ResourceCategory::Fuel, CommodityTier::T1),
    );
    let mut presets = HashMap::new();
    presets.insert(AssetPresetId(709), MacroPresetSpec {
        preset_id: AssetPresetId(709), archetype: ClassAArchetype::Processor,
        output: AssetOutput::Stockpile(food_t1), output_rate: 8.0,
        inputs: smallvec![EconomyRecipeInput { commodity: fuel_t1, rate_kt_day: 0.5 }],
        daily_wage_bill_per_unit: 180.0, daily_maintenance_per_unit: 40.0, book_value_per_unit: 6_000.0,
    });
    world.insert_resource(MacroSolverConfig { stage: TrialStage::Trial1a, presets, ..MacroSolverConfig::default() });

    let orgs = [
        (ORG_HOST, OrganisationKind::NationState, None, 25_000.0, 0.0, 0.25),
        (ORG_CORP, OrganisationKind::Megacorp, Some(ORG_HOST), 5_000.0, 0.70, 0.0),
    ];
    let nodes = [
        (0u32, SurfaceDomain::Lithic, Some(ORG_HOST), 200_000u64),
        (1u32, SurfaceDomain::Lithic, Some(ORG_HOST), 150_000u64),
        (2u32, SurfaceDomain::Hydrospheric, None, 0u64),
    ];
    let stacks = [(1u32, 0u32, ORG_CORP), (2u32, 1u32, ORG_HOST)];
    let spots = [(food_t1, 120.5, 92.0), (goods_t1, 80.25, 250.0), (aid_t1, 40.0, 215.0), (fuel_t1, 300.0, 38.0)];

    if reverse_order {
        for &(id, k, h, c, rs, wf) in orgs.iter().rev() { spawn_org(&mut world, id, k, h, c, 100.0, 5_000.0, rs, 0.4, wf); }
        for &(i, s, o, p) in nodes.iter().rev() { spawn_node(&mut world, i, s, o, p, [0.06, 0.64, 0.30], grid_with_spots(&spots), [50.0; 5]); }
        for &(sid, ni, o) in stacks.iter().rev() { spawn_stack(&mut world, sid, ni, ClassAArchetype::Processor, 709, o, 2, 1.0, SmallVec::new()); }
    } else {
        for &(id, k, h, c, rs, wf) in &orgs { spawn_org(&mut world, id, k, h, c, 100.0, 5_000.0, rs, 0.4, wf); }
        for &(i, s, o, p) in &nodes { spawn_node(&mut world, i, s, o, p, [0.06, 0.64, 0.30], grid_with_spots(&spots), [50.0; 5]); }
        for &(sid, ni, o) in &stacks { spawn_stack(&mut world, sid, ni, ClassAArchetype::Processor, 709, o, 2, 1.0, SmallVec::new()); }
    }
    world
}

#[test]
fn conservation_asymmetry_zero_stockpile_mutation_and_spawn_order_determinism() {
    let mut w_fwd = build_determinism_world(false);
    let mut w_rev = build_determinism_world(true);
    let before_stocks = snapshot_stocks(&mut w_fwd);

    let (mut last_fwd, mut last_rev) = (MacroStepSummary::default(), MacroStepSummary::default());
    for _ in 0..30 {
        last_fwd = step_daily_macro(&mut w_fwd).expect("fwd");
        last_rev = step_daily_macro(&mut w_rev).expect("rev");
    }

    assert_eq!(before_stocks, snapshot_stocks(&mut w_fwd), "physical stockpiles MUST NEVER mutate");
    assert_eq!(last_fwd.active_nodes, 2, "empty ocean node must be skipped");
    assert_eq!(last_fwd, last_rev, "MacroStepSummary must be spawn-order invariant");
    assert_eq!(compute_world_state_hash(&mut w_fwd), compute_world_state_hash(&mut w_rev), "bit-exact determinism");
    assert_eq!(w_fwd.get_resource::<MacroStepSummary>(), Some(&last_fwd));
}

#[test]
fn household_wages_progressive_tax_welfare_transfers_and_basket_consumption() {
    let mut world = World::new();
    let (food_t1, goods_t1, aid_t1, fuel_t1) = (
        cid(ResourceCategory::Food, CommodityTier::T1),
        cid(ResourceCategory::Goods, CommodityTier::T1),
        cid(ResourceCategory::Aid, CommodityTier::T1),
        cid(ResourceCategory::Fuel, CommodityTier::T1),
    );
    let mut presets = HashMap::new();
    presets.insert(AssetPresetId(810), MacroPresetSpec {
        preset_id: AssetPresetId(810), archetype: ClassAArchetype::Manufacturer,
        output: AssetOutput::Stockpile(goods_t1), output_rate: 10.0, inputs: SmallVec::new(),
        daily_wage_bill_per_unit: 1_000.0, daily_maintenance_per_unit: 50.0, book_value_per_unit: 4_000.0,
    });
    world.insert_resource(MacroSolverConfig { presets, ..MacroSolverConfig::default() });

    spawn_org(&mut world, ORG_HOST, OrganisationKind::NationState, None, 50_000.0, 0.0, 0.0, 0.0, 0.5, 0.40);
    let grid = grid_with_spots(&[(food_t1, 100.0, 85.0), (goods_t1, 100.0, 260.0), (aid_t1, 100.0, 210.0), (fuel_t1, 100.0, 35.0)]);
    spawn_node(&mut world, 0, SurfaceDomain::Lithic, Some(ORG_HOST), 1_000_000, [0.05, 0.75, 0.20], grid, [10.0; 5]);
    spawn_stack(&mut world, 1, 0, ClassAArchetype::Manufacturer, 810, ORG_HOST, 1, 1.0, SmallVec::new());

    let summary = step_daily_macro(&mut world).expect("step");
    assert!(summary.total_global_grp > 0.0, "smooth local_grp should become positive");

    let econ = world.query::<&NodeEconomy>().iter(&world).next().expect("node econ");
    for (b, &cash) in econ.household_cash.by_wealth_bucket.iter().enumerate() {
        assert!(cash.is_finite() && cash >= 0.0, "bucket {b} cash invalid: {cash}");
    }
    let total_hh_cash: f64 = econ.household_cash.by_wealth_bucket.iter().sum();
    assert!(total_hh_cash > 50.0, "wages + welfare should grow household cash pool, got {total_hh_cash}");
    let host_ledger = org_ledger(&mut world, ORG_HOST);
    assert!(
        host_ledger.credit_limit > 0.60 * 4_000.0,
        "NationState credit_limit ({}) must include annualized tax base above pure asset collateral",
        host_ledger.credit_limit
    );
}

#[test]
fn distress_risk_spread_is_clamped_and_credit_limit_damps_without_cliff() {
    let mut world = World::new();
    let goods_t1 = cid(ResourceCategory::Goods, CommodityTier::T1);
    let mut presets = HashMap::new();
    presets.insert(AssetPresetId(810), MacroPresetSpec {
        preset_id: AssetPresetId(810), archetype: ClassAArchetype::Manufacturer,
        output: AssetOutput::Stockpile(goods_t1), output_rate: 1.0, inputs: SmallVec::new(),
        daily_wage_bill_per_unit: 0.0, daily_maintenance_per_unit: 0.0, book_value_per_unit: 1_000.0,
    });
    world.insert_resource(MacroSolverConfig {
        presets,
        host_corp_tax_rate: 0.0,
        domicile_repatriation_tax_rate: 0.0,
        ..MacroSolverConfig::default()
    });

    // Simulate legacy over-leveraged org: debt >> new collateralized credit limit.
    let initial_cash = 10_000.0;
    let initial_debt = 1_000_000.0;
    let initial_limit = 500_000.0;
    spawn_org(
        &mut world, ORG_CORP, OrganisationKind::Megacorp, None,
        initial_cash, initial_debt, initial_limit, 0.0, 0.30, 0.0,
    );
    spawn_node(&mut world, 0, SurfaceDomain::Lithic, None, 0, [0.1, 0.7, 0.2], grid_with_spots(&[(goods_t1, 100.0, 260.0)]), [0.0; 5]);
    spawn_stack(&mut world, 1, 0, ClassAArchetype::Manufacturer, 810, ORG_CORP, 1, 1.0, SmallVec::new());

    let summary = step_daily_macro(&mut world).expect("day 0");
    let ledger = org_ledger(&mut world, ORG_CORP);

    // credit_limit damps 5% toward computed 600.0 rather than collapsing in one day.
    let expected_limit = initial_limit + 0.05 * (600.0 - initial_limit);
    assert_close(ledger.credit_limit, expected_limit, 1.0e-6, "damped credit_limit");

    // Interest charge cannot exceed debt * (r_base + 0.35) / 365.0.
    let max_daily_interest = initial_debt * (summary.global_base_rate + 0.35) / 365.0;
    let net_cash_drop = (initial_cash + 260.0) - ledger.cash_balance;
    assert!(
        net_cash_drop <= max_daily_interest + 1.0e-6,
        "distress interest {net_cash_drop} exceeded clamped bound {max_daily_interest}"
    );
    assert!(net_cash_drop > 0.0, "distress interest should remain positive");
}
