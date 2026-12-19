//! Programmatic validation of loaded `BalanceCatalog` tables against Trial 1 closure rules.

use std::collections::HashSet;

use sim_core::{
    AssetOutput, ClassAArchetype, ClassBCorridorKind, ClassCFleetKind, CommodityId, CommodityTier,
    ResourceCategory, Sector, TrialStage,
};

use crate::balance::BalanceCatalog;
use crate::earth_seed::DataError;

impl BalanceCatalog {
    /// Validates primitive coverage, tier gating, explicit closure overrides, pyramid sums,
    /// commodity producer coverage, and active labor demand across all 8 `CohortGrid` sectors.
    pub fn validate(&self) -> Result<(), DataError> {
        validate_pyramid(&self.commodities)?;
        validate_primitives(self)?;
        validate_tier_gating(self)?;
        validate_producers(self)?;
        validate_explicit_closure_overrides(self)?;
        validate_sector_labor_coverage(self)?;
        validate_numeric_sanity(self)?;
        Ok(())
    }
}

fn validate_pyramid(commodities: &crate::balance::CommodityBalance) -> Result<(), DataError> {
    let rows: &[(&str, &[f64])] = &[
        ("t1", &commodities.pyramid_weights.t1),
        ("t2", &commodities.pyramid_weights.t2),
        ("t3", &commodities.pyramid_weights.t3),
        ("t4", &commodities.pyramid_weights.t4),
    ];
    for &(label, weights) in rows {
        let sum: f64 = weights.iter().copied().sum();
        if (sum - 1.0).abs() > 1.0e-5 {
            return Err(DataError::BalanceValidation(format!(
                "pyramid weights `{label}` sum to {sum}, expected 1.0"
            )));
        }
    }
    Ok(())
}

fn validate_primitives(catalog: &BalanceCatalog) -> Result<(), DataError> {
    let seen_a: HashSet<ClassAArchetype> = catalog.presets.iter().map(|p| p.archetype).collect();
    for archetype in ClassAArchetype::ALL {
        if !seen_a.contains(&archetype) {
            return Err(DataError::BalanceValidation(format!(
                "missing Class A archetype preset: {archetype:?}"
            )));
        }
    }

    let seen_b: HashSet<ClassBCorridorKind> = catalog.corridors.iter().map(|c| c.kind).collect();
    for kind in ClassBCorridorKind::ALL {
        if !seen_b.contains(&kind) {
            return Err(DataError::BalanceValidation(format!(
                "missing Class B corridor spec: {kind:?}"
            )));
        }
    }

    let seen_c: HashSet<ClassCFleetKind> = catalog.fleet_pools.iter().map(|f| f.kind).collect();
    for kind in ClassCFleetKind::ALL {
        if !seen_c.contains(&kind) {
            return Err(DataError::BalanceValidation(format!(
                "missing Class C fleet pool spec: {kind:?}"
            )));
        }
    }
    Ok(())
}

fn validate_tier_gating(catalog: &BalanceCatalog) -> Result<(), DataError> {
    if catalog.stage != TrialStage::Trial1a {
        return Ok(());
    }
    for preset in &catalog.presets {
        if let AssetOutput::Stockpile(cid) = preset.output
            && cid.tier == CommodityTier::T4
        {
            return Err(DataError::BalanceValidation(format!(
                "Trial1a preset `{}` emits forbidden T4 output {cid:?}",
                preset.key
            )));
        }
        for input in &preset.inputs {
            if input.commodity.tier == CommodityTier::T4 {
                return Err(DataError::BalanceValidation(format!(
                    "Trial1a preset `{}` consumes forbidden T4 input {:?}",
                    preset.key, input.commodity
                )));
            }
        }
    }
    Ok(())
}

fn validate_producers(catalog: &BalanceCatalog) -> Result<(), DataError> {
    let produced: HashSet<CommodityId> = catalog
        .presets
        .iter()
        .filter_map(|p| match p.output {
            AssetOutput::Stockpile(cid) => Some(cid),
            _ => None,
        })
        .collect();

    for category in ResourceCategory::ALL {
        for tier in CommodityTier::ALL {
            if !tier.is_enabled_in(catalog.stage) {
                continue;
            }
            let cid = CommodityId::new(category, tier);
            if !produced.contains(&cid) {
                return Err(DataError::BalanceValidation(format!(
                    "no producer preset for active commodity {cid:?}"
                )));
            }
        }
    }
    Ok(())
}

fn validate_explicit_closure_overrides(catalog: &BalanceCatalog) -> Result<(), DataError> {
    let has_input = |key: &str, cat: ResourceCategory, tier: CommodityTier| -> bool {
        catalog
            .preset_by_key(key)
            .is_some_and(|p| p.inputs.iter().any(|i| i.commodity == CommodityId::new(cat, tier)))
    };

    if !catalog
        .preset_by_key("ext_coal_mine")
        .is_some_and(|p| p.output == AssetOutput::Stockpile(CommodityId::new(ResourceCategory::Fuel, CommodityTier::T1)))
    {
        return Err(DataError::BalanceValidation(
            "ext_coal_mine must emit Fuel T1 directly (Option C1)".to_string(),
        ));
    }
    if !has_input("proc_metal_1", ResourceCategory::Ore, CommodityTier::T2)
        || !has_input("proc_metal_1", ResourceCategory::Ore, CommodityTier::T1)
        || !has_input("proc_metal_1", ResourceCategory::Fuel, CommodityTier::T1)
        || !has_input("proc_metal_1", ResourceCategory::Volatiles, CommodityTier::T1)
    {
        return Err(DataError::BalanceValidation(
            "proc_metal_1 missing required explicit closure inputs (Ore2 + Ore1 + Fuel1 + Vol1)".to_string(),
        ));
    }
    if !has_input("mfg_electronics_1", ResourceCategory::Metal, CommodityTier::T2)
        || !has_input("mfg_electronics_1", ResourceCategory::Ore, CommodityTier::T1)
        || !has_input("mfg_electronics_1", ResourceCategory::Synthetics, CommodityTier::T2)
    {
        return Err(DataError::BalanceValidation(
            "mfg_electronics_1 missing required explicit closure inputs (Metal2 + Ore1 + Synth2)".to_string(),
        ));
    }
    if has_input("proc_aid_1", ResourceCategory::Crop, CommodityTier::T4) {
        return Err(DataError::BalanceValidation(
            "proc_aid_1 must not require Crop T4 (reserved for Aid 4)".to_string(),
        ));
    }
    Ok(())
}

fn validate_sector_labor_coverage(catalog: &BalanceCatalog) -> Result<(), DataError> {
    let covered: HashSet<Sector> = catalog
        .presets
        .iter()
        .filter(|p| !p.labor.is_empty())
        .map(|p| p.sector)
        .collect();
    for sector in Sector::ALL {
        if !covered.contains(&sector) {
            return Err(DataError::BalanceValidation(format!(
                "CohortGrid sector {sector:?} has zero preset labor demand"
            )));
        }
    }
    Ok(())
}

fn validate_numeric_sanity(catalog: &BalanceCatalog) -> Result<(), DataError> {
    let mut ids = HashSet::new();
    for preset in &catalog.presets {
        if !ids.insert(preset.id) {
            return Err(DataError::BalanceValidation(format!(
                "duplicate AssetPresetId {:?}",
                preset.id
            )));
        }
        if !preset.output_rate.is_finite()
            || preset.output_rate <= 0.0
            || !preset.power_draw_gw.is_finite()
            || preset.power_draw_gw < 0.0
            || !preset.build_cap_cost.is_finite()
            || preset.build_cap_cost <= 0.0
        {
            return Err(DataError::BalanceValidation(format!(
                "invalid numeric field on preset `{}`",
                preset.key
            )));
        }
    }
    Ok(())
}
