//! Companion checksummed binary world seed (`SOWORLD1`) and auditable
//! `assets/seeds/earth_countries.ron` profile schema leaving `SOEARTH1` v1 untouched.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use sim_core::AdminStatus;

use crate::earth_seed::DataError;

/// File magic header identifying a Synthetic Overview Earth Trial-1 world seed (`SOWORLD1`).
pub const EARTH_WORLD_MAGIC: [u8; 8] = *b"SOWORLD1";

/// Binary schema version for `EarthWorldSeed`.
pub const EARTH_WORLD_VERSION: u32 = 1;

/// Fixed byte length of header: `magic(8) + version(4) + node_count(4) + fnv1a64(8)`.
pub const EARTH_WORLD_HEADER_BYTES: usize = 24;

/// Fixed byte length per `EarthWorldNodeRecord`:
/// `sovereign(u16) + culture(u16) + admin(u8) + flags(u8) + reserved(u16) + pop(u64) + 5 env f32s(20) + 9 deposit f32s(36) = 72`.
pub const EARTH_WORLD_RECORD_BYTES: usize = 72;

/// Sentinel indicating unclaimed / international ocean node.
pub const NO_SOVEREIGN_COUNTRY: u16 = u16::MAX;

/// Per-node socio-environmental and crustal deposit record aligned to canonical Fibonacci index.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EarthWorldNodeRecord {
    pub sovereign_country_idx: u16,
    pub primary_culture_idx: u16,
    pub admin_status: AdminStatus,
    pub flags: u8,
    pub population: u64,
    pub biosphere_fertility: f32,
    pub local_insolation_factor: f32,
    pub geothermal_kinetic_potential: f32,
    pub wind_capacity_factor: f32,
    pub hydro_potential: f32,
    /// `volatiles[0..4]`, `ores[4..8]`, `coal[8]`.
    pub deposit_grades: [f32; 9],
}

/// Companion binary world seed aligned to `EarthSeed` (`32,000` nodes = `2,304,024` bytes).
#[derive(Debug, Clone, PartialEq)]
pub struct EarthWorldSeed {
    pub node_count: u32,
    pub records: Vec<EarthWorldNodeRecord>,
}

impl EarthWorldSeed {
    /// Serializes this `EarthWorldSeed` into deterministic little-endian bytes with FNV-1a checksum.
    pub fn to_bytes(&self) -> Result<Vec<u8>, DataError> {
        if self.records.len() != self.node_count as usize {
            return Err(DataError::NodeCountMismatch {
                header: self.node_count,
                actual: self.records.len(),
            });
        }

        let mut payload = Vec::with_capacity(self.records.len() * EARTH_WORLD_RECORD_BYTES);
        for rec in &self.records {
            payload.extend_from_slice(&rec.sovereign_country_idx.to_le_bytes());
            payload.extend_from_slice(&rec.primary_culture_idx.to_le_bytes());
            payload.push(rec.admin_status as u8);
            payload.push(rec.flags);
            payload.extend_from_slice(&[0u8; 2]);
            payload.extend_from_slice(&rec.population.to_le_bytes());
            for v in [
                rec.biosphere_fertility,
                rec.local_insolation_factor,
                rec.geothermal_kinetic_potential,
                rec.wind_capacity_factor,
                rec.hydro_potential,
            ] {
                payload.extend_from_slice(&v.to_le_bytes());
            }
            for grade in rec.deposit_grades {
                payload.extend_from_slice(&grade.to_le_bytes());
            }
        }

        let checksum = fnv1a_64(&payload);
        let mut out = Vec::with_capacity(EARTH_WORLD_HEADER_BYTES + payload.len());
        out.extend_from_slice(&EARTH_WORLD_MAGIC);
        out.extend_from_slice(&EARTH_WORLD_VERSION.to_le_bytes());
        out.extend_from_slice(&self.node_count.to_le_bytes());
        out.extend_from_slice(&checksum.to_le_bytes());
        out.extend_from_slice(&payload);
        Ok(out)
    }

    /// Deserializes and validates an `EarthWorldSeed` from little-endian bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, DataError> {
        if bytes.len() < EARTH_WORLD_HEADER_BYTES {
            return Err(DataError::ByteLengthMismatch {
                expected: EARTH_WORLD_HEADER_BYTES,
                actual: bytes.len(),
            });
        }
        if bytes[0..8] != EARTH_WORLD_MAGIC {
            return Err(DataError::InvalidMagic);
        }
        let version = u32::from_le_bytes(bytes[8..12].try_into().expect("version"));
        if version != EARTH_WORLD_VERSION {
            return Err(DataError::UnsupportedVersion(version));
        }
        let node_count = u32::from_le_bytes(bytes[12..16].try_into().expect("node_count"));
        let expected_checksum = u64::from_le_bytes(bytes[16..24].try_into().expect("checksum"));

        let payload = &bytes[EARTH_WORLD_HEADER_BYTES..];
        let expected_len = (node_count as usize)
            .checked_mul(EARTH_WORLD_RECORD_BYTES)
            .ok_or(DataError::ByteLengthMismatch {
                expected: usize::MAX,
                actual: bytes.len(),
            })?;
        if payload.len() != expected_len {
            return Err(DataError::ByteLengthMismatch {
                expected: EARTH_WORLD_HEADER_BYTES.saturating_add(expected_len),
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
        for (idx, chunk) in payload.chunks_exact(EARTH_WORLD_RECORD_BYTES).enumerate() {
            records.push(decode_record(chunk, idx)?);
        }

        Ok(Self {
            node_count,
            records,
        })
    }

    pub fn write_to_path(&self, path: &Path) -> Result<(), DataError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, self.to_bytes()?)?;
        Ok(())
    }

    pub fn read_from_path(path: &Path) -> Result<Self, DataError> {
        Self::from_bytes(&fs::read(path)?)
    }
}

fn decode_record(chunk: &[u8], idx: usize) -> Result<EarthWorldNodeRecord, DataError> {
    let sovereign_country_idx = u16::from_le_bytes(chunk[0..2].try_into().expect("sovereign"));
    let primary_culture_idx = u16::from_le_bytes(chunk[2..4].try_into().expect("culture"));
    let admin_status = AdminStatus::try_from(chunk[4])
        .map_err(|_| DataError::InvalidAdminStatus(chunk[4], idx))?;
    let flags = chunk[5];
    let population = u64::from_le_bytes(chunk[8..16].try_into().expect("population"));
    let read_f32 = |off: usize| -> f32 {
        f32::from_le_bytes(chunk[off..off + 4].try_into().expect("f32 slice"))
    };
    let mut deposit_grades = [0.0_f32; 9];
    for (i, slot) in deposit_grades.iter_mut().enumerate() {
        *slot = read_f32(36 + i * 4);
    }

    Ok(EarthWorldNodeRecord {
        sovereign_country_idx,
        primary_culture_idx,
        admin_status,
        flags,
        population,
        biosphere_fertility: read_f32(16),
        local_insolation_factor: read_f32(20),
        geothermal_kinetic_potential: read_f32(24),
        wind_capacity_factor: read_f32(28),
        hydro_potential: read_f32(32),
        deposit_grades,
    })
}

/// High-level governance preset mapped onto `GovernanceStructure` (`1..6` seats).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RegimeArchetype {
    Democracy,
    Autocracy,
    TradeHub,
}

/// Provenance tag documenting which dataset supplied an indicator for a country.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DataProvenance {
    OecdSdmx,
    WorldBankWdi,
    UnWpp2024,
    RegionalArchetype,
}

/// Per-domain provenance record stored alongside each `CountrySeedProfile`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CountryProvenance {
    pub labor_sector: DataProvenance,
    pub education: DataProvenance,
    pub wealth: DataProvenance,
    pub health: DataProvenance,
    pub age_and_pop: DataProvenance,
}

/// Auditable country demographic profile (`assets/seeds/earth_countries.ron`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CountrySeedProfile {
    pub iso_a3: [u8; 3],
    pub name: String,
    pub regime_archetype: RegimeArchetype,
    pub gdp_per_capita_ppp: f64,
    pub target_pop_2030: u64,
    pub employment_status: [f64; 3],
    pub sector: [f64; 8],
    pub qualification: [f64; 5],
    pub education: [f64; 5],
    pub wealth: [f64; 5],
    pub civic_attitude: [f64; 5],
    pub health: [f64; 5],
    pub age_bracket: [f64; 5],
    pub legal_status: [f64; 5],
    pub cultural_integration: [f64; 3],
    pub provenance: CountryProvenance,
}

impl CountrySeedProfile {
    /// Returns borrowed slices for direct `CohortGrid::seed_from_marginals_product` ingestion.
    pub fn marginals_as_slices(&self) -> [&[f64]; 10] {
        [
            &self.employment_status,
            &self.sector,
            &self.qualification,
            &self.education,
            &self.wealth,
            &self.civic_attitude,
            &self.health,
            &self.age_bracket,
            &self.legal_status,
            &self.cultural_integration,
        ]
    }
}

/// Serializable collection of all sovereign country profiles.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct CountrySeedTable {
    pub countries: Vec<CountrySeedProfile>,
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}
