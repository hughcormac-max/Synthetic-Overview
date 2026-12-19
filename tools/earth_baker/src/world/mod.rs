//! Orchestrates companion `SOWORLD1` + `assets/seeds/earth_countries.ron` baking.

pub mod demographics;
pub mod environment;
pub mod population;
pub mod sovereignty;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use sim_core::{AdminStatus, SurfaceDomain, generate_fibonacci_lattice, unit_pos_to_lat_lon_deg};
use sim_data::{
    CountrySeedTable, EarthSeed, EarthWorldNodeRecord, EarthWorldSeed, NO_SOVEREIGN_COUNTRY,
};

use crate::error::BakerError;
use crate::raster::ElevationRaster;
use crate::world::demographics::{
    build_country_seed_table, parse_oecd_sdmx_csv, parse_un_wpp_csv, parse_wdi_csv,
};
use crate::world::environment::derive_node_environment;
use crate::world::population::{sample_gpw_weight, scale_country_populations};
use crate::world::sovereignty::{lookup_sovereignty, parse_natural_earth_geojson};

/// Input paths for real-world `SOWORLD1` + `earth_countries.ron` baking.
#[derive(Debug, Clone)]
pub struct WorldBakeInputs<'a> {
    pub earth_seed_path: &'a Path,
    pub natural_earth_geojson: Option<&'a Path>,
    pub gpw_population_tif: Option<&'a Path>,
    pub oecd_csv: Option<&'a Path>,
    pub wdi_csv: Option<&'a Path>,
    pub un_wpp_csv: Option<&'a Path>,
    pub world_output: &'a Path,
    pub countries_output: &'a Path,
    pub synthetic_preview: bool,
}

/// Summary printed after writing `SOWORLD1` and `earth_countries.ron`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldBakeReport {
    pub node_count: usize,
    pub country_count: usize,
    pub total_population: u64,
    pub world_bytes: u64,
}

/// Executes the layered world-seed baking pipeline without modifying `SOEARTH1` v1.
pub fn run_world_bake(inputs: &WorldBakeInputs<'_>) -> Result<WorldBakeReport, BakerError> {
    let earth_seed = EarthSeed::read_from_path(inputs.earth_seed_path)?;
    let (world_seed, countries) = if inputs.synthetic_preview {
        bake_synthetic_world(&earth_seed)
    } else {
        let geo_path = inputs
            .natural_earth_geojson
            .ok_or(BakerError::MissingRequiredArg("--natural-earth-geojson"))?;
        let geo_str = read_string(geo_path)?;
        let polygons = parse_natural_earth_geojson(&geo_str)?;

        let gpw = match inputs.gpw_population_tif {
            Some(p) => Some(ElevationRaster::from_geotiff_path(p)?),
            None => None,
        };
        let oecd = match inputs.oecd_csv {
            Some(p) => parse_oecd_sdmx_csv(&read_string(p)?)?,
            None => HashMap::new(),
        };
        let wdi = match inputs.wdi_csv {
            Some(p) => parse_wdi_csv(&read_string(p)?)?,
            None => HashMap::new(),
        };
        let wpp = match inputs.un_wpp_csv {
            Some(p) => parse_un_wpp_csv(&read_string(p)?)?,
            None => HashMap::new(),
        };

        bake_real_world(&earth_seed, &polygons, gpw.as_ref(), &oecd, &wdi, &wpp)
    };

    world_seed.write_to_path(inputs.world_output)?;
    write_countries_ron(inputs.countries_output, &countries)?;
    let world_bytes = fs::metadata(inputs.world_output)
        .map_err(|source| BakerError::Io {
            path: inputs.world_output.to_path_buf(),
            source,
        })?
        .len();
    let total_population = world_seed.records.iter().map(|r| r.population).sum();

    Ok(WorldBakeReport {
        node_count: world_seed.records.len(),
        country_count: countries.countries.len(),
        total_population,
        world_bytes,
    })
}

fn bake_synthetic_world(earth_seed: &EarthSeed) -> (EarthWorldSeed, CountrySeedTable) {
    let countries = build_country_seed_table(
        &[("SYN".to_string(), "Synthetic Earth".to_string())],
        &HashMap::new(),
        &HashMap::new(),
        &HashMap::new(),
    );
    let lattice = generate_fibonacci_lattice(earth_seed.node_count);
    let assigns: Vec<Option<usize>> = earth_seed
        .records
        .iter()
        .map(|r| (r.land_fraction >= 0.5).then_some(0usize))
        .collect();
    let weights: Vec<f64> = assigns.iter().map(|a| if a.is_some() { 1.0 } else { 0.0 }).collect();
    let pops = scale_country_populations(&assigns, &weights, &[countries.countries[0].target_pop_2030]);

    let records = earth_seed
        .records
        .iter()
        .enumerate()
        .map(|(i, geo)| {
            let (lat, _) = unit_pos_to_lat_lon_deg(lattice[i]);
            let env = derive_node_environment(i as u32, lat, geo);
            EarthWorldNodeRecord {
                sovereign_country_idx: if assigns[i].is_some() { 0 } else { NO_SOVEREIGN_COUNTRY },
                primary_culture_idx: 0,
                admin_status: AdminStatus::Core,
                flags: u8::from(assigns[i].is_some()),
                population: pops[i],
                biosphere_fertility: env.biosphere_fertility,
                local_insolation_factor: env.local_insolation_factor,
                geothermal_kinetic_potential: env.geothermal_kinetic_potential,
                wind_capacity_factor: env.wind_capacity_factor,
                hydro_potential: env.hydro_potential,
                deposit_grades: env.deposit_grades,
            }
        })
        .collect();

    (EarthWorldSeed { node_count: earth_seed.node_count, records }, countries)
}

fn bake_real_world(
    earth_seed: &EarthSeed,
    polygons: &[sovereignty::CountryPolygon],
    gpw: Option<&ElevationRaster>,
    oecd: &HashMap<String, demographics::OecdCountryData>,
    wdi: &HashMap<String, demographics::WdiCountryData>,
    wpp: &HashMap<String, demographics::UnWppCountryData>,
) -> (EarthWorldSeed, CountrySeedTable) {
    let mut iso_list: Vec<(String, String)> = Vec::new();
    let mut iso_to_idx: HashMap<String, usize> = HashMap::new();
    for poly in polygons {
        let label = if poly.name.is_empty() { poly.sov_a3.clone() } else { poly.name.clone() };
        if let Some(&idx) = iso_to_idx.get(&poly.sov_a3) {
            if poly.admin_status == AdminStatus::Core && !poly.name.is_empty() {
                iso_list[idx].1 = label;
            }
        } else {
            let idx = iso_list.len();
            iso_to_idx.insert(poly.sov_a3.clone(), idx);
            iso_list.push((poly.sov_a3.clone(), label));
        }
    }
    let countries = build_country_seed_table(&iso_list, oecd, wdi, wpp);
    let targets: Vec<u64> = countries.countries.iter().map(|c| c.target_pop_2030).collect();

    let lattice = generate_fibonacci_lattice(earth_seed.node_count);
    let mut assigns = Vec::with_capacity(earth_seed.records.len());
    let mut statuses = Vec::with_capacity(earth_seed.records.len());
    let mut weights = Vec::with_capacity(earth_seed.records.len());

    for (i, &pos) in lattice.iter().enumerate() {
        let (lat, lon) = unit_pos_to_lat_lon_deg(pos);
        if earth_seed.records[i].substrate == SurfaceDomain::Hydrospheric {
            assigns.push(None);
            statuses.push(AdminStatus::Core);
            weights.push(0.0);
            continue;
        }
        if let Some((iso, status)) = lookup_sovereignty(polygons, lat, lon) {
            assigns.push(iso_to_idx.get(iso).copied());
            statuses.push(status);
        } else {
            assigns.push(None);
            statuses.push(AdminStatus::Core);
        }
        weights.push(gpw.map_or(1.0, |r| sample_gpw_weight(r, lat, lon)));
    }

    let pops = scale_country_populations(&assigns, &weights, &targets);
    let records = earth_seed
        .records
        .iter()
        .enumerate()
        .map(|(i, geo)| {
            let (lat, _) = unit_pos_to_lat_lon_deg(lattice[i]);
            let env = derive_node_environment(i as u32, lat, geo);
            let c_idx = assigns[i].map_or(NO_SOVEREIGN_COUNTRY, |v| v as u16);
            EarthWorldNodeRecord {
                sovereign_country_idx: c_idx,
                primary_culture_idx: if c_idx == NO_SOVEREIGN_COUNTRY { 0 } else { c_idx },
                admin_status: statuses[i],
                flags: u8::from(c_idx != NO_SOVEREIGN_COUNTRY),
                population: pops[i],
                biosphere_fertility: env.biosphere_fertility,
                local_insolation_factor: env.local_insolation_factor,
                geothermal_kinetic_potential: env.geothermal_kinetic_potential,
                wind_capacity_factor: env.wind_capacity_factor,
                hydro_potential: env.hydro_potential,
                deposit_grades: env.deposit_grades,
            }
        })
        .collect();

    (EarthWorldSeed { node_count: earth_seed.node_count, records }, countries)
}

fn read_string(path: &Path) -> Result<String, BakerError> {
    fs::read_to_string(path).map_err(|source| BakerError::Io {
        path: path.to_path_buf(),
        source,
    })
}

fn write_countries_ron(path: &Path, table: &CountrySeedTable) -> Result<(), BakerError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|source| BakerError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    }
    let text = ron::ser::to_string_pretty(table, ron::ser::PrettyConfig::default())?;
    fs::write(path, text).map_err(|source| BakerError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    Ok(())
}
