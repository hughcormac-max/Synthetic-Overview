//! Deterministic Class A non-utility role assignment for Earth-32k nodes,
//! covering all 21 archetypes and all enabled `T1..T3` (`Trial1a`) / `T1..T4` (`Trial1b`) presets.

use sim_core::{AssetPresetId, ClassAArchetype, TerminalTier, TrialStage};

use crate::balance::BalanceCatalog;
use crate::world_seed::EarthWorldNodeRecord;

/// Candidate non-utility stack to spawn on one node before power/compute sizing.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PlannedStack {
    pub archetype: ClassAArchetype,
    pub preset_id: AssetPresetId,
    pub count: u32,
    pub is_network_gateway: bool,
}

/// Pre-resolved preset lookup table from `BalanceCatalog`.
pub(crate) struct EarthPresets {
    pub solar: AssetPresetId,
    pub wind: AssetPresetId,
    pub hydro: AssetPresetId,
    pub geo: AssetPresetId,
    pub coal: AssetPresetId,
    pub gas: AssetPresetId,
    pub oil: AssetPresetId,
    pub nuclear: Option<AssetPresetId>,
    pub battery: AssetPresetId,
    pub pumped_hydro: AssetPresetId,
    pub datacenter_t3: AssetPresetId,
    pub supercomputer_t4: Option<AssetPresetId>,
    pub comms_regional: AssetPresetId,
    pub comms_national: AssetPresetId,
    pub comms_subsea: AssetPresetId,
    pub ext_water: AssetPresetId,
    pub ext_gas: AssetPresetId,
    pub ext_oil: AssetPresetId,
    pub ext_coal: AssetPresetId,
    pub ext_agg: AssetPresetId,
    pub ext_base_metal: AssetPresetId,
    pub ext_crit_mineral: AssetPresetId,
    pub ext_t4: Vec<AssetPresetId>,
    pub agri_staple: AssetPresetId,
    pub agri_timber: AssetPresetId,
    pub agri_greenhouse: AssetPresetId,
    pub agri_fishery: AssetPresetId,
    pub agri_swine: AssetPresetId,
    pub agri_cattle: AssetPresetId,
    pub agri_t4: Vec<AssetPresetId>,
    pub processors_1a: Vec<AssetPresetId>,
    pub processors_t4: Vec<AssetPresetId>,
    pub mfg_1a: Vec<AssetPresetId>,
    pub mfg_t4: Vec<AssetPresetId>,
    pub yard_ship: AssetPresetId,
    pub yard_air: AssetPresetId,
    pub yard_defense: AssetPresetId,
    pub build_civil: AssetPresetId,
    pub build_heavy: AssetPresetId,
    pub hub_port: AssetPresetId,
    pub hub_airport: AssetPresetId,
    pub warehouse: AssetPresetId,
    pub housing: AssetPresetId,
    pub hospital: AssetPresetId,
    pub school: AssetPresetId,
    pub civic_admin: AssetPresetId,
    pub financial_hub: AssetPresetId,
    pub retail_hub: AssetPresetId,
    pub media_hub: AssetPresetId,
    pub research_lab: AssetPresetId,
    pub military_base: AssetPresetId,
}

impl EarthPresets {
    pub(crate) fn from_catalog(catalog: &BalanceCatalog) -> Self {
        let req = |k: &str| catalog.preset_by_key(k).map_or(AssetPresetId(0), |p| p.id);
        let opt = |k: &str| catalog.preset_by_key(k).map(|p| p.id);
        let is_1b = catalog.stage == TrialStage::Trial1b;

        Self {
            solar: req("power_solar_pv"),
            wind: req("power_wind"),
            hydro: req("power_hydro"),
            geo: req("power_geothermal"),
            coal: req("power_coal"),
            gas: req("power_gas_ccgt"),
            oil: req("power_oil_peaker"),
            nuclear: is_1b.then(|| opt("power_nuclear_fission")).flatten(),
            battery: req("storage_battery_bank"),
            pumped_hydro: req("storage_pumped_hydro"),
            datacenter_t3: req("compute_datacenter_t3"),
            supercomputer_t4: is_1b.then(|| opt("compute_supercomputer_quantum")).flatten(),
            comms_regional: req("comms_regional_exchange"),
            comms_national: req("comms_national_ixp"),
            comms_subsea: req("comms_subsea_gateway"),
            ext_water: req("ext_water_air_utility"),
            ext_gas: req("ext_gas_wellfield"),
            ext_oil: req("ext_oil_wellfield"),
            ext_coal: req("ext_coal_mine"),
            ext_agg: req("ext_aggregate_quarry"),
            ext_base_metal: req("ext_base_metal_mine"),
            ext_crit_mineral: req("ext_critical_mineral_mine"),
            ext_t4: collect_if(is_1b, catalog, EXT_T4_KEYS),
            agri_staple: req("agri_staple_farm"),
            agri_timber: req("agri_timber_plantation"),
            agri_greenhouse: req("agri_horticulture_greenhouse"),
            agri_fishery: req("agri_poultry_fishery"),
            agri_swine: req("agri_swine_sheep_farm"),
            agri_cattle: req("agri_cattle_dairy_ranch"),
            agri_t4: collect_if(is_1b, catalog, AGRI_T4_KEYS),
            processors_1a: collect_if(true, catalog, PROC_1A_KEYS),
            processors_t4: collect_if(is_1b, catalog, PROC_T4_KEYS),
            mfg_1a: collect_if(true, catalog, MFG_1A_KEYS),
            mfg_t4: collect_if(is_1b, catalog, MFG_T4_KEYS),
            yard_ship: req("yard_shipyard"),
            yard_air: req("yard_aircraft_plant"),
            yard_defense: req("yard_defense_plant"),
            build_civil: req("build_civil_construction"),
            build_heavy: req("build_heavy_epc"),
            hub_port: req("hub_maritime_port"),
            hub_airport: req("hub_airport"),
            warehouse: req("wh_general_logistics_park"),
            housing: req("housing_urban_district"),
            hospital: req("civic_hospital"),
            school: req("civic_school"),
            civic_admin: req("civic_admin_ministry"),
            financial_hub: req("corp_financial_hub"),
            retail_hub: req("corp_retail_hub"),
            media_hub: req("corp_media_hub"),
            research_lab: req("sci_university_campus"),
            military_base: req("mil_ground_garrison"),
        }
    }
}

const PROC_1A_KEYS: &[&str] = &[
    "proc_synthetics_1", "proc_synthetics_2", "proc_synthetics_3",
    "proc_metal_1", "proc_metal_2", "proc_metal_3",
    "proc_oil_refinery_fuel_2", "proc_fuel_3_jet",
    "proc_food_1", "proc_food_2", "proc_food_3",
    "proc_aid_1", "proc_aid_2", "proc_aid_3",
];
const MFG_1A_KEYS: &[&str] = &[
    "mfg_components_1", "mfg_components_2", "mfg_components_3",
    "mfg_structures_1", "mfg_structures_2", "mfg_structures_3",
    "mfg_electronics_1", "mfg_electronics_2", "mfg_electronics_3",
    "mfg_goods_1", "mfg_goods_2", "mfg_goods_3",
];
const EXT_T4_KEYS: &[&str] = &["ext_rare_gas_asu", "ext_rare_earth_fissile_mine"];
const AGRI_T4_KEYS: &[&str] = &["agri_botanical_plantation", "agri_prime_bio_stock"];
const PROC_T4_KEYS: &[&str] = &[
    "proc_synthetics_4", "proc_metal_4", "proc_nuclear_enrichment", "proc_food_4", "proc_aid_4",
];
const MFG_T4_KEYS: &[&str] = &[
    "mfg_components_4", "mfg_structures_4", "mfg_electronics_4_quantum", "mfg_goods_4_luxury",
];

fn collect_if(enabled: bool, catalog: &BalanceCatalog, keys: &[&str]) -> Vec<AssetPresetId> {
    if !enabled {
        return Vec::new();
    }
    keys.iter()
        .filter_map(|k| catalog.preset_by_key(k).map(|p| p.id))
        .collect()
}

/// Plans all non-utility Class A stacks for one active populated `Lithic` node.
pub(crate) fn plan_node_role_stacks(
    node_idx: usize,
    wrec: &EarthWorldNodeRecord,
    tier: TerminalTier,
    is_coastal: bool,
    ids: &EarthPresets,
    out: &mut Vec<PlannedStack>,
) {
    out.clear();
    let pop = wrec.population;
    let push = |out: &mut Vec<PlannedStack>, archetype, preset_id, count, gw| {
        out.push(PlannedStack { archetype, preset_id, count, is_network_gateway: gw });
    };

    let housing_cnt = pop.div_ceil(250_000).clamp(1, 40) as u32;
    push(out, ClassAArchetype::Housing, ids.housing, housing_cnt, false);

    let is_major = tier != TerminalTier::Regional || pop >= 2_500_000;
    let is_megaport = tier == TerminalTier::MegaportGateway;
    if is_major {
        let hub_preset = if is_coastal { ids.hub_port } else { ids.hub_airport };
        push(out, ClassAArchetype::TransportHub, hub_preset, 1, false);
        if is_megaport {
            push(out, ClassAArchetype::TransportHub, ids.hub_airport, 1, false);
        }
        push(out, ClassAArchetype::Warehouse, ids.warehouse, if is_megaport { 2 } else { 1 }, false);
        push(out, ClassAArchetype::Hospital, ids.hospital, 1, false);
        push(out, ClassAArchetype::School, ids.school, 1, false);
        push(out, ClassAArchetype::CivicAdmin, ids.civic_admin, 1, true);
        push(out, ClassAArchetype::RetailHub, ids.retail_hub, 1, false);
        let comms = if is_coastal { ids.comms_subsea } else { ids.comms_national };
        push(out, ClassAArchetype::CommsHub, comms, 1, true);
        push(out, ClassAArchetype::Construction, ids.build_civil, 1, false);
    } else if pop >= 1_000_000 {
        push(out, ClassAArchetype::Hospital, ids.hospital, 1, false);
        push(out, ClassAArchetype::CivicAdmin, ids.civic_admin, 1, true);
        push(out, ClassAArchetype::CommsHub, ids.comms_regional, 1, true);
        push(out, ClassAArchetype::RetailHub, ids.retail_hub, 1, false);
    }

    if is_megaport || pop >= 5_000_000 || (is_major && node_idx.is_multiple_of(5)) {
        push(out, ClassAArchetype::FinancialHub, ids.financial_hub, 1, true);
        push(out, ClassAArchetype::MediaHub, ids.media_hub, 1, false);
        push(out, ClassAArchetype::ResearchLab, ids.research_lab, 1, false);
        push(out, ClassAArchetype::MilitaryBase, ids.military_base, 1, false);
        push(out, ClassAArchetype::Construction, ids.build_heavy, 1, false);
        let yard = if is_coastal && node_idx.is_multiple_of(2) {
            ids.yard_ship
        } else if node_idx.is_multiple_of(3) {
            ids.yard_air
        } else {
            ids.yard_defense
        };
        push(out, ClassAArchetype::HeavyYard, yard, 1, false);
    }

    plan_primary_and_industrial(node_idx, wrec, is_major, is_megaport, is_coastal, ids, out);
}

fn plan_primary_and_industrial(
    node_idx: usize,
    wrec: &EarthWorldNodeRecord,
    is_major: bool,
    is_megaport: bool,
    is_coastal: bool,
    ids: &EarthPresets,
    out: &mut Vec<PlannedStack>,
) {
    let push = |out: &mut Vec<PlannedStack>, archetype, preset_id, count| {
        out.push(PlannedStack { archetype, preset_id, count, is_network_gateway: false });
    };

    // Extractive stacks on resource-bearing or selected nodes (keep total stack count lean).
    if is_major || node_idx.is_multiple_of(4) {
        let g = &wrec.deposit_grades;
        if node_idx.is_multiple_of(3) || is_major {
            push(out, ClassAArchetype::Extractor, ids.ext_water, 1);
        }
        if g[1] >= 0.55 && node_idx.is_multiple_of(6) {
            push(out, ClassAArchetype::Extractor, ids.ext_gas, 1);
        }
        if g[2] >= 0.55 && node_idx.is_multiple_of(7) {
            push(out, ClassAArchetype::Extractor, ids.ext_oil, 1);
        }
        if g[8] >= 0.60 && node_idx.is_multiple_of(6) {
            push(out, ClassAArchetype::Extractor, ids.ext_coal, 1);
        }
        if g[4] >= 0.50 && node_idx.is_multiple_of(5) {
            push(out, ClassAArchetype::Extractor, ids.ext_agg, 1);
        }
        if g[5] >= 0.55 && node_idx.is_multiple_of(7) {
            push(out, ClassAArchetype::Extractor, ids.ext_base_metal, 1);
        }
        if g[6] >= 0.60 && node_idx.is_multiple_of(11) {
            push(out, ClassAArchetype::Extractor, ids.ext_crit_mineral, 1);
        }
        if !ids.ext_t4.is_empty() && (is_megaport || (is_major && node_idx.is_multiple_of(4))) {
            let p = ids.ext_t4[node_idx % ids.ext_t4.len()];
            push(out, ClassAArchetype::Extractor, p, 1);
        }
    }

    // Agricultural & fishery stacks on fertile or coastal nodes.
    if wrec.biosphere_fertility >= 0.35 && (is_major || node_idx.is_multiple_of(4)) {
        let agri_preset = if is_coastal && node_idx.is_multiple_of(2) {
            ids.agri_fishery
        } else {
            match node_idx % 6 {
                0 => ids.agri_staple,
                1 => ids.agri_timber,
                2 => ids.agri_greenhouse,
                3 => ids.agri_fishery,
                4 => ids.agri_swine,
                _ => ids.agri_cattle,
            }
        };
        push(out, ClassAArchetype::AgriProducer, agri_preset, 1);
        if !ids.agri_t4.is_empty() && is_megaport {
            let p = ids.agri_t4[node_idx % ids.agri_t4.len()];
            push(out, ClassAArchetype::AgriProducer, p, 1);
        }
    }

    // Processors and manufacturers rotating cleanly across all T1..T3 (and T4 in Trial1b).
    if (is_major || wrec.population >= 1_500_000) && !ids.processors_1a.is_empty() {
        let p = ids.processors_1a[node_idx % ids.processors_1a.len()];
        push(out, ClassAArchetype::Processor, p, 1);
        if is_megaport {
            let p2 = ids.processors_1a[(node_idx + 5) % ids.processors_1a.len()];
            if p2 != p {
                push(out, ClassAArchetype::Processor, p2, 1);
            }
        }
    }
    if (is_major || wrec.population >= 1_500_000) && !ids.mfg_1a.is_empty() {
        let m = ids.mfg_1a[node_idx % ids.mfg_1a.len()];
        push(out, ClassAArchetype::Manufacturer, m, 1);
    }
    if is_major && !ids.processors_t4.is_empty() {
        let p4 = ids.processors_t4[node_idx % ids.processors_t4.len()];
        push(out, ClassAArchetype::Processor, p4, 1);
    }
    if is_megaport && !ids.mfg_t4.is_empty() {
        let m4 = ids.mfg_t4[node_idx % ids.mfg_t4.len()];
        push(out, ClassAArchetype::Manufacturer, m4, 1);
    }
}
