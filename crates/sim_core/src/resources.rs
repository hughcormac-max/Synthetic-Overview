//! 4-stage tiered resource taxonomy (`13` physical categories x `4` tiers) and
//! target-centered piecewise demand-gradient potential curve.

use serde::{Deserialize, Serialize};

use crate::types::{SimError, TrialStage};

/// Number of physical commodity categories.
pub const RESOURCE_CATEGORY_COUNT: usize = 13;

/// Number of complexity/refinement tiers per commodity category (`T1..T4`).
pub const COMMODITY_TIER_COUNT: usize = 4;

/// High-level industrial stage of a commodity category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum ResourceStage {
    PrimaryExtraction = 1,
    RefinedIntermediate = 2,
    ManufacturedGood = 3,
}

/// Canonical `13` physical commodity categories in `StockpileGrid`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum ResourceCategory {
    Volatiles = 0,
    Ore = 1,
    Crop = 2,
    Livestock = 3,
    Synthetics = 4,
    Metal = 5,
    Fuel = 6,
    Food = 7,
    Aid = 8,
    Components = 9,
    Structures = 10,
    Electronics = 11,
    Goods = 12,
}

impl ResourceCategory {
    /// Fixed count of physical categories.
    pub const COUNT: usize = RESOURCE_CATEGORY_COUNT;

    /// Ordered canonical list of all `13` physical categories.
    pub const ALL: [Self; Self::COUNT] = [
        Self::Volatiles,
        Self::Ore,
        Self::Crop,
        Self::Livestock,
        Self::Synthetics,
        Self::Metal,
        Self::Fuel,
        Self::Food,
        Self::Aid,
        Self::Components,
        Self::Structures,
        Self::Electronics,
        Self::Goods,
    ];

    /// Array index in `0..13`.
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Returns the industrial stage (`1..=3`) for this category.
    pub const fn stage(self) -> ResourceStage {
        match self {
            Self::Volatiles | Self::Ore | Self::Crop | Self::Livestock => {
                ResourceStage::PrimaryExtraction
            }
            Self::Synthetics | Self::Metal | Self::Fuel | Self::Food | Self::Aid => {
                ResourceStage::RefinedIntermediate
            }
            Self::Components | Self::Structures | Self::Electronics | Self::Goods => {
                ResourceStage::ManufacturedGood
            }
        }
    }
}

/// Refinement / complexity tier (`T1..T4`) within a `ResourceCategory`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum CommodityTier {
    T1 = 0,
    T2 = 1,
    T3 = 2,
    T4 = 3,
}

impl CommodityTier {
    /// Fixed count of tiers per category.
    pub const COUNT: usize = COMMODITY_TIER_COUNT;

    /// Ordered canonical list of all `4` tiers.
    pub const ALL: [Self; Self::COUNT] = [Self::T1, Self::T2, Self::T3, Self::T4];

    /// Array index in `0..4`.
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Human-facing 1-based tier number (`1..=4`).
    pub const fn tier_number(self) -> u8 {
        (self as u8) + 1
    }

    /// Returns `true` when this tier is active under the given `TrialStage`.
    pub const fn is_enabled_in(self, stage: TrialStage) -> bool {
        match stage {
            TrialStage::Trial1a => !matches!(self, Self::T4),
            TrialStage::Trial1b => true,
        }
    }
}

impl TryFrom<u8> for CommodityTier {
    type Error = SimError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::T1),
            2 => Ok(Self::T2),
            3 => Ok(Self::T3),
            4 => Ok(Self::T4),
            other => Err(SimError::InvalidCommodityTier(other)),
        }
    }
}

/// Unique `(category, tier)` physical commodity coordinate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct CommodityId {
    pub category: ResourceCategory,
    pub tier: CommodityTier,
}

impl CommodityId {
    pub const fn new(category: ResourceCategory, tier: CommodityTier) -> Self {
        Self { category, tier }
    }
}

/// Parameters governing the target-centered piecewise demand-gradient potential curve.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PotentialCurveParams {
    pub p_base: f64,
    pub p_min: f64,
    pub p_max: f64,
    pub eps_deadband: f64,
}

impl Default for PotentialCurveParams {
    fn default() -> Self {
        Self {
            p_base: 100.0,
            p_min: 35.0,
            p_max: 400.0,
            eps_deadband: 0.02,
        }
    }
}

/// Evaluates the deterministic target-centered piecewise demand-gradient potential `P_i`.
///
/// Inside `abs(b_i - f_i) <= eps_deadband`, returns `p_base`.
/// In deficit, scales via `0.40 * u_def + 0.60 * u_def^2` toward `p_max`.
/// In surplus, scales linearly via `u_sur` toward `p_min`.
pub fn evaluate_potential_curve(
    stock_kt: f64,
    cap_kt: f64,
    target_kt: f64,
    params: PotentialCurveParams,
) -> Result<f64, SimError> {
    if !stock_kt.is_finite() || stock_kt < 0.0 {
        return Err(SimError::NegativeOrNonFiniteValue("stock_kt"));
    }
    if !cap_kt.is_finite() || cap_kt <= 0.0 {
        return Err(SimError::NegativeOrNonFiniteValue("cap_kt"));
    }
    if !target_kt.is_finite() || target_kt < 0.0 {
        return Err(SimError::NegativeOrNonFiniteValue("target_kt"));
    }
    if !params.p_base.is_finite()
        || !params.p_min.is_finite()
        || !params.p_max.is_finite()
        || !params.eps_deadband.is_finite()
        || params.p_min < 0.0
        || params.eps_deadband < 0.0
        || params.p_min > params.p_base
        || params.p_base > params.p_max
    {
        return Err(SimError::NegativeOrNonFiniteValue("potential_curve_params"));
    }

    let fill_ratio = (stock_kt / cap_kt).clamp(0.0, 1.0);
    let target_ratio = (target_kt / cap_kt).clamp(0.05, 0.95);
    let error = target_ratio - fill_ratio;

    if error.abs() <= params.eps_deadband {
        return Ok(params.p_base);
    }
    if error > params.eps_deadband {
        let denom = (target_ratio - params.eps_deadband).max(1.0e-6);
        let u_def = ((error - params.eps_deadband) / denom).clamp(0.0, 1.0);
        let weight = 0.40 * u_def + 0.60 * u_def * u_def;
        return Ok(params.p_base + (params.p_max - params.p_base) * weight);
    }

    let denom = (1.0 - target_ratio - params.eps_deadband).max(1.0e-6);
    let u_sur = ((error.abs() - params.eps_deadband) / denom).clamp(0.0, 1.0);
    Ok(params.p_base - (params.p_base - params.p_min) * u_sur)
}

/// Partitioned physical stockpile state for a single `(ResourceCategory, CommodityTier)` cell.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct StockpileCell {
    pub current_kt: f64,
    pub max_cap_kt: f64,
    pub target_buffer_kt: f64,
    pub incoming_in_transit_kt: f64,
    pub potential_spot: f64,
    pub potential_pipeline: f64,
}

/// Partitioned `13 x 4` physical stockpile grid owned per `SurfaceNode`.
#[derive(Debug, Clone, PartialEq)]
pub struct StockpileGrid {
    pub cells: [[StockpileCell; COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT],
}

impl Default for StockpileGrid {
    fn default() -> Self {
        Self {
            cells: [[StockpileCell::default(); COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT],
        }
    }
}

impl StockpileGrid {
    /// Allocates a zero-initialized `StockpileGrid` directly on the heap.
    pub fn boxed_default() -> Box<Self> {
        let boxed_vec = vec![[StockpileCell::default(); COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT];
        let cells: [[StockpileCell; COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT] = boxed_vec
            .try_into()
            .expect("fixed 13-category stockpile allocation");
        Box::new(Self { cells })
    }

    /// Reads an immutable stockpile cell by `CommodityId`.
    pub const fn get(&self, id: CommodityId) -> &StockpileCell {
        &self.cells[id.category.index()][id.tier.index()]
    }

    /// Reads a mutable stockpile cell by `CommodityId`.
    pub const fn get_mut(&mut self, id: CommodityId) -> &mut StockpileCell {
        &mut self.cells[id.category.index()][id.tier.index()]
    }

    /// Returns on-hand physical mass in `kt` for `id`.
    pub const fn total_mass_kt(&self, id: CommodityId) -> f64 {
        self.get(id).current_kt
    }

    /// Validates non-negativity, finiteness, and capacity bounds across all `52` cells.
    pub fn validate_invariants(&self) -> Result<(), SimError> {
        for row in &self.cells {
            for cell in row {
                let fields = [
                    (cell.current_kt, "stockpile.current_kt"),
                    (cell.max_cap_kt, "stockpile.max_cap_kt"),
                    (cell.target_buffer_kt, "stockpile.target_buffer_kt"),
                    (cell.incoming_in_transit_kt, "stockpile.incoming_in_transit_kt"),
                    (cell.potential_spot, "stockpile.potential_spot"),
                    (cell.potential_pipeline, "stockpile.potential_pipeline"),
                ];
                for (val, name) in fields {
                    if !val.is_finite() || val < 0.0 {
                        return Err(SimError::NegativeOrNonFiniteValue(name));
                    }
                }
                if cell.max_cap_kt > 0.0 && cell.current_kt > cell.max_cap_kt + 1.0e-9 {
                    return Err(SimError::ConservationViolation {
                        domain: "stockpile_capacity",
                        residual: cell.current_kt - cell.max_cap_kt,
                        tolerance: 1.0e-9,
                    });
                }
            }
        }
        Ok(())
    }
}
