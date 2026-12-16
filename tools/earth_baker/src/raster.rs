//! Equirectangular WGS84 raster loaders for NOAA ETOPO 2022 (`GeoTIFF`) and
//! NASA Blue Marble Next Generation (PNG/JPG/TIFF).

use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::Path;

use image::ImageReader;
use tiff::decoder::{Decoder, DecodingResult, Limits};

use crate::error::BakerError;

/// Maps equirectangular `(lat_deg, lon_deg)` coordinates to discrete `(row, col)` pixel indices.
///
/// Uses `row = (90 - lat) / 180 * H` and `col = (lon + 180) / 360 * W`,
/// clamping latitude to `[-90, +90]` deg and wrapping longitude cleanly at `+-180` deg.
pub fn lat_lon_to_row_col(lat_deg: f64, lon_deg: f64, width: u32, height: u32) -> (usize, usize) {
    debug_assert!(width > 0 && height > 0);
    let clamped_lat = lat_deg.clamp(-90.0, 90.0);
    let wrapped_lon = (lon_deg + 180.0).rem_euclid(360.0) - 180.0;

    let row_f = (90.0 - clamped_lat) / 180.0 * f64::from(height);
    let col_f = (wrapped_lon + 180.0) / 360.0 * f64::from(width);

    let max_row = i64::from(height - 1);
    let width_i = i64::from(width);
    let row = (row_f.floor() as i64).clamp(0, max_row) as usize;
    let col = (col_f.floor() as i64).rem_euclid(width_i) as usize;
    (row, col)
}

/// Equirectangular WGS84 elevation/bathymetry raster in meters (`f32`).
#[derive(Debug, Clone)]
pub struct ElevationRaster {
    width: u32,
    height: u32,
    samples_m: Vec<f32>,
}

impl ElevationRaster {
    /// Loads an equirectangular `GeoTIFF` elevation raster from disk.
    ///
    /// Supports `f32`, `f64`, `i16`, `i32`, and `u16` sample formats.
    pub fn from_geotiff_path(path: &Path) -> Result<Self, BakerError> {
        let file = File::open(path).map_err(|source| BakerError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let reader = BufReader::new(file);
        Self::from_geotiff_reader(reader).map_err(|err| attach_tiff_path(err, path))
    }

    /// Decodes an equirectangular `GeoTIFF` elevation raster from any seekable reader.
    pub fn from_geotiff_reader<R: Read + Seek>(reader: R) -> Result<Self, BakerError> {
        let mut decoder = Decoder::new(reader)
            .map_err(|source| BakerError::Tiff { path: None, source })?
            .with_limits(Limits::unlimited());

        let (width, height) = decoder
            .dimensions()
            .map_err(|source| BakerError::Tiff { path: None, source })?;
        let pixel_count = validate_dimensions(width, height)?;

        let image_data = decoder
            .read_image()
            .map_err(|source| BakerError::Tiff { path: None, source })?;
        let samples_m = decode_elevation_samples(image_data, width, height, pixel_count)?;

        Ok(Self {
            width,
            height,
            samples_m,
        })
    }

    /// Samples elevation in meters at `(lat_deg, lon_deg)`.
    pub fn sample_lat_lon(&self, lat_deg: f64, lon_deg: f64) -> f32 {
        let (row, col) = lat_lon_to_row_col(lat_deg, lon_deg, self.width, self.height);
        self.samples_m[row * self.width as usize + col]
    }
}

/// Equirectangular WGS84 natural-color RGB albedo raster.
#[derive(Debug, Clone)]
pub struct RgbRaster {
    width: u32,
    height: u32,
    pixels: Vec<[u8; 3]>,
}

impl RgbRaster {
    /// Loads an equirectangular RGB raster (PNG/JPG/TIFF) from disk.
    pub fn from_image_path(path: &Path) -> Result<Self, BakerError> {
        let mut reader = ImageReader::open(path)
            .map_err(|source| BakerError::Io {
                path: path.to_path_buf(),
                source,
            })?
            .with_guessed_format()
            .map_err(|source| BakerError::Io {
                path: path.to_path_buf(),
                source,
            })?;
        reader.no_limits();

        let img = reader
            .decode()
            .map_err(|source| BakerError::Image {
                path: Some(path.to_path_buf()),
                source,
            })?
            .to_rgb8();
        Self::from_rgb_image(img)
    }

    fn from_rgb_image(img: image::RgbImage) -> Result<Self, BakerError> {
        let (width, height) = img.dimensions();
        let pixel_count = validate_dimensions(width, height)?;
        let raw = img.into_raw();
        let mut pixels = Vec::with_capacity(pixel_count);
        for chunk in raw.chunks_exact(3) {
            pixels.push([chunk[0], chunk[1], chunk[2]]);
        }
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    /// Samples `[r, g, b]` albedo at `(lat_deg, lon_deg)`.
    pub fn sample_lat_lon(&self, lat_deg: f64, lon_deg: f64) -> [u8; 3] {
        let (row, col) = lat_lon_to_row_col(lat_deg, lon_deg, self.width, self.height);
        self.pixels[row * self.width as usize + col]
    }
}

fn validate_dimensions(width: u32, height: u32) -> Result<usize, BakerError> {
    if width == 0 || height == 0 {
        return Err(BakerError::InvalidDimensions {
            width,
            height,
            detail: "width and height must be non-zero".to_string(),
        });
    }
    (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| BakerError::InvalidDimensions {
            width,
            height,
            detail: "pixel count overflow".to_string(),
        })
}

fn decode_elevation_samples(
    image_data: DecodingResult,
    width: u32,
    height: u32,
    pixel_count: usize,
) -> Result<Vec<f32>, BakerError> {
    match image_data {
        DecodingResult::F32(buf) => extract_first_band(&buf, width, height, pixel_count, |v| v),
        DecodingResult::F64(buf) => {
            extract_first_band(&buf, width, height, pixel_count, |v| v as f32)
        }
        DecodingResult::I16(buf) => {
            extract_first_band(&buf, width, height, pixel_count, f32::from)
        }
        DecodingResult::I32(buf) => {
            extract_first_band(&buf, width, height, pixel_count, |v| v as f32)
        }
        DecodingResult::U16(buf) => {
            extract_first_band(&buf, width, height, pixel_count, f32::from)
        }
        DecodingResult::U8(_) => Err(BakerError::UnsupportedSampleFormat("u8")),
        DecodingResult::U32(_) => Err(BakerError::UnsupportedSampleFormat("u32")),
        DecodingResult::U64(_) => Err(BakerError::UnsupportedSampleFormat("u64")),
        DecodingResult::F16(_) => Err(BakerError::UnsupportedSampleFormat("f16")),
        DecodingResult::I8(_) => Err(BakerError::UnsupportedSampleFormat("i8")),
        DecodingResult::I64(_) => Err(BakerError::UnsupportedSampleFormat("i64")),
    }
}

fn extract_first_band<T: Copy>(
    buf: &[T],
    width: u32,
    height: u32,
    pixel_count: usize,
    convert: impl Fn(T) -> f32,
) -> Result<Vec<f32>, BakerError> {
    if buf.len() == pixel_count {
        return Ok(buf.iter().copied().map(convert).collect());
    }
    if buf.len() == pixel_count.saturating_mul(2) {
        return Ok(buf.chunks_exact(2).map(|pair| convert(pair[0])).collect());
    }
    Err(BakerError::InvalidDimensions {
        width,
        height,
        detail: format!(
            "expected single-band elevation raster ({pixel_count} samples), found {}",
            buf.len()
        ),
    })
}

fn attach_tiff_path(err: BakerError, path: &Path) -> BakerError {
    match err {
        BakerError::Tiff { path: None, source } => BakerError::Tiff {
            path: Some(path.to_path_buf()),
            source,
        },
        other => other,
    }
}
