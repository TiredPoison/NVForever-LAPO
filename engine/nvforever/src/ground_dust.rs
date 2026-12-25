//! The ground dust's shared density (#7083 slice 1): `ground_dust.wesl`, the noise, height
//! fall-off, phase, colour and near fade of the ground dust that the froxel grid's local pass
//! draws (medium_air_local.wesl imports it as `nvforever::ground_dust`; the mist shares the
//! fade). A later near pass is to evaluate the same dust with the complementary weight; the two
//! weights sum to 1 [design: docs/design/volumetric-medium.md "Ground dust: the shared
//! density"]. The grid's pass is the module's only user.
//!
//! This file registers the module and mirrors its two weights; the near fade's start is
//! medium_air_local.rs `HAZE_NEAR_FADE` (the uniform's `haze_ambient.w`). The mirror (its three
//! functions and the floor constant) has no caller outside the tests until the near pass, so the
//! dead code lint is off outside them for those items alone. `MediumAirPlugin`
//! (medium_air_grid.rs), which loads the local pass, adds [`GroundDustPlugin`].
//!
//! The Thick fog row's terms (`fog_*`, `haze_phase_wide`: three octaves of the phase, each
//! through the haze's own estimated depth toward the sun) are mirrored here too, for the tests
//! alone: the pass computes them on the GPU [design: docs/design/weather-wind.md "Thick fog"].

use bevy::asset::{load_internal_asset, uuid_handle};
use bevy::prelude::*;
use fnv_world::sky::smoothstep;

/// ground_dust.wesl, imported by medium_air_local.wesl as `nvforever::ground_dust`.
const SHADER: Handle<Shader> = uuid_handle!("3087be3c-7f0c-4416-b82d-73635c73f519");
/// The module's asset path, which gives its import path `nvforever::ground_dust`.
pub(crate) const SHADER_PATH: &str = "embedded://nvforever/ground_dust.wesl";

/// The dust is full this many times the near fade's start from the camera [design, #6130].
/// Must match `GROUND_DUST_NEAR_FADE_RATIO` in ground_dust.wesl.
pub(crate) const GROUND_DUST_NEAR_FADE_RATIO: f32 = 3.4;

/// The least fade start the grid's pass uses: it starts the fade at
/// `max(haze_ambient.w, 50.0)`, applied at the call site, not in the module
/// (medium_air_local.wesl:236, where the same floored start also gates the samples) [design].
/// A near pass must apply the same floor before calling the weights.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const GROUND_DUST_NEAR_START_MIN: f32 = 50.0;

/// The distance from the camera at which the grid's dust is full, for a fade starting at
/// `near_start`.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn near_fade_end(near_start: f32) -> f32 {
    near_start * GROUND_DUST_NEAR_FADE_RATIO
}

/// CPU mirror of ground_dust.wesl `ground_dust_grid_weight`: the froxel grid's share of the
/// dust and mist `dist` units from the camera, 0 up to `near_start`, 1 from [`near_fade_end`].
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn grid_weight(dist: f32, near_start: f32) -> f32 {
    smoothstep(near_start, near_fade_end(near_start), dist)
}

/// CPU mirror of ground_dust.wesl `ground_dust_near_weight`: the near pass's share, the grid's
/// complement, so the two sum to exactly 1 at every distance.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn near_weight(dist: f32, near_start: f32) -> f32 {
    1.0 - grid_weight(dist, near_start)
}

/// Thick fog (weather_options.rs `Choice::FogScatter`): each later octave's share of the one
/// before [design, by eye]. Must match `FOG_OCTAVE_GAIN` in ground_dust.wesl, as the four
/// constants below match theirs.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const FOG_OCTAVE_GAIN: f32 = 0.5;
/// Each later octave's optical depth as a share of the one before [design, by eye].
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const FOG_OCTAVE_EXTINCTION: f32 = 0.4;
/// Each later octave's lobe sharpness as a share of the one before [design, by eye].
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const FOG_OCTAVE_LOBE: f32 = 0.5;
/// The least sine of the sun's elevation the path to the sun is worked out with [design].
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const FOG_SUN_MIN_SINE: f32 = 0.1;
/// The most the ambient light gains in deep haze [design, by eye].
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const FOG_AMBIENT_LIFT: f32 = 0.35;

/// CPU mirror of ground_dust.wesl `haze_phase_wide`: the dust and mist's two-lobe phase with
/// both lobes' sharpness scaled by `lobe`.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn haze_phase_wide(cos_a: f32, lobe: f32) -> f32 {
    let g1 = 0.62 * lobe;
    let d1 = (1.0 + g1 * g1 - 2.0 * g1 * cos_a).max(0.05);
    let fwd = ((1.0 - g1 * g1) / (d1 * d1.sqrt())).min(5.5);
    let g2 = -0.15 * lobe;
    let d2 = (1.0 + g2 * g2 - 2.0 * g2 * cos_a).max(0.05);
    let back = (1.0 - g2 * g2) / (d2 * d2.sqrt());
    0.55 * fwd + 0.45 * back
}

/// CPU mirror of ground_dust.wesl `haze_phase`: the phase from before the Thick fog row, which
/// is octave 0 (a lobe scale of 1 leaves both sharpnesses as they are, bit for bit).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn haze_phase(cos_a: f32) -> f32 {
    haze_phase_wide(cos_a, 1.0)
}

/// CPU mirror of ground_dust.wesl `fog_wide_phases`: the phases of octaves 1 and 2.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn fog_wide_phases(cos_a: f32) -> Vec2 {
    Vec2::new(haze_phase_wide(cos_a, FOG_OCTAVE_LOBE), haze_phase_wide(cos_a, FOG_OCTAVE_LOBE * FOG_OCTAVE_LOBE))
}

/// CPU mirror of ground_dust.wesl `fog_sun_depth`: the haze's own optical depth from a sample
/// to the sun, estimated from the sample's two extinctions, their scale heights and the sine
/// of the sun's elevation.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn fog_sun_depth(dust_rho: f32, mist_rho: f32, dust_h_scale: f32, mist_h_scale: f32, sun_up: f32) -> f32 {
    (dust_rho * dust_h_scale + mist_rho * mist_h_scale) / sun_up.max(FOG_SUN_MIN_SINE)
}

/// CPU mirror of ground_dust.wesl `fog_sun_phase`: the three octaves, each dimmed by its own
/// share of `tau`, over the sum of their shares.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn fog_sun_phase(phase0: f32, wide: Vec2, tau: f32) -> f32 {
    let a = FOG_OCTAVE_GAIN;
    let b = FOG_OCTAVE_EXTINCTION;
    let sum = phase0 * (-tau).exp() + a * wide.x * (-tau * b).exp() + a * a * wide.y * (-tau * b * b).exp();
    sum / (1.0 + a + a * a)
}

/// CPU mirror of ground_dust.wesl `fog_ambient_lift`: the ambient light's gain in haze `tau`
/// deep, 1 to 1 + [`FOG_AMBIENT_LIFT`].
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn fog_ambient_lift(tau: f32) -> f32 {
    1.0 + FOG_AMBIENT_LIFT * (1.0 - (-tau).exp())
}

/// What the local pass multiplies the sun's and the ambient light by at a sample
/// (medium_air_local.wesl, the `fog_thick` branch): with the row off the phase from before it
/// and 1, on the octaves through `tau` and the lift.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn fog_terms(thick: bool, cos_a: f32, tau: f32) -> (f32, f32) {
    let phase_h = haze_phase(cos_a);
    if thick {
        (fog_sun_phase(phase_h, fog_wide_phases(cos_a), tau), fog_ambient_lift(tau))
    } else {
        (phase_h, 1.0)
    }
}

/// Registers ground_dust.wesl so the passes that import it find it.
pub struct GroundDustPlugin;

impl Plugin for GroundDustPlugin {
    fn build(&self, app: &mut App) {
        load_internal_asset!(app, SHADER, "ground_dust.wesl", |s, _| Shader::from_wesl(s, SHADER_PATH));
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::medium_air_local::HAZE_NEAR_FADE;

    pub(crate) const MODULE: &str = include_str!("ground_dust.wesl");

    /// The pass's floor, made-up fade starts above it (world units) and the grid's own, with
    /// the distances to try against each: 0, the start, the end, between them and far
    /// beyond.
    fn cases() -> Vec<(f32, Vec<f32>)> {
        [GROUND_DUST_NEAR_START_MIN, 75.0, 100.0, 333.0, 1_000.0, HAZE_NEAR_FADE]
            .into_iter()
            .map(|start| {
                assert!(start >= GROUND_DUST_NEAR_START_MIN, "{start}: below the pass's floor");
                let end = near_fade_end(start);
                let mut d = vec![0.0, 1.0, start * 0.5, start, start + 0.001, end - 0.001, end, end * 2.0, 1.0e6];
                d.extend((0..=200).map(|i| start + (end - start) * i as f32 / 200.0));
                (start, d)
            })
            .collect()
    }

    #[test]
    fn the_two_weights_sum_to_exactly_one() {
        for (start, distances) in cases() {
            for d in distances {
                let (g, n) = (grid_weight(d, start), near_weight(d, start));
                assert!((0.0..=1.0).contains(&g) && (0.0..=1.0).contains(&n), "start {start}, distance {d}: {g} {n}");
                assert_eq!(g + n, 1.0, "start {start}, distance {d}: {g} + {n}");
            }
        }
    }

    #[test]
    fn the_grid_weight_is_zero_to_the_start_and_one_from_the_end() {
        for (start, _) in cases() {
            let end = near_fade_end(start);
            for d in [0.0, start * 0.25, start * 0.999, start] {
                assert_eq!(grid_weight(d, start), 0.0, "start {start}, distance {d}");
                assert_eq!(near_weight(d, start), 1.0, "start {start}, distance {d}");
            }
            for d in [end, end * 1.001, end * 10.0, 1.0e7] {
                assert_eq!(grid_weight(d, start), 1.0, "start {start}, distance {d}");
                assert_eq!(near_weight(d, start), 0.0, "start {start}, distance {d}");
            }
            // Between them the grid's share only grows.
            let mut last = 0.0;
            for i in 1..100 {
                let w = grid_weight(start + (end - start) * i as f32 / 100.0, start);
                assert!(w > last && w < 1.0, "start {start}, step {i}: {w}");
                last = w;
            }
        }
    }

    /// Amount 0 gives no dust: at strength 0 (or below) the densities that feed the module's
    /// `ground_dust_density` are 0, whatever the wind, weather or sun, so the pass draws no
    /// haze. How the dust rises with the wind is medium_air_local.rs
    /// `ground_haze_responds_to_wind_rain_and_sun_elevation`.
    #[test]
    fn amount_zero_gives_no_dust() {
        use crate::medium_air_local::compute_ground_haze_densities as densities;
        for strength in [0.0, -0.4] {
            for (wind, rainy, class, sun) in [(0_u8, false, 1_u8, 30.0_f32), (90, false, 1, 8.0), (200, true, 4, -10.0)] {
                assert_eq!(densities(true, strength, wind, rainy, class, sun), (0.0, 0.0, 1.0), "strength {strength}, wind {wind}");
            }
        }
        // Against a strength above 0 at the same made-up inputs: dust.
        assert!(densities(true, 0.4, 90, false, 1, 8.0).0 > 0.0);
    }

    /// One line of the module's text, trimmed (CRLF and LF checkouts alike).
    fn module_has(line: &str) -> bool {
        MODULE.lines().any(|l| l.trim() == line)
    }

    #[test]
    fn the_module_and_the_mirror_agree() {
        assert!(module_has(&format!("const GROUND_DUST_NEAR_FADE_RATIO: f32 = {GROUND_DUST_NEAR_FADE_RATIO:.1};")));
        assert!(module_has("return smoothstep(near_start, near_start * GROUND_DUST_NEAR_FADE_RATIO, dist);"));
        assert!(module_has("return 1.0 - ground_dust_grid_weight(dist, near_start);"));
        // The weights' parameters in the mirror's order (distance, then the fade's start).
        assert!(module_has("fn ground_dust_grid_weight(dist: f32, near_start: f32) -> f32 {"));
        assert!(module_has("fn ground_dust_near_weight(dist: f32, near_start: f32) -> f32 {"));
        // The pass's floor on the fade start, applied at its call site.
        let floor = format!("let near_start = max(local_lights.haze_ambient.w, {GROUND_DUST_NEAR_START_MIN:.1});");
        assert!(include_str!("medium_air_local.wesl").lines().any(|l| l.trim() == floor), "{floor}");
        // The module is plain: no bindings, imports or conditions, so any pass may import it.
        for word in ["@group", "@binding", "import ", "@if"] {
            assert!(!MODULE.lines().any(|l| !l.trim_start().starts_with("//") && l.contains(word)), "{word}");
        }
    }

    /// The most a thin haze's sun phase may gain from the Thick fog row in any one direction
    /// (about 1.19 times, to the side of the sun), and the least it keeps (about 0.77 times,
    /// close about the sun).
    const FOG_THIN_MOST: f32 = 1.25;
    const FOG_THIN_LEAST: f32 = 0.7;

    /// Cosines of the angle to the sun to try: the whole range, both ends and a hair past
    /// them (a dot product of two unit vectors may round over 1).
    fn cosines() -> Vec<f32> {
        let mut c: Vec<f32> = (0..=400).map(|i| -1.0 + i as f32 / 200.0).collect();
        c.extend([-1.001, 1.001]);
        c
    }

    #[test]
    fn the_thick_fog_constants_and_formulas_match_the_module() {
        assert!(module_has(&format!("const FOG_OCTAVE_GAIN: f32 = {FOG_OCTAVE_GAIN:.1};")));
        assert!(module_has(&format!("const FOG_OCTAVE_EXTINCTION: f32 = {FOG_OCTAVE_EXTINCTION:.1};")));
        assert!(module_has(&format!("const FOG_OCTAVE_LOBE: f32 = {FOG_OCTAVE_LOBE:.1};")));
        assert!(module_has(&format!("const FOG_SUN_MIN_SINE: f32 = {FOG_SUN_MIN_SINE:.1};")));
        assert!(module_has(&format!("const FOG_AMBIENT_LIFT: f32 = {FOG_AMBIENT_LIFT:.2};")));
        // The phase from before the row, and the wide one beside it with the same numbers.
        for line in ["let g1 = 0.62;", "let g1 = 0.62 * lobe;", "let g2 = -0.15;", "let g2 = -0.15 * lobe;"] {
            assert!(module_has(line), "{line}");
        }
        for line in [
            "let d1 = max(1.0 + g1 * g1 - 2.0 * g1 * cos_a, 0.05);",
            "let fwd = min((1.0 - g1 * g1) / (d1 * sqrt(d1)), 5.5);",
            "let d2 = max(1.0 + g2 * g2 - 2.0 * g2 * cos_a, 0.05);",
            "let back = (1.0 - g2 * g2) / (d2 * sqrt(d2));",
            "return 0.55 * fwd + 0.45 * back;",
        ] {
            assert_eq!(MODULE.lines().filter(|l| l.trim() == line).count(), 2, "{line}");
        }
        for line in [
            "return vec2<f32>(haze_phase_wide(cos_a, FOG_OCTAVE_LOBE), haze_phase_wide(cos_a, FOG_OCTAVE_LOBE * FOG_OCTAVE_LOBE));",
            "return (dust_rho * dust_h_scale + mist_rho * mist_h_scale) / max(sun_up, FOG_SUN_MIN_SINE);",
            "let a = FOG_OCTAVE_GAIN;",
            "let b = FOG_OCTAVE_EXTINCTION;",
            "let sum = phase0 * exp(-tau) + a * wide.x * exp(-tau * b) + a * a * wide.y * exp(-tau * b * b);",
            "return sum / (1.0 + a + a * a);",
            "return 1.0 + FOG_AMBIENT_LIFT * (1.0 - exp(-tau));",
        ] {
            assert!(module_has(line), "{line}");
        }
        // The mirror's octave 0 is the old phase: spot values worked out by hand from the
        // module's numbers (toward the sun the forward lobe is at its cap of 5.5).
        assert!((haze_phase(1.0) - (0.55 * 5.5 + 0.45 * 0.9775 / 1.15_f32.powi(3))).abs() < 1e-4);
        assert!((haze_phase(0.0) - 0.6333).abs() < 2e-3, "{}", haze_phase(0.0));
        assert!((haze_phase(-1.0) - 0.7959).abs() < 2e-3, "{}", haze_phase(-1.0));
    }

    /// Row off: the sun's phase is the old one, bit for bit, and the ambient light is not
    /// touched, whatever the haze's depth.
    #[test]
    fn thick_fog_off_is_the_phase_from_before_the_row() {
        for cos_a in cosines() {
            for tau in [0.0, 0.01, 0.5, 4.0, 1.0e6] {
                let (sun, amb) = fog_terms(false, cos_a, tau);
                assert_eq!(sun.to_bits(), haze_phase(cos_a).to_bits(), "cos {cos_a}, tau {tau}");
                assert_eq!(amb.to_bits(), 1.0_f32.to_bits(), "cos {cos_a}, tau {tau}");
            }
        }
    }

    /// A haze too thin to shade itself is no brighter than before the row by more than
    /// FOG_THIN_MOST in any direction, keeps FOG_THIN_LEAST of its glow about the sun, scatters
    /// within 5 % of the same light over all directions, and its ambient light is unchanged.
    #[test]
    fn thick_fog_leaves_a_thin_haze_within_its_bound() {
        let (mut most, mut least) = (0.0_f32, f32::MAX);
        for cos_a in cosines() {
            let (sun, amb) = fog_terms(true, cos_a, 0.0);
            let ratio = sun / haze_phase(cos_a);
            assert!((FOG_THIN_LEAST..=FOG_THIN_MOST).contains(&ratio), "cos {cos_a}: {ratio}");
            assert_eq!(amb, 1.0, "cos {cos_a}");
            most = most.max(ratio);
            least = least.min(ratio);
        }
        // It does widen the glow: brighter to the side of the sun, dimmer about it.
        assert!(most > 1.05 && least < 0.9, "{least} {most}");
        assert!(fog_terms(true, 1.0, 0.0).0 < haze_phase(1.0) && fog_terms(true, 0.0, 0.0).0 > haze_phase(0.0));
        // Over the whole sphere (the mean over the cosine, midpoints).
        let n = 20_000;
        let (mut old, mut new) = (0.0_f64, 0.0_f64);
        for i in 0..n {
            let cos_a = -1.0 + (i as f32 + 0.5) * 2.0 / n as f32;
            old += f64::from(haze_phase(cos_a));
            new += f64::from(fog_terms(true, cos_a, 0.0).0);
        }
        let ratio = new / old;
        assert!((0.95..=1.05).contains(&ratio), "{ratio}");
    }

    /// Deeper haze toward the sun: octave 0 only dims, the whole phase only dims and never
    /// passes its thin value (so never FOG_THIN_MOST times the old phase), and the glow about
    /// the sun flattens against the light from the side.
    #[test]
    fn thick_fog_dims_and_flattens_with_depth() {
        let taus: Vec<f32> = (0..=160).map(|i| i as f32 * 0.05).collect();
        for cos_a in cosines() {
            let p0 = haze_phase(cos_a);
            let thin = fog_terms(true, cos_a, 0.0).0;
            let (mut last_direct, mut last_whole) = (f32::MAX, f32::MAX);
            for &tau in &taus {
                let direct = fog_sun_phase(p0, Vec2::ZERO, tau);
                let whole = fog_terms(true, cos_a, tau).0;
                assert!(direct < last_direct && whole < last_whole, "cos {cos_a}, tau {tau}: {direct} {whole}");
                assert!(whole <= thin && whole <= p0 * FOG_THIN_MOST, "cos {cos_a}, tau {tau}: {whole}");
                // The bounced octaves hold up what the direct light loses.
                assert!(whole >= direct, "cos {cos_a}, tau {tau}");
                (last_direct, last_whole) = (direct, whole);
            }
        }
        let mut last = f32::MAX;
        for &tau in &taus {
            let contrast = fog_terms(true, 1.0, tau).0 / fog_terms(true, 0.0, tau).0;
            assert!(contrast < last && contrast > 1.0, "tau {tau}: {contrast}");
            last = contrast;
        }
        // The ambient light only gains, to its cap.
        let mut last = 0.0;
        for &tau in &taus {
            let lift = fog_ambient_lift(tau);
            assert!(lift > last && (1.0..=1.0 + FOG_AMBIENT_LIFT).contains(&lift), "tau {tau}: {lift}");
            last = lift;
        }
    }

    /// The depth toward the sun: the sample's extinctions times their scale heights under a
    /// sun overhead, longer as it sinks, and no longer than ten scale heights' worth.
    #[test]
    fn the_depth_toward_the_sun_follows_the_density_and_the_suns_height() {
        let (dust, mist, dust_h, mist_h) = (6.0e-5_f32, 2.0e-4_f32, 140.0_f32, 170.0_f32);
        let overhead = fog_sun_depth(dust, mist, dust_h, mist_h, 1.0);
        assert!((overhead - (dust * dust_h + mist * mist_h)).abs() < 1e-9);
        assert_eq!(fog_sun_depth(0.0, 0.0, dust_h, mist_h, 0.3), 0.0);
        let mut last = overhead;
        for sun_up in [0.8, 0.5, 0.3, 0.2, 0.11] {
            let tau = fog_sun_depth(dust, mist, dust_h, mist_h, sun_up);
            assert!(tau > last, "sun {sun_up}: {tau}");
            last = tau;
        }
        let low = fog_sun_depth(dust, mist, dust_h, mist_h, FOG_SUN_MIN_SINE);
        assert!((low / overhead - 1.0 / FOG_SUN_MIN_SINE).abs() < 1e-3, "{low} {overhead}");
        for sun_up in [0.05, 0.0, -0.4, -1.0] {
            assert_eq!(fog_sun_depth(dust, mist, dust_h, mist_h, sun_up), low, "sun {sun_up}");
        }
        // More of either, deeper.
        assert!(fog_sun_depth(dust * 2.0, mist, dust_h, mist_h, 0.5) > fog_sun_depth(dust, mist, dust_h, mist_h, 0.5));
        assert!(fog_sun_depth(dust, mist * 2.0, dust_h, mist_h, 0.5) > fog_sun_depth(dust, mist, dust_h, mist_h, 0.5));
    }

    /// Every term is a finite number, not below 0, at any angle, any sun and any depth, the
    /// row on or off; the sun's term never passes FOG_THIN_MOST times the old phase and the
    /// ambient's never 1 + FOG_AMBIENT_LIFT.
    #[test]
    fn thick_fog_is_finite_and_bounded_everywhere() {
        let mut taus = vec![0.0, 1.0e-6, 0.3, 5.0, 1.0e3, 1.0e30, f32::INFINITY];
        for (dust, mist) in [(0.0, 0.0), (1.0e-5, 0.0), (0.0, 4.0e-4), (5.0e-3, 5.0e-3), (1.0, 1.0)] {
            for sun_up in [-1.0, 0.0, 0.1, 0.6, 1.0] {
                let tau = fog_sun_depth(dust, mist, 140.0, 170.0, sun_up);
                assert!(tau.is_finite() && tau >= 0.0, "{dust} {mist} {sun_up}: {tau}");
                taus.push(tau);
            }
        }
        for cos_a in cosines() {
            let p0 = haze_phase(cos_a);
            assert!(p0.is_finite() && p0 > 0.0, "cos {cos_a}: {p0}");
            let wide = fog_wide_phases(cos_a);
            assert!(wide.is_finite() && wide.min_element() > 0.0, "cos {cos_a}: {wide}");
            for &tau in &taus {
                for thick in [false, true] {
                    let (sun, amb) = fog_terms(thick, cos_a, tau);
                    assert!(sun.is_finite() && (0.0..=p0 * FOG_THIN_MOST).contains(&sun), "cos {cos_a}, tau {tau}, {thick}: {sun}");
                    assert!(amb.is_finite() && (1.0..=1.0 + FOG_AMBIENT_LIFT).contains(&amb), "cos {cos_a}, tau {tau}, {thick}: {amb}");
                }
            }
        }
    }

    /// The local pass composed as its pipeline composes it: both modules registered under their
    /// `embedded://` paths in Bevy's own shader cache, which resolves the WESL import
    /// `nvforever::ground_dust` (as sun_visibility.rs `receivers_compose_with_the_reader_as_the_pipeline_does`
    /// does for the grid), and Naga validates the result: the entry point, its six bindings and
    /// the module's functions reached through the import.
    #[test]
    fn the_local_pass_composes_with_the_module() {
        use bevy::asset::Assets;
        use bevy::shader::{ShaderCache, ShaderCacheSource};
        use wgpu::naga;
        struct Compiled(naga::Module);
        let mut cache: ShaderCache<Compiled, ()> = ShaderCache::new((), |_, source, _| {
            let ShaderCacheSource::Wgsl(wgsl) = source else { panic!("WESL must compose to WGSL") };
            let module = naga::front::wgsl::parse_str(&wgsl).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&wgsl)));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::default())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&wgsl)));
            Ok(Compiled(module))
        });
        let mut assets = Assets::<Shader>::default();
        let mut local = None;
        // The module under the plugin's own path; the pass under the one its pipeline loads.
        for (path, source) in [(SHADER_PATH, MODULE), ("embedded://nvforever/medium_air_local.wesl", include_str!("medium_air_local.wesl"))] {
            let shader = Shader::from_wesl(source.to_string(), path);
            let id = assets.add(shader.clone()).id();
            cache.set_shader(id, shader);
            if path != SHADER_PATH {
                local = Some(id);
            }
        }
        let compiled = cache.get(1, local.expect("the local pass registered"), &[]).unwrap_or_else(|e| panic!("the local pass: {e}"));
        let m = &compiled.0;
        assert!(m.entry_points.iter().any(|e| e.stage == naga::ShaderStage::Compute && e.name == "air_local"), "the entry point");
        for binding in 0..6 {
            assert!(m.global_variables.iter().any(|(_, g)| g.binding.as_ref().is_some_and(|b| b.group == 0 && b.binding == binding)), "binding {binding}");
        }
        // The dust's terms are reached through the import, not left out (compared without
        // underscores: the linker's names for imported items may escape them).
        let bare = |s: &str| s.replace('_', "");
        let named = |n: &str| m.functions.iter().any(|(_, f)| f.name.as_deref().is_some_and(|f| bare(f).contains(&bare(n))));
        for name in ["haze_phase", "haze_wisps", "ground_dust_density", "ground_dust_colour", "ground_dust_grid_weight", "fog_wide_phases", "fog_sun_depth", "fog_sun_phase", "fog_ambient_lift"] {
            assert!(named(name), "{name}");
        }
    }
}
