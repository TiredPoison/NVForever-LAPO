//! When and from where a projectile passing a listener is heard: the timing and geometry
//! of a supersonic bullet's shock ("crack") and of a slower one's pass, and the state
//! that makes it exactly one cue a projectile. Headless: no engine, no audio library, no
//! sound asset. The engine feeds it the stretches a projectile flew each frame and plays
//! the cues it gives (`nvf_play::ballistics_audio`).
//!
//! All of it is NVForever's own [design: the advanced audio proposal, section 7]; what
//! the original does for a bullet passing is its "Supersonic" projectile flag and one
//! sound at the nearest point of the path [documented: GECK wiki Projectile], which the
//! engine keeps when this is off.
//!
//! **The shock** [documented: R. C. Maher, "Summary of Gun Shot Acoustics", Montana State
//! University, 2006, and "Acoustical Characterization of Gunshots", IEEE SAFE 2007: the
//! Mach angle `arcsin(1/M)`, the launch-point geometry, a worked case this crate's tests
//! repeat]. A projectile at speed `v` over the speed of sound `c` (Mach `M = v / c`)
//! drags a cone behind it. For a straight stretch from `O` along the unit vector `d`,
//! flown from time `t0`, and a listener at `L`, with `x = (L - O) · d` and `r` the miss
//! distance:
//!
//! - the shock that reaches `L` left the path at `x_e = x - r / sqrt(M² - 1)`;
//! - it arrives at `t0 + x_e / v + (r / c) · M / sqrt(M² - 1)`;
//! - it is heard from that point of the path, not from the muzzle and not from the
//!   nearest point;
//! - there is none when `x_e` is not on the stretch (a listener beside or behind the
//!   muzzle; a bullet that stopped first) or the speed is not clearly over `c`
//!   ([`MACH_FLOOR`]).
//!
//! No waveform is made here: the engine plays a recorded sound at that time from that
//! place, at a level that falls with the miss distance ([`crack_gain`], a tuning curve of
//! our own, not a derived pressure).
//!
//! **A slower pass** makes no sound of note in the world [documented: Maher 2006, "The
//! subsonic bullet does not produce significant sound"]; games play one, and so does
//! this: heard from the nearest point of the path, when the sound made there arrives
//! ([`pass`]), quieter than a crack ([`FLY_BY_GAIN`]).
//!
//! **One cue a projectile** ([`Tracker`]). Stretches come a frame at a time, a script can
//! change a projectile's speed in flight and the listener moves; a cue handed over must
//! not be handed over again. Each projectile has one state for crack and pass together
//! ([`PassBy`]), so one that cracks and is then slowed does not also whiz.
//!
//! Lengths are in whatever unit the caller uses for all of them (the engine: game units,
//! [`SPEED_OF_SOUND`]); times in seconds.

use std::collections::HashMap;

pub type V3 = [f32; 3];

/// Game units in a metre, and the speed of sound in them a second (343 m/s, air at about
/// 20 °C): the same two numbers `nvf_play::sfx` times a far sound by.
pub const UNITS_PER_METRE: f32 = 70.0;
pub const SPEED_OF_SOUND: f32 = 343.0 * UNITS_PER_METRE;

/// Below this Mach number a stretch has no shock [design: at Mach 1 the cone is a plane
/// and the emission point runs off to infinity; the margin keeps the arithmetic sound and
/// leaves the barely-supersonic to the slower pass].
pub const MACH_FLOOR: f32 = 1.02;

/// A pending cue is handed over when it is due within this many seconds [design: a
/// frame and a little, so the engine can start the sound on time].
pub const COMMIT_HORIZON: f64 = 0.05;

/// The level of a slower pass against a crack at the same miss distance [design: "quieter
/// by a clear margin"].
pub const FLY_BY_GAIN: f32 = 0.6;

fn sub(a: V3, b: V3) -> [f64; 3] {
    [a[0] as f64 - b[0] as f64, a[1] as f64 - b[1] as f64, a[2] as f64 - b[2] as f64]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// A straight stretch of a projectile's flight at one speed, begun at `t0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    pub t0: f64,
    pub from: V3,
    pub to: V3,
    pub speed: f32,
}

/// A listener's place against a stretch: how far along it, how far to the side, and the
/// stretch's direction and length.
struct Beside {
    dir: [f64; 3],
    len: f64,
    x: f64,
    r: f64,
}

impl Segment {
    fn beside(&self, listener: V3) -> Option<Beside> {
        let d = sub(self.to, self.from);
        let len = dot(d, d).sqrt();
        if !len.is_finite() || len <= 1e-6 || !self.speed.is_finite() || self.speed <= 0.0 || !self.t0.is_finite() {
            return None;
        }
        let dir = [d[0] / len, d[1] / len, d[2] / len];
        let rel = sub(listener, self.from);
        let x = dot(rel, dir);
        let side = [rel[0] - x * dir[0], rel[1] - x * dir[1], rel[2] - x * dir[2]];
        let r = dot(side, side).sqrt();
        (x.is_finite() && r.is_finite()).then_some(Beside { dir, len, x, r })
    }

    fn point(&self, b: &Beside, along: f64) -> V3 {
        [0, 1, 2].map(|i| (self.from[i] as f64 + b.dir[i] * along) as f32)
    }
}

/// The shock of a stretch as one listener hears it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shock {
    /// When it arrives.
    pub arrive: f64,
    /// Where on the path it left: where it is heard from.
    pub from: V3,
    pub mach: f32,
    /// The listener's distance from the path's line.
    pub miss: f32,
}

/// The shock of `seg` at `listener`, with sound at `c`; `None` when there is none (module
/// notes).
pub fn shock(seg: &Segment, listener: V3, c: f32) -> Option<Shock> {
    let b = seg.beside(listener)?;
    let (v, c) = (seg.speed as f64, c as f64);
    let m = v / c;
    if !m.is_finite() || c <= 0.0 || m < MACH_FLOOR as f64 {
        return None;
    }
    let root = (m * m - 1.0).sqrt();
    let x_e = b.x - b.r / root;
    if !(0.0..=b.len).contains(&x_e) {
        return None;
    }
    let arrive = seg.t0 + x_e / v + (b.r / c) * m / root;
    Some(Shock { arrive, from: seg.point(&b, x_e), mach: m as f32, miss: b.r as f32 })
}

/// A slower projectile's pass as one listener hears it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pass {
    /// When the sound made at the nearest point arrives.
    pub arrive: f64,
    /// The nearest point of the path.
    pub from: V3,
    pub miss: f32,
}

/// The pass of `seg` by `listener`: only when the nearest point of the path's line lies
/// on the stretch and past its start, so the projectile came closer and then drew away
/// within it. A stretch that only draws away (the listener's own shot) or that ends
/// before the nearest point (it hit something, or the listener) has none.
pub fn pass(seg: &Segment, listener: V3, c: f32) -> Option<Pass> {
    let b = seg.beside(listener)?;
    if b.x <= 0.0 || b.x > b.len || c.is_nan() || c <= 0.0 {
        return None;
    }
    let arrive = seg.t0 + b.x / seg.speed as f64 + b.r / c as f64;
    Some(Pass { arrive, from: seg.point(&b, b.x), miss: b.r as f32 })
}

/// When a shot fired at `t0` from `origin` is heard at `listener`: the report travels at
/// `c`. The engine does not play the report from this (the weapon's own sound is the
/// report, delayed by the renderer); it is here for the order of arrivals: the crack
/// first, then the report.
pub fn muzzle_arrival(t0: f64, origin: V3, listener: V3, c: f32) -> f64 {
    let d = sub(listener, origin);
    t0 + dot(d, d).sqrt() / c as f64
}

/// A crack's level by how far the path misses the listener: full within a thirtieth of
/// `reach`, falling to half at `reach` and nothing past it [design: a tuning curve, to be
/// shaped by ear; the sound's own fall-off with distance still applies on top, from the
/// place the crack is heard from].
pub fn crack_gain(miss: f32, reach: f32) -> f32 {
    if reach.is_nan() || reach <= 0.0 || miss.is_nan() || miss > reach {
        return 0.0;
    }
    let near = reach / 30.0;
    if miss <= near {
        1.0
    } else {
        1.0 - 0.5 * (miss - near) / (reach - near)
    }
}

/// What a projectile's pass is by its record's "Supersonic" flag and its speed [design:
/// proposal 7.6].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Treatment {
    /// The shock model.
    Shock,
    /// The slower pass: a flagged projectile that is not in fact supersonic still asks
    /// for a pass-by sound.
    FlyBy,
    /// Left to the engine as the original has it (its sound follows it).
    Vanilla,
}

/// `unflagged_cracks`: an unflagged projectile over the speed of sound cracks too (a
/// crack the data did not ask for: the owner's call, off until made).
pub fn treatment(authored_supersonic: bool, speed: f32, c: f32, unflagged_cracks: bool) -> Treatment {
    let over = speed / c >= MACH_FLOOR;
    match (authored_supersonic, over) {
        (true, true) => Treatment::Shock,
        (true, false) => Treatment::FlyBy,
        (false, true) if unflagged_cracks => Treatment::Shock,
        (false, _) => Treatment::Vanilla,
    }
}

/// A sound for the engine to play: when, from where, how loud.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cue {
    ShockCrack { id: u64, arrive: f64, from: V3, mach: f32, miss: f32, gain: f32 },
    FlyBy { id: u64, arrive: f64, from: V3, miss: f32, gain: f32 },
}

impl Cue {
    pub fn id(&self) -> u64 {
        match *self {
            Cue::ShockCrack { id, .. } | Cue::FlyBy { id, .. } => id,
        }
    }

    pub fn arrive(&self) -> f64 {
        match *self {
            Cue::ShockCrack { arrive, .. } | Cue::FlyBy { arrive, .. } => arrive,
        }
    }

    pub fn from(&self) -> V3 {
        match *self {
            Cue::ShockCrack { from, .. } | Cue::FlyBy { from, .. } => from,
        }
    }

    pub fn gain(&self) -> f32 {
        match *self {
            Cue::ShockCrack { gain, .. } | Cue::FlyBy { gain, .. } => gain,
        }
    }
}

/// Where one projectile is on the way to its one cue: crack and pass exclude each other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PassBy {
    None,
    /// The stretch is kept so the arrival follows a listener who moves before it is due.
    PendingCrack { seg: Segment, shock: Shock },
    PendingFlyBy { seg: Segment, pass: Pass },
    /// Handed to the engine: final.
    Committed,
}

#[derive(Clone, Copy, Debug)]
struct Track {
    state: PassBy,
    /// The furthest miss distance that still sounds.
    reach: f32,
    ended: bool,
}

/// One state a projectile, by its number ([`PassBy`]).
#[derive(Debug)]
pub struct Tracker {
    tracks: HashMap<u64, Track>,
    c: f32,
}

impl Default for Tracker {
    fn default() -> Self {
        Tracker::new(SPEED_OF_SOUND)
    }
}

impl Tracker {
    /// With sound at `c`, in the caller's length unit a second.
    pub fn new(c: f32) -> Tracker {
        Tracker { tracks: HashMap::new(), c }
    }

    pub fn len(&self) -> usize {
        self.tracks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }

    pub fn clear(&mut self) {
        self.tracks.clear();
    }

    /// The state of projectile `id`, when it is tracked.
    pub fn state(&self, id: u64) -> Option<PassBy> {
        self.tracks.get(&id).map(|t| t.state)
    }

    fn shock_within(&self, seg: &Segment, listener: V3, reach: f32) -> Option<Shock> {
        shock(seg, listener, self.c).filter(|s| s.miss <= reach)
    }

    fn pass_within(&self, seg: &Segment, listener: V3, reach: f32) -> Option<Pass> {
        // Only a stretch with no shock of its own speed passes as a slower one.
        (seg.speed / self.c < MACH_FLOOR).then(|| pass(seg, listener, self.c)).flatten().filter(|p| p.miss <= reach)
    }

    /// A stretch projectile `id` has flown, heard from `listener`; a path that misses by
    /// more than `reach` makes no cue. Each stretch is judged on its own start time and
    /// speed, so a curved path or a change of speed is a run of straight pieces.
    pub fn observe(&mut self, id: u64, seg: Segment, reach: f32, listener: V3) {
        let (s, p) = (self.shock_within(&seg, listener, reach), self.pass_within(&seg, listener, reach));
        let track = self.tracks.entry(id).or_insert(Track { state: PassBy::None, reach, ended: false });
        track.reach = reach;
        track.state = match (track.state, s, p) {
            (PassBy::Committed, _, _) => PassBy::Committed,
            (PassBy::None, Some(shock), _) => PassBy::PendingCrack { seg, shock },
            (PassBy::None, None, Some(pass)) => PassBy::PendingFlyBy { seg, pass },
            // The earlier wavefront is the one heard.
            (PassBy::PendingCrack { shock: had, .. }, Some(shock), _) if shock.arrive < had.arrive => PassBy::PendingCrack { seg, shock },
            // A pending crack outranks a pass; a pass gives way to a crack no later than it.
            (PassBy::PendingFlyBy { pass: had, .. }, Some(shock), _) if shock.arrive <= had.arrive => PassBy::PendingCrack { seg, shock },
            (PassBy::PendingFlyBy { pass: had, .. }, None, Some(pass)) if pass.arrive < had.arrive => PassBy::PendingFlyBy { seg, pass },
            (state, _, _) => state,
        };
    }

    /// Projectile `id` flies no more. A cue still pending stays: the stretch it comes
    /// from was flown (a stretch is only given once flown, so a flight that ends before
    /// the point a cue would come from never made one).
    pub fn end(&mut self, id: u64) {
        if let Some(t) = self.tracks.get_mut(&id) {
            t.ended = true;
        }
    }

    /// The cues due within [`COMMIT_HORIZON`] of `now`, or already past (a long frame:
    /// they are given late, once, not dropped), earliest first. Before that a pending
    /// cue is worked out again for where `listener` is now; one the listener has moved
    /// out of is forgotten, and a later stretch may make another.
    ///
    /// `from_its_start`: the caller starts a cue's sound when it left the path, not when
    /// it arrives (its own player holds a sound back by its distance), so a cue is due
    /// earlier by the time sound takes from its place to the listener.
    pub fn poll(&mut self, now: f64, listener: V3, from_its_start: bool) -> Vec<Cue> {
        let mut cues = Vec::new();
        let c = self.c;
        let lead = |from: V3| {
            let d = sub(from, listener);
            if from_its_start { dot(d, d).sqrt() / c as f64 } else { 0.0 }
        };
        for (&id, t) in self.tracks.iter_mut() {
            match t.state {
                PassBy::PendingCrack { seg, .. } => match shock(&seg, listener, c).filter(|s| s.miss <= t.reach) {
                    Some(s) if s.arrive - lead(s.from) - now <= COMMIT_HORIZON => {
                        t.state = PassBy::Committed;
                        cues.push(Cue::ShockCrack { id, arrive: s.arrive, from: s.from, mach: s.mach, miss: s.miss, gain: crack_gain(s.miss, t.reach) });
                    }
                    Some(shock) => t.state = PassBy::PendingCrack { seg, shock },
                    None => t.state = PassBy::None,
                },
                PassBy::PendingFlyBy { seg, .. } => match pass(&seg, listener, c).filter(|p| p.miss <= t.reach) {
                    Some(p) if p.arrive - lead(p.from) - now <= COMMIT_HORIZON => {
                        t.state = PassBy::Committed;
                        cues.push(Cue::FlyBy { id, arrive: p.arrive, from: p.from, miss: p.miss, gain: FLY_BY_GAIN * crack_gain(p.miss, t.reach) });
                    }
                    Some(pass) => t.state = PassBy::PendingFlyBy { seg, pass },
                    None => t.state = PassBy::None,
                },
                PassBy::None | PassBy::Committed => {}
            }
        }
        self.tracks.retain(|_, t| !(t.ended && matches!(t.state, PassBy::None | PassBy::Committed)));
        cues.sort_by(|a, b| a.arrive().total_cmp(&b.arrive()).then(a.id().cmp(&b.id())));
        cues
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(t0: f64, from: V3, to: V3, speed: f32) -> Segment {
        Segment { t0, from, to, speed }
    }

    /// The published case [documented: Maher 2006, Tables 1 and 2]: a .308 at 831.5 m/s,
    /// sound at 328 m/s, the microphone 6.3 m down range and 3.7 m to the side. Predicted
    /// there: launch point 4.75 m, shock at 18.0 ms, blast at 22.4 ms; measured: the
    /// blast 4.39 ms after the shock.
    #[test]
    fn the_published_rifle_shot_is_timed_as_measured() {
        let flight = seg(0.0, [0.0; 3], [20.0, 0.0, 0.0], 831.5);
        let mic = [6.3, 3.7, 0.0];
        let s = shock(&flight, mic, 328.0).unwrap();
        assert!((s.mach - 2.535).abs() < 0.001, "{}", s.mach);
        assert!((s.from[0] - 4.72).abs() < 0.02 && s.from[1] == 0.0, "{:?}", s.from);
        assert!((s.arrive * 1e3 - 17.95).abs() < 0.05, "{} ms", s.arrive * 1e3);
        assert!((s.miss - 3.7).abs() < 1e-5);
        let blast = muzzle_arrival(0.0, [0.0; 3], mic, 328.0);
        assert!((blast * 1e3 - 22.27).abs() < 0.05, "{} ms", blast * 1e3);
        assert!(((blast - s.arrive) * 1e3 - 4.39).abs() < 0.1, "blast after shock: {} ms", (blast - s.arrive) * 1e3);
    }

    /// The first sound to arrive from anywhere on the path, found by trying every point,
    /// is the shock the formula gives, from the point it gives.
    #[test]
    fn the_shock_is_the_first_arrival_from_the_path() {
        let c = 24_010.0f32;
        for (speed, listener) in [(60_000.0f32, [7000.0f32, 500.0, 0.0]), (30_000.0, [9000.0, 2500.0, 300.0]), (90_000.0, [3000.0, 40.0, -20.0]), (25_500.0, [15_000.0, 800.0, 0.0])] {
            let flight = seg(2.0, [100.0, -50.0, 10.0], [20_100.0, -50.0, 10.0], speed);
            let s = shock(&flight, listener, c).unwrap();
            let (mut best, mut at) = (f64::MAX, 0.0f64);
            let steps = 400_000;
            for i in 0..=steps {
                let along = 20_000.0 * i as f64 / steps as f64;
                let p = [100.0 + along, -50.0, 10.0];
                let d = ((listener[0] as f64 - p[0]).powi(2) + (listener[1] as f64 - p[1]).powi(2) + (listener[2] as f64 - p[2]).powi(2)).sqrt();
                let t = 2.0 + along / speed as f64 + d / c as f64;
                if t < best {
                    (best, at) = (t, along);
                }
            }
            assert!((s.arrive - best).abs() < 1e-6, "speed {speed}: {} against {best}", s.arrive);
            assert!((s.from[0] as f64 - 100.0 - at).abs() < 1.0, "speed {speed}: from {} against {at}", s.from[0]);
        }
    }

    #[test]
    fn the_crack_comes_before_the_report_and_further_before_it_down_range() {
        let c = SPEED_OF_SOUND;
        let flight = seg(0.0, [0.0; 3], [500_000.0, 0.0, 0.0], 60_000.0);
        let mut gap_before = 0.0;
        for x in [2000.0f32, 8000.0, 20_000.0, 60_000.0, 200_000.0] {
            for r in [10.0f32, 300.0, 1500.0] {
                let l = [x, r, 0.0];
                let Some(s) = shock(&flight, l, c) else { panic!("a crack at {l:?}") };
                assert!(s.arrive <= muzzle_arrival(0.0, [0.0; 3], l, c), "{l:?}");
            }
            let l = [x, 300.0, 0.0];
            let gap = muzzle_arrival(0.0, [0.0; 3], l, c) - shock(&flight, l, c).unwrap().arrive;
            assert!(gap > gap_before, "the gap grows with range: {gap} after {gap_before}");
            gap_before = gap;
        }
        // A pass right by the ear: crack and report all but together near the muzzle.
        let near = [300.0, 5.0, 0.0];
        assert!(muzzle_arrival(0.0, [0.0; 3], near, c) - shock(&flight, near, c).unwrap().arrive < 0.01);
    }

    #[test]
    fn no_crack_where_the_cone_does_not_reach() {
        let c = SPEED_OF_SOUND;
        let flight = seg(0.0, [0.0; 3], [10_000.0, 0.0, 0.0], 60_000.0);
        assert!(shock(&flight, [-500.0, 300.0, 0.0], c).is_none(), "behind the muzzle");
        assert!(shock(&flight, [50.0, 3000.0, 0.0], c).is_none(), "beside the muzzle: the cone starts further on");
        assert!(shock(&flight, [30_000.0, 300.0, 0.0], c).is_none(), "the flight ended before the point it would leave from");
        assert!(shock(&seg(0.0, [0.0; 3], [10_000.0, 0.0, 0.0], c * 1.01), [5000.0, 300.0, 0.0], c).is_none(), "barely over the speed of sound");
        assert!(shock(&seg(0.0, [0.0; 3], [10_000.0, 0.0, 0.0], 20_000.0), [5000.0, 300.0, 0.0], c).is_none(), "subsonic");
        assert!(shock(&seg(0.0, [0.0; 3], [0.0; 3], 60_000.0), [5000.0, 300.0, 0.0], c).is_none(), "no length");
        assert!(shock(&seg(0.0, [0.0; 3], [10_000.0, 0.0, 0.0], f32::NAN), [5000.0, 300.0, 0.0], c).is_none());
        assert!(shock(&flight, [f32::NAN, 0.0, 0.0], c).is_none());
    }

    #[test]
    fn the_crack_is_heard_from_where_it_left_the_path_not_from_the_nearest_point() {
        let c = SPEED_OF_SOUND;
        let l = [8000.0, 700.0, 0.0];
        for mach in [1.1f32, 2.0, 3.5] {
            let s = shock(&seg(0.0, [0.0; 3], [20_000.0, 0.0, 0.0], c * mach), l, c).unwrap();
            let back = 700.0 / (mach * mach - 1.0).sqrt();
            assert!((s.from[0] - (8000.0 - back)).abs() < 0.5, "Mach {mach}: {:?}", s.from);
        }
    }

    #[test]
    fn a_slower_pass_is_heard_from_the_nearest_point_when_its_sound_arrives() {
        let c = SPEED_OF_SOUND;
        let flight = seg(1.0, [0.0; 3], [10_000.0, 0.0, 0.0], 12_000.0);
        let p = pass(&flight, [6000.0, 240.1, 0.0], c).unwrap();
        assert_eq!(p.from, [6000.0, 0.0, 0.0]);
        assert!((p.arrive - (1.0 + 0.5 + 0.01)).abs() < 1e-6, "{}", p.arrive);
        assert!((p.miss - 240.1).abs() < 1e-3);
        assert!(pass(&flight, [-10.0, 100.0, 0.0], c).is_none(), "only drawing away: the listener's own shot");
        assert!(pass(&flight, [0.0, 100.0, 0.0], c).is_none());
        assert!(pass(&flight, [10_500.0, 100.0, 0.0], c).is_none(), "it stopped before the nearest point");
    }

    #[test]
    fn the_flag_and_the_speed_decide_what_a_pass_is() {
        let c = SPEED_OF_SOUND;
        assert_eq!(treatment(true, c * 2.5, c, false), Treatment::Shock);
        assert_eq!(treatment(true, c * 0.8, c, false), Treatment::FlyBy);
        assert_eq!(treatment(false, c * 2.5, c, false), Treatment::Vanilla);
        assert_eq!(treatment(false, c * 2.5, c, true), Treatment::Shock);
        assert_eq!(treatment(false, c * 0.8, c, true), Treatment::Vanilla);
    }

    #[test]
    fn a_crack_is_loudest_close_and_gone_past_its_reach() {
        assert_eq!(crack_gain(0.0, 3000.0), 1.0);
        assert_eq!(crack_gain(100.0, 3000.0), 1.0);
        assert!((crack_gain(3000.0, 3000.0) - 0.5).abs() < 1e-6);
        assert!(crack_gain(1500.0, 3000.0) < crack_gain(500.0, 3000.0));
        assert_eq!(crack_gain(3000.1, 3000.0), 0.0);
        assert_eq!(crack_gain(f32::NAN, 3000.0), 0.0);
        assert_eq!(crack_gain(10.0, 0.0), 0.0);
    }

    /// Flies `path` (points a frame apart at `speed(i)`) past a listener who is at
    /// `listener(frame)`, polling every frame and for a while after; every cue given.
    fn fly(path: &[V3], speed: impl Fn(usize) -> f32, listener: impl Fn(usize) -> V3, reach: f32) -> Vec<Cue> {
        let mut tracker = Tracker::default();
        let (mut now, mut cues) = (0.0f64, Vec::new());
        let mut frame = 0;
        for (i, w) in path.windows(2).enumerate() {
            let v = speed(i);
            tracker.observe(7, seg(now, w[0], w[1], v), reach, listener(frame));
            let d = sub(w[1], w[0]);
            now += dot(d, d).sqrt() / v as f64;
            cues.extend(tracker.poll(now, listener(frame), false));
            frame += 1;
        }
        tracker.end(7);
        for _ in 0..400 {
            now += 0.01;
            cues.extend(tracker.poll(now, listener(frame), false));
            frame += 1;
        }
        assert!(tracker.is_empty(), "a finished flight is forgotten");
        cues
    }

    fn straight(pieces: usize, length: f32) -> Vec<V3> {
        (0..=pieces).map(|i| [length * i as f32 / pieces as f32, 0.0, 0.0]).collect()
    }

    #[test]
    fn a_flight_in_many_pieces_cracks_once_as_the_whole_flight_would() {
        let l = [9000.0, 400.0, 100.0];
        let whole = shock(&seg(0.0, [0.0; 3], [20_000.0, 0.0, 0.0], 60_000.0), l, SPEED_OF_SOUND).unwrap();
        for pieces in [1, 7, 40, 333] {
            let cues = fly(&straight(pieces, 20_000.0), |_| 60_000.0, |_| l, 3000.0);
            let [Cue::ShockCrack { id: 7, arrive, from, miss, gain, .. }] = cues[..] else { panic!("{pieces} pieces: {cues:?}") };
            assert!((arrive - whole.arrive).abs() < 1e-4, "{pieces} pieces: {arrive} against {}", whole.arrive);
            assert!((from[0] - whole.from[0]).abs() < 2.0 && (miss - whole.miss).abs() < 0.5);
            assert!(gain > 0.5 && gain < 1.0);
        }
    }

    #[test]
    fn a_curved_flight_cracks_once() {
        // A shallow arc past the listener.
        let path: Vec<V3> = (0..=60).map(|i| [i as f32 * 400.0, (i as f32 * 0.05).sin() * 300.0, 0.0]).collect();
        let cues = fly(&path, |_| 55_000.0, |_| [12_000.0, 900.0, 0.0], 3000.0);
        assert_eq!(cues.len(), 1, "{cues:?}");
        assert!(matches!(cues[0], Cue::ShockCrack { .. }));
    }

    #[test]
    fn a_bullet_slowed_after_its_crack_does_not_also_whiz() {
        let l = [3000.0, 300.0, 0.0];
        // Supersonic over the first 4000 units (its crack for this listener leaves the
        // path at about 2870), then slowed to a third of the speed of sound.
        let cues = fly(&straight(50, 20_000.0), |i| if i < 10 { 60_000.0 } else { 8000.0 }, |_| l, 3000.0);
        assert_eq!(cues.len(), 1, "{cues:?}");
        assert!(matches!(cues[0], Cue::ShockCrack { .. }));
        // Slowed before the listener: one slower pass, no crack.
        let cues = fly(&straight(50, 20_000.0), |i| if i < 3 { 60_000.0 } else { 8000.0 }, |_| l, 3000.0);
        assert!(matches!(cues[..], [Cue::FlyBy { .. }]), "{cues:?}");
        // Slow, then sped up before the nearest point: the crack only.
        let cues = fly(&straight(50, 20_000.0), |i| if i < 3 { 8000.0 } else { 60_000.0 }, |_| l, 3000.0);
        assert!(matches!(cues[..], [Cue::ShockCrack { .. }]), "{cues:?}");
    }

    #[test]
    fn a_pending_pass_gives_way_to_a_crack_that_arrives_no_later() {
        let (c, l) = (SPEED_OF_SOUND, [3000.0, 300.0, 0.0]);
        let mut t = Tracker::default();
        // A slow stretch past the nearest point: its sound is due at 0.3875 s.
        t.observe(1, seg(0.0, [0.0; 3], [3200.0, 0.0, 0.0], 8000.0), 3000.0, l);
        assert!(matches!(t.state(1), Some(PassBy::PendingFlyBy { .. })));
        // A scripted jump back and a fast stretch whose crack is due first.
        let fast = seg(0.01, [0.0; 3], [6000.0, 0.0, 0.0], 60_000.0);
        assert!(shock(&fast, l, c).unwrap().arrive < 0.3875);
        t.observe(1, fast, 3000.0, l);
        assert!(matches!(t.state(1), Some(PassBy::PendingCrack { .. })));
        // And a pending crack is not undone by a slow stretch.
        t.observe(1, seg(0.2, [6000.0, 0.0, 0.0], [9000.0, 0.0, 0.0], 8000.0), 3000.0, l);
        assert!(matches!(t.state(1), Some(PassBy::PendingCrack { .. })));
        let cues = t.poll(10.0, l, false);
        assert!(matches!(cues[..], [Cue::ShockCrack { id: 1, .. }]), "{cues:?}");
        assert_eq!(t.state(1), Some(PassBy::Committed));
        t.observe(1, fast, 3000.0, l);
        assert!(t.poll(20.0, l, false).is_empty(), "committed is final");
    }

    #[test]
    fn a_flight_that_ends_early_or_misses_widely_makes_no_cue() {
        let l = [9000.0, 400.0, 0.0];
        assert!(fly(&straight(10, 5000.0), |_| 60_000.0, |_| l, 3000.0).is_empty(), "it hit something first");
        assert!(fly(&straight(10, 20_000.0), |_| 60_000.0, |_| [9000.0, 3500.0, 0.0], 3000.0).is_empty(), "past the reach");
        assert!(fly(&straight(10, 20_000.0), |_| 60_000.0, |_| [-200.0, 0.0, 0.0], 3000.0).is_empty(), "the listener's own shot");
        assert!(fly(&straight(10, 20_000.0), |_| 8000.0, |_| [-200.0, 0.0, 0.0], 3000.0).is_empty());
    }

    #[test]
    fn a_cue_is_handed_over_once_when_due_and_late_after_a_long_frame() {
        let l = [9000.0, 2400.0, 0.0];
        let flight = seg(0.0, [0.0; 3], [20_000.0, 0.0, 0.0], 60_000.0);
        let due = shock(&flight, l, SPEED_OF_SOUND).unwrap().arrive;
        let mut t = Tracker::default();
        t.observe(3, flight, 3000.0, l);
        t.end(3);
        assert!(t.poll(due - COMMIT_HORIZON - 0.01, l, false).is_empty(), "not yet");
        assert_eq!(t.len(), 1, "an ended flight is kept while its cue is pending");
        let cues = t.poll(due - COMMIT_HORIZON + 0.001, l, false);
        assert!(matches!(cues[..], [Cue::ShockCrack { id: 3, .. }]));
        assert!(t.poll(due + 1.0, l, false).is_empty() && t.is_empty());
        // A caller that starts the sound when it left the path is given it that much
        // sooner: here the shock travels about 0.11 s from the path to the listener.
        let mut t = Tracker::default();
        t.observe(3, flight, 3000.0, l);
        let travel = 0.109;
        assert!(t.poll(due - travel - COMMIT_HORIZON - 0.01, l, true).is_empty());
        assert_eq!(t.poll(due - travel - COMMIT_HORIZON + 0.01, l, true).len(), 1);
        // A frame that took a second: given late, once.
        let mut t = Tracker::default();
        t.observe(3, flight, 3000.0, l);
        let late = t.poll(due + 1.0, l, false);
        assert!(matches!(late[..], [Cue::ShockCrack { arrive, .. }] if arrive < due + 1.0));
        assert!(t.poll(due + 2.0, l, false).is_empty());
    }

    #[test]
    fn a_listener_who_moves_before_the_crack_is_due_hears_it_from_where_they_are() {
        let flight = seg(0.0, [0.0; 3], [20_000.0, 0.0, 0.0], 60_000.0);
        let (here, there, away) = ([9000.0, 2400.0, 0.0], [9000.0, 1200.0, 0.0], [-3000.0, 2400.0, 0.0]);
        let mut t = Tracker::default();
        t.observe(5, flight, 3000.0, here);
        // Stepped closer to the path before it is due: the arrival is the nearer place's.
        assert!(t.poll(0.0, there, false).is_empty());
        let Some(PassBy::PendingCrack { shock: s, .. }) = t.state(5) else { panic!("pending") };
        assert_eq!(s, shock(&flight, there, SPEED_OF_SOUND).unwrap());
        // Gone behind the muzzle: nothing to hear, and nothing is handed over.
        assert!(t.poll(0.01, away, false).is_empty());
        assert_eq!(t.state(5), Some(PassBy::None));
        assert!(t.poll(5.0, here, false).is_empty());
    }

    #[test]
    fn many_projectiles_each_get_their_own_cue_earliest_first() {
        let l = [9000.0, 400.0, 0.0];
        let mut t = Tracker::default();
        for id in 0..8u64 {
            t.observe(id, seg(id as f64 * 0.001, [0.0, id as f32 * 5.0, 0.0], [20_000.0, id as f32 * 5.0, 0.0], 60_000.0), 3000.0, l);
            t.end(id);
        }
        let cues = t.poll(10.0, l, false);
        assert_eq!(cues.len(), 8);
        assert!(cues.windows(2).all(|w| w[0].arrive() <= w[1].arrive()));
        let mut ids: Vec<u64> = cues.iter().map(Cue::id).collect();
        ids.sort_unstable();
        assert_eq!(ids, (0..8).collect::<Vec<_>>());
        assert!(t.is_empty());
    }
}
