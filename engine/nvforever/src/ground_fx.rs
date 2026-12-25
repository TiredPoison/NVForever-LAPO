//! Effects the ground itself asks for: low mist, blown dust, insects and litter, each a rule over the
//! ground probes (ground_probe.rs) and the shared weather and wind, with no place scripted by
//! hand (the Advanced weather row `ground-effects`, `weather_options::Choice::GroundEffects`).
//!
//! [design] NVForever's own, as ground_probe.rs's notes say: the rules, the easing and every
//! number are ours, start values chosen and not measured; nothing is taken from, or claimed to
//! match, another game or engine, and none of it is a fact about the original game.
//!
//! - **The rules** (pure functions of a probe's [`Reading`], the [`Air`] and the gust there, each
//!   0..1):
//!   - *Low mist* ([`mist_target`]): at a water's edge or in a hollow of gentle ground, in calm
//!     air, in the cool hours (a low sun or night) or on ground still wet from rain; none under
//!     cover, none while it pours.
//!   - *Blown dust* ([`dust_target`]): on sand and soil (little on rock and paving, next to none
//!     on grass), open to the sky, when the wind with its gust is over a threshold; laid by wet
//!     ground exactly as every other dust is (dust_wet.rs `curve`), none while rain or snow
//!     falls, none under water, little at a water's edge.
//!   - *Insects* ([`insect_target`]): over growth and at a water's edge, on a day with the sun
//!     up, in calm dry air, open to the sky. (The engine has no temperature: the sun's height
//!     stands for warmth.)
//!   - *Litter* ([`litter_target`]): leaves and flecks lifted off growth, a little off soil and
//!     paving, when the wind with its gust is up; held down by wet ground and by a heavy fall,
//!     less under cover, none under water.
//! - **Smooth and hysteretic** ([`Eased`], [`LAWS`]): each probe holds a strength per effect. A
//!   rule's value switches the effect on above one threshold and off below a lower one, and the
//!   strength goes towards it (or to 0 while off) by an exact exponential over the probe's own
//!   elapsed time, with a time to come and a time to go: nothing pops, a gust does not chatter,
//!   and the frame rate changes nothing. A probe new to its slot takes its value at once (it
//!   comes in at the ring's edge, where it weighs nothing).
//! - **By distance**: the near ring's 64 probes are stepped every frame, the far ring's
//!   [`FAR_PER_FRAME`] a frame in turn, each over its own time.
//! - **What is drawn** ([`GroundFx`]): the strengths about the camera, each probe weighed by its
//!   distance ([`REACH`]), so walking down into a misty hollow or out onto a dusty flat brings
//!   the effect in over the way there.
//!   - Mist and dust go to the air's local medium, the cheapest path that exists
//!     (medium_air_local.rs, Volumetric light under Physical lighting): [`air_mist_sigma`] adds to
//!     its mist density and [`air_dust_sigma`] thickens its ground dust. That pass already places
//!     its mist on water and flat low ground and its dust on the ground under each froxel, lit by
//!     the sun and the lamps; the probes say how much there is here and now. Without that medium
//!     nothing is drawn. medium_air_local.rs `collect_air_local_lights` makes the two calls.
//!   - Insects, litter and the sand that skates where dust blows are small sprites at the
//!     probes' own places: ground_spawn.rs reads [`GroundFx::sites`] (the sand takes the dust's
//!     strengths: its rule is the dust's).
//!   - Rain splashes are rain_impacts.rs's, on the GPU; nothing is added to them here.
//! - **Intensity** ([`intensity`], [`set_intensity`]): one gain over what is drawn, 0..2, 1 at
//!   the start. No settings row stores it yet; `NVF_GROUND_FX=<number>` sets it for a run.
//! - **Off** (the row or Advanced weather off, `NVF_GROUND_FX=0`): the strengths are zeroed and
//!   the storage dropped once, then nothing a frame; the air's two functions return what they
//!   were given, bit for bit.
//! - **Cost** [counted, not measured]: a frame steps 72 probes (four rules, four `exp` and one
//!   gust lookup each) and weighs 128; about 6 KB held in one box, nothing allocated per frame.
//!
//! Test aid: `NVF_GROUND_FX=0|off`, `log` (a line when a strength moves by a tenth), or a number
//! (the gain).

// The seams the draw paths will call (`air_mist_sigma`, `air_dust_sigma`, `sites`,
// `set_intensity`) have no caller yet.
#![cfg_attr(not(test), allow(dead_code))]

use crate::ground_probe::{GroundKind, GroundProbes, Probe, ProbeField, ProbeId, Reading, PROBES, RING_PROBES, SPACING};
use crate::weather_options::{self, Choice};
use bevy::prelude::*;
use fnv_world::sky::smoothstep;
use std::sync::atomic::{AtomicU32, Ordering};

/// The effects, in the order of every `[_; EFFECTS]` here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Mist,
    Dust,
    Insects,
    Litter,
}

pub const EFFECTS: usize = 4;

/// The weather the rules read, the same for every probe.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Air {
    /// The shared wind's strength, 0..1 (wind_field.rs `WindState::strength`).
    pub wind: f32,
    /// The sun's elevation, degrees (below 0 at night).
    pub sun_elevation: f32,
    /// Rain or snow falling now, 0..1 (rain_haze.rs `sky_fall`).
    pub fall: f32,
}

/// A hollow counts from this many units under its surroundings, and whole from this many.
pub const HOLLOW_FROM: f32 = 16.0;
pub const HOLLOW_FULL: f32 = 120.0;
/// Mist lies on ground up to the first slope (rise over run) and on none from the second.
pub const MIST_SLOPE_TO: f32 = 0.25;
pub const MIST_SLOPE_GONE: f32 = 0.6;
/// Mist holds up to the first wind strength and is blown off by the second.
pub const MIST_CALM_TO: f32 = 0.12;
pub const MIST_CALM_GONE: f32 = 0.4;
/// The cool hours: whole with the sun under the first elevation (degrees), none over the second.
pub const MIST_COOL_DEG: f32 = 4.0;
pub const MIST_WARM_DEG: f32 = 22.0;
/// Ground this wet (and whole from the second) breathes mist at any hour.
pub const MIST_WET_FROM: f32 = 0.08;
pub const MIST_WET_FULL: f32 = 0.5;
/// A fall heavier than the first thins the mist, the second beats it down.
pub const MIST_FALL_FROM: f32 = 0.3;
pub const MIST_FALL_GONE: f32 = 0.8;
/// Dust lifts from the first wind (the strength times the gust's share), whole at the second.
/// The gust's share is [`DUST_GUST_BASE`] + [`DUST_GUST_GAIN`] x the gust (0..1, about a half).
pub const DUST_WIND_FROM: f32 = 0.22;
pub const DUST_WIND_FULL: f32 = 0.65;
pub const DUST_GUST_BASE: f32 = 0.55;
pub const DUST_GUST_GAIN: f32 = 0.9;
/// Any fall over this lays the dust.
pub const DUST_FALL_GONE: f32 = 0.15;
/// How much of its dust a water's edge keeps.
pub const DUST_AT_WATER: f32 = 0.2;
/// Insects fly with the sun over the first elevation (degrees), most from the second.
pub const INSECT_SUN_FROM: f32 = 8.0;
pub const INSECT_SUN_FULL: f32 = 28.0;
/// And in wind up to the first strength, none from the second.
pub const INSECT_CALM_TO: f32 = 0.15;
pub const INSECT_CALM_GONE: f32 = 0.4;
/// And over ground drier than the first moisture, none from the second.
pub const INSECT_WET_FROM: f32 = 0.05;
pub const INSECT_WET_GONE: f32 = 0.3;
/// A water's edge draws this share of what growth draws.
pub const INSECT_AT_WATER: f32 = 0.6;
/// Litter lifts from the first wind (the strength times the gust's share, as the dust's), whole
/// at the second [design: a little before the dust, as a leaf is lighter than sand].
pub const LITTER_WIND_FROM: f32 = 0.18;
pub const LITTER_WIND_FULL: f32 = 0.55;
/// Ground wetter than the first moisture holds its litter down, all of it from the second.
pub const LITTER_WET_FROM: f32 = 0.15;
pub const LITTER_WET_GONE: f32 = 0.6;
/// A fall heavier than the first beats litter down, the second all of it.
pub const LITTER_FALL_FROM: f32 = 0.2;
pub const LITTER_FALL_GONE: f32 = 0.7;
/// The share of its litter a place under a roof still gives (the wind reaches in a little).
pub const LITTER_UNDER_COVER: f32 = 0.3;

fn unit(v: f32) -> f32 {
    if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }
}

fn degrees(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

/// How much low mist the place asks for, 0..1 (module notes).
pub fn mist_target(r: &Reading, air: &Air) -> f32 {
    let gentle = 1.0 - smoothstep(MIST_SLOPE_TO, MIST_SLOPE_GONE, r.slope);
    let hollow = smoothstep(HOLLOW_FROM, HOLLOW_FULL, r.hollow) * gentle;
    let place = unit(r.margin).max(hollow);
    let calm = 1.0 - smoothstep(MIST_CALM_TO, MIST_CALM_GONE, unit(air.wind));
    let cool = 1.0 - smoothstep(MIST_COOL_DEG, MIST_WARM_DEG, degrees(air.sun_elevation));
    let after_rain = smoothstep(MIST_WET_FROM, MIST_WET_FULL, unit(r.wet));
    let sky = 1.0 - smoothstep(MIST_FALL_FROM, MIST_FALL_GONE, unit(air.fall));
    unit(place * calm * cool.max(after_rain) * unit(r.open) * sky)
}

/// The share of its dust a kind of ground gives the wind.
pub fn dust_share(kind: GroundKind) -> f32 {
    match kind {
        GroundKind::Sand => 1.0,
        GroundKind::Dirt => 0.75,
        GroundKind::Road => 0.3,
        GroundKind::Rock => 0.15,
        GroundKind::Grass => 0.1,
        GroundKind::Other => 0.0,
    }
}

/// How much blown dust the place asks for, 0..1, with the wind's `gust` there (0..1, about a
/// half; wind_field.rs `WindState::gust`) (module notes).
pub fn dust_target(r: &Reading, air: &Air, gust: f32) -> f32 {
    if r.depth() > 0.0 {
        return 0.0;
    }
    let blow = unit(air.wind) * (DUST_GUST_BASE + DUST_GUST_GAIN * unit(gust));
    let wind = smoothstep(DUST_WIND_FROM, DUST_WIND_FULL, blow);
    let dry = crate::dust_wet::curve(r.wet);
    let sky = 1.0 - smoothstep(0.0, DUST_FALL_GONE, unit(air.fall));
    let shore = 1.0 - (1.0 - DUST_AT_WATER) * unit(r.margin);
    unit(dust_share(r.kind) * wind * dry * unit(r.open) * sky * shore)
}

/// The share of insects a kind of ground draws.
pub fn insect_share(kind: GroundKind) -> f32 {
    match kind {
        GroundKind::Grass => 1.0,
        GroundKind::Dirt => 0.3,
        GroundKind::Sand => 0.1,
        GroundKind::Rock | GroundKind::Road | GroundKind::Other => 0.0,
    }
}

/// How many insects the place asks for, 0..1 (module notes).
pub fn insect_target(r: &Reading, air: &Air) -> f32 {
    let place = insect_share(r.kind).max(INSECT_AT_WATER * unit(r.margin));
    let warm = smoothstep(INSECT_SUN_FROM, INSECT_SUN_FULL, degrees(air.sun_elevation));
    let calm = 1.0 - smoothstep(INSECT_CALM_TO, INSECT_CALM_GONE, unit(air.wind));
    let dry = (1.0 - smoothstep(INSECT_WET_FROM, INSECT_WET_GONE, unit(r.wet))) * (1.0 - smoothstep(0.0, DUST_FALL_GONE, unit(air.fall)));
    unit(place * warm * calm * dry * unit(r.open))
}

/// The share of litter a kind of ground gives the wind [design: leaves off growth, a little off
/// soil, scraps off paving].
pub fn litter_share(kind: GroundKind) -> f32 {
    match kind {
        GroundKind::Grass => 1.0,
        GroundKind::Dirt => 0.35,
        GroundKind::Road => 0.15,
        GroundKind::Sand | GroundKind::Rock | GroundKind::Other => 0.0,
    }
}

/// How much blown litter the place asks for, 0..1, with the wind's `gust` there (as
/// [`dust_target`]'s) (module notes).
pub fn litter_target(r: &Reading, air: &Air, gust: f32) -> f32 {
    if r.depth() > 0.0 {
        return 0.0;
    }
    let blow = unit(air.wind) * (DUST_GUST_BASE + DUST_GUST_GAIN * unit(gust));
    let wind = smoothstep(LITTER_WIND_FROM, LITTER_WIND_FULL, blow);
    let loose = 1.0 - smoothstep(LITTER_WET_FROM, LITTER_WET_GONE, unit(r.wet));
    let sky = 1.0 - smoothstep(LITTER_FALL_FROM, LITTER_FALL_GONE, unit(air.fall));
    let reached = LITTER_UNDER_COVER + (1.0 - LITTER_UNDER_COVER) * unit(r.open);
    unit(litter_share(r.kind) * wind * loose * sky * reached)
}

/// Every rule at a place; all 0 with the row off (`on` false).
pub fn targets(on: bool, r: &Reading, air: &Air, gust: f32) -> [f32; EFFECTS] {
    if !on {
        return [0.0; EFFECTS];
    }
    [mist_target(r, air), dust_target(r, air, gust), insect_target(r, air), litter_target(r, air, gust)]
}

/// How an effect's strength follows its rule: on from `on`, off again under `off`, towards its
/// value over `rise` seconds and away over `fall`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Law {
    pub on: f32,
    pub off: f32,
    pub rise: f32,
    pub fall: f32,
}

/// The effects' laws [design, start values: mist gathers and lifts over most of a minute, dust
/// comes with a gust in seconds and hangs a little longer, insects come and go in between, litter
/// rises with a gust as the dust does and takes a little longer to settle].
pub const LAWS: [Law; EFFECTS] = [
    Law { on: 0.3, off: 0.15, rise: 45.0, fall: 30.0 },
    Law { on: 0.25, off: 0.12, rise: 2.5, fall: 6.0 },
    Law { on: 0.35, off: 0.2, rise: 20.0, fall: 10.0 },
    Law { on: 0.25, off: 0.12, rise: 3.0, fall: 8.0 },
];

/// One effect's strength at one probe (module notes: smooth and hysteretic).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Eased {
    /// 0..1.
    pub strength: f32,
    on: bool,
}

impl Eased {
    /// What the strength goes towards for a rule's value `target`: the value while on, 0 while
    /// off; on from `law.on`, off again only at or under `law.off`.
    fn goal(&mut self, target: f32, law: &Law) -> f32 {
        let t = unit(target);
        if self.on {
            if t <= law.off {
                self.on = false;
            }
        } else if t >= law.on {
            self.on = true;
        }
        if self.on { t } else { 0.0 }
    }

    /// At its goal at once (a probe new to its slot).
    pub fn settle(target: f32, law: &Law) -> Eased {
        let mut gate = Eased { strength: 0.0, on: false };
        let strength = gate.goal(target, law);
        Eased { strength, on: gate.on }
    }

    /// `dt` seconds on with the rule's value `target` held: exact for any `dt`, so the frames a
    /// time is cut into change nothing. A time not finite or not positive moves nothing.
    pub fn step(&mut self, target: f32, dt: f32, law: &Law) -> f32 {
        let goal = self.goal(target, law);
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        let tau = (if goal > self.strength { law.rise } else { law.fall }).max(1.0e-3);
        let share = -(-dt / tau).exp_m1();
        self.strength = unit(self.strength + (goal - self.strength) * share);
        self.strength
    }
}

/// Far-ring probes stepped a frame (the near ring's are all stepped) [design: each far probe
/// eight times a second at 60 frames].
pub const FAR_PER_FRAME: usize = 8;
/// How far from the camera a probe still counts for what is drawn, per effect, units; a probe
/// counts whole up to [`REACH_WHOLE`] of it [design: mist is seen from afar, insects and litter
/// only close].
pub const REACH: [f32; EFFECTS] = [2600.0, 1800.0, 700.0, 900.0];
pub const REACH_WHOLE: f32 = 0.3;
/// A longer frame counts as this many seconds for the easing [design: a hitch is no jump].
pub const LONGEST_STEP: f32 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Slot {
    /// The probe the strengths belong to.
    id: Option<ProbeId>,
    eased: [Eased; EFFECTS],
    /// The field's clock when it was last stepped.
    stamp: f64,
}

impl Slot {
    const EMPTY: Slot = Slot { id: None, eased: [Eased { strength: 0.0, on: false }; EFFECTS], stamp: 0.0 };
}

/// The strengths, probe by probe (ground_probe.rs's slots).
#[derive(Clone, Debug)]
pub struct FxField {
    slots: [Slot; PROBES],
    clock: f64,
    /// The next far-ring slot to step.
    cursor: usize,
}

impl Default for FxField {
    fn default() -> Self {
        FxField { slots: [Slot::EMPTY; PROBES], clock: 0.0, cursor: 0 }
    }
}

impl FxField {
    /// One frame of `dt` seconds: the near ring's probes and the frame's few far ones, each over
    /// its own elapsed time, with the wind's gust at Bevy world (x, z) from `gust`.
    pub fn step(&mut self, probes: &ProbeField, air: &Air, gust: impl Fn(Vec2) -> f32, dt: f32) {
        let dt = if dt.is_finite() { dt.clamp(0.0, LONGEST_STEP) } else { 0.0 };
        self.clock += f64::from(dt);
        for i in 0..RING_PROBES {
            self.step_slot(i, probes, air, &gust);
        }
        let far = PROBES - RING_PROBES;
        for _ in 0..FAR_PER_FRAME.min(far) {
            let i = RING_PROBES + self.cursor % far;
            self.cursor = (self.cursor + 1) % far;
            self.step_slot(i, probes, air, &gust);
        }
    }

    fn step_slot(&mut self, i: usize, probes: &ProbeField, air: &Air, gust: &impl Fn(Vec2) -> f32) {
        let slot = &mut self.slots[i];
        let Some(p) = probes.get(i).filter(|p| p.known) else {
            slot.id = None;
            return;
        };
        let wanted = targets(true, &p.read, air, gust(p.world_xz()));
        if slot.id == Some(p.id()) {
            let dt = (self.clock - slot.stamp) as f32;
            for (k, e) in slot.eased.iter_mut().enumerate() {
                e.step(wanted[k], dt, &LAWS[k]);
            }
        } else {
            slot.id = Some(p.id());
            slot.eased = std::array::from_fn(|k| Eased::settle(wanted[k], &LAWS[k]));
        }
        slot.stamp = self.clock;
    }

    /// The probe in slot `i` and its strengths, where the slot's strengths are that probe's.
    fn held<'a>(&self, i: usize, probes: &'a ProbeField) -> Option<(&'a Probe, [f32; EFFECTS])> {
        let slot = &self.slots[i];
        let p = probes.get(i).filter(|p| p.known && slot.id == Some(p.id()))?;
        Some((p, slot.eased.map(|e| e.strength)))
    }

    /// The strengths about a camera at Bevy world (x, z): each probe's weighed by its distance
    /// ([`REACH`]) and the ground it stands for (its ring's spacing), 0 with nothing in reach.
    pub fn gather(&self, probes: &ProbeField, eye_xz: Vec2) -> [f32; EFFECTS] {
        let (mut sum, mut weight) = ([0.0f32; EFFECTS], [0.0f32; EFFECTS]);
        for i in 0..PROBES {
            let Some((p, strengths)) = self.held(i, probes) else { continue };
            let d = p.world_xz().distance(eye_xz);
            let area = p.spacing() / SPACING[0];
            for k in 0..EFFECTS {
                let w = (1.0 - smoothstep(REACH[k] * REACH_WHOLE, REACH[k], d)) * area;
                sum[k] += strengths[k] * w;
                weight[k] += w;
            }
        }
        std::array::from_fn(|k| if weight[k] > 0.0 && sum[k].is_finite() { unit(sum[k] / weight[k]) } else { 0.0 })
    }
}

/// A place an effect is asked for: for an emitter to come ([`GroundFx::sites`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Site {
    /// On the ground, Bevy world.
    pub world: Vec3,
    /// 0..1, eased.
    pub strength: f32,
    /// The probe's own random number: the same for the same place every time.
    pub seed: u32,
    /// The side of the square of ground the place stands for, units.
    pub spacing: f32,
}

/// What the ground asks for now (module notes).
#[derive(Resource, Default)]
pub struct GroundFx {
    /// Made when the probes first run, dropped with the row off.
    field: Option<Box<FxField>>,
    /// The strengths about the camera, by [`Effect`].
    strengths: [f32; EFFECTS],
    /// The values last logged, in tenths.
    told: Option<[i32; EFFECTS]>,
}

impl GroundFx {
    /// An effect's strength about the camera, 0..1, before [`intensity`].
    pub fn strength(&self, effect: Effect) -> f32 {
        self.strengths[effect as usize]
    }

    /// The places that ask for `effect` now (strength above 0), from the probes they were eased
    /// on. **The seam for emitters**: ground_spawn.rs reads it.
    pub fn sites<'a>(&'a self, probes: &'a GroundProbes, effect: Effect) -> impl Iterator<Item = Site> + 'a {
        let k = effect as usize;
        let both = self.field.as_deref().zip(probes.field());
        both.into_iter().flat_map(move |(fx, field)| {
            (0..PROBES).filter_map(move |i| {
                let (p, strengths) = fx.held(i, field)?;
                (strengths[k] > 0.0).then(|| Site { world: p.world(), strength: strengths[k], seed: p.seed, spacing: p.spacing() })
            })
        })
    }

    fn busy(&self) -> bool {
        self.field.is_some() || self.strengths != [0.0; EFFECTS]
    }

    /// Nothing asked for and nothing held.
    fn rest(&mut self) {
        self.field = None;
        self.strengths = [0.0; EFFECTS];
        self.told = None;
    }
}

/// The air's mist density gains at most this much from the probes' mist, at full Volumetric
/// light strength [design, start value: under air_moisture.rs's own mist, four times the
/// medium's base].
pub const AIR_MIST_SIGMA: f32 = 9.0e-5;
/// The air's ground dust is at most this many times thicker again in full blown dust [design,
/// start value].
pub const AIR_DUST_GAIN: f32 = 2.0;
/// The most the gain can be.
pub const INTENSITY_MOST: f32 = 2.0;

/// The stored gain's bits (an `f32`; 1 at the start).
static INTENSITY: AtomicU32 = AtomicU32::new(0x3f80_0000);

/// The gain over what is drawn, 0..=[`INTENSITY_MOST`]: the stored one times the test aid's.
pub fn intensity() -> f32 {
    let aid = match *AID {
        Aid::Gain(g) => g,
        Aid::Off => 0.0,
        Aid::None | Aid::Log => 1.0,
    };
    (f32::from_bits(INTENSITY.load(Ordering::Relaxed)) * aid).clamp(0.0, INTENSITY_MOST)
}

/// Store the gain (for a settings row to come): held to 0..=[`INTENSITY_MOST`], a value not a
/// number counting as 1.
pub fn set_intensity(gain: f32) {
    let gain = if gain.is_finite() { gain.clamp(0.0, INTENSITY_MOST) } else { 1.0 };
    INTENSITY.store(gain.to_bits(), Ordering::Relaxed);
}

/// [`air_mist_sigma`] with its inputs given: `sigma` itself, exactly, with no mist, gain or
/// strength.
pub fn mist_sigma_with(sigma: f32, mist: f32, gain: f32, strength: f32) -> f32 {
    let m = unit(mist) * if gain.is_finite() { gain.clamp(0.0, INTENSITY_MOST) } else { 0.0 };
    if m <= 0.0 || !strength.is_finite() || strength <= 0.0 {
        return sigma;
    }
    sigma + AIR_MIST_SIGMA * strength * m
}

/// [`air_dust_sigma`] with its inputs given: `sigma` itself, exactly, with no dust or gain.
pub fn dust_sigma_with(sigma: f32, dust: f32, gain: f32) -> f32 {
    let d = unit(dust) * if gain.is_finite() { gain.clamp(0.0, INTENSITY_MOST) } else { 0.0 };
    if d <= 0.0 {
        return sigma;
    }
    sigma * (1.0 + AIR_DUST_GAIN * d)
}

/// The local medium's mist density (medium_air_local.rs, after air_moisture.rs's own) with the
/// probes' mist about the camera added, at Volumetric light's `strength`: `sigma` itself, bit
/// for bit, with the row off or no mist. **The seam for the mist's draw.**
pub fn air_mist_sigma(sigma: f32, fx: Option<&GroundFx>, strength: f32) -> f32 {
    match fx {
        Some(f) => mist_sigma_with(sigma, f.strength(Effect::Mist), intensity(), strength),
        None => sigma,
    }
}

/// The local medium's ground dust density (medium_air_local.rs, after dust_wet.rs's factor)
/// thickened by the probes' blown dust about the camera: `sigma` itself, bit for bit, with the
/// row off or no dust. **The seam for the dust's draw.**
pub fn air_dust_sigma(sigma: f32, fx: Option<&GroundFx>) -> f32 {
    match fx {
        Some(f) => dust_sigma_with(sigma, f.strength(Effect::Dust), intensity()),
        None => sigma,
    }
}

/// The test aid `NVF_GROUND_FX`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Aid {
    None,
    Off,
    Log,
    Gain(f32),
}

pub fn parse_aid(value: Option<&str>) -> Aid {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("0" | "off") => Aid::Off,
        Some("log") => Aid::Log,
        Some(v) => match v.parse::<f32>() {
            Ok(g) if g.is_finite() && g > 0.0 => Aid::Gain(g.min(INTENSITY_MOST)),
            Ok(g) if g == 0.0 => Aid::Off,
            _ => Aid::None,
        },
        None => Aid::None,
    }
}

static AID: std::sync::LazyLock<Aid> = std::sync::LazyLock::new(|| parse_aid(std::env::var("NVF_GROUND_FX").ok().as_deref()));

/// Whether the effects run: the row (and Advanced weather) on and the aid not off.
pub fn on() -> bool {
    *AID != Aid::Off && weather_options::on(Choice::GroundEffects)
}

/// Each frame after the probes: step the strengths and gather what is asked for about the camera
/// (module notes). Off, or without probes: zeroed once, then nothing.
pub fn update_fx(
    mut fx: ResMut<GroundFx>,
    probes: Option<Res<GroundProbes>>,
    (sky, wind): (Option<Res<crate::sky::SkyState>>, Option<Res<crate::wind_field::WindState>>),
    camera: Query<&Transform, crate::fly::WorldCamera>,
    time: Res<Time>,
) {
    let field = probes.as_deref().and_then(GroundProbes::field).filter(|_| on());
    let (Some(field), Some(sky), Ok(cam)) = (field, sky.as_deref(), camera.single()) else {
        if fx.busy() {
            fx.rest();
        }
        return;
    };
    let wind = wind.as_deref();
    let air = Air { wind: wind.map_or(0.0, crate::wind_field::WindState::strength), sun_elevation: sky.sun_elevation(), fall: crate::rain_haze::sky_fall(sky).intensity };
    let eased = fx.field.get_or_insert_with(Box::default);
    eased.step(field, &air, |xz| wind.map_or(0.5, |w| w.gust(xz)), time.delta_secs());
    let strengths = eased.gather(field, Vec2::new(cam.translation.x, cam.translation.z));
    fx.strengths = strengths;
    if *AID == Aid::Log {
        let tenths = strengths.map(|s| (s * 10.0).round() as i32);
        if fx.told != Some(tenths) {
            fx.told = Some(tenths);
            info!("ground fx: mist {:.2}, dust {:.2}, insects {:.2}, litter {:.2} (wind {:.2}, sun {:.0} deg, fall {:.2})", strengths[0], strengths[1], strengths[2], strengths[3], air.wind, air.sun_elevation, air.fall);
        }
    }
}

/// The ground's effects: their resource and their frame's step, after the probes'.
pub struct GroundFxPlugin;

impl Plugin for GroundFxPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<GroundFx>().add_systems(Update, update_fx.after(crate::ground_probe::update_probes).run_if(nvf_play::photo_mode::view_live));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;
    const CALM_NIGHT: Air = Air { wind: 0.05, sun_elevation: -20.0, fall: 0.0 };
    const CALM_NOON: Air = Air { wind: 0.05, sun_elevation: 60.0, fall: 0.0 };
    const WINDY_NOON: Air = Air { wind: 0.7, sun_elevation: 60.0, fall: 0.0 };

    fn shore() -> Reading {
        Reading { margin: 1.0, water: Some(0.0), ground: 10.0, ..Reading::NONE }
    }

    fn hollow() -> Reading {
        Reading { hollow: 150.0, ..Reading::NONE }
    }

    fn sand() -> Reading {
        Reading { kind: GroundKind::Sand, ..Reading::NONE }
    }

    fn meadow() -> Reading {
        Reading { kind: GroundKind::Grass, ..Reading::NONE }
    }

    #[test]
    fn mist_needs_calm_air_water_or_a_hollow_and_open_sky() {
        assert!(mist_target(&shore(), &CALM_NIGHT) > 0.95);
        assert!(mist_target(&hollow(), &CALM_NIGHT) > 0.95);
        // Flat dry ground away from water: none, whatever the hour.
        assert_eq!(mist_target(&Reading::NONE, &CALM_NIGHT), 0.0);
        // A rise is no hollow, and a steep hollow holds none.
        assert_eq!(mist_target(&Reading { hollow: -150.0, ..Reading::NONE }, &CALM_NIGHT), 0.0);
        assert_eq!(mist_target(&Reading { slope: 0.8, ..hollow() }, &CALM_NIGHT), 0.0);
        // Wind blows it off.
        assert_eq!(mist_target(&shore(), &Air { wind: 0.5, ..CALM_NIGHT }), 0.0);
        let breeze = mist_target(&shore(), &Air { wind: 0.25, ..CALM_NIGHT });
        assert!(breeze > 0.0 && breeze < 0.9, "{breeze}");
        // None under cover.
        assert_eq!(mist_target(&Reading { open: 0.0, ..shore() }, &CALM_NIGHT), 0.0);
        // The cool hours, or after rain: none at a dry noon, some at noon on wet ground.
        assert_eq!(mist_target(&shore(), &CALM_NOON), 0.0);
        assert!(mist_target(&Reading { wet: 0.6, ..shore() }, &CALM_NOON) > 0.95);
        // A downpour beats it down.
        assert_eq!(mist_target(&shore(), &Air { fall: 1.0, ..CALM_NIGHT }), 0.0);
        // It only ever falls as the wind rises.
        let mut last = 1.0;
        for k in 0..=100 {
            let m = mist_target(&shore(), &Air { wind: k as f32 / 100.0, ..CALM_NIGHT });
            assert!(m <= last + 1e-6);
            last = m;
        }
    }

    #[test]
    fn dust_needs_dry_open_ground_and_wind_and_wet_ground_lays_it() {
        assert!(dust_target(&sand(), &WINDY_NOON, 0.5) > 0.95);
        // No wind, no dust; a gust lifts what a lull does not.
        assert_eq!(dust_target(&sand(), &CALM_NOON, 1.0), 0.0);
        let breeze = Air { wind: 0.3, ..CALM_NOON };
        assert_eq!(dust_target(&sand(), &breeze, 0.0), 0.0);
        assert!(dust_target(&sand(), &breeze, 1.0) > 0.1);
        // By the ground: sand over soil over rock over grass; none from metal or wood.
        let by = |kind| dust_target(&Reading { kind, ..Reading::NONE }, &WINDY_NOON, 0.5);
        assert!(by(GroundKind::Sand) > by(GroundKind::Dirt) && by(GroundKind::Dirt) > by(GroundKind::Road));
        assert!(by(GroundKind::Road) > by(GroundKind::Rock) && by(GroundKind::Rock) > by(GroundKind::Grass));
        assert_eq!(by(GroundKind::Other), 0.0);
        // Wet ground lays it, by the one curve every dust shares; damp ground lays some.
        assert_eq!(dust_target(&Reading { wet: crate::dust_wet::DAMP_FULL, ..sand() }, &WINDY_NOON, 0.5), 0.0);
        assert_eq!(dust_target(&Reading { wet: 1.0, ..sand() }, &WINDY_NOON, 0.5), 0.0);
        let damp = dust_target(&Reading { wet: 0.15, ..sand() }, &WINDY_NOON, 0.5);
        assert!(damp > 0.0 && damp < dust_target(&sand(), &WINDY_NOON, 0.5), "{damp}");
        let mut last = 1.0;
        for k in 0..=100 {
            let d = dust_target(&Reading { wet: k as f32 / 100.0, ..sand() }, &WINDY_NOON, 0.5);
            assert!(d <= last + 1e-6, "never more dust on wetter ground");
            last = d;
        }
        // None under cover, in rain or snow, or under water; little at the water's edge.
        assert_eq!(dust_target(&Reading { open: 0.0, ..sand() }, &WINDY_NOON, 0.5), 0.0);
        assert_eq!(dust_target(&sand(), &Air { fall: 0.5, ..WINDY_NOON }, 0.5), 0.0);
        assert_eq!(dust_target(&Reading { ground: -20.0, water: Some(0.0), margin: 1.0, ..sand() }, &WINDY_NOON, 0.5), 0.0);
        assert!(dust_target(&Reading { margin: 1.0, ..sand() }, &WINDY_NOON, 0.5) <= DUST_AT_WATER + 1e-6);
    }

    #[test]
    fn insects_need_growth_a_warm_calm_dry_day() {
        assert!(insect_target(&meadow(), &CALM_NOON) > 0.95);
        assert_eq!(insect_target(&meadow(), &CALM_NIGHT), 0.0);
        assert_eq!(insect_target(&meadow(), &WINDY_NOON), 0.0);
        assert_eq!(insect_target(&Reading { wet: 0.5, ..meadow() }, &CALM_NOON), 0.0);
        assert_eq!(insect_target(&meadow(), &Air { fall: 0.5, ..CALM_NOON }), 0.0);
        assert_eq!(insect_target(&Reading { kind: GroundKind::Rock, ..Reading::NONE }, &CALM_NOON), 0.0);
        let at_water = insect_target(&Reading { kind: GroundKind::Rock, ..shore() }, &CALM_NOON);
        assert!((at_water - INSECT_AT_WATER).abs() < 1e-5);
        // None under cover.
        assert_eq!(insect_target(&Reading { open: 0.0, ..meadow() }, &CALM_NOON), 0.0);
    }

    #[test]
    fn litter_needs_growth_or_soil_and_wind_and_wet_ground_holds_it() {
        assert!(litter_target(&meadow(), &WINDY_NOON, 0.5) > 0.95);
        // No wind, no litter; a gust lifts what a lull does not.
        assert_eq!(litter_target(&meadow(), &CALM_NOON, 1.0), 0.0);
        let breeze = Air { wind: 0.25, ..CALM_NOON };
        assert_eq!(litter_target(&meadow(), &breeze, 0.0), 0.0);
        assert!(litter_target(&meadow(), &breeze, 1.0) > 0.1);
        // By the ground: growth over soil over paving; none from sand, rock, metal or wood.
        let by = |kind| litter_target(&Reading { kind, ..Reading::NONE }, &WINDY_NOON, 0.5);
        assert!(by(GroundKind::Grass) > by(GroundKind::Dirt) && by(GroundKind::Dirt) > by(GroundKind::Road) && by(GroundKind::Road) > 0.0);
        for kind in [GroundKind::Sand, GroundKind::Rock, GroundKind::Other] {
            assert_eq!(by(kind), 0.0, "{kind:?}");
        }
        // Wet ground and a heavy fall hold it down; a roof keeps most of the wind off; none
        // under water. Night makes no difference.
        assert_eq!(litter_target(&Reading { wet: 0.7, ..meadow() }, &WINDY_NOON, 0.5), 0.0);
        assert_eq!(litter_target(&meadow(), &Air { fall: 0.8, ..WINDY_NOON }, 0.5), 0.0);
        let covered = litter_target(&Reading { open: 0.0, ..meadow() }, &WINDY_NOON, 0.5);
        assert!((covered - LITTER_UNDER_COVER * litter_target(&meadow(), &WINDY_NOON, 0.5)).abs() < 1e-5);
        assert_eq!(litter_target(&Reading { ground: -20.0, water: Some(0.0), margin: 1.0, ..meadow() }, &WINDY_NOON, 0.5), 0.0);
        assert_eq!(litter_target(&meadow(), &Air { sun_elevation: -20.0, ..WINDY_NOON }, 0.5), litter_target(&meadow(), &WINDY_NOON, 0.5));
        let mut last = 0.0;
        for k in 0..=100 {
            let l = litter_target(&meadow(), &Air { wind: k as f32 / 100.0, ..CALM_NOON }, 0.5);
            assert!(l >= last - 1e-6, "never less litter in more wind");
            last = l;
        }
    }

    #[test]
    fn the_row_off_asks_for_nothing_and_wild_numbers_stay_in_range() {
        for r in [shore(), hollow(), sand(), meadow()] {
            for air in [CALM_NIGHT, CALM_NOON, WINDY_NOON] {
                assert_eq!(targets(false, &r, &air, 1.0), [0.0; EFFECTS]);
                assert_eq!(targets(true, &r, &air, 0.5), [mist_target(&r, &air), dust_target(&r, &air, 0.5), insect_target(&r, &air), litter_target(&r, &air, 0.5)]);
            }
        }
        let wild = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0, 0.5, 1.0e30];
        for &a in &wild {
            for &b in &wild {
                for &c in &wild {
                    let r = Reading { margin: a, hollow: b, slope: c, open: b, wet: a, ground: c, water: Some(b), ..Reading::NONE };
                    for t in targets(true, &r, &Air { wind: a, sun_elevation: b, fall: c }, a) {
                        assert!((0.0..=1.0).contains(&t), "{t} for {a} {b} {c}");
                    }
                }
            }
        }
        // The air's seams give back what they were given, bit for bit, with nothing to add.
        let sigma = 1.234_567e-5_f32;
        let idle = GroundFx::default();
        assert_eq!(air_mist_sigma(sigma, None, 1.0).to_bits(), sigma.to_bits());
        assert_eq!(air_dust_sigma(sigma, None).to_bits(), sigma.to_bits());
        assert_eq!(air_mist_sigma(sigma, Some(&idle), 1.0).to_bits(), sigma.to_bits());
        assert_eq!(air_dust_sigma(sigma, Some(&idle)).to_bits(), sigma.to_bits());
        for (mist, gain, strength) in [(0.0, 1.0, 1.0), (1.0, 0.0, 1.0), (1.0, 1.0, 0.0), (f32::NAN, 1.0, 1.0), (1.0, f32::NAN, 1.0), (1.0, 1.0, f32::NAN)] {
            assert_eq!(mist_sigma_with(sigma, mist, gain, strength).to_bits(), sigma.to_bits());
        }
        for (dust, gain) in [(0.0, 1.0), (1.0, 0.0), (f32::NAN, 1.0), (1.0, f32::NAN)] {
            assert_eq!(dust_sigma_with(sigma, dust, gain).to_bits(), sigma.to_bits());
        }
        // And add in proportion, within the gain's bound.
        assert!((mist_sigma_with(sigma, 1.0, 1.0, 1.0) - (sigma + AIR_MIST_SIGMA)).abs() < 1e-10);
        assert!((mist_sigma_with(sigma, 0.5, 9.0, 0.5) - (sigma + AIR_MIST_SIGMA * 0.5)).abs() < 1e-10);
        assert!((dust_sigma_with(sigma, 1.0, 1.0) - sigma * (1.0 + AIR_DUST_GAIN)).abs() < 1e-10);
        assert!(dust_sigma_with(sigma, 0.5, 1.0) > sigma && dust_sigma_with(sigma, 0.5, 1.0) < dust_sigma_with(sigma, 1.0, 1.0));
    }

    #[test]
    fn a_strength_switches_on_high_and_off_low_and_never_jumps() {
        let law = LAWS[Effect::Dust as usize];
        let between = 0.5 * (law.on + law.off);
        // Coming up: nothing between the thresholds, on from the upper one.
        let mut e = Eased::default();
        for _ in 0..600 {
            assert_eq!(e.step(between, DT, &law), 0.0);
        }
        let mut last = 0.0;
        for _ in 0..3000 {
            let s = e.step(law.on, DT, &law);
            assert!(s >= last && s - last <= law.on * DT / law.rise + 1e-6, "{last} -> {s}");
            last = s;
        }
        assert!((last - law.on).abs() < 1e-3, "it gets there: {last}");
        // Going down: held between the thresholds, off only at the lower one.
        for _ in 0..3000 {
            last = e.step(between, DT, &law);
        }
        assert!((last - between).abs() < 1e-3, "still on at {between}: {last}");
        for _ in 0..3000 {
            let s = e.step(law.off, DT, &law);
            assert!(s <= last + 1e-7 && last - s <= DT / law.fall + 1e-6, "{last} -> {s}");
            last = s;
        }
        assert!(last < 1e-3, "off: {last}");
        // A value flickering across one threshold does not chatter: it stays as it was.
        let mut e = Eased::settle(1.0, &law);
        assert_eq!(e.strength, 1.0);
        for k in 0..2000 {
            e.step(if k % 2 == 0 { law.on - 0.01 } else { law.on + 0.01 }, DT, &law);
        }
        assert!(e.strength > law.on - 0.05, "{}", e.strength);
        let mut e = Eased::default();
        for k in 0..2000 {
            e.step(if k % 2 == 0 { law.off - 0.01 } else { law.off + 0.01 }, DT, &law);
        }
        assert_eq!(e.strength, 0.0);
        // A probe new to its slot is at its goal at once, on either side.
        assert_eq!(Eased::settle(between, &law).strength, 0.0);
        assert_eq!(Eased::settle(0.8, &law).strength, 0.8);
    }

    #[test]
    fn the_frames_a_time_is_cut_into_do_not_change_a_strength() {
        for law in LAWS {
            let run = |frames: u32, from: f32, to: f32| {
                let mut e = Eased::settle(from, &law);
                for _ in 0..frames {
                    e.step(to, 12.0 / frames as f32, &law);
                }
                e.strength
            };
            for (from, to) in [(0.0, 1.0), (1.0, 0.0), (0.9, 0.5)] {
                let one = run(1, from, to);
                for frames in [7, 360, 1728] {
                    assert!((run(frames, from, to) - one).abs() < 2e-3, "{law:?} {from} -> {to} in {frames} frames");
                }
            }
            // A paused or broken clock moves nothing.
            let mut e = Eased::settle(1.0, &law);
            for dt in [0.0, -1.0, f32::NAN, f32::INFINITY] {
                assert_eq!(e.step(0.0, dt, &law), 1.0, "{dt}");
            }
        }
    }

    /// Probes about the origin: a misty shore east of game x = 400, dry sand elsewhere.
    fn probes() -> ProbeField {
        let mut f = ProbeField::default();
        f.follow(Vec2::ZERO);
        for _ in 0..PROBES {
            f.refresh(DT, |_, at| Some(if at.x > 400.0 { shore() } else { sand() }));
        }
        assert_eq!(f.counts(), (PROBES, PROBES));
        f
    }

    #[test]
    fn what_is_drawn_follows_the_ground_about_the_camera() {
        let field = probes();
        let mut fx = FxField::default();
        // A new place is settled once every probe was stepped: the far ring takes its turns.
        for _ in 0..(PROBES - RING_PROBES).div_ceil(FAR_PER_FRAME) {
            fx.step(&field, &CALM_NIGHT, |_| 0.5, DT);
        }
        let west = fx.gather(&field, Vec2::new(-600.0, 0.0));
        let mid = fx.gather(&field, Vec2::new(300.0, 0.0));
        let east = fx.gather(&field, Vec2::new(1500.0, 0.0));
        let mist = Effect::Mist as usize;
        assert!(west[mist] < mid[mist] && mid[mist] < east[mist], "mist grows towards the shore: {west:?} {mid:?} {east:?}");
        assert!(east[mist] > 0.45 && west[mist] < 0.3, "{west:?} {east:?}");
        assert_eq!(west[Effect::Dust as usize], 0.0, "calm: no dust");
        assert_eq!(fx.gather(&field, Vec2::new(1.0e6, 0.0)), [0.0; EFFECTS], "nothing in reach");
        assert_eq!(fx.gather(&field, Vec2::new(f32::NAN, 0.0)), [0.0; EFFECTS]);
        // The wind gets up: the mist goes and the dust comes, smoothly, a frame at a time.
        let mut last = fx.gather(&field, Vec2::ZERO);
        for frame in 0..(90.0 / DT) as usize {
            fx.step(&field, &WINDY_NOON, |_| 0.5, DT);
            let now = fx.gather(&field, Vec2::ZERO);
            for k in 0..EFFECTS {
                assert!((now[k] - last[k]).abs() < 0.02, "frame {frame}, effect {k}: {} -> {}", last[k], now[k]);
            }
            last = now;
        }
        assert!(last[mist] < 0.1 && last[Effect::Dust as usize] > 0.5, "{last:?}");
        // The places an emitter would take: the sandy probes, each at its probe.
        let dusty = (0..PROBES).filter_map(|i| fx.held(i, &field)).filter(|(_, s)| s[Effect::Dust as usize] > 0.0).count();
        assert!(dusty > PROBES / 4, "{dusty} dusty places");
        for (p, s) in (0..PROBES).filter_map(|i| fx.held(i, &field)) {
            assert!(s.iter().all(|v| (0.0..=1.0).contains(v)));
            assert!(s[Effect::Dust as usize] == 0.0 || p.read.kind == GroundKind::Sand);
        }
    }

    #[test]
    fn a_slot_that_changes_its_probe_starts_from_that_probes_own_value() {
        let mut field = probes();
        let mut fx = FxField::default();
        for _ in 0..16 {
            fx.step(&field, &WINDY_NOON, |_| 0.5, DT);
        }
        let before: Vec<_> = (0..PROBES).filter_map(|i| fx.held(i, &field).map(|(p, s)| (p.id(), s))).collect();
        assert_eq!(before.len(), PROBES);
        // The camera walks two near spacings west: two columns of the near ring are new probes,
        // not read yet, so their slots hold nothing until they are.
        field.follow(Vec2::new(-2.0 * SPACING[0], 0.0));
        fx.step(&field, &WINDY_NOON, |_| 0.5, DT);
        let held = (0..PROBES).filter_map(|i| fx.held(i, &field)).count();
        assert_eq!(held, PROBES - 2 * 8);
        for (p, s) in (0..PROBES).filter_map(|i| fx.held(i, &field)) {
            let was = before.iter().find(|(id, _)| *id == p.id()).expect("a kept probe");
            assert!((s[1] - was.1[1]).abs() < 0.08, "kept probes carry on");
        }
        // Read (as ground that gives no dust): they take their own value at once, not the old slot's.
        for _ in 0..4 {
            field.refresh(DT, |_, _| Some(Reading { kind: GroundKind::Other, ..Reading::NONE }));
        }
        fx.step(&field, &WINDY_NOON, |_| 0.5, DT);
        let fresh: Vec<_> = (0..RING_PROBES).filter_map(|i| fx.held(i, &field)).filter(|(p, _)| !before.iter().any(|(id, _)| *id == p.id())).collect();
        assert!(!fresh.is_empty());
        for (_, s) in fresh {
            assert_eq!(s[Effect::Dust as usize], 0.0, "no dust from ground that gives none, at once");
        }
    }

    #[test]
    fn the_sites_are_the_probes_that_ask_and_the_gain_stays_in_range() {
        let field = probes();
        let mut eased = FxField::default();
        for _ in 0..16 {
            eased.step(&field, &CALM_NOON, |_| 0.5, DT);
        }
        // Grass nowhere, a shore east: insects only at the water's edge.
        let want = eased.gather(&field, Vec2::new(1500.0, 0.0));
        let facade = GroundProbes::holding(field);
        let fx = GroundFx { field: Some(Box::new(eased)), strengths: want, told: None };
        assert!(fx.strength(Effect::Insects) > 0.0 && fx.busy());
        let sites: Vec<Site> = fx.sites(&facade, Effect::Insects).collect();
        assert!(!sites.is_empty());
        for s in &sites {
            let p = facade.nearest(Vec2::new(s.world.x, s.world.z)).expect("a site is a probe");
            assert!(p.game_xy().x > 400.0 && s.seed == p.seed && s.spacing == p.spacing() && s.world == p.world());
            assert!((s.strength - INSECT_AT_WATER).abs() < 1e-4);
        }
        assert_eq!(fx.sites(&facade, Effect::Dust).count(), 0, "calm: no dusty place");
        assert_eq!(fx.sites(&GroundProbes::default(), Effect::Insects).count(), 0, "no probes, no sites");
        let mut fx = fx;
        fx.rest();
        assert!(!fx.busy() && fx.sites(&facade, Effect::Insects).count() == 0);
        // The gain: stored within its range, a broken number counting as 1.
        for (given, stored) in [(0.5, 0.5), (9.0, INTENSITY_MOST), (-1.0, 0.0), (f32::NAN, 1.0), (1.0, 1.0)] {
            set_intensity(given);
            assert_eq!(f32::from_bits(INTENSITY.load(Ordering::Relaxed)), stored);
            assert!((0.0..=INTENSITY_MOST).contains(&intensity()));
        }
    }

    #[test]
    fn the_aid_reads_off_log_and_a_gain() {
        assert_eq!(parse_aid(None), Aid::None);
        assert_eq!(parse_aid(Some("0")), Aid::Off);
        assert_eq!(parse_aid(Some(" OFF ")), Aid::Off);
        assert_eq!(parse_aid(Some("log")), Aid::Log);
        assert_eq!(parse_aid(Some("0.5")), Aid::Gain(0.5));
        assert_eq!(parse_aid(Some("0.0")), Aid::Off);
        assert_eq!(parse_aid(Some("7")), Aid::Gain(INTENSITY_MOST));
        assert_eq!(parse_aid(Some("nan")), Aid::None);
        assert_eq!(parse_aid(Some("mist")), Aid::None);
    }
}
