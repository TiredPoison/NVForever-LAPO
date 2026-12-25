//! The one prevailing wind that grass, trees, clouds and precipitation are drawn with, and the
//! gust field it carries (docs/design/weather-wind.md).
//!
//! **What blows.** [`crate::tree::wind_vector`] says what the weather, the scripts and the code
//! mods ask for this frame (its order of precedence is unchanged). [`WindState`] follows it: a
//! change of heading or a forced weather is eased in over [`EASE_SECS`], as a vector, so a
//! reversal dies down and picks up the other way instead of flipping the plants over.
//!
//! **Units and axes.** Directions are Bevy world (x, z), the way the wind blows *to*; game
//! (x, y) is Bevy (x, -z). Strength is 0-1 (WTHR wind speed / 255). The pattern of gusts travels
//! at [`GUST_SPEED`] units a second at strength 1.
//!
//! **Displacement, not time.** How far the wind has carried things is its velocity summed over
//! the game's clock ([`WindState::drift`]), never velocity times elapsed time, so no change of
//! wind moves what has already drifted.
//!
//! **To the GPU without a write a frame.** A material that changes is prepared again with every
//! entity drawn with it (tree.rs `wind`), so the shaders do not get the displacement itself but
//! a [`Segment`]: the displacement when the wind last changed, when that was, and the velocity
//! since. wind_field.wesl works out the rest from the frame's own time. A steady wind writes
//! nothing but a new anchor every [`REANCHOR_SECS`].
//!
//! **Clouds.** They keep their one scroll clock (`cloud_shadows::cloud_seconds`); this is where it
//! is kept ([`WindState::cloud_secs`]). It runs at [`cloud_rate`] seconds a second: 1 at the
//! usual weather's wind, so each layer keeps its authored ONAM speed, its parallax and its
//! stillness, and all of them hurry or slow together with the wind. The way they went, summed
//! over that clock ([`WindState::cloud_phase`]), is the one path the dome's flat layers, the
//! cloud shadows and the archetype maps all drift by.
//!
//! Test aids: `NVF_PLAY_TEST_WIND=<strength 0-1>[,<game degrees>]` or `sweep[,<seconds>]` in
//! place of the weather's wind for what this module drives; `NVF_WIND_FIELD=0` draws the plants'
//! waves and the clouds' clock as they were before it, to compare.

use bevy::asset::{load_internal_asset, uuid_handle};
use bevy::math::DVec2;
use bevy::prelude::*;
use bevy::render::globals::NvfWind;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

const SHADER: Handle<Shader> = uuid_handle!("5b0e6f7c-2c1d-4f0a-9d36-7e1b8a94c2f1");

/// How fast the gust pattern travels at strength 1 (units a second) [design: about 24 m/s at 70
/// units a metre, a gale; `USUAL_STRENGTH` then gives about 5 m/s, a light breeze].
pub const GUST_SPEED: f32 = 1700.0;
/// Seconds a change of wind takes to be mostly followed [design].
const EASE_SECS: f32 = 1.5;
/// As [`EASE_SECS`], for the way the clouds travel: the sky turns more slowly [design].
const CLOUD_EASE_SECS: f32 = 8.0;
/// The steps strength and heading are handed to materials in (tree.rs `wind_vector` rounds alike).
const STEPS: f32 = 1000.0;
/// A steady wind's anchor is renewed this often, long before the shaders' clock could wrap
/// twice past it and while `velocity * time` is still exact to a few hundredths of a unit.
const REANCHOR_SECS: f64 = 300.0;

/// wind_field.wesl's constants.
const PERIOD: f32 = 262_144.0;
const LARGE: f32 = 4096.0;
const MID: f32 = 1024.0;
const FINE: f32 = 256.0;
const FINE_NEAR: f32 = 1500.0;
const FINE_FAR: f32 = 4000.0;

/// The wind the clouds' authored layer speeds are taken to belong to: a light breeze, the
/// common case [design].
const USUAL_STRENGTH: f32 = 50.0 / 255.0;

/// Seconds the clouds' scroll clock runs a second at `strength` [design]: the square root of the
/// wind against the usual one, since a stormy weather's own layer speeds already carry part of
/// its hurry; never under a half (a still weather's authored drift goes on) nor over double.
pub fn cloud_rate(strength: f32) -> f64 {
    if !strength.is_finite() {
        return 1.0;
    }
    // The usual wind as tree.rs rounds it: exactly the plain clock.
    if (strength - USUAL_STRENGTH).abs() < 0.5 / STEPS {
        return 1.0;
    }
    f64::from((strength.max(0.0) / USUAL_STRENGTH).sqrt().clamp(0.5, 2.0))
}

/// DATA classification bit: Rainy.
const RAINY: u8 = 4;

/// How much of a thunderstorm a weather is (0-1), from its own record: rain with lightning, more
/// the more often it strikes [design]. A dry storm, a shower without lightning: 0.
pub fn storminess(w: &fnv_world::sky::Weather) -> f32 {
    let rains = w.rainy || (w.classification & RAINY != 0 && w.precipitation_model.is_some());
    if !rains || w.lightning_frequency == 0 {
        return 0.0;
    }
    0.4 + 0.6 * f32::from(w.lightning_frequency) / 255.0
}

/// The thunderstorm now: the two weathers of a change weighted by it; none indoors.
fn sky_storm(sky: &crate::sky::SkyState) -> f32 {
    if sky.interior.is_some() {
        return 0.0;
    }
    let now = storminess(&sky.weather);
    let fade = if sky.fade.is_finite() { sky.fade.clamp(0.0, 1.0) } else { 1.0 };
    let storm = sky.prev.as_ref().map_or(now, |p| mix(storminess(p), now, fade));
    // Steps, so a change touches the materials a few hundred times at most (as tree.rs rounds).
    (storm * STEPS).round() / STEPS
}

/// The wind a thunderstorm blows with (strength 0-1): its record's own where that is harder.
/// Honest Hearts' two thunderstorms store hardly more wind than a clear day [observed: their
/// WTHR DATA], which no one would take for a storm [design].
pub fn storm_wind(strength: f32, storm: f32) -> f32 {
    if storm <= 0.0 {
        return strength;
    }
    let blows = 0.35 + 0.5 * storm;
    ((strength + (blows - strength).max(0.0) * (storm / 0.4).min(1.0)) * STEPS).round() / STEPS
}

/// A stretch of steady wind as the shaders take it (wind_field.wesl `nvf_wind_drift`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Segment {
    /// xyz the direction (Bevy world, horizontal, unit), w the strength 0-1.
    pub wind: Vec4,
    /// xy the displacement at `anchor`, kept within the pattern's period; zw the velocity
    /// (units a second).
    pub drift: Vec4,
    /// The globals' time (seconds, wrapping after an hour) at the stretch's start.
    pub anchor: f32,
}

impl Segment {
    /// How far the pattern has been carried at `time` (wind_field.wesl `nvf_wind_drift`).
    #[cfg(test)]
    pub fn drift_at(&self, time: f32) -> Vec2 {
        let mut dt = time - self.anchor;
        if dt < -1800.0 {
            dt += 3600.0;
        } else if dt > 1800.0 {
            dt -= 3600.0;
        }
        self.drift.xy() + self.drift.zw() * dt
    }
}

/// The wind everything is drawn with this frame (module notes).
#[derive(Resource, Clone, Debug)]
pub struct WindState {
    /// Direction times strength, following the weather's.
    flow: Vec2,
    /// The way the clouds travel: a unit vector while the wind holds its heading, shorter while
    /// it turns.
    cloud_dir: Vec2,
    segment: Segment,
    /// [`Self::drift`] at the segment's start, and the game clock's seconds since.
    age: f64,
    drift: DVec2,
    /// `None` before the first frame.
    cloud_secs: Option<f64>,
    /// The way the clouds have travelled: `cloud_dir` summed over the scroll clock's seconds
    /// (Bevy x, z), unwrapped. The first frame counts from 0 along its heading, as
    /// `cloud_shadows::WindPhase` does.
    cloud_phase: DVec2,
    interior: bool,
    /// [`storminess`] of the sky now.
    storm: f32,
}

impl Default for WindState {
    fn default() -> Self {
        Self { flow: Vec2::ZERO, cloud_dir: Vec2::X, segment: Segment { wind: Vec4::X, ..Segment::default() }, age: 0.0, drift: DVec2::ZERO, cloud_secs: None, cloud_phase: DVec2::ZERO, interior: false, storm: 0.0 }
    }
}

/// What the wind is asked to be this frame.
#[derive(Clone, Copy, Debug)]
pub struct Asked {
    /// `tree::wind_vector`'s.
    pub wind: Vec4,
    pub interior: bool,
    /// Whether the wind's strength moves the clouds' clock (not while something else sets the
    /// layers' speeds outright).
    pub clouds_follow: bool,
    /// Whether the clouds stand still though the clock runs (co-op photo mode holding the
    /// view). The gusts go on: the shaders' own time does.
    pub clouds_held: bool,
    /// Whether the shared field is drawn. Without it a change of wind shows at once and a
    /// steady wind needs no new anchor, as before there was one.
    pub field: bool,
}

impl WindState {
    /// The current stretch of wind, for a material's parameters.
    pub fn segment(&self) -> Segment {
        self.segment
    }

    /// Direction (Bevy x, z, unit) and strength 0-1.
    #[cfg(test)]
    pub fn direction(&self) -> Vec2 {
        self.segment.wind.xz()
    }

    pub fn strength(&self) -> f32 {
        self.segment.wind.w
    }

    /// How much of a thunderstorm it is (0-1, [`storminess`]).
    pub fn storm(&self) -> f32 {
        self.storm
    }

    /// How far the wind has carried the gusts since the start (units, Bevy x and z), unwrapped.
    pub fn drift(&self) -> DVec2 {
        self.drift
    }

    /// The gusts' velocity (units a second, Bevy x and z).
    pub fn velocity(&self) -> Vec2 {
        self.segment.drift.zw()
    }

    /// The way the clouds travel (module notes).
    pub fn cloud_direction(&self) -> Vec2 {
        self.cloud_dir
    }

    /// Seconds of the clouds' scroll clock; `None` before the first frame.
    pub fn cloud_secs(&self) -> Option<f64> {
        self.cloud_secs
    }

    /// How far the clouds have travelled in seconds of their clock along the way they went
    /// (Bevy x, z); `None` before the first frame. A layer's drift is its scroll rate times this.
    pub fn cloud_phase(&self) -> Option<DVec2> {
        self.cloud_secs.map(|_| self.cloud_phase)
    }

    /// The gust at a place (Bevy world x, z) now, as the shaders have it for a near viewer.
    pub fn gust(&self, world: Vec2) -> f32 {
        let p = DVec2::splat(f64::from(PERIOD));
        gust(world, self.drift.rem_euclid(p).as_vec2(), self.strength(), 0.0)
    }

    /// Move on by `dt` seconds of the game's clock to `elapsed` (its whole seconds) and
    /// `wrapped` (the shaders' time).
    pub fn advance(&mut self, dt: f64, elapsed: f64, wrapped: f32, asked: Asked) {
        let first = self.cloud_secs.is_none();
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        // What blew until now carried things until now: the same sum as the shaders'.
        self.drift += self.velocity().as_dvec2() * dt;
        self.age += dt;

        let wanted = if asked.wind.is_finite() { asked.wind } else { Vec4::X };
        let heading = wanted.xz().try_normalize().unwrap_or(Vec2::X);
        let target = heading * wanted.w.clamp(0.0, 1.0);
        // Through a door there is nothing to ease from: the player sees the new place's wind.
        let through_a_door = first || self.interior != asked.interior;
        let snap = through_a_door || !asked.field;
        self.interior = asked.interior;
        self.flow = if snap { target } else { follow(self.flow, target, dt, EASE_SECS) };
        // Indoors nothing of this is seen: the sky outside keeps its way until the player is out.
        let sky_dt = if asked.clouds_held { 0.0 } else { dt };
        if !asked.interior || first {
            self.cloud_dir = if through_a_door { heading } else { follow(self.cloud_dir, heading, sky_dt, CLOUD_EASE_SECS) };
        }

        let rate = if asked.clouds_follow && !asked.interior { cloud_rate(self.flow.length()) } else { 1.0 };
        // The way of this moment times the clock's step: a turn bends the path, never moves it.
        let way = self.cloud_dir.as_dvec2();
        self.cloud_phase = if first { way * elapsed } else { self.cloud_phase + way * (sky_dt * rate) };
        self.cloud_secs = Some(match self.cloud_secs {
            None => elapsed,
            Some(s) => s + sky_dt * rate,
        });

        let wind = if self.flow == target {
            heading.extend(target.length())
        } else {
            let q = (self.flow * STEPS).round() / STEPS;
            q.try_normalize().unwrap_or(heading).extend(q.length())
        };
        let wind = Vec4::new(wind.x, 0.0, wind.y, wind.z);
        if wind != self.segment.wind || first || (asked.field && self.age >= REANCHOR_SECS) {
            self.drift_to_segment(wind, wrapped);
        }
    }

    fn drift_to_segment(&mut self, wind: Vec4, wrapped: f32) {
        let at = self.drift.rem_euclid(DVec2::splat(f64::from(PERIOD))).as_vec2();
        let v = wind.xz() * (wind.w * GUST_SPEED);
        self.segment = Segment { wind, drift: Vec4::new(at.x, at.y, v.x, v.y), anchor: wrapped };
        self.age = 0.0;
    }
}

/// `from` moved towards `to` over `dt` with the time constant `secs`, the same for one long step
/// as for many short ones; `to` itself once there is no step left to show.
fn follow(from: Vec2, to: Vec2, dt: f64, secs: f32) -> Vec2 {
    let next = from + (to - from) * (1.0 - (-dt / f64::from(secs)).exp()) as f32;
    if next.distance(to) < 0.5 / STEPS {
        to
    } else {
        next
    }
}

// wind_field.wesl's functions, line for line. ------------------------------------------------

fn hash(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x27d4_eb2d) ^ (y as u32).wrapping_mul(0x1656_67b1) ^ seed.wrapping_mul(0x9e37_79b9);
    h = (h ^ (h >> 15)).wrapping_mul(0x85eb_ca6b);
    h = (h ^ (h >> 13)).wrapping_mul(0xc2b2_ae35);
    h ^= h >> 16;
    (h >> 8) as f32 / 8_388_608.0 - 1.0
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a * (1.0 - t) + b * t
}

/// One band of the noise, -1 to 1 (wind_field.wesl `nvf_wind_band`); the distant rain's cells read it too.
pub(crate) fn band(p: Vec2, spacing: f32, seed: u32) -> f32 {
    let q = p / spacing;
    let c = q.floor();
    let f = q - c;
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let period = (PERIOD / spacing) as i32;
    let (x0, y0) = ((c.x as i32).rem_euclid(period), (c.y as i32).rem_euclid(period));
    let (x1, y1) = ((x0 + 1) % period, (y0 + 1) % period);
    let low = mix(hash(x0, y0, seed), hash(x1, y0, seed), u.x);
    let high = mix(hash(x0, y1, seed), hash(x1, y1, seed), u.x);
    mix(low, high, u.y)
}

/// The gust at `world`, 0-1 around 0.5 (wind_field.wesl `nvf_wind_gust`).
pub fn gust(world: Vec2, carried: Vec2, strength: f32, distance: f32) -> f32 {
    let p = world - carried;
    let rough = (strength * 1.5).clamp(0.0, 1.0);
    let fine = 1.0 - ((distance - FINE_NEAR) / (FINE_FAR - FINE_NEAR)).clamp(0.0, 1.0);
    let mut n = band(p, LARGE, 1) * mix(0.80, 0.62, rough);
    n += band(p, MID, 2) * mix(0.20, 0.38, rough);
    if fine > 0.0 {
        n += band(p, FINE, 3) * mix(0.10, 0.22, rough) * fine;
    }
    (0.5 + 0.8 * n).clamp(0.0, 1.0)
}

/// A tree's own sway, along the wind and across it (wind_field.wesl `nvf_tree_sway`).
#[cfg(test)]
fn tree_sway(place: Vec2, height: f32, time: f32) -> Vec2 {
    let tau = std::f32::consts::TAU;
    let d = place.dot(Vec2::new(0.00213, 0.00347));
    let phase = tau * (d - d.floor());
    let rate = tau * 6.0 / height.clamp(100.0, 2500.0).sqrt();
    let along = 0.7 * (rate * time + phase).sin() + 0.3 * (1.618 * rate * time + 2.3 * phase).sin();
    let across = 0.6 * (0.83 * rate * time + 1.7 * phase).sin() + 0.4 * (1.37 * rate * time + 0.6 * phase).sin();
    Vec2::new(along, across)
}

// The test aids ------------------------------------------------------------------------------

/// The settings page's Advanced weather (graphics.rs `advanced_weather`). Off until the settings
/// say otherwise, as the row is on a fresh install: no frame draws with it before they are read.
/// The crate's tests start with it on: they are of what it draws, and few of them have settings.
static ADVANCED: AtomicBool = AtomicBool::new(cfg!(test));
/// What the setting asks for; [`latch`] makes it so at the start of the next frame, so that
/// everything drawn in one frame is drawn with the same answer.
static ASKED: AtomicBool = AtomicBool::new(cfg!(test));

/// Switch Advanced weather from the next frame on.
pub fn set_advanced(on: bool) {
    ASKED.store(on, Ordering::Relaxed);
}

/// At the start of each frame: what the settings ask for becomes what the frame draws with. Where
/// the settings are in the world ([`crate::graphics::Graphics`]: every run of the game) they are
/// read here, so the first frame already has the stored row and the command line's answer
/// (`graphics::apply` runs in `Update`, a frame too late for it, #8786's review); the actors'
/// living drops follow at the same moment. Without them (a test's bare app) what
/// [`set_advanced`] was told stands.
fn latch(graphics: Option<Res<crate::graphics::Graphics>>) {
    if let Some(g) = graphics.as_deref() {
        ASKED.store(g.advanced_weather, Ordering::Relaxed);
        crate::actor_wet::set_droplets(g.actor_droplets);
    }
    ADVANCED.store(ASKED.load(Ordering::Relaxed), Ordering::Relaxed);
}

/// Whether Advanced weather is on: the shared wind, the plants' levels of detail, storms, the
/// rain's lean, its roofs and its distance. Off draws all of them as before there was any.
pub fn advanced() -> bool {
    ADVANCED.load(Ordering::Relaxed)
}

/// Whether the shared field is drawn (Advanced weather; `NVF_WIND_FIELD=0`: as before it, to
/// compare).
pub fn enabled() -> bool {
    advanced() && not_switched_off()
}

fn not_switched_off() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("NVF_WIND_FIELD").map_or(true, |v| v.trim() != "0");
        if !on {
            info!("wind: the shared gust field is off (NVF_WIND_FIELD=0)");
        }
        on
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Aid {
    Held { strength: f32, degrees: Option<f32> },
    /// Still to severe and back, once in this many seconds.
    Sweep(f64),
}

fn parse_aid(value: &str) -> Option<Aid> {
    let mut parts = value.split(',').map(str::trim);
    let first = parts.next()?;
    let second = parts.next().and_then(|v| v.parse::<f32>().ok()).filter(|v| v.is_finite());
    if first.eq_ignore_ascii_case("sweep") {
        return Some(Aid::Sweep(f64::from(second.filter(|s| *s >= 1.0).unwrap_or(60.0))));
    }
    let strength = first.parse::<f32>().ok().filter(|v| v.is_finite())?;
    Some(Aid::Held { strength: strength.clamp(0.0, 1.0), degrees: second })
}

fn aid() -> Option<Aid> {
    static AID: OnceLock<Option<Aid>> = OnceLock::new();
    *AID.get_or_init(|| std::env::var("NVF_PLAY_TEST_WIND").ok().as_deref().and_then(parse_aid))
}

impl Aid {
    fn apply(self, wind: Vec4, elapsed: f64) -> Vec4 {
        match self {
            Aid::Held { strength, degrees } => match degrees {
                Some(d) => Vec4::new(d.to_radians().cos(), 0.0, -d.to_radians().sin(), strength),
                None => wind.xyz().extend(strength),
            },
            Aid::Sweep(secs) => {
                let t = (elapsed / secs).rem_euclid(1.0) as f32;
                wind.xyz().extend(1.0 - (2.0 * t - 1.0).abs())
            }
        }
    }
}

// The system ---------------------------------------------------------------------------------

/// Where the heading comes from, for the log.
fn source(sky: &crate::sky::SkyState) -> &'static str {
    if aid().is_some() {
        "the test aid"
    } else if sky.codemod_override.as_deref().is_some_and(|o| o.wind_vector_game.is_some()) {
        "a code mod"
    } else if sky.script_wind.is_some() {
        "a script's heading"
    } else {
        "the weather, at the fixed heading"
    }
}

/// Move the wind on by the frame: after the sky has this frame's weather, fade and overrides,
/// before anything drawn with the wind reads it.
pub fn advance_wind(
    sky: Option<Res<crate::sky::SkyState>>,
    time: Res<Time>,
    mut state: ResMut<WindState>,
    photo: Option<Res<nvf_play::photo_mode::PhotoMode>>,
    mut logged: Local<Option<(u32, &'static str, bool)>>,
) {
    let Some(sky) = sky else { return };
    // Photo mode holding the view (co-op) keeps the clouds where they are. Its clock runs on, and
    // with it the gusts in the shaders, so the displacement here must too.
    let clouds_held = photo.is_some_and(|p| p.holds_view());
    let dt = time.delta_secs_f64();
    let mut wind = crate::tree::wind_vector(&sky);
    let interior = sky.interior.is_some();
    // A code mod's wind is what it says; a storm's is at least a storm's.
    let code_mod = sky.codemod_override.as_deref().is_some_and(|o| o.wind_vector_game.is_some());
    let storm = if enabled() { sky_storm(&sky) } else { 0.0 };
    if !code_mod {
        wind.w = storm_wind(wind.w, storm);
    }
    if let (Some(a), false) = (aid(), interior) {
        wind = a.apply(wind, time.elapsed_secs_f64());
    }
    // CloudUpgrade.ini and a code mod's cloud speed set the layers' speeds themselves.
    let explicit = sky.cloud_upgrade.is_some() || sky.codemod_override.as_deref().is_some_and(|o| o.cloud_speed.is_some());
    let clouds_follow = enabled() && !explicit;
    let turned = state.bypass_change_detection();
    turned.storm = storm;
    turned.advance(dt, time.elapsed_secs_f64(), time.elapsed_secs_wrapped(), Asked { wind, interior, clouds_follow, clouds_held, field: enabled() });
    // Once a weather has settled, or when something else takes the wind over.
    let now = (sky.weather.form_id, source(&sky), interior);
    if sky.prev.is_none() && *logged != Some(now) {
        *logged = Some(now);
        let d = wind.xz();
        let (carried, rate) = (turned.drift(), if clouds_follow { cloud_rate(wind.w) } else { 1.0 });
        info!(
            "wind: {} gives heading {:.0} deg (game, from +x to +y), strength {:.3}; gusts {:.0} units/s, carried ({:.0}, {:.0}) so far; cloud clock x{rate:.2}{}",
            now.1,
            (-d.y).atan2(d.x).to_degrees().rem_euclid(360.0),
            wind.w,
            wind.w * GUST_SPEED,
            carried.x,
            -carried.y,
            if explicit { " (cloud speeds set explicitly)" } else { "" },
        );
    }
}

/// What the plants and the rain are drawn with this frame and the one before (globals.wesl).
fn publish(state: Res<WindState>, mut out: ResMut<NvfWind>) {
    let next = published(&state, enabled(), &out);
    out.set_if_neq(next);
}

/// The frame's values after `last`, the frame before's. The frame before keeps its own switch
/// (`weather.z`): in the frame that Advanced weather goes on or off, what moved is still seen to
/// have moved from where it was drawn.
fn published(state: &WindState, on: bool, last: &NvfWind) -> NvfWind {
    let now = state.drift.rem_euclid(DVec2::splat(f64::from(PERIOD))).as_vec2();
    let wind = state.segment.wind;
    let on = if on { 1.0 } else { 0.0 };
    let (previous_wind, before, was_on) = if last.weather.w > 0.5 { (last.wind, last.drift.xy(), last.weather.x) } else { (wind, now, on) };
    NvfWind { wind, previous_wind, drift: Vec4::new(now.x, now.y, before.x, before.y), weather: Vec4::new(on, on * state.storm, was_on, 1.0) }
}

pub struct WindFieldPlugin;

impl Plugin for WindFieldPlugin {
    fn build(&self, app: &mut App) {
        load_internal_asset!(app, SHADER, "wind_field.wesl", |s, _| Shader::from_wesl(s, "embedded://nvforever/wind_field.wesl"));
        app.init_resource::<WindState>()
            .init_resource::<NvfWind>()
            .add_systems(First, latch)
            .add_systems(Update, publish.after(advance_wind))
            .add_systems(Update, advance_wind.after(crate::sky::update_sky).before(crate::sky::update_clouds));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f64 = 1.0 / 60.0;

    fn asked(dir: Vec2, strength: f32) -> Asked {
        Asked { wind: Vec4::new(dir.x, 0.0, dir.y, strength), interior: false, clouds_follow: true, clouds_held: false, field: true }
    }

    /// The frame in which Advanced weather is switched remembers how the one before was drawn.
    #[test]
    fn a_switch_keeps_the_frame_before_as_it_was_drawn() {
        let mut s = WindState::default();
        let t = run(&mut s, 0.0, 1.0, 60.0, asked(Vec2::X, 0.6));
        let first = published(&s, true, &NvfWind::default());
        assert_eq!((first.previous_wind, first.weather.x, first.weather.z), (first.wind, 1.0, 1.0), "nothing before the first frame");
        assert_eq!(first.drift.xy(), first.drift.zw());
        run(&mut s, t, 1.0, 60.0, asked(Vec2::Y, 0.2));
        let off = published(&s, false, &first);
        assert_eq!((off.weather.x, off.weather.z), (0.0, 1.0));
        assert_eq!((off.previous_wind, off.drift.zw()), (first.wind, first.drift.xy()));
        let still_off = published(&s, false, &off);
        assert_eq!((still_off.weather.x, still_off.weather.z, still_off.previous_wind), (0.0, 0.0, off.wind));
        let on = published(&s, true, &still_off);
        assert_eq!((on.weather.x, on.weather.z), (1.0, 0.0));
    }

    /// Runs `secs` at `fps`, from `t`; returns the new time.
    fn run(s: &mut WindState, t: f64, secs: f64, fps: f64, a: Asked) -> f64 {
        let n = (secs * fps).round() as usize;
        let mut now = t;
        for _ in 0..n {
            now += 1.0 / fps;
            s.advance(1.0 / fps, now, (now % 3600.0) as f32, a);
        }
        now
    }

    /// The gap between two displacements on the repeating pattern.
    fn gap(a: Vec2, b: Vec2) -> f32 {
        let d = (a - b).rem_euclid(Vec2::splat(PERIOD));
        d.min(Vec2::splat(PERIOD) - d).length()
    }

    /// Co-op photo mode: the clouds stand still, the gusts stay where the shaders have them, so
    /// the next change of wind moves no crest.
    #[test]
    fn holding_the_clouds_does_not_hold_the_gusts() {
        let mut s = WindState::default();
        let a = asked(Vec2::X, 0.196);
        let t = run(&mut s, 0.0, 5.0, 60.0, a);
        let (secs, phase, held) = (s.cloud_secs(), s.cloud_phase(), s.segment());
        let t = run(&mut s, t, 60.0, 60.0, Asked { clouds_held: true, ..a });
        assert_eq!((s.cloud_secs(), s.cloud_phase()), (secs, phase));
        assert!(gap(held.drift_at(t as f32), s.drift().as_vec2()) < 0.5, "{} {}", held.drift_at(t as f32), s.drift());
    }

    /// `NVF_WIND_FIELD=0`: a change of heading shows in its frame, and a steady wind never
    /// writes a material again.
    #[test]
    fn without_the_field_the_wind_changes_at_once_and_writes_nothing_more() {
        let mut s = WindState::default();
        let off = |d: Vec2| Asked { field: false, ..asked(d, 0.5) };
        let t = run(&mut s, 0.0, 1.0, 60.0, off(Vec2::X));
        let t = run(&mut s, t, 1.0 / 60.0, 60.0, off(Vec2::NEG_X));
        assert_eq!(s.segment().wind, Vec4::new(-1.0, 0.0, 0.0, 0.5));
        let before = s.segment();
        run(&mut s, t, REANCHOR_SECS * 2.0, 10.0, off(Vec2::NEG_X));
        assert_eq!(s.segment(), before);
    }

    /// The game's thunderstorms blow like one, a clear day and a harder record keep their own.
    #[test]
    fn a_thunderstorm_blows_hard_and_nothing_else_changes() {
        assert_eq!(storm_wind(0.196, 0.0), 0.196);
        let blows = storm_wind(0.25, 0.4 + 0.6 * 140.0 / 255.0);
        assert!((0.65..0.8).contains(&blows), "{blows}");
        assert_eq!(storm_wind(0.95, 1.0), 0.95);
        // Coming in with the weather, without a step.
        let mut last = storm_wind(0.2, 0.0);
        for i in 1..=100 {
            let s = storm_wind(0.2, i as f32 / 100.0);
            assert!(s >= last && s - last < 0.03, "{i}: {last} {s}");
            last = s;
        }
    }

    #[test]
    fn a_steady_wind_is_the_weathers_and_writes_one_segment() {
        let mut s = WindState::default();
        let a = asked(Vec2::new(0.6, -0.8), 0.196);
        let t = run(&mut s, 0.0, 1.0, 60.0, a);
        let first = s.segment();
        assert!((first.wind - a.wind).length() < 1e-6, "no easing in at the start: {first:?}");
        run(&mut s, t, 200.0, 60.0, a);
        assert_eq!(s.segment(), first, "nothing to hand on while the wind holds");
        let expect = Vec2::new(0.6, -0.8) * 0.196 * GUST_SPEED * 201.0;
        assert!((s.drift().as_vec2() - expect).length() < 10.0, "{} {expect}", s.drift());
    }

    /// The shaders' displacement is the CPU's on every frame, through a change of speed, a turn,
    /// the hour's wrap and a new anchor.
    #[test]
    fn the_shaders_follow_without_a_jump() {
        let mut s = WindState::default();
        let mut now = 3500.0;
        let mut shown: Option<Vec2> = None;
        for i in 0..60_000 {
            now += DT;
            let a = match i {
                0..=6000 => asked(Vec2::X, 0.2),
                6001..=12_000 => asked(Vec2::X, 0.9),
                12_001..=18_000 => asked(-Vec2::X, 0.9),
                _ => asked(Vec2::Y, 0.5),
            };
            let wrapped = (now % 3600.0) as f32;
            s.advance(DT, now, wrapped, a);
            let carried = s.segment().drift_at(wrapped);
            assert!(gap(carried, s.drift().rem_euclid(DVec2::splat(f64::from(PERIOD))).as_vec2()) < 2.0, "frame {i}");
            if let Some(before) = shown {
                assert!(gap(before, carried) < GUST_SPEED * DT as f32 * 1.1 + 1.0, "frame {i}: {before} to {carried}");
            }
            shown = Some(carried);
        }
    }

    #[test]
    fn the_drift_does_not_depend_on_the_frame_rate() {
        let total = |fps: f64| {
            let mut s = WindState::default();
            let t = run(&mut s, 0.0, 5.0, fps, asked(Vec2::X, 0.2));
            let t = run(&mut s, t, 20.0, fps, asked(Vec2::Y, 0.8));
            run(&mut s, t, 20.0, fps, asked(Vec2::X, 0.0));
            (s.drift(), s.cloud_secs().unwrap())
        };
        let (slow, fast) = (total(30.0), total(144.0));
        assert!(slow.0.distance(fast.0) < 0.01 * fast.0.length(), "{slow:?} {fast:?}");
        assert!((slow.1 - fast.1).abs() < 0.1, "{slow:?} {fast:?}");
    }

    #[test]
    fn a_reversal_dies_down_and_never_teleports() {
        let mut s = WindState::default();
        let t = run(&mut s, 0.0, 10.0, 60.0, asked(Vec2::X, 0.5));
        let before = s.drift().x;
        let mut weakest = 1.0f32;
        let mut now = t;
        for _ in 0..1200 {
            now += DT;
            s.advance(DT, now, now as f32, asked(-Vec2::X, 0.5));
            weakest = weakest.min(s.strength());
        }
        assert!(weakest < 0.02, "{weakest}");
        assert!(s.direction().x < -0.999 && (s.strength() - 0.5).abs() < 1e-3);
        assert!(s.drift().x < before, "it blows the other way now");
    }

    /// Headings either side of the way an angle wraps are neighbours.
    #[test]
    fn a_turn_across_the_wrap_takes_the_short_way() {
        let at = |deg: f32| Vec2::new(deg.to_radians().cos(), -deg.to_radians().sin());
        let mut s = WindState::default();
        let mut now = run(&mut s, 0.0, 1.0, 60.0, asked(at(359.0), 0.5));
        for _ in 0..300 {
            now += DT;
            s.advance(DT, now, now as f32, asked(at(1.0), 0.5));
            assert!(s.direction().x > 0.99 && s.strength() > 0.49, "{:?}", s.segment());
        }
    }

    #[test]
    fn calm_pause_doors_and_bad_values() {
        let mut s = WindState::default();
        let t = run(&mut s, 0.0, 5.0, 60.0, asked(Vec2::X, 0.0));
        assert_eq!(s.drift(), DVec2::ZERO);
        assert_eq!(s.direction(), Vec2::X, "a calm keeps a heading");
        let t = run(&mut s, t, 10.0, 60.0, asked(Vec2::X, 0.4));
        // Paused: the clock stands, and so does everything.
        let held = s.clone();
        s.advance(0.0, t, t as f32, asked(Vec2::X, 0.4));
        assert_eq!((s.drift(), s.cloud_secs()), (held.drift(), held.cloud_secs()));
        // Indoors at once, and out again at once.
        s.advance(DT, t, t as f32, Asked { interior: true, ..asked(Vec2::X, 0.0) });
        assert_eq!(s.strength(), 0.0);
        s.advance(DT, t, t as f32, asked(Vec2::Y, 0.7));
        assert_eq!((s.direction(), s.strength()), (Vec2::Y, 0.7));
        // Not numbers.
        for bad in [f32::NAN, f32::INFINITY] {
            s.advance(DT, t, t as f32, asked(Vec2::new(bad, 0.0), bad));
            s.advance(f64::NAN, t, t as f32, asked(Vec2::X, 0.4));
            assert!(s.drift().is_finite() && s.segment().wind.is_finite() && s.cloud_secs().unwrap().is_finite());
        }
    }

    /// The usual weather's clouds move as they always have; a storm's and a calm's clock differ,
    /// without a jump, and something that sets the clouds' speed itself keeps the plain clock.
    #[test]
    fn the_cloud_clock_follows_the_wind_once() {
        assert_eq!((cloud_rate(50.0 / 255.0), cloud_rate(0.196)), (1.0, 1.0), "also as tree.rs rounds it");
        assert_eq!(cloud_rate(0.0), 0.5);
        assert!(cloud_rate(128.0 / 255.0) > 1.5 && cloud_rate(1.0) <= 2.0);
        assert_eq!(cloud_rate(f32::NAN), 1.0);
        let mut s = WindState::default();
        let t = run(&mut s, 100.0, 60.0, 60.0, asked(Vec2::X, 50.0 / 255.0));
        assert!((s.cloud_secs().unwrap() - t).abs() < 1e-3, "{:?} {t}", s.cloud_secs());
        let before = s.cloud_secs().unwrap();
        run(&mut s, t, 60.0, 60.0, asked(Vec2::X, 128.0 / 255.0));
        let storm = s.cloud_secs().unwrap() - before;
        assert!((90.0..100.0).contains(&storm), "{storm}");
        let mut plain = WindState::default();
        let t = run(&mut plain, 0.0, 60.0, 60.0, Asked { clouds_follow: false, ..asked(Vec2::X, 1.0) });
        assert!((plain.cloud_secs().unwrap() - t).abs() < 1e-3);
    }

    /// The clouds' path: as long as the clock along a steady heading, bent by a turn without a
    /// jump, and a reversal slows it before it comes back.
    #[test]
    fn the_cloud_phase_bends_without_a_jump() {
        let mut s = WindState::default();
        assert_eq!(s.cloud_phase(), None, "nothing before the first frame");
        let usual = 50.0 / 255.0;
        let mut now = run(&mut s, 100.0, 30.0, 60.0, asked(Vec2::X, usual));
        let p = s.cloud_phase().unwrap();
        assert!((p - DVec2::X * s.cloud_secs().unwrap()).length() < 1e-6, "{p}");
        let mut last = p;
        let mut least_x_step = f64::MAX;
        for _ in 0..3600 {
            now += DT;
            s.advance(DT, now, now as f32, asked(-Vec2::X, usual));
            let q = s.cloud_phase().unwrap();
            // At most the clock's step a frame (rate 1 here): never a jump.
            assert!((q - last).length() <= DT * 1.0001, "{last} to {q}");
            least_x_step = least_x_step.min((q - last).x.abs());
            last = q;
        }
        assert!(least_x_step < DT * 0.05, "the reversal slows the clouds first: {least_x_step}");
        assert!(s.cloud_direction().x < -0.99 && last.x < p.x, "and then they come back: {last}");
    }

    /// The same noise, moved: what stands at a place now stood upwind a moment ago.
    #[test]
    fn a_crest_travels_downwind_at_the_gusts_speed() {
        let carried = Vec2::new(700.0, -300.0);
        for k in 0..200 {
            let p = Vec2::new(k as f32 * 137.0 - 9000.0, k as f32 * -211.0 + 160_000.0);
            let (a, b) = (gust(p, Vec2::ZERO, 0.4, 0.0), gust(p + carried, carried, 0.4, 0.0));
            assert!((a - b).abs() < 2e-3, "{p}: {a} {b}");
        }
    }

    #[test]
    fn the_field_is_continuous_repeats_and_varies() {
        let (mut lo, mut hi, mut sum) = (1.0f32, 0.0f32, 0.0f32);
        let n = 4000;
        for k in 0..n {
            let p = Vec2::new(k as f32 * 311.0 - 400_000.0, (k * k % 7919) as f32 * 53.0);
            let g = gust(p, Vec2::ZERO, 0.5, 0.0);
            assert!((g - gust(p + Vec2::new(1.0, 1.0), Vec2::ZERO, 0.5, 0.0)).abs() < 0.02, "{p}");
            assert!((g - gust(p, Vec2::new(PERIOD, -PERIOD), 0.5, 0.0)).abs() < 2e-3, "{p}");
            (lo, hi, sum) = (lo.min(g), hi.max(g), sum + g);
        }
        assert!(lo < 0.1 && hi > 0.9, "{lo} {hi}");
        assert!((sum / n as f32 - 0.5).abs() < 0.05, "{}", sum / n as f32);
        // The ripples go with distance; the fronts stay where they are.
        let p = Vec2::new(5000.0, 5000.0);
        assert_eq!(gust(p, Vec2::ZERO, 0.5, FINE_FAR), gust(p, Vec2::ZERO, 0.5, 1.0e6));
    }

    #[test]
    fn the_test_aid_reads() {
        assert_eq!(parse_aid("0.5"), Some(Aid::Held { strength: 0.5, degrees: None }));
        assert_eq!(parse_aid(" 3 , 90"), Some(Aid::Held { strength: 1.0, degrees: Some(90.0) }));
        assert_eq!(parse_aid("sweep,20"), Some(Aid::Sweep(20.0)));
        assert_eq!(parse_aid("sweep"), Some(Aid::Sweep(60.0)));
        assert_eq!(parse_aid("x"), None);
        let north = Aid::Held { strength: 0.5, degrees: Some(90.0) }.apply(Vec4::X, 0.0);
        assert!((north - Vec4::new(0.0, 0.0, -1.0, 0.5)).length() < 1e-6, "game +y is Bevy -z: {north}");
        assert!((Aid::Sweep(10.0).apply(Vec4::X, 5.0).w - 1.0).abs() < 1e-6);
        assert!(Aid::Sweep(10.0).apply(Vec4::X, 10.0).w < 1e-6);
    }

    /// wind_field.wesl run on this machine's GPU against the functions above, at fixed places and
    /// times. Passes with a note where there is no adapter (CI).
    #[test]
    fn the_gpu_has_the_same_field() {
        use bevy::tasks::block_on;
        use wgpu::util::DeviceExt;
        let instance = wgpu::Instance::default();
        let Ok(adapter) = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: the shader is not compared");
            return;
        };
        let Ok((device, queue)) = block_on(adapter.request_device(&wgpu::DeviceDescriptor { required_limits: adapter.limits(), ..Default::default() })) else {
            eprintln!("no GPU device: the shader is not compared");
            return;
        };
        let segment = Segment { wind: Vec4::new(1.0, 0.0, 0.0, 0.5), drift: Vec4::new(250_000.0, 12.5, 600.0, -350.0), anchor: 3590.0 };
        // Places (x, z), time, distance; on both sides of the origin, the period and the hour.
        let places: Vec<[f32; 4]> = (0..256)
            .map(|k| {
                let k = k as f32;
                [k * 1511.0 - 190_000.0, 130_000.0 - k * 977.0, if k as i32 % 2 == 0 { 3595.0 } else { 20.0 }, k * 25.0]
            })
            .collect();
        let source = format!(
            "{}\n@group(0) @binding(0) var<storage, read> places: array<vec4<f32>>;\n@group(0) @binding(1) var<storage, read_write> gusts: array<vec4<f32>>;\n@compute @workgroup_size(1) fn main(@builtin(global_invocation_id) id: vec3<u32>) {{\n    let p = places[id.x];\n    let carried = nvf_wind_drift(vec4<f32>({:?}, {:?}, {:?}, {:?}), {:?}, p.z);\n    gusts[id.x] = vec4<f32>(nvf_wind_gust(p.xy, carried, {:?}, p.w), nvf_tree_sway(p.xy, p.w, p.z * 0.02), 0.0);\n}}\n",
            include_str!("wind_field.wesl"),
            segment.drift.x,
            segment.drift.y,
            segment.drift.z,
            segment.drift.w,
            segment.anchor,
            segment.wind.w
        );
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(source.into()) });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: None, layout: None, module: &module, entry_point: Some("main"), compilation_options: Default::default(), cache: None });
        let bytes: Vec<u8> = places.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
        let input = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: &bytes, usage: wgpu::BufferUsages::STORAGE });
        let size = (places.len() * 16) as u64;
        let output = device.create_buffer(&wgpu::BufferDescriptor { label: None, size, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false });
        let read = device.create_buffer(&wgpu::BufferDescriptor { label: None, size, usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: input.as_entire_binding() }, wgpu::BindGroupEntry { binding: 1, resource: output.as_entire_binding() }],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(places.len() as u32, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&output, 0, &read, 0, size);
        queue.submit([encoder.finish()]);
        read.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("mapped"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("the work finishes");
        let data = read.slice(..).get_mapped_range().expect("mapped");
        for (p, g) in places.iter().zip(data.as_chunks::<16>().0) {
            let at = |k: usize| f32::from_le_bytes([g[k], g[k + 1], g[k + 2], g[k + 3]]);
            let gpu = at(0);
            let cpu = gust(Vec2::new(p[0], p[1]), segment.drift_at(p[2]), segment.wind.w, p[3]);
            assert!((gpu - cpu).abs() < 2e-3, "{p:?}: the GPU has {gpu}, the CPU {cpu}");
            // The phase is the place's fraction of a turn: far out it keeps a hundredth or so.
            let sway = tree_sway(Vec2::new(p[0], p[1]), p[3], p[2] * 0.02);
            assert!((Vec2::new(at(4), at(8)) - sway).length() < 0.05, "{p:?}: the GPU sways {}, {}, the CPU {sway}", at(4), at(8));
        }
    }

    /// Every tree sways on its own beat, slower the taller, within its bounds.
    #[test]
    fn trees_sway_apart_and_the_tall_ones_slowly() {
        let crossings = |height: f32| (0..6000).filter(|k| { let f = |k: i32| tree_sway(Vec2::new(700.0, -90.0), height, k as f32 * 0.02).x; f(*k) < 0.0 && f(k + 1) >= 0.0 }).count();
        assert!(crossings(240.0) > crossings(900.0) && crossings(900.0) > 10, "{} {}", crossings(240.0), crossings(900.0));
        let (a, b) = (Vec2::new(1000.0, 2000.0), Vec2::new(1180.0, 2050.0));
        let apart = (0..200).map(|k| (tree_sway(a, 250.0, k as f32 * 0.1) - tree_sway(b, 250.0, k as f32 * 0.1)).length()).fold(0.0, f32::max);
        assert!(apart > 0.5, "neighbours do not swing as one: {apart}");
        for k in 0..2000 {
            let s = tree_sway(a * k as f32 * 0.1, 50.0 + k as f32, k as f32 * 1.7);
            assert!(s.abs().max_element() <= 1.0);
        }
    }

    /// The constants are the shader's, word for word.
    #[test]
    fn the_constants_are_the_shaders() {
        let wesl = include_str!("wind_field.wesl");
        for (name, v) in [("PERIOD", PERIOD), ("LARGE", LARGE), ("MID", MID), ("FINE", FINE), ("FINE_NEAR", FINE_NEAR), ("FINE_FAR", FINE_FAR)] {
            assert!(wesl.contains(&format!("const NVF_WIND_{name}: f32 = {v:.1};")), "{name}");
        }
    }
}
