//! Daily `(Sector, Qualification)` labor allocation, `StackStaffingCache` updates,
//! gentle hiring/layoff transfers on `EmploymentStatus`, and local social indices.

use bevy_ecs::prelude::World;

use crate::society::{CohortAxis, CohortGrid, EmploymentStatus, Qualification, Sector};
use crate::types::SimError;
use crate::world::NodeSociety;

use super::scratch::{SocietyNodeWork, SocietySolverScratch, SocietyStackWork};
use super::{SocietySolverConfig, StackStaffingCache};

const DAILY_HIRE_LAYOFF_RATE: f64 = 0.05;
const MIN_TARGET_EMP_RATE: f64 = 0.78;
const MAX_TARGET_EMP_RATE: f64 = 0.965;

type SectorQualMatrix = [[f64; Qualification::COUNT]; Sector::COUNT];

/// Aggregate staffing telemetry produced by the daily labor pass.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct LaborPassStats {
    pub mean_staffing_ratio: f64,
}

/// Runs deterministic daily labor matching, staffing cache recording, hiring/layoffs,
/// and `local_inequality` / `local_cohesion` / `local_unrest` updates across active nodes.
pub(super) fn run_daily_labor_pass(
    world: &mut World,
    config: &SocietySolverConfig,
    scratch: &mut SocietySolverScratch,
    staffing_cache: &mut StackStaffingCache,
) -> Result<LaborPassStats, SimError> {
    staffing_cache.by_stack.clear();
    let mut staffing_sum = 0.0_f64;
    let mut staffing_count = 0u64;

    for idx in 0..scratch.nodes.len() {
        let nw = scratch.nodes[idx];
        let stacks = &scratch.stacks[nw.stack_start as usize..nw.stack_end as usize];
        let demand = aggregate_node_demand(stacks, config);
        let Some(mut soc) = world.get_mut::<NodeSociety>(nw.entity) else {
            continue;
        };

        let supply = estimate_active_labor_supply(&soc.cohort);
        let (fill_ratios, formal_filled) = match_labor_supply_and_demand(&demand, &supply);
        for sw in stacks {
            let ratio = compute_stack_staffing(sw, config, &fill_ratios);
            staffing_cache.by_stack.insert(sw.id, ratio);
            staffing_sum += f64::from(ratio);
            staffing_count += 1;
        }

        let sector_demand = sum_by_sector(&demand);
        let sector_supply = sum_by_sector(&supply);
        apply_daily_hiring_or_layoffs(
            &mut soc.cohort,
            &nw,
            formal_filled,
            &sector_demand,
            &sector_supply,
        )?;
        update_local_social_indices(&mut soc, &nw);
        scratch.nodes[idx].sector_demand = sector_demand;
        scratch.nodes[idx].sector_supply = sector_supply;
    }

    let mean_staffing_ratio = if staffing_count > 0 {
        staffing_sum / (staffing_count as f64)
    } else {
        1.0
    };
    Ok(LaborPassStats { mean_staffing_ratio })
}

/// Computes per-node sector demand/supply without mutating employment (standalone monthly step).
pub(super) fn refresh_node_sector_imbalance(
    world: &World,
    config: &SocietySolverConfig,
    scratch: &mut SocietySolverScratch,
) {
    for idx in 0..scratch.nodes.len() {
        let nw = scratch.nodes[idx];
        let stacks = &scratch.stacks[nw.stack_start as usize..nw.stack_end as usize];
        let demand = aggregate_node_demand(stacks, config);
        let Some(soc) = world.get::<NodeSociety>(nw.entity) else {
            continue;
        };
        let supply = estimate_active_labor_supply(&soc.cohort);
        scratch.nodes[idx].sector_demand = sum_by_sector(&demand);
        scratch.nodes[idx].sector_supply = sum_by_sector(&supply);
    }
}

fn aggregate_node_demand(
    stacks: &[SocietyStackWork],
    config: &SocietySolverConfig,
) -> SectorQualMatrix {
    let mut demand = [[0.0_f64; Qualification::COUNT]; Sector::COUNT];
    for sw in stacks {
        if sw.scale <= 0.0 {
            continue;
        }
        let Some(spec) = config.presets.get(&sw.preset_id) else {
            continue;
        };
        let s_idx = spec.sector.index();
        for req in &spec.labor {
            demand[s_idx][req.qualification.index()] += f64::from(req.count) * sw.scale;
        }
    }
    demand
}

fn active_lf_fractions<const N: usize>(cohort: &CohortGrid, axis: CohortAxis) -> [f64; N] {
    let mut frac = [0.0_f64; N];
    for (idx, &total) in cohort.marginal(axis).iter().enumerate().take(N) {
        if total > 0 {
            let unemp = cohort.pair_cell(
                CohortAxis::EmploymentStatus,
                EmploymentStatus::Unemployed as usize,
                axis,
                idx,
            );
            let emp = cohort.pair_cell(
                CohortAxis::EmploymentStatus,
                EmploymentStatus::Employed as usize,
                axis,
                idx,
            );
            frac[idx] = ((unemp + emp) as f64) / (total as f64);
        }
    }
    frac
}

fn estimate_active_labor_supply(cohort: &CohortGrid) -> SectorQualMatrix {
    let sec_lf = active_lf_fractions::<{ Sector::COUNT }>(cohort, CohortAxis::Sector);
    let qual_lf = active_lf_fractions::<{ Qualification::COUNT }>(cohort, CohortAxis::Qualification);
    let mut supply = [[0.0_f64; Qualification::COUNT]; Sector::COUNT];
    for s in 0..Sector::COUNT {
        for q in 0..Qualification::COUNT {
            let cell = cohort.pair_cell(CohortAxis::Sector, s, CohortAxis::Qualification, q);
            supply[s][q] = (cell as f64) * 0.5 * (sec_lf[s] + qual_lf[q]);
        }
    }
    supply
}

fn match_labor_supply_and_demand(
    demand: &SectorQualMatrix,
    supply: &SectorQualMatrix,
) -> (SectorQualMatrix, f64) {
    let mut fill_ratios = [[1.0_f64; Qualification::COUNT]; Sector::COUNT];
    let mut total_filled = 0.0_f64;

    for s in 0..Sector::COUNT {
        let mut filled = [0.0_f64; Qualification::COUNT];
        let mut surplus = [0.0_f64; Qualification::COUNT];
        for q in 0..Qualification::COUNT {
            let take = demand[s][q].min(supply[s][q]);
            filled[q] = take;
            surplus[q] = (supply[s][q] - take).max(0.0);
        }
        for q_hi in (1..Qualification::COUNT).rev() {
            let mut avail = surplus[q_hi];
            for q_lo in (0..q_hi).rev() {
                let take = avail.min((demand[s][q_lo] - filled[q_lo]).max(0.0));
                filled[q_lo] += take;
                avail -= take;
            }
        }
        for q in 0..Qualification::COUNT {
            total_filled += filled[q];
            fill_ratios[s][q] = if demand[s][q] > 0.0 {
                (filled[q] / demand[s][q]).clamp(0.0, 1.0)
            } else {
                1.0
            };
        }
    }
    (fill_ratios, total_filled)
}

fn compute_stack_staffing(
    sw: &SocietyStackWork,
    config: &SocietySolverConfig,
    fill_ratios: &SectorQualMatrix,
) -> f32 {
    if sw.scale <= 0.0 {
        return 1.0;
    }
    let Some(spec) = config.presets.get(&sw.preset_id) else {
        return 1.0;
    };
    let s_idx = spec.sector.index();
    let mut weight_sum = 0.0_f64;
    let mut weighted_fill = 0.0_f64;
    let mut min_fill = 1.0_f64;
    for req in &spec.labor {
        let w = f64::from(req.count);
        if w > 0.0 {
            let r = fill_ratios[s_idx][req.qualification.index()];
            weight_sum += w;
            weighted_fill += w * r;
            min_fill = min_fill.min(r);
        }
    }
    if weight_sum <= 0.0 {
        return 1.0;
    }
    (0.70 * (weighted_fill / weight_sum) + 0.30 * min_fill).clamp(0.0, 1.0) as f32
}

fn sum_by_sector(mat: &SectorQualMatrix) -> [f64; Sector::COUNT] {
    let mut out = [0.0_f64; Sector::COUNT];
    for s in 0..Sector::COUNT {
        out[s] = mat[s].iter().copied().sum();
    }
    out
}

fn apply_daily_hiring_or_layoffs(
    cohort: &mut CohortGrid,
    nw: &SocietyNodeWork,
    formal_filled: f64,
    sector_demand: &[f64; Sector::COUNT],
    sector_supply: &[f64; Sector::COUNT],
) -> Result<(), SimError> {
    let emp = cohort.marginal(CohortAxis::EmploymentStatus);
    let employed = emp[EmploymentStatus::Employed as usize];
    let lf = employed + emp[EmploymentStatus::Unemployed as usize];
    if lf == 0 {
        return Ok(());
    }

    let fulfillment =
        (0.5 * f64::from(nw.life_support_fulfillment) + 0.5 * f64::from(nw.consumer_fulfillment))
            .clamp(0.0, 1.0);
    let total_demand: f64 = sector_demand.iter().copied().sum();
    let target_rate = if total_demand > 0.0 {
        let formal_share = (formal_filled / (lf as f64)).clamp(0.0, MAX_TARGET_EMP_RATE);
        let informal = 0.78 + 0.08 * fulfillment;
        (formal_share + (1.0 - formal_share) * informal)
            .clamp(MIN_TARGET_EMP_RATE, MAX_TARGET_EMP_RATE)
    } else {
        (0.84 + 0.11 * fulfillment).clamp(MIN_TARGET_EMP_RATE, MAX_TARGET_EMP_RATE)
    };

    let target_employed = ((lf as f64) * target_rate).round() as u64;
    if target_employed == employed {
        return Ok(());
    }
    let (from, to, gap) = if target_employed > employed {
        (
            EmploymentStatus::Unemployed as usize,
            EmploymentStatus::Employed as usize,
            target_employed - employed,
        )
    } else {
        (
            EmploymentStatus::Employed as usize,
            EmploymentStatus::Unemployed as usize,
            employed - target_employed,
        )
    };
    let delta = (((gap as f64) * DAILY_HIRE_LAYOFF_RATE).ceil() as u64).min(gap);
    let mut weights = [0.0_f64; Sector::COUNT];
    if target_employed > employed {
        weights = *sector_demand;
    } else {
        for s in 0..Sector::COUNT {
            weights[s] = (sector_supply[s] - sector_demand[s]).max(0.0);
        }
    }
    let cond = (weights.iter().copied().sum::<f64>() > 0.0)
        .then_some((CohortAxis::Sector, weights.as_slice()));
    cohort.transfer_along_axis(CohortAxis::EmploymentStatus, from, to, delta, cond)?;
    Ok(())
}

fn update_local_social_indices(soc: &mut NodeSociety, nw: &SocietyNodeWork) {
    let inequality = soc.cohort.derived_gini_inequality();
    let integration = soc.cohort.derived_mean_axis_score(CohortAxis::CulturalIntegration);
    let attitude = soc.cohort.derived_mean_axis_score(CohortAxis::CivicAttitude);
    let unemp_rate = soc.cohort.derived_unemployment_rate();

    soc.local_inequality = inequality;
    let target_cohesion =
        (0.45 * integration + 0.35 * attitude + 0.20 * (1.0 - inequality)).clamp(0.0, 1.0);
    soc.local_cohesion = (0.95 * soc.local_cohesion + 0.05 * target_cohesion).clamp(0.0, 1.0);

    let stress = 0.35 * (unemp_rate / 0.25).clamp(0.0, 1.0)
        + 0.35 * (1.0 - f64::from(nw.life_support_fulfillment))
        + 0.15 * (1.0 - f64::from(nw.consumer_fulfillment))
        + 0.15 * f64::from(inequality);
    let buffer = 0.50 * f64::from(attitude) + 0.50 * f64::from(soc.local_cohesion);
    let target_unrest = (stress * (1.15 - 0.65 * buffer)).clamp(0.0, 1.0) as f32;
    soc.local_unrest = (0.95 * soc.local_unrest + 0.05 * target_unrest).clamp(0.0, 1.0);
}
