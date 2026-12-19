//! Internal working structures, reusable scratch buffers, and sparse-reset DSU
//! used by `step_hourly_utilities`.

use std::collections::HashMap;

use bevy_ecs::prelude::{Entity, Resource};

use crate::assets::ClassAArchetype;
use crate::resources::CommodityId;
use crate::types::{AssetStackId, AstroNodeId, OrganisationId};
use crate::utility::{CommsLayer, PowerPriority, PowerSourceKind};

const FLAG_OCEAN: u8 = 1 << 0;
const FLAG_COASTAL: u8 = 1 << 1;
const FLAG_ACTIVE_POWER: u8 = 1 << 2;
const FLAG_GATEWAY: u8 = 1 << 3;

/// Compact dense per-node working record indexed by `node_index`.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct NodeWork {
    pub entity: Option<Entity>,
    pub solar_irradiance: f64,
    pub cos_zenith: f64,
    pub local_solar_hour: f64,
    pub wind_cf: f32,
    pub geo_pot: f32,
    pub hydro_pot: f32,
    pub flags: u8,
    pub sovereign: Option<OrganisationId>,
    pub grid_id: u32,
    pub power_gen_gw: f64,
    pub power_demand_gw: f64,
    pub power_served_gw: f64,
    pub storage_gwh: f64,
    pub storage_cap_gwh: f64,
    pub compute_gen: f64,
    pub compute_load: f64,
    pub compute_served: f64,
    pub layer_weights: [f64; 3],
}

impl NodeWork {
    pub const fn is_ocean(&self) -> bool {
        (self.flags & FLAG_OCEAN) != 0
    }
    pub const fn is_coastal(&self) -> bool {
        (self.flags & FLAG_COASTAL) != 0
    }
    pub const fn has_active_power(&self) -> bool {
        (self.flags & FLAG_ACTIVE_POWER) != 0
    }
    pub const fn has_gateway(&self) -> bool {
        (self.flags & FLAG_GATEWAY) != 0
    }
    pub const fn set_ocean(&mut self, v: bool) {
        if v { self.flags |= FLAG_OCEAN; } else { self.flags &= !FLAG_OCEAN; }
    }
    pub const fn set_coastal(&mut self, v: bool) {
        if v { self.flags |= FLAG_COASTAL; } else { self.flags &= !FLAG_COASTAL; }
    }
    pub const fn set_active_power(&mut self, v: bool) {
        if v { self.flags |= FLAG_ACTIVE_POWER; } else { self.flags &= !FLAG_ACTIVE_POWER; }
    }
    pub const fn set_gateway(&mut self, v: bool) {
        if v { self.flags |= FLAG_GATEWAY; } else { self.flags &= !FLAG_GATEWAY; }
    }
}

/// Compact working record for one `AssetStack` participating in the current hourly solve.
#[derive(Debug, Clone, Copy)]
pub(super) struct StackWork {
    pub entity: Entity,
    pub id: AssetStackId,
    pub body_id: AstroNodeId,
    pub node_idx: usize,
    pub archetype: ClassAArchetype,
    pub owner_org_id: OrganisationId,
    pub comms_layer: CommsLayer,
    pub count: u32,
    pub health: f64,
    pub prev_util: f64,
    pub prev_compute_fulfillment: f64,
    pub stored_energy_gwh: f64,
    pub is_network_gateway: bool,
    pub output_rate: f64,
    pub power_draw_gw: f64,
    pub power_priority: PowerPriority,
    pub applies_diurnal_curve: bool,
    pub local_compute_gen: f64,
    pub local_compute_load: f64,
    pub exportable_compute: bool,
    pub power_source: Option<PowerSourceKind>,
    pub ocean_adjacency_bonus: f64,
    pub storage_round_trip_eta: f64,
    pub demand_gw: f64,
    pub power_fulfillment: f64,
    pub avail_compute_gen: f64,
    pub compute_demand: f64,
    pub compute_deficit: f64,
    pub export_surplus: f64,
    pub compute_used: f64,
    pub compute_fulfillment: f64,
    pub next_util: f64,
}

/// Disjoint-set union with O(touched) sparse reset so per-org/per-enclave solves stay O(active).
#[derive(Debug, Default)]
pub(super) struct SparseDsu {
    parent: Vec<u32>,
    touched: Vec<u32>,
    is_touched: Vec<bool>,
}

impl SparseDsu {
    pub fn ensure_len(&mut self, len: usize) {
        if self.parent.len() < len {
            let old = self.parent.len();
            self.parent.reserve(len - old);
            for i in old..len {
                self.parent.push(i as u32);
            }
            self.is_touched.resize(len, false);
        }
    }

    pub fn reset_touched(&mut self) {
        for &u in &self.touched {
            let idx = u as usize;
            self.parent[idx] = u;
            self.is_touched[idx] = false;
        }
        self.touched.clear();
    }

    fn touch(&mut self, x: u32) {
        let idx = x as usize;
        if !self.is_touched[idx] {
            self.is_touched[idx] = true;
            self.touched.push(x);
        }
    }

    pub fn find(&mut self, x: u32) -> u32 {
        let mut root = x;
        while self.parent[root as usize] != root {
            root = self.parent[root as usize];
        }
        let mut cur = x;
        while self.parent[cur as usize] != root {
            let next = self.parent[cur as usize];
            self.touch(cur);
            self.parent[cur as usize] = root;
            cur = next;
        }
        root
    }

    /// Unions `a` and `b`, deterministically keeping the smaller root index.
    pub fn union(&mut self, a: u32, b: u32) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra == rb {
            return;
        }
        let (lo, hi) = if ra < rb { (ra, rb) } else { (rb, ra) };
        self.touch(hi);
        self.parent[hi as usize] = lo;
    }
}

/// Reusable scratch resource avoiding per-hour heap allocations on 32k Earth ticks.
#[derive(Resource, Debug, Default)]
pub(crate) struct UtilitySolverScratch {
    pub body_nodes: HashMap<AstroNodeId, Vec<NodeWork>>,
    pub stacks: Vec<StackWork>,
    pub dsu: SparseDsu,
    pub fuel_pool: HashMap<(AstroNodeId, usize, CommodityId), f64>,
    pub fuel_burned: HashMap<(AstroNodeId, usize, CommodityId), f64>,
}

impl UtilitySolverScratch {
    pub fn begin_step(&mut self) {
        self.stacks.clear();
        self.dsu.reset_touched();
        self.fuel_pool.clear();
        self.fuel_burned.clear();
    }
}
