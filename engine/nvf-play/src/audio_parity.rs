//! Sample-for-sample checks of the ways one sound is played (tests only): the place, room,
//! air and voice filter the spatial stage gives a sound (`crate::audio_stage`), rendered
//! through the real output ([`crate::audio_out::test_output`]: the mixers, the category
//! gain, the limiter) from synthetic sounds only, no files.
//!
//! [`cases`] lists every way `crate::sfx` and `crate::voice` ask for a sound, as the
//! [`VoiceSpec`] they give the stage; [`Case::render`] plays one in a fresh app and gives
//! back what the output played. When the stage was put in, each case was rendered through
//! the constructor it replaced (`sfx::PcmSound`'s pan, reverb and air; `sfx::Panned`) and
//! through the stage and compared bit for bit (the commit before those constructors
//! went). A later change to how a voice is rendered, or a second stage that must play
//! what this one plays, proves itself the same way: render both and call
//! [`assert_same_samples`]. Here the table is checked to render the same twice (the
//! ground such a comparison stands on), and facts about the paths are pinned down.

use bevy::asset::Assets;
use bevy::audio::{AudioPlayer, AudioSink, PlaybackSettings, Volume};
use bevy::prelude::*;

use crate::audio_out::{test_output, Played, AudioOut, SoundCategory, LIMIT_LOOKAHEAD};
use crate::audio_stage::{AdvancedStage, Stage, StageSpeed, Staged, Voice, VoiceFilters, VoiceSpec};
use crate::reverb::{self, RoomSend};
use crate::sfx::{Air, Pan, PcmSound};
use Signal::{Impulse, Noise, Sine};

/// The output's rate (`audio_out`'s mixers: 48 kHz stereo).
const OUT_RATE: usize = 48_000;
/// Stereo frames rendered of each case: one second.
const RENDER_FRAMES: usize = OUT_RATE;
/// Seconds of each synthetic sound.
const SOURCE_SECONDS: f32 = 0.25;
/// The gain a one-shot effect is asked to play at (a [`PlaybackSettings`] volume below 1,
/// as `sfx` gives its sounds).
const EFFECT_GAIN: f32 = 0.8;

/// Plays the one sound `spawn` puts into a fresh app (its `AudioPlayer<T>` asset added to
/// `Assets<T>`, which is there), attaches it to the output with one update, and pulls
/// `frames` stereo frames from the output: the samples, interleaved.
pub(crate) fn render<T: Played>(frames: usize, spawn: impl FnOnce(&mut World)) -> Vec<f32> {
    let mut app = App::new();
    app.init_resource::<Assets<T>>();
    test_output::<T>(&mut app);
    spawn(app.world_mut());
    // `play_queued` (PostUpdate) attaches the sink in the first update.
    app.update();
    let mut attached = app.world_mut().query_filtered::<(), (With<AudioPlayer<T>>, With<AudioSink>)>();
    assert_eq!(attached.iter(app.world()).count(), 1, "one sound attached to the output after one update");
    let mut out = Vec::with_capacity(2 * frames);
    app.world().resource::<AudioOut>().drain_into(2 * frames, &mut out);
    out
}

/// Adds `asset` and spawns its player, as `sfx` and `voice` spawn theirs.
fn spawn_sound<T: Played>(world: &mut World, asset: T, playback: PlaybackSettings, category: SoundCategory) {
    let handle = world.resource_mut::<Assets<T>>().add(asset);
    world.spawn((AudioPlayer::<T>(handle), playback, category));
}

/// Panics unless `a` and `b` hold the same samples, bit for bit (so `0.0` and `-0.0`
/// differ, and a NaN equals the same NaN): the case's name, both lengths, the first
/// sample that differs and the two values.
pub(crate) fn assert_same_samples(name: &str, a: &[f32], b: &[f32]) {
    if let Some(i) = a.iter().zip(b).position(|(x, y)| x.to_bits() != y.to_bits()) {
        panic!(
            "{name}: sample {i} differs (frame {}, {}): {:?} vs {:?} (bits {:#010x} vs {:#010x}); lengths {} and {}",
            i / 2,
            if i % 2 == 0 { "left" } else { "right" },
            a[i],
            b[i],
            a[i].to_bits(),
            b[i].to_bits(),
            a.len(),
            b.len(),
        );
    }
    if a.len() != b.len() {
        let i = a.len().min(b.len());
        panic!("{name}: lengths differ: {} and {}; the same up to sample {i}, then {:?} vs {:?}", a.len(), b.len(), a.get(i), b.get(i));
    }
}

/// Whether `a` and `b` hold the same samples, bit for bit.
fn same(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
}

/// One way a sound is played: its name, the sound, what the stage is asked for it, and
/// the settings and category its entity is spawned with.
#[derive(Clone)]
pub(crate) struct Case {
    pub name: String,
    pub sound: PcmSound,
    pub spec: VoiceSpec,
    pub playback: PlaybackSettings,
    pub category: SoundCategory,
}

impl Case {
    /// What the output plays of this case over [`RENDER_FRAMES`], in a fresh app: through
    /// the stage, or the sound as it is when nothing is done to it.
    pub(crate) fn render(&self) -> Vec<f32> {
        self.render_on(&Stage::default())
    }

    /// [`Case::render`] with `stage` as the run's stage.
    pub(crate) fn render_on(&self, stage: &Stage) -> Vec<f32> {
        let (playback, category) = (self.playback, self.category);
        match stage.stage(&self.spec, self.sound.clone()) {
            Voice::Staged(s) => render::<Staged<PcmSound>>(RENDER_FRAMES, |w| spawn_sound(w, s, playback, category)),
            Voice::Untouched(s) => render::<PcmSound>(RENDER_FRAMES, |w| spawn_sound(w, s, playback, category)),
        }
    }
}

/// A deterministic noise source (xorshift32), so no dependency and the same noise in
/// every run.
struct XorShift(u32);

impl XorShift {
    /// The next value, evenly over -1..1.
    fn next(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        (x >> 8) as f32 / (1u32 << 23) as f32 - 1.0
    }
}

#[derive(Clone, Copy, Debug)]
enum Signal {
    /// One sample at 0.9, a little way in.
    Impulse,
    /// 440 Hz at half scale.
    Sine,
    /// Seeded white noise at half scale.
    Noise,
}

impl Signal {
    fn name(self) -> &'static str {
        match self {
            Signal::Impulse => "impulse",
            Signal::Sine => "sine",
            Signal::Noise => "noise",
        }
    }

    /// [`SOURCE_SECONDS`] of the signal at `rate`, one channel.
    fn samples(self, rate: u32) -> Vec<f32> {
        let frames = (SOURCE_SECONDS * rate as f32) as usize;
        let mut noise = XorShift(0x9E37_79B9);
        (0..frames)
            .map(|i| match self {
                Signal::Impulse => if i == 32 { 0.9 } else { 0.0 },
                Signal::Sine => 0.5 * (std::f32::consts::TAU * 440.0 * i as f32 / rate as f32).sin(),
                Signal::Noise => 0.5 * noise.next(),
            })
            .collect()
    }
}

/// The signal as a mono sound.
fn mono(signal: Signal, rate: u32) -> PcmSound {
    PcmSound::from_samples(signal.samples(rate), 1, rate)
}

/// The signal as a stereo sound whose ears differ: the left the signal, the right it
/// negated, at half its level and 7 frames later.
fn stereo(signal: Signal, rate: u32) -> PcmSound {
    let s = signal.samples(rate);
    let right = |i: usize| if i >= 7 { -0.5 * s[i - 7] } else { 0.0 };
    PcmSound::from_samples((0..s.len()).flat_map(|i| [s[i], right(i)]).collect(), 2, rate)
}

fn preset(name: &str) -> &'static reverb::Preset {
    reverb::preset(Some(name)).unwrap_or_else(|| panic!("no preset {name}"))
}

/// The whole sound into `name`'s reverb (`RoomSend::full`).
fn room(name: &str) -> RoomSend {
    RoomSend::full(preset(name))
}

/// An effect as `sfx` asks for it (`one_shot_ready`): at `pan` or flat, in `reverb`,
/// through `air`; whole frames only.
fn effect(pan: Option<[f32; 2]>, reverb: Option<RoomSend>, air: Option<(Air, f32)>) -> VoiceSpec {
    VoiceSpec { reverb, air, whole_frames: true, ..pan.map_or_else(VoiceSpec::flat, |p| VoiceSpec::point(Pan::new(p))) }
}

/// A one-shot effect (`one_shot_ready`): despawned at its end, at [`EFFECT_GAIN`] and
/// `speed`.
fn one_shot(name: String, sound: PcmSound, spec: VoiceSpec, speed: f32) -> Case {
    let playback = PlaybackSettings::DESPAWN.with_volume(Volume::Linear(EFFECT_GAIN)).with_speed(speed);
    Case { name, sound, spec, playback, category: SoundCategory::Effects }
}

/// A cut cry as `voice` asks for it: mixed to one channel, at `pan` or flat.
fn cry_spec(pan: Option<[f32; 2]>, reverb: Option<RoomSend>, filter: VoiceFilters) -> VoiceSpec {
    VoiceSpec { downmix: true, reverb, filter, ..pan.map_or_else(VoiceSpec::flat, |p| VoiceSpec::point(Pan::new(p))) }
}

/// A cut cry (`voice`'s spawn): despawned at its end, a voice.
fn cry(name: &str, sound: PcmSound, spec: VoiceSpec) -> Case {
    let playback = PlaybackSettings::DESPAWN.with_volume(Volume::Linear(1.0));
    Case { name: name.into(), sound, spec, playback, category: SoundCategory::Voice }
}

const CENTRE: [f32; 2] = [1.0, 1.0];
const LEFT: [f32; 2] = [1.0, 0.0];
const RIGHT: [f32; 2] = [0.0, 1.0];
const UNEQUAL: [f32; 2] = [0.8, 0.3];

/// Every way an effect or a cut cry is played, as the stage is asked for it.
pub(crate) fn cases() -> Vec<Case> {
    let mut c = Vec::new();
    let mono_stereo = |signal: Signal, rate: u32| [("mono", mono(signal, rate)), ("stereo", stereo(signal, rate))];
    // Nothing done to it: the shared asset, not through the stage.
    for signal in [Impulse, Sine, Noise] {
        for rate in [44_100, 48_000] {
            for (layout, s) in mono_stereo(signal, rate) {
                c.push(one_shot(format!("untouched/{}/{layout}/{rate}", signal.name()), s, effect(None, None, None), 1.0));
            }
        }
    }
    // Placed, without reverb or air.
    for (pan_name, pan) in [("centre", CENTRE), ("left", LEFT), ("right", RIGHT), ("unequal", UNEQUAL)] {
        for (src, s) in [("sine/mono/44100", mono(Sine, 44_100)), ("noise/stereo/48000", stereo(Noise, 48_000))] {
            c.push(one_shot(format!("pan {pan_name}/{src}"), s, effect(Some(pan), None, None), 1.0));
        }
    }
    // Placed, with reverb: a short, a middling and a long one, and a part send
    // (`reverb::for_sound` with a Reverb Attenuation Control of 50).
    for p in ["Padded Cell", "Stone Room", "Hangar"] {
        c.push(one_shot(format!("pan unequal + reverb {p}/sine/stereo/44100"), stereo(Sine, 44_100), effect(Some(UNEQUAL), Some(room(p)), None), 1.0));
    }
    c.push(one_shot("pan left + reverb Stone Room/noise/mono/48000".into(), mono(Noise, 48_000), effect(Some(LEFT), Some(room("Stone Room")), None), 1.0));
    let half = RoomSend { send: reverb::send_of(50.0), ..room("Stone Room") };
    c.push(one_shot("pan unequal + reverb Stone Room send 0.5/impulse/mono/44100".into(), mono(Impulse, 44_100), effect(Some(UNEQUAL), Some(half), None), 1.0));
    // Placed, through the air (with and without reverb; the air's speed is the playing's).
    let spec = effect(Some(UNEQUAL), Some(room("Stone Room")), Some((Air::at(3_500.0), 1.0)));
    c.push(one_shot("pan unequal + reverb Stone Room + air 50 m/noise/mono/44100".into(), mono(Noise, 44_100), spec, 1.0));
    for (distance, metres) in [(3_500.0, 50), (14_000.0, 200)] {
        c.push(one_shot(format!("pan right + air {metres} m/sine/stereo/48000"), stereo(Sine, 48_000), effect(Some(RIGHT), None, Some((Air::at(distance), 1.0))), 1.0));
    }
    c.push(one_shot("pan centre + air 50 m at speed 0.8/impulse/mono/44100".into(), mono(Impulse, 44_100), effect(Some(CENTRE), None, Some((Air::at(3_500.0), 0.8))), 0.8));
    // Unplaced with reverb (a flat effect in a reverberant cell), no pan.
    c.push(one_shot("reverb Stone Room, no pan/sine/mono/48000".into(), mono(Sine, 48_000), effect(None, Some(room("Stone Room")), None), 1.0));
    c.push(one_shot("reverb Hangar, no pan/noise/stereo/44100".into(), stereo(Noise, 44_100), effect(None, Some(room("Hangar")), None), 1.0));
    // A loop (`start_looping`): its own playing that goes round, never ending; nothing
    // done to it.
    for (src, s) in [("sine/mono/44100", mono(Sine, 44_100)), ("noise/stereo/48000", stereo(Noise, 48_000))] {
        let playback = PlaybackSettings::LOOP.with_volume(Volume::Linear(EFFECT_GAIN));
        c.push(Case { name: format!("looped/{src}"), sound: s.going_round(), spec: VoiceSpec::flat(), playback, category: SoundCategory::Effects });
    }
    // The cut cry (`voice`): always mixed to one channel, at both ears whole when it has
    // no place.
    c.push(cry("cry flat dry/sine/stereo/44100", stereo(Sine, 44_100), cry_spec(None, None, VoiceFilters::None)));
    c.push(cry("cry flat dry/noise/stereo/48000", stereo(Noise, 48_000), cry_spec(None, None, VoiceFilters::None)));
    c.push(cry("cry flat dry/sine/mono/44100", mono(Sine, 44_100), cry_spec(None, None, VoiceFilters::None)));
    c.push(cry("cry voice filter/noise/stereo/44100", stereo(Noise, 44_100), cry_spec(None, None, VoiceFilters::Voice)));
    c.push(cry("cry intercom eq/noise/stereo/44100", stereo(Noise, 44_100), cry_spec(None, None, VoiceFilters::Intercom)));
    c.push(cry("cry voice filter and intercom eq/noise/mono/48000", mono(Noise, 48_000), cry_spec(None, None, VoiceFilters::of(true, true))));
    // Placed in a room: `reverb::for_voice`'s send, cut at the line's end; and the same
    // room with its tail (`cut_at_end` false).
    let voice_room = reverb::for_voice(Some(preset("Stone Room")), true, true, true).expect("a placed line in a room has reverb");
    assert!(voice_room.cut_at_end);
    c.push(cry("cry pan unequal + voice reverb Stone Room, cut/sine/stereo/44100", stereo(Sine, 44_100), cry_spec(Some(UNEQUAL), Some(voice_room), VoiceFilters::None)));
    c.push(cry("cry pan unequal + reverb Stone Room, tail/sine/stereo/44100", stereo(Sine, 44_100), cry_spec(Some(UNEQUAL), Some(room("Stone Room")), VoiceFilters::None)));
    c.push(cry(
        "cry pan unequal + voice reverb Stone Room, cut + voice filter/noise/mono/44100",
        mono(Noise, 44_100),
        cry_spec(Some(UNEQUAL), Some(voice_room), VoiceFilters::Voice),
    ));
    c
}

/// The stage is skipped for exactly the cases nothing is done to: the untouched effects
/// and the loops.
#[test]
fn only_the_untouched_cases_skip_the_stage() {
    let cases = cases();
    assert_eq!(cases.len(), 42);
    for c in &cases {
        assert_eq!(c.spec.untouched(), c.name.starts_with("untouched/") || c.name.starts_with("looped/"), "{}", c.name);
    }
    assert_eq!(cases.iter().filter(|c| c.spec.untouched()).count(), 14);
}

/// A cry at both ears whole is the cry placed straight ahead, to the bit: flat and mixed
/// to one channel plays what a point at `[1, 1]` plays (how such a cry was built before
/// the stage).
#[test]
fn a_flat_cry_is_the_cry_placed_straight_ahead() {
    for c in cases().into_iter().filter(|c| c.name.starts_with("cry ") && !c.name.contains("pan ")) {
        let ahead = Case { spec: VoiceSpec { spatial: crate::audio_stage::Spatial::Point(Pan::new(CENTRE)), ..c.spec.clone() }, ..c.clone() };
        assert_same_samples(&c.name, &c.render(), &ahead.render());
    }
}

/// The case of `cases()` named `name`.
fn case(name: &str) -> Case {
    cases().into_iter().find(|c| c.name == name).unwrap_or_else(|| panic!("no case {name}"))
}

#[test]
fn every_case_renders_the_same_twice() {
    let cases = cases();
    let mut names = std::collections::HashSet::new();
    for c in &cases {
        assert!(names.insert(c.name.as_str()), "two cases named {}", c.name);
        let (a, b) = (c.render(), c.render());
        assert_eq!(a.len(), 2 * RENDER_FRAMES, "{}", c.name);
        assert!(a.iter().any(|&s| s != 0.0), "{}: heard", c.name);
        assert_same_samples(&c.name, &a, &b);
    }
}

/// `one_shot_ready`'s second arm (no place, a reverb): the effect plays flat, and still
/// rings in the room after its own end.
#[test]
fn a_flat_effect_with_reverb_still_reverberates() {
    let wet = case("reverb Stone Room, no pan/sine/mono/48000");
    let dry = case("untouched/sine/mono/48000");
    // The sound's own end at the output's rate (the sources are 48 kHz: no rate change),
    // the limiter's look-ahead later, and a millisecond to spare.
    let end = (SOURCE_SECONDS * OUT_RATE as f32) as usize + LIMIT_LOOKAHEAD + OUT_RATE / 1000;
    let after = |s: &[f32]| s[2 * end..].to_vec();
    let (wet, dry) = (after(&wet.render()), after(&dry.render()));
    let peak = wet.iter().fold(0.0f32, |p, s| p.max(s.abs()));
    assert!(peak > 1e-3, "the room still rings after the sound: peak {peak}");
    assert!(dry.iter().all(|&s| s == 0.0), "without reverb: silence after the sound");
}

/// A cry with no place (`voice`: flat, no reverb, no filter) is still mixed to
/// one channel, so "flat and dry" is not the untouched sound: a stereo file loses its
/// two ears.
#[test]
fn a_flat_dry_cry_is_mixed_to_one_channel() {
    let cry = case("cry flat dry/sine/stereo/44100").render();
    let untouched = case("untouched/sine/stereo/44100").render();
    assert!(cry.iter().any(|&s| s != 0.0));
    for (i, f) in cry.chunks(2).enumerate() {
        assert_eq!(f[0].to_bits(), f[1].to_bits(), "frame {i}: left {} right {}", f[0], f[1]);
    }
    assert!(untouched.chunks(2).any(|f| f[0] != f[1]), "the untouched sound keeps its two ears");
}

/// For one stereo source the untouched asset, the reverb-only arm and the placed arm
/// with reverb play three different sounds, so the table goes down three paths.
#[test]
fn the_three_spawn_arms_differ() {
    let src = stereo(Sine, 48_000);
    let stone = room("Stone Room");
    let arms = [("untouched", effect(None, None, None)), ("reverb, no pan", effect(None, Some(stone), None)), ("pan centre + reverb", effect(Some(CENTRE), Some(stone), None))]
        .map(|(name, spec)| (name, one_shot(name.into(), src.clone(), spec, 1.0).render()));
    for (i, a) in arms.iter().enumerate() {
        for b in &arms[i + 1..] {
            assert!(!same(&a.1, &b.1), "{} and {} play the same", a.0, b.0);
        }
    }
}

/// The other side of the arms: for a MONO source, placed at the centre with reverb is
/// the reverb-only arm to the bit (the mono mix of one channel is that channel, and the
/// gains stay at 1).
#[test]
fn a_mono_source_at_the_centre_is_the_reverb_only_arm() {
    let src = mono(Noise, 44_100);
    let stone = room("Stone Room");
    let flat = one_shot("reverb, no pan".into(), src.clone(), effect(None, Some(stone), None), 1.0).render();
    let centre = one_shot("pan centre + reverb".into(), src, effect(Some(CENTRE), Some(stone), None), 1.0).render();
    assert_same_samples("mono: reverb only vs pan centre + reverb", &flat, &centre);
}

#[test]
fn same_samples_pass() {
    let a = [0.0, 1.0, -0.5, f32::NAN];
    assert_same_samples("equal", &a, &a);
    assert_same_samples("empty", &[], &[]);
}

#[test]
#[should_panic(expected = "one off: sample 3 differs (frame 1, right): 0.25 vs 0.2500001")]
fn same_samples_catch_one_sample() {
    assert_same_samples("one off", &[0.0, 1.0, -0.5, 0.25], &[0.0, 1.0, -0.5, 0.250_000_1]);
}

#[test]
#[should_panic(expected = "-0.0 vs 0.0")]
fn same_samples_tell_the_zeros_apart() {
    assert_same_samples("zeros", &[-0.0], &[0.0]);
}

#[test]
#[should_panic(expected = "short: lengths differ: 3 and 4; the same up to sample 3, then None vs Some(0.0)")]
fn same_samples_catch_a_length() {
    assert_same_samples("short", &[0.0, 1.0, 2.0], &[0.0, 1.0, 2.0, 0.0]);
}

/// A run whose stage is the advanced one.
fn advanced() -> Stage {
    Stage::chosen(Some(Ok(AdvancedStage::plain())))
}

/// One staged case playing in an app, to act on while it plays: its entity (attached to
/// the output by the first update) and the output to pull from.
struct Rig {
    app: App,
    entity: Entity,
}

impl Rig {
    fn new(case: &Case, stage: &Stage) -> Rig {
        let Voice::Staged(s) = stage.stage(&case.spec, case.sound.clone()) else { panic!("{}: not through the stage", case.name) };
        let mut app = App::new();
        app.init_resource::<Assets<Staged<PcmSound>>>();
        test_output::<Staged<PcmSound>>(&mut app);
        spawn_sound(app.world_mut(), s, case.playback, case.category);
        app.update();
        let entity = app.world_mut().query_filtered::<Entity, With<AudioSink>>().single(app.world()).expect("one sound attached");
        Rig { app, entity }
    }

    /// `frames` stereo frames of what the output plays next.
    fn pull(&self, frames: usize) -> Vec<f32> {
        let mut out = Vec::with_capacity(2 * frames);
        self.app.world().resource::<AudioOut>().drain_into(2 * frames, &mut out);
        out
    }

    fn get<C: Component + Clone>(&self) -> Option<C> {
        self.app.world().get::<C>(self.entity).cloned()
    }

    fn sink_speed(&self) -> f32 {
        self.app.world().get::<AudioSink>(self.entity).expect("its sink").speed()
    }
}

/// The left channel's changes of sign: two a cycle of a tone.
fn crossings(samples: &[f32]) -> usize {
    let left: Vec<f32> = samples.chunks(2).map(|f| f[0]).filter(|s| *s != 0.0).collect();
    left.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count()
}

/// The largest step between two samples of the left channel next to each other.
fn largest_step(samples: &[f32]) -> f32 {
    let left: Vec<f32> = samples.chunks(2).map(|f| f[0]).collect();
    left.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max)
}

/// A 440 Hz tone at a place straight ahead, at `rate`, played at `speed`.
fn tone(rate: u32, speed: f32) -> Case {
    one_shot(format!("tone/{rate}/speed {speed}"), mono(Sine, rate), effect(Some(CENTRE), None, None), speed)
}

/// The most the tone's output moves in one frame at speed 1 or below, doubled for room:
/// its level ([`EFFECT_GAIN`] of half scale) times the angle a frame turns it by.
const TONE_STEP: f32 = 2.0 * EFFECT_GAIN * 0.5 * std::f32::consts::TAU * 440.0 / OUT_RATE as f32;

/// For a sound at the output's rate played at speed 1 the advanced stage plays the
/// vanilla stage's samples, bit for bit: bringing a voice to the output's rate changes
/// nothing where there is nothing to change.
#[test]
fn the_advanced_stage_plays_the_vanilla_samples_at_the_outputs_rate_and_speed() {
    let mut compared = 0;
    for c in cases().into_iter().filter(|c| c.sound.rate() == OUT_RATE as u32 && c.playback.speed == 1.0 && !c.spec.untouched()) {
        assert_same_samples(&c.name, &c.render(), &c.render_on(&advanced()));
        compared += 1;
    }
    // Pans, a reverb, the air, a flat effect in a room, cries with and without filters:
    // the table's cases at 48 kHz and speed 1, so the comparison cannot go empty unseen.
    assert_eq!(compared, 10);
}

/// Every case is heard under the advanced stage, the same twice, whatever its rate and
/// speed; an untouched one does not go through it.
#[test]
fn every_case_renders_under_the_advanced_stage() {
    for c in cases() {
        let (a, b) = (c.render_on(&advanced()), c.render_on(&advanced()));
        assert!(a.iter().any(|&s| s != 0.0), "{}: heard", c.name);
        assert_same_samples(&c.name, &a, &b);
        if c.spec.untouched() {
            assert_same_samples(&c.name, &a, &c.render());
        }
    }
}

/// The advanced stage plays a voice at its speed itself: the sink stays at 1, and the
/// pitch heard is the vanilla stage's (a 440 Hz tone at half speed is 220 Hz for twice
/// as long: 220 changes of sign, within the 0.5% a count can tell).
#[test]
fn the_advanced_stage_plays_a_voice_at_its_speed_itself() {
    let half = tone(44_100, 0.5);
    let expected = (440.0 * 0.5 * 2.0 * SOURCE_SECONDS / 0.5) as i64;
    for (name, stage) in [("vanilla", Stage::default()), ("advanced", advanced())] {
        let n = crossings(&half.render_on(&stage)) as i64;
        assert!((n - expected).abs() <= 1, "{name}: {n} changes of sign, {expected} expected");
    }
    let rig = Rig::new(&half, &advanced());
    assert_eq!(rig.sink_speed(), 1.0);
    assert_eq!(rig.get::<StageSpeed>().expect("its stage plays it at its speed").get(), 0.5);
    let rig = Rig::new(&half, &Stage::default());
    assert_eq!(rig.sink_speed(), 0.5);
    assert!(rig.get::<StageSpeed>().is_none());
}

/// Slow motion reaches an advanced voice while it plays, through its stage: the pitch
/// bends from where the sound is, with no step in the samples, and comes back.
#[test]
fn slow_motion_bends_an_advanced_voice_without_a_step() {
    use crate::audio_out::SoundSpeed;
    let mut rig = Rig::new(&tone(44_100, 1.0), &advanced());
    // The first block holds the output's start (its look-ahead, the pan's ease): counted
    // from the second.
    let mut heard = rig.pull(2_400);
    let first = rig.pull(2_400);
    let fast = crossings(&first);
    heard.extend(&first);
    rig.app.world_mut().resource_mut::<SoundSpeed>().0 = 0.5;
    rig.app.update();
    assert_eq!((rig.sink_speed(), rig.get::<StageSpeed>().unwrap().get()), (1.0, 0.5));
    let slow = rig.pull(2_400);
    heard.extend(&slow);
    rig.app.world_mut().resource_mut::<SoundSpeed>().0 = 1.0;
    rig.app.update();
    assert_eq!(rig.get::<StageSpeed>().unwrap().get(), 1.0);
    heard.extend(rig.pull(2_400));
    // 50 ms of 440 Hz is 44 changes of sign; of 220 Hz, 22.
    assert!((fast as i64 - 44).abs() <= 2, "{fast}");
    // The limiter's look-ahead holds back a little of the faster sound.
    assert!((crossings(&slow) as i64 - 22).abs() <= 3, "{}", crossings(&slow));
    assert!(largest_step(&heard) <= TONE_STEP, "a step of {} in the samples (at most {TONE_STEP})", largest_step(&heard));
}

/// A stopped advanced voice fades out over the stop's 5 ms as heard, whatever its speed
/// (its sink plays at 1, and the fade is timed by that), then is silent.
#[test]
fn a_stopped_advanced_voice_fades_out_in_the_stops_time() {
    use crate::audio_out::{StopControl, DECLICK_FADE};
    for speed in [1.0, 0.5] {
        let rig = Rig::new(&tone(44_100, speed), &advanced());
        let before = rig.pull(2_400);
        rig.get::<StopControl>().expect("its stop").stop();
        let after = rig.pull(2_400);
        let fade = (DECLICK_FADE.as_secs_f32() * OUT_RATE as f32) as usize;
        let last = after.chunks(2).rposition(|f| f[0] != 0.0 || f[1] != 0.0).expect("the fade is heard");
        // The fade, the limiter's look-ahead before it comes out, a block of slack.
        assert!(last >= fade / 2 && last <= fade + LIMIT_LOOKAHEAD + 16, "speed {speed}: silent after {last} frames");
        let all: Vec<f32> = before.into_iter().chain(after).collect();
        assert!(largest_step(&all) <= TONE_STEP, "speed {speed}: a step of {}", largest_step(&all));
    }
}

/// Muting an advanced voice's sink silences all of it, the room's ring too: its reverb
/// is inside its own sink (the same holds for the vanilla stage).
#[test]
fn a_muted_advanced_voice_is_silent_dry_and_wet() {
    let wet = one_shot("in a hangar".into(), mono(Noise, 44_100), effect(Some(UNEQUAL), Some(room("Hangar")), None), 1.0);
    for (name, stage) in [("vanilla", Stage::default()), ("advanced", advanced())] {
        let mut rig = Rig::new(&wet, &stage);
        assert!(rig.pull(4_800).iter().any(|&s| s != 0.0), "{name}: heard");
        rig.app.world_mut().get_mut::<AudioSink>(rig.entity).expect("its sink").mute();
        // The mute's own ease and the limiter's look-ahead play out.
        rig.pull(4_800);
        // The sound's own end is past by now; unmuted, the hangar rings on for seconds.
        rig.pull(9_600);
        assert!(rig.pull(9_600).iter().all(|&s| s == 0.0), "{name}: something is heard of a muted voice");
    }
}

/// Paused and played again, an advanced voice at the output's rate plays what the
/// vanilla stage's plays, bit for bit: nothing of it runs on while its sink is held.
#[test]
fn a_paused_advanced_voice_goes_on_as_the_vanilla_one_does() {
    let case = one_shot("in a stone room".into(), mono(Sine, 48_000), effect(Some(UNEQUAL), Some(room("Stone Room")), None), 1.0);
    let run = |stage: &Stage| {
        let rig = Rig::new(&case, stage);
        let mut heard = rig.pull(2_400);
        let sink = || rig.app.world().get::<AudioSink>(rig.entity).expect("its sink");
        sink().pause();
        heard.extend(rig.pull(4_800));
        sink().play();
        heard.extend(rig.pull(24_000));
        heard
    };
    let (vanilla, advanced) = (run(&Stage::default()), run(&advanced()));
    assert!(vanilla[2 * 7_200..].iter().any(|&s| s != 0.0), "it goes on after the pause");
    assert_same_samples("paused and played again", &vanilla, &advanced);
}