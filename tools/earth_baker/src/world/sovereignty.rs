//! Pure-Rust Natural Earth 1:10m Admin-0 `GeoJSON` sovereignty assignment (`ISO_A3` / `SOV_A3`).

use serde::Deserialize;
use sim_core::AdminStatus;

use crate::error::BakerError;

#[derive(Debug, Deserialize)]
struct FeatureCollection {
    features: Vec<Feature>,
}

#[derive(Debug, Deserialize)]
struct Feature {
    properties: CountryProperties,
    geometry: Option<Geometry>,
}

#[derive(Debug, Deserialize)]
struct CountryProperties {
    #[serde(rename = "ISO_A3_EH", default)]
    iso_a3_eh: String,
    #[serde(rename = "ISO_A3", default)]
    iso_a3: String,
    #[serde(rename = "ADM0_A3", default)]
    adm0_a3: String,
    #[serde(rename = "SOV_A3", default)]
    sov_a3: String,
    #[serde(rename = "SOVEREIGNT", default)]
    sovereignt: String,
    #[serde(rename = "ADMIN", default)]
    admin: String,
    #[serde(rename = "NAME", default)]
    name: String,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type")]
enum Geometry {
    Polygon { coordinates: Vec<Vec<[f64; 2]>> },
    MultiPolygon { coordinates: Vec<Vec<Vec<[f64; 2]>>> },
}

/// Axis-aligned lat/lon bounding box for fast polygon rejection.
#[derive(Debug, Clone, Copy)]
struct BBox {
    min_lon: f64,
    max_lon: f64,
    min_lat: f64,
    max_lat: f64,
}

impl BBox {
    fn from_ring(ring: &[[f64; 2]]) -> Self {
        let mut min_lon = f64::INFINITY;
        let mut max_lon = f64::NEG_INFINITY;
        let mut min_lat = f64::INFINITY;
        let mut max_lat = f64::NEG_INFINITY;
        for &[lon, lat] in ring {
            min_lon = min_lon.min(lon);
            max_lon = max_lon.max(lon);
            min_lat = min_lat.min(lat);
            max_lat = max_lat.max(lat);
        }
        Self { min_lon, max_lon, min_lat, max_lat }
    }

    fn contains(self, lon: f64, lat: f64) -> bool {
        lon >= self.min_lon && lon <= self.max_lon && lat >= self.min_lat && lat <= self.max_lat
    }
}

#[derive(Debug, Clone)]
struct PolygonRing {
    bbox: BBox,
    outer: Vec<[f64; 2]>,
    holes: Vec<Vec<[f64; 2]>>,
}

/// Parsed sovereign polygon record preserving both `iso_a3` and `sov_a3` roll-up attribution.
#[derive(Debug, Clone)]
pub struct CountryPolygon {
    pub sov_a3: String,
    pub name: String,
    pub admin_status: AdminStatus,
    rings: Vec<PolygonRing>,
}

/// Parses a Natural Earth Admin-0 `GeoJSON` document into bounding-box-accelerated polygons.
pub fn parse_natural_earth_geojson(json_str: &str) -> Result<Vec<CountryPolygon>, BakerError> {
    let collection: FeatureCollection = serde_json::from_str(json_str)?;
    let mut out = Vec::with_capacity(collection.features.len());

    for feature in collection.features {
        let Some(geometry) = feature.geometry else {
            continue;
        };
        let props = feature.properties;
        let own_iso = normalize_iso(&props.iso_a3_eh)
            .or_else(|| normalize_iso(&props.iso_a3))
            .or_else(|| normalize_iso(&props.adm0_a3));
        let sov_a3 = normalize_iso(&props.sov_a3)
            .map(|c| canonicalize_sov_a3(&c))
            .or_else(|| own_iso.clone())
            .unwrap_or_default();
        if sov_a3.is_empty() {
            continue;
        }
        let iso_a3 = own_iso.unwrap_or_else(|| sov_a3.clone());
        let admin_status = if iso_a3 == sov_a3 {
            AdminStatus::Core
        } else {
            AdminStatus::Territory
        };
        let rings = extract_rings(geometry);
        if rings.is_empty() {
            continue;
        }
        let name = if !props.sovereignt.trim().is_empty() {
            props.sovereignt.trim()
        } else if !props.admin.trim().is_empty() {
            props.admin.trim()
        } else {
            props.name.trim()
        }
        .to_string();
        out.push(CountryPolygon {
            sov_a3,
            name,
            admin_status,
            rings,
        });
    }
    Ok(out)
}

fn canonicalize_sov_a3(code: &str) -> String {
    match code {
        "US1" => "USA",
        "GB1" => "GBR",
        "FR1" => "FRA",
        "NL1" => "NLD",
        "DN1" => "DNK",
        "CH1" => "CHN",
        "AU1" => "AUS",
        "NZ1" => "NZL",
        "FI1" => "FIN",
        "IS1" => "ISR",
        "KA1" => "KAZ",
        "CU1" => "CUB",
        "SD1" => "SDN",
        other => other,
    }
    .to_string()
}

/// Assigns `(sovereign_iso, admin_status)` to `(lat_deg, lon_deg)`, checking `Core` first.
pub fn lookup_sovereignty(
    polygons: &[CountryPolygon],
    lat_deg: f64,
    lon_deg: f64,
) -> Option<(&str, AdminStatus)> {
    let mut fallback: Option<(&str, AdminStatus)> = None;
    for poly in polygons {
        if poly.rings.iter().any(|r| point_in_polygon_ring(lon_deg, lat_deg, r)) {
            if poly.admin_status == AdminStatus::Core {
                return Some((poly.sov_a3.as_str(), poly.admin_status));
            }
            if fallback.is_none() {
                fallback = Some((poly.sov_a3.as_str(), poly.admin_status));
            }
        }
    }
    fallback
}

fn normalize_iso(raw: &str) -> Option<String> {
    let trimmed = raw.trim().to_ascii_uppercase();
    if trimmed.len() == 3 && trimmed != "-99" && trimmed.bytes().all(|b| b.is_ascii_alphanumeric()) {
        Some(trimmed)
    } else {
        None
    }
}

fn extract_rings(geometry: Geometry) -> Vec<PolygonRing> {
    match geometry {
        Geometry::Polygon { coordinates } => {
            polygon_from_rings(coordinates).into_iter().collect()
        }
        Geometry::MultiPolygon { coordinates } => {
            coordinates.into_iter().filter_map(polygon_from_rings).collect()
        }
    }
}

fn polygon_from_rings(mut rings: Vec<Vec<[f64; 2]>>) -> Option<PolygonRing> {
    if rings.is_empty() {
        return None;
    }
    let outer = rings.remove(0);
    if outer.len() < 3 {
        return None;
    }
    let bbox = BBox::from_ring(&outer);
    Some(PolygonRing { bbox, outer, holes: rings })
}

fn point_in_polygon_ring(lon: f64, lat: f64, ring: &PolygonRing) -> bool {
    if !ring.bbox.contains(lon, lat) || !ray_cast_in_ring(lon, lat, &ring.outer) {
        return false;
    }
    !ring.holes.iter().any(|hole| ray_cast_in_ring(lon, lat, hole))
}

fn ray_cast_in_ring(x: f64, y: f64, ring: &[[f64; 2]]) -> bool {
    let mut inside = false;
    let mut j = ring.len() - 1;
    for i in 0..ring.len() {
        let (xi, yi) = (ring[i][0], ring[i][1]);
        let (xj, yj) = (ring[j][0], ring[j][1]);
        let crosses_y = (yi > y) != (yj > y);
        if crosses_y {
            let x_intersect = (xj - xi) * (y - yi) / (yj - yi) + xi;
            if x < x_intersect {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}
