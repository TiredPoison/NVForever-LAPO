//! The spatial stage: what is done to one playing sound's samples between its decoder and
//! its sink, behind one seam, so another renderer can be chosen at start without the
//! modules that play sounds knowing which. All of it is NVForever's own [design: the
//! advanced audio proposal, "Cut C"; how the original places and reverberates a sound is
//! not known, see `crate::sfx` and `crate::reverb`].
//!
//! - **What the engine decides** stays with the module that plays the sound (`crate::sfx`,
//!   `crate::voice`, `crate::radio`, `crate::ambient`): the file, the gain, the pitch, the
//!   voice slot, whether it has a place, a room, a filter. It says so in a [`VoiceSpec`]:
//!   three things that do not hang on each other, where it is heard from ([`Spatial`]),
//!   the room it sounds in (a [`RoomSend`], as `crate::reverb` chose it) and the filter on
//!   it ([`VoiceFilters`]), and the air it comes through ([`Air`]). No form id crosses.
//! - **What the stage decides** is how that is rendered. [`Stage::open`] gives a [`Chain`]
//!   for a spec, and [`Staged`] is the asset that plays a source through it: its entity
//!   is spawned with an `AudioPlayer<Staged<T>>` and is the handle as before (its
//!   `AudioSink`, `audio_out::stop_sound`, the category). Everything the voice sounds,
//!   its reverb tail too, leaves through that one sink, so the sink's volume, mute, pause
//!   and the stop's fade act on all of it.
//! - **A voice nothing is done to does not go through the stage**: [`VoiceSpec::untouched`]
//!   (flat, its channels kept, no room, no filter, no air). [`Stage::open`] gives `None`
//!   and the module plays its own asset as it is: music, interface sounds, a 2D effect
//!   out of any room, the Pip-Boy's radio, a plain conversation line. Flat is not the
//!   same as untouched: a flat effect in a room has its reverb, and a cut cry with no
//!   place is still mixed to one channel ([`VoiceSpec::downmix`]).
//! - **The one stage there is** is [`VanillaStage`]: the panning, air and reverb `sfx` and
//!   `reverb` describe, in the order they always ran (the air's delay; the frame mixed to
//!   one channel, filtered, panned; the air's low-pass; the reverb and its tail), sample
//!   for sample what `sfx::PcmSound` and `sfx::Panned` played before the seam
//!   (`crate::audio_parity` renders both and compares). Its decoder is generic over the
//!   source, so nothing is boxed and no call is dynamic per sample; the one dynamic call
//!   is [`SpatialStage::open`], once a voice.
//! - **A second stage, [`AdvancedStage`]**, is the ground for a renderer that needs every
//!   voice at one rate: it brings a voice to the output's rate and plays it at its speed
//!   itself ([`Varispeed`]: the pitch and slow motion, read from a [`StageSpeed`] the
//!   output keeps current, `audio_out::play_queued` and `follow_sound_speed`), so the
//!   voice's sink plays at speed 1, and then does what [`VanillaStage`] does. It has no
//!   spatial work of its own yet. Known differences from the vanilla stage, by design: a
//!   reverb tail is not slowed with the sound in slow motion (the reverb runs after the
//!   speed), a voice filter runs after the pitch, and the air's delay is timed as heard
//!   whatever the speed. For a sound already at the output's rate played at speed 1 it
//!   plays the vanilla stage's samples (`crate::audio_parity`). Which stage a run has is
//!   chosen once ([`Stage`]); a stage may refuse a voice, which then plays as its own
//!   asset, never silent ([`Stage::open`]).
//! - **Following the listener** is not moved yet: a placed voice's gains are still the
//!   [`Pan`] its module keeps current (`sfx::pan_sounds`, `SoundAt`), read by the voice
//!   without a lock. A stage that needs the place itself gets it when it is written.
//! - The stage counts what it opened, what it left alone and what it refused
//!   ([`Stage::line`], an exit line of `crate::sfx`'s report: `audio stage: …`).

use std::num::NonZero;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use bevy::audio::{ChannelCount, Decodable, Sample, SampleRate, Source};
use bevy::prelude::*;

use crate::acoustics::{BinauralVoice, Hrtf, Interpolation};
use crate::audio_out::Played;
use crate::reverb::{Reverb, RoomSend};
use crate::room_bus::RoomBus;
use crate::sfx::{Air, Pan};
use crate::voice_filter::VoiceFilter;

/// Where a voice is heard from. Says nothing of its room or its filter.
#[derive(Clone, Debug)]
pub enum Spatial {
    /// Both ears alike: a 2D sound, one at the listener, a conversation.
    Flat,
    /// At a place: the left and right gains its module keeps current for the listener
    /// (`sfx::SoundAt`, `sfx::pan_sounds`; a voice's own in `crate::voice`).
    Point(Pan),
}

/// The filter on a voice (`crate::voice_filter`); the voice filter wins where a line asks
/// for both ([`VoiceFilters::of`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VoiceFilters {
    #[default]
    None,
    /// Said through a helmet or a speaker.
    Voice,
    /// Said through an intercom: its mild EQ.
    Intercom,
}

impl VoiceFilters {
    pub fn of(voice_filter: bool, intercom_eq: bool) -> VoiceFilters {
        match (voice_filter, intercom_eq) {
            (true, _) => VoiceFilters::Voice,
            (false, true) => VoiceFilters::Intercom,
            (false, false) => VoiceFilters::None,
        }
    }

    fn filter(self, rate: u32) -> Option<VoiceFilter> {
        match self {
            VoiceFilters::None => None,
            VoiceFilters::Voice => Some(VoiceFilter::new(rate)),
            VoiceFilters::Intercom => Some(VoiceFilter::intercom(rate)),
        }
    }
}

/// What the engine decided about one playing sound, for the stage to render.
#[derive(Clone, Debug)]
pub struct VoiceSpec {
    pub spatial: Spatial,
    /// Its channels are mixed to one before anything else: every placed sound, and every
    /// sound `crate::voice` cuts or filters, placed or not. A filter runs on that one
    /// channel, so a spec with a filter is mixed down whatever this says.
    pub downmix: bool,
    /// The room it sounds in, as `reverb::for_sound` or `reverb::for_voice` chose it
    /// (the send, and whether the tail is cut at the sound's end); `None`: dry.
    pub reverb: Option<RoomSend>,
    pub filter: VoiceFilters,
    /// The air it comes through, and the speed it is played at (`sfx::Air`).
    pub air: Option<(Air, f32)>,
    /// A last frame cut short (fewer samples than channels) is dropped, not played: so
    /// for `sfx`'s effects, whose decoder read whole frames; the other modules' sources
    /// played it.
    pub whole_frames: bool,
    /// The category it is played in, for a voice that may send into the shared room
    /// (`crate::room_bus`: the room's reverb is played outside the category's mixer, so
    /// the send is scaled by the category's volume). `None`: it keeps a reverb of its
    /// own, as every voice does under the vanilla stage.
    pub category: Option<crate::audio_out::SoundCategory>,
}

impl VoiceSpec {
    /// A flat, dry voice with its channels kept: untouched until something is set.
    pub fn flat() -> VoiceSpec {
        VoiceSpec { spatial: Spatial::Flat, downmix: false, reverb: None, filter: VoiceFilters::None, air: None, whole_frames: false, category: None }
    }

    /// A voice at a place, mixed to one channel and panned by `pan`.
    pub fn point(pan: Pan) -> VoiceSpec {
        VoiceSpec { spatial: Spatial::Point(pan), downmix: true, ..VoiceSpec::flat() }
    }

    /// Nothing is done to its samples, so it does not go through the stage. Worked out
    /// from the spec, never said by the caller.
    pub fn untouched(&self) -> bool {
        matches!(self.spatial, Spatial::Flat) && !self.downmix && self.reverb.is_none() && self.filter == VoiceFilters::None && self.air.is_none()
    }
}

/// Which renderer a stage is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageKind {
    Vanilla,
    Advanced,
}

/// The speed a voice is played at, for a voice whose stage plays it at its speed itself
/// (its sink stays at 1): the sound's own pitch times slow motion's, as the output works
/// it out and keeps it current (`audio_out`). On the voice's entity and in its chain;
/// read on the audio thread without a lock.
///
/// Beside the speed it carries the level the voice's sink plays it at (its volume, 0
/// while muted), which the output keeps current too: what a voice sends into the shared
/// room (`crate::room_bus`) does not pass its sink, so the voice scales it itself.
#[derive(Component, Clone, Debug)]
pub struct StageSpeed(Arc<[AtomicU32; 2]>);

impl StageSpeed {
    pub fn new(speed: f32) -> StageSpeed {
        StageSpeed(Arc::new([AtomicU32::new(speed.to_bits()), AtomicU32::new(1.0f32.to_bits())]))
    }

    pub fn set(&self, speed: f32) {
        self.0[0].store(speed.to_bits(), Ordering::Relaxed);
    }

    pub fn get(&self) -> f32 {
        f32::from_bits(self.0[0].load(Ordering::Relaxed))
    }

    /// The level its sink plays it at (1 until the output says).
    pub fn level(&self) -> f32 {
        f32::from_bits(self.0[1].load(Ordering::Relaxed))
    }

    pub fn set_level(&self, level: f32) {
        let level = if level.is_finite() { level.max(0.0) } else { 0.0 };
        self.0[1].store(level.to_bits(), Ordering::Relaxed);
    }
}

/// A renderer of voices, chosen once at start ([`Stage`]). Called on the main thread
/// only; what a voice needs on the audio thread it carries in its [`Chain`].
pub trait SpatialStage: Send + Sync + 'static {
    fn kind(&self) -> StageKind;

    /// How a voice of `spec` is rendered; `None`: the stage refuses it, and it plays as
    /// its own asset. Never called for an untouched spec ([`Stage::open`] answers that
    /// itself, the same for every stage). Must not block.
    fn open(&self, spec: &VoiceSpec) -> Option<Chain>;

    /// What it adds to the exit line ([`Stage::line`]); nothing by default.
    fn line(&self) -> String {
        String::new()
    }
}

/// How one voice is rendered: made by the stage on the main thread, carried by the
/// voice's asset ([`Staged`]) and turned into its decoder when the output takes it up.
#[derive(Clone, Debug)]
pub enum Chain {
    /// [`VanillaStage`]'s: the spec is all it needs.
    Vanilla(VoiceSpec),
    /// [`AdvancedStage`]'s: the spec, the speed the voice is played at, and what the
    /// stage renders it with.
    Advanced(VoiceSpec, StageSpeed, Rendering),
}

/// The stage of this run.
#[derive(Resource)]
pub struct Stage {
    stage: Box<dyn SpatialStage>,
    /// Voices opened through the stage, voices left untouched, and voices it refused.
    opened: AtomicU64,
    untouched: AtomicU64,
    refused: AtomicU64,
}

impl Default for Stage {
    fn default() -> Self {
        Stage::new(VanillaStage)
    }
}

impl Stage {
    pub fn new(stage: impl SpatialStage) -> Stage {
        Stage { stage: Box::new(stage), opened: AtomicU64::new(0), untouched: AtomicU64::new(0), refused: AtomicU64::new(0) }
    }

    pub fn kind(&self) -> StageKind {
        self.stage.kind()
    }

    /// The stage a run starts with for the renderer asked for. `advanced` starts the
    /// advanced one; when it cannot start, one warning and the vanilla stage, so a run
    /// always has sound.
    pub fn chosen(advanced: Option<Result<AdvancedStage, String>>) -> Stage {
        match advanced {
            None => Stage::default(),
            Some(Ok(stage)) => Stage::new(stage),
            Some(Err(why)) => {
                warn!("audio stage: the advanced renderer did not start ({why}); the vanilla one plays");
                Stage::default()
            }
        }
    }

    /// The chain a voice of `spec` plays through; `None` for an untouched one
    /// ([`VoiceSpec::untouched`]) and for one the stage refuses: its module plays those
    /// as its own asset.
    pub fn open(&self, spec: &VoiceSpec) -> Option<Chain> {
        if spec.untouched() {
            self.untouched.fetch_add(1, Ordering::Relaxed);
            return None;
        }
        let chain = self.stage.open(spec);
        let count = if chain.is_some() { &self.opened } else { &self.refused };
        count.fetch_add(1, Ordering::Relaxed);
        chain
    }

    /// `inner` played as `spec` says: through the stage, or as it is when untouched.
    pub fn stage<T: Decodable + TypePath + Clone>(&self, spec: &VoiceSpec, inner: T) -> Voice<T> {
        match self.open(spec) {
            Some(chain) => Voice::Staged(Staged { inner, chain }),
            None => Voice::Untouched(inner),
        }
    }

    /// The exit line: `audio stage: vanilla; N voices through it, M left untouched, R
    /// refused` (M counts the voices a module asked the stage about, not every sound
    /// played; R: played as their own asset because the stage would not take them).
    pub fn line(&self) -> String {
        let kind = self.kind().name().to_ascii_lowercase();
        format!(
            "audio stage: {kind}; {} voices through it, {} left untouched, {} refused",
            self.opened.load(Ordering::Relaxed),
            self.untouched.load(Ordering::Relaxed),
            self.refused.load(Ordering::Relaxed)
        ) + &self.stage.line()
    }
}

/// What [`Stage::stage`] made of a source.
pub enum Voice<T: Decodable + TypePath + Clone> {
    Staged(Staged<T>),
    Untouched(T),
}

/// A module's source played through the stage: the asset of its `AudioPlayer`.
#[derive(Asset, TypePath, Clone)]
pub struct Staged<T: Decodable + TypePath + Clone> {
    pub inner: T,
    pub chain: Chain,
}

impl<T: Decodable + TypePath + Clone> Played for Staged<T> {
    fn stage_speed(&self) -> Option<StageSpeed> {
        match &self.chain {
            Chain::Vanilla(_) => None,
            Chain::Advanced(_, speed, _) => Some(speed.clone()),
        }
    }
}

/// A [`Staged`] voice's decoder.
pub enum StagedDecoder<S> {
    Vanilla(VanillaVoice<S>),
    /// At the output's rate and the voice's speed first, then placed by the stage.
    Advanced(AdvancedVoice<S>),
}

impl<S: Source> Iterator for StagedDecoder<S> {
    type Item = Sample;

    fn next(&mut self) -> Option<Sample> {
        match self {
            StagedDecoder::Vanilla(v) => v.next(),
            StagedDecoder::Advanced(v) => v.next(),
        }
    }
}

impl<S: Source> Source for StagedDecoder<S> {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> ChannelCount {
        NonZero::new(2).unwrap_or(NonZero::<u16>::MIN)
    }

    fn sample_rate(&self) -> SampleRate {
        match self {
            StagedDecoder::Vanilla(v) => v.input.sample_rate(),
            StagedDecoder::Advanced(_) => NonZero::new(crate::audio_out::RATE).unwrap_or(NonZero::<u32>::MIN),
        }
    }

    fn total_duration(&self) -> Option<Duration> {
        match self {
            StagedDecoder::Vanilla(v) => v.total_duration(),
            // Not known: its speed may change while it plays.
            StagedDecoder::Advanced(_) => None,
        }
    }
}

impl<T: Decodable + TypePath + Clone> Decodable for Staged<T> {
    type Decoder = StagedDecoder<T::Decoder>;

    fn decoder(&self) -> Self::Decoder {
        match &self.chain {
            Chain::Vanilla(spec) => StagedDecoder::Vanilla(VanillaVoice::new(self.inner.decoder(), spec)),
            Chain::Advanced(spec, speed, how) => StagedDecoder::Advanced(AdvancedVoice::new(self.inner.decoder(), spec, speed.clone(), how)),
        }
    }
}

/// The renderer NVForever has had from the start: stereo panning by side, the air's
/// delay and low-pass, a reverb of its own for each sound in a room.
pub struct VanillaStage;

impl SpatialStage for VanillaStage {
    fn kind(&self) -> StageKind {
        StageKind::Vanilla
    }

    fn open(&self, spec: &VoiceSpec) -> Option<Chain> {
        Some(Chain::Vanilla(spec.clone()))
    }
}

/// The renderer being built beside the vanilla one (module notes): for now the vanilla
/// stage's work on a voice brought to the output's rate and played at its speed by the
/// stage itself.
pub struct AdvancedStage {
    how: Rendering,
}

impl AdvancedStage {
    /// Starts it with the page's rows: looks for the HRTF library
    /// (`acoustics::library_path`) and loads it. Without the library it still starts,
    /// and placed sounds are panned plainly; one log line says which. Nothing here fails
    /// yet; what must not be missing later (a scene) fails here, and the run plays the
    /// vanilla stage ([`Stage::chosen`]).
    pub fn start(acoustics: Acoustics, bus: Option<RoomBus>) -> Result<AdvancedStage, String> {
        let hrtf = match crate::acoustics::library_path() {
            Some(path) => match crate::acoustics::Hrtf::load(&path, crate::audio_out::RATE, HRTF_BLOCK) {
                Ok(hrtf) => {
                    info!("audio stage: HRTF from {}", path.display());
                    Some(hrtf)
                }
                Err(why) => {
                    info!("audio stage: no HRTF library ({why}); placed sounds are panned plainly");
                    None
                }
            },
            None => None,
        };
        Ok(AdvancedStage { how: Rendering { acoustics, hrtf, bus } })
    }

    /// The stage with no library and the rows' defaults: what a run without the library
    /// plays, and what the tests render.
    pub fn plain() -> AdvancedStage {
        AdvancedStage { how: Rendering { acoustics: Acoustics::default(), hrtf: None, bus: None } }
    }
}

impl SpatialStage for AdvancedStage {
    fn kind(&self) -> StageKind {
        StageKind::Advanced
    }

    fn open(&self, spec: &VoiceSpec) -> Option<Chain> {
        // Started at 1: the output sets the voice's speed when it takes it up.
        Some(Chain::Advanced(spec.clone(), StageSpeed::new(1.0), self.how.clone()))
    }

    fn line(&self) -> String {
        let a = &self.how.acoustics.0;
        format!(
            "; HRTF {}: {} voices placed with it, {} over the limit and panned",
            if self.how.hrtf.is_some() { "loaded" } else { "not loaded" },
            a.placed.load(Ordering::Relaxed),
            a.over.load(Ordering::Relaxed)
        )
    }
}

impl StageKind {
    /// Every renderer, in the Audio renderer row's order.
    pub const ALL: [StageKind; 2] = [StageKind::Vanilla, StageKind::Advanced];

    /// Its name on the settings page and in the INI.
    pub fn name(self) -> &'static str {
        match self {
            StageKind::Vanilla => "Vanilla",
            StageKind::Advanced => "Advanced",
        }
    }

    /// The renderer of this name, whatever its case.
    pub fn named(text: &str) -> Option<StageKind> {
        StageKind::ALL.into_iter().find(|k| k.name().eq_ignore_ascii_case(text.trim()))
    }
}

/// The settings key of the Audio renderer row.
pub const RENDERER_KEY: &str = "audio-renderer";

/// The row's note (at most 200 characters, settings-page.md §0).
pub const RENDERER_NOTE: &str = "How sounds at a place are rendered. Advanced places them all round you and hears walls; it is still being built. Takes effect at the next start.";

/// The test aid that overrides the saved row for a run (`vanilla` or `advanced`).
pub const RENDERER_ENV: &str = "NVF_AUDIO_RENDERER";

/// The Audio renderer row's value: the next start's choice. The run's own renderer is
/// [`Stage`]'s, chosen once ([`choose_stage`]).
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct RendererRow(pub StageKind);

impl Default for RendererRow {
    fn default() -> Self {
        RendererRow(StageKind::Vanilla)
    }
}

/// The run's renderer: the test aid when it names one, else the row as saved.
fn decide(aid: Option<&str>, row: StageKind) -> StageKind {
    aid.and_then(StageKind::named).unwrap_or(row)
}

/// The Audio renderer row (Audio › Sound; nvf-settings-layout places it), a list read
/// once at the start: the stage is chosen after the INI's rows are applied
/// ([`choose_stage`]), and a change in the page waits for the next start.
pub fn register_settings(app: &mut App, group: &'static str) {
    use crate::settings::{add_choice_list, set_applies_at_start, ChoiceList, Setting};
    fn take(w: &mut World, text: &str) -> bool {
        let Some(kind) = StageKind::named(text) else { return false };
        w.resource_mut::<RendererRow>().0 = kind;
        true
    }
    fn chosen(w: &World) -> String {
        w.resource::<RendererRow>().0.name().to_string()
    }
    app.init_resource::<RendererRow>();
    add_choice_list(
        app,
        Setting { key: RENDERER_KEY, group, label: "Audio renderer", note: RENDERER_NOTE, switches: "", get: |_| false, set: |_, _| {}, slider: None },
        ChoiceList { names: |_| StageKind::ALL.iter().map(|k| k.name().to_string()).collect(), chosen, pick: take, save: chosen, load: take, ask_keep: false },
    );
    set_applies_at_start(app, RENDERER_KEY);
    register_acoustics(app, group);
    app.add_systems(PostStartup, choose_stage.after(crate::settings::apply_stored));
}

/// Chooses the run's stage, once, when the INI's rows are in: the advanced one when the
/// row (or the test aid) asks for it, else the vanilla one the run started with. One log
/// line says which plays.
fn choose_stage(
    mut commands: Commands,
    row: Res<RendererRow>,
    stage: Res<Stage>,
    acoustics: Res<Acoustics>,
    out: Option<Res<crate::audio_out::AudioOut>>,
    volumes: Option<Res<crate::audio_out::SoundVolumes>>,
    geometry: Option<ResMut<crate::audio_geometry::Geometry>>,
) {
    let wanted = decide(std::env::var(RENDERER_ENV).ok().as_deref(), row.0);
    if wanted == StageKind::Advanced && stage.kind() != StageKind::Advanced {
        // The shared room plays into the run-long mixer; without an output there is
        // none, and each sound keeps a reverb of its own.
        let bus = out.zip(volumes).map(|(out, volumes)| {
            let (bus, back) = RoomBus::new(volumes.clone());
            out.mixer().add(back);
            bus
        });
        if let Some(bus) = &bus {
            commands.insert_resource(bus.clone());
        }
        let started = AdvancedStage::start(acoustics.clone(), bus);
        // The acoustic scene is made with the same library (`crate::audio_geometry`).
        if let (Some(mut geometry), Ok(stage)) = (geometry, &started) {
            geometry.set_library(stage.how.hrtf.clone());
        }
        let chosen = Stage::chosen(Some(started));
        info!("audio stage: {} for this run (asked for: advanced)", chosen.kind().name().to_ascii_lowercase());
        // Not under test: the carry is one value for the whole process, and a test that
        // starts the advanced stage would change the curve the `sfx` tests measure while
        // they run beside it.
        if chosen.kind() == StageKind::Advanced && !cfg!(test) {
            crate::sfx::set_carry(crate::sfx::ADVANCED_CARRY);
        }
        commands.insert_resource(chosen);
    } else {
        info!("audio stage: {} for this run", stage.kind().name().to_ascii_lowercase());
    }
}

/// The most channels a voice is carried in through [`Varispeed`] (`sfx::MAX_CHANNELS`: a
/// sound file's most); a source with more loses the ones past it.
const VARISPEED_CHANNELS: usize = crate::sfx::MAX_CHANNELS as usize;

/// The slowest and fastest a voice is played by [`Varispeed`], as parts of its own speed
/// [engineering choice: `sfx` keeps a pitch within 0.25 to 4 and slow motion goes down
/// to a few hundredths; outside this a speed is a fault, not a sound].
const VARISPEED_RANGE: (f64, f64) = (1.0 / 64.0, 64.0);

/// A source at the output's rate, played at its voice's speed: each frame out is the
/// straight line between the two input frames it falls between [engineering choice: as
/// rodio 0.22 changes a rate, so no worse than the vanilla path, where the player does
/// it], and the place in the input moves on by `input rate × speed ÷ output rate` a
/// frame, the speed read as it is now ([`StageSpeed`]), so a change of speed bends the
/// pitch without a step. A frame that falls on an input frame is that frame to the bit.
/// Its channels are the input's; a last frame cut short is played with silence for what
/// is missing, or dropped (`whole_frames`). Nothing allocated, no lock.
pub struct Varispeed<S> {
    input: S,
    channels: usize,
    /// Input frames to an output frame at speed 1.
    ratio: f64,
    speed: StageSpeed,
    /// A placed voice whose pitch bends as it and the listener close or part (Doppler,
    /// `sfx::hear`): its speed is times [`Pan::bend`].
    bend: Option<Pan>,
    whole_frames: bool,
    /// The two input frames the place is between, and how far from `cur` to `nxt`.
    cur: [Sample; VARISPEED_CHANNELS],
    nxt: [Sample; VARISPEED_CHANNELS],
    frac: f64,
    /// `cur` has been read; `nxt` is the silence after the input's end; nothing is left.
    primed: bool,
    nxt_is_end: bool,
    done: bool,
    /// The output frame being given and the next channel of it.
    out: [Sample; VARISPEED_CHANNELS],
    ch: usize,
}

impl<S: Source> Varispeed<S> {
    fn new(input: S, speed: StageSpeed, bend: Option<Pan>, whole_frames: bool) -> Varispeed<S> {
        let channels = input.channels().get() as usize;
        let ratio = input.sample_rate().get() as f64 / crate::audio_out::RATE as f64;
        Varispeed {
            input,
            channels,
            ratio,
            speed,
            bend,
            whole_frames,
            cur: [0.0; VARISPEED_CHANNELS],
            nxt: [0.0; VARISPEED_CHANNELS],
            frac: 0.0,
            primed: false,
            nxt_is_end: false,
            done: false,
            out: [0.0; VARISPEED_CHANNELS],
            ch: 0,
        }
    }

    /// The channels given: the input's, at most [`VARISPEED_CHANNELS`].
    fn given(&self) -> usize {
        self.channels.clamp(1, VARISPEED_CHANNELS)
    }

    /// The next input frame; `None` at the end (or at a frame cut short, where those are
    /// dropped).
    fn read(&mut self) -> Option<[Sample; VARISPEED_CHANNELS]> {
        let mut frame = [0.0; VARISPEED_CHANNELS];
        let mut n = 0;
        for s in (&mut self.input).take(self.channels.max(1)) {
            if n < VARISPEED_CHANNELS {
                frame[n] = s;
            }
            n += 1;
        }
        (n > 0 && !(self.whole_frames && n < self.channels.max(1))).then_some(frame)
    }

    /// `nxt` becomes `cur`, and the frame after it `nxt` (silence, once, at the end).
    fn step(&mut self) {
        self.cur = self.nxt;
        if self.nxt_is_end {
            self.done = true;
            return;
        }
        match self.read() {
            Some(f) => self.nxt = f,
            None => {
                self.nxt = [0.0; VARISPEED_CHANNELS];
                self.nxt_is_end = true;
            }
        }
    }

    /// Works out the next output frame into `out`; false when nothing is left.
    fn frame(&mut self) -> bool {
        if !self.primed {
            self.primed = true;
            // Two steps: the first frame into `cur`, the second into `nxt`.
            self.step();
            if !self.done {
                self.step();
            }
        }
        if self.done {
            return false;
        }
        let given = self.given();
        if self.frac == 0.0 {
            self.out = self.cur;
        } else {
            let f = self.frac as f32;
            for i in 0..given {
                self.out[i] = self.cur[i] + (self.nxt[i] - self.cur[i]) * f;
            }
        }
        let speed = self.speed.get() as f64 * self.bend.as_ref().map_or(1.0, |b| b.bend() as f64);
        let speed = if speed.is_finite() { speed.clamp(VARISPEED_RANGE.0, VARISPEED_RANGE.1) } else { 1.0 };
        self.frac += self.ratio * speed;
        while self.frac >= 1.0 && !self.done {
            self.frac -= 1.0;
            self.step();
        }
        true
    }
}

impl<S: Source> Iterator for Varispeed<S> {
    type Item = Sample;

    fn next(&mut self) -> Option<Sample> {
        if self.ch == 0 && !self.frame() {
            return None;
        }
        let s = self.out[self.ch];
        self.ch += 1;
        if self.ch >= self.given() {
            self.ch = 0;
        }
        Some(s)
    }
}

impl<S: Source> Source for Varispeed<S> {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> ChannelCount {
        NonZero::new(self.given() as u16).unwrap_or(NonZero::<u16>::MIN)
    }

    fn sample_rate(&self) -> SampleRate {
        NonZero::new(crate::audio_out::RATE).unwrap_or(NonZero::<u32>::MIN)
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// How long a panned sound's gain takes to move a whole unit to a new target (#2217)
/// [design: the same scale as `audio_out::VOLUME_EASE`, so a turn of the listener or a
/// sound passing does not step the gains between two blocks of samples; how the original
/// moves its pan is not known]. Timed in the sound's own frames, so slowed playing
/// stretches it as it stretches the sound.
pub const PAN_EASE: Duration = Duration::from_millis(20);

/// The gains a panned sound plays at, its decoder's own (never the shared [`Pan`]'s):
/// the first frame plays at the targets as they are, each one after moves each gain
/// toward its target by at most `step` (a whole unit over [`PAN_EASE`] at the source's
/// rate); one pair for both channels of a frame. A target that is not a number leaves
/// its gain where it is (centred, 1, before the first frame). Nothing allocated, no lock.
///
/// The muffle of main's sound occlusion (`crate::occlusion`, [`Pan::muffle`]) eases the same
/// way at its own pace ([`MUFFLE_EASE`]): its first frame takes the target, then it moves by
/// at most `muffle_step` a frame ([`PanEase::muffled`]). The vanilla stage plays it; the
/// advanced stage has its own occlusion (`crate::audio_occlusion`) and does not.
#[derive(Clone, Debug)]
pub(crate) struct PanEase {
    now: Option<[f32; 2]>,
    step: f32,
    muffle: Option<f32>,
    muffle_step: f32,
    /// The one-pole low-pass's state and coefficient ([`MUFFLE_CUTOFF_HZ`]).
    low: f32,
    low_a: f32,
}

/// How long a sound's muffle ([`Pan::muffle`], `crate::occlusion`) takes to move a whole
/// unit [design: slower than the pan, so the rays' steps of a third, ten times a second,
/// glide into one another and a sound passing a door frame fades].
pub const MUFFLE_EASE: Duration = Duration::from_millis(150);
/// The corner of the low-pass a wholly muffled sound plays through, Hz [design]: the
/// muffled sound is the dry one blended toward its low-passed copy by the muffle.
pub const MUFFLE_CUTOFF_HZ: f32 = 1000.0;
/// The share of its level a wholly muffled sound loses (0.7: 10.5 dB) [design]; in
/// between, that share times the muffle.
pub const MUFFLE_LOSS: f32 = 0.7;

impl PanEase {
    pub(crate) fn new(rate: u32) -> PanEase {
        let rate = rate.max(1) as f32;
        let cutoff = MUFFLE_CUTOFF_HZ.min(rate * 0.45);
        PanEase {
            now: None,
            step: 1.0 / (rate * PAN_EASE.as_secs_f32()),
            muffle: None,
            muffle_step: 1.0 / (rate * MUFFLE_EASE.as_secs_f32()),
            low: 0.0,
            low_a: 1.0 - (-std::f32::consts::TAU * cutoff / rate).exp(),
        }
    }

    /// The sample `x` muffled as far as the eased muffle has reached toward `target`
    /// (0 to 1; one that is not a number leaves it where it is): unchanged at 0, else
    /// blended toward its low-passed copy and made quieter (see [`MUFFLE_LOSS`]).
    pub(crate) fn muffled(&mut self, x: Sample, target: f32) -> Sample {
        let was = self.muffle.unwrap_or(0.0);
        let t = if target.is_finite() { target.clamp(0.0, 1.0) } else { was };
        let k = match self.muffle {
            None => t,
            Some(k) => k + (t - k).clamp(-self.muffle_step, self.muffle_step),
        };
        self.muffle = Some(k);
        if k <= 0.0 {
            return x;
        }
        // Coming out of no muffle: the low-pass starts at the sound as it is, not at an old
        // state, so the blend does not step.
        if was <= 0.0 {
            self.low = x;
        }
        self.low += self.low_a * (x - self.low);
        // No subnormal state through a long silence.
        if self.low.abs() < 1e-30 {
            self.low = 0.0;
        }
        (x + k * (self.low - x)) * (1.0 - MUFFLE_LOSS * k)
    }

    /// The gains of the next frame, for `target`.
    pub(crate) fn next(&mut self, target: [f32; 2]) -> [f32; 2] {
        let now = match self.now {
            None => target.map(|t| if t.is_finite() { t } else { 1.0 }),
            Some(now) => [0, 1].map(|i| if target[i].is_finite() { now[i] + (target[i] - now[i]).clamp(-self.step, self.step) } else { now[i] }),
        };
        self.now = Some(now);
        now
    }
}

/// [`Air`] as a playing goes through it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AirRun {
    /// Silent frames still to come, and the low-pass's share of each new sample.
    pub(crate) wait: usize,
    share: f32,
    last: [f32; 2],
}

impl AirRun {
    /// For a file of `rate` frames a second played `speed` times as fast.
    pub(crate) fn new(air: Air, rate: u32, speed: f32) -> AirRun {
        let share = 1.0 - (-std::f32::consts::TAU * air.cutoff / rate.max(1) as f32).exp();
        AirRun { wait: (air.delay * speed * rate as f32) as usize, share: share.clamp(0.0, 1.0), last: [0.0; 2] }
    }

    pub(crate) fn filter(&mut self, l: f32, r: f32) -> (f32, f32) {
        self.last[0] += (l - self.last[0]) * self.share;
        self.last[1] += (r - self.last[1]) * self.share;
        (self.last[0], self.last[1])
    }
}

/// A frame through a sound's reverb, if it has one; once the input has ended
/// (`None`), the reverb's tail.
pub(crate) fn with_reverb(frame: Option<(Sample, Sample)>, reverb: &mut Option<Reverb>) -> Option<(Sample, Sample)> {
    match (frame, reverb) {
        (Some((l, r)), Some(rv)) => Some(rv.process(l, r)),
        (None, Some(rv)) => rv.tail(),
        (frame, None) => frame,
    }
}

/// One voice through [`VanillaStage`]: `input`'s frames as the spec says, in stereo.
/// Nothing allocated and no lock once it plays (the reverb's buffers are made with it).
pub struct VanillaVoice<S> {
    input: S,
    /// The input's channels when the voice was made (a source keeps them).
    channels: usize,
    /// Mixed to one channel first.
    downmix: bool,
    /// The gains' targets and where the gains are, for a voice at a place.
    pan: Option<(Pan, PanEase)>,
    filter: Option<VoiceFilter>,
    air: Option<AirRun>,
    reverb: Option<Reverb>,
    whole_frames: bool,
    /// Seconds the air holds the sound back, at the speed it is played.
    late: f32,
    /// The right sample of the frame whose left was just given.
    right: Option<Sample>,
}

impl<S: Source> VanillaVoice<S> {
    fn new(input: S, spec: &VoiceSpec) -> VanillaVoice<S> {
        let rate = input.sample_rate().get();
        let filter = spec.filter.filter(rate);
        VanillaVoice {
            channels: input.channels().get() as usize,
            downmix: spec.downmix || filter.is_some(),
            pan: match &spec.spatial {
                Spatial::Flat => None,
                Spatial::Point(pan) => Some((pan.clone(), PanEase::new(rate))),
            },
            filter,
            air: spec.air.map(|(a, speed)| AirRun::new(a, rate, speed)),
            reverb: spec.reverb.map(|p| p.reverb(rate)),
            whole_frames: spec.whole_frames,
            late: spec.air.map_or(0.0, |(a, speed)| a.delay * speed),
            right: None,
            input,
        }
    }

    /// The next frame before the reverb: silence while the air holds the sound back, then
    /// the input's frame mixed, filtered, placed and through the air's low-pass; `None`
    /// when the input has ended.
    fn frame(&mut self) -> Option<(Sample, Sample)> {
        if let Some(a) = self.air.as_mut().filter(|a| a.wait > 0) {
            a.wait -= 1;
            return Some((0.0, 0.0));
        }
        let c = self.channels.max(1);
        // The frame's first two samples and the sum of all of them.
        let (mut first, mut second, mut sum, mut n) = (0.0, 0.0, 0.0, 0);
        for s in (&mut self.input).take(c) {
            match n {
                0 => first = s,
                1 => second = s,
                _ => {}
            }
            sum += s;
            n += 1;
        }
        if n == 0 || (self.whole_frames && n < c) {
            return None;
        }
        let (l, r) = if self.downmix || self.pan.is_some() {
            let mut m = sum / c as f32;
            if let Some(f) = self.filter.as_mut() {
                m = f.run(m);
            }
            match self.pan.as_mut() {
                Some((pan, ease)) => {
                    let m = ease.muffled(m, pan.muffle());
                    let [l, r] = ease.next(pan.get());
                    (m * l, m * r)
                }
                None => (m, m),
            }
        } else if c == 1 {
            (first, first)
        } else {
            (first, second)
        };
        Some(self.air.as_mut().map_or((l, r), |a| a.filter(l, r)))
    }

    fn total_duration(&self) -> Option<Duration> {
        let tail = self.reverb.as_ref().map_or(0.0, Reverb::seconds_left);
        self.input.total_duration().map(|d| d + Duration::from_secs_f32(tail + self.late))
    }
}

impl<S: Source> Iterator for VanillaVoice<S> {
    type Item = Sample;

    fn next(&mut self) -> Option<Sample> {
        if let Some(r) = self.right.take() {
            return Some(r);
        }
        let frame = self.frame();
        let (l, r) = with_reverb(frame, &mut self.reverb)?;
        self.right = Some(r);
        Some(l)
    }
}

/// Frames the HRTF works on at a time [measured: Phase P, 256 costs the same a call as
/// 512 and halves how stale a direction can be]. A placed voice gives its frames in runs
/// of this many: it reads a block ahead from its source, which adds no delay.
pub const HRTF_BLOCK: usize = 256;

/// The gain on what the HRTF gives, so a sound through it is about as loud as the same
/// sound panned [measured: Phase P, the near ear of the built-in HRTF is 4.6 dB over the
/// input; to be tuned by ear].
pub const HRTF_TRIM: f32 = 0.59;

/// How long a blocked sound's level and dullness take to move all the way, without the
/// page's row [design: long enough that walking past a door frame is a fade and not a
/// cut (the owner's playtest found 40 ms a hard cut), short enough to follow a door; 250
/// ms until the rays looked along more than one line, then quicker at the owner's word].
pub const BLOCK_EASE: Duration = Duration::from_millis(150);

/// The "Occlusion smoothing" row's range and step (ms); the row's slider is a part of
/// the longest.
pub const BLOCK_EASE_RANGE: (u32, u32) = (20, 500);
pub const BLOCK_EASE_STEP: u32 = 10;

/// Frames between a voice's looks at the "Occlusion smoothing" row.
const EASE_LOOK: u32 = 256;

/// … in a voice's first [`BLOCK_YOUNG`]: a sound that starts behind a wall is not looked
/// at until a frame or two after it starts, and must not be heard clear first.
pub const BLOCK_EASE_YOUNG: Duration = Duration::from_millis(8);
pub const BLOCK_YOUNG: Duration = Duration::from_millis(100);

/// Metres at which the "distance" cue has doubled a sound's share in the room [design: to
/// be tuned by ear].
const ROOM_DISTANCE: f32 = 40.0;

/// The test aid naming the environmental cues of a run, so each can be heard on its own
/// (a comma list of `behind`, `room`, `distance`; `none`): not settings rows.
pub const CUES_ENV: &str = "NVF_AUDIO_CUES";

/// The advanced renderer's environmental cues [design: the proposal's tier 1, "one at a
/// time behind test switches"].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cues {
    /// A sound with something between it and the listener is quieter and duller.
    pub behind: bool,
    /// A blocked sound still sounds in the room at its open level: what goes into the
    /// reverb is the sound before the wall, so it is heard as in another room, not as
    /// further away.
    pub room: bool,
    /// A far sound has more of the room in it. Never where the sound has no room, never
    /// on a spoken line, and it is not a second roll-off: the direct sound is untouched.
    pub distance: bool,
}

impl Cues {
    /// A run's cues without the test aid. `distance` waits for its tuning.
    pub const DEFAULT: Cues = Cues { behind: true, room: true, distance: false };

    /// The cues `text` names ([`CUES_ENV`]); the defaults without it.
    pub fn named(text: Option<&str>) -> Cues {
        let Some(text) = text else { return Cues::DEFAULT };
        let has = |name: &str| text.split(',').any(|w| w.trim().eq_ignore_ascii_case(name));
        Cues { behind: has("behind"), room: has("room"), distance: has("distance") }
    }
}

#[derive(Debug)]
struct Rows {
    headphones: AtomicBool,
    occlusion: AtomicBool,
    transmission: AtomicBool,
    doppler: AtomicBool,
    ballistics: AtomicBool,
    geometry: AtomicBool,
    geometry_cache: AtomicBool,
    block_ease_ms: AtomicU32,
    max_sources: AtomicU32,
    /// Voices holding an HRTF now, every voice that got one, and every voice that asked
    /// with none left.
    live: AtomicU32,
    placed: AtomicU64,
    over: AtomicU64,
    cues: Cues,
}

/// The advanced renderer's rows of the settings page (Audio › Acoustics), shared with
/// the stage: a change is taken up by the sounds that start after it.
#[derive(Resource, Clone, Debug)]
pub struct Acoustics(Arc<Rows>);

impl Default for Acoustics {
    fn default() -> Self {
        Acoustics::with_cues(Cues::DEFAULT)
    }
}

/// The values of the "Placed sounds" row, and the one a run starts with [measured:
/// Phase P, 32 voices through the HRTF are under 3% of one core].
pub const MAX_SOURCES: [u32; 4] = [16, 32, 48, 64];
pub const MAX_SOURCES_DEFAULT: u32 = 32;

impl Acoustics {
    pub fn with_cues(cues: Cues) -> Acoustics {
        Acoustics(Arc::new(Rows {
            headphones: AtomicBool::new(true),
            occlusion: AtomicBool::new(true),
            transmission: AtomicBool::new(true),
            doppler: AtomicBool::new(true),
            ballistics: AtomicBool::new(true),
            geometry: AtomicBool::new(false),
            geometry_cache: AtomicBool::new(true),
            block_ease_ms: AtomicU32::new(BLOCK_EASE.as_millis() as u32),
            max_sources: AtomicU32::new(MAX_SOURCES_DEFAULT),
            live: AtomicU32::new(0),
            placed: AtomicU64::new(0),
            over: AtomicU64::new(0),
            cues,
        }))
    }

    /// The rows' defaults with the cues the test aid names ([`CUES_ENV`]).
    pub fn from_env() -> Acoustics {
        Acoustics::with_cues(Cues::named(std::env::var(CUES_ENV).ok().as_deref()))
    }

    pub fn cues(&self) -> Cues {
        self.0.cues
    }

    /// Output is Headphones: placed sounds go through the HRTF.
    pub fn headphones(&self) -> bool {
        self.0.headphones.load(Ordering::Relaxed)
    }

    pub fn set_headphones(&self, on: bool) {
        self.0.headphones.store(on, Ordering::Relaxed);
    }

    pub fn occlusion(&self) -> bool {
        self.0.occlusion.load(Ordering::Relaxed)
    }

    pub fn set_occlusion(&self, on: bool) {
        self.0.occlusion.store(on, Ordering::Relaxed);
    }

    pub fn transmission(&self) -> bool {
        self.0.transmission.load(Ordering::Relaxed)
    }

    pub fn set_transmission(&self, on: bool) {
        self.0.transmission.store(on, Ordering::Relaxed);
    }

    pub fn doppler(&self) -> bool {
        self.0.doppler.load(Ordering::Relaxed)
    }

    pub fn set_doppler(&self, on: bool) {
        self.0.doppler.store(on, Ordering::Relaxed);
    }

    pub fn ballistics(&self) -> bool {
        self.0.ballistics.load(Ordering::Relaxed)
    }

    pub fn set_ballistics(&self, on: bool) {
        self.0.ballistics.store(on, Ordering::Relaxed);
    }

    /// "World geometry": what blocks a sound is worked out from the shapes round the
    /// listener (`crate::audio_geometry`).
    pub fn geometry(&self) -> bool {
        self.0.geometry.load(Ordering::Relaxed)
    }

    pub fn set_geometry(&self, on: bool) {
        self.0.geometry.store(on, Ordering::Relaxed);
    }

    /// "Geometry cache": the scene's meshes are kept on disk and read back
    /// (`crate::audio_geometry`).
    pub fn geometry_cache(&self) -> bool {
        self.0.geometry_cache.load(Ordering::Relaxed)
    }

    pub fn set_geometry_cache(&self, on: bool) {
        self.0.geometry_cache.store(on, Ordering::Relaxed);
    }

    /// "Occlusion smoothing" (ms): how long a blocked sound's level and dullness take to
    /// move all the way. Read by playing voices, so a change is heard at once.
    pub fn block_ease_ms(&self) -> u32 {
        self.0.block_ease_ms.load(Ordering::Relaxed)
    }

    pub fn set_block_ease_ms(&self, ms: u32) {
        self.0.block_ease_ms.store(ms.clamp(BLOCK_EASE_RANGE.0, BLOCK_EASE_RANGE.1), Ordering::Relaxed);
    }

    pub fn max_sources(&self) -> u32 {
        self.0.max_sources.load(Ordering::Relaxed)
    }

    pub fn set_max_sources(&self, n: u32) {
        self.0.max_sources.store(n, Ordering::Relaxed);
    }

    /// One of the HRTF's places, while there is one; given back when the slot drops.
    fn take_slot(&self) -> Option<Slot> {
        let rows = &self.0;
        let max = rows.max_sources.load(Ordering::Relaxed);
        let mut live = rows.live.load(Ordering::Relaxed);
        loop {
            if live >= max {
                rows.over.fetch_add(1, Ordering::Relaxed);
                return None;
            }
            match rows.live.compare_exchange_weak(live, live + 1, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => {
                    rows.placed.fetch_add(1, Ordering::Relaxed);
                    return Some(Slot(self.clone()));
                }
                Err(now) => live = now,
            }
        }
    }
}

/// A voice's place among the sounds the HRTF renders ([`Acoustics::take_slot`]).
struct Slot(Acoustics);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0 .0.live.fetch_sub(1, Ordering::Relaxed);
    }
}

/// What [`AdvancedStage`] renders a voice with: the page's rows, and the HRTF when the
/// library is there.
#[derive(Clone, Debug)]
pub struct Rendering {
    acoustics: Acoustics,
    hrtf: Option<Hrtf>,
    /// The shared room (`crate::room_bus`), when the run has one.
    bus: Option<RoomBus>,
}

/// Frames between a voice's looks at its category's volume and its sink's level, for
/// what it sends into the shared room.
const SEND_LOOK: u32 = 64;

/// A voice's line into the shared room.
struct BusSend {
    bus: RoomBus,
    category: crate::audio_out::SoundCategory,
    /// The sound's own send (`RoomSend::send`).
    send: f32,
    level: StageSpeed,
    /// The send times the sink's level and the category's volume, as last looked at.
    gain: f32,
    look: u32,
    /// Its place in the room's ring of frames (`RoomBus::send`).
    place: u64,
}

impl BusSend {
    #[inline]
    fn send(&mut self, x: f32) {
        if self.look == 0 {
            self.look = SEND_LOOK;
            self.gain = self.send * self.level.level() * self.bus.category_gain(self.category);
        }
        self.look -= 1;
        self.bus.send(&mut self.place, x * self.gain);
    }
}

/// What stands in a sound's way, eased: the level and the low-pass move to the targets
/// the main thread sets ([`Pan::set_blocked`]) over [`BLOCK_EASE`], or over what the
/// page's "Occlusion smoothing" row says now when it follows one ([`BlockEase::following`]).
/// With nothing in the way and at rest it gives the sample back untouched, to the bit.
pub(crate) struct BlockEase {
    gain: f32,
    /// The one-pole low-pass's share of each new sample (1: open), and where it is.
    share: f32,
    last: f32,
    step: f32,
    /// The step of a voice's first frames, and how many of them are left.
    quick: f32,
    young: u32,
    rate: f32,
    /// The cutoff the target share was worked out for, and that share.
    cutoff: f32,
    target_share: f32,
    /// The rows whose "Occlusion smoothing" sets `step`, and frames to the next look.
    rows: Option<Acoustics>,
    look: u32,
}

impl BlockEase {
    /// … whose time is the page's row, as it is now and as it changes.
    pub(crate) fn following(rate: u32, rows: &Acoustics) -> BlockEase {
        BlockEase { rows: Some(rows.clone()), ..BlockEase::new(rate) }
    }

    pub(crate) fn new(rate: u32) -> BlockEase {
        let rate = rate.max(1) as f32;
        BlockEase {
            rows: None,
            look: 0,
            gain: 1.0,
            share: 1.0,
            last: 0.0,
            step: 1.0 / (rate * BLOCK_EASE.as_secs_f32()),
            quick: 1.0 / (rate * BLOCK_EASE_YOUNG.as_secs_f32()),
            young: (rate * BLOCK_YOUNG.as_secs_f32()) as u32,
            rate,
            cutoff: f32::INFINITY,
            target_share: 1.0,
        }
    }

    /// Nothing in the way and at rest.
    pub(crate) fn clear(&self) -> bool {
        self.gain == 1.0 && self.share == 1.0
    }

    pub(crate) fn run(&mut self, (gain, cutoff): (f32, f32), m: f32) -> f32 {
        if cutoff.to_bits() != self.cutoff.to_bits() {
            self.cutoff = cutoff;
            self.target_share = if cutoff.is_finite() { (1.0 - (-std::f32::consts::TAU * cutoff.max(20.0) / self.rate).exp()).clamp(0.0, 1.0) } else { 1.0 };
        }
        let gain = if gain.is_finite() { gain.clamp(0.0, 1.0) } else { 1.0 };
        if let Some(rows) = &self.rows {
            if self.look == 0 {
                self.look = EASE_LOOK;
                self.step = 1000.0 / (self.rate * rows.block_ease_ms().max(1) as f32);
            }
            self.look -= 1;
        }
        let step = if self.young > 0 {
            self.young -= 1;
            self.quick
        } else {
            self.step
        };
        self.gain += (gain - self.gain).clamp(-step, step);
        self.share += (self.target_share - self.share).clamp(-step, step);
        if self.clear() {
            self.last = m;
            return m;
        }
        self.last += (m - self.last) * self.share;
        self.last * self.gain
    }
}

/// A placed voice's HRTF: the effect, and the block it is giving.
struct Binaural {
    voice: BinauralVoice,
    pan: Pan,
    input: Vec<f32>,
    left: Vec<f32>,
    right: Vec<f32>,
    /// What goes into the room for each frame of the block.
    feed: Vec<f32>,
    /// The next frame of the block to give; the block's length when a new one is due.
    at: usize,
    /// The source has ended; blocks of the effect's tail still to give.
    ended: bool,
    tail: usize,
    _slot: Slot,
}

/// One frame of a voice before it is placed.
enum Raw {
    /// The air still holds the sound back.
    Silence,
    /// A frame whose channels are kept.
    Stereo(Sample, Sample),
    /// A frame mixed to one channel and filtered.
    Mono(Sample),
}

/// One voice through [`AdvancedStage`]: the source at the output's rate and the voice's
/// speed ([`Varispeed`]), then, in the vanilla stage's order, the air's delay; the frame
/// mixed to one channel and filtered; what stands in its way ([`BlockEase`]); its place
/// (the HRTF a block at a time, or the eased gains); the air's low-pass; the reverb and
/// its tail, fed by the sound as it is before the wall when it is blocked ([`Cues`]).
///
/// A voice with nothing in its way, no HRTF and the `distance` cue off plays the vanilla
/// stage's samples (`crate::audio_parity`). Its buffers are made with it; nothing is
/// allocated and no lock is taken once it plays.
pub struct AdvancedVoice<S> {
    input: Varispeed<S>,
    channels: usize,
    downmix: bool,
    pan: Option<(Pan, PanEase)>,
    filter: Option<VoiceFilter>,
    air: Option<AirRun>,
    reverb: Option<Reverb>,
    /// In place of `reverb`: the sound's room is the shared one, and the voice ends with
    /// its sound.
    bus: Option<Box<BusSend>>,
    block: Option<Box<BlockEase>>,
    binaural: Option<Box<Binaural>>,
    /// The cues of this voice ([`Cues::room`], [`Cues::distance`]).
    room: bool,
    distance: bool,
    right: Option<Sample>,
}

impl<S: Source> AdvancedVoice<S> {
    fn new(source: S, spec: &VoiceSpec, speed: StageSpeed, how: &Rendering) -> AdvancedVoice<S> {
        let rate = crate::audio_out::RATE;
        let cues = how.acoustics.cues();
        let pan = match &spec.spatial {
            Spatial::Flat => None,
            Spatial::Point(pan) => Some(pan.clone()),
        };
        let bend = pan.clone().filter(|_| how.acoustics.doppler());
        // A sound in a room, where the run has a shared one: it sends there. So does a
        // spoken line, whose own reverb would be cut at the line's end (the original's
        // way, kept by the vanilla stage): in the shared room it rings out [design, the
        // owner's playtest 2026-12-08: the cut was heard as harsh].
        let bus = match (&how.bus, spec.category, spec.reverb) {
            (Some(bus), Some(category), Some(room)) => {
                bus.joined();
                Some(Box::new(BusSend { bus: bus.clone(), category, send: room.send.clamp(0.0, 1.0), level: speed.clone(), gain: 0.0, look: 0, place: 0 }))
            }
            _ => None,
        };
        let input = Varispeed::new(source, speed, bend, spec.whole_frames);
        let filter = spec.filter.filter(rate);
        let binaural = pan.as_ref().filter(|_| how.acoustics.headphones()).and_then(|pan| {
            let hrtf = how.hrtf.as_ref()?;
            let slot = how.acoustics.take_slot()?;
            let voice = BinauralVoice::new(hrtf).ok()?;
            let n = hrtf.block();
            Some(Box::new(Binaural { voice, pan: pan.clone(), input: vec![0.0; n], left: vec![0.0; n], right: vec![0.0; n], feed: vec![0.0; n], at: n, ended: false, tail: 0, _slot: slot }))
        });
        AdvancedVoice {
            channels: input.channels().get() as usize,
            downmix: spec.downmix || filter.is_some(),
            block: pan.as_ref().filter(|_| cues.behind).map(|_| Box::new(BlockEase::following(rate, &how.acoustics))),
            pan: pan.map(|pan| (pan, PanEase::new(rate))),
            filter,
            // What comes out of the resampler is at the speed heard: the air's delay is
            // timed in its frames as they are.
            air: spec.air.map(|(a, _)| AirRun::new(a, rate, 1.0)),
            reverb: spec.reverb.filter(|_| bus.is_none()).map(|p| p.reverb(rate)),
            bus,
            binaural,
            room: cues.room,
            // Never on a spoken line (its reverb is cut at its end), never without a room.
            distance: cues.distance && spec.reverb.is_some_and(|r| !r.cut_at_end),
            right: None,
            input,
        }
    }

    /// The next frame of the source before it is placed; `None` at its end.
    fn raw(&mut self) -> Option<Raw> {
        if let Some(a) = self.air.as_mut().filter(|a| a.wait > 0) {
            a.wait -= 1;
            return Some(Raw::Silence);
        }
        let c = self.channels.max(1);
        let (mut first, mut second, mut sum, mut n) = (0.0, 0.0, 0.0, 0);
        for s in (&mut self.input).take(c) {
            match n {
                0 => first = s,
                1 => second = s,
                _ => {}
            }
            sum += s;
            n += 1;
        }
        if n == 0 {
            return None;
        }
        Some(if self.downmix || self.pan.is_some() {
            let mut m = sum / c as f32;
            if let Some(f) = self.filter.as_mut() {
                m = f.run(m);
            }
            Raw::Mono(m)
        } else if c == 1 {
            Raw::Stereo(first, first)
        } else {
            Raw::Stereo(first, second)
        })
    }

    /// A placed voice's frame `m`: what is heard directly (through what stands in the
    /// way), the gains it is panned by, and what goes into the room when that is not
    /// simply what is heard (`always`: the HRTF's voices, whose two ears are not the
    /// sound's level).
    fn placed(&mut self, m: Sample, always: bool) -> (Sample, [f32; 2], Option<Sample>) {
        let Some((pan, ease)) = self.pan.as_mut() else { return (m, [1.0, 1.0], None) };
        let gains = ease.next(pan.get());
        let (dry, clear) = match self.block.as_mut() {
            Some(b) => (b.run(pan.blocked(), m), b.clear()),
            None => (m, true),
        };
        let far = if self.distance { 1.0 + (pan.distance() / crate::sfx::UNITS_PER_METRE / ROOM_DISTANCE).clamp(0.0, 1.0) } else { 1.0 };
        let feed = (always || !clear || far != 1.0).then(|| (if self.room { m } else { dry }) * 0.5 * (gains[0] + gains[1]) * far);
        (dry, gains, feed)
    }

    fn aired(&mut self, l: Sample, r: Sample) -> (Sample, Sample) {
        self.air.as_mut().map_or((l, r), |a| a.filter(l, r))
    }

    /// The next frame before the reverb, and what goes into the room for it when that is
    /// not the frame's own mix; `None` when the source (and the HRTF's tail) has ended.
    fn frame(&mut self) -> Option<(Sample, Sample, Option<Sample>)> {
        if let Some(mut b) = self.binaural.take() {
            let out = self.binaural_frame(&mut b);
            self.binaural = Some(b);
            return out;
        }
        Some(match self.raw()? {
            Raw::Silence => (0.0, 0.0, None),
            Raw::Stereo(l, r) => {
                let (l, r) = self.aired(l, r);
                (l, r, None)
            }
            Raw::Mono(m) => {
                let (dry, [gl, gr], feed) = self.placed(m, false);
                let (l, r) = self.aired(dry * gl, dry * gr);
                (l, r, feed)
            }
        })
    }

    /// The next frame of a voice through the HRTF: a block is read from the source,
    /// rendered from where the sound is now, and given frame by frame.
    fn binaural_frame(&mut self, b: &mut Binaural) -> Option<(Sample, Sample, Option<Sample>)> {
        let n = b.input.len();
        if b.at >= n {
            if b.ended {
                if b.tail == 0 {
                    return None;
                }
                b.tail -= 1;
                b.input.fill(0.0);
                b.feed.fill(0.0);
            } else {
                for i in 0..n {
                    let (dry, feed) = match self.raw() {
                        Some(Raw::Mono(m)) => {
                            let (dry, _, feed) = self.placed(m, true);
                            (dry, feed.unwrap_or(0.0))
                        }
                        Some(Raw::Stereo(l, r)) => (0.5 * (l + r), 0.5 * (l + r)),
                        Some(Raw::Silence) => (0.0, 0.0),
                        None => {
                            b.ended = true;
                            b.tail = b.voice.tail().div_ceil(n);
                            b.input[i..].fill(0.0);
                            b.feed[i..].fill(0.0);
                            break;
                        }
                    };
                    b.input[i] = dry;
                    b.feed[i] = feed;
                }
            }
            match b.pan.direction() {
                Some(direction) => {
                    b.voice.apply(direction, Interpolation::Bilinear, &b.input, &mut b.left, &mut b.right);
                    for s in b.left.iter_mut().chain(b.right.iter_mut()) {
                        *s *= HRTF_TRIM;
                    }
                }
                // No one direction (a second listener): this block is panned.
                None => {
                    let [gl, gr] = b.pan.get();
                    for i in 0..n {
                        b.left[i] = b.input[i] * gl;
                        b.right[i] = b.input[i] * gr;
                    }
                }
            }
            b.at = 0;
        }
        let i = b.at;
        b.at += 1;
        let (l, r) = self.aired(b.left[i], b.right[i]);
        Some((l, r, Some(b.feed[i])))
    }
}

impl<S: Source> Iterator for AdvancedVoice<S> {
    type Item = Sample;

    fn next(&mut self) -> Option<Sample> {
        if let Some(r) = self.right.take() {
            return Some(r);
        }
        if self.bus.is_some() {
            // The room is the shared one: the frame as it is, what it sends beside it.
            let (l, r, feed) = self.frame()?;
            if let Some(bus) = self.bus.as_mut() {
                bus.send(feed.unwrap_or(0.5 * (l + r)));
            }
            self.right = Some(r);
            return Some(l);
        }
        let (l, r) = match (self.frame(), self.reverb.as_mut()) {
            (Some((l, r, Some(feed))), Some(reverb)) => reverb.process_fed(l, r, feed),
            (Some((l, r, _)), _) => with_reverb(Some((l, r)), &mut self.reverb)?,
            (None, _) => with_reverb(None, &mut self.reverb)?,
        };
        self.right = Some(r);
        Some(l)
    }
}

/// The advanced renderer's rows (Audio › Acoustics; nvf-settings-layout places them and
/// greys them without the Advanced renderer): read by the sounds that start after a
/// change.
fn register_acoustics(app: &mut App, group: &'static str) {
    use crate::settings::{add_choice_list, add_setting, ChoiceList, Setting, Slider};
    const OUTPUTS: [&str; 2] = ["Headphones", "Speakers"];
    fn output(w: &World) -> String {
        OUTPUTS[usize::from(!w.resource::<Acoustics>().headphones())].to_string()
    }
    fn take_output(w: &mut World, text: &str) -> bool {
        let Some(i) = OUTPUTS.iter().position(|o| o.eq_ignore_ascii_case(text.trim())) else { return false };
        w.resource::<Acoustics>().set_headphones(i == 0);
        true
    }
    fn sources(w: &World) -> String {
        w.resource::<Acoustics>().max_sources().to_string()
    }
    fn take_sources(w: &mut World, text: &str) -> bool {
        let Some(n) = text.trim().parse().ok().filter(|n| MAX_SOURCES.contains(n)) else { return false };
        w.resource::<Acoustics>().set_max_sources(n);
        true
    }
    app.insert_resource(Acoustics::from_env());
    add_choice_list(
        app,
        Setting { key: "acoustics-output", group, label: "Output", note: "Headphones places sounds all round you (HRTF). Speakers uses plain left and right.", switches: "", get: |_| false, set: |_, _| {}, slider: None },
        ChoiceList { names: |_| OUTPUTS.iter().map(|o| o.to_string()).collect(), chosen: output, pick: take_output, save: output, load: take_output, ask_keep: false },
    );
    add_setting(
        app,
        Setting {
            key: "acoustics-occlusion",
            group,
            label: "Occlusion",
            note: "Walls and closed doors between you and a sound make it quieter.",
            switches: "",
            get: |w| w.resource::<Acoustics>().occlusion(),
            set: |w, on| w.resource::<Acoustics>().set_occlusion(on),
            slider: None,
        },
    );
    add_setting(
        app,
        Setting {
            key: "acoustics-transmission",
            group,
            label: "Wall materials",
            note: "A blocked sound still comes through, duller, by what the wall is made of. Off: every wall sounds the same.",
            switches: "",
            get: |w| w.resource::<Acoustics>().transmission(),
            set: |w, on| w.resource::<Acoustics>().set_transmission(on),
            slider: None,
        },
    );
    add_setting(
        app,
        Setting {
            key: "acoustics-geometry",
            group,
            label: "World geometry",
            note: "Works out what hides a sound from the shapes of the world round you: a sound going behind an edge fades. Needs the Steam Audio library; uses more of the processor.",
            switches: "",
            get: |w| w.resource::<Acoustics>().geometry(),
            set: |w, on| w.resource::<Acoustics>().set_geometry(on),
            slider: None,
        },
    );
    // On or off, with what is on disk now beside it: a list of two, so the page can show
    // a number that changes.
    fn cache_names(_: &World) -> Vec<String> {
        let kept = crate::audio_geometry::cache_bytes() > 0;
        let size = crate::audio_geometry::cache_megabytes();
        vec![if kept { format!("Off ({size} kept)") } else { "Off".to_string() }, format!("On ({size})"), CACHE_CLEAR.to_string()]
    }
    /// The choice that deletes what is on disk: an action, nothing kept.
    const CACHE_CLEAR: &str = "Clear";
    fn pick_cache(w: &mut World, text: &str) -> bool {
        if text == CACHE_CLEAR {
            crate::audio_geometry::clear_cache();
            return true;
        }
        take_cache(w, text)
    }
    fn cache_chosen(w: &World) -> String {
        cache_names(w).swap_remove(usize::from(w.resource::<Acoustics>().geometry_cache()))
    }
    fn cache_saved(w: &World) -> String {
        (if w.resource::<Acoustics>().geometry_cache() { "on" } else { "off" }).to_string()
    }
    fn take_cache(w: &mut World, text: &str) -> bool {
        // The page's names carry the size; the INI's do not.
        let word = text.trim().split([' ', '(']).next().unwrap_or("");
        let on = if word.eq_ignore_ascii_case("on") {
            true
        } else if word.eq_ignore_ascii_case("off") {
            false
        } else {
            return false;
        };
        w.resource::<Acoustics>().set_geometry_cache(on);
        true
    }
    add_choice_list(
        app,
        Setting {
            key: "acoustics-geometry-cache",
            group,
            label: "Geometry cache",
            note: "Keeps what World geometry works out of each place on disk, so a place seen before is ready sooner. The size is what is kept now. Clear deletes it; Off keeps it and adds nothing.",
            switches: "",
            get: |_| false,
            set: |_, _| {},
            slider: None,
        },
        ChoiceList { names: cache_names, chosen: cache_chosen, pick: pick_cache, save: cache_saved, load: take_cache, ask_keep: false },
    );
    crate::settings::set_choice_action(app, "acoustics-geometry-cache", |name| name == CACHE_CLEAR);
    add_setting(
        app,
        Setting::slider(
            "acoustics-smoothing",
            group,
            "Occlusion smoothing",
            "How long a sound takes to fade as it goes behind something or comes out. Short follows quickly and can sound abrupt; long is gentle and lags.",
            Slider {
                get: |w| w.resource::<Acoustics>().block_ease_ms() as f32 / BLOCK_EASE_RANGE.1 as f32,
                set: |w, v| w.resource::<Acoustics>().set_block_ease_ms((v * BLOCK_EASE_RANGE.1 as f32 / BLOCK_EASE_STEP as f32).round() as u32 * BLOCK_EASE_STEP),
                min: BLOCK_EASE_RANGE.0 as f32 / BLOCK_EASE_RANGE.1 as f32,
                step: BLOCK_EASE_STEP as f32 / BLOCK_EASE_RANGE.1 as f32,
                shown: Some(|v| format!("{:.0} ms", v * BLOCK_EASE_RANGE.1 as f32)),
            },
        ),
    );
    add_setting(
        app,
        Setting {
            key: "acoustics-doppler",
            group,
            label: "Doppler",
            note: "Moving things change pitch as they pass.",
            switches: "",
            get: |w| w.resource::<Acoustics>().doppler(),
            set: |w, on| w.resource::<Acoustics>().set_doppler(on),
            slider: None,
        },
    );
    add_setting(
        app,
        Setting {
            key: "ballistic-acoustics",
            group,
            label: "Bullet cracks",
            note: "Fast bullets crack as they pass, before the shot is heard. Slower ones keep the game's own pass-by sound, which real bullets do not make.",
            switches: "",
            get: |w| w.resource::<Acoustics>().ballistics(),
            set: |w, on| w.resource::<Acoustics>().set_ballistics(on),
            slider: None,
        },
    );
    add_choice_list(
        app,
        Setting { key: "acoustics-max-sources", group, label: "Placed sounds", note: "The most sounds placed with the HRTF at once. The rest play plainly.", switches: "", get: |_| false, set: |_, _| {}, slider: None },
        ChoiceList { names: |_| MAX_SOURCES.iter().map(|n| n.to_string()).collect(), chosen: sources, pick: take_sources, save: sources, load: take_sources, ask_keep: false },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sfx::PcmSound;

    fn through(spec: &VoiceSpec, sound: PcmSound) -> Vec<f32> {
        match Stage::default().stage(spec, sound) {
            Voice::Staged(s) => s.decoder().collect(),
            Voice::Untouched(_) => panic!("{spec:?} is untouched"),
        }
    }

    #[test]
    fn only_a_voice_nothing_is_done_to_is_untouched() {
        let room = RoomSend::full(crate::reverb::preset(Some("Small Room")).unwrap());
        assert!(VoiceSpec::flat().untouched());
        assert!(!VoiceSpec::point(Pan::new([1.0, 1.0])).untouched(), "a place");
        assert!(!VoiceSpec { reverb: Some(room), ..VoiceSpec::flat() }.untouched(), "a flat effect in a room");
        assert!(!VoiceSpec { downmix: true, ..VoiceSpec::flat() }.untouched(), "a flat, dry cry is still mixed to one channel");
        assert!(!VoiceSpec { filter: VoiceFilters::Intercom, ..VoiceSpec::flat() }.untouched(), "a filtered conversation line");
        assert!(!VoiceSpec { air: Some((Air::at(700.0), 1.0)), ..VoiceSpec::flat() }.untouched());
        // The frames' handling alone changes no sample of a whole file's.
        assert!(VoiceSpec { whole_frames: true, ..VoiceSpec::flat() }.untouched());
        assert_eq!(VoiceFilters::of(true, true), VoiceFilters::Voice, "the voice filter wins");
        assert_eq!(VoiceFilters::of(false, true), VoiceFilters::Intercom);
        assert_eq!(VoiceFilters::of(false, false), VoiceFilters::None);
    }

    #[test]
    fn the_stage_counts_what_it_opens_and_what_it_leaves() {
        let stage = Stage::default();
        assert_eq!(stage.kind(), StageKind::Vanilla);
        assert!(stage.open(&VoiceSpec::flat()).is_none());
        assert!(stage.open(&VoiceSpec::point(Pan::new([1.0, 0.5]))).is_some());
        assert!(stage.open(&VoiceSpec { downmix: true, ..VoiceSpec::flat() }).is_some());
        assert_eq!(stage.line(), "audio stage: vanilla; 2 voices through it, 1 left untouched, 0 refused");
    }

    /// A stage that takes no voice.
    struct Refusing;

    impl SpatialStage for Refusing {
        fn kind(&self) -> StageKind {
            StageKind::Advanced
        }

        fn open(&self, _: &VoiceSpec) -> Option<Chain> {
            None
        }
    }

    #[test]
    fn a_refused_voice_plays_as_its_own_asset() {
        let stage = Stage::new(Refusing);
        let sound = PcmSound::from_samples(vec![0.5, -0.5], 1, 22050);
        assert!(matches!(stage.stage(&VoiceSpec::point(Pan::new([1.0, 0.5])), sound.clone()), Voice::Untouched(_)), "not silent: plain");
        assert!(matches!(stage.stage(&VoiceSpec::flat(), sound), Voice::Untouched(_)));
        assert_eq!(stage.line(), "audio stage: advanced; 0 voices through it, 1 left untouched, 1 refused");
    }

    #[test]
    fn a_run_whose_advanced_stage_does_not_start_plays_the_vanilla_one() {
        assert_eq!(Stage::chosen(None).kind(), StageKind::Vanilla);
        assert_eq!(Stage::chosen(Some(Ok(AdvancedStage::plain()))).kind(), StageKind::Advanced);
        assert_eq!(Stage::chosen(Some(Err("no library".into()))).kind(), StageKind::Vanilla);
    }

    #[test]
    fn the_renderer_rows_note_fits_and_says_when_it_applies() {
        assert!(RENDERER_NOTE.chars().count() <= 200, "{} characters", RENDERER_NOTE.chars().count());
        assert!(crate::settings::note_says_next_start(RENDERER_NOTE));
    }

    #[test]
    fn the_test_aid_wins_over_the_saved_row_when_it_names_a_renderer() {
        assert_eq!(decide(None, StageKind::Vanilla), StageKind::Vanilla);
        assert_eq!(decide(None, StageKind::Advanced), StageKind::Advanced);
        assert_eq!(decide(Some("advanced"), StageKind::Vanilla), StageKind::Advanced);
        assert_eq!(decide(Some("Vanilla"), StageKind::Advanced), StageKind::Vanilla);
        assert_eq!(decide(Some("1"), StageKind::Advanced), StageKind::Advanced, "not a renderer's name: the row's");
    }

    /// A settings page with the row, the INI at `path` and the stage chosen at the start.
    fn started(path: &std::path::Path) -> App {
        let mut app = App::new();
        app.init_resource::<Stage>();
        app.insert_resource(crate::settings::SettingsFile(Some(path.to_path_buf())));
        register_settings(&mut app, "Sound");
        app.add_systems(PostStartup, crate::settings::apply_stored);
        app.update();
        app
    }

    #[test]
    fn the_saved_row_chooses_the_runs_stage_and_a_pick_waits_for_the_next_start() {
        let dir = std::env::temp_dir().join(format!("nvf-audio-renderer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("NVForever.ini");
        // No INI: the vanilla stage.
        let app = started(&path);
        assert_eq!(app.world().resource::<Stage>().kind(), StageKind::Vanilla);
        assert_eq!(app.world().resource::<RendererRow>().0, StageKind::Vanilla);
        // The saved row asks for the advanced one.
        std::fs::write(&path, "[Settings]\naudio-renderer=Advanced\n").unwrap();
        let mut app = started(&path);
        assert_eq!(app.world().resource::<Stage>().kind(), StageKind::Advanced);
        // A pick in the page is the next start's: this run's stage stays.
        let settings = app.world().resource::<crate::settings::Settings>();
        let row = settings.list().iter().position(|s| s.key == RENDERER_KEY).unwrap();
        assert!(settings.applies_at_start(RENDERER_KEY));
        let list = settings.choices(row).unwrap();
        assert_eq!((list.names)(app.world()), ["Vanilla", "Advanced"]);
        assert!((list.pick)(app.world_mut(), "Vanilla"));
        assert!(!(list.pick)(app.world_mut(), "Surround"));
        app.update();
        assert_eq!((list.save)(app.world()), "Vanilla");
        assert_eq!(app.world().resource::<Stage>().kind(), StageKind::Advanced);
        // A value that is no renderer leaves the default.
        std::fs::write(&path, "[Settings]\naudio-renderer=Surround\n").unwrap();
        assert_eq!(started(&path).world().resource::<Stage>().kind(), StageKind::Vanilla);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_advanced_voice_carries_its_speed_and_a_vanilla_one_does_not() {
        let sound = PcmSound::from_samples(vec![0.5; 8], 1, 22050);
        let spec = VoiceSpec::point(Pan::new([1.0, 1.0]));
        let Voice::Staged(vanilla) = Stage::default().stage(&spec, sound.clone()) else { panic!("placed") };
        assert!(vanilla.stage_speed().is_none());
        let Voice::Staged(advanced) = Stage::new(AdvancedStage::plain()).stage(&spec, sound) else { panic!("placed") };
        let speed = advanced.stage_speed().expect("its stage plays it at its speed");
        assert_eq!(speed.get(), 1.0);
        // At the output's rate whatever the file's, in stereo.
        let d = advanced.decoder();
        assert_eq!((d.sample_rate().get(), d.channels().get()), (crate::audio_out::RATE, 2));
        // 8 frames of 22.05 kHz are about 17 of 48 kHz; at half speed, twice that.
        assert_eq!(d.count() / 2, 18);
        speed.set(0.5);
        assert_eq!(advanced.decoder().count() / 2, 35);
    }

    fn varispeed(samples: Vec<f32>, channels: u16, speed: f32, whole_frames: bool) -> Vec<f32> {
        let rate = crate::audio_out::RATE;
        Varispeed::new(PcmSound::from_samples(samples, channels, rate).decoder(), StageSpeed::new(speed), None, whole_frames).collect()
    }

    #[test]
    fn varispeed_plays_between_the_input_frames() {
        let ramp = vec![0.0, 1.0, 2.0, 3.0];
        // At the output's rate and speed 1: the input, to the bit (a zero keeps its sign).
        assert_eq!(varispeed(ramp.clone(), 1, 1.0, false), ramp);
        assert_eq!(varispeed(vec![-0.0, 0.25], 1, 1.0, false)[0].to_bits(), (-0.0f32).to_bits());
        // Half speed: each frame and the middle to the next; after the last, to silence.
        assert_eq!(varispeed(ramp.clone(), 1, 0.5, false), vec![0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 1.5]);
        // Twice as fast: every other frame.
        assert_eq!(varispeed(ramp.clone(), 1, 2.0, false), vec![0.0, 2.0]);
        // Stereo keeps its channels; a last frame cut short is played with silence for
        // what is missing, or dropped.
        assert_eq!(varispeed(vec![0.1, 0.2, 0.3], 2, 1.0, false), vec![0.1, 0.2, 0.3, 0.0]);
        assert_eq!(varispeed(vec![0.1, 0.2, 0.3], 2, 1.0, true), vec![0.1, 0.2]);
        // Nothing in: nothing out. A speed that is not a number plays at 1.
        assert!(varispeed(vec![], 1, 1.0, false).is_empty());
        assert_eq!(varispeed(ramp.clone(), 1, f32::NAN, false), ramp);
    }

    #[test]
    fn varispeed_follows_a_change_of_speed_from_where_it_is() {
        let speed = StageSpeed::new(1.0);
        let mut v = Varispeed::new(PcmSound::from_samples((0..8).map(|i| i as f32).collect(), 1, crate::audio_out::RATE).decoder(), speed.clone(), None, false);
        assert_eq!([v.next(), v.next()], [Some(0.0), Some(1.0)]);
        speed.set(0.5);
        assert_eq!([v.next(), v.next(), v.next()], [Some(2.0), Some(2.5), Some(3.0)]);
        speed.set(2.0);
        // The last: half way from the last frame (7) to the silence after it.
        assert_eq!([v.next(), v.next(), v.next()], [Some(3.5), Some(5.5), Some(3.5)]);
        assert_eq!(v.next(), None);
    }

    #[test]
    fn a_placed_voice_is_mixed_to_one_channel_and_panned() {
        let spec = VoiceSpec::point(Pan::new([1.0, 0.5]));
        assert_eq!(through(&spec, PcmSound::from_samples(vec![0.8, -0.4], 1, 22050)), vec![0.8, 0.4, -0.4, -0.2]);
        // Stereo in: the two channels mixed, then placed. A frame cut short at the end is
        // played by its share, or dropped where the spec says whole frames.
        let stereo = PcmSound::from_samples(vec![0.2, 0.6, 1.0, 1.0, 0.5], 2, 22050);
        assert_eq!(through(&spec, stereo.clone()), vec![0.4, 0.2, 1.0, 0.5, 0.25, 0.125]);
        assert_eq!(through(&VoiceSpec { whole_frames: true, ..spec }, stereo), vec![0.4, 0.2, 1.0, 0.5]);
    }

    #[test]
    fn a_placed_voices_gains_ease_to_their_targets() {
        const RATE: u32 = 48_000;
        let step = 1.0 / (RATE as f32 * PAN_EASE.as_secs_f32());
        // A constant 1, so each frame plays its gains as they are.
        let pan = Pan::new([1.0, 0.3]);
        let Voice::Staged(s) = Stage::default().stage(&VoiceSpec::point(pan.clone()), PcmSound::from_samples(vec![1.0; RATE as usize], 1, RATE)) else { panic!("placed") };
        let mut d = s.decoder();
        let mut frame = || (d.next().unwrap(), d.next().unwrap());
        // The first frames at the targets as they are, not eased in from anywhere.
        for _ in 0..3 {
            assert_eq!(frame(), (1.0, 0.3));
        }
        // The listener turns: the sound swaps sides. Each gain moves by a step at most a
        // frame, steadily, both of a frame from one pair (the two moves mirror each
        // other, so a right sample of another frame than its left would show).
        pan.set([0.3, 1.0]);
        let mut last = (1.0f32, 0.3f32);
        let mut frames = 0;
        while last != (0.3, 1.0) {
            let (l, r) = frame();
            frames += 1;
            assert!(l <= last.0 && last.0 - l <= step * 1.001, "frame {frames}: left {} -> {l}", last.0);
            assert!(r >= last.1 && r - last.1 <= step * 1.001, "frame {frames}: right {} -> {r}", last.1);
            assert!((l + r - 1.3).abs() < 1e-4, "frame {frames}: {l} {r}, not one pair");
            last = (l, r);
            assert!(frames < RATE as usize / 10, "never settles");
        }
        // 0.7 of a unit takes 0.7 of PAN_EASE, give or take a frame; then it stays.
        let expected = 0.7 / step;
        assert!((frames as f32 - expected).abs() <= 2.0, "{frames} frames, about {expected} expected");
        for _ in 0..100 {
            assert_eq!(frame(), (0.3, 1.0), "settled at the targets");
        }
        // A target that is not a number holds the gain where it is.
        pan.set([f32::NAN, 1.0]);
        assert_eq!(frame(), (0.3, 1.0));
    }

    #[test]
    fn a_flat_voice_keeps_its_ears_unless_it_is_mixed_down() {
        let room = RoomSend::full(crate::reverb::preset(Some("Small Room")).unwrap());
        let stereo = PcmSound::from_samples(vec![0.2, 0.6, 1.0, -1.0], 2, 22050);
        // In a room: the dry sound first, each ear its own channel; a mono file on both.
        let wet = VoiceSpec { reverb: Some(room), ..VoiceSpec::flat() };
        assert_eq!(&through(&wet, stereo.clone())[..4], &[0.2, 0.6, 1.0, -1.0]);
        assert_eq!(&through(&wet, PcmSound::from_samples(vec![0.5, 0.25], 1, 22050))[..4], &[0.5, 0.5, 0.25, 0.25]);
        // Mixed down: one channel on both ears, no pan.
        let cry = VoiceSpec { downmix: true, ..VoiceSpec::flat() };
        assert_eq!(through(&cry, stereo.clone()), vec![0.4, 0.4, 0.0, 0.0]);
        // A filter runs on one channel, so it mixes down too.
        let filtered = through(&VoiceSpec { filter: VoiceFilters::Voice, ..VoiceSpec::flat() }, stereo);
        assert_eq!(filtered.len(), 4);
        assert!(filtered.chunks(2).all(|f| f[0] == f[1]), "{filtered:?}");
    }

    #[test]
    fn the_air_holds_a_voice_back_and_its_room_rings_after_it() {
        // The delay is silence first, longer in file frames when the file plays faster.
        let late = VoiceSpec { air: Some((Air { delay: 0.01, cutoff: 20_000.0 }, 2.0)), ..VoiceSpec::point(Pan::new([1.0, 1.0])) };
        let out = through(&late, PcmSound::from_samples(vec![1.0; 4], 1, 1000));
        assert_eq!(out.len(), (20 + 4) * 2);
        assert!(out[..40].iter().all(|&s| s == 0.0) && out[40] > 0.0, "{:?}", &out[36..]);
        // A room: stereo, with the tail after the file, counted in the length it gives.
        let preset = crate::reverb::preset(Some("Small Room")).unwrap();
        let tail = Reverb::tail_seconds(preset);
        let wet = VoiceSpec { reverb: Some(RoomSend::full(preset)), ..VoiceSpec::flat() };
        let Voice::Staged(s) = Stage::default().stage(&wet, PcmSound::from_samples(vec![0.5; 100], 1, 22050)) else { panic!("in a room") };
        let d = s.decoder();
        assert_eq!(d.channels().get(), 2);
        assert!((d.total_duration().unwrap().as_secs_f64() - (100.0 / 22050.0 + tail as f64)).abs() < 1e-3);
        let out: Vec<f32> = d.collect();
        assert_eq!(out.len(), 2 * (100 + (tail * 22050.0) as usize));
        assert!(out[200..].iter().any(|s| s.abs() > 1e-4), "something rings on after the file's end");
    }

    fn plainly(cues: Cues) -> Rendering {
        Rendering { acoustics: Acoustics::with_cues(cues), hrtf: None, bus: None }
    }

    fn advanced(spec: &VoiceSpec, how: &Rendering, sound: PcmSound) -> Vec<f32> {
        AdvancedVoice::new(sound.decoder(), spec, StageSpeed::new(1.0), how).collect()
    }

    /// A low and a high tone together, one channel at the output's rate.
    fn tones(frames: usize) -> PcmSound {
        let rate = crate::audio_out::RATE;
        let wave = |i: usize, hz: f32| (i as f32 * std::f32::consts::TAU * hz / rate as f32).sin();
        PcmSound::from_samples((0..frames).map(|i| 0.3 * wave(i, 150.0) + 0.3 * wave(i, 7000.0)).collect(), 1, rate)
    }

    fn energy(s: &[f32]) -> f32 {
        s.iter().map(|v| v * v).sum()
    }

    /// With a shared room an effect plays dry and ends with its sound; what it would
    /// have put into a reverb of its own goes to the room, at its send, its sink's level
    /// and its category's volume. A spoken line keeps its own reverb.
    #[test]
    fn an_effect_sends_into_the_shared_room_and_ends_with_its_sound() {
        use crate::audio_out::{SoundCategory, SoundVolumes};
        let preset = crate::reverb::preset(Some("Small Room")).unwrap();
        let volumes = SoundVolumes::default();
        let (bus, mut back) = RoomBus::new(volumes.clone());
        bus.set_room(Some(preset));
        let how = Rendering { bus: Some(bus), ..plainly(Cues::DEFAULT) };
        let pan = Pan::new([1.0, 0.5]);
        let room = RoomSend { send: 0.5, ..RoomSend::full(preset) };
        let effect = VoiceSpec { reverb: Some(room), category: Some(SoundCategory::Effects), ..VoiceSpec::point(pan.clone()) };
        let dry = advanced(&VoiceSpec::point(pan.clone()), &how, tones(4800));
        // Pulled a frame at a time beside the room, as the mixer pulls both.
        let speed = StageSpeed::new(1.0);
        speed.set_level(0.5);
        let voice = AdvancedVoice::new(tones(4800).decoder(), &effect, speed, &how);
        let (mut heard, mut rung) = (Vec::new(), 0.0);
        for s in voice {
            heard.push(s);
            rung += back.next().unwrap().powi(2);
        }
        assert_eq!(heard, dry, "the sound itself is untouched, and nothing rings on in the voice");
        for _ in 0..96_000 {
            rung += back.next().unwrap().powi(2);
        }
        assert!(rung > 1e-6, "the room rang: {rung}");
        // The same sound at twice the level sends twice as much (four times the energy).
        let louder = StageSpeed::new(1.0);
        let mut voice = AdvancedVoice::new(tones(4800).decoder(), &effect, louder, &how);
        let mut twice = 0.0;
        while voice.next().is_some() {
            twice += back.next().unwrap().powi(2);
        }
        for _ in 0..96_000 {
            twice += back.next().unwrap().powi(2);
        }
        assert!((twice / rung - 4.0).abs() < 0.2, "{twice} against {rung}");
        // No category (another module's voice) or a line cut at its end: its own reverb.
        let own = advanced(&VoiceSpec { category: None, ..effect.clone() }, &how, tones(4800));
        assert!(own.len() > dry.len(), "a tail of its own");
        // A spoken line sends there too and rings out in the room; with no shared room
        // (or no category) its own reverb is cut at its end, as the original's is.
        let line = VoiceSpec { reverb: Some(RoomSend { cut_at_end: true, ..room }), category: Some(SoundCategory::Voice), ..effect };
        assert_eq!(advanced(&line, &how, tones(4800)), dry, "dry in the voice");
        let mut after = 0.0;
        for _ in 0..48_000 {
            after += back.next().unwrap().powi(2);
        }
        assert!(after > 1e-7, "and ringing on in the room after its end: {after}");
        let cut = advanced(&VoiceSpec { category: None, ..line }, &how, tones(4800));
        assert_eq!(cut.len(), dry.len(), "cut at its end");
        assert_ne!(cut, dry, "with a reverb of its own while it lasts");
    }

    #[test]
    fn the_cues_of_a_run_are_the_ones_named() {
        assert_eq!(Cues::named(None), Cues::DEFAULT);
        assert_eq!(Cues::named(Some("none")), Cues { behind: false, room: false, distance: false });
        assert_eq!(Cues::named(Some("Behind, distance")), Cues { behind: true, room: false, distance: true });
        assert_eq!(Cues::named(Some("room")), Cues { behind: false, room: true, distance: false });
    }

    #[test]
    fn nothing_in_the_way_leaves_a_sample_to_the_bit_and_a_wall_comes_without_a_step() {
        let mut b = BlockEase::new(48_000);
        for i in 0..200 {
            let m = (i as f32 * 0.3).sin();
            assert_eq!(b.run((1.0, f32::INFINITY), m).to_bits(), m.to_bits());
        }
        let mut last = 1.0;
        for _ in 0..9600 {
            let v = b.run((0.35, 1200.0), 1.0);
            assert!((v - last).abs() < 0.01, "a step of {}", v - last);
            last = v;
        }
        assert!((last - 0.35).abs() < 1e-3, "{last}");
        assert!(!b.clear());
        // The voice is no longer new: the way back is a fade of BLOCK_EASE, not a cut.
        let frames = (48_000.0 * BLOCK_EASE.as_secs_f32()) as usize;
        for _ in 0..frames / 4 {
            b.run((1.0, f32::INFINITY), 1.0);
        }
        assert!(b.gain > 0.45 && b.gain < 0.6, "a quarter of the way after a quarter of the time: {}", b.gain);
        for _ in 0..frames {
            b.run((1.0, f32::INFINITY), 1.0);
        }
        assert!(b.clear(), "and back to untouched");
        // A voice that starts behind a wall is there within its first hundredths of a second.
        let mut new = BlockEase::new(48_000);
        for _ in 0..480 {
            new.run((0.35, 1200.0), 1.0);
        }
        assert!((new.gain - 0.35).abs() < 1e-3, "{}", new.gain);
        assert_eq!(b.run((1.0, f32::INFINITY), 0.123).to_bits(), 0.123f32.to_bits());
        // Following the page's row: its time now, and a change of it while playing.
        let rows = Acoustics::default();
        rows.set_block_ease_ms(100);
        let mut live = BlockEase::following(48_000, &rows);
        for _ in 0..4800 {
            live.run((1.0, f32::INFINITY), 1.0);
        }
        for _ in 0..2400 {
            live.run((0.0, f32::INFINITY), 1.0);
        }
        assert!((live.gain - 0.5).abs() < 0.01, "half way in half of 100 ms: {}", live.gain);
        rows.set_block_ease_ms(20);
        for _ in 0..480 + EASE_LOOK as usize {
            live.run((0.0, f32::INFINITY), 1.0);
        }
        assert!(live.gain < 0.01, "the rest within the new 20 ms: {}", live.gain);
        rows.set_block_ease_ms(5);
        assert_eq!(rows.block_ease_ms(), BLOCK_EASE_RANGE.0, "held to the row's range");
        // A broken target is no wall.
        assert_eq!(BlockEase::new(48_000).run((f32::NAN, f32::INFINITY), 0.5), 0.5);
    }

    #[test]
    fn a_sound_behind_a_wall_is_quieter_and_duller() {
        let how = plainly(Cues::DEFAULT);
        let (clear, blocked) = (Pan::new([1.0, 1.0]), Pan::new([1.0, 1.0]));
        blocked.set_blocked(0.35, 1200.0);
        let open = advanced(&VoiceSpec::point(clear), &how, tones(24_000));
        let behind = advanced(&VoiceSpec::point(blocked.clone()), &how, tones(24_000));
        assert_eq!(open.len(), behind.len());
        // Past the ease: under a third of the energy (the level alone is 0.35 squared,
        // and the high tone is nearly gone).
        let (o, b) = (energy(&open[24_000..]), energy(&behind[24_000..]));
        assert!(b < o * 0.1 && b > o * 0.02, "open {o} behind {b}");
        // With the cue off the same sound is untouched.
        let off = advanced(&VoiceSpec::point(blocked), &plainly(Cues { behind: false, ..Cues::DEFAULT }), tones(24_000));
        assert_eq!(off, open);
    }

    #[test]
    fn a_blocked_sound_still_sounds_in_its_room() {
        let preset = crate::reverb::preset(Some("Small Room")).unwrap();
        let spec = |pan: &Pan| VoiceSpec { reverb: Some(RoomSend::full(preset)), ..VoiceSpec::point(pan.clone()) };
        let (clear, blocked) = (Pan::new([1.0, 0.8]), Pan::new([1.0, 0.8]));
        blocked.set_blocked(0.35, 1200.0);
        let n = 12_000;
        let open = advanced(&spec(&clear), &plainly(Cues::DEFAULT), tones(n));
        let roomed = advanced(&spec(&blocked), &plainly(Cues::DEFAULT), tones(n));
        let walled = advanced(&spec(&blocked), &plainly(Cues { room: false, ..Cues::DEFAULT }), tones(n));
        assert_eq!(open.len(), roomed.len());
        assert_eq!(open.len(), walled.len());
        // After the sound's end only the room rings: as loud as with nothing in the way
        // when the room hears the sound before the wall, far quieter when it does not.
        let tail = |s: &[f32]| energy(&s[2 * n + 2000..]);
        assert!((tail(&roomed) / tail(&open) - 1.0).abs() < 0.15, "open {} roomed {}", tail(&open), tail(&roomed));
        assert!(tail(&walled) < tail(&open) * 0.3, "open {} walled {}", tail(&open), tail(&walled));
        // While it sounds, the blocked one is the quieter either way.
        assert!(energy(&roomed[n..2 * n]) < energy(&open[n..2 * n]));
    }

    #[test]
    fn a_far_sound_has_more_of_its_room_only_with_the_cue() {
        let preset = crate::reverb::preset(Some("Small Room")).unwrap();
        let far = Pan::new([1.0, 1.0]);
        far.set_place(Some(([0.0, 0.0, -1.0], 40.0 * 70.0)));
        let room = VoiceSpec { reverb: Some(RoomSend::full(preset)), ..VoiceSpec::point(far.clone()) };
        let n = 6000;
        let tail = |s: &[f32]| energy(&s[2 * n + 2000..]);
        let plain = advanced(&room, &plainly(Cues::DEFAULT), tones(n));
        let cued = advanced(&room, &plainly(Cues { distance: true, ..Cues::DEFAULT }), tones(n));
        assert!((tail(&cued) / tail(&plain) - 4.0).abs() < 0.4, "twice the send at 40 m: {} to {}", tail(&plain), tail(&cued));
        // A spoken line (its reverb cut at its end) and a sound with no room are left alone.
        let line = VoiceSpec { reverb: Some(RoomSend { cut_at_end: true, ..RoomSend::full(preset) }), ..VoiceSpec::point(far.clone()) };
        assert_eq!(advanced(&line, &plainly(Cues { distance: true, ..Cues::DEFAULT }), tones(n)), advanced(&line, &plainly(Cues::DEFAULT), tones(n)));
        let dry = VoiceSpec::point(far);
        assert_eq!(advanced(&dry, &plainly(Cues { distance: true, ..Cues::DEFAULT }), tones(n)), advanced(&dry, &plainly(Cues::DEFAULT), tones(n)));
    }

    #[test]
    fn a_bend_plays_a_placed_voice_faster_only_with_doppler_on() {
        let pan = Pan::new([1.0, 1.0]);
        pan.set_bend(2.0);
        let how = plainly(Cues::DEFAULT);
        let bent = advanced(&VoiceSpec::point(pan.clone()), &how, tones(4800));
        assert!((bent.len() as i64 / 2 - 2400).abs() <= 2, "{}", bent.len() / 2);
        how.acoustics.set_doppler(false);
        assert_eq!(advanced(&VoiceSpec::point(pan.clone()), &how, tones(4800)).len(), 2 * 4800);
        // A flat voice has no place to close on.
        how.acoustics.set_doppler(true);
        assert_eq!(advanced(&VoiceSpec { downmix: true, ..VoiceSpec::flat() }, &how, tones(4800)).len(), 2 * 4800);
    }

    #[test]
    fn the_hrtf_has_as_many_places_as_the_row_says() {
        let a = Acoustics::default();
        a.set_max_sources(16);
        let mut held: Vec<Slot> = (0..16).map(|_| a.take_slot().expect("a place")).collect();
        assert!(a.take_slot().is_none());
        held.pop();
        assert!(a.take_slot().is_some(), "a voice that ended gave its place back");
        assert_eq!((a.0.placed.load(Ordering::Relaxed), a.0.over.load(Ordering::Relaxed)), (17, 1));
    }

    /// With the library named in `NVF_PHONON` (a developer's machine): a placed voice
    /// goes through the HRTF in whole blocks with the effect's tail after it, is heard
    /// on its side, and plays plainly over the limit, with Speakers and without one
    /// direction. Without the library the test has nothing to check.
    #[test]
    fn with_the_library_a_placed_voice_goes_through_the_hrtf() {
        let Some(dll) = std::env::var_os(crate::acoustics::LIBRARY_ENV).map(std::path::PathBuf::from).filter(|p| p.is_file()) else { return };
        let hrtf = Hrtf::load(&dll, crate::audio_out::RATE, HRTF_BLOCK).unwrap();
        let how = Rendering { acoustics: Acoustics::default(), hrtf: Some(hrtf), bus: None };
        let pan = Pan::new([0.3, 1.0]);
        pan.set_place(Some(([1.0, 0.0, 0.0], 500.0)));
        let spec = VoiceSpec::point(pan.clone());
        let out = advanced(&spec, &how, tones(1000));
        assert!(out.iter().all(|s| s.is_finite()));
        // Whole blocks: the sound's four, then the effect's tail (known once it has run).
        let frames = out.len() / 2;
        assert!(frames.is_multiple_of(HRTF_BLOCK) && frames > 1024 && frames <= 1024 + 4096, "{frames}");
        let (left, right): (Vec<f32>, Vec<f32>) = out.chunks(2).map(|f| (f[0], f[1])).unzip();
        assert!(energy(&right) > energy(&left) * 1.5, "left {} right {}", energy(&left), energy(&right));
        // About as loud as the same sound panned: within 6 dB at the near ear.
        let panned = advanced(&spec, &plainly(Cues::DEFAULT), tones(1000));
        let near: Vec<f32> = panned.chunks(2).map(|f| f[1]).collect();
        let ratio = energy(&right) / energy(&near);
        assert!((0.25..4.0).contains(&ratio), "near ear through the HRTF to panned: {ratio}");
        assert_eq!(how.acoustics.0.live.load(Ordering::Relaxed), 0, "its place was given back");
        // Speakers, or no place left: the panned voice, frame for frame.
        how.acoustics.set_headphones(false);
        assert_eq!(advanced(&spec, &how, tones(1000)), panned);
        how.acoustics.set_headphones(true);
        how.acoustics.set_max_sources(0);
        assert_eq!(advanced(&spec, &how, tones(1000)), panned);
        // No one direction (two listeners): its blocks are panned by the gains.
        how.acoustics.set_max_sources(32);
        let two = Pan::new([0.3, 1.0]);
        let out = advanced(&VoiceSpec::point(two), &how, tones(1000));
        assert!((out[2 * 500] / out[2 * 500 + 1] - 0.3).abs() < 1e-4);
    }
}
