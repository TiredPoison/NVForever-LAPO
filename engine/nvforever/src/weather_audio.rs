//! The weather heard where the player stands (`graphics.rs` switch `advanced-weather`; weather phase 4,
//! package 10). An engineering choice of NVForever's own, not a fact about the original game [design;
//! one weather state read by materials, atmosphere and audio alike follows Weick and Zhou, "Simulating
//! Tropical Weather in Far Cry 6", GDC 2022, guide section 01; no code or numbers taken. The sound
//! shaping itself is an NVForever adaptation beyond the talk].
//!
//! Nothing here plays a new loop or ships a sound: the weather's own loops (weather_fx.rs, its
//! Precipitation and Wind sounds, which it starts and stops as before) are shaped by their volume
//! share ([`nvf_play::sfx::LoopScale`], the share the heartbeat already uses), and a step in a puddle
//! adds a quiet layer of the engine's own wading footstep (the footstep family anim_sounds.rs plays
//! for feet under water).
//!
//! - **The decision** ([`mix`], pure): from what the place gives ([`MixInputs`]) the mix
//!   ([`WeatherMix`]): the rain loop's gain and the low-pass it would take, the roof over the player,
//!   the wind loop's gain, a drip presence and how wet the last footstep was. Off, indoors or with no
//!   rain falling: [`WeatherMix::NEUTRAL`], the loops exactly as weather_fx.rs plays them.
//! - **Shelter**: the rain reaching the camera's place by the cover's level-aware answer
//!   ([`crate::rain_cover::RainCover::exposure_at_level`] along the streaks' slant, the part not known
//!   counted open: a sound must not drop for a place the cover has not measured yet). Fully under cover
//!   the rain loop keeps [`OTHER_GAIN`] of its level, under metal [`METAL_GAIN`] (rain drums on a
//!   metal roof and stays louder) [design]. Eased over [`SHELTER_SECS`] by
//!   [`crate::rain_wet::relax`], so walking under an awning cross-fades in a fraction of a second at
//!   any frame rate; stepping out restores it the same way.
//! - **The field and the front**: the rain's local share at the camera
//!   ([`crate::rain_haze::LocalRain`]) is the rain field's own share (eased there over seconds) times
//!   a storm front's share (storm_front.rs, read here from [`crate::rain_haze::RainField::front`] at
//!   the camera). The two are taken apart: the field's share scales the rain loop down to its floor
//!   ([`LOCAL_FLOOR`]) where the field is thin, so a cell arriving is heard rising, and never below
//!   it; the front's share (held to 0..1) multiplies after the floor, so ahead of an arriving front
//!   (or upwind of a leaving one) the loop's share reaches 0, silence, and comes back as the front's
//!   soft edge (some 6,000 units) crosses the player. A share over the mean (behind the front during
//!   a change, or a heavy cell) cannot raise a loop over its recorded level
//!   ([`nvf_play::sfx::LoopScale`] is a share of 0..1), so it stays whole there. With no front the
//!   front's share is 1 exactly and the loop is as before.
//! - **Gusts**: the wind loop follows the shared gust at the camera ([`crate::wind_field::WindState::gust`],
//!   the function the grass and trees use), down by at most [`GUST_DEPTH`] in a lull.
//! - **Computed but not audible** (an incomplete item, plainly): the low-pass cutoff
//!   ([`WeatherMix::rain_lowpass`]) is worked out and logged but no sound is filtered, because the
//!   engine has no filter path for a stereo loop (see below); the drip presence
//!   ([`WeatherMix::drip_gain`]) is worked out and logged but nothing plays, because the data has no
//!   drip sound for it and the engine ships none. Under cover the rain only gets quieter; next to
//!   runoff nothing drips.
//! - **Wet footsteps**: a step [`crate::puddle_step::PuddleSteps`] reports in water this frame
//!   (fresh, [`STEP_FRESH`]) plays the wading footstep of the step's gait and side, once, at
//!   [`STEP_LAYER_GAIN`] times its strength, over the dry step anim_sounds.rs already played. The
//!   wading footstep is the one the engine's own footstep path resolves for feet in water
//!   (anim_sounds.rs `sound_heard`, its `KeySound::Foot` arm with the `"Water"` family): the same
//!   candidate list (`fnv_actor::anim_sounds::footstep_candidates`) looked up the same way (a SOUN's
//!   editor ID, any case, in the loaded sound forms, after every plugin's overrides), so a mod that
//!   replaces the footstep sounds replaces this layer with them; only the dry-ground fallback that
//!   list ends with is left out (no wading sound: no layer).
//! - **The volume row** (Weather audio volume, `weather_options::audio_volume`): the player's share
//!   for the weather's sounds multiplies the rain and wind loops' shares after the mix
//!   ([`with_volume`]), so a neutral mix under a lowered row still asks for the row's share. At
//!   full, and always with Advanced weather off, the shares are the mix's own, bit for bit. The
//!   wading footstep layer is a footstep and is not scaled. [`one_shot_gain`] gives weather_fx.rs
//!   the same share for the one-shot it plays itself.
//! - **Off, reset**: Advanced weather off or the aid off: every share this module set is taken away
//!   once (the loops at their full level again), and from the next frame on the system returns at its
//!   first test, before any query or cover work. Indoors: the same cleanup; the
//!   engine plays no weather loop indoors (weather_fx.rs). A travel or another worldspace
//!   ([`crate::rain_wet::PlaceTrack`]) and coming back out start from the place as it is, without a
//!   fade from the last one. Nothing is saved.
//! - **The lightning's thunder is not touched**: its timing, choice and playing stay weather_fx.rs's;
//!   this module never reads the lightning or its random numbers and sends no one-shot but the
//!   footstep layer.
//!
//! What a filter would add: the engine's per-sound low-pass ([`nvf_play::sfx::Pan::set_lowpass_hz`])
//! runs only on a sound with controls, and a sound with controls is mixed to one channel and panned
//! (sfx.rs `pan_frame`); giving the stereo rain loop controls would make it mono in the open. With a
//! stereo low-pass for loops the published cutoff would muffle the rain under cover (and colour a metal
//! roof brighter than wood or concrete) instead of only lowering it.
//!
//! Test aid `NVF_WEATHER_AUDIO`: `0` off, `log` a line every two seconds. Log lines: `weather audio:
//! rain gain ...` when the rain's or wind's gain changes by a tenth or the roof changes, `weather audio:
//! off (...)`, `weather audio: water footsteps ...` once.
//!
//! Cost [design; counted, not measured]: with Advanced weather off, one test a frame (and one pass over
//! at most [`OWN_MOST`] keys the frame it turns off). Outdoors while it rains: one level-aware cover
//! query and two grid lookups, one gust (three noise bands), a pass over the weather's few sounds and
//! some exponentials; dry: the cover query is skipped. A step in a puddle (a few a second): one
//! message. No allocation after the first wading-footstep lookup.

use crate::fly::FlyCam;
use crate::puddle_step::{PuddleSteps, Step};
use crate::rain_cover::{Exposure, RainCover, Surface, Under};
use crate::rain_runoff::{Drips, Runoff};
use crate::rain_wet::{relax, Place, PlaceTrack};
use crate::sky::SkyState;
use bevy::prelude::*;
use fnv_actor::anim_sounds::{footstep_candidates, Gait, Side};
use fnv_sim::FormId;
use fnv_world::sky::{WeatherSound, WeatherSoundKind};
use nvf_play::phys::cells::Space;
use nvf_play::phys::PhysState;
use nvf_play::player::MoveSpeeds;
use nvf_play::sfx::{LoopScale, ScaledSound, Sfx};
use std::collections::HashMap;

/// The rain loop's share fully under cover that is not metal, and under metal [design: about -10 dB
/// under wood, stone or concrete; about -5 dB under metal, which rings with the drops].
pub const OTHER_GAIN: f32 = 0.3;
pub const METAL_GAIN: f32 = 0.55;
/// The low-pass the rain would take in the open, fully under other cover and fully under metal, Hz
/// [design; published only, see the module notes]. Between them the cutoff moves in octaves.
pub const OPEN_CUTOFF_HZ: f32 = 20_000.0;
pub const OTHER_CUTOFF_HZ: f32 = 900.0;
pub const METAL_CUTOFF_HZ: f32 = 2_500.0;
/// Open at least this much: no filter at all [design].
pub const OPEN_FULL: f32 = 0.999;
/// Open less than this: a roof is over the player ([`Roof`]) [design].
pub const ROOF_BELOW: f32 = 0.5;
/// Seconds to 1/e for the shelter's cross-fade (open share and roof kind) [design: a fraction of a
/// second, so an awning's edge is heard as a step, not a cut].
pub const SHELTER_SECS: f32 = 0.25;
/// The local share's floor for the rain loop (rain_haze.rs's own floor) [design].
pub const LOCAL_FLOOR: f32 = crate::rain_haze::LOCAL_RANGE.0;
/// A front's share below this has no field share to divide out of the local one ([`mix`]); the
/// front then takes the loop to (nearly) nothing anyway [design].
const FRONT_EPS: f32 = 1.0e-3;
/// The most a lull takes off the wind loop (gust 0), as a share [design: slight].
pub const GUST_DEPTH: f32 = 0.2;
/// Seconds to 1/e for the gust heard [design: the field is smooth; this only rounds a re-anchor].
pub const GUST_SECS: f32 = 0.3;
/// The drip presence's reach from the nearest dripping rim, units (about 8.5 m), its time constant
/// in seconds, and its loudest share [design].
pub const DRIP_REACH: f32 = 600.0;
pub const DRIP_SECS: f32 = 1.0;
pub const DRIP_MOST: f32 = 0.35;
/// How long a step in water stays "wet" for the mix, seconds to 1/e [design].
pub const STEP_SECS: f32 = 0.6;
/// A step older than this (seconds, `Time<Virtual>`) is not layered [design: a step a frame or two
/// old is the one just heard; an older one is from before a pause or a load].
pub const STEP_FRESH: f64 = 0.3;
/// The wading footstep's share over a full-strength step in a puddle [design: a layer, under the dry
/// step it joins].
pub const STEP_LAYER_GAIN: f32 = 0.5;
/// The weather loops this module shapes at once at most [design: a change's two weathers have a
/// handful of sounds].
pub const OWN_MOST: usize = 8;
/// A share this close to 1 is no share: the key is taken away instead [design].
const NEUTRAL_EPS: f32 = 1.0e-4;
/// A share is written again only when it moved this much [design: heartbeat.rs's step].
const WRITE_STEP: f32 = 1.0e-3;
/// The footstep family anim_sounds.rs plays for feet under water (its `ground`, wading and swimming).
const WATER_FAMILY: &str = "Water";
/// Seconds between the aid's log lines.
const LOG_SECS: f32 = 2.0;

fn unit(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// `now` eased towards `goal` (both 0..1) with time constant `secs` over `dt` seconds, exactly
/// ([`relax`] with its goal at `goal`).
fn ease(now: f32, goal: f32, secs: f32, dt: f32) -> f32 {
    let g = unit(goal);
    relax(now, g / secs, (1.0 - g) / secs, dt).0
}

/// What is over the player's head, as the rain's mix hears it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Roof {
    /// Open, or nothing known.
    #[default]
    Open,
    /// Metal (sheet, a vehicle, a container) ([`Surface::Metal`]).
    Metal,
    /// Any other cover.
    Other,
}

/// The mix (module notes). Gains are shares of the loop's recorded level, 0..1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeatherMix {
    /// The rain (Precipitation) loop's share.
    pub rain_gain: f32,
    /// The low-pass the rain would take, Hz; `None`: none (computed, not applied).
    pub rain_lowpass: Option<f32>,
    pub roof: Roof,
    /// The Wind loop's share.
    pub wind_gain: f32,
    /// A drip presence near the player, 0..1 (computed, not applied: no drip sound is loaded).
    pub drip_gain: f32,
    /// How wet the last footsteps were, 0..1 (1 a full-strength step in a puddle just now).
    pub step_wet: f32,
}

impl WeatherMix {
    /// Everything as weather_fx.rs plays it.
    pub const NEUTRAL: WeatherMix = WeatherMix { rain_gain: 1.0, rain_lowpass: None, roof: Roof::Open, wind_gain: 1.0, drip_gain: 0.0, step_wet: 0.0 };
}

impl Default for WeatherMix {
    fn default() -> Self {
        WeatherMix::NEUTRAL
    }
}

/// What [`mix`] decides from (smoothed where [`WeatherAudio::step`] smooths).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MixInputs {
    /// Advanced weather on and the player outdoors.
    pub on: bool,
    /// How much rain (not snow, ash or dust) falls, 0..1 (`rain_streaks::rain_intensity`).
    pub rain: f32,
    /// The rain reaching the player's place, 0 sheltered to 1 open.
    pub open: f32,
    /// The share of the cover over the player that is metal, 0..1.
    pub metal: f32,
    /// The rain's local share at the camera (rain_haze.rs `LocalRain`: the field's share, about
    /// 0.7..1.6, times the front's; 1 unknown).
    pub local: f32,
    /// A storm front's share at the camera (rain_haze.rs `RainField::front`, storm_front.rs
    /// `FrontNow::share`: 0 ahead of the front, up to `storm_front::SHARE_MOST` behind it during a
    /// change; 1 exactly with no front, Advanced weather off or nothing known). The factor of
    /// [`Self::local`] that is the front's.
    pub front: f32,
    /// The gust at the camera, 0..1; `None` while the shared field is off.
    pub gust: Option<f32>,
    /// The drip presence, 0..1 ([`drip_presence`]).
    pub drips: f32,
    /// The wet step, 0..1.
    pub step: f32,
}

/// The rain loop's share from the place's rain (module notes, "The field and the front"): the
/// field's own share (the local share with the front's divided out) held to [`LOCAL_FLOOR`]..1, times
/// the front's held to 0..1. So the floor holds only against a thin field, never against the front:
/// ahead of a front the share is 0. 1 with both unknown.
pub fn rain_share(local: f32, front: f32) -> f32 {
    let front = if front.is_finite() { front.max(0.0) } else { 1.0 };
    let field = if front > FRONT_EPS && local.is_finite() { local / front } else { 1.0 };
    let field = if field.is_finite() { field.clamp(LOCAL_FLOOR, 1.0) } else { 1.0 };
    field * front.min(1.0)
}

/// The mix for `i` (module notes): every decision of this module.
pub fn mix(i: &MixInputs) -> WeatherMix {
    if !i.on {
        return WeatherMix::NEUTRAL;
    }
    let (rain_gain, rain_lowpass, roof) = if unit(i.rain) > 0.0 {
        let open = if i.open.is_finite() { i.open.clamp(0.0, 1.0) } else { 1.0 };
        let metal = unit(i.metal);
        let cover_gain = OTHER_GAIN + (METAL_GAIN - OTHER_GAIN) * metal;
        let shelter = open + (1.0 - open) * cover_gain;
        let local = rain_share(i.local, i.front);
        let lowpass = (open < OPEN_FULL).then(|| {
            let covered = OTHER_CUTOFF_HZ.ln() + (METAL_CUTOFF_HZ.ln() - OTHER_CUTOFF_HZ.ln()) * metal;
            (covered + (OPEN_CUTOFF_HZ.ln() - covered) * open).exp()
        });
        let roof = match (open < ROOF_BELOW, metal >= 0.5) {
            (false, _) => Roof::Open,
            (true, true) => Roof::Metal,
            (true, false) => Roof::Other,
        };
        (unit(shelter * local), lowpass, roof)
    } else {
        (1.0, None, Roof::Open)
    };
    let wind_gain = match i.gust {
        Some(g) if g.is_finite() => 1.0 - GUST_DEPTH * (1.0 - g.clamp(0.0, 1.0)),
        _ => 1.0,
    };
    WeatherMix { rain_gain, rain_lowpass, roof, wind_gain, drip_gain: DRIP_MOST * unit(i.drips), step_wet: unit(i.step) }
}

/// The drip presence from the runoff's summary for the listener: none without a dripping rim, else
/// its drip share fading out to [`DRIP_REACH`] units away.
pub fn drip_presence(d: Drips) -> f32 {
    if d.dripping == 0 || !d.nearest.is_finite() {
        return 0.0;
    }
    unit(d.strength) * (1.0 - d.nearest.max(0.0) / DRIP_REACH).clamp(0.0, 1.0)
}

/// The cover over a listener at game height `z` under a column whose known top is `top` (game z),
/// whose measured second level is `under`, and whose top surface is `grid`: the lower slab when the
/// listener stands under a measured floor too, else the top; `None` in the open or with nothing known.
pub fn overhead(top: Option<f32>, under: Option<Under>, grid: Surface, z: f32) -> Option<Surface> {
    let top = top.filter(|t| t.is_finite())?;
    if !z.is_finite() || z >= top - crate::rain_cover::MARGIN {
        return None;
    }
    match under {
        Some(Under::Gap { floor, surface, .. }) if z < floor - crate::rain_cover::MARGIN => Some(surface),
        _ => Some(grid),
    }
}

/// The newest serial among `steps` after `after`, and the strongest of them that is fresh (younger
/// than [`STEP_FRESH`] at `now`, `Time<Virtual>` seconds) with water under it.
pub fn fresh_step<'a>(steps: impl Iterator<Item = &'a Step>, after: u64, now: f64) -> (u64, Option<Step>) {
    let mut last = after;
    let mut best: Option<Step> = None;
    for s in steps {
        if s.serial <= after {
            continue;
        }
        last = last.max(s.serial);
        let age = now - s.start;
        if (0.0..STEP_FRESH).contains(&age) && s.strength > 0.0 && s.water > 0.0 && best.is_none_or(|b| s.strength > b.strength) {
            best = Some(*s);
        }
    }
    (last, best)
}

/// The wading footstep's names for a gait and side: the engine's own list for the water family
/// (`fnv_actor::anim_sounds::footstep_candidates`) without its last, the dry ground's fallback, which
/// is no water sound.
///
/// This mirrors the engine's own footstep selection, not a lookup of this module's choosing:
/// engine/nvforever/src/anim_sounds.rs `sound_heard` (its `KeySound::Foot` arm, the family
/// `"Water"` for feet in water) resolves a footfall with the same helper and the same order, taking
/// the first name found among the loaded SOUN records by editor ID in any case (its `by_edid` map,
/// built by `build` from `Sfx::forms.sounds`; here `Sfx::sound_by_edid`, the same records and the
/// same match). So the layer plays whatever sound the engine's own wading footstep would play,
/// including a mod's override of those records, and plays nothing where it would find none.
fn water_names(gait: Gait, side: Side) -> Vec<String> {
    let mut names = footstep_candidates(WATER_FAMILY, false, gait, side);
    names.pop();
    names
}

/// Which wading footstep a step takes: walking or running (by `speed`, units a second, against the
/// observed walk and run), and its side (by its serial, in turn).
fn step_slot(speed: f32, serial: u64) -> (usize, usize) {
    let s = MoveSpeeds::OBSERVED;
    let run = speed.is_finite() && speed >= 0.5 * (s.walk + s.run);
    (usize::from(run), (serial % 2) as usize)
}

/// The weather loops' shares this module asks for (at most [`OWN_MOST`]): each Precipitation sound at
/// the rain's gain, each Wind sound at the wind's; the rest are not shaped.
fn loop_shares<'a>(sounds: impl Iterator<Item = &'a WeatherSound>, m: &WeatherMix) -> [Option<(FormId, f32)>; OWN_MOST] {
    let mut out = [None; OWN_MOST];
    let mut n = 0;
    for s in sounds {
        let share = match s.kind {
            WeatherSoundKind::Precipitation => m.rain_gain,
            WeatherSoundKind::Wind => m.wind_gain,
            _ => continue,
        };
        let id = FormId(s.sound);
        if n < OWN_MOST && !out[..n].iter().any(|o: &Option<(FormId, f32)>| o.is_some_and(|(k, _)| k == id)) {
            out[n] = Some((id, share));
            n += 1;
        }
    }
    out
}

/// The Weather audio volume row's share as a factor: held to 0..1, a value not a number counting
/// as full (as `weather_options::set_audio_volume` stores it).
fn volume_share(volume: f32) -> f32 {
    if volume.is_finite() {
        volume.clamp(0.0, 1.0)
    } else {
        1.0
    }
}

/// The shares `want` under the Weather audio volume row (`weather_options::audio_volume`): each
/// share asked for times the row's. Outside the mix: the mix decides what the place does to a
/// loop, the row how loud the weather is beside the other sounds. At full (and with Advanced
/// weather off the row's share is 1 exactly) `want` comes back as it is, bit for bit, so the loops
/// are then what they were before the row.
fn with_volume(mut want: [Option<(FormId, f32)>; OWN_MOST], volume: f32) -> [Option<(FormId, f32)>; OWN_MOST] {
    let volume = volume_share(volume);
    if volume >= 1.0 {
        return want;
    }
    for (_, share) in want.iter_mut().flatten() {
        *share = unit(*share) * volume;
    }
    want
}

/// How a weather one-shot at the listener is played under the Weather audio volume row: `None` at
/// full (the plain one-shot, as before the row), else the gain of a [`ScaledSound`] (0 silent).
/// For weather_fx.rs, which owns the one-shot, its choice and its timing; nothing here plays it.
pub fn one_shot_gain(volume: f32) -> Option<f32> {
    let volume = volume_share(volume);
    (volume < 1.0).then_some(volume)
}

/// `want` into the loops' shares `map`: a share that is no share (about 1) or no longer asked for is
/// taken away, one moved by [`WRITE_STEP`] is written; `owned` holds the keys this module wrote, the
/// only ones it ever takes away. Whether `map` changed.
fn apply_shares(map: &mut HashMap<FormId, f32>, owned: &mut [Option<FormId>; OWN_MOST], want: &[Option<(FormId, f32)>; OWN_MOST]) -> bool {
    let mut changed = false;
    let asked = |k: FormId| want.iter().flatten().find(|(w, _)| *w == k).map(|(_, v)| *v).filter(|v| (v - 1.0).abs() > NEUTRAL_EPS);
    for slot in owned.iter_mut() {
        if let Some(k) = *slot {
            if asked(k).is_none() {
                map.remove(&k);
                *slot = None;
                changed = true;
            }
        }
    }
    for &(k, v) in want.iter().flatten() {
        if (v - 1.0).abs() <= NEUTRAL_EPS {
            continue;
        }
        let v = unit(v);
        let held = owned.contains(&Some(k));
        if !held {
            let Some(free) = owned.iter_mut().find(|s| s.is_none()) else { continue };
            *free = Some(k);
        }
        if map.get(&k).is_none_or(|w| (w - v).abs() > WRITE_STEP) {
            map.insert(k, v);
            changed = true;
        }
    }
    changed
}

/// Every share this module set taken away (the loops at their full level again); nothing to do, and
/// no lookup, when it holds none.
fn release(scale: Option<&mut ResMut<LoopScale>>, owned: &mut [Option<FormId>; OWN_MOST]) {
    if !owned.iter().any(Option::is_some) {
        return;
    }
    let Some(scale) = scale else { return };
    let none = [None; OWN_MOST];
    if apply_shares(&mut scale.bypass_change_detection().0, owned, &none) {
        scale.set_changed();
    }
}

/// One frame's raw inputs (before smoothing).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Raw {
    /// Advanced weather on and the aid not off.
    pub advanced: bool,
    /// The player outdoors (not in an interior cell).
    pub outdoors: bool,
    /// [`MixInputs::rain`].
    pub rain: f32,
    /// [`MixInputs::open`], unsmoothed.
    pub open: f32,
    /// 1 under metal, 0 otherwise.
    pub metal: f32,
    /// [`MixInputs::local`].
    pub local: f32,
    /// [`MixInputs::front`].
    pub front: f32,
    /// [`MixInputs::gust`], unsmoothed.
    pub gust: Option<f32>,
    /// [`drip_presence`], unsmoothed.
    pub drips: f32,
    /// The strength of a step in water this frame, 0 none.
    pub step: f32,
}

/// The smoothed inputs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Smoothed {
    open: f32,
    metal: f32,
    gust: f32,
    drips: f32,
    step: f32,
}

/// The mix heard now and what it is eased from (module notes): its one owner.
#[derive(Resource, Debug, Default)]
pub struct WeatherAudio {
    /// The mix of the last frame.
    pub mix: WeatherMix,
    smooth: Smoothed,
    /// Eased from the last frame (false: the next frame takes its inputs as they are).
    primed: bool,
    place: PlaceTrack,
}

impl WeatherAudio {
    /// `dt` seconds on with `raw` at `place`: the mix, also kept in [`Self::mix`].
    pub fn step(&mut self, raw: Raw, place: Option<Place>, dt: f32) -> WeatherMix {
        let moved = place.is_some_and(|p| self.place.moved(p));
        if !raw.advanced || !raw.outdoors {
            self.primed = false;
            self.mix = WeatherMix::NEUTRAL;
            return self.mix;
        }
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        let open = if raw.open.is_finite() { raw.open.clamp(0.0, 1.0) } else { 1.0 };
        let gust = raw.gust.filter(|g| g.is_finite()).map(|g| g.clamp(0.0, 1.0));
        let s = &mut self.smooth;
        if moved || !self.primed {
            // Another world, or back outdoors: the place as it is, no fade from the last one.
            *s = Smoothed { open, metal: unit(raw.metal), gust: gust.unwrap_or(1.0), drips: unit(raw.drips), step: 0.0 };
            self.primed = true;
        } else {
            s.open = ease(s.open, open, SHELTER_SECS, dt);
            s.metal = ease(s.metal, raw.metal, SHELTER_SECS, dt);
            if let Some(g) = gust {
                s.gust = ease(s.gust, g, GUST_SECS, dt);
            }
            s.drips = ease(s.drips, raw.drips, DRIP_SECS, dt);
            s.step = relax(s.step, 0.0, 1.0 / STEP_SECS, dt).0.max(unit(raw.step));
        }
        self.mix = mix(&MixInputs { on: true, rain: raw.rain, open: s.open, metal: s.metal, local: raw.local, front: raw.front, gust: gust.map(|_| s.gust), drips: s.drips, step: s.step });
        self.mix
    }
}

/// The test aid `NVF_WEATHER_AUDIO`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aid {
    None,
    Off,
    Log,
}

pub fn parse_aid(value: Option<&str>) -> Aid {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("0" | "off") => Aid::Off,
        Some("log") => Aid::Log,
        _ => Aid::None,
    }
}

static AID: std::sync::LazyLock<Aid> = std::sync::LazyLock::new(|| parse_aid(std::env::var("NVF_WEATHER_AUDIO").ok().as_deref()));

pub struct WeatherAudioPlugin;

impl Plugin for WeatherAudioPlugin {
    fn build(&self, app: &mut App) {
        // Without --play no sound plugin registers the message: adding it again is harmless.
        app.init_resource::<WeatherAudio>().add_message::<ScaledSound>().add_systems(
            Update,
            // After the weather's loops are asked for, before the sound effects read the shares (a loop
            // starting this frame starts at its share). The cover, the local rain, the runoff and the
            // puddle steps are last frame's (PostUpdate).
            update_weather_audio.after(crate::weather_fx::weather_fx).before(nvf_play::sfx::SfxSet).run_if(nvf_play::photo_mode::view_live),
        );
    }
}

/// What [`update_weather_audio`] keeps between frames.
#[derive(Default)]
struct Track {
    /// The loop shares this module wrote.
    owned: [Option<FormId>; OWN_MOST],
    /// The last puddle step read; `None`: read none yet (the next frame only catches up).
    serial: Option<u64>,
    /// The wading footsteps, [walk, run] x [left, right], looked up once.
    water: Option<[[Option<FormId>; 2]; 2]>,
    /// What was last told: rain and wind gain in tenths, the roof.
    told: Option<(i32, i32, Roof)>,
    off_told: Option<&'static str>,
    logged: f32,
}

/// Each frame: the place's inputs, the mix, the weather loops' shares, and a wading layer for a fresh
/// step in water; with Advanced weather off every share taken away once.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn update_weather_audio(
    (sky, cover, local, runoff, field): (Option<Res<SkyState>>, Option<Res<RainCover>>, Option<Res<crate::rain_haze::LocalRain>>, Option<Res<Runoff>>, Option<Res<crate::rain_haze::RainField>>),
    (wind, phys, steps, sfx): (Option<Res<crate::wind_field::WindState>>, Option<Res<PhysState>>, Option<Res<PuddleSteps>>, Option<Res<Sfx>>),
    time: Res<Time<Virtual>>,
    cams: Query<&GlobalTransform, With<FlyCam>>,
    mut scale: Option<ResMut<LoopScale>>,
    mut layer: MessageWriter<ScaledSound>,
    mut audio: ResMut<WeatherAudio>,
    mut track: Local<Track>,
) {
    let aid = *AID;
    let off = if aid == Aid::Off {
        Some("NVF_WEATHER_AUDIO=0")
    } else if !crate::wind_field::advanced() {
        Some("Advanced weather off")
    } else {
        None
    };
    // Off: the cleanup once, then nothing each frame but the tests above (module notes, "Off").
    if let Some(why) = off {
        if track.off_told == Some(why) {
            return;
        }
        info!("weather audio: off ({why})");
        track.off_told = Some(why);
        track.serial = None;
        track.told = None;
        audio.step(Raw { advanced: false, outdoors: false, rain: 0.0, open: 1.0, metal: 0.0, local: 1.0, front: 1.0, gust: None, drips: 0.0, step: 0.0 }, None, 0.0);
        release(scale.as_mut(), &mut track.owned);
        return;
    }
    track.off_told = None;
    let place = phys.as_deref().map(|p| Place { outdoors: matches!(p.space, Space::Exterior), worldspace: p.worldspace, travel: p.travel_serial });
    let sky = sky.as_deref();
    let outdoors = place.is_none_or(|p| p.outdoors) && sky.is_some_and(|s| s.interior.is_none());
    let cam = cams.single().ok().map(GlobalTransform::translation);
    let dt = time.delta_secs();

    let Some(at) = cam.filter(|_| outdoors) else {
        track.serial = None;
        track.told = None;
        audio.step(Raw { advanced: true, outdoors: false, rain: 0.0, open: 1.0, metal: 0.0, local: 1.0, front: 1.0, gust: None, drips: 0.0, step: 0.0 }, place, dt);
        release(scale.as_mut(), &mut track.owned);
        return;
    };

    // The rain alone: snow, ash and dust are not shaped.
    let rain = sky.map_or(0.0, crate::rain_streaks::rain_intensity);
    let (open, metal) = match cover.as_deref() {
        Some(c) if rain > 0.0 => {
            let slant = crate::rain_cover::local_slant(sky, wind.as_deref());
            let e = c.exposure_at_level(at, slant);
            // Game space: x, y across, z up (Bevy x, -z, y).
            let (x, y, z) = (at.x, -at.z, at.y);
            let roof = overhead(c.height(x, y), c.under(x, y), c.surface(x, y), z);
            (e.share(1.0), if roof == Some(Surface::Metal) { 1.0 } else { 0.0 })
        }
        _ => (Exposure::UNKNOWN.share(1.0), 0.0),
    };
    let gust = if crate::wind_field::enabled() { wind.as_deref().map(|w| w.gust(Vec2::new(at.x, at.z))) } else { None };
    let drips = runoff.as_deref().map_or(0.0, |r| drip_presence(r.listener));
    let now = time.elapsed_secs_f64();
    let fresh = match (steps.as_deref(), track.serial) {
        (Some(p), Some(after)) => {
            let (last, best) = fresh_step(p.since(after), after, now);
            track.serial = Some(last);
            best
        }
        (Some(p), None) => {
            // Catch up without playing: the steps kept are from before.
            track.serial = Some(p.since(0).map(|s| s.serial).max().unwrap_or(0));
            None
        }
        (None, _) => None,
    };
    // The front's factor of the local share, at the same place rain_haze.rs takes it (the camera's
    // world x, z); 1 with no field or no front.
    let front = field.as_deref().map_or(1.0, |f| f.front.share(Vec2::new(at.x, at.z)));
    let raw = Raw { advanced: true, outdoors: true, rain, open, metal, local: crate::rain_impacts::local_share(local.as_deref()), front, gust, drips, step: fresh.map_or(0.0, |s| s.strength) };
    let m = audio.step(raw, place, dt);

    // The weather's own loops: the shown weather's and, in a change, the one going.
    if let (Some(mut scale), Some(s)) = (scale, sky) {
        // The row's volume over the mix's shares (1 exactly at full: the shares as they are).
        let want = with_volume(loop_shares(s.weather.sounds.iter().chain(s.prev.iter().flat_map(|p| p.sounds.iter())), &m), crate::weather_options::audio_volume());
        if apply_shares(&mut scale.bypass_change_detection().0, &mut track.owned, &want) {
            scale.set_changed();
        }
    }

    // A wading footstep over a fresh step in water.
    if let (Some(step), Some(sfx)) = (fresh, sfx.as_deref()) {
        let water = *track.water.get_or_insert_with(|| {
            let mut found = [[None; 2]; 2];
            for (g, gait) in [Gait::Walk, Gait::Run].into_iter().enumerate() {
                for (k, side) in [Side::Left, Side::Right].into_iter().enumerate() {
                    found[g][k] = water_names(gait, side).iter().find_map(|n| sfx.sound_by_edid(n));
                }
            }
            info!("weather audio: water footsteps: {} of 4 found for the wet-step layer", found.iter().flatten().filter(|f| f.is_some()).count());
            found
        });
        let (g, k) = step_slot(step.speed, step.serial);
        if let Some(sound) = water[g][k].or(water[g][1 - k]).or(water[0][k]) {
            let gain = STEP_LAYER_GAIN * unit(step.strength);
            layer.write(ScaledSound { sound, at: None, gain });
            debug!("weather audio: wet step {} layer at {gain:.2}", step.serial);
        }
    }

    // Log lines.
    let tenths = ((m.rain_gain * 10.0).round() as i32, (m.wind_gain * 10.0).round() as i32, m.roof);
    let mut tell = track.told != Some(tenths);
    if aid == Aid::Log {
        track.logged += dt;
        if track.logged >= LOG_SECS {
            track.logged = 0.0;
            tell = true;
        }
    }
    if tell {
        info!(
            "weather audio: rain gain {:.2} (open {open:.2}, roof {:?}, low-pass {} computed, not applied), wind gain {:.2}, drips {:.2} (not applied), wet step {:.2}",
            m.rain_gain,
            m.roof,
            m.rain_lowpass.map_or("none".to_string(), |hz| format!("{hz:.0} Hz")),
            m.wind_gain,
            m.drip_gain,
            m.step_wet,
        );
        track.told = Some(tenths);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    fn inputs(open: f32, metal: f32) -> MixInputs {
        MixInputs { on: true, rain: 1.0, open, metal, local: 1.0, front: 1.0, gust: None, drips: 0.0, step: 0.0 }
    }

    fn raw(open: f32, metal: f32) -> Raw {
        Raw { advanced: true, outdoors: true, rain: 1.0, open, metal, local: 1.0, front: 1.0, gust: None, drips: 0.0, step: 0.0 }
    }

    const HERE: Place = Place { outdoors: true, worldspace: 1, travel: 1 };

    fn run(a: &mut WeatherAudio, r: Raw, place: Place, fps: f32, secs: f32) -> WeatherMix {
        let mut m = a.mix;
        for _ in 0..(secs * fps).round() as usize {
            m = a.step(r, Some(place), 1.0 / fps);
        }
        m
    }

    #[test]
    fn off_is_the_neutral_mix() {
        let mut i = inputs(0.0, 1.0);
        i.on = false;
        i.gust = Some(0.0);
        i.drips = 1.0;
        i.step = 1.0;
        assert_eq!(mix(&i), WeatherMix::NEUTRAL);
        assert_eq!(WeatherMix::default(), WeatherMix::NEUTRAL);
        let mut a = WeatherAudio::default();
        assert_eq!(a.step(Raw { advanced: false, ..raw(0.0, 1.0) }, Some(HERE), DT), WeatherMix::NEUTRAL);
        assert_eq!(a.step(Raw { outdoors: false, ..raw(0.0, 1.0) }, Some(HERE), DT), WeatherMix::NEUTRAL);
        // In the open with nothing else going on the mix is neutral too.
        assert_eq!(mix(&inputs(1.0, 0.0)), WeatherMix::NEUTRAL);
    }

    #[test]
    fn no_rain_is_not_shaped() {
        let mut i = inputs(0.0, 1.0);
        i.rain = 0.0;
        let m = mix(&i);
        assert_eq!((m.rain_gain, m.rain_lowpass, m.roof), (1.0, None, Roof::Open));
    }

    #[test]
    fn shelter_lowers_gain_and_cutoff_monotonically() {
        for metal in [0.0, 1.0] {
            let mut last = mix(&inputs(1.0, metal));
            assert_eq!(last.rain_lowpass, None, "open: no filter");
            for k in (0..20).rev() {
                let m = mix(&inputs(k as f32 / 20.0, metal));
                assert!(m.rain_gain < last.rain_gain, "gain falls with shelter");
                let cut = m.rain_lowpass.expect("sheltered: a cutoff");
                assert!(last.rain_lowpass.is_none_or(|c| cut < c), "cutoff falls with shelter");
                last = m;
            }
            let full = if metal > 0.5 { (METAL_GAIN, METAL_CUTOFF_HZ) } else { (OTHER_GAIN, OTHER_CUTOFF_HZ) };
            assert!((last.rain_gain - full.0).abs() < 1e-5);
            assert!((last.rain_lowpass.unwrap_or(0.0) - full.1).abs() < 0.5);
        }
        const { assert!(METAL_GAIN > OTHER_GAIN && METAL_CUTOFF_HZ > OTHER_CUTOFF_HZ) };
    }

    #[test]
    fn metal_roof_only_under_metal() {
        assert_eq!(mix(&inputs(0.0, 1.0)).roof, Roof::Metal);
        assert_eq!(mix(&inputs(0.0, 0.0)).roof, Roof::Other);
        assert_eq!(mix(&inputs(1.0, 1.0)).roof, Roof::Open, "open: no roof whatever the grid says");
        // The surface over the listener.
        let top = Some(500.0);
        assert_eq!(overhead(top, None, Surface::Metal, 100.0), Some(Surface::Metal));
        assert_eq!(overhead(top, None, Surface::Hard, 100.0), Some(Surface::Hard));
        assert_eq!(overhead(top, None, Surface::Metal, 500.0), None, "on the roof");
        assert_eq!(overhead(None, None, Surface::Metal, 100.0), None, "nothing known");
        // A deck of concrete over a metal floor: under the deck, over the floor, the deck is heard;
        // under the floor too, the floor.
        let gap = Some(Under::Gap { under: 400.0, floor: 200.0, surface: Surface::Metal });
        assert_eq!(overhead(top, gap, Surface::Hard, 300.0), Some(Surface::Hard));
        assert_eq!(overhead(top, gap, Surface::Hard, 100.0), Some(Surface::Metal));
    }

    #[test]
    fn smoothing_is_frame_rate_independent_and_quick() {
        let go = |fps: f32| {
            let mut a = WeatherAudio::default();
            run(&mut a, raw(1.0, 0.0), HERE, fps, 1.0);
            run(&mut a, raw(0.0, 1.0), HERE, fps, 0.2)
        };
        let (slow, fast) = (go(30.0), go(240.0));
        assert!((slow.rain_gain - fast.rain_gain).abs() < 1e-4, "{slow:?} {fast:?}");
        // Under the awning: not cut at once, there within a second.
        let mut a = WeatherAudio::default();
        run(&mut a, raw(1.0, 0.0), HERE, 60.0, 1.0);
        let first = a.step(raw(0.0, 0.0), Some(HERE), DT);
        assert!(first.rain_gain > 0.9, "a fade, not a cut: {first:?}");
        let later = run(&mut a, raw(0.0, 0.0), HERE, 60.0, 1.0);
        assert!((later.rain_gain - OTHER_GAIN).abs() < 0.02, "{later:?}");
        // Out again: restored.
        let out = run(&mut a, raw(1.0, 0.0), HERE, 60.0, 2.0);
        assert!((out.rain_gain - 1.0).abs() < 1e-3 && out.roof == Roof::Open, "{out:?}");
    }

    #[test]
    fn local_share_scales_loudness() {
        let at = |local: f32| mix(&MixInputs { local, ..inputs(1.0, 0.0) }).rain_gain;
        assert!(at(LOCAL_FLOOR) < at(0.85) && at(0.85) < at(1.0));
        assert!((at(LOCAL_FLOOR) - LOCAL_FLOOR).abs() < 1e-6);
        assert_eq!(at(0.1), at(LOCAL_FLOOR), "never under the floor");
        assert_eq!(at(1.6), 1.0, "a share is never over the recorded level");
        assert_eq!(at(f32::NAN), 1.0);
    }

    /// The front takes the rain loop to silence ahead of it and back as it arrives; the field's floor
    /// holds only against a thin field. The local share is the field's times the front's, as
    /// rain_haze.rs publishes it.
    #[test]
    fn the_front_takes_the_rain_loop_to_silence() {
        let at = |field: f32, front: f32| mix(&MixInputs { local: field * front, front, ..inputs(1.0, 0.0) }).rain_gain;
        // No front: as before (the floor against a thin field).
        assert_eq!(at(1.0, 1.0), 1.0);
        assert!((at(0.5, 1.0) - LOCAL_FLOOR).abs() < 1e-6);
        assert!((at(0.85, 1.0) - 0.85).abs() < 1e-6);
        // Ahead of the front: silence, whatever the field.
        assert_eq!(at(1.0, 0.0), 0.0);
        assert_eq!(at(0.5, 0.0), 0.0);
        assert_eq!(rain_share(0.0, 0.0), 0.0);
        // In the soft edge: the front's share over the field's.
        assert!((at(1.0, 0.25) - 0.25).abs() < 1e-6);
        assert!((at(0.5, 0.25) - LOCAL_FLOOR * 0.25).abs() < 1e-6, "the floor is the field's, not the front's");
        // Behind it during a change (the front's share over 1): whole, never over the recorded level.
        assert_eq!(at(1.0, 4.0), 1.0);
        assert!((at(0.85, 4.0) - 0.85).abs() < 1e-5);
        assert_eq!(at(1.6, crate::storm_front::SHARE_MOST), 1.0);
        // Not a number: as without a front.
        assert_eq!(rain_share(f32::NAN, f32::NAN), 1.0);
        assert_eq!(rain_share(0.85, f32::NAN), 0.85);
        // Smooth and steady as the front arrives: from 0 to whole without a step.
        let mut last = 0.0;
        for k in 0..=200 {
            let g = at(1.0, k as f32 / 200.0);
            assert!(g >= last && g - last <= 0.01, "{k}: {last} -> {g}");
            last = g;
        }
        assert_eq!(last, 1.0);
        // No rain: the loop is not shaped, front or not.
        assert_eq!(mix(&MixInputs { rain: 0.0, local: 0.0, front: 0.0, ..inputs(1.0, 0.0) }).rain_gain, 1.0);
    }

    #[test]
    fn gust_modulation_is_bounded() {
        let wind = |g: Option<f32>| mix(&MixInputs { gust: g, ..inputs(1.0, 0.0) }).wind_gain;
        assert_eq!(wind(None), 1.0);
        assert_eq!(wind(Some(f32::NAN)), 1.0);
        assert_eq!(wind(Some(1.0)), 1.0);
        assert!((wind(Some(0.0)) - (1.0 - GUST_DEPTH)).abs() < 1e-6);
        for k in -5..=15 {
            let w = wind(Some(k as f32 / 10.0));
            assert!((1.0 - GUST_DEPTH - 1e-6..=1.0).contains(&w), "{w}");
        }
    }

    #[test]
    fn drips_only_with_dripping() {
        assert_eq!(drip_presence(Drips::NONE), 0.0);
        assert_eq!(drip_presence(Drips { nearest: 10.0, strength: 1.0, metal: true, dripping: 0 }), 0.0, "nothing dripping");
        let near = drip_presence(Drips { nearest: 60.0, strength: 1.0, metal: false, dripping: 2 });
        let far = drip_presence(Drips { nearest: DRIP_REACH + 1.0, strength: 1.0, metal: false, dripping: 2 });
        assert!(near > 0.8 && far == 0.0, "{near} {far}");
        let m = mix(&MixInputs { drips: near, ..inputs(1.0, 0.0) });
        assert!(m.drip_gain > 0.0 && m.drip_gain <= DRIP_MOST);
        assert_eq!(mix(&inputs(1.0, 0.0)).drip_gain, 0.0);
    }

    fn step(serial: u64, start: f64, strength: f32, water: f32) -> Step {
        Step { serial, at: Vec3::ZERO, start, strength, water, puddle: 1.0, speed: 100.0, landing: false }
    }

    #[test]
    fn wet_step_only_for_steps_in_water() {
        assert_eq!(fresh_step([].iter(), 4, 10.0), (4, None));
        let kept = [step(3, 9.95, 0.9, 0.5), step(5, 9.95, 0.6, 0.5), step(6, 9.0, 1.0, 0.5), step(7, 9.95, 0.8, 0.0)];
        let (last, best) = fresh_step(kept.iter(), 4, 10.0);
        assert_eq!(last, 7, "every newer serial read once");
        assert_eq!(best.map(|s| s.serial), Some(5), "older than 4 skipped, a stale step and one with no water too");
        assert_eq!(fresh_step(kept.iter(), 7, 10.0), (7, None), "nothing twice");
        // Into the mix: wet while fresh, fading after.
        let mut a = WeatherAudio::default();
        run(&mut a, raw(1.0, 0.0), HERE, 60.0, 0.5);
        assert_eq!(a.mix.step_wet, 0.0, "dry steps: not wet");
        let m = a.step(Raw { step: 0.6, ..raw(1.0, 0.0) }, Some(HERE), DT);
        assert!((m.step_wet - 0.6).abs() < 1e-6);
        let later = run(&mut a, raw(1.0, 0.0), HERE, 60.0, 3.0);
        assert!(later.step_wet < 0.01);
    }

    #[test]
    fn wading_layer_names_are_water_only() {
        for gait in [Gait::Walk, Gait::Run] {
            for side in [Side::Left, Side::Right] {
                let all = footstep_candidates(WATER_FAMILY, false, gait, side);
                let water = water_names(gait, side);
                assert_eq!(water.len() + 1, all.len());
                let dry = footstep_candidates("Dirt", false, gait, side);
                assert!(water.iter().all(|n| !dry.contains(n)), "{water:?}");
            }
        }
        assert_eq!(step_slot(MoveSpeeds::OBSERVED.walk, 2), (0, 0));
        assert_eq!(step_slot(MoveSpeeds::OBSERVED.run, 3), (1, 1));
        assert_eq!(step_slot(f32::NAN, 4), (0, 0));
    }

    #[test]
    fn reset_on_travel_and_indoors() {
        let mut a = WeatherAudio::default();
        run(&mut a, raw(0.0, 0.0), HERE, 60.0, 3.0);
        // Out in the open after a travel: the place as it is at once.
        let there = Place { travel: 2, ..HERE };
        let m = a.step(raw(1.0, 0.0), Some(there), DT);
        assert_eq!(m.rain_gain, 1.0);
        // The same without a travel fades.
        let mut b = WeatherAudio::default();
        run(&mut b, raw(0.0, 0.0), HERE, 60.0, 3.0);
        assert!(b.step(raw(1.0, 0.0), Some(HERE), DT).rain_gain < 0.5);
        // Indoors: neutral; back out: the place as it is.
        let inside = Place { outdoors: false, ..HERE };
        assert_eq!(b.step(Raw { outdoors: false, ..raw(0.0, 0.0) }, Some(inside), DT), WeatherMix::NEUTRAL);
        let back = b.step(raw(0.0, 1.0), Some(HERE), DT);
        assert!((back.rain_gain - METAL_GAIN).abs() < 1e-5 && back.roof == Roof::Metal, "{back:?}");
    }

    #[test]
    fn shares_are_owned_bounded_and_released() {
        let rain = WeatherSound { sound: 0x10, kind: WeatherSoundKind::Precipitation };
        let wind = WeatherSound { sound: 0x20, kind: WeatherSoundKind::Wind };
        let other = WeatherSound { sound: 0x30, kind: WeatherSoundKind::Default };
        let m = WeatherMix { rain_gain: 0.4, wind_gain: 0.9, ..WeatherMix::NEUTRAL };
        let want = loop_shares([rain, wind, other, rain].iter(), &m);
        assert_eq!(want.iter().flatten().count(), 2, "Default not shaped, a sound once");
        let mut map = HashMap::new();
        map.insert(FormId(0x99), 0.5); // another module's
        let mut owned = [None; OWN_MOST];
        assert!(apply_shares(&mut map, &mut owned, &want));
        assert_eq!((map.get(&FormId(0x10)), map.get(&FormId(0x20))), (Some(&0.4), Some(&0.9)));
        assert!(!apply_shares(&mut map, &mut owned, &want), "unchanged: nothing written");
        // Neutral: the key goes, not a 1 written.
        let neutral = loop_shares([rain, wind].iter(), &WeatherMix::NEUTRAL);
        assert!(apply_shares(&mut map, &mut owned, &neutral));
        assert_eq!(map.len(), 1);
        assert_eq!(map.get(&FormId(0x99)), Some(&0.5), "another module's share is never touched");
        // Many sounds: at most OWN_MOST.
        let many: Vec<WeatherSound> = (0..20).map(|k| WeatherSound { sound: 0x100 + k, kind: WeatherSoundKind::Wind }).collect();
        apply_shares(&mut map, &mut owned, &loop_shares(many.iter(), &m));
        assert_eq!(map.len(), 1 + OWN_MOST);
        // Off: every owned key released.
        assert!(apply_shares(&mut map, &mut owned, &[None; OWN_MOST]));
        assert_eq!(map.len(), 1);
        assert!(owned.iter().all(Option::is_none));
    }

    /// The Weather audio volume row over the loops' shares: full leaves them bit for bit, 0
    /// silences, between them a straight line, and a value not a number counts as full.
    #[test]
    fn the_volume_row_scales_the_shares_outside_the_mix() {
        let rain = WeatherSound { sound: 0x10, kind: WeatherSoundKind::Precipitation };
        let wind = WeatherSound { sound: 0x20, kind: WeatherSoundKind::Wind };
        let m = WeatherMix { rain_gain: 0.4, wind_gain: 0.9, ..WeatherMix::NEUTRAL };
        let want = loop_shares([rain, wind].iter(), &m);
        let bits = |w: &[Option<(FormId, f32)>; OWN_MOST]| (*w).map(|o| o.map(|(k, v)| (k, v.to_bits())));
        let shares = |w: &[Option<(FormId, f32)>; OWN_MOST]| w.iter().flatten().map(|(_, v)| *v).collect::<Vec<f32>>();
        // Full, over full and not a number: untouched.
        for full in [1.0, 7.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(bits(&with_volume(want, full)), bits(&want), "{full}");
            assert_eq!(one_shot_gain(full), None, "{full}: the plain one-shot");
        }
        // A share over 1 or not a number is not tidied at full either.
        let odd = [Some((FormId(0x10), 1.5)), Some((FormId(0x20), f32::NAN)), None, None, None, None, None, None];
        assert_eq!(bits(&with_volume(odd, 1.0)), bits(&odd));
        // Silent at 0 (and under it).
        for none in [0.0, -3.0] {
            assert_eq!(shares(&with_volume(want, none)), [0.0, 0.0], "{none}");
            assert_eq!(one_shot_gain(none), Some(0.0), "{none}");
        }
        // Between: a straight line, the same keys in the same places.
        for k in 1..20 {
            let v = k as f32 * 0.05;
            let got = with_volume(want, v);
            assert_eq!(got.map(|o| o.map(|(id, _)| id)), want.map(|o| o.map(|(id, _)| id)));
            let got = shares(&got);
            assert!((got[0] - 0.4 * v).abs() < 1e-6 && (got[1] - 0.9 * v).abs() < 1e-6, "{v}: {got:?}");
            assert_eq!(one_shot_gain(v), Some(v));
        }
        // A neutral mix asks for no share at full, and for the row's under it.
        let neutral = loop_shares([rain, wind].iter(), &WeatherMix::NEUTRAL);
        let mut map = HashMap::new();
        let mut owned = [None; OWN_MOST];
        assert!(!apply_shares(&mut map, &mut owned, &with_volume(neutral, 1.0)));
        assert!(map.is_empty());
        assert!(apply_shares(&mut map, &mut owned, &with_volume(neutral, 0.5)));
        assert_eq!((map.get(&FormId(0x10)), map.get(&FormId(0x20))), (Some(&0.5), Some(&0.5)));
        // Back to full: the keys go, the loops at their own level again.
        assert!(apply_shares(&mut map, &mut owned, &with_volume(neutral, 1.0)));
        assert!(map.is_empty() && owned.iter().all(Option::is_none));
    }

    #[test]
    fn aid_parses() {
        assert_eq!(parse_aid(None), Aid::None);
        assert_eq!(parse_aid(Some("0")), Aid::Off);
        assert_eq!(parse_aid(Some(" LOG ")), Aid::Log);
        assert_eq!(parse_aid(Some("x")), Aid::None);
    }

    /// The lightning stays weather_fx.rs's alone: this file never names its step, its random numbers,
    /// its resource or the thunder kind, and sends no plain one-shot (the needles are built so that
    /// this test does not contain them).
    #[test]
    fn thunder_is_untouched() {
        let src = include_str!("weather_audio.rs");
        for needle in [["step_", "lightning"].concat(), ["next_", "f32"].concat(), ["Split", "Mix"].concat(), ["Weather", "Fx"].concat(), ["Thun", "der"].concat(), ["Play", "Sound {"].concat(), [".r", "ng"].concat()] {
            assert!(!src.contains(needle.as_str()), "weather_audio.rs names {needle}");
        }
    }
}
