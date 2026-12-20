//! Assertion evaluation and compact `[PASS]/[FAIL]` table reporting for `client_probe`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use client_wgpu::ClientApp;
use client_wgpu::ui::UiWindowKind;
use glam::Vec2;
use image::RgbaImage;
use serde::{Deserialize, Serialize};
use sim_core::TelemetryLens;

use crate::image_checks::{PixelStats, diff_images, load_png, write_diff_heatmap};
use crate::pick_probe::{PickProbeResult, run_pick_probe};
use crate::scenario::StepAssertion;

/// Outcome of a single automated visual, GPU, state, or picking assertion.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssertionOutcome {
    pub name: String,
    pub passed: bool,
    pub observed: String,
    pub bound: String,
}

/// Optional baseline regression settings applied by `client_probe check`.
#[derive(Debug, Clone)]
pub struct BaselineConfig<'a> {
    pub baseline_dir: &'a Path,
    pub max_mae: f64,
    pub diff_dir: Option<&'a Path>,
}

/// Context passed into `evaluate_step_assertions`.
#[derive(Debug)]
pub struct EvalContext<'a> {
    pub label: &'a str,
    pub app: &'a ClientApp,
    pub viewport_px: Vec2,
    pub wgpu_errors: &'a [String],
    pub draw_points: usize,
    pub draw_dashes: usize,
    pub draw_icons: usize,
    pub pixel_stats: PixelStats,
    pub image: &'a RgbaImage,
    pub prior_images: &'a BTreeMap<String, RgbaImage>,
    pub baseline: Option<&'a BaselineConfig<'a>>,
}

/// Evaluates unconditional `wgpu` error gate, scripted assertions, and optional baseline diff.
pub fn evaluate_step_assertions(
    ctx: &EvalContext<'_>,
    assertions: &[StepAssertion],
) -> (Vec<AssertionOutcome>, Vec<PickProbeResult>) {
    let mut outcomes = vec![AssertionOutcome {
        name: "zero_wgpu_errors".into(),
        passed: ctx.wgpu_errors.is_empty(),
        observed: if ctx.wgpu_errors.is_empty() {
            "0 errors".into()
        } else {
            ctx.wgpu_errors.join(" | ")
        },
        bound: "0 validation/uncaptured errors".into(),
    }];
    let mut picks = Vec::new();

    for assertion in assertions {
        let outcome = evaluate_single_assertion(ctx, assertion, &mut picks);
        outcomes.push(outcome);
    }

    if let Some(base) = ctx.baseline {
        outcomes.push(eval_baseline_diff(ctx, base));
    }

    (outcomes, picks)
}

fn evaluate_single_assertion(
    ctx: &EvalContext<'_>,
    assertion: &StepAssertion,
    picks: &mut Vec<PickProbeResult>,
) -> AssertionOutcome {
    match assertion {
        StepAssertion::NonBlank {
            min_non_void_frac,
            max_non_void_frac,
        } => {
            let v = ctx.pixel_stats.non_void_frac;
            AssertionOutcome {
                name: "non_blank".into(),
                passed: v >= *min_non_void_frac && v <= *max_non_void_frac,
                observed: format!("{v:.4}"),
                bound: format!("[{min_non_void_frac:.4}, {max_non_void_frac:.4}]"),
            }
        }
        StepAssertion::MeanLuminance { min, max } => {
            let v = ctx.pixel_stats.mean_luma;
            AssertionOutcome {
                name: "mean_luminance".into(),
                passed: v >= *min && v <= *max,
                observed: format!("{v:.4}"),
                bound: format!("[{min:.4}, {max:.4}]"),
            }
        }
        StepAssertion::DiffFromStep {
            other_label,
            min_changed_frac,
            max_changed_frac,
            threshold,
        } => eval_diff_from_step(ctx, other_label, *min_changed_frac, *max_changed_frac, *threshold),
        StepAssertion::PickRoundTrip { kind, expect_hit } => {
            let res = run_pick_probe(ctx.app, kind, ctx.viewport_px);
            let passed = res.matched == *expect_hit;
            let outcome = AssertionOutcome {
                name: format!("pick_round_trip:{}", res.kind_label),
                passed,
                observed: format!("{} ({})", res.actual, res.mode),
                bound: format!("expect_hit={expect_hit} ({})", res.expected),
            };
            picks.push(res);
            outcome
        }
        StepAssertion::ExpectRadarActive(expected) => {
            let actual = ctx.app.radar.active;
            AssertionOutcome {
                name: "radar_active".into(),
                passed: actual == *expected,
                observed: actual.to_string(),
                bound: expected.to_string(),
            }
        }
        StepAssertion::ExpectLens(expected) => {
            let exp: TelemetryLens = (*expected).into();
            let actual = ctx.app.hud.lens;
            AssertionOutcome {
                name: "lens".into(),
                passed: actual == exp,
                observed: format!("{actual:?}"),
                bound: format!("{exp:?}"),
            }
        }
        StepAssertion::ExpectOrgPanelOpen(expected) => {
            let actual = ctx.app.hud.is_window_open(UiWindowKind::Org);
            AssertionOutcome {
                name: "org_panel_open".into(),
                passed: actual == *expected,
                observed: actual.to_string(),
                bound: expected.to_string(),
            }
        }
        StepAssertion::ExpectSelectedAny(expected) => {
            let actual = ctx.app.hud.selected.is_some();
            AssertionOutcome {
                name: "selected_any".into(),
                passed: actual == *expected,
                observed: format!("{:?}", ctx.app.hud.selected),
                bound: format!("is_some={expected}"),
            }
        }
        StepAssertion::ExpectMinPoints(min_pts) => AssertionOutcome {
            name: "min_points".into(),
            passed: ctx.draw_points >= *min_pts,
            observed: ctx.draw_points.to_string(),
            bound: format!(">= {min_pts}"),
        },
        StepAssertion::ExpectMinDashes(min_dashes) => AssertionOutcome {
            name: "min_dashes".into(),
            passed: ctx.draw_dashes >= *min_dashes,
            observed: ctx.draw_dashes.to_string(),
            bound: format!(">= {min_dashes}"),
        },
        StepAssertion::ExpectMinIcons(min_icons) => AssertionOutcome {
            name: "min_icons".into(),
            passed: ctx.draw_icons >= *min_icons,
            observed: ctx.draw_icons.to_string(),
            bound: format!(">= {min_icons}"),
        },
    }
}

fn eval_diff_from_step(
    ctx: &EvalContext<'_>,
    other_label: &str,
    min_changed_frac: f64,
    max_changed_frac: f64,
    threshold: u8,
) -> AssertionOutcome {
    let Some(other) = ctx.prior_images.get(other_label) else {
        return AssertionOutcome {
            name: format!("diff_from:{other_label}"),
            passed: false,
            observed: "prior step image missing".into(),
            bound: format!("[{min_changed_frac:.4}, {max_changed_frac:.4}]"),
        };
    };
    match diff_images(ctx.image, other, threshold) {
        Ok(d) => AssertionOutcome {
            name: format!("diff_from:{other_label}"),
            passed: d.changed_frac >= min_changed_frac && d.changed_frac <= max_changed_frac,
            observed: format!(
                "changed={:.5} mae={:.5} max={}",
                d.changed_frac, d.mae, d.max_channel_delta
            ),
            bound: format!("[{min_changed_frac:.4}, {max_changed_frac:.4}] @ thr>{threshold}"),
        },
        Err(err) => AssertionOutcome {
            name: format!("diff_from:{other_label}"),
            passed: false,
            observed: err,
            bound: "matching dimensions".into(),
        },
    }
}

fn eval_baseline_diff(ctx: &EvalContext<'_>, base: &BaselineConfig<'_>) -> AssertionOutcome {
    let base_path = base.baseline_dir.join(format!("{}.png", ctx.label));
    let base_img = match load_png(&base_path) {
        Ok(img) => img,
        Err(err) => {
            return AssertionOutcome {
                name: "baseline_mae".into(),
                passed: false,
                observed: err,
                bound: format!("<= {:.5}", base.max_mae),
            };
        }
    };
    match diff_images(ctx.image, &base_img, 2) {
        Ok(d) => {
            let passed = d.mae <= base.max_mae;
            if !passed
                && let Some(diff_dir) = base.diff_dir
            {
                let out_path = diff_dir.join(format!("{}_diff.png", ctx.label));
                let _ = write_diff_heatmap(ctx.image, &base_img, 6.0, &out_path);
            }
            AssertionOutcome {
                name: "baseline_mae".into(),
                passed,
                observed: format!("mae={:.5} rmse={:.5} max={}", d.mae, d.rmse, d.max_channel_delta),
                bound: format!("<= {:.5}", base.max_mae),
            }
        }
        Err(err) => AssertionOutcome {
            name: "baseline_mae".into(),
            passed: false,
            observed: err,
            bound: format!("<= {:.5}", base.max_mae),
        },
    }
}

/// Formats a compact console summary table matching `tools/sim_soak`.
pub fn format_summary_line(
    label: &str,
    outcomes: &[AssertionOutcome],
    stats: PixelStats,
    draw_points: usize,
) -> String {
    let mut out = String::new();
    let passed_count = outcomes.iter().filter(|o| o.passed).count();
    let tag = if passed_count == outcomes.len() {
        "PASS"
    } else {
        "FAIL"
    };
    let _ = writeln!(
        out,
        "  [{tag}] {label:24} ({passed_count}/{}) non_void={:.3} luma={:.3} pts={draw_points}",
        outcomes.len(),
        stats.non_void_frac,
        stats.mean_luma
    );
    for o in outcomes.iter().filter(|o| !o.passed) {
        let _ = writeln!(
            out,
            "         FAIL {:30} observed={} (bound: {})",
            o.name, o.observed, o.bound
        );
    }
    out
}
