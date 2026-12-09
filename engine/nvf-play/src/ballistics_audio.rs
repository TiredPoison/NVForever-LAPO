//! Bullets passing the listener under the advanced renderer: the crack of a supersonic
//! one, timed and placed by its shock cone, and the pass of a slower one
//! (`fnv_ballistics_audio`, which has the geometry and the one-cue-a-projectile state;
//! this module feeds it and plays what it gives) [design: the advanced audio proposal,
//! section 7; the "Bullet cracks" row].
//!
//! - **Who plays a bullet's pass.** Exactly one of three, in this order: BulletSnap when
//!   its INI and sounds are installed (`crate::bullet_snap`, untouched: when and where a
//!   mod's sounds play is not changed without the owner's word); else this module, with
//!   the advanced renderer and the row on ([`BallisticAudio::owns`]); else the original's
//!   rule (nvforever `own_sounds`: the sound at the nearest point of the path).
//! - **Which projectiles.** Those the data flags "Supersonic" (the bullets) and that
//!   name a sound: the same ones the original's rule plays, and the same sound (the
//!   PROJ's own, `FXBulletWhiz` for the masters' bullets). One that is in fact slower
//!   than sound passes as the slower pass. A projectile without the flag keeps its own
//!   following sound whatever its speed (`fnv_ballistics_audio::treatment`). Never the
//!   listener's own shot, never a mine, a grenade or a rocket (`eligible`, as BulletSnap).
//! - **Where and when.** `combat::fly` gives the stretch each projectile flew this frame
//!   ([`Flown`]; hitscan shots fly as their drawn flights do). A crack is heard from the
//!   point of the path its shock left, when the shock arrives: before the weapon's
//!   report from further away, which is how a shooter's distance is heard. With the
//!   "Distance sound" row on, `sfx` holds every placed sound back by its distance, so the
//!   sound is started that much earlier (when the shock left the path) and arrives on
//!   time; with it off it is started at the arrival.
//! - **How loud.** The sound's own fall-off from the place it is heard from, times the
//!   crate's miss-distance curve; a path that misses by more than the sound's maximum
//!   distance makes no cue (the original's rule has the same reach).
//! - **How many.** At most [`MOST_AT_ONCE`] in any [`AT_ONCE_WINDOW`]: a shotgun's
//!   pellets pass as a few cracks, not as many.
//! - **The slower pass moves.** Its sound is started [`PASS_LEAD`] before the bullet is
//!   heard nearest (or at once, when that is found later than that: a near pass is
//!   known only as it happens), that far back along the path, and moves with the bullet
//!   (`sfx::Moving`): it sweeps past the head and, with the Doppler cue on, its pitch
//!   falls as it goes by. As loud as at the nearest point. A crack does not move: it is
//!   the shock, heard from the point that made it.
//! - **A glancing shot goes on** ([`glance`]). The data has no ricochet sound (no SOUN
//!   and no file of the masters' is one [observed: FalloutNV.esm's records and
//!   `Fallout - Sound.bsa`'s folders, 2026-12-08]), so none is made up: a bullet that
//!   meets stone or metal at under [`GLANCE_ANGLE`] from the surface is, one time in
//!   [`GLANCE_ONE_IN`], heard going on, its own pass sound moving off along the
//!   reflection at [`GLANCE_SPEED`] and falling in pitch as it goes [design: ours,
//!   believable before exact; anyone's shot, the listener's too]. It counts toward the
//!   sounds at once.
//! - Not built yet [design, proposal 7.4, 7.8, 7.10]: the ground's reflection of a
//!   crack, tiers by importance, and cracks for unflagged projectiles over the speed of
//!   sound (the owner's call).
//!
//! An exit line: `ballistic audio: …`.

use std::collections::HashMap;

use bevy::prelude::*;
use fnv_ballistics_audio::{treatment, Cue, Segment, Tracker, Treatment, SPEED_OF_SOUND};
use fnv_sim::FormId;

use crate::audio_stage::{Acoustics, Stage, StageKind};
use crate::player::Player;
use crate::sfx::{ScaledSound, Sfx, SfxSet, SfxSettings};
use crate::PlaySet;

/// The most pass-by sounds started within [`AT_ONCE_WINDOW`] seconds.
pub const MOST_AT_ONCE: usize = 4;
pub const AT_ONCE_WINDOW: f64 = 0.1;

/// How long before a slower bullet is nearest its pass begins (seconds) [design: time
/// for the pitch to be heard high before it falls; the masters' whiz is a short sound].
pub const PASS_LEAD: f64 = 0.12;

/// The steepest a shot meets a surface and still glances off (the sine of the angle
/// between its way and the surface: about 25 degrees) [design].
pub const GLANCE_ANGLE: f32 = 0.42;

/// One glancing shot in this many is heard going on [design: an accent, not a rule].
pub const GLANCE_ONE_IN: u32 = 2;

/// How fast the sound of one moves off (game units a second, about 130 m/s) and how
/// loud it is beside a pass [design].
pub const GLANCE_SPEED: f32 = 9000.0;
pub const GLANCE_GAIN: f32 = 0.7;

/// The velocity a shot flying along `dir` goes on with after meeting a surface of
/// `normal` and impact material `material` (`fnv_combat::fx::impact_material`): `None`
/// when it does not glance (too steep, a soft thing, nothing to reflect off).
pub fn glance(dir: [f32; 3], normal: [f32; 3], material: &str) -> Option<[f32; 3]> {
    if !matches!(material, "stone" | "metal" | "hollow_metal") {
        return None;
    }
    let len = |v: [f32; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let (dl, nl) = (len(dir), len(normal));
    if !(dl > 1e-6 && nl > 1e-6) {
        return None;
    }
    let (d, n) = (dir.map(|c| c / dl), normal.map(|c| c / nl));
    let into = d[0] * n[0] + d[1] * n[1] + d[2] * n[2];
    // Into the surface, and shallow.
    (into < 0.0 && -into < GLANCE_ANGLE).then(|| std::array::from_fn(|i| (d[i] - 2.0 * into * n[i]) * GLANCE_SPEED))
}

/// The stretch a projectile flew this frame.
#[derive(Clone, Copy, Debug)]
pub struct Flown {
    /// Its number among the drawn projectiles (`combat::ShotVisual::id`).
    pub id: u64,
    pub from: [f32; 3],
    pub to: [f32; 3],
    /// Game units a second.
    pub speed: f32,
    /// Its PROJ.
    pub projectile: FormId,
    /// Fired by the listener.
    pub own: bool,
    /// A bullet in flight: not a mine, a grenade or a rocket (`combat::fly`'s rule for
    /// BulletSnap).
    pub eligible: bool,
}

/// A cue waiting for its moment.
#[derive(Clone, Copy, Debug)]
struct Due {
    start: f64,
    sound: FormId,
    from: [f32; 3],
    gain: f32,
    velocity: Option<[f32; 3]>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct BallisticStats {
    pub cracks: u32,
    pub passes: u32,
    /// Started after their moment (a long frame, or a shock already past when found).
    pub late: u32,
    /// Not started: too many at once.
    pub thinned: u32,
    /// Glancing shots heard going on.
    pub glances: u32,
}

/// The state of bullets' pass-by sounds under the advanced renderer.
#[derive(Resource, Default)]
pub struct BallisticAudio {
    on: bool,
    tracker: Tracker,
    flown: Vec<Flown>,
    /// The sound of each tracked projectile, and its velocity as last flown.
    sounds: HashMap<u64, (FormId, [f32; 3])>,
    due: Vec<Due>,
    /// Game seconds since the run began, as this module counts them.
    clock: f64,
    /// When the last few sounds were started.
    started: Vec<f64>,
    /// Glancing shots met, for one in [`GLANCE_ONE_IN`].
    glancing: u32,
    pub stats: BallisticStats,
}

impl BallisticAudio {
    /// This module plays bullets' passes this run (module notes): `combat::fly` feeds it
    /// and the original's whiz stands down.
    pub fn owns(&self) -> bool {
        self.on
    }

    /// A stretch flown this frame.
    pub fn push(&mut self, flown: Flown) {
        if self.on {
            self.flown.push(flown);
        }
    }

    /// The projectiles still in flight: the others have ended (a cue of theirs still
    /// pending is kept until it is due).
    pub fn retain_active(&mut self, active: impl Fn(u64) -> bool) {
        if !self.on {
            return;
        }
        let ended: Vec<u64> = self.sounds.keys().copied().filter(|&id| !active(id) && !self.flown.iter().any(|f| f.id == id)).collect();
        for id in ended {
            self.tracker.end(id);
        }
    }

    /// Forget every projectile (travel to another place).
    pub fn clear_tracking(&mut self) {
        self.tracker.clear();
        self.flown.clear();
        self.sounds.clear();
        self.due.clear();
    }

    /// A shot landed on the world: the sound of it going on, when it glances and this
    /// is the one in [`GLANCE_ONE_IN`] (module notes).
    fn landed(&mut self, sfx: &Sfx, shot: &crate::world_sounds::ShotLanded, material: &str) -> Option<ScaledSound> {
        let p = sfx.forms.projectiles.get(&shot.projectile?)?;
        let sound = p.sound.filter(|id| p.supersonic && sfx.forms.sounds.contains_key(id))?;
        self.glanced(sound, shot.point, glance(shot.dir, shot.normal, material)?)
    }

    fn glanced(&mut self, sound: FormId, point: [f32; 3], velocity: [f32; 3]) -> Option<ScaledSound> {
        self.glancing += 1;
        if !self.glancing.is_multiple_of(GLANCE_ONE_IN) {
            return None;
        }
        let clock = self.clock;
        self.started.retain(|t| clock - t < AT_ONCE_WINDOW);
        if self.started.len() >= MOST_AT_ONCE {
            self.stats.thinned += 1;
            return None;
        }
        self.started.push(clock);
        self.stats.glances += 1;
        Some(ScaledSound { sound, at: Some(point), gain: GLANCE_GAIN, velocity: Some(velocity) })
    }

    /// Takes this frame's stretches (heard from `eye`), moves the clock on by `dt` and
    /// gives the sounds to start now: each with its place and gain.
    fn step(&mut self, sfx: &Sfx, eye: [f32; 3], dt: f64, held_back_by_distance: bool) -> Vec<ScaledSound> {
        for f in std::mem::take(&mut self.flown) {
            if f.own || !f.eligible {
                continue;
            }
            let Some(p) = sfx.forms.projectiles.get(&f.projectile) else { continue };
            let Some((sound, s)) = p.sound.and_then(|id| Some((id, sfx.forms.sounds.get(&id)?))) else { continue };
            if treatment(p.supersonic, f.speed, SPEED_OF_SOUND, false) == Treatment::Vanilla {
                continue;
            }
            self.observe(&f, sound, s.max_distance, eye);
        }
        self.advance(eye, dt, held_back_by_distance)
    }

    /// A stretch of a projectile whose pass sounds `sound`, heard up to `reach` from its
    /// path: flown in the frame that began at the clock's time.
    fn observe(&mut self, f: &Flown, sound: FormId, reach: f32, eye: [f32; 3]) {
        let d = [f.to[0] - f.from[0], f.to[1] - f.from[1], f.to[2] - f.from[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let velocity = if len > 1e-3 && f.speed.is_finite() { d.map(|c| c / len * f.speed) } else { [0.0; 3] };
        self.sounds.insert(f.id, (sound, velocity));
        self.tracker.observe(f.id, Segment { t0: self.clock, from: f.from, to: f.to, speed: f.speed }, reach, eye);
    }

    /// Moves the clock on by `dt`; the sounds to start now.
    fn advance(&mut self, eye: [f32; 3], dt: f64, held_back_by_distance: bool) -> Vec<ScaledSound> {
        self.clock += dt.max(0.0);
        let clock = self.clock;
        for cue in self.tracker.poll(clock, eye, held_back_by_distance) {
            let Some(&(sound, v)) = self.sounds.get(&cue.id()) else { continue };
            let from = cue.from();
            let travel = ((from[0] - eye[0]).powi(2) + (from[1] - eye[1]).powi(2) + (from[2] - eye[2]).powi(2)).sqrt() / SPEED_OF_SOUND;
            let start = if held_back_by_distance { cue.arrive() - travel as f64 } else { cue.arrive() };
            debug!("ballistic audio: projectile {} {:?}", cue.id(), cue);
            match cue {
                Cue::ShockCrack { .. } => {
                    self.stats.cracks += 1;
                    self.due.push(Due { start, sound, from, gain: cue.gain(), velocity: None });
                }
                // Begun early and back along the path, to move past (module notes); `sfx`
                // holds it back by the nearest point's distance, which `from` is.
                Cue::FlyBy { .. } => {
                    self.stats.passes += 1;
                    let back = std::array::from_fn(|i| from[i] - v[i] * PASS_LEAD as f32);
                    self.due.push(Due { start: (start - PASS_LEAD).max(clock), sound, from: back, gain: cue.gain(), velocity: Some(v) });
                }
            }
        }
        let tracker = &self.tracker;
        self.sounds.retain(|id, _| tracker.state(*id).is_some());
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.due.len() {
            if self.due[i].start > clock {
                i += 1;
                continue;
            }
            let d = self.due.swap_remove(i);
            self.started.retain(|t| clock - t < AT_ONCE_WINDOW);
            if self.started.len() >= MOST_AT_ONCE {
                self.stats.thinned += 1;
                continue;
            }
            // More than a frame and a half behind its moment.
            if clock - d.start > 0.025 {
                self.stats.late += 1;
            }
            self.started.push(clock);
            out.push(ScaledSound { sound: d.sound, at: Some(d.from), gain: d.gain, velocity: d.velocity });
        }
        out
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn tick(
    mut b: ResMut<BallisticAudio>,
    stage: Option<Res<Stage>>,
    acoustics: Option<Res<Acoustics>>,
    snap: Option<Res<crate::bullet_snap::BulletSnap>>,
    player: Option<Res<Player>>,
    sfx: Option<Res<Sfx>>,
    settings: Option<Res<SfxSettings>>,
    time: Res<Time>,
    mut landed: MessageReader<crate::world_sounds::ImpactPicked>,
    mut scaled: MessageWriter<ScaledSound>,
) {
    let on = stage.is_some_and(|s| s.kind() == StageKind::Advanced) && acoustics.is_some_and(|a| a.ballistics()) && !snap.is_some_and(|s| s.active());
    if on != b.on {
        b.on = on;
        b.clear_tracking();
        info!("ballistic audio: {}", if on { "bullets crack as they pass" } else { "off" });
    }
    let (true, Some(player), Some(sfx)) = (on, player, sfx) else {
        b.flown.clear();
        landed.clear();
        return;
    };
    for i in landed.read() {
        if let Some(sound) = i.shot.as_ref().and_then(|shot| b.landed(&sfx, shot, i.material)) {
            scaled.write(sound);
        }
    }
    let held_back = settings.is_some_and(|s| s.distance);
    for sound in b.step(&sfx, player.eye(), time.delta_secs() as f64, held_back) {
        scaled.write(sound);
    }
}

fn report(mut exit: MessageReader<AppExit>, b: Res<BallisticAudio>) {
    let s = b.stats;
    if exit.read().last().is_some() && s != BallisticStats::default() {
        info!("ballistic audio: {} cracks, {} slower passes, {} glancing shots heard going on; {} started late, {} thinned out", s.cracks, s.passes, s.glances, s.late, s.thinned);
    }
}

pub fn build(app: &mut App) {
    app.init_resource::<BallisticAudio>().add_message::<crate::world_sounds::ImpactPicked>().add_systems(Update, tick.after(PlaySet::Activation).before(SfxSet)).add_systems(Last, report);
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHIZ: FormId = FormId(0x0000_0A01);

    fn on() -> BallisticAudio {
        BallisticAudio { on: true, ..Default::default() }
    }

    fn bullet(id: u64, from: [f32; 3], to: [f32; 3]) -> Flown {
        Flown { id, from, to, speed: 60_000.0, projectile: FormId(0x0000_0A02), own: false, eligible: true }
    }

    /// A bullet passes 400 units from the listener: one sound, from the point of the
    /// path its shock left, started in the frame its shock arrives and not before.
    #[test]
    fn a_crack_starts_when_its_shock_arrives() {
        let eye = [9000.0, 400.0, 0.0];
        let flight = bullet(1, [0.0; 3], [20_000.0, 0.0, 0.0]);
        let due = fnv_ballistics_audio::shock(&Segment { t0: 0.0, from: flight.from, to: flight.to, speed: flight.speed }, eye, SPEED_OF_SOUND).unwrap();
        let mut b = on();
        b.observe(&flight, WHIZ, 3000.0, eye);
        b.retain_active(|_| false);
        let (mut started, mut at) = (Vec::new(), 0.0);
        for frame in 1..=120 {
            let out = b.advance(eye, 1.0 / 240.0, false);
            if !out.is_empty() {
                at = frame as f64 / 240.0;
            }
            started.extend(out);
        }
        let [s] = started[..] else { panic!("{started:?}") };
        assert_eq!((s.sound, s.at), (WHIZ, Some(due.from)));
        assert!(s.gain > 0.5 && s.gain <= 1.0);
        assert!(at >= due.arrive && at - due.arrive <= 1.0 / 240.0 + 1e-9, "started at {at}, due at {}", due.arrive);
        assert_eq!(b.stats, BallisticStats { cracks: 1, ..Default::default() });
        assert!(b.sounds.is_empty() && b.tracker.is_empty() && b.due.is_empty(), "nothing kept of a finished flight");
    }

    /// With "Distance sound" on, `sfx` holds a placed sound back by its distance: the
    /// crack is started that much earlier, when the shock left the path.
    #[test]
    fn a_crack_is_not_held_back_twice() {
        let eye = [9000.0, 2400.0, 0.0];
        let flight = bullet(1, [0.0; 3], [20_000.0, 0.0, 0.0]);
        let due = fnv_ballistics_audio::shock(&Segment { t0: 0.0, from: flight.from, to: flight.to, speed: flight.speed }, eye, SPEED_OF_SOUND).unwrap();
        let travel = ((due.from[0] - eye[0]).powi(2) + (due.from[1] - eye[1]).powi(2)).sqrt() as f64 / SPEED_OF_SOUND as f64;
        let mut b = on();
        b.observe(&flight, WHIZ, 3000.0, eye);
        let mut at = None;
        for frame in 1..=120 {
            if !b.advance(eye, 1.0 / 240.0, true).is_empty() {
                at = Some(frame as f64 / 240.0);
            }
        }
        let at = at.expect("a crack");
        assert!((at + travel - due.arrive).abs() <= 1.0 / 240.0 + 1e-6, "started at {at}, {travel} s away, due at {}", due.arrive);
    }

    /// A bullet slower than sound: its pass begins before it is nearest, back along the
    /// path, and moves with it.
    #[test]
    fn a_slower_pass_moves_with_the_bullet() {
        let eye = [9000.0, 400.0, 0.0];
        let flight = Flown { speed: 12_000.0, ..bullet(1, [0.0; 3], [20_000.0, 0.0, 0.0]) };
        let mut b = on();
        b.observe(&flight, WHIZ, 3000.0, eye);
        let (mut started, mut at) = (Vec::new(), 0.0);
        for frame in 1..=480 {
            let out = b.advance(eye, 1.0 / 240.0, false);
            if !out.is_empty() {
                at = frame as f64 / 240.0;
            }
            started.extend(out);
        }
        let [s] = started[..] else { panic!("{started:?}") };
        assert_eq!(s.velocity, Some([12_000.0, 0.0, 0.0]));
        let from = s.at.unwrap();
        assert!((from[0] - (9000.0 - 12_000.0 * PASS_LEAD as f32)).abs() < 1.0 && from[1] == 0.0, "{from:?}");
        // Nearest at 0.75 s, heard 400 units' travel later: begun no earlier than the
        // lead before that, and no later than it is heard.
        let heard = 9000.0 / 12_000.0 + 400.0 / SPEED_OF_SOUND as f64;
        assert!(at >= heard - PASS_LEAD - 1e-6 && at <= heard + 1.0 / 240.0 + 1e-6, "started at {at}, heard at {heard}");
        assert_eq!(b.stats, BallisticStats { passes: 1, ..Default::default() }, "and not counted late");
    }

    /// A shallow shot on stone or metal goes on along the reflection; a steep one, one
    /// leaving the surface or one on a soft thing does not. Every other one is heard.
    #[test]
    fn a_glancing_shot_is_heard_going_on() {
        let up = [0.0, 0.0, 1.0];
        let shallow = [1.0, 0.0, -0.2];
        let v = glance(shallow, up, "stone").expect("glances");
        assert!(v[0] > 0.0 && v[2] > 0.0 && v[1] == 0.0, "reflected: {v:?}");
        assert!(((v[0] * v[0] + v[2] * v[2]).sqrt() - GLANCE_SPEED).abs() < 1.0);
        assert!((v[2] / v[0] - 0.2).abs() < 1e-4, "at the angle it came in: {v:?}");
        assert!(glance(shallow, up, "metal").is_some() && glance(shallow, up, "hollow_metal").is_some());
        for soft in ["dirt", "wood", "organic", "grass", "water", "glass", "cloth"] {
            assert_eq!(glance(shallow, up, soft), None, "{soft}");
        }
        assert_eq!(glance([1.0, 0.0, -1.0], up, "stone"), None, "too steep");
        assert_eq!(glance([1.0, 0.0, 0.2], up, "stone"), None, "leaving the surface");
        assert_eq!(glance([0.0; 3], up, "stone"), None);
        assert_eq!(glance(shallow, [0.0; 3], "stone"), None);
        assert_eq!(glance([f32::NAN, 0.0, 0.0], up, "stone"), None);
        let mut b = on();
        let heard: Vec<ScaledSound> = (0..4).filter_map(|_| b.glanced(WHIZ, [10.0, 20.0, 30.0], v)).collect();
        assert_eq!(heard.len(), 4 / GLANCE_ONE_IN as usize);
        assert_eq!((heard[0].sound, heard[0].at, heard[0].velocity, heard[0].gain), (WHIZ, Some([10.0, 20.0, 30.0]), Some(v), GLANCE_GAIN));
        assert_eq!(b.stats, BallisticStats { glances: 2, ..Default::default() });
        // And they count toward the sounds at once.
        let more = (0..40).filter_map(|_| b.glanced(WHIZ, [0.0; 3], v)).count();
        assert_eq!(more, MOST_AT_ONCE - 2);
    }

    #[test]
    fn a_shotguns_pellets_crack_as_a_few() {
        let eye = [9000.0, 400.0, 0.0];
        let mut b = on();
        for id in 0..9u64 {
            b.observe(&bullet(id, [0.0, id as f32, 0.0], [20_000.0, id as f32, 0.0]), WHIZ, 3000.0, eye);
        }
        let started: usize = (0..240).map(|_| b.advance(eye, 1.0 / 240.0, false).len()).sum();
        assert_eq!(started, MOST_AT_ONCE);
        assert_eq!((b.stats.cracks, b.stats.thinned), (9, 9 - MOST_AT_ONCE as u32));
    }

    #[test]
    fn nothing_is_taken_while_it_does_not_own_the_pass() {
        let mut b = BallisticAudio::default();
        assert!(!b.owns());
        b.push(bullet(1, [0.0; 3], [20_000.0, 0.0, 0.0]));
        assert!(b.flown.is_empty());
        b.on = true;
        b.push(bullet(1, [0.0; 3], [20_000.0, 0.0, 0.0]));
        assert_eq!(b.flown.len(), 1);
        b.clear_tracking();
        assert!(b.flown.is_empty());
    }
}
