//! Pure cross-window target resolution helpers for `UiWorkspace`.

use sim_core::{OrganisationId, SurfaceNodeId};
use sim_data::EARTH_ID;

use crate::picking::PickTarget;
use crate::scene::SceneState;
use crate::telemetry_detail::MatrixTarget;
use crate::ui::econ_win::EconScope;
use crate::ui::matrix_win::MatrixScope;
use crate::ui::org_win::{OrgActiveSelection, OrgWindowState};
use crate::ui::trends_win::TrendsTab;
use crate::ui::types::{TargetLink, UiTarget, UiWindowKind};
use crate::ui::window_mgr::{WindowManager, resolve_window_target};

/// Resolved entity IDs used by `ClientApp::sync_ui_telemetry` to drive on-demand ECS reads.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ResolvedUiTargets {
    pub org_id: Option<OrganisationId>,
    pub node_id: Option<SurfaceNodeId>,
    pub matrix_target: Option<MatrixTarget>,
    pub econ_node: Option<SurfaceNodeId>,
    pub econ_org: Option<OrganisationId>,
    pub trends_org: Option<OrganisationId>,
    pub trends_node: Option<SurfaceNodeId>,
}

/// Resolves effective targets for every telemetry window and on-demand ECS cache query.
pub fn resolve_ui_targets(
    window_mgr: &WindowManager,
    org_win: &OrgWindowState,
    matrix_scope: MatrixScope,
    selected: Option<PickTarget>,
    scene: &SceneState,
) -> ResolvedUiTargets {
    let node_id = selected_surface_node(selected);
    let org_id = resolve_active_org_id(window_mgr, org_win, selected, scene);
    let matrix_target = resolve_matrix_target(window_mgr, matrix_scope, selected, scene, org_id, node_id);
    let (econ_node, econ_org) = resolve_econ_targets(window_mgr, selected, scene, org_id, node_id);
    let trends_target =
        resolve_window_target(UiWindowKind::Trends, window_mgr.slot(UiWindowKind::Trends), selected, scene);
    let trends_org = match trends_target {
        Some(UiTarget::Organisation(oid)) => Some(oid),
        _ => org_id,
    };
    let trends_node = match trends_target {
        Some(UiTarget::SurfaceNode(nid)) => Some(nid),
        _ => node_id,
    };
    ResolvedUiTargets { org_id, node_id, matrix_target, econ_node, econ_org, trends_org, trends_node }
}

/// Applies scope switching and `org_win.active` updates when opening a window for `target`.
pub fn apply_open_window_binding(
    kind: UiWindowKind,
    target: Option<UiTarget>,
    org_win: &mut OrgWindowState,
    matrix_scope: &mut MatrixScope,
    econ_scope: &mut EconScope,
    trends_tab: &mut TrendsTab,
    scene: &SceneState,
) {
    match (kind, target) {
        (UiWindowKind::Org, Some(UiTarget::Organisation(oid))) => {
            org_win.active = Some(OrgActiveSelection::Org(oid));
        }
        (UiWindowKind::Org, Some(UiTarget::Agent(aid))) => {
            if let Some(OrgActiveSelection::Org(prev)) = org_win.active {
                org_win.previous_org = Some(prev);
            }
            org_win.active = Some(OrgActiveSelection::Agent(aid));
        }
        (UiWindowKind::Org, Some(UiTarget::SurfaceNode(nid))) => {
            if let Some(oid) = sovereign_org_for_node(nid, scene) {
                org_win.active = Some(OrgActiveSelection::Org(oid));
            }
        }
        (UiWindowKind::Matrix, Some(UiTarget::Organisation(_))) => *matrix_scope = MatrixScope::Org,
        (UiWindowKind::Matrix, Some(UiTarget::SurfaceNode(_))) => *matrix_scope = MatrixScope::Node,
        (UiWindowKind::Econ, Some(UiTarget::Organisation(_))) => *econ_scope = EconScope::Org,
        (UiWindowKind::Econ, Some(UiTarget::SurfaceNode(_))) => *econ_scope = EconScope::Node,
        (UiWindowKind::Trends, Some(UiTarget::Organisation(_))) => *trends_tab = TrendsTab::Org,
        (UiWindowKind::Trends, Some(UiTarget::SurfaceNode(_))) => *trends_tab = TrendsTab::Node,
        (UiWindowKind::Trends, None) => *trends_tab = TrendsTab::Global,
        _ => {}
    }
}

pub fn pick_to_ui_target(pick: PickTarget) -> UiTarget {
    match pick {
        PickTarget::SurfaceNode(id) => UiTarget::SurfaceNode(id),
        PickTarget::AstroBeacon(id) => UiTarget::AstroBeacon(id),
    }
}

pub fn selected_surface_node(selected: Option<PickTarget>) -> Option<SurfaceNodeId> {
    match selected {
        Some(PickTarget::SurfaceNode(nid)) => Some(nid),
        _ => None,
    }
}

pub fn sovereign_org_for_pick(selected: Option<PickTarget>, scene: &SceneState) -> Option<OrganisationId> {
    selected_surface_node(selected).and_then(|nid| sovereign_org_for_node(nid, scene))
}

pub fn sovereign_org_for_node(node_id: SurfaceNodeId, scene: &SceneState) -> Option<OrganisationId> {
    if node_id.body_id != EARTH_ID {
        return None;
    }
    scene
        .earth_telemetry
        .node_meta
        .get(node_id.node_index as usize)
        .and_then(|meta| meta.sovereign_org_id)
}

pub fn org_display_name(scene: &SceneState, org_id: OrganisationId) -> &str {
    scene
        .earth_telemetry
        .orgs
        .iter()
        .find(|o| o.id == org_id)
        .map_or("ORG", |o| o.name.as_str())
}

fn resolve_active_org_id(
    window_mgr: &WindowManager,
    org_win: &OrgWindowState,
    selected: Option<PickTarget>,
    scene: &SceneState,
) -> Option<OrganisationId> {
    if let TargetLink::Lock(UiTarget::Organisation(oid)) = window_mgr.slot(UiWindowKind::Org).link {
        return Some(oid);
    }
    match org_win.active {
        Some(OrgActiveSelection::Org(oid)) => Some(oid),
        Some(OrgActiveSelection::Agent(_)) => org_win.previous_org,
        None => sovereign_org_for_pick(selected, scene),
    }
}

fn resolve_matrix_target(
    window_mgr: &WindowManager,
    matrix_scope: MatrixScope,
    selected: Option<PickTarget>,
    scene: &SceneState,
    org_id: Option<OrganisationId>,
    node_id: Option<SurfaceNodeId>,
) -> Option<MatrixTarget> {
    let resolved =
        resolve_window_target(UiWindowKind::Matrix, window_mgr.slot(UiWindowKind::Matrix), selected, scene);
    match matrix_scope {
        MatrixScope::Org => match resolved {
            Some(UiTarget::Organisation(oid)) => Some(MatrixTarget::Organisation(oid)),
            _ => org_id.map(MatrixTarget::Organisation),
        },
        MatrixScope::Node => match resolved {
            Some(UiTarget::SurfaceNode(nid)) => Some(MatrixTarget::SurfaceNode(nid)),
            _ => node_id.map(MatrixTarget::SurfaceNode),
        },
    }
}

fn resolve_econ_targets(
    window_mgr: &WindowManager,
    selected: Option<PickTarget>,
    scene: &SceneState,
    org_id: Option<OrganisationId>,
    node_id: Option<SurfaceNodeId>,
) -> (Option<SurfaceNodeId>, Option<OrganisationId>) {
    let resolved =
        resolve_window_target(UiWindowKind::Econ, window_mgr.slot(UiWindowKind::Econ), selected, scene);
    let econ_node = match resolved {
        Some(UiTarget::SurfaceNode(nid)) => Some(nid),
        _ => node_id,
    };
    let econ_org = match resolved {
        Some(UiTarget::Organisation(oid)) => Some(oid),
        _ => org_id,
    };
    (econ_node, econ_org)
}
