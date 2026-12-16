use glam::DVec3;
use sim_core::{
    EARTH_NODE_COUNT, MAX_SURFACE_NODES, compute_progressive_lod_order, generate_fibonacci_lattice,
};

#[test]
fn progressive_lod_handles_edge_cases() {
    assert!(compute_progressive_lod_order(&[]).is_empty());
    assert_eq!(compute_progressive_lod_order(&[DVec3::Z]), vec![0]);

    let duplicates = vec![DVec3::X; 10];
    let mut order = compute_progressive_lod_order(&duplicates);
    order.sort_unstable();
    assert_eq!(order, (0..10).collect::<Vec<u32>>());
}

#[test]
fn progressive_lod_is_deterministic_valid_permutation() {
    for count in [EARTH_NODE_COUNT, MAX_SURFACE_NODES] {
        let lattice = generate_fibonacci_lattice(count);
        let order_a = compute_progressive_lod_order(&lattice);
        let order_b = compute_progressive_lod_order(&lattice);
        assert_eq!(order_a, order_b);
        assert_eq!(order_a.len(), count as usize);

        let mut seen = vec![false; count as usize];
        for &idx in &order_a {
            let slot = seen.get_mut(idx as usize).expect("index in bounds");
            assert!(!*slot, "duplicate index {idx}");
            *slot = true;
        }
    }
}

#[test]
fn progressive_lod_prefixes_spread_evenly_across_hemispheres_and_octants() {
    let lattice = generate_fibonacci_lattice(EARTH_NODE_COUNT);
    let order = compute_progressive_lod_order(&lattice);

    for &k in &[64usize, 256, 1_000, 4_000] {
        let mut octants = [0usize; 8];
        let mut pos_z = 0usize;
        let mut polar_cap = 0usize;

        for &idx in &order[..k] {
            let p = lattice[idx as usize];
            let oct = usize::from(p.x >= 0.0)
                | (usize::from(p.y >= 0.0) << 1)
                | (usize::from(p.z >= 0.0) << 2);
            octants[oct] += 1;
            if p.z >= 0.0 {
                pos_z += 1;
            }
            if p.z.abs() > 0.85 {
                polar_cap += 1;
            }
        }

        let hemi_ratio = pos_z as f64 / k as f64;
        assert!(
            (hemi_ratio - 0.5).abs() < 0.08,
            "k={k} hemisphere imbalance: {hemi_ratio}"
        );

        let expected_oct = k as f64 / 8.0;
        for (oct, &cnt) in octants.iter().enumerate() {
            let rel_err = (cnt as f64 - expected_oct).abs() / expected_oct;
            assert!(
                rel_err < 0.35,
                "k={k} octant {oct} imbalanced: got {cnt}, expected ~{expected_oct}"
            );
        }

        // Spherical caps |z| > 0.85 cover exactly 15% of total sphere area.
        let polar_ratio = polar_cap as f64 / k as f64;
        assert!(
            (polar_ratio - 0.15).abs() < 0.08,
            "k={k} polar clustering detected: {polar_ratio}"
        );
    }
}
