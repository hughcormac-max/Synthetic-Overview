//! Zero-I/O soak telemetry contracts, tiered acceptance bounds, and canonical
//! deterministic FNV-1a world state hashing.

use bevy_ecs::prelude::World;
use serde::{Deserialize, Serialize};

use crate::assets::{AssetStack, ScalarFleetPool};
use crate::clock::SimClock;
use crate::governance::Organisation;
use crate::logistics::SurfaceLogisticsGraph;
use crate::society::Agent;
use crate::world::{AstroNode, AstroPosition, NodeEconomy, NodeSociety, NodeSpatial};

/// Active Earth Trial-1 slice verification gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum SliceGate {
    #[default]
    Slice0Contract,
    Slice1Utility30d,
    Slice2Logistics365d,
    Slice3Equilibrium5yr,
}

/// Tiered hard-fail conservation/determinism invariants and balanced equilibrium bounds.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SoakAcceptanceBounds {
    pub max_power_residual_gw: f64,
    pub max_compute_overuse: f64,
    pub max_mass_residual_kt: f64,
    pub require_exact_determinism: bool,
    pub require_zero_cohort_drift: bool,
    pub require_zero_airgap_leaks: bool,
    pub min_weighted_power_fulfillment: f64,
    pub min_p0_power_fulfillment: f64,
    pub min_life_support_fulfillment: f64,
    pub price_ratio_min: f64,
    pub price_ratio_max: f64,
    pub settling_days: u32,
    pub max_pop_drift_frac: f64,
    pub max_cpi_annual_drift_frac: f64,
    pub max_unemployment_rate: f64,
}

impl Default for SoakAcceptanceBounds {
    fn default() -> Self {
        Self {
            max_power_residual_gw: 1.0e-9,
            max_compute_overuse: 1.0e-9,
            max_mass_residual_kt: 1.0e-6,
            require_exact_determinism: true,
            require_zero_cohort_drift: true,
            require_zero_airgap_leaks: true,
            min_weighted_power_fulfillment: 0.92,
            min_p0_power_fulfillment: 0.99,
            min_life_support_fulfillment: 0.95,
            price_ratio_min: 0.40,
            price_ratio_max: 2.50,
            settling_days: 30,
            max_pop_drift_frac: 0.05,
            max_cpi_annual_drift_frac: 0.15,
            max_unemployment_rate: 0.25,
        }
    }
}

/// Outcome of a single hard-fail or equilibrium invariant evaluation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InvariantCheckResult {
    pub name: String,
    pub passed: bool,
    pub observed: String,
    pub bound: String,
}

/// Compact per-day telemetry snapshot recorded during a headless soak run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SoakStepMetrics {
    pub day: u32,
    pub sim_time_sec: f64,
    pub state_hash: u64,
    pub max_power_residual_gw: f64,
    pub max_compute_overuse: f64,
    pub mass_residual_kt: f64,
    pub weighted_power_fulfillment: f64,
    pub p0_power_fulfillment: f64,
    pub life_support_fulfillment: f64,
    pub median_price_ratio: f64,
    pub total_population: u64,
    pub unemployment_rate: f64,
}

/// Summary report emitted by a headless soak run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SoakReport {
    pub fixture_name: String,
    pub profile_name: String,
    pub slice_gate: SliceGate,
    pub days_run: u32,
    pub elapsed_ms: f64,
    pub final_state_hash: u64,
    pub replay_state_hash: Option<u64>,
    pub checks: Vec<InvariantCheckResult>,
    pub daily_metrics: Vec<SoakStepMetrics>,
}

impl SoakReport {
    /// Returns `true` if every recorded invariant check passed.
    pub fn all_passed(&self) -> bool {
        self.checks.iter().all(|c| c.passed)
    }
}

struct Hasher64(u64);

impl Hasher64 {
    const fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn write_bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
    }

    fn write_u64(&mut self, val: u64) {
        self.write_bytes(&val.to_le_bytes());
    }

    fn write_u32(&mut self, val: u32) {
        self.write_bytes(&val.to_le_bytes());
    }

    fn write_u16(&mut self, val: u16) {
        self.write_bytes(&val.to_le_bytes());
    }

    fn write_f64(&mut self, val: f64) {
        let normalized = if val == 0.0 { 0.0 } else { val };
        self.write_u64(normalized.to_bits());
    }

    fn write_f32(&mut self, val: f32) {
        let normalized = if val == 0.0 { 0.0 } else { val };
        self.write_u32(normalized.to_bits());
    }
}

/// Computes a canonical, ECS-spawn-order-independent FNV-1a 64-bit hash over world state.
pub fn compute_world_state_hash(world: &mut World) -> u64 {
    let mut h = Hasher64::new();

    if let Some(clock) = world.get_resource::<SimClock>() {
        h.write_f64(clock.sim_time_sec);
        h.write_f64(clock.time_scale);
        h.write_bytes(&[u8::from(clock.paused)]);
    }

    hash_astro_nodes(world, &mut h);
    hash_surface_nodes(world, &mut h);
    hash_asset_stacks(world, &mut h);
    hash_fleet_pools(world, &mut h);
    hash_organisations(world, &mut h);
    hash_agents(world, &mut h);
    hash_logistics(world, &mut h);
    h.0
}

fn hash_astro_nodes(world: &mut World, h: &mut Hasher64) {
    let mut rows = Vec::new();
    let mut q = world.query::<(&AstroNode, &AstroPosition)>();
    for (node, pos) in q.iter(world) {
        rows.push((node.id, *pos));
    }
    rows.sort_by_key(|r| r.0);
    for (id, pos) in rows {
        h.write_u16(id.0);
        h.write_f64(pos.heliocentric_km.x);
        h.write_f64(pos.heliocentric_km.y);
        h.write_f64(pos.heliocentric_km.z);
        h.write_f64(pos.velocity_km_s.x);
        h.write_f64(pos.velocity_km_s.y);
        h.write_f64(pos.velocity_km_s.z);
        h.write_f64(pos.spin_angle_rad);
    }
}

fn hash_surface_nodes(world: &mut World, h: &mut Hasher64) {
    hash_node_economies(world, h);
    hash_node_societies(world, h);
}

fn hash_node_economies(world: &mut World, h: &mut Hasher64) {
    let mut econ_rows = Vec::new();
    let mut q_e = world.query::<(&NodeSpatial, &NodeEconomy)>();
    for (spatial, econ) in q_e.iter(world) {
        econ_rows.push((spatial.id, econ));
    }
    econ_rows.sort_by_key(|r| r.0);
    for (id, econ) in econ_rows {
        h.write_u16(id.body_id.0);
        h.write_u32(id.node_index);
        let has_stock = econ.stockpiles.cells.iter().flatten().any(|c| {
            c.current_kt != 0.0
                || c.incoming_in_transit_kt != 0.0
                || c.potential_spot != 0.0
                || c.potential_pipeline != 0.0
        });
        h.write_bytes(&[u8::from(has_stock)]);
        if has_stock {
            for row in &econ.stockpiles.cells {
                for cell in row {
                    h.write_f64(cell.current_kt);
                    h.write_f64(cell.incoming_in_transit_kt);
                    h.write_f64(cell.potential_spot);
                    h.write_f64(cell.potential_pipeline);
                }
            }
        }
        for cash in econ.household_cash.by_wealth_bucket {
            h.write_f64(cash);
        }
    }
}

fn hash_node_societies(world: &mut World, h: &mut Hasher64) {
    let mut soc_rows = Vec::new();
    let mut q_s = world.query::<(&NodeSpatial, &NodeSociety)>();
    for (spatial, soc) in q_s.iter(world) {
        soc_rows.push((spatial.id, soc));
    }
    soc_rows.sort_by_key(|r| r.0);
    for (id, soc) in soc_rows {
        h.write_u16(id.body_id.0);
        h.write_u32(id.node_index);
        h.write_u32(soc.sovereign_org_id.map_or(u32::MAX, |o| o.0));
        let has_pop = soc.cohort.total_headcount() > 0;
        h.write_bytes(&[u8::from(has_pop)]);
        if has_pop {
            for &c in &soc.cohort.cells {
                h.write_u64(c);
            }
        }
    }
}

fn hash_asset_stacks(world: &mut World, h: &mut Hasher64) {
    let mut rows = Vec::new();
    let mut q = world.query::<&AssetStack>();
    for stack in q.iter(world) {
        rows.push((stack.id, stack));
    }
    rows.sort_by_key(|r| r.0);
    for (id, stack) in rows {
        h.write_u32(id.0);
        h.write_u32(stack.count);
        h.write_f32(stack.avg_condition_health);
        h.write_f32(stack.utilization);
        h.write_f32(stack.power_fulfillment);
        h.write_f32(stack.compute_fulfillment);
        h.write_f64(stack.stored_energy_gwh);
        h.write_f64(stack.equipment_stock);
    }
}

fn hash_fleet_pools(world: &mut World, h: &mut Hasher64) {
    let mut rows = Vec::new();
    let mut q = world.query::<&ScalarFleetPool>();
    for pool in q.iter(world) {
        rows.push((pool.id, pool));
    }
    rows.sort_by_key(|r| r.0);
    for (id, pool) in rows {
        h.write_u32(id.0);
        h.write_f64(pool.capacity_kt_km_day);
        h.write_f64(pool.locked_by_stalled_kt_km_day);
    }
}

fn hash_organisations(world: &mut World, h: &mut Hasher64) {
    let mut rows = Vec::new();
    let mut q = world.query::<&Organisation>();
    for org in q.iter(world) {
        rows.push((org.id, org));
    }
    rows.sort_by_key(|r| r.0);
    for (id, org) in rows {
        h.write_u32(id.0);
        h.write_f64(org.ledger.cash_balance);
        h.write_f64(org.ledger.debt_balance);
        h.write_f64(org.ledger.credit_limit);
        h.write_f32(org.rent_seeking);
    }
}

fn hash_agents(world: &mut World, h: &mut Hasher64) {
    let mut rows = Vec::new();
    let mut q = world.query::<&Agent>();
    for agent in q.iter(world) {
        rows.push((agent.id, agent));
    }
    rows.sort_by_key(|r| r.0);
    for (id, agent) in rows {
        h.write_u32(id.0);
        h.write_u16(agent.home_node.body_id.0);
        h.write_u32(agent.home_node.node_index);
        h.write_f64(agent.ledger.cash_balance);
    }
}

fn hash_logistics(world: &mut World, h: &mut Hasher64) {
    let Some(graph) = world.get_resource::<SurfaceLogisticsGraph>() else {
        return;
    };

    let mut corridors: Vec<_> = graph.corridors.iter().collect();
    corridors.sort_by_key(|c| c.id);
    for c in corridors {
        h.write_u32(c.id.0);
        h.write_f64(c.distance_km);
        h.write_u32(c.delay_days);
        for &(day, batch) in &c.in_transit {
            h.write_u64(day);
            h.write_bytes(&[batch.commodity.category as u8, batch.commodity.tier as u8]);
            h.write_f64(batch.mass_kt);
        }
    }

    let mut chokepoints: Vec<_> = graph.chokepoints.iter().collect();
    chokepoints.sort_by_key(|cp| cp.id);
    for cp in chokepoints {
        h.write_u16(cp.id.0);
        h.write_bytes(&[cp.status as u8, u8::from(cp.injected_synthetic_edge)]);
        h.write_u32(cp.gated_edges.len() as u32);
    }

    let mut stalled: Vec<_> = graph.stalled_cargo.iter().collect();
    stalled.sort_by_key(|(k, _)| *k);
    for (k, entry) in stalled {
        h.write_u32(k.corridor_id.0);
        h.write_u32(k.last_unblocked_node.node_index);
        h.write_u64(entry.stalled_since_day);
        for batch in &entry.batches {
            h.write_f64(batch.mass_kt);
        }
    }
}
