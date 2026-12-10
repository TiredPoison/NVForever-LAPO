//! What stands between a sound and the listener, for the advanced renderer
//! (`crate::audio_stage`): a ray from the listener's eye to each sound at a place, a few
//! sounds a frame in turn, and what the first thing it hits is made of [design: the
//! advanced audio proposal, tier 1; believable before exact. How the original decides
//! that a sound is behind something is not known].
//!
//! - **Which sounds.** Every sound with a [`SoundAt`] (effects, world radios) and every
//!   placed loop of `crate::ambient` ([`Blockable`]). Spoken lines are left alone.
//! - **How many.** [`RAYS_A_FRAME`] rays a frame at most, on the main thread after
//!   physics has stepped (`SfxSet` runs after `PlaySet::Sync`): the sounds never looked
//!   at first, then the ones looked at longest ago, the nearer first among equals. The
//!   exit line says how many rays were cast and what they cost.
//! - **What a ray sees** ([`acoustic_filter`]): the world's fixed geometry. No actor, no
//!   loose body, nothing a character walks through, no invisible wall, no small
//!   see-through thing (a fence's mesh, a railing), no tree.
//! - **The sound's own object.** A sound sits inside or on the thing that makes it (a
//!   radio, a door, a generator), so the ray stops short of the sound ([`reach`]).
//! - **What a hit does** ([`through`]): the sound's level drops and it loses its highs,
//!   by the Havok material of the triangle hit (`world_sounds::HAVOK_MATERIALS`): one
//!   table of our own [design: no measured data; ordered by how much such a wall would
//!   plausibly pass, to be tuned by ear]. With the "Wall materials" row off every wall is
//!   [`WALL`]. Terrain is [`HILL`]. One surface only: thickness and a second wall are
//!   not looked at.
//! - **The way round** ([`around`], [`blocked_share`], [`partly`]). Sound bends round a
//!   thing's edge, so a blocked sound is looked at along [`AROUND`] more paths beside
//!   and above the straight one (the same ray moved sideways, at both ends). The
//!   straight path counts for [`DIRECT_SHARE`] of the blocking and the others share the
//!   rest: a truck in the open, with clear air over and beside it, takes a little off a
//!   sound; a wall with no way round takes [`DEPTH`] (0.95) of what its material would. Near a
//!   doorway the paths clear one by one, so a sound opens up as the listener nears the
//!   opening [design, owner's playtest 2026-12-08: one ray made a blast behind a truck
//!   sound buried, and a jukebox cut hard at a door frame]. A moved path can begin
//!   behind a thin wall beside the listener and be clear when no real path is: the
//!   error is toward hearing more, never less.
//! - **Where it is heard from** ([`edge`], [`openings`], `sfx::Pan::set_heard_from`). A
//!   blocked sound with a way round is heard from the edge it comes round: the place
//!   the straight ray stopped, moved toward the clear paths. A sound blocked along
//!   every path is looked for through an opening in the wall: [`OPENINGS`] places along
//!   the wall to either side of where the ray stopped, the nearest first, each a ray
//!   from just in front of the wall to the sound and, when that is clear, one from the
//!   eye to it. The first found is where the sound is heard from, and it is blocked by
//!   [`OPENING_SHARE`] and not wholly: a jukebox in the next room comes from the
//!   doorway, not through the wall [design: a virtual source at the opening, the cheap
//!   form of a path search; only the direction moves, the distance stays the straight
//!   one]. The wall is taken to run on flat where the ray hit it; an opening further
//!   than the last place, round two corners or on another floor is not found.
//! - **No flicker.** Going from clear to blocked or back takes two looks in a row that
//!   agree ([`Seen`]), and the voice eases to the new level and dullness
//!   (`audio_stage::BLOCK_EASE`).
//! - **With "World geometry" on** (`crate::audio_geometry`) the level and dullness of
//!   the sounds the acoustic scene answers for are the scene's, which sees a sound half
//!   in view as half heard; the rays still run for where each is heard from, and take
//!   over again the moment the scene stops answering.
//! - With a second listener (split screen) nothing is blocked: one sound cannot be
//!   behind a wall for one head and clear for the other.

use std::collections::HashMap;
use std::time::Instant;

use bevy::prelude::*;
use fnv_phys::world::{Filter, Owner, RayHit};

use crate::audio_stage::{Acoustics, Stage, StageKind};
use crate::player::Player;
use crate::sfx::{Pan, SecondListener, SoundAt};

/// A playing sound at a place that is not a [`SoundAt`]: its shared state, whose world
/// place `sfx::hear` keeps current.
#[derive(Component, Clone, Debug)]
pub struct Blockable(pub Pan);

/// The most rays cast a frame (a sound begun within the count is finished: up to
/// `AROUND` over).
pub const RAYS_A_FRAME: usize = 40;

/// The paths beside and above the straight one that a blocked sound is looked at along.
pub const AROUND: usize = 4;

/// The places along a wall an opening is looked for at.
pub const OPENINGS: usize = 8;

/// How far along the wall they are from where the straight ray stopped (game units; a
/// doorway is about 130 wide), to either side.
pub const OPENING_STEPS: [f32; OPENINGS / 2] = [150.0, 300.0, 450.0, 650.0];

/// How far in front of the wall they are.
pub const OPENING_OFF: f32 = 20.0;

/// How much of the blocking is left for a sound heard through an opening [design, to be
/// tuned by ear].
pub const OPENING_SHARE: f32 = 0.55;

/// How much of the blocking the straight path alone is.
pub const DIRECT_SHARE: f32 = 0.4;

/// How much of a material's drop a sound blocked along every path takes [design, to be
/// tuned by ear: the owner's playtests asked for slightly less, then heard 0.8 as a
/// little too little and named 0.95].
pub const DEPTH: f32 = 0.95;

/// The cutoff (Hz) that is as good as open, from which a blocked sound's falls.
pub const OPEN: f32 = 16_000.0;

/// A sound nearer than this (game units, a metre) is never blocked.
pub const NEAR: f32 = 70.0;

/// The level and the low-pass's cutoff (Hz) of a sound behind a wall of no known
/// material.
pub const WALL: (f32, f32) = (0.35, 1200.0);

/// … behind the ground itself.
pub const HILL: (f32, f32) = (0.2, 600.0);

/// By Havok material code (mod 32), in `world_sounds::HAVOK_MATERIALS`' order.
pub const MATERIALS: [(f32, f32); 32] = [
    (0.25, 800.0),   // STONE
    (0.7, 3000.0),   // CLOTH
    (0.3, 700.0),    // DIRT
    (0.55, 2500.0),  // GLASS
    (0.5, 1500.0),   // GRASS
    (0.3, 1200.0),   // METAL
    (0.5, 1500.0),   // ORGANIC
    (0.6, 2000.0),   // SKIN
    (0.4, 900.0),    // WATER
    (0.45, 1600.0),  // WOOD
    (0.2, 600.0),    // HEAVY_STONE
    (0.22, 800.0),   // HEAVY_METAL
    (0.35, 1100.0),  // HEAVY_WOOD
    (0.9, 8000.0),   // CHAIN
    (0.9, 8000.0),   // BOTTLECAP
    (0.3, 1000.0),   // ELEVATOR
    (0.4, 1400.0),   // HOLLOW_METAL
    (0.45, 1800.0),  // SHEET_METAL
    (0.3, 700.0),    // SAND
    (0.3, 900.0),    // BROKEN_CONCRETE
    (0.4, 1400.0),   // VEHICLE_BODY
    (0.35, 1100.0),  // VEHICLE_PART_SOLID
    (0.45, 1500.0),  // VEHICLE_PART_HOLLOW
    (0.5, 1600.0),   // BARREL
    (0.9, 8000.0),   // BOTTLE
    (0.9, 8000.0),   // SODA_CAN
    (0.9, 8000.0),   // PISTOL
    (0.9, 8000.0),   // RIFLE
    (0.8, 5000.0),   // SHOPPING_CART
    (0.8, 5000.0),   // LUNCHBOX
    (0.9, 8000.0),   // BABY_RATTLE
    (0.9, 8000.0),   // RUBBER_BALL
];

/// What the thing a ray hit does to the sound behind it: its level and its cutoff.
pub fn through(owner: Owner, material: Option<u32>, by_material: bool) -> (f32, f32) {
    match (owner, material) {
        (Owner::Terrain { .. }, _) => HILL,
        (_, Some(code)) if by_material => MATERIALS[(code % 32) as usize],
        _ => WALL,
    }
}

/// How far a ray toward a sound `distance` away goes: short of the sound by a twentieth
/// of the way, at least 24 and at most 96 units, so the thing the sound comes from does
/// not hide it. `None`: too near to be blocked.
pub fn reach(distance: f32) -> Option<f32> {
    (distance.is_finite() && distance >= NEAR).then(|| distance - (distance * 0.05).clamp(24.0, 96.0))
}

/// How much of a sound is blocked: nothing with the straight path clear, else
/// [`DIRECT_SHARE`] and an equal part of the rest for each blocked path round.
pub fn blocked_share(direct: bool, around: [bool; AROUND]) -> f32 {
    if !direct {
        return 0.0;
    }
    DIRECT_SHARE + (1.0 - DIRECT_SHARE) * around.iter().filter(|b| **b).count() as f32 / AROUND as f32
}

/// The level and cutoff of a sound blocked by `share` (0 to 1) of what would take it to
/// `full`: the level falls evenly, the cutoff by octaves from [`OPEN`].
pub fn partly(full: (f32, f32), share: f32) -> (f32, f32) {
    let s = if share.is_finite() { (share * DEPTH).clamp(0.0, 1.0) } else { 1.0 };
    (1.0 - (1.0 - full.0.clamp(0.0, 1.0)) * s, OPEN * (full.1.clamp(20.0, OPEN) / OPEN).powf(s))
}

/// How far the paths round a thing are from the straight one, for a sound `distance`
/// away: about an eighth of the way, between a doorway's half width and a truck's.
pub fn around_radius(distance: f32) -> f32 {
    (distance * 0.12).clamp(60.0, 220.0)
}

/// Where the paths round begin, as offsets from the eye (and from the sound: each path
/// is the straight one moved): right, left, up, and up twice as far (over a crest).
pub fn around(eye: [f32; 3], at: [f32; 3], distance: f32) -> [[f32; 3]; AROUND] {
    let d = Vec3::from(at) - Vec3::from(eye);
    let d = d.try_normalize().unwrap_or(Vec3::Y);
    // The world's up is +z; a sound straight overhead or below has no "right" of its own.
    let right = d.cross(Vec3::Z).try_normalize().unwrap_or(Vec3::X);
    let up = right.cross(d);
    let r = around_radius(distance);
    [(right * r).to_array(), (-right * r).to_array(), (up * r).to_array(), (up * 2.0 * r).to_array()]
}

/// Where a sound blocked on the straight path but not on every path round is heard
/// from: where the straight ray stopped (`stopped` along `toward` from the eye), moved by
/// the mean of the clear paths' offsets. `None` with no clear path.
pub fn edge(eye: [f32; 3], toward: [f32; 3], stopped: f32, round: [bool; AROUND], offsets: [[f32; 3]; AROUND]) -> Option<[f32; 3]> {
    let clear: Vec<Vec3> = round.iter().zip(offsets).filter(|(b, _)| !**b).map(|(_, o)| Vec3::from(o)).collect();
    let d = Vec3::from(toward).try_normalize()?;
    (!clear.is_empty()).then(|| (Vec3::from(eye) + d * stopped + clear.iter().sum::<Vec3>() / clear.len() as f32).to_array())
}

/// The places an opening is looked for at, the nearest first: along the wall hit at
/// `point` with `normal`, level, to either side, [`OPENING_OFF`] in front of it (the
/// side the ray along `toward` came from). A floor or a ceiling has no "along" of its
/// own: the ray's right is used.
pub fn openings(point: [f32; 3], normal: [f32; 3], toward: [f32; 3]) -> [[f32; 3]; OPENINGS] {
    let d = Vec3::from(toward).try_normalize().unwrap_or(Vec3::Y);
    let n = Vec3::from(normal).try_normalize().unwrap_or(-d);
    let n = if n.dot(d) > 0.0 { -n } else { n };
    let along = n.cross(Vec3::Z).try_normalize().or_else(|| d.cross(Vec3::Z).try_normalize()).unwrap_or(Vec3::X);
    let front = Vec3::from(point) + n * OPENING_OFF;
    std::array::from_fn(|i| (front + along * OPENING_STEPS[i / 2] * if i % 2 == 0 { 1.0 } else { -1.0 }).to_array())
}

/// What an acoustic ray can hit (module notes).
pub fn acoustic_filter() -> Filter {
    use fnv_phys::layers::*;
    let more = LayerSet::from_layers(&[TRANSPARENT_SMALL, TRANSPARENT_SMALL_ANIM, INVISIBLE_WALL, CLUTTER, WEAPON, PROJECTILE, SPELL, TREES, PROPS, DEBRIS_LARGE, TRAP]);
    Filter { no_dynamic: true, no_actors: true, exclude_layers: character_ignores().union(actor_volumes()).union(more), ..Default::default() }
}

/// What the looks at one sound have found.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Seen {
    /// The frame it was last looked at (0: never).
    last: u64,
    /// What is in its way now, as its voice was told.
    blocked: Option<(f32, f32)>,
    /// The last look disagreed with `blocked` about whether anything is in the way.
    doubted: bool,
}

impl Seen {
    /// Takes a look's answer on `frame`; what the voice is to be told when that changes.
    /// The first look is believed at once; after it a change between clear and blocked
    /// needs two looks in a row.
    pub fn look(&mut self, frame: u64, answer: Option<(f32, f32)>) -> Option<Option<(f32, f32)>> {
        let first = self.last == 0;
        self.last = frame.max(1);
        if !first && answer.is_some() != self.blocked.is_some() && !self.doubted {
            self.doubted = true;
            return None;
        }
        self.doubted = false;
        (first || answer != self.blocked).then(|| {
            self.blocked = answer;
            answer
        })
    }
}

/// What the rays of a run cost, for the exit line.
#[derive(Resource, Default, Debug)]
pub struct OcclusionStats {
    pub rays: u64,
    pub hits: u64,
    /// Blocked sounds found with a way round.
    pub partly: u64,
    /// Sounds blocked along every path and found through an opening.
    pub openings: u64,
    pub frames: u64,
    pub seconds: f64,
    pub worst_frame: f64,
}

impl OcclusionStats {
    pub fn line(&self) -> String {
        let each = if self.rays > 0 { self.seconds / self.rays as f64 * 1e6 } else { 0.0 };
        format!(
            "audio occlusion: {} rays in {} frames, {} hit something, {} looks found a way round, {} an opening; {each:.1} us a ray, the worst frame {:.2} ms",
            self.rays,
            self.frames,
            self.hits,
            self.partly,
            self.openings,
            self.worst_frame * 1e3
        )
    }
}

/// What a voice plays when the scene (`crate::audio_geometry`) answers for its sound:
/// the scene's level and cutoff, never under what the rays last gave it [design, the
/// owner's playtest of 2026-12-10: the rays' levels (the way round, the opening, [`DEPTH`])
/// are the ones tuned by ear, and the scene alone buried a sound behind a wall deeper than
/// they do]. So the scene opens a sound up as it comes into view and never closes it
/// further than the tuned wall. With the rays seeing nothing in the way, the scene's own.
pub fn with_rays(scene: Option<(f32, f32)>, rays: Option<(f32, f32)>) -> Option<(f32, f32)> {
    match (scene, rays) {
        (Some(s), Some(r)) => Some((s.0.max(r.0), s.1.max(r.1))),
        (s, _) => s,
    }
}

fn tell(pan: &Pan, blocked: Option<(f32, f32)>) {
    let (gain, cutoff) = blocked.unwrap_or((1.0, f32::INFINITY));
    pan.set_blocked(gain, cutoff);
}

/// Looks at up to [`RAYS_A_FRAME`] sounds and tells their voices what is in the way.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn occlude(
    phys: Option<ResMut<crate::phys::PhysState>>,
    player: Option<Res<Player>>,
    stage: Option<Res<Stage>>,
    acoustics: Option<Res<Acoustics>>,
    second: Option<Res<SecondListener>>,
    sounds: Query<(Entity, Option<&SoundAt>, Option<&Blockable>), Or<(With<SoundAt>, With<Blockable>)>>,
    mut stats: ResMut<OcclusionStats>,
    geometry: Option<Res<crate::audio_geometry::Geometry>>,
    mut seen: Local<HashMap<Entity, Seen>>,
    // What the acoustic scene last had each voice told, for the sounds it answers for.
    mut scene_told: Local<HashMap<Entity, Option<(f32, f32)>>>,
    mut frame: Local<u64>,
) {
    let pan_of = |at: Option<&SoundAt>, b: Option<&Blockable>| b.map(|b| b.0.clone()).or_else(|| at.map(|s| s.pan.clone()));
    let on = stage.is_some_and(|s| s.kind() == StageKind::Advanced) && acoustics.as_ref().is_some_and(|a| a.occlusion() && a.cues().behind) && SecondListener::ear(second.as_deref()).is_none();
    let (Some(mut phys), Some(player), Some(acoustics), true) = (phys, player, acoustics, on) else {
        // Switched off while sounds were blocked: they are clear again.
        if !seen.is_empty() {
            for (_, at, b) in &sounds {
                if let Some(pan) = pan_of(at, b) {
                    tell(&pan, None);
                    pan.set_heard_from([0.0; 3]);
                }
            }
            seen.clear();
        }
        scene_told.clear();
        return;
    };
    *frame += 1;
    let eye = player.eye();
    let mut due: Vec<(u64, f32, Entity, Pan, [f32; 3])> = Vec::new();
    for (entity, at, b) in &sounds {
        let Some(pan) = pan_of(at, b) else { continue };
        // The scene's answer goes to the voice as it comes; when the scene stops
        // answering, the voice is told what the rays last saw.
        match geometry.as_ref().and_then(|g| g.of(entity)) {
            Some(scene) => {
                let now = with_rays(scene, seen.get(&entity).and_then(|s| s.blocked));
                if scene_told.insert(entity, now) != Some(now) {
                    tell(&pan, now);
                }
            }
            None => {
                if scene_told.remove(&entity).is_some() {
                    tell(&pan, seen.get(&entity).and_then(|s| s.blocked));
                }
            }
        }
        let Some(w) = pan.world() else { continue };
        let distance = ((w[0] - eye[0]).powi(2) + (w[1] - eye[1]).powi(2) + (w[2] - eye[2]).powi(2)).sqrt();
        due.push((seen.get(&entity).map_or(0, |s| s.last), distance, entity, pan, w));
    }
    seen.retain(|e, _| sounds.contains(*e));
    scene_told.retain(|e, _| sounds.contains(*e));
    if due.is_empty() {
        return;
    }
    due.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let by_material = acoustics.transmission();
    let filter = acoustic_filter();
    let started = Instant::now();
    let mut cast = 0;
    for (_, distance, entity, pan, w) in due {
        if cast >= RAYS_A_FRAME {
            break;
        }
        let answer = reach(distance).and_then(|reach| {
            let toward = [w[0] - eye[0], w[1] - eye[1], w[2] - eye[2]];
            cast += 1;
            let hit: RayHit = phys.ray(eye, toward, reach, filter.clone())?;
            stats.hits += 1;
            let mut round = [false; AROUND];
            let offsets = around(eye, w, distance);
            for (blocked, o) in round.iter_mut().zip(offsets) {
                cast += 1;
                *blocked = phys.ray([eye[0] + o[0], eye[1] + o[1], eye[2] + o[2]], toward, reach, filter.clone()).is_some();
                stats.hits += *blocked as u64;
            }
            stats.partly += round.contains(&false) as u64;
            let mut share = blocked_share(true, round);
            let mut from = edge(eye, toward, hit.distance, round, offsets);
            if from.is_none() {
                // No way round: through an opening along the wall?
                for p in openings(hit.point, hit.normal, toward) {
                    let on = [w[0] - p[0], w[1] - p[1], w[2] - p[2]];
                    let back = [p[0] - eye[0], p[1] - eye[1], p[2] - eye[2]];
                    let (on_len, back_len) = (Vec3::from(on).length(), Vec3::from(back).length());
                    let Some(on_reach) = self::reach(on_len) else { continue };
                    cast += 1;
                    if phys.ray(p, on, on_reach, filter.clone()).is_some() {
                        stats.hits += 1;
                        continue;
                    }
                    cast += 1;
                    if back_len > 1.0 && phys.ray(eye, back, back_len, filter.clone()).is_some() {
                        stats.hits += 1;
                        continue;
                    }
                    stats.openings += 1;
                    share = OPENING_SHARE;
                    from = Some(p);
                    break;
                }
            }
            Some((partly(through(hit.owner, hit.material, by_material), share), from))
        });
        let (answer, from) = (answer.map(|a| a.0), answer.and_then(|a| a.1));
        let s = seen.entry(entity).or_default();
        if let Some(change) = s.look(*frame, answer).filter(|_| !scene_told.contains_key(&entity)) {
            tell(&pan, change);
        }
        // Heard from the edge or the opening while it is blocked, from its own place
        // when it is not (`sfx::hear` eases between them).
        match (s.blocked, answer) {
            (Some(_), Some(_)) => pan.set_heard_from(from.map_or([0.0; 3], |p| [p[0] - w[0], p[1] - w[1], p[2] - w[2]])),
            (None, _) => pan.set_heard_from([0.0; 3]),
            (Some(_), None) => {}
        }
    }
    let took = started.elapsed().as_secs_f64();
    stats.rays += cast as u64;
    stats.frames += 1;
    stats.seconds += took;
    stats.worst_frame = stats.worst_frame.max(took);
}

/// The exit line, when any ray was cast.
fn report(mut exits: MessageReader<AppExit>, stats: Res<OcclusionStats>) {
    if exits.read().next().is_some() && stats.rays > 0 {
        info!("{}", stats.line());
    }
}

pub fn build(app: &mut App) {
    app.init_resource::<OcclusionStats>()
        .add_systems(Update, occlude.in_set(crate::sfx::SfxStep::Play).after(crate::sfx::pan_sounds))
        .add_systems(Last, report);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ray_stops_short_of_its_sound_and_a_near_sound_is_never_blocked() {
        assert_eq!(reach(10.0), None);
        assert_eq!(reach(f32::NAN), None);
        assert_eq!(reach(100.0), Some(76.0));
        assert_eq!(reach(1000.0), Some(950.0));
        assert_eq!(reach(10_000.0), Some(9904.0));
    }

    #[test]
    fn the_scene_never_buries_a_sound_deeper_than_the_rays() {
        let (rays, deep, open) = ((0.4, 1500.0), (0.1, 500.0), (0.8, 9000.0));
        assert_eq!(with_rays(Some(deep), Some(rays)), Some(rays));
        assert_eq!(with_rays(Some(open), Some(rays)), Some(open));
        assert_eq!(with_rays(Some((0.1, 9000.0)), Some(rays)), Some((0.4, 9000.0)));
        assert_eq!(with_rays(None, Some(rays)), None, "in view of the scene: clear");
        assert_eq!(with_rays(Some(deep), None), Some(deep), "the rays saw nothing: the scene's own");
    }

    #[test]
    fn a_wall_is_heard_by_what_it_is_made_of() {
        let wall = Owner::Ref { form_id: 1, object: 0, layer: fnv_phys::layers::STATIC };
        let (stone, cloth) = (through(wall, Some(0), true), through(wall, Some(1), true));
        assert!(stone.0 < cloth.0 && stone.1 < cloth.1, "stone passes less than cloth");
        assert_eq!(through(wall, Some(32), true), stone, "codes repeat every 32");
        assert_eq!(through(wall, Some(0), false), WALL, "with the row off every wall is one");
        assert_eq!(through(wall, None, true), WALL);
        assert_eq!(through(Owner::Terrain { x: 0, y: 0 }, Some(1), true), HILL);
        for (i, (gain, cutoff)) in MATERIALS.into_iter().enumerate() {
            assert!((0.1..=1.0).contains(&gain) && (300.0..=20_000.0).contains(&cutoff), "{}", crate::world_sounds::HAVOK_MATERIALS[i]);
        }
    }

    #[test]
    fn a_sound_with_a_way_round_is_blocked_less() {
        assert_eq!(blocked_share(false, [true; AROUND]), 0.0, "in plain sight nothing is blocked");
        assert_eq!(blocked_share(true, [true; AROUND]), 1.0);
        let truck = blocked_share(true, [true, false, false, false]);
        assert!(truck > DIRECT_SHARE && truck < 0.6, "{truck}");
        let (stone, metal) = (MATERIALS[0], MATERIALS[20]);
        assert_eq!(partly(stone, 0.0), (1.0, OPEN));
        let (walled, behind_truck) = (partly(stone, 1.0), partly(metal, truck));
        // Slightly less than the material's own drop even with no way round.
        assert!(walled.0 > stone.0 && walled.0 < 0.5 && walled.1 > stone.1 && walled.1 < 2000.0, "{walled:?}");
        // Behind a truck in the open: plainly heard, some of its highs gone.
        assert!(behind_truck.0 > 0.6 && behind_truck.1 > 4000.0 && behind_truck.1 < OPEN, "{behind_truck:?}");
        let mut last = (1.0, OPEN);
        for n in 0..=AROUND {
            let mut round = [false; AROUND];
            round[..n].fill(true);
            let now = partly(stone, blocked_share(true, round));
            assert!(now.0 < last.0 && now.1 < last.1, "each blocked path takes more");
            last = now;
        }
        assert!(partly(stone, f32::NAN).0.is_finite());
    }

    #[test]
    fn the_paths_round_are_beside_and_above_the_straight_one() {
        let (eye, at) = ([0.0, 0.0, 100.0], [1000.0, 0.0, 100.0]);
        let r = around_radius(1000.0);
        assert_eq!(r, 120.0);
        assert_eq!((around_radius(100.0), around_radius(10_000.0)), (60.0, 220.0));
        let [right, left, up, over] = around(eye, at, 1000.0);
        for o in [right, left, up, over] {
            assert!(o[0].abs() < 1e-3, "square to the path: {o:?}");
        }
        assert!((right[1] + r).abs() < 1e-3 && (left[1] - r).abs() < 1e-3, "{right:?} {left:?}");
        assert!((up[2] - r).abs() < 1e-3 && (over[2] - 2.0 * r).abs() < 1e-3);
        // A sound straight overhead still has four finite paths.
        for o in around(eye, [0.0, 0.0, 900.0], 800.0) {
            assert!(o.iter().all(|c| c.is_finite()) && o[2].abs() < 1e-3, "{o:?}");
        }
    }

    #[test]
    fn a_sound_round_an_edge_is_heard_from_the_edge() {
        let (eye, at) = ([0.0, 0.0, 100.0], [1000.0, 0.0, 100.0]);
        let toward = [1000.0, 0.0, 0.0];
        let offsets = around(eye, at, 1000.0);
        assert_eq!(edge(eye, toward, 400.0, [true; AROUND], offsets), None, "no way round, no edge");
        // Clear to the right only (right of +x, looking from above, is -y).
        let right = edge(eye, toward, 400.0, [false, true, true, true], offsets).unwrap();
        assert!((right[0] - 400.0).abs() < 1e-3 && (right[1] + 120.0).abs() < 1e-3 && (right[2] - 100.0).abs() < 1e-3, "{right:?}");
        // Clear on both sides: from the thing itself.
        let both = edge(eye, toward, 400.0, [false, false, true, true], offsets).unwrap();
        assert!(both[1].abs() < 1e-3, "{both:?}");
        // Clear over the top only: from above it.
        let over = edge(eye, toward, 400.0, [true, true, false, false], offsets).unwrap();
        assert!((over[2] - 280.0).abs() < 1e-3, "{over:?}");
        assert_eq!(edge(eye, [0.0; 3], 400.0, [false; AROUND], offsets), None);
    }

    #[test]
    fn openings_are_looked_for_along_the_wall_the_nearest_first() {
        // A wall across +x at x = 500, hit square on; its normal either way round.
        let toward = [1000.0, 0.0, 0.0];
        for normal in [[-1.0, 0.0, 0.0], [1.0, 0.0, 0.0]] {
            let at = openings([500.0, 0.0, 100.0], normal, toward);
            let mut last = 0.0;
            for (i, p) in at.into_iter().enumerate() {
                assert!((p[0] - (500.0 - OPENING_OFF)).abs() < 1e-3, "in front of the wall: {p:?}");
                assert!((p[2] - 100.0).abs() < 1e-3, "level: {p:?}");
                assert!((p[1].abs() - OPENING_STEPS[i / 2]).abs() < 1e-3 && p[1].abs() >= last, "{p:?}");
                last = p[1].abs();
            }
            assert!(at[0][1] * at[1][1] < 0.0, "to either side");
        }
        // A floor has no along of its own; a normal of nothing is the ray's.
        for normal in [[0.0, 0.0, 1.0], [0.0; 3], [f32::NAN; 3]] {
            for p in openings([500.0, 0.0, 0.0], normal, [1000.0, 0.0, -200.0]) {
                assert!(p.iter().all(|c| c.is_finite()), "{normal:?} {p:?}");
            }
        }
    }

    #[test]
    fn a_change_needs_two_looks_that_agree() {
        let mut s = Seen::default();
        assert_eq!(s.look(1, Some(WALL)), Some(Some(WALL)), "the first look is believed");
        assert_eq!(s.look(2, None), None, "one clear look is doubted");
        assert_eq!(s.look(3, Some(WALL)), None, "and forgotten when the next disagrees");
        assert_eq!(s.look(4, None), None);
        assert_eq!(s.look(5, None), Some(None), "two in a row: clear");
        assert_eq!(s.look(6, None), None, "nothing new");
        assert_eq!(s.look(7, Some(WALL)), None);
        assert_eq!(s.look(8, Some(HILL)), Some(Some(HILL)), "blocked, by what the second look hit");
        assert_eq!(s.look(9, Some(WALL)), Some(Some(WALL)), "another wall is told at once");
    }

    #[test]
    fn the_acoustic_ray_passes_what_does_not_stop_sound() {
        use fnv_phys::layers::*;
        let f = acoustic_filter();
        assert!(f.no_actors && f.no_dynamic && !f.no_terrain);
        for layer in [TRANSPARENT_SMALL, INVISIBLE_WALL, TRIGGER, WATER, BIPED, CLUTTER, TREES] {
            assert!(f.exclude_layers.contains(layer), "{:?}", name(layer.into()));
        }
        for layer in [STATIC, ANIM_STATIC, TRANSPARENT, TERRAIN, GROUND] {
            assert!(!f.exclude_layers.contains(layer), "{:?}", name(layer.into()));
        }
    }
}
