use glam::DVec3;
use sim_core::{OrganisationId, TelemetryLens};

use crate::lenses::{
    BodySolarFrame, DARK_LAND_RGB, DARK_OCEAN_RGB, POTENTIAL_AMBER_RGB, POTENTIAL_BALANCED_RGB,
    POTENTIAL_INACTIVE_RGB, POTENTIAL_RUST_RGB, apply_geo_overlay_dim,
    apply_terminator_overlay, next_lens, potential_ratio_color, sovereignty_pop_color,
};

#[test]
fn next_lens_cycles_all_three_base_modes() {
    let l0 = TelemetryLens::Geography;
    let l1 = next_lens(l0);
    let l2 = next_lens(l1);
    let l3 = next_lens(l2);
    assert_eq!(l1, TelemetryLens::Potential);
    assert_eq!(l2, TelemetryLens::DarkNeutral);
    assert_eq!(l3, TelemetryLens::Geography);
}

#[test]
fn sovereignty_pop_brightens_monotonically_with_population() {
    let org = OrganisationId(7);
    let c_zero = sovereignty_pop_color(Some(org), 0, false);
    let c_town = sovereignty_pop_color(Some(org), 50_000, false);
    let c_metro = sovereignty_pop_color(Some(org), 15_000_000, false);

    let lum = |rgb: [f32; 3]| 0.299 * rgb[0] + 0.587 * rgb[1] + 0.114 * rgb[2];
    assert!(lum(c_zero) < lum(c_town));
    assert!(lum(c_town) < lum(c_metro));
    assert!(lum(c_metro) > 0.80);

    let ocean = sovereignty_pop_color(None, 0, true);
    let land = sovereignty_pop_color(None, 0, false);
    for i in 0..3 {
        assert!((ocean[i] - DARK_OCEAN_RGB[i]).abs() < 1.0e-6);
        assert!((land[i] - DARK_LAND_RGB[i]).abs() < 1.0e-6);
    }
    assert!(lum(ocean) < lum(land));
}

#[test]
fn potential_ratio_palette_maps_surplus_balanced_and_deficit() {
    let inactive = potential_ratio_color(None);
    let surplus = potential_ratio_color(Some(0.45));
    let balanced = potential_ratio_color(Some(1.0));
    let deficit = potential_ratio_color(Some(1.65));
    let severe = potential_ratio_color(Some(3.0));

    let rgb_eq = |a: [f32; 3], b: [f32; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1.0e-6);
    assert!(rgb_eq(inactive, POTENTIAL_INACTIVE_RGB));
    assert!(rgb_eq(balanced, POTENTIAL_BALANCED_RGB));
    assert!(surplus[2] > surplus[0] + 0.25, "surplus should read cool blue/teal");
    assert!(rgb_eq(deficit, POTENTIAL_AMBER_RGB));
    assert!(rgb_eq(severe, POTENTIAL_RUST_RGB));
    assert!(severe[0] > severe[1] + 0.35, "severe deficit should read rust-red");
}

#[test]
fn terminator_overlay_composes_over_any_base_mode_and_geo_dim_reduces_luminance() {
    let solar = BodySolarFrame {
        sun_local_dir: DVec3::X,
        r_au: 1.0,
        eclipse_factor: 1.0,
        is_star: false,
    };
    let day = apply_terminator_overlay([0.8, 0.7, 0.6], DVec3::X, &solar, 1.0);
    let night = apply_terminator_overlay([0.8, 0.7, 0.6], -DVec3::X, &solar, 1.0);
    assert!(day[0] > night[0] * 2.5);
    assert!(day[1] > night[1] * 2.5);

    let geo = [0.6, 0.7, 0.5];
    let dimmed = apply_geo_overlay_dim(geo);
    assert!(dimmed[0] < geo[0] && dimmed[1] < geo[1] && dimmed[2] < geo[2]);
    assert!(dimmed[0] > geo[0] * 0.5);
}
