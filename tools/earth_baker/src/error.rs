//! Explicit domain errors for the offline `earth_baker` GIS pipeline.

use std::fmt;
use std::io;
use std::path::PathBuf;

use sim_data::DataError;

/// Errors produced while loading GIS rasters, sampling footprints, or writing `EarthSeed` files.
#[derive(Debug)]
pub enum BakerError {
    /// Required CLI argument was omitted in real-raster baking mode.
    MissingRequiredArg(&'static str),
    /// Filesystem I/O failure with associated path context.
    Io { path: PathBuf, source: io::Error },
    /// Failed to decode a `GeoTIFF` elevation raster.
    Tiff { path: Option<PathBuf>, source: tiff::TiffError },
    /// Failed to decode an RGB raster via `image`.
    Image { path: Option<PathBuf>, source: image::ImageError },
    /// Raster had zero width/height or mismatched sample count.
    InvalidDimensions { width: u32, height: u32, detail: String },
    /// `GeoTIFF` used an unsupported pixel sample format.
    UnsupportedSampleFormat(&'static str),
    /// Failed to encode, write, or validate an `EarthSeed` file.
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
            Self::Tiff { path: None, source } => {
                write!(f, "GeoTIFF decode error: {source}")
            }
            Self::Image { path: Some(p), source } => {
                write!(f, "RGB image decode error for '{}': {source}", p.display())
            }
            Self::Image { path: None, source } => {
                write!(f, "RGB image decode error: {source}")
            }
            Self::InvalidDimensions { width, height, detail } => {
                write!(f, "invalid raster dimensions ({width}x{height}): {detail}")
            }
            Self::UnsupportedSampleFormat(fmt_name) => {
                write!(
                    f,
                    "unsupported GeoTIFF sample format `{fmt_name}` (supported: f32, f64, i16, i32, u16)"
                )
            }
            Self::SeedData(err) => write!(f, "EarthSeed error: {err}"),
        }
    }
}

impl std::error::Error for BakerError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Tiff { source, .. } => Some(source),
            Self::Image { source, .. } => Some(source),
            Self::SeedData(err) => Some(err),
            Self::MissingRequiredArg(_)
            | Self::InvalidDimensions { .. }
            | Self::UnsupportedSampleFormat(_) => None,
        }
    }
}

impl From<DataError> for BakerError {
    fn from(value: DataError) -> Self {
        Self::SeedData(value)
    }
}
