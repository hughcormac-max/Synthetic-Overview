#![forbid(unsafe_code)]

//! Slice 3 equilibrium, determinism, emergent org divergence, Sub-Org hysteresis,
//! strict majority coalition gate, and `OperatingPermit` integration tests.

use std::process::Command;

use bevy_ecs::prelude::World;
use sim_core::{
    Agent, AgentId, ConstructionQueue, DivergenceStatus, GovernanceProposal,
    GovernanceProposalKind, GovernanceSolverConfig, IdeologyVector, NodeSociety, NodeSpatial,
    OperatingPermit, OperatingPermitTable, Organisation, OrganisationId, OrganisationKind,
    SelectorSource, SubOrgDivergenceRecord, SubOrgDivergenceState, SurfaceNodeId, TrialStage,
    evaluate_coalition_vote, step_daily_economy, step_daily_governance, step_daily_logistics,
    step_daily_macro, step_daily_society, update_suborg_divergence,
};
use sim_data::build_and_hydrate_micro_earth;

fn run_sim_soak_slice3(profile: &str, days: u32) {
    let bin = env!("CARGO_BIN_EXE_sim_soak");
    let output = Command::new(bin)
        .args([
            "--fixture", "micro-earth",
            "--profile", profile,
            "--days", &days.to_string(),
            "--slice-gate", "3",
            "--utility-hours-per-day", "24",
            "--determinism-check",
        ])
        .output()
        .expect("spawn sim_soak binary");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "sim_soak {profile} {days}d failed:\n{stdout}\n{stderr}");
    for expected in [
        "[PASS] determinism_replay_hash",
        "[PASS] slice3_cohort_nation_rollups",
        "[PASS] slice3_population_drift",
        "[PASS] slice3_cpi_annual_drift",
        "[PASS] slice3_unemployment_rate",
        "[PASS] slice3_emergent_org_divergence",
    ] {
        assert!(stdout.contains(expected), "missing {expected}:\n{stdout}");
    }
    assert!(!stdout.contains("[FAIL]"), "unexpected failed check:\n{stdout}");
}

#[test]
fn micro_earth_3yr_trial1a_equilibrium_and_determinism() {
    run_sim_soak_slice3("trial1a", 1095);
}

#[test]
fn micro_earth_3yr_trial1b_equilibrium_and_determinism() {
    run_sim_soak_slice3("trial1b", 1095);
}

#[test]
fn micro_earth_5yr_trial1a_equilibrium_and_determinism() {
    run_sim_soak_slice3("trial1a", 1825);
}

#[test]
fn micro_earth_5yr_trial1b_equilibrium_and_determinism() {
    run_sim_soak_slice3("trial1b", 1825);
}

#[test]
fn emergent_megacorp_vs_nation_org_divergence_on_micro_earth() {
    let (_, mut world) = build_and_hydrate_micro_earth(TrialStage::Trial1a).expect("hydrate");
    for _ in 0..35 {
        step_daily_economy(&mut world).expect("econ");
        step_daily_logistics(&mut world).expect("logi");
        step_daily_society(&mut world).expect("soc");
        step_daily_macro(&mut world).expect("mac");
        step_daily_governance(&mut world).expect("gov");
    }
    let mut megacorps = Vec::new();
    let mut cohort_nations = Vec::new();
    for org in world.query::<&Organisation>().iter(&world) {
        org.priorities.validate_normalized().expect("normalized priorities");
        match org.kind {
            OrganisationKind::Megacorp => megacorps.push((org.rent_seeking, org.target_buffer_ratio)),
            OrganisationKind::NationState
                if !org.governance.seats.iter().any(|s| s.selector_source == SelectorSource::EquityMandate) =>
            {
                cohort_nations.push((org.rent_seeking, org.target_buffer_ratio));
            }
            _ => {}
        }
    }
    assert!(!megacorps.is_empty() && !cohort_nations.is_empty());
    for &(rent, buf) in &megacorps {
        assert!(rent > 0.25, "Megacorp must exhibit positive rent_seeking, got {rent}");
        for &(n_rent, n_buf) in &cohort_nations {
            assert!(n_rent.abs() <= 1.0e-6, "CohortMandate Nation-Org must have 0 rent, got {n_rent}");
            assert!(buf < n_buf, "Megacorp buffer ({buf}) must be leaner than Nation-Org ({n_buf})");
        }
    }
}

#[test]
fn suborg_schmitt_trigger_hysteresis_thresholds_and_90d_lock() {
    let cfg = GovernanceSolverConfig::default();
    let mut rec = SubOrgDivergenceRecord::default();
    update_suborg_divergence(&mut rec, 0.64, 5, &cfg);
    assert_eq!(rec.status, DivergenceStatus::Loyal);
    update_suborg_divergence(&mut rec, 0.65, 10, &cfg);
    assert_eq!((rec.status, rec.locked_until_day), (DivergenceStatus::Frictional, 100));
    update_suborg_divergence(&mut rec, 0.10, 99, &cfg);
    assert_eq!(rec.status, DivergenceStatus::Frictional);
    update_suborg_divergence(&mut rec, 0.36, 100, &cfg);
    assert_eq!(rec.status, DivergenceStatus::Frictional);
    update_suborg_divergence(&mut rec, 0.35, 100, &cfg);
    assert_eq!(rec.status, DivergenceStatus::Loyal);

    let (_, mut world) = build_and_hydrate_micro_earth(TrialStage::Trial1a).expect("hydrate");
    let (sub_id, parent_id, sub_agents) = find_suborg_and_agents(&mut world);
    set_agent_ideologies(&mut world, &sub_agents, [1.0, -1.0, -1.0, 1.0, -1.0, -1.0]);
    world.resource_mut::<GovernanceSolverConfig>().current_day = 10;
    step_daily_governance(&mut world).expect("day 10 polarize");
    let rec_polar = world.resource::<SubOrgDivergenceState>().by_org[&sub_id];
    assert_eq!((rec_polar.status, rec_polar.locked_until_day), (DivergenceStatus::Frictional, 100));

    let parent_ideology = first_seat_ideology(&mut world, parent_id);
    set_agent_ideologies(&mut world, &sub_agents, parent_ideology);
    world.resource_mut::<GovernanceSolverConfig>().current_day = 99;
    step_daily_governance(&mut world).expect("day 99 still locked");
    assert_eq!(world.resource::<SubOrgDivergenceState>().by_org[&sub_id].status, DivergenceStatus::Frictional);

    world.resource_mut::<GovernanceSolverConfig>().current_day = 100;
    step_daily_governance(&mut world).expect("day 100 unlock");
    assert_eq!(world.resource::<SubOrgDivergenceState>().by_org[&sub_id].status, DivergenceStatus::Loyal);
}

#[test]
fn strict_majority_coalition_gate_rejects_ties_and_accepts_majority() {
    let (_, mut world) = build_and_hydrate_micro_earth(TrialStage::Trial1a).expect("hydrate");
    let mut org = world.query::<&Organisation>().iter(&world).next().expect("org").clone();
    org.governance.seats.truncate(2);
    org.governance.proposer_seat_index = 0;
    org.governance.seats[0].power_weight = 0.50;
    org.governance.seats[1].power_weight = 0.50;
    let prop = GovernanceProposal {
        org_id: org.id,
        kind: GovernanceProposalKind::CapitalAllocation,
        stance_vector: [1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    };
    let stances = [[1.0, 0.0, 0.0, 0.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0, 0.0, 0.0]];
    assert!(!evaluate_coalition_vote(&org, &stances, &prop).passed, "exact 0.50 tie must fail");

    org.governance.seats[0].power_weight = 0.51;
    org.governance.seats[1].power_weight = 0.49;
    assert!(evaluate_coalition_vote(&org, &stances, &prop).passed, "strict >0.50 majority must pass");
}

#[test]
fn operating_permit_banned_blocks_and_taxed_collects_surcharge() {
    let (_, mut world_ban) = build_and_hydrate_micro_earth(TrialStage::Trial1a).expect("hydrate");
    let mc_id = find_megacorp_id(&mut world_ban);
    set_megacorp_permits(&mut world_ban, mc_id, OperatingPermit::Banned);
    world_ban.resource_mut::<GovernanceSolverConfig>().current_day = 0;
    step_daily_governance(&mut world_ban).expect("banned permit step");
    let banned_builds = world_ban
        .get_resource::<ConstructionQueue>()
        .map_or(0, |q| q.items.iter().filter(|i| i.owner_org_id == mc_id).count());
    assert_eq!(banned_builds, 0, "Banned OperatingPermit must block Megacorp builds");

    let (_, mut world_tax) = build_and_hydrate_micro_earth(TrialStage::Trial1a).expect("hydrate");
    let mc_tax = find_megacorp_id(&mut world_tax);
    set_megacorp_permits(&mut world_tax, mc_tax, OperatingPermit::TaxedRestricted { surcharge_rate: 0.25 });
    for mut org in world_tax.query::<&mut Organisation>().iter_mut(&mut world_tax) {
        org.ledger.cash_balance = if org.id == mc_tax { 1.0e12 } else { 0.0 };
    }
    world_tax.resource_mut::<GovernanceSolverConfig>().current_day = 0;
    step_daily_governance(&mut world_tax).expect("taxed permit step");
    let taxed_builds: Vec<_> = world_tax
        .get_resource::<ConstructionQueue>()
        .map(|q| q.items.iter().filter(|i| i.owner_org_id == mc_tax).copied().collect())
        .unwrap_or_default();
    assert!(!taxed_builds.is_empty(), "TaxedRestricted permit must allow Megacorp build");
    let host_id = host_of_node(&mut world_tax, taxed_builds[0].target_node);
    let host_cash = world_tax
        .query::<&Organisation>()
        .iter(&world_tax)
        .find(|o| o.id == host_id)
        .expect("host")
        .ledger
        .cash_balance;
    assert!(host_cash > 0.0, "host sovereign must collect positive permit surcharge, got {host_cash}");
}

fn find_suborg_and_agents(world: &mut World) -> (OrganisationId, OrganisationId, Vec<AgentId>) {
    for org in world.query::<&Organisation>().iter(world) {
        if org.kind == OrganisationKind::SubOrg
            && let Some(pid) = org.parent_org_id
        {
            let aids = org.governance.seats.iter().filter_map(|s| s.occupant).collect();
            return (org.id, pid, aids);
        }
    }
    panic!("missing SubOrg in micro-earth")
}

fn first_seat_ideology(world: &mut World, org_id: OrganisationId) -> [f32; 6] {
    let aid = world
        .query::<&Organisation>()
        .iter(world)
        .find(|o| o.id == org_id)
        .and_then(|o| o.governance.seats.first().and_then(|s| s.occupant))
        .expect("parent seat occupant");
    world.query::<&Agent>().iter(world).find(|a| a.id == aid).expect("agent").ideology.0
}

fn set_agent_ideologies(world: &mut World, aids: &[AgentId], vec: [f32; 6]) {
    for mut agent in world.query::<&mut Agent>().iter_mut(world) {
        if aids.contains(&agent.id) {
            agent.ideology = IdeologyVector(vec);
            agent.temperament.conviction = 1.0;
            agent.temperament.self_interest = 0.0;
            agent.temperament.pragmatism = 0.0;
        }
    }
}

fn find_megacorp_id(world: &mut World) -> OrganisationId {
    world
        .query::<&Organisation>()
        .iter(world)
        .find(|o| o.kind == OrganisationKind::Megacorp)
        .expect("Megacorp")
        .id
}

fn set_megacorp_permits(world: &mut World, mc_id: OrganisationId, permit: OperatingPermit) {
    let hosts: Vec<OrganisationId> = world
        .query::<&Organisation>()
        .iter(world)
        .filter(|o| o.kind == OrganisationKind::NationState)
        .map(|o| o.id)
        .collect();
    let mut table = world.resource_mut::<OperatingPermitTable>();
    for h in hosts {
        table.permits.insert((h, mc_id), permit);
    }
}

fn host_of_node(world: &mut World, nid: SurfaceNodeId) -> OrganisationId {
    world
        .query::<(&NodeSpatial, &NodeSociety)>()
        .iter(world)
        .find(|(sp, _)| sp.id == nid)
        .and_then(|(_, soc)| soc.sovereign_org_id)
        .expect("host sovereign for node")
}
