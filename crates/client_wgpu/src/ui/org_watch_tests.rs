//! Unit tests for `org_win`, `agent_view`, and `watch_win` pure filtering, decoding, and tracking.

use glam::DVec3;
use sim_core::{
    ActorLedger, AgentCoords, AgentId, ChokepointId, ChokepointKind, ChokepointStatus, CohortAxis,
    DivergenceStatus, IdeologyVector, OrganisationId, OrganisationKind, PriorityWeights, SeatDomain,
    SelectorSource, SubOrgDivergenceRecord, SurfaceNodeId, Temperament,
};
use sim_data::EARTH_ID;

use crate::logistics_cache::{CachedChokepoint, NodeLogisticsSnapshot};
use crate::scene::SceneState;
use crate::society_cache::{NodeCohortSnapshot, OrgInspectorSnapshot};
use crate::telemetry_detail::{AgentCardSnapshot, AgentSeatRef};
use crate::ui::agent_view::{decode_agent_coords, is_interlocking_agent};
use crate::ui::org_win::{OrgFilterTab, OrgSortKey, filter_agents, filter_and_sort_orgs};
use crate::ui::types::UiTarget;
use crate::ui::watch_win::{WatchState, format_watch_entry_display};

fn sample_org(id: u32, name: &str, iso: Option<&str>, kind: OrganisationKind, pop: u64, cash: f64, div: Option<(DivergenceStatus, f32)>) -> OrgInspectorSnapshot {
    OrgInspectorSnapshot {
        id: OrganisationId(id), name: name.to_owned(), iso_code: iso.map(str::to_owned), kind,
        parent_org_id: None, child_org_ids: Vec::new(),
        divergence: div.map(|(status, divergence_score)| SubOrgDivergenceRecord { status, divergence_score, locked_until_day: 20 }),
        owned_node_count: 1,
        ledger: ActorLedger { cash_balance: cash, debt_balance: 0.0, credit_limit: 1000.0 },
        priorities: PriorityWeights::default(), rent_seeking: 0.1, utilization_floor: 0.5, target_buffer_ratio: 0.2,
        proposer_seat_index: 0, seats: Vec::new(),
        rollup_pop: pop, rollup_unemployment: 0.05, rollup_wealth: [0; 5], rollup_sectors: [0; 8],
        rollup_avg_edu: 0.5, rollup_avg_health: 0.5, rollup_avg_attitude: 0.5, revenue: 100.0, net_profit: 10.0,
    }
}

fn sample_agent(id: u32, name: &str, cash: f64, orgs: &[(u32, &str)]) -> AgentCardSnapshot {
    AgentCardSnapshot {
        id: AgentId(id), name: name.to_owned(), home_node: SurfaceNodeId { body_id: EARTH_ID, node_index: 0 },
        coords: AgentCoords { emp_status: 1, sector: 6, qual: 4, edu: 4, wealth: 3, attitude: 4, health: 4, age: 2, legal: 4, integration: 2 },
        ideology: IdeologyVector([0.5, -0.2, 0.0, 0.8, -0.4, 0.3]),
        temperament: Temperament::default(),
        ledger: ActorLedger { cash_balance: cash, debt_balance: 0.0, credit_limit: 500.0 },
        seats: orgs.iter().map(|&(oid, oname)| AgentSeatRef {
            org_id: OrganisationId(oid), org_name: oname.to_owned(), org_kind: OrganisationKind::Megacorp,
            domain: SeatDomain::Executive, selector_source: SelectorSource::EquityMandate, power_weight: 0.5, is_proposer: false,
        }).collect(),
    }
}

fn sample_cp(id: u16, slug: &str, status: ChokepointStatus) -> CachedChokepoint {
    CachedChokepoint {
        id: ChokepointId(id), slug: slug.to_owned(), anchor_lat_deg: 30.0, anchor_lon_deg: 32.0,
        unit_pos: DVec3::Z, kind: ChokepointKind::Canal, status, sovereign_orgs: Vec::new(), resolved_edge: (0, 1),
    }
}

fn sample_scene() -> SceneState {
    let mut scene = SceneState::from_earth_bundle(None);
    scene.earth_telemetry.hydrated = true;
    scene.earth_telemetry.orgs = vec![
        sample_org(1, "Alpha Republic", Some("ALP"), OrganisationKind::NationState, 300_000_000, 900.0, None),
        sample_org(2, "Helios Corp", None, OrganisationKind::Megacorp, 0, 500.0, None),
        sample_org(3, "Pacific Maritime Command", None, OrganisationKind::SubOrg, 0, 200.0, Some((DivergenceStatus::Frictional, 0.72))),
        sample_org(4, "Sino-Grid State Bureau", None, OrganisationKind::SubOrg, 0, 150.0, Some((DivergenceStatus::Loyal, 0.12))),
        sample_org(5, "Orbital JV", None, OrganisationKind::JointVenture, 0, 400.0, None),
        sample_org(6, "Autonomous Yard", None, OrganisationKind::SubOrg, 0, 100.0, Some((DivergenceStatus::Autonomous, 0.88))),
    ];
    scene.earth_telemetry.agents = vec![
        sample_agent(10, "Elena Vance", 2_000_000.0, &[(1, "Alpha Republic"), (2, "Helios Corp")]),
        sample_agent(11, "Kenji Sato", 500_000.0, &[(2, "Helios Corp")]),
        sample_agent(12, "Mira Chen", 1_500_000.0, &[(2, "Helios Corp"), (3, "Pacific Maritime Command"), (5, "Orbital JV")]),
    ];
    scene.earth_telemetry.logistics.chokepoints = vec![
        sample_cp(1, "suez_canal", ChokepointStatus::Blockaded),
        sample_cp(2, "strait_of_hormuz", ChokepointStatus::Restricted),
    ];
    scene.earth_telemetry.node_cohorts = vec![NodeCohortSnapshot { total_pop: 1_200_000, local_unrest: 0.60, ..Default::default() }];
    scene.earth_telemetry.node_logistics = vec![NodeLogisticsSnapshot { life_support_fulfillment: 0.65, local_logistics_throughput: 10.0, ..Default::default() }];
    scene
}

#[test]
fn org_filter_tabs_and_search() {
    let scene = sample_scene();
    let orgs = &scene.earth_telemetry.orgs;
    assert_eq!(filter_and_sort_orgs(orgs, OrgFilterTab::All, OrgSortKey::Name, "").len(), 6);
    assert_eq!(filter_and_sort_orgs(orgs, OrgFilterTab::Nation, OrgSortKey::Name, "").len(), 1);
    assert_eq!(filter_and_sort_orgs(orgs, OrgFilterTab::Corp, OrgSortKey::Name, "").len(), 1);
    assert_eq!(filter_and_sort_orgs(orgs, OrgFilterTab::JointVenture, OrgSortKey::Name, "").len(), 1);
    assert_eq!(filter_and_sort_orgs(orgs, OrgFilterTab::SubOrg, OrgSortKey::Name, "").len(), 3);
    assert!(filter_and_sort_orgs(orgs, OrgFilterTab::Agent, OrgSortKey::Name, "").is_empty());
    assert_eq!(filter_and_sort_orgs(orgs, OrgFilterTab::All, OrgSortKey::Name, "alp")[0].id.0, 1);
    assert_eq!(filter_and_sort_orgs(orgs, OrgFilterTab::All, OrgSortKey::Name, "sino")[0].id.0, 4);
    assert_eq!(filter_and_sort_orgs(orgs, OrgFilterTab::All, OrgSortKey::Name, "5")[0].id.0, 5);
}

#[test]
fn org_sort_keys_order_correctly() {
    let scene = sample_scene();
    let orgs = &scene.earth_telemetry.orgs;
    let by_name = filter_and_sort_orgs(orgs, OrgFilterTab::All, OrgSortKey::Name, "");
    assert_eq!(by_name[0].name, "Alpha Republic");
    let by_pop = filter_and_sort_orgs(orgs, OrgFilterTab::All, OrgSortKey::Pop, "");
    assert_eq!(by_pop[0].id.0, 1);
    let by_cash = filter_and_sort_orgs(orgs, OrgFilterTab::All, OrgSortKey::Cash, "");
    assert_eq!(by_cash[0].id.0, 1);
    assert_eq!(by_cash[1].id.0, 2);
    let by_div = filter_and_sort_orgs(orgs, OrgFilterTab::SubOrg, OrgSortKey::Divergence, "");
    assert_eq!(by_div.iter().map(|o| o.id.0).collect::<Vec<_>>(), vec![6, 3, 4]);
}

#[test]
fn agent_filter_and_interlock_detection() {
    let scene = sample_scene();
    let agents = &scene.earth_telemetry.agents;
    assert_eq!(filter_agents(agents, "").len(), 3);
    assert_eq!(filter_agents(agents, "vance")[0].id.0, 10);
    assert_eq!(filter_agents(agents, "orbital")[0].id.0, 12);
    assert_eq!(filter_agents(agents, "11")[0].id.0, 11);
    assert!(is_interlocking_agent(&agents[0]));
    assert!(!is_interlocking_agent(&agents[1]));
    assert!(is_interlocking_agent(&agents[2]));
}

#[test]
fn agent_coords_decode_all_ten_axes_safely() {
    let coords = AgentCoords { emp_status: 1, sector: 6, qual: 4, edu: 4, wealth: 3, attitude: 99, health: 4, age: 2, legal: 4, integration: 2 };
    let decoded = decode_agent_coords(&coords);
    assert_eq!(decoded[0], (CohortAxis::EmploymentStatus, "EMP", "Employed", 1));
    assert_eq!(decoded[1], (CohortAxis::Sector, "SEC", "Scientific", 6));
    assert_eq!(decoded[5], (CohortAxis::CivicAttitude, "ATT", "?", 99));
    assert_eq!(decoded[9], (CohortAxis::CulturalIntegration, "INT", "Assimilated", 2));
}

#[test]
fn watch_seeding_pin_unpin_and_toggle() {
    let mut watch = WatchState::default();
    let empty = SceneState::from_earth_bundle(None);
    watch.seed_defaults_if_needed(&empty);
    assert!(watch.entries.is_empty());

    let scene = sample_scene();
    watch.seed_defaults_if_needed(&scene);
    assert!(watch.is_pinned(UiTarget::Chokepoint(ChokepointId(1))));
    assert!(watch.is_pinned(UiTarget::Chokepoint(ChokepointId(2))));
    assert!(watch.is_pinned(UiTarget::Organisation(OrganisationId(3))));
    assert!(watch.is_pinned(UiTarget::Organisation(OrganisationId(4))));
    assert!(watch.is_pinned(UiTarget::Agent(AgentId(10))));
    assert!(watch.is_pinned(UiTarget::Agent(AgentId(12))));
    let count = watch.entries.len();
    assert_eq!(count, 6);

    watch.seed_defaults_if_needed(&scene);
    assert_eq!(watch.entries.len(), count);
    watch.pin(UiTarget::Organisation(OrganisationId(3)), &scene);
    assert_eq!(watch.entries.len(), count);
    watch.unpin(UiTarget::Organisation(OrganisationId(3)));
    assert!(!watch.is_pinned(UiTarget::Organisation(OrganisationId(3))));
    watch.toggle_pin(UiTarget::Organisation(OrganisationId(3)), &scene);
    assert!(watch.is_pinned(UiTarget::Organisation(OrganisationId(3))));
}

#[test]
fn watch_display_deltas_and_status_tags() {
    let mut scene = sample_scene();
    let mut watch = WatchState::default();
    let fric = UiTarget::Organisation(OrganisationId(3));
    let auto = UiTarget::Organisation(OrganisationId(6));
    let suez = UiTarget::Chokepoint(ChokepointId(1));
    let hormuz = UiTarget::Chokepoint(ChokepointId(2));
    let node = UiTarget::SurfaceNode(SurfaceNodeId { body_id: EARTH_ID, node_index: 0 });
    let agent = UiTarget::Agent(AgentId(12));
    let earth = UiTarget::AstroBeacon(EARTH_ID);
    for t in [fric, auto, suez, hormuz, node, agent, earth] { watch.pin(t, &scene); }

    scene.earth_telemetry.orgs[2].ledger.cash_balance = 1_200.0;
    let (_, fric_delta, fric_tags) = format_watch_entry_display(watch.entries.iter().find(|e| e.target == fric).unwrap(), &scene);
    assert!(fric_delta.contains("+1.0k Cr"));
    assert_eq!(fric_tags, vec!["FRIC"]);

    let (_, _, auto_tags) = format_watch_entry_display(watch.entries.iter().find(|e| e.target == auto).unwrap(), &scene);
    assert_eq!(auto_tags, vec!["AUTO"]);

    let (_, _, suez_tags) = format_watch_entry_display(watch.entries.iter().find(|e| e.target == suez).unwrap(), &scene);
    assert_eq!(suez_tags, vec!["BLOCKED"]);

    let (_, _, hormuz_tags) = format_watch_entry_display(watch.entries.iter().find(|e| e.target == hormuz).unwrap(), &scene);
    assert_eq!(hormuz_tags, vec!["RESTR"]);

    let (node_head, _, node_tags) = format_watch_entry_display(watch.entries.iter().find(|e| e.target == node).unwrap(), &scene);
    assert!(node_head.contains("LS 65%"));
    assert_eq!(node_tags, vec!["LOW LS", "HIGH UNR"]);

    let (_, _, agent_tags) = format_watch_entry_display(watch.entries.iter().find(|e| e.target == agent).unwrap(), &scene);
    assert_eq!(agent_tags, vec!["INTERLOCK"]);

    let (earth_head, _, _) = format_watch_entry_display(watch.entries.iter().find(|e| e.target == earth).unwrap(), &scene);
    assert!(earth_head.contains("AU"));
}
