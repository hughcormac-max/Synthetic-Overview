//! Deterministic headless scenario runner uniting `ClientApp`, `OffscreenSession`,
//! raw input playback, PNG/sidecar emission, and automated Tier 2 assertions.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::Instant;

use client_wgpu::picking::PickTarget;
use client_wgpu::radar_picking::nearest_surface_node;
use client_wgpu::ui::UiWindowKind;
use client_wgpu::ui::econ_win::EconScope;
use client_wgpu::ui::matrix_win::MatrixScope;
use client_wgpu::ui::org_win::OrgActiveSelection;
use client_wgpu::ui::trends_win::TrendsTab;
use client_wgpu::{ClientApp, DrawCounts, OffscreenConfig, OffscreenFrameOutput, OffscreenSession};
use glam::{DVec3, Vec2};
use image::RgbaImage;
use serde::{Deserialize, Serialize};
use sim_core::{AgentId, DivergenceStatus, OrganisationId, OrganisationKind, SurfaceNodeId};

use crate::assertions::{AssertionOutcome, BaselineConfig, EvalContext, evaluate_step_assertions, format_summary_line};
use crate::image_checks::{PixelStats, compute_pixel_stats, rgba_to_image, save_png};
use crate::input_bridge::{dispatch_to_app, expand_input_events};
use crate::pick_probe::{PickProbeResult, resolve_body_id, resolve_node_index};
use crate::scenario::{NodeSelector, ScenarioFile, ScenarioStep, StatePatch};

/// Per-step structured JSON sidecar saved beside `<label>.png`.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepSidecar {
    pub label: String,
    pub adapter_name: String,
    pub adapter_backend: String,
    pub adapter_device_type: String,
    pub width: u32,
    pub height: u32,
    pub pixels_per_point: f32,
    pub sim_time_sec: f64,
    pub sim_state_hash: String,
    pub focus_body: String,
    pub camera_yaw_deg: f64,
    pub camera_pitch_deg: f64,
    pub camera_distance_km: f64,
    pub lens: String,
    pub show_corridors: bool,
    pub show_chokepoints: bool,
    pub org_panel_open: bool,
    pub selected: Option<String>,
    pub hovered: Option<String>,
    pub radar_active: bool,
    pub radar_unwrap_t: f64,
    pub radar_center_node: Option<u32>,
    pub occluders: usize,
    pub points: usize,
    pub dashes: usize,
    pub icons: usize,
    pub egui_shape_count: usize,
    pub wgpu_errors: Vec<String>,
    pub pixel_stats: PixelStats,
    pub pick_probes: Vec<PickProbeResult>,
    pub assertions: Vec<AssertionOutcome>,
}

/// Top-level manifest written to `<out_dir>/manifest.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunManifest {
    pub scenario_name: String,
    pub elapsed_ms: f64,
    pub all_passed: bool,
    pub steps_executed: usize,
    pub steps: Vec<StepSidecar>,
}

/// Executes every step in `scenario`, saves PNGs/sidecars into `out_dir`, and returns `RunManifest`.
pub fn run_scenario(
    scenario: &ScenarioFile,
    out_dir: &Path,
    baseline: Option<&BaselineConfig<'_>>,
) -> Result<RunManifest, String> {
    scenario.validate()?;
    fs::create_dir_all(out_dir)
        .map_err(|e| format!("failed to create '{}': {e}", out_dir.display()))?;

    let start = Instant::now();
    let mut app = ClientApp::new();
    let mut session = OffscreenSession::new(OffscreenConfig {
        width: scenario.width,
        height: scenario.height,
        pixels_per_point: scenario.pixels_per_point,
        format: scenario.format.to_wgpu(),
        software_adapter: scenario.software_adapter,
    })?;

    println!(
        "client_probe | scenario={} | adapter={} ({}, {}) | {}x{} @ {:.2}x",
        scenario.name,
        session.adapter_info().name,
        session.adapter_info().backend,
        session.adapter_info().device_type,
        scenario.width,
        scenario.height,
        scenario.pixels_per_point,
    );

    let mut prior_images: BTreeMap<String, RgbaImage> = BTreeMap::new();
    let mut sidecars = Vec::with_capacity(scenario.steps.len());
    let mut sim_clock_time = 0.0_f64;

    for (step_idx, step) in scenario.steps.iter().enumerate() {
        let (sidecar, maybe_img) = run_single_step(
            &mut app,
            &mut session,
            scenario,
            step,
            step_idx == 0,
            &mut sim_clock_time,
            &prior_images,
            baseline,
            out_dir,
        )?;
        print!(
            "{}",
            format_summary_line(&sidecar.label, &sidecar.assertions, sidecar.pixel_stats, sidecar.points)
        );
        if let Some(img) = maybe_img {
            prior_images.insert(step.label.clone(), img);
        }
        sidecars.push(sidecar);
    }

    let all_passed = sidecars
        .iter()
        .all(|s| s.assertions.iter().all(|a| a.passed));
    let manifest = RunManifest {
        scenario_name: scenario.name.clone(),
        elapsed_ms: start.elapsed().as_secs_f64() * 1_000.0,
        all_passed,
        steps_executed: sidecars.len(),
        steps: sidecars,
    };
    let manifest_text = serde_json::to_string_pretty(&manifest)
        .map_err(|e| format!("failed to serialize manifest: {e}"))?;
    fs::write(out_dir.join("manifest.json"), manifest_text)
        .map_err(|e| format!("failed to write manifest.json: {e}"))?;
    Ok(manifest)
}

#[allow(clippy::too_many_arguments)]
fn run_single_step(
    app: &mut ClientApp,
    session: &mut OffscreenSession,
    scenario: &ScenarioFile,
    step: &ScenarioStep,
    is_first_step: bool,
    sim_clock_time: &mut f64,
    prior_images: &BTreeMap<String, RgbaImage>,
    baseline: Option<&BaselineConfig<'_>>,
    out_dir: &Path,
) -> Result<(StepSidecar, Option<RgbaImage>), String> {
    let width = step.width.unwrap_or(scenario.width);
    let height = step.height.unwrap_or(scenario.height);
    let ppp = step.pixels_per_point.unwrap_or(scenario.pixels_per_point);
    let prev = session.config();
    let layout_changed = is_first_step
        || prev.width != width
        || prev.height != height
        || (prev.pixels_per_point - ppp).abs() > f32::EPSILON;
    session.resize_if_needed(width, height, ppp)?;
    let viewport_px = Vec2::new(width as f32, height as f32);

    if step.advance_hours > 0 {
        app.scene
            .step_fixed_hours(step.advance_hours)
            .map_err(|e| format!("step '{}' advance_hours failed: {e}", step.label))?;
    }
    if let Some(ref patch) = step.state {
        apply_state_patch(app, patch, viewport_px)?;
    }

    // Prime silent settle frames (2 after init/resize/DPI change) so egui Area anchoring converges.
    let settle_count = if layout_changed { 2 } else { 1 };
    let mut last_out = render_one_frame(app, session, Vec::new(), 0.0, viewport_px, *sim_clock_time, false)?;
    app.apply_hud_actions(last_out.actions);
    *sim_clock_time += 1.0 / 60.0;
    for _ in 1..settle_count {
        last_out = render_one_frame(app, session, Vec::new(), 0.0, viewport_px, *sim_clock_time, false)?;
        app.apply_hud_actions(last_out.actions);
        *sim_clock_time += 1.0 / 60.0;
    }

    let expanded = expand_input_events(&step.inputs, ppp)?;
    for frame in &expanded {
        dispatch_to_app(
            app,
            frame,
            viewport_px,
            last_out.egui_wants_pointer,
            last_out.egui_wants_keyboard,
        );
        last_out = render_one_frame(
            app,
            session,
            frame.egui_events.clone(),
            frame.dt_sec,
            viewport_px,
            *sim_clock_time,
            false,
        )?;
        app.apply_hud_actions(last_out.actions);
        *sim_clock_time += frame.dt_sec.max(1.0 / 120.0);
    }

    // Final capture settle frame ensures HudActions and egui layout changes appear in pixels.
    let need_pixels = step.capture || !step.checks.is_empty();
    let final_out = render_one_frame(
        app,
        session,
        Vec::new(),
        0.0,
        viewport_px,
        *sim_clock_time,
        need_pixels,
    )?;
    app.apply_hud_actions(final_out.actions.clone());

    let eval = evaluate_final_frame(
        app,
        step,
        need_pixels,
        viewport_px,
        &final_out,
        prior_images,
        baseline,
        out_dir,
    )?;

    let sidecar = build_sidecar(
        app,
        session,
        step,
        ppp,
        &final_out,
        eval.pixel_stats,
        eval.pick_probes,
        eval.assertions,
    );
    let sidecar_text = serde_json::to_string_pretty(&sidecar)
        .map_err(|e| format!("failed to serialize sidecar '{}': {e}", step.label))?;
    fs::write(out_dir.join(format!("{}.json", step.label)), sidecar_text)
        .map_err(|e| format!("failed to write sidecar '{}': {e}", step.label))?;
    Ok((sidecar, eval.image))
}

struct FinalFrameEval {
    image: Option<RgbaImage>,
    pixel_stats: PixelStats,
    assertions: Vec<AssertionOutcome>,
    pick_probes: Vec<PickProbeResult>,
}

#[allow(clippy::too_many_arguments)]
fn evaluate_final_frame(
    app: &ClientApp,
    step: &ScenarioStep,
    need_pixels: bool,
    viewport_px: Vec2,
    final_out: &OffscreenFrameOutput,
    prior_images: &BTreeMap<String, RgbaImage>,
    baseline: Option<&BaselineConfig<'_>>,
    out_dir: &Path,
) -> Result<FinalFrameEval, String> {
    if !need_pixels {
        let pixel_stats = PixelStats {
            width: final_out.width,
            height: final_out.height,
            mean_luma: 0.0,
            non_void_frac: 0.0,
            opaque_frac: 0.0,
            unique_quantized_colors: 0,
        };
        let err_check = AssertionOutcome {
            name: "zero_wgpu_errors".into(),
            passed: final_out.wgpu_errors.is_empty(),
            observed: if final_out.wgpu_errors.is_empty() {
                "0 errors".into()
            } else {
                final_out.wgpu_errors.join(" | ")
            },
            bound: "0 validation/uncaptured errors".into(),
        };
        return Ok(FinalFrameEval {
            image: None,
            pixel_stats,
            assertions: vec![err_check],
            pick_probes: Vec::new(),
        });
    }
    let img = rgba_to_image(final_out.width, final_out.height, final_out.rgba.clone())?;
    let pixel_stats = compute_pixel_stats(&img);
    if step.capture {
        save_png(&out_dir.join(format!("{}.png", step.label)), &img)?;
    }
    let (assertions, pick_probes) = evaluate_step_assertions(
        &EvalContext {
            label: &step.label,
            app,
            viewport_px,
            wgpu_errors: &final_out.wgpu_errors,
            draw_points: final_out.draw_counts.points,
            draw_dashes: final_out.draw_counts.dashes,
            draw_icons: final_out.draw_counts.icons,
            pixel_stats,
            image: &img,
            prior_images,
            baseline,
        },
        &step.checks,
    );
    Ok(FinalFrameEval {
        image: step.capture.then_some(img),
        pixel_stats,
        assertions,
        pick_probes,
    })
}

fn render_one_frame(
    app: &mut ClientApp,
    session: &mut OffscreenSession,
    events: Vec<egui::Event>,
    dt_sec: f64,
    viewport_px: Vec2,
    time_sec: f64,
    readback_pixels: bool,
) -> Result<OffscreenFrameOutput, String> {
    let pointer_over_ui = session.egui_wants_pointer();
    let draw_lists =
        app.prepare_deterministic_draw_lists(dt_sec, viewport_px, pointer_over_ui);
    let radar_hud = app.radar.is_engaged().then(|| {
        let body_name = app
            .scene
            .index_of(app.camera.focus_body)
            .map_or("UNKNOWN", |idx| app.scene.bodies[idx].node.name);
        client_wgpu::RadarHudView {
            radar: &app.radar,
            camera_distance_km: app.camera.distance_km,
            fov_y_rad: app.camera.fov_y_rad,
            body_name,
        }
    });
    session.render_frame(
        &draw_lists,
        &mut app.hud,
        &app.scene,
        app.camera.distance_km,
        radar_hud.as_ref(),
        events,
        time_sec,
        readback_pixels,
    )
}

fn apply_state_patch(
    app: &mut ClientApp,
    patch: &StatePatch,
    viewport_px: Vec2,
) -> Result<(), String> {
    if let Some(ref body_name) = patch.focus_body {
        let body_id = resolve_body_id(app, body_name)
            .ok_or_else(|| format!("unknown focus_body '{body_name}'"))?;
        app.focus_body(body_id, true);
    }
    if let Some(yaw) = patch.yaw_deg {
        app.camera.yaw_rad = yaw.to_radians();
    }
    if let Some(pitch) = patch.pitch_deg {
        app.camera.pitch_rad = pitch.to_radians().clamp(-1.55, 1.55);
    }
    if let Some(dist) = patch.distance_km {
        app.camera.distance_km = dist.max(1.0);
    }
    if let Some(ref face) = patch.face_node {
        face_camera_toward_selector(app, face)?;
    }
    if let Some(lens) = patch.lens {
        app.hud.lens = lens.into();
    }
    apply_overlay_patch(app, patch)?;
    if let Some(v) = patch.body_list_open {
        app.hud.ui.body_drawer_open = v;
    }
    if patch.clear_selection {
        app.hud.selected = None;
    }
    if let Some(ref sel) = patch.selected_node {
        let body_id = app.camera.focus_body;
        let idx = resolve_node_index(app, body_id, sel)?;
        app.hud.selected = Some(PickTarget::SurfaceNode(SurfaceNodeId {
            body_id,
            node_index: idx,
        }));
    }
    if patch.org_panel_open.is_some() || patch.selected_org_id.is_some() {
        let open = patch
            .org_panel_open
            .unwrap_or_else(|| app.hud.is_window_open(UiWindowKind::Org));
        let org = patch.selected_org_id.map(OrganisationId);
        app.set_org_panel_state(open, org);
    }
    apply_window_patch(app, patch)?;
    if let Some(ref radar_patch) = patch.radar {
        apply_radar_patch(app, radar_patch, viewport_px)?;
    }
    app.sync_ui_telemetry();
    Ok(())
}

fn apply_overlay_patch(app: &mut ClientApp, patch: &StatePatch) -> Result<(), String> {
    if let Some(v) = patch.show_corridors {
        app.hud.overlays.show_logistics = v;
    }
    if let Some(v) = patch.show_logistics {
        app.hud.overlays.show_logistics = v;
    }
    if let Some(v) = patch.show_terminator {
        app.hud.overlays.show_terminator = v;
    }
    if let Some(v) = patch.show_power {
        app.hud.overlays.show_power = v;
    }
    if let Some(v) = patch.show_chokepoints {
        app.hud.overlays.show_chokepoints = v;
    }
    if let Some(is_spot) = patch.potential_spot {
        app.hud.overlays.potential_metric = if is_spot {
            client_wgpu::overlay_state::PotentialMetric::Spot
        } else {
            client_wgpu::overlay_state::PotentialMetric::Pipeline
        };
    }
    if let Some(v) = patch.combine_resources {
        app.hud.overlays.combine_resources = v;
    }
    if let Some(ref cats) = patch.resource_categories {
        app.hud.overlays.set_all_resources(false);
        for name in cats {
            if let Some(cat) = parse_resource_category(name) {
                app.hud.overlays.resource_enabled[cat.index()] = true;
            } else {
                return Err(format!("unknown resource category '{name}'"));
            }
        }
    }
    if let Some(ref tier) = patch.tier_filter {
        app.hud.overlays.tier_filter = match tier.trim().to_ascii_lowercase().as_str() {
            "all" => client_wgpu::overlay_state::TierFilter::All,
            "t1" => client_wgpu::overlay_state::TierFilter::T1,
            "t2" => client_wgpu::overlay_state::TierFilter::T2,
            "t3" => client_wgpu::overlay_state::TierFilter::T3,
            "t4" => client_wgpu::overlay_state::TierFilter::T4,
            other => return Err(format!("unknown tier_filter '{other}'")),
        };
    }
    if let Some(ref chain) = patch.chain_isolation {
        app.hud.overlays.chain_isolation = match chain.trim().to_ascii_lowercase().as_str() {
            "off" => client_wgpu::overlay_state::ChainIsolationMode::Off,
            "1hop" | "1-hop" | "onehop" => client_wgpu::overlay_state::ChainIsolationMode::OneHop,
            "full" | "fullchain" | "full-chain" => {
                client_wgpu::overlay_state::ChainIsolationMode::FullChain
            }
            other => return Err(format!("unknown chain_isolation '{other}'")),
        };
    }
    if let Some(v) = patch.overlay_panel_open {
        app.hud.overlay_panel_open = v;
    }
    Ok(())
}

fn apply_window_patch(app: &mut ClientApp, patch: &StatePatch) -> Result<(), String> {
    if let Some(ref list) = patch.open_windows {
        for kind in UiWindowKind::ALL {
            app.hud.ui.window_mgr.set_open(kind, false);
        }
        for name in list {
            let kind = match name.trim().to_ascii_lowercase().as_str() {
                "org" => UiWindowKind::Org,
                "econ" => UiWindowKind::Econ,
                "matrix" => UiWindowKind::Matrix,
                "trends" => UiWindowKind::Trends,
                "watch" => UiWindowKind::Watch,
                other => return Err(format!("unknown window name '{other}'")),
            };
            app.hud.ui.window_mgr.set_open(kind, true);
        }
    }
    if patch.select_frictional_suborg {
        select_frictional_suborg(app);
    }
    if patch.select_interlocking_agent {
        select_interlocking_agent(app);
    }
    if let Some(aid) = patch.select_agent_id {
        app.hud.ui.org_win.active = Some(OrgActiveSelection::Agent(AgentId(aid)));
    }
    if let Some(org_scope) = patch.matrix_scope_org {
        app.hud.ui.matrix.scope = if org_scope { MatrixScope::Org } else { MatrixScope::Node };
    }
    if let Some(org_scope) = patch.econ_scope_org {
        app.hud.ui.econ.scope = if org_scope { EconScope::Org } else { EconScope::Node };
    }
    if let Some(ref tab) = patch.trends_tab {
        app.hud.ui.trends.tab = match tab.trim().to_ascii_lowercase().as_str() {
            "global" => TrendsTab::Global,
            "org" => TrendsTab::Org,
            "node" => TrendsTab::Node,
            other => return Err(format!("unknown trends_tab '{other}'")),
        };
    }
    if patch.reset_window_layout {
        app.hud.ui.window_mgr.reset_layout();
    }
    Ok(())
}

fn parse_resource_category(name: &str) -> Option<sim_core::ResourceCategory> {
    use sim_core::ResourceCategory as Rc;
    match name.trim().to_ascii_lowercase().as_str() {
        "volatiles" | "vol" => Some(Rc::Volatiles),
        "ore" => Some(Rc::Ore),
        "crop" => Some(Rc::Crop),
        "livestock" | "live" => Some(Rc::Livestock),
        "synthetics" | "syn" => Some(Rc::Synthetics),
        "metal" | "metl" => Some(Rc::Metal),
        "fuel" => Some(Rc::Fuel),
        "food" => Some(Rc::Food),
        "aid" => Some(Rc::Aid),
        "components" | "comp" => Some(Rc::Components),
        "structures" | "strc" => Some(Rc::Structures),
        "electronics" | "elec" => Some(Rc::Electronics),
        "goods" | "good" => Some(Rc::Goods),
        _ => None,
    }
}

fn select_frictional_suborg(app: &mut ClientApp) {
    let orgs = &app.scene.earth_telemetry.orgs;
    let chosen = orgs
        .iter()
        .find(|o| o.name == "SiliconForge Frontier AI")
        .or_else(|| {
            orgs.iter()
                .filter(|o| {
                    o.kind == OrganisationKind::SubOrg
                        && o.divergence.is_some_and(|d| d.status == DivergenceStatus::Frictional)
                })
                .max_by(|a, b| {
                    let sa = a.divergence.map_or(0.0, |d| d.divergence_score);
                    let sb = b.divergence.map_or(0.0, |d| d.divergence_score);
                    sa.total_cmp(&sb)
                })
        })
        .or_else(|| orgs.iter().find(|o| o.kind == OrganisationKind::SubOrg));
    if let Some(org) = chosen {
        app.hud.ui.org_win.active = Some(OrgActiveSelection::Org(org.id));
    }
}

fn select_interlocking_agent(app: &mut ClientApp) {
    if let Some(agent) = app
        .scene
        .earth_telemetry
        .agents
        .iter()
        .find(|a| a.seats.len() >= 2)
        .or_else(|| app.scene.earth_telemetry.agents.first())
    {
        app.hud.ui.org_win.previous_org = agent.seats.first().map(|s| s.org_id);
        app.hud.ui.org_win.active = Some(OrgActiveSelection::Agent(agent.id));
    }
}

fn face_camera_toward_selector(app: &mut ClientApp, selector: &NodeSelector) -> Result<(), String> {
    let body_id = app.camera.focus_body;
    let b_idx = app
        .scene
        .index_of(body_id)
        .ok_or_else(|| "focused body missing".to_string())?;
    let unit_local: DVec3 = match selector {
        NodeSelector::ChokepointSlug(slug) => app
            .scene
            .earth_telemetry
            .logistics
            .chokepoints
            .iter()
            .find(|c| c.slug.eq_ignore_ascii_case(slug))
            .map(|c| c.unit_pos)
            .ok_or_else(|| format!("unknown chokepoint slug '{slug}'"))?,
        other => {
            let idx = resolve_node_index(app, body_id, other)?;
            *app.scene.bodies[b_idx]
                .unit_positions
                .get(idx as usize)
                .ok_or_else(|| format!("node_index {idx} out of range"))?
        }
    };
    let dir_world = (app.scene.snapshots[b_idx].orientation * unit_local).normalize();
    app.camera.yaw_rad = dir_world.y.atan2(dir_world.x);
    app.camera.pitch_rad = dir_world.z.clamp(-0.98, 0.98).asin();
    Ok(())
}

fn apply_radar_patch(
    app: &mut ClientApp,
    patch: &crate::scenario::RadarPatch,
    viewport_px: Vec2,
) -> Result<(), String> {
    if patch.active {
        app.enter_radar();
        if let Some(ref center) = patch.center {
            let body_id = app.camera.focus_body;
            let idx = resolve_node_index(app, body_id, center)?;
            if let Some(b_idx) = app.scene.index_of(body_id)
                && let Some(&unit) = app.scene.bodies[b_idx].unit_positions.get(idx as usize)
            {
                let nearest = nearest_surface_node(
                    unit,
                    &app.scene.bodies[b_idx].spatial_grid,
                    app.scene.bodies[b_idx].node.node_count,
                );
                let (ni, nu) = nearest.unwrap_or((idx, unit));
                app.radar.recenter_body(
                    body_id,
                    app.scene.bodies[b_idx].node.radius_km,
                    Some(ni),
                    nu,
                );
            }
        }
        if let Some(steps) = patch.zoom_steps {
            app.radar.zoom_log(steps);
        }
    } else {
        app.exit_radar();
    }
    if patch.instant_settle {
        app.step_radar_with_viewport(1.0, viewport_px);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn build_sidecar(
    app: &mut ClientApp,
    session: &OffscreenSession,
    step: &ScenarioStep,
    pixels_per_point: f32,
    out: &OffscreenFrameOutput,
    pixel_stats: PixelStats,
    pick_probes: Vec<PickProbeResult>,
    assertions: Vec<AssertionOutcome>,
) -> StepSidecar {
    let focus_name = app
        .scene
        .index_of(app.camera.focus_body)
        .map_or_else(|| "UNKNOWN".into(), |i| app.scene.bodies[i].node.name.to_string());
    let DrawCounts {
        occluders,
        points,
        dashes,
        icons,
    } = out.draw_counts;
    StepSidecar {
        label: step.label.clone(),
        adapter_name: session.adapter_info().name.clone(),
        adapter_backend: session.adapter_info().backend.clone(),
        adapter_device_type: session.adapter_info().device_type.clone(),
        width: out.width,
        height: out.height,
        pixels_per_point,
        sim_time_sec: app.scene.clock().sim_time_sec,
        sim_state_hash: format!("0x{:016x}", app.scene.compute_state_hash()),
        focus_body: focus_name,
        camera_yaw_deg: app.camera.yaw_rad.to_degrees(),
        camera_pitch_deg: app.camera.pitch_rad.to_degrees(),
        camera_distance_km: app.camera.distance_km,
        lens: format!("{:?}", app.hud.lens),
        show_corridors: app.hud.overlays.show_logistics,
        show_chokepoints: app.hud.overlays.show_chokepoints,
        org_panel_open: app.hud.is_window_open(UiWindowKind::Org),
        selected: app.hud.selected.map(|s| format!("{s:?}")),
        hovered: app.hud.hovered.map(|h| format!("{h:?}")),
        radar_active: app.radar.active,
        radar_unwrap_t: app.radar.unwrap_t,
        radar_center_node: app.radar.center_node,
        occluders,
        points,
        dashes,
        icons,
        egui_shape_count: out.egui_shape_count,
        wgpu_errors: out.wgpu_errors.clone(),
        pixel_stats,
        pick_probes,
        assertions,
    }
}
