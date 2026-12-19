//! CSR latitude-band / longitude spatial bucket index for O(N) spherical queries.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use glam::DVec3;

pub(crate) struct SpatialBuckets {
    num_bands: usize,
    band_height: f64,
    band_lon_bins: Vec<usize>,
    band_bin_offsets: Vec<usize>,
    band_cos_min: Vec<f64>,
    bin_offsets: Vec<u32>,
    indices: Vec<u32>,
    bucket_pts: Vec<DVec3>,
    pt_lat: Vec<f64>,
    pt_lon: Vec<f64>,
    pt_cos_lat: Vec<f64>,
}

fn build_band_layout(n: usize) -> (usize, f64, Vec<usize>, Vec<usize>, Vec<f64>, usize) {
    let cell_angle = (1.4 * (4.0 * PI / (n as f64)).sqrt()).clamp(0.015, 0.75);
    let num_bands = ((PI / cell_angle).ceil() as usize).clamp(4, 256);
    let band_height = PI / (num_bands as f64);
    let mut band_lon_bins = Vec::with_capacity(num_bands);
    let mut band_bin_offsets = Vec::with_capacity(num_bands + 1);
    let mut band_cos_min = Vec::with_capacity(num_bands);
    let mut total = 0usize;

    for b in 0..num_bands {
        band_bin_offsets.push(total);
        let lat_lo = -FRAC_PI_2 + (b as f64) * band_height;
        let lat_hi = lat_lo + band_height;
        let (c_lo, c_hi) = (lat_lo.cos().max(0.0), lat_hi.cos().max(0.0));
        let max_cos = if lat_lo <= 0.0 && lat_hi >= 0.0 { 1.0 } else { c_lo.max(c_hi) };
        band_cos_min.push(c_lo.min(c_hi));
        let lon_bins = ((TAU * max_cos / cell_angle).floor() as usize).clamp(1, 512);
        band_lon_bins.push(lon_bins);
        total += lon_bins;
    }
    band_bin_offsets.push(total);
    (num_bands, band_height, band_lon_bins, band_bin_offsets, band_cos_min, total)
}

impl SpatialBuckets {
    pub(crate) fn build(pts: &[DVec3]) -> Self {
        let n = pts.len();
        let (num_bands, band_height, band_lon_bins, band_bin_offsets, band_cos_min, total_bins) =
            build_band_layout(n);
        let inv_band_h = 1.0 / band_height;
        let inv_tau = 1.0 / TAU;
        let mut counts = vec![0u32; total_bins];
        let mut pt_bins = Vec::with_capacity(n);
        let mut pt_lat = Vec::with_capacity(n);
        let mut pt_lon = Vec::with_capacity(n);
        let mut pt_cos_lat = Vec::with_capacity(n);

        for &p in pts {
            let z = p.z.clamp(-1.0, 1.0);
            let lat = z.asin();
            let lon = p.y.atan2(p.x).rem_euclid(TAU);
            let cos_lat = (1.0 - z * z).max(0.0).sqrt();
            pt_lat.push(lat);
            pt_lon.push(lon);
            pt_cos_lat.push(cos_lat);

            let band = (((lat + FRAC_PI_2) * inv_band_h).floor() as isize)
                .clamp(0, num_bands.cast_signed() - 1) as usize;
            let lbin = (((lon * inv_tau) * band_lon_bins[band] as f64).floor() as usize)
                .min(band_lon_bins[band] - 1);
            let bin = band_bin_offsets[band] + lbin;
            counts[bin] += 1;
            pt_bins.push(bin as u32);
        }

        let (bin_offsets, indices, bucket_pts) = scatter_csr(pts, &counts, &pt_bins);
        Self {
            num_bands,
            band_height,
            band_lon_bins,
            band_bin_offsets,
            band_cos_min,
            bin_offsets,
            indices,
            bucket_pts,
            pt_lat,
            pt_lon,
            pt_cos_lat,
        }
    }

    pub(crate) fn collect_within_radius(
        &self,
        self_idx: u32,
        p_i: DVec3,
        radius: f64,
        min_cos: f64,
        sin_half_r: f64,
        out: &mut Vec<(f64, u32)>,
    ) {
        let i = self_idx as usize;
        let (lat_i, lon_i, cos_lat_i) = (self.pt_lat[i], self.pt_lon[i], self.pt_cos_lat[i]);
        let inv_h = 1.0 / self.band_height;
        let b_lo = (((lat_i - radius + FRAC_PI_2) * inv_h).floor() as isize)
            .clamp(0, self.num_bands.cast_signed() - 1) as usize;
        let b_hi = (((lat_i + radius + FRAC_PI_2) * inv_h).floor() as isize)
            .clamp(0, self.num_bands.cast_signed() - 1) as usize;

        for b in b_lo..=b_hi {
            self.collect_band(self_idx, p_i, b, lon_i, cos_lat_i, sin_half_r, min_cos, out);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_band(
        &self,
        self_idx: u32,
        p_i: DVec3,
        b: usize,
        lon_i: f64,
        cos_lat_i: f64,
        sin_half_r: f64,
        min_cos: f64,
        out: &mut Vec<(f64, u32)>,
    ) {
        let (lon_bins, base_bin) = (self.band_lon_bins[b], self.band_bin_offsets[b]);
        let denom = (cos_lat_i * self.band_cos_min[b]).sqrt();

        if lon_bins <= 2 || denom <= 1.0e-6 || sin_half_r >= denom {
            let s = self.bin_offsets[base_bin] as usize;
            let e = self.bin_offsets[base_bin + lon_bins] as usize;
            scan_range(&self.indices[s..e], &self.bucket_pts[s..e], self_idx, p_i, min_cos, out);
            return;
        }
        let ratio = sin_half_r / denom;
        let dlon = if ratio <= 0.5 { 2.1 * ratio } else { 2.0 * ratio.asin() };
        let scale = (lon_bins as f64) / TAU;
        let center = (lon_i * scale).floor() as isize;
        let span = (dlon * scale).ceil() as isize + 1;
        if 2 * span + 1 >= lon_bins.cast_signed() {
            let s = self.bin_offsets[base_bin] as usize;
            let e = self.bin_offsets[base_bin + lon_bins] as usize;
            scan_range(&self.indices[s..e], &self.bucket_pts[s..e], self_idx, p_i, min_cos, out);
            return;
        }
        let lb_signed = lon_bins.cast_signed();
        for offset in -span..=span {
            let bin = base_bin + (center + offset).rem_euclid(lb_signed) as usize;
            let s = self.bin_offsets[bin] as usize;
            let e = self.bin_offsets[bin + 1] as usize;
            scan_range(&self.indices[s..e], &self.bucket_pts[s..e], self_idx, p_i, min_cos, out);
        }
    }
}

fn scatter_csr(pts: &[DVec3], counts: &[u32], pt_bins: &[u32]) -> (Vec<u32>, Vec<u32>, Vec<DVec3>) {
    let total_bins = counts.len();
    let mut bin_offsets = vec![0u32; total_bins + 1];
    for b in 0..total_bins {
        bin_offsets[b + 1] = bin_offsets[b] + counts[b];
    }
    let mut cursor = bin_offsets[..total_bins].to_vec();
    let mut indices = vec![0u32; pts.len()];
    let mut bucket_pts = vec![DVec3::ZERO; pts.len()];
    for (idx, &bin) in pt_bins.iter().enumerate() {
        let pos = cursor[bin as usize] as usize;
        indices[pos] = idx as u32;
        bucket_pts[pos] = pts[idx];
        cursor[bin as usize] += 1;
    }
    (bin_offsets, indices, bucket_pts)
}

#[inline]
fn scan_range(
    indices: &[u32],
    bucket_pts: &[DVec3],
    self_idx: u32,
    p_i: DVec3,
    min_cos: f64,
    out: &mut Vec<(f64, u32)>,
) {
    for (&j, &pj) in indices.iter().zip(bucket_pts) {
        if j != self_idx {
            let dot = p_i.dot(pj);
            if dot >= min_cos {
                out.push((dot, j));
            }
        }
    }
}
