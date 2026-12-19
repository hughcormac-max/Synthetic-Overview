//! PNG I/O, pixel sanity stats, MAE/RMSE diffing, and amplified diff heatmap export.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use image::{ImageBuffer, Rgba, RgbaImage};
use serde::{Deserialize, Serialize};

/// Matches `SceneRenderer`'s dark charcoal/slate void clear color (`[0.043, 0.051, 0.063]`).
const CLEAR_VOID_RGB: [u8; 3] = [11, 13, 16];
const VOID_TOLERANCE_U8: u8 = 4;

/// Summary pixel statistics computed for a captured screenshot.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PixelStats {
    pub width: u32,
    pub height: u32,
    pub mean_luma: f64,
    pub non_void_frac: f64,
    pub opaque_frac: f64,
    pub unique_quantized_colors: usize,
}

/// Difference metrics comparing two equal-sized RGBA images.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ImageDiff {
    pub width: u32,
    pub height: u32,
    pub mae: f64,
    pub rmse: f64,
    pub max_channel_delta: u8,
    pub changed_frac: f64,
    pub threshold_u8: u8,
}

/// Wraps tight RGBA8 byte buffer into an `image::RgbaImage`.
pub fn rgba_to_image(width: u32, height: u32, rgba: Vec<u8>) -> Result<RgbaImage, String> {
    ImageBuffer::from_raw(width, height, rgba)
        .ok_or_else(|| format!("RGBA buffer length mismatch for {width}x{height}"))
}

/// Saves an `RgbaImage` as a PNG, creating parent directories if missing.
pub fn save_png(path: &Path, img: &RgbaImage) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create '{}': {e}", parent.display()))?;
    }
    img.save(path)
        .map_err(|e| format!("failed to write PNG '{}': {e}", path.display()))
}

/// Loads a PNG (or any `image`-supported format) as `RgbaImage`.
pub fn load_png(path: &Path) -> Result<RgbaImage, String> {
    image::open(path)
        .map(|d| d.to_rgba8())
        .map_err(|e| format!("failed to load PNG '{}': {e}", path.display()))
}

/// Computes luminance, non-void pixel fraction, opacity, and coarse color diversity.
pub fn compute_pixel_stats(img: &RgbaImage) -> PixelStats {
    let total = u64::from(img.width()) * u64::from(img.height());
    if total == 0 {
        return PixelStats {
            width: img.width(),
            height: img.height(),
            mean_luma: 0.0,
            non_void_frac: 0.0,
            opaque_frac: 0.0,
            unique_quantized_colors: 0,
        };
    }
    let mut luma_sum = 0.0_f64;
    let mut non_void = 0_u64;
    let mut opaque = 0_u64;
    let mut colors = HashSet::new();

    for px in img.pixels() {
        let [r, g, b, a] = px.0;
        let luma = (0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b)) / 255.0;
        luma_sum += luma;
        let dr = r.abs_diff(CLEAR_VOID_RGB[0]);
        let dg = g.abs_diff(CLEAR_VOID_RGB[1]);
        let db = b.abs_diff(CLEAR_VOID_RGB[2]);
        if dr.max(dg).max(db) > VOID_TOLERANCE_U8 {
            non_void += 1;
        }
        if a == 255 {
            opaque += 1;
        }
        if colors.len() < 4096 {
            colors.insert([r >> 4, g >> 4, b >> 4]);
        }
    }

    let denom = total as f64;
    PixelStats {
        width: img.width(),
        height: img.height(),
        mean_luma: luma_sum / denom,
        non_void_frac: non_void as f64 / denom,
        opaque_frac: opaque as f64 / denom,
        unique_quantized_colors: colors.len(),
    }
}

/// Computes normalized RGB MAE/RMSE, max channel delta, and changed-pixel fraction.
pub fn diff_images(a: &RgbaImage, b: &RgbaImage, threshold_u8: u8) -> Result<ImageDiff, String> {
    if a.dimensions() != b.dimensions() {
        return Err(format!(
            "image dimension mismatch: {:?} vs {:?}",
            a.dimensions(),
            b.dimensions()
        ));
    }
    let total = u64::from(a.width()) * u64::from(a.height());
    if total == 0 {
        return Ok(ImageDiff {
            width: a.width(),
            height: a.height(),
            mae: 0.0,
            rmse: 0.0,
            max_channel_delta: 0,
            changed_frac: 0.0,
            threshold_u8,
        });
    }

    let mut abs_sum = 0.0_f64;
    let mut sq_sum = 0.0_f64;
    let mut max_delta = 0_u8;
    let mut changed = 0_u64;

    for (pa, pb) in a.pixels().zip(b.pixels()) {
        let mut px_max = 0_u8;
        for c in 0..3 {
            let d = pa.0[c].abs_diff(pb.0[c]);
            px_max = px_max.max(d);
            let dn = f64::from(d) / 255.0;
            abs_sum += dn;
            sq_sum += dn * dn;
        }
        max_delta = max_delta.max(px_max);
        if px_max > threshold_u8 {
            changed += 1;
        }
    }

    let chan_count = (total * 3) as f64;
    Ok(ImageDiff {
        width: a.width(),
        height: a.height(),
        mae: abs_sum / chan_count,
        rmse: (sq_sum / chan_count).sqrt(),
        max_channel_delta: max_delta,
        changed_frac: changed as f64 / total as f64,
        threshold_u8,
    })
}

/// Writes an amplified monotone bone-white heatmap highlighting per-pixel RGB differences.
pub fn write_diff_heatmap(
    img_a: &RgbaImage,
    img_b: &RgbaImage,
    gain: f32,
    path: &Path,
) -> Result<(), String> {
    if img_a.dimensions() != img_b.dimensions() {
        return Err(format!(
            "heatmap dimension mismatch: {:?} vs {:?}",
            img_a.dimensions(),
            img_b.dimensions()
        ));
    }
    let mut out = RgbaImage::new(img_a.width(), img_a.height());
    let scale = if gain.is_finite() && gain > 0.0 {
        gain
    } else {
        4.0
    };
    for (pa, (pb, po)) in img_a.pixels().zip(img_b.pixels().zip(out.pixels_mut())) {
        let dr = pa.0[0].abs_diff(pb.0[0]);
        let dg = pa.0[1].abs_diff(pb.0[1]);
        let db = pa.0[2].abs_diff(pb.0[2]);
        let delta = f32::from(dr.max(dg).max(db));
        let intensity = (delta * scale).clamp(0.0, 255.0);
        // Subtle charcoal base + bone-white tint on changed pixels.
        let red = (11.0 + intensity * (235.0 / 255.0)).clamp(0.0, 255.0) as u8;
        let grn = (13.0 + intensity * (230.0 / 255.0)).clamp(0.0, 255.0) as u8;
        let blu = (16.0 + intensity * (217.0 / 255.0)).clamp(0.0, 255.0) as u8;
        *po = Rgba([red, grn, blu, 255]);
    }
    save_png(path, &out)
}
