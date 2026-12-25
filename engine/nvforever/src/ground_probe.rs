//! Ground probes: a small, fixed set of places on the ground about the camera that know what the
//! ground there is, so effects can be placed by the world itself and not by hand
//! (docs/design/weather-wind.md; the Advanced weather row `ground-effects`,
//! `weather_options::Choice::GroundEffects`).
//!
//! [design] All of this is NVForever's own: the lattice, the budget, what a probe stores and
//! every number. The wish it answers names Alan Wake 2 as its inspiration, but no first-hand
//! description of how that game does it was available to us, only second-hand remarks that its
//! ground and sky emitters are placed by scripts and regions and steered by wind. Nothing here
//! is taken from, or claimed to match, that game or any other engine. It is no fact about the
//! original game either, never a parity item.
//!
//! - **The lattice** ([`ProbeField`]): [`RINGS`] nested rings of [`SIDE`] x [`SIDE`] probes, each
//!   ring a lattice fixed in the world (game x, y) with its own spacing ([`SPACING`]: 192 units
//!   near, 768 far, so 1,536 and 6,144 units across), a probe at the middle of each lattice
//!   cell. A ring is kept about the camera as the cover grid keeps its squares: a probe's slot is
//!   its lattice index modulo [`SIDE`], so moving on gives up the row left behind and takes the
//!   new one, and every other probe stays where it is. The ring is moved only when the camera is
//!   more than [`RECENTRE`] of a spacing from its centre, so standing on a lattice line trades
//!   nothing back and forth. A probe's place and its [`Probe::seed`] follow from its ring and
//!   lattice index alone; which window of the lattice is held depends, by at most one cell, on
//!   the way the camera came.
//! - **What a probe knows** ([`Reading`]): the ground's height (the landscape's, or a low built
//!   floor's over it); what it is made of ([`GroundKind`]: the landscape texture showing most
//!   there, as footsteps find it, anim_sounds.rs `terrain_material`, by its Havok material's
//!   name; our reading of the names); water over or beside it and how near a water's edge it is;
//!   how open it is to the sky (rain_cover.rs, straight down); how wet (rain_ground.rs's map,
//!   else the weather-wide stores); its slope; and how far it lies under its surroundings (a
//!   hollow). All from data already on the CPU: the landscape's heights
//!   (`PhysState::terrain_z`), the physics world's water, the cover grid. **A probe casts no
//!   ray**: the only rays are the cover grid's own, which this module asks to be kept going in
//!   dry weather on a small budget ([`RainCover::want_for_probes`]).
//! - **The budget** ([`ProbeField::refresh`]): probes are read again round-robin at
//!   [`SWEEP_RATE`] a second (every probe about every two seconds, whatever the frame rate), at
//!   most [`FRAME_MOST`] a frame; probes never read (after a travel, a new row at the ring's
//!   edge) come first, at most [`BURST`] more a frame, so a new place is known in about eight
//!   frames. A probe whose cell is not loaded is tried again every [`RETRY_SECS`]. Nothing is
//!   read while the physics step is still running (`DeferredWorld::pending`), indoors, or with
//!   the row off.
//! - **Cost** [counted, not measured]: a read is 9 landscape height lookups, up to 5 water
//!   lookups, one landscape texture lookup (cached per cell by anim_sounds.rs; a cell's first
//!   lookup reads its LAND record, at most one new cell a frame), one cover lookup and, on wet
//!   ground only, one read of the ground's map. Steady: about one read a frame at 60 frames.
//!   Memory: [`PROBES`] probes in one boxed array (about 10 KB), made when the row is first on
//!   and outdoors, dropped when the row goes off; nothing is allocated per frame.
//! - **Off** (the row off, or Advanced weather off): no read, no memory held, and the cover grid
//!   is not asked for anything: exactly as before this module.
//!
//! The facade is [`GroundProbes`]: [`GroundProbes::nearest`], [`GroundProbes::iter_near`],
//! [`GroundProbes::sample`], in Bevy world x and z. ground_fx.rs is its first reader.
//!
//! Test aid: `NVF_GROUND_PROBES=log` (a line every few seconds: `ground probes: ...`).

// The facade's queries have ground_fx.rs as their only reader so far; what it does not call yet
// (`nearest`, `sample`, `iter_near`) is for the emitters that follow.
#![cfg_attr(not(test), allow(dead_code))]

use crate::anim_sounds::AnimSounds;
use crate::rain_cover::{RainCover, Surface};
use crate::rain_ground::RainGround;
use crate::rain_wet::RainWetness;
use crate::weather_options::{self, Choice};
use bevy::prelude::*;
use fnv_world::sky::smoothstep;
use nvf_play::phys::cells::Space;
use nvf_play::phys::PhysState;
use nvf_play::{Location, PlayWorld};

/// Probes along each side of a ring, and in one ring.
pub const SIDE: i32 = 8;
pub const RING_PROBES: usize = (SIDE * SIDE) as usize;
/// The rings, nearest first, and all their probes.
pub const RINGS: usize = 2;
pub const PROBES: usize = RINGS * RING_PROBES;
/// Each ring's lattice spacing, game units [design: about three metres near, eleven far; the
/// near ring lies inside the cover grid's 3,072 units, the far ring reaches past it, where a
/// probe's shelter is not known and counts as open].
pub const SPACING: [f32; RINGS] = [192.0, 768.0];
/// How far from a probe its four neighbouring heights are taken for its slope, per ring, and
/// how many times farther the four for its hollow [design].
pub const ARM: [f32; RINGS] = [96.0, 256.0];
pub const WIDE: f32 = 3.0;
/// A ring is moved when the camera is more than this share of a spacing from its centre
/// [design: half would trade a row back and forth on a lattice line].
pub const RECENTRE: f32 = 0.75;
/// Probes read again a second, and at most a frame [design: every probe about every 2 s].
pub const SWEEP_RATE: f32 = 64.0;
pub const FRAME_MOST: usize = 4;
/// Probes never read that are read a frame at most, beside the sweep's [design: a new place
/// whole in 8 frames].
pub const BURST: usize = 16;
/// Seconds before a probe that could not be read is tried again [design].
pub const RETRY_SECS: f64 = 0.25;
/// A longer frame counts as this many seconds for the sweep [design].
pub const LONGEST_STEP: f32 = 0.25;
/// How far over the ground a probe asks for its shelter, units.
pub const LIFT: f32 = 4.0;
/// A solid top this far over the landscape (more than the first, up to the second) is a built
/// floor the probe stands on (paving, a porch, a slab of rock); higher is a roof over it
/// [design: the cover grid's own margin, and its edge step].
pub const BUILT_FROM: f32 = crate::rain_cover::MARGIN;
pub const BUILT_TO: f32 = crate::rain_cover::EDGE_STEP;
/// Ground this far over a water's surface is no longer at its edge, units [design].
pub const MARGIN_RISE: f32 = 96.0;
/// Seconds between the test aid's log lines.
const LOG_SECS: f64 = 5.0;

/// What the ground at a probe is made of [design: six kinds are all the effects ask].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GroundKind {
    Sand,
    /// Soil; also the landscape's default texture, as footsteps take it.
    #[default]
    Dirt,
    /// Grass and other growth.
    Grass,
    Rock,
    /// Broken paving.
    Road,
    /// Anything else: metal, wood, glass, a kind not told.
    Other,
}

impl GroundKind {
    pub const ALL: [GroundKind; 6] = [GroundKind::Sand, GroundKind::Dirt, GroundKind::Grass, GroundKind::Rock, GroundKind::Road, GroundKind::Other];

    /// The kind of a landscape texture's Havok material (anim_sounds.rs `terrain_material`;
    /// `None`: the default texture) [documented: the material names, nif.xml
    /// `Fallout3HavokMaterial` (nvf_play::world_sounds); which kind each is is our reading of
    /// the names].
    pub fn of_landscape(material: Option<u32>) -> GroundKind {
        let Some(code) = material else { return GroundKind::Dirt };
        match nvf_play::world_sounds::havok_name(code) {
            "SAND" => GroundKind::Sand,
            "DIRT" => GroundKind::Dirt,
            "GRASS" | "ORGANIC" => GroundKind::Grass,
            "STONE" | "HEAVY_STONE" => GroundKind::Rock,
            "BROKEN_CONCRETE" => GroundKind::Road,
            _ => GroundKind::Other,
        }
    }

    /// The kind of a built floor by the cover grid's class of it [design].
    pub fn of_surface(surface: Surface) -> GroundKind {
        match surface {
            Surface::Absorbent => GroundKind::Dirt,
            Surface::Hard => GroundKind::Rock,
            Surface::Metal | Surface::Unknown => GroundKind::Other,
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// What a probe knows of its place (module notes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    /// The ground's height (game z, Bevy y).
    pub ground: f32,
    pub kind: GroundKind,
    /// The surface (game z, Bevy y) of the water over the probe or at whose edge it stands;
    /// `None` away from water.
    pub water: Option<f32>,
    /// How near a water's edge, 0..1: 1 in the water or level with it, 0 from [`MARGIN_RISE`]
    /// over it (or with none about).
    pub margin: f32,
    /// How open to the sky, 0..1: 0 under a roof (rain_cover.rs, straight down); 1 where the
    /// cover knows nothing.
    pub open: f32,
    /// How far `open` is known, 0..1.
    pub open_known: f32,
    /// The ground's moisture, 0..1 (the larger of film and standing water, dust_wet.rs).
    pub wet: f32,
    /// Rise over run of the landscape.
    pub slope: f32,
    /// How far the ground lies under the mean of its surroundings, units; negative on a rise.
    pub hollow: f32,
}

impl Reading {
    /// Flat, dry, open soil at height 0.
    pub const NONE: Reading = Reading { ground: 0.0, kind: GroundKind::Dirt, water: None, margin: 0.0, open: 1.0, open_known: 0.0, wet: 0.0, slope: 0.0, hollow: 0.0 };

    /// How deep the water over the probe is, units; 0 on land.
    pub fn depth(&self) -> f32 {
        self.water.map_or(0.0, |w| (w - self.ground).max(0.0))
    }
}

/// Which probe: its ring and its place on the ring's lattice. The same wherever the camera is.
pub type ProbeId = (u8, i32, i32);

/// One probe (module notes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Probe {
    /// Whether the slot holds a probe at all.
    live: bool,
    ring: u8,
    at: (i32, i32),
    /// A random number of its own, from its ring and lattice place alone ([`seed_of`]).
    pub seed: u32,
    /// Whether [`Probe::read`] is a reading of its place (else the place is not loaded, or it
    /// was not read yet).
    pub known: bool,
    /// The field's clock when it was last read, and last tried.
    sampled: f64,
    tried: f64,
    pub read: Reading,
}

impl Probe {
    const EMPTY: Probe = Probe { live: false, ring: 0, at: (0, 0), seed: 0, known: false, sampled: f64::NEG_INFINITY, tried: f64::NEG_INFINITY, read: Reading::NONE };

    fn fresh(ring: usize, at: (i32, i32)) -> Probe {
        Probe { live: true, ring: ring as u8, at, seed: seed_of(ring, at), ..Probe::EMPTY }
    }

    pub fn id(&self) -> ProbeId {
        (self.ring, self.at.0, self.at.1)
    }

    pub fn ring(&self) -> usize {
        usize::from(self.ring)
    }

    /// The spacing of its ring: the side of the square of ground it stands for.
    pub fn spacing(&self) -> f32 {
        SPACING[self.ring()]
    }

    /// Its place, game x and y.
    pub fn game_xy(&self) -> Vec2 {
        place_of(self.ring(), self.at)
    }

    /// Its place, Bevy world x and z.
    pub fn world_xz(&self) -> Vec2 {
        let g = self.game_xy();
        Vec2::new(g.x, -g.y)
    }

    /// Its place on the ground, Bevy world.
    pub fn world(&self) -> Vec3 {
        let g = self.game_xy();
        Vec3::new(g.x, self.read.ground, -g.y)
    }
}

/// A probe's own random number: an integer hash of its ring and lattice place.
pub fn seed_of(ring: usize, at: (i32, i32)) -> u32 {
    // One coordinate mixed in after the other: a sum or an xor of the three first would give
    // neighbouring cells the same number too often.
    let mut h = (ring as u32).wrapping_mul(0x9E37_79B1).wrapping_add(0x7F4A_7C15);
    for v in [at.0 as u32, at.1 as u32] {
        h = (h ^ v).wrapping_mul(0x85EB_CA6B);
        h ^= h >> 13;
        h = h.wrapping_mul(0xC2B2_AE35);
        h ^= h >> 16;
    }
    h
}

/// The middle of lattice cell `at` of `ring`, game x and y.
pub fn place_of(ring: usize, at: (i32, i32)) -> Vec2 {
    let s = SPACING[ring];
    Vec2::new((at.0 as f32 + 0.5) * s, (at.1 as f32 + 0.5) * s)
}

/// The lattice cell of spacing `s` holding game (x, y); `None` for a place not finite or out of
/// range.
fn cell_at(g: Vec2, s: f32) -> Option<(i32, i32)> {
    let (a, b) = ((g.x / s).floor(), (g.y / s).floor());
    let range = -1.0e9..1.0e9;
    (range.contains(&a) && range.contains(&b)).then_some((a as i32, b as i32))
}

fn slot_of(at: (i32, i32)) -> usize {
    (at.1.rem_euclid(SIDE) * SIDE + at.0.rem_euclid(SIDE)) as usize
}

/// A ring's centre line along one axis for a camera at `eye` (game units): the one `held` while
/// the camera is within [`RECENTRE`] of a spacing of it, else the lattice line nearest the
/// camera. `None` for a place not finite or out of range.
pub fn centre_for(eye: f32, spacing: f32, held: Option<i32>) -> Option<i32> {
    let u = eye / spacing;
    if !u.is_finite() || u.abs() > 1.0e9 {
        return None;
    }
    match held {
        Some(c) if (u - c as f32).abs() <= RECENTRE => Some(c),
        _ => Some((u + 0.5).floor() as i32),
    }
}

/// A probe's slope (rise over run) and hollow (units under its surroundings) from its own
/// height, the four heights [`ARM`] away (east, west, north, south) and the mean of the four
/// [`WIDE`] times farther.
pub fn slope_hollow(z: f32, [e, w, n, s]: [f32; 4], wide_mean: f32, arm: f32) -> (f32, f32) {
    let run = (2.0 * arm).max(1.0);
    let slope = Vec2::new((e - w) / run, (n - s) / run).length();
    let near_mean = 0.25 * (e + w + n + s);
    let hollow = 0.5 * (near_mean + wide_mean) - z;
    (if slope.is_finite() { slope } else { 0.0 }, if hollow.is_finite() { hollow } else { 0.0 })
}

/// How near a water's edge ground at height `ground` is, for a water surface at `surface`
/// (module notes: [`Reading::margin`]).
pub fn margin_of(ground: f32, surface: f32) -> f32 {
    1.0 - smoothstep(0.0, MARGIN_RISE, ground - surface)
}

/// The rings of probes and their round-robin (module notes).
#[derive(Clone, Debug)]
pub struct ProbeField {
    /// Ring by ring, each in slot order.
    probes: [Probe; PROBES],
    /// Each ring's centre: the lattice lines its window is symmetric about.
    centres: [Option<(i32, i32)>; RINGS],
    /// The sweep's next slot.
    cursor: usize,
    /// Probes held and not known.
    fresh: usize,
    /// Seconds of frames taken, and the sweep's reads owed.
    clock: f64,
    credit: f32,
    /// The world the probes belong to: the worldspace and the travel's number.
    key: Option<(u32, u64)>,
    /// Reads tried so far (the log).
    pub visits: u64,
    logged: f64,
}

impl Default for ProbeField {
    fn default() -> Self {
        ProbeField { probes: [Probe::EMPTY; PROBES], centres: [None; RINGS], cursor: 0, fresh: 0, clock: 0.0, credit: 0.0, key: None, visits: 0, logged: 0.0 }
    }
}

impl ProbeField {
    /// Every probe gone (a world change, indoors): the next [`Self::follow`] takes them all anew.
    pub fn forget(&mut self) {
        if self.centres.iter().any(Option::is_some) {
            self.probes = [Probe::EMPTY; PROBES];
            self.centres = [None; RINGS];
            self.fresh = 0;
            self.cursor = 0;
        }
    }

    /// Take this frame's world (worldspace, travel's number): another one forgets the probes.
    pub fn observe(&mut self, key: (u32, u64)) {
        if self.key != Some(key) {
            self.forget();
            self.key = Some(key);
        }
    }

    /// Keep the rings about `eye` (game x, y): probes that left a ring give their slots to the
    /// ones that came in, not known; every other probe stays as it is.
    pub fn follow(&mut self, eye: Vec2) {
        let mut moved = false;
        for (ring, s) in SPACING.into_iter().enumerate() {
            let held = self.centres[ring];
            let (Some(cx), Some(cy)) = (centre_for(eye.x, s, held.map(|c| c.0)), centre_for(eye.y, s, held.map(|c| c.1))) else { continue };
            if held == Some((cx, cy)) {
                continue;
            }
            self.centres[ring] = Some((cx, cy));
            moved = true;
            let half = SIDE / 2;
            for dy in -half..half {
                for dx in -half..half {
                    let at = (cx + dx, cy + dy);
                    let p = &mut self.probes[ring * RING_PROBES + slot_of(at)];
                    if !p.live || p.at != at {
                        *p = Probe::fresh(ring, at);
                    }
                }
            }
        }
        if moved {
            self.fresh = self.probes.iter().filter(|p| p.live && !p.known).count();
        }
    }

    /// One frame of `dt` seconds: the probes never read first (at most [`BURST`], each tried
    /// again only after [`RETRY_SECS`]), then the sweep's (at [`SWEEP_RATE`] a second, at most
    /// [`FRAME_MOST`]). `read` is a probe's ring and place (game x, y) to its reading, `None`
    /// where the place cannot be read now. The reads tried: never more than [`BURST`] +
    /// [`FRAME_MOST`].
    pub fn refresh(&mut self, dt: f32, mut read: impl FnMut(usize, Vec2) -> Option<Reading>) -> usize {
        let dt = if dt.is_finite() { dt.clamp(0.0, LONGEST_STEP) } else { 0.0 };
        self.clock += f64::from(dt);
        self.credit = (self.credit + dt * SWEEP_RATE).min(FRAME_MOST as f32);
        let steady = self.credit.floor() as usize;
        self.credit -= steady as f32;
        let mut visits = 0;
        if self.fresh > 0 {
            for k in 0..PROBES {
                if visits >= BURST || self.fresh == 0 {
                    break;
                }
                let i = (self.cursor + k) % PROBES;
                let p = &self.probes[i];
                if p.live && !p.known && self.clock - p.tried >= RETRY_SECS {
                    self.visit(i, &mut read);
                    visits += 1;
                }
            }
        }
        for _ in 0..steady {
            let i = self.cursor;
            self.cursor = (i + 1) % PROBES;
            // Not one this frame has read already.
            if self.probes[i].live && self.probes[i].tried < self.clock {
                self.visit(i, &mut read);
                visits += 1;
            }
        }
        visits
    }

    fn visit(&mut self, i: usize, read: &mut impl FnMut(usize, Vec2) -> Option<Reading>) {
        let p = self.probes[i];
        let found = read(p.ring(), p.game_xy());
        self.visits += 1;
        let q = &mut self.probes[i];
        q.tried = self.clock;
        match found {
            Some(r) => {
                if !p.known {
                    self.fresh = self.fresh.saturating_sub(1);
                }
                q.known = true;
                q.sampled = self.clock;
                q.read = r;
            }
            None => {
                if p.known {
                    self.fresh += 1;
                }
                q.known = false;
            }
        }
    }

    /// The probe in slot `i` (ring by ring), if the slot holds one.
    pub fn get(&self, i: usize) -> Option<&Probe> {
        self.probes.get(i).filter(|p| p.live)
    }

    /// The known probes.
    pub fn iter(&self) -> impl Iterator<Item = &Probe> + '_ {
        self.probes.iter().filter(|p| p.live && p.known)
    }

    /// Probes held, and of them the known.
    pub fn counts(&self) -> (usize, usize) {
        let live = self.probes.iter().filter(|p| p.live).count();
        (live, live - self.fresh.min(live))
    }

    /// Seconds since `probe` was last read.
    pub fn age(&self, probe: &Probe) -> f32 {
        (self.clock - probe.sampled) as f32
    }

    fn held(&self, ring: usize, at: (i32, i32)) -> Option<&Probe> {
        Some(&self.probes[ring * RING_PROBES + slot_of(at)]).filter(|p| p.live && p.known && p.at == at)
    }

    /// The known probe standing for Bevy world (x, z): the finest ring's whose lattice cell
    /// holds the place (so the nearest of that ring).
    pub fn nearest(&self, world_xz: Vec2) -> Option<&Probe> {
        let g = Vec2::new(world_xz.x, -world_xz.y);
        (0..RINGS).find_map(|ring| self.held(ring, cell_at(g, SPACING[ring])?))
    }

    /// The known probes within `radius` units of Bevy world (x, z).
    pub fn iter_near(&self, world_xz: Vec2, radius: f32) -> impl Iterator<Item = &Probe> + '_ {
        let r2 = radius * radius;
        self.iter().filter(move |p| p.world_xz().distance_squared(world_xz) <= r2)
    }

    /// The ground at Bevy world (x, z), blended between the four known probes of the finest ring
    /// that surround it (the numbers; the kind and the water are the nearest's); where no ring
    /// has all four, [`Self::nearest`]'s reading.
    pub fn sample(&self, world_xz: Vec2) -> Option<Reading> {
        let g = Vec2::new(world_xz.x, -world_xz.y);
        for (ring, spacing) in SPACING.iter().enumerate() {
            let u = g / *spacing - 0.5;
            let at = cell_at(u, 1.0)?;
            let f = u - Vec2::new(at.0 as f32, at.1 as f32);
            let corner = |dx: i32, dy: i32| self.held(ring, (at.0 + dx, at.1 + dy)).map(|p| p.read);
            let (Some(a), Some(b), Some(c), Some(d)) = (corner(0, 0), corner(1, 0), corner(0, 1), corner(1, 1)) else { continue };
            return Some(blend([(a, (1.0 - f.x) * (1.0 - f.y)), (b, f.x * (1.0 - f.y)), (c, (1.0 - f.x) * f.y), (d, f.x * f.y)]));
        }
        self.nearest(world_xz).map(|p| p.read)
    }

    /// The test aid's line.
    fn log_line(&self) -> String {
        let (live, known) = self.counts();
        let mut kinds = [0usize; 6];
        let (mut water, mut covered, mut wet) = (0, 0, 0);
        for p in self.iter() {
            kinds[p.read.kind.index()] += 1;
            water += usize::from(p.read.margin > 0.5);
            covered += usize::from(p.read.open < 0.5);
            wet += usize::from(p.read.wet > 0.1);
        }
        format!(
            "ground probes: {known}/{live} known, {water} at water, {covered} under cover, {wet} wet; sand {} dirt {} grass {} rock {} road {} other {}; {} reads",
            kinds[0], kinds[1], kinds[2], kinds[3], kinds[4], kinds[5], self.visits
        )
    }
}

/// Four readings by their weights (summing to 1): the numbers blended, the kind and the water
/// the heaviest's.
fn blend(parts: [(Reading, f32); 4]) -> Reading {
    let most = parts.iter().fold(parts[0], |m, p| if p.1 > m.1 { *p } else { m }).0;
    let sum = |f: fn(&Reading) -> f32| parts.iter().map(|(r, w)| f(r) * w).sum::<f32>();
    Reading {
        ground: sum(|r| r.ground),
        kind: most.kind,
        water: most.water,
        margin: sum(|r| r.margin),
        open: sum(|r| r.open),
        open_known: sum(|r| r.open_known),
        wet: sum(|r| r.wet),
        slope: sum(|r| r.slope),
        hollow: sum(|r| r.hollow),
    }
}

/// The probes about the camera (module notes): the facade the effects read.
#[derive(Resource, Default)]
pub struct GroundProbes {
    /// Made when first wanted outdoors, dropped with the row off.
    field: Option<Box<ProbeField>>,
}

impl GroundProbes {
    /// The facade over a field made by a test.
    #[cfg(test)]
    pub(crate) fn holding(field: ProbeField) -> GroundProbes {
        GroundProbes { field: Some(Box::new(field)) }
    }

    /// The field, while the probes run.
    pub fn field(&self) -> Option<&ProbeField> {
        self.field.as_deref()
    }

    /// [`ProbeField::nearest`]; `None` while the probes do not run.
    pub fn nearest(&self, world_xz: Vec2) -> Option<&Probe> {
        self.field()?.nearest(world_xz)
    }

    /// [`ProbeField::iter_near`]; nothing while the probes do not run.
    pub fn iter_near(&self, world_xz: Vec2, radius: f32) -> impl Iterator<Item = &Probe> + '_ {
        self.field().into_iter().flat_map(move |f| f.iter_near(world_xz, radius))
    }

    /// [`ProbeField::sample`]; `None` while the probes do not run.
    pub fn sample(&self, world_xz: Vec2) -> Option<Reading> {
        self.field()?.sample(world_xz)
    }

    /// Nothing to read now: with the row `on` (indoors, no physics) the probes are forgotten and
    /// the storage kept; off, the storage goes too. Writes nothing when there is nothing held.
    fn rest(&mut self, on: bool) {
        match (&mut self.field, on) {
            (Some(f), true) => f.forget(),
            (Some(_), false) => self.field = None,
            (None, _) => {}
        }
    }
}

/// What a read takes its answers from.
struct Sources<'a> {
    phys: &'a PhysState,
    cover: Option<&'a RainCover>,
    ground: Option<&'a RainGround>,
    global: RainWetness,
    /// The landscape textures' cache and the records it reads.
    land: Option<(&'a mut AnimSounds, &'a PlayWorld)>,
    /// The worldspace (FormID).
    world: u32,
    /// Cells whose landscape textures may still be read for the first time this frame.
    loads: u32,
}

/// The ground's moisture at Bevy `world` (0..1), as dust_wet.rs `factor_at` finds it: nothing
/// read while everything is dry; the ground's map where it holds cells, else the weather-wide
/// stores at the share taken where nothing is known.
fn moisture_at(world: Vec3, ground: Option<&RainGround>, cover: Option<&RainCover>, global: RainWetness) -> f32 {
    use crate::dust_wet::{moisture, DAMP_FROM};
    if moisture(global) < DAMP_FROM && !ground.is_some_and(RainGround::shows) {
        return moisture(global);
    }
    match (ground.filter(|g| g.holds()), cover) {
        (Some(g), Some(c)) => moisture(g.wetness_at(world, c)),
        _ => moisture(global) * crate::rain_wet::UNKNOWN_OPEN,
    }
}

/// Read the ground at game `at` for a probe of `ring` (module notes); `None` where the landscape
/// is not loaded, or its textures would be a second new cell this frame.
fn read_place(src: &mut Sources<'_>, ring: usize, at: Vec2) -> Option<Reading> {
    let phys = src.phys;
    let z = phys.terrain_z(at.x, at.y).filter(|z| z.is_finite())?;
    let height = |dx: f32, dy: f32| phys.terrain_z(at.x + dx, at.y + dy).filter(|h| h.is_finite()).unwrap_or(z);
    let arm = ARM[ring];
    let near = [height(arm, 0.0), height(-arm, 0.0), height(0.0, arm), height(0.0, -arm)];
    let far = arm * WIDE;
    let wide_mean = 0.25 * (height(far, 0.0) + height(-far, 0.0) + height(0.0, far) + height(0.0, -far));
    let (slope, hollow) = slope_hollow(z, near, wide_mean, arm);

    // A low built floor over the landscape is the ground there; the landscape's own texture
    // otherwise.
    let top = src.cover.and_then(|c| c.height(at.x, at.y).map(|t| (t, c.surface(at.x, at.y))));
    let (ground, kind) = match top {
        Some((t, surface)) if t - z > BUILT_FROM && t - z <= BUILT_TO => (t, GroundKind::of_surface(surface)),
        _ => {
            let kind = match src.land.as_mut() {
                Some((sounds, data)) => {
                    let (cx, cy) = fnv_world::cell_of(at.x, at.y);
                    if !crate::anim_sounds::land_cached(sounds, src.world, cx, cy) {
                        if src.loads == 0 {
                            return None;
                        }
                        src.loads -= 1;
                    }
                    GroundKind::of_landscape(crate::anim_sounds::terrain_material(sounds, data, src.world, cx, cy, [at.x, at.y, z]))
                }
                None => GroundKind::Dirt,
            };
            (z, kind)
        }
    };

    // Water over the probe, or over one of its four neighbours (then it stands at the edge).
    let water_at = |x: f32, y: f32, h: f32| phys.world.water_surface_for([x, y, h]).filter(|w| w.is_finite());
    let own = water_at(at.x, at.y, ground);
    let mut margin = own.map_or(0.0, |w| margin_of(ground, w));
    let mut water = own.filter(|_| margin > 0.0);
    let arms = [(arm, 0.0), (-arm, 0.0), (0.0, arm), (0.0, -arm)];
    let mut flooded = 0.0;
    for (k, (dx, dy)) in arms.into_iter().enumerate() {
        if let Some(w) = water_at(at.x + dx, at.y + dy, near[k]).filter(|w| *w > near[k]) {
            flooded += 0.5;
            water = water.or(Some(w));
        }
    }
    margin = margin.max(f32::min(flooded, 1.0));

    let world = Vec3::new(at.x, ground, -at.y);
    let (open, open_known) = match src.cover {
        Some(c) => {
            let e = c.exposure(world + Vec3::Y * LIFT, Vec2::ZERO);
            (e.share(1.0), e.known())
        }
        None => (1.0, 0.0),
    };
    let wet = moisture_at(world, src.ground, src.cover, src.global);
    Some(Reading { ground, kind, water, margin, open, open_known, wet, slope, hollow })
}

static LOG: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var("NVF_GROUND_PROBES").is_ok_and(|v| v.trim().eq_ignore_ascii_case("log")));

/// Each frame after the physics and the cover: keep the rings about the camera and read the
/// frame's few probes (module notes). With the row off, indoors or without physics: nothing is
/// read and the cover is not asked for the dry weather's tops.
#[allow(clippy::type_complexity)]
pub fn update_probes(
    mut probes: ResMut<GroundProbes>,
    phys: Option<Res<PhysState>>,
    mut cover: Option<ResMut<RainCover>>,
    (ground, wetness, sky): (Option<Res<RainGround>>, Option<Res<RainWetness>>, Option<Res<crate::sky::SkyState>>),
    (location, data, mut sounds): (Option<Res<Location>>, Option<Res<PlayWorld>>, Option<ResMut<AnimSounds>>),
    camera: Query<&Transform, crate::fly::WorldCamera>,
    time: Res<Time>,
) {
    let on = weather_options::on(Choice::GroundEffects);
    let outdoors = on && phys.as_deref().is_some_and(|p| p.space == Space::Exterior) && sky.as_deref().is_none_or(|s| s.interior.is_none());
    // The roofs in dry weather: asked for only while the probes run (written only on a change).
    if let Some(c) = cover.as_mut() {
        if c.probes_want() != outdoors {
            c.want_for_probes(outdoors);
        }
    }
    let (Some(phys), true) = (phys.as_deref(), outdoors) else {
        if probes.field.is_some() {
            probes.rest(on);
        }
        return;
    };
    let Ok(cam) = camera.single() else { return };
    let eye = crate::world::bevy_to_game(cam.translation);
    // A step still running off the frame's chain: no wait, nothing read this frame.
    if !eye.is_finite() || phys.world.pending() {
        return;
    }
    let world = location.as_deref().map_or(phys.worldspace, |l| l.world);
    let field = probes.field.get_or_insert_with(Box::default);
    field.observe((world, phys.travel_serial));
    field.follow(eye.truncate());
    let mut src = Sources {
        phys,
        cover: cover.as_deref(),
        ground: ground.as_deref(),
        global: wetness.as_deref().copied().unwrap_or(RainWetness::DRY),
        land: match (sounds.as_deref_mut(), data.as_deref()) {
            (Some(s), Some(d)) => Some((s, d)),
            _ => None,
        },
        world,
        loads: 1,
    };
    field.refresh(time.delta_secs(), |ring, at| read_place(&mut src, ring, at));
    if *LOG && field.clock - field.logged >= LOG_SECS {
        field.logged = field.clock;
        info!("{}", field.log_line());
    }
}

/// The probes' resource and their frame's read. ground_fx.rs `GroundFxPlugin` reads them.
pub struct GroundProbePlugin;

impl Plugin for GroundProbePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<GroundProbes>().add_systems(
            Update,
            update_probes.after(nvf_play::PlaySet::Physics).after(crate::rain_cover::update_cover).run_if(nvf_play::photo_mode::view_live),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    const DT: f32 = 1.0 / 60.0;

    fn flat(_: usize, _: Vec2) -> Option<Reading> {
        Some(Reading::NONE)
    }

    fn ids(f: &ProbeField) -> BTreeSet<ProbeId> {
        (0..PROBES).filter_map(|i| f.get(i)).map(Probe::id).collect()
    }

    /// A field about `eye`, every probe read by `read`.
    fn filled(eye: Vec2, mut read: impl FnMut(usize, Vec2) -> Option<Reading>) -> ProbeField {
        let mut f = ProbeField::default();
        f.follow(eye);
        for _ in 0..PROBES {
            f.refresh(DT, &mut read);
        }
        f
    }

    #[test]
    fn each_ring_is_a_whole_window_of_its_lattice_about_the_camera() {
        let eye = Vec2::new(1234.5, -987.0);
        let mut f = ProbeField::default();
        f.follow(eye);
        assert_eq!(f.counts(), (PROBES, 0));
        assert_eq!(ids(&f).len(), PROBES, "every slot its own probe");
        for (ring, s) in SPACING.into_iter().enumerate() {
            let places: Vec<Vec2> = (0..PROBES).filter_map(|i| f.get(i)).filter(|p| p.ring() == ring).map(Probe::game_xy).collect();
            assert_eq!(places.len(), RING_PROBES);
            for p in &places {
                // On the lattice: the middle of a cell.
                let u = *p / s - 0.5;
                assert!((u - u.round()).abs().max_element() < 1e-4, "ring {ring}: {p}");
                assert!((*p - eye).abs().max_element() <= (SIDE as f32 * 0.5 + RECENTRE) * s, "ring {ring}: {p} is in reach");
            }
            let mean = places.iter().copied().sum::<Vec2>() / places.len() as f32;
            assert!((mean - eye).abs().max_element() <= 0.5 * s + 1e-3, "ring {ring}: about the camera, {mean}");
        }
    }

    #[test]
    fn small_camera_moves_change_no_probe() {
        let eye = Vec2::new(5000.0, 7000.0);
        let mut f = filled(eye, flat);
        let before = f.clone();
        // Back and forth over the near ring's lattice line nearest the camera, and round about.
        for k in 0..400 {
            let a = k as f32 * 0.37;
            f.follow(eye + Vec2::new(a.cos(), a.sin()) * 40.0);
            f.follow(Vec2::new(4992.0 + if k % 2 == 0 { 30.0 } else { -30.0 }, 7000.0));
        }
        assert_eq!(f.probes, before.probes, "nothing traded, nothing to read again");
        assert_eq!(f.counts(), (PROBES, PROBES));
    }

    #[test]
    fn walking_on_trades_one_row_and_keeps_every_other_probe_as_it_was() {
        // On a lattice line of the near ring, a quarter of a spacing into the far ring's.
        let eye = Vec2::new(192.0, 192.0);
        let mut f = filled(eye, |_, at| Some(Reading { ground: at.x + 2.0 * at.y, ..Reading::NONE }));
        let before = f.clone();
        // One near spacing east: one column of the near ring is new; the far ring holds.
        f.follow(eye + Vec2::new(SPACING[0], 0.0));
        let (old, new) = (ids(&before), ids(&f));
        assert_eq!(old.intersection(&new).count(), PROBES - SIDE as usize);
        assert_eq!(f.counts(), (PROBES, PROBES - SIDE as usize));
        for p in (0..PROBES).filter_map(|i| f.get(i)).filter(|p| old.contains(&p.id())) {
            let was = (0..PROBES).filter_map(|i| before.get(i)).find(|q| q.id() == p.id()).unwrap();
            assert_eq!(p, was, "kept whole: its place, its seed, its reading");
        }
        // A probe is its lattice place: the same seed and place from anywhere.
        let mut other = ProbeField::default();
        other.follow(eye + Vec2::new(SPACING[0] * 2.0, -SPACING[0]));
        for p in (0..PROBES).filter_map(|i| other.get(i)) {
            assert_eq!(p.seed, seed_of(p.ring(), (p.id().1, p.id().2)));
            assert_eq!(p.game_xy(), place_of(p.ring(), (p.id().1, p.id().2)));
        }
        let seeds: BTreeSet<u32> = (0..PROBES).filter_map(|i| f.get(i)).map(|p| p.seed).collect();
        assert!(seeds.len() >= PROBES - 1, "the seeds differ");
    }

    #[test]
    fn a_new_place_is_read_within_a_few_frames_on_a_strict_budget() {
        let mut f = ProbeField::default();
        f.observe((1, 1));
        f.follow(Vec2::new(-300.0, 20_000.0));
        let mut frames = 0;
        while f.counts().1 < PROBES {
            let n = f.refresh(DT, flat);
            assert!(n <= BURST + FRAME_MOST, "{n} reads in a frame");
            frames += 1;
            assert!(frames <= PROBES / BURST + 1, "all known within {} frames", PROBES / BURST + 1);
        }
        // A travel: all of them again, as fast.
        f.observe((1, 2));
        f.follow(Vec2::new(90_000.0, 20_000.0));
        assert_eq!(f.counts(), (PROBES, 0));
        for _ in 0..PROBES / BURST + 1 {
            f.refresh(DT, flat);
        }
        assert_eq!(f.counts(), (PROBES, PROBES));
    }

    #[test]
    fn the_sweep_reads_every_probe_again_at_its_rate_whatever_the_frame_rate() {
        for fps in [30.0_f32, 60.0, 144.0] {
            let mut f = filled(Vec2::ZERO, flat);
            let mut seen = BTreeSet::new();
            let mut reads = 0;
            let frames = (2.2 * fps) as usize;
            for _ in 0..frames {
                let n = f.refresh(1.0 / fps, |ring, at| {
                    seen.insert((ring, at.x as i32, at.y as i32));
                    Some(Reading::NONE)
                });
                assert!(n <= FRAME_MOST, "{fps} fps: {n} reads in a steady frame");
                reads += n;
            }
            assert_eq!(seen.len(), PROBES, "{fps} fps: every probe within 2.2 s");
            let want = 2.2 * SWEEP_RATE;
            assert!((reads as f32 - want).abs() <= want * 0.05 + FRAME_MOST as f32, "{fps} fps: {reads} reads");
        }
        // A paused or broken clock reads nothing; a hitch reads one frame's most.
        let mut f = filled(Vec2::ZERO, flat);
        for dt in [0.0, -1.0, f32::NAN] {
            assert_eq!(f.refresh(dt, flat), 0, "{dt}");
        }
        assert!(f.refresh(1.0e6, flat) <= FRAME_MOST);
    }

    #[test]
    fn a_place_not_loaded_is_tried_again_later_and_never_floods_the_frame() {
        let mut f = ProbeField::default();
        f.follow(Vec2::ZERO);
        let mut tries = 0;
        // A tenth of a second: every probe tried once, none twice.
        for _ in 0..12 {
            let n = f.refresh(DT, |_, _| {
                tries += 1;
                None
            });
            assert!(n <= BURST + FRAME_MOST);
        }
        assert!((PROBES..=PROBES + 12 * FRAME_MOST).contains(&tries), "{tries}");
        assert_eq!(f.counts(), (PROBES, 0));
        assert_eq!(f.nearest(Vec2::ZERO), None);
        assert_eq!(f.sample(Vec2::ZERO), None);
        // Loaded at last: known within the retry's time and the burst's frames.
        for _ in 0..(RETRY_SECS as f32 / DT) as usize + PROBES / BURST + 8 {
            f.refresh(DT, flat);
        }
        assert_eq!(f.counts(), (PROBES, PROBES));
        // And a known probe whose place goes away is not known any more.
        for _ in 0..(2.2 / DT) as usize {
            f.refresh(DT, |_, _| None);
        }
        assert_eq!(f.counts().1, 0);
    }

    #[test]
    fn the_queries_answer_in_bevy_axes_from_the_finest_ring() {
        // The ground rises with game x and falls with game y; Bevy z is minus game y.
        let slope = |_: usize, at: Vec2| Some(Reading { ground: 0.5 * at.x - 0.25 * at.y, wet: 0.5, ..Reading::NONE });
        let f = filled(Vec2::ZERO, slope);
        for xz in [Vec2::new(10.0, 20.0), Vec2::new(-333.0, 401.0), Vec2::new(500.0, -610.0)] {
            let want = 0.5 * xz.x + 0.25 * xz.y;
            let got = f.sample(xz).unwrap();
            assert!((got.ground - want).abs() < 0.05, "{xz}: {} for {want}", got.ground);
            assert!((got.wet - 0.5).abs() < 1e-5);
            let near = f.nearest(xz).unwrap();
            assert_eq!(near.ring(), 0, "inside the near ring");
            assert!((near.world_xz() - xz).abs().max_element() <= 0.5 * SPACING[0] + 1e-3);
            assert_eq!(near.world(), Vec3::new(near.world_xz().x, near.read.ground, near.world_xz().y));
        }
        let age = f.age(f.nearest(Vec2::ZERO).unwrap());
        assert!((0.0..=PROBES as f32 * DT + 1e-3).contains(&age), "{age}");
        // Past the near ring the far ring answers.
        let far = Vec2::new(2000.0, -1500.0);
        assert_eq!(f.nearest(far).unwrap().ring(), 1);
        assert!((f.sample(far).unwrap().ground - (0.5 * far.x + 0.25 * far.y)).abs() < 0.5);
        // Past both: nothing.
        assert_eq!(f.nearest(Vec2::new(9000.0, 0.0)), None);
        assert_eq!(f.sample(Vec2::new(f32::NAN, 0.0)), None);
        assert_eq!(f.iter_near(Vec2::ZERO, 300.0).count(), f.iter().filter(|p| p.game_xy().length() <= 300.0).count());
        assert!(f.iter_near(Vec2::ZERO, 300.0).count() >= 4);
        // The facade without a field: nothing, and resting it writes nothing.
        let mut facade = GroundProbes::default();
        assert!(facade.nearest(Vec2::ZERO).is_none() && facade.sample(Vec2::ZERO).is_none() && facade.iter_near(Vec2::ZERO, 1.0e9).next().is_none());
        facade.rest(false);
        assert!(facade.field().is_none());
        facade.field = Some(Box::new(f));
        facade.rest(true);
        assert_eq!(facade.field().unwrap().counts(), (0, 0), "indoors: forgotten, the storage kept");
        facade.rest(false);
        assert!(facade.field().is_none(), "the row off: nothing held");
    }

    #[test]
    fn slope_hollow_and_margin_read_the_shape_of_the_ground() {
        // Level ground.
        assert_eq!(slope_hollow(10.0, [10.0; 4], 10.0, 96.0), (0.0, 0.0));
        // A plane rising east: its slope, and no hollow.
        let (slope, hollow) = slope_hollow(0.0, [96.0, -96.0, 0.0, 0.0], 0.0, 96.0);
        assert!((slope - 1.0).abs() < 1e-6 && hollow.abs() < 1e-4);
        // A bowl: under its surroundings; a knoll: over them.
        assert!(slope_hollow(0.0, [40.0; 4], 120.0, 96.0).1 > 60.0);
        assert!(slope_hollow(100.0, [60.0; 4], 0.0, 96.0).1 < -60.0);
        assert_eq!(slope_hollow(0.0, [f32::NAN; 4], 0.0, 96.0), (0.0, 0.0));
        // In the water or level with it: at its edge; a bank's height over it: not.
        assert_eq!(margin_of(-50.0, 0.0), 1.0);
        assert_eq!(margin_of(0.0, 0.0), 1.0);
        assert_eq!(margin_of(MARGIN_RISE, 0.0), 0.0);
        let mid = margin_of(MARGIN_RISE * 0.5, 0.0);
        assert!(mid > 0.0 && mid < 1.0);
        assert_eq!(Reading { ground: -30.0, water: Some(10.0), ..Reading::NONE }.depth(), 40.0);
        assert_eq!(Reading { ground: 30.0, water: Some(10.0), ..Reading::NONE }.depth(), 0.0);
        assert_eq!(Reading::NONE.depth(), 0.0);
    }

    #[test]
    fn the_kinds_follow_the_material_names() {
        let code = |name: &str| nvf_play::world_sounds::HAVOK_MATERIALS.iter().position(|n| *n == name).unwrap() as u32;
        assert_eq!(GroundKind::of_landscape(None), GroundKind::Dirt, "the default texture, as footsteps take it");
        assert_eq!(GroundKind::of_landscape(Some(code("SAND"))), GroundKind::Sand);
        assert_eq!(GroundKind::of_landscape(Some(code("DIRT"))), GroundKind::Dirt);
        assert_eq!(GroundKind::of_landscape(Some(code("GRASS"))), GroundKind::Grass);
        assert_eq!(GroundKind::of_landscape(Some(code("STONE"))), GroundKind::Rock);
        assert_eq!(GroundKind::of_landscape(Some(code("BROKEN_CONCRETE"))), GroundKind::Road);
        assert_eq!(GroundKind::of_landscape(Some(code("METAL"))), GroundKind::Other);
        // The stairs' codes are their materials'.
        assert_eq!(GroundKind::of_landscape(Some(code("SAND") + 64)), GroundKind::Sand);
        assert_eq!(GroundKind::of_surface(Surface::Hard), GroundKind::Rock);
        assert_eq!(GroundKind::of_surface(Surface::Absorbent), GroundKind::Dirt);
        for (i, k) in GroundKind::ALL.into_iter().enumerate() {
            assert_eq!(k.index(), i);
        }
    }

    #[test]
    fn a_dry_world_reads_no_map_for_its_moisture() {
        assert_eq!(moisture_at(Vec3::ZERO, None, None, RainWetness::DRY), 0.0);
        let soaked = moisture_at(Vec3::ZERO, None, None, RainWetness::FULL);
        assert!((soaked - crate::rain_wet::UNKNOWN_OPEN).abs() < 1e-6, "no map: the stores at the unknown's share");
    }
}
