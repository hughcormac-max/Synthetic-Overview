#![forbid(unsafe_code)]

//! Offline GIS raster & demographic baker producing `earth_32000.soseed` (`SOEARTH1` v1)
//! and the companion Trial-1 world seed (`SOWORLD1` + `earth_countries.ron`).

mod error;
mod raster;
mod sampler;
mod world;

#[cfg(test)]
mod tests;

use std::fs;
use std::path::PathBuf;

use clap::Parser;
use sim_data::EarthSeed;

use crate::error::BakerError;
use crate::raster::{ElevationRaster, RgbRaster};
use crate::sampler::{
    BakeSummary, FootprintConfig, bake_earth_seed, generate_synthetic_preview,
};
use crate::world::{WorldBakeInputs, run_world_bake};

/// CLI options for baking Earth's geographic and Trial-1 socio-resource seeds.
#[derive(Debug, Parser)]
#[command(
    name = "earth_baker",
    about = "Bake NOAA ETOPO 2022 + NASA Blue Marble (SOEARTH1) and Trial-1 world layer (SOWORLD1)"
)]
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct Args {
    /// Path to NOAA ETOPO 2022 equirectangular `GeoTIFF` raster.
    #[arg(long)]
    pub etopo: Option<PathBuf>,

    /// Path to NASA Blue Marble Next Generation equirectangular image (PNG/JPG/TIFF).
    #[arg(long)]
    pub blue_marble: Option<PathBuf>,

    /// Output path for the compact binary `EarthSeed` file (`SOEARTH1` v1).
    #[arg(long, default_value = "assets/seeds/earth_32000.soseed")]
    pub output: PathBuf,

    /// Generate a deterministic synthetic preview `SOEARTH1` seed without external GIS rasters.
    #[arg(long, default_value_t = false)]
    pub synthetic_preview: bool,

    /// Run companion Trial-1 `SOWORLD1` + `earth_countries.ron` baking mode.
    #[arg(long, default_value_t = false)]
    pub bake_world: bool,

    /// Existing `SOEARTH1` binary aligned to canonical Fibonacci node indices.
    #[arg(long, default_value = "assets/seeds/earth_32000.soseed")]
    pub earth_seed: PathBuf,

    /// Path to Natural Earth 1:10m Admin-0 `GeoJSON` polygons (`ISO_A3` / `SOV_A3`).
    #[arg(long)]
    pub natural_earth_geojson: Option<PathBuf>,

    /// Path to NASA SEDAC GPW v4.11 population density `GeoTIFF`.
    #[arg(long)]
    pub gpw_population_tif: Option<PathBuf>,

    /// Path to OECD SDMX-CSV demographic table.
    #[arg(long)]
    pub oecd_csv: Option<PathBuf>,

    /// Path to World Bank WDI fallback CSV table.
    #[arg(long)]
    pub wdi_csv: Option<PathBuf>,

    /// Path to UN WPP 2024 age bracket & 2030 population CSV table.
    #[arg(long)]
    pub un_wpp_csv: Option<PathBuf>,

    /// Output path for companion binary `SOWORLD1` seed.
    #[arg(long, default_value = "assets/seeds/earth_32000_trial1.soworld")]
    pub world_output: PathBuf,

    /// Output path for auditable RON country seed table.
    #[arg(long, default_value = "assets/seeds/earth_countries.ron")]
    pub countries_output: PathBuf,

    /// Generate a deterministic synthetic `SOWORLD1` preview without external datasets.
    #[arg(long, default_value_t = false)]
    pub synthetic_world_preview: bool,
}

/// Result metadata emitted after writing a baked `EarthSeed` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BakeReport {
    pub summary: BakeSummary,
    pub output_path: PathBuf,
    pub byte_size: u64,
}

pub(crate) fn run(args: &Args) -> Result<BakeReport, BakerError> {
    let seed = build_seed(args)?;
    seed.write_to_path(&args.output)?;
    let byte_size = fs::metadata(&args.output)
        .map_err(|source| BakerError::Io {
            path: args.output.clone(),
            source,
        })?
        .len();

    Ok(BakeReport {
        summary: BakeSummary::from_seed(&seed),
        output_path: args.output.clone(),
        byte_size,
    })
}

fn build_seed(args: &Args) -> Result<EarthSeed, BakerError> {
    if args.synthetic_preview {
        return Ok(generate_synthetic_preview());
    }

    let etopo_path = args
        .etopo
        .as_deref()
        .ok_or(BakerError::MissingRequiredArg("--etopo"))?;
    let blue_marble_path = args
        .blue_marble
        .as_deref()
        .ok_or(BakerError::MissingRequiredArg("--blue-marble"))?;

    let elevation = ElevationRaster::from_geotiff_path(etopo_path)?;
    let rgb = RgbRaster::from_image_path(blue_marble_path)?;
    Ok(bake_earth_seed(&elevation, &rgb, FootprintConfig::default()))
}

fn main() {
    let args = Args::parse();
    if args.bake_world {
        let inputs = WorldBakeInputs {
            earth_seed_path: &args.earth_seed,
            natural_earth_geojson: args.natural_earth_geojson.as_deref(),
            gpw_population_tif: args.gpw_population_tif.as_deref(),
            oecd_csv: args.oecd_csv.as_deref(),
            wdi_csv: args.wdi_csv.as_deref(),
            un_wpp_csv: args.un_wpp_csv.as_deref(),
            world_output: &args.world_output,
            countries_output: &args.countries_output,
            synthetic_preview: args.synthetic_world_preview,
        };
        match run_world_bake(&inputs) {
            Ok(report) => println!(
                "baked SOWORLD1 ({} nodes, {} countries, pop={}) -> {} ({} bytes)",
                report.node_count,
                report.country_count,
                report.total_population,
                args.world_output.display(),
                report.world_bytes
            ),
            Err(err) => {
                eprintln!("earth_baker world error: {err}");
                std::process::exit(1);
            }
        }
        return;
    }

    match run(&args) {
        Ok(report) => {
            let mode = if args.synthetic_preview {
                "synthetic preview"
            } else {
                "real-world GIS"
            };
            println!(
                "baked {mode} EarthSeed ({} nodes: ocean={}, land={}, cryo={}) -> {} ({} bytes)",
                report.summary.total,
                report.summary.ocean,
                report.summary.land,
                report.summary.cryo,
                report.output_path.display(),
                report.byte_size
            );
        }
        Err(err) => {
            eprintln!("earth_baker error: {err}");
            std::process::exit(1);
        }
    }
}
