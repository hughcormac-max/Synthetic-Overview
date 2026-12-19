//! Client-only fixed 365-day rolling history ring buffers (zero ECS mutation).

use std::collections::{BTreeMap, VecDeque};

use sim_core::{OrganisationId, SurfaceNodeId};
use sim_data::EARTH_ID;

use crate::scene::SceneState;

/// Default rolling history horizon in daily steps.
pub const HISTORY_CAPACITY_DAYS: usize = 365;

/// Maximum number of tracked organisations and surface nodes kept in `HistoryStore`.
pub const HISTORY_MAX_TRACKED_ENTITIES: usize = 16;

/// Fixed-capacity ring buffer preserving oldest-to-newest sample order.
#[derive(Debug, Clone, PartialEq)]
pub struct RingSeries<T> {
    buf: Vec<T>,
    head: usize,
    len: usize,
    cap: usize,
}

impl<T> Default for RingSeries<T> {
    fn default() -> Self {
        Self::new(HISTORY_CAPACITY_DAYS)
    }
}

impl<T> RingSeries<T> {
    pub fn new(cap: usize) -> Self {
        let cap = cap.max(1);
        Self { buf: Vec::with_capacity(cap.min(64)), head: 0, len: 0, cap }
    }

    pub fn push(&mut self, value: T) {
        if self.buf.len() < self.cap {
            self.buf.push(value);
            self.len = self.buf.len();
            self.head = 0;
        } else {
            self.buf[self.head] = value;
            self.head = (self.head + 1) % self.cap;
            self.len = self.cap;
        }
    }

    pub const fn len(&self) -> usize { self.len }
    pub const fn is_empty(&self) -> bool { self.len == 0 }
    pub const fn capacity(&self) -> usize { self.cap }

    /// Iterates stored samples strictly from oldest to newest.
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        let (start, cap, len) = (if self.len < self.cap { 0 } else { self.head }, self.cap, self.len);
        (0..len).map(move |offset| &self.buf[(start + offset) % cap])
    }

    pub fn last(&self) -> Option<&T> {
        if self.len == 0 { return None; }
        let idx = if self.len < self.cap { self.len - 1 } else { (self.head + self.cap - 1) % self.cap };
        self.buf.get(idx)
    }

    pub fn first(&self) -> Option<&T> {
        if self.len == 0 { return None; }
        self.buf.get(if self.len < self.cap { 0 } else { self.head })
    }
}

impl RingSeries<f64> {
    /// Returns `last - first` across retained samples, or `None` when empty.
    pub fn delta(&self) -> Option<f64> {
        Some(*self.last()? - *self.first()?)
    }
}

/// Daily global macroeconomic and governance telemetry sample.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GlobalMacroSample {
    pub day: u64, pub grp: f64, pub cpi: f64, pub r_base: f64, pub unemp: f64,
    pub builds_queued: u32, pub welfare: f64, pub frictional_suborgs: u32, pub autonomous_suborgs: u32,
}

/// Daily organisation financial, demographic, and divergence sample.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct OrgHistorySample {
    pub day: u64, pub cash: f64, pub debt: f64, pub revenue: f64, pub net_profit: f64,
    pub pop: u64, pub divergence_score: f32,
}

/// Daily surface-node demographic, economic, stability, and utility sample.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct NodeHistorySample {
    pub day: u64, pub pop: u64, pub grp: f64, pub life_support: f32, pub consumer: f32,
    pub unrest: f32, pub power_fulfillment: f32, pub compute_fulfillment: f32,
}

/// Bounded client-side rolling history store (1 global + up to 16 orgs + up to 16 nodes).
#[derive(Debug, Clone, Default)]
pub struct HistoryStore {
    global: RingSeries<GlobalMacroSample>,
    last_global_epoch: Option<u64>,
    orgs: BTreeMap<OrganisationId, (Option<u64>, RingSeries<OrgHistorySample>)>,
    org_order: VecDeque<OrganisationId>,
    nodes: BTreeMap<SurfaceNodeId, (Option<u64>, RingSeries<NodeHistorySample>)>,
    node_order: VecDeque<SurfaceNodeId>,
}

impl HistoryStore {
    pub fn new() -> Self { Self::default() }
    pub fn global_series(&self) -> &RingSeries<GlobalMacroSample> { &self.global }
    pub fn org_series(&self, org_id: OrganisationId) -> Option<&RingSeries<OrgHistorySample>> { self.orgs.get(&org_id).map(|(_, s)| s) }
    pub fn node_series(&self, node_id: SurfaceNodeId) -> Option<&RingSeries<NodeHistorySample>> { self.nodes.get(&node_id).map(|(_, s)| s) }
    pub fn tracked_org_count(&self) -> usize { self.orgs.len() }
    pub fn tracked_node_count(&self) -> usize { self.nodes.len() }

    /// Samples global, active org, and active node on boot (epoch 0) and every `daily_step_epoch` bump.
    pub fn sample_if_needed(&mut self, scene: &SceneState, active_org: Option<OrganisationId>, active_node: Option<SurfaceNodeId>) {
        let epoch = scene.daily_step_epoch();
        if let Some(sample) = extract_global_sample(scene) { self.record_global(epoch, sample); }
        if let Some(org_id) = active_org && let Some(sample) = extract_org_sample(scene, org_id) {
            self.record_org(org_id, epoch, sample);
        }
        if let Some(node_id) = active_node && let Some(sample) = extract_node_sample(scene, node_id) {
            self.record_node(node_id, epoch, sample);
        }
    }

    pub fn record_global(&mut self, epoch: u64, sample: GlobalMacroSample) -> bool {
        if self.last_global_epoch == Some(epoch) { return false; }
        self.last_global_epoch = Some(epoch);
        self.global.push(sample);
        true
    }

    pub fn record_org(&mut self, org_id: OrganisationId, epoch: u64, sample: OrgHistorySample) -> bool {
        if self.orgs.get(&org_id).is_some_and(|(last, _)| *last == Some(epoch)) { return false; }
        touch_lru(&mut self.org_order, &mut self.orgs, org_id, HISTORY_MAX_TRACKED_ENTITIES);
        let entry = self.orgs.entry(org_id).or_insert_with(|| (None, RingSeries::default()));
        entry.0 = Some(epoch);
        entry.1.push(sample);
        true
    }

    pub fn record_node(&mut self, node_id: SurfaceNodeId, epoch: u64, sample: NodeHistorySample) -> bool {
        if self.nodes.get(&node_id).is_some_and(|(last, _)| *last == Some(epoch)) { return false; }
        touch_lru(&mut self.node_order, &mut self.nodes, node_id, HISTORY_MAX_TRACKED_ENTITIES);
        let entry = self.nodes.entry(node_id).or_insert_with(|| (None, RingSeries::default()));
        entry.0 = Some(epoch);
        entry.1.push(sample);
        true
    }
}

fn touch_lru<K: Copy + Ord, V>(order: &mut VecDeque<K>, map: &mut BTreeMap<K, V>, key: K, cap: usize) {
    if let Some(pos) = order.iter().position(|&k| k == key) { order.remove(pos); }
    order.push_back(key);
    while order.len() > cap {
        if let Some(evicted) = order.pop_front() { map.remove(&evicted); }
    }
}

fn extract_global_sample(scene: &SceneState) -> Option<GlobalMacroSample> {
    let (m_opt, g_opt) = (scene.earth_telemetry.macro_summary, scene.earth_telemetry.governance_summary);
    if m_opt.is_none() && g_opt.is_none() { return None; }
    let (m, g) = (m_opt.unwrap_or_default(), g_opt.unwrap_or_default());
    Some(GlobalMacroSample {
        day: m.day.max(g.day), grp: m.total_global_grp, cpi: m.cpi, r_base: m.global_base_rate,
        unemp: m.unemployment_rate, builds_queued: g.builds_queued, welfare: g.welfare_credits_disbursed,
        frictional_suborgs: g.frictional_suborgs, autonomous_suborgs: g.autonomous_suborgs,
    })
}

fn extract_org_sample(scene: &SceneState, org_id: OrganisationId) -> Option<OrgHistorySample> {
    let org = scene.earth_telemetry.orgs.iter().find(|o| o.id == org_id)?;
    let day = scene.earth_telemetry.macro_summary.map_or(scene.daily_step_epoch(), |m| m.day);
    Some(OrgHistorySample {
        day, cash: org.ledger.cash_balance, debt: org.ledger.debt_balance, revenue: org.revenue,
        net_profit: org.net_profit, pop: org.rollup_pop,
        divergence_score: org.divergence.map_or(0.0, |d| d.divergence_score),
    })
}

fn extract_node_sample(scene: &SceneState, node_id: SurfaceNodeId) -> Option<NodeHistorySample> {
    if node_id.body_id != EARTH_ID { return None; }
    let idx = node_id.node_index as usize;
    let cohort = scene.earth_telemetry.node_cohorts.get(idx)?;
    let log = scene.earth_telemetry.node_logistics.get(idx);
    let util = scene.earth_telemetry.utility_snapshots.get(idx);
    let day = scene.earth_telemetry.macro_summary.map_or(scene.daily_step_epoch(), |m| m.day);
    Some(NodeHistorySample {
        day, pop: cohort.total_pop, grp: cohort.local_grp,
        life_support: log.map_or(0.0, |l| l.life_support_fulfillment),
        consumer: log.map_or(0.0, |l| l.consumer_fulfillment), unrest: cohort.local_unrest,
        power_fulfillment: util.map_or(0.0, |u| u.power_fulfillment),
        compute_fulfillment: util.map_or(0.0, |u| u.compute_fulfillment),
    })
}
