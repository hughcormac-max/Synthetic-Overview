//! Unit tests for `WindowManager` layout, viewport clamping, target linking, and pulse formatting.

use egui::{Pos2, Rect, Vec2};
use sim_core::{AstroNodeId, OrganisationId, SurfaceNodeId};
use sim_data::{EARTH_ID, MARS_ID};

use crate::lenses::EarthNodeMeta;
use crate::picking::PickTarget;
use crate::scene::SceneState;
use crate::society_cache::MacroSummarySnapshot;
use crate::telemetry_detail::GovernanceSummarySnapshot;
use crate::ui::top_bar::format_global_pulse_label;
use crate::ui::types::{TargetLink, UiTarget, UiWindowKind};
use crate::ui::window_mgr::{
    WindowManager, WindowSlot, clamp_window_rect, default_window_rect, format_short_target_tag,
    resolve_window_target, responsive_window_rect,
};

fn rects_overlap(a: Rect, b: Rect) -> bool {
    a.min.x < b.max.x && a.max.x > b.min.x && a.min.y < b.max.y && a.max.y > b.min.y
}

#[test]
fn default_1440x900_cascade_rects_are_non_overlapping_and_in_bounds() {
    let viewport = Rect::from_min_size(Pos2::ZERO, Vec2::new(1440.0, 900.0));
    let rects: Vec<(UiWindowKind, Rect)> = UiWindowKind::ALL
        .into_iter()
        .map(|k| (k, default_window_rect(k)))
        .collect();

    for (kind, rect) in &rects {
        assert!(
            viewport.contains_rect(*rect),
            "{kind:?} rect {rect:?} must fit inside 1440x900 viewport"
        );
    }

    for i in 0..rects.len() {
        for j in (i + 1)..rects.len() {
            assert!(
                !rects_overlap(rects[i].1, rects[j].1),
                "{:?} ({:?}) overlaps {:?} ({:?})",
                rects[i].0,
                rects[i].1,
                rects[j].0,
                rects[j].1
            );
        }
    }

    let watch = default_window_rect(UiWindowKind::Watch);
    assert!(
        watch.max.y < 360.0,
        "Watch window should sit cleanly above the bottom-right selection card"
    );
}

#[test]
fn clamp_window_rect_keeps_all_windows_strictly_inside_960x600_safe_rect() {
    let safe = Rect::from_min_max(Pos2::new(6.0, 40.0), Pos2::new(954.0, 594.0));
    for kind in UiWindowKind::ALL {
        let def = default_window_rect(kind);
        let clamped = clamp_window_rect(def.min, def.size(), safe);
        assert!(
            safe.contains_rect(clamped),
            "{kind:?} clamped {clamped:?} escapes 960x600 safe rect {safe:?}"
        );
        assert!(clamped.width() <= safe.width());
        assert!(clamped.height() <= safe.height());
    }

    let oversized = clamp_window_rect(Pos2::new(-100.0, -50.0), Vec2::new(1600.0, 1200.0), safe);
    assert_eq!(oversized, safe);

    let narrow_safe = Rect::from_min_max(Pos2::new(6.0, 62.0), Pos2::new(954.0, 594.0));
    let narrow_rects: Vec<(UiWindowKind, Rect)> = UiWindowKind::ALL
        .into_iter()
        .map(|k| (k, responsive_window_rect(k, narrow_safe)))
        .collect();
    for (kind, rect) in &narrow_rects {
        assert!(narrow_safe.contains_rect(*rect), "{kind:?} escapes narrow safe rect");
    }
    for i in 0..narrow_rects.len() {
        for j in (i + 1)..narrow_rects.len() {
            assert!(
                !rects_overlap(narrow_rects[i].1, narrow_rects[j].1),
                "{:?} ({:?}) overlaps {:?} ({:?}) at 960x600",
                narrow_rects[i].0,
                narrow_rects[i].1,
                narrow_rects[j].0,
                narrow_rects[j].1
            );
        }
    }
    let watch_narrow = responsive_window_rect(UiWindowKind::Watch, narrow_safe);
    assert!(watch_narrow.max.y <= 300.0, "Watch at 960x600 must leave space for selection card");
}

#[test]
fn resolve_window_target_handles_link_selection_and_lock() {
    let mut scene = SceneState::from_earth_bundle(None);
    let org_id = OrganisationId(7);
    scene.earth_telemetry.node_meta = vec![EarthNodeMeta {
        sovereign_org_id: Some(org_id),
        ..EarthNodeMeta::default()
    }];

    let earth_node = SurfaceNodeId {
        body_id: EARTH_ID,
        node_index: 0,
    };
    let locked_target = UiTarget::Organisation(OrganisationId(99));
    let linked_slot = WindowSlot {
        open: true,
        link: TargetLink::LinkSelection,
    };
    let locked_slot = WindowSlot {
        open: true,
        link: TargetLink::Lock(locked_target),
    };

    assert_eq!(
        resolve_window_target(UiWindowKind::Org, linked_slot, Some(PickTarget::SurfaceNode(earth_node)), &scene),
        Some(UiTarget::Organisation(org_id))
    );
    assert_eq!(
        resolve_window_target(UiWindowKind::Econ, linked_slot, Some(PickTarget::SurfaceNode(earth_node)), &scene),
        Some(UiTarget::SurfaceNode(earth_node))
    );
    assert_eq!(
        resolve_window_target(UiWindowKind::Org, locked_slot, Some(PickTarget::SurfaceNode(earth_node)), &scene),
        Some(locked_target)
    );
    assert_eq!(
        resolve_window_target(UiWindowKind::Trends, linked_slot, Some(PickTarget::AstroBeacon(MARS_ID)), &scene),
        Some(UiTarget::AstroBeacon(MARS_ID))
    );
    assert_eq!(
        resolve_window_target(UiWindowKind::Watch, linked_slot, None, &scene),
        None
    );

    let mars_node = SurfaceNodeId {
        body_id: MARS_ID,
        node_index: 4,
    };
    assert_eq!(
        resolve_window_target(UiWindowKind::Org, linked_slot, Some(PickTarget::SurfaceNode(mars_node)), &scene),
        Some(UiTarget::SurfaceNode(mars_node))
    );
}

#[test]
fn open_with_target_toggle_lock_and_reset_nonce_behave_as_specified() {
    let mut mgr = WindowManager::new();
    let target = UiTarget::AstroBeacon(AstroNodeId(3));

    assert!(!mgr.is_open(UiWindowKind::Matrix));
    mgr.open_with_target(UiWindowKind::Matrix, Some(target), true);
    assert!(mgr.is_open(UiWindowKind::Matrix));
    assert_eq!(mgr.slot(UiWindowKind::Matrix).link, TargetLink::Lock(target));

    mgr.toggle_lock(UiWindowKind::Matrix, None);
    assert_eq!(mgr.slot(UiWindowKind::Matrix).link, TargetLink::LinkSelection);

    mgr.toggle_lock(UiWindowKind::Matrix, Some(target));
    assert_eq!(mgr.slot(UiWindowKind::Matrix).link, TargetLink::Lock(target));

    mgr.open_with_target(UiWindowKind::Matrix, None, false);
    assert_eq!(mgr.slot(UiWindowKind::Matrix).link, TargetLink::LinkSelection);

    let nonce_before = mgr.reset_nonce;
    mgr.reset_layout();
    assert_eq!(mgr.reset_nonce, nonce_before.wrapping_add(1));
    assert_eq!(format_short_target_tag(UiTarget::Organisation(OrganisationId(12))), "ORG#12");
}

#[test]
fn global_pulse_label_formats_macro_and_governance_summaries() {
    assert_eq!(
        format_global_pulse_label(None, None),
        "GRP -- | UNEMP -- | CPI -- | SUB F:0/A:0"
    );
    let label = format_global_pulse_label(
        Some(MacroSummarySnapshot {
            day: 5,
            cpi: 1.04,
            global_base_rate: 0.03,
            unemployment_rate: 0.052,
            total_global_grp: 1.25e14,
        }),
        Some(GovernanceSummarySnapshot {
            frictional_suborgs: 2,
            autonomous_suborgs: 1,
            ..GovernanceSummarySnapshot::default()
        }),
    );
    assert_eq!(label, "GRP 125.00T Cr | UNEMP 5.2% | CPI 1.04 | SUB F:2/A:1");
}
