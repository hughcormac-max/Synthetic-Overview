//! Unit tests for Slice 3 society cache, `CohortGrid` breakdown formatting,
//! `OrgInspectorSnapshot` Nation-Org roll-ups, `PriorityWeights` ASCII bars, and `ORG`/`KeyO` panel.

use sim_core::{
    ActorLedger, AdminStatus, Agent, AgentCoords, AgentId, CohortGrid, EARTH_NODE_COUNT,
    GovernanceSeat, GovernanceStructure, HOURLY_TICK_SEC, HouseholdCashPools, IdeologyVector,
    MacroStepSummary, NationOrgRollups, NodeEconomy, NodeSociety, OrgMacroTelemetry, Organisation,
    OrganisationId, OrganisationKind, PriorityWeights, SeatDomain, SelectorSource, SurfaceDomain,
    SurfaceNodeId, Temperament,
};
use sim_data::{
    CountryProvenance, CountrySeedProfile, CountrySeedTable, DataProvenance, EARTH_ID,
    Earth32kSeedBundle, EarthSeed, EarthWorldNodeRecord, EarthWorldSeed, NO_SOVEREIGN_COUNTRY,
    RegimeArchetype,
};
use winit::keyboard::KeyCode;

use crate::app::ClientApp;
use crate::lenses::EarthNodeMeta;
use crate::picking::PickTarget;
use crate::scene::SceneState;
use crate::scene_inspect::inspect_target;
use crate::society_cache::{
    MacroSummarySnapshot, NodeCohortSnapshot, OrgInspectorSnapshot, SocietySolverResources,
    sync_earth_society_from_iter,
};
use crate::society_fmt::{
    format_ascii_bar, format_macro_summary_line, format_node_cohort_lines, format_org_header,
    format_org_ledger_lines, format_org_policy_line, format_priority_bar_lines,
    format_seat_header_line, format_seat_occupant_line,
};

fn make_cohort(
    total: u64,
    emp: [f64; 3],
    sector: [f64; 8],
    wealth: [f64; 5],
    edu: [f64; 5],
    health: [f64; 5],
    attitude: [f64; 5],
) -> Box<CohortGrid> {
    let qual = [0.2, 0.2, 0.2, 0.2, 0.2];
    let age = [0.2, 0.2, 0.2, 0.2, 0.2];
    let legal = [0.1, 0.1, 0.1, 0.2, 0.5];
    let integ = [0.1, 0.2, 0.7];
    let marginals: [&[f64]; 10] = [
        &emp, &sector, &qual, &edu, &wealth, &attitude, &health, &age, &legal, &integ,
    ];
    CohortGrid::seed_from_marginals_product(total, &marginals).expect("valid cohort seed")
}

fn make_society_node(org: Option<OrganisationId>, cohort: Box<CohortGrid>) -> NodeSociety {
    NodeSociety {
        sovereign_org_id: org,
        admin_status: AdminStatus::Core,
        primary_culture: None,
        culture_origins: std::iter::empty().collect(),
        cohort,
        local_inequality: 0.32,
        local_cohesion: 0.74,
        local_unrest: 0.11,
        political_clout: 0.5,
    }
}

fn make_economy(local_grp: f64) -> NodeEconomy {
    NodeEconomy {
        stockpiles: Box::default(),
        assets: Vec::new(),
        local_logistics_throughput: 10.0,
        local_grp,
        life_support_fulfillment: 1.0,
        consumer_fulfillment: 0.95,
        household_cash: HouseholdCashPools::default(),
    }
}

fn make_agent(id: u32, name: &str) -> Agent {
    Agent {
        id: AgentId(id),
        name: name.to_owned(),
        home_node: SurfaceNodeId {
            body_id: EARTH_ID,
            node_index: 0,
        },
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
        ideology: IdeologyVector([0.0; 6]),
        temperament: Temperament::default(),
        ledger: ActorLedger::default(),
    }
}

fn make_org(
    id: u32,
    iso: Option<[u8; 3]>,
    name: &str,
    kind: OrganisationKind,
    seats: Vec<GovernanceSeat>,
) -> Organisation {
    Organisation {
        id: OrganisationId(id),
        iso_code: iso,
        name: name.to_owned(),
        kind,
        parent_org_id: None,
        home_nation_id: Some(OrganisationId(id)),
        ledger: ActorLedger {
            cash_balance: 5.0e11,
            debt_balance: 1.2e11,
            credit_limit: 1.0e12,
        },
        equity_shares: std::iter::empty().collect(),
        priorities: PriorityWeights::default(),
        governance: GovernanceStructure {
            seats: seats.into_iter().collect(),
            proposer_seat_index: 0,
        },
        rent_seeking: 0.12,
        utilization_floor: 0.65,
        target_buffer_ratio: 0.45,
    }
}

#[test]
fn org_button_and_key_o_toggle_org_panel_and_cycle_across_org_kinds() {
    use crate::ui::UiWindowKind;
    use crate::ui::org_win::{OrgActiveSelection, OrgFilterTab, OrgSortKey, filter_and_sort_orgs};

    let mut app = ClientApp::new();
    assert!(!app.hud.is_window_open(UiWindowKind::Org));

    app.handle_key_code(KeyCode::KeyO);
    assert!(app.hud.is_window_open(UiWindowKind::Org));
    app.handle_key_code(KeyCode::KeyO);
    assert!(!app.hud.is_window_open(UiWindowKind::Org));

    app.hud.toggle_org_panel();
    assert!(app.hud.is_window_open(UiWindowKind::Org));

    let orgs_raw = [
        make_org(1, Some(*b"DEU"), "Germany", OrganisationKind::NationState, Vec::new()),
        make_org(10, None, "Orbital Heavy", OrganisationKind::Megacorp, Vec::new()),
        make_org(20, None, "Trans-Eurasia JV", OrganisationKind::JointVenture, Vec::new()),
        make_org(30, None, "Grid Division", OrganisationKind::SubOrg, Vec::new()),
    ];
    let mut node_cohorts = Vec::new();
    let mut org_snaps = Vec::new();
    let mut macro_snap = None;
    let mut agents_out = Vec::new();
    let mut gov_snap = None;
    sync_earth_society_from_iter(
        std::iter::empty(),
        orgs_raw.iter(),
        std::iter::empty(),
        SocietySolverResources::default(),
        &mut node_cohorts,
        &mut org_snaps,
        &mut macro_snap,
        &mut agents_out,
        &mut gov_snap,
    );
    assert_eq!(org_snaps.len(), 4);
    assert!(macro_snap.is_none());

    let all_filtered = filter_and_sort_orgs(&org_snaps, OrgFilterTab::All, OrgSortKey::Name, "");
    assert_eq!(all_filtered.len(), 4);
    assert_eq!(filter_and_sort_orgs(&org_snaps, OrgFilterTab::SubOrg, OrgSortKey::Name, "").len(), 1);
    assert_eq!(filter_and_sort_orgs(&org_snaps, OrgFilterTab::JointVenture, OrgSortKey::Name, "").len(), 1);

    let mut meta = vec![EarthNodeMeta::default(); 4];
    meta[2].sovereign_org_id = Some(OrganisationId(10));
    let mut scene = SceneState::new();
    scene.earth_telemetry.node_meta = meta;
    let node2 = Some(PickTarget::SurfaceNode(SurfaceNodeId {
        body_id: EARTH_ID,
        node_index: 2,
    }));
    app.hud.ui.sync_selection_links(node2, &scene);
    assert_eq!(app.hud.ui.org_win.active, Some(OrgActiveSelection::Org(OrganisationId(10))));
}

#[test]
fn priority_weights_ascii_bar_rendering_is_aligned_and_zero_latex() {
    assert_eq!(format_ascii_bar(0.0, 6), "[------]");
    assert_eq!(format_ascii_bar(0.5, 6), "[###---]");
    assert_eq!(format_ascii_bar(1.0, 6), "[######]");
    assert_eq!(format_ascii_bar(f32::NAN, 6), "[------]");

    let priorities = PriorityWeights {
        industry_expansion: 0.25,
        utilities_infra: 0.20,
        logistics_fleets: 0.15,
        social_welfare_civic: 0.10,
        science_compute: 0.10,
        military_security: 0.10,
        financial_reserves_ma: 0.05,
        diplomacy_subsidies: 0.05,
    };
    let lines = format_priority_bar_lines(priorities, 10);
    assert_eq!(lines.len(), 8);
    assert!(lines[0].contains("IND EXP ") && lines[0].contains("25%"));
    assert!(lines[1].contains("[##--------]") && lines[1].contains("20%"));
    for line in &lines {
        assert!(!line.contains('\x24') && !line.contains('\x5c'));
    }
}

#[test]
fn cohort_grid_node_formatting_emits_pop_unemp_sectors_wealth_indices_and_stability() {
    let snap = NodeCohortSnapshot {
        total_pop: 2_500_000,
        unemployment_rate: 0.085,
        sectors: [100_000, 50_000, 750_000, 625_000, 500_000, 250_000, 125_000, 100_000],
        wealth_buckets: [250_000, 500_000, 1_000_000, 500_000, 250_000],
        avg_edu: 0.62,
        avg_health: 0.78,
        avg_attitude: 0.54,
        local_unrest: 0.12,
        local_cohesion: 0.76,
        local_inequality: 0.29,
        local_grp: 8.5e10,
    };
    let lines = format_node_cohort_lines(&snap);
    assert!(lines.iter().any(|l| l.starts_with("COH  ") && l.contains("2.50M") && l.contains("8.5%")));
    assert!(lines.iter().any(|l| l == "SEC  IND:30% LOG:25% CIV:20%"));
    assert!(lines.iter().any(|l| l.starts_with("WLT  [###---]") && l.contains("10/20/40/20/10%")));
    assert!(lines.iter().any(|l| l.starts_with("IDX  ") && l.contains("EDU 62%") && l.contains("HLT 78%")));
    assert!(lines.iter().any(|l| l.starts_with("STB  ") && l.contains("UNR 12%") && l.contains("COH 76%")));
    assert!(lines.iter().any(|l| l.starts_with("GRP  ") && l.contains("85.00B Cr")));
    for line in &lines {
        assert!(!line.contains('\x24') && !line.contains('\x5c'));
    }

    let mut scene = SceneState::new();
    scene.earth_telemetry.node_cohorts.resize(4, NodeCohortSnapshot::default());
    scene.earth_telemetry.node_cohorts[0] = snap;
    let info = inspect_target(
        &scene,
        PickTarget::SurfaceNode(SurfaceNodeId {
            body_id: EARTH_ID,
            node_index: 0,
        }),
    )
    .expect("earth node telemetry");
    for prefix in ["COH  ", "SEC  ", "WLT  ", "IDX  ", "STB  "] {
        assert!(info.lines.iter().any(|l| l.starts_with(prefix)), "missing {prefix}");
    }
}

fn build_rollup_test_snapshots() -> (Vec<NodeCohortSnapshot>, Vec<OrgInspectorSnapshot>) {
    let c1 = make_cohort(
        1_000_000,
        [0.10, 0.70, 0.20],
        [0.10, 0.05, 0.35, 0.20, 0.10, 0.10, 0.05, 0.05],
        [0.20, 0.20, 0.20, 0.20, 0.20],
        [0.0, 0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 1.0, 0.0],
        [0.0, 1.0, 0.0, 0.0, 0.0],
    );
    let c2 = make_cohort(
        3_000_000,
        [0.04, 0.76, 0.20],
        [0.05, 0.05, 0.25, 0.30, 0.15, 0.10, 0.05, 0.05],
        [0.0, 0.25, 0.50, 0.25, 0.0],
        [0.0, 0.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0, 0.0],
    );
    let (soc1, soc2) = (
        make_society_node(Some(OrganisationId(0)), c1),
        make_society_node(Some(OrganisationId(0)), c2),
    );
    let (econ1, econ2) = (make_economy(1.2e10), make_economy(4.8e10));
    let agents = [make_agent(7, "Elena Vance")];
    let orgs_raw = [
        make_org(
            5,
            None,
            "Helios Logistics",
            OrganisationKind::Megacorp,
            vec![GovernanceSeat {
                domain: SeatDomain::OperationsIndustry,
                power_weight: 1.0,
                occupant: None,
                selector_source: SelectorSource::EquityMandate,
            }],
        ),
        make_org(
            0,
            Some(*b"USA"),
            "United States",
            OrganisationKind::NationState,
            vec![
                GovernanceSeat {
                    domain: SeatDomain::Executive,
                    power_weight: 0.60,
                    occupant: Some(AgentId(7)),
                    selector_source: SelectorSource::CohortMandate,
                },
                GovernanceSeat {
                    domain: SeatDomain::TreasuryFinance,
                    power_weight: 0.40,
                    occupant: None,
                    selector_source: SelectorSource::HierarchicalAppointment,
                },
            ],
        ),
    ];
    let nodes = [
        (SurfaceNodeId { body_id: EARTH_ID, node_index: 0 }, &soc1, Some(&econ1)),
        (SurfaceNodeId { body_id: EARTH_ID, node_index: 1 }, &soc2, Some(&econ2)),
    ];
    let mut node_cohorts = Vec::new();
    let mut org_snaps = Vec::new();
    let mut macro_snap = None;
    let mut agents_out = Vec::new();
    let mut gov_snap = None;
    assert!(sync_earth_society_from_iter(
        nodes.into_iter(),
        orgs_raw.iter(),
        agents.iter(),
        SocietySolverResources::default(),
        &mut node_cohorts,
        &mut org_snaps,
        &mut macro_snap,
        &mut agents_out,
        &mut gov_snap,
    ));
    (node_cohorts, org_snaps)
}

#[test]
fn org_snapshot_formatting_and_nation_org_rollup_aggregate_sovereign_nodes_exactly() {
    let (node_cohorts, org_snaps) = build_rollup_test_snapshots();
    assert_eq!(node_cohorts.len(), EARTH_NODE_COUNT as usize);
    assert_eq!(org_snaps.len(), 2);
    assert_eq!(org_snaps[0].kind, OrganisationKind::NationState);
    assert_eq!(org_snaps[1].kind, OrganisationKind::Megacorp);

    let usa = &org_snaps[0];
    assert_eq!(usa.rollup_pop, 4_000_000);
    // Labor force = 800k + 2.4M = 3.2M; unemployed = 100k + 120k = 220k -> 6.875%
    assert!((usa.rollup_unemployment - (220_000.0 / 3_200_000.0)).abs() < 1.0e-5);
    assert_eq!(usa.rollup_wealth.iter().copied().sum::<u64>(), 4_000_000);
    assert_eq!(usa.rollup_sectors.iter().copied().sum::<u64>(), 4_000_000);
    // Weighted avg_edu: (1M * 0.5 + 3M * 1.0) / 4M = 0.875
    assert!((usa.rollup_avg_edu - 0.875).abs() < 1.0e-4);
    assert!((usa.rollup_avg_health - 0.75).abs() < 1.0e-4);
    assert!(usa.revenue.abs() < 1.0e-9);
    assert!(usa.net_profit.abs() < 1.0e-9);
    assert_eq!(usa.seats.len(), 2);
    assert_eq!(usa.seats[0].agent_name, "Elena Vance");
    assert_eq!(usa.seats[1].agent_name, "VACANT");
    assert_eq!(org_snaps[1].rollup_pop, 0);

    let header = format_org_header(usa);
    assert!(header.contains("USA") && header.contains("[NATION]"));
    let ledger_lines = format_org_ledger_lines(usa);
    assert!(ledger_lines[0].contains("500.00B Cr") && ledger_lines[0].contains("120.00B Cr"));
    assert!(ledger_lines[1].contains("1.00T Cr"));
    let policy = format_org_policy_line(usa);
    assert!(policy.contains("RENT  12%") && policy.contains("UFLR  65%") && policy.contains("BUF  45%"));
    assert!(format_seat_header_line(&usa.seats[0], true).contains("*EXEC"));
    assert!(format_seat_occupant_line(&usa.seats[0]).contains("Elena Vance (#7)"));
}

fn assert_hydrated_org_roster(orgs: &[OrgInspectorSnapshot]) {
    assert!(orgs.len() >= 2, "expected at least 2 orgs, got {}", orgs.len());
    let has_nation = |iso: &str| {
        orgs.iter().any(|o| {
            o.kind == OrganisationKind::NationState && o.iso_code.as_deref() == Some(iso)
        })
    };
    assert!(has_nation("USA"), "missing sovereign USA NationState");
    assert!(has_nation("JPN"), "missing sovereign JPN NationState");
    assert!(orgs.iter().any(|o| o.kind == OrganisationKind::Megacorp), "missing Megacorp");
    assert!(orgs.iter().any(|o| o.kind == OrganisationKind::JointVenture), "missing JointVenture");
    assert!(orgs.iter().any(|o| o.kind == OrganisationKind::SubOrg), "missing SubOrg");
}

#[test]
fn sync_society_prefers_nation_org_rollups_and_surfaces_macro_telemetry() {
    let orgs_raw = [
        make_org(0, Some(*b"USA"), "United States", OrganisationKind::NationState, Vec::new()),
        make_org(5, None, "Orbital Heavy", OrganisationKind::Megacorp, Vec::new()),
    ];
    let mut rollups = NationOrgRollups::default();
    let cached_cohort = make_cohort(
        9_500_000,
        [0.05, 0.75, 0.20],
        [0.05, 0.05, 0.30, 0.25, 0.15, 0.10, 0.05, 0.05],
        [0.10, 0.20, 0.40, 0.20, 0.10],
        [0.0, 0.0, 0.5, 0.5, 0.0],
        [0.0, 0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0, 0.0, 0.0],
    );
    rollups.by_org.insert(OrganisationId(0), cached_cohort);

    let summary = MacroStepSummary {
        day: 4,
        cpi: 1.04,
        global_base_rate: 0.05,
        unemployment_rate: 0.0625,
        total_global_grp: 1.2e12,
        org_telemetry: vec![
            OrgMacroTelemetry {
                org_id: OrganisationId(0),
                revenue: 4.5e10,
                costs: 3.0e10,
                taxes_paid: 0.0,
                net_profit: 1.5e10,
                monopoly_rent_collected: 0.0,
                book_value: 2.0e11,
            },
            OrgMacroTelemetry {
                org_id: OrganisationId(5),
                revenue: 1.2e10,
                costs: 9.0e9,
                taxes_paid: 1.5e9,
                net_profit: 1.5e9,
                monopoly_rent_collected: 2.0e8,
                book_value: 8.0e10,
            },
        ],
        ..MacroStepSummary::default()
    };

    let (mut node_cohorts, mut org_snaps, mut macro_snap) = (Vec::new(), Vec::new(), None);
    let (mut agents_out, mut gov_snap) = (Vec::new(), None);
    let resources = SocietySolverResources {
        nation_rollups: Some(&rollups),
        macro_summary: Some(&summary),
        suborg_divergence: None,
        governance_summary: None,
    };
    assert!(sync_earth_society_from_iter(
        std::iter::empty(),
        orgs_raw.iter(),
        std::iter::empty(),
        resources,
        &mut node_cohorts,
        &mut org_snaps,
        &mut macro_snap,
        &mut agents_out,
        &mut gov_snap,
    ));

    let snap = macro_snap.expect("macro summary populated");
    assert_eq!(snap, MacroSummarySnapshot::from_summary(&summary));
    assert_eq!(org_snaps[0].rollup_pop, 9_500_000);
    assert!((org_snaps[0].revenue - 4.5e10).abs() < 1.0e-3);
    assert!((org_snaps[0].net_profit - 1.5e10).abs() < 1.0e-3);
    assert!((org_snaps[1].revenue - 1.2e10).abs() < 1.0e-3);
    assert!((org_snaps[1].net_profit - 1.5e9).abs() < 1.0e-3);

    let macro_line = format_macro_summary_line(Some(snap));
    assert!(macro_line.contains("CPI 1.04"));
    assert!(macro_line.contains("r_base 5.00%"));
    assert!(macro_line.contains("UNEMP  6.2%") || macro_line.contains("UNEMP  6.3%"));
    assert!(!macro_line.contains('\x24') && !macro_line.contains('\x5c'));

    let pending_line = format_macro_summary_line(None);
    assert!(pending_line.contains("CPI") && pending_line.contains("r_base") && pending_line.contains("UNEMP"));

    let ledger_lines = format_org_ledger_lines(&org_snaps[0]);
    assert!(ledger_lines[2].contains("REV") && ledger_lines[2].contains("45.00B Cr"));
    assert!(ledger_lines[2].contains("PROF") && ledger_lines[2].contains("15.00B Cr"));
}

#[test]
fn hydrated_scene_syncs_society_and_renders_org_panel_in_egui_without_panic() {
    let base_scene = SceneState::new();
    let Some(earth_seed) = base_scene.earth_seed else {
        return;
    };
    let bundle = build_minimal_bundle(earth_seed);
    let mut scene = SceneState::from_earth_bundle(Some(&bundle));
    assert_eq!(scene.earth_telemetry.node_cohorts.len(), EARTH_NODE_COUNT as usize);
    assert_hydrated_org_roster(&scene.earth_telemetry.orgs);
    assert!(scene.earth_telemetry.orgs.iter().any(|o| o.rollup_pop > 0));

    let inhabited_idx = bundle
        .world_seed
        .records
        .iter()
        .position(|r| r.population > 0)
        .expect("at least one inhabited node") as u32;
    let target = PickTarget::SurfaceNode(SurfaceNodeId {
        body_id: EARTH_ID,
        node_index: inhabited_idx,
    });
    let info = inspect_target(&scene, target).expect("hydrated node telemetry");
    for prefix in ["COH  ", "SEC  ", "WLT  ", "IDX  ", "STB  "] {
        assert!(info.lines.iter().any(|l| l.starts_with(prefix)), "missing {prefix}");
    }

    let ctx = egui::Context::default();
    let mut hud = crate::hud::HudState::new(EARTH_ID);
    hud.selected = Some(target);
    hud.toggle_org_panel();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        let _ = hud.draw(ui, scene.clock(), 20_000.0, &scene);
    });
    output.textures_delta.clear();
    assert!(hud.ui.org_win.active.is_some());

    scene.enable_default_daily_solvers_for_test();
    scene.set_time_scale(HOURLY_TICK_SEC).expect("valid hourly scale");
    for _ in 0..24 {
        scene.step(1.0);
    }
    assert_eq!(scene.daily_step_epoch(), 1);
    assert_hydrated_org_roster(&scene.earth_telemetry.orgs);
    assert!(scene.earth_telemetry.macro_summary.is_some());
}

#[test]
fn daily_slice3_solvers_step_every_twenty_four_hours_and_refresh_snapshots() {
    let base_scene = SceneState::new();
    let Some(earth_seed) = base_scene.earth_seed else {
        return;
    };
    let bundle = build_minimal_bundle(earth_seed);
    let mut scene = SceneState::from_earth_bundle(Some(&bundle));
    scene.enable_default_daily_solvers_for_test();
    assert_eq!(scene.daily_step_epoch(), 0);
    assert!(scene.earth_telemetry.macro_summary.is_none());

    scene.set_time_scale(HOURLY_TICK_SEC).expect("valid hourly scale");
    for _ in 0..23 {
        scene.step(1.0);
    }
    assert_eq!(scene.daily_step_epoch(), 0);
    assert!(scene.earth_telemetry.macro_summary.is_none());

    scene.step(1.0);
    assert_eq!(scene.daily_step_epoch(), 1);
    let day1 = scene
        .earth_telemetry
        .macro_summary
        .expect("macro summary must populate on first 24h daily step");
    assert_eq!(day1.day, 0);
    assert!(day1.cpi.is_finite() && day1.cpi > 0.0);
    assert!(day1.global_base_rate.is_finite() && day1.global_base_rate > 0.0);
    assert!(day1.unemployment_rate.is_finite() && (0.0..=1.0).contains(&day1.unemployment_rate));
    assert_hydrated_org_roster(&scene.earth_telemetry.orgs);
    assert!(scene.earth_telemetry.orgs.iter().any(|o| o.rollup_pop > 0));
    for org in &scene.earth_telemetry.orgs {
        assert!(org.revenue.is_finite() && org.net_profit.is_finite());
    }

    let ctx = egui::Context::default();
    let mut hud = crate::hud::HudState::new(EARTH_ID);
    hud.toggle_org_panel();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        let _ = hud.draw(ui, scene.clock(), 20_000.0, &scene);
    });
    output.textures_delta.clear();

    for _ in 0..24 {
        scene.step(1.0);
    }
    assert_eq!(scene.daily_step_epoch(), 2);
    let day2 = scene
        .earth_telemetry
        .macro_summary
        .expect("macro summary must refresh on second 24h daily step");
    assert_eq!(day2.day, 1);
    assert!(day2.cpi.is_finite() && day2.cpi > 0.0);
}

fn build_minimal_bundle(earth_seed: EarthSeed) -> Earth32kSeedBundle {
    let prov = CountryProvenance {
        labor_sector: DataProvenance::RegionalArchetype,
        education: DataProvenance::RegionalArchetype,
        wealth: DataProvenance::RegionalArchetype,
        health: DataProvenance::RegionalArchetype,
        age_and_pop: DataProvenance::RegionalArchetype,
    };
    let make_country = |iso_a3: [u8; 3], name: &str| CountrySeedProfile {
        iso_a3,
        name: name.to_owned(),
        regime_archetype: RegimeArchetype::Democracy,
        gdp_per_capita_ppp: 50_000.0,
        target_pop_2030: 10_000_000,
        employment_status: [0.06, 0.64, 0.30],
        sector: [0.05, 0.05, 0.25, 0.25, 0.15, 0.10, 0.10, 0.05],
        qualification: [0.15, 0.30, 0.30, 0.20, 0.05],
        education: [0.10, 0.25, 0.30, 0.25, 0.10],
        wealth: [0.15, 0.25, 0.30, 0.20, 0.10],
        civic_attitude: [0.15, 0.20, 0.30, 0.20, 0.15],
        health: [0.05, 0.10, 0.35, 0.35, 0.15],
        age_bracket: [0.18, 0.22, 0.25, 0.20, 0.15],
        legal_status: [0.05, 0.10, 0.15, 0.20, 0.50],
        cultural_integration: [0.10, 0.20, 0.70],
        provenance: prov,
    };
    let countries = CountrySeedTable {
        countries: vec![make_country(*b"USA", "United States"), make_country(*b"JPN", "Japan")],
    };
    let mut inhabited = 0u32;
    let records = earth_seed
        .records
        .iter()
        .enumerate()
        .map(|(i, geo)| {
            let is_land = geo.substrate == SurfaceDomain::Lithic;
            let pop = if is_land && inhabited < 8 {
                inhabited += 1;
                1_500_000
            } else {
                0
            };
            let sov = if is_land { (i % 2) as u16 } else { NO_SOVEREIGN_COUNTRY };
            EarthWorldNodeRecord {
                sovereign_country_idx: sov,
                primary_culture_idx: if is_land { sov } else { 0 },
                admin_status: AdminStatus::Core,
                flags: 0,
                population: pop,
                biosphere_fertility: if is_land { 0.7 } else { 0.0 },
                local_insolation_factor: 0.9,
                geothermal_kinetic_potential: 0.2,
                wind_capacity_factor: 0.35,
                hydro_potential: 0.25,
                deposit_grades: [0.4; 9],
            }
        })
        .collect();
    let world_seed = EarthWorldSeed {
        node_count: earth_seed.node_count,
        records,
    };
    Earth32kSeedBundle {
        earth_seed,
        world_seed,
        countries,
    }
}

#[test]
fn pair_matrix_number_and_axis_metadata_match_canonical_layout() {
    use std::collections::HashSet;
    use sim_core::{COHORT_AXIS_BUCKETS, CohortAxis};
    use crate::ui::types::{
        IDEOLOGY_AXIS_LABELS, cohort_axis_bucket_labels, cohort_axis_name, cohort_axis_short_tag,
        pair_matrix_number,
    };

    for axis in CohortAxis::ALL {
        assert!(!cohort_axis_name(axis).is_empty());
        assert!(!cohort_axis_short_tag(axis).is_empty());
        assert_eq!(cohort_axis_bucket_labels(axis).len(), COHORT_AXIS_BUCKETS[axis.index()]);
        assert_eq!(pair_matrix_number(axis, axis), None);
    }
    assert_eq!(IDEOLOGY_AXIS_LABELS.len(), 6);

    let mut seen = HashSet::new();
    for (i, &a) in CohortAxis::ALL.iter().enumerate() {
        for &b in &CohortAxis::ALL[i + 1..] {
            let num = pair_matrix_number(a, b).expect("distinct axes");
            assert_eq!(pair_matrix_number(b, a), Some(num));
            assert!((1..=45).contains(&num));
            assert!(seen.insert(num), "duplicate matrix number {num}");
        }
    }
    assert_eq!(seen.len(), 45);
    assert_eq!(pair_matrix_number(CohortAxis::EmploymentStatus, CohortAxis::Sector), Some(1));
    assert_eq!(pair_matrix_number(CohortAxis::Sector, CohortAxis::CivicAttitude), Some(13));
    assert_eq!(pair_matrix_number(CohortAxis::Qualification, CohortAxis::Education), Some(18));
    assert_eq!(pair_matrix_number(CohortAxis::Wealth, CohortAxis::CivicAttitude), Some(31));
    assert_eq!(pair_matrix_number(CohortAxis::LegalStatus, CohortAxis::CivicAttitude), Some(38));
    assert_eq!(pair_matrix_number(CohortAxis::LegalStatus, CohortAxis::CulturalIntegration), Some(45));
}

#[test]
fn sync_society_builds_interlocking_agent_seats_hierarchy_and_governance_summary() {
    use sim_core::{DivergenceStatus, GovernanceStepSummary, SubOrgDivergenceRecord, SubOrgDivergenceState};

    let agents = [make_agent(9, "Marcus Chen"), make_agent(3, "Aria Patel")];
    let mut sub = make_org(
        30, None, "Grid Division", OrganisationKind::SubOrg,
        vec![GovernanceSeat {
            domain: SeatDomain::OperationsIndustry,
            power_weight: 1.0,
            occupant: Some(AgentId(3)),
            selector_source: SelectorSource::HierarchicalAppointment,
        }],
    );
    sub.parent_org_id = Some(OrganisationId(1));
    let nation = make_org(
        1, Some(*b"USA"), "United States", OrganisationKind::NationState,
        vec![
            GovernanceSeat {
                domain: SeatDomain::Executive,
                power_weight: 0.6,
                occupant: Some(AgentId(3)),
                selector_source: SelectorSource::CohortMandate,
            },
            GovernanceSeat {
                domain: SeatDomain::TreasuryFinance,
                power_weight: 0.4,
                occupant: Some(AgentId(9)),
                selector_source: SelectorSource::EquityMandate,
            },
        ],
    );
    let orgs_raw = [sub, nation];
    let cohort = make_cohort(
        100_000, [0.05, 0.75, 0.20], [0.125; 8], [0.2; 5], [0.2; 5], [0.2; 5], [0.2; 5],
    );
    let soc = make_society_node(Some(OrganisationId(1)), cohort);
    let nodes = [(SurfaceNodeId { body_id: EARTH_ID, node_index: 0 }, &soc, None)];

    let mut div_state = SubOrgDivergenceState::default();
    div_state.by_org.insert(
        OrganisationId(30),
        SubOrgDivergenceRecord {
            status: DivergenceStatus::Frictional,
            divergence_score: 0.72,
            locked_until_day: 95,
        },
    );
    let gov_summary = GovernanceStepSummary {
        day: 5,
        orgs_updated: 2,
        builds_queued: 1,
        fleet_upgrades: 2,
        welfare_credits_disbursed: 1.5e7,
        frictional_suborgs: 1,
        autonomous_suborgs: 0,
        ..GovernanceStepSummary::default()
    };
    let resources = SocietySolverResources {
        nation_rollups: None,
        macro_summary: None,
        suborg_divergence: Some(&div_state),
        governance_summary: Some(&gov_summary),
    };
    let (mut node_cohorts, mut org_snaps, mut macro_snap) = (Vec::new(), Vec::new(), None);
    let (mut agents_out, mut gov_out) = (Vec::new(), None);
    assert!(sync_earth_society_from_iter(
        nodes.into_iter(),
        orgs_raw.iter(),
        agents.iter(),
        resources,
        &mut node_cohorts,
        &mut org_snaps,
        &mut macro_snap,
        &mut agents_out,
        &mut gov_out,
    ));

    assert_eq!(agents_out.len(), 2);
    assert_eq!(agents_out[0].id, AgentId(3));
    assert_eq!(agents_out[1].id, AgentId(9));
    assert_eq!(agents_out[0].seats.len(), 2);
    assert_eq!(agents_out[0].seats[0].org_id, OrganisationId(1));
    assert!(agents_out[0].seats[0].is_proposer);
    assert_eq!(agents_out[0].seats[1].org_id, OrganisationId(30));
    assert!(agents_out[0].seats[1].is_proposer);
    assert_eq!(agents_out[1].seats.len(), 1);
    assert!(!agents_out[1].seats[0].is_proposer);

    let usa = org_snaps.iter().find(|o| o.id == OrganisationId(1)).expect("USA");
    assert_eq!(usa.child_org_ids, vec![OrganisationId(30)]);
    assert_eq!(usa.owned_node_count, 1);
    let grid = org_snaps.iter().find(|o| o.id == OrganisationId(30)).expect("SubOrg");
    assert_eq!(grid.parent_org_id, Some(OrganisationId(1)));
    assert_eq!(grid.divergence.map(|d| d.status), Some(DivergenceStatus::Frictional));

    let gsnap = gov_out.expect("governance summary");
    assert_eq!(gsnap.day, 5);
    assert_eq!(gsnap.frictional_suborgs, 1);
    assert_eq!(gsnap.builds_queued, 1);
}

#[test]
fn on_demand_detail_cache_does_not_alter_simulation_state_hash() {
    use crate::telemetry_detail::MatrixTarget;

    let base_scene = SceneState::new();
    let Some(earth_seed) = base_scene.earth_seed else {
        return;
    };
    let bundle = build_minimal_bundle(earth_seed);
    let mut scene = SceneState::from_earth_bundle(Some(&bundle));
    let hash_before = scene.compute_state_hash();

    let inhabited_idx = bundle
        .world_seed
        .records
        .iter()
        .position(|r| r.population > 0)
        .expect("at least one inhabited node") as u32;
    let node_id = SurfaceNodeId { body_id: EARTH_ID, node_index: inhabited_idx };
    let org_id = scene.earth_telemetry.orgs[0].id;

    let grid = scene.ensure_cohort_grid_detail(MatrixTarget::SurfaceNode(node_id)).expect("node grid");
    assert!(grid.total_headcount > 0);
    assert!(scene.cached_cohort_grid_detail().is_some());

    let org_grid = scene.ensure_cohort_grid_detail(MatrixTarget::Organisation(org_id)).expect("org grid");
    assert!(org_grid.total_headcount > 0);

    let node_econ = scene.ensure_node_economy_detail(node_id).expect("node econ");
    assert_eq!(node_econ.node_id, node_id);
    assert!(scene.cached_node_economy_detail().is_some());

    let org_econ = scene.ensure_org_economy_summary(org_id).expect("org econ");
    assert_eq!(org_econ.org_id, org_id);
    assert!(scene.cached_org_economy_summary().is_some());

    let org_detail = scene.ensure_org_detail(org_id).expect("org detail");
    assert_eq!(org_detail.org_id, org_id);
    assert!(scene.cached_org_detail().is_some());

    assert_eq!(scene.compute_state_hash(), hash_before);
}
