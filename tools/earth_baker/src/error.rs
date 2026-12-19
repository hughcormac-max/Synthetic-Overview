//! Explicit domain errors for the offline `earth_baker` GIS & demographic pipeline.

use std::fmt;
use std::io;
use std::path::PathBuf;

use sim_data::DataError;

/// Errors produced while loading GIS rasters, vector boundaries, CSV tables, or writing seeds.
#[derive(Debug)]
pub enum BakerError {
    /// Required CLI argument was omitted in real-raster baking mode.
    MissingRequiredArg(&'static str),
    /// Filesystem I/O failure with associated path context.
    Io { path: PathBuf, source: io::Error },
    /// Failed to decode a `GeoTIFF` elevation or population raster.
    Tiff { path: Option<PathBuf>, source: tiff::TiffError },
    /// Failed to decode an RGB raster via `image`.
    Image { path: Option<PathBuf>, source: image::ImageError },
    /// Raster had zero width/height or mismatched sample count.
    InvalidDimensions { width: u32, height: u32, detail: String },
    /// `GeoTIFF` used an unsupported pixel sample format.
    UnsupportedSampleFormat(&'static str),
    /// Failed to parse Natural Earth `GeoJSON` boundaries.
    Json(serde_json::Error),
    /// Failed to parse OECD / WDI / UN WPP CSV tables.
    Csv(csv::Error),
    /// Failed to serialize RON country profiles.
    Ron(ron::Error),
    /// World-layer baking validation error.
    WorldBake(String),
    /// Failed to encode, write, or validate a `sim_data` seed file.
    SeedData(DataError),
}

impl fmt::Display for BakerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingRequiredArg(flag) => {
                write!(
                    f,
                    "missing required argument `{flag}` (or pass `--synthetic-preview`)"
                )
            }
            Self::Io { path, source } => {
                write!(f, "I/O error for '{}': {source}", path.display())
            }
            Self::Tiff { path: Some(p), source } => {
                write!(f, "GeoTIFF decode error for '{}': {source}", p.display())
            }
            Self::Tiff { path: None, source } => write!(f, "GeoTIFF decode error: {source}"),
            Self::Image { path: Some(p), source } => {
                write!(f, "RGB image decode error for '{}': {source}", p.display())
            }
            Self::Image { path: None, source } => write!(f, "RGB image decode error: {source}"),
            Self::InvalidDimensions { width, height, detail } => {
                write!(f, "invalid raster dimensions ({width}x{height}): {detail}")
            }
            Self::UnsupportedSampleFormat(fmt_name) => write!(
                f,
                "unsupported GeoTIFF sample format `{fmt_name}` (supported: f32, f64, i16, i32, u16)"
            ),
            Self::Json(err) => write!(f, "GeoJSON parse error: {err}"),
            Self::Csv(err) => write!(f, "CSV parse error: {err}"),
            Self::Ron(err) => write!(f, "RON serialize error: {err}"),
            Self::WorldBake(msg) => write!(f, "world bake error: {msg}"),
            Self::SeedData(err) => write!(f, "seed data error: {err}"),
        }
    }
}

impl std::error::Error for BakerError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Tiff { source, .. } => Some(source),
            Self::Image { source, .. } => Some(source),
            Self::Json(err) => Some(err),
            Self::Csv(err) => Some(err),
            Self::Ron(err) => Some(err),
            Self::SeedData(err) => Some(err),
            Self::MissingRequiredArg(_)
            | Self::InvalidDimensions { .. }
            | Self::UnsupportedSampleFormat(_)
            | Self::WorldBake(_) => None,
        }
    }
}

impl From<DataError> for BakerError {
    fn from(value: DataError) -> Self {
        Self::SeedData(value)
    }
}

impl From<serde_json::Error> for BakerError {
    fn from(value: serde_json::Error) -> Self {
        Self::Json(value)
    }
}

impl From<csv::Error> for BakerError {
    fn from(value: csv::Error) -> Self {
        Self::Csv(value)
    }
}

impl From<ron::Error> for BakerError {
    fn from(value: ron::Error) -> Self {
        Self::Ron(value)
    }
}
