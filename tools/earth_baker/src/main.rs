#![forbid(unsafe_code)]

//! Offline GIS raster baker producing `assets/seeds/earth_8000.soseed` from
//! NOAA ETOPO 2022 (elevation/bathymetry/ruggedness) and NASA Blue Marble Next Generation (RGB).

use std::path::PathBuf;

use clap::Parser;
use sim_core::{EARTH_NODE_COUNT, SurfaceDomain, generate_fibonacci_lattice};
use sim_data::{EarthNodeRecord, EarthSeed};

/// CLI options for baking Earth's deterministic 8,000-node geographic seed.
#[derive(Debug, Parser)]
#[command(name = "earth_baker", about = "Bake NOAA ETOPO 2022 + NASA Blue Marble into earth_8000.soseed")]
struct Args {
    /// Path to NOAA ETOPO 2022 equirectangular `GeoTIFF` raster.
    #[arg(long)]
    etopo: Option<PathBuf>,

    /// Path to NASA Blue Marble Next Generation equirectangular image (PNG/JPG/TIFF).
    #[arg(long)]
    blue_marble: Option<PathBuf>,

    /// Output path for the compact binary `EarthSeed` file.
    #[arg(long, default_value = "assets/seeds/earth_8000.soseed")]
    output: PathBuf,

    /// Generate a deterministic synthetic preview seed without external GIS rasters.
    #[arg(long, default_value_t = false)]
    synthetic_preview: bool,
}

fn main() {
    let args = Args::parse();
    let lattice = generate_fibonacci_lattice(EARTH_NODE_COUNT);

    if args.synthetic_preview {
        let records = lattice
            .iter()
            .map(|p| {
                let is_polar = p.z.abs() > 0.92;
                EarthNodeRecord {
                    elevation_m: if is_polar { 250.0 } else { -2_000.0 },
                    ruggedness: 0.05,
                    geo_rgb: if is_polar { [225, 232, 238] } else { [22, 54, 96] },
                    substrate: if is_polar {
                        SurfaceDomain::Cryospheric
                    } else {
                        SurfaceDomain::Hydrospheric
                    },
                    land_fraction: if is_polar { 1.0 } else { 0.0 },
                }
            })
            .collect();

        let seed = EarthSeed {
            node_count: EARTH_NODE_COUNT,
            records,
        };
        if let Err(err) = seed.write_to_path(&args.output) {
            eprintln!("failed to write synthetic EarthSeed: {err}");
            std::process::exit(1);
        }
        println!(
            "wrote synthetic preview seed ({} nodes) to {}",
            seed.node_count,
            args.output.display()
        );
        return;
    }

    println!(
        "earth_baker scaffold ready (lattice={} nodes, etopo={:?}, blue_marble={:?}, output={})",
        lattice.len(),
        args.etopo,
        args.blue_marble,
        args.output.display()
    );
}
