//! Composable overlay state, resource-field color palette, tier filter, and chain isolation mode.

use sim_core::{CommodityTier, RESOURCE_CATEGORY_COUNT, ResourceCategory};

/// Combined net superposition dash color for diffuse `LocalFeeder` flows.
pub const COMBINED_FLOW_RGB: [f32; 3] = [0.76, 0.80, 0.84];

/// Combined net superposition dash color when an active Layer 2 trunk corridor contributes.
pub const COMBINED_TRUNK_RGB: [f32; 3] = [0.95, 0.93, 0.87];

/// Nominal power transmission flow dash color (cool electric cyan).
pub const POWER_FLOW_RGB: [f32; 3] = [0.46, 0.82, 0.94];

/// Congested power corridor (`|flow| / cap >= 0.80`) or brownout accent color.
pub const POWER_CONGESTED_RGB: [f32; 3] = [0.92, 0.68, 0.28];

/// Shedding / critical power corridor accent color.
pub const POWER_SHED_RGB: [f32; 3] = [0.88, 0.34, 0.28];

/// Which demand-gradient potential curve feeds the `POTENTIAL` base surface mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PotentialMetric {
    #[default]
    Pipeline,
    Spot,
}

impl PotentialMetric {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Pipeline => "P_PIPE",
            Self::Spot => "P_SPOT",
        }
    }
}

/// Optional refinement-tier filter applied to logistics flow dashes and `POTENTIAL` shading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TierFilter {
    #[default]
    All,
    T1,
    T2,
    T3,
    T4,
}

impl TierFilter {
    pub const ALL: [Self; 5] = [Self::All, Self::T1, Self::T2, Self::T3, Self::T4];

    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "ALL",
            Self::T1 => "T1",
            Self::T2 => "T2",
            Self::T3 => "T3",
            Self::T4 => "T4",
        }
    }

    pub const fn matches(self, tier: CommodityTier) -> bool {
        match self {
            Self::All => true,
            Self::T1 => matches!(tier, CommodityTier::T1),
            Self::T2 => matches!(tier, CommodityTier::T2),
            Self::T3 => matches!(tier, CommodityTier::T3),
            Self::T4 => matches!(tier, CommodityTier::T4),
        }
    }
}

/// Selected-node connectivity isolation mode displayed alongside flow overlay controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ChainIsolationMode {
    #[default]
    Off,
    OneHop,
    FullChain,
}

impl ChainIsolationMode {
    pub const ALL: [Self; 3] = [Self::Off, Self::OneHop, Self::FullChain];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "OFF",
            Self::OneHop => "1-HOP",
            Self::FullChain => "FULL",
        }
    }

    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::OneHop,
            Self::OneHop => Self::FullChain,
            Self::FullChain => Self::Off,
        }
    }
}

/// Composable overlay toggles and per-resource vector flow filter state.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayState {
    pub show_terminator: bool,
    pub show_logistics: bool,
    pub show_power: bool,
    pub show_chokepoints: bool,
    pub potential_metric: PotentialMetric,
    pub resource_enabled: [bool; RESOURCE_CATEGORY_COUNT],
    pub tier_filter: TierFilter,
    pub combine_resources: bool,
    pub chain_isolation: ChainIsolationMode,
}

impl Default for OverlayState {
    fn default() -> Self {
        Self {
            show_terminator: false,
            show_logistics: true,
            show_power: false,
            show_chokepoints: true,
            potential_metric: PotentialMetric::Pipeline,
            resource_enabled: [true; RESOURCE_CATEGORY_COUNT],
            tier_filter: TierFilter::All,
            combine_resources: true,
            chain_isolation: ChainIsolationMode::Off,
        }
    }
}

impl OverlayState {
    /// Returns `true` when any vector flow overlay (`FLOW` or `PWR`) is active.
    pub fn has_active_flow_overlay(&self) -> bool {
        (self.show_logistics && self.any_resource_enabled()) || self.show_power
    }

    /// Returns `true` when `cat` is ticked for vector flow rendering.
    pub const fn is_resource_enabled(&self, cat: ResourceCategory) -> bool {
        self.resource_enabled[cat.index()]
    }

    /// Toggles one `ResourceCategory` tickbox.
    pub fn toggle_resource(&mut self, cat: ResourceCategory) {
        let slot = &mut self.resource_enabled[cat.index()];
        *slot = !*slot;
    }

    /// Sets all 13 `ResourceCategory` tickboxes to `enabled`.
    pub fn set_all_resources(&mut self, enabled: bool) {
        self.resource_enabled = [enabled; RESOURCE_CATEGORY_COUNT];
    }

    /// Returns `true` when at least one `ResourceCategory` tickbox is active.
    pub fn any_resource_enabled(&self) -> bool {
        self.resource_enabled.iter().any(|&v| v)
    }
}

/// Distinct restrained tactical RGB assigned to each of the 13 `ResourceCategory` fields.
pub const fn resource_category_rgb(cat: ResourceCategory) -> [f32; 3] {
    match cat {
        ResourceCategory::Volatiles => [0.54, 0.84, 0.86],
        ResourceCategory::Ore => [0.80, 0.56, 0.36],
        ResourceCategory::Crop => [0.60, 0.82, 0.44],
        ResourceCategory::Livestock => [0.84, 0.64, 0.52],
        ResourceCategory::Synthetics => [0.74, 0.58, 0.88],
        ResourceCategory::Metal => [0.72, 0.78, 0.86],
        ResourceCategory::Fuel => [0.94, 0.72, 0.28],
        ResourceCategory::Food => [0.46, 0.82, 0.56],
        ResourceCategory::Aid => [0.92, 0.52, 0.62],
        ResourceCategory::Components => [0.48, 0.68, 0.94],
        ResourceCategory::Structures => [0.76, 0.74, 0.64],
        ResourceCategory::Electronics => [0.44, 0.90, 0.80],
        ResourceCategory::Goods => [0.90, 0.82, 0.58],
    }
}

/// Compact uppercase tag for each `ResourceCategory` tickbox in the `OVERLAYS` panel.
pub const fn resource_category_short_name(cat: ResourceCategory) -> &'static str {
    match cat {
        ResourceCategory::Volatiles => "VOL",
        ResourceCategory::Ore => "ORE",
        ResourceCategory::Crop => "CROP",
        ResourceCategory::Livestock => "LIVE",
        ResourceCategory::Synthetics => "SYN",
        ResourceCategory::Metal => "METL",
        ResourceCategory::Fuel => "FUEL",
        ResourceCategory::Food => "FOOD",
        ResourceCategory::Aid => "AID",
        ResourceCategory::Components => "COMP",
        ResourceCategory::Structures => "STRC",
        ResourceCategory::Electronics => "ELEC",
        ResourceCategory::Goods => "GOOD",
    }
}
