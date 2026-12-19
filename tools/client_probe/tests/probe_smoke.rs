use client_probe::image_checks::{compute_pixel_stats, diff_images, rgba_to_image};
use client_probe::input_bridge::expand_input_events;
use client_probe::scenario::{
    ProbeMouseButton, ProbeTextureFormat, RawInputEvent, ScenarioFile, ScenarioStep,
    StepAssertion, build_smoke_scenario,
};
use image::Rgba;

#[test]
fn smoke_scenario_validates_cleanly() {
    let sc = build_smoke_scenario(false, ProbeTextureFormat::Rgba8Unorm);
    assert!(sc.validate().is_ok(), "built-in smoke scenario must validate");
}

#[test]
fn scenario_validation_rejects_bad_diff_ref_and_duplicate_labels() {
    let mut sc = build_smoke_scenario(false, ProbeTextureFormat::Rgba8Unorm);
    sc.steps.push(ScenarioStep {
        label: "earth_bone_white".into(),
        width: None,
        height: None,
        pixels_per_point: None,
        advance_hours: 0,
        state: None,
        inputs: Vec::new(),
        capture: true,
        checks: Vec::new(),
    });
    assert!(sc.validate().is_err());

    let bad_ref = ScenarioFile {
        name: "bad_ref".into(),
        width: 320,
        height: 200,
        pixels_per_point: 1.0,
        software_adapter: true,
        format: ProbeTextureFormat::Rgba8Unorm,
        steps: vec![ScenarioStep {
            label: "a".into(),
            width: None,
            height: None,
            pixels_per_point: None,
            advance_hours: 0,
            state: None,
            inputs: Vec::new(),
            capture: true,
            checks: vec![StepAssertion::DiffFromStep {
                other_label: "missing".into(),
                min_changed_frac: 0.0,
                max_changed_frac: 1.0,
                threshold: 2,
            }],
        }],
    };
    assert!(bad_ref.validate().is_err());
}

#[test]
fn scenario_roundtrips_through_ron() {
    let sc = build_smoke_scenario(true, ProbeTextureFormat::Bgra8Unorm);
    let encoded = ron::to_string(&sc).expect("serialize scenario to RON");
    let decoded: ScenarioFile = ron::from_str(&encoded).expect("deserialize scenario from RON");
    assert_eq!(decoded, sc);
    assert!(decoded.validate().is_ok());
}

#[test]
fn input_bridge_scales_physical_pixels_to_logical_egui_points() {
    let events = vec![
        RawInputEvent::Drag {
            from_x: 300.0,
            from_y: 150.0,
            to_x: 450.0,
            to_y: 300.0,
            steps: 3,
            button: ProbeMouseButton::Left,
        },
        RawInputEvent::Key {
            code: "KeyN".into(),
            pressed: true,
        },
    ];
    let frames = expand_input_events(&events, 1.5).expect("expand events");
    // Drag expands to: initial move + press + 3 move steps + release = 6, plus 1 key frame = 7.
    assert_eq!(frames.len(), 7);
    match &frames[0].egui_events[0] {
        egui::Event::PointerMoved(pos) => {
            assert!((pos.x - 200.0).abs() < 1.0e-4);
            assert!((pos.y - 100.0).abs() < 1.0e-4);
        }
        other => panic!("expected PointerMoved, got {other:?}"),
    }
    assert!((frames[0].cursor_px.unwrap().x - 300.0).abs() < 1.0e-4);
    assert_eq!(frames[6].keys_pressed.len(), 1);
}

#[test]
fn image_stats_and_diff_detect_pixel_changes() {
    let a = rgba_to_image(4, 4, [11, 13, 16, 255].repeat(16)).expect("void image");
    let stats_a = compute_pixel_stats(&a);
    assert!((stats_a.non_void_frac - 0.0).abs() < 1.0e-9);
    assert!((stats_a.opaque_frac - 1.0).abs() < 1.0e-9);

    let mut b = a.clone();
    b.put_pixel(1, 2, Rgba([235, 230, 217, 255]));
    let stats_b = compute_pixel_stats(&b);
    assert!((stats_b.non_void_frac - 1.0 / 16.0).abs() < 1.0e-9);

    let diff = diff_images(&a, &b, 4).expect("diff equal images");
    assert!((diff.changed_frac - 1.0 / 16.0).abs() < 1.0e-9);
    assert!(diff.mae > 0.0);
    assert_eq!(diff.max_channel_delta, 224);
}

#[test]
fn headless_offscreen_render_produces_valid_png_and_zero_wgpu_errors() {
    let out_dir = std::env::temp_dir().join(format!(
        "synthetic_overview_probe_test_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&out_dir);

    let sc = ScenarioFile {
        name: "unit_e2e".into(),
        width: 320,
        height: 200,
        pixels_per_point: 1.0,
        software_adapter: false,
        format: ProbeTextureFormat::Rgba8Unorm,
        steps: vec![
            ScenarioStep {
                label: "prime_silent".into(),
                width: None,
                height: None,
                pixels_per_point: None,
                advance_hours: 1,
                state: None,
                inputs: Vec::new(),
                capture: false,
                checks: Vec::new(),
            },
            ScenarioStep {
                label: "earth_tiny".into(),
                width: None,
                height: None,
                pixels_per_point: None,
                advance_hours: 0,
                state: None,
                inputs: Vec::new(),
                capture: true,
                checks: vec![StepAssertion::NonBlank {
                    min_non_void_frac: 0.005,
                    max_non_void_frac: 0.99,
                }],
            },
        ],
    };

    let manifest = client_probe::runner::run_scenario(&sc, &out_dir, None)
        .expect("headless offscreen scenario should succeed");
    assert!(manifest.all_passed, "assertions failed: {:#?}", manifest.steps);
    assert!(manifest.steps[0].wgpu_errors.is_empty());
    assert!(!out_dir.join("prime_silent.png").exists());
    assert!(out_dir.join("prime_silent.json").exists());
    assert!(manifest.steps[1].wgpu_errors.is_empty());
    assert!(out_dir.join("earth_tiny.png").exists());
    assert!(out_dir.join("earth_tiny.json").exists());
    assert!(out_dir.join("manifest.json").exists());

    let _ = std::fs::remove_dir_all(&out_dir);
}
