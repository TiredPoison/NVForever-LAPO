//! The weather's sounds, precipitation and lightning (WTHR SNAM, MODL and DATA;
//! docs/spec-notes/world.md §6 "Weather sound, precipitation and lightning").
//!
//! - **Outdoors only**: indoors (the cell's own lighting) nothing here plays or shows.
//! - **Sounds**: a weather's Default and Wind sounds loop at the listener while it is
//!   the weather shown (from the start of the change to it); its Precipitation sounds
//!   loop while its precipitation falls. Through `nvf_play::sfx::LoopSound`, so they take
//!   the effects volume as every SOUN does.
//! - **Precipitation**: the weather's model, drawn at the camera's place and moved with
//!   it every frame, emitting its particle systems there; it falls once the change to the
//!   weather has passed its "precipitation begin fade in" byte (of 255) and, on a change
//!   away, until the change passes its "end fade out" byte [hypothesis from the names].
//! - **Lightning** in a weather with a lightning frequency that is Rainy or has a
//!   Thunder sound (`fnv_world::sky::Weather::lightning`), between its lightning fade
//!   bytes as above: flashes at random intervals set by the frequency, each lighting the
//!   scene and the sky in the lightning colour for a moment
//!   ([`crate::sky::SkyState::set_flash`]), and one of the weather's Thunder sounds
//!   follows after a delay. How often is the weather's own; with Advanced weather every wait
//!   drawn is stretched by 1 / [`THUNDER_RATE`] (the same draws in the same order, so the same
//!   flashes and thunders, further apart), without it the timing is as it always was, bit for
//!   bit. The flash lights the distant rain and the drops close by
//!   (rain_haze.rs, rain_streaks.rs), and with Advanced weather the clouds from inside, about
//!   a place chosen without the lightning's random numbers (cloud_flash.rs).
//! - Test aid `NVF_PLAY_TEST_WEATHER_FX=precip=<model>;sound=<SOUN EDID>`: the weather
//!   shown has that precipitation model and Precipitation sound as well (no weather in the
//!   masters has either).
//!
//! The constants are guesses [hypothesis], listed in docs/owner-review.md.

use crate::fly::FlyCam;
use crate::sky::SkyState;
use crate::world::{bevy_to_game, WorldRoot};
use bevy::prelude::*;
use fnv_combat::rng::SplitMix;
use fnv_sim::FormId;
use fnv_world::sky::{srgb_to_linear, Weather, WeatherSound, WeatherSoundKind};
use nvf_assets::model::ModelCtx;
use nvf_play::sfx::{LoopSound, PlaySound, ScaledSound, Sfx};

/// The mean wait between flashes at lightning frequency 255 and at 1, real seconds
/// [hypothesis: the byte's scale is not documented; higher is read as more often].
pub const LIGHTNING_MEAN_MIN: f32 = 4.0;
pub const LIGHTNING_MEAN_MAX: f32 = 40.0;
/// How long a flash lights the scene, seconds [hypothesis, a look].
pub const FLASH_SECONDS: f32 = 0.35;
/// A flash's light at its peak, times the lightning colour (linear, added to the ambient
/// light and the sky's glow) [hypothesis, a look].
pub const FLASH_PEAK: f32 = 1.0;
/// Thunder follows a flash after this many seconds, drawn evenly [hypothesis: a strike
/// some hundreds of metres to over a kilometre away].
pub const THUNDER_DELAY: (f32, f32) = (1.0, 4.0);
/// How often lightning and its thunder come with Advanced weather, as a share of the rate the
/// weather's frequency gives: every wait between flashes is divided by it, so a storm flashes
/// and thunders 60 % as often [design: the fork owner's decision of 2026-12-18, after play
/// tests in which the busiest storm's thunder sounded nearly constantly (a flash every 5 to
/// 7 s, `[observed]` in the logs); it applies to every weather alike, so their order stays].
/// A flash and its thunder stay one event: the delay after the flash is not stretched.
/// Without Advanced weather nothing is scaled.
pub const THUNDER_RATE: f32 = 0.6;

/// The wait to the next flash as the lightning uses it: `wait` as drawn without Advanced
/// weather (the very same bits), `wait / THUNDER_RATE` with it.
pub fn paced_wait(wait: f32, advanced: bool) -> f32 {
    if advanced {
        wait / THUNDER_RATE
    } else {
        wait
    }
}

/// Where a weather stands in a change.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Role {
    /// Shown, no change in progress.
    Steady,
    /// Being changed to; the change's progress (0..1).
    Incoming(f32),
    /// Being changed away from; the change's progress (0..1).
    Outgoing(f32),
}

/// Whether an effect with fade bytes `(begin fade in, end fade out)` is on for a
/// weather in `role` (see the module notes).
pub fn fade_share_on(fades: (u8, u8), role: Role) -> bool {
    match role {
        Role::Steady => true,
        Role::Incoming(p) => p >= fades.0 as f32 / 255.0,
        Role::Outgoing(p) => p < fades.1 as f32 / 255.0,
    }
}

/// Whether a weather's lightning is on in `role`: its own fade bytes ([`fade_share_on`]), and
/// under a stretched fade (`stretched`, the volumetric clouds drawn, #5492) an incoming weather's
/// never before its precipitation has begun, so no thunder rolls a minute ahead of the rain in dry
/// air [design, #5492]. Not stretched: its own bytes alone, as before.
pub fn lightning_on(w: &Weather, role: Role, stretched: bool) -> bool {
    let rain_first = match role {
        Role::Incoming(_) if stretched => fade_share_on(w.precipitation_fade, role),
        _ => true,
    };
    fade_share_on(w.lightning_fade, role) && rain_first
}

/// The wait to the next flash at lightning frequency `freq`, from a uniform draw `u`.
pub fn lightning_wait(freq: u8, u: f32) -> f32 {
    let mean = LIGHTNING_MEAN_MIN + (LIGHTNING_MEAN_MAX - LIGHTNING_MEAN_MIN) * (1.0 - freq as f32 / 255.0);
    mean * (0.5 + u.clamp(0.0, 1.0))
}

/// A flash's strength (0..1) `t` seconds after it began: a bright stroke falling off
/// over 0.12 s, then a weaker return stroke about 0.22 s in [hypothesis, a look].
pub fn flash_strength(t: f32) -> f32 {
    if !(0.0..FLASH_SECONDS).contains(&t) {
        return 0.0;
    }
    let first = (1.0 - t / 0.12).max(0.0);
    let second = 0.6 * (1.0 - (t - 0.22).abs() / 0.08).max(0.0);
    first.max(second)
}

/// The test aid's additions to the weather shown.
#[derive(Default)]
struct Aid {
    precip: Option<String>,
    sound: Option<String>,
    /// The aid's sound resolved (`Some(None)`: no SOUN of that name).
    sound_id: Option<Option<u32>>,
}

impl Aid {
    fn from_env() -> Aid {
        let Ok(v) = std::env::var("NVF_PLAY_TEST_WEATHER_FX") else { return Aid::default() };
        let mut aid = Aid::default();
        for part in v.split(';') {
            match part.split_once('=') {
                Some(("precip", m)) if !m.trim().is_empty() => aid.precip = Some(m.trim().to_string()),
                Some(("sound", s)) if !s.trim().is_empty() => aid.sound = Some(s.trim().to_string()),
                _ => warn!("test aid: NVF_PLAY_TEST_WEATHER_FX: {part:?} is not precip=<model> or sound=<SOUN>"),
            }
        }
        info!("test aid: weather fx: the weather shown gets precipitation {:?} and sound {:?}", aid.precip, aid.sound);
        aid
    }
}

#[derive(Resource)]
pub struct WeatherFx {
    /// Sounds looping now (SOUN FormIDs).
    loops: Vec<u32>,
    /// The precipitation model drawn and its holder.
    precip: Option<(String, Entity)>,
    /// Seconds to the next flash, while lightning is on.
    next_flash: Option<f32>,
    /// The flash going on: seconds since it began and its colour (linear).
    flash: Option<(f32, [f32; 3])>,
    /// Thunder to come: seconds left and the SOUN.
    thunder: Vec<(f32, u32)>,
    rng: SplitMix,
    aid: Aid,
    pub flashes: u32,
}

impl WeatherFx {
    /// Whether the weather's precipitation model is drawn now (outdoors, falling).
    pub fn precipitation_falls(&self) -> bool {
        self.precip.as_ref().is_some_and(|(_, e)| *e != Entity::PLACEHOLDER)
    }

    /// One frame of the weather's own lightning, `dt` seconds on, for `lightning` (the weather
    /// lightning comes from and its Thunder sounds; `None` while there is none): the wait counted
    /// down, and when it runs out a flash in the weather's colour, the next wait, then a thunder
    /// and its delay. With a script's flash these are the only draws of the lightning's rng, in
    /// this order; nothing else reads or draws it (cloud_flash.rs places its light from
    /// [`Self::flashes`] alone). `advanced` (Advanced weather) stretches each wait drawn by
    /// [`paced_wait`] and changes nothing else; a wait already counting down when it is switched
    /// keeps its length.
    fn step_lightning(&mut self, lightning: Option<(&Weather, &[u32])>, dt: f32, advanced: bool) -> LightningStep {
        let mut step = LightningStep::default();
        let Some((w, thunder)) = lightning else {
            step.over = self.next_flash.take().is_some();
            return step;
        };
        let left = match self.next_flash {
            Some(left) => left - dt,
            None => {
                let wait = paced_wait(lightning_wait(w.lightning_frequency, self.rng.next_f32()), advanced);
                step.first = Some(wait);
                wait
            }
        };
        if left <= 0.0 {
            self.flash = Some((0.0, w.lightning_color.map(srgb_to_linear)));
            self.flashes += 1;
            let next = paced_wait(lightning_wait(w.lightning_frequency, self.rng.next_f32()), advanced);
            step.next = Some(next);
            if !thunder.is_empty() {
                let pick = thunder[((self.rng.next_f32() * thunder.len() as f32) as usize).min(thunder.len() - 1)];
                let delay = THUNDER_DELAY.0 + (THUNDER_DELAY.1 - THUNDER_DELAY.0) * self.rng.next_f32();
                self.thunder.push((delay, pick));
            }
            self.next_flash = Some(next);
        } else {
            self.next_flash = Some(left);
        }
        step
    }
}

/// What a frame of [`WeatherFx::step_lightning`] did, for the log.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct LightningStep {
    /// The first wait was drawn (lightning began).
    first: Option<f32>,
    /// A flash began; the wait drawn to the next.
    next: Option<f32>,
    /// The lightning ended.
    over: bool,
}

/// The share of the wind's speed the weather's drops are carried at [design: with
/// `wind_field::GUST_SPEED` a usual weather's breeze slants the rain by some 20-30 degrees
/// at the fall speeds rain models give; the drops' own cap, `particles::MAX_SLANT`, keeps a
/// gale's rain from lying flat].
pub const DROP_AIR_SHARE: f32 = 0.8;

/// The air the weather's drops follow (game x, y; units a second): the wind's velocity
/// (`wind_field::WindState::velocity`, Bevy x, z) times [`DROP_AIR_SHARE`] and a gentle gust
/// factor, 0.7 to 1.3 from the gust at the camera (0-1), so calm, a rising wind and a storm
/// look apart.
pub fn drop_air(velocity: Vec2, gust: f32) -> Vec2 {
    let g = if gust.is_finite() { gust.clamp(0.0, 1.0) } else { 0.5 };
    let v = velocity * DROP_AIR_SHARE * (0.7 + 0.6 * g);
    if v.is_finite() { Vec2::new(v.x, -v.y) } else { Vec2::ZERO }
}

/// Give the weather's precipitation the air (docs/design/weather-wind.md §4, "Close by"):
/// only its own model's emitter, and only while the shared wind is on
/// (`NVF_WIND_FIELD=0`: no wind, as before). Code mod quads move themselves
/// (codemod_weather.rs) and every other emitter takes no wind.
fn precip_air(wind: Option<Res<crate::wind_field::WindState>>, cam: Query<&Transform, With<FlyCam>>, mut drops: Query<&mut crate::particles::ModelEmitter, With<PrecipHolder>>) {
    let air = match (wind.as_deref(), cam.single()) {
        (Some(w), Ok(c)) if crate::wind_field::enabled() => Some(drop_air(w.velocity(), w.gust(Vec2::new(c.translation.x, c.translation.z)))),
        _ => None,
    };
    for mut em in &mut drops {
        if em.weather.is_some_and(|w| w.air != air) {
            em.weather = Some(crate::particles::WeatherDrops { air });
        }
    }
}

/// The holder of the precipitation model.
#[derive(Component)]
pub(crate) struct PrecipHolder;

pub struct WeatherFxPlugin;

impl Plugin for WeatherFxPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(WeatherFx {
            loops: Vec::new(),
            precip: None,
            next_flash: None,
            flash: None,
            thunder: Vec::new(),
            rng: SplitMix(0x7e47_4e3d_9b1f_0c25),
            aid: Aid::from_env(),
            flashes: 0,
        })
        .add_systems(
            Update,
            weather_fx
                .after(crate::codemod_weather::sync_and_fold)
                .before(crate::sky::update_sky)
                .before(nvf_play::sfx::SfxSet)
                .run_if(nvf_play::photo_mode::view_live),
        )
        .add_systems(Update, precip_air.after(weather_fx).after(crate::wind_field::advance_wind).before(crate::particles::emit).run_if(nvf_play::photo_mode::view_live));
    }
}

/// A weather's precipitation model and sounds, with the test aid's for the one shown.
fn effective(w: &Weather, shown: bool, aid: &Aid) -> (Option<String>, Vec<WeatherSound>) {
    let mut sounds = w.sounds.clone();
    let mut model = w.precipitation_model.as_deref().map(fnv_actor::resolve::mesh_path);
    if shown {
        if let Some(Some(id)) = aid.sound_id {
            sounds.push(WeatherSound { sound: id, kind: WeatherSoundKind::Precipitation });
        }
        if model.is_none() {
            model = aid.precip.as_deref().map(fnv_actor::resolve::mesh_path);
        }
    }
    (model, sounds)
}

fn sound_name(sfx: Option<&Sfx>, id: u32) -> String {
    sfx.and_then(|s| s.forms.sounds.get(&FormId(id))).and_then(|s| s.edid.clone()).unwrap_or_else(|| format!("{id:08X}"))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn weather_fx(
    mut commands: Commands,
    mut fx: ResMut<WeatherFx>,
    mut sky: ResMut<SkyState>,
    sfx: Option<Res<Sfx>>,
    time: Res<Time>,
    cam: Query<&Transform, (With<FlyCam>, Without<PrecipHolder>)>,
    root: Query<Entity, With<WorldRoot>>,
    mut holders: Query<&mut Transform, With<PrecipHolder>>,
    mut models: ModelCtx,
    mut loops: MessageWriter<LoopSound>,
    mut plays: MessageWriter<PlaySound>,
    // The thunder under the Weather audio volume row (registered by sfx.rs and weather_audio.rs).
    mut quieter: MessageWriter<ScaledSound>,
    p3b: Option<Res<nvf_play::codemod_p3b::Phase3bBridge>>,
    location: Option<Res<nvf_play::Location>>,
) {
    let fx = &mut *fx;
    let sfx = sfx.as_deref();
    if let (Some(name), None, Some(s)) = (fx.aid.sound.clone(), fx.aid.sound_id, sfx) {
        let id = s.forms.sounds.iter().find(|(_, snd)| snd.edid.as_deref().is_some_and(|e| e.eq_ignore_ascii_case(&name))).map(|(id, _)| id.0);
        if id.is_none() {
            warn!("test aid: weather fx: no SOUN {name}");
        }
        fx.aid.sound_id = Some(id);
    }
    let dt = time.delta_secs();
    let sheltered = p3b
        .as_deref()
        .zip(location.as_deref().and_then(|l| l.interior))
        .is_some_and(|(b, id)| {
            b.environment_of(id).kind == nvf_play::codemod_p3b::EnvironmentKind::ShelteredExterior
        });
    let outdoors = sky.interior.is_none();
    let current = sky.weather.clone();
    let prev = sky.look.prev.clone();
    let mut shown: Vec<(&Weather, Role)> = vec![(&current, if prev.is_some() { Role::Incoming(sky.look.fade) } else { Role::Steady })];
    if let Some(p) = &prev {
        shown.push((p, Role::Outgoing(sky.look.fade)));
    }
    let name = |w: &Weather| w.edid.clone().unwrap_or_else(|| format!("{:08X}", w.form_id));

    // What should sound and fall now.
    let mut want_loops: Vec<(u32, WeatherSoundKind, String)> = Vec::new();
    let mut want_precip: Option<(String, String)> = None;
    let mut lightning: Option<(&Weather, Vec<u32>)> = None;
    if outdoors {
        for (i, &(w, role)) in shown.iter().enumerate() {
            let (model, sounds) = effective(w, i == 0, &fx.aid);
            let raining = !sheltered && fade_share_on(w.precipitation_fade, role);
            for s in &sounds {
                let on = match s.kind {
                    WeatherSoundKind::Default | WeatherSoundKind::Wind => !matches!(role, Role::Outgoing(_)),
                    WeatherSoundKind::Precipitation => raining,
                    WeatherSoundKind::Thunder => false,
                };
                if on && !want_loops.iter().any(|l| l.0 == s.sound) {
                    want_loops.push((s.sound, s.kind, name(w)));
                }
            }
            if let (Some(m), true, None) = (model, raining, &want_precip) {
                want_precip = Some((m, name(w)));
            }
            if lightning.is_none() && w.lightning() && lightning_on(w, role, sky.look_lengthened()) {
                lightning = Some((w, sounds.iter().filter(|s| s.kind == WeatherSoundKind::Thunder).map(|s| s.sound).collect()));
            }
        }
    }

    // Sounds.
    let stop: Vec<u32> = fx.loops.iter().copied().filter(|id| !want_loops.iter().any(|l| l.0 == *id)).collect();
    for id in stop {
        loops.write(LoopSound { sound: FormId(id), on: false });
        info!("weather fx: {} stops", sound_name(sfx, id));
        fx.loops.retain(|l| *l != id);
    }
    for (id, kind, w) in &want_loops {
        if !fx.loops.contains(id) {
            loops.write(LoopSound { sound: FormId(*id), on: true });
            info!("weather fx: {} ({kind:?}) loops for {w}", sound_name(sfx, *id));
            fx.loops.push(*id);
        }
    }

    // A Code Mods 0.2 weather layer specifying precipitation (including explicit `none`)
    // owns precipitation in place of the vanilla WTHR model; `None` (absent) keeps vanilla.
    if sky.codemod_override.as_deref().and_then(|o| o.precipitation).is_some() {
        want_precip = None;
    }

    // Precipitation: (re)placed when the model changes or its holder went with the world.
    if let Some((_, e)) = &fx.precip {
        if *e != Entity::PLACEHOLDER && holders.get(*e).is_err() {
            fx.precip = None;
        }
    }
    let have = fx.precip.as_ref().map(|p| p.0.clone());
    if have != want_precip.as_ref().map(|p| p.0.clone()) {
        if let Some((m, e)) = fx.precip.take() {
            commands.entity(e).try_despawn();
            info!("weather fx: precipitation {m} off (fade {:.3})", if sky.look.prev.is_some() { sky.look.fade } else { 1.0 });
        }
        if let (Some((m, w)), Ok(r)) = (&want_precip, root.single()) {
            match models.model(m) {
                Some(pm) => {
                    let holder = commands.spawn((Transform::IDENTITY, Visibility::Inherited, PrecipHolder, ChildOf(r))).id();
                    crate::shot_fx::spawn_attached(&mut commands, holder, &pm, Transform::IDENTITY, m);
                    if pm.particles {
                        commands.entity(holder).insert(crate::particles::ModelEmitter::precipitation(m.clone()));
                    }
                    info!("weather fx: precipitation {m} on for {w}{}", if pm.particles { "" } else { " (no particle systems)" });
                    fx.precip = Some((m.clone(), holder));
                }
                None => {
                    warn!("weather fx: precipitation model {m} of {w} not loaded");
                    // Do not try every frame: remember it as drawn, with no holder.
                    fx.precip = Some((m.clone(), Entity::PLACEHOLDER));
                }
            }
        }
    }
    if let (Some((_, e)), Ok(c)) = (&fx.precip, cam.single()) {
        if let Ok(mut t) = holders.get_mut(*e) {
            t.translation = bevy_to_game(c.translation);
        }
    }

    // A script's flash (TriggerLightningFX, `fnv_extender::nvse_jip12`): outdoors in the rain
    // only [documented: TriggerLightningFX], in the weather's lightning colour, white
    // without one [hypothesis], with the weather's thunder.
    if std::mem::take(&mut sky.lightning_request) && outdoors && sky.raining() {
        let colour = if current.lightning_color.iter().all(|&c| c == 0) { [255; 3] } else { current.lightning_color }.map(srgb_to_linear);
        fx.flash = Some((0.0, colour));
        fx.flashes += 1;
        info!("weather fx: lightning flash asked by a script in {} (colour {:?})", name(&current), current.lightning_color);
        if let Some(pick) = lightning.as_ref().and_then(|(_, thunder)| thunder.first().copied()) {
            let delay = THUNDER_DELAY.0 + (THUNDER_DELAY.1 - THUNDER_DELAY.0) * fx.rng.next_f32();
            fx.thunder.push((delay, pick));
        }
    }

    // Lightning and thunder.
    let advanced = crate::wind_field::advanced();
    let step = fx.step_lightning(lightning.as_ref().map(|(w, thunder)| (*w, thunder.as_slice())), dt, advanced);
    if let Some((w, _)) = &lightning {
        if let Some(wait) = step.first {
            let pace = if advanced { " (Advanced weather: every wait / THUNDER_RATE)" } else { "" };
            info!("weather fx: lightning in {} (frequency {}), first flash in {wait:.1} s{pace}", name(w), w.lightning_frequency);
        }
        if let Some(next) = step.next {
            info!("weather fx: lightning flash in {} (colour {:?}), next in {next:.1} s", name(w), w.lightning_color);
        }
    }
    if step.over {
        info!("weather fx: lightning over");
    }
    let mut due = Vec::new();
    fx.thunder.retain_mut(|(left, id)| {
        *left -= dt;
        let done = *left <= 0.0;
        if done {
            due.push((*id, -*left));
        }
        !done
    });
    // The Weather audio volume row (weather_options.rs): at full, and always with Advanced weather
    // off, the plain one-shot as ever; under it the same sound at the listener, its loudness
    // times the row's share.
    let share = crate::weather_audio::one_shot_gain(crate::weather_options::audio_volume());
    for (id, _) in due {
        match share {
            None => {
                plays.write(PlaySound { sound: FormId(id), at: None });
            }
            Some(gain) => {
                quieter.write(ScaledSound { sound: FormId(id), at: None, gain });
            }
        }
        info!("weather fx: thunder {} after the flash", sound_name(sfx, id));
    }
    let mut light = match &mut fx.flash {
        Some((t, colour)) if outdoors => {
            let s = flash_strength(*t) * FLASH_PEAK;
            *t += dt;
            colour.map(|c| c * s)
        }
        _ => [0.0; 3],
    };
    if fx.flash.is_some_and(|(t, _)| t >= FLASH_SECONDS) || !outdoors {
        fx.flash = None;
    }
    if outdoors {
        if let Some(ov) = sky.codemod_override.as_deref() {
            light[0] += ov.lightning_flash[0];
            light[1] += ov.lightning_flash[1];
            light[2] += ov.lightning_flash[2];
        }
    }
    sky.set_flash(light);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fades_share_the_change() {
        // Honest Hearts' rain: precipitation fades 52 / 128.
        let f = (52, 128);
        assert!(fade_share_on(f, Role::Steady));
        assert!(!fade_share_on(f, Role::Incoming(0.1)));
        assert!(fade_share_on(f, Role::Incoming(0.25)));
        assert!(fade_share_on(f, Role::Outgoing(0.4)));
        assert!(!fade_share_on(f, Role::Outgoing(0.6)));
        // 0 / 255: on through the whole change both ways.
        assert!(fade_share_on((0, 255), Role::Incoming(0.0)));
        assert!(fade_share_on((0, 255), Role::Outgoing(0.99)));
    }

    /// #5492: under a stretched fade an incoming weather's lightning waits for its rain; not
    /// stretched, and for the weather fading out, its own bytes alone, as before.
    #[test]
    fn lightning_waits_for_the_rain_under_a_stretched_fade() {
        let storm = Weather { precipitation_fade: (128, 200), lightning_fade: (60, 200), ..Default::default() };
        let early = Role::Incoming(0.3);
        assert!(lightning_on(&storm, early, false), "not stretched: at its own 60 / 255");
        assert!(!lightning_on(&storm, early, true), "stretched: not before the rain's 128 / 255");
        assert!(lightning_on(&storm, Role::Incoming(0.6), true), "with the rain");
        assert!(!lightning_on(&storm, Role::Incoming(0.2), false), "its own share still holds");
        assert!(lightning_on(&storm, Role::Outgoing(0.5), true) && lightning_on(&storm, Role::Steady, true));
    }

    #[test]
    fn lightning_waits_shorten_with_frequency() {
        assert!((lightning_wait(255, 0.5) - LIGHTNING_MEAN_MIN).abs() < 1e-4);
        let w138 = lightning_wait(138, 0.5);
        assert!(w138 > 20.0 && w138 < 23.0, "{w138}");
        assert!(lightning_wait(15, 0.5) > w138);
        assert!((lightning_wait(138, 0.0) * 3.0 - lightning_wait(138, 1.0)).abs() < 1e-3);
    }

    #[test]
    fn a_flash_strikes_twice_and_ends() {
        assert_eq!(flash_strength(0.0), 1.0);
        assert!(flash_strength(0.1) < 0.2);
        assert!((flash_strength(0.22) - 0.6).abs() < 1e-5);
        assert_eq!(flash_strength(FLASH_SECONDS), 0.0);
        assert_eq!(flash_strength(-0.1), 0.0);
    }

    /// The lightning's timeline as the arithmetic stood before the cloud flash, written out
    /// again here: the same draws in the same order.
    struct Reference {
        next: Option<f32>,
        rng: SplitMix,
        flashes: u32,
        thunder: Vec<(f32, u32)>,
    }

    impl Reference {
        /// One frame; whether a flash began.
        fn step(&mut self, on: Option<(u8, &[u32])>, dt: f32) -> bool {
            let Some((freq, thunder)) = on else {
                self.next = None;
                return false;
            };
            let left = match self.next {
                Some(left) => left - dt,
                None => lightning_wait(freq, self.rng.next_f32()),
            };
            if left > 0.0 {
                self.next = Some(left);
                return false;
            }
            self.flashes += 1;
            let next = lightning_wait(freq, self.rng.next_f32());
            if !thunder.is_empty() {
                let pick = thunder[((self.rng.next_f32() * thunder.len() as f32) as usize).min(thunder.len() - 1)];
                let delay = THUNDER_DELAY.0 + (THUNDER_DELAY.1 - THUNDER_DELAY.0) * self.rng.next_f32();
                self.thunder.push((delay, pick));
            }
            self.next = Some(next);
            true
        }
    }

    /// A seeded run of storms, a dry spell and a storm with no thunder, at uneven frame times:
    /// the flash times, their colours, the waits, the thunder picks and delays and the random
    /// numbers' state are bit for bit the reference's every frame, with the cloud flash placing
    /// every flash as it goes (cloud_flash.rs draws nothing from them).
    #[test]
    fn the_lightning_timeline_is_unchanged_by_the_cloud_flash() {
        let seed = 0x7e47_4e3d_9b1f_0c25;
        let mut fx = WeatherFx { loops: Vec::new(), precip: None, next_flash: None, flash: None, thunder: Vec::new(), rng: SplitMix(seed), aid: Aid::default(), flashes: 0 };
        let mut reference = Reference { next: None, rng: SplitMix(seed), flashes: 0, thunder: Vec::new() };
        let storm = Weather { form_id: 0x0001_2345, lightning_frequency: 230, lightning_color: [190, 200, 255], ..Weather::default() };
        let quiet = Weather { form_id: 0x0001_6789, lightning_frequency: 120, lightning_color: [255, 240, 220], ..Weather::default() };
        let thunder = [0x0010_0001_u32, 0x0010_0002, 0x0010_0003];
        let mut places = Vec::new();
        let (mut flashes, mut thunders) = (0, 0);
        for frame in 0..40_000_u32 {
            let dt = match frame % 97 {
                0 => 0.5,
                k if k % 3 == 0 => 1.0 / 30.0,
                _ => 1.0 / 60.0,
            };
            let on: Option<(&Weather, &[u32])> = match frame {
                0..15_000 => Some((&storm, thunder.as_slice())),
                15_000..20_000 => None,
                _ => Some((&quiet, <&[u32]>::default())),
            };
            // Advanced weather off: the original timing.
            let step = fx.step_lightning(on, dt, false);
            let fired = reference.step(on.map(|(w, t)| (w.lightning_frequency, t)), dt);
            assert_eq!(step.next.is_some(), fired, "frame {frame}");
            assert_eq!(fx.next_flash.map(f32::to_bits), reference.next.map(f32::to_bits), "frame {frame}");
            assert_eq!(fx.rng, reference.rng, "frame {frame}");
            assert_eq!(fx.flashes, reference.flashes, "frame {frame}");
            assert_eq!(fx.thunder.len(), reference.thunder.len(), "frame {frame}");
            for (a, b) in fx.thunder.iter().zip(&reference.thunder) {
                assert_eq!((a.0.to_bits(), a.1), (b.0.to_bits(), b.1), "frame {frame}");
            }
            if let (true, Some((w, _))) = (fired, on) {
                flashes += 1;
                assert_eq!(fx.flash, Some((0.0, w.lightning_color.map(srgb_to_linear))));
                // The cloud flash's place for it, as cloud_flash.rs `follow_flash` takes it.
                places.push(crate::cloud_flash::strike_place(fx.flashes, w.form_id, Vec3::ZERO, 20_000.0));
            }
            thunders = thunders.max(fx.thunder.len());
            // The flash's stroke and the thunder's countdown, as weather_fx runs them.
            fx.flash = None;
            fx.thunder.clear();
            reference.thunder.clear();
        }
        assert!(flashes > 30 && thunders > 0, "a storm's worth: {flashes} flashes");
        assert_eq!(places.len(), flashes);
        assert_eq!(fx.rng, reference.rng);
    }

    /// One flash as the lightning drew it: the wait drawn after it (bits) and the thunder pushed
    /// with it (its delay's bits and SOUN), if any.
    type Drawn = (u32, Option<(u32, u32)>);

    /// The first `n` flashes of a steady storm with three Thunder sounds at 60 frames a second,
    /// from the plugin's seed, with Advanced weather `advanced`: the first wait's bits, every
    /// flash's draws, the frame each flash began on and the random numbers after the last.
    fn storm_run(advanced: bool, n: usize) -> (u32, Vec<Drawn>, Vec<u32>, SplitMix) {
        let mut fx = WeatherFx { loops: Vec::new(), precip: None, next_flash: None, flash: None, thunder: Vec::new(), rng: SplitMix(0x7e47_4e3d_9b1f_0c25), aid: Aid::default(), flashes: 0 };
        let storm = Weather { form_id: 0x0001_2345, lightning_frequency: 234, lightning_color: [255, 255, 255], ..Weather::default() };
        let thunder = [0x0010_0001_u32, 0x0010_0002, 0x0010_0003];
        let (mut first, mut drawn, mut frames) = (0_u32, Vec::new(), Vec::new());
        let mut frame = 0_u32;
        while drawn.len() < n {
            let step = fx.step_lightning(Some((&storm, thunder.as_slice())), 1.0 / 60.0, advanced);
            if let Some(w) = step.first {
                first = w.to_bits();
            }
            if let Some(next) = step.next {
                let t = fx.thunder.pop().map(|(d, id)| (d.to_bits(), id));
                assert!(fx.thunder.is_empty(), "one thunder a flash");
                drawn.push((next.to_bits(), t));
                frames.push(frame);
            }
            frame += 1;
            assert!(frame < 5_000_000, "the storm flashes");
        }
        (first, drawn, frames, fx.rng)
    }

    /// Advanced weather off: every wait, thunder pick and delay is the draw as the original
    /// arithmetic makes it, bit for bit (the scale is not even a multiply by one).
    #[test]
    fn without_advanced_weather_the_waits_are_the_draws() {
        for x in [0.0_f32, 1.0e-30, 2.0, 5.13, 40.0, f32::MAX] {
            assert_eq!(paced_wait(x, false).to_bits(), x.to_bits());
        }
        let (first, drawn, _, rng) = storm_run(false, 60);
        let mut r = SplitMix(0x7e47_4e3d_9b1f_0c25);
        assert_eq!(first, lightning_wait(234, r.next_f32()).to_bits());
        let thunder = [0x0010_0001_u32, 0x0010_0002, 0x0010_0003];
        for (wait, t) in &drawn {
            assert_eq!(*wait, lightning_wait(234, r.next_f32()).to_bits());
            let pick = thunder[((r.next_f32() * 3.0) as usize).min(2)];
            let delay = THUNDER_DELAY.0 + (THUNDER_DELAY.1 - THUNDER_DELAY.0) * r.next_f32();
            assert_eq!(*t, Some((delay.to_bits(), pick)));
        }
        assert_eq!(rng, r);
    }

    /// Advanced weather on: the same draws in the same order, every wait (the first too) the
    /// original one divided by THUNDER_RATE, every flash still followed by exactly its thunder
    /// at the original delay, and over a long storm flashes come at 0.6 of the rate.
    #[test]
    fn advanced_weather_stretches_the_same_flashes() {
        let n = 200;
        let (first_off, off, frames_off, rng_off) = storm_run(false, n);
        let (first_on, on, frames_on, rng_on) = storm_run(true, n);
        assert_eq!(first_on, (f32::from_bits(first_off) / THUNDER_RATE).to_bits());
        for (k, (a, b)) in off.iter().zip(&on).enumerate() {
            assert_eq!(b.0, (f32::from_bits(a.0) / THUNDER_RATE).to_bits(), "flash {k}");
            assert!(a.1.is_some() && b.1.is_some(), "flash {k} has its thunder");
            assert_eq!(a.1, b.1, "flash {k}: the same thunder after the same delay");
        }
        assert_eq!(rng_off, rng_on, "no draw added or left out");
        // Each wait is rounded up to a frame (1/60 s against means of some 7 s), so the ratio of
        // the 200th flash's times is 1/0.6 within a percent.
        let ratio = frames_on[n - 1] as f32 / frames_off[n - 1] as f32;
        assert!((ratio * THUNDER_RATE - 1.0).abs() < 0.01, "{ratio}");
        assert!(frames_on.windows(2).zip(frames_off.windows(2)).all(|(b, a)| b[1] - b[0] + 1 >= a[1] - a[0]));
    }

    /// The air is the wind's, turned into game axes (Bevy -z is game +y), scaled by the
    /// share and a gust factor of 0.7-1.3; calm is still.
    #[test]
    fn the_drops_air_is_the_winds_in_game_axes() {
        let north = drop_air(Vec2::new(0.0, -100.0), 0.5);
        assert!((north - Vec2::new(0.0, 100.0 * DROP_AIR_SHARE)).length() < 1e-4, "{north}");
        let east = Vec2::new(100.0, 0.0);
        assert!((drop_air(east, 0.0).x - 70.0 * DROP_AIR_SHARE).abs() < 1e-3);
        assert!((drop_air(east, 1.0).x - 130.0 * DROP_AIR_SHARE).abs() < 1e-3);
        assert_eq!(drop_air(east, f32::NAN), drop_air(east, 0.5));
        assert_eq!(drop_air(Vec2::ZERO, 1.0), Vec2::ZERO);
        assert_eq!(drop_air(Vec2::new(f32::INFINITY, 0.0), 0.5), Vec2::ZERO);
    }
}
