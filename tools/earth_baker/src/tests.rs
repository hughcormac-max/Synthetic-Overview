//! Unit and end-to-end tests for equirectangular raster loading, footprint sampling,
//! antimeridian wrapping, classification, and `EarthSeed` binary round-tripping.

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use image::{Rgb, RgbImage};
use sim_core::{
    EARTH_NODE_COUNT, SurfaceDomain, generate_fibonacci_lattice, unit_pos_to_lat_lon_deg,
};
use sim_data::{EARTH_SEED_HEADER_BYTES, EARTH_SEED_RECORD_BYTES, EarthSeed};
use tiff::encoder::{TiffEncoder, colortype};

use crate::error::BakerError;
use crate::raster::{ElevationRaster, RgbRaster, lat_lon_to_row_col};
use crate::sampler::{FootprintConfig, bake_earth_seed, sample_footprint_at_lat_lon};
use crate::{Args, run};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(label: &str) -> PathBuf {
    let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "earth_baker_test_{label}_{}_{id}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

fn encode_geotiff<C: colortype::ColorType>(width: u32, height: u32, data: &[C::Inner]) -> Vec<u8>
where
    [C::Inner]: tiff::encoder::TiffValue,
{
    let mut cursor = Cursor::new(Vec::new());
    let mut encoder = TiffEncoder::new(&mut cursor).expect("create tiff encoder");
    encoder
        .write_image::<C>(width, height, data)
        .expect("write tiff image");
    cursor.into_inner()
}

fn approx_eq(a: f32, b: f32, eps: f32) -> bool {
    (a - b).abs() <= eps
}

fn synthesize_world_rasters(etopo_path: &Path, rgb_path: &Path, width: u32, height: u32) {
    let mut elev = vec![-3_500.0_f32; (width * height) as usize];
    let mut img = RgbImage::from_pixel(width, height, Rgb([18, 48, 92]));

    for row in 0..height {
        let lat = 90.0 - (f64::from(row) + 0.5) / f64::from(height) * 180.0;
        for col in 0..width {
            let lon = (f64::from(col) + 0.5) / f64::from(width) * 360.0 - 180.0;
            let idx = (row * width + col) as usize;

            if lat >= 70.0 {
                elev[idx] = 1_800.0;
                img.put_pixel(col, row, Rgb([236, 242, 248]));
            } else if (-20.0..=20.0).contains(&lat) && (-20.0..=20.0).contains(&lon) {
                elev[idx] = 250.0;
                img.put_pixel(col, row, Rgb([80, 140, 60]));
            } else if (25.0..=45.0).contains(&lat) && (70.0..=100.0).contains(&lon) {
                let is_peak = (row + col) % 2 == 0;
                elev[idx] = if is_peak { 3_500.0 } else { 500.0 };
                let color = if is_peak {
                    Rgb([140, 130, 120])
                } else {
                    Rgb([100, 90, 80])
                };
                img.put_pixel(col, row, color);
            } else if (-30.0..=-10.0).contains(&lat) && (-80.0..=-60.0).contains(&lon) {
                elev[idx] = 4_500.0;
                img.put_pixel(col, row, Rgb([240, 245, 250]));
            } else if (-15.0..=15.0).contains(&lat) && (lon >= 170.0 || lon <= -170.0) {
                elev[idx] = 400.0;
                let color = if lon >= 0.0 {
                    Rgb([140, 100, 60])
                } else {
                    Rgb([180, 140, 80])
                };
                img.put_pixel(col, row, color);
            }
        }
    }

    let tiff_bytes = encode_geotiff::<colortype::Gray32Float>(width, height, &elev);
    fs::write(etopo_path, tiff_bytes).expect("write synthetic GeoTIFF");
    img.save(rgb_path).expect("write synthetic Blue Marble PNG");
}

#[test]
fn lat_lon_mapping_clamps_latitude_and_wraps_longitude() {
    let (w, h) = (360, 180);
    assert_eq!(lat_lon_to_row_col(90.0, -180.0, w, h), (0, 0));
    assert_eq!(lat_lon_to_row_col(95.0, -180.0, w, h), (0, 0));
    assert_eq!(lat_lon_to_row_col(-90.0, 0.0, w, h), (179, 180));
    assert_eq!(lat_lon_to_row_col(-95.0, 0.0, w, h), (179, 180));

    assert_eq!(lat_lon_to_row_col(0.0, 180.0, w, h), (90, 0));
    assert_eq!(lat_lon_to_row_col(0.0, 180.5, w, h), (90, 0));
    assert_eq!(lat_lon_to_row_col(0.0, -180.5, w, h), (90, 359));
    assert_eq!(lat_lon_to_row_col(0.0, 540.0, w, h), (90, 0));
}

#[test]
fn geotiff_loader_supports_all_required_sample_formats() {
    let f32_raw = encode_geotiff::<colortype::Gray32Float>(2, 2, &[-1200.5, 0.0, 450.25, 8848.0]);
    let float32 = ElevationRaster::from_geotiff_reader(Cursor::new(f32_raw)).expect("decode f32");
    assert!(approx_eq(float32.sample_lat_lon(45.0, -90.0), -1200.5, 1e-4));
    assert!(approx_eq(float32.sample_lat_lon(-45.0, 90.0), 8848.0, 1e-4));

    let f64_raw = encode_geotiff::<colortype::Gray64Float>(2, 2, &[-500.0, 100.0, 200.0, 3000.5]);
    let float64 = ElevationRaster::from_geotiff_reader(Cursor::new(f64_raw)).expect("decode f64");
    assert!(approx_eq(float64.sample_lat_lon(-45.0, 90.0), 3000.5, 1e-3));

    let i16_raw = encode_geotiff::<colortype::GrayI16>(2, 2, &[-4000, -10, 500, 4200]);
    let signed16 = ElevationRaster::from_geotiff_reader(Cursor::new(i16_raw)).expect("decode i16");
    assert!(approx_eq(signed16.sample_lat_lon(45.0, -90.0), -4000.0, 1e-4));
    assert!(approx_eq(signed16.sample_lat_lon(-45.0, 90.0), 4200.0, 1e-4));

    let i32_raw = encode_geotiff::<colortype::GrayI32>(2, 2, &[-10_994, 0, 1234, 8848]);
    let signed32 = ElevationRaster::from_geotiff_reader(Cursor::new(i32_raw)).expect("decode i32");
    assert!(approx_eq(signed32.sample_lat_lon(45.0, -90.0), -10_994.0, 1e-4));

    let u16_raw = encode_geotiff::<colortype::Gray16>(2, 2, &[0, 150, 900, 5200]);
    let unsigned16 = ElevationRaster::from_geotiff_reader(Cursor::new(u16_raw)).expect("decode u16");
    assert!(approx_eq(unsigned16.sample_lat_lon(-45.0, 90.0), 5200.0, 1e-4));
}

#[test]
fn end_to_end_bake_round_trip_and_geographic_verification() {
    let dir = unique_temp_dir("e2e");
    let etopo_path = dir.join("etopo_synth.tif");
    let rgb_path = dir.join("blue_marble_synth.png");
    let out_path = dir.join("earth_32000.soseed");
    synthesize_world_rasters(&etopo_path, &rgb_path, 360, 180);

    let args = Args {
        etopo: Some(etopo_path.clone()),
        blue_marble: Some(rgb_path.clone()),
        output: out_path.clone(),
        synthetic_preview: false,
        bake_world: false,
        earth_seed: PathBuf::from("assets/seeds/earth_32000.soseed"),
        natural_earth_geojson: None,
        gpw_population_tif: None,
        oecd_csv: None,
        wdi_csv: None,
        un_wpp_csv: None,
        world_output: dir.join("world.soworld"),
        countries_output: dir.join("countries.ron"),
        synthetic_world_preview: false,
    };
    let report = run(&args).expect("run end-to-end bake");

    let expected_bytes =
        (EARTH_SEED_HEADER_BYTES + EARTH_NODE_COUNT as usize * EARTH_SEED_RECORD_BYTES) as u64;
    assert_eq!(report.byte_size, expected_bytes);
    assert_eq!(report.summary.total, EARTH_NODE_COUNT as usize);
    assert_eq!(
        report.summary.ocean + report.summary.land + report.summary.cryo,
        EARTH_NODE_COUNT as usize
    );

    let decoded = EarthSeed::read_from_path(&out_path).expect("read baked seed");
    let elevation = ElevationRaster::from_geotiff_path(&etopo_path).expect("reload geotiff");
    let rgb = RgbRaster::from_image_path(&rgb_path).expect("reload png");
    assert_eq!(decoded, bake_earth_seed(&elevation, &rgb, FootprintConfig::default()));

    let mut checked = [0usize; 6];
    for (unit_pos, rec) in generate_fibonacci_lattice(EARTH_NODE_COUNT)
        .iter()
        .zip(&decoded.records)
    {
        let (lat, lon) = unit_pos_to_lat_lon_deg(*unit_pos);
        if (-50.0..=-35.0).contains(&lat) && (10.0..=50.0).contains(&lon) {
            assert_eq!(rec.substrate, SurfaceDomain::Hydrospheric);
            assert!(approx_eq(rec.land_fraction, 0.0, 1e-6));
            assert!(approx_eq(rec.elevation_m, -3_500.0, 1e-3));
            assert!(rec.ruggedness < 0.01);
            assert_eq!(rec.geo_rgb, [18, 48, 92]);
            checked[0] += 1;
        } else if (-15.0..=15.0).contains(&lat) && (-15.0..=15.0).contains(&lon) {
            assert_eq!(rec.substrate, SurfaceDomain::Lithic);
            assert!(approx_eq(rec.land_fraction, 1.0, 1e-6));
            assert!(approx_eq(rec.elevation_m, 250.0, 1e-3));
            assert!(rec.ruggedness < 0.01);
            assert_eq!(rec.geo_rgb, [80, 140, 60]);
            checked[1] += 1;
        } else if (28.0..=42.0).contains(&lat) && (73.0..=97.0).contains(&lon) {
            assert_eq!(rec.substrate, SurfaceDomain::Lithic);
            assert!(approx_eq(rec.land_fraction, 1.0, 1e-6));
            assert!(rec.ruggedness > 0.65);
            assert!((1_200.0..=2_800.0).contains(&rec.elevation_m));
            assert!((105..=135).contains(&rec.geo_rgb[0]));
            assert!((95..=125).contains(&rec.geo_rgb[1]));
            assert!((85..=115).contains(&rec.geo_rgb[2]));
            checked[2] += 1;
        } else if lat >= 74.0 {
            assert_eq!(rec.substrate, SurfaceDomain::Cryospheric);
            assert!(approx_eq(rec.land_fraction, 1.0, 1e-6));
            assert_eq!(rec.geo_rgb, [236, 242, 248]);
            checked[3] += 1;
        } else if (-26.0..=-14.0).contains(&lat) && (-76.0..=-64.0).contains(&lon) {
            assert_eq!(rec.substrate, SurfaceDomain::Cryospheric);
            assert!(approx_eq(rec.land_fraction, 1.0, 1e-6));
            assert!(approx_eq(rec.elevation_m, 4_500.0, 1e-3));
            checked[4] += 1;
        } else if (-10.0..=10.0).contains(&lat) && lon.abs() >= 179.7 {
            assert_eq!(rec.substrate, SurfaceDomain::Lithic);
            assert!(approx_eq(rec.land_fraction, 1.0, 1e-6));
            assert!(approx_eq(rec.elevation_m, 400.0, 1e-3));
            assert!(rec.geo_rgb[0] > 142 && rec.geo_rgb[0] < 178);
            assert!(rec.geo_rgb[1] > 102 && rec.geo_rgb[1] < 138);
            assert!(rec.geo_rgb[2] > 61 && rec.geo_rgb[2] < 79);
            checked[5] += 1;
        }
    }

    for (region_idx, &count) in checked.iter().enumerate() {
        assert!(count > 0, "expected Fibonacci nodes in region {region_idx}");
    }

    let seam = sample_footprint_at_lat_lon(0.0, 180.0, &elevation, &rgb, FootprintConfig::default());
    assert_eq!(seam.substrate, SurfaceDomain::Lithic);
    assert!(approx_eq(seam.land_fraction, 1.0, 1e-6));
    assert!(approx_eq(seam.elevation_m, 400.0, 1e-3));
    assert!((152..=168).contains(&seam.geo_rgb[0]));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_validation_and_synthetic_preview_round_trip() {
    let dir = unique_temp_dir("cli");
    let out_path = dir.join("preview.soseed");

    let missing_etopo = Args {
        etopo: None,
        blue_marble: Some(dir.join("bm.png")),
        output: out_path.clone(),
        synthetic_preview: false,
        bake_world: false,
        earth_seed: PathBuf::from("assets/seeds/earth_32000.soseed"),
        natural_earth_geojson: None,
        gpw_population_tif: None,
        oecd_csv: None,
        wdi_csv: None,
        un_wpp_csv: None,
        world_output: dir.join("world.soworld"),
        countries_output: dir.join("countries.ron"),
        synthetic_world_preview: false,
    };
    assert!(matches!(
        run(&missing_etopo),
        Err(BakerError::MissingRequiredArg("--etopo"))
    ));

    let missing_bm = Args {
        etopo: Some(dir.join("etopo.tif")),
        blue_marble: None,
        output: out_path.clone(),
        synthetic_preview: false,
        bake_world: false,
        earth_seed: PathBuf::from("assets/seeds/earth_32000.soseed"),
        natural_earth_geojson: None,
        gpw_population_tif: None,
        oecd_csv: None,
        wdi_csv: None,
        un_wpp_csv: None,
        world_output: dir.join("world.soworld"),
        countries_output: dir.join("countries.ron"),
        synthetic_world_preview: false,
    };
    assert!(matches!(
        run(&missing_bm),
        Err(BakerError::MissingRequiredArg("--blue-marble"))
    ));

    let preview = Args {
        etopo: None,
        blue_marble: None,
        output: out_path.clone(),
        synthetic_preview: true,
        bake_world: false,
        earth_seed: PathBuf::from("assets/seeds/earth_32000.soseed"),
        natural_earth_geojson: None,
        gpw_population_tif: None,
        oecd_csv: None,
        wdi_csv: None,
        un_wpp_csv: None,
        world_output: dir.join("world.soworld"),
        countries_output: dir.join("countries.ron"),
        synthetic_world_preview: false,
    };
    let report = run(&preview).expect("synthetic preview succeeds");
    assert_eq!(report.summary.total, EARTH_NODE_COUNT as usize);
    assert!(report.summary.ocean > 0 && report.summary.cryo > 0);
    let round_trip = EarthSeed::read_from_path(&out_path).expect("read preview seed");
    assert_eq!(round_trip.node_count, EARTH_NODE_COUNT);

    let _ = fs::remove_dir_all(&dir);
}
