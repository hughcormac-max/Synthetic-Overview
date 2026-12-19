use std::collections::HashMap;

use bevy_ecs::prelude::World;
use glam::Vec3;
use sim_core::{
    ActorId, ActorLedger, AdminStatus, Agent, AgentCoords, AgentId, AssetPresetId, AssetStack,
    AssetStackId, AssetStackKey, AstroNodeId, ClassAArchetype, ClassCFleetKind, CohortAxis,
    CohortGrid, CommsLayer, ConstructionQueue, DivergenceStatus, FleetPoolId, GovernanceProposal,
    GovernanceProposalKind, GovernanceSeat, GovernanceSolverConfig, GovernanceStructure,
    HouseholdCashPools, IdeologyVector, NodeEconomy, NodeInfrastructure, NodeSociety, NodeSpatial,
    OperatingPermit, OperatingPermitTable, Organisation, OrganisationId, OrganisationKind,
    PriorityWeights, ScalarFleetPool, SeatDomain, SelectorSource, StockpileGrid,
    SubOrgDivergenceRecord, SubOrgDivergenceState, SurfaceNodeId, Temperament,
    compute_effective_stance, compute_world_state_hash, dot_stance, evaluate_coalition_vote,
    step_daily_governance, update_suborg_divergence,
};
use smallvec::{SmallVec, smallvec};

const BODY: AstroNodeId = AstroNodeId(3);

fn node_id(idx: u32) -> SurfaceNodeId {
    SurfaceNodeId {
        body_id: BODY,
        node_index: idx,
    }
}

fn make_agent(id: u32, ideology: [f32; 6], temperament: Temperament, cash: f64) -> Agent {
    Agent {
        id: AgentId(id),
        name: format!("Agent-{id}"),
        home_node: node_id(0),
        coords: AgentCoords {
            emp_status: 1,
            sector: 4,
            qual: 4,
            edu: 3,
            wealth: 3,
            attitude: 3,
            health: 3,
            age: 2,
            legal: 4,
            integration: 2,
        },
        ideology: IdeologyVector(ideology),
        temperament,
        ledger: ActorLedger {
            cash_balance: cash,
            debt_balance: 0.0,
            credit_limit: cash * 0.5,
        },
    }
}

fn make_org(
    id: u32,
    kind: OrganisationKind,
    seats: SmallVec<[GovernanceSeat; 6]>,
    cash: f64,
) -> Organisation {
    Organisation {
        id: OrganisationId(id),
        iso_code: None,
        name: format!("Org-{id}"),
        kind,
        parent_org_id: None,
        home_nation_id: Some(OrganisationId(0)),
        ledger: ActorLedger {
            cash_balance: cash,
            debt_balance: 0.0,
            credit_limit: cash * 2.0,
        },
        equity_shares: SmallVec::new(),
        priorities: PriorityWeights::default(),
        governance: GovernanceStructure {
            seats,
            proposer_seat_index: 0,
        },
        rent_seeking: 0.0,
        utilization_floor: 0.50,
        target_buffer_ratio: 0.45,
    }
}

fn make_populated_cohort(pop: u64) -> Box<CohortGrid> {
    let marginals: [&[f64]; 10] = [
        &[0.05, 0.70, 0.25],
        &[0.10, 0.10, 0.20, 0.15, 0.15, 0.15, 0.10, 0.05],
        &[0.20, 0.30, 0.25, 0.15, 0.10],
        &[0.15, 0.25, 0.30, 0.20, 0.10],
        &[0.25, 0.30, 0.25, 0.15, 0.05],
        &[0.10, 0.20, 0.40, 0.20, 0.10],
        &[0.10, 0.20, 0.40, 0.20, 0.10],
        &[0.20, 0.25, 0.25, 0.20, 0.10],
        &[0.05, 0.10, 0.15, 0.30, 0.40],
        &[0.10, 0.20, 0.70],
    ];
    CohortGrid::seed_from_marginals_product(pop, &marginals).expect("valid cohort")
}

fn spawn_surface_node(
    world: &mut World,
    idx: u32,
    sovereign: Option<OrganisationId>,
    pop: u64,
    power_gen_gw: f32,
    power_load_gw: f32,
) {
    world.spawn((
        NodeSpatial {
            id: node_id(idx),
            unit_pos: Vec3::X,
            lat_deg: 0.0,
            lon_deg: 0.0,
            area_km2: 1000.0,
            neighbors: SmallVec::new(),
        },
        NodeInfrastructure {
            power_gen_gw,
            power_load_gw,
            compute_cap: 100.0,
            compute_load: 40.0,
            ..Default::default()
        },
        NodeEconomy {
            stockpiles: Box::new(StockpileGrid::default()),
            assets: Vec::new(),
            local_logistics_throughput: 100.0,
            local_grp: 1.0e9,
            life_support_fulfillment: 1.0,
            consumer_fulfillment: 1.0,
            household_cash: HouseholdCashPools::default(),
        },
        NodeSociety {
            sovereign_org_id: sovereign,
            admin_status: AdminStatus::Core,
            primary_culture: None,
            culture_origins: SmallVec::new(),
            cohort: make_populated_cohort(pop),
            local_inequality: 0.30,
            local_cohesion: 0.70,
            local_unrest: 0.10,
            political_clout: 1.0,
        },
    ));
}

#[test]
fn four_driver_stance_blending_and_zero_norm_safety() {
    let agent = make_agent(
        1,
        [0.8, -0.2, 0.0, 0.4, -0.1, -0.5],
        Temperament {
            conviction: 0.5,
            self_interest: 0.3,
            pragmatism: 0.2,
        },
        1.0e6,
    );
    let seat = GovernanceSeat {
        domain: SeatDomain::Executive,
        power_weight: 1.0,
        occupant: Some(AgentId(1)),
        selector_source: SelectorSource::EquityMandate,
    };
    let portfolio = [0.6, 0.0, -0.3, 0.2, 0.0, -0.4];
    let selector = [0.9, 0.1, -0.4, 0.3, -0.2, -0.6];
    let external = [0.1, 0.2, 0.0, -0.1, 0.0, 0.05];

    let actual = compute_effective_stance(&agent, &seat, portfolio, selector, external);
    let expected_raw: [f64; 6] = std::array::from_fn(|i| {
        0.5 * f64::from(agent.ideology.0[i])
            + 0.3 * f64::from(portfolio[i])
            + 0.2 * f64::from(selector[i])
            + f64::from(external[i])
    });
    let norm = expected_raw.iter().map(|v| v * v).sum::<f64>().sqrt();
    for i in 0..6 {
        let exp = (expected_raw[i] / norm) as f32;
        assert!((actual[i] - exp).abs() < 1.0e-6, "axis {i} mismatch");
    }
    let unit_norm: f32 = actual.iter().map(|x| x * x).sum::<f32>().sqrt();
    assert!((unit_norm - 1.0).abs() < 1.0e-5);

    let zero_agent = make_agent(2, [0.0; 6], Temperament::default(), 0.0);
    let zero_stance = compute_effective_stance(&zero_agent, &seat, [0.0; 6], [0.0; 6], [0.0; 6]);
    assert!(zero_stance.iter().all(|&x| x.to_bits() == 0.0_f32.to_bits()));
}

#[test]
fn coalition_majority_gate_rejects_exact_ties_and_accepts_strict_majority() {
    let seats_tie = smallvec![
        GovernanceSeat {
            domain: SeatDomain::Executive,
            power_weight: 0.30,
            occupant: Some(AgentId(0)),
            selector_source: SelectorSource::CohortMandate,
        },
        GovernanceSeat {
            domain: SeatDomain::TreasuryFinance,
            power_weight: 0.20,
            occupant: Some(AgentId(1)),
            selector_source: SelectorSource::EquityMandate,
        },
        GovernanceSeat {
            domain: SeatDomain::LegislatureBoard,
            power_weight: 0.50,
            occupant: Some(AgentId(2)),
            selector_source: SelectorSource::CohortMandate,
        },
    ];
    let org = make_org(0, OrganisationKind::NationState, seats_tie, 1.0e8);
    let proposal = GovernanceProposal {
        org_id: OrganisationId(0),
        kind: GovernanceProposalKind::PolicyShift,
        stance_vector: [1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    };

    // 0.30 + 0.20 = 0.50 exact tie MUST fail.
    let stances_tie = [
        [1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        [0.5, 0.0, 0.0, 0.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    ];
    let outcome_tie = evaluate_coalition_vote(&org, &stances_tie, &proposal);
    assert!((outcome_tie.approval_weight - 0.50).abs() < 1.0e-6);
    assert!(!outcome_tie.passed, "exact 0.50 tie must fail");

    // Orthogonal seat (dot == 0.0) must not push a tie over 0.50.
    let stances_ortho = [
        [1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        [0.5, 0.0, 0.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0, 0.0, 0.0],
    ];
    let outcome_ortho = evaluate_coalition_vote(&org, &stances_ortho, &proposal);
    assert!(!outcome_ortho.passed, "orthogonal seat must not approve");

    // Strict majority (> 0.50) passes.
    let mut org_pass = org;
    org_pass.governance.seats[0].power_weight = 0.31;
    org_pass.governance.seats[2].power_weight = 0.49;
    let outcome_pass = evaluate_coalition_vote(&org_pass, &stances_tie, &proposal);
    assert!(outcome_pass.approval_weight > 0.50);
    assert!(outcome_pass.passed);
}

#[test]
fn suborg_schmitt_trigger_90d_hysteresis_and_sticky_autonomous() {
    let cfg = GovernanceSolverConfig::default();
    let mut rec = SubOrgDivergenceRecord::default();

    // Below 0.65 stays Loyal.
    update_suborg_divergence(&mut rec, 0.64, 5, &cfg);
    assert_eq!(rec.status, DivergenceStatus::Loyal);

    // Enters Frictional at >= 0.65 with 90-day lock.
    update_suborg_divergence(&mut rec, 0.65, 10, &cfg);
    assert_eq!(rec.status, DivergenceStatus::Frictional);
    assert_eq!(rec.locked_until_day, 100);

    // Even with very low score before lock expires, stays Frictional.
    update_suborg_divergence(&mut rec, 0.05, 50, &cfg);
    assert_eq!(rec.status, DivergenceStatus::Frictional);
    update_suborg_divergence(&mut rec, 0.05, 99, &cfg);
    assert_eq!(rec.status, DivergenceStatus::Frictional);

    // At day 100 with score > 0.35, stays Frictional.
    update_suborg_divergence(&mut rec, 0.36, 100, &cfg);
    assert_eq!(rec.status, DivergenceStatus::Frictional);

    // At day 100 with score <= 0.35, returns to Loyal.
    update_suborg_divergence(&mut rec, 0.35, 100, &cfg);
    assert_eq!(rec.status, DivergenceStatus::Loyal);
    assert_eq!(rec.locked_until_day, 0);

    // Autonomous is permanently sticky regardless of score or day.
    rec.status = DivergenceStatus::Autonomous;
    update_suborg_divergence(&mut rec, 0.0, 500, &cfg);
    assert_eq!(rec.status, DivergenceStatus::Autonomous);
}

#[test]
fn interlocking_directorate_agent_takes_distinct_seat_stances() {
    let shared_agent = make_agent(
        7,
        [0.05, 0.0, 0.0, 0.1, 0.0, 0.0],
        Temperament {
            conviction: 0.25,
            self_interest: 0.25,
            pragmatism: 0.50,
        },
        2.0e7,
    );
    let mut corp = make_org(
        1,
        OrganisationKind::Megacorp,
        smallvec![GovernanceSeat {
            domain: SeatDomain::Executive,
            power_weight: 1.0,
            occupant: Some(AgentId(7)),
            selector_source: SelectorSource::EquityMandate,
        }],
        5.0e8,
    );
    corp.equity_shares = smallvec![(ActorId::Agent(AgentId(7)), 0.35)];

    let nation = make_org(
        0,
        OrganisationKind::NationState,
        smallvec![GovernanceSeat {
            domain: SeatDomain::CivicMedia,
            power_weight: 1.0,
            occupant: Some(AgentId(7)),
            selector_source: SelectorSource::CohortMandate,
        }],
        5.0e8,
    );

    let mut world = World::new();
    world.spawn(shared_agent);
    let e_nation = world.spawn(nation).id();
    let e_corp = world.spawn(corp).id();
    spawn_surface_node(&mut world, 0, Some(OrganisationId(0)), 500_000, 10.0, 5.0);
    world.insert_resource(GovernanceSolverConfig {
        current_day: 1,
        ..Default::default()
    });

    step_daily_governance(&mut world).expect("governance step");

    let n_org = world.get::<Organisation>(e_nation).expect("nation");
    let c_org = world.get::<Organisation>(e_corp).expect("corp");
    assert!(
        c_org.rent_seeking > n_org.rent_seeking + 0.20,
        "interlocking agent must diverge across EquityMandate ({}) vs CohortMandate ({})",
        c_org.rent_seeking,
        n_org.rent_seeking
    );
    assert!(c_org.target_buffer_ratio < n_org.target_buffer_ratio);
    assert!(c_org.priorities.validate_normalized().is_ok());
    assert!(n_org.priorities.validate_normalized().is_ok());
}

fn run_emergent_pair(swap_kinds: bool) -> (Organisation, Organisation, f64, f64, f64, f64) {
    let mut world = World::new();
    world.spawn(make_agent(10, [0.72, 0.05, -0.40, 0.30, -0.15, -0.45], Temperament::default(), 8.0e7));
    world.spawn(make_agent(11, [0.65, -0.05, -0.35, 0.25, -0.10, -0.40], Temperament::default(), 6.0e7));
    world.spawn(make_agent(20, [-0.45, -0.35, 0.15, 0.05, -0.10, 0.60], Temperament::default(), 2.0e6));
    world.spawn(make_agent(21, [-0.40, -0.25, 0.20, 0.10, -0.05, 0.55], Temperament::default(), 2.0e6));

    let kind_a = if swap_kinds { OrganisationKind::NationState } else { OrganisationKind::Megacorp };
    let kind_b = if swap_kinds { OrganisationKind::Megacorp } else { OrganisationKind::NationState };

    let mut org_a = make_org(
        1,
        kind_a,
        smallvec![
            GovernanceSeat { domain: SeatDomain::Executive, power_weight: 0.60, occupant: Some(AgentId(10)), selector_source: SelectorSource::EquityMandate },
            GovernanceSeat { domain: SeatDomain::TreasuryFinance, power_weight: 0.40, occupant: Some(AgentId(11)), selector_source: SelectorSource::EquityMandate },
        ],
        2.0e11,
    );
    org_a.equity_shares = smallvec![
        (ActorId::Agent(AgentId(10)), 0.30),
        (ActorId::Agent(AgentId(11)), 0.20),
    ];

    let org_b = make_org(
        0,
        kind_b,
        smallvec![
            GovernanceSeat { domain: SeatDomain::Executive, power_weight: 0.55, occupant: Some(AgentId(20)), selector_source: SelectorSource::CohortMandate },
            GovernanceSeat { domain: SeatDomain::LegislatureBoard, power_weight: 0.45, occupant: Some(AgentId(21)), selector_source: SelectorSource::CohortMandate },
        ],
        5.0e11,
    );

    let e_a = world.spawn(org_a).id();
    let e_b = world.spawn(org_b).id();
    spawn_surface_node(&mut world, 0, Some(OrganisationId(0)), 1_000_000, 12.0, 6.0);
    world.insert_resource(GovernanceSolverConfig { current_day: 1, ..Default::default() });

    let summary = step_daily_governance(&mut world).expect("governance step");
    (
        world.get::<Organisation>(e_a).expect("org_a").clone(),
        world.get::<Organisation>(e_b).expect("org_b").clone(),
        summary.mean_megacorp_rent_seeking,
        summary.mean_nation_rent_seeking,
        summary.mean_megacorp_buffer,
        summary.mean_nation_buffer,
    )
}

#[test]
fn emergent_megacorp_vs_nation_divergence_with_zero_hardcoded_faction_scripts() {
    let (mega, nation, corp_rent, state_rent, corp_buf, state_buf) = run_emergent_pair(false);
    assert!(mega.rent_seeking > 0.35, "megacorp rent_seeking={}", mega.rent_seeking);
    assert!(
        (0.18..=0.28).contains(&mega.target_buffer_ratio),
        "megacorp buffer={} outside 0.18..=0.28",
        mega.target_buffer_ratio
    );
    assert!(mega.utilization_floor < 0.35, "megacorp floor={}", mega.utilization_floor);

    assert!(nation.rent_seeking.abs() < 1.0e-7, "nation rent_seeking must be 0.0");
    assert!(
        (0.55..=0.75).contains(&nation.target_buffer_ratio),
        "nation buffer={} outside 0.55..=0.75",
        nation.target_buffer_ratio
    );
    assert!(nation.utilization_floor > 0.55, "nation floor={}", nation.utilization_floor);

    assert!(corp_rent > 0.35);
    assert!(state_rent.abs() < 1.0e-9);
    assert!(corp_buf < state_buf);
    assert!(mega.priorities.validate_normalized().is_ok());
    assert!(nation.priorities.validate_normalized().is_ok());

    // Prove zero hardcoded faction scripts: swapping org.kind produces bit-exact identical policies!
    let (swapped_a, swapped_b, _, _, _, _) = run_emergent_pair(true);
    assert_eq!(mega.rent_seeking.to_bits(), swapped_a.rent_seeking.to_bits());
    assert_eq!(mega.target_buffer_ratio.to_bits(), swapped_a.target_buffer_ratio.to_bits());
    assert_eq!(mega.utilization_floor.to_bits(), swapped_a.utilization_floor.to_bits());
    assert_eq!(mega.priorities, swapped_a.priorities);
    assert_eq!(nation.rent_seeking.to_bits(), swapped_b.rent_seeking.to_bits());
    assert_eq!(nation.target_buffer_ratio.to_bits(), swapped_b.target_buffer_ratio.to_bits());
    assert_eq!(nation.utilization_floor.to_bits(), swapped_b.utilization_floor.to_bits());
    assert_eq!(nation.priorities, swapped_b.priorities);
}

#[test]
fn operating_permit_blocking_and_surcharge_settlement() {
    let run_with_permit = |permit: OperatingPermit| -> (usize, f64, f64) {
        let mut world = World::new();
        world.spawn(make_agent(0, [-0.5, -0.3, 0.1, 0.0, -0.1, 0.6], Temperament::default(), 1.0e6));
        world.spawn(make_agent(1, [0.75, 0.0, -0.3, 0.3, -0.1, -0.5], Temperament::default(), 5.0e7));

        let host = make_org(
            0,
            OrganisationKind::NationState,
            smallvec![GovernanceSeat {
                domain: SeatDomain::Executive,
                power_weight: 1.0,
                occupant: Some(AgentId(0)),
                selector_source: SelectorSource::CohortMandate,
            }],
            0.0, // Zero cash so host itself queues nothing; isolates external surcharge delta.
        );
        let corp = make_org(
            1,
            OrganisationKind::Megacorp,
            smallvec![GovernanceSeat {
                domain: SeatDomain::Executive,
                power_weight: 1.0,
                occupant: Some(AgentId(1)),
                selector_source: SelectorSource::EquityMandate,
            }],
            1.0e7,
        );
        let e_host = world.spawn(host).id();
        let e_corp = world.spawn(corp).id();
        spawn_surface_node(&mut world, 0, Some(OrganisationId(0)), 500_000, 15.0, 5.0);

        let mut permits = OperatingPermitTable::default();
        permits
            .permits
            .insert((OrganisationId(0), OrganisationId(1)), permit);
        assert_eq!(permits.permit_for(OrganisationId(0), OrganisationId(1)), permit);
        world.insert_resource(permits);

        let mut presets = HashMap::new();
        presets.insert(ClassAArchetype::Manufacturer, (AssetPresetId(801), 10.0));
        world.insert_resource(GovernanceSolverConfig {
            current_day: 30,
            candidate_presets: presets,
            ..Default::default()
        });
        world.insert_resource(ConstructionQueue::default());

        step_daily_governance(&mut world).expect("step");
        let queued = world.resource::<ConstructionQueue>().items.len();
        let host_cash = world.get::<Organisation>(e_host).expect("host").ledger.cash_balance;
        let corp_spent = 1.0e7 - world.get::<Organisation>(e_corp).expect("corp").ledger.cash_balance;
        (queued, corp_spent, host_cash)
    };

    let (q_banned, spent_banned, host_banned) = run_with_permit(OperatingPermit::Banned);
    assert_eq!(q_banned, 0, "Banned permit must block external build");
    assert!(spent_banned.abs() < 1.0e-9);
    assert!(host_banned.abs() < 1.0e-9);

    let (q_open, spent_open, host_open) = run_with_permit(OperatingPermit::Open);
    assert_eq!(q_open, 1);
    assert!((spent_open - 10_000.0).abs() < 1.0e-6);
    assert!(host_open.abs() < 1.0e-9);

    let (q_taxed, spent_taxed, host_taxed) =
        run_with_permit(OperatingPermit::TaxedRestricted { surcharge_rate: 0.25 });
    assert_eq!(q_taxed, 1);
    assert!((spent_taxed - 12_500.0).abs() < 1.0e-6);
    assert!((host_taxed - 2_500.0).abs() < 1.0e-6);
}

#[test]
fn blocked_coalition_vote_prevents_discretionary_allocation() {
    let mut world = World::new();
    // Proposer is strongly market-oriented (0.40); opposing majority (0.60) is strongly state-welfare.
    world.spawn(make_agent(0, [1.0, 0.0, -0.5, 0.3, 0.0, -0.8], Temperament { conviction: 0.9, self_interest: 0.05, pragmatism: 0.05 }, 5.0e7));
    world.spawn(make_agent(1, [-1.0, 0.0, 0.5, -0.3, 0.0, 0.8], Temperament { conviction: 0.9, self_interest: 0.05, pragmatism: 0.05 }, 1.0e6));

    let divided_org = make_org(
        0,
        OrganisationKind::JointVenture,
        smallvec![
            GovernanceSeat { domain: SeatDomain::Executive, power_weight: 0.40, occupant: Some(AgentId(0)), selector_source: SelectorSource::EquityMandate },
            GovernanceSeat { domain: SeatDomain::LegislatureBoard, power_weight: 0.60, occupant: Some(AgentId(1)), selector_source: SelectorSource::CohortMandate },
        ],
        1.0e9,
    );
    world.spawn(divided_org);
    spawn_surface_node(&mut world, 0, Some(OrganisationId(0)), 500_000, 12.0, 5.0);

    let mut presets = HashMap::new();
    presets.insert(ClassAArchetype::Manufacturer, (AssetPresetId(801), 10.0));
    world.insert_resource(GovernanceSolverConfig {
        current_day: 30,
        candidate_presets: presets,
        ..Default::default()
    });
    world.insert_resource(ConstructionQueue::default());

    let summary = step_daily_governance(&mut world).expect("governance step");
    assert!(summary.proposals_evaluated >= 1);
    assert_eq!(summary.builds_queued, 0, "blocked coalition must not queue unauthorized build");
}

#[test]
fn tight_power_headroom_prioritizes_power_plant_and_routes_fleet_and_welfare() {
    let mut world = World::new();
    world.spawn(make_agent(0, [-0.5, -0.3, -0.2, 0.1, -0.1, 0.65], Temperament::default(), 1.0e6));
    let nation = make_org(
        0,
        OrganisationKind::NationState,
        smallvec![GovernanceSeat {
            domain: SeatDomain::Executive,
            power_weight: 1.0,
            occupant: Some(AgentId(0)),
            selector_source: SelectorSource::CohortMandate,
        }],
        1.0e9,
    );
    world.spawn(nation);
    // Tight power headroom: 10.5 / 10.0 = 1.05 < 1.15.
    spawn_surface_node(&mut world, 0, Some(OrganisationId(0)), 800_000, 10.5, 10.0);
    let e_fleet = world
        .spawn(ScalarFleetPool {
            id: FleetPoolId(0),
            kind: ClassCFleetKind::MerchantFleetPool,
            owner_org_id: OrganisationId(0),
            body_id: BODY,
            medium_component_id: 0,
            capacity_kt_km_day: 50_000.0,
            locked_by_stalled_kt_km_day: 10_000.0,
            equity_shares: smallvec![(ActorId::Organisation(OrganisationId(0)), 1.0)],
        })
        .id();

    let mut presets = HashMap::new();
    presets.insert(ClassAArchetype::PowerPlant, (AssetPresetId(101), 6.0));
    presets.insert(ClassAArchetype::Manufacturer, (AssetPresetId(801), 12.0));
    presets.insert(ClassAArchetype::Housing, (AssetPresetId(1301), 8.0));
    world.insert_resource(GovernanceSolverConfig {
        current_day: 30,
        candidate_presets: presets,
        ..Default::default()
    });
    world.insert_resource(ConstructionQueue::default());

    let summary = step_daily_governance(&mut world).expect("governance step");
    assert_eq!(summary.builds_queued, 1);
    let queue = world.resource::<ConstructionQueue>();
    assert_eq!(
        queue.items[0].archetype,
        ClassAArchetype::PowerPlant,
        "tight power headroom must prioritize PowerPlant"
    );
    assert_eq!(summary.fleet_upgrades, 1);
    assert!(
        world
            .get::<ScalarFleetPool>(e_fleet)
            .expect("fleet")
            .capacity_kt_km_day
            > 50_000.0
    );
    assert!(summary.welfare_credits_disbursed > 0.0);

    let mut q_econ = world.query::<(&NodeEconomy, &NodeSociety)>();
    let (econ, soc) = q_econ.iter(&world).next().expect("node");
    let disbursed_sum: f64 = econ.household_cash.by_wealth_bucket.iter().sum();
    assert!((disbursed_sum - summary.welfare_credits_disbursed).abs() < 1.0e-3);
    // Lower wealth buckets receive higher per-capita welfare share.
    let w_marg = soc.cohort.marginal(CohortAxis::Wealth);
    let low_pc = econ.household_cash.by_wealth_bucket[0] / (w_marg[0] as f64);
    let high_pc = econ.household_cash.by_wealth_bucket[4] / (w_marg[4] as f64);
    assert!(low_pc > high_pc);
}

#[test]
fn suborg_end_to_end_divergence_and_spawn_order_determinism() {
    let build_world = |reverse_spawn: bool| -> World {
        let mut world = World::new();
        let a_parent = make_agent(0, [-0.8, -0.5, 0.3, -0.2, -0.4, 0.8], Temperament::default(), 1.0e6);
        let a_child = make_agent(1, [0.9, 0.6, -0.7, 0.5, 0.6, -0.9], Temperament::default(), 9.0e7);

        let parent = make_org(
            0,
            OrganisationKind::NationState,
            smallvec![GovernanceSeat {
                domain: SeatDomain::Executive,
                power_weight: 1.0,
                occupant: Some(AgentId(0)),
                selector_source: SelectorSource::CohortMandate,
            }],
            5.0e8,
        );
        let mut child = make_org(
            1,
            OrganisationKind::SubOrg,
            smallvec![GovernanceSeat {
                domain: SeatDomain::OperationsIndustry,
                power_weight: 1.0,
                occupant: Some(AgentId(1)),
                selector_source: SelectorSource::EquityMandate,
            }],
            1.0e8,
        );
        child.parent_org_id = Some(OrganisationId(0));

        let stack = AssetStack {
            id: AssetStackId(0),
            key: AssetStackKey {
                node_id: node_id(0),
                archetype: ClassAArchetype::Manufacturer,
                preset_id: AssetPresetId(801),
                owner_org_id: OrganisationId(1),
                comms_layer: CommsLayer::PublicWeb,
            },
            count: 2,
            avg_condition_health: 1.0,
            utilization: 0.8,
            power_fulfillment: 1.0,
            compute_fulfillment: 1.0,
            stored_energy_gwh: 0.0,
            equipment_stock: 0.0,
            equity_shares: smallvec![(ActorId::Agent(AgentId(1)), 0.5)],
            is_network_gateway: false,
            has_civil_kyc_registry: false,
            has_kyc_banking: false,
        };

        if reverse_spawn {
            world.spawn(a_child);
            world.spawn(a_parent);
            world.spawn(child);
            world.spawn(parent);
            spawn_surface_node(&mut world, 1, Some(OrganisationId(0)), 300_000, 12.0, 5.0);
            spawn_surface_node(&mut world, 0, Some(OrganisationId(0)), 600_000, 12.0, 5.0);
        } else {
            world.spawn(a_parent);
            world.spawn(a_child);
            world.spawn(parent);
            world.spawn(child);
            spawn_surface_node(&mut world, 0, Some(OrganisationId(0)), 600_000, 12.0, 5.0);
            spawn_surface_node(&mut world, 1, Some(OrganisationId(0)), 300_000, 12.0, 5.0);
        }
        world.spawn(stack);

        let mut presets = HashMap::new();
        presets.insert(ClassAArchetype::Manufacturer, (AssetPresetId(801), 10.0));
        presets.insert(ClassAArchetype::PowerPlant, (AssetPresetId(101), 6.0));
        world.insert_resource(GovernanceSolverConfig {
            current_day: 0,
            candidate_presets: presets,
            ..Default::default()
        });
        world.insert_resource(ConstructionQueue::default());
        world
    };

    let mut w1 = build_world(false);
    let mut w2 = build_world(true);

    let mut last1 = None;
    let mut last2 = None;
    for _ in 0..35 {
        last1 = Some(step_daily_governance(&mut w1).expect("w1 step"));
        last2 = Some(step_daily_governance(&mut w2).expect("w2 step"));
    }

    assert_eq!(last1, last2);
    assert_eq!(compute_world_state_hash(&mut w1), compute_world_state_hash(&mut w2));

    let div = w1.resource::<SubOrgDivergenceState>();
    let rec = div.by_org.get(&OrganisationId(1)).expect("suborg record");
    assert_eq!(rec.status, DivergenceStatus::Frictional);
    assert_eq!(rec.locked_until_day, 90);
    assert_eq!(last1.expect("summary").frictional_suborgs, 1);

    // Ensure dot_stance helper is consistent.
    assert!((dot_stance([1.0, 0.0, 0.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0, 0.0, 0.0]) - 1.0).abs() < 1.0e-6);
}
