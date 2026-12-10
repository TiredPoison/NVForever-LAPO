//! The size of the room round the listener, measured: rays from the listener's eye in
//! fourteen directions, and the mean of how far they go before they hit the room's fixed
//! geometry (its mean free path, in metres) [design: the owner's playtest of 2026-12-09
//! heard a small saloon ring like a big space; `crate::reverb::sized` shortens the room's
//! decay by it, `crate::room_bus` plays that].
//!
//! - **Where**: inside only (an interior cell). Outside there is no room to measure, and
//!   [`RoomSize::mean_free_metres`] is `None`.
//! - **The rays** ([`DIRECTIONS`]): the six axes and the eight diagonals of a cube, so
//!   floor, ceiling, walls and corners are all looked at; [`RAYS_A_FRAME`] of them a
//!   frame, so a whole round takes seven frames. A ray sees what an occlusion ray sees
//!   (`crate::audio_occlusion::acoustic_filter`: the fixed geometry, no actors, no clutter).
//!   One that hits nothing within [`FAR`] counts as [`FAR`].
//! - **The answer**: none until one whole round has been cast in this interior; after
//!   that each round moves it halfway to the new round's mean, so one odd frame (a door
//!   swinging, the listener at a window) does not swing the room [design].

use bevy::prelude::*;

/// Rays in a round: the six axes and the eight cube diagonals.
pub const RAYS: usize = 14;
/// Rays cast each frame [design: cheap; a round in seven frames].
pub const RAYS_A_FRAME: usize = 2;
/// How far a ray looks, game units; one that hits nothing counts as this [design: about
/// 86 m, past any room].
pub const FAR: f32 = 6000.0;

/// 1/√3, a cube diagonal's component.
const D: f32 = 0.577_350_26;

/// The directions of a round, unit vectors in game space.
pub const DIRECTIONS: [[f32; 3]; RAYS] = [
    [1.0, 0.0, 0.0],
    [-1.0, 0.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, -1.0, 0.0],
    [0.0, 0.0, 1.0],
    [0.0, 0.0, -1.0],
    [D, D, D],
    [-D, -D, -D],
    [D, D, -D],
    [-D, -D, D],
    [D, -D, D],
    [-D, D, -D],
    [-D, D, D],
    [D, -D, -D],
];

/// The room round the listener (module notes).
#[derive(Resource, Default)]
pub struct RoomSize {
    /// The distance each direction's ray last went, game units.
    hits: [f32; RAYS],
    /// The direction cast next.
    next: usize,
    /// Whole rounds cast in this interior.
    rounds: u32,
    /// Metres; `None` until a whole round.
    mean_free: Option<f32>,
    /// The interior measured.
    cell: Option<u32>,
}

impl RoomSize {
    /// The mean free path round the listener, metres: `None` outside and until one whole
    /// round of rays in this interior.
    pub fn mean_free_metres(&self) -> Option<f32> {
        self.mean_free.filter(|_| self.cell.is_some() && self.rounds > 0)
    }
}

/// The arithmetic mean of `hits` (game units), in metres; 0 for none.
pub fn mean_of(hits: &[f32]) -> f32 {
    if hits.is_empty() {
        return 0.0;
    }
    hits.iter().sum::<f32>() / hits.len() as f32 / crate::sfx::UNITS_PER_METRE
}

/// Casts [`RAYS_A_FRAME`] rays of the round and, after each whole round, updates the
/// mean free path (module notes).
pub(crate) fn measure(mut size: ResMut<RoomSize>, loc: Res<crate::Location>, player: Option<Res<crate::player::Player>>, phys: Option<ResMut<crate::phys::PhysState>>) {
    let Some(cell) = loc.interior else {
        if size.cell.is_some() || size.rounds > 0 || size.mean_free.is_some() {
            *size = RoomSize::default();
        }
        return;
    };
    if size.cell != Some(cell) {
        *size = RoomSize { cell: Some(cell), ..default() };
        return;
    }
    let (Some(player), Some(mut phys)) = (player, phys) else { return };
    let eye = player.eye();
    let filter = crate::audio_occlusion::acoustic_filter();
    for _ in 0..RAYS_A_FRAME {
        let i = size.next;
        let distance = phys.ray(eye, DIRECTIONS[i], FAR, filter.clone()).map_or(FAR, |h| h.distance.clamp(0.0, FAR));
        size.hits[i] = distance;
        size.next = (i + 1) % RAYS;
        if size.next == 0 {
            let mean = mean_of(&size.hits);
            size.mean_free = Some(match size.mean_free {
                Some(old) if size.rounds > 0 => old + 0.5 * (mean - old),
                _ => mean,
            });
            size.rounds += 1;
        }
    }
}

/// The sound effects are told the room's size, for a shot's own tail (`Sfx::room_metres`).
fn tell_sfx(size: Res<RoomSize>, sfx: Option<ResMut<crate::sfx::Sfx>>) {
    let Some(mut sfx) = sfx else { return };
    let metres = size.mean_free_metres();
    if sfx.room_metres != metres {
        sfx.room_metres = metres;
    }
}

/// Added by `crate::sfx::SfxPlugin`.
pub(crate) fn build(app: &mut App) {
    // After physics has stepped, as the occlusion rays are (`SfxSet` runs after
    // `PlaySet::Sync`); `room_bus::follow` reads it a frame later, which is fine.
    app.init_resource::<RoomSize>().add_systems(Update, (measure, tell_sfx).chain().in_set(crate::sfx::SfxStep::Play));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_directions_are_fourteen_distinct_unit_vectors_round_the_listener() {
        let mut sum = [0.0f32; 3];
        for (i, d) in DIRECTIONS.iter().enumerate() {
            let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            assert!((len - 1.0).abs() < 1e-6, "{i}: {len}");
            for (s, c) in sum.iter_mut().zip(d) {
                *s += c;
            }
            for e in &DIRECTIONS[i + 1..] {
                assert_ne!(d, e, "{i}");
            }
        }
        assert!(sum.iter().all(|s| s.abs() < 1e-6), "{sum:?}");
    }

    #[test]
    fn the_mean_is_in_metres() {
        let u = crate::sfx::UNITS_PER_METRE;
        assert_eq!(mean_of(&[]), 0.0);
        assert!((mean_of(&[u; RAYS]) - 1.0).abs() < 1e-6);
        assert!((mean_of(&[2.0 * u, 4.0 * u]) - 3.0).abs() < 1e-6);
    }

    #[test]
    fn no_answer_outside_or_before_a_round() {
        let mut s = RoomSize::default();
        assert_eq!(s.mean_free_metres(), None);
        s.mean_free = Some(4.0);
        assert_eq!(s.mean_free_metres(), None, "outside");
        s.cell = Some(1);
        assert_eq!(s.mean_free_metres(), None, "no whole round yet");
        s.rounds = 1;
        assert_eq!(s.mean_free_metres(), Some(4.0));
    }
}
