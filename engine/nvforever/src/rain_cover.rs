//! Where the weather's drops cannot fall: the highest solid surface around the camera, so
//! that drops below it are not drawn and no splash lands under it (docs/design/weather-wind.md
//! §4, "Roofs").
//!
//! - **The grid.** [`SIDE`] x [`SIDE`] squares of [`SQUARE`] units, fixed in the world and
//!   kept about the camera as a ring (a square's slot is its index modulo [`SIDE`] both
//!   ways), so moving on gives up the squares left behind and takes the new ones as not
//!   known, without moving the rest. Game space: x, y across, z up.
//! - **A sample** is one ray straight down, from [`RAY_RISE`] above the camera, against the
//!   static collision buildings and terrain use: no actors, no loose bodies, nothing the
//!   camera and sight pass through, no invisible walls (`fnv_phys::layers::melee_ignores`).
//!   Its first hit is the surface there. Each square has one through its centre.
//! - **Edges** [design]: a known square whose height differs from a known neighbour's (any of
//!   eight) by more than [`EDGE_STEP`] is an edge: a roof's or a bridge's rim, a wall, a lamp
//!   post. Within [`REFINE_REACH`] squares of the camera an edge square is sampled again
//!   through each of its [`SUB`] x [`SUB`] sub-squares ([`FINE`] units), and those heights
//!   stand for it ([`CoverGrid::top`]), so a roof's rim is right to half a sub-square
//!   (16 units) instead of half a square (64), and a lamp post roofs [`FINE`]² instead of a
//!   whole square. Any other square within that reach has [`PROBES`] sampled after the rest:
//!   an awning or a deck that runs between the centres makes it an edge too. The rays go where
//!   the roofs are [Remember Me's and Far Cry 6's rain occlusion maps hold the occluders at
//!   finer steps than the effects they gate; here the grid stays coarse where nothing is in
//!   the way (docs/design/weather-wind.md §4)].
//! - **Known or not.** A square is known once a ray hit something there. Not known: never
//!   sampled, no hit, a cell not loaded yet, a ray that began inside something. Drops over
//!   a square not known draw as before; over a known one they go below its surface (less
//!   [`MARGIN`]). Under a roof or a bridge it is dry, and no streak runs through the
//!   ground; a camera under a roof still sees the rain over the open squares beyond. A
//!   sub-square whose ray found nothing takes its square's height.
//! - **Rays a frame**: at most [`RAYS_PER_FRAME`], in this order: squares never sampled
//!   nearest the camera first; edge sub-squares never sampled, then probes, nearest first; squares
//!   due again, oldest first (known ones every [`REFRESH_SECS`]: doors, script changes; the others
//!   every [`RETRY_SECS`]); edge sub-squares and probes due again (every [`REFRESH_SECS`]). A square
//!   whose height changed by more than [`MARGIN`] forgets its sub-squares. Only while the
//!   weather's precipitation falls outdoors, or with Advanced weather while any rain or snow
//!   falls or the ground is wet from it (rain_wet.rs).
//! - **Dry weather, for the ground probes** [design]: while ground_probe.rs asks
//!   ([`RainCover::want_for_probes`]: its settings row on, outdoors), the squares' tops are kept
//!   sampled without rain too, on [`DRY_RAYS_PER_SEC`] rays in batches of [`DRY_BATCH`]
//!   ([`dry_budget`]; the full budget for [`DRY_FILL_SECS`] after a world change or a first ask),
//!   the grid only ([`RainCover::sample_tops`]): no slanted lines, no second surfaces. Without
//!   the ask a dry frame casts nothing, as before.
//! - **On the GPU** (rain_cover_gpu.rs, rain_cover.wesl): one texel a sub-square
//!   ([`CoverGrid::fine_texels`]), the true surface height (no margin), the square's place
//!   (the shaders check the slot holds the place's own square) and its mark ([`mark`]: known,
//!   stale, the surface's class), or all 0 where not known; an extra row holds the highest known
//!   top. Written only when the grid changed ([`CoverGrid::generation`]). Wind-slanted rain is
//!   tested along the drop's path upwind there (`nvf_rain_open`): a drop under an eave is wetted
//!   from the side, one whose path crosses a roof's slab ([`SLAB`] under its top) is not.
//! - **The wind-aligned layer** (rain_cover/slant.rs): near the camera the rain's slanted path is
//!   measured by rays cast along it, out of the same budget; where it holds, the shaders take
//!   its answer and skip the grid's path ([`RainCover::exposure`], `nvf_rain_shelter`).
//! - **Second surfaces** (rain_cover/deep.rs): where a place has two levels (a road under a deck, a
//!   step under a balcony, a doorway under its lintel), a column of two rays straight up and down,
//!   out of the same budget and only at ambiguous sub-squares, finds the slab's underside and the
//!   lower floor. [`RainCover::exposure_at_level`] (and rain_cover.wesl's `_level` functions) test a
//!   slanted path against the measured slab instead of [`SLAB`]; [`RainCover::receiver_at`] (and
//!   `nvf_rain_receiver`) give the lower floor as the receiver of a point under that slab. The
//!   texture's rows from [`DEEP_ROW`] hold them; the older functions read none of it.
//! - **Confidence** ([`Exposure::confidence`], `nvf_rain_shelter`'s y): [`CONFIDENCE_SLANT`]
//!   measured along this slant (the layer, or the grid for straight rain); [`CONFIDENCE_DOWN`]
//!   measured straight down and the slanted path inferred; [`CONFIDENCE_STALE`] a square not
//!   sampled for [`STALE_SECS`] (dry spells, a stalled sampler); 0 nothing known (open).
//! - **The surface** ([`Surface`]): each sample keeps what its ray hit is made of: the Havok
//!   material of the triangle (the names footsteps and knocks use, nvf_play::world_sounds), the
//!   landscape taken as soil. rain_impacts.wesl picks a splash's kind by it.
//! - **A world change** (a travel, another worldspace or interior) forgets every square;
//!   collision streamed in (`PhysState::refs_built` grew) makes every known square due
//!   again but keeps its height until the new sample.
//! - **Never waits for physics**: no physics state, or its step still running off the
//!   frame's chain (`DeferredWorld::pending`), and no ray is cast that frame.
//! - **Limits** [design]: one height a place in the grid, so for [`RainCover::exposure`] the space
//!   between a bridge's deck and the road is only known to be under something; a slab of [`SLAB`]
//!   stands for every roof's thickness, so a path that passes more than that below a roof's top
//!   (under a deep deck, or low through a wall thinner than a sub-square) counts as open, unless
//!   the wind-aligned layer measured it or (for [`RainCover::exposure_at_level`]) a second-surface
//!   column did. A camera on a bridge sees the rain fall past the deck where the deck's squares
//!   end; under it the deck's squares are dry. Squares beyond [`REFINE_REACH`] keep one sample.
//!   The landscape's own material (by its texture, as footsteps find it) is not read: it is soil.
//!
//! Cost a frame: a pass over the [`SQUARES`] slots and their sub-squares to pick the rays
//! (with the edge test, eight neighbours a square), one over the layer's lines, and at most
//! [`RAYS_PER_FRAME`] rays in all; in a frame the grid changed, one more pass over the slots'
//! sub-squares for the highest known top ([`RainCover::exposure`] reads it cached, never walks
//! for it); each weather drop looks up its sub-square (a division and a compare); the second
//! surfaces' flags and columns (rain_cover/deep.rs, its cost note). [`RainCover::exposure_at_level`]
//! reads at most [`PATH_STEPS`] grid places along the path and a column at each (counted, not
//! measured). With Advanced weather off, after the frame that clears it: nothing. Nothing measured
//! yet.

pub mod deep;
pub mod slant;

use crate::world::bevy_to_game;
use bevy::prelude::*;
use nvf_play::phys::cells::Space;
use nvf_play::phys::PhysState;
pub use deep::{Depths, Under};
pub use slant::{SlantLayer, SLANT_RAYS, SLANT_SIDE};

/// A square's side, units [design: about two metres, under most roofs' width].
pub const SQUARE: f32 = 128.0;
/// Squares along each side of the grid [design: 3,072 units across, beyond the weather's
/// drops about the camera].
pub const SIDE: i32 = 24;
/// The grid's squares.
pub const SQUARES: usize = (SIDE * SIDE) as usize;
/// Sub-squares along each side of an edge square, their count and their side (units)
/// [design: 32 units, half a metre].
pub const SUB: i32 = 4;
pub const SUBS: usize = (SUB * SUB) as usize;
pub const FINE: f32 = SQUARE / SUB as f32;
/// Texels along each side of the GPU texture's grid ([`CoverGrid::fine_texels`]); one more row
/// holds the summary, and the wind-aligned layer's rows follow from [`SLANT_ROW`]
/// ([`SlantLayer::texels`], [`SLANT_SIDE`] + 1 wide), the second surfaces' from [`DEEP_ROW`]
/// ([`Depths::texels_into`], [`FINE_SIDE`] square, each at its grid texel's place).
pub const FINE_SIDE: i32 = SIDE * SUB;
pub const TEXTURE_WIDTH: u32 = FINE_SIDE as u32;
pub const GRID_ROWS: u32 = FINE_SIDE as u32 + 1;
pub const SLANT_ROW: u32 = GRID_ROWS;
pub const DEEP_ROW: u32 = SLANT_ROW + SLANT_SIDE as u32;
pub const TEXTURE_HEIGHT: u32 = DEEP_ROW + FINE_SIDE as u32;
/// The fine path along a slanted drop (rain_cover.wesl `NVF_RAIN_STEPS`, `_STEP`, `_EVEN`, `_GROW`):
/// [`RainCover::exposure_at_level`] follows it as `nvf_rain_shelter_level` does.
pub const PATH_STEPS: i32 = 35;
pub const PATH_STEP: f32 = 16.0;
pub const PATH_EVEN: i32 = 24;
pub const PATH_GROW: f32 = 1.3;
/// Rays cast a frame at most [design: the whole grid's squares in about 0.4 s at 60 frames,
/// then its edges].
pub const RAYS_PER_FRAME: usize = 24;
/// Two neighbours' heights further apart than this make both edges (units) [design: about a
/// storey's ceiling over a person's head; a 37° slope between centres stays flat].
pub const EDGE_STEP: f32 = 96.0;
/// Edge squares are refined only this many squares (each way) from the camera's [design:
/// beyond the near rain's box and the splashes' reach].
pub const REFINE_REACH: i32 = 10;
/// How far above the camera a ray starts, and how far below the camera it reaches, units
/// [design: above the roofs of the tallest buildings near a camera, down to a canyon's floor].
pub const RAY_RISE: f32 = 6000.0;
pub const RAY_DROP: f32 = 6000.0;
/// A hit nearer the ray's start than this means the ray began inside something: not known.
const INSIDE: f32 = 1.0;
/// Seconds before a known square is sampled again, and one not known [design].
pub const REFRESH_SECS: f32 = 10.0;
pub const RETRY_SECS: f32 = 1.0;
/// A known square not sampled for this long is stale: still used, trusted less [design: two
/// refreshes missed].
pub const STALE_SECS: f32 = 2.0 * REFRESH_SECS;
/// The confidence levels ([`Exposure::confidence`]; rain_cover.wesl `NVF_RAIN_SURE`, `_DOWN`,
/// `_STALE`) [design].
pub const CONFIDENCE_SLANT: f32 = 1.0;
pub const CONFIDENCE_DOWN: f32 = 0.75;
pub const CONFIDENCE_STALE: f32 = 0.4;
/// Larger than any place or height the cover holds (rain_cover.wesl `NVF_RAIN_FAR`).
pub(crate) const FAR: f32 = 1.0e8;
/// How far below a known surface a drop may go before it is hidden, units [design: a drop
/// meets the ground, not a hair above it].
pub const MARGIN: f32 = 8.0;
/// How thick a known surface is taken to be for a slanted drop's path (units) [design: a
/// roof's or a deck's thickness; rain_cover.wesl `NVF_RAIN_SLAB`, which the shaders use].
pub const SLAB: f32 = 64.0;
/// What [`CoverGrid::fine_texels`]' summary and `nvf_rain_top` give where nothing is known.
pub const NO_TOP: f32 = -1.0e30;
/// The sub-squares sampled in a square that is no edge, for what stands between the centres (an
/// awning, a narrow deck) [design: one in each row and each column, so a strip along either axis as
/// wide as a sub-square meets one].
const PROBES: [usize; 4] = [2, 4, 11, 13];
/// A sub-square's index meaning the square's own centre.
const CENTRE: u8 = u8::MAX;

/// What a surface the rain reaches is made of, as far as a ray's hit tells (rain_impacts.wesl's
/// splash kinds) [design].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Surface {
    /// Not told: no material on the body hit, skin, or a material of no clear kind.
    #[default]
    Unknown,
    /// Soil, sand, grass, cloth, plants: a drop soaks in.
    Absorbent,
    /// Stone, concrete, glass, wood: a drop splashes back.
    Hard,
    /// Metal of any kind (sheet, hollow, vehicles, barrels): splashes as hard, takes no water in
    /// and shines (rain_wet.wesl's class).
    Metal,
}

impl Surface {
    /// Its number in a texel's mark and in rain_cover.wesl `nvf_rain_surface` (rain_wet.wesl
    /// `WET_CLASS_*`).
    pub fn code(self) -> u32 {
        match self {
            Surface::Unknown => 0,
            Surface::Absorbent => 1,
            Surface::Hard => 2,
            Surface::Metal => 3,
        }
    }

    /// A Havok material code's kind [documented: the material names, nif.xml
    /// `Fallout3HavokMaterial` (nvf_play::world_sounds); which soak in and which are metal is our
    /// reading of the names].
    pub fn of_havok(code: u32) -> Surface {
        match nvf_play::world_sounds::havok_name(code) {
            "DIRT" | "GRASS" | "SAND" | "CLOTH" | "ORGANIC" => Surface::Absorbent,
            "SKIN" | "WATER" => Surface::Unknown,
            "METAL" | "HEAVY_METAL" | "HOLLOW_METAL" | "SHEET_METAL" | "CHAIN" | "ELEVATOR" | "VEHICLE_BODY" | "VEHICLE_PART_SOLID" | "VEHICLE_PART_HOLLOW" | "BARREL" | "SODA_CAN" | "SHOPPING_CART" | "LUNCHBOX" | "BOTTLECAP" => {
                Surface::Metal
            }
            _ => Surface::Hard,
        }
    }

    /// What a ray's hit says: the triangle's material; the landscape is soil [hypothesis: the
    /// Mojave's ground is mostly soil and sand; footsteps read the landscape texture's material
    /// (anim_sounds.rs `terrain_material`), which a ray does not carry].
    pub fn of_hit(hit: &fnv_phys::RayHit) -> Surface {
        match hit.owner {
            fnv_phys::Owner::Terrain { .. } => Surface::Absorbent,
            _ => hit.material.map_or(Surface::Unknown, Surface::of_havok),
        }
    }
}

/// A known texel's w: 1 + the surface's code, 4 more when stale (rain_cover.wesl `nvf_rain_mark`);
/// above a half either way, which is all older readers ask.
pub fn mark(surface: Surface, stale: bool) -> f32 {
    (1 + surface.code() + if stale { 4 } else { 0 }) as f32
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Square {
    /// Its place on the world's lattice of squares.
    at: (i32, i32),
    /// Its surface's height at its centre; `None`: not known.
    height: Option<f32>,
    /// What its centre's ray hit.
    surface: Surface,
    /// Seconds since it was sampled; infinite: never.
    since: f32,
    /// Its height differs from a known neighbour's, or from one of its own sub-squares', by more
    /// than [`EDGE_STEP`].
    edge: bool,
    /// Its sub-squares' heights (x fastest), what each hit, and the seconds since each was
    /// sampled (infinite: never).
    subs: [Option<f32>; SUBS],
    sub_surface: [Surface; SUBS],
    sub_since: [f32; SUBS],
}

impl Square {
    fn new(at: (i32, i32)) -> Self {
        Square { at, height: None, surface: Surface::Unknown, since: f32::INFINITY, edge: false, subs: [None; SUBS], sub_surface: [Surface::Unknown; SUBS], sub_since: [f32::INFINITY; SUBS] }
    }

    /// The height sub-square `k` stands at: its own where the square is an edge and it is
    /// known, else the square's.
    fn top(&self, k: usize) -> Option<f32> {
        let h = self.height?;
        Some(if self.edge { self.subs[k].unwrap_or(h) } else { h })
    }

    /// What sub-square `k`'s top is made of, as [`Square::top`] picks it.
    fn surface(&self, k: usize) -> Surface {
        if self.edge && self.subs[k].is_some() {
            self.sub_surface[k]
        } else {
            self.surface
        }
    }

    fn stale(&self) -> bool {
        self.height.is_some() && self.since > STALE_SECS
    }
}

/// The ring of squares about the camera (module notes).
#[derive(Clone, Debug)]
pub struct CoverGrid {
    squares: Vec<Option<Square>>,
    /// The square the camera was in when the ring was last moved.
    centre: Option<(i32, i32)>,
    /// The samples to take this frame ([`CoverGrid::plan`]): (rank, key, slot, sub-square or
    /// [`CENTRE`]).
    order: Vec<(u8, f32, usize, u8)>,
    /// Bumped whenever what the texels show changes.
    generation: u64,
}

impl Default for CoverGrid {
    fn default() -> Self {
        CoverGrid { squares: vec![None; SQUARES], centre: None, order: Vec::new(), generation: 0 }
    }
}

/// The square holding (x, y); `None` for a value not finite or out of range.
fn square_of(x: f32, y: f32) -> Option<(i32, i32)> {
    let (a, b) = ((x / SQUARE).floor(), (y / SQUARE).floor());
    let range = -1.0e9..1.0e9;
    (range.contains(&a) && range.contains(&b)).then_some((a as i32, b as i32))
}

/// The sub-square of its square that holds (x, y), x fastest.
fn sub_of(at: (i32, i32), x: f32, y: f32) -> usize {
    let fx = ((x - at.0 as f32 * SQUARE) / FINE).floor().clamp(0.0, (SUB - 1) as f32) as usize;
    let fy = ((y - at.1 as f32 * SQUARE) / FINE).floor().clamp(0.0, (SUB - 1) as f32) as usize;
    fy * SUB as usize + fx
}

fn slot(at: (i32, i32)) -> usize {
    (at.1.rem_euclid(SIDE) * SIDE + at.0.rem_euclid(SIDE)) as usize
}

fn centre_of(at: (i32, i32)) -> Vec2 {
    Vec2::new((at.0 as f32 + 0.5) * SQUARE, (at.1 as f32 + 0.5) * SQUARE)
}

fn sub_centre(at: (i32, i32), k: usize) -> Vec2 {
    let (fx, fy) = ((k % SUB as usize) as f32, (k / SUB as usize) as f32);
    Vec2::new(at.0 as f32 * SQUARE + (fx + 0.5) * FINE, at.1 as f32 * SQUARE + (fy + 0.5) * FINE)
}

impl CoverGrid {
    fn square(&self, at: (i32, i32)) -> Option<&Square> {
        self.squares.get(slot(at)).and_then(Option::as_ref).filter(|s| s.at == at)
    }

    /// The known surface's height at the centre of the square over (x, y), game space (one
    /// sample a square, before its edges are refined).
    #[cfg(test)]
    pub fn height(&self, x: f32, y: f32) -> Option<f32> {
        self.square(square_of(x, y)?).and_then(|s| s.height)
    }

    /// The known surface over (x, y), game space: its sub-square's where the square is an
    /// edge, else the square's (as [`CoverGrid::fine_texels`] has it).
    pub fn top(&self, x: f32, y: f32) -> Option<f32> {
        let at = square_of(x, y)?;
        self.square(at)?.top(sub_of(at, x, y))
    }

    /// What the known surface over (x, y) is made of, as [`CoverGrid::top`] picks it.
    pub fn surface(&self, x: f32, y: f32) -> Surface {
        let Some(at) = square_of(x, y) else { return Surface::Unknown };
        self.square(at).filter(|s| s.height.is_some()).map_or(Surface::Unknown, |s| s.surface(sub_of(at, x, y)))
    }

    /// How far the grid's answer over (x, y) holds for rain of `slant` (rain_cover.wesl
    /// `nvf_rain_grid_sure`): measured along it when straight, inferred when slanted, less when
    /// stale, 0 not known.
    pub fn confidence(&self, x: f32, y: f32, slant: Vec2) -> f32 {
        let Some(s) = square_of(x, y).and_then(|at| self.square(at)).filter(|s| s.height.is_some()) else { return 0.0 };
        if s.stale() {
            return CONFIDENCE_STALE;
        }
        let lean = if slant.is_finite() { slant.length() } else { 1.0 };
        let t = (lean / slant::SLANT_MIN).clamp(0.0, 1.0);
        CONFIDENCE_SLANT + (CONFIDENCE_DOWN - CONFIDENCE_SLANT) * t * t * (3.0 - 2.0 * t)
    }

    /// The highest known top (as [`CoverGrid::fine_texels`]' summary has it).
    pub fn highest(&self) -> Option<f32> {
        self.squares.iter().flatten().flat_map(|s| (0..SUBS).filter_map(move |k| s.top(k))).reduce(f32::max)
    }

    /// The grid as rain_cover.wesl reads it ([`TEXTURE_WIDTH`] x [`GRID_ROWS`], row by row):
    /// texel (column, row) = the sub-square's game (x, y) in [`FINE`] steps modulo
    /// [`FINE_SIDE`], each the surface's true height there ([`CoverGrid::top`]), the square's x
    /// and y, and its [`mark`], or all 0 where not known. The last row's first texel: the
    /// highest known top, the known squares, 0, and 1 when any is known (else [`NO_TOP`], 0, 0,
    /// 0).
    #[cfg(test)]
    pub fn fine_texels(&self) -> Vec<[f32; 4]> {
        let mut out = Vec::new();
        self.fine_texels_into(&mut out);
        out
    }

    /// [`Self::fine_texels`] written into `out`, its storage kept (the upload's staging,
    /// rain_cover_gpu.rs).
    pub fn fine_texels_into(&self, out: &mut Vec<[f32; 4]>) {
        let side = FINE_SIDE as usize;
        out.clear();
        out.resize(side * (side + 1), [0.0; 4]);
        let (mut highest, mut known) = (NO_TOP, 0usize);
        for s in self.squares.iter().flatten().filter(|s| s.height.is_some()) {
            known += 1;
            for k in 0..SUBS {
                let Some(h) = s.top(k) else { continue };
                highest = highest.max(h);
                let fx = (s.at.0 * SUB + (k % SUB as usize) as i32).rem_euclid(FINE_SIDE) as usize;
                let fy = (s.at.1 * SUB + (k / SUB as usize) as i32).rem_euclid(FINE_SIDE) as usize;
                out[fy * side + fx] = [h, s.at.0 as f32, s.at.1 as f32, mark(s.surface(k), s.stale())];
            }
        }
        out[side * side] = if known > 0 { [highest, known as f32, 0.0, 1.0] } else { [NO_TOP, 0.0, 0.0, 0.0] };
    }

    /// Bumped whenever [`CoverGrid::fine_texels`] may differ.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The squares known now.
    pub fn known(&self) -> usize {
        self.squares.iter().flatten().filter(|s| s.height.is_some()).count()
    }

    /// The edge squares now, and of them the sub-squares sampled.
    #[cfg(test)]
    pub fn edges(&self) -> (usize, usize) {
        let edges = self.squares.iter().flatten().filter(|s| s.edge);
        edges.fold((0, 0), |(n, k), s| (n + 1, k + s.sub_since.iter().filter(|t| t.is_finite()).count()))
    }

    /// Keep the ring about `eye` (game x, y): squares that left it give their slots to the
    /// ones that came in, not known.
    pub fn follow(&mut self, eye: Vec2) {
        let Some(c) = square_of(eye.x, eye.y) else { return };
        if self.centre == Some(c) {
            return;
        }
        self.centre = Some(c);
        let half = SIDE / 2;
        let mut changed = false;
        for dy in -half..SIDE - half {
            for dx in -half..SIDE - half {
                let at = (c.0 + dx, c.1 + dy);
                let s = &mut self.squares[slot(at)];
                if s.is_none_or(|s| s.at != at) {
                    changed |= s.is_some_and(|s| s.height.is_some());
                    *s = Some(Square::new(at));
                }
            }
        }
        if changed {
            self.generation += 1;
        }
    }

    /// Every square not known and never sampled (a world change).
    pub fn forget(&mut self) {
        self.squares.fill(None);
        self.centre = None;
        self.generation += 1;
    }

    /// Every square due for a sample at once, known heights kept until then.
    pub fn stale(&mut self) {
        for s in self.squares.iter_mut().flatten() {
            s.since = s.since.max(REFRESH_SECS);
            for t in s.sub_since.iter_mut().filter(|t| t.is_finite()) {
                *t = t.max(REFRESH_SECS);
            }
        }
    }

    /// `dt` seconds on; a known square turning stale changes its texels.
    pub fn age(&mut self, dt: f32) {
        if dt.is_finite() && dt > 0.0 {
            let mut turned = false;
            for s in self.squares.iter_mut().flatten() {
                let was = s.stale();
                s.since += dt;
                turned |= s.stale() != was;
                for t in &mut s.sub_since {
                    *t += dt;
                }
            }
            if turned {
                self.generation += 1;
            }
        }
    }

    /// Mark the edges: a known square whose height differs from a known neighbour's, or from one
    /// of its own sub-squares', by more than [`EDGE_STEP`].
    fn mark_edges(&mut self) {
        let mut flipped = false;
        for i in 0..SQUARES {
            let Some(s) = self.squares[i] else { continue };
            let edge = s.height.is_some_and(|h| {
                (-1..=1).any(|dy| (-1..=1).any(|dx| (dx, dy) != (0, 0) && self.square((s.at.0 + dx, s.at.1 + dy)).and_then(|n| n.height).is_some_and(|n| (n - h).abs() > EDGE_STEP)))
                    || s.subs.iter().flatten().any(|t| (t - h).abs() > EDGE_STEP)
            });
            if edge != s.edge {
                flipped = true;
                if let Some(s) = self.squares[i].as_mut() {
                    s.edge = edge;
                }
            }
        }
        if flipped {
            self.generation += 1;
        }
    }

    /// The samples to take now, at most `budget`: (slot, sub-square or `None` for the square's
    /// centre, the place). Squares never sampled nearest `eye` first, then within
    /// [`REFINE_REACH`] edge sub-squares and then the other squares' [`PROBES`] never sampled,
    /// nearest first, then those due again in the same order, oldest first.
    pub fn plan(&mut self, eye: Vec2, budget: usize) -> impl Iterator<Item = (usize, Option<usize>, Vec2)> + '_ {
        self.mark_edges();
        self.order.clear();
        let near = square_of(eye.x, eye.y);
        for (i, s) in self.squares.iter().enumerate() {
            let Some(s) = s else { continue };
            let every = if s.height.is_some() { REFRESH_SECS } else { RETRY_SECS };
            if s.since.is_infinite() {
                self.order.push((0, centre_of(s.at).distance_squared(eye), i, CENTRE));
            } else if s.since >= every {
                self.order.push((3, -s.since, i, CENTRE));
            }
            let reach = near.is_some_and(|c| (s.at.0 - c.0).abs().max((s.at.1 - c.1).abs()) <= REFINE_REACH);
            if s.height.is_none() || !reach {
                continue;
            }
            let later = u8::from(!s.edge);
            for (k, &t) in s.sub_since.iter().enumerate().filter(|(k, _)| s.edge || PROBES.contains(k)) {
                if t.is_infinite() {
                    self.order.push((1 + later, sub_centre(s.at, k).distance_squared(eye), i, k as u8));
                } else if t >= REFRESH_SECS {
                    self.order.push((4 + later, -t, i, k as u8));
                }
            }
        }
        let rank = |a: &(u8, f32, usize, u8), b: &(u8, f32, usize, u8)| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)).then(a.3.cmp(&b.3));
        if self.order.len() > budget && budget > 0 {
            self.order.select_nth_unstable_by(budget - 1, rank);
        }
        self.order.truncate(budget);
        self.order.sort_unstable_by(rank);
        let squares = &self.squares;
        self.order.iter().filter_map(move |&(.., i, k)| {
            let s = squares[i]?;
            Some(if k == CENTRE { (i, None, centre_of(s.at)) } else { (i, Some(usize::from(k)), sub_centre(s.at, usize::from(k))) })
        })
    }

    /// What the ray through slot `i`'s centre found: the surface's height and kind, or `None`. A
    /// change of more than [`MARGIN`] forgets the square's sub-squares.
    pub fn put(&mut self, i: usize, found: Option<(f32, Surface)>) {
        if let Some(Some(s)) = self.squares.get_mut(i) {
            let found = found.filter(|f| f.0.is_finite());
            let height = found.map(|f| f.0);
            let surface = found.map_or(Surface::Unknown, |f| f.1);
            let moved = match (s.height, height) {
                (Some(a), Some(b)) => (a - b).abs() > MARGIN,
                (a, b) => a.is_some() != b.is_some(),
            };
            if moved {
                s.subs = [None; SUBS];
                s.sub_surface = [Surface::Unknown; SUBS];
                s.sub_since = [f32::INFINITY; SUBS];
            }
            if s.height != height || s.surface != surface || s.stale() {
                self.generation += 1;
            }
            s.height = height;
            s.surface = surface;
            s.since = 0.0;
        }
    }

    /// What the ray through sub-square `k` of slot `i` found.
    pub fn put_sub(&mut self, i: usize, k: usize, found: Option<(f32, Surface)>) {
        if let Some(Some(s)) = self.squares.get_mut(i) {
            if k < SUBS {
                let found = found.filter(|f| f.0.is_finite());
                let height = found.map(|f| f.0);
                let surface = found.map_or(Surface::Unknown, |f| f.1);
                // Only an edge shows its sub-squares ([`Square::top`]).
                if s.edge && (s.subs[k] != height || s.sub_surface[k] != surface) {
                    self.generation += 1;
                }
                s.subs[k] = height;
                s.sub_surface[k] = surface;
                s.sub_since[k] = 0.0;
            }
        }
    }

    /// Sample at most `budget` places about `eye` (game space) with `sample` (a place to the
    /// height found there, its kind not told); the samples taken.
    #[cfg(test)]
    pub fn sample(&mut self, eye: Vec2, budget: usize, mut sample: impl FnMut(Vec2) -> Option<f32>) -> usize {
        self.sample_classed(eye, budget, |at| sample(at).map(|h| (h, Surface::Unknown)))
    }

    /// As [`CoverGrid::sample`], `sample` telling the surface's kind too.
    pub fn sample_classed(&mut self, eye: Vec2, budget: usize, mut sample: impl FnMut(Vec2) -> Option<(f32, Surface)>) -> usize {
        self.follow(eye);
        let picked: Vec<(usize, Option<usize>, Vec2)> = self.plan(eye, budget).collect();
        for &(i, k, at) in &picked {
            let found = sample(at);
            match k {
                None => self.put(i, found),
                Some(k) => self.put_sub(i, k, found),
            }
        }
        picked.len()
    }
}

/// Whether rain reaches a place, as the CPU knows it ([`RainCover::exposure`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Exposure {
    /// 1 open to the rain, 0 sheltered: the shaders' `nvf_rain_measure` x, the part of the answer
    /// not known counted as open (rain_cover_gpu.rs holds the two the same).
    pub open: f32,
    /// How far `open` can be trusted: [`CONFIDENCE_SLANT`] measured along this slant,
    /// [`CONFIDENCE_DOWN`] measured straight down with the slanted path inferred,
    /// [`CONFIDENCE_STALE`] from a stale square, 0 nothing known (then `open` is 1); between them
    /// where the layer's answer fades into the grid's.
    pub confidence: f32,
    /// The share of the answer that is known at all, 0..1, apart from how far it is trusted: 1
    /// for any measured or inferred answer (from [`CONFIDENCE_STALE`] up, as the shaders'
    /// `nvf_rain_known` takes every known texel), 0 for nothing known; between them only where the
    /// layer's line fades over a grid square not known (then the line's own share).
    pub known_share: f32,
    /// The open share over the known part alone (1 where nothing is known): what a reader with
    /// a value of its own for the unknown part blends from ([`Exposure::share`]).
    pub measured: f32,
}

impl Exposure {
    /// Nothing known: open, no confidence.
    pub const UNKNOWN: Exposure = Exposure { open: 1.0, confidence: 0.0, known_share: 0.0, measured: 1.0 };

    /// One answer `open` at `confidence`, known as far as the confidence says (any level from
    /// [`CONFIDENCE_STALE`] up whole, below it in proportion; nothing known at 0).
    pub fn new(open: f32, confidence: f32) -> Self {
        let known_share = if confidence.is_finite() { (confidence / CONFIDENCE_STALE).clamp(0.0, 1.0) } else { 0.0 };
        Exposure { open, confidence, known_share, measured: open }
    }

    /// The layer's line `line` holding `hold` (0..1) over the grid's path answer `grid` known
    /// at `sure` ([`CoverGrid::confidence`]): `open` and `confidence` faded between them as the
    /// shaders fade them; the known share and the measured open from the known parts alone, so a
    /// line over a square not known stays the line's answer where it holds and unknown where it
    /// does not (never counted as open first and as unknown again by the reader).
    pub fn blend(line: f32, hold: f32, grid: f32, sure: f32) -> Self {
        let h = if hold.is_finite() { hold.clamp(0.0, 1.0) } else { 0.0 };
        let grid_known = if sure.is_finite() { (sure / CONFIDENCE_STALE).clamp(0.0, 1.0) } else { 0.0 };
        let open = grid + (line - grid) * hold;
        let confidence = sure + (CONFIDENCE_SLANT - sure) * hold;
        let (known_share, measured) = if grid_known >= 1.0 {
            (1.0, open)
        } else {
            let k = h + (1.0 - h) * grid_known;
            (k, if k > 0.0 { (line * h + grid * (1.0 - h) * grid_known) / k } else { 1.0 })
        };
        Exposure { open, confidence, known_share, measured }
    }

    /// How far the place's shelter is known at all, 0..1 ([`Self::known_share`]; 0 for a value
    /// not finite).
    pub fn known(&self) -> f32 {
        if self.known_share.is_finite() {
            self.known_share.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// The share of the rain reaching the place for a reader that takes `unknown` where nothing
    /// is known (rain_ground.rs `open_share`, gear_wet.rs `reaching`, rain_light.rs `shelter`):
    /// the measured open over the known part, `unknown` over the rest, so a known blocked path
    /// stays blocked and the part not known counts once, at the reader's own value [design].
    pub fn share(&self, unknown: f32) -> f32 {
        let unknown = if unknown.is_finite() { unknown.clamp(0.0, 1.0) } else { 1.0 };
        if !self.measured.is_finite() {
            return unknown;
        }
        let k = self.known();
        k * self.measured.clamp(0.0, 1.0) + (1.0 - k) * unknown
    }
}

/// What the squares belong to: a change of any of these forgets them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldKey {
    pub space: Space,
    pub worldspace: u32,
    pub travel: u64,
}

/// The weather's cover (module notes).
#[derive(Resource, Default, Debug, Clone)]
pub struct RainCover {
    pub grid: CoverGrid,
    /// The wind-aligned layer (rain_cover/slant.rs).
    pub layer: SlantLayer,
    /// The second surfaces under the grid's tops (rain_cover/deep.rs).
    pub deep: Depths,
    world: Option<WorldKey>,
    /// `PhysState::refs_built` when last seen.
    built: u64,
    /// Rays cast so far, and the most squares known at once (the exit report).
    pub rays: u64,
    pub most_known: usize,
    /// The grid's highest known top ([`CoverGrid::highest`]) and the grid generation it is of:
    /// worked out once a change ([`Self::settle`]), not on every query.
    highest: (u64, Option<f32>),
    /// The ground probes (ground_probe.rs) want the grid's tops kept in dry weather too
    /// ([`Self::want_for_probes`]).
    probes_want: bool,
    /// Dry weather's rays owed ([`dry_budget`]) and the seconds left of a fill at the full budget
    /// ([`DRY_FILL_SECS`]: after a world change, or when the probes first ask).
    dry_credit: f32,
    dry_fill: f32,
}

/// Rays a second for the grid's tops in dry weather, when only the ground probes ask
/// ([`RainCover::want_for_probes`]), and the batch they are cast in [design: a twelfth of the
/// rain's 24 a frame at 60 frames; the squares' centres (58 a second due) stay fresh, the
/// sub-squares come round more slowly; one pass over the grid a batch, not a frame].
pub const DRY_RAYS_PER_SEC: f32 = 120.0;
pub const DRY_BATCH: usize = 6;
/// Seconds at the rain's full budget after a world change or the probes' first ask, so the roofs
/// about the camera are known in about half a second instead of five [design].
pub const DRY_FILL_SECS: f32 = 1.0;

/// The rays dry weather casts this frame for the probes: none until [`DRY_BATCH`] are owed at
/// [`DRY_RAYS_PER_SEC`], then the batch, one a frame at most. No more than two batches are ever
/// owed (a long frame saves up no burst); a time not finite or not positive owes nothing.
pub fn dry_budget(credit: &mut f32, dt: f32) -> usize {
    let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
    let batch = DRY_BATCH as f32;
    let owed = if credit.is_finite() { credit.max(0.0) } else { 0.0 };
    *credit = (owed + dt * DRY_RAYS_PER_SEC).min(2.0 * batch);
    if *credit >= batch {
        *credit -= batch;
        DRY_BATCH
    } else {
        0
    }
}

impl RainCover {
    /// The known surface's height over (x, y), game space: its sub-square's at an edge.
    pub fn height(&self, x: f32, y: f32) -> Option<f32> {
        self.grid.top(x, y)
    }

    /// What the known surface over (x, y), game space, is made of.
    pub fn surface(&self, x: f32, y: f32) -> Surface {
        self.grid.surface(x, y)
    }

    /// Whether a drop at `pos` (game space) is under known cover by more than [`MARGIN`].
    pub fn covers(&self, pos: Vec3) -> bool {
        if !crate::wind_field::advanced() {
            return false;
        }
        self.height(pos.x, pos.y).is_some_and(|h| pos.z < h - MARGIN)
    }

    /// Whether rain falling with `slant` (units across, Bevy x, z, per unit of fall) reaches
    /// `world` (Bevy), as rain_cover.wesl's `nvf_rain_shelter_coarse` has it without its soft
    /// edges: the wind-aligned layer's measured line where it holds, else the grid's slab test
    /// along the coarse path, faded between them. Where nothing is known: open, no confidence.
    ///
    /// The grid's highest top, which the layer's open lines need, comes from the cache
    /// [`Self::settle`] keeps; only a grid changed by hand since (the tests) is walked again, and
    /// only where an open line asks.
    pub fn exposure(&self, world: Vec3, slant: Vec2) -> Exposure {
        if !world.is_finite() || !slant.is_finite() {
            return Exposure::UNKNOWN;
        }
        let (line, hold) = self.layer.answer(world, slant, || self.highest());
        if hold >= 1.0 {
            return Exposure::new(line, CONFIDENCE_SLANT);
        }
        let at = Vec2::new(world.x, -world.z);
        let open = self.grid_open(world, slant);
        let sure = self.grid.confidence(at.x, at.y, slant);
        Exposure::blend(line, hold, open, sure)
    }

    /// As [`Self::exposure`] for a place at any height, the one answer actors, effects and sound
    /// share (rain_cover.wesl `nvf_rain_shelter_level`, the fine path, without its soft edges): the
    /// wind-aligned layer's measured line where it holds (a line's first hit is the rain's own stop,
    /// so it is right at every level); else the path upwind over the grid, each place's slab running
    /// from its measured underside up to its top where a second-surface column holds one (all the way
    /// down for a solid column), else [`SLAB`] under the top. So on a deck: open; on the road under
    /// it: sheltered, wetted only where the slant carries the rain in under the rim before the path
    /// would have to pass the deck's body; beside it: open. Confidence and the known share as
    /// [`Self::exposure`]'s (from the grid and the layer). A place [`deep::GAP`] or more under its
    /// top whose column is not held asks for it (measured in later frames, Advanced weather only).
    // The consumers (ground, gear, impacts, sound) are wired to it by the phase lead.
    pub fn exposure_at_level(&self, world: Vec3, slant: Vec2) -> Exposure {
        if !world.is_finite() || !slant.is_finite() {
            return Exposure::UNKNOWN;
        }
        let at = Vec2::new(world.x, -world.z);
        self.ask_below(at, world.y);
        let (line, hold) = self.layer.answer(world, slant, || self.highest());
        if hold >= 1.0 {
            return Exposure::new(line, CONFIDENCE_SLANT);
        }
        let open = self.level_open(world, slant);
        let sure = self.grid.confidence(at.x, at.y, slant);
        Exposure::blend(line, hold, open, sure)
    }

    /// What receives the rain falling down the column of Bevy place `world`: the lower floor where
    /// `world` lies under a measured second level's slab (by more than [`MARGIN`]), else the grid's
    /// top; its height (game z, Bevy y) and kind. `None` where nothing is known (rain_cover.wesl
    /// `nvf_rain_receiver`). Asks as [`Self::exposure_at_level`] does.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn receiver_at(&self, world: Vec3) -> Option<(f32, Surface)> {
        if !world.is_finite() {
            return None;
        }
        let (x, y) = (world.x, -world.z);
        let top = self.grid.top(x, y)?;
        self.ask_below(Vec2::new(x, y), world.y);
        if let Some(Under::Gap { under, floor, surface }) = self.deep.under(&self.grid, x, y) {
            if world.y < under - MARGIN {
                return Some((floor, surface));
            }
        }
        Some((top, self.grid.surface(x, y)))
    }

    /// What lies under the known top over game (x, y), as measured under that top; `None` where no
    /// column holds an answer (then the grid's [`SLAB`] stands).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn under(&self, x: f32, y: f32) -> Option<Under> {
        self.deep.under(&self.grid, x, y)
    }

    /// A place at game height `z` over game `at`, [`deep::GAP`] or more under its known top, asks for
    /// its column; nothing with Advanced weather off.
    fn ask_below(&self, at: Vec2, z: f32) {
        if crate::wind_field::advanced() && self.grid.top(at.x, at.y).is_some_and(|top| z < top - deep::GAP) {
            self.deep.ask(at.x, at.y, z);
        }
    }

    /// The bottom of the slab under the known top `top` over game place `g` for a slanted path: the
    /// measured underside (no thinner than [`deep::THIN`]; a solid column all the way down), else
    /// [`SLAB`] under the top.
    fn slab_bottom(&self, g: Vec2, top: f32) -> f32 {
        match self.deep.under(&self.grid, g.x, g.y) {
            Some(Under::Solid) => NO_TOP,
            Some(Under::Gap { under, .. }) => under.min(top - deep::THIN),
            None => top - SLAB,
        }
    }

    /// The grid's level-aware slab test along the fine path (rain_cover.wesl `nvf_rain_path_level`
    /// with hard edges; 1 open, 0 shut).
    fn level_open(&self, world: Vec3, slant: Vec2) -> f32 {
        let Some(highest) = self.highest() else { return 1.0 };
        let highest = highest - MARGIN;
        let start = Vec2::new(world.x, -world.z);
        let blocks = |g: Vec2, lo: f32, hi: f32| self.grid.top(g.x, g.y).is_some_and(|top| hi.min(top - MARGIN) > lo.max(self.slab_bottom(g, top)));
        let s = slant.length();
        let leans = s > 1.0e-4;
        let way = if leans { Vec2::new(-slant.x, slant.y) / s } else { Vec2::ZERO };
        let rise = 1.0 / s.max(1.0e-4);
        let (mut gone, mut stride) = (0.5 * PATH_STEP, PATH_STEP);
        let mut hi = world.y + if leans { gone * rise } else { FAR };
        let mut shut = blocks(start, world.y, hi);
        for k in 1..PATH_STEPS {
            let lo = hi;
            if lo > highest || shut {
                break;
            }
            hi = world.y + (gone + stride) * rise;
            shut = blocks(start + way * (gone + 0.5 * stride), lo, hi);
            gone += stride;
            if k >= PATH_EVEN {
                stride *= PATH_GROW;
            }
        }
        if shut {
            0.0
        } else {
            1.0
        }
    }

    /// The grid's highest known top: the cached one while the grid is as it was when cached.
    pub fn highest(&self) -> Option<f32> {
        if self.highest.0 == self.grid.generation() {
            self.highest.1
        } else {
            self.grid.highest()
        }
    }

    /// The cached highest top made current: one walk of the grid a change, none while it stays.
    fn settle(&mut self) {
        let generation = self.grid.generation();
        if self.highest.0 != generation {
            self.highest = (generation, self.grid.highest());
        }
    }

    /// Whether the cache holds the grid's present highest top (for the tests).
    #[cfg(test)]
    fn settled(&self) -> bool {
        self.highest.0 == self.grid.generation()
    }

    /// The grid's slab test along the coarse path (1 open, 0 shut).
    fn grid_open(&self, world: Vec3, slant: Vec2) -> f32 {
        let at = Vec2::new(world.x, -world.z);
        let blocks = |g: Vec2, lo: f32, hi: f32| self.grid.top(g.x, g.y).is_some_and(|top| hi.min(top - MARGIN) > lo.max(top - SLAB));
        let s = slant.length();
        if s <= 1.0e-4 {
            return if blocks(at, world.y, f32::INFINITY) { 0.0 } else { 1.0 };
        }
        let way = Vec2::new(-slant.x, slant.y) / s;
        let (mut gone, mut stride) = (0.5 * FINE, FINE);
        let mut hi = world.y + gone / s;
        let mut shut = blocks(at, world.y, hi);
        for _ in 1..9 {
            if shut {
                break;
            }
            let lo = hi;
            hi = world.y + (gone + stride) / s;
            shut = blocks(at + way * (gone + 0.5 * stride), lo, hi);
            gone += stride;
            stride *= 1.5;
        }
        if shut {
            0.0
        } else {
            1.0
        }
    }

    /// Take this frame's world: another one forgets the squares and the lines, streamed
    /// collision makes them due again.
    pub fn observe(&mut self, world: WorldKey, built: u64) {
        if self.world != Some(world) {
            if self.world.is_some() {
                info!("rain cover: the world changed: every square forgotten");
            }
            self.grid.forget();
            self.layer.forget();
            self.deep.forget();
            self.world = Some(world);
            self.built = built;
            self.dry_fill = DRY_FILL_SECS;
        } else if built != self.built {
            self.built = built;
            self.grid.stale();
            self.layer.stale();
            self.deep.stale();
        }
        self.settle();
    }

    /// Forget everything (no physics, Advanced weather off); nothing changes, and nothing is
    /// walked, when nothing is held (squares are made only by [`CoverGrid::follow`], which sets
    /// the grid's centre, and [`CoverGrid::forget`] clears it).
    pub fn clear(&mut self) {
        if self.world.is_some() || self.grid.centre.is_some() {
            self.grid.forget();
        }
        self.layer.forget();
        self.deep.forget();
        self.world = None;
        self.settle();
    }

    /// `dt` seconds on.
    pub fn age(&mut self, dt: f32) {
        self.grid.age(dt);
        self.layer.age(dt);
        self.deep.age(dt);
        self.settle();
    }

    /// One frame's rays about game `eye` for rain of `slant` (Bevy x, z per unit of fall): the
    /// layer's share first ([`SLANT_RAYS`]), the second surfaces' ([`deep::DEEP_RAYS`], only
    /// columns due), the grid's, then the layer takes what is left; [`RAYS_PER_FRAME`] in all at
    /// most. After the grid's rays the columns its changes voided are dropped and the new ambiguous
    /// ones flagged. `cast` is a segment's start and end (game space) to its first hit's height and
    /// kind. The rays cast.
    pub fn sample(&mut self, eye: Vec3, slant: Vec2, mut cast: impl FnMut(Vec3, Vec3) -> Option<(f32, Surface)>) -> usize {
        self.layer.steer(slant, eye);
        let mut rays = self.layer.sample(eye, SLANT_RAYS.min(RAYS_PER_FRAME), |a, b| cast(a, b).map(|f| f.0));
        rays += self.deep.sample(&self.grid, eye, deep::DEEP_RAYS.min(RAYS_PER_FRAME - rays), &mut cast);
        rays += self.grid.sample_classed(eye.truncate(), RAYS_PER_FRAME - rays, |at| cast(at.extend(eye.z + RAY_RISE), at.extend(eye.z - RAY_DROP)));
        self.deep.refresh(&self.grid, eye);
        rays += self.layer.sample(eye, RAYS_PER_FRAME - rays, |a, b| cast(a, b).map(|f| f.0));
        self.settle();
        rays
    }

    /// Whether the ground probes ask for the tops in dry weather.
    pub fn probes_want(&self) -> bool {
        self.probes_want
    }

    /// The ground probes (ground_probe.rs) ask for the grid's tops in dry weather too, or stop
    /// asking: [`update_cover`] then keeps the squares sampled on [`dry_budget`]'s rays while no
    /// rain falls and the ground is dry. A first ask fills at the full budget for
    /// [`DRY_FILL_SECS`]. Nothing else changes; without the ask the cover is sampled exactly as
    /// before.
    pub fn want_for_probes(&mut self, want: bool) {
        if want && !self.probes_want {
            self.dry_fill = DRY_FILL_SECS;
            self.dry_credit = 0.0;
        }
        self.probes_want = want;
    }

    /// The rays of a dry frame of `dt` seconds for the probes: the full budget while a fill
    /// lasts, else [`dry_budget`]'s; none when the probes do not ask.
    fn dry_rays(&mut self, dt: f32) -> usize {
        if !self.probes_want {
            return 0;
        }
        if self.dry_fill > 0.0 {
            self.dry_fill -= if dt.is_finite() { dt.max(0.0) } else { 0.0 };
            return RAYS_PER_FRAME;
        }
        dry_budget(&mut self.dry_credit, dt)
    }

    /// A dry frame's rays about game `eye` for the ground probes: the grid's tops only, at most
    /// `budget` (never more than [`RAYS_PER_FRAME`]), in [`CoverGrid::plan`]'s own order. The
    /// wind-aligned layer and the second surfaces are not cast (no rain leans, nothing is wetted);
    /// the columns a changed top voids are dropped as after any grid sample. The rays cast.
    pub fn sample_tops(&mut self, eye: Vec3, budget: usize, mut cast: impl FnMut(Vec3, Vec3) -> Option<(f32, Surface)>) -> usize {
        let rays = self.grid.sample_classed(eye.truncate(), budget.min(RAYS_PER_FRAME), |at| cast(at.extend(eye.z + RAY_RISE), at.extend(eye.z - RAY_DROP)));
        self.deep.refresh(&self.grid, eye);
        self.settle();
        rays
    }

    /// The whole cover texture as rain_cover_gpu.rs writes it: the grid's rows, then the layer's
    /// ([`TEXTURE_WIDTH`] x [`TEXTURE_HEIGHT`]).
    #[cfg(test)]
    pub fn texels(&self) -> Vec<[f32; 4]> {
        let mut out = self.grid.fine_texels();
        out.resize((TEXTURE_WIDTH * TEXTURE_HEIGHT) as usize, [0.0; 4]);
        let wide = (SLANT_SIDE + 1) as usize;
        for (k, t) in self.layer.texels().into_iter().enumerate() {
            out[(SLANT_ROW as usize + k / wide) * TEXTURE_WIDTH as usize + k % wide] = t;
        }
        let start = (DEEP_ROW * TEXTURE_WIDTH) as usize;
        for (k, t) in self.deep.texels().into_iter().enumerate() {
            out[start + k] = t;
        }
        out
    }
}

/// The surface a ray's hit gives: its height and kind; none when the ray began inside something.
fn surface(hit: Option<fnv_phys::RayHit>) -> Option<(f32, Surface)> {
    hit.filter(|h| h.distance > INSIDE && h.point[2].is_finite()).map(|h| (h.point[2], Surface::of_hit(&h)))
}

/// The rain's slant now (Bevy x, z across per unit of fall), as the streaks and the impacts lean
/// (rain_streaks.rs `streak_velocity`).
pub fn rain_slant(sky: &crate::sky::SkyState, wind: Option<&crate::wind_field::WindState>) -> Vec2 {
    let storm = wind.map_or(0.0, crate::wind_field::WindState::storm);
    let fall = crate::rain_streaks::storm_fall_speed(crate::rain_haze::sky_fall(sky).speed.max(crate::rain_haze::RAIN_FALL_SPEED), storm);
    let air = wind.map_or(Vec2::ZERO, crate::wind_field::WindState::velocity);
    let v = crate::rain_streaks::streak_velocity(air, fall);
    if v.y < -1.0 {
        Vec2::new(v.x, v.z) / -v.y
    } else {
        Vec2::ZERO
    }
}

/// The one slant every local shelter query takes [design]: this module's rays (the layer's
/// lines), the wet ground (rain_ground.rs's map and rain_wet.wesl through `RainWet::air`), the gear
/// (gear_wet.rs) and, through [`rain_slant`], the impacts, so a place the streaks pass by is a
/// place none of them call wet. Without a sky: straight down. The distant shafts keep their own
/// lean (rain_haze.rs `RainField::slant`, the full wind over the haze's fall).
pub fn local_slant(sky: Option<&crate::sky::SkyState>, wind: Option<&crate::wind_field::WindState>) -> Vec2 {
    sky.map_or(Vec2::ZERO, |s| rain_slant(s, wind))
}

/// Sample the squares and the lines about the camera while the weather's precipitation falls
/// outdoors or the ground is wet from it; with Advanced weather off, nothing is held.
#[allow(clippy::type_complexity)]
pub fn update_cover(
    mut cover: ResMut<RainCover>,
    phys: Option<ResMut<PhysState>>,
    (fx, sky, wetness, wind): (Option<Res<crate::weather_fx::WeatherFx>>, Option<Res<crate::sky::SkyState>>, Option<Res<crate::rain_wet::RainWetness>>, Option<Res<crate::wind_field::WindState>>),
    camera: Query<&Transform, crate::fly::WorldCamera>,
    time: Res<Time>,
) {
    let cover = &mut *cover;
    // Nothing asks for the roofs then: nothing kept, nothing aged, no texture written again.
    let (Some(mut phys), true) = (phys, crate::wind_field::advanced()) else {
        cover.clear();
        return;
    };
    cover.observe(WorldKey { space: phys.space, worldspace: phys.worldspace, travel: phys.travel_serial }, phys.refs_built);
    cover.age(time.delta_secs());
    // The weather's own drops, or any rain or snow (a Rainy weather without a model, its rain
    // drawn as streaks: rain_streaks.rs).
    let sky = sky.as_deref();
    let streaks = sky.is_some_and(|s| crate::rain_haze::sky_fall(s).intensity > 0.0);
    // And while the ground is still wet after it (rain_wet.rs): what lies under a roof stays dry.
    let wet = wetness.is_some_and(|w| w.shows());
    let outdoors = sky.is_some_and(|s| s.interior.is_none());
    let falling = (fx.is_some_and(|f| f.precipitation_falls()) || streaks || wet) && outdoors;
    let Ok(cam) = camera.single() else { return };
    // Dry weather: only when the ground probes ask (ground_probe.rs), and then the tops alone on
    // a small budget; without the ask, nothing (as before the probes).
    let dry = !falling && outdoors && cover.probes_want();
    // A step still running off the frame's chain: no wait, no ray this frame.
    if !(falling || dry) || phys.world.pending() {
        return;
    }
    let budget = if falling { RAYS_PER_FRAME } else { cover.dry_rays(time.delta_secs()) };
    if budget == 0 {
        return;
    }
    let eye = bevy_to_game(cam.translation);
    let filter = fnv_phys::Filter { no_actors: true, no_dynamic: true, exclude_layers: fnv_phys::layers::melee_ignores(), ..Default::default() };
    let cast = |from: Vec3, to: Vec3| {
        // A cell not loaded yet has no collision to find: not known, tried again later.
        if !phys.ready_at(from.to_array()) || !phys.ready_at(to.to_array()) {
            return None;
        }
        let d = to - from;
        surface(phys.ray(from.to_array(), d.normalize_or_zero().to_array(), d.length(), filter.clone()))
    };
    let rays = if falling { cover.sample(eye, local_slant(sky, wind.as_deref()), cast) } else { cover.sample_tops(eye, budget, cast) };
    cover.rays += rays as u64;
    cover.most_known = cover.most_known.max(cover.grid.known());
}

pub struct RainCoverPlugin;

impl Plugin for RainCoverPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<RainCover>().add_systems(
            Update,
            update_cover.after(nvf_play::PlaySet::Physics).before(crate::particles::simulate).run_if(nvf_play::photo_mode::view_live),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(travel: u64) -> WorldKey {
        WorldKey { space: Space::Exterior, worldspace: 0xDA726, travel }
    }

    /// Fills the grid about `eye` with `ground` everywhere and `roof` over the places whose
    /// x lies in `roofed` (each sample's own place: squares' centres and sub-squares').
    fn fill(grid: &mut CoverGrid, eye: Vec2, ground: f32, roof: (f32, std::ops::Range<f32>)) {
        for _ in 0..SQUARES * 2 {
            grid.sample(eye, RAYS_PER_FRAME, |at| Some(if roof.1.contains(&at.x) { roof.0 } else { ground }));
        }
    }

    #[test]
    fn the_ring_wraps_and_forgets_what_it_left() {
        let mut g = CoverGrid::default();
        let eye = Vec2::new(-70.0, 300.0);
        fill(&mut g, eye, 10.0, (0.0, 0.0..0.0));
        assert_eq!(g.known(), SQUARES);
        assert_eq!(g.height(-70.0, 300.0), Some(10.0));
        // Across the lattice's origin and its negative side the same way.
        assert_eq!(g.height(-1000.0, -1000.0), Some(10.0));
        assert_eq!(g.top(-1000.0, -1000.0), Some(10.0));
        // Beyond the ring: not known, though its slot is.
        assert_eq!(g.height(-70.0 + SQUARE * SIDE as f32, 300.0), None);
        assert_eq!(g.top(-70.0 + SQUARE * SIDE as f32, 300.0), None);
        // Moved five squares east: the five columns left behind are new squares, not known;
        // the rest keep their heights.
        let east = eye + Vec2::new(SQUARE * 5.0, 0.0);
        let before = g.generation();
        g.follow(east);
        assert!(g.generation() > before, "the texels change");
        assert_eq!(g.known(), SQUARES - 5 * SIDE as usize);
        assert_eq!(g.height(east.x, east.y), Some(10.0));
        assert_eq!(g.height(east.x + SQUARE * 11.0, east.y), None, "a new square");
        assert_eq!(g.height(eye.x - SQUARE * 12.0, eye.y), None, "left behind");
        assert_eq!(g.height(f32::NAN, 0.0), None);
        assert_eq!(g.top(f32::INFINITY, 0.0), None);
    }

    /// A teleport far away (negative coordinates) leaves nothing of the old place: every slot
    /// holds a new square, and the old place's heights are not read at the new one's slots.
    #[test]
    fn a_teleport_keeps_no_stale_square() {
        let mut g = CoverGrid::default();
        fill(&mut g, Vec2::new(500.0, 500.0), 900.0, (0.0, 0.0..0.0));
        let far = Vec2::new(-81_237.0, -40_001.0);
        g.follow(far);
        assert_eq!(g.known(), 0);
        assert!(g.fine_texels().iter().all(|t| t[3] == 0.0), "nothing known: every texel empty, the summary too");
        // The same slot as an old square: not that square's height.
        let old = Vec2::new(500.0 + SQUARE * SIDE as f32 * 3.0, 500.0);
        assert_eq!(g.top(old.x, old.y), None);
        fill(&mut g, far, -300.0, (0.0, 0.0..0.0));
        assert_eq!(g.top(far.x, far.y), Some(-300.0));
        assert_eq!(g.top(far.x - SQUARE * 11.5, far.y - SQUARE * 11.5), Some(-300.0));
    }

    #[test]
    fn rays_are_budgeted_nearest_first_then_oldest() {
        let mut g = CoverGrid::default();
        let eye = Vec2::new(64.0, 64.0);
        let mut seen = Vec::new();
        assert_eq!(g.sample(eye, RAYS_PER_FRAME, |at| {
            seen.push(at);
            Some(0.0)
        }), RAYS_PER_FRAME);
        // The first rays are the camera's square and its nearest neighbours.
        assert_eq!(seen[0], Vec2::new(64.0, 64.0));
        assert!(seen.iter().all(|at| at.distance(eye) <= SQUARE * 3.0), "{seen:?}");
        assert!(seen.windows(2).all(|w| w[0].distance(eye) <= w[1].distance(eye)), "{seen:?}");
        // The whole grid in its share of frames, never more than the budget a frame.
        let mut frames = 1;
        while g.known() < SQUARES {
            assert!(g.sample(eye, RAYS_PER_FRAME, |_| Some(0.0)) <= RAYS_PER_FRAME);
            frames += 1;
        }
        assert_eq!(frames, SQUARES.div_ceil(RAYS_PER_FRAME));
        // Flat: no edges, the probes about the camera, then nothing due, no rays, and the texture as
        // it was. Then the refresh, oldest first, within the budget.
        assert_eq!(g.edges(), (0, 0));
        let before = g.generation();
        let probes: usize = std::iter::from_fn(|| Some(g.sample(eye, RAYS_PER_FRAME, |_| Some(0.0))).filter(|n| *n > 0)).sum();
        assert_eq!(probes, ((2 * REFINE_REACH + 1) * (2 * REFINE_REACH + 1)) as usize * PROBES.len());
        assert_eq!(g.generation(), before);
        g.age(REFRESH_SECS);
        assert_eq!(g.sample(eye, RAYS_PER_FRAME, |_| Some(0.0)), RAYS_PER_FRAME);
    }

    #[test]
    fn not_known_squares_draw_and_are_tried_again() {
        let mut g = CoverGrid::default();
        let eye = Vec2::ZERO;
        fill(&mut g, eye, 0.0, (0.0, 0.0..0.0));
        // A cell not loaded, a ray from inside something, no hit: not known.
        g.forget();
        for _ in 0..SQUARES {
            g.sample(eye, RAYS_PER_FRAME, |_| None);
        }
        assert_eq!(g.known(), 0);
        assert_eq!(g.sample(eye, RAYS_PER_FRAME, |_| Some(5.0)), 0, "not before the retry");
        g.age(RETRY_SECS);
        assert_eq!(g.sample(eye, RAYS_PER_FRAME, |_| Some(5.0)), RAYS_PER_FRAME);
        let hit = |distance: f32, z: f32| fnv_phys::RayHit { owner: fnv_phys::Owner::Terrain { x: 0, y: 0 }, distance, point: [0.0, 0.0, z], normal: [0.0, 0.0, 1.0], material: None, shell: 0.0 };
        assert_eq!(surface(Some(hit(400.0, 120.0))), Some((120.0, Surface::Absorbent)), "the landscape is soil");
        assert_eq!(surface(Some(hit(0.0, 6000.0))), None, "began inside");
        assert_eq!(surface(Some(hit(400.0, f32::NAN))), None);
        assert_eq!(surface(None), None);
    }

    #[test]
    fn a_world_change_forgets_and_streaming_refreshes() {
        let mut c = RainCover::default();
        c.observe(key(1), 7);
        fill(&mut c.grid, Vec2::ZERO, 3.0, (0.0, 0.0..0.0));
        assert_eq!(c.grid.known(), SQUARES);
        // Collision streamed in: heights kept, every square due again.
        c.observe(key(1), 9);
        assert_eq!(c.height(0.0, 0.0), Some(3.0));
        assert_eq!(c.grid.sample(Vec2::ZERO, RAYS_PER_FRAME, |_| Some(4.0)), RAYS_PER_FRAME);
        // A travel, another worldspace, an interior: nothing known.
        for k in [key(2), WorldKey { worldspace: 1, ..key(2) }, WorldKey { space: Space::Interior(0x1234), ..key(2) }] {
            fill(&mut c.grid, Vec2::ZERO, 3.0, (0.0, 0.0..0.0));
            let before = c.grid.generation();
            c.observe(k, 9);
            assert_eq!(c.grid.known(), 0, "{k:?}");
            assert!(c.grid.generation() > before, "the texture is written again");
            assert_eq!(c.height(0.0, 0.0), None);
        }
    }

    /// The fine texels hold every sub-square's top at (game x, y in FINE steps) modulo
    /// FINE_SIDE, with its square's place, and the summary the highest top.
    #[test]
    fn the_fine_texels_hold_each_sub_square_at_its_place() {
        let mut g = CoverGrid::default();
        let eye = Vec2::new(-700.0, 1300.0);
        fill(&mut g, eye, 50.0, (300.0, -900.0..-500.0));
        let texels = g.fine_texels();
        assert_eq!(texels.len(), (TEXTURE_WIDTH * GRID_ROWS) as usize);
        for (x, y) in [(-700.0, 1300.0), (-2000.0, 100.0), (-899.0, 1300.0), (-501.0, 1290.0), (-490.0, 1290.0), (-905.0, 1310.0)] {
            let at = square_of(x, y).unwrap();
            let (fx, fy) = (((x / FINE).floor() as i32).rem_euclid(FINE_SIDE), ((y / FINE).floor() as i32).rem_euclid(FINE_SIDE));
            let t = texels[(fy * FINE_SIDE + fx) as usize];
            assert_eq!((t[1], t[2], t[3]), (at.0 as f32, at.1 as f32, 1.0), "{x} {y}");
            assert_eq!(Some(t[0]), g.top(x, y), "{x} {y}");
        }
        let summary = texels[(FINE_SIDE * FINE_SIDE) as usize];
        assert_eq!((summary[0], summary[1], summary[3]), (300.0, SQUARES as f32, 1.0));
    }

    /// An eave's rim inside a square: one sample a square has it wrong by up to half a square;
    /// the edge's sub-squares put it right to half a sub-square, within the ray budget, and
    /// flat squares get no extra rays.
    #[test]
    fn an_edge_is_refined_within_the_budget() {
        let mut g = CoverGrid::default();
        let eye = Vec2::new(10.0, 10.0);
        // A roof at 300 over x in [0, 200): its rim lies inside the square [128, 256).
        let at = |p: Vec2| if (0.0..200.0).contains(&p.x) && (-300.0..300.0).contains(&p.y) { Some(300.0) } else { Some(0.0) };
        let mut frames = 0;
        let mut rays = 0;
        loop {
            let n = g.sample(eye, RAYS_PER_FRAME, at);
            assert!(n <= RAYS_PER_FRAME);
            rays += n;
            frames += 1;
            if n == 0 || frames > 2000 {
                break;
            }
        }
        // Coarse: the square's centre (192) is under the roof, so it says roofed at 220.
        assert_eq!(g.height(220.0, 10.0), Some(300.0));
        // Refined: the sub-squares say open past the rim, roofed before it.
        assert_eq!(g.top(220.0, 10.0), Some(0.0));
        assert_eq!(g.top(180.0, 10.0), Some(300.0));
        assert_eq!(g.top(-10.0, 10.0), Some(0.0));
        let (edges, subs) = g.edges();
        assert!(edges > 0 && subs == edges * SUBS, "{edges} {subs}");
        let probes: usize = g.squares.iter().flatten().filter(|s| !s.edge).map(|s| s.sub_since.iter().filter(|t| t.is_finite()).count()).sum();
        assert!(probes <= SQUARES * PROBES.len());
        assert_eq!(rays, SQUARES + subs + probes, "one ray a square, sixteen an edge square, the probes, nothing else");
        assert!(edges < SQUARES / 8, "only about the roof: {edges}");
        // Nothing due: no more rays; a refresh resamples within the budget.
        assert_eq!(g.sample(eye, RAYS_PER_FRAME, at), 0);
        g.age(REFRESH_SECS);
        assert_eq!(g.sample(eye, RAYS_PER_FRAME, at), RAYS_PER_FRAME);
    }

    /// An awning no square's centre lies under is found by the probes, along either axis.
    #[test]
    fn a_narrow_roof_between_the_centres_is_found() {
        for along_x in [false, true] {
            let mut g = CoverGrid::default();
            let eye = Vec2::new(10.0, 10.0);
            for _ in 0..SQUARES {
                g.sample(eye, RAYS_PER_FRAME, |p| Some(if (0.0..32.0).contains(&if along_x { p.y } else { p.x }) { 300.0 } else { 0.0 }));
            }
            let at = |across: f32, along: f32| if along_x { g.top(along, across) } else { g.top(across, along) };
            for along in [-600.0, -40.0, 10.0, 500.0] {
                assert_eq!((at(16.0, along), at(48.0, along), at(-16.0, along)), (Some(300.0), Some(0.0), Some(0.0)), "{along_x} {along}");
            }
        }
    }

    /// Edges beyond the refinement's reach keep one sample.
    #[test]
    fn far_edges_are_not_refined() {
        let mut g = CoverGrid::default();
        let eye = Vec2::new(10.0, 10.0);
        let far = SQUARE * (REFINE_REACH as f32 + 0.5);
        fill(&mut g, eye, 0.0, (500.0, far..far + SQUARE * 0.6));
        assert!(g.edges().0 > 0);
        assert!(g.squares.iter().flatten().filter(|s| s.edge).all(|s| {
            let c = square_of(eye.x, eye.y).unwrap();
            let reach = (s.at.0 - c.0).abs().max((s.at.1 - c.1).abs()) <= REFINE_REACH;
            reach || s.sub_since.iter().all(|t| t.is_infinite())
        }));
    }

    /// A square whose height changed (a door opened) forgets its sub-squares.
    #[test]
    fn a_changed_square_forgets_its_sub_squares() {
        let mut g = CoverGrid::default();
        let eye = Vec2::new(10.0, 10.0);
        fill(&mut g, eye, 0.0, (300.0, 0.0..200.0));
        let i = slot(square_of(192.0, 10.0).unwrap());
        assert!(g.squares[i].unwrap().subs.iter().all(Option::is_some));
        g.put(i, Some((0.0, Surface::Unknown)));
        assert!(g.squares[i].unwrap().subs.iter().all(Option::is_none));
    }

    /// A roof over x 0..256 at 400, ground at 0: a drop under it goes, one beside it and
    /// one over the roof stay, and nothing over a square not known goes.
    #[test]
    fn a_drop_under_a_roof_goes_and_beside_it_stays() {
        let mut c = RainCover::default();
        c.observe(key(1), 0);
        fill(&mut c.grid, Vec2::ZERO, 0.0, (400.0, 0.0..256.0));
        assert!(c.covers(Vec3::new(100.0, 40.0, 200.0)), "under the roof");
        assert!(!c.covers(Vec3::new(100.0, 40.0, 450.0)), "over the roof");
        assert!(!c.covers(Vec3::new(-100.0, 40.0, 200.0)), "beside it");
        assert!(!c.covers(Vec3::new(-100.0, 40.0, -MARGIN + 1.0)), "at the ground");
        assert!(c.covers(Vec3::new(-100.0, 40.0, -MARGIN - 1.0)), "below the ground");
        assert!(!c.covers(Vec3::new(5000.0, 40.0, -900.0)), "not known: drawn");
    }

    #[test]
    fn surfaces_follow_the_havok_material() {
        for (code, kind) in [(0, Surface::Hard), (2, Surface::Absorbent), (3, Surface::Hard), (4, Surface::Absorbent), (5, Surface::Metal), (7, Surface::Unknown), (8, Surface::Unknown), (9, Surface::Hard), (11, Surface::Metal), (17, Surface::Metal), (18, Surface::Absorbent), (19, Surface::Hard), (20, Surface::Metal), (34, Surface::Absorbent)] {
            assert_eq!(Surface::of_havok(code), kind, "{code}");
        }
        let hit = |owner, material| fnv_phys::RayHit { owner, distance: 50.0, point: [0.0, 0.0, 1.0], normal: [0.0, 0.0, 1.0], material, shell: 0.0 };
        let placed = fnv_phys::Owner::Ref { form_id: 0x1234, object: 0, layer: 1 };
        assert_eq!(Surface::of_hit(&hit(placed, None)), Surface::Unknown, "no material: today's look");
        assert_eq!(Surface::of_hit(&hit(placed, Some(0))), Surface::Hard);
        assert_eq!(Surface::of_hit(&hit(placed, Some(5))), Surface::Metal);
        assert_eq!(Surface::of_hit(&hit(fnv_phys::Owner::Terrain { x: 1, y: 2 }, Some(5))), Surface::Absorbent);
        // The mark: known above a half however it is set; the class and staleness apart.
        for s in [Surface::Unknown, Surface::Absorbent, Surface::Hard, Surface::Metal] {
            for stale in [false, true] {
                let m = mark(s, stale);
                assert!(m > 0.5);
                let code = m as u32 - 1;
                assert_eq!((code % 4, code >= 4), (s.code(), stale), "{s:?} {stale}");
            }
        }
        assert_eq!((mark(Surface::Unknown, false), mark(Surface::Hard, true), mark(Surface::Metal, true)), (1.0, 7.0, 8.0));
    }

    /// The grid's texels and its answers carry each sample's kind, a sub-square's at an edge.
    #[test]
    fn the_grid_keeps_what_each_ray_hit() {
        let mut g = CoverGrid::default();
        let eye = Vec2::new(10.0, 10.0);
        // A metal roof at 300 over x in [0, 200), soil elsewhere.
        for _ in 0..SQUARES * 3 {
            if g.sample_classed(eye, RAYS_PER_FRAME, |p| Some(if (0.0..200.0).contains(&p.x) && (-300.0..300.0).contains(&p.y) { (300.0, Surface::Hard) } else { (0.0, Surface::Absorbent) })) == 0 {
                break;
            }
        }
        assert_eq!((g.top(180.0, 10.0), g.surface(180.0, 10.0)), (Some(300.0), Surface::Hard));
        assert_eq!((g.top(220.0, 10.0), g.surface(220.0, 10.0)), (Some(0.0), Surface::Absorbent), "past the rim, by the sub-square");
        assert_eq!(g.surface(9000.0, 0.0), Surface::Unknown);
        let texels = g.fine_texels();
        let at = |x: f32, y: f32| texels[(((y / FINE).floor() as i32).rem_euclid(FINE_SIDE) * FINE_SIDE + ((x / FINE).floor() as i32).rem_euclid(FINE_SIDE)) as usize];
        assert_eq!(at(180.0, 10.0)[3], mark(Surface::Hard, false));
        assert_eq!(at(-500.0, 10.0)[3], mark(Surface::Absorbent, false));
        assert_eq!(g.highest(), Some(300.0));
    }

    /// A known square not sampled for STALE_SECS is stale: its texels say so (written again
    /// once), the confidence drops, and a fresh sample restores both.
    #[test]
    fn a_stale_square_is_marked_and_trusted_less() {
        let mut c = RainCover::default();
        c.observe(key(1), 0);
        fill(&mut c.grid, Vec2::ZERO, 0.0, (0.0, 0.0..0.0));
        let here = Vec3::new(10.0, 50.0, -10.0);
        assert_eq!(c.exposure(here, Vec2::ZERO), Exposure::new(1.0, CONFIDENCE_SLANT), "straight rain, measured along it");
        assert_eq!(c.exposure(here, Vec2::new(0.5, 0.0)).confidence, CONFIDENCE_DOWN, "slanted: inferred");
        assert_eq!(c.exposure(Vec3::new(9000.0, 0.0, 0.0), Vec2::ZERO), Exposure::UNKNOWN);
        let before = c.grid.generation();
        c.age(STALE_SECS * 0.5);
        assert_eq!(c.grid.generation(), before, "not yet");
        c.age(STALE_SECS * 0.6);
        assert_eq!(c.grid.generation(), before + 1, "turned stale: written once");
        c.age(1.0);
        assert_eq!(c.grid.generation(), before + 1);
        assert_eq!(c.exposure(here, Vec2::ZERO).confidence, CONFIDENCE_STALE);
        assert!(c.grid.fine_texels().iter().take((FINE_SIDE * FINE_SIDE) as usize).all(|t| t[3] == mark(Surface::Unknown, true)));
        c.grid.sample(Vec2::ZERO, SQUARES, |_| Some(0.0));
        assert_eq!(c.exposure(Vec3::new(10.0, 50.0, -10.0), Vec2::ZERO).confidence, CONFIDENCE_SLANT);
    }

    /// The layer and the grid share one budget a frame: the layer's share first, the grid's, and
    /// what the grid leaves to the layer; the layer idles for straight rain.
    #[test]
    fn the_layer_and_the_grid_share_the_budget() {
        let scene = slant::scene::Scene::new(0.0).with(Vec3::new(0.0, -300.0, 0.0), Vec3::new(256.0, 300.0, 300.0));
        let mut c = RainCover::default();
        let eye = Vec3::new(-100.0, 0.0, 120.0);
        let (mut down, mut along) = (0, 0);
        let n = c.sample(eye, Vec2::new(0.5, 0.0), |a, b| {
            if a.truncate() == b.truncate() {
                down += 1;
            } else {
                along += 1;
            }
            scene.cast(a, b).map(|h| (h, Surface::Hard))
        });
        assert_eq!((n, along, down), (RAYS_PER_FRAME, SLANT_RAYS, RAYS_PER_FRAME - SLANT_RAYS));
        let mut frames = 1;
        while c.layer.known() < slant::SLANT_LINES || c.grid.known() < SQUARES {
            assert!(c.sample(eye, Vec2::new(0.5, 0.0), |a, b| scene.cast(a, b).map(|h| (h, Surface::Hard))) <= RAYS_PER_FRAME);
            frames += 1;
            assert!(frames < 1000);
        }
        // Straight rain: the layer idles and the grid has every ray.
        let mut straight = RainCover::default();
        let mut along = 0;
        assert_eq!(straight.sample(eye, Vec2::ZERO, |a, b| {
            along += usize::from(a.truncate() != b.truncate());
            scene.top(a.truncate()).map(|h| (h, Surface::Hard))
        }), RAYS_PER_FRAME);
        assert_eq!((along, straight.layer.anchor()), (0, None));
        assert_eq!(straight.grid.known(), RAYS_PER_FRAME);
    }

    /// A travel forgets the lines with the squares; streamed collision makes them due again.
    #[test]
    fn a_travel_forgets_the_layer() {
        let scene = slant::scene::Scene::new(0.0);
        let mut c = RainCover::default();
        c.observe(key(1), 0);
        let eye = Vec3::new(0.0, 0.0, 100.0);
        for _ in 0..400 {
            c.sample(eye, Vec2::new(0.0, 0.6), |a, b| scene.cast(a, b).map(|h| (h, Surface::Absorbent)));
        }
        assert_eq!(c.layer.known(), slant::SLANT_LINES);
        c.observe(key(1), 3);
        assert_eq!(c.layer.known(), slant::SLANT_LINES, "streamed in: kept until cast again");
        assert_eq!(c.sample(eye, Vec2::new(0.0, 0.6), |a, b| scene.cast(a, b).map(|h| (h, Surface::Absorbent))), RAYS_PER_FRAME);
        let before = c.layer.generation();
        c.observe(key(2), 3);
        assert_eq!((c.layer.known(), c.layer.anchor(), c.grid.known()), (0, None, 0));
        assert!(c.layer.generation() > before);
        assert!(c.layer.texels().iter().all(|t| t[3] == 0.0));
        c.clear();
        let quiet = (c.grid.generation(), c.layer.generation());
        c.clear();
        assert_eq!((c.grid.generation(), c.layer.generation()), quiet, "clearing nothing writes nothing");
        assert!(c.grid.centre.is_none() && c.world.is_none(), "nothing held: the next clear has nothing to walk");
    }

    /// The highest known top is cached once a change: the frame's own calls leave it current, a
    /// query reads it, and a grid changed by hand is still answered right.
    #[test]
    fn the_highest_top_is_cached_once_a_change() {
        let scene = slant::scene::Scene::new(0.0).with(Vec3::new(0.0, -300.0, 0.0), Vec3::new(256.0, 300.0, 300.0));
        let mut c = RainCover::default();
        c.observe(key(1), 0);
        assert!(c.settled() && c.highest().is_none());
        let eye = Vec3::new(-100.0, 0.0, 120.0);
        for _ in 0..200 {
            c.sample(eye, Vec2::new(0.5, 0.0), |a, b| scene.cast(a, b).map(|h| (h, Surface::Hard)));
            assert!(c.settled(), "every frame's change cached at once");
        }
        assert_eq!((c.highest(), c.grid.highest()), (Some(300.0), Some(300.0)));
        c.age(STALE_SECS * 2.0);
        assert!(c.settled());
        // By hand, past the cache: the walk answers.
        fill(&mut c.grid, eye.truncate(), 0.0, (900.0, 0.0..256.0));
        assert!(!c.settled());
        assert_eq!(c.highest(), Some(900.0));
        c.age(0.0);
        assert!(c.settled() && c.highest() == Some(900.0));
        c.clear();
        assert!(c.settled() && c.highest().is_none());
    }

    /// The upload's kept staging gets what a fresh vector would, whatever it held before.
    #[test]
    fn texels_into_kept_storage_match_fresh_ones() {
        let scene = slant::scene::Scene::new(0.0).with(Vec3::new(0.0, -300.0, 0.0), Vec3::new(256.0, 300.0, 300.0));
        let mut c = RainCover::default();
        let mut grid = vec![[9.0; 4]; 7];
        let mut layer = vec![[9.0; 4]; 70_000];
        for _ in 0..3 {
            for _ in 0..60 {
                c.sample(Vec3::new(-100.0, 0.0, 120.0), Vec2::new(0.5, 0.0), |a, b| scene.cast(a, b).map(|h| (h, Surface::Hard)));
            }
            c.grid.fine_texels_into(&mut grid);
            c.layer.texels_into(&mut layer);
            assert_eq!((&grid, &layer), (&c.grid.fine_texels(), &c.layer.texels()));
        }
    }

    /// A known answer is known whatever its confidence level; only nothing known is not.
    #[test]
    fn every_known_level_counts_as_known() {
        let at = |confidence: f32| Exposure::new(0.0, confidence).known();
        assert_eq!([at(CONFIDENCE_SLANT), at(CONFIDENCE_DOWN), at(CONFIDENCE_STALE), at(0.0)], [1.0, 1.0, 1.0, 0.0]);
        assert!((at(CONFIDENCE_STALE * 0.5) - 0.5).abs() < 1e-6, "the layer fading over a square not known");
        assert_eq!((at(f32::NAN), at(-1.0), at(7.0)), (0.0, 0.0, 1.0));
    }

    /// A blocked line fading at half over a grid square never sampled: the shaders' blend counts
    /// the unknown half as open (open 0.5, confidence 0.5, above the stale level), but the known
    /// share is the line's half alone and the measured open its own 0, so each reader takes its
    /// unknown share once, for the unknown half only: the gear 0.5 × 0 + 0.5 × 0.25 = 12.5%, not
    /// 50%; the ground 0.5 × 0.8; the lamps' 0.5. Over a known square the same line is known
    /// whole, its open share the fade's.
    #[test]
    fn a_fading_blocked_line_over_an_unsampled_square_counts_the_unknown_once() {
        // The CPU path: a grid with nothing sampled, the grid's path open, its confidence 0.
        let c = RainCover::default();
        let place = Vec3::new(10.0, 5.0, -10.0);
        let at = Vec2::new(place.x, -place.z);
        assert_eq!((c.grid_open(place, Vec2::ZERO), c.grid.confidence(at.x, at.y, Vec2::ZERO)), (1.0, 0.0), "nothing sampled there");
        let e = Exposure::blend(0.0, 0.5, c.grid_open(place, Vec2::ZERO), c.grid.confidence(at.x, at.y, Vec2::ZERO));
        assert_eq!((e.open, e.confidence), (0.5, 0.5), "as the shaders blend it (rain_cover_gpu.rs)");
        assert_eq!((e.known(), e.measured), (0.5, 0.0));
        let gear = crate::gear_wet::reaching(1.0, e);
        assert!((gear - 0.5 * crate::gear_wet::UNKNOWN_OPEN).abs() < 1e-6 && (gear - 0.125).abs() < 1e-6, "{gear}");
        let ground = crate::rain_ground::open_share(e);
        assert!((ground - 0.5 * crate::rain_wet::UNKNOWN_OPEN).abs() < 1e-6, "{ground}");
        assert!((e.share(1.0) - 0.5).abs() < 1e-6, "the lamps: the unknown half open");
        assert!(!crate::gear_wet::exposed(1.0, e).1, "half unknown: not known cover");
        // Over a known square (inferred, stale or measured): known whole, the fade's open share.
        for sure in [CONFIDENCE_SLANT, CONFIDENCE_DOWN, CONFIDENCE_STALE] {
            let e = Exposure::blend(0.0, 0.5, 1.0, sure);
            assert_eq!((e.known(), e.measured, e.open), (1.0, 0.5, 0.5), "{sure}");
            assert_eq!(e.share(0.25), 0.5);
        }
        // The ends: the line whole, the grid alone, nothing known.
        assert_eq!(Exposure::blend(0.0, 1.0, 1.0, 0.0).share(0.25), 0.0, "the line holds whole");
        assert_eq!(Exposure::blend(0.3, 0.0, 0.0, CONFIDENCE_DOWN).share(0.25), 0.0, "the grid's blocked path");
        assert_eq!(Exposure::blend(0.0, 0.0, 1.0, 0.0), Exposure::UNKNOWN, "nothing known");
        assert_eq!(Exposure::UNKNOWN.share(0.25), 0.25);
    }

    /// One wind gives the streaks, the layer's rays and every local shelter query the same slant:
    /// the ground's map, rain_wet.wesl (through `RainWet::air`) and the gear all take
    /// [`local_slant`], and under a deck the layer measured along it holds for their queries.
    #[test]
    fn one_wind_gives_every_shelter_query_the_same_slant() {
        let sky = crate::sky::SkyState::default();
        let mut wind = crate::wind_field::WindState::default();
        let asked = crate::wind_field::Asked { wind: Vec4::new(1.0, 0.0, 0.0, 0.5), interior: false, clouds_follow: false, clouds_held: false, field: true };
        wind.advance(1.0 / 60.0, 0.0, 0.0, asked);
        let slant = local_slant(Some(&sky), Some(&wind));
        // The streaks' own lean (rain_streaks.rs `follow_weather`'s velocity).
        let fall = crate::rain_streaks::storm_fall_speed(crate::rain_haze::sky_fall(&sky).speed.max(crate::rain_haze::RAIN_FALL_SPEED), wind.storm());
        let v = crate::rain_streaks::streak_velocity(wind.velocity(), fall);
        assert!((slant - Vec2::new(v.x, v.z) / -v.y).length() < 1e-6, "{slant} {v}");
        assert!(slant.length() > 2.0 * slant::SLANT_MIN, "a slant the layer measures: {slant}");
        assert_eq!(local_slant(None, Some(&wind)), Vec2::ZERO);
        // Every local consumer asks with this function, none with a lean of its own.
        for (name, source) in [("rain_ground.rs", include_str!("rain_ground.rs")), ("rain_wet.rs", include_str!("rain_wet.rs")), ("gear_wet.rs", include_str!("gear_wet.rs"))] {
            assert!(source.contains("crate::rain_cover::local_slant("), "{name}");
        }
        assert!(!include_str!("gear_wet.rs").contains("f.slant"), "the gear: not the haze's shafts");
        // A deck 200 thick (top 400) over game x 0..512; the wind blows towards +x.
        let scene = slant::scene::Scene::new(0.0).with(Vec3::new(0.0, -5000.0, 200.0), Vec3::new(512.0, 5000.0, 400.0));
        let mut c = RainCover::default();
        c.observe(key(1), 0);
        let eye = Vec3::new(0.0, 0.0, 120.0);
        for _ in 0..400 {
            c.sample(eye, slant, |a, b| scene.cast(a, b).map(|h| (h, Surface::Hard)));
        }
        assert_eq!(c.layer.anchor().map(|a| a.slant), Some(slant), "the layer's refresh took the same slant");
        // Under the deck (Bevy x 400, a unit up): the path back upwind meets the deck's top.
        let under = Vec3::new(400.0, 1.0, 0.0);
        let e = c.exposure(under, slant);
        assert_eq!(e, Exposure::new(0.0, CONFIDENCE_SLANT), "measured along the drops' own path");
        assert_eq!(crate::rain_ground::open_share(e), 0.0, "the ground's map: dry");
        assert_eq!(crate::gear_wet::exposed(1.0, e), (0.0, true), "the gear: dry, and drying under cover");
    }

    fn bridge() -> slant::scene::Scene {
        slant::scene::Scene::new(0.0).with(Vec3::new(512.0, -5000.0, 200.0), Vec3::new(1024.0, 5000.0, 400.0))
    }

    /// The second surfaces take their rays out of the same budget: never more than RAYS_PER_FRAME a
    /// frame in all, never more than DEEP_RAYS for the columns; the road under the deck is found.
    #[test]
    fn the_second_surfaces_share_the_budget() {
        let scene = bridge();
        let mut c = RainCover::default();
        c.observe(key(1), 0);
        let eye = Vec3::new(700.0, 0.0, 150.0);
        let mut frames = 0;
        loop {
            let (mut all, mut columns) = (0, 0);
            let n = c.sample(eye, Vec2::new(-0.5, 0.0), |a, b| {
                all += 1;
                columns += usize::from(a.truncate() == b.truncate() && a.z != eye.z + RAY_RISE);
                scene.cast(a, b).map(|h| (h, Surface::Hard))
            });
            assert_eq!(n, all);
            assert!(n <= RAYS_PER_FRAME && columns <= deep::DEEP_RAYS, "{n} {columns}");
            assert!(c.deep.live() <= deep::DEEP_CAP);
            frames += 1;
            if n == 0 || frames > 3000 {
                break;
            }
        }
        assert!(frames < 3000);
        assert_eq!(c.under(768.0, 20.0), Some(Under::Gap { under: 200.0, floor: 0.0, surface: Surface::Hard }));
        assert_eq!(c.deep.answered(), c.deep.live());
    }

    /// A travel forgets the columns with the squares (written once); streamed collision makes them
    /// due again, their answers kept until then.
    #[test]
    fn a_travel_forgets_the_second_surfaces() {
        let scene = bridge();
        let mut c = RainCover::default();
        c.observe(key(1), 0);
        let eye = Vec3::new(700.0, 0.0, 150.0);
        let cast = |a: Vec3, b: Vec3| scene.cast(a, b).map(|h| (h, Surface::Hard));
        for _ in 0..3000 {
            if c.sample(eye, Vec2::ZERO, cast) == 0 {
                break;
            }
        }
        assert!(c.deep.live() > 0 && c.under(768.0, 20.0).is_some());
        c.observe(key(1), 5);
        assert!(c.under(768.0, 20.0).is_some(), "streamed in: kept");
        let mut columns = 0;
        c.sample(eye, Vec2::ZERO, |a, b| {
            columns += usize::from(a.truncate() == b.truncate() && a.z != eye.z + RAY_RISE);
            cast(a, b)
        });
        assert!(columns > 0, "due again");
        let before = c.deep.generation();
        c.observe(key(2), 5);
        assert_eq!((c.deep.live(), c.under(768.0, 20.0)), (0, None));
        assert_eq!(c.deep.generation(), before + 1);
        assert!(c.deep.texels().iter().all(|t| t[3] == 0.0));
    }

    /// Advanced weather off: `update_cover` clears before anything is cast, the clear drops every
    /// column (written once) and a second clear writes nothing; the shared answer for a place under
    /// the deck is then the unknown one.
    #[test]
    fn off_is_off_for_the_second_surfaces() {
        let source = include_str!("rain_cover.rs").replace("\r\n", "\n");
        let body = &source[source.find("pub fn update_cover(").expect("the system")..];
        assert!(body.find("cover.clear();\n        return;").expect("the gate") < body.find("cover.sample(").expect("the rays"));
        let scene = bridge();
        let mut c = RainCover::default();
        c.observe(key(1), 0);
        for _ in 0..3000 {
            if c.sample(Vec3::new(700.0, 0.0, 150.0), Vec2::ZERO, |a, b| scene.cast(a, b).map(|h| (h, Surface::Hard))) == 0 {
                break;
            }
        }
        assert!(c.deep.live() > 0);
        let before = c.deep.generation();
        c.clear();
        assert_eq!((c.deep.live(), c.deep.generation()), (0, before + 1));
        c.clear();
        assert_eq!(c.deep.generation(), before + 1, "nothing held: nothing written");
        assert_eq!(c.exposure_at_level(Vec3::new(768.0, 1.0, -20.0), Vec2::new(0.5, 0.0)), Exposure::UNKNOWN);
        assert_eq!(c.receiver_at(Vec3::new(768.0, 1.0, -20.0)), None);
    }

    /// A consumer's question about a place under a wide deck, far from any rim, flags its column; a
    /// later frame measures it and the answer and the receiver follow.
    #[test]
    fn a_question_under_a_deck_is_measured() {
        let scene = slant::scene::Scene::new(0.0).with(Vec3::new(-5000.0, -5000.0, 200.0), Vec3::new(5000.0, 5000.0, 400.0));
        let mut c = RainCover::default();
        c.observe(key(1), 0);
        // The camera on the deck: nothing ambiguous about it.
        let eye = Vec3::new(10.0, 10.0, 450.0);
        let cast = |a: Vec3, b: Vec3| scene.cast(a, b).map(|h| (h, if h > 1.0 { Surface::Hard } else { Surface::Absorbent }));
        for _ in 0..3000 {
            if c.sample(eye, Vec2::ZERO, cast) == 0 {
                break;
            }
        }
        assert_eq!(c.deep.live(), 0);
        let road = Vec3::new(100.0, 1.0, -20.0);
        assert_eq!(c.receiver_at(road), Some((400.0, Surface::Hard)), "not measured yet: the top");
        assert_eq!(c.exposure_at_level(road, Vec2::ZERO).open, 0.0);
        // This frame flags the asked column (after the grid's rays); the next ones measure it.
        c.sample(eye, Vec2::ZERO, cast);
        assert_eq!(c.deep.live(), 1);
        for _ in 0..3000 {
            if c.sample(eye, Vec2::ZERO, cast) == 0 {
                break;
            }
        }
        assert_eq!(c.under(100.0, 20.0), Some(Under::Gap { under: 200.0, floor: 0.0, surface: Surface::Absorbent }));
        assert_eq!(c.receiver_at(road), Some((0.0, Surface::Absorbent)), "the road");
        assert_eq!(c.receiver_at(Vec3::new(100.0, 401.0, -20.0)), Some((400.0, Surface::Hard)), "the deck");
        assert_eq!(c.exposure_at_level(road, Vec2::ZERO), Exposure::new(0.0, CONFIDENCE_SLANT));
    }

    /// Dry weather's rays for the probes: in batches at their rate whatever the frame's length, a
    /// hitch owing one batch only, and none without the ask.
    #[test]
    fn the_dry_budget_is_a_rate_not_a_frame_count() {
        for fps in [30.0_f32, 60.0, 144.0] {
            let (mut credit, mut rays) = (0.0, 0);
            for _ in 0..(10.0 * fps) as usize {
                let n = dry_budget(&mut credit, 1.0 / fps);
                assert!(n == 0 || n == DRY_BATCH);
                rays += n;
            }
            let want = 10.0 * DRY_RAYS_PER_SEC;
            assert!((rays as f32 - want).abs() <= want * 0.06 + DRY_BATCH as f32, "{fps} fps: {rays} rays in ten seconds");
        }
        let mut credit = 0.0;
        assert_eq!(dry_budget(&mut credit, 30.0), DRY_BATCH, "a hitch");
        assert_eq!(dry_budget(&mut credit, 0.0), DRY_BATCH, "one batch a frame");
        assert_eq!(dry_budget(&mut credit, 0.0), 0, "and no more than two saved up");
        for bad in [f32::NAN, f32::INFINITY, -1.0] {
            let mut credit = 0.0;
            assert_eq!(dry_budget(&mut credit, bad), 0, "{bad}");
            assert_eq!(credit, 0.0, "{bad}");
        }
        let mut c = RainCover::default();
        assert_eq!(c.dry_rays(1.0), 0, "not asked: no ray");
        c.want_for_probes(true);
        assert_eq!(c.dry_rays(0.5), RAYS_PER_FRAME, "a first ask fills at the full budget");
        assert_eq!(c.dry_rays(0.6), RAYS_PER_FRAME);
        assert!(c.dry_rays(1.0 / 60.0) <= DRY_BATCH, "then the small one");
        c.want_for_probes(false);
        assert_eq!(c.dry_rays(1.0), 0);
    }

    /// The probes' dry sampling fills the grid's tops and leaves the slanted lines alone.
    #[test]
    fn dry_sampling_knows_the_roofs_and_casts_no_line() {
        let mut c = RainCover::default();
        c.observe(key(1), 0);
        let eye = Vec3::new(10.0, 10.0, 50.0);
        let roof = |a: Vec3, _: Vec3| Some((if (0.0..480.0).contains(&a.x) { 300.0 } else { 0.0 }, Surface::Hard));
        let mut rays = 0;
        for _ in 0..SQUARES {
            let n = c.sample_tops(eye, DRY_BATCH, roof);
            assert!(n <= DRY_BATCH);
            rays += n;
        }
        assert_eq!(c.grid.known(), SQUARES, "{rays} rays");
        assert_eq!(c.height(100.0, 10.0), Some(300.0));
        assert_eq!(c.height(-100.0, 10.0), Some(0.0));
        c.age(REFRESH_SECS + 1.0);
        let n = c.sample_tops(eye, 1000, roof);
        assert!(n > 0 && n <= RAYS_PER_FRAME, "never more than a rainy frame's: {n}");
        // Under the roof: sheltered; beside it: open (straight down, the probes' question).
        assert_eq!(c.exposure(Vec3::new(100.0, 4.0, -10.0), Vec2::ZERO).open, 0.0);
        assert_eq!(c.exposure(Vec3::new(-100.0, 4.0, -10.0), Vec2::ZERO).open, 1.0);
    }
}
