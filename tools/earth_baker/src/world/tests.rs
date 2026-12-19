//! Hermetic unit tests for Natural Earth `GeoJSON`, GPW scaling, and OECD -> WDI -> UN WPP ETL.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use sim_core::AdminStatus;
use sim_data::{DataProvenance, EarthWorldSeed};

use crate::error::BakerError;
use crate::world::demographics::{
    build_country_seed_table, parse_oecd_sdmx_csv, parse_un_wpp_csv, parse_wdi_csv,
};
use crate::world::population::scale_country_populations;
use crate::world::sovereignty::{lookup_sovereignty, parse_natural_earth_geojson};
use crate::world::{WorldBakeInputs, run_world_bake};

static WORLD_TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_world_dir(label: &str) -> PathBuf {
    let id = WORLD_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "earth_baker_world_{label}_{}_{id}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp world test dir");
    dir
}

#[test]
fn geojson_sovereignty_assigns_core_and_overseas_territory_rollup() {
    let geojson = r#"{
        "type": "FeatureCollection",
        "features": [
            {
                "type": "Feature",
                "properties": { "ISO_A3": "FRA", "SOV_A3": "FRA", "ADMIN": "France" },
                "geometry": {
                    "type": "Polygon",
                    "coordinates": [[[-2.0, 42.0], [8.0, 42.0], [8.0, 51.0], [-2.0, 51.0], [-2.0, 42.0]]]
                }
            },
            {
                "type": "Feature",
                "properties": { "ISO_A3": "GUF", "SOV_A3": "FRA", "ADMIN": "French Guiana" },
                "geometry": {
                    "type": "Polygon",
                    "coordinates": [[[-55.0, 2.0], [-51.0, 2.0], [-51.0, 6.0], [-55.0, 6.0], [-55.0, 2.0]]]
                }
            }
        ]
    }"#;

    let polys = parse_natural_earth_geojson(geojson).expect("parse geojson");
    assert_eq!(polys.len(), 2);
    assert_eq!(lookup_sovereignty(&polys, 48.8, 2.3), Some(("FRA", AdminStatus::Core)));
    assert_eq!(lookup_sovereignty(&polys, 4.9, -52.3), Some(("FRA", AdminStatus::Territory)));
    assert_eq!(lookup_sovereignty(&polys, 0.0, 0.0), None);
}

#[test]
fn oecd_precedence_and_non_oecd_wdi_wpp_fallback() {
    let oecd_csv = "\
REF_AREA,DOMAIN,BUCKET,OBS_VALUE
FRA,ALFS_SECTOR,0,2.5
FRA,ALFS_SECTOR,2,20.0
FRA,ALFS_SECTOR,4,25.0
FRA,EAG_NEAC,3,38.0
FRA,EAG_NEAC,4,12.0
FRA,IDD,2,45.0
FRA,HEALTH_STAT,3,52.0
";
    let wdi_csv = "\
Country Code,Indicator Code,Value
FRA,SL.AGR.EMPL.ZS,3.0
NGA,SL.AGR.EMPL.ZS,35.0
NGA,SL.IND.EMPL.ZS,14.0
NGA,SL.SRV.EMPL.ZS,51.0
NGA,SL.UEM.TOTL.ZS,5.5
NGA,SE.SEC.CUAT.UP.ZS,32.0
NGA,SE.TER.CUAT.BA.ZS,11.0
NGA,SI.POV.GINI,35.1
NGA,SP.DYN.LE00.IN,61.0
NGA,NY.GDP.PCAP.PP.CD,6200.0
";
    let wpp_csv = "\
ISO3,POP_2030,AGE_0_17,AGE_18_29,AGE_30_44,AGE_45_64,AGE_65P
FRA,68000000,19,15,19,25,22
NGA,262000000,47,21,16,12,4
";

    let oecd = parse_oecd_sdmx_csv(oecd_csv).expect("parse oecd");
    let wdi = parse_wdi_csv(wdi_csv).expect("parse wdi");
    let wpp = parse_un_wpp_csv(wpp_csv).expect("parse wpp");

    let table = build_country_seed_table(
        &[
            ("FRA".to_string(), "France".to_string()),
            ("NGA".to_string(), "Nigeria".to_string()),
        ],
        &oecd,
        &wdi,
        &wpp,
    );
    assert_eq!(table.countries.len(), 2);

    let fra = &table.countries[0];
    assert_eq!(fra.provenance.labor_sector, DataProvenance::OecdSdmx);
    assert_eq!(fra.provenance.education, DataProvenance::OecdSdmx);
    assert_eq!(fra.provenance.wealth, DataProvenance::OecdSdmx);
    assert_eq!(fra.provenance.health, DataProvenance::OecdSdmx);
    assert_eq!(fra.provenance.age_and_pop, DataProvenance::UnWpp2024);
    assert_eq!(fra.target_pop_2030, 68_000_000);

    let nga = &table.countries[1];
    assert_eq!(nga.provenance.labor_sector, DataProvenance::WorldBankWdi);
    assert_eq!(nga.provenance.education, DataProvenance::WorldBankWdi);
    assert_eq!(nga.provenance.wealth, DataProvenance::WorldBankWdi);
    assert_eq!(nga.provenance.health, DataProvenance::WorldBankWdi);
    assert_eq!(nga.provenance.age_and_pop, DataProvenance::UnWpp2024);
    assert_eq!(nga.target_pop_2030, 262_000_000);
}

#[test]
fn population_scaling_preserves_exact_country_totals() {
    let assigns = vec![Some(0), Some(0), Some(0), Some(1), Some(1), None];
    let weights = vec![1.2, 3.7, 5.1, -9999.0, 2.0, 100.0];
    let targets = vec![1_000_003u64, 500_001u64];

    let scaled = scale_country_populations(&assigns, &weights, &targets);
    assert_eq!(scaled[0] + scaled[1] + scaled[2], 1_000_003);
    assert_eq!(scaled[3] + scaled[4], 500_001);
    assert_eq!(scaled[3], 0);
    assert_eq!(scaled[5], 0);
}

#[test]
fn lookup_sovereignty_prefers_core_over_overlapping_territory() {
    let geojson = r#"{
        "type": "FeatureCollection",
        "features": [
            {
                "type": "Feature",
                "properties": { "ISO_A3": "TER", "SOV_A3": "OVR", "ADMIN": "Overlap Territory" },
                "geometry": {
                    "type": "Polygon",
                    "coordinates": [[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [0.0, 0.0]]]
                }
            },
            {
                "type": "Feature",
                "properties": { "ISO_A3": "COR", "SOV_A3": "COR", "ADMIN": "Core State" },
                "geometry": {
                    "type": "Polygon",
                    "coordinates": [[[2.0, 2.0], [8.0, 2.0], [8.0, 8.0], [2.0, 8.0], [2.0, 2.0]]]
                }
            }
        ]
    }"#;

    let polys = parse_natural_earth_geojson(geojson).expect("parse geojson");
    assert_eq!(lookup_sovereignty(&polys, 5.0, 5.0), Some(("COR", AdminStatus::Core)));
    assert_eq!(lookup_sovereignty(&polys, 1.0, 1.0), Some(("OVR", AdminStatus::Territory)));
}

#[test]
fn run_world_bake_validates_missing_geojson_and_synthetic_preview_in_temp_dir() {
    let dir = temp_world_dir("preview");
    let seed_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/seeds/earth_32000.soseed");
    let world_out = dir.join("earth_preview.soworld");
    let countries_out = dir.join("earth_countries_preview.ron");

    let missing_geo = WorldBakeInputs {
        earth_seed_path: &seed_path,
        natural_earth_geojson: None,
        gpw_population_tif: None,
        oecd_csv: None,
        wdi_csv: None,
        un_wpp_csv: None,
        world_output: &world_out,
        countries_output: &countries_out,
        synthetic_preview: false,
    };
    assert!(matches!(
        run_world_bake(&missing_geo),
        Err(BakerError::MissingRequiredArg("--natural-earth-geojson"))
    ));

    let preview = WorldBakeInputs {
        synthetic_preview: true,
        ..missing_geo
    };
    let report = run_world_bake(&preview).expect("synthetic world bake succeeds in temp dir");
    assert_eq!(report.node_count, 32_000);
    assert_eq!(report.country_count, 1);
    assert!(report.total_population > 0);
    assert_eq!(report.world_bytes, 24 + 32_000 * 72);

    let decoded = EarthWorldSeed::read_from_path(&world_out).expect("decode temp SOWORLD1");
    assert_eq!(decoded.node_count, 32_000);
    let _ = fs::remove_dir_all(&dir);
}
