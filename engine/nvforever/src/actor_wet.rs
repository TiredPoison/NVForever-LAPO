//! Actors wet by the rain (`graphics.rs` switches `advanced-weather` and `actor-droplets`, and
//! the Advanced weather row `actor-streams`;
//! docs/design/weather-wind.md): the third-person player's body, NPCs, companions and creatures
//! take a water film and drops, each actor by its own wetness and each shape by its kind of
//! surface, and dry again. An engineering choice of NVForever's own, not a fact about the original
//! game [design; a component per moving thing keeping its wetness on its own clock, queried every
//! few frames, after Weick and Zhou, "Simulating Tropical Weather in Far Cry 6", GDC 2022, slides
//! 31 and 44 / guide sections 06 and 12; the material response by porosity, slides 36, 40 and 46 /
//! guide 08, 11 and 13; one static droplet pattern on skin, slide 47 / guide 14; drops in two
//! layers out of phase and runs down steep faces, slides 48-50 / guide 15-17; no code or numbers
//! taken]. The first-person weapon, Pip-Boy and arms stay gear_wet.rs's (below, "Never twice").
//!
//! Before the Droplets on characters row an actor's drops were one static bead pattern on its
//! texture coordinates, over the film. With the row on (the default) the drops live as the
//! props' do (prop_wet.wesl): two layers of resting drops half a life apart that appear small,
//! grow, sit and fade (a few slide off steep faces), and beads running down steep faces once
//! enough water stands, laid in texture space scaled to world units (a skinned shape has no
//! fixed model frame) and turned by gravity through the shape's tangent frame. The kinds keep
//! their shares of the drops (cloth few, metal most, hair none). With the row off, and on a shape
//! with no tangents, the static beads as before. Lifting the shared world-space look onto actors
//! is a step the talk takes only for weapons and vehicles [design: an NVForever adaptation].
//!
//! Before the Water streams on characters row (weather_options.rs `Choice::ActorStreams`) those
//! running beads were fed the kind's share of the actor's drops, and a run's column only joins
//! once its amount passes 0.4 to 0.75 (gear_wet.wesl `NVF_GEAR_RUN_FROM`, `_SPREAD`): cloth (0.2),
//! unnamed shapes (0.3) and hide (0.4) never got there, skin and leather with a few columns in
//! heavy rain, so only metal showed streams. With the row on (the default) the runs are fed the
//! actor's own drops whatever it wears, and the kind gives them a width and a strength instead
//! (actor_wet.wesl `nvf_actor_stream`): thin, faint streams on cloth and hide, fuller ones on
//! skin, leather and metal, still none in hair; shapes without tangents and the Droplets row off
//! keep the static beads, which have no runs. With the row off the shader's numbers are those of
//! before it, to the bit [design: NVForever's own].
//!
//! - **Who is tracked** ([`ActorWet::select`]): every [`SELECT_SECS`] the actors (an
//!   [`ActorRig`] root: NPCs, companions, creatures) and the player's third-person body are ranked
//!   by their distance to the camera, the player first. At most [`SLOTS`] are tracked: the
//!   nearest within [`TRACK_RANGE`] units (about 40 m; 70 units a metre). Hysteresis keeps the
//!   set still at its edges: a tracked actor goes only past [`DROP_RANGE`], and a newcomer takes
//!   the farthest tracked actor's slot only when it is nearer by a [`SWAP_SHARE`] of that
//!   distance. An actor not tracked is dry [design: no coarse global value; beyond 40 m a film
//!   reads as nothing]. A slot is keyed by the actor's reference (its live reference, the
//!   placed REFR; the player's own), so the same actor spawned again (a model reload, the
//!   player's body rebuilt for new armour) keeps its water; an actor gone from the world frees
//!   its slot at the next ranking, and a new actor never inherits a slot's water: it starts from
//!   [`seed`], the state at its own place: the ground map's film at its feet where the map holds
//!   the place (rain_ground.rs `RainGround::held_at`), else the weather-wide ground film times
//!   its own exposure and times [`arrived`] (0 ahead of an arriving storm front, so an actor met
//!   on the dry side starts dry); dry indoors [design: an NVForever adaptation]. Only actors
//!   within [`DROP_RANGE`] are gathered for a ranking, into a kept list; at most [`RANKED`] of
//!   them are ordered (a partial selection, then an unstable sort by a total order: the player,
//!   the distance, the reference, the root), which gives the same slots as ordering all.
//! - **How wet** (`gear_wet::Store`, the gear's law and time constants): a film and the drops,
//!   each `dW/dt = a (1 − W) − b W` stepped exactly. A frame visits at most [`budget`] tracked
//!   actors in turn (all of them within about [`SWEEP_SECS`] at any frame rate; all at once after
//!   a step of [`ALL_AT_ONCE_SECS`], a wait); a visit asks the cover (the level-aware
//!   `RainCover::exposure_at_level` that the gear, the ground and the sound ask, along the
//!   streaks' slant, [`HEAD_UP`] above the actor's root, so a head under a bridge's deck is not
//!   wetted through the deck's body) and the rain field once ([`reach_at`]: the local rate, the
//!   weather's rain times the field's front-aware share there, capped at 1, times the exposure)
//!   and steps the actor over all the time since its last visit, as rain_ground.rs steps its
//!   cells: with the weather held the result does not depend on the frame rate.
//!   Swimming (the actor's physics character, or a co-op swimmer) soaks film and drops whole; out
//!   of the water they drip and dry. Wading short of swimming is not told apart (no water height
//!   at an actor's feet here): it does not soak [left out]. Indoors no rain falls and everything
//!   dries [`gear_wet::SHELTER_DRY_GAIN`] times faster, as under known cover; back outdoors it
//!   goes on from what is left.
//! - **Which shapes** ([`classify_shapes`]): every drawn actor shape (`LimbShape`, spawned by
//!   nvf_assets `spawn_parts` for bodies, heads and worn armour alike) whose owner is known: an
//!   NPC's or creature's by its `RefVisual`, the player's body by `PlayerShape`. Its kind
//!   ([`kind_for`]) comes from the material and the shape's name alone: dry for glass, lenses,
//!   eyes, glows, unlit and blended shapes; then hair, metal (power armour), skin, cloth, leather,
//!   and for anything a mod brings that nothing names, [`Kind::Neutral`] (the gear's porosity
//!   rule, milder). A creature's skin, cloth, leather or neutral shapes respond as
//!   [`Kind::Hide`]. A shape is classified when it comes and again when its material changes; a
//!   piece of armour put on is a new shape of the same actor, so it takes the actor's wetness at
//!   once (the actor is wet, not the item) [design].
//! - **To the GPU**: per shape its [`MeshTag`] ([`Kind::tag`]: the kind and the actor's slot),
//!   written only when it changes (a slot taken or given up, a shape classified); per frame the
//!   slots' film and drops in the frame's globals (vendored bevy_render globals.rs
//!   `NvfActorWet`, two slots a vector). Chosen over a per-actor table texture (a new binding in
//!   every NIF pipeline and an upload, for 512 bytes the globals already carry) and over a
//!   quantized wetness in the tag (a component write, so a mesh-instance re-upload, on every
//!   shape about every second while it wets) [design]. Two actors sharing one material differ by
//!   their tags alone. nvf_assets nif_material.wesl applies actor_wet.wesl under `NVF_ACTOR_WET`
//!   before the lighting.
//! - **The row and the clock** (no new binding, no new field): the globals' `info.x` is the
//!   largest film or drops of any slot (the shaders' first test, `> 0`), plus [`DROPLETS_MARK`]
//!   while the row is on and something is wet ([`carry`]; read back by [`carried`] and by
//!   actor_wet.wesl `nvf_actor_droplets`, from [`DROPLETS_FROM`]). An amount is 0..1, so the
//!   mark never hides it: the first test still passes exactly when some actor is wet. The Water
//!   streams row adds [`STREAMS_MARK`] on top, only together with the droplets' mark
//!   ([`carry_rows`]; actor_wet.wesl `nvf_actor_streams`): `info.x` is then 4 to 5, which the
//!   droplets' reader (from 1.5) and the first test read as before. Nothing else reads `info.x`
//!   (the props read y, z and w). The living
//!   drops run on `info.w`, the props' drops' clock (prop_wet.rs `publish`, written in `Last`
//!   after this module); while the props are off (`NVF_PROP_WET=0`) they leave `w` as this module
//!   writes it: a clock of the actors' own ([`clock_step`], the props' pace and wrap, driven by
//!   the wettest actor's drops and the rain at the camera), so the actors' drops still live
//!   [design]. The row is read every frame ([`droplets`], set by graphics.rs), so it applies at
//!   once.
//! - **Never twice**: a shape with gear_wet.rs's `GearPart` (the first-person rig and weapon) is
//!   never classified here, a first-person material is dry here, and first-person pipelines never
//!   take `NVF_ACTOR_WET` (nif_material.rs `actor_wet_applies`).
//! - **Reset, off**: another worldspace or a travel that stays outdoors empties every slot
//!   (`rain_wet::PlaceTrack`); a companion travelling with the player starts again from
//!   [`seed`] there [design: simple]. A loaded save starts the program's stores dry. Advanced
//!   weather off or the aid's off: every slot freed, every tag back to 0, zeros written once, and
//!   no scan, query or write after that frame; the shaders' first test skips everything. The
//!   table then stays unchanged, so the render world copies it no more (vendored bevy_render
//!   globals.rs `extract_nvf_actor_wet` and `prepare_globals_buffer` copy it only in a frame it
//!   changed); its 272 bytes still ride the globals write upstream makes every frame for the time
//!   (no extra write, binding or buffer).
//!
//! Test aid `NVF_ACTOR_WET`: `0` off, `full` every tracked actor soaked, a number 0-1 film and
//! drops held at it. Log lines: `actor wet: player film ... drops ..., wettest other film ...`
//! on each change by a tenth, `actor wet: tracking N actor(s) (+a -r)`, `actor wet: reset (...)`,
//! `actor wet: off (...)`.
//!
//! Cost [design; counted, not measured]: on the CPU at 60 frames with all [`SLOTS`] tracked, 3
//! visits a frame (each one cover query, one rain-field read and four exponentials) and 32
//! additions; a ranking every half second walks the loaded actors once (one distance each),
//! keeps those within [`DROP_RANGE`], matches the tracked slots in one pass over them (32
//! comparisons a candidate) and orders at most [`RANKED`]; a new actor's seed is one cover query
//! and one ground-map read; shapes are looked at only when they come, change material, or a slot changes
//! hands (then each actor shape once). Nothing is allocated in steady state (the candidates' list
//! is kept), and the actors' clock is one addition a frame. On the GPU, in the main pass of every
//! NIF shape that can be an actor's: one uniform test a pixel; while some actor is wet, a tag
//! read and a compare; on a wet actor's pixels a few dozen ALU operations and, where it holds
//! drops, two small integer hashes for the static beads (the row off, or no tangents), or with
//! the row on six (two a drop layer, two for the runs) and some fifty more ALU operations; no
//! texture reads, no derivatives. The streams row adds one compare and a per-kind choice of three
//! numbers on those pixels, no hash; off, one compare and two products by 1.

use crate::fly::FlyCam;
use crate::gear_wet::{clear_part, parse_aid, solid, Aid, GearPart, Store, Weather};
use crate::limbs::ActorRig;
use crate::outfits::Dressed;
use crate::player_body::PlayerBody;
use crate::rain_cover::{Exposure, RainCover};
use crate::rain_ground::RainGround;
use crate::rain_haze::RainField;
use crate::rain_wet::{Place, PlaceTrack, RainWetness};
use crate::sky::SkyState;
use crate::storm_front::FrontNow;
use std::cmp::Ordering;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use crate::texture_swap::PlayerShape;
use bevy::asset::{load_internal_asset, uuid_handle};
use bevy::mesh::MeshTag;
use bevy::prelude::*;
use bevy::render::globals::{NvfActorWet, NVF_ACTOR_PAIRS};
use nvf_assets::actor::{LimbShape, ShapeName};
use nvf_assets::nif_material::NifMaterial;
use nvf_play::phys::cells::Space;
use nvf_play::phys::PhysState;
use nvf_play::RefVisual;

const SHADER: Handle<Shader> = uuid_handle!("8b2f4d61-3c7a-4e95-a1d8-5f0e9c2b7a43");

/// At most this many actors are tracked (actor_wet.wesl `NVF_ACTOR_SLOTS`; two a vector of the
/// globals' `NVF_ACTOR_PAIRS`) [design].
pub const SLOTS: usize = 32;
const _: () = assert!(SLOTS == 2 * NVF_ACTOR_PAIRS);
/// The high half of an actor shape's mesh tag (actor_wet.wesl `NVF_ACTOR_TAG_BASE`); bits 8-15
/// its [`Kind`], bits 0-7 its actor's slot + 1. Not gear_wet.rs's `TAG_BASE`.
pub const TAG_BASE: u32 = 0x4157_0000;
/// Actors this near the camera are taken on (world units, about 40 m) [design].
pub const TRACK_RANGE: f32 = 2800.0;
/// A tracked actor is let go only past this (world units) [design: hysteresis].
pub const DROP_RANGE: f32 = 3200.0;
/// With every slot taken, a newcomer takes the farthest tracked actor's slot only when nearer
/// than this share of that one's distance [design: hysteresis].
pub const SWAP_SHARE: f32 = 0.8;
/// Seconds between rankings [design].
pub const SELECT_SECS: f32 = 0.5;
/// The most candidates a ranking orders: the player and twice [`SLOTS`]. Enough for the same
/// slots as ordering all: the tracked take at most [`SLOTS`] places of the order, and the
/// newcomers it then holds (more than [`SLOTS`]) are more than can be taken on before the
/// taking stops (each one taken is farther than the last, so once every slot holds one taken
/// this time or the player, none farther is nearer by [`SWAP_SHARE`]) [design].
pub const RANKED: usize = 2 * SLOTS + 1;
/// Every tracked actor is visited within about this many seconds [design].
pub const SWEEP_SECS: f32 = 0.25;
/// A step this long (a wait, a hitch) visits every tracked actor at once.
pub const ALL_AT_ONCE_SECS: f32 = 1.0;
/// The cover and the rain are asked this far above an actor's root (world units, a little
/// over a metre) [design].
pub const HEAD_UP: f32 = 100.0;
/// A place the cover does not know counts this open to the rain for an actor [design: more than
/// the gear's 0.25: actors away from the camera mostly stand in the open, and the cover grid
/// knows less of the world the farther from the camera].
pub const UNKNOWN_OPEN: f32 = 0.5;
/// The owner key of the player's own body (the player's reference).
pub const PLAYER: u32 = fnv_sim::FormId::PLAYER_REF.0;
/// A material this metallic or more is metal [design].
pub const METAL_FROM: f32 = 0.5;
/// An unnamed non-metal this rough or more is cloth-like, this smooth or less sealed like leather
/// [design].
pub const CLOTH_ROUGH: f32 = 0.8;
pub const SEALED_BELOW: f32 = 0.35;
/// Words in a shape's name that say hair [design].
const HAIR_WORDS: [&str; 4] = ["hair", "beard", "brow", "mustache"];
/// Added to the globals' `info.x` while the Droplets on characters row is on and some actor is
/// wet (actor_wet.wesl `NVF_ACTOR_DROPLETS_MARK`; module notes, "The row and the clock").
pub const DROPLETS_MARK: f32 = 2.0;
/// `info.x` from this on carries the mark (between an amount's most, 1, and the mark's least, 2;
/// actor_wet.wesl `NVF_ACTOR_DROPLETS_FROM`).
#[cfg(test)]
pub const DROPLETS_FROM: f32 = 1.5;
/// Added to the globals' `info.x` on top of [`DROPLETS_MARK`] while the Water streams on
/// characters row is on too (actor_wet.wesl `NVF_ACTOR_STREAMS_MARK`; [`carry_rows`]).
pub const STREAMS_MARK: f32 = 2.0;
/// `info.x` from this on carries both marks (between the droplets' most, 3, and both marks'
/// least, 4; actor_wet.wesl `NVF_ACTOR_STREAMS_FROM`).
#[cfg(test)]
pub const STREAMS_FROM: f32 = 3.5;

/// The settings page's Droplets on characters (graphics.rs `actor_droplets`): on by default.
static DROPLETS: AtomicBool = AtomicBool::new(true);

/// Switch the living drops on or off (graphics.rs, whenever the settings change).
pub fn set_droplets(on: bool) {
    DROPLETS.store(on, AtomicOrdering::Relaxed);
}

/// Whether the actors' drops live (with Advanced weather on): two layers that come and go, and
/// runs; off, the static beads.
pub fn droplets() -> bool {
    DROPLETS.load(AtomicOrdering::Relaxed)
}

/// The globals' `info.x` for the largest amount `most` (0..1) of any slot and the row `on`:
/// `most` itself, plus [`DROPLETS_MARK`] when the row is on and `most` is above 0 (all dry stays
/// 0, so the shaders' first test still skips everything).
pub fn carry(most: f32, on: bool) -> f32 {
    let most = unit(most);
    if on && most > 0.0 {
        most + DROPLETS_MARK
    } else {
        most
    }
}

/// [`carry`] read back: the largest amount and whether the row is on (off for all dry, where it
/// does not matter).
#[cfg(test)]
pub fn carried(x: f32) -> (f32, bool) {
    if x >= DROPLETS_FROM {
        (x - DROPLETS_MARK, true)
    } else {
        (x, false)
    }
}

/// The globals' `info.x` for the largest amount `most` and both rows: [`carry`]'s value for the
/// Droplets on characters row `droplets`, plus [`STREAMS_MARK`] when the Water streams on
/// characters row `streams` is on as well. The streams are runs, and runs are the living drops'
/// (a shape drawing the static beads has none), so their mark rides only with the droplets':
/// with `streams` off, or `droplets` off, or all dry, the value is [`carry`]'s to the bit, and
/// every reader of before the row reads what it read.
pub fn carry_rows(most: f32, droplets: bool, streams: bool) -> f32 {
    let x = carry(most, droplets);
    if streams && droplets && x > 0.0 {
        x + STREAMS_MARK
    } else {
        x
    }
}

/// [`carry_rows`] read back as actor_wet.wesl reads it (`nvf_actor_droplets`,
/// `nvf_actor_streams`): the largest amount, the droplets row, the streams row.
#[cfg(test)]
pub fn carried_rows(x: f32) -> (f32, bool, bool) {
    if x >= STREAMS_FROM {
        (x - DROPLETS_MARK - STREAMS_MARK, true, true)
    } else {
        let (most, droplets) = carried(x);
        (most, droplets, false)
    }
}

/// The actors' own drops' clock `clock` `dt` seconds on, for the props' clock while the props
/// are off (module notes): prop_wet.rs's pace ([`crate::prop_wet::CLOCK_RATE`] in full `rain`,
/// [`crate::prop_wet::CLOCK_IDLE`] of it in none, times the wettest actor's `drops`), wrapped at
/// [`crate::prop_wet::CLOCK_WRAP`] so the drops' whole turns hold across the wrap.
pub fn clock_step(clock: f64, rain: f32, drops: f32, dt: f32) -> f64 {
    use crate::prop_wet::{CLOCK_IDLE, CLOCK_RATE, CLOCK_WRAP};
    if !dt.is_finite() || dt <= 0.0 || !clock.is_finite() {
        return if clock.is_finite() { clock } else { 0.0 };
    }
    let flow = (CLOCK_IDLE + (1.0 - CLOCK_IDLE) * unit(rain)) * unit(drops);
    (clock + f64::from(CLOCK_RATE * flow * dt)).rem_euclid(CLOCK_WRAP)
}

/// actor_wet.wesl's constants (the tests compare them).
#[cfg(test)]
pub mod wesl {
    pub const NEUTRAL_DARKEN: f32 = 0.3;
    pub const POROUS_FROM: f32 = 0.35;
    pub const POROUS_TO: f32 = 0.85;
    pub const SEALED_ROUGH: f32 = 0.25;
    pub const POROUS_KEEP: f32 = 0.75;
    pub const CLOTH_DARKEN: f32 = 0.45;
    pub const CLOTH_FLOOR: f32 = 0.55;
    pub const CLOTH_SHOW: f32 = 0.6;
    pub const LEATHER_DARKEN: f32 = 0.2;
    pub const LEATHER_ROUGH: f32 = 0.35;
    pub const SKIN_KEEP: f32 = 0.75;
    pub const FAST_SHOW: f32 = 1.6;
    pub const HAIR_DARKEN: f32 = 0.3;
    pub const HAIR_KEEP: f32 = 0.7;
    pub const METAL_ROUGH: f32 = 0.15;
    pub const HIDE_DARKEN: f32 = 0.35;
    pub const DROPS_NEUTRAL: f32 = 0.3;
    pub const DROPS_CLOTH: f32 = 0.2;
    pub const DROPS_LEATHER: f32 = 0.7;
    pub const DROPS_SKIN: f32 = 0.6;
    pub const DROPS_METAL: f32 = 1.0;
    pub const DROPS_HIDE: f32 = 0.4;
    pub const DROP_ROUGH: f32 = 0.08;
    pub const LIVE_CELL: f32 = 1.6;
    pub const LIVE_SMALL: f32 = 0.25;
    pub const LIVE_LARGE: f32 = 0.5;
    pub const LIVE_WRAP: f32 = 256.0;
    pub const RUN_SCALE: f32 = 1.5;
    /// The Water streams on characters row: each kind's runs' width and show (`nvf_actor_stream`).
    pub const STREAM_WIDTH_NEUTRAL: f32 = 0.8;
    pub const STREAM_WIDTH_CLOTH: f32 = 0.6;
    pub const STREAM_WIDTH_LEATHER: f32 = 1.0;
    pub const STREAM_WIDTH_SKIN: f32 = 0.9;
    pub const STREAM_WIDTH_METAL: f32 = 1.0;
    pub const STREAM_WIDTH_HIDE: f32 = 0.7;
    pub const STREAM_SHOW_NEUTRAL: f32 = 0.6;
    pub const STREAM_SHOW_CLOTH: f32 = 0.4;
    pub const STREAM_SHOW_LEATHER: f32 = 0.9;
    pub const STREAM_SHOW_SKIN: f32 = 0.85;
    pub const STREAM_SHOW_METAL: f32 = 1.0;
    pub const STREAM_SHOW_HIDE: f32 = 0.5;
}

/// How an actor's shape is wet (actor_wet.wesl `NVF_ACTOR_NEUTRAL` .. `NVF_ACTOR_HIDE`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Nothing names it (a modded shape): the porosity rule by roughness, milder.
    Neutral = 1,
    /// Soaks: darkens most, stays matte, looks wet longest.
    Cloth = 2,
    /// Sealed: darkens a little, glosses, beads.
    Leather = 3,
    /// A sheen and a few beads; no darkening.
    Skin = 4,
    /// Darkens and clumps a little (roughness down); no beads.
    Hair = 5,
    /// Metal and power armour: gloss and beads, no darkening.
    Metal = 6,
    /// A creature's hide: the porosity rule, darker.
    Hide = 7,
}

impl Kind {
    /// The mesh tag of a shape of this kind whose actor holds `slot` (0..[`SLOTS`]).
    pub fn tag(self, slot: usize) -> u32 {
        TAG_BASE | ((self as u32) << 8) | (slot.min(SLOTS - 1) as u32 + 1)
    }

    /// The kind on an actor that is a creature or not: a creature's skin, cloth, leather and
    /// unnamed shapes are hide.
    pub fn on(self, creature: bool) -> Kind {
        if creature && matches!(self, Kind::Neutral | Kind::Skin | Kind::Cloth | Kind::Leather) {
            Kind::Hide
        } else {
            self
        }
    }
}

/// How an actor's shape named `shape` (lower case) on material `m` is wet; `None` dry. From the
/// material's flags and numbers and the name alone (module notes).
pub fn kind_for(shape: Option<&str>, m: &NifMaterial) -> Option<Kind> {
    let s = &m.extension;
    if !solid(m) || s.eye || s.first_person || shape.is_some_and(clear_part) {
        return None;
    }
    let lower = shape.map(str::to_ascii_lowercase).unwrap_or_default();
    if s.hair || HAIR_WORDS.iter().any(|w| lower.contains(w)) {
        return Some(Kind::Hair);
    }
    let (metallic, rough) = (m.base.metallic, m.base.perceptual_roughness);
    // A material shaded from an authored set carries factors here, not values: its metallic is
    // 1 so the set's texture decides a texel (nvf_assets authored.rs `authored_metallic`), and
    // its roughness is the set's scale. Neither says what the shape is made of.
    let authored = nvf_assets::authored::is_authored(m);
    if s.outfit_kind > 2.5 || (!authored && metallic >= METAL_FROM) {
        return Some(Kind::Metal);
    }
    if s.skin || s.skin_body || s.facegen_offset.is_some() {
        return Some(Kind::Skin);
    }
    if s.outfit_kind > 1.5 {
        return Some(Kind::Cloth);
    }
    if s.outfit_kind > 0.5 {
        return Some(Kind::Leather);
    }
    // Authored and unnamed: the response by the roughness and metallic of each texel
    // (actor_wet.wesl `nvf_actor_response`), which the set's textures give.
    if authored {
        return Some(Kind::Neutral);
    }
    Some(if rough >= CLOTH_ROUGH {
        Kind::Cloth
    } else if rough <= SEALED_BELOW {
        Kind::Leather
    } else {
        Kind::Neutral
    })
}

/// On an actor's drawn shape once classified: whose it is (its actor's reference, the player's
/// [`PLAYER`]; `None` for no known actor) and how it is wet (`None`: dry).
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActorWetShape {
    pub owner: Option<u32>,
    pub kind: Option<Kind>,
}

fn unit(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// What an actor's place gives it, from the rain `rate` falling there and the cover's exposure
/// `e`: the rain reaching it (the part the cover does not know counted at [`UNKNOWN_OPEN`]) and
/// whether known cover is over it (gear_wet.rs `exposed`'s rule).
pub fn exposed(rate: f32, e: Exposure) -> (f32, bool) {
    (unit(rate) * e.share(UNKNOWN_OPEN), e.known() >= 1.0 && e.measured < 0.5)
}

/// What an actor's head at `at` (Bevy) gets this visit (module notes, "How wet"): the rain
/// reaching it, whether known cover is over it, and the open share of the rain there. The rain is
/// the local rate (the weather's `intensity` times the field's front-aware share there, one
/// multiplication, capped at 1 by [`exposed`]) times the cover's level-aware exposure along
/// `slant` (`RainCover::exposure_at_level`, as the gear, the ground and the sound ask). Indoors
/// nothing falls and known cover is over it.
pub fn reach_at(cover: Option<&RainCover>, field: Option<&RainField>, intensity: f32, slant: Vec2, at: Vec3, indoors: bool) -> (f32, bool, f32) {
    if indoors {
        return (0.0, true, 0.0);
    }
    let e = cover.map_or(Exposure::UNKNOWN, |c| c.exposure_at_level(at, slant));
    let rate = field.map_or(0.0, |f| intensity * f.share_at(at));
    let (rain, covered) = exposed(rate, e);
    (rain, covered, e.share(UNKNOWN_OPEN))
}

/// How far behind a front's trailing edge a leading-edge-only front puts it: never there.
const NO_TRAIL: f32 = 1.0e30;

/// The share 0-1 of a storm front's rain that has reached `xz` (world x, z) at all: 0 ahead of
/// an arriving front's leading edge, 1 behind it, across its soft edge between; 1 with no front
/// and behind a leaving front's trailing edge too (the land it leaves was rained on), unlike
/// `FrontNow::share`, which is 0 there [design: an NVForever adaptation; storm_front.rs].
pub fn arrived(front: &FrontNow, xz: Vec2) -> f32 {
    let lead = FrontNow { edge: Vec4::new(front.edge.x, -NO_TRAIL, front.edge.z, 0.0), ..*front };
    unit(lead.share(xz))
}

/// What an actor taken on starts with (never another actor's water; no drops): indoors dry;
/// outdoors the ground map's own film at its feet, `local` (the film and the share the map stands
/// for there, rain_ground.rs `RainGround::held_at`), blended over the regional fallback for the
/// rest: the weather-wide ground film `regional` times the share `open` of the rain that reaches
/// the actor and the share `reached` of the front's rain that has reached its place ([`arrived`]:
/// 0 ahead of an arriving front, so an actor met there starts dry).
pub fn seed(open: f32, regional: f32, reached: f32, local: (f32, f32), indoors: bool) -> Store {
    if indoors {
        return Store::DRY;
    }
    let fallback = unit(regional) * unit(open) * unit(reached);
    let (film, share) = (unit(local.0), unit(local.1));
    Store { film: fallback + (film - fallback) * share, drops: 0.0 }
}

/// Whether an actor `distance` units from the camera is gathered for a ranking at all: only
/// within [`DROP_RANGE`] (past it a tracked actor is let go and a newcomer not taken on).
pub fn eligible(distance: f32) -> bool {
    distance.is_finite() && distance <= DROP_RANGE
}

/// A ranking's order: the player first, then the nearer, then by reference and root (a total
/// order, so an unstable sort gives one answer).
fn rank(a: &Candidate, b: &Candidate) -> Ordering {
    b.player.cmp(&a.player).then(a.distance.total_cmp(&b.distance)).then(a.reference.cmp(&b.reference)).then(a.root.to_bits().cmp(&b.root.to_bits()))
}

/// The tracked actors a frame of `dt` seconds visits, `tracked` of them: none for no time, all
/// for [`ALL_AT_ONCE_SECS`] or more, else enough to visit them all in [`SWEEP_SECS`], at least
/// one.
pub fn budget(dt: f32, tracked: usize) -> usize {
    if !dt.is_finite() || dt <= 0.0 || tracked == 0 {
        return 0;
    }
    if dt >= ALL_AT_ONCE_SECS {
        return tracked;
    }
    ((tracked as f32 * dt / SWEEP_SECS).ceil() as usize).clamp(1, tracked)
}

/// An actor that may be tracked, as a ranking sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Candidate {
    pub root: Entity,
    /// Its reference ([`PLAYER`] for the player's body).
    pub reference: u32,
    pub creature: bool,
    pub player: bool,
    /// Its root's place (Bevy world).
    pub at: Vec3,
    /// From the camera, world units.
    pub distance: f32,
}

/// A tracked actor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    pub root: Entity,
    pub reference: u32,
    pub creature: bool,
    pub player: bool,
    pub store: Store,
    /// Seconds since its last visit.
    pending: f32,
    /// From the camera at the last ranking.
    distance: f32,
}

/// The tracked actors and their wetness (module notes): the one owner of every actor's water.
#[derive(Resource, Debug, Default)]
pub struct ActorWet {
    slots: [Option<Slot>; SLOTS],
    /// Counts every change of who holds a slot (and off), so the tags are written again.
    generation: u64,
    /// The next slot a visit looks at.
    cursor: usize,
    off: bool,
}

impl ActorWet {
    /// The slot of the actor of reference `reference`.
    pub fn slot_of(&self, reference: u32) -> Option<usize> {
        self.slots.iter().position(|s| s.as_ref().is_some_and(|s| s.reference == reference))
    }

    pub fn slot(&self, i: usize) -> Option<&Slot> {
        self.slots.get(i).and_then(Option::as_ref)
    }

    /// How many actors are tracked.
    pub fn tracked(&self) -> usize {
        self.slots.iter().filter(|s| s.is_some()).count()
    }

    /// The mesh tag shape `shape` takes now: its kind and its actor's slot, or 0 (dry).
    pub fn tag_for(&self, shape: &ActorWetShape) -> u32 {
        if self.off {
            return 0;
        }
        match (shape.kind, shape.owner.and_then(|r| self.slot_of(r))) {
            (Some(k), Some(i)) => k.on(self.slots[i].as_ref().is_some_and(|s| s.creature)).tag(i),
            _ => 0,
        }
    }

    fn free(&mut self, i: usize) {
        if self.slots[i].take().is_some() {
            self.generation += 1;
        }
    }

    /// Every slot given up.
    pub fn clear(&mut self) {
        for i in 0..SLOTS {
            self.free(i);
        }
        self.cursor = 0;
    }

    /// Off (every slot given up, every tag 0) or on again.
    pub fn set_off(&mut self, off: bool) {
        if self.off != off {
            self.off = off;
            self.clear();
            self.generation += 1;
        }
    }

    /// A ranking (module notes): the tracked actors found again among `candidates` (by root, or
    /// by reference when spawned again) keep their slot and water, those gone or past
    /// [`DROP_RANGE`] give it up; then the nearest untracked within [`TRACK_RANGE`] take free
    /// slots, or the farthest tracked actor's when nearer by [`SWAP_SHARE`]. The player is always
    /// taken. A new actor starts from `seed`. Returns how many were taken on and let go. The
    /// tracked are matched in one pass over `candidates` (the best-ranked by root, else by
    /// reference); only the first [`RANKED`] by [`rank`]'s order are ordered (a partial
    /// selection, then an unstable sort), which takes on the same actors as ordering all.
    pub fn select(&mut self, candidates: &mut [Candidate], seed: impl Fn(&Candidate) -> Store) -> (usize, usize) {
        let mut by_root: [Option<usize>; SLOTS] = [None; SLOTS];
        let mut by_reference: [Option<usize>; SLOTS] = [None; SLOTS];
        for (j, c) in candidates.iter().enumerate() {
            for (i, s) in self.slots.iter().enumerate() {
                let Some(s) = s else { continue };
                if s.root == c.root && by_root[i].is_none_or(|k| rank(c, &candidates[k]).is_lt()) {
                    by_root[i] = Some(j);
                }
                if s.reference == c.reference && by_reference[i].is_none_or(|k| rank(c, &candidates[k]).is_lt()) {
                    by_reference[i] = Some(j);
                }
            }
        }
        let mut removed = 0;
        for i in 0..SLOTS {
            if self.slots[i].is_none() {
                continue;
            }
            let found = by_root[i].or(by_reference[i]).map(|j| candidates[j]);
            match found {
                Some(c) if c.player || c.distance <= DROP_RANGE => {
                    if let Some(slot) = self.slots[i].as_mut() {
                        slot.root = c.root;
                        slot.distance = c.distance;
                        slot.player = c.player;
                        slot.creature = c.creature;
                    }
                }
                _ => {
                    self.free(i);
                    removed += 1;
                }
            }
        }
        if candidates.len() > RANKED {
            candidates.select_nth_unstable_by(RANKED - 1, rank);
        }
        let n = candidates.len().min(RANKED);
        let ranked = &mut candidates[..n];
        ranked.sort_unstable_by(rank);
        let mut added = 0;
        for c in ranked.iter() {
            if self.slot_of(c.reference).is_some() {
                continue;
            }
            // Sorted: every later one is farther.
            if !c.player && (c.distance > TRACK_RANGE || c.distance.is_nan()) {
                break;
            }
            let at = match self.slots.iter().position(Option::is_none) {
                Some(i) => i,
                None => {
                    let far = (0..SLOTS).filter_map(|i| self.slots[i].filter(|s| !s.player).map(|s| (i, s.distance))).max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)));
                    match far {
                        Some((i, d)) if c.player || c.distance < d * SWAP_SHARE => {
                            self.free(i);
                            removed += 1;
                            i
                        }
                        _ => break,
                    }
                }
            };
            self.slots[at] = Some(Slot { root: c.root, reference: c.reference, creature: c.creature, player: c.player, store: seed(c), pending: 0.0, distance: c.distance });
            self.generation += 1;
            added += 1;
        }
        (added, removed)
    }

    /// `dt` seconds on: every tracked actor's clock runs, and [`budget`] of them in turn are
    /// stepped over all the time since their last visit with what `weather` says holds for them
    /// now (`None`: not now, its time kept). Returns how many were stepped.
    pub fn step(&mut self, dt: f32, mut weather: impl FnMut(&Slot) -> Option<Weather>) -> usize {
        if !dt.is_finite() || dt <= 0.0 {
            return 0;
        }
        for s in self.slots.iter_mut().flatten() {
            s.pending += dt;
        }
        let mut left = budget(dt, self.tracked());
        let mut stepped = 0;
        let mut looked = 0;
        while left > 0 && looked < SLOTS {
            let i = self.cursor % SLOTS;
            self.cursor = (i + 1) % SLOTS;
            looked += 1;
            let Some(s) = self.slots[i].as_mut() else { continue };
            left -= 1;
            if let Some(w) = weather(s) {
                s.store = if w.submerged { Store::FULL } else { s.store.step(w.rain, w.sheltered, s.pending) };
                s.pending = 0.0;
                stepped += 1;
            }
        }
        stepped
    }

    /// What the shaders get: each slot's film and drops (the aid's value instead where held).
    pub fn published(&self, aid: Aid) -> NvfActorWet {
        let mut out = NvfActorWet::default();
        if self.off || aid == Aid::Off {
            return out;
        }
        let mut most = 0.0f32;
        for (i, s) in self.slots.iter().enumerate() {
            let Some(s) = s else { continue };
            let (film, drops) = match aid {
                Aid::Held(v) => (unit(v), unit(v)),
                _ => (unit(s.store.film), unit(s.store.drops)),
            };
            let v = &mut out.slots[i / 2];
            if i % 2 == 0 {
                v.x = film;
                v.y = drops;
            } else {
                v.z = film;
                v.w = drops;
            }
            most = most.max(film).max(drops);
        }
        out.info.x = most;
        out
    }
}

static AID: std::sync::LazyLock<Aid> = std::sync::LazyLock::new(|| parse_aid(std::env::var("NVF_ACTOR_WET").ok().as_deref()));

pub struct ActorWetPlugin;

impl Plugin for ActorWetPlugin {
    fn build(&self, app: &mut App) {
        load_internal_asset!(app, SHADER, "actor_wet.wesl", |s, _| Shader::from_wesl(s, "embedded://nvforever/actor_wet.wesl"));
        nvf_assets::nif_material::enable_actor_wet();
        app.init_resource::<ActorWet>()
            .init_resource::<NvfActorWet>()
            // `track` after the ground's map (rain_ground.rs `update_ground`): an actor's seed reads
            // this frame's map, not the one before a camera jump or newly streamed ground.
            .add_systems(PostUpdate, (track.after(crate::rain_haze::follow_weather).after(crate::rain_ground::update_ground), classify_shapes, tag_shapes.after(track).after(classify_shapes)));
    }
}

/// The actor shapes to classify: new ones (and ones whose material had not loaded) and ones
/// whose material is another; never first-person gear.
type Unclassified = (With<LimbShape>, Without<GearPart>, Or<(Without<ActorWetShape>, Changed<MeshMaterial3d<NifMaterial>>)>);

/// Each actor shape's owner and kind (module notes), when it comes and when its material
/// changes; a material not loaded yet is waited for. Nothing while off.
#[allow(clippy::type_complexity)]
fn classify_shapes(
    mut commands: Commands,
    wet: Res<ActorWet>,
    materials: Res<Assets<NifMaterial>>,
    shapes: Query<(Entity, &MeshMaterial3d<NifMaterial>, Option<&ShapeName>, Option<&RefVisual>, Has<PlayerShape>, Option<&ActorWetShape>), Unclassified>,
) {
    if wet.off {
        return;
    }
    for (entity, material, name, reference, player, now) in &shapes {
        let Some(m) = materials.get(material.0.id()) else { continue };
        let owner = reference.map(|r| r.0).or(player.then_some(PLAYER));
        let next = ActorWetShape { owner, kind: owner.and(kind_for(name.map(|n| n.0.as_str()), m)) };
        if now != Some(&next) {
            commands.entity(entity).try_insert(next);
        }
    }
}

/// Each actor shape's mesh tag ([`ActorWet::tag_for`]): every shape once after a slot changed
/// hands (or off), else only shapes classified anew; written only where it differs. Off, the
/// classification is taken away too, so shapes are looked at afresh when it is on again.
#[allow(clippy::type_complexity)]
fn tag_shapes(
    mut commands: Commands,
    wet: Res<ActorWet>,
    mut seen: Local<Option<u64>>,
    changed: Query<(Entity, &ActorWetShape, Option<&MeshTag>), Changed<ActorWetShape>>,
    all: Query<(Entity, &ActorWetShape, Option<&MeshTag>)>,
) {
    if *seen != Some(wet.generation) {
        *seen = Some(wet.generation);
        for (entity, shape, tag) in &all {
            if wet.off {
                commands.entity(entity).try_remove::<ActorWetShape>();
            }
            retag(&mut commands, &wet, entity, shape, tag);
        }
    } else if !wet.off {
        for (entity, shape, tag) in &changed {
            retag(&mut commands, &wet, entity, shape, tag);
        }
    }
}

/// Shape `entity`'s mesh tag set to what `wet` says, only where it differs from `tag`.
fn retag(commands: &mut Commands, wet: &ActorWet, entity: Entity, shape: &ActorWetShape, tag: Option<&MeshTag>) {
    let want = wet.tag_for(shape);
    if tag.map_or(0, |t| t.value) != want {
        commands.entity(entity).try_insert(MeshTag::new(want));
    }
}

/// What [`track`] keeps between frames.
#[derive(Default)]
struct Track {
    place: PlaceTrack,
    /// The ranking's list, kept so steady state allocates nothing.
    candidates: Vec<Candidate>,
    /// Seconds since the last ranking (`None`: rank now).
    since_select: Option<f32>,
    /// What was last logged: the player's film and drops and the wettest other film, in tenths.
    told: Option<[i32; 3]>,
    tracked_told: Option<usize>,
    off_told: Option<&'static str>,
    started: bool,
    /// The game clock last frame (gear_wet.rs's rule for a wait).
    clock: Option<(Option<u64>, f64)>,
    /// The actors' own drops' clock ([`clock_step`]), within prop_wet.rs `CLOCK_WRAP`.
    drops_clock: f64,
}

/// Each frame: the ranking when due, the visits, the globals; reset on another world; off with
/// Advanced weather off or the aid's off.
#[allow(clippy::type_complexity)]
fn track(
    (sky, field, cover, ground, wind): (Option<Res<SkyState>>, Option<Res<RainField>>, Option<Res<RainCover>>, Option<Res<RainWetness>>, Option<Res<crate::wind_field::WindState>>),
    (phys, swimmers, body, map): (Option<Res<PhysState>>, Option<Res<crate::swimming::Swimmers>>, Option<Res<PlayerBody>>, Option<Res<RainGround>>),
    time: Res<Time<Virtual>>,
    (cams, actors, roots): (Query<&GlobalTransform, With<FlyCam>>, Query<(Entity, &ActorRig, &GlobalTransform, Has<Dressed>)>, Query<&GlobalTransform>),
    (mut wet, mut out): (ResMut<ActorWet>, ResMut<NvfActorWet>),
    mut track: Local<Track>,
) {
    let aid = *AID;
    if !track.started {
        track.started = true;
        if aid != Aid::None {
            info!("test aid NVF_ACTOR_WET: actor wetness {aid:?}");
        }
    }
    let off = if aid == Aid::Off {
        Some("NVF_ACTOR_WET=0")
    } else if !crate::wind_field::advanced() {
        Some("Advanced weather off")
    } else {
        None
    };
    if let Some(why) = off {
        if track.off_told != Some(why) {
            info!("actor wet: off ({why})");
            track.off_told = Some(why);
            track.told = None;
            track.tracked_told = None;
        }
        // Zeros written once, on the way off: the table then stays unchanged, so the render
        // world copies it no more (globals.rs `extract_nvf_actor_wet`).
        if !wet.off {
            wet.set_off(true);
            out.set_if_neq(NvfActorWet::default());
        }
        track.clock = None;
        track.since_select = None;
        return;
    }
    track.off_told = None;
    if wet.off {
        wet.set_off(false);
    }
    let skipped = sky.as_deref().map_or(0.0, |s| {
        let now = (s.clock_source(), s.clock_hours());
        let secs = crate::rain_wet::skipped_secs(track.clock, now, time.delta_secs());
        track.clock = Some(now);
        secs
    });
    let place = phys.as_deref().map(|p| Place { outdoors: matches!(p.space, Space::Exterior), worldspace: p.worldspace, travel: p.travel_serial });
    let moved = match place {
        Some(p) => track.place.moved(p),
        None => false,
    };
    if moved {
        info!("actor wet: reset (another world or a travel)");
        wet.clear();
        track.since_select = None;
    }
    let indoors = sky.as_deref().is_some_and(|s| s.interior.is_some()) || place.is_some_and(|p| !p.outdoors);
    let slant = crate::rain_cover::local_slant(sky.as_deref(), wind.as_deref());
    // The rain alone: snow and ash wet nothing, as the ground and the gear.
    let intensity = if indoors { 0.0 } else { sky.as_deref().map_or(0.0, crate::rain_streaks::rain_intensity) };
    // At a place: the rain reaching it, whether known cover is over it, and its open share.
    let reach = |at: Vec3| reach_at(cover.as_deref(), field.as_deref(), intensity, slant, at, indoors);
    // The ranking, every SELECT_SECS of real play (a pause holds it).
    let since = track.since_select.map_or(SELECT_SECS, |t| t + time.delta_secs());
    let cam = cams.single().ok().map(GlobalTransform::translation);
    match cam {
        Some(eye) if since >= SELECT_SECS => {
            let mut candidates = std::mem::take(&mut track.candidates);
            candidates.clear();
            // Only the eligible (within the drop range) are kept: the list is bounded by what
            // stands near, not by every actor loaded.
            for (root, rig, at, dressed) in &actors {
                let at = at.translation();
                let distance = at.distance(eye);
                if eligible(distance) {
                    candidates.push(Candidate { root, reference: rig.reference, creature: !dressed, player: false, at, distance });
                }
            }
            if let Some(root) = body.as_deref().and_then(|b| b.third_person_root()) {
                if let Ok(at) = roots.get(root) {
                    candidates.push(Candidate { root, reference: PLAYER, creature: false, player: true, at: at.translation(), distance: 0.0 });
                }
            }
            // A newcomer's start at its own place: the ground map's film at its feet where the
            // map holds it, else the regional film by its exposure and the front's reach there.
            let regional = ground.as_deref().map_or(0.0, |g| g.film);
            let front = field.as_deref().map_or_else(FrontNow::default, |f| f.front);
            let local = |at: Vec3| -> (f32, f32) {
                match (map.as_deref(), cover.as_deref()) {
                    (Some(m), Some(c)) => {
                        let (held, share) = m.held_at(at, c.height(at.x, -at.z));
                        (held.film, share)
                    }
                    _ => (0.0, 0.0),
                }
            };
            let (added, removed) = wet.select(&mut candidates, |c| seed(reach(c.at + Vec3::Y * HEAD_UP).2, regional, arrived(&front, Vec2::new(c.at.x, c.at.z)), local(c.at), indoors));
            track.candidates = candidates;
            track.since_select = Some(0.0);
            let n = wet.tracked();
            if added + removed > 0 || track.tracked_told != Some(n) {
                info!("actor wet: tracking {n} actor(s) (+{added} -{removed}), nearest first within {TRACK_RANGE} units");
                track.tracked_told = Some(n);
            }
        }
        _ => track.since_select = Some(since),
    }
    let swims = |s: &Slot| -> bool {
        if s.player {
            phys.as_deref().and_then(|p| p.player.as_ref()).is_some_and(|c| c.swimming)
        } else {
            phys.as_deref().and_then(|p| p.npcs.get(&s.reference)).is_some_and(|n| n.ch.swimming) || swimmers.as_deref().is_some_and(|w| w.0.contains(&s.reference))
        }
    };
    wet.step(time.delta_secs() + skipped, |s| {
        let at = roots.get(s.root).ok()?.translation() + Vec3::Y * HEAD_UP;
        let (rain, covered, _) = reach(at);
        Some(Weather { rain, sheltered: covered, submerged: swims(s) })
    });
    // The actors' own clock, the props' stand-in while they are off (module notes, "The row and
    // the clock"); the rows' marks in `info.x`.
    let wettest_drops = wet.slots.iter().flatten().map(|s| s.store.drops).fold(0.0f32, f32::max);
    let held_drops = match aid {
        Aid::Held(v) => unit(v),
        _ => wettest_drops,
    };
    track.drops_clock = clock_step(track.drops_clock, intensity, held_drops, time.delta_secs() + skipped);
    let mut next = wet.published(aid);
    next.info.x = carry_rows(next.info.x, droplets(), crate::weather_options::on(crate::weather_options::Choice::ActorStreams));
    next.info.w = track.drops_clock as f32;
    out.set_if_neq(next);
    let player = wet.slot_of(PLAYER).and_then(|i| wet.slot(i)).map_or(Store::DRY, |s| s.store);
    let others = wet.slots.iter().flatten().filter(|s| !s.player).map(|s| s.store.film).fold(0.0f32, f32::max);
    let tenths = [player.film, player.drops, others].map(|v| (v * 10.0).round() as i32);
    if track.told.is_none() && tenths == [0; 3] {
        track.told = Some(tenths);
    }
    if track.told != Some(tenths) {
        info!(
            "actor wet: player film {:.2} drops {:.2}, wettest other film {others:.2} ({} tracked{})",
            player.film,
            player.drops,
            wet.tracked(),
            if indoors { ", indoors" } else { "" },
        );
        track.told = Some(tenths);
    }
}

/// actor_wet.wesl `nvf_actor_response`: the film as shown, the colour lost at full film, the
/// roughness the film goes to, the share of the drops shown as beads.
#[cfg(test)]
pub fn response(kind: Kind, film: f32, rough: f32, metallic: f32) -> [f32; 4] {
    use wesl::*;
    let smooth = |a: f32, b: f32, x: f32| {
        let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let show = |f: f32, e: f32| if f > 0.0 { f.max(1.0e-6).powf(e) } else { 0.0 };
    let m = metallic.clamp(0.0, 1.0);
    let p = smooth(POROUS_FROM, POROUS_TO, rough) * (1.0 - 0.5 * m);
    let porous_goal = SEALED_ROUGH + (rough * POROUS_KEEP - SEALED_ROUGH) * p;
    match kind {
        Kind::Neutral => [film, NEUTRAL_DARKEN * p, porous_goal, DROPS_NEUTRAL],
        Kind::Cloth => [show(film, CLOTH_SHOW), CLOTH_DARKEN, (rough * POROUS_KEEP).max(CLOTH_FLOOR), DROPS_CLOTH],
        Kind::Leather => [film, LEATHER_DARKEN, LEATHER_ROUGH, DROPS_LEATHER],
        Kind::Skin => [show(film, FAST_SHOW), 0.0, rough * SKIN_KEEP, DROPS_SKIN],
        Kind::Hair => [film, HAIR_DARKEN, rough * HAIR_KEEP, 0.0],
        Kind::Metal => [show(film, FAST_SHOW), 0.0, METAL_ROUGH, DROPS_METAL],
        Kind::Hide => [film, HIDE_DARKEN * p, porous_goal, DROPS_HIDE],
    }
}

/// actor_wet.wesl `nvf_actor_apply`'s `run`, what feeds the runs of a surface of `kind` whose
/// slot holds `drops`: the amount, the width (a share of `RUN_SCALE`) and the show. The Water
/// streams on characters row off: the kind's share of the drops at full width and show, as
/// before the row; on: the slot's own drops by the kind's width and show (`nvf_actor_stream`).
#[cfg(test)]
pub fn run_feed(kind: Kind, drops: f32, streams: bool) -> [f32; 3] {
    use wesl::*;
    if !streams {
        return [drops * response(kind, 0.0, 0.5, 0.0)[3], 1.0, 1.0];
    }
    match kind {
        Kind::Neutral => [drops, STREAM_WIDTH_NEUTRAL, STREAM_SHOW_NEUTRAL],
        Kind::Cloth => [drops, STREAM_WIDTH_CLOTH, STREAM_SHOW_CLOTH],
        Kind::Leather => [drops, STREAM_WIDTH_LEATHER, STREAM_SHOW_LEATHER],
        Kind::Skin => [drops, STREAM_WIDTH_SKIN, STREAM_SHOW_SKIN],
        Kind::Hair => [0.0, 1.0, 0.0],
        Kind::Metal => [drops, STREAM_WIDTH_METAL, STREAM_SHOW_METAL],
        Kind::Hide => [drops, STREAM_WIDTH_HIDE, STREAM_SHOW_HIDE],
    }
}

/// The film as actor_wet.wesl `nvf_actor_apply` lays it: the colour's factor and the roughness.
#[cfg(test)]
pub fn film_look(kind: Kind, film: f32, rough: f32, metallic: f32) -> (f32, f32) {
    let r = response(kind, film, rough, metallic);
    let w = r[0].clamp(0.0, 1.0);
    (1.0 - r[1] * w * (1.0 - metallic.clamp(0.0, 1.0)), rough.min(rough + (r[2] - rough) * w))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::shader::ShaderDefVal;
    use std::sync::Arc;

    const RAIN: Weather = Weather { rain: 1.0, sheltered: false, submerged: false };
    const CLEAR: Weather = Weather { rain: 0.0, sheltered: false, submerged: false };
    const INDOORS: Weather = Weather { rain: 0.0, sheltered: true, submerged: false };
    const SWIM: Weather = Weather { rain: 0.0, sheltered: false, submerged: true };
    const KINDS: [Kind; 7] = [Kind::Neutral, Kind::Cloth, Kind::Leather, Kind::Skin, Kind::Hair, Kind::Metal, Kind::Hide];

    fn candidate(world: &mut World, reference: u32, distance: f32) -> Candidate {
        Candidate { root: world.spawn_empty().id(), reference, creature: false, player: false, at: Vec3::ZERO, distance }
    }

    /// Each slot's store with its pending time stepped in `w`: what the next visit gives.
    fn settled(wet: &ActorWet, w: Weather) -> Vec<(u32, Store)> {
        wet.slots.iter().flatten().map(|s| (s.reference, if w.submerged { Store::FULL } else { s.store.step(w.rain, w.sheltered, s.pending) })).collect()
    }

    fn run(wet: &mut ActorWet, fps: f32, secs: f32, w: Weather) {
        for _ in 0..(secs * fps).round() as usize {
            wet.step(1.0 / fps, |_| Some(w));
        }
    }

    fn store_of(wet: &ActorWet, reference: u32) -> Store {
        wet.slot_of(reference).and_then(|i| wet.slot(i)).map_or(Store::DRY, |s| s.store)
    }

    fn material(f: impl FnOnce(&mut NifMaterial)) -> NifMaterial {
        let mut m = NifMaterial { base: StandardMaterial::default(), extension: nvf_assets::nif_material::NifSurface::default() };
        m.base.emissive = LinearRgba::BLACK;
        m.base.metallic = 0.0;
        m.base.perceptual_roughness = 0.6;
        f(&mut m);
        m
    }

    fn limb() -> LimbShape {
        use bevy::asset::RenderAssetUsages;
        use bevy::mesh::PrimitiveTopology;
        let mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
        LimbShape { cap: false, partitions: Arc::new(Vec::new()), cpu: Arc::new(mesh), bones: Vec::new(), binds: None }
    }

    fn shape_app(wet: ActorWet) -> App {
        let mut app = App::new();
        app.init_resource::<Assets<NifMaterial>>().insert_resource(wet).add_systems(Update, (classify_shapes, tag_shapes).chain());
        app
    }

    fn tag(app: &App, e: Entity) -> u32 {
        app.world().get::<MeshTag>(e).map_or(0, |t| t.value)
    }

    /// The tag's slot and kind as actor_wet.wesl decodes them (`nvf_actor_slot`, `nvf_actor_kind`).
    fn decode(tag: u32) -> (u32, u32) {
        let slot = tag & 0xff;
        let ours = (tag & 0xffff_0000) == TAG_BASE;
        let slot = if ours && (1..=SLOTS as u32).contains(&slot) { slot } else { 0 };
        let kind = (tag >> 8) & 0xff;
        (slot, if slot != 0 && (1..=7).contains(&kind) { kind } else { 0 })
    }

    #[test]
    fn kinds_by_material_and_name() {
        let plain = material(|_| {});
        assert_eq!(kind_for(Some("upperbody:0"), &plain), Some(Kind::Neutral), "nothing names it: neutral");
        assert_eq!(kind_for(None, &material(|m| m.extension.hair = true)), Some(Kind::Hair));
        assert_eq!(kind_for(Some("Beard01"), &plain), Some(Kind::Hair));
        assert_eq!(kind_for(Some("eyebrows"), &plain), Some(Kind::Hair));
        assert_eq!(kind_for(None, &material(|m| m.extension.skin = true)), Some(Kind::Skin));
        assert_eq!(kind_for(None, &material(|m| m.extension.skin_body = true)), Some(Kind::Skin));
        assert_eq!(kind_for(None, &material(|m| m.extension.facegen_offset = Some(Handle::default()))), Some(Kind::Skin));
        assert_eq!(kind_for(None, &material(|m| m.extension.outfit_kind = 1.0)), Some(Kind::Leather));
        assert_eq!(kind_for(None, &material(|m| m.extension.outfit_kind = 2.0)), Some(Kind::Cloth));
        assert_eq!(kind_for(None, &material(|m| m.extension.outfit_kind = 3.0)), Some(Kind::Metal), "power armour");
        assert_eq!(kind_for(None, &material(|m| m.base.metallic = 0.9)), Some(Kind::Metal));
        assert_eq!(kind_for(None, &material(|m| m.base.perceptual_roughness = 0.9)), Some(Kind::Cloth), "rough non-metal: porous");
        assert_eq!(kind_for(None, &material(|m| m.base.perceptual_roughness = 0.2)), Some(Kind::Leather), "smooth non-metal: sealed");
        assert_eq!(kind_for(None, &material(|m| m.base.perceptual_roughness = f32::NAN)), Some(Kind::Neutral), "no number: neutral");
        // An authored set's numbers are factors on its textures: they name no kind.
        let authored = |f: fn(&mut NifMaterial)| {
            material(|m| {
                m.extension.emissive_rule.w = nvf_assets::authored::AUTHORED_MARK;
                m.base.metallic = 1.0;
                m.base.perceptual_roughness = 1.0;
                f(m);
            })
        };
        assert_eq!(kind_for(None, &authored(|_| {})), Some(Kind::Neutral), "an authored set's metallic factor is not metal");
        assert_eq!(kind_for(None, &authored(|m| m.extension.outfit_kind = 2.0)), Some(Kind::Cloth), "the outfit's kind still names it");
        assert_eq!(kind_for(None, &authored(|m| m.extension.outfit_kind = 3.0)), Some(Kind::Metal));
        // Dry: glass, eyes, glows, unlit, blended, first person.
        for m in [
            material(|m| m.extension.eye = true),
            material(|m| m.extension.first_person = true),
            material(|m| m.base.unlit = true),
            material(|m| m.base.alpha_mode = AlphaMode::Blend),
            material(|m| m.base.alpha_mode = AlphaMode::Add),
            material(|m| m.extension.refract = true),
            material(|m| m.base.emissive = LinearRgba::rgb(1.0, 0.6, 0.2)),
        ] {
            assert_eq!(kind_for(None, &m), None, "{:?}", m.base.alpha_mode);
        }
        for name in ["GogglesLens", "visorglass", "headlampglow"] {
            assert_eq!(kind_for(Some(name), &plain), None, "{name}");
        }
        // A creature's skin and cloth are hide; its metal (a robot) and fur stay what they are.
        assert_eq!([Kind::Neutral, Kind::Skin, Kind::Cloth, Kind::Leather].map(|k| k.on(true)), [Kind::Hide; 4]);
        assert_eq!([Kind::Metal, Kind::Hair].map(|k| k.on(true)), [Kind::Metal, Kind::Hair]);
        assert_eq!(KINDS.map(|k| k.on(false)), KINDS);
    }

    #[test]
    fn the_tag_carries_kind_and_slot_and_is_not_the_gears() {
        for (i, k) in KINDS.iter().enumerate() {
            for slot in [0, 1, 17, SLOTS - 1] {
                let t = k.tag(slot);
                assert_eq!(decode(t), (slot as u32 + 1, *k as u32), "{k:?} {slot}");
                assert_eq!(*k as usize, i + 1);
            }
        }
        assert_eq!(decode(0), (0, 0), "untagged: dry");
        assert_eq!(decode(crate::gear_wet::Kind::Weapon.tag()), (0, 0), "the gear's tag is not an actor's");
        assert_ne!(TAG_BASE, crate::gear_wet::TAG_BASE);
    }

    /// Two actors whose shapes share one material: one wet, one dry; their shapes carry their
    /// own slots, the globals their own amounts.
    #[test]
    fn two_actors_sharing_a_material_one_wet_one_dry() {
        let (a, b) = (0x0001_0001, 0x0001_0002);
        let mut world = World::new();
        let mut cands = [candidate(&mut world, a, 100.0), candidate(&mut world, b, 200.0)];
        let mut wet = ActorWet::default();
        wet.select(&mut cands, |_| Store::DRY);
        // A stands in the rain, B under a roof.
        for _ in 0..(60 * 30) {
            wet.step(1.0 / 60.0, |s| Some(if s.reference == a { RAIN } else { INDOORS }));
        }
        assert!(store_of(&wet, a).film > 0.6 && store_of(&wet, b) == Store::DRY, "{:?} {:?}", store_of(&wet, a), store_of(&wet, b));
        let mut app = shape_app(wet);
        let shared = app.world_mut().resource_mut::<Assets<NifMaterial>>().add(material(|_| {}));
        let sa = app.world_mut().spawn((limb(), RefVisual(a), MeshMaterial3d(shared.clone()))).id();
        let sb = app.world_mut().spawn((limb(), RefVisual(b), MeshMaterial3d(shared.clone()))).id();
        app.update();
        let wet = app.world().resource::<ActorWet>();
        let (ia, ib) = (wet.slot_of(a).unwrap(), wet.slot_of(b).unwrap());
        assert_eq!((tag(&app, sa), tag(&app, sb)), (Kind::Neutral.tag(ia), Kind::Neutral.tag(ib)));
        let g = wet.published(Aid::None);
        let amounts = |i: usize| if i.is_multiple_of(2) { (g.slots[i / 2].x, g.slots[i / 2].y) } else { (g.slots[i / 2].z, g.slots[i / 2].w) };
        assert!(amounts(ia).0 > 0.6 && amounts(ib) == (0.0, 0.0), "{:?} {:?}", amounts(ia), amounts(ib));
        assert!(g.info.x > 0.6, "the shaders' first test passes while one is wet");
    }

    /// Armour put on is a new shape of the same actor: it takes the actor's slot, so its water,
    /// at once; a material changed (a texture swap to metal) changes its kind, not its slot.
    #[test]
    fn equipment_swaps_take_the_actors_wetness() {
        let a = 0x0002_0001;
        let mut world = World::new();
        let mut wet = ActorWet::default();
        wet.select(&mut [candidate(&mut world, a, 50.0)], |_| Store::FULL);
        let i = wet.slot_of(a).unwrap();
        let mut app = shape_app(wet);
        let cloth = app.world_mut().resource_mut::<Assets<NifMaterial>>().add(material(|m| m.extension.outfit_kind = 2.0));
        let metal = app.world_mut().resource_mut::<Assets<NifMaterial>>().add(material(|m| m.extension.outfit_kind = 3.0));
        let body = app.world_mut().spawn((limb(), RefVisual(a), MeshMaterial3d(cloth.clone()))).id();
        app.update();
        assert_eq!(tag(&app, body), Kind::Cloth.tag(i));
        // Armour comes on: a new shape, wet as the actor is from its first frame.
        let armour = app.world_mut().spawn((limb(), RefVisual(a), MeshMaterial3d(metal.clone()))).id();
        app.update();
        assert_eq!(tag(&app, armour), Kind::Metal.tag(i));
        // The body's material swapped: reclassified.
        app.world_mut().entity_mut(body).insert(MeshMaterial3d(metal));
        app.update();
        assert_eq!(tag(&app, body), Kind::Metal.tag(i));
        // A shape of no known actor stays untagged.
        let stray = app.world_mut().spawn((limb(), MeshMaterial3d(cloth))).id();
        app.update();
        assert_eq!(tag(&app, stray), 0);
        assert_eq!(app.world().get::<ActorWetShape>(stray), Some(&ActorWetShape { owner: None, kind: None }));
    }

    /// The first-person rig's shapes (gear_wet.rs `GearPart`) are never an actor's, whatever else
    /// they carry; a first-person material is dry here.
    #[test]
    fn first_person_gear_is_not_wet_twice() {
        let mut world = World::new();
        let mut wet = ActorWet::default();
        let mut c = candidate(&mut world, PLAYER, 0.0);
        c.player = true;
        wet.select(&mut [c], |_| Store::FULL);
        let mut app = shape_app(wet);
        let plain = app.world_mut().resource_mut::<Assets<NifMaterial>>().add(material(|_| {}));
        let arms = app.world_mut().resource_mut::<Assets<NifMaterial>>().add(material(|m| m.extension.first_person = true));
        let gear = app.world_mut().spawn((limb(), PlayerShape, crate::gear_wet::GearPart::Skin, MeshMaterial3d(plain.clone()))).id();
        let first = app.world_mut().spawn((limb(), PlayerShape, MeshMaterial3d(arms))).id();
        let body = app.world_mut().spawn((limb(), PlayerShape, MeshMaterial3d(plain))).id();
        app.update();
        assert!(app.world().get::<ActorWetShape>(gear).is_none() && app.world().get::<MeshTag>(gear).is_none(), "the gear's own");
        assert_eq!(tag(&app, first), 0, "a first-person material: dry here");
        let i = app.world().resource::<ActorWet>().slot_of(PLAYER).unwrap();
        assert_eq!(tag(&app, body), Kind::Neutral.tag(i), "the third-person body is the actor path's");
    }

    /// An actor gone gives its slot up; a new actor taking it starts from its own seed, never
    /// the old water; the same actor spawned again keeps its water.
    #[test]
    fn despawn_frees_the_slot_and_a_new_actor_does_not_inherit_it() {
        let (a, b, c) = (0x0003_0001, 0x0003_0002, 0x0003_0003);
        let mut world = World::new();
        let ca = candidate(&mut world, a, 100.0);
        let cb = candidate(&mut world, b, 200.0);
        let mut wet = ActorWet::default();
        wet.select(&mut [ca, cb], |_| Store::FULL);
        let ia = wet.slot_of(a).unwrap();
        let generation = wet.generation;
        // A is despawned: missing from the ranking.
        assert_eq!(wet.select(&mut [cb], |_| Store::DRY), (0, 1));
        assert_eq!(wet.slot_of(a), None);
        assert!(wet.generation > generation, "its shapes' tags are written again");
        // C comes in dry weather and takes the freed slot: dry.
        let cc = candidate(&mut world, c, 150.0);
        assert_eq!(wet.select(&mut [cb, cc], |_| Store::DRY), (1, 0));
        assert_eq!(wet.slot_of(c), Some(ia));
        assert_eq!(store_of(&wet, c), Store::DRY, "no water inherited");
        assert_eq!(store_of(&wet, b), Store::FULL, "B keeps its own");
        // B's model spawned again (a new root, the same reference): it keeps its water.
        let b_again = candidate(&mut world, b, 200.0);
        assert_eq!(wet.select(&mut [b_again, cc], |_| Store::DRY), (0, 0));
        assert_eq!(store_of(&wet, b), Store::FULL);
        assert_eq!(wet.slot(wet.slot_of(b).unwrap()).unwrap().root, b_again.root);
    }

    #[test]
    fn swimming_soaks_then_it_drips_and_dries() {
        let mut world = World::new();
        let mut wet = ActorWet::default();
        wet.select(&mut [candidate(&mut world, 7, 10.0)], |_| Store::DRY);
        run(&mut wet, 60.0, 1.0, SWIM);
        assert_eq!(store_of(&wet, 7), Store::FULL);
        run(&mut wet, 60.0, 30.0, CLEAR);
        let s = store_of(&wet, 7);
        assert!(s.film > 0.75 && s.drops > 0.3 && s.drops < 0.7, "out of the water: dripping {s:?}");
        run(&mut wet, 60.0, 1200.0, CLEAR);
        assert!(store_of(&wet, 7).gone(), "dry in the end");
    }

    /// Indoors no rain falls and it dries faster; back outdoors it goes on from what is left. A
    /// trip indoors is no new world; a travel outdoors is (`PlaceTrack`).
    #[test]
    fn indoors_and_back_goes_on_and_a_travel_resets() {
        let mut world = World::new();
        let (mut open, mut inside) = (ActorWet::default(), ActorWet::default());
        for w in [&mut open, &mut inside] {
            w.select(&mut [candidate(&mut world, 9, 10.0)], |_| Store::FULL);
        }
        run(&mut open, 60.0, 60.0, CLEAR);
        run(&mut inside, 60.0, 60.0, INDOORS);
        let (o, i) = (store_of(&open, 9), store_of(&inside, 9));
        assert!(i.film < o.film && i.film > 0.3, "drier indoors, not dry at once: {i:?} {o:?}");
        run(&mut inside, 60.0, 10.0, RAIN);
        assert!(store_of(&inside, 9).film > i.film, "back out: it goes on");
        let mut place = PlaceTrack::default();
        let out = Place { outdoors: true, worldspace: 1, travel: 0 };
        assert!(!place.moved(out));
        assert!(!place.moved(Place { outdoors: false, ..out }), "indoors is no new world");
        assert!(!place.moved(Place { travel: 1, ..out }), "back out through a door");
        assert!(place.moved(Place { travel: 2, ..out }), "a fast travel");
        inside.clear();
        assert_eq!((inside.tracked(), store_of(&inside, 9)), (0, Store::DRY));
        assert_eq!(seed(1.0, 0.8, 1.0, (1.0, 1.0), true), Store::DRY, "an actor met indoors starts dry");
        assert_eq!(seed(0.5, 0.8, 1.0, (0.0, 0.0), false), Store { film: 0.4, drops: 0.0 });
    }

    /// A newcomer starts from its own place: ahead of an arriving front dry however wet the
    /// region is; behind it (and behind a leaving front's trailing edge, land already rained on)
    /// the regional film by its exposure; where the ground map holds its feet, the map's film;
    /// no front, as before.
    #[test]
    fn a_newcomer_starts_from_the_state_at_its_own_place() {
        // A front heading +x from the origin, its leading edge at 0, the rain at half its fall.
        let arriving = FrontNow { at: Vec4::new(0.0, 0.0, 1.0, 0.0), edge: Vec4::new(0.0, -1.0e8, 2.0, 0.0), bend: Vec4::ZERO };
        let (ahead, behind) = (Vec2::new(20_000.0, 0.0), Vec2::new(-20_000.0, 0.0));
        assert_eq!(arriving.share(ahead), 0.0);
        assert_eq!(arrived(&arriving, ahead), 0.0, "ahead of the front: no rain has come");
        assert_eq!(arrived(&arriving, behind), 1.0);
        let mid = arrived(&arriving, Vec2::ZERO);
        assert!(mid > 0.0 && mid <= 1.0, "across the soft edge: {mid}");
        // A leaving front: upwind of its trailing edge the rain has stopped, the land was rained on.
        let leaving = FrontNow { edge: Vec4::new(1.0e8, 0.0, 2.0, 0.0), ..arriving };
        assert_eq!(leaving.share(behind), 0.0);
        assert_eq!(arrived(&leaving, behind), 1.0);
        assert_eq!(arrived(&FrontNow::default(), ahead), 1.0, "no front");
        assert_eq!(arrived(&arriving, Vec2::new(f32::NAN, 0.0)), 1.0);
        // The region soaked (0.9), the actor in the open (exposure 1), the map not holding it.
        let none = (0.0, 0.0);
        assert_eq!(seed(1.0, 0.9, arrived(&arriving, ahead), none, false), Store::DRY, "ahead of the front: dry");
        assert_eq!(seed(1.0, 0.9, arrived(&arriving, behind), none, false).film, 0.9);
        assert_eq!(seed(1.0, 0.9, arrived(&FrontNow::default(), ahead), none, false).film, 0.9, "no front: as before");
        // The ground map holds the actor's feet: its film, whatever the regional store says.
        let patch = seed(1.0, 0.9, 1.0, (0.1, 1.0), false).film;
        assert!((patch - 0.1).abs() < 1e-6, "the map's own: a dry patch, {patch}");
        assert_eq!(seed(1.0, 0.0, 0.0, (0.7, 1.0), false).film, 0.7, "the map's own: rained on here");
        let half = seed(1.0, 0.8, 1.0, (0.2, 0.5), false).film;
        assert!((half - 0.5).abs() < 1e-6, "the map's share blends: {half}");
        assert_eq!(seed(1.0, 0.9, 1.0, (f32::NAN, f32::NAN), false).film, 0.9, "no number from the map: the fallback");
        // A ranking seeds a newcomer ahead of the front dry, one behind it wet; never each other's.
        let mut world = World::new();
        let mut a = candidate(&mut world, 0x0005_0001, 100.0);
        a.at = Vec3::new(ahead.x, 0.0, ahead.y);
        let mut b = candidate(&mut world, 0x0005_0002, 200.0);
        b.at = Vec3::new(behind.x, 0.0, behind.y);
        let mut wet = ActorWet::default();
        wet.select(&mut [a, b], |c| seed(1.0, 0.9, arrived(&arriving, Vec2::new(c.at.x, c.at.z)), none, false));
        assert_eq!(store_of(&wet, a.reference), Store::DRY);
        assert_eq!(store_of(&wet, b.reference).film, 0.9);
    }

    /// The tracker asks the level-aware cover: a head-height receiver on the road under a thick
    /// deck (game z 200 to 400 over x 512 to 1024) in rain leaning in from the open side (slant
    /// 0.5 towards +x) is sheltered by the deck's measured body, where the plain slab's path
    /// (64 units under the top) passes under it and calls it open; the gear and the ground answer
    /// so there (rain_ground.rs `the_road_under_a_deck_is_wet_only_under_its_rim`).
    #[test]
    fn a_head_under_a_thick_deck_in_slanted_rain_is_sheltered() {
        use crate::rain_cover::slant::scene::Scene;
        use crate::rain_cover::{Surface, WorldKey};
        let scene = Scene::new(0.0).with(Vec3::new(512.0, -5000.0, 200.0), Vec3::new(1024.0, 5000.0, 400.0));
        let mut cover = RainCover::default();
        cover.observe(WorldKey { space: Space::Exterior, worldspace: 7, travel: 0 }, 0);
        // The camera on the road beside the deck (game space), as rain_ground.rs's test.
        let eye = Vec3::new(300.0, 0.0, 150.0);
        for _ in 0..3000 {
            if cover.sample(eye, Vec2::ZERO, |a, b| scene.cast(a, b).map(|h| (h, if h > 1.0 { Surface::Hard } else { Surface::Absorbent }))) == 0 {
                break;
            }
        }
        let slant = Vec2::new(0.5, 0.0);
        // Bevy (x, y up, z) = game (x, z, -y): an actor on the road at game (600, 20), 88 units in
        // under the deck's rim; its head HEAD_UP over it. Leaning back up the slant the path
        // stays under the deck to game z 276 (inside its body, 200 to 400) and leaves it below
        // the plain slab (336 to 400).
        let head = Vec3::new(600.0, 0.0, -20.0) + Vec3::Y * HEAD_UP;
        let plain = cover.exposure(head, slant);
        let level = cover.exposure_at_level(head, slant);
        assert_eq!(plain.open, 1.0, "the plain slab: through the deck's lower body");
        assert_eq!(level.open, 0.0, "the measured slab shelters the head");
        assert!(level.known() > 0.5, "{level:?}");
        let field = RainField::default();
        let (rain, _, open) = reach_at(Some(&cover), Some(&field), 1.0, slant, head, false);
        assert_eq!((rain, open), (exposed(1.0, level).0, level.share(UNKNOWN_OPEN)), "the tracker's answer is the level-aware one");
        assert!(rain < exposed(1.0, plain).0 - 0.4, "not wetted through the deck: {rain} against {}", exposed(1.0, plain).0);
        // Stepped a minute in that rain the actor stays drier than the old answer would leave it.
        let mut world = World::new();
        let (mut now, mut old) = (ActorWet::default(), ActorWet::default());
        for w in [&mut now, &mut old] {
            w.select(&mut [candidate(&mut world, 11, 10.0)], |_| Store::DRY);
        }
        let weather = |e: Exposure| {
            let (rain, sheltered) = exposed(1.0, e);
            Weather { rain, sheltered, submerged: false }
        };
        run(&mut now, 60.0, 60.0, weather(level));
        run(&mut old, 60.0, 60.0, weather(plain));
        assert!(store_of(&now, 11).film < store_of(&old, 11).film, "{:?} {:?}", store_of(&now, 11), store_of(&old, 11));
        // Indoors: nothing falls, known cover.
        assert_eq!(reach_at(Some(&cover), Some(&field), 1.0, slant, head, true), (0.0, true, 0.0));
        // The local rate is capped at 1: the rain is at most the open share (here, nothing known).
        assert_eq!(reach_at(None, Some(&field), 3.0, slant, head, false).0, UNKNOWN_OPEN);
    }

    /// Only actors within the drop range are gathered; a ranking orders at most RANKED of them and
    /// takes on the same actors, in the same slots, as ordering all, whatever order they come in;
    /// ties at one distance are settled by reference.
    #[test]
    fn the_ranking_is_bounded_and_deterministic() {
        assert!(eligible(0.0) && eligible(DROP_RANGE) && !eligible(DROP_RANGE + 1.0));
        assert!(!eligible(f32::NAN) && !eligible(f32::INFINITY));
        let mut world = World::new();
        // 150 actors at scrambled distances, some tied, some past the track range.
        let cands: Vec<Candidate> = (0..150u32).map(|i| candidate(&mut world, 0x200 + i, ((i * 37) % 101) as f32 * 30.0)).collect();
        let take = |order: &[Candidate]| {
            let mut wet = ActorWet::default();
            let mut list = order.to_vec();
            let got = wet.select(&mut list, |_| Store::DRY);
            (got, (0..SLOTS).map(|i| wet.slot(i).map(|s| s.reference)).collect::<Vec<_>>())
        };
        let mut reversed = cands.clone();
        reversed.reverse();
        let mut sorted = cands.clone();
        sorted.sort_by(rank);
        let (a, b, c) = (take(&cands), take(&reversed), take(&sorted));
        assert_eq!(a, b, "the order they come in changes nothing");
        assert_eq!(a, c);
        assert_eq!(a.0, (SLOTS, 0));
        // The nearest win, ties by reference: every one tracked is no farther than any left out.
        let mut wet = ActorWet::default();
        let mut list = cands.clone();
        wet.select(&mut list, |_| Store::DRY);
        let far = cands.iter().filter(|c| wet.slot_of(c.reference).is_some()).map(|c| (c.distance, c.reference)).fold((0.0f32, 0u32), |m, x| if rank_key(x) > rank_key(m) { x } else { m });
        for c in cands.iter().filter(|c| wet.slot_of(c.reference).is_none()) {
            assert!(rank_key((c.distance, c.reference)) > rank_key(far), "{c:?} left out before {far:?}");
        }
        // Held again with a third of them moved away past the drop range (not gathered): those
        // tracked among them are let go, the rest keep their slots.
        let mut kept: Vec<Candidate> = cands.iter().copied().filter(|c| c.reference % 3 != 0).collect();
        let before: Vec<_> = (0..SLOTS).map(|i| wet.slot(i).map(|s| s.reference)).collect();
        wet.select(&mut kept, |_| Store::DRY);
        for (i, r) in before.iter().enumerate() {
            if let Some(r) = r.filter(|r| r % 3 != 0) {
                assert_eq!(wet.slot(i).map(|s| s.reference), Some(r), "slot {i} kept");
            }
        }
        assert!(wet.tracked() <= SLOTS);
    }

    /// The order the tests compare by: distance, then reference.
    fn rank_key((distance, reference): (f32, u32)) -> (u32, u32) {
        (distance.to_bits(), reference)
    }

    /// At most SLOTS: the nearest within range, the player always; stable under jitter at the
    /// edge; a newcomer swaps in only when clearly nearer; a tracked actor goes only past the
    /// drop range.
    #[test]
    fn the_cap_holds_the_nearest_with_hysteresis() {
        let mut world = World::new();
        let mut cands: Vec<Candidate> = (0..40u32).map(|i| candidate(&mut world, 0x100 + i, 50.0 * i as f32)).collect();
        let mut player = candidate(&mut world, PLAYER, 0.0);
        player.player = true;
        player.distance = 5000.0;
        cands.push(player);
        let mut wet = ActorWet::default();
        let (added, removed) = wet.select(&mut cands, |_| Store::DRY);
        assert_eq!((added, removed, wet.tracked()), (SLOTS, 0, SLOTS));
        assert!(wet.slot_of(PLAYER).is_some(), "the player always");
        assert!(wet.slot_of(0x100 + 30).is_some() && wet.slot_of(0x100 + 31).is_none(), "the nearest win");
        let before: Vec<_> = (0..SLOTS).map(|i| wet.slot(i).map(|s| s.reference)).collect();
        assert_eq!(wet.select(&mut cands, |_| Store::DRY), (0, 0), "a ranking again changes nothing");
        // 31 comes a little nearer than the farthest tracked (30, at 1500): no swap.
        let at = |cands: &mut Vec<Candidate>, r: u32, d: f32| cands.iter_mut().find(|c| c.reference == r).unwrap().distance = d;
        at(&mut cands, 0x100 + 31, 1450.0);
        assert_eq!(wet.select(&mut cands, |_| Store::DRY), (0, 0), "no thrash at the edge");
        assert_eq!((0..SLOTS).map(|i| wet.slot(i).map(|s| s.reference)).collect::<Vec<_>>(), before, "slots kept in place");
        // Clearly nearer: it takes the farthest's slot.
        at(&mut cands, 0x100 + 31, 1100.0);
        assert_eq!(wet.select(&mut cands, |_| Store::DRY), (1, 1));
        assert!(wet.slot_of(0x100 + 31).is_some() && wet.slot_of(0x100 + 30).is_none());
        assert_eq!(wet.select(&mut cands, |_| Store::DRY), (0, 0), "and it holds");
        // Past the track range but short of the drop range: kept; past the drop range: let go.
        // (with nobody waiting who is clearly nearer: the rest stand out of range)
        for c in cands.iter_mut() {
            if !c.player && wet.slot_of(c.reference).is_none() {
                c.distance = 4000.0;
            }
        }
        at(&mut cands, 0x100, 3000.0);
        assert_eq!(wet.select(&mut cands, |_| Store::DRY).1, 0);
        assert!(wet.slot_of(0x100).is_some());
        at(&mut cands, 0x100, 3300.0);
        let (_, removed) = wet.select(&mut cands, |_| Store::DRY);
        assert!(removed >= 1 && wet.slot_of(0x100).is_none());
        assert!(wet.tracked() <= SLOTS);
    }

    /// Staggered visits stepped over real elapsed time: the same water at 30, 60 and 144 frames
    /// a second, within a sweep's lag where the weather changes, and exactly while it holds.
    #[test]
    fn staggered_visits_are_frame_rate_independent() {
        let story = |fps: f32| {
            let mut world = World::new();
            let mut wet = ActorWet::default();
            let mut cands: Vec<Candidate> = (0..10u32).map(|i| candidate(&mut world, i + 1, 100.0 * i as f32)).collect();
            wet.select(&mut cands, |_| Store::DRY);
            for (secs, w) in [(30.0, RAIN), (20.0, INDOORS), (40.0, Weather { rain: 0.5, ..CLEAR }), (120.0, CLEAR)] {
                run(&mut wet, fps, secs, w);
            }
            // The last segment's weather: what each pending time would be stepped in.
            settled(&wet, CLEAR)
        };
        let (a, b, c) = (story(30.0), story(60.0), story(144.0));
        for ((x, y), z) in a.iter().zip(&b).zip(&c) {
            for (p, q) in [(x, y), (y, z), (x, z)] {
                assert_eq!(p.0, q.0);
                assert!((p.1.film - q.1.film).abs() < 0.02 && (p.1.drops - q.1.drops).abs() < 0.05, "{p:?} {q:?}");
            }
        }
        // Held weather: exact.
        let held = |fps: f32| {
            let mut world = World::new();
            let mut wet = ActorWet::default();
            wet.select(&mut [candidate(&mut world, 1, 0.0), candidate(&mut world, 2, 10.0), candidate(&mut world, 3, 20.0)], |_| Store::DRY);
            run(&mut wet, fps, 40.0, RAIN);
            settled(&wet, RAIN)
        };
        for (p, q) in held(30.0).iter().zip(&held(144.0)) {
            assert!((p.1.film - q.1.film).abs() < 1e-3 && (p.1.drops - q.1.drops).abs() < 1e-3, "{p:?} {q:?}");
        }
    }

    #[test]
    fn the_visits_are_bounded() {
        for fps in [30.0f32, 60.0, 144.0] {
            let per = budget(1.0 / fps, SLOTS);
            assert!((1..=SLOTS / 4).contains(&per), "{fps}: {per}");
            assert!(per * (SWEEP_SECS * fps).ceil() as usize >= SLOTS, "all within a sweep at {fps}");
        }
        assert_eq!(budget(0.0, SLOTS), 0, "a pause visits nothing");
        assert_eq!(budget(f32::NAN, SLOTS), 0);
        assert_eq!(budget(1.0 / 60.0, 0), 0);
        assert_eq!(budget(1.0 / 500.0, 3), 1, "at least one");
        assert_eq!(budget(ALL_AT_ONCE_SECS, SLOTS), SLOTS, "a wait visits all");
        // A step visits at most the budget, never the same slot twice in a frame.
        let mut world = World::new();
        let mut wet = ActorWet::default();
        let mut cands: Vec<Candidate> = (0..SLOTS as u32).map(|i| candidate(&mut world, i + 1, i as f32)).collect();
        wet.select(&mut cands, |_| Store::DRY);
        let mut seen = Vec::new();
        assert_eq!(wet.step(1.0 / 60.0, |s| { seen.push(s.reference); Some(RAIN) }), budget(1.0 / 60.0, SLOTS));
        let mut unique = seen.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), seen.len());
    }

    /// Off: every slot given up, every tag 0, nothing published; the shapes are looked at
    /// afresh when it is on again.
    #[test]
    fn off_is_off() {
        let a = 0x0004_0001;
        let mut world = World::new();
        let mut wet = ActorWet::default();
        wet.select(&mut [candidate(&mut world, a, 10.0)], |_| Store::FULL);
        assert!(wet.published(Aid::None).info.x > 0.0);
        assert_eq!(wet.published(Aid::Off), NvfActorWet::default(), "the aid's off");
        assert_eq!(wet.published(Aid::Held(0.4)).slots[0], Vec4::new(0.4, 0.4, 0.0, 0.0), "the aid's held value");
        let mut app = shape_app(wet);
        let plain = app.world_mut().resource_mut::<Assets<NifMaterial>>().add(material(|_| {}));
        let s = app.world_mut().spawn((limb(), RefVisual(a), MeshMaterial3d(plain))).id();
        app.update();
        assert_ne!(tag(&app, s), 0);
        app.world_mut().resource_mut::<ActorWet>().set_off(true);
        app.update();
        let wet = app.world().resource::<ActorWet>();
        assert_eq!((tag(&app, s), wet.tracked()), (0, 0));
        assert_eq!(wet.published(Aid::None), NvfActorWet::default());
        assert!(app.world().get::<ActorWetShape>(s).is_none(), "classified afresh when on again");
        for _ in 0..3 {
            app.update();
        }
        assert!(app.world().get::<ActorWetShape>(s).is_none(), "off: nothing looked at");
        app.world_mut().resource_mut::<ActorWet>().set_off(false);
        app.update();
        assert_eq!(app.world().get::<ActorWetShape>(s).map(|w| w.owner), Some(Some(a)));
        assert_eq!(tag(&app, s), 0, "not tracked: dry");
    }

    /// The Droplets on characters row: on by default; its mark rides `info.x` and reads back,
    /// and the shaders' first test (`info.x > 0`) and the largest amount stay what they were.
    #[test]
    fn the_droplets_row_rides_info_x_and_keeps_its_readers() {
        assert!(droplets(), "on by default");
        for most in [0.0f32, 1.0e-4, 0.25, 0.6, 1.0] {
            for on in [false, true] {
                let x = carry(most, on);
                let (back, row) = carried(x);
                assert!((back - most).abs() < 1.0e-6, "{most} {on}: {back}");
                assert_eq!(x > 0.0, most > 0.0, "the first test: wet exactly when some actor is");
                assert_eq!(row, on && most > 0.0, "{most} {on}");
                assert_eq!(x >= DROPLETS_FROM, row, "the shader's decoding");
            }
        }
        assert_eq!(carry(f32::NAN, true), 0.0);
        assert_eq!(carry(3.0, false), 1.0, "an amount is 0..1, so it never reaches the mark");
        const { assert!(DROPLETS_FROM > 1.0 && DROPLETS_FROM < DROPLETS_MARK) };
        // As track publishes it: the row's mark on a wet actor's table, nothing on a dry one.
        let mut world = World::new();
        let mut wet = ActorWet::default();
        wet.select(&mut [candidate(&mut world, 0x0006_0001, 10.0)], |_| Store { film: 0.5, drops: 0.25 });
        let g = wet.published(Aid::None);
        assert_eq!(carried(carry(g.info.x, true)), (0.5, true));
        assert_eq!(carry(ActorWet::default().published(Aid::None).info.x, true), 0.0, "all dry: 0, the shaders skip it");
    }

    /// The Water streams on characters row: a second mark on `info.x`, carried only with the
    /// droplets' and only while some actor is wet. It reads back, the droplets' decoding and the
    /// shaders' first test stay what they were, and with the row off the value is `carry`'s to the
    /// bit.
    #[test]
    fn the_streams_row_rides_info_x_with_the_droplets_mark() {
        for most in [0.0f32, 1.0e-4, 0.25, 0.6, 1.0] {
            for droplets in [false, true] {
                assert_eq!(carry_rows(most, droplets, false).to_bits(), carry(most, droplets).to_bits(), "{most} {droplets}: the row off is today's value");
                for streams in [false, true] {
                    let x = carry_rows(most, droplets, streams);
                    let (back, drops_row, streams_row) = carried_rows(x);
                    assert!((back - most).abs() < 1.0e-6, "{most} {droplets} {streams}: {back}");
                    assert_eq!(x > 0.0, most > 0.0, "the first test: wet exactly when some actor is");
                    assert_eq!(drops_row, droplets && most > 0.0, "{most} {droplets} {streams}");
                    assert_eq!(streams_row, streams && droplets && most > 0.0, "{most} {droplets} {streams}");
                    // The shader's decodings (`nvf_actor_droplets`, `nvf_actor_streams`).
                    assert_eq!(x >= DROPLETS_FROM, drops_row);
                    assert_eq!(x >= STREAMS_FROM, streams_row);
                    assert_eq!(carried(x).1, drops_row, "the droplets' reader of before the row still reads its row");
                }
            }
        }
        assert_eq!(carry_rows(f32::NAN, true, true), 0.0);
        assert_eq!(carry_rows(0.5, false, true), 0.5, "no living drops: no runs, so no mark");
        assert_eq!(carry_rows(3.0, true, true), 1.0 + DROPLETS_MARK + STREAMS_MARK, "an amount is 0..1");
        const { assert!(STREAMS_FROM > 1.0 + DROPLETS_MARK && STREAMS_FROM < DROPLETS_MARK + STREAMS_MARK) };
        // What feeds the runs. Off: the kind's share, so in drops of 0.9 only metal, leather and
        // skin pass the runs' start (gear_wet.wesl RUN_FROM, 0.4; its last columns join at 0.75,
        // which skin's 0.54 and leather's 0.63 never reach). On: the slot's own drops on every
        // kind but hair, thinner and fainter on cloth and hide than on leather, skin and metal.
        let start = crate::gear_wet::runs::RUN_FROM;
        for kind in KINDS {
            let off = run_feed(kind, 0.9, false);
            assert_eq!(off, [0.9 * response(kind, 1.0, 0.5, 0.0)[3], 1.0, 1.0], "{kind:?}: off, the share at full width and show");
            assert_eq!(off[0] > start, matches!(kind, Kind::Metal | Kind::Leather | Kind::Skin), "{kind:?}: {off:?}");
            let on = run_feed(kind, 0.9, true);
            if kind == Kind::Hair {
                assert_eq!((on[0], on[2]), (0.0, 0.0), "none in hair");
                continue;
            }
            assert_eq!(on[0], 0.9, "{kind:?}: the slot's own water");
            assert!(on[1] > 0.0 && on[1] <= 1.0 && on[2] > 0.0 && on[2] <= 1.0, "{kind:?}: {on:?}");
        }
        for soaks in [Kind::Cloth, Kind::Hide] {
            for sheds in [Kind::Leather, Kind::Skin, Kind::Metal] {
                let (a, b) = (run_feed(soaks, 1.0, true), run_feed(sheds, 1.0, true));
                assert!(a[1] < b[1] && a[2] < b[2], "{soaks:?} {a:?} against {sheds:?} {b:?}");
            }
        }
        assert_eq!(run_feed(Kind::Metal, 0.7, true), [0.7, 1.0, 1.0], "metal: what it showed before");
    }

    /// The actors' own clock: still with no drops, the props' pace in full rain, at most
    /// CLOCK_IDLE of it once the rain stops, always within the wrap.
    #[test]
    fn the_actors_clock_runs_as_the_props() {
        use crate::prop_wet::{CLOCK_IDLE, CLOCK_RATE, CLOCK_WRAP};
        assert_eq!(clock_step(3.0, 1.0, 0.0, 1.0), 3.0, "no drops: no motion");
        assert!((clock_step(3.0, 1.0, 1.0, 1.0) - (3.0 + f64::from(CLOCK_RATE))).abs() < 1e-6);
        assert!(clock_step(3.0, 0.0, 1.0, 1.0) - 3.0 <= f64::from(CLOCK_IDLE) + 1e-6);
        let wrapped = clock_step(CLOCK_WRAP - 0.5, 1.0, 1.0, 1.0);
        assert!((0.0..CLOCK_WRAP).contains(&wrapped) && (wrapped - 0.5).abs() < 1e-6, "{wrapped}");
        assert_eq!(clock_step(3.0, 1.0, 1.0, f32::NAN), 3.0);
        assert_eq!(clock_step(f64::NAN, 1.0, 1.0, 1.0), 0.0);
    }

    #[test]
    fn unknown_cover_counts_half_and_known_cover_shelters() {
        use crate::rain_cover::CONFIDENCE_DOWN;
        assert_eq!(exposed(1.0, Exposure::UNKNOWN), (UNKNOWN_OPEN, false));
        assert_eq!(exposed(1.0, Exposure::new(0.0, CONFIDENCE_DOWN)), (0.0, true));
        assert_eq!(exposed(0.6, Exposure::new(1.0, CONFIDENCE_DOWN)), (0.6, false));
        assert_eq!(exposed(f32::NAN, Exposure::new(1.0, CONFIDENCE_DOWN)).0, 0.0);
    }

    /// The film by kind: dry unchanged, never rougher, cloth darkest and matte, metal and skin
    /// not darkened, more water never less wet; cloth shows its water longer than metal.
    #[test]
    fn the_responses_by_kind() {
        for kind in KINDS {
            for rough in [0.0f32, 0.2, 0.5, 0.8, 1.0] {
                for metallic in [0.0f32, 1.0] {
                    assert_eq!(film_look(kind, 0.0, rough, metallic), (1.0, rough), "dry: unchanged");
                    let mut last = (1.0, rough);
                    for w in [0.25, 0.5, 1.0] {
                        let (dark, r) = film_look(kind, w, rough, metallic);
                        assert!(r <= rough + 1e-6, "never rougher: {kind:?} {rough} {w}");
                        assert!((0.5..=1.0).contains(&dark), "{kind:?} {dark}");
                        assert!(dark <= last.0 + 1e-6 && r <= last.1 + 1e-6, "more water, never less wet: {kind:?}");
                        last = (dark, r);
                    }
                }
            }
        }
        assert!(film_look(Kind::Cloth, 1.0, 0.9, 0.0).0 < film_look(Kind::Leather, 1.0, 0.9, 0.0).0, "cloth soaks more");
        assert!(film_look(Kind::Cloth, 1.0, 0.9, 0.0).1 >= wesl::CLOTH_FLOOR, "wet cloth is no polished surface");
        assert_eq!(film_look(Kind::Metal, 1.0, 0.6, 1.0).0, 1.0, "metal does not darken");
        assert!(film_look(Kind::Metal, 1.0, 0.6, 1.0).1 < 0.2, "metal glosses");
        assert_eq!(film_look(Kind::Skin, 1.0, 0.6, 0.0).0, 1.0, "skin: a sheen only");
        assert!(film_look(Kind::Hair, 1.0, 0.8, 0.0).1 < 0.6, "hair clumps a little");
        assert!(response(Kind::Cloth, 0.2, 0.9, 0.0)[0] > 0.3 && response(Kind::Metal, 0.2, 0.6, 1.0)[0] < 0.1, "cloth looks wet longest");
        assert_eq!(response(Kind::Hair, 1.0, 0.5, 0.0)[3], 0.0, "no beads in hair");
    }

    /// actor_wet.wesl's constants, tag layout and slot count are the CPU's; the globals carry as
    /// many slots; the NIF shader tests the globals first and applies it before the lighting.
    #[test]
    fn the_shader_has_the_same_constants() {
        let source = include_str!("actor_wet.wesl");
        let f = |name: &str, value: f32| assert!(source.contains(&format!("const NVF_ACTOR_{name}: f32 = {value:?};")), "{name}");
        use wesl::*;
        for (name, value) in [
            ("NEUTRAL_DARKEN", NEUTRAL_DARKEN),
            ("POROUS_FROM", POROUS_FROM),
            ("POROUS_TO", POROUS_TO),
            ("SEALED_ROUGH", SEALED_ROUGH),
            ("POROUS_KEEP", POROUS_KEEP),
            ("CLOTH_DARKEN", CLOTH_DARKEN),
            ("CLOTH_FLOOR", CLOTH_FLOOR),
            ("CLOTH_SHOW", CLOTH_SHOW),
            ("LEATHER_DARKEN", LEATHER_DARKEN),
            ("LEATHER_ROUGH", LEATHER_ROUGH),
            ("SKIN_KEEP", SKIN_KEEP),
            ("FAST_SHOW", FAST_SHOW),
            ("HAIR_DARKEN", HAIR_DARKEN),
            ("HAIR_KEEP", HAIR_KEEP),
            ("METAL_ROUGH", METAL_ROUGH),
            ("HIDE_DARKEN", HIDE_DARKEN),
            ("DROPS_NEUTRAL", DROPS_NEUTRAL),
            ("DROPS_CLOTH", DROPS_CLOTH),
            ("DROPS_LEATHER", DROPS_LEATHER),
            ("DROPS_SKIN", DROPS_SKIN),
            ("DROPS_METAL", DROPS_METAL),
            ("DROPS_HIDE", DROPS_HIDE),
            ("DROP_ROUGH", DROP_ROUGH),
            ("LIVE_CELL", LIVE_CELL),
            ("LIVE_SMALL", LIVE_SMALL),
            ("LIVE_LARGE", LIVE_LARGE),
            ("LIVE_WRAP", LIVE_WRAP),
            ("RUN_SCALE", RUN_SCALE),
            ("DROPLETS_MARK", super::DROPLETS_MARK),
            ("DROPLETS_FROM", super::DROPLETS_FROM),
        ] {
            f(name, value);
        }
        assert!(source.contains(&format!("const NVF_ACTOR_TAG_BASE: u32 = 0x{TAG_BASE:08x}u;")));
        assert!(source.contains(&format!("const NVF_ACTOR_SLOTS: u32 = {SLOTS}u;")));
        for (name, kind) in [("NEUTRAL", Kind::Neutral), ("CLOTH", Kind::Cloth), ("LEATHER", Kind::Leather), ("SKIN", Kind::Skin), ("HAIR", Kind::Hair), ("METAL", Kind::Metal), ("HIDE", Kind::Hide)] {
            assert!(source.contains(&format!("const NVF_ACTOR_{name}: u32 = {}u;", kind as u32)), "{name}");
        }
        // The decoding the tests mirror, the response's never-rougher rule, no clock in the beads.
        assert!(source.contains("let slot = tag & 0xffu;"));
        assert!(source.contains("let kind = (tag >> 8u) & 0xffu;"));
        assert!(source.contains("wet.rough = min(lit.rough, mix(lit.rough, r.z, w));"));
        assert!(source.contains("wet.base = lit.base * (1.0 - r.y * w * (1.0 - m));"));
        assert!(!source.contains("dpdx") && !source.contains("fwidth") && !source.contains("globals.time"), "no derivatives, no time but the clock handed in");
        // The living drops: the row read from info.x, the clock from info.w, the props' wrap, the
        // static beads kept for the row off and for no tangents.
        assert!(source.contains("return info.x >= NVF_ACTOR_DROPLETS_FROM;"));
        assert!(source.contains("if nvf_actor_droplets(info) && t_len > 1.0e-6 {"));
        assert!(source.contains("return nvf_actor_live(wet, lit, place, drops, run, info.w, up, t / t_len);"));
        // The Water streams on characters row: its mark read from info.x; off, the runs are fed
        // the kind's share at full width and show (products by 1: the maths of before the row);
        // on, the slot's own drops, glowing texels left out, by the kind's width and show.
        f("STREAMS_MARK", super::STREAMS_MARK);
        f("STREAMS_FROM", super::STREAMS_FROM);
        for (name, value) in [
            ("STREAM_WIDTH_NEUTRAL", STREAM_WIDTH_NEUTRAL),
            ("STREAM_WIDTH_CLOTH", STREAM_WIDTH_CLOTH),
            ("STREAM_WIDTH_LEATHER", STREAM_WIDTH_LEATHER),
            ("STREAM_WIDTH_SKIN", STREAM_WIDTH_SKIN),
            ("STREAM_WIDTH_METAL", STREAM_WIDTH_METAL),
            ("STREAM_WIDTH_HIDE", STREAM_WIDTH_HIDE),
            ("STREAM_SHOW_NEUTRAL", STREAM_SHOW_NEUTRAL),
            ("STREAM_SHOW_CLOTH", STREAM_SHOW_CLOTH),
            ("STREAM_SHOW_LEATHER", STREAM_SHOW_LEATHER),
            ("STREAM_SHOW_SKIN", STREAM_SHOW_SKIN),
            ("STREAM_SHOW_METAL", STREAM_SHOW_METAL),
            ("STREAM_SHOW_HIDE", STREAM_SHOW_HIDE),
        ] {
            f(name, value);
        }
        assert!(source.contains("return info.x >= NVF_ACTOR_STREAMS_FROM;"));
        assert!(source.contains("var run = vec3<f32>(drops, 1.0, 1.0);"), "the row off: the kind's share, whole");
        assert!(source.contains("if nvf_actor_streams(info) {\n            run = nvf_actor_stream(kind, amounts.y * keep);") || source.contains("if nvf_actor_streams(info) {\r\n            run = nvf_actor_stream(kind, amounts.y * keep);"), "the row on: the slot's own drops");
        assert!(source.contains("let rs = NVF_ACTOR_RUN_SCALE * run.y;"));
        assert!(source.contains("let s = nvf_gear_runs(q / rs, fall, run.x, clock, place.footprint / rs) * vec4<f32>(run.z, run.z, run.z, 1.0);"));
        assert!(source.contains("let drops = amounts.y * keep * r.w;"), "the resting drops keep the kind's share");
        assert!(source.contains("r = vec3<f32>(0.0, 1.0, 0.0);"), "no runs in hair");
        assert!(source.contains("let b = nvf_actor_beads(place.uv.xy, drops, place.footprint);"));
        assert!(source.contains("let fall = vec2<f32>(-tu.y, -tv.y);"));
        assert!(source.contains("import nvforever::gear_wet::nvf_gear_runs;"), "the runs are the gear's; no prop_wet import (its binding 63)");
        assert!(!source.contains("nvforever::prop_wet") && !source.contains("@binding"), "no bindings");
        assert_eq!(f64::from(LIVE_WRAP), crate::prop_wet::CLOCK_WRAP, "a life turns whole on the props' clock");
        for (name, turns) in [("LIVE_TURNS", 40u32), ("LIVE_TURNS_SPAN", 60u32)] {
            assert!(source.contains(&format!("const NVF_ACTOR_{name}: u32 = {turns}u;")), "{name}");
        }
        let globals = include_str!("../../vendor/bevy_render/src/globals.wesl");
        assert!(globals.contains(&format!("nvf_actor: array<vec4<f32>, {NVF_ACTOR_PAIRS}>,")));
        assert!(globals.contains("nvf_actor_info: vec4<f32>,"));
        let material = include_str!("../../nvf-assets/src/nif_material.wesl");
        assert!(material.contains("@if(NVF_ACTOR_WET && !PREPASS_PIPELINE) if globals.nvf_actor_info.x > 0.0 {"), "every actor dry: one uniform test");
        assert!(material.find("let actor_out = nvf_actor_apply(").unwrap() < material.find("out.color = apply_pbr_lighting(pbr_input);").unwrap(), "before the lighting");
        assert!(material.contains("let actor_out = nvf_actor_apply(actor_kind, actor_amounts, globals.nvf_actor_info, actor_in, actor_place);"), "the row and the clock ride the globals' info");
        assert_eq!(nvf_assets::nif_material::ACTOR_WET_DEF, "NVF_ACTOR_WET");
    }

    /// The NIF shader's own source without the actors' lines.
    fn without_actor(source: &str) -> String {
        let mut out = String::new();
        let mut depth = 0i32;
        let braces = |l: &str| l.matches('{').count() as i32 - l.matches('}').count() as i32;
        for line in source.lines() {
            if depth > 0 {
                depth += braces(line);
                continue;
            }
            if line.trim_start().starts_with("@if(NVF_ACTOR_WET") {
                depth = braces(line).max(0);
                continue;
            }
            out.push_str(line);
            out.push('\n');
        }
        out
    }

    /// nif_material.wesl composes and validates with the actors' def (bindless or not, with
    /// texture coordinates and tangents or without), and without it is declaration for
    /// declaration the shader with the actors' lines taken out.
    #[test]
    fn the_nif_shader_composes_with_the_actors_and_is_unchanged_without_it() {
        use crate::mesh_blend_shader_tests::{compose, declaration_difference, declarations, nif_defs, sources, vendored_modules};
        use nvf_assets::nif_surface_blend::HeightLayout;
        let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut modules = vendored_modules();
        let root = manifest.join("../nvf-assets/src");
        sources(&root, "nvf_assets", &root, &mut modules);
        modules.push(("embedded://nvforever/terrain_weights.wesl".into(), include_str!("terrain_weights.wesl").into()));
        modules.push(("embedded://nvforever/gear_wet.wesl".into(), include_str!("gear_wet.wesl").into()));
        modules.push(("embedded://nvforever/actor_wet.wesl".into(), include_str!("actor_wet.wesl").into()));
        let entry = "embedded://nvf_assets/nif_material.wesl";
        let original = modules.iter().find(|(p, _)| p == entry).map(|(_, s)| s.clone()).expect("nif_material.wesl");
        let stripped = without_actor(&original);
        assert_ne!(stripped, original);
        let mut before = modules.clone();
        before.iter_mut().find(|(p, _)| p == entry).unwrap().1 = stripped;
        for bindless in [false, true] {
            for uvs in [true, false] {
                for tangents in [false, true] {
                    let mut base = nif_defs(bindless, false, false, false, HeightLayout::STORED);
                    if !uvs {
                        base.retain(|d| *d != ShaderDefVal::from("VERTEX_UVS_A"));
                    }
                    base.retain(|d| *d != ShaderDefVal::from("VERTEX_TANGENTS"));
                    if tangents {
                        base.push("VERTEX_TANGENTS".into());
                    }
                    let key = format!("bindless={bindless} uvs={uvs} tangents={tangents}");
                    let off = declarations(&compose(&modules, entry, &base));
                    if let Some(d) = declaration_difference(&off, &declarations(&compose(&before, entry, &base))) {
                        panic!("{key}: without the def the shader is not the one without the actors; {d}");
                    }
                    let mut defs = base.clone();
                    defs.push(nvf_assets::nif_material::ACTOR_WET_DEF.into());
                    let on = compose(&modules, entry, &defs);
                    assert!(declaration_difference(&declarations(&on), &off).is_some(), "{key}: the def changes the shader");
                }
            }
        }
    }
}
