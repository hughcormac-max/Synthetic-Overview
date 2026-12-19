//! Unit tests for MATRIX math/presets, `RingSeries`, `HistoryStore`, and ECON formatting.

use sim_core::{COHORT_GRID_LEN, OrganisationId, SurfaceNodeId};
use sim_data::EARTH_ID;

use crate::telemetry_detail::{CohortGridSnapshot, MatrixTarget};
use crate::ui::econ_win::{format_mass_pair, format_potential_gradient};
use crate::ui::history::{
    GlobalMacroSample, HISTORY_CAPACITY_DAYS, HISTORY_MAX_TRACKED_ENTITIES, HistoryStore,
    NodeHistorySample, OrgHistorySample, RingSeries,
};
use crate::ui::matrix_win::{
    MATRIX_PRESETS, MatrixNorm, MatrixWindowState, format_cell_compact, format_delta_compact,
    matrix_cell_delta, matrix_cell_ratio,
};
use crate::ui::types::pair_matrix_number;

fn make_snapshot(target: MatrixTarget, label: &str, fill: u64) -> CohortGridSnapshot {
    let mut cells = Box::new([0_u64; COHORT_GRID_LEN]);
    cells[0] = fill;
    CohortGridSnapshot { target, label: label.to_owned(), total_headcount: fill, cells }
}

#[test]
fn matrix_presets_match_canonical_pair_numbers() {
    let expected = [1_u8, 13, 18, 31, 38, 45];
    assert_eq!(MATRIX_PRESETS.len(), expected.len());
    for ((label, ax_a, ax_b), exp) in MATRIX_PRESETS.iter().zip(expected) {
        let idx = pair_matrix_number(*ax_a, *ax_b);
        assert_eq!(idx, Some(exp), "preset {label} mapped to unexpected index {idx:?}");
    }
}

#[test]
fn matrix_ratio_delta_and_compact_formatting() {
    let eps = 1.0e-12;
    assert!((matrix_cell_ratio(25, 50, 100, 200, MatrixNorm::Global) - 0.125).abs() < eps);
    assert!((matrix_cell_ratio(25, 50, 100, 200, MatrixNorm::Row) - 0.5).abs() < eps);
    assert!((matrix_cell_ratio(25, 50, 100, 200, MatrixNorm::Col) - 0.25).abs() < eps);
    assert!(matrix_cell_ratio(10, 0, 0, 0, MatrixNorm::Row).abs() < eps);

    assert_eq!(matrix_cell_delta(120, Some(100)), 20);
    assert_eq!(matrix_cell_delta(80, Some(100)), -20);
    assert_eq!(matrix_cell_delta(80, None), 0);

    assert_eq!(format_cell_compact(420), "420");
    assert_eq!(format_cell_compact(12_300), "12k");
    assert_eq!(format_cell_compact(3_400_000), "3.4M");
    assert_eq!(format_cell_compact(1_200_000_000), "1.2B");
    assert_eq!(format_delta_compact(0), "0");
    assert_eq!(format_delta_compact(2_500), "+2k");
    assert_eq!(format_delta_compact(-45), "-45");
}

#[test]
fn matrix_observe_snapshot_tracks_epoch_and_target_changes() {
    let mut state = MatrixWindowState::default();
    let t1 = MatrixTarget::SurfaceNode(SurfaceNodeId { body_id: EARTH_ID, node_index: 1 });
    let t2 = MatrixTarget::Organisation(OrganisationId(7));

    let s0 = make_snapshot(t1, "N1", 100);
    let s1 = make_snapshot(t1, "N1", 150);
    let s2 = make_snapshot(t1, "N1", 175);
    let other = make_snapshot(t2, "O7", 500);

    state.observe_snapshot(&s0, 0);
    assert!(state.prev_grid.is_none());

    // Same epoch should not overwrite prev_grid.
    state.observe_snapshot(&s1, 0);
    assert!(state.prev_grid.is_none());

    // Advancing epoch shifts s0 into prev_grid.
    state.observe_snapshot(&s1, 1);
    assert_eq!(state.prev_grid.as_ref().map(|g| g.total_headcount), Some(100));

    // Next advance shifts s1 into prev_grid.
    state.observe_snapshot(&s2, 2);
    assert_eq!(state.prev_grid.as_ref().map(|g| g.total_headcount), Some(150));

    // Changing target clears prev_grid.
    state.observe_snapshot(&other, 3);
    assert!(state.prev_grid.is_none());
}

#[test]
fn ring_series_wraps_at_365_days_oldest_to_newest() {
    let mut series: RingSeries<f64> = RingSeries::default();
    assert_eq!(series.capacity(), HISTORY_CAPACITY_DAYS);
    assert!(series.is_empty());
    assert_eq!(series.delta(), None);

    for day in 0..400_u32 {
        series.push(f64::from(day));
    }
    assert_eq!(series.len(), 365);
    assert_eq!(series.first().copied(), Some(35.0));
    assert_eq!(series.last().copied(), Some(399.0));
    assert_eq!(series.delta(), Some(364.0));

    let collected: Vec<f64> = series.iter().copied().collect();
    assert_eq!(collected.len(), 365);
    for (idx, val) in collected.iter().enumerate() {
        assert!((*val - (35.0 + idx as f64)).abs() < 1.0e-12);
    }
}

#[test]
fn history_store_deduplicates_epochs_and_caps_entities_at_16() {
    let mut store = HistoryStore::new();
    let g0 = GlobalMacroSample { day: 0, grp: 10.0, ..Default::default() };
    let g1 = GlobalMacroSample { day: 1, grp: 12.0, ..Default::default() };
    assert!(store.record_global(0, g0));
    assert!(!store.record_global(0, g1));
    assert!(store.record_global(1, g1));
    assert_eq!(store.global_series().len(), 2);

    for i in 0..20_u32 {
        let oid = OrganisationId(i);
        let os = OrgHistorySample { day: 0, cash: f64::from(i), ..Default::default() };
        assert!(store.record_org(oid, 0, os));
        assert!(!store.record_org(oid, 0, os));

        let nid = SurfaceNodeId { body_id: EARTH_ID, node_index: i };
        let ns = NodeHistorySample { day: 0, pop: u64::from(i), ..Default::default() };
        assert!(store.record_node(nid, 0, ns));
        assert!(!store.record_node(nid, 0, ns));
    }

    assert_eq!(store.tracked_org_count(), HISTORY_MAX_TRACKED_ENTITIES);
    assert_eq!(store.tracked_node_count(), HISTORY_MAX_TRACKED_ENTITIES);
    // Earliest entries 0..4 should have been evicted.
    assert!(store.org_series(OrganisationId(0)).is_none());
    assert!(store.org_series(OrganisationId(3)).is_none());
    assert!(store.org_series(OrganisationId(4)).is_some());
    assert!(store.org_series(OrganisationId(19)).is_some());
    assert!(store.node_series(SurfaceNodeId { body_id: EARTH_ID, node_index: 0 }).is_none());
    assert!(store.node_series(SurfaceNodeId { body_id: EARTH_ID, node_index: 19 }).is_some());
}

#[test]
fn econ_stockpile_gradient_and_mass_formatting() {
    assert_eq!(format_potential_gradient(108.0, 100.0), "Ps:108 Pp:100 (+8^)");
    assert_eq!(format_potential_gradient(92.0, 100.0), "Ps:92 Pp:100 (-8v)");
    assert_eq!(format_potential_gradient(100.0, 100.0), "Ps:100 Pp:100 (+0=)");
    assert_eq!(format_potential_gradient(f64::NAN, 100.0), "Ps:-- Pp:-- (=)");

    assert_eq!(format_mass_pair(12.5, 50.0), "12.5/50.0kt");
    assert_eq!(format_mass_pair(150.0, 250.0), "150/250kt");
    assert_eq!(format_mass_pair(1_200.0, 2_500.0), "1.2/2.5Mt");
}
