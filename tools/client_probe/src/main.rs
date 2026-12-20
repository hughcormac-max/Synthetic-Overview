#![forbid(unsafe_code)]

//! Headless screenshot capture, raw input playback, picking probe, and image-diff CLI.

use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};
use client_probe::assertions::BaselineConfig;
use client_probe::image_checks::{diff_images, load_png, write_diff_heatmap};
use client_probe::overlays_scenario::build_overlays_scenario;
use client_probe::runner::run_scenario;
use client_probe::scenario::{
    ProbeTextureFormat, RadarPatch, ScenarioFile, ScenarioLens, ScenarioStep, StatePatch,
    StepAssertion, build_smoke_scenario,
};
use client_probe::scope_a_scenario::build_scope_a_scenario;

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliLens {
    Geography,
    Potential,
    DarkNeutral,
}

impl From<CliLens> for ScenarioLens {
    fn from(value: CliLens) -> Self {
        match value {
            CliLens::Geography => Self::Geography,
            CliLens::Potential => Self::Potential,
            CliLens::DarkNeutral => Self::DarkNeutral,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliFormat {
    Rgba8,
    Bgra8,
}

impl From<CliFormat> for ProbeTextureFormat {
    fn from(value: CliFormat) -> Self {
        match value {
            CliFormat::Rgba8 => Self::Rgba8Unorm,
            CliFormat::Bgra8 => Self::Bgra8Unorm,
        }
    }
}

#[derive(Debug, Parser)]
#[command(name = "client_probe", about = "Headless wgpu screenshot and validation CLI")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Run a declarative `.ron` scenario or quick single-shot capture.
    Capture {
        #[arg(long)]
        scenario: Option<PathBuf>,
        #[arg(long, default_value = "Earth")]
        body: String,
        #[arg(long, value_enum, default_value_t = CliLens::Geography)]
        lens: CliLens,
        #[arg(long)]
        yaw_deg: Option<f64>,
        #[arg(long)]
        pitch_deg: Option<f64>,
        #[arg(long)]
        distance_km: Option<f64>,
        #[arg(long)]
        corr: Option<bool>,
        #[arg(long)]
        choke: Option<bool>,
        #[arg(long, default_value_t = false)]
        org: bool,
        #[arg(long, default_value_t = false)]
        radar: bool,
        #[arg(long, default_value_t = 1440)]
        width: u32,
        #[arg(long, default_value_t = 900)]
        height: u32,
        #[arg(long, default_value_t = 1.0)]
        dpi: f32,
        #[arg(long, default_value_t = false)]
        software: bool,
        #[arg(long, value_enum, default_value_t = CliFormat::Rgba8)]
        format: CliFormat,
        #[arg(long, default_value_t = 0)]
        advance_hours: u32,
        #[arg(long, default_value = "target/captures/capture")]
        out_dir: PathBuf,
    },
    /// Execute a `.ron` scenario and enforce assertions + optional baseline MAE diff.
    Check {
        #[arg(long)]
        scenario: PathBuf,
        #[arg(long, default_value = "target/captures/check")]
        out_dir: PathBuf,
        #[arg(long)]
        baseline_dir: Option<PathBuf>,
        #[arg(long, default_value_t = 0.02)]
        max_mae: f64,
        #[arg(long)]
        diff_dir: Option<PathBuf>,
    },
    /// Run the built-in canonical multi-view smoke suite.
    Smoke {
        #[arg(long, default_value = "target/captures/smoke")]
        out_dir: PathBuf,
        #[arg(long, default_value_t = false)]
        software: bool,
        #[arg(long, value_enum, default_value_t = CliFormat::Rgba8)]
        format: CliFormat,
    },
    /// Run the built-in Scope A multi-window telemetry UI capture suite (1440x900 + 960x600).
    ScopeA {
        #[arg(long, default_value = "target/captures/scope_a")]
        out_dir: PathBuf,
        #[arg(long, default_value_t = false)]
        software: bool,
        #[arg(long, value_enum, default_value_t = CliFormat::Rgba8)]
        format: CliFormat,
    },
    /// Run the built-in vector/flow/distribution visual overlays capture suite.
    Overlays {
        #[arg(long, default_value = "target/captures/overlays")]
        out_dir: PathBuf,
        #[arg(long, default_value_t = false)]
        software: bool,
        #[arg(long, value_enum, default_value_t = CliFormat::Rgba8)]
        format: CliFormat,
    },
    /// Compare two PNG screenshots and optionally write an amplified diff heatmap.
    Diff {
        #[arg(long)]
        a: PathBuf,
        #[arg(long)]
        b: PathBuf,
        #[arg(long, default_value_t = 3)]
        threshold: u8,
        #[arg(long, default_value_t = 6.0)]
        gain: f32,
        #[arg(long)]
        diff_out: Option<PathBuf>,
        #[arg(long)]
        max_mae: Option<f64>,
    },
}

fn main() {
    let cli = Cli::parse();
    let res = dispatch(cli.command);
    if let Err(err) = res {
        eprintln!("client_probe error: {err}");
        std::process::exit(1);
    }
}

fn dispatch(command: Commands) -> Result<(), String> {
    match command {
        Commands::Capture {
            scenario,
            body,
            lens,
            yaw_deg,
            pitch_deg,
            distance_km,
            corr,
            choke,
            org,
            radar,
            width,
            height,
            dpi,
            software,
            format,
            advance_hours,
            out_dir,
        } => {
            let loaded = match scenario {
                Some(path) => ScenarioFile::load_ron(&path)?,
                None => build_quick_capture(
                    body,
                    lens.into(),
                    yaw_deg,
                    pitch_deg,
                    distance_km,
                    corr,
                    choke,
                    org,
                    radar,
                    width,
                    height,
                    dpi,
                    software,
                    format.into(),
                    advance_hours,
                ),
            };
            let manifest = run_scenario(&loaded, &out_dir, None)?;
            if !manifest.all_passed {
                std::process::exit(1);
            }
            Ok(())
        }
        Commands::Check {
            scenario,
            out_dir,
            baseline_dir,
            max_mae,
            diff_dir,
        } => {
            let sc = ScenarioFile::load_ron(&scenario)?;
            let base = baseline_dir.as_deref().map(|dir| BaselineConfig {
                baseline_dir: dir,
                max_mae,
                diff_dir: diff_dir.as_deref(),
            });
            let manifest = run_scenario(&sc, &out_dir, base.as_ref())?;
            if !manifest.all_passed {
                std::process::exit(1);
            }
            Ok(())
        }
        Commands::Smoke {
            out_dir,
            software,
            format,
        } => {
            let sc = build_smoke_scenario(software, format.into());
            run_suite_scenario("smoke", &sc, &out_dir)
        }
        Commands::ScopeA {
            out_dir,
            software,
            format,
        } => {
            let sc = build_scope_a_scenario(software, format.into());
            run_suite_scenario("scope-a", &sc, &out_dir)
        }
        Commands::Overlays {
            out_dir,
            software,
            format,
        } => {
            let sc = build_overlays_scenario(software, format.into());
            run_suite_scenario("overlays", &sc, &out_dir)
        }
        Commands::Diff {
            a,
            b,
            threshold,
            gain,
            diff_out,
            max_mae,
        } => run_diff(&a, &b, threshold, gain, diff_out.as_deref(), max_mae),
    }
}

fn run_suite_scenario(
    suite_label: &str,
    sc: &ScenarioFile,
    out_dir: &std::path::Path,
) -> Result<(), String> {
    let m = run_scenario(sc, out_dir, None)?;
    println!(
        "client_probe {suite_label} complete: {}/{} steps passed in {:.1} ms",
        m.steps
            .iter()
            .filter(|s| s.assertions.iter().all(|a| a.passed))
            .count(),
        m.steps_executed,
        m.elapsed_ms,
    );
    if !m.all_passed {
        std::process::exit(1);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
fn build_quick_capture(
    body: String,
    lens: ScenarioLens,
    yaw_deg: Option<f64>,
    pitch_deg: Option<f64>,
    distance_km: Option<f64>,
    corr: Option<bool>,
    choke: Option<bool>,
    org: bool,
    radar: bool,
    width: u32,
    height: u32,
    dpi: f32,
    software: bool,
    format: ProbeTextureFormat,
    advance_hours: u32,
) -> ScenarioFile {
    ScenarioFile {
        name: "quick_capture".into(),
        width,
        height,
        pixels_per_point: dpi,
        software_adapter: software,
        format,
        steps: vec![ScenarioStep {
            label: "shot".into(),
            width: None,
            height: None,
            pixels_per_point: None,
            advance_hours,
            state: Some(StatePatch {
                focus_body: Some(body),
                face_node: None,
                yaw_deg,
                pitch_deg,
                distance_km,
                lens: Some(lens),
                show_corridors: corr,
                show_chokepoints: choke,
                body_list_open: None,
                org_panel_open: Some(org),
                selected_org_id: None,
                selected_node: None,
                clear_selection: false,
                radar: radar.then_some(RadarPatch {
                    active: true,
                    center: None,
                    instant_settle: true,
                    zoom_steps: None,
                }),
                ..Default::default()
            }),
            inputs: Vec::new(),
            capture: true,
            checks: vec![StepAssertion::NonBlank {
                min_non_void_frac: 0.001,
                max_non_void_frac: 1.0,
            }],
        }],
    }
}

fn run_diff(
    a: &std::path::Path,
    b: &std::path::Path,
    threshold: u8,
    gain: f32,
    diff_out: Option<&std::path::Path>,
    max_mae: Option<f64>,
) -> Result<(), String> {
    let img_a = load_png(a)?;
    let img_b = load_png(b)?;
    let diff = diff_images(&img_a, &img_b, threshold)?;
    println!(
        "diff {}x{} | mae={:.6} | rmse={:.6} | max_delta={} | changed_frac={:.5} (thr>{})",
        diff.width, diff.height, diff.mae, diff.rmse, diff.max_channel_delta, diff.changed_frac, diff.threshold_u8
    );
    if let Some(out) = diff_out {
        write_diff_heatmap(&img_a, &img_b, gain, out)?;
        println!("wrote heatmap: {}", out.display());
    }
    if let Some(limit) = max_mae
        && diff.mae > limit
    {
        return Err(format!("diff mae {:.6} exceeded limit {:.6}", diff.mae, limit));
    }
    Ok(())
}
