use crate::{
    extract_resource::ExtractResource,
    render_resource::{ShaderType, UniformBuffer},
    renderer::{RenderDevice, RenderQueue},
    Extract, ExtractSchedule, GpuResourceAppExt, Render, RenderApp, RenderSystems,
};
use bevy_app::{App, Plugin};
use bevy_diagnostic::FrameCount;
use bevy_ecs::prelude::*;
use bevy_reflect::prelude::*;
use bevy_shader::load_shader_library;
use bevy_time::Time;
use bevy_math::{UVec4, Vec4};

pub struct GlobalsPlugin;

impl Plugin for GlobalsPlugin {
    fn build(&self, app: &mut App) {
        load_shader_library!(app, "globals.wesl");
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app
                .init_gpu_resource::<GlobalsBuffer>()
                .init_resource::<Time>()
                .init_resource::<NvfWind>()
                .init_resource::<NvfGear>()
                .init_resource::<NvfActorWet>()
                .init_resource::<NvfLocalWind>()
                .add_systems(ExtractSchedule, (extract_frame_count, extract_time, extract_nvf_wind, extract_nvf_gear, extract_nvf_actor_wet, extract_nvf_local_wind))
                .add_systems(
                    Render,
                    prepare_globals_buffer.in_set(RenderSystems::PrepareResources),
                );
        }
    }
}

fn extract_frame_count(mut commands: Commands, frame_count: Extract<Res<FrameCount>>) {
    commands.insert_resource(**frame_count);
}

fn extract_time(mut commands: Commands, time: Extract<Res<Time>>, weather: Extract<Option<Res<SurfaceWeather>>>, field: Extract<Option<Res<SurfaceField>>>) {
    if let Some(active) = field.as_deref().filter(|f| f.params.w > 0.) {
        commands.insert_resource(*active);
    } else {
        commands.remove_resource::<SurfaceField>();
    }
    commands.insert_resource(weather.as_deref().copied().unwrap_or_default());
    commands.insert_resource(**time);
}

fn extract_nvf_wind(mut commands: Commands, wind: Extract<Option<Res<NvfWind>>>) {
    if let Some(wind) = wind.as_deref() {
        commands.insert_resource(*wind);
    }
}

fn extract_nvf_gear(mut commands: Commands, gear: Extract<Option<Res<NvfGear>>>) {
    if let Some(gear) = gear.as_deref() {
        commands.insert_resource(*gear);
    }
}

/// NVForever: the actors' table copied only in a frame it changed (nvforever actor_wet.rs writes
/// it with `set_if_neq`, so with Advanced weather off it stays at zero and unchanged): no copy and
/// no command while it holds. The render world keeps its own copy between frames.
fn extract_nvf_actor_wet(mut target: ResMut<NvfActorWet>, actors: Extract<Option<Res<NvfActorWet>>>) {
    if let Some(actors) = actors.as_ref() {
        if actors.is_changed() {
            *target = **actors;
        }
    }
}

/// NVForever: the local wind's table copied only in a frame it changed (nvforever local_wind.rs
/// writes it with `set_if_neq`; with the Local gusts row off or no source alive it stays at zero
/// and unchanged): no copy and no command while it holds.
fn extract_nvf_local_wind(mut target: ResMut<NvfLocalWind>, sources: Extract<Option<Res<NvfLocalWind>>>) {
    if let Some(sources) = sources.as_ref() {
        if sources.is_changed() {
            *target = **sources;
        }
    }
}

/// NVForever: the most local wind sources alive at once ([`NvfLocalWind::sources`] holds two
/// vectors each; globals.wesl `nvf_local_wind` has twice as many vectors).
pub const NVF_LOCAL_WIND_SOURCES: usize = 8;

/// NVForever: the short-lived pushes of air about the player (nvforever local_wind.rs: a shot, a
/// blast, a swing, a creature on the move), read by the plants', the grass's and the trees'
/// vertex stages beside the weather's wind. Written with the frame's globals, so no material
/// changes as a source is born and fades.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq)]
pub struct NvfLocalWind {
    /// Source k: vector 2k is its place (xyz, Bevy world) and reach (w, world units; 0: no
    /// source); vector 2k + 1 its push (xyz: the way and the speed it gives the air at its
    /// place, world units a second, for a source that blows one way; zero for one that blows
    /// outwards) and w its kind and strength packed (nvforever local_wind.rs `pack`).
    pub sources: [Vec4; 2 * NVF_LOCAL_WIND_SOURCES],
    /// x: how many sources are alive (0: the shaders' first test skips everything); y: the
    /// largest strength of any (0-1); z, w unused.
    pub info: Vec4,
}

/// NVForever: the vectors of [`NvfActorWet::slots`], two actor slots each (nvforever
/// actor_wet.rs `SLOTS` is twice this; globals.wesl `nvf_actor` has as many).
pub const NVF_ACTOR_PAIRS: usize = 16;

/// NVForever: how wet each tracked actor is (nvforever actor_wet.rs), read by the main pass of
/// NIF shapes whose mesh tag names an actor slot. Written with the frame's globals, so no
/// material changes as an actor wets and dries, and two actors sharing a material stay apart.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq)]
pub struct NvfActorWet {
    /// Slot k's film and drops (0-1 each): vector k / 2, xy for an even k, zw for an odd one.
    pub slots: [Vec4; NVF_ACTOR_PAIRS],
    /// x: the largest film or drops of any slot (0: every actor dry, the shaders' first test),
    /// plus 2 while nvforever's Droplets on characters row is on (actor_wet.rs `carry`; 2 more with Water streams on characters, `carry_rows`); y, z, w:
    /// the props' film, drops and drops' clock (nvforever prop_wet.rs `publish`; w the actors'
    /// own clock while the props are off).
    pub info: Vec4,
}

/// NVForever: how wet the first-person gear is (nvforever gear_wet.rs), read by the first-person
/// shapes' main pass alone. Written with the frame's globals, so no material changes as the gear
/// wets and dries.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq)]
pub struct NvfGear {
    /// x, y: the weapon in hand's film and drops; z, w: the Pip-Boy's (0-1 each).
    pub wet: Vec4,
    /// x: the drops' clock, y: the streaks' clock (each wrapped where its pattern repeats);
    /// z: the arms' film; w unused.
    pub clock: Vec4,
    /// The Pip-Boy's screen glass (nvforever gear_wet.rs; 0 with the Droplets on the Pip-Boy
    /// screen row off): x its drops, y its runs (0-1 each); z, w unused.
    pub screen: Vec4,
}

/// NVForever: the wind every plant, tree and raindrop is drawn with this frame and was drawn
/// with the frame before (nvforever wind_field.rs). It is written with the frame's globals, so no
/// material changes when the wind does.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq)]
pub struct NvfWind {
    /// xyz the direction the wind blows to (world, horizontal, unit); w its strength 0-1.
    pub wind: Vec4,
    pub previous_wind: Vec4,
    /// xy how far the gusts have been carried (world x, z); zw the frame before.
    pub drift: Vec4,
    /// x: 1 with Advanced weather on, else 0; y: how much of a thunderstorm it is, 0-1; z: x the
    /// frame before; w: 1 once written.
    pub weather: Vec4,
}

/// Contains global values useful when writing shaders.
/// NVForever uses the fourth word for per-frame surface weather.
#[derive(Default, Clone, Resource, ExtractResource, Reflect, ShaderType)]
#[reflect(Resource, Default, Clone)]
#[extract_app(RenderApp)]
pub struct GlobalsUniform {
    /// The time since startup in seconds.
    /// Wraps to 0 after 1 hour.
    time: f32,
    /// The delta time since the previous frame in seconds
    delta_time: f32,
    /// Frame count since the start of the app.
    /// It wraps to zero when it reaches `u32::MAX`.
    frame_count: u32,
    surface_weather: u32,
    /// NVForever: [`NvfWind`]'s fields, on the 16 bytes after the four words. They and the two
    /// groups below sit before the weather grid, so a frame with no grid writes the head of the
    /// buffer alone ([`NVF_HEAD_WORDS`]) and a shader that leaves the grid out still finds them.
    nvf_wind: Vec4,
    nvf_previous_wind: Vec4,
    nvf_drift: Vec4,
    nvf_weather: Vec4,
    /// NVForever: [`NvfGear`]'s fields.
    nvf_gear: Vec4,
    nvf_gear_clock: Vec4,
    nvf_gear_screen: Vec4,
    /// NVForever: [`NvfActorWet`]'s fields.
    nvf_actor_info: Vec4,
    nvf_actor: [Vec4; NVF_ACTOR_PAIRS],
    /// NVForever: [`NvfLocalWind`]'s fields.
    nvf_local_wind_info: Vec4,
    nvf_local_wind: [Vec4; 2 * NVF_LOCAL_WIND_SOURCES],
    weather_params: Vec4,
    weather_grid: Vec4,
    weather_cells: [[UVec4; 16]; 16],
    weather_impulses: [Vec4; 8],
    weather_radii: [Vec4; 2],
}

/// [design] Wetness and rainfall packed as two UNORM16 values. Zero for dry views.
#[derive(Resource, Clone, Copy, Default)]
pub struct SurfaceWeather(pub u32);

/// [design] A camera-local, world-anchored window. Rows of 16 have the same
/// uniform layout as 256 consecutive vec4<u32>s. All-zero disables the field.
#[derive(Resource, Clone, Copy, Default)]
pub struct SurfaceField {
    pub params: Vec4,
    pub grid: Vec4,
    pub cells: [[UVec4; 16]; 16],
    pub impulses: [Vec4; 8],
    pub radii: [Vec4; 2],
}

/// NVForever: the words at the head of the uniform that a frame with no weather grid writes: the
/// four upstream words, then the wind's four vectors, the gear's three, the actors' one and their
/// [`NVF_ACTOR_PAIRS`], the local wind's one and its two a source.
const NVF_HEAD_WORDS: usize = 4 + 4 * (8 + NVF_ACTOR_PAIRS + 1 + 2 * NVF_LOCAL_WIND_SOURCES);

/// The buffer containing the [`GlobalsUniform`]
#[derive(Resource, Default)]
pub struct GlobalsBuffer {
    pub buffer: UniformBuffer<GlobalsUniform>,
}

fn prepare_globals_buffer(
    render_device: Res<RenderDevice>,
    render_queue: Res<RenderQueue>,
    mut globals_buffer: ResMut<GlobalsBuffer>,
    time: Res<Time>,
    frame_count: Res<FrameCount>,
    wind: Res<NvfWind>,
    gear: Res<NvfGear>,
    actors: Res<NvfActorWet>,
    local_wind: Res<NvfLocalWind>,
    weather: Res<SurfaceWeather>,
    field: Option<Res<SurfaceField>>,
) {
    let buffer = globals_buffer.buffer.get_mut();
    buffer.time = time.elapsed_secs_wrapped();
    buffer.delta_time = time.delta_secs();
    buffer.frame_count = frame_count.0;
    buffer.surface_weather = weather.0;
    buffer.nvf_wind = wind.wind;
    buffer.nvf_previous_wind = wind.previous_wind;
    buffer.nvf_drift = wind.drift;
    buffer.nvf_weather = wind.weather;
    buffer.nvf_gear = gear.wet;
    buffer.nvf_gear_clock = gear.clock;
    buffer.nvf_gear_screen = gear.screen;
    // NVForever: the actors' 272 bytes are copied into the kept uniform only when the table
    // changed. They still ride the one globals write below, which upstream makes every frame for
    // the time anyway: no extra write, binding or buffer, only those bytes in it.
    if actors.is_changed() {
        buffer.nvf_actor_info = actors.info;
        buffer.nvf_actor = actors.slots;
    }
    // The same for the local wind's 272 bytes.
    if local_wind.is_changed() {
        buffer.nvf_local_wind_info = local_wind.info;
        buffer.nvf_local_wind = local_wind.sources;
    }
    // [design] On frames with no weather grid only the head changes: the original four words and
    // NVForever's wind, gear and actor vectors behind them. Allocate once through encase, and
    // clear the full tail once after deactivation.
    if field.is_none() && buffer.weather_params.w == 0. {
        let mut head = [0u32; NVF_HEAD_WORDS];
        head[..4].copy_from_slice(&[buffer.time.to_bits(), buffer.delta_time.to_bits(), buffer.frame_count, buffer.surface_weather]);
        // In the uniform's own order.
        let before = [buffer.nvf_wind, buffer.nvf_previous_wind, buffer.nvf_drift, buffer.nvf_weather, buffer.nvf_gear, buffer.nvf_gear_clock, buffer.nvf_gear_screen, buffer.nvf_actor_info];
        let vectors = before.iter().chain(buffer.nvf_actor.iter()).chain(std::iter::once(&buffer.nvf_local_wind_info)).chain(buffer.nvf_local_wind.iter());
        for (words, vector) in head[4..].chunks_exact_mut(4).zip(vectors) {
            for (word, value) in words.iter_mut().zip(vector.to_array()) {
                *word = value.to_bits();
            }
        }
        if let Some(gpu) = globals_buffer.buffer.buffer() {
            render_queue.write_buffer(gpu, 0, bytemuck::cast_slice(&head));
            return;
        }
    }
    let buffer = globals_buffer.buffer.get_mut();
    let field = field.as_deref().copied().unwrap_or_default();
    buffer.weather_params = field.params;
    buffer.weather_grid = field.grid;
    buffer.weather_cells = field.cells;
    buffer.weather_impulses = field.impulses;
    buffer.weather_radii = field.radii;

    globals_buffer
        .buffer
        .write_buffer(&render_device, &render_queue);
}
