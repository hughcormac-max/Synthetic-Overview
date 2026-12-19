//! Hermetic Slice 3 society-seeding invariants for both `micro-earth` (320 nodes)
//! and real `earth-32k` (`SOEARTH1` + `SOWORLD1` + `earth_countries.ron`).

use std::collections::{HashMap, HashSet};
use std::path::Path;

use sim_core::{
    ActorId, Agent, AgentId, AssetStack, CohortAxis, CohortGrid, CommodityId, CommodityTier,
    DivergenceStatus, GovernanceSolverConfig, MacroSolverConfig, NationOrgRollups, NodeEconomy,
    NodeSociety, OperatingPermitTable, Organisation, OrganisationId, OrganisationKind,
    ResourceCategory, ScalarFleetPool, SelectorSource, SocietySolverConfig, SubOrgDivergenceState,
    TrialStage, compute_world_state_hash, step_daily_governance, step_daily_macro,
    step_daily_society,
};
use sim_data::{
    BalanceCatalog, build_and_hydrate_micro_earth, hydrate_earth_32k_world, load_earth_32k_bundle,
};

struct SocietyStats {
    nations: usize,
    megacorps: usize,
    jvs: usize,
    suborgs: usize,
    interlocking_agents: usize,
    non_state_stacks: usize,
    non_state_fleets: usize,
}

fn verify_society_invariants(world: &mut bevy_ecs::prelude::World, label: &str) -> SocietyStats {
    let mut agents: HashMap<AgentId, Agent> = HashMap::new();
    for agent in world.query::<&Agent>().iter(world) {
        assert!(agent.ledger.cash_balance.is_finite() && agent.ledger.cash_balance > 0.0, "{label}: invalid agent cash");
        for v in agent.ideology.0 {
            assert!(v.is_finite() && (-1.0..=1.0).contains(&v), "{label}: ideology axis out of [-1, 1]");
        }
        agents.insert(agent.id, agent.clone());
    }

    let mut org_kinds: HashMap<OrganisationId, OrganisationKind> = HashMap::new();
    let mut seat_counts: HashMap<AgentId, usize> = HashMap::new();
    let (mut nations, mut megacorps, mut jvs, mut suborgs) = (0, 0, 0, 0);

    for org in world.query::<&Organisation>().iter(world) {
        org.governance.validate().unwrap_or_else(|e| panic!("{label}: org {} gov invalid: {e}", org.name));
        org.priorities.validate_normalized().unwrap_or_else(|e| panic!("{label}: org {} priorities invalid: {e}", org.name));
        assert!(org.ledger.cash_balance.is_finite() && org.ledger.cash_balance > 0.0, "{label}: org {} cash <= 0", org.name);
        assert!(org.ledger.debt_balance.is_finite() && org.ledger.debt_balance >= 0.0, "{label}: org {} debt invalid", org.name);
        assert!(org.ledger.credit_limit.is_finite() && org.ledger.credit_limit >= org.ledger.debt_balance, "{label}: org {} credit < debt", org.name);
        org_kinds.insert(org.id, org.kind);

        match org.kind {
            OrganisationKind::NationState => nations += 1,
            OrganisationKind::Megacorp => megacorps += 1,
            OrganisationKind::JointVenture => {
                jvs += 1;
                let sum: f64 = org.equity_shares.iter().map(|(_, w)| *w).sum();
                assert!((sum - 1.0).abs() <= 1.0e-6, "{label}: JV {} equity sum {sum}", org.name);
                assert!(org.equity_shares.len() >= 2, "{label}: JV {} must be multi-nation", org.name);
            }
            OrganisationKind::SubOrg => {
                suborgs += 1;
                assert!(org.parent_org_id.is_some(), "{label}: SubOrg {} missing parent_org_id", org.name);
            }
        }

        for (s_idx, seat) in org.governance.seats.iter().enumerate() {
            let aid = seat.occupant.unwrap_or_else(|| panic!("{label}: org {} seat {s_idx} unoccupied", org.name));
            let agent = agents.get(&aid).unwrap_or_else(|| panic!("{label}: missing agent {aid:?}"));
            *seat_counts.entry(aid).or_insert(0) += 1;

            if org.kind == OrganisationKind::Megacorp && s_idx == 0 {
                let econ = agent.ideology.0[0];
                assert!((0.55..=0.80).contains(&econ), "{label}: megacorp exec econ axis {econ} outside [0.55, 0.80]");
            }
            if org.kind == OrganisationKind::NationState && seat.selector_source == SelectorSource::CohortMandate {
                let econ = agent.ideology.0[0];
                assert!((-0.55..=-0.10).contains(&econ), "{label}: cohort official econ axis {econ} outside [-0.55, -0.10]");
            }
        }
    }

    // Verify all SubOrg parents reference existing NationStates or Megacorps with 100% parent equity.
    for org in world.query::<&Organisation>().iter(world) {
        if let Some(pid) = org.parent_org_id {
            assert!(
                matches!(org_kinds.get(&pid), Some(OrganisationKind::NationState | OrganisationKind::Megacorp)),
                "{label}: invalid SubOrg parent {pid:?} ({:?})",
                org_kinds.get(&pid)
            );
            if org.kind == OrganisationKind::SubOrg {
                assert_eq!(org.equity_shares.len(), 1, "{label}: SubOrg {} must have single parent equity", org.name);
                let (holder, weight) = org.equity_shares[0];
                assert_eq!(holder, ActorId::Organisation(pid), "{label}: SubOrg {} equity holder mismatch", org.name);
                assert!((weight - 1.0).abs() <= 1.0e-6, "{label}: SubOrg {} equity weight {weight}", org.name);
            }
        }
    }

    // Verify HouseholdCashPools on inhabited vs uninhabited nodes.
    let mut inhabited_with_cash = 0usize;
    for (econ, soc) in world.query::<(&NodeEconomy, &NodeSociety)>().iter(world) {
        let total_pop: u64 = soc.cohort.marginal(CohortAxis::AgeBracket).iter().sum();
        let cash_sum: f64 = econ.household_cash.by_wealth_bucket.iter().sum();
        assert!(cash_sum.is_finite() && cash_sum >= 0.0, "{label}: invalid household cash sum");
        if total_pop > 0 {
            assert!(cash_sum > 0.0, "{label}: inhabited node has zero household cash");
            inhabited_with_cash += 1;
        } else {
            assert!(cash_sum <= 1.0e-9, "{label}: uninhabited node has non-zero household cash");
        }
    }
    assert!(inhabited_with_cash > 0, "{label}: expected inhabited nodes with cash");

    let (non_state_stacks, non_state_fleets) = verify_asset_and_fleet_ownership(world, &org_kinds, label);
    let interlocking_agents = seat_counts.values().filter(|&&c| c >= 2).count();
    SocietyStats { nations, megacorps, jvs, suborgs, interlocking_agents, non_state_stacks, non_state_fleets }
}

fn verify_asset_and_fleet_ownership(
    world: &mut bevy_ecs::prelude::World,
    org_kinds: &HashMap<OrganisationId, OrganisationKind>,
    label: &str,
) -> (usize, usize) {
    let mut non_state_stacks = 0usize;
    let mut stack_count = 0usize;
    let mut seen_non_state_owners = HashSet::new();
    for stack in world.query::<&AssetStack>().iter(world) {
        stack_count += 1;
        let eq_sum: f64 = stack.equity_shares.iter().map(|(_, w)| *w).sum();
        assert!((eq_sum - 1.0).abs() <= 1.0e-6, "{label}: stack {:?} equity sum {eq_sum}", stack.id);
        if let Some(&kind) = org_kinds.get(&stack.key.owner_org_id) {
            assert_ne!(kind, OrganisationKind::SubOrg, "{label}: SubOrg must own zero AssetStacks ({:?})", stack.id);
            if matches!(kind, OrganisationKind::Megacorp | OrganisationKind::JointVenture) {
                non_state_stacks += 1;
                seen_non_state_owners.insert(stack.key.owner_org_id);
            }
        }
    }
    let indexed: usize = world.query::<&NodeEconomy>().iter(world).map(|e| e.assets.len()).sum();
    assert_eq!(indexed, stack_count, "{label}: NodeEconomy.assets mismatch");
    assert!(!seen_non_state_owners.is_empty(), "{label}: no non-state AssetStack owners");

    let mut non_state_fleets = 0usize;
    for pool in world.query::<&ScalarFleetPool>().iter(world) {
        let eq_sum: f64 = pool.equity_shares.iter().map(|(_, w)| *w).sum();
        assert!((eq_sum - 1.0).abs() <= 1.0e-6, "{label}: fleet {:?} equity sum {eq_sum}", pool.id);
        let owner_kind = org_kinds.get(&pool.owner_org_id);
        assert_ne!(owner_kind, Some(&OrganisationKind::SubOrg), "{label}: SubOrg must own zero ScalarFleetPools ({:?})", pool.id);
        if matches!(owner_kind, Some(OrganisationKind::Megacorp | OrganisationKind::JointVenture)) {
            non_state_fleets += 1;
        }
    }
    (non_state_stacks, non_state_fleets)
}

#[test]
fn micro_earth_slice3_society_seeding_and_determinism() {
    for stage in [TrialStage::Trial1a, TrialStage::Trial1b] {
        let (_, mut world_a) = build_and_hydrate_micro_earth(stage).expect("hydrate A");
        let (_, mut world_b) = build_and_hydrate_micro_earth(stage).expect("hydrate B");
        let label = format!("micro-slice3-{stage:?}");

        let stats = verify_society_invariants(&mut world_a, &label);
        assert_eq!(stats.nations, 3, "{label}: expected 3 nations");
        assert_eq!(stats.megacorps, 1, "{label}: expected 1 megacorp");
        assert_eq!(stats.jvs, 1, "{label}: expected 1 JV");
        assert_eq!(stats.suborgs, 1, "{label}: expected 1 SubOrg");
        assert!(stats.interlocking_agents >= 1, "{label}: expected interlocking directorate");
        assert!(stats.non_state_stacks > 0 && stats.non_state_fleets > 0, "{label}: expected non-state assets/fleets");

        assert_eq!(
            compute_world_state_hash(&mut world_a),
            compute_world_state_hash(&mut world_b),
            "{label}: hydration not deterministic"
        );
    }
}

#[test]
fn earth_32k_slice3_society_seeding_invariants() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/seeds");
    let bundle = load_earth_32k_bundle(
        &base.join("earth_32000.soseed"),
        &base.join("earth_32000_trial1.soworld"),
        &base.join("earth_countries.ron"),
    )
    .expect("load real Earth-32k bundle");
    let catalog = BalanceCatalog::load_embedded(TrialStage::Trial1a).expect("load catalog");
    let mut world = hydrate_earth_32k_world(&bundle, &catalog).expect("hydrate real Earth-32k");

    let stats = verify_society_invariants(&mut world, "earth32k-slice3");
    assert_eq!(stats.nations, 209, "expected 209 sovereign nations");
    assert_eq!(stats.megacorps, 6, "expected 6 global Megacorps");
    assert_eq!(stats.jvs, 3, "expected 3 international JointVentures");
    assert_eq!(stats.suborgs, 36, "expected 36 SubOrgs");
    assert!((30..=40).contains(&stats.suborgs), "expected 30..=40 SubOrgs, got {}", stats.suborgs);
    assert!(stats.interlocking_agents >= 4, "expected >=4 interlocking agents, got {}", stats.interlocking_agents);
    assert!(stats.non_state_stacks >= 50, "expected >=50 non-state stacks, got {}", stats.non_state_stacks);
    assert!(stats.non_state_fleets >= 4, "expected >=4 non-state fleets, got {}", stats.non_state_fleets);

    let agent_count = world.query::<&Agent>().iter(&world).count();
    assert!((400..=800).contains(&agent_count), "expected 400..=800 crystallized Agents, got {agent_count}");

    // Confirm autocratic nations have positive GovernanceAuthority [1] and SecurityForce [4].
    let mut agents_by_id = HashMap::new();
    for a in world.query::<&Agent>().iter(&world) {
        agents_by_id.insert(a.id, a.ideology.0);
    }
    let mut checked_autocracies = 0usize;
    for org in world.query::<&Organisation>().iter(&world) {
        if matches!(org.iso_code, Some(iso) if matches!(&iso, b"CHN" | b"RUS" | b"SAU")) {
            checked_autocracies += 1;
            let exec_id = org.governance.seats[0].occupant.expect("autocracy exec");
            let v = agents_by_id[&exec_id];
            assert!(v[1] > 0.0, "{} authority axis {} <= 0", org.name, v[1]);
            assert!(v[4] > 0.0, "{} security axis {} <= 0", org.name, v[4]);
        }
    }
    assert_eq!(checked_autocracies, 3, "expected CHN/RUS/SAU autocracy ideology check");

    let mut p_base = [[100.0_f64; 4]; 13];
    for cat_bal in &catalog.commodities.categories {
        p_base[cat_bal.category.index()] = cat_bal.p_base;
    }
    let mut ratios = Vec::new();
    for econ in world.query::<&NodeEconomy>().iter(&world) {
        for cat in ResourceCategory::ALL {
            for tier in CommodityTier::ALL {
                let cell = econ.stockpiles.get(CommodityId::new(cat, tier));
                if cell.max_cap_kt > 0.0 {
                    ratios.push(cell.potential_spot / p_base[cat.index()][tier.index()]);
                }
            }
        }
    }
    ratios.sort_by(f64::total_cmp);
    let median = ratios[ratios.len() / 2];
    assert!((0.55..=1.85).contains(&median), "earth32k median price ratio {median} outside [0.55, 1.85]");
    println!(
        "earth32k stats: agents={agent_count} interlocking={} non_state_stacks={} non_state_fleets={} median_price_ratio={median:.4}",
        stats.interlocking_agents, stats.non_state_stacks, stats.non_state_fleets
    );
}

fn assert_slice3_resources_present(
    world: &bevy_ecs::prelude::World,
    catalog: &BalanceCatalog,
    label: &str,
) {
    let soc_cfg = world.get_resource::<SocietySolverConfig>().unwrap_or_else(|| panic!("{label}: missing SocietySolverConfig"));
    let mac_cfg = world.get_resource::<MacroSolverConfig>().unwrap_or_else(|| panic!("{label}: missing MacroSolverConfig"));
    let gov_cfg = world.get_resource::<GovernanceSolverConfig>().unwrap_or_else(|| panic!("{label}: missing GovernanceSolverConfig"));
    assert!(world.contains_resource::<OperatingPermitTable>(), "{label}: missing OperatingPermitTable");
    assert!(world.contains_resource::<SubOrgDivergenceState>(), "{label}: missing SubOrgDivergenceState");
    assert!(world.contains_resource::<NationOrgRollups>(), "{label}: missing NationOrgRollups");
    assert_eq!(soc_cfg.presets.len(), catalog.presets.len(), "{label}: society presets mismatch");
    assert_eq!(mac_cfg.presets.len(), catalog.presets.len(), "{label}: macro presets mismatch");
    assert_eq!(gov_cfg.candidate_presets.len(), 21, "{label}: expected 21 governance candidate archetypes");
}

fn assert_post_step_invariants(world: &mut bevy_ecs::prelude::World, label: &str) {
    let mut expected_rollups: HashMap<OrganisationId, Box<CohortGrid>> = HashMap::new();
    for (econ, soc) in world.query::<(&NodeEconomy, &NodeSociety)>().iter(world) {
        soc.cohort.validate_invariants().unwrap_or_else(|e| panic!("{label}: cohort invariant violation: {e}"));
        for &c in &econ.household_cash.by_wealth_bucket {
            assert!(c.is_finite() && c >= 0.0, "{label}: invalid household cash {c}");
        }
        if soc.cohort.total_headcount() > 0
            && let Some(oid) = soc.sovereign_org_id
        {
            expected_rollups.entry(oid).or_insert_with(CohortGrid::boxed_zero).add_assign_exact(&soc.cohort);
        }
    }

    let rollups = world.resource::<NationOrgRollups>();
    assert_eq!(rollups.by_org.len(), expected_rollups.len(), "{label}: rollup org count mismatch");
    for (oid, expected) in &expected_rollups {
        let actual = rollups.by_org.get(oid).unwrap_or_else(|| panic!("{label}: missing rollup for {oid:?}"));
        assert_eq!(actual.cells, expected.cells, "{label}: cohort rollup drift for {oid:?}");
    }

    for org in world.query::<&Organisation>().iter(world) {
        org.priorities.validate_normalized().unwrap_or_else(|e| panic!("{label}: org {} priorities invalid: {e}", org.name));
        assert!(org.ledger.cash_balance.is_finite(), "{label}: org {} non-finite cash", org.name);
        assert!(org.ledger.debt_balance.is_finite() && org.ledger.debt_balance >= 0.0, "{label}: org {} invalid debt", org.name);
        assert!(org.ledger.credit_limit.is_finite() && org.ledger.credit_limit >= 0.0, "{label}: org {} invalid credit_limit", org.name);
    }
    for agent in world.query::<&Agent>().iter(world) {
        assert!(agent.ledger.cash_balance.is_finite(), "{label}: agent {} non-finite cash", agent.name);
        assert!(agent.ledger.debt_balance.is_finite() && agent.ledger.debt_balance >= 0.0, "{label}: agent {} invalid debt", agent.name);
        assert!(agent.ledger.credit_limit.is_finite() && agent.ledger.credit_limit >= 0.0, "{label}: agent {} invalid credit_limit", agent.name);
    }
}

fn step_slice3_days(world: &mut bevy_ecs::prelude::World, days: u32, label: &str) -> (f64, f64, f64) {
    let mut last_cpi = 0.0;
    let mut last_r = 0.0;
    let mut last_unemp = 0.0;
    for d in 0..days {
        let soc = step_daily_society(world).unwrap_or_else(|e| panic!("{label} day {d} society: {e}"));
        let mac = step_daily_macro(world).unwrap_or_else(|e| panic!("{label} day {d} macro: {e}"));
        let _gov = step_daily_governance(world).unwrap_or_else(|e| panic!("{label} day {d} governance: {e}"));
        assert!(soc.total_population > 0, "{label} day {d}: zero population");
        assert!(mac.cpi.is_finite() && mac.cpi > 0.0, "{label} day {d}: invalid CPI {}", mac.cpi);
        assert!(mac.global_base_rate.is_finite() && mac.global_base_rate > 0.0, "{label} day {d}: invalid r_base");
        last_cpi = mac.cpi;
        last_r = mac.global_base_rate;
        last_unemp = mac.unemployment_rate;
    }
    (last_cpi, last_r, last_unemp)
}

#[test]
fn micro_earth_slice3_solver_stepping_1d_and_30d() {
    let catalog = BalanceCatalog::load_embedded(TrialStage::Trial1a).expect("load catalog");
    let (_, mut world) = build_and_hydrate_micro_earth(TrialStage::Trial1a).expect("hydrate");
    assert_slice3_resources_present(&world, &catalog, "micro-init");
    assert_post_step_invariants(&mut world, "micro-init");

    let (cpi_1d, r_1d, u_1d) = step_slice3_days(&mut world, 1, "micro-1d");
    assert_post_step_invariants(&mut world, "micro-1d");
    println!("micro 1d: cpi={cpi_1d:.4} r_base={r_1d:.4} unemp={u_1d:.4}");

    let (cpi_30d, r_30d, u_30d) = step_slice3_days(&mut world, 29, "micro-30d");
    assert_post_step_invariants(&mut world, "micro-30d");
    println!("micro 30d: cpi={cpi_30d:.4} r_base={r_30d:.4} unemp={u_30d:.4}");

    assert!((0.25..=4.0).contains(&cpi_30d), "micro 30d cpi out of bounds: {cpi_30d}");
}

#[test]
fn earth_32k_slice3_solver_stepping_1d() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/seeds");
    let bundle = load_earth_32k_bundle(
        &base.join("earth_32000.soseed"),
        &base.join("earth_32000_trial1.soworld"),
        &base.join("earth_countries.ron"),
    )
    .expect("load real Earth-32k bundle");
    let catalog = BalanceCatalog::load_embedded(TrialStage::Trial1a).expect("load catalog");
    let mut world = hydrate_earth_32k_world(&bundle, &catalog).expect("hydrate real Earth-32k");
    assert_slice3_resources_present(&world, &catalog, "earth32k-init");
    assert_post_step_invariants(&mut world, "earth32k-init");

    let (cpi_1d, r_1d, u_1d) = step_slice3_days(&mut world, 1, "earth32k-1d");
    assert_post_step_invariants(&mut world, "earth32k-1d");
    println!("earth32k 1d: cpi={cpi_1d:.4} r_base={r_1d:.4} unemp={u_1d:.4}");
    assert!((0.25..=4.0).contains(&cpi_1d), "earth32k 1d cpi out of bounds: {cpi_1d}");

    let (usa_ledger, seat_agent_id) = {
        let usa = world
            .query::<&Organisation>()
            .iter(&world)
            .find(|o| o.iso_code == Some(*b"USA"))
            .expect("USA org");
        (usa.ledger, usa.governance.seats[0].occupant.expect("USA exec occupant"))
    };
    assert!(usa_ledger.cash_balance > 0.0, "USA cash must stay positive: {}", usa_ledger.cash_balance);
    assert!(usa_ledger.credit_limit >= usa_ledger.debt_balance, "USA credit_limit >= debt");
    assert!(usa_ledger.cash_balance < 1.0e11, "USA cash must be on CREDIT_PER_USD scale");
    let seat_agent = world
        .query::<&Agent>()
        .iter(&world)
        .find(|a| a.id == seat_agent_id)
        .expect("USA exec agent");
    assert_eq!(seat_agent.name, "USA Head of State");
    println!(
        "USA day1: cash={:.2} debt={:.2} cred={:.2} exec={}",
        usa_ledger.cash_balance, usa_ledger.debt_balance, usa_ledger.credit_limit, seat_agent.name
    );

    let org_names: HashMap<OrganisationId, String> = world
        .query::<&Organisation>()
        .iter(&world)
        .map(|o| (o.id, o.name.clone()))
        .collect();
    let div = world.resource::<SubOrgDivergenceState>();
    assert_eq!(div.by_org.len(), 36, "expected 36 SubOrgDivergenceState entries, got {}", div.by_org.len());
    let (mut loyal_count, mut tense_count, mut frictional_count) = (0usize, 0usize, 0usize);
    let mut max_score = 0.0_f32;
    let mut min_score = 1.0_f32;
    for (oid, rec) in &div.by_org {
        let s = rec.divergence_score;
        max_score = max_score.max(s);
        min_score = min_score.min(s);
        match rec.status {
            DivergenceStatus::Frictional => frictional_count += 1,
            DivergenceStatus::Loyal if s >= 0.35 => tense_count += 1,
            DivergenceStatus::Loyal => loyal_count += 1,
            DivergenceStatus::Autonomous => {}
        }
        println!("  suborg [{:?}] {} score={s:.4} status={:?}", oid.0, org_names[oid], rec.status);
    }
    println!(
        "suborg divergence summary: total={} loyal={loyal_count} tense={tense_count} frictional={frictional_count} min={min_score:.4} max={max_score:.4}",
        div.by_org.len()
    );
    assert!(max_score > 0.35, "expected max divergence > 0.35, got {max_score}");
    assert!(frictional_count >= 1, "expected >= 1 frictional SubOrg, got {frictional_count}");
    assert!(loyal_count >= 15, "expected >= 15 loyal SubOrgs, got {loyal_count}");
}
