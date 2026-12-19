//! Embedded and runtime-overridable RON loader for Trial 1 `sim_data` balance catalogs.

pub mod schema;
mod validate;

use std::fs;
use std::path::Path;

use sim_core::{AssetPresetId, TrialStage};

use crate::earth_seed::DataError;

pub use self::schema::{
    AssetPresetSpec, CategoryBalance, ChokepointCatalogFile, ChokepointSpec, CommodityBalance,
    CorridorBalance, FleetPoolBalance, FuelDensitySpec, LaborDemand, PyramidWeights, RecipeInput,
    TerminalBufferMultipliers, Trial1aAssetsFile, Trial1bOverlayFile, UtilityBalance,
};

const EMBED_UTILITIES: &str = include_str!("../../../../assets/balance/utilities.ron");
const EMBED_COMMODITIES: &str = include_str!("../../../../assets/balance/commodities.ron");
const EMBED_ASSETS_1A: &str = include_str!("../../../../assets/balance/assets_trial1a.ron");
const EMBED_ASSETS_1B: &str = include_str!("../../../../assets/balance/assets_trial1b_overlay.ron");
const EMBED_CHOKEPOINTS: &str = include_str!("../../../../assets/balance/earth_chokepoints.ron");

/// Complete validated balance catalog for either `Trial1a` (`T1..T3`) or `Trial1b` (`T1..T4`).
#[derive(Debug, Clone, PartialEq)]
pub struct BalanceCatalog {
    pub stage: TrialStage,
    pub utilities: UtilityBalance,
    pub commodities: CommodityBalance,
    pub t1_self_build_floor_per_day: f64,
    pub terminal_buffer_multipliers: TerminalBufferMultipliers,
    pub presets: Vec<AssetPresetSpec>,
    pub corridors: Vec<CorridorBalance>,
    pub fleet_pools: Vec<FleetPoolBalance>,
    pub chokepoints: Vec<ChokepointSpec>,
}

impl BalanceCatalog {
    /// Loads and validates the compiled-in `assets/balance/*.ron` catalog for `stage`.
    pub fn load_embedded(stage: TrialStage) -> Result<Self, DataError> {
        let catalog = Self::from_ron_strs(
            stage,
            EMBED_UTILITIES,
            EMBED_COMMODITIES,
            EMBED_ASSETS_1A,
            EMBED_ASSETS_1B,
            EMBED_CHOKEPOINTS,
        )?;
        catalog.validate()?;
        Ok(catalog)
    }

    /// Loads and validates balance tables from an external directory (runtime override support).
    pub fn load_from_dir(dir: &Path, stage: TrialStage) -> Result<Self, DataError> {
        let util_s = read_ron_or_embed(dir, "utilities.ron", EMBED_UTILITIES)?;
        let comm_s = read_ron_or_embed(dir, "commodities.ron", EMBED_COMMODITIES)?;
        let base_assets_s = read_ron_or_embed(dir, "assets_trial1a.ron", EMBED_ASSETS_1A)?;
        let overlay_assets_s = read_ron_or_embed(dir, "assets_trial1b_overlay.ron", EMBED_ASSETS_1B)?;
        let cp_s = read_ron_or_embed(dir, "earth_chokepoints.ron", EMBED_CHOKEPOINTS)?;

        let catalog =
            Self::from_ron_strs(stage, &util_s, &comm_s, &base_assets_s, &overlay_assets_s, &cp_s)?;
        catalog.validate()?;
        Ok(catalog)
    }

    fn from_ron_strs(
        stage: TrialStage,
        utilities_ron: &str,
        commodities_ron: &str,
        base_assets_ron: &str,
        overlay_assets_ron: &str,
        chokepoints_ron: &str,
    ) -> Result<Self, DataError> {
        let utilities: UtilityBalance = parse_ron("utilities.ron", utilities_ron)?;
        let commodities: CommodityBalance = parse_ron("commodities.ron", commodities_ron)?;
        let base: Trial1aAssetsFile = parse_ron("assets_trial1a.ron", base_assets_ron)?;
        let cp_file: ChokepointCatalogFile = parse_ron("earth_chokepoints.ron", chokepoints_ron)?;

        let mut presets = base.presets;
        if stage == TrialStage::Trial1b {
            let overlay: Trial1bOverlayFile =
                parse_ron("assets_trial1b_overlay.ron", overlay_assets_ron)?;
            presets.extend(overlay.additional_presets);
        }

        Ok(Self {
            stage,
            utilities,
            commodities,
            t1_self_build_floor_per_day: base.t1_self_build_floor_per_day,
            terminal_buffer_multipliers: base.terminal_buffer_multipliers,
            presets,
            corridors: base.corridors,
            fleet_pools: base.fleet_pools,
            chokepoints: cp_file.chokepoints,
        })
    }

    /// Looks up a facility preset by string key.
    pub fn preset_by_key(&self, key: &str) -> Option<&AssetPresetSpec> {
        self.presets.iter().find(|p| p.key == key)
    }

    /// Looks up a facility preset by numeric `AssetPresetId`.
    pub fn preset_by_id(&self, id: AssetPresetId) -> Option<&AssetPresetSpec> {
        self.presets.iter().find(|p| p.id == id)
    }
}

fn parse_ron<T: serde::de::DeserializeOwned>(
    context: &'static str,
    src: &str,
) -> Result<T, DataError> {
    ron::from_str(src).map_err(|source| DataError::RonParse { context, source })
}

fn read_ron_or_embed(dir: &Path, filename: &str, fallback: &str) -> Result<String, DataError> {
    let path = dir.join(filename);
    if path.exists() {
        Ok(fs::read_to_string(path)?)
    } else {
        Ok(fallback.to_string())
    }
}
