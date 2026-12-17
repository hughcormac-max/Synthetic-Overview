use sim_core::EARTH_NODE_COUNT;

use super::*;

fn sample_seed() -> EarthSeed {
    EarthSeed {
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
    }
}

#[test]
fn earth_seed_round_trip_and_checksum() {
    let seed = sample_seed();
    let mut encoded = seed.to_bytes().expect("serialize seed");
    assert_eq!(
        encoded.len(),
        EARTH_SEED_HEADER_BYTES + 2 * EARTH_SEED_RECORD_BYTES
    );
    let decoded = EarthSeed::from_bytes(&encoded).expect("deserialize seed");
    assert_eq!(decoded, seed);

    // Corrupt a payload byte and confirm checksum catches it.
    encoded[EARTH_SEED_HEADER_BYTES] ^= 0xFF;
    assert!(matches!(
        EarthSeed::from_bytes(&encoded),
        Err(DataError::ChecksumMismatch { .. })
    ));
}

#[test]
fn rejects_invalid_magic_and_unsupported_version() {
    let valid = sample_seed().to_bytes().expect("serialize");

    let mut bad_magic = valid.clone();
    bad_magic[0..8].copy_from_slice(b"BADMAGIC");
    assert!(matches!(
        EarthSeed::from_bytes(&bad_magic),
        Err(DataError::InvalidMagic)
    ));

    for unsupported in [0u32, 2u32] {
        let mut bad_version = valid.clone();
        bad_version[8..12].copy_from_slice(&unsupported.to_le_bytes());
        assert!(matches!(
            EarthSeed::from_bytes(&bad_version),
            Err(DataError::UnsupportedVersion(v)) if v == unsupported
        ));
    }
}

#[test]
fn rejects_truncated_header_payload_and_node_count_mismatch() {
    let valid = sample_seed().to_bytes().expect("serialize");

    assert!(matches!(
        EarthSeed::from_bytes(&[]),
        Err(DataError::ByteLengthMismatch {
            expected: 24,
            actual: 0
        })
    ));
    assert!(matches!(
        EarthSeed::from_bytes(&valid[..EARTH_SEED_HEADER_BYTES - 1]),
        Err(DataError::ByteLengthMismatch {
            expected: 24,
            actual: 23
        })
    ));
    assert!(matches!(
        EarthSeed::from_bytes(&valid[..valid.len() - 1]),
        Err(DataError::ByteLengthMismatch { .. })
    ));
    assert!(matches!(
        EarthSeed::from_bytes(&valid[..EARTH_SEED_HEADER_BYTES + EARTH_SEED_RECORD_BYTES]),
        Err(DataError::ByteLengthMismatch { .. })
    ));

    let mut extra = valid;
    extra.push(0);
    assert!(matches!(
        EarthSeed::from_bytes(&extra),
        Err(DataError::ByteLengthMismatch { .. })
    ));

    let bad_seed = EarthSeed {
        node_count: 5,
        records: sample_seed().records,
    };
    assert!(matches!(
        bad_seed.to_bytes(),
        Err(DataError::NodeCountMismatch {
            header: 5,
            actual: 2
        })
    ));
}

#[test]
fn rejects_invalid_domain_discriminant_with_valid_checksum() {
    for (node_idx, bad_discriminant) in [(0usize, 0u8), (1usize, 99u8)] {
        let mut bytes = sample_seed().to_bytes().expect("serialize");
        let substrate_offset = EARTH_SEED_HEADER_BYTES + node_idx * EARTH_SEED_RECORD_BYTES + 11;
        bytes[substrate_offset] = bad_discriminant;
        let checksum = fnv1a_64(&bytes[EARTH_SEED_HEADER_BYTES..]);
        bytes[16..24].copy_from_slice(&checksum.to_le_bytes());

        assert!(matches!(
            EarthSeed::from_bytes(&bytes),
            Err(DataError::InvalidDomain(d, idx)) if d == bad_discriminant && idx == node_idx
        ));
    }
}

#[test]
fn full_earth_node_round_trip_memory_and_disk() {
    let domains = [
        SurfaceDomain::Lithic,
        SurfaceDomain::Hydrospheric,
        SurfaceDomain::Cryospheric,
        SurfaceDomain::Aerostatic,
    ];
    let records = (0..EARTH_NODE_COUNT)
        .map(|i| EarthNodeRecord {
            elevation_m: (i as f32) - 4_000.0,
            ruggedness: (i % 101) as f32 / 100.0,
            geo_rgb: [
                (i % 256) as u8,
                ((i / 3) % 256) as u8,
                ((i / 7) % 256) as u8,
            ],
            substrate: domains[(i as usize) % domains.len()],
            land_fraction: (i % 2) as f32,
        })
        .collect();

    let seed = EarthSeed {
        node_count: EARTH_NODE_COUNT,
        records,
    };

    let expected_bytes =
        EARTH_SEED_HEADER_BYTES + (EARTH_NODE_COUNT as usize) * EARTH_SEED_RECORD_BYTES;
    let encoded = seed.to_bytes().expect("serialize canonical Earth nodes");
    assert_eq!(encoded.len(), expected_bytes);
    let decoded = EarthSeed::from_bytes(&encoded).expect("deserialize canonical Earth nodes");
    assert_eq!(decoded, seed);

    let temp_path = std::env::temp_dir().join(format!(
        "sim_data_earth_seed_{}_{}.soseed",
        EARTH_NODE_COUNT,
        std::process::id()
    ));
    seed.write_to_path(&temp_path).expect("write seed file");
    let loaded = EarthSeed::read_from_path(&temp_path).expect("read seed file");
    let _ = fs::remove_file(&temp_path);
    assert_eq!(loaded, seed);
}
