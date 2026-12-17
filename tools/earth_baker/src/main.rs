#![forbid(unsafe_code)]

//! Offline GIS raster baker producing `assets/seeds/earth_32000.soseed` from
//! NOAA ETOPO 2022 (elevation/bathymetry/ruggedness) and NASA Blue Marble Next Generation (RGB).

mod error;
mod raster;
mod sampler;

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

/// CLI options for baking Earth's deterministic 32,000-node geographic seed.
#[derive(Debug, Parser)]
#[command(
    name = "earth_baker",
    about = "Bake NOAA ETOPO 2022 + NASA Blue Marble into earth_32000.soseed"
)]
pub(crate) struct Args {
    /// Path to NOAA ETOPO 2022 equirectangular `GeoTIFF` raster.
    #[arg(long)]
    pub etopo: Option<PathBuf>,

    /// Path to NASA Blue Marble Next Generation equirectangular image (PNG/JPG/TIFF).
    #[arg(long)]
    pub blue_marble: Option<PathBuf>,

    /// Output path for the compact binary `EarthSeed` file.
    #[arg(long, default_value = "assets/seeds/earth_32000.soseed")]
    pub output: PathBuf,

    /// Generate a deterministic synthetic preview seed without external GIS rasters.
    #[arg(long, default_value_t = false)]
    pub synthetic_preview: bool,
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
