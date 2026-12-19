//! Deterministic Node-Primary `CohortGrid` society solver: daily `(Sector, Qualification)`
//! labor allocation, `StackStaffingCache`, hiring/layoff transfers, monthly demographic
//! evolution, and exact additive `Nation-Org` roll-ups.

mod demographics;
mod labor;
mod rollups;
mod scratch;

use std::collections::{BTreeMap, HashMap};

use bevy_ecs::prelude::{Resource, World};
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

use crate::assets::ClassAArchetype;
use crate::society::{CohortGrid, Qualification, Sector};
use crate::types::{AssetPresetId, AssetStackId, OrganisationId, SimError};

use demographics::run_monthly_demographics_pass;
use labor::{refresh_node_sector_imbalance, run_daily_labor_pass};
use rollups::{rebuild_rollups_in_place, summarize_society_world};
use scratch::extract_society_world;

pub use rollups::rebuild_nation_org_rollups;
pub use scratch::SocietySolverScratch;

/// Single qualification labor demand entry required per unit of a Class A preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SocietyLaborDemand {
    pub qualification: Qualification,
    pub count: u32,
}

/// Minimal pure-`sim_core` projection of an asset preset required by the society labor solver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SocietyPresetSpec {
    pub preset_id: AssetPresetId,
    pub archetype: ClassAArchetype,
    pub sector: Sector,
    pub labor: SmallVec<[SocietyLaborDemand; 5]>,
}

/// Zero-I/O ECS configuration resource driving `step_daily_society` and `step_monthly_demographics`.
#[derive(Resource, Debug, Clone)]
pub struct SocietySolverConfig {
    pub current_day: u64,
    pub monthly_cadence_days: u64,
    pub annual_birth_rate: f64,
    pub annual_death_rate: f64,
    pub presets: HashMap<AssetPresetId, SocietyPresetSpec>,
}

impl Default for SocietySolverConfig {
    fn default() -> Self {
        Self {
            current_day: 0,
            monthly_cadence_days: 30,
            annual_birth_rate: 0.0115,
            annual_death_rate: 0.0095,
            presets: HashMap::new(),
        }
    }
}

/// Exact element-wise additive `CohortGrid` roll-up per sovereign `OrganisationId`.
#[derive(Resource, Debug, Clone, Default)]
pub struct NationOrgRollups {
    pub by_org: BTreeMap<OrganisationId, Box<CohortGrid>>,
}

/// Deterministic daily/monthly summary emitted and inserted as an ECS resource by `society_solver`.
#[derive(Resource, Debug, Clone, PartialEq, Default)]
pub struct SocietyStepSummary {
    pub day: u64,
    pub total_population: u64,
    pub total_employed: u64,
    pub total_unemployed: u64,
    pub unemployment_rate: f64,
    pub births_this_step: u64,
    pub deaths_this_step: u64,
    pub active_nodes: u32,
    pub nation_rollup_count: u32,
    pub mean_staffing_ratio: f64,
    pub mean_unrest: f64,
    pub mean_cohesion: f64,
}

/// Per-stack live labor staffing ratio cache populated every daily society tick (`0.0..=1.0`).
#[derive(Resource, Debug, Clone, Default)]
pub struct StackStaffingCache {
    pub by_stack: BTreeMap<AssetStackId, f32>,
}

/// Advances all inhabited non-`Hydrospheric` surface nodes through one deterministic daily
/// society step: labor matching, `StackStaffingCache` recording, daily hiring/layoffs,
/// local social index updates, monthly demographic evolution on cadence, and `NationOrgRollups`.
pub fn step_daily_society(world: &mut World) -> Result<SocietyStepSummary, SimError> {
    let mut config = world
        .remove_resource::<SocietySolverConfig>()
        .unwrap_or_default();
    let mut scratch = world
        .remove_resource::<SocietySolverScratch>()
        .unwrap_or_default();
    let mut staffing_cache = world
        .remove_resource::<StackStaffingCache>()
        .unwrap_or_default();
    let mut rollups = world
        .remove_resource::<NationOrgRollups>()
        .unwrap_or_default();

    let result = run_daily_society_step(
        world,
        &mut config,
        &mut scratch,
        &mut staffing_cache,
        &mut rollups,
    );

    world.insert_resource(config);
    world.insert_resource(scratch);
    world.insert_resource(staffing_cache);
    world.insert_resource(rollups);
    if let Ok(ref summary) = result {
        world.insert_resource(summary.clone());
    }
    result
}

/// Runs one explicit monthly demographic evolution pass across all inhabited non-`Hydrospheric`
/// nodes, rebuilds `NationOrgRollups`, and inserts `SocietyStepSummary`.
pub fn step_monthly_demographics(world: &mut World) -> Result<SocietyStepSummary, SimError> {
    let config = world
        .remove_resource::<SocietySolverConfig>()
        .unwrap_or_default();
    let mut scratch = world
        .remove_resource::<SocietySolverScratch>()
        .unwrap_or_default();
    let mut rollups = world
        .remove_resource::<NationOrgRollups>()
        .unwrap_or_default();

    let result = run_standalone_monthly_step(world, &config, &mut scratch, &mut rollups);

    world.insert_resource(config);
    world.insert_resource(scratch);
    world.insert_resource(rollups);
    if let Ok(ref summary) = result {
        world.insert_resource(summary.clone());
    }
    result
}

fn validate_config(config: &SocietySolverConfig) -> Result<(), SimError> {
    if config.monthly_cadence_days == 0 {
        return Err(SimError::NegativeOrNonFiniteValue("monthly_cadence_days"));
    }
    if !config.annual_birth_rate.is_finite() || config.annual_birth_rate < 0.0 {
        return Err(SimError::NegativeOrNonFiniteValue("annual_birth_rate"));
    }
    if !config.annual_death_rate.is_finite() || config.annual_death_rate < 0.0 {
        return Err(SimError::NegativeOrNonFiniteValue("annual_death_rate"));
    }
    Ok(())
}

fn run_daily_society_step(
    world: &mut World,
    config: &mut SocietySolverConfig,
    scratch: &mut SocietySolverScratch,
    staffing_cache: &mut StackStaffingCache,
    rollups: &mut NationOrgRollups,
) -> Result<SocietyStepSummary, SimError> {
    validate_config(config)?;
    let day = config.current_day;

    extract_society_world(world, scratch);
    let labor_stats = run_daily_labor_pass(world, config, scratch, staffing_cache)?;

    let (births, deaths) = if (day + 1).is_multiple_of(config.monthly_cadence_days) {
        run_monthly_demographics_pass(world, config, scratch)?
    } else {
        (0, 0)
    };

    let rollup_count = rebuild_rollups_in_place(world, rollups, &mut scratch.rollup_order)?;
    let summary = summarize_society_world(
        world,
        scratch,
        day,
        births,
        deaths,
        rollup_count,
        labor_stats.mean_staffing_ratio,
    );

    config.current_day = config.current_day.saturating_add(1);
    Ok(summary)
}

fn run_standalone_monthly_step(
    world: &mut World,
    config: &SocietySolverConfig,
    scratch: &mut SocietySolverScratch,
    rollups: &mut NationOrgRollups,
) -> Result<SocietyStepSummary, SimError> {
    validate_config(config)?;
    let day = config.current_day;

    extract_society_world(world, scratch);
    refresh_node_sector_imbalance(world, config, scratch);
    let (births, deaths) = run_monthly_demographics_pass(world, config, scratch)?;
    let rollup_count = rebuild_rollups_in_place(world, rollups, &mut scratch.rollup_order)?;
    let summary = summarize_society_world(world, scratch, day, births, deaths, rollup_count, 1.0);
    Ok(summary)
}
