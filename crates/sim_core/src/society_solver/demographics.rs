//! Monthly Node-Primary demographic evolution: education (`School` / `ResearchLab`),
//! `Wealth` mobility, `Health`, `CivicAttitude`, aging + young-adult sector mobility,
//! and exact 0-drift births/deaths.

use bevy_ecs::prelude::World;

use crate::society::{COHORT_AXIS_COUNT, CohortAxis, CohortGrid, EmploymentStatus, Sector};
use crate::types::SimError;
use crate::world::NodeSociety;

use super::SocietySolverConfig;
use super::scratch::{SocietyNodeWork, SocietySolverScratch};

const WEALTH_LOWER: [f64; 5] = [0.0, 400.0, 1_500.0, 5_000.0, 18_000.0];
const WEALTH_UPPER: [f64; 5] = [1_200.0, 4_000.0, 12_000.0, 40_000.0, f64::INFINITY];
const AGING_RATES: [f64; 4] = [0.0046, 0.0042, 0.0042, 0.0045];
const SCHOOL_AGE_W: [f64; 5] = [0.45, 0.40, 0.10, 0.04, 0.01];
const RESEARCH_AGE_W: [f64; 5] = [0.05, 0.50, 0.35, 0.08, 0.02];
const YOUNG_ADULT_W: [f64; 5] = [0.05, 0.55, 0.30, 0.08, 0.02];
const EMPLOYED_BIAS_W: [f64; 3] = [0.10, 0.85, 0.05];
const UNEMPLOYED_BIAS_W: [f64; 3] = [0.70, 0.20, 0.10];
const DEATH_AGE_W: [f64; 5] = [0.04, 0.06, 0.12, 0.28, 0.50];
const DEATH_HEALTH_W: [f64; 5] = [0.50, 0.25, 0.13, 0.08, 0.04];

/// Runs monthly demographic evolution across all active nodes in deterministic order.
/// Returns `(total_births, total_deaths)`.
pub(super) fn run_monthly_demographics_pass(
    world: &mut World,
    config: &SocietySolverConfig,
    scratch: &SocietySolverScratch,
) -> Result<(u64, u64), SimError> {
    let mut total_births = 0u64;
    let mut total_deaths = 0u64;

    for nw in &scratch.nodes {
        let Some(mut soc) = world.get_mut::<NodeSociety>(nw.entity) else {
            continue;
        };
        if soc.cohort.total_headcount() == 0 {
            continue;
        }
        let local_unrest = soc.local_unrest;
        evolve_education(&mut soc.cohort, nw)?;
        evolve_wealth_mobility(&mut soc.cohort, nw)?;
        evolve_health(&mut soc.cohort, nw)?;
        evolve_civic_attitude(&mut soc.cohort, nw, local_unrest)?;
        evolve_aging_and_sector_mobility(&mut soc.cohort, nw)?;
        let (births, deaths) = apply_births_and_deaths(&mut soc, nw, config)?;
        total_births += births;
        total_deaths += deaths;
    }

    Ok((total_births, total_deaths))
}

fn evolve_education(cohort: &mut CohortGrid, nw: &SocietyNodeWork) -> Result<(), SimError> {
    let pop = cohort.total_headcount() as f64;
    if nw.school_capacity > 0.0 {
        let cov = (nw.school_capacity * 250_000.0 / pop).clamp(0.0, 1.0);
        apply_edu_tier_upgrade(cohort, 0, [0.008 * cov, 0.005 * cov], &SCHOOL_AGE_W)?;
    }
    if nw.research_capacity > 0.0 {
        let cov = (nw.research_capacity * 500_000.0 / pop).clamp(0.0, 1.0);
        apply_edu_tier_upgrade(cohort, 2, [0.006 * cov, 0.003 * cov], &RESEARCH_AGE_W)?;
    }
    Ok(())
}

fn apply_edu_tier_upgrade(
    cohort: &mut CohortGrid,
    base: usize,
    rates: [f64; 2],
    age_w: &[f64; 5],
) -> Result<(), SimError> {
    let edu = cohort.marginal(CohortAxis::Education);
    let d0 = ((edu[base] as f64) * rates[0]).floor() as u64;
    let d1 = ((edu[base + 1] as f64) * rates[1]).floor() as u64;
    let age_cond = Some((CohortAxis::AgeBracket, age_w.as_slice()));

    cohort.transfer_along_axis(CohortAxis::Education, base + 1, base + 2, d1, age_cond)?;
    cohort.transfer_along_axis(CohortAxis::Education, base, base + 1, d0, age_cond)?;

    for (from, to, delta) in [(base, base + 1, d0 / 2), (base + 1, base + 2, d1 / 2)] {
        if delta > 0 {
            let mut edu_w = [0.05_f64; 5];
            edu_w[to] = 0.80;
            cohort.transfer_along_axis(
                CohortAxis::Qualification,
                from,
                to,
                delta,
                Some((CohortAxis::Education, &edu_w)),
            )?;
        }
    }
    Ok(())
}

fn evolve_wealth_mobility(cohort: &mut CohortGrid, nw: &SocietyNodeWork) -> Result<(), SimError> {
    let total_cash: f64 = nw.household_cash.iter().copied().sum();
    if total_cash <= 0.0 || !total_cash.is_finite() {
        return Ok(());
    }
    let mut snap = [0u64; 5];
    snap.copy_from_slice(cohort.marginal(CohortAxis::Wealth));
    let mut up = [0u64; 4];
    let mut down = [0u64; 4];

    for w in 0..5 {
        if snap[w] == 0 {
            continue;
        }
        let per_cap = nw.household_cash[w] / (snap[w] as f64);
        if w < 4 && per_cap > WEALTH_UPPER[w] {
            let r = ((per_cap - WEALTH_UPPER[w]) / WEALTH_UPPER[w]).clamp(0.0, 1.0);
            up[w] = ((snap[w] as f64) * 0.015 * r).floor() as u64;
        } else if w > 0 && per_cap < WEALTH_LOWER[w] {
            let r = ((WEALTH_LOWER[w] - per_cap) / WEALTH_LOWER[w]).clamp(0.0, 1.0);
            down[w - 1] = ((snap[w] as f64) * 0.015 * r).floor() as u64;
        }
    }

    for w in (0..4).rev() {
        let cond = Some((CohortAxis::EmploymentStatus, EMPLOYED_BIAS_W.as_slice()));
        cohort.transfer_along_axis(CohortAxis::Wealth, w, w + 1, up[w], cond)?;
    }
    for (w, &delta) in down.iter().enumerate() {
        let cond = Some((CohortAxis::EmploymentStatus, UNEMPLOYED_BIAS_W.as_slice()));
        cohort.transfer_along_axis(CohortAxis::Wealth, w + 1, w, delta, cond)?;
    }
    Ok(())
}

fn shift_five_bucket_axis(
    cohort: &mut CohortGrid,
    axis: CohortAxis,
    upward: bool,
    rate: f64,
) -> Result<(), SimError> {
    if upward {
        for b in (0..4).rev() {
            let delta = ((cohort.marginal(axis)[b] as f64) * rate).floor() as u64;
            cohort.transfer_along_axis(axis, b, b + 1, delta, None)?;
        }
    } else {
        for b in 1..5 {
            let delta = ((cohort.marginal(axis)[b] as f64) * rate).floor() as u64;
            cohort.transfer_along_axis(axis, b, b - 1, delta, None)?;
        }
    }
    Ok(())
}

fn evolve_health(cohort: &mut CohortGrid, nw: &SocietyNodeWork) -> Result<(), SimError> {
    let pop = cohort.total_headcount() as f64;
    let hosp_cov = (nw.hospital_capacity * 300_000.0 / pop).clamp(0.0, 1.0);
    let signal = 0.65 * f64::from(nw.life_support_fulfillment) + 0.35 * hosp_cov;
    if signal > 0.60 {
        shift_five_bucket_axis(cohort, CohortAxis::Health, true, 0.012 * (signal - 0.60) / 0.40)?;
    } else if signal < 0.45 {
        shift_five_bucket_axis(cohort, CohortAxis::Health, false, 0.020 * (0.45 - signal) / 0.45)?;
    }
    Ok(())
}

fn evolve_civic_attitude(
    cohort: &mut CohortGrid,
    nw: &SocietyNodeWork,
    local_unrest: f32,
) -> Result<(), SimError> {
    let sat = (0.50 * f64::from(nw.life_support_fulfillment)
        + 0.30 * f64::from(nw.consumer_fulfillment)
        + 0.20 * (1.0 - f64::from(local_unrest)))
    .clamp(0.0, 1.0);
    if sat > 0.65 {
        shift_five_bucket_axis(cohort, CohortAxis::CivicAttitude, true, 0.010 * (sat - 0.65) / 0.35)?;
    } else if sat < 0.45 {
        shift_five_bucket_axis(cohort, CohortAxis::CivicAttitude, false, 0.015 * (0.45 - sat) / 0.45)?;
    }
    Ok(())
}

fn evolve_aging_and_sector_mobility(
    cohort: &mut CohortGrid,
    nw: &SocietyNodeWork,
) -> Result<(), SimError> {
    let mut moved = [0u64; 4];
    for a in (0..4).rev() {
        let delta = ((cohort.marginal(CohortAxis::AgeBracket)[a] as f64) * AGING_RATES[a]).floor() as u64;
        moved[a] = cohort.transfer_along_axis(CohortAxis::AgeBracket, a, a + 1, delta, None)?;
    }
    if moved[0] > 0 {
        let age1 = [0.0, 1.0, 0.0, 0.0, 0.0];
        let n = ((moved[0] as f64) * 0.85).round() as u64;
        cohort.transfer_along_axis(
            CohortAxis::EmploymentStatus,
            EmploymentStatus::Dependent as usize,
            EmploymentStatus::Unemployed as usize,
            n,
            Some((CohortAxis::AgeBracket, &age1)),
        )?;
    }
    if moved[3] > 0 {
        let age4 = [0.0, 0.0, 0.0, 0.0, 1.0];
        let n = ((moved[3] as f64) * 0.75).round() as u64;
        cohort.transfer_along_axis(
            CohortAxis::EmploymentStatus,
            EmploymentStatus::Employed as usize,
            EmploymentStatus::Dependent as usize,
            n,
            Some((CohortAxis::AgeBracket, &age4)),
        )?;
    }
    apply_young_adult_sector_mobility(cohort, nw)
}

fn apply_young_adult_sector_mobility(
    cohort: &mut CohortGrid,
    nw: &SocietyNodeWork,
) -> Result<(), SimError> {
    if nw.sector_demand.iter().copied().sum::<f64>() <= 0.0 {
        return Ok(());
    }
    let (mut short_s, mut short_gap, mut surp_s, mut surp_gap) = (None, 0.0_f64, None, 0.0_f64);
    for s in 0..Sector::COUNT {
        let gap = nw.sector_demand[s] - nw.sector_supply[s];
        if gap > short_gap {
            short_gap = gap;
            short_s = Some(s);
        }
        let surplus = nw.sector_supply[s] - nw.sector_demand[s];
        if surplus > surp_gap && cohort.marginal(CohortAxis::Sector)[s] > 0 {
            surp_gap = surplus;
            surp_s = Some(s);
        }
    }
    if let (Some(from_s), Some(to_s)) = (surp_s, short_s)
        && from_s != to_s
    {
        let max_move = ((cohort.marginal(CohortAxis::Sector)[from_s] as f64) * 0.005).floor() as u64;
        let delta = max_move.min(short_gap.floor() as u64);
        let cond = Some((CohortAxis::AgeBracket, YOUNG_ADULT_W.as_slice()));
        cohort.transfer_along_axis(CohortAxis::Sector, from_s, to_s, delta, cond)?;
    }
    Ok(())
}

fn apply_births_and_deaths(
    soc: &mut NodeSociety,
    nw: &SocietyNodeWork,
    config: &SocietySolverConfig,
) -> Result<(u64, u64), SimError> {
    let pop = soc.cohort.total_headcount();
    let month_frac = (config.monthly_cadence_days as f64) / 365.0;
    let ls = f64::from(nw.life_support_fulfillment);
    let mean_health = f64::from(soc.cohort.derived_mean_axis_score(CohortAxis::Health));

    let birth_mult = (0.80 + 0.20 * ls).clamp(0.50, 1.25);
    let death_mult = (1.0 + 0.35 * (1.0 - ls) + 0.10 * (0.5 - mean_health)).clamp(0.85, 1.50);
    let births = ((pop as f64) * config.annual_birth_rate * month_frac * birth_mult).round() as u64;
    let deaths_req =
        ((pop as f64) * config.annual_death_rate * month_frac * death_mult).round() as u64;

    if births > 0 {
        let sec = marginal_weights::<8>(&soc.cohort, CohortAxis::Sector);
        let wealth = marginal_weights::<5>(&soc.cohort, CohortAxis::Wealth);
        let attitude = marginal_weights::<5>(&soc.cohort, CohortAxis::CivicAttitude);
        let health = [(0.15 - 0.10 * ls).max(0.02), 0.15, 0.35, 0.25 + 0.05 * ls, 0.10 + 0.05 * ls];
        let legal = marginal_weights::<5>(&soc.cohort, CohortAxis::LegalStatus);
        let integ = marginal_weights::<3>(&soc.cohort, CohortAxis::CulturalIntegration);
        let m: [&[f64]; COHORT_AXIS_COUNT] = [
            &[0.0, 0.0, 1.0], &sec, &[1.0, 0.0, 0.0, 0.0, 0.0], &[1.0, 0.0, 0.0, 0.0, 0.0],
            &wealth, &attitude, &health, &[1.0, 0.0, 0.0, 0.0, 0.0], &legal, &integ,
        ];
        soc.cohort.add_grains_exact(births, &m)?;
    }
    let deaths = if deaths_req > 0 {
        soc.cohort.remove_grains_exact(deaths_req, &DEATH_AGE_W, &DEATH_HEALTH_W)?
    } else {
        0
    };
    if let Some((_, count)) = soc.culture_origins.first_mut() {
        *count = count.saturating_add(births).saturating_sub(deaths);
    }
    Ok((births, deaths))
}

fn marginal_weights<const N: usize>(cohort: &CohortGrid, axis: CohortAxis) -> [f64; N] {
    let m = cohort.marginal(axis);
    if m.iter().copied().sum::<u64>() == 0 {
        return [1.0; N];
    }
    let mut out = [0.0; N];
    for i in 0..N {
        out[i] = m[i] as f64;
    }
    out
}
