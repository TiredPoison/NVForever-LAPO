//! A lightning flash lit inside the cloud it strikes from (Advanced weather): a soft glow about
//! one place in the clouds instead of the same added light everywhere. An engineering choice of
//! NVForever's own for the enhanced look, not a fact about the original game [design].
//!
//! - **The flashes are the weather's own** (weather_fx.rs): when, how bright, in what colour and
//!   the thunder after them stay as they are. Nothing here draws from the lightning's random
//!   numbers: the place comes from a hash of the flash's count and the weather ([`strike_place`]),
//!   chosen when a flash begins and held through its return stroke.
//! - **The place**: [`STRIKE_REACH`] from the camera, in a direction of the hash's, at
//!   [`STRIKE_ABOVE_BASE`] over the base of the clouds drawn (the rain's, rain_haze.rs
//!   `RainField::base`; else the cover's plane; else [`crate::cloud_shadows::PLANE_ABOVE_GROUND`]
//!   over the camera).
//! - **Volumetric clouds** (either lighting): the glow is added to the far image as it is
//!   published, after its history is written (medium_resolve.wesl through
//!   cloud_flash.wesl `nvf_cloud_flash_glow`), so a flash leaves no trace in the history. It
//!   is brightest where the view ray passes nearest the place, weighted by how much cloud the ray
//!   met; clear sky gets none of it. The archetype march then adds no flash of its own
//!   ([`lit_after_history`], cloud_archetype_march.wesl `lab9.w`), except in the far image's
//!   reference mode (`NVF_PLAY_DEBUG_MEDIUM=reference`), which has no resolve: there the march
//!   keeps its flash ([`leaves_flash_to_resolve`]).
//! - **Dome layers** (no volumetric clouds): the layers' flash glow is shaped by a lobe about the
//!   place's direction ([`dome_code`], cloud_flash.wesl `nvf_cloud_flash_dome`), between
//!   [`DOME_FLOOR`] and [`DOME_PEAK`] times the flat glow.
//! - **Over a bolt** (phase 4, bolt.rs): when the flash is drawn as a cloud-to-ground bolt, the
//!   glow's place is [`ABOVE_BOLT`] over the bolt's top ([`flash_place`]), so the cloud lights
//!   about the channel's root; a cloud-to-cloud flash (no bolt) keeps the hashed place. Only the
//!   place moves: when, how bright and for how long stay the flash's own, and the glow is still
//!   added after the history [design; after Weick and Zhou, "Simulating Tropical Weather in Far
//!   Cry 6", GDC 2022, slide 122 / guide section 46: the flash lit in the upsample, not in the
//!   history-producing march; no code or numbers taken].
//! - **The "Lightning inside clouds" row** (weather_options.rs `Choice::CloudLightning`, read once
//!   a frame into [`CloudFlash::shaped`]): the glow tells apart where the cloud lies against the
//!   flash, from the far image's own distance and alpha, still after the history and with no
//!   march ([`shaped_gain`], cloud_flash.wesl `nvf_cloud_flash_shaped`): a cloud before the flash
//!   is backlit (bright thin rims, dim thick cores), one about it glows from inside, one beyond
//!   it shows a lit face. The dome layers pass the flash through their thin parts
//!   ([`dome_gain_shaped`]), and the archetype clouds' own flash place (the clouds in
//!   reflections, cloud_ibl.wesl) is this one ([`CloudFlash::shared_place`]). Row off: the codes
//!   ([`SHAPED`], [`DOME_SHAPED`]) are not sent and each of the three draws as before the row
//!   [design; after Bauer, "Creating the Atmospheric World of Red Dead Redemption 2", SIGGRAPH
//!   2019, slides 38-41 as our notes index them (lightning as a few lights with a distance
//!   falloff and a simplified exponential extinction; the slides' details are unverified here):
//!   inspiration only, no code or numbers taken].
//! - **Off** with Advanced weather off, indoors and between flashes: [`CloudFlash::on`] is false
//!   and every consumer draws as it did before.
//!
//! Units: Bevy (x, y up, z); 70 units a metre.

use crate::fly::FlyCam;
use crate::sky::SkyState;
use bevy::asset::{load_internal_asset, uuid_handle};
use bevy::prelude::*;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::RenderApp;
use bevy::shader::Shader;
use std::sync::atomic::{AtomicBool, Ordering};

/// The glow's radius about its place, game units [design: a thunderhead's lit core some
/// hundreds of metres across].
pub const STRIKE_RADIUS: f32 = 34_000.0;
/// How far from the camera a flash is placed, game units [design: mostly beyond the rain about
/// the camera, inside the view's clouds].
pub const STRIKE_REACH: (f32, f32) = (18_000.0, 72_000.0);
/// How far above the cloud base, game units [design: within the lower half of a storm cloud].
pub const STRIKE_ABOVE_BASE: (f32, f32) = (6_000.0, 24_000.0);
/// Below this the flash's light counts as none (the archetype march's own threshold).
pub const FLASH_EPSILON: f32 = 1e-4;
/// How far above a bolt's top (its root at the cloud base) the glow is placed, game units
/// [design: the lower edge of [`STRIKE_ABOVE_BASE`], inside the cloud the channel leaves].
pub const ABOVE_BOLT: f32 = STRIKE_ABOVE_BASE.0;
/// The glow at the place's core and everywhere in a lit cloud, times the flash light
/// (cloud_flash.wesl, compared by a test) [design: by eye against the flat glow the dome had].
pub const CORE_GAIN: f32 = 1.6;
pub const RIM_GAIN: f32 = 0.12;
/// The dome layers' lobe: the flat glow times this much at its least and at the place, and
/// how wide the lobe is (1 - cos of the angle where it has fallen by 1/e) [design].
pub const DOME_FLOOR: f32 = 0.35;
pub const DOME_PEAK: f32 = 2.0;
pub const DOME_SPREAD: f32 = 0.12;
/// The sky's `preset.w` while a flash is on: the place's direction z plus this; 0 off.
pub const DOME_ON: f32 = 4.0;

// The "Lightning inside clouds" row (weather_options.rs `Choice::CloudLightning`): the glow told
// apart by where the cloud lies against the flash ([`shaped_gain`]). Every number here is ours,
// by eye, and compared with cloud_flash.wesl by a test [design].
/// The resolve's `flash.w` with the row on (1 without it: the glow as it was before the row).
pub const SHAPED: f32 = 2.0;
/// A backlit cloud: the light its thin parts pass on at their brightest ([`silver`] 1), and
/// what a thick core still lets through, times the flash light.
pub const BACK_RIM: f32 = 1.4;
pub const BACK_CORE: f32 = 0.18;
/// The lit face of a cloud beyond the flash, times the flash light (the weaker back-scatter).
pub const FRONT_GAIN: f32 = 0.55;
/// How much the depth between the cloud and the flash along the ray counts in the falloff,
/// against the ray's miss distance (1).
pub const DEPTH_FADE: f32 = 0.4;
/// Within about this many radii of the flash a cloud counts as lit from inside.
pub const INSIDE_SOFT: f32 = 0.75;
/// The sky's `preset.w` offset with the row on ([`DOME_ON`] without it).
pub const DOME_SHAPED: f32 = 8.0;
/// The dome layers' lobe with the row on: times this where the layer is thin, and where opaque.
pub const DOME_THIN: f32 = 1.5;
pub const DOME_THICK: f32 = 0.45;

/// Whether medium_resolve.wesl adds the glow after the history (the resolve uniform carries
/// [`CloudFlash::resolve`]). While it does not, the archetype march keeps its own flash
/// ([`lit_after_history`]); a test holds this and the shader together.
pub const RESOLVE_WIRED: bool = true;

/// Set when the plugin is built: no flash moves out of the march without it.
static READY: AtomicBool = AtomicBool::new(false);

/// Whether the archetype march leaves the flash to the resolve (cloud_archetypes.rs `lab9.w`):
/// with Advanced weather, the plugin and the resolve wired, in the far image's mode that runs the
/// resolve, and not for the lab's forced flash (`lab_forced`), which stays the march's own
/// ([`leaves_flash_to_resolve`]).
pub fn lit_after_history(lab_forced: bool) -> bool {
    leaves_flash_to_resolve(lab_forced, crate::medium::medium_mode(), crate::wind_field::advanced(), READY.load(Ordering::Relaxed))
}

/// [`lit_after_history`] for the given far-image mode (medium.rs `MediumMode`), Advanced
/// weather (`advanced`) and plugin (`ready`): only the default mode resolves the far image
/// through medium_resolve.wesl, where the glow is added; the reference mode
/// (`NVF_PLAY_DEBUG_MEDIUM=reference`) draws the march straight into the far image with no
/// resolve, so there the march keeps its own flash.
pub fn leaves_flash_to_resolve(lab_forced: bool, mode: crate::medium::MediumMode, advanced: bool, ready: bool) -> bool {
    RESOLVE_WIRED && !lab_forced && advanced && ready && mode == crate::medium::MediumMode::Default
}

/// The flash in the clouds this frame. Kept by [`follow_flash`]; the default is no flash.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq)]
pub struct CloudFlash {
    /// The flash's light (linear), as `SkyState::flash` has it; zero when off.
    pub light: Vec3,
    /// Where it lights the clouds from (Bevy world).
    pub place: Vec3,
    /// The "Lightning inside clouds" row (weather_options.rs `Choice::CloudLightning`), as
    /// [`follow_flash`] read it: the glow backlights the clouds before the flash, lights those
    /// about it from inside and the faces of those beyond ([`shaped_gain`]). False: the glow as
    /// it was before the row.
    pub shaped: bool,
}

impl CloudFlash {
    /// Whether a flash lights the clouds now.
    pub fn on(&self) -> bool {
        self.light.is_finite() && self.light.max_element() > FLASH_EPSILON && self.place.is_finite()
    }

    /// The resolve's two vectors (medium_resolve.wesl `flash`, `flash_at`) for a camera at
    /// `origin`: the light with w 1 while on ([`SHAPED`] with the row), and the place from the
    /// camera with w the inverse of [`STRIKE_RADIUS`]; zeros while off. Read by medium.rs once
    /// the resolve is wired ([`RESOLVE_WIRED`]).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn resolve(&self, origin: Vec3) -> (Vec4, Vec4) {
        if !self.on() || !origin.is_finite() {
            return (Vec4::ZERO, Vec4::ZERO);
        }
        (self.light.extend(if self.shaped { SHAPED } else { 1.0 }), (self.place - origin).extend(1.0 / STRIKE_RADIUS))
    }

    /// The one place of the flash for the clouds' own lighting (cloud_archetypes.rs
    /// `flash_pos`: the clouds in reflections, cloud_ibl.wesl), so it and the glow drawn agree:
    /// with the row on and a flash lit, and not for the lab's forced flash (`lab_forced`), which
    /// keeps its place before the camera. `None`: the archetype's own place, as before the row.
    pub fn shared_place(&self, lab_forced: bool) -> Option<Vec3> {
        (self.shaped && !lab_forced && self.on()).then_some(self.place)
    }
}

impl ExtractResource<RenderApp> for CloudFlash {
    type Source = CloudFlash;

    fn extract_resource(source: &Self::Source) -> Self {
        *source
    }
}

/// The sky's `preset.zw` for a camera at `cam` (cloud_flash.wesl `nvf_cloud_flash_dome`): the
/// place's direction's x, and its z plus [`DOME_ON`] ([`DOME_SHAPED`] with the row,
/// [`CloudFlash::shaped`]); (0, 0) while off or when the place is below the camera's horizon
/// (the layers are above it).
pub fn dome_code(flash: Option<&CloudFlash>, cam: Vec3) -> (f32, f32) {
    let Some(f) = flash.filter(|f| f.on()) else { return (0.0, 0.0) };
    match (f.place - cam).try_normalize() {
        Some(d) if d.y > 0.0 => (d.x, d.z + if f.shaped { DOME_SHAPED } else { DOME_ON }),
        _ => (0.0, 0.0),
    }
}

/// The dome layers' lobe for a view direction `dir` (unit) and the place's direction `to`
/// (unit, above the horizon): between [`DOME_FLOOR`] and [`DOME_PEAK`] (cloud_flash.wesl
/// `nvf_cloud_flash_dome`, the same arithmetic).
#[cfg_attr(not(test), allow(dead_code))]
pub fn dome_gain(dir: Vec3, to: Vec3) -> f32 {
    let c = dir.dot(to).clamp(-1.0, 1.0);
    DOME_FLOOR + (DOME_PEAK - DOME_FLOOR) * ((c - 1.0) / DOME_SPREAD).exp()
}

/// The dome layers' lobe with the row on, for a layer of alpha `alpha` (cloud_flash.wesl
/// `nvf_cloud_flash_dome`'s shaped branch, the same arithmetic): [`dome_gain`]'s floor, and its
/// lobe times [`DOME_THIN`] where the layer is thin down to [`DOME_THICK`] where it is opaque.
/// The blend weighs the glow by the alpha once more, so clear sky still gets none.
#[cfg_attr(not(test), allow(dead_code))]
pub fn dome_gain_shaped(dir: Vec3, to: Vec3, alpha: f32) -> f32 {
    let c = dir.dot(to).clamp(-1.0, 1.0);
    let lobe = (DOME_PEAK - DOME_FLOOR) * ((c - 1.0) / DOME_SPREAD).exp();
    let thin = 1.0 - alpha.clamp(0.0, 1.0);
    DOME_FLOOR + lobe * (DOME_THICK + (DOME_THIN - DOME_THICK) * thin * thin)
}

/// What a cloud of alpha `a` (0..1) passes on of a light behind it (cloud_flash.wesl
/// `nvf_cloud_flash_silver`, the same arithmetic): 0 in clear sky and through an opaque cloud,
/// 1 at a third [design].
#[cfg_attr(not(test), allow(dead_code))]
pub fn silver(a: f32) -> f32 {
    6.75 * a * (1.0 - a) * (1.0 - a)
}

/// The row's glow, as a factor on the flash's light, for a cloud of alpha `a` (0..1) met `d`
/// along the view ray `dir` (unit), the flash at `at.xyz` from the camera and `at.w` the
/// inverse of its radius (cloud_flash.wesl `nvf_cloud_flash_shaped`, the same arithmetic and
/// the account of it): backlit before the flash, lit from inside about it, a lit face beyond
/// it, each falling off with the ray's miss distance and the depth between. At most
/// [`CORE_GAIN`] + [`RIM_GAIN`]; with `d` at the ray's nearest point to the flash it is the
/// glow without the row.
#[cfg_attr(not(test), allow(dead_code))]
pub fn shaped_gain(a: f32, dir: Vec3, d: f32, at: Vec4) -> f32 {
    let to = at.truncate();
    let along = to.dot(dir).max(0.0);
    let n = (dir * along - to).length() * at.w;
    let s = (along - d) * at.w;
    let mu = s / (n * n + s * s + INSIDE_SOFT * INSIDE_SOFT).sqrt();
    let back = mu.max(0.0) * mu.max(0.0);
    let front = (-mu).max(0.0) * (-mu).max(0.0);
    let inside = 1.0 - back - front;
    let fall = (-(n + DEPTH_FADE * s.abs())).exp();
    let body = a * (0.4 + 0.6 * a);
    let lit = back * (BACK_RIM * silver(a) + BACK_CORE * a) + inside * CORE_GAIN * body + front * FRONT_GAIN * a;
    lit * fall + RIM_GAIN * body
}

/// The glow a flash adds to a pixel of the far image (cloud_flash.wesl `nvf_cloud_flash_glow`,
/// the same arithmetic): `alpha` the cloud the ray met (1 - transmittance), `dir` the view ray
/// (unit), `dist` the cloud's distance along it (0 or less: unknown), `light` and `at` as
/// [`CloudFlash::resolve`] gives them (`light.w` [`SHAPED`]: the row's glow, [`shaped_gain`];
/// 1: the glow as before the row, which does not read `dist`).
#[cfg_attr(not(test), allow(dead_code))]
pub fn glow(alpha: f32, dir: Vec3, dist: f32, light: Vec4, at: Vec4) -> Vec3 {
    let a = alpha.clamp(0.0, 1.0);
    if light.w < 0.5 || a <= 0.0 {
        return Vec3::ZERO;
    }
    let to = at.truncate();
    let along = to.dot(dir).max(0.0);
    if light.w > SHAPED - 0.5 {
        let d = if dist > 0.0 { dist } else { along };
        return light.truncate() * shaped_gain(a, dir, d, at);
    }
    let near = (dir * along - to).length();
    let body = a * (0.4 + 0.6 * a);
    light.truncate() * body * (CORE_GAIN * (-near * at.w).exp() + RIM_GAIN)
}

/// A 64-bit mix (SplitMix64's finaliser) of `x`, for a hash with no state (bolt.rs shares it).
pub(crate) fn mix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// Three numbers in 0..1 from the flash's count and the weather's form id, with no state.
fn strike_draws(count: u32, weather: u32) -> [f32; 3] {
    let h = mix64(u64::from(count) | (u64::from(weather) << 32));
    let unit = |k: u32| ((h >> (k * 21)) & 0x1f_ffff) as f32 / 0x1f_ffff as f32;
    [unit(0), unit(1), unit(2)]
}

/// Where flash number `count` of weather `weather` lights the clouds, for a camera at `cam` and
/// a cloud base at `base` (Bevy y): the same for the same inputs, and nothing drawn from the
/// lightning's random numbers.
pub fn strike_place(count: u32, weather: u32, cam: Vec3, base: f32) -> Vec3 {
    let [turn, reach, up] = strike_draws(count, weather);
    let angle = turn * std::f32::consts::TAU;
    let d = STRIKE_REACH.0 + (STRIKE_REACH.1 - STRIKE_REACH.0) * reach;
    let y = base + STRIKE_ABOVE_BASE.0 + (STRIKE_ABOVE_BASE.1 - STRIKE_ABOVE_BASE.0) * up;
    Vec3::new(cam.x + angle.cos() * d, y, cam.z + angle.sin() * d)
}

/// Where flash number `count` lights the clouds: [`ABOVE_BOLT`] over the bolt's top while
/// bolt.rs draws one for this flash (`bolt_top`), else [`strike_place`].
pub fn flash_place(count: u32, weather: u32, cam: Vec3, base: f32, bolt_top: Option<Vec3>) -> Vec3 {
    match bolt_top.filter(|t| t.is_finite()) {
        Some(top) => top + Vec3::Y * ABOVE_BOLT,
        None => strike_place(count, weather, cam, base),
    }
}

/// The cloud base a flash stands on: the rain's (while it rains), the cover's plane, else
/// [`crate::cloud_shadows::PLANE_ABOVE_GROUND`] over the camera (bolt.rs stands its bolts on it).
pub(crate) fn strike_base(rain: Option<&crate::rain_haze::RainField>, cover: Option<f32>, cam: Vec3) -> f32 {
    rain.filter(|r| r.intensity > 0.0 && r.base.is_finite())
        .map(|r| r.base)
        .or(cover.filter(|b| b.is_finite()))
        .unwrap_or(cam.y + crate::cloud_shadows::PLANE_ABOVE_GROUND)
}

/// What [`follow_flash`] keeps: the flash count its place was chosen for, and the place.
#[derive(Default)]
pub(crate) struct Held {
    count: Option<u32>,
    /// The bolt's top the place was chosen with (bolt.rs), if any.
    bolt: Option<Vec3>,
    place: Vec3,
}

/// Each frame, after the weather's lightning and bolt.rs: the flash's light and, when a new flash
/// began (`WeatherFx::flashes` moved on) or its bolt appeared, a new place ([`flash_place`]); held
/// through the flash's return stroke.
#[allow(clippy::type_complexity)]
pub(crate) fn follow_flash(
    (sky, fx, bolt): (Option<Res<SkyState>>, Option<Res<crate::weather_fx::WeatherFx>>, Option<Res<crate::bolt::Bolt>>),
    (rain, cover): (Option<Res<crate::rain_haze::RainField>>, Option<Res<crate::cloud_shadows::CloudCoverPublished>>),
    cam: Query<&GlobalTransform, With<FlyCam>>,
    mut flash: ResMut<CloudFlash>,
    mut held: Local<Held>,
) {
    let light = sky.as_deref().filter(|s| s.interior.is_none()).map_or(Vec3::ZERO, |s| Vec3::from_array(s.flash));
    let (Some(sky), Ok(cam)) = (sky, cam.single()) else {
        flash.set_if_neq(CloudFlash::default());
        return;
    };
    if !crate::wind_field::advanced() || !(CloudFlash { light, ..default() }).on() {
        flash.set_if_neq(CloudFlash::default());
        return;
    }
    // The row, read once a frame here: every consumer takes it from the resource.
    let shaped = crate::weather_options::on(crate::weather_options::Choice::CloudLightning);
    let cam = cam.translation();
    let count = fx.as_deref().map_or(0, |f| f.flashes);
    let top = bolt.as_deref().and_then(|b| b.top_for(count));
    // A bolt that ends while the flash still lights (bolt.rs `MAX_LIFE`) leaves the glow where it is.
    if held.count != Some(count) || (top.is_some() && held.bolt != top) {
        let base = strike_base(rain.as_deref(), cover.as_deref().and_then(|c| c.0.as_ref()).map(|c| c.plane_height), cam);
        held.place = flash_place(count, sky.weather.form_id, cam, base, top);
        held.count = Some(count);
        held.bolt = top;
    }
    flash.set_if_neq(CloudFlash { light, place: held.place, shaped });
}

const SHADER: Handle<Shader> = uuid_handle!("3b6f0c2e-9a71-4d58-8e14-c2a75d90f6b3");

pub struct CloudFlashPlugin;

impl Plugin for CloudFlashPlugin {
    fn build(&self, app: &mut App) {
        load_internal_asset!(app, SHADER, "cloud_flash.wesl", |s, _| Shader::from_wesl(s, "embedded://nvforever/cloud_flash.wesl"));
        READY.store(true, Ordering::Relaxed);
        app.init_resource::<CloudFlash>()
            .add_plugins(ExtractResourcePlugin::<CloudFlash>::default())
            .add_systems(Update, follow_flash.after(crate::weather_fx::weather_fx).before(crate::sky::update_sky));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shader's constants as the CPU side has them, and its functions by name.
    #[test]
    fn the_shader_has_the_constants_and_the_functions() {
        let wesl = include_str!("cloud_flash.wesl").replace("\r\n", "\n");
        for (name, v) in [
            ("CLOUD_FLASH_CORE", CORE_GAIN),
            ("CLOUD_FLASH_RIM", RIM_GAIN),
            ("CLOUD_FLASH_DOME_FLOOR", DOME_FLOOR),
            ("CLOUD_FLASH_DOME_PEAK", DOME_PEAK),
            ("CLOUD_FLASH_DOME_SPREAD", DOME_SPREAD),
            ("CLOUD_FLASH_DOME_ON", DOME_ON),
            ("CLOUD_FLASH_SHAPED", SHAPED),
            ("CLOUD_FLASH_BACK_RIM", BACK_RIM),
            ("CLOUD_FLASH_BACK_CORE", BACK_CORE),
            ("CLOUD_FLASH_FRONT", FRONT_GAIN),
            ("CLOUD_FLASH_DEPTH", DEPTH_FADE),
            ("CLOUD_FLASH_SOFT", INSIDE_SOFT),
            ("CLOUD_FLASH_DOME_SHAPED", DOME_SHAPED),
            ("CLOUD_FLASH_DOME_THIN", DOME_THIN),
            ("CLOUD_FLASH_DOME_THICK", DOME_THICK),
        ] {
            let line = wesl.lines().find(|l| l.starts_with(&format!("const {name}: f32 = "))).unwrap_or_else(|| panic!("{name}"));
            let value: f32 = line.rsplit(' ').next().and_then(|t| t.trim_end_matches(';').parse().ok()).unwrap_or_else(|| panic!("{line}"));
            assert_eq!(value, v, "{name}");
        }
        assert!(wesl.contains("fn nvf_cloud_flash_glow(") && wesl.contains("fn nvf_cloud_flash_dome("));
        assert!(wesl.contains("fn nvf_cloud_flash_shaped(") && wesl.contains("fn nvf_cloud_flash_silver("));
        // The resolve passes the cloud's distance, the layers their alpha.
        assert!(include_str!("medium_resolve.wesl").contains("nvf_cloud_flash_glow(light, dir, dist, resolve.flash, resolve.flash_at)"));
        assert!(include_str!("sky.wesl").contains("sky.preset.zw, c.a);"));
        assert!(!wesl.contains("@group") && !wesl.contains("@binding"), "a helper module: no bindings");
        // The resolve adds it only where this side says it does.
        assert_eq!(include_str!("medium_resolve.wesl").contains("nvf_cloud_flash_glow("), RESOLVE_WIRED);
    }

    /// The helper module is valid WGSL on its own.
    #[test]
    fn the_shader_validates() {
        use wgpu::naga;
        let source = include_str!("cloud_flash.wesl").replace("\r\n", "\n");
        let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&module).unwrap_or_else(|e| panic!("{e:?}"));
    }

    /// The same count and weather give the same place, whatever happened between; the places
    /// stay within their reach and height, and spread all round.
    #[test]
    fn the_place_is_deterministic_and_bounded() {
        let cam = Vec3::new(1_000.0, 300.0, -2_000.0);
        let base = 20_000.0;
        let mut quadrants = [0; 4];
        for count in 1..400 {
            let p = strike_place(count, 0x0001_2345, cam, base);
            assert_eq!(p, strike_place(count, 0x0001_2345, cam, base));
            let d = Vec2::new(p.x - cam.x, p.z - cam.z).length();
            assert!(d >= STRIKE_REACH.0 - 1.0 && d <= STRIKE_REACH.1 + 1.0, "{count}: {d}");
            assert!(p.y >= base + STRIKE_ABOVE_BASE.0 && p.y <= base + STRIKE_ABOVE_BASE.1, "{count}: {}", p.y);
            quadrants[usize::from(p.x > cam.x) + 2 * usize::from(p.z > cam.z)] += 1;
        }
        assert!(quadrants.iter().all(|&q| q > 50), "{quadrants:?}");
        assert_ne!(strike_place(7, 1, cam, base), strike_place(7, 2, cam, base), "another weather, another place");
        assert_ne!(strike_place(7, 1, cam, base), strike_place(8, 1, cam, base));
    }

    /// With a bolt the glow sits over its top; without one (a cloud-to-cloud flash, Advanced
    /// weather off, no bolt module) the place is phase 3's hashed one, exactly.
    #[test]
    fn the_glow_sits_over_the_bolt_and_is_phase_3s_without_one() {
        let cam = Vec3::new(1_000.0, 300.0, -2_000.0);
        let base = 20_000.0;
        for count in 1..50 {
            assert_eq!(flash_place(count, 7, cam, base, None), strike_place(count, 7, cam, base));
        }
        let top = Vec3::new(30_000.0, base, -9_000.0);
        assert_eq!(flash_place(3, 7, cam, base, Some(top)), top + Vec3::Y * ABOVE_BOLT);
        assert_eq!(flash_place(3, 7, cam, base, Some(Vec3::NAN)), strike_place(3, 7, cam, base), "a top that is no number");
        // The dome's lobe follows the bolt's direction.
        let on = CloudFlash { light: Vec3::ONE, place: flash_place(3, 7, cam, base, Some(top)), shaped: false };
        let (x, w) = dome_code(Some(&on), cam);
        let to = (on.place - cam).normalize();
        assert!((x - to.x).abs() < 1e-6 && (w - DOME_ON - to.z).abs() < 1e-6);
    }

    /// The base: the rain's while it rains, else the cover's, else above the camera.
    #[test]
    fn the_base_falls_back_in_order() {
        let cam = Vec3::new(0.0, 500.0, 0.0);
        let rain = crate::rain_haze::RainField { intensity: 0.5, base: 31_000.0, ..default() };
        assert_eq!(strike_base(Some(&rain), Some(18_000.0), cam), 31_000.0);
        let dry = crate::rain_haze::RainField { intensity: 0.0, ..rain };
        assert_eq!(strike_base(Some(&dry), Some(18_000.0), cam), 18_000.0);
        assert_eq!(strike_base(None, None, cam), 500.0 + crate::cloud_shadows::PLANE_ABOVE_GROUND);
    }

    /// Off: no resolve vectors, no dome code, no glow. On: the glow is strongest along the ray
    /// through the place, falls off away from it, grows with the cloud met and is none in clear
    /// sky; the dome lobe stays within its bounds.
    #[test]
    fn the_glow_is_local_bounded_and_off_without_a_flash() {
        let off = CloudFlash::default();
        assert!(!off.on());
        assert_eq!(off.resolve(Vec3::ZERO), (Vec4::ZERO, Vec4::ZERO));
        assert_eq!(dome_code(Some(&off), Vec3::ZERO), (0.0, 0.0));
        assert_eq!(dome_code(None, Vec3::ZERO), (0.0, 0.0));
        let cam = Vec3::new(10.0, 200.0, -30.0);
        let on = CloudFlash { light: Vec3::new(0.8, 0.85, 1.0), place: cam + Vec3::new(30_000.0, 20_000.0, 0.0), shaped: false };
        let (light, at) = on.resolve(cam);
        assert_eq!(light.w, 1.0);
        // Without the row the cloud's distance is not read: any gives the same glow.
        let glow = |alpha: f32, dir: Vec3, light: Vec4, at: Vec4| {
            let g = super::glow(alpha, dir, 20_000.0, light, at);
            for dist in [-1.0, 0.0, 1.0, 300_000.0] {
                assert_eq!(super::glow(alpha, dir, dist, light, at), g, "{dist}");
            }
            g
        };
        assert_eq!(glow(0.0, Vec3::X, light, at), Vec3::ZERO, "clear sky");
        assert_eq!(glow(1.0, Vec3::X, Vec4::ZERO, Vec4::ZERO), Vec3::ZERO, "no flash");
        let toward = (on.place - cam).normalize();
        let aside = Quat::from_rotation_y(0.6) * toward;
        let behind = -toward;
        let peak = glow(1.0, toward, light, at);
        assert!((peak.z - light.z * (CORE_GAIN + RIM_GAIN)).abs() < 1e-4, "{peak}");
        assert!(glow(1.0, aside, light, at).z < peak.z && glow(1.0, behind, light, at).z < glow(1.0, aside, light, at).z + 1e-6);
        assert!((glow(1.0, behind, light, at).z - light.z * (CORE_GAIN * (-at.truncate().length() * at.w).exp() + RIM_GAIN)).abs() < 1e-4);
        assert!(glow(0.3, toward, light, at).z < glow(0.9, toward, light, at).z);
        let (x, w) = dome_code(Some(&on), cam);
        assert!(w > DOME_ON - 1.0 && (x - toward.x).abs() < 1e-6 && (w - DOME_ON - toward.z).abs() < 1e-6);
        for k in 0..100 {
            let dir = Quat::from_rotation_y(k as f32 * 0.07) * Quat::from_rotation_x(k as f32 * 0.03) * Vec3::X;
            let g = dome_gain(dir, toward);
            assert!((DOME_FLOOR..=DOME_PEAK).contains(&g), "{g}");
        }
        assert!((dome_gain(toward, toward) - DOME_PEAK).abs() < 1e-6);
        // Below the horizon the layers have no lobe.
        let low = CloudFlash { place: cam + Vec3::new(30_000.0, -500.0, 0.0), ..on };
        assert_eq!(dome_code(Some(&low), cam), (0.0, 0.0));
    }

    /// The "Lightning inside clouds" row off: the resolve's code, the dome's code and the
    /// archetype's place are what they were before the row. On: their own codes, the same place
    /// everywhere, and the two dome codes cannot be mistaken for each other.
    #[test]
    fn the_row_has_its_own_codes_and_off_is_as_before() {
        let cam = Vec3::new(10.0, 200.0, -30.0);
        let off = CloudFlash { light: Vec3::new(0.8, 0.85, 1.0), place: cam + Vec3::new(30_000.0, 20_000.0, -9_000.0), shaped: false };
        let on = CloudFlash { shaped: true, ..off };
        let to = (off.place - cam).normalize();
        assert_eq!(off.resolve(cam), (off.light.extend(1.0), (off.place - cam).extend(1.0 / STRIKE_RADIUS)));
        assert_eq!(on.resolve(cam), (off.light.extend(SHAPED), (off.place - cam).extend(1.0 / STRIKE_RADIUS)));
        let (plain_code, shaped_code) = (dome_code(Some(&off), cam), dome_code(Some(&on), cam));
        assert!((plain_code.0 - to.x).abs() < 1e-6 && (plain_code.1 - DOME_ON - to.z).abs() < 1e-6, "{plain_code:?}");
        assert!((shaped_code.0 - to.x).abs() < 1e-6 && (shaped_code.1 - DOME_SHAPED - to.z).abs() < 1e-6, "{shaped_code:?}");
        // A direction's z is within -1..1: the shader's thresholds part off, on and shaped.
        let (is_on, is_shaped) = (|w: f32| w >= DOME_ON - 1.5, |w: f32| w > 0.5 * (DOME_ON + DOME_SHAPED));
        assert!(!is_on(dome_code(None, cam).1));
        for z in [-1.0f32, 0.0, 1.0] {
            assert!(is_on(z + DOME_ON) && !is_shaped(z + DOME_ON) && is_on(z + DOME_SHAPED) && is_shaped(z + DOME_SHAPED), "{z}");
        }
        let (plain_w, shaped_w) = (off.resolve(cam).0.w, on.resolve(cam).0.w);
        assert!((0.5..=SHAPED - 0.5).contains(&plain_w) && shaped_w > SHAPED - 0.5, "{plain_w} {shaped_w}");
        assert_eq!(off.shared_place(false), None, "row off: the archetype's own place");
        assert_eq!(on.shared_place(false), Some(on.place));
        assert_eq!(on.shared_place(true), None, "the lab's forced flash keeps its place");
        assert_eq!(CloudFlash { shaped: true, ..default() }.shared_place(false), None, "no flash");
        assert_eq!(CloudFlash { shaped: true, ..default() }.resolve(cam), (Vec4::ZERO, Vec4::ZERO));
    }

    /// The row's glow: a cloud before the flash is backlit (thin parts brighter than a thick
    /// core), one about it glows from inside (brightest), one beyond it shows a lit face that
    /// grows with its alpha; a cloud of unknown distance takes the glow without the row; the
    /// factor is finite, never negative, never above the old peak, and has no step along the ray.
    #[test]
    fn the_rows_glow_tells_backlit_inside_and_lit_face_apart() {
        let to = Vec3::new(80_000.0, 60_000.0, 0.0);
        let along = to.length();
        let toward = to / along;
        let at = to.extend(1.0 / STRIKE_RADIUS);
        let (plain, shaped) = (Vec4::new(0.8, 0.85, 1.0, 1.0), Vec4::new(0.8, 0.85, 1.0, SHAPED));
        let peak = CORE_GAIN + RIM_GAIN;
        // Unknown distance, or the cloud at the ray's nearest point to the flash: as without the row.
        for dir in [toward, Quat::from_rotation_y(0.4) * toward, -toward, Vec3::Y] {
            for a in [0.05, 0.3, 0.7, 1.0] {
                let old = glow(a, dir, 50_000.0, plain, at);
                for dist in [-1.0, 0.0, to.dot(dir).max(0.0)] {
                    let new = glow(a, dir, dist, shaped, at);
                    assert!((new - old).abs().max_element() < 1e-5, "{dir} {a} {dist}: {new} against {old}");
                }
            }
        }
        assert_eq!(glow(0.0, toward, 10_000.0, shaped, at), Vec3::ZERO, "clear sky");
        // Backlit, two radii before the flash: the rim outshines the core, which is not black.
        let before = along - 2.0 * STRIKE_RADIUS;
        let (thin, thick) = (shaped_gain(0.3, toward, before, at), shaped_gain(1.0, toward, before, at));
        assert!(thin > 1.5 * thick && thick > RIM_GAIN, "{thin} {thick}");
        // Inside: the whole old peak at the flash, more than a cloud far before or beyond it.
        let inside = shaped_gain(1.0, toward, along, at);
        assert!((inside - peak).abs() < 1e-5, "{inside}");
        let beyond = along + 2.0 * STRIKE_RADIUS;
        for far in [before, beyond, along + 6.0 * STRIKE_RADIUS, 1.0] {
            assert!(shaped_gain(1.0, toward, far, at) < 0.6 * inside, "{far}");
        }
        // Beyond: the face grows with the alpha, and is brighter than a backlit core as far before.
        let face = shaped_gain(1.0, toward, beyond, at);
        assert!(shaped_gain(0.3, toward, beyond, at) < face && face > thick, "{face} {thick}");
        // A ray that misses the flash by more gets less, whatever the case.
        for d in [before, along, beyond] {
            assert!(shaped_gain(0.6, Quat::from_rotation_y(0.5) * toward, d, at) < shaped_gain(0.6, toward, d, at), "{d}");
        }
        // Finite and bounded everywhere, zero alpha and zero distance included.
        for at in [at, Vec4::new(0.0, 0.0, 0.0, 1.0 / STRIKE_RADIUS), (-to).extend(1.0 / STRIKE_RADIUS), to.extend(0.0)] {
            for k in 0..60 {
                let dir = Quat::from_rotation_y(k as f32 * 0.37) * Quat::from_rotation_z(k as f32 * 0.11) * Vec3::X;
                for a in [0.0, 1e-6, 0.2, 1.0 / 3.0, 0.5, 0.999, 1.0] {
                    for d in [0.0, 1e-3, 1.0, 20_000.0, along, 400_000.0, 1e9] {
                        let g = shaped_gain(a, dir, d, at);
                        assert!(g.is_finite() && (0.0..=peak + 1e-5).contains(&g), "{at} {dir} {a} {d}: {g}");
                        assert!(glow(a, dir, d, shaped, at).is_finite());
                    }
                }
            }
        }
        // No step as the cloud moves along the ray through the flash.
        let mut last = shaped_gain(0.8, toward, 250.0, at);
        for i in 2..1200 {
            let g = shaped_gain(0.8, toward, i as f32 * 250.0, at);
            assert!((g - last).abs() < 0.05, "{i}: {last} -> {g}");
            last = g;
        }
        assert!((silver(1.0 / 3.0) - 1.0).abs() < 1e-5 && silver(0.0) == 0.0 && silver(1.0) == 0.0);
    }

    /// The dome layers with the row: about the place a thin part of a layer takes more of the
    /// flash than an opaque one, away from it the floor is the old one, and what reaches the
    /// screen (the blend's alpha times the gain) stays under the old peak.
    #[test]
    fn the_dome_layers_pass_the_flash_through_their_thin_parts() {
        let to = Vec3::new(0.6, 0.64, 0.48).normalize();
        assert!(dome_gain_shaped(to, to, 0.1) > dome_gain_shaped(to, to, 0.6) && dome_gain_shaped(to, to, 0.6) > dome_gain_shaped(to, to, 1.0));
        assert!((dome_gain_shaped(to, to, 0.0) - (DOME_FLOOR + (DOME_PEAK - DOME_FLOOR) * DOME_THIN)).abs() < 1e-5);
        assert!((dome_gain_shaped(to, to, 1.0) - (DOME_FLOOR + (DOME_PEAK - DOME_FLOOR) * DOME_THICK)).abs() < 1e-5);
        assert!(dome_gain_shaped(to, to, 1.0) < dome_gain(to, to), "an opaque part hides the flash behind it");
        for alpha in [0.0, 0.3, 1.0, -2.0, 7.0] {
            assert!((dome_gain_shaped(-to, to, alpha) - dome_gain(-to, to)).abs() < 1e-3, "{alpha}: the floor away from the place");
        }
        for k in 0..100 {
            let dir = Quat::from_rotation_y(k as f32 * 0.07) * Quat::from_rotation_x(k as f32 * 0.03) * Vec3::X;
            for i in 0..=20 {
                let alpha = i as f32 / 20.0;
                let g = dome_gain_shaped(dir, to, alpha);
                assert!(g.is_finite() && g >= DOME_FLOOR - 1e-6 && alpha * g <= DOME_PEAK, "{dir} {alpha}: {g}");
            }
        }
    }

    /// Without the resolve wired, or with Advanced weather off, the march keeps its flash.
    #[test]
    fn the_march_keeps_its_flash_until_the_resolve_has_it() {
        assert!(!lit_after_history(true), "the lab's forced flash stays in the march");
        if !RESOLVE_WIRED || !crate::wind_field::advanced() {
            assert!(!lit_after_history(false));
        }
    }

    /// The far image's mode decides who lights the flash: the default mode's resolve adds the
    /// glow, so the march leaves it; the reference mode has no resolve, so the march keeps its
    /// own. Advanced weather off, the plugin not built or the lab's forced flash: the march's.
    #[test]
    fn the_reference_mode_keeps_the_marchs_flash() {
        use crate::medium::MediumMode;
        assert_eq!(leaves_flash_to_resolve(false, MediumMode::Default, true, true), RESOLVE_WIRED);
        assert!(!leaves_flash_to_resolve(false, MediumMode::Reference, true, true), "no resolve in the reference mode");
        for mode in [MediumMode::Default, MediumMode::Reference] {
            assert!(!leaves_flash_to_resolve(true, mode, true, true), "{mode:?}: the lab's forced flash");
            assert!(!leaves_flash_to_resolve(false, mode, false, true), "{mode:?}: Advanced weather off");
            assert!(!leaves_flash_to_resolve(false, mode, true, false), "{mode:?}: no plugin");
        }
        // The resolve's shader is where the glow is added, as far as it is wired.
        assert_eq!(include_str!("medium_resolve.wesl").contains("nvf_cloud_flash_glow("), RESOLVE_WIRED);
    }
}
