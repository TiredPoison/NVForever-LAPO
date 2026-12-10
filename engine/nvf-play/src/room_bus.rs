//! The listener's room, shared: under the advanced renderer every sound effect sends
//! into one reverb in place of running one of its own (`crate::reverb`'s per-sound
//! reverb, which the vanilla renderer keeps) [design: the advanced audio proposal,
//! phase 6 "listener reverb", built in its cheap form first; the owner's playtest of
//! 2026-12-08].
//!
//! - **Why.** A run's log showed it: with a reverb a sound, each voice lives on for its
//!   room's tail (1.1 s in a Small Room), so a firefight indoors sat at the 64-voice limit
//!   (802 sounds not started) and the audio thread's pulls doubled. One reverb costs the
//!   same whatever plays, and a voice ends with its sound.
//! - **Who sends** ([`RoomBus::send`]): an effect of `crate::sfx` that has a room
//!   (`reverb::for_sound`), at its send, its sink's level ([`StageSpeed::level`]) and its
//!   category's volume; and a spoken line said at a place (`reverb::for_voice`), which
//!   so rings out in the room after its end where its own reverb is cut there (the
//!   original's way, which the vanilla renderer keeps).
//! - **Who plays it** ([`RoomReturn`]): one source in the run-long mixer, which takes
//!   what was sent for each frame through the room's reverb.
//! - **Frame by frame** ([`RING`], [`AHEAD`]). The output pulls a voice many frames at
//!   a time (`audio_out`'s guard: 128 frames a call) and the return one by one, so a
//!   send is not "the frame now being mixed": each voice keeps its own place in a ring
//!   of frames, [`AHEAD`] frames in front of the return when it starts, and writes one
//!   frame after another there. (The first build added a whole pull into one frame: 128
//!   frames as one spike, 375 times a second, which the owner heard indoors as a grainy,
//!   horrible reverb, 2026-12-08.) The room is so heard [`AHEAD`] frames (11 ms) late,
//!   which is a little more of the delay every room already has. A voice that stopped
//!   being pulled (paused) starts in front of the return again.
//! - **A new room** ([`RoomBus::set_room`], [`follow`]): its reverb is made on the main
//!   thread and handed over; the old room's rings out under the new one, so walking
//!   through a door is a crossfade and a shot fired outside still tails off outside.
//! - **Outside** the advanced renderer plays [`crate::reverb::OPEN_AIR`] where the
//!   data names no open-air environment (`reverb::follow`).
//! - **The room's size** [design, to be tuned by ear; the owner's playtest of 2026-12-09
//!   heard a small saloon ring 1.1 s like a big space]: inside, a room's preset (not an
//!   open-air one, not [`crate::reverb::OPEN_AIR`]) is given to the bus sized to the room
//!   measured round the listener (`crate::room_size`'s mean free path,
//!   `crate::reverb::sized`): a small room's decay is shorter and duller than the data's,
//!   never longer, and its returns come sooner and closer together. Until the first
//!   measure, and outside, the data's preset as it is. A new preset is taken at once; a
//!   change of the measured size alone (the decay in tenths of a second, the mean free
//!   path in metres) at most every [`RESIZE_EVERY`], so walking about a room does not rebuild it
//!   every frame. Each room given is logged (`room bus: room …`).
//!
//! An exit line: `room bus: …`.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bevy::prelude::*;
use rodio::Source;

use crate::audio_out::{SoundCategory, SoundVolumes};
use crate::reverb::{Preset, Reverb, RoomReverb};

/// Frames between the return's looks for a new room.
const LOOK_EVERY: u32 = 256;

/// Frames in the ring the voices send into (a power of two).
pub const RING: usize = 8192;

/// Frames in front of the return a voice starts writing: more than the output pulls of
/// a voice at once (128) and than the device takes a time (256), with room to spare.
pub const AHEAD: u64 = 512;

struct Shared {
    /// What the voices sent, a frame a slot (the bits of an `f32`), by frame number
    /// modulo [`RING`]; the return empties a slot as it takes it.
    ring: Box<[AtomicU32]>,
    /// The number of the frame the return takes next.
    at: AtomicU64,
    /// A new room's reverb (`None` inside: no room), until the return takes it.
    next: Mutex<Option<Option<Reverb>>>,
    volumes: SoundVolumes,
    /// Voices that sent into it, and rooms it was given.
    voices: AtomicU64,
    rooms: AtomicU64,
}

/// The shared room of a run (module notes). Cheap to clone.
#[derive(Resource, Clone)]
pub struct RoomBus(Arc<Shared>);

impl std::fmt::Debug for RoomBus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RoomBus({} voices)", self.0.voices.load(Ordering::Relaxed))
    }
}

impl RoomBus {
    /// The bus and the source that plays it: the caller adds the source to a mixer.
    pub fn new(volumes: SoundVolumes) -> (RoomBus, RoomReturn) {
        let ring = (0..RING).map(|_| AtomicU32::new(0)).collect();
        let bus = RoomBus(Arc::new(Shared { ring, at: AtomicU64::new(0), next: Mutex::new(None), volumes, voices: AtomicU64::new(0), rooms: AtomicU64::new(0) }));
        let back = RoomReturn { bus: bus.clone(), now: None, old: None, right: None, look: 0, quiet: 0, quiet_after: 0 };
        (bus, back)
    }

    /// The listener is in `preset`'s room now (`None`: no reverb). Main thread: the
    /// reverb's buffers are made here.
    pub fn set_room(&self, preset: Option<&Preset>) {
        let reverb = preset.map(|p| Reverb::new(p, crate::audio_out::RATE));
        self.0.rooms.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut next) = self.0.next.lock() {
            *next = Some(reverb);
        }
    }

    /// A voice will send into it (for the exit line).
    pub(crate) fn joined(&self) {
        self.0.voices.fetch_add(1, Ordering::Relaxed);
    }

    /// What a category's sounds are played at now (`SoundVolumes::gain`).
    pub(crate) fn category_gain(&self, c: SoundCategory) -> f32 {
        self.0.volumes.gain(c)
    }

    /// The next frame of a voice into the room; `place` is the voice's own (0 at first:
    /// it is put [`AHEAD`] of the return, and again whenever the return has passed it or
    /// it has run too far in front). Audio thread: a few loads and one store (the voices
    /// and the return are pulled by one thread, so nothing is lost between them).
    #[inline]
    pub(crate) fn send(&self, place: &mut u64, x: f32) {
        let at = self.0.at.load(Ordering::Relaxed);
        if *place <= at || *place - at >= (RING as u64) / 2 {
            *place = at + AHEAD;
        }
        if x != 0.0 && x.is_finite() {
            let slot = &self.0.ring[(*place % RING as u64) as usize];
            slot.store((f32::from_bits(slot.load(Ordering::Relaxed)) + x).to_bits(), Ordering::Relaxed);
        }
        *place += 1;
    }

    /// What was sent for the next frame; the return's.
    #[inline]
    fn take(&self) -> f32 {
        let at = self.0.at.load(Ordering::Relaxed);
        let x = f32::from_bits(self.0.ring[(at % RING as u64) as usize].swap(0, Ordering::Relaxed));
        self.0.at.store(at + 1, Ordering::Relaxed);
        x
    }

    fn line(&self) -> String {
        format!("room bus: {} voices sent into the shared room, {} changes of room", self.0.voices.load(Ordering::Relaxed), self.0.rooms.load(Ordering::Relaxed))
    }
}

/// The source that plays the shared room (module notes): stereo at the output's rate,
/// never ending, silent and nearly free while nothing rings.
pub struct RoomReturn {
    bus: RoomBus,
    now: Option<Reverb>,
    /// The room before, ringing out.
    old: Option<Reverb>,
    right: Option<f32>,
    look: u32,
    /// Frames since anything was sent, and after how many the room has died away.
    quiet: usize,
    quiet_after: usize,
}

impl RoomReturn {
    fn take_new_room(&mut self) {
        // Never waits: the main thread holds the lock only to put a reverb in.
        let Ok(mut next) = self.bus.0.next.try_lock() else { return };
        let Some(room) = next.take() else { return };
        drop(next);
        // A room older than the one before is cut (two doors in one tail's time).
        self.old = self.now.take().filter(|_| self.quiet < self.quiet_after);
        self.quiet_after = room.as_ref().map_or(0, |r| r.tail_frames());
        self.quiet = self.quiet_after;
        self.now = room;
    }

    fn frame(&mut self) -> (f32, f32) {
        if self.look == 0 {
            self.look = LOOK_EVERY;
            self.take_new_room();
        }
        self.look -= 1;
        let x = self.bus.take();
        let (mut l, mut r) = (0.0, 0.0);
        if let Some(room) = self.now.as_mut() {
            if x != 0.0 {
                self.quiet = 0;
            } else if self.quiet < self.quiet_after {
                self.quiet += 1;
            }
            if self.quiet < self.quiet_after {
                (l, r) = room.wet_only(x);
            }
        }
        if let Some(old) = self.old.as_mut() {
            match old.tail() {
                Some((ol, or)) => {
                    l += ol;
                    r += or;
                }
                None => self.old = None,
            }
        }
        (l, r)
    }
}

impl Iterator for RoomReturn {
    type Item = rodio::Sample;

    fn next(&mut self) -> Option<rodio::Sample> {
        if let Some(r) = self.right.take() {
            return Some(r);
        }
        let (l, r) = self.frame();
        self.right = Some(r);
        Some(l)
    }
}

impl Source for RoomReturn {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> rodio::ChannelCount {
        std::num::NonZero::new(2).unwrap()
    }

    fn sample_rate(&self) -> rodio::SampleRate {
        std::num::NonZero::new(crate::audio_out::RATE).unwrap()
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// Seconds of real time between two changes of a room's size alone (module notes, "The
/// room's size") [design].
const RESIZE_EVERY: Duration = Duration::from_millis(1500);

/// The bus is told the listener's room when it changes (`reverb::follow` decides it),
/// sized to the room measured round the listener (module notes, "The room's size").
fn follow(
    bus: Option<Res<RoomBus>>,
    room: Res<RoomReverb>,
    settings: Option<Res<crate::sfx::SfxSettings>>,
    size: Option<Res<crate::room_size::RoomSize>>,
    // The preset's name, the sized decay in tenths of a second (0: not sized) and the
    // mean free path in whole metres.
    mut told: Local<Option<(Option<&'static str>, u32, u32)>>,
    mut resized: Local<Option<Instant>>,
) {
    let Some(bus) = bus else { return };
    let preset = room.preset.filter(|_| settings.is_none_or(|s| s.reverb));
    let metres = preset.filter(|p| !p.outdoor() && p.name != crate::reverb::OPEN_AIR.name).and_then(|_| size.as_ref().and_then(|s| s.mean_free_metres()));
    let sized = preset.zip(metres).map(|(p, m)| crate::reverb::sized(p, m));
    let decay = sized.map_or(0, |s| (s.decay_time * 10.0).round().max(1.0) as u32);
    let now = (preset.map(|p| p.name), decay, metres.map_or(0, |m| m.round().clamp(0.0, 1000.0) as u32));
    if *told == Some(now) {
        return;
    }
    // A new room is taken at once, and so is a room's first size or its loss; a room
    // whose measured size alone moved, at most every [`RESIZE_EVERY`].
    let resizing = told.is_some_and(|(name, before, _)| name == now.0 && before != 0 && now.1 != 0);
    if resizing && resized.is_some_and(|t| t.elapsed() < RESIZE_EVERY) {
        return;
    }
    *told = Some(now);
    *resized = Some(Instant::now());
    tell(&bus, preset, sized.as_ref(), metres);
}

/// Gives the bus its room, the sized one when there is one, and logs it.
fn tell(bus: &RoomBus, preset: Option<&'static Preset>, sized: Option<&Preset>, metres: Option<f32>) {
    match (preset, sized, metres) {
        (Some(p), Some(s), Some(m)) => {
            info!("room bus: room {}, decay {:.2} s (the data's {:.2} s), first return {:.0} ms, density {:.0} %, mean free path {m:.1} m", p.name, s.decay_time, p.decay_time, s.reflections_delay * 1000.0, s.density);
            bus.set_room(Some(s));
        }
        (Some(p), _, _) => {
            info!("room bus: room {}, decay {:.2} s", p.name, p.decay_time);
            bus.set_room(Some(p));
        }
        (None, _, _) => {
            info!("room bus: no room");
            bus.set_room(None);
        }
    }
}

fn report(mut exit: MessageReader<AppExit>, bus: Option<Res<RoomBus>>) {
    if let (Some(_), Some(bus)) = (exit.read().last(), bus) {
        info!("{}", bus.line());
    }
}

/// Added by `crate::sfx::SfxPlugin`.
pub(crate) fn build(app: &mut App) {
    app.add_systems(Update, follow.after(crate::reverb::follow).before(crate::PlaySet::Activation)).add_systems(Last, report);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reverb::{preset, OPEN_AIR};

    fn energy(back: &mut RoomReturn, frames: usize) -> f32 {
        (0..frames * 2).map(|_| back.next().unwrap().powi(2)).sum()
    }

    #[test]
    fn what_is_sent_rings_in_the_room_and_dies_away() {
        let (bus, mut back) = RoomBus::new(SoundVolumes::default());
        let mut place = 0;
        assert_eq!(energy(&mut back, 2000), 0.0, "no room: silence");
        bus.send(&mut place, 1.0);
        assert_eq!(energy(&mut back, 2000), 0.0, "and what was sent with no room is gone");
        bus.set_room(preset(Some("Small Room")));
        assert_eq!(energy(&mut back, 2000), 0.0, "a room nothing was sent into is silent");
        let mut other = 0;
        bus.send(&mut place, 0.5);
        bus.send(&mut other, 0.5);
        let ringing = energy(&mut back, 24_000);
        assert!(ringing > 1e-4, "{ringing}");
        // Small Room rings 1.1 s: long after, nothing, and nothing is worked out.
        energy(&mut back, 96_000);
        assert_eq!(energy(&mut back, 4800), 0.0);
        assert_eq!(back.quiet, back.quiet_after);
        // Broken samples never reach the room.
        bus.send(&mut place, f32::NAN);
        bus.send(&mut place, f32::INFINITY);
        assert_eq!(energy(&mut back, 4800), 0.0);
    }

    #[test]
    fn the_room_before_rings_out_under_the_new_one() {
        let (bus, mut back) = RoomBus::new(SoundVolumes::default());
        bus.set_room(preset(Some("Small Room")));
        energy(&mut back, 512);
        let mut place = 0;
        bus.send(&mut place, 1.0);
        energy(&mut back, 2400);
        // Out of the door: the shot still tails off, though nothing new is sent.
        bus.set_room(Some(&OPEN_AIR));
        let after = energy(&mut back, 9600);
        assert!(after > 1e-6, "{after}");
        assert!(back.old.is_some() && back.now.is_some());
        energy(&mut back, 96_000);
        assert!(back.old.is_none(), "and then it is let go");
        // No room at all (reverb switched off): the last one rings out, then silence.
        bus.send(&mut place, 1.0);
        energy(&mut back, 1024);
        bus.set_room(None);
        energy(&mut back, 512);
        assert!(back.now.is_none() && back.old.is_some());
        energy(&mut back, 200_000);
        assert_eq!(energy(&mut back, 4800), 0.0);
    }

    /// The regression of 2026-12-08: a voice is pulled 128 frames at a time and the
    /// return one by one. Every frame sent comes back as its own frame, in order,
    /// [`AHEAD`] frames on; never a pull's worth in one.
    #[test]
    fn a_voice_pulled_in_bursts_is_taken_frame_by_frame() {
        let (bus, _back) = RoomBus::new(SoundVolumes::default());
        let (mut place, mut sent, mut taken) = (0, 0u32, Vec::new());
        for _ in 0..40 {
            for _ in 0..128 {
                sent += 1;
                bus.send(&mut place, sent as f32);
            }
            taken.extend((0..128).map(|_| bus.take()));
        }
        let first = taken.iter().position(|x| *x != 0.0).expect("something came back");
        assert_eq!(first, AHEAD as usize);
        for (i, x) in taken[first..].iter().enumerate() {
            assert_eq!(*x, (i + 1) as f32, "frame {i}");
        }
        // Two voices' frames for the same moment add up, each in its own frame.
        let (mut a, mut b) = (0, 0);
        for _ in 0..128 {
            bus.send(&mut a, 1.0);
        }
        for _ in 0..128 {
            bus.send(&mut b, 0.5);
        }
        let later: Vec<f32> = (0..AHEAD as usize + 128).map(|_| bus.take()).collect();
        assert!(later.iter().filter(|x| **x == 1.5).count() == 128, "{:?}", &later[AHEAD as usize - 2..AHEAD as usize + 4]);
        // A voice the output stopped pulling (paused) starts in front of the return again.
        let mut paused = 0;
        bus.send(&mut paused, 1.0);
        for _ in 0..3 * RING {
            bus.take();
        }
        bus.send(&mut paused, 0.25);
        let after: Vec<f32> = (0..AHEAD as usize + 1).map(|_| bus.take()).collect();
        assert_eq!(after.iter().position(|x| *x == 0.25), Some(AHEAD as usize));
    }

    #[test]
    fn the_exit_line_counts() {
        let (bus, _back) = RoomBus::new(SoundVolumes::default());
        bus.joined();
        bus.set_room(None);
        assert_eq!(bus.line(), "room bus: 1 voices sent into the shared room, 1 changes of room");
    }
}
