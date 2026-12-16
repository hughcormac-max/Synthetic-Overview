use std::fs;
use std::path::Path;

use sim_core::SurfaceDomain;
use thiserror::Error;

/// File magic header identifying a Synthetic Overview Earth geographic seed (`SOEARTH1`).
pub const EARTH_SEED_MAGIC: [u8; 8] = *b"SOEARTH1";

/// Binary schema version for `EarthSeed`.
pub const EARTH_SEED_VERSION: u32 = 1;

/// Fixed byte length of the header: `magic(8) + version(4) + node_count(4) + fnv1a64(8)`.
pub const EARTH_SEED_HEADER_BYTES: usize = 24;

/// Fixed byte length per `EarthNodeRecord`:
/// `elevation_m(f32) + ruggedness(f32) + geo_rgb([u8;3]) + substrate(u8) + land_fraction(f32) + reserved([u8;4])`.
pub const EARTH_SEED_RECORD_BYTES: usize = 20;

/// Per-node baked geographic record aligned to canonical Fibonacci index `0..node_count`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EarthNodeRecord {
    pub elevation_m: f32,
    pub ruggedness: f32,
    pub geo_rgb: [u8; 3],
    pub substrate: SurfaceDomain,
    pub land_fraction: f32,
}

/// Compact deterministic geographic seed for Earth (`8,000` nodes = `160,024` bytes).
#[derive(Debug, Clone, PartialEq)]
pub struct EarthSeed {
    pub node_count: u32,
    pub records: Vec<EarthNodeRecord>,
}

/// Errors encountered when encoding, decoding, or loading `sim_data` assets.
#[derive(Debug, Error)]
pub enum DataError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("invalid EarthSeed magic bytes")]
    InvalidMagic,

    #[error("unsupported EarthSeed version {0} (expected {EARTH_SEED_VERSION})")]
    UnsupportedVersion(u32),

    #[error("EarthSeed byte length mismatch: expected {expected} bytes, found {actual}")]
    ByteLengthMismatch { expected: usize, actual: usize },

    #[error("EarthSeed header node_count ({header}) does not match records length ({actual})")]
    NodeCountMismatch { header: u32, actual: usize },

    #[error("EarthSeed checksum mismatch: expected 0x{expected:016x}, computed 0x{actual:016x}")]
    ChecksumMismatch { expected: u64, actual: u64 },

    #[error("invalid surface domain discriminant {0} at node {1}")]
    InvalidDomain(u8, usize),
}

impl EarthSeed {
    /// Serializes this `EarthSeed` into deterministic little-endian bytes with an FNV-1a checksum.
    pub fn to_bytes(&self) -> Result<Vec<u8>, DataError> {
        if self.records.len() != self.node_count as usize {
            return Err(DataError::NodeCountMismatch {
                header: self.node_count,
                actual: self.records.len(),
            });
        }

        let payload_len = self.records.len() * EARTH_SEED_RECORD_BYTES;
        let mut payload = Vec::with_capacity(payload_len);
        for rec in &self.records {
            payload.extend_from_slice(&rec.elevation_m.to_le_bytes());
            payload.extend_from_slice(&rec.ruggedness.to_le_bytes());
            payload.extend_from_slice(&rec.geo_rgb);
            payload.push(rec.substrate as u8);
            payload.extend_from_slice(&rec.land_fraction.to_le_bytes());
            payload.extend_from_slice(&[0u8; 4]);
        }

        let checksum = fnv1a_64(&payload);
        let mut out = Vec::with_capacity(EARTH_SEED_HEADER_BYTES + payload.len());
        out.extend_from_slice(&EARTH_SEED_MAGIC);
        out.extend_from_slice(&EARTH_SEED_VERSION.to_le_bytes());
        out.extend_from_slice(&self.node_count.to_le_bytes());
        out.extend_from_slice(&checksum.to_le_bytes());
        out.extend_from_slice(&payload);
        Ok(out)
    }

    /// Deserializes and validates an `EarthSeed` from little-endian bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, DataError> {
        if bytes.len() < EARTH_SEED_HEADER_BYTES {
            return Err(DataError::ByteLengthMismatch {
                expected: EARTH_SEED_HEADER_BYTES,
                actual: bytes.len(),
            });
        }
        if bytes[0..8] != EARTH_SEED_MAGIC {
            return Err(DataError::InvalidMagic);
        }

        let version = u32::from_le_bytes(bytes[8..12].try_into().expect("4-byte version slice"));
        if version != EARTH_SEED_VERSION {
            return Err(DataError::UnsupportedVersion(version));
        }

        let node_count = u32::from_le_bytes(bytes[12..16].try_into().expect("4-byte count slice"));
        let expected_checksum =
            u64::from_le_bytes(bytes[16..24].try_into().expect("8-byte checksum slice"));

        let payload = &bytes[EARTH_SEED_HEADER_BYTES..];
        let expected_len = node_count as usize * EARTH_SEED_RECORD_BYTES;
        if payload.len() != expected_len {
            return Err(DataError::ByteLengthMismatch {
                expected: EARTH_SEED_HEADER_BYTES + expected_len,
                actual: bytes.len(),
            });
        }

        let actual_checksum = fnv1a_64(payload);
        if actual_checksum != expected_checksum {
            return Err(DataError::ChecksumMismatch {
                expected: expected_checksum,
                actual: actual_checksum,
            });
        }

        let mut records = Vec::with_capacity(node_count as usize);
        for (idx, chunk) in payload.chunks_exact(EARTH_SEED_RECORD_BYTES).enumerate() {
            let elevation_m = f32::from_le_bytes(chunk[0..4].try_into().expect("elevation"));
            let ruggedness = f32::from_le_bytes(chunk[4..8].try_into().expect("ruggedness"));
            let geo_rgb = [chunk[8], chunk[9], chunk[10]];
            let substrate = SurfaceDomain::try_from(chunk[11])
                .map_err(|_| DataError::InvalidDomain(chunk[11], idx))?;
            let land_fraction =
                f32::from_le_bytes(chunk[12..16].try_into().expect("land_fraction"));

            records.push(EarthNodeRecord {
                elevation_m,
                ruggedness,
                geo_rgb,
                substrate,
                land_fraction,
            });
        }

        Ok(Self {
            node_count,
            records,
        })
    }

    /// Writes the serialized seed to disk, creating parent directories if needed.
    pub fn write_to_path(&self, path: &Path) -> Result<(), DataError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let bytes = self.to_bytes()?;
        fs::write(path, bytes)?;
        Ok(())
    }

    /// Reads and validates an `EarthSeed` binary file from disk.
    pub fn read_from_path(path: &Path) -> Result<Self, DataError> {
        let bytes = fs::read(path)?;
        Self::from_bytes(&bytes)
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0100_0000_01b3;

    let mut hash = OFFSET_BASIS;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn earth_seed_round_trip_and_checksum() {
        let seed = EarthSeed {
            node_count: 2,
            records: vec![
                EarthNodeRecord {
                    elevation_m: -3_850.5,
                    ruggedness: 0.12,
                    geo_rgb: [18, 46, 92],
                    substrate: SurfaceDomain::Hydrospheric,
                    land_fraction: 0.0,
                },
                EarthNodeRecord {
                    elevation_m: 1_240.0,
                    ruggedness: 0.64,
                    geo_rgb: [94, 118, 74],
                    substrate: SurfaceDomain::Lithic,
                    land_fraction: 1.0,
                },
            ],
        };

        let mut encoded = seed.to_bytes().expect("serialize seed");
        assert_eq!(
            encoded.len(),
            EARTH_SEED_HEADER_BYTES + 2 * EARTH_SEED_RECORD_BYTES
        );
        let decoded = EarthSeed::from_bytes(&encoded).expect("deserialize seed");
        assert_eq!(decoded, seed);

        // Corrupt a payload byte and confirm checksum catches it
        encoded[EARTH_SEED_HEADER_BYTES] ^= 0xFF;
        assert!(matches!(
            EarthSeed::from_bytes(&encoded),
            Err(DataError::ChecksumMismatch { .. })
        ));
    }
}
