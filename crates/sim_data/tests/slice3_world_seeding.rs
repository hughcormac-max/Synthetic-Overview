//! Hermetic Slice 3 society-seeding invariants for both `micro-earth` (320 nodes)
//! and real `earth-32k` (`SOEARTH1` + `SOWORLD1` + `earth_countries.ron`).

use std::collections::{HashMap, HashSet};
use std::path::Path;

use sim_core::{
    Agent, AgentId, AssetStack, CohortAxis, CommodityId, CommodityTier, NodeEconomy, NodeSociety,
    Organisation, OrganisationId, OrganisationKind, ResourceCategory, ScalarFleetPool,
    SelectorSource, TrialStage, compute_world_state_hash,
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

    // Verify all SubOrg parents reference existing NationStates.
    for org in world.query::<&Organisation>().iter(world) {
        if let Some(pid) = org.parent_org_id {
            assert_eq!(org_kinds.get(&pid), Some(&OrganisationKind::NationState), "{label}: invalid SubOrg parent {pid:?}");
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

    // Verify non-state AssetStack & ScalarFleetPool ownership and equity sums.
    let mut non_state_stacks = 0usize;
    let mut stack_count = 0usize;
    let mut seen_non_state_owners = HashSet::new();
    for stack in world.query::<&AssetStack>().iter(world) {
        stack_count += 1;
        let eq_sum: f64 = stack.equity_shares.iter().map(|(_, w)| *w).sum();
        assert!((eq_sum - 1.0).abs() <= 1.0e-6, "{label}: stack {:?} equity sum {eq_sum}", stack.id);
        if let Some(&kind) = org_kinds.get(&stack.key.owner_org_id)
            && matches!(kind, OrganisationKind::Megacorp | OrganisationKind::JointVenture)
        {
            non_state_stacks += 1;
            seen_non_state_owners.insert(stack.key.owner_org_id);
        }
    }
    let indexed: usize = world.query::<&NodeEconomy>().iter(world).map(|e| e.assets.len()).sum();
    assert_eq!(indexed, stack_count, "{label}: NodeEconomy.assets mismatch");
    assert!(!seen_non_state_owners.is_empty(), "{label}: no non-state AssetStack owners");

    let mut non_state_fleets = 0usize;
    for pool in world.query::<&ScalarFleetPool>().iter(world) {
        let eq_sum: f64 = pool.equity_shares.iter().map(|(_, w)| *w).sum();
        assert!((eq_sum - 1.0).abs() <= 1.0e-6, "{label}: fleet {:?} equity sum {eq_sum}", pool.id);
        if matches!(org_kinds.get(&pool.owner_org_id), Some(OrganisationKind::Megacorp | OrganisationKind::JointVenture)) {
            non_state_fleets += 1;
        }
    }

    let interlocking_agents = seat_counts.values().filter(|&&c| c >= 2).count();
    SocietyStats { nations, megacorps, jvs, suborgs, interlocking_agents, non_state_stacks, non_state_fleets }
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
    assert_eq!(stats.suborgs, 4, "expected 4 SubOrgs");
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
