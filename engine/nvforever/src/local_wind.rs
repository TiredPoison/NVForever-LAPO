//! The local wind: short-lived pushes of air about the player, beside the weather's wind
//! (docs/design/weather-wind.md §5; the Local gusts row, `weather_options::Choice::LocalWind`,
//! which answers only with Advanced weather on).
//!
//! **What it is** [design]. A shot, a blast, a swing and a creature on the move each stir the
//! air about them for a fraction of a second. Each is a *source*: a sphere in the world whose
//! air moves one way ([`Kind::Directional`]), outwards from its middle ([`Kind::Radial`]) or
//! round an axis ([`Kind::Swirl`]), strongest inside and nothing at its reach. At most
//! [`NVF_LOCAL_WIND_SOURCES`] live at once ([`LocalWind`]); a newcomer to a full list takes the
//! weakest one's place. The grass, the trees and the placed plants lean by the sources' air on
//! top of the gust's lean (wind_field.wesl `nvf_local_wind_offset`, `nvf_local_wind_bend`), and
//! the particles of every effect in the world but the weather's own are pushed along it
//! (particles.rs `stir`): smoke, dust, sparks, a muzzle's puff.
//!
//! **With the weather's wind, never into it.** The sources add to what the weather's wind does
//! and are carried downwind a little while they live ([`CARRY`]); they read
//! [`crate::wind_field::WindState`] and never write it, so clouds, the rain's slant, the cloud
//! shadows and the gust field know nothing of them.
//!
//! **A compact list, not a simulated volume** [design; the idea of a few shared short-lived wind
//! sources after Rockenbeck, "Blowing from the West" (GDC 2021; titles and diagrams only), and of sources that
//! blow one way, outwards or round, of wakes behind what moves and of particles taking a local
//! air beside the ambient one after Feeley, "Interactive Wind and Vegetation in God of War"
//! (SIGGRAPH 2019 Advances course), slides 17-22 and 38-41; inspiration only, no code or numbers
//! taken: every shape, speed and time here is ours].
//!
//! **Units and axes.** Sources are kept in Bevy world space (y up), units a second; the game's
//! (x, y, z) is Bevy's (x, z, -y) ([`to_bevy`], [`to_game`]: the world root is that turn alone,
//! `world::game_to_bevy`). Combat's messages and the particles are in game space.
//!
//! **To the GPU** through the frame's globals ([`NvfLocalWind`], vendored globals.rs): written
//! with `set_if_neq`, so with the row off or no source alive the table stays at zero and
//! unchanged, nothing is copied to the render world, and the shaders skip on `info.x > 0`. The
//! functions here are wind_field.wesl's, line for line ([`air`], [`offset`], [`bend`]); a test
//! runs the shader on the GPU and compares.
//!
//! **Where the sources come from** ([`gather`]): the player's and the actors' shots
//! (`ShotFired`), blasts (`ExplosionFx`; the water's second message for the same blast is left
//! out), the player's swings (`WeaponAnim::attacks` while `Combat::player_swinging`), the
//! actors' blows as they land (`ActorStrike`), and a wake behind the few nearest actors that are
//! large or fast enough ([`wake_source`]; looked at every [`WAKE_SECS`], so standing actors and
//! idle jitter add nothing). A source with an owner renews its owner's last one of the same
//! kind instead of adding another, so automatic fire and a running creature hold one place in
//! the list, without a step in what they blow.
//!
//! Limits: a source is a sphere (a shot's is set ahead of the muzzle, which stands for a cone);
//! nothing blocks it (it blows through a wall); the frame before is drawn with this frame's
//! table, so a source's own coming and going is not in the motion vectors; a first-person
//! overlay's particles (the camera's own space) are not stirred; nothing is saved.

use bevy::prelude::*;
use bevy::render::globals::{NvfLocalWind, NVF_LOCAL_WIND_SOURCES};
use fnv_sim::FormId;
use nvf_play::combat::{ActorStrike, Combat, ExplosionFx, ExplosionLook, ShotFired, WeaponAnim};
use nvf_play::phys::PhysState;
use nvf_play::player::Player;
use std::collections::HashMap;

use crate::fly::FlyCam;
use crate::weather_options::{self, Choice};

// wind_field.wesl's constants (a test holds them to the shader's).
/// The air's speed (units a second) at the strongest ring of a source of strength 1 that blows
/// outwards or round [design].
pub const SPEED: f32 = 1600.0;
/// How far a vertex that takes the whole push moves, in seconds of the air's travel [design].
#[cfg_attr(not(test), allow(dead_code))]
const LEAN_SECS: f32 = 0.035;
/// The most such a vertex moves (game units) however hard the air [design].
#[cfg_attr(not(test), allow(dead_code))]
const MOST: f32 = 40.0;
/// The inverse of x (1 - x^2)^2 at its largest (x = 1 / sqrt 5).
const RING: f32 = 3.4939;
/// The lean the local push may bring a vertex to, as a share of its height above the foot.
#[cfg_attr(not(test), allow(dead_code))]
const BEND: f32 = 0.9;

/// The largest strength a packed source holds: under 1, so the whole part stays its kind.
const PACK_MOST: f32 = 0.996;
/// A source this far past its reach from the camera is dropped, and not taken (game units)
/// [design: about 85 m; beyond it a few units of lean are under a pixel].
const CULL_FAR: f32 = 6000.0;
/// The share of the weather's gust velocity a source is carried downwind by [design].
const CARRY: f32 = 0.25;
/// A source past its hold whose level has fallen under this is gone [design: of at most
/// [`MOST`] units, under half a unit].
const DEAD: f32 = 0.01;

// The sources' shapes [design, tuned by reasoning, to be tuned by eye in game].
/// A shot: how far its air reaches from its middle, which is [`SHOT_AHEAD`] of that before the
/// muzzle; the air's speed; seconds to come in, to hold and to die away.
const SHOT_REACH: f32 = 170.0;
const SHOT_AHEAD: f32 = 0.55;
const SHOT_SPEED: f32 = 900.0;
const SHOT_EASE: [f32; 3] = [0.03, 0.06, 0.12];
/// A blast: its reach is its EXPL radius times this, within bounds (and [`BLAST_PLAIN`] where
/// the record is not known); its speed its radius times [`BLAST_SPEED`] a second, within bounds.
const BLAST_REACH: f32 = 1.5;
const BLAST_REACH_BOUNDS: [f32; 2] = [220.0, 2400.0];
const BLAST_PLAIN: f32 = 400.0;
const BLAST_SPEED: f32 = 2.2;
const BLAST_SPEED_BOUNDS: [f32; 2] = [600.0, 1550.0];
const BLAST_EASE: [f32; 3] = [0.05, 0.15, 0.35];
/// A swing: its reach, how far before the eye (and below it) the player's is set, its speed.
const SWING_REACH: f32 = 120.0;
const SWING_AHEAD: f32 = 70.0;
const SWING_LOW: f32 = 25.0;
const SWING_SPEED: f32 = 650.0;
const SWING_EASE: [f32; 3] = [0.05, 0.10, 0.15];
/// Wakes: looked at this often (seconds); for actors within [`WAKE_RANGE`] of the player; at
/// most [`WAKE_BUDGET`] a look, the nearest.
const WAKE_SECS: f32 = 0.2;
const WAKE_RANGE: f32 = 2500.0;
const WAKE_BUDGET: usize = 3;
/// An actor leaves a wake when its speed (units a second) times its bulk (1 for a person:
/// [`WAKE_PERSON`]'s radius and height) reaches this [design: a person's walk does not, a
/// person's run barely, a large creature's walk does].
const WAKE_LEAST: f32 = 260.0;
const WAKE_PERSON: [f32; 2] = [24.0, 128.0];
/// Faster than this between two looks is a move by the game, not motion (units a second).
const WAKE_TELEPORT: f32 = 3000.0;
/// The wake's air: this share of the actor's speed, at most [`WAKE_MOST`].
const WAKE_SHARE: f32 = 0.6;
const WAKE_MOST: f32 = 500.0;
/// Held longer than [`WAKE_SECS`], so an actor that keeps moving keeps a steady wake.
const WAKE_EASE: [f32; 3] = [0.15, 0.25, 0.30];

/// Game-space point or direction → Bevy's (the inverse of `world::bevy_to_game`).
pub fn to_bevy(g: Vec3) -> Vec3 {
    Vec3::new(g.x, g.z, -g.y)
}

/// Bevy-space point or direction → the game's.
pub fn to_game(b: Vec3) -> Vec3 {
    crate::world::bevy_to_game(b)
}

/// Which way a source's air goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// One way, everywhere inside it.
    Directional,
    /// Away from its middle.
    Radial,
    /// Round its axis.
    Swirl,
}

impl Kind {
    fn code(self) -> f32 {
        match self {
            Kind::Directional => 0.0,
            Kind::Radial => 1.0,
            Kind::Swirl => 2.0,
        }
    }
}

/// A source's kind and strength (0-1) as one number: the whole part the kind, the fraction the
/// strength (wind_field.wesl `nvf_local_wind_source` takes them apart).
pub fn pack(kind: Kind, strength: f32) -> f32 {
    let strength = if strength.is_finite() { strength.clamp(0.0, PACK_MOST) } else { 0.0 };
    kind.code() + strength
}

/// [`pack`] taken apart, as the shader does.
pub fn unpack(packed: f32) -> (Kind, f32) {
    let code = packed.floor();
    let kind = if code < 0.5 {
        Kind::Directional
    } else if code < 1.5 {
        Kind::Radial
    } else {
        Kind::Swirl
    };
    (kind, packed - code)
}

/// One push of air (module notes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Source {
    /// Its middle (Bevy world).
    pub place: Vec3,
    /// How far from its middle its air reaches (world units).
    pub reach: f32,
    pub kind: Kind,
    /// The way it blows (one way) or its axis (round), unit, Bevy world; unused outwards.
    pub way: Vec3,
    /// The air's speed at its strongest, units a second.
    pub speed: f32,
    /// Seconds it takes to mostly come in, it is held for, and it takes to mostly die away.
    pub attack: f32,
    pub hold: f32,
    pub decay: f32,
    /// Seconds since it was added or last renewed.
    pub age: f32,
    /// How much of its speed it has now, 0-1 ([`Source::step`]).
    pub level: f32,
    /// Whose it is (a reference's id), 0 no one's: a new source of the same owner and kind
    /// renews this one ([`LocalWind::add`]).
    pub owner: u32,
}

impl Source {
    fn new(kind: Kind, place: Vec3, way: Vec3, speed: f32, reach: f32, ease: [f32; 3]) -> Source {
        Source { place, reach, kind, way, speed, attack: ease[0], hold: ease[1], decay: ease[2], age: 0.0, level: 0.0, owner: 0 }
    }

    /// Air going `way` (any length; `None` for none) at `speed` about `place`.
    pub fn directional(place: Vec3, way: Vec3, speed: f32, reach: f32, ease: [f32; 3]) -> Option<Source> {
        let way = way.try_normalize()?;
        Some(Source::new(Kind::Directional, place, way, speed, reach, ease))
    }

    /// Air going outwards from `place`, `speed` at its strongest ring.
    pub fn radial(place: Vec3, speed: f32, reach: f32, ease: [f32; 3]) -> Source {
        Source::new(Kind::Radial, place, Vec3::ZERO, speed, reach, ease)
    }

    /// Air going round `axis` through `place` (counter-clockwise seen from where the axis points).
    /// Nothing that happens in the game makes one yet: it is here for the shaders' third kind.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn swirl(place: Vec3, axis: Vec3, speed: f32, reach: f32, ease: [f32; 3]) -> Option<Source> {
        let axis = axis.try_normalize()?;
        Some(Source::new(Kind::Swirl, place, axis, speed, reach, ease))
    }

    /// Its owner set.
    pub fn owned(self, owner: u32) -> Source {
        Source { owner, ..self }
    }

    /// Whether every number of it can be used.
    fn sound(&self) -> bool {
        let positive = |v: f32| v.is_finite() && v > 0.0;
        self.place.is_finite() && self.way.is_finite() && positive(self.reach) && positive(self.speed) && positive(self.attack) && positive(self.decay) && self.hold.is_finite() && self.hold >= 0.0
    }

    /// Move on by `dt` seconds: the level goes towards 1 while it is held and towards 0 after,
    /// each as an exponential, so one long step and many short ones end at the same level.
    fn step(&mut self, dt: f32) {
        if dt.is_nan() || dt <= 0.0 {
            return;
        }
        let rising = (self.hold - self.age).clamp(0.0, dt);
        let falling = dt - rising;
        if rising > 0.0 {
            self.level += (1.0 - self.level) * (1.0 - (-rising / self.attack).exp());
        }
        if falling > 0.0 {
            self.level *= (-falling / self.decay).exp();
        }
        self.age += dt;
    }

    /// Whether it has died away.
    fn gone(&self) -> bool {
        self.age >= self.hold && self.level < DEAD
    }

    /// How much it matters now, for the list's last place: its speed, by its level once it is
    /// dying away (one still coming in counts whole).
    fn weight(&self) -> f32 {
        self.speed * if self.age < self.hold { 1.0 } else { self.level }
    }

    /// Its two vectors of the table ([`NvfLocalWind::sources`]).
    fn vectors(&self) -> [Vec4; 2] {
        let push = match self.kind {
            Kind::Directional => self.way * (self.speed * self.level),
            Kind::Radial => Vec3::ZERO,
            Kind::Swirl => self.way,
        };
        [self.place.extend(self.reach), push.extend(pack(self.kind, self.level * self.speed / SPEED))]
    }
}

/// The level of a source never renewed, `age` seconds after it was added ([`Source::step`] in
/// closed form).
#[cfg_attr(not(test), allow(dead_code))]
pub fn level_at(age: f32, attack: f32, hold: f32, decay: f32) -> f32 {
    if age.is_nan() || age <= 0.0 {
        return 0.0;
    }
    let risen = 1.0 - (-age.min(hold) / attack).exp();
    if age <= hold {
        risen
    } else {
        risen * (-(age - hold) / decay).exp()
    }
}

// wind_field.wesl's functions, line for line. ------------------------------------------------

/// The air one source moves at `at` (wind_field.wesl `nvf_local_wind_source`).
fn source_air(place: Vec4, push: Vec4, at: Vec3) -> Vec3 {
    let reach = place.w;
    if reach <= 0.0 {
        return Vec3::ZERO;
    }
    let d = at - place.xyz();
    let x2 = d.dot(d) / (reach * reach);
    if x2 >= 1.0 {
        return Vec3::ZERO;
    }
    let fall = (1.0 - x2) * (1.0 - x2);
    let kind = push.w.floor();
    let strength = push.w - kind;
    if kind < 0.5 {
        return push.xyz() * fall;
    }
    let ring = RING * SPEED * strength * fall / reach;
    if kind < 1.5 {
        return d * ring;
    }
    push.xyz().cross(d) * ring
}

/// The air all the sources of `table` move at `at`, Bevy world, units a second (wind_field.wesl
/// `nvf_local_wind_air`).
pub fn air(table: &NvfLocalWind, at: Vec3) -> Vec3 {
    let mut air = Vec3::ZERO;
    if table.info.x <= 0.0 {
        return air;
    }
    let count = (table.info.x as usize).min(NVF_LOCAL_WIND_SOURCES);
    for k in 0..count {
        air += source_air(table.sources[2 * k], table.sources[2 * k + 1], at);
    }
    air
}

/// How far that air moves a vertex that takes the whole push (wind_field.wesl
/// `nvf_local_wind_offset`).
#[cfg_attr(not(test), allow(dead_code))]
pub fn offset(table: &NvfLocalWind, at: Vec3) -> Vec3 {
    if table.info.x <= 0.0 {
        return Vec3::ZERO;
    }
    let push = air(table, at) * LEAN_SECS;
    push / (1.0 + push.dot(push) / (MOST * MOST)).sqrt()
}

/// A vertex the weather's wind moved by `offset` pushed on by `push` (world x, z), `lever` above
/// its foot (wind_field.wesl `nvf_local_wind_bend`).
#[cfg_attr(not(test), allow(dead_code))]
pub fn bend(offset: Vec3, push: Vec2, lever: f32) -> Vec3 {
    let before = offset.xz();
    let most = (BEND * lever).max(before.length());
    let mut after = before + push;
    let far = after.length();
    if far > most {
        after *= most / far;
    }
    let stood = (lever * lever - before.dot(before)).max(0.0).sqrt();
    let stands = (lever * lever - after.dot(after)).max(0.0).sqrt();
    Vec3::new(after.x, offset.y - (stood - stands), after.y)
}

// The list -----------------------------------------------------------------------------------

/// The sources alive, and what the shaders have of them this frame (module notes).
#[derive(Resource, Debug, Default)]
pub struct LocalWind {
    /// At most [`NVF_LOCAL_WIND_SOURCES`].
    sources: Vec<Source>,
    /// What was last handed to the globals ([`LocalWind::frame`]): [`LocalWind::air_at`] reads
    /// this, so the particles and the plants are moved by the same air.
    table: NvfLocalWind,
    /// The box about every source of `table` (Bevy world); `None` with none.
    reach: Option<(Vec3, Vec3)>,
    /// The camera (Bevy world) while any source lives, for the culling; `None` (the idle list,
    /// too): nothing is culled until the frame's step.
    eye: Option<Vec3>,
    /// The table handed out last was not all zeros.
    written: bool,
}

impl LocalWind {
    /// Whether any source is in what the shaders have: the particles' one test.
    pub fn alive(&self) -> bool {
        self.reach.is_some()
    }

    /// How many sources live.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn len(&self) -> usize {
        self.sources.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sources.is_empty()
    }

    /// Take `source` in (its age and level start at nothing). An owner's source renews that
    /// owner's last one of the same kind, keeping its level, so what it blows has no step. A
    /// full list gives the newcomer its weakest source's place, when the newcomer is no weaker.
    /// `false`: not taken (numbers that cannot be used, too far from the camera, weaker than
    /// all of a full list).
    pub fn add(&mut self, source: Source) -> bool {
        let mut source = Source { age: 0.0, level: 0.0, ..source };
        if !source.sound() || self.eye.is_some_and(|eye| eye.distance(source.place) > CULL_FAR + source.reach) {
            return false;
        }
        if source.owner != 0 {
            if let Some(old) = self.sources.iter_mut().find(|o| o.owner == source.owner && o.kind == source.kind) {
                source.level = old.level;
                *old = source;
                return true;
            }
        }
        if self.sources.len() < NVF_LOCAL_WIND_SOURCES {
            self.sources.push(source);
            return true;
        }
        let Some((weakest, weight)) = self.sources.iter().map(Source::weight).enumerate().min_by(|a, b| a.1.total_cmp(&b.1)) else { return false };
        if source.weight() < weight {
            return false;
        }
        self.sources[weakest] = source;
        true
    }

    /// Every source dropped (the row went off, another place).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn clear(&mut self) {
        self.sources.clear();
    }

    /// The frame's step: with `on`, every source `dt` seconds older and `carry * dt` farther
    /// (Bevy world), those died away or too far from `eye` dropped; without, all dropped.
    /// Returns the table to hand to the globals, or `None` while there is nothing to say: no
    /// source now and zeros handed out already (the idle state: nothing is written anywhere).
    pub fn frame(&mut self, on: bool, dt: f32, eye: Option<Vec3>, carry: Vec3) -> Option<NvfLocalWind> {
        self.eye = eye;
        if !on {
            self.sources.clear();
        }
        if self.sources.is_empty() && !self.written {
            return None;
        }
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        let carry = if carry.is_finite() { carry * dt } else { Vec3::ZERO };
        self.sources.retain_mut(|s| {
            s.step(dt);
            s.place += carry;
            !s.gone() && s.level.is_finite() && s.place.is_finite() && eye.is_none_or(|eye| eye.distance(s.place) <= CULL_FAR + s.reach)
        });
        let (table, reach) = self.built();
        self.table = table;
        self.reach = reach;
        self.written = !self.sources.is_empty();
        if !self.written {
            // Idle from here: the next source is not judged by where the camera was.
            self.eye = None;
        }
        Some(table)
    }

    /// The table of the sources as they are, and the box about them.
    fn built(&self) -> (NvfLocalWind, Option<(Vec3, Vec3)>) {
        let mut table = NvfLocalWind::default();
        let mut reach: Option<(Vec3, Vec3)> = None;
        let mut most = 0.0f32;
        for (k, s) in self.sources.iter().take(NVF_LOCAL_WIND_SOURCES).enumerate() {
            let [place, push] = s.vectors();
            table.sources[2 * k] = place;
            table.sources[2 * k + 1] = push;
            most = most.max(unpack(push.w).1);
            let (low, high) = (s.place - Vec3::splat(s.reach), s.place + Vec3::splat(s.reach));
            reach = Some(reach.map_or((low, high), |(a, b)| (a.min(low), b.max(high))));
        }
        if reach.is_some() {
            table.info = Vec4::new(self.sources.len().min(NVF_LOCAL_WIND_SOURCES) as f32, most, 0.0, 0.0);
        }
        (table, reach)
    }

    /// What the shaders have this frame.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn table(&self) -> &NvfLocalWind {
        &self.table
    }

    /// The local air at a place (Bevy world), units a second: exactly what the shaders work out
    /// there ([`air`]); nothing outside the box about the sources.
    pub fn air_at(&self, world: Vec3) -> Vec3 {
        match self.reach {
            Some((low, high)) if world.cmpge(low).all() && world.cmple(high).all() => air(&self.table, world),
            _ => Vec3::ZERO,
        }
    }

    /// [`LocalWind::air_at`] for a place in game space, the air in game space (the particles').
    pub fn air_at_game(&self, game: Vec3) -> Vec3 {
        let air = self.air_at(to_bevy(game));
        if air == Vec3::ZERO {
            air
        } else {
            to_game(air)
        }
    }
}

// The sources of what happens ------------------------------------------------------------------

/// A shot from `muzzle` along `dir` (Bevy world): a short push of air before the muzzle.
pub fn shot_source(muzzle: Vec3, dir: Vec3, owner: u32) -> Option<Source> {
    let dir = dir.try_normalize()?;
    Source::directional(muzzle + dir * (SHOT_REACH * SHOT_AHEAD), dir, SHOT_SPEED, SHOT_REACH, SHOT_EASE).map(|s| s.owned(owner))
}

/// A blast at `point` (Bevy world) of an EXPL of `radius` (0 or less: not known).
pub fn blast_source(point: Vec3, radius: f32) -> Source {
    let radius = if radius.is_finite() && radius > 0.0 { radius } else { BLAST_PLAIN / BLAST_REACH };
    let reach = (radius * BLAST_REACH).clamp(BLAST_REACH_BOUNDS[0], BLAST_REACH_BOUNDS[1]);
    let speed = (radius * BLAST_SPEED).clamp(BLAST_SPEED_BOUNDS[0], BLAST_SPEED_BOUNDS[1]);
    Source::radial(point, speed, reach, BLAST_EASE)
}

/// A swing or a blow whose middle is `at`, going `dir` (Bevy world).
pub fn swing_source(at: Vec3, dir: Vec3, owner: u32) -> Option<Source> {
    Source::directional(at, dir, SWING_SPEED, SWING_REACH, SWING_EASE).map(|s| s.owned(owner))
}

/// The wake of an actor whose feet are at `feet` and that moves at `velocity` (both game
/// space), `radius` wide and `height` tall: air dragged along behind it, when it is large or
/// fast enough ([`WAKE_LEAST`]); `None` for the rest, a standing actor's jitter included.
pub fn wake_source(feet: Vec3, velocity: Vec3, radius: f32, height: f32, owner: u32) -> Option<Source> {
    let speed = velocity.length();
    if !speed.is_finite() || speed > WAKE_TELEPORT || !radius.is_finite() || !height.is_finite() {
        return None;
    }
    let (radius, height) = (radius.max(1.0), height.max(1.0));
    let bulk = (radius / WAKE_PERSON[0]) * (height / WAKE_PERSON[1]);
    if speed * bulk < WAKE_LEAST {
        return None;
    }
    let way = velocity / speed;
    let reach = (radius * 2.5 + height * 0.35).clamp(60.0, 320.0);
    let middle = feet + Vec3::Z * (height * 0.45) - way * (reach * 0.4);
    Source::directional(to_bevy(middle), to_bevy(way), (speed * WAKE_SHARE).min(WAKE_MOST), reach, WAKE_EASE).map(|s| s.owned(owner))
}

/// What [`gather`] keeps between frames.
#[derive(Default)]
struct Gather {
    /// `WeaponAnim::attacks` last frame (`None`: not seen yet).
    attacks: Option<u32>,
    /// Seconds since the wakes were last looked at.
    wake_clock: f32,
    /// Where the actors near the player stood at the last look (game space).
    stood: HashMap<u32, Vec3>,
    /// The next look's, and the ranking's list: kept so a look allocates nothing.
    stands: HashMap<u32, Vec3>,
    ranked: Vec<(f32, Source)>,
    /// Which kinds of source were logged once: a shot, a blast, a swing, a wake.
    told: [bool; 4],
}

impl Gather {
    fn tell(&mut self, what: usize, taken: bool, line: &str) {
        if taken && !self.told[what] {
            self.told[what] = true;
            info!("local wind: {line}");
        }
    }
}

/// What happened this frame, as sources (module notes). Off with the row: the messages are
/// let go unread into anything and nothing is looked at.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn gather(
    time: Res<Time>,
    (mut shots, mut blasts, mut blows): (MessageReader<ShotFired>, MessageReader<ExplosionFx>, MessageReader<ActorStrike>),
    (combat, anim, player, phys): (Option<Res<Combat>>, Option<Res<WeaponAnim>>, Option<Res<Player>>, Option<Res<PhysState>>),
    mut local: ResMut<LocalWind>,
    mut state: Local<Gather>,
) {
    let attacks = anim.as_deref().map(|a| a.attacks);
    if !weather_options::on(Choice::LocalWind) {
        shots.clear();
        blasts.clear();
        blows.clear();
        state.attacks = attacks;
        state.wake_clock = 0.0;
        state.stood.clear();
        return;
    }
    let (combat, anim, player) = (combat.as_deref(), anim.as_deref(), player.as_deref());
    let point = |p: [f32; 3]| to_bevy(Vec3::from_array(p));

    // Shots: the player's from the muzzle of the weapon in hand (the eye without one) along the
    // view, an actor's from where its shot left.
    for shot in shots.read() {
        let from = if shot.shooter == FormId::PLAYER_REF {
            player.map(|p| (anim.and_then(|a| a.muzzle).unwrap_or_else(|| p.eye()), p.look_dir()))
        } else {
            shot.at.zip(shot.dir)
        };
        let Some((at, dir)) = from else { continue };
        if let Some(source) = shot_source(point(at), point(dir), shot.shooter.0) {
            let taken = local.add(source);
            state.tell(0, taken, "a shot stirs the air before its muzzle");
        }
    }

    // Blasts, by their EXPL's radius. The water thrown up is a second message for the same blast.
    for blast in blasts.read() {
        if blast.look == ExplosionLook::WaterSurface {
            continue;
        }
        let radius = combat.and_then(|c| c.forms.explosions.get(&blast.explosion)).map_or(0.0, |x| x.radius);
        let source = blast_source(point(blast.point), radius);
        if local.add(source) && !state.told[1] {
            state.told[1] = true;
            info!("local wind: a blast of radius {radius:.0} pushes the air out to {:.0} units", source.reach);
        }
    }

    // The actors' blows, as they land.
    for blow in blows.read() {
        let (at, dir) = (point(blow.point), point(blow.dir));
        if let Some(source) = swing_source(at - dir.normalize_or_zero() * (SWING_REACH * 0.3), dir, blow.attacker.0) {
            let taken = local.add(source);
            state.tell(2, taken, "a blow stirs the air");
        }
    }

    // The player's swing, as it starts: before the eye, along the view.
    let swung = matches!((state.attacks, attacks), (Some(before), Some(now)) if before != now);
    state.attacks = attacks;
    if swung && combat.is_some_and(Combat::player_swinging) {
        if let Some(p) = player {
            let (eye, dir) = (Vec3::from_array(p.eye()), Vec3::from_array(p.look_dir()));
            let middle = eye + dir * SWING_AHEAD - Vec3::Z * SWING_LOW;
            if let Some(source) = swing_source(to_bevy(middle), to_bevy(dir), FormId::PLAYER_REF.0) {
                let taken = local.add(source);
                state.tell(2, taken, "a swing stirs the air");
            }
        }
    }

    // Wakes: every WAKE_SECS, the actors near the player that moved since the last look.
    state.wake_clock += time.delta_secs();
    if state.wake_clock < WAKE_SECS {
        return;
    }
    let elapsed = std::mem::take(&mut state.wake_clock);
    let (Some(phys), Some(p)) = (phys.as_deref(), player) else {
        state.stood.clear();
        return;
    };
    let near = Vec3::from_array(p.feet);
    let state = &mut *state;
    state.stands.clear();
    state.ranked.clear();
    for (&id, body) in &phys.npcs {
        let feet = Vec3::from_array(body.ch.feet);
        let far = feet.distance_squared(near);
        if !far.is_finite() || far > WAKE_RANGE * WAKE_RANGE {
            continue;
        }
        state.stands.insert(id, feet);
        let Some(before) = state.stood.get(&id) else { continue };
        if let Some(source) = wake_source(feet, (feet - *before) / elapsed, body.ch.params.radius, body.ch.params.height, id) {
            state.ranked.push((far, source));
        }
    }
    std::mem::swap(&mut state.stood, &mut state.stands);
    state.ranked.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, source) in state.ranked.iter().take(WAKE_BUDGET) {
        if local.add(*source) && !state.told[3] {
            state.told[3] = true;
            info!("local wind: an actor on the move drags the air behind it");
        }
    }
}

/// The frame's step and the globals' table: after [`gather`], before the particles move. With
/// the row off or nothing alive this reads the row and returns: the table stays at zero,
/// unchanged, and nothing is extracted or uploaded for it.
fn advance(time: Res<Time>, cams: Query<&GlobalTransform, With<FlyCam>>, wind: Option<Res<crate::wind_field::WindState>>, mut local: ResMut<LocalWind>, mut out: ResMut<NvfLocalWind>) {
    let on = weather_options::on(Choice::LocalWind);
    if local.is_empty() && !local.written {
        return;
    }
    let eye = cams.single().ok().map(GlobalTransform::translation);
    // Carried a little by the weather's wind (read only; nothing goes back into it).
    let carry = wind.as_deref().filter(|_| crate::wind_field::enabled()).map_or(Vec3::ZERO, |w| {
        let v = w.velocity() * CARRY;
        Vec3::new(v.x, 0.0, v.y)
    });
    if let Some(next) = local.frame(on, time.delta_secs(), eye, carry) {
        out.set_if_neq(next);
    }
}

pub struct LocalWindPlugin;

impl Plugin for LocalWindPlugin {
    fn build(&self, app: &mut App) {
        // Combat's own messages (nvf-play registers them; adding one twice is nothing): so the
        // readers have their resources where combat is not built (a test's bare app).
        app.add_message::<ShotFired>()
            .add_message::<ExplosionFx>()
            .add_message::<ActorStrike>()
            .init_resource::<LocalWind>()
            .init_resource::<NvfLocalWind>()
            .add_systems(Update, (gather, advance).chain().after(crate::shot_fx::ShotFxSet).before(crate::particles::simulate).run_if(nvf_play::photo_mode::view_live));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EASE: [f32; 3] = [0.05, 0.1, 0.2];

    fn one_way(place: Vec3, way: Vec3, speed: f32) -> Source {
        Source::directional(place, way, speed, 200.0, EASE).unwrap()
    }

    /// A list with `sources`, each at its full level, and its table built.
    fn full(sources: &[Source]) -> LocalWind {
        let mut local = LocalWind::default();
        for s in sources {
            assert!(local.add(*s));
        }
        for s in &mut local.sources {
            s.level = 1.0;
        }
        let (table, reach) = local.built();
        (local.table, local.reach) = (table, reach);
        local
    }

    /// Runs `secs` at `fps`.
    fn run(local: &mut LocalWind, secs: f32, fps: f32) -> Option<NvfLocalWind> {
        let mut last = None;
        for _ in 0..(secs * fps).round() as usize {
            last = local.frame(true, 1.0 / fps, None, Vec3::ZERO);
        }
        last
    }

    #[test]
    fn the_level_comes_in_holds_and_dies_away_whatever_the_frame_rate() {
        let (attack, hold, decay) = (0.05, 0.1, 0.2);
        assert_eq!(level_at(0.0, attack, hold, decay), 0.0);
        assert!(level_at(0.1, attack, hold, decay) > 0.85);
        assert!(level_at(0.3, attack, hold, decay) < level_at(0.1, attack, hold, decay));
        assert!(level_at(1.5, attack, hold, decay) < DEAD);
        // No step anywhere: a millisecond on changes it by little.
        for k in 0..1500 {
            let t = k as f32 * 0.001;
            assert!((level_at(t + 0.001, attack, hold, decay) - level_at(t, attack, hold, decay)).abs() < 0.03, "{t}");
        }
        // Stepped at any frame rate it is the closed form, across the end of the hold too.
        for fps in [24.0f32, 30.0, 60.0, 144.0, 1000.0] {
            for secs in [0.05f32, 0.1, 0.25, 0.5] {
                let mut s = one_way(Vec3::ZERO, Vec3::X, 800.0);
                let frames = (secs * fps).round() as usize;
                for _ in 0..frames {
                    s.step(1.0 / fps);
                }
                let want = level_at(frames as f32 / fps, attack, hold, decay);
                assert!((s.level - want).abs() < 2e-3, "{fps} fps, {secs} s: {} for {want}", s.level);
            }
        }
        // The same table at 30 and at 144 frames a second.
        let table = |fps: f32| {
            let mut local = LocalWind::default();
            assert!(local.add(one_way(Vec3::new(10.0, 20.0, 30.0), Vec3::X, 800.0)));
            assert!(local.add(Source::radial(Vec3::new(-500.0, 0.0, 40.0), 1200.0, 600.0, EASE)));
            run(&mut local, 0.5, fps).unwrap()
        };
        let (slow, fast) = (table(30.0), table(144.0));
        assert_eq!(slow.info.x, 2.0);
        for (a, b) in slow.sources.iter().zip(fast.sources.iter()) {
            assert!((*a - *b).abs().max_element() < 0.02 * (1.0 + a.abs().max_element()), "{a} {b}");
        }
        // And it ends: the source goes, the list is empty.
        let mut local = LocalWind::default();
        assert!(local.add(one_way(Vec3::ZERO, Vec3::X, 800.0)));
        run(&mut local, 3.0, 60.0);
        assert!(local.is_empty() && !local.alive());
    }

    #[test]
    fn a_full_list_gives_up_its_weakest() {
        let mut local = LocalWind::default();
        for k in 0..NVF_LOCAL_WIND_SOURCES {
            assert!(local.add(one_way(Vec3::new(k as f32 * 1000.0, 0.0, 0.0), Vec3::X, 500.0 + 100.0 * k as f32)));
        }
        assert_eq!(local.len(), NVF_LOCAL_WIND_SOURCES);
        // Weaker than all of them: not taken.
        assert!(!local.add(one_way(Vec3::ZERO, Vec3::X, 100.0)));
        assert_eq!(local.len(), NVF_LOCAL_WIND_SOURCES);
        assert!(local.sources.iter().any(|s| s.speed == 500.0));
        // Stronger than the weakest: it takes that one's place, and the list is no longer.
        assert!(local.add(one_way(Vec3::new(0.0, 50.0, 0.0), Vec3::Z, 550.0)));
        assert_eq!(local.len(), NVF_LOCAL_WIND_SOURCES);
        assert!(!local.sources.iter().any(|s| s.speed == 500.0) && local.sources.iter().any(|s| s.speed == 550.0));
        // One dying away is weaker than its speed says.
        run(&mut local, 0.6, 60.0);
        let dying = local.sources.iter().map(Source::weight).fold(f32::MAX, f32::min);
        assert!(dying < 100.0, "{dying}");
        assert!(local.add(one_way(Vec3::ZERO, Vec3::X, 100.0)));
        // Numbers that cannot be used, and a source far from the camera.
        assert!(!local.add(one_way(Vec3::splat(f32::NAN), Vec3::X, 2000.0)));
        assert!(!local.add(Source::radial(Vec3::ZERO, 2000.0, 0.0, EASE)));
        assert!(!local.add(Source::radial(Vec3::ZERO, f32::INFINITY, 100.0, EASE)));
        assert!(Source::directional(Vec3::ZERO, Vec3::ZERO, 100.0, 100.0, EASE).is_none());
        local.frame(true, 0.0, Some(Vec3::ZERO), Vec3::ZERO);
        assert!(!local.add(one_way(Vec3::new(CULL_FAR + 300.0, 0.0, 0.0), Vec3::X, 5000.0)));
    }

    #[test]
    fn an_owners_source_is_renewed_without_a_step_and_far_ones_are_dropped() {
        let mut local = LocalWind::default();
        assert!(local.add(one_way(Vec3::ZERO, Vec3::X, 800.0).owned(7)));
        run(&mut local, 0.4, 60.0);
        let before = local.sources[0].level;
        assert!(before > DEAD && before < 0.9, "{before}");
        assert!(local.add(one_way(Vec3::new(30.0, 0.0, 0.0), Vec3::X, 800.0).owned(7)));
        assert_eq!(local.len(), 1, "the same place in the list");
        assert_eq!((local.sources[0].level, local.sources[0].age, local.sources[0].place.x), (before, 0.0, 30.0));
        // Another kind of the same owner, and no owner, are sources of their own.
        assert!(local.add(Source::radial(Vec3::ZERO, 800.0, 100.0, EASE).owned(7)));
        assert!(local.add(one_way(Vec3::ZERO, Vec3::X, 800.0)));
        assert!(local.add(one_way(Vec3::ZERO, Vec3::X, 800.0)));
        assert_eq!(local.len(), 4);
        // Carried by the wind, and dropped once the camera is far from it.
        let at = local.sources[0].place;
        local.frame(true, 0.1, Some(Vec3::ZERO), Vec3::new(100.0, 0.0, -50.0));
        assert!((local.sources[0].place - at - Vec3::new(10.0, 0.0, -5.0)).length() < 1e-3);
        local.frame(true, 0.0, Some(Vec3::new(0.0, CULL_FAR * 2.0, 0.0)), Vec3::ZERO);
        assert!(local.is_empty());
    }

    #[test]
    fn kind_and_strength_pack_into_one_number_and_back() {
        for kind in [Kind::Directional, Kind::Radial, Kind::Swirl] {
            for k in 0..=100 {
                let strength = k as f32 / 100.0 * PACK_MOST;
                let (back, s) = unpack(pack(kind, strength));
                assert_eq!(back, kind, "{strength}");
                assert!((s - strength).abs() < 1e-6, "{kind:?} {strength}: {s}");
            }
            // Out of range and not a number stay the kind.
            assert_eq!(unpack(pack(kind, 7.0)), (kind, unpack(pack(kind, PACK_MOST)).1));
            assert_eq!(unpack(pack(kind, -1.0)).0, kind);
            assert_eq!(unpack(pack(kind, f32::NAN)), (kind, 0.0));
        }
    }

    #[test]
    fn one_way_pushes_along_outwards_pushes_out_and_round_goes_round() {
        let middle = Vec3::new(1000.0, 50.0, -2000.0);
        // One way: along its way everywhere inside, strongest in the middle, nothing at its reach.
        let way = Vec3::new(0.6, 0.0, -0.8);
        let local = full(&[one_way(middle, way, 800.0)]);
        let at_middle = local.air_at(middle);
        assert!((at_middle - way * 800.0).length() < 0.5, "{at_middle}");
        let off = local.air_at(middle + Vec3::new(0.0, 100.0, 0.0));
        assert!(off.normalize().dot(way) > 0.9999 && off.length() < 800.0 && off.length() > 100.0, "{off}");
        assert_eq!(local.air_at(middle + Vec3::new(200.0, 0.0, 0.0)), Vec3::ZERO);
        assert_eq!(local.air_at(middle + Vec3::new(0.0, 0.0, 5000.0)), Vec3::ZERO);
        // Outwards: away from the middle, nothing at the very middle, its whole speed at its
        // strongest ring and never more.
        let local = full(&[Source::radial(middle, 1200.0, 500.0, EASE)]);
        assert_eq!(local.air_at(middle), Vec3::ZERO);
        let mut strongest = 0.0f32;
        for k in 1..200 {
            let d = Vec3::new(0.3, 0.5, -0.81).normalize() * (k as f32 * 2.5);
            let a = local.air_at(middle + d);
            assert!(a.length() < 1e-3 || a.normalize().dot(d.normalize()) > 0.9999, "{d}: {a}");
            strongest = strongest.max(a.length());
        }
        assert!((strongest - 1200.0).abs() < 12.0, "{strongest}");
        assert_eq!(local.air_at(middle + Vec3::new(0.0, 500.0, 0.0)), Vec3::ZERO);
        assert_eq!(local.air_at(middle + Vec3::new(400.0, 400.0, 0.0)), Vec3::ZERO, "inside the box, outside the sphere");
        // Round: across both the axis and the way out, counter-clockwise seen from above.
        let local = full(&[Source::swirl(middle, Vec3::Y, 1000.0, 400.0, EASE).unwrap()]);
        let d = Vec3::new(150.0, 30.0, 0.0);
        let a = local.air_at(middle + d);
        assert!(a.length() > 100.0 && a.dot(Vec3::Y).abs() < 1e-2 && a.dot(Vec3::new(1.0, 0.0, 0.0)).abs() < 1e-2, "{a}");
        assert!(a.z < 0.0, "y cross x is -z: {a}");
        assert_eq!(local.air_at(middle + Vec3::new(0.0, 300.0, 0.0)), Vec3::ZERO, "nothing on the axis");
        // Several add up, and what moves a vertex is bounded however many and however hard.
        let many: Vec<Source> = (0..NVF_LOCAL_WIND_SOURCES).map(|_| one_way(middle, way, 5000.0)).collect();
        let local = full(&many);
        assert!((local.air_at(middle).length() - 5000.0 * NVF_LOCAL_WIND_SOURCES as f32).abs() < 10.0);
        let moved = offset(local.table(), middle);
        assert!(moved.length() < MOST && moved.length() > 0.9 * MOST && moved.normalize().dot(way) > 0.9999, "{moved}");
        assert_eq!(offset(&NvfLocalWind::default(), middle), Vec3::ZERO);
    }

    #[test]
    fn a_pushed_vertex_bends_and_never_stretches() {
        let lever = 50.0;
        // Nothing pushed: exactly as it was, wherever it was.
        for before in [Vec3::ZERO, Vec3::new(20.0, -4.2, 10.0), Vec3::new(60.0, -30.0, 0.0)] {
            assert_eq!(bend(before, Vec2::ZERO, lever), before);
        }
        // From upright: it leans the way it is pushed and sinks, its length kept.
        let b = bend(Vec3::ZERO, Vec2::new(30.0, 0.0), lever);
        assert!((b.x - 30.0).abs() < 1e-4 && b.z == 0.0 && b.y < 0.0);
        assert!(((Vec3::new(0.0, lever, 0.0) + b).length() - lever).abs() < 1e-3);
        // However hard: no further than the bound, never under the ground.
        let b = bend(Vec3::ZERO, Vec2::new(-3000.0, 4000.0), lever);
        assert!((b.xz().length() - BEND * lever).abs() < 1e-3 && lever + b.y > 0.0, "{b}");
        // On top of a lean: more of it along the lean, less against, and a foot stands.
        let leant = Vec3::new(20.0, -(lever - (lever * lever - 400.0f32).sqrt()), 0.0);
        let (more, less) = (bend(leant, Vec2::new(10.0, 0.0), lever), bend(leant, Vec2::new(-10.0, 0.0), lever));
        assert!(more.y < leant.y && less.y > leant.y, "{more} {less}");
        assert!(((Vec3::new(0.0, lever, 0.0) + more).length() - lever).abs() < 1e-3);
        assert_eq!(bend(Vec3::ZERO, Vec2::new(30.0, 5.0), 0.0), Vec3::ZERO);
    }

    #[test]
    fn nothing_alive_publishes_zeros_once_and_then_nothing() {
        let mut local = LocalWind::default();
        // Idle from the start: nothing to say, on or off.
        assert_eq!(local.frame(true, 0.016, None, Vec3::ZERO), None);
        assert_eq!(local.frame(false, 0.016, None, Vec3::ZERO), None);
        assert_eq!(*local.table(), NvfLocalWind::default());
        assert!(!local.alive());
        // A source: a table that is not zeros, a new one each frame.
        assert!(local.add(one_way(Vec3::ZERO, Vec3::X, 800.0)));
        let first = local.frame(true, 0.016, None, Vec3::ZERO).unwrap();
        assert_eq!(first.info.x, 1.0);
        assert!(first.info.y > 0.0 && first.sources[0].w == 200.0 && first.sources[1].x > 0.0);
        assert!(local.alive() && local.air_at(Vec3::ZERO).x > 0.0);
        assert_ne!(local.frame(true, 0.016, None, Vec3::ZERO).unwrap(), first);
        // The row goes off: zeros once, then nothing; the sampler has nothing.
        assert_eq!(local.frame(false, 0.016, None, Vec3::ZERO), Some(NvfLocalWind::default()));
        assert_eq!(local.frame(false, 0.016, None, Vec3::ZERO), None);
        assert!(local.is_empty() && !local.alive());
        assert_eq!(local.air_at(Vec3::ZERO), Vec3::ZERO);
        // The same when the last source dies away by itself.
        assert!(local.add(one_way(Vec3::ZERO, Vec3::X, 800.0)));
        let mut zeros = 0;
        let mut nothing_after = true;
        for _ in 0..600 {
            match local.frame(true, 0.016, None, Vec3::ZERO) {
                Some(t) if t == NvfLocalWind::default() => zeros += 1,
                Some(_) => nothing_after &= zeros == 0,
                None => {}
            }
        }
        assert_eq!(zeros, 1);
        assert!(nothing_after && local.frame(true, 0.016, None, Vec3::ZERO).is_none());
    }

    #[test]
    fn game_and_bevy_axes() {
        // Game (x, y, z) is Bevy (x, z, -y): north (game +y) is Bevy -z, up (game +z) is Bevy +y.
        assert_eq!(to_bevy(Vec3::new(1.0, 2.0, 3.0)), Vec3::new(1.0, 3.0, -2.0));
        assert_eq!(to_bevy(Vec3::Y), Vec3::NEG_Z);
        assert_eq!(to_bevy(Vec3::Z), Vec3::Y);
        for g in [Vec3::new(1.0, 2.0, 3.0), Vec3::new(-70.5, 0.0, 12.0)] {
            assert_eq!(to_game(to_bevy(g)), g);
            assert_eq!(to_bevy(g), nvf_play::space::to_bevy(g.to_array()));
        }
        // A source blowing north in the game, sampled by a particle in game space, blows north.
        let place = Vec3::new(400.0, -900.0, 60.0);
        let local = full(&[one_way(to_bevy(place), to_bevy(Vec3::Y), 800.0)]);
        let air = local.air_at_game(place);
        assert!((air - Vec3::new(0.0, 800.0, 0.0)).length() < 0.5, "{air}");
        assert_eq!(local.air_at_game(place + Vec3::new(0.0, 0.0, 250.0)), Vec3::ZERO);
    }

    #[test]
    fn what_happens_becomes_sources() {
        // A shot: before the muzzle, along the shot; its far side reaches past a shrub's width.
        let shot = shot_source(Vec3::new(0.0, 100.0, 0.0), Vec3::new(0.0, 0.0, -2.0), 9).unwrap();
        assert_eq!((shot.kind, shot.way, shot.owner), (Kind::Directional, Vec3::NEG_Z, 9));
        assert!(shot.place.z < 0.0 && shot.place.z.abs() < shot.reach, "the muzzle is inside it");
        assert!(shot_source(Vec3::ZERO, Vec3::ZERO, 9).is_none());
        // A blast: outwards, wider and harder the larger the EXPL, within bounds, some without one.
        let (small, large, huge, plain) = (blast_source(Vec3::ZERO, 100.0), blast_source(Vec3::ZERO, 600.0), blast_source(Vec3::ZERO, 1.0e6), blast_source(Vec3::ZERO, 0.0));
        assert_eq!(small.kind, Kind::Radial);
        assert!(small.reach < large.reach && small.speed < large.speed);
        assert_eq!((huge.reach, huge.speed), (BLAST_REACH_BOUNDS[1], BLAST_SPEED_BOUNDS[1]));
        assert!(huge.speed < SPEED * PACK_MOST, "its strength packs whole");
        assert!((plain.reach - BLAST_PLAIN).abs() < 1e-3);
        // A wake: none for a standing actor's jitter or a person's walk, a weak one behind a
        // running person, one behind a large creature at a walk, none for a move by the game.
        let feet = Vec3::new(100.0, 200.0, 0.0);
        assert!(wake_source(feet, Vec3::new(3.0, -2.0, 0.0), 24.0, 128.0, 1).is_none());
        assert!(wake_source(feet, Vec3::new(110.0, 0.0, 0.0), 24.0, 128.0, 1).is_none());
        let run = wake_source(feet, Vec3::new(0.0, 400.0, 0.0), 24.0, 128.0, 1).unwrap();
        assert!((run.way - Vec3::NEG_Z).length() < 1e-6, "game +y is Bevy -z: {}", run.way);
        assert!(run.speed <= WAKE_MOST && run.speed < SHOT_SPEED);
        assert!(to_game(run.place).y < feet.y && to_game(run.place).z > 0.0, "behind it, at its middle's height");
        assert!(wake_source(feet, Vec3::new(120.0, 0.0, 0.0), 60.0, 220.0, 2).is_some());
        assert!(wake_source(feet, Vec3::new(50_000.0, 0.0, 0.0), 60.0, 220.0, 2).is_none());
        assert!(wake_source(feet, Vec3::new(f32::NAN, 0.0, 0.0), 60.0, 220.0, 2).is_none());
        const { assert!(WAKE_EASE[1] > WAKE_SECS, "held from one look to the next") };
    }

    #[test]
    fn particles_are_pushed_along_and_never_slowed() {
        use crate::particles::{stir, STIR_TAU};
        let air = Vec3::new(600.0, 0.0, 0.0);
        // Nothing where there is no air, no time or a bad number.
        let v = Vec3::new(10.0, -40.0, 300.0);
        assert_eq!(stir(v, Vec3::ZERO, 0.016), v);
        assert_eq!(stir(v, air, 0.0), v);
        assert_eq!(stir(v, Vec3::splat(f32::NAN), 0.016), v);
        // Hanging smoke picks the air up; what is across its way (the launch, the fall) stays.
        let s = stir(v, air, 0.016);
        assert!(s.x > v.x && s.x < 600.0 && (s.y, s.z) == (v.y, v.z), "{s}");
        // The same after half a second in one step or in many.
        let many = |fps: f32| (0..(0.5 * fps).round() as usize).fold(v, |v, _| stir(v, air, 1.0 / fps));
        let (slow, fast, one) = (many(30.0), many(240.0), stir(v, air, 0.5));
        assert!((slow - fast).length() < 3.0 && (fast - one).length() < 3.0, "{slow} {fast} {one}");
        let want = 600.0 - (600.0 - 10.0) * (-0.5 / STIR_TAU).exp();
        assert!((one.x - want).abs() < 1e-2);
        // Never past the air's speed, and one already faster flies as it did.
        assert!(stir(v, air, 100.0).x <= 600.0 + 1e-3);
        let spark = Vec3::new(2700.0, 5.0, -20.0);
        assert_eq!(stir(spark, air, 0.016), spark);
        // Against the air it is turned, not stopped dead: a frame takes a share of what it lacks.
        let against = stir(Vec3::new(-300.0, 0.0, 0.0), air, 0.016);
        assert!(against.x > -300.0 && against.x < -200.0, "{against}");
    }

    /// The constants are the shader's, word for word.
    #[test]
    fn the_constants_are_the_shaders() {
        let wesl = include_str!("wind_field.wesl");
        for (name, v) in [("SPEED", SPEED), ("LEAN_SECS", LEAN_SECS), ("MOST", MOST), ("RING", RING), ("BEND", BEND)] {
            assert!(wesl.contains(&format!("const NVF_LOCAL_WIND_{name}: f32 = {v:?};")), "{name}");
        }
        assert!(wesl.contains(&format!("const NVF_LOCAL_WIND_SOURCES: u32 = {NVF_LOCAL_WIND_SOURCES}u;")));
        assert!(wesl.contains(&format!("sources: array<vec4<f32>, {}>", 2 * NVF_LOCAL_WIND_SOURCES)));
        // The ring's factor is what it says: x (1 - x^2)^2 at x = 1 / sqrt 5, inverted.
        let x = 0.2f32.sqrt();
        assert!((RING * x * (1.0 - x * x) * (1.0 - x * x) - 1.0).abs() < 1e-4);
        // Every plant's stage takes the offset behind the one uniform test.
        for (name, shader) in [("grass", include_str!("grass.wesl")), ("tree", include_str!("tree.wesl")), ("plant_wind", include_str!("plant_wind.wesl"))] {
            assert!(shader.contains("if globals.nvf_local_wind_info.x > 0.0"), "{name}");
            assert!(shader.contains("nvf_local_wind_offset(globals.nvf_local_wind_info, globals.nvf_local_wind, ") && shader.contains("nvf_local_wind_bend("), "{name}");
        }
    }

    /// wind_field.wesl's local wind run on this machine's GPU against the functions above, with
    /// one source of each kind. Passes with a note where there is no adapter (CI).
    #[test]
    fn the_gpu_has_the_same_air() {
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
        let mut local = LocalWind::default();
        assert!(local.add(one_way(Vec3::new(100.0, 40.0, -200.0), Vec3::new(0.6, 0.0, -0.8), 900.0)));
        assert!(local.add(Source::radial(Vec3::new(-300.0, 0.0, 150.0), 1400.0, 700.0, EASE)));
        assert!(local.add(Source::swirl(Vec3::new(250.0, 20.0, 300.0), Vec3::new(0.0, 1.0, 0.2), 1000.0, 450.0, EASE).unwrap()));
        let table = run(&mut local, 0.15, 60.0).unwrap();
        assert_eq!(table.info.x, 3.0);
        let vector = |v: &Vec4| format!("vec4<f32>({:?}, {:?}, {:?}, {:?})", v.x, v.y, v.z, v.w);
        let vectors: Vec<String> = table.sources.iter().map(vector).collect();
        // Places about the sources, inside and outside each; w a lever for the bend.
        let places: Vec<[f32; 4]> = (0..256)
            .map(|k| {
                let k = k as f32;
                [(k * 37.0) % 1400.0 - 800.0, (k * 13.0) % 160.0 - 40.0, (k * 53.0) % 1300.0 - 600.0, 10.0 + k % 90.0]
            })
            .collect();
        let source = format!(
            "{}\nconst INFO: vec4<f32> = {};\nconst TABLE: array<vec4<f32>, 16> = array<vec4<f32>, 16>({});\n@group(0) @binding(0) var<storage, read> places: array<vec4<f32>>;\n@group(0) @binding(1) var<storage, read_write> moved: array<vec4<f32>>;\n@compute @workgroup_size(1) fn main(@builtin(global_invocation_id) id: vec3<u32>) {{\n    let p = places[id.x];\n    let push = nvf_local_wind_offset(INFO, TABLE, p.xyz);\n    moved[2u * id.x] = vec4<f32>(nvf_local_wind_air(INFO, TABLE, p.xyz), 0.0);\n    moved[2u * id.x + 1u] = vec4<f32>(nvf_local_wind_bend(vec3<f32>(3.0, -0.5, -2.0), push.xz * 0.8, p.w), 0.0);\n}}\n",
            include_str!("wind_field.wesl"),
            vector(&table.info),
            vectors.join(", ")
        );
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(source.into()) });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: None, layout: None, module: &module, entry_point: Some("main"), compilation_options: Default::default(), cache: None });
        let bytes: Vec<u8> = places.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
        let input = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: &bytes, usage: wgpu::BufferUsages::STORAGE });
        let size = (places.len() * 32) as u64;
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
        let mut inside = 0;
        for (p, g) in places.iter().zip(data.as_chunks::<32>().0) {
            let at = |k: usize| f32::from_le_bytes([g[k], g[k + 1], g[k + 2], g[k + 3]]);
            let place = Vec3::new(p[0], p[1], p[2]);
            let (gpu_air, gpu_bent) = (Vec3::new(at(0), at(4), at(8)), Vec3::new(at(16), at(20), at(24)));
            let cpu_air = air(&table, place);
            assert_eq!(cpu_air, local.air_at(place), "the box leaves nothing out");
            assert!((gpu_air - cpu_air).length() < 0.5 + 1e-3 * cpu_air.length(), "{p:?}: the GPU has {gpu_air}, the CPU {cpu_air}");
            let cpu_bent = bend(Vec3::new(3.0, -0.5, -2.0), offset(&table, place).xz() * 0.8, p[3]);
            assert!((gpu_bent - cpu_bent).length() < 0.05, "{p:?}: the GPU bends to {gpu_bent}, the CPU to {cpu_bent}");
            inside += usize::from(cpu_air != Vec3::ZERO);
        }
        assert!(inside > 60 && inside < places.len(), "places inside and outside the sources: {inside}");
    }
}
