//! Small sprites the ground itself asks for, at the ground probes' own places: insects over
//! growth, litter lifted by the wind, sand skating along dry bare ground (the Advanced weather
//! row `ground-effects`, `weather_options::Choice::GroundEffects`; ground_probe.rs reads the
//! ground, ground_fx.rs turns it into eased strengths, this module draws them).
//!
//! [design] NVForever's own. The wish it answers names Alan Wake 2's "ground spawner" as its
//! inspiration, known to us only from a second-hand remark in a public commentary video: large
//! triggers on the ground that find the ground and its material over time and spawn dust,
//! leaves, grass bits, insects and sand, their emitters turned to the wind. No description of
//! how that game does it was available, and nothing here is taken from, or claimed to match, it
//! or any other engine: the kinds' rules, the budget, the motion and every number are ours, start
//! values chosen and not measured. It is no fact about the original game either, never a parity
//! item. No texture and no game data: every shape is drawn by the shader.
//!
//! - **The kinds** ([`Kind`]), each fed by one of ground_fx.rs's effects:
//!   - *Insects* (`Effect::Insects`): a loose swarm of dark specks hovering 20 to 120 units over
//!     growth and at a water's edge on a warm calm dry day; none in rain, in wind, at night or
//!     under cover.
//!   - *Litter* (`Effect::Litter`): a few flat flecks lifted off growth (a little off soil and
//!     paving) when the wind with its gust is up, carried downwind in hops, tumbling, settling.
//!   - *Sand* (`Effect::Dust`: its rule is the blown dust's, so the streaks and the air's dust
//!     come and go together): low soft streaks skating along dry bare ground, along the wind.
//! - **The table** ([`GroundSpawnSites`], [`fill`](GroundSpawnSites::fill)): each frame after
//!   ground_fx.rs's step, an entry for every place and kind that asks: the place, the side of the
//!   square it stands for, its seed, and how many sprites ([`sprite_count`]): at most
//!   [`PER_KIND`], by the eased strength and ground_fx.rs's gain, whole within the near ring,
//!   [`FEW`] of that out in the far ring, none past a kind's reach ([`distance_share`],
//!   [`KIND_REACH`]). All together never more than [`SPRITE_CAP`] sprites ([`budget_scale`]: every
//!   count scaled alike). A count is kept in steps of [`COUNT_STEP`], and the table goes to the GPU
//!   only when it differs from the one there: standing still in steady weather uploads nothing.
//! - **The draw**: one instanced draw in the main pass of the world camera, among the blended
//!   draws (as rain_impacts.rs adds its own): an instance is an entry, its [`VERTS_PER_ENTRY`]
//!   vertices pulled by index, the table a uniform (no vertex buffer, no storage buffer, no
//!   texture). Depth tested against the scene (reverse z), never written; premultiplied "over".
//! - **The motion** (ground_spawn.wesl) is the vertex shader's alone, from the entry's place and
//!   seed, the sprite's index, the clock and the wind: no sprite is simulated on the CPU. Each
//!   sprite loops on a life of its own (a whole number of them fit the clock's wrap, so the wrap
//!   moves nothing), fades in and out, and takes a new path each time round; an entry's last
//!   sprite comes and goes by its count's fraction. The weather's wind (`WindState`: its
//!   direction, strength and the gust at the place) carries litter and sand and turns the
//!   streaks; the local wind (local_wind.rs's table, copied into the view's uniform) shoves
//!   insects off and thins the swarm, and carries litter and sand.
//! - **The light**: unlit. A tint times the light all about, which is the fog colour the rain's
//!   spray takes (rain_impacts.rs: `camera_air_fog`, rain_streaks.rs `scene_light`), lower at
//!   night ([`sprite_light`]); back to the fog colour with distance by the game's fog. Dark at
//!   night, never glowing.
//! - **Off** (the row or Advanced weather off, `NVF_GROUND_FX=0`, `NVF_GROUND_SPAWN=0`): the
//!   table is emptied once and the camera's component taken off; then a frame costs the row's
//!   test and no draw is queued. The same while nothing asks (indoors, a calm night).
//! - **Cost** [counted, not measured]: a frame reads the 128 probes three times (ground_fx.rs
//!   `sites`) and builds at most [`ENTRY_MOST`] entries on the stack; an upload is 12 KB, only on
//!   a change. The draw: at most 384 instances of 72 vertices (27,648), a vertex past its
//!   entry's count leaving after two reads of the table; at most [`SPRITE_CAP`] sprites live, each
//!   a few pixels (a streak some dozens).
//!
//! Test aid: `NVF_GROUND_SPAWN=0|off`, or `log` (a line when the table goes to the GPU).

// Some of the table's readers are the tests' and the log's alone.
#![cfg_attr(not(test), allow(dead_code))]

use crate::fly::FlyCam;
use crate::ground_fx::{Effect, GroundFx, Site};
use crate::ground_probe::{GroundProbes, PROBES};
use crate::sky::SkyState;
use bevy::camera::MainPassResolutionOverride;
use bevy::core_pipeline::core_3d::{Transparent3d, TransparentSortingInfo3d, CORE_3D_DEPTH_FORMAT};
use bevy::ecs::query::ROQueryItem;
use bevy::ecs::system::SystemParamItem;
use bevy::math::DVec2;
use bevy::pbr::DistanceFog;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::camera::TemporalJitter;
use bevy::render::extract_component::{ComponentUniforms, DynamicUniformIndex, ExtractComponent, ExtractComponentPlugin, UniformComponentPlugin};
use bevy::render::globals::{NvfLocalWind, NVF_LOCAL_WIND_SOURCES};
use bevy::render::render_phase::{AddRenderCommand, DrawFunctions, PhaseItemExtraIndex, RenderCommand, RenderCommandResult, SetItemPipeline, TrackedRenderPass, ViewSortedRenderPhases};
use bevy::render::render_resource::binding_types::uniform_buffer;
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BlendState, CachedRenderPipelineId, ColorTargetState, ColorWrites, CompareFunction, DepthBiasState,
    DepthStencilState, FragmentState, PipelineCache, RenderPipelineDescriptor, ShaderStages, ShaderType, StencilState, TextureFormat, UniformBuffer, VertexState,
};
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::sync_world::MainEntity;
use bevy::render::view::ExtractedView;
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderStartup, RenderSystems};
use fnv_world::sky::smoothstep;

/// The kinds of sprite, in the order of every `[_; KINDS]` here and as ground_spawn.wesl codes
/// them (`KIND_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Insects,
    Litter,
    Sand,
}

pub const KINDS: usize = 3;

impl Kind {
    pub const ALL: [Kind; KINDS] = [Kind::Insects, Kind::Litter, Kind::Sand];

    /// The effect of ground_fx.rs whose places and strengths the kind is drawn by (module notes).
    pub fn effect(self) -> Effect {
        match self {
            Kind::Insects => Effect::Insects,
            Kind::Litter => Effect::Litter,
            Kind::Sand => Effect::Dust,
        }
    }
}

/// Sprites an entry draws at most, and its vertices (six a sprite; ground_spawn.wesl
/// `PER_KIND`) [design].
pub const PER_KIND: u32 = 12;
pub const VERTS_PER_ENTRY: u32 = PER_KIND * 6;
/// The table's entries at most (every probe asking for every kind; ground_spawn.wesl `ENTRIES`)
/// and its vectors, two an entry.
pub const ENTRY_MOST: usize = PROBES * KINDS;
pub const TABLE_VECTORS: usize = 2 * ENTRY_MOST;
/// Sprites drawn at most, all entries together [design].
pub const SPRITE_CAP: f32 = 2048.0;
/// A count is kept in steps of this many sprites, so a strength easing on uploads the table a
/// few times and not every frame [design].
pub const COUNT_STEP: f32 = 0.25;
/// Within this far across from the camera a place draws its whole count, and from twice as far
/// [`FEW`] of it: the near ring's half width (ground_probe.rs: four near spacings) [design].
pub const NEAR_RING: f32 = 768.0;
pub const FEW: f32 = 0.2;
/// How far across from the camera a kind is drawn at all (units), fading out over the last
/// share of it past [`REACH_FADE`] [design: a speck is lost within a few metres, a fleck a
/// little farther, a streak of sand shows out to the far ring's edge].
pub const KIND_REACH: [f32; KINDS] = [900.0, 2000.0, 3072.0];
pub const REACH_FADE: f32 = 0.8;
/// The seed's bits the table carries: a whole number an `f32` holds exactly.
pub const SEED_MASK: u32 = 0x00FF_FFFF;
/// A sprite's life by kind (seconds; ground_spawn.wesl `LIFE_*`) [design].
pub const LIFE: [f32; KINDS] = [6.0, 5.0, 2.5];
/// The clock wraps after this many seconds (an `f32` stays exact to a few ten-thousandths of a
/// second); the shader fits a whole number of each sprite's lives into it.
pub const CLOCK_WRAP: f64 = 3600.0;
/// The fewest render pixels a sprite is drawn wide, its opacity scaled down alike (as
/// rain_impacts.rs keeps its parts) [design].
pub const MIN_PIXELS: f32 = 1.5;
/// The sprites' opacity before the shader's own shares.
pub const OPACITY: f32 = 1.0;
/// The share of the day's light the sprites keep at night, and the sun's elevations (degrees)
/// between which it goes from that to whole [design: the fog colour is dark at night already;
/// this keeps a sprite under it, never glowing].
pub const NIGHT_SHARE: f32 = 0.35;
pub const NIGHT_DEG: f32 = -6.0;
pub const DAY_DEG: f32 = 6.0;
/// The sort distance: as if the sprites were this far away, between the rain's impacts and its
/// near streaks (rain_impacts.rs and rain_streaks.rs `SORT_DISTANCE`) [design].
pub const SORT_DISTANCE: f32 = 700.0;

const _: () = assert!(2 * NVF_LOCAL_WIND_SOURCES == 16, "ground_spawn.wesl's `local` holds the local wind's table");
const _: () = assert!((ENTRY_MOST as f32) < SPRITE_CAP, "the budget leaves room for every entry's last sprite");

fn unit(v: f32) -> f32 {
    if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }
}

/// The share of its count a place `across` units from the camera draws of `kind`: whole within
/// [`NEAR_RING`], [`FEW`] from twice as far, none from the kind's reach ([`KIND_REACH`]).
pub fn distance_share(kind: Kind, across: f32) -> f32 {
    if !across.is_finite() {
        return 0.0;
    }
    let d = across.max(0.0);
    let ring = 1.0 - (1.0 - FEW) * smoothstep(NEAR_RING, 2.0 * NEAR_RING, d);
    let reach = KIND_REACH[kind as usize];
    ring * (1.0 - smoothstep(REACH_FADE * reach, reach, d))
}

/// How many sprites of `kind` a place of eased `strength` (0..1) draws `across` units from the
/// camera with ground_fx.rs's `gain` (0..2), before the budget: at most [`PER_KIND`].
pub fn sprite_count(kind: Kind, strength: f32, across: f32, gain: f32) -> f32 {
    let gain = if gain.is_finite() { gain.max(0.0) } else { 0.0 };
    PER_KIND as f32 * unit(unit(strength) * gain) * distance_share(kind, across)
}

/// What every count is scaled by so that `entries` entries asking for `total` sprites draw no
/// more than [`SPRITE_CAP`], an entry's fraction counting as a whole sprite: 1 while they fit.
pub fn budget_scale(total: f32, entries: usize) -> f32 {
    let room = (SPRITE_CAP - entries as f32).max(0.0);
    if total.is_finite() && total > room { room / total } else { 1.0 }
}

/// A count in steps of [`COUNT_STEP`], never more than it was.
pub fn stepped(count: f32) -> f32 {
    if !count.is_finite() || count <= 0.0 {
        return 0.0;
    }
    ((count / COUNT_STEP).floor() * COUNT_STEP).min(PER_KIND as f32)
}

/// The light all about that the sprites' tints take (linear): the fog colour `fog` times the
/// scene's share `scene` (rain_streaks.rs `scene_light`), lower at night (the sun's elevation
/// in degrees), so a sprite is dark at night and never brighter than the day's.
pub fn sprite_light(fog: Vec3, scene: f32, sun_elevation: f32) -> Vec3 {
    let day = smoothstep(NIGHT_DEG, DAY_DEG, if sun_elevation.is_finite() { sun_elevation } else { NIGHT_DEG });
    let c = fog.max(Vec3::ZERO) * (unit(scene) * (NIGHT_SHARE + (1.0 - NIGHT_SHARE) * day));
    if c.is_finite() { c } else { Vec3::ZERO }
}

/// One entry of the table as ground_spawn.wesl reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entry {
    /// xyz: the place on the ground (Bevy world); w: the side of the square it stands for.
    pub place: Vec4,
    /// x: the sprites drawn (the last one by its fraction); y: the kind; z: the seed (a whole
    /// number under 2^24); w: unused.
    pub data: Vec4,
}

/// The places and kinds drawn now (module notes: the table).
#[derive(Resource)]
pub struct GroundSpawnSites {
    /// Entry k in vectors 2k and 2k + 1 ([`Entry`]); zero past [`Self::count`].
    vectors: Box<[Vec4; TABLE_VECTORS]>,
    count: u32,
    /// Moved on whenever the table changes: what the render world compares.
    serial: u64,
}

impl Default for GroundSpawnSites {
    fn default() -> Self {
        GroundSpawnSites { vectors: Box::new([Vec4::ZERO; TABLE_VECTORS]), count: 0, serial: 0 }
    }
}

impl GroundSpawnSites {
    /// The entries drawn.
    pub fn count(&self) -> u32 {
        self.count
    }

    pub fn serial(&self) -> u64 {
        self.serial
    }

    pub fn entry(&self, i: usize) -> Option<Entry> {
        (i < self.count as usize).then(|| Entry { place: self.vectors[2 * i], data: self.vectors[2 * i + 1] })
    }

    /// The sprites drawn by kind, an entry's fraction counting as a whole sprite.
    pub fn sprites(&self) -> [u32; KINDS] {
        let mut by = [0u32; KINDS];
        for e in (0..self.count as usize).filter_map(|i| self.entry(i)) {
            by[(e.data.y as usize).min(KINDS - 1)] += e.data.x.ceil() as u32;
        }
        by
    }

    /// Nothing drawn. Whether the table changed.
    pub fn clear(&mut self) -> bool {
        if self.count == 0 {
            return false;
        }
        let used = 2 * self.count as usize;
        self.vectors[..used].fill(Vec4::ZERO);
        self.count = 0;
        self.serial += 1;
        true
    }

    /// The table for `sites` (each with the kind it is drawn as) about a camera at `eye` with
    /// ground_fx.rs's `gain` (module notes). Whether it changed: it is left as it was, and the
    /// serial with it, when every entry comes to what is held already.
    pub fn fill(&mut self, sites: impl Iterator<Item = (Kind, Site)>, eye: Vec3, gain: f32) -> bool {
        let mut fresh = [Vec4::ZERO; TABLE_VECTORS];
        let (mut n, mut total) = (0usize, 0.0f32);
        for (kind, site) in sites {
            if n >= ENTRY_MOST {
                break;
            }
            let across = Vec2::new(site.world.x - eye.x, site.world.z - eye.z).length();
            let count = sprite_count(kind, site.strength, across, gain);
            if count <= 0.0 || !site.world.is_finite() || !site.spacing.is_finite() {
                continue;
            }
            fresh[2 * n] = site.world.extend(site.spacing.max(0.0));
            fresh[2 * n + 1] = Vec4::new(count, kind as u32 as f32, (site.seed & SEED_MASK) as f32, 0.0);
            n += 1;
            total += count;
        }
        // The budget, then the steps; an entry that comes to nothing gives its place up.
        let scale = budget_scale(total, n);
        let mut kept = 0usize;
        for i in 0..n {
            let count = stepped(fresh[2 * i + 1].x * scale);
            if count <= 0.0 {
                continue;
            }
            let (place, mut data) = (fresh[2 * i], fresh[2 * i + 1]);
            data.x = count;
            fresh[2 * kept] = place;
            fresh[2 * kept + 1] = data;
            kept += 1;
        }
        let used = 2 * kept;
        if kept == self.count as usize && fresh[..used] == self.vectors[..used] {
            return false;
        }
        let was = 2 * self.count as usize;
        self.vectors[..used].copy_from_slice(&fresh[..used]);
        if was > used {
            self.vectors[used..was].fill(Vec4::ZERO);
        }
        self.count = kept as u32;
        self.serial += 1;
        true
    }
}

/// The test aid `NVF_GROUND_SPAWN`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aid {
    None,
    Off,
    Log,
}

pub fn parse_aid(value: Option<&str>) -> Aid {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("0" | "off") => Aid::Off,
        Some("log") => Aid::Log,
        _ => Aid::None,
    }
}

static AID: std::sync::LazyLock<Aid> = std::sync::LazyLock::new(|| parse_aid(std::env::var("NVF_GROUND_SPAWN").ok().as_deref()));

/// Whether the sprites are drawn: ground_fx.rs's effects run and the aid is not off.
pub fn on() -> bool {
    *AID != Aid::Off && crate::ground_fx::on()
}

/// Each frame after ground_fx.rs's step: the table from the places that ask (module notes).
/// Off, or without probes or a camera: emptied once, then nothing.
pub fn collect_sites(mut sites: ResMut<GroundSpawnSites>, fx: Option<Res<GroundFx>>, probes: Option<Res<GroundProbes>>, camera: Query<&Transform, crate::fly::WorldCamera>) {
    let (true, Some(fx), Some(probes), Ok(cam)) = (on(), fx.as_deref(), probes.as_deref(), camera.single()) else {
        if sites.count != 0 {
            sites.clear();
        }
        return;
    };
    let asked = Kind::ALL.into_iter().flat_map(move |kind| fx.sites(probes, kind.effect()).map(move |site| (kind, site)));
    let changed = sites.fill(asked, cam.translation, crate::ground_fx::intensity());
    if changed && *AID == Aid::Log {
        let by = sites.sprites();
        info!("ground spawn: {} places, {} insects, {} litter, {} sand (cap {SPRITE_CAP})", sites.count, by[0], by[1], by[2]);
    }
}

/// The sprites on a camera, kept up to date by [`follow`] (ground_spawn.wesl `Spawn`, the same
/// fields in the same order).
#[derive(Component, ExtractComponent, Clone, Copy, Default, ShaderType)]
#[extract_app(bevy::render::RenderApp)]
pub struct GroundSpawn {
    /// Clip space from world offsets about the camera: the view's (jittered) projection and its
    /// rotation, no translation (the render world's, [`fit_view`]).
    pub clip_from_local: Mat4,
    /// xyz: the camera's place; w: the table's entries drawn.
    pub origin: Vec4,
    /// The camera's right and up in the world (the render world's, [`fit_view`]).
    pub right: Vec4,
    pub up: Vec4,
    /// x: the clock (seconds, wrapped on [`CLOCK_WRAP`]); y: [`CLOCK_WRAP`]; z: [`OPACITY`]; w:
    /// [`MIN_PIXELS`].
    pub clock: Vec4,
    /// xy: the wind's direction (Bevy x, z, unit); z: its strength 0..1.
    pub wind: Vec4,
    /// xy: the gusts' carried displacement (within their period).
    pub gust: Vec4,
    /// x: the projection's y scale; y: the main pass's height in pixels (the render world's,
    /// [`fit_view`]).
    pub view: Vec4,
    /// rgb: [`sprite_light`] (linear); w: 1 to blend in display values.
    pub light: Vec4,
    /// rgb: the fog colour (linear).
    pub fog_colour: Vec4,
    /// The game's fog: near, far, power, strength.
    pub fog: Vec4,
    /// The local wind's table (vendored globals.rs `NvfLocalWind`): its `info`, its `sources`.
    pub local_info: Vec4,
    pub local: [Vec4; 16],
}

impl GroundSpawn {
    /// The entries drawn.
    pub fn count(&self) -> u32 {
        if self.origin.w.is_finite() && self.origin.w >= 1.0 {
            (self.origin.w as u32).min(ENTRY_MOST as u32)
        } else {
            0
        }
    }
}

/// The sprites' draw: the table, the camera's uniform and the draw itself, all ordering inside.
pub struct GroundSpawnPlugin;

impl Plugin for GroundSpawnPlugin {
    fn build(&self, app: &mut App) {
        bevy::asset::embedded_asset!(app, "ground_spawn.wesl");
        app.init_resource::<GroundSpawnSites>()
            .add_plugins((ExtractComponentPlugin::<GroundSpawn>::default(), UniformComponentPlugin::<GroundSpawn>::default()))
            .add_systems(Update, collect_sites.after(crate::ground_fx::update_fx).run_if(nvf_play::photo_mode::view_live))
            .add_systems(PostUpdate, (attach, follow).chain().after(bevy::camera::CameraUpdateSystems).after(bevy::transform::TransformSystems::Propagate));
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
        render_app
            .init_resource::<SpawnGpu>()
            .add_render_command::<Transparent3d, DrawSpawn>()
            .add_systems(RenderStartup, init_pipelines)
            .add_systems(ExtractSchedule, extract_sites)
            .add_systems(
                Render,
                (
                    fit_view.in_set(RenderSystems::PrepareViews).after(crate::upscaler::prep::prepare),
                    queue_spawn.in_set(RenderSystems::Queue),
                    prepare_bind_groups.in_set(RenderSystems::PrepareBindGroups),
                ),
            );
    }
}

/// The sprites go on the world camera while the table holds anything and come off when it is
/// empty (the row off, indoors, nothing asking): no component, no uniform, no draw.
#[allow(clippy::type_complexity)]
fn attach(mut commands: Commands, sites: Option<Res<GroundSpawnSites>>, add: Query<Entity, (crate::fly::WorldCamera, Without<GroundSpawn>)>, have: Query<Entity, With<GroundSpawn>>) {
    if sites.as_deref().is_some_and(|s| s.count > 0) {
        for e in &add {
            commands.entity(e).insert(GroundSpawn::default());
        }
    } else {
        for e in &have {
            commands.entity(e).remove::<GroundSpawn>();
        }
    }
}

/// Each frame while the sprites are on a camera: the clock, the wind, the local wind's table,
/// the light and the fog into its [`GroundSpawn`].
#[allow(clippy::type_complexity)]
pub(crate) fn follow(
    (sky, wind, local): (Option<Res<SkyState>>, Option<Res<crate::wind_field::WindState>>, Option<Res<NvfLocalWind>>),
    sites: Option<Res<GroundSpawnSites>>,
    time: Res<Time<Virtual>>,
    mut cams: Query<(&GlobalTransform, Option<&DistanceFog>, &mut GroundSpawn), With<FlyCam>>,
    mut clock: Local<f64>,
) {
    let Ok((gt, fog, mut spawn)) = cams.single_mut() else { return };
    let dt = time.delta_secs_f64();
    if dt.is_finite() && dt > 0.0 {
        *clock = (*clock + dt).rem_euclid(CLOCK_WRAP);
    }
    let cam = gt.translation();
    let entries = sites.as_deref().map_or(0, GroundSpawnSites::count);
    // The wind's direction and strength, and how far it has carried the gusts.
    let (blows, carried) = wind.as_deref().map_or((Vec4::X, Vec2::ZERO), |w| (w.segment().wind, w.drift().rem_euclid(DVec2::splat(crate::rain_haze::NOISE_PERIOD)).as_vec2()));
    let (air_fog, colour, display) = crate::medium_air_grid::camera_air_fog(fog);
    let scene = crate::rain_streaks::scene_light(nvf_assets::authored::physical_pbr());
    let light = sprite_light(colour, scene, sky.as_deref().map_or(90.0, SkyState::sun_elevation));
    let table = local.as_deref().copied().unwrap_or_default();
    spawn.origin = cam.extend(entries as f32);
    spawn.clock = Vec4::new(*clock as f32, CLOCK_WRAP as f32, OPACITY, MIN_PIXELS);
    spawn.wind = Vec4::new(blows.x, blows.z, blows.w.clamp(0.0, 1.0), 0.0);
    spawn.gust = Vec4::new(carried.x, carried.y, 0.0, 0.0);
    spawn.light = light.extend(if display { 1.0 } else { 0.0 });
    spawn.fog_colour = colour.extend(0.0);
    spawn.fog = Vec4::new(air_fog.near, air_fog.far, air_fog.power, air_fog.strength);
    spawn.local_info = table.info;
    spawn.local = table.sources;
}

/// The view's jittered projection and rotation, its camera's right and up, its y scale and its
/// main pass's height (the render size under an upscaler), before the uniform is written.
fn fit_view(mut views: Query<(&mut GroundSpawn, &ExtractedView, Option<&TemporalJitter>, Option<&MainPassResolutionOverride>)>) {
    for (mut spawn, view, jitter, resolution) in &mut views {
        let viewport = view.main_pass_viewport(resolution).as_vec4().max(Vec4::new(0.0, 0.0, 1.0, 1.0));
        let mut clip_from_view = view.clip_from_view;
        if let Some(jitter) = jitter {
            jitter.jitter_projection(&mut clip_from_view, viewport.zw());
        }
        let world_from_view = Mat4::from(view.world_from_view.affine());
        let mut view_from_world = Mat4::from(view.world_from_view.affine().inverse());
        // Offsets about the camera: the rotation alone.
        view_from_world.w_axis = Vec4::W;
        spawn.clip_from_local = clip_from_view * view_from_world;
        spawn.right = world_from_view.x_axis.truncate().normalize_or_zero().extend(0.0);
        spawn.up = world_from_view.y_axis.truncate().normalize_or_zero().extend(0.0);
        spawn.view = Vec4::new(clip_from_view.y_axis.y.abs().max(1e-4), viewport.w, 0.0, 0.0);
    }
}

/// ground_spawn.wesl `Table`: the entries' vectors.
#[derive(Clone, ShaderType)]
pub(crate) struct SpawnTable {
    pub entries: [Vec4; TABLE_VECTORS],
}

/// The table on the GPU: written only when the main world's serial moved on.
#[derive(Resource)]
pub(crate) struct SpawnGpu {
    table: UniformBuffer<SpawnTable>,
    /// The serial of the table held; `None` before the first.
    serial: Option<u64>,
    /// Whether the buffer is behind the value (the next [`prepare_bind_groups`] writes it).
    dirty: bool,
}

impl Default for SpawnGpu {
    fn default() -> Self {
        let mut table = UniformBuffer::from(SpawnTable { entries: [Vec4::ZERO; TABLE_VECTORS] });
        table.set_label(Some("ground_spawn_table"));
        SpawnGpu { table, serial: None, dirty: true }
    }
}

/// The main world's table into the render world's, only when it changed and holds anything.
fn extract_sites(main: Extract<Option<Res<GroundSpawnSites>>>, mut gpu: ResMut<SpawnGpu>) {
    let Some(main) = main.as_deref() else { return };
    if main.count > 0 && gpu.serial != Some(main.serial) {
        gpu.table.set(SpawnTable { entries: *main.vectors });
        gpu.serial = Some(main.serial);
        gpu.dirty = true;
    }
}

#[derive(Resource)]
pub(crate) struct SpawnPipelines {
    layout: BindGroupLayoutDescriptor,
    base: RenderPipelineDescriptor,
    /// By the target's format and its samples.
    ids: HashMap<(TextureFormat, u32), CachedRenderPipelineId>,
    /// The draw's own key in the phase, which keeps one item to a key (as rain_impacts.rs's).
    key: Entity,
}

/// The draw's bindings for a view this frame; absent while it draws nothing.
#[derive(Component)]
pub(crate) struct SpawnBind {
    group: BindGroup,
}

fn init_pipelines(mut commands: Commands, assets: Res<AssetServer>) {
    // ground_spawn.wesl's bindings 0 and 1: the view's uniform and the table, both read in the
    // vertex stage (the fragment stage reads neither; one layout for both keeps it plain).
    let layout = BindGroupLayoutDescriptor::new(
        "ground_spawn_layout",
        &BindGroupLayoutEntries::sequential(ShaderStages::VERTEX_FRAGMENT, (uniform_buffer::<GroundSpawn>(true), uniform_buffer::<SpawnTable>(false))),
    );
    let shader = assets.load("embedded://nvforever/ground_spawn.wesl");
    let base = RenderPipelineDescriptor {
        label: Some("ground_spawn_pipeline".into()),
        layout: vec![layout.clone()],
        vertex: VertexState { shader: shader.clone(), entry_point: Some("ground_spawn_vertex".into()), ..default() },
        fragment: Some(FragmentState { shader, entry_point: Some("ground_spawn_fragment".into()), ..default() }),
        // Tested against the scene's depth (reverse z), never written.
        depth_stencil: Some(DepthStencilState {
            format: CORE_3D_DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(CompareFunction::GreaterEqual),
            stencil: StencilState::default(),
            bias: DepthBiasState::default(),
        }),
        ..default()
    };
    let key = commands.spawn_empty().id();
    commands.insert_resource(SpawnPipelines { layout, base, ids: HashMap::default(), key });
}

/// One draw for each view the sprites are in; none otherwise.
fn queue_spawn(
    draws: Res<DrawFunctions<Transparent3d>>,
    cache: Res<PipelineCache>,
    mut pipelines: ResMut<SpawnPipelines>,
    mut phases: ResMut<ViewSortedRenderPhases<Transparent3d>>,
    views: Query<(Entity, &ExtractedView, &Msaa, &GroundSpawn)>,
) {
    for (entity, view, msaa, spawn) in &views {
        if spawn.count() == 0 {
            continue;
        }
        let Some(phase) = phases.get_mut(&view.retained_view_entity) else { continue };
        let (format, samples) = (view.target_format, msaa.samples());
        let pipeline = match pipelines.ids.get(&(format, samples)) {
            Some(id) => *id,
            None => {
                let mut d = pipelines.base.clone();
                d.multisample.count = samples;
                if let Some(f) = d.fragment.as_mut() {
                    f.targets = vec![Some(ColorTargetState { format, blend: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING), write_mask: ColorWrites::ALL })];
                }
                let id = cache.queue_render_pipeline(d);
                pipelines.ids.insert((format, samples), id);
                id
            }
        };
        phase.add_transient(Transparent3d {
            // At the camera, so its sort key is the bias alone: as if SORT_DISTANCE away.
            sorting_info: TransparentSortingInfo3d::Sorted { mesh_center: view.world_from_view.translation(), depth_bias: -SORT_DISTANCE },
            distance: -SORT_DISTANCE,
            pipeline,
            entity: (entity, MainEntity::from(pipelines.key)),
            draw_function: draws.read().id::<DrawSpawn>(),
            batch_range: 0..1,
            extra_index: PhaseItemExtraIndex::None,
            indexed: false,
        });
    }
}

#[allow(clippy::type_complexity)]
fn prepare_bind_groups(
    mut commands: Commands,
    pipelines: Res<SpawnPipelines>,
    mut gpu: ResMut<SpawnGpu>,
    (cache, device, queue, uniforms): (Res<PipelineCache>, Res<RenderDevice>, Res<RenderQueue>, Res<ComponentUniforms<GroundSpawn>>),
    views: Query<(Entity, &GroundSpawn, Has<SpawnBind>)>,
) {
    // The table: written when it changed, and once at the start.
    if gpu.dirty {
        gpu.table.write_buffer(&device, &queue);
        gpu.dirty = false;
    }
    for (entity, spawn, bound) in &views {
        let (true, Some(uniform), Some(table)) = (spawn.count() > 0, uniforms.uniforms().binding(), gpu.table.binding()) else {
            if bound {
                commands.entity(entity).remove::<SpawnBind>();
            }
            continue;
        };
        let layout = cache.get_bind_group_layout(&pipelines.layout);
        let group = device.create_bind_group("ground_spawn_bind_group", &layout, &BindGroupEntries::sequential((uniform, table)));
        commands.entity(entity).insert(SpawnBind { group });
    }
}

type DrawSpawn = (SetItemPipeline, DrawSpawnQuads);

/// [`VERTS_PER_ENTRY`] vertices pulled by index, an instance an entry of the table.
struct DrawSpawnQuads;

impl RenderCommand<Transparent3d> for DrawSpawnQuads {
    type Param = ();
    type ViewQuery = (Option<&'static SpawnBind>, Option<&'static DynamicUniformIndex<GroundSpawn>>, Option<&'static GroundSpawn>);
    type ItemQuery = ();

    fn render<'w>(
        _: &Transparent3d,
        (bind, index, spawn): ROQueryItem<'w, '_, Self::ViewQuery>,
        _: Option<ROQueryItem<'w, '_, Self::ItemQuery>>,
        _: SystemParamItem<'w, '_, Self::Param>,
        pass: &mut TrackedRenderPass<'w>,
    ) -> RenderCommandResult {
        let (Some(bind), Some(index), Some(spawn)) = (bind, index, spawn) else { return RenderCommandResult::Skip };
        let n = spawn.count();
        if n == 0 {
            return RenderCommandResult::Skip;
        }
        pass.set_bind_group(0, &bind.group, &[index.index()]);
        pass.draw(0..VERTS_PER_ENTRY, 0..n);
        if !DRAWN.swap(true, std::sync::atomic::Ordering::Relaxed) {
            info!("ground spawn: first draw ({n} places)");
        }
        RenderCommandResult::Success
    }
}

/// It has drawn once in this run (its one-time log line).
static DRAWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ground_fx::{dust_target, insect_target, litter_target, Air, Eased, LAWS};
    use crate::ground_probe::{GroundKind, Reading};

    const CALM_NOON: Air = Air { wind: 0.05, sun_elevation: 60.0, fall: 0.0 };
    const WINDY_NOON: Air = Air { wind: 0.7, sun_elevation: 60.0, fall: 0.0 };

    fn ground(kind: GroundKind) -> Reading {
        Reading { kind, ..Reading::NONE }
    }

    /// The sprites a place at the camera's feet draws of `kind` once its strength has settled
    /// on the rule's value `target` (ground_fx.rs's own thresholds).
    fn settled(kind: Kind, target: f32) -> f32 {
        sprite_count(kind, Eased::settle(target, &LAWS[kind.effect() as usize]).strength, 0.0, 1.0)
    }

    fn site(x: f32, strength: f32, seed: u32) -> Site {
        Site { world: Vec3::new(x, 10.0, 0.0), strength, seed, spacing: 192.0 }
    }

    #[test]
    fn each_kind_comes_and_goes_with_its_ground_and_weather() {
        let (meadow, sand, rock) = (ground(GroundKind::Grass), ground(GroundKind::Sand), ground(GroundKind::Rock));
        // Insects: over growth on a warm calm day; none in wind, rain, at night or under cover.
        assert!(settled(Kind::Insects, insect_target(&meadow, &CALM_NOON)) > 0.9 * PER_KIND as f32);
        assert_eq!(settled(Kind::Insects, insect_target(&meadow, &WINDY_NOON)), 0.0);
        assert_eq!(settled(Kind::Insects, insect_target(&meadow, &Air { fall: 0.5, ..CALM_NOON })), 0.0);
        assert_eq!(settled(Kind::Insects, insect_target(&meadow, &Air { sun_elevation: -20.0, ..CALM_NOON })), 0.0);
        assert_eq!(settled(Kind::Insects, insect_target(&Reading { open: 0.0, ..meadow }, &CALM_NOON)), 0.0);
        assert_eq!(settled(Kind::Insects, insect_target(&rock, &CALM_NOON)), 0.0);
        // Litter: off growth when the wind is up; none in calm air, off rock or off wet ground.
        assert!(settled(Kind::Litter, litter_target(&meadow, &WINDY_NOON, 0.5)) > 0.9 * PER_KIND as f32);
        assert_eq!(settled(Kind::Litter, litter_target(&meadow, &CALM_NOON, 0.5)), 0.0);
        assert_eq!(settled(Kind::Litter, litter_target(&rock, &WINDY_NOON, 0.5)), 0.0);
        assert_eq!(settled(Kind::Litter, litter_target(&Reading { wet: 0.7, ..meadow }, &WINDY_NOON, 0.5)), 0.0);
        // Sand: off dry bare ground in wind (the dust's rule); none in calm air, off growth or
        // off wet ground.
        assert!(settled(Kind::Sand, dust_target(&sand, &WINDY_NOON, 0.5)) > 0.9 * PER_KIND as f32);
        assert_eq!(settled(Kind::Sand, dust_target(&sand, &CALM_NOON, 0.5)), 0.0);
        assert_eq!(settled(Kind::Sand, dust_target(&meadow, &WINDY_NOON, 0.5)), 0.0);
        assert_eq!(settled(Kind::Sand, dust_target(&Reading { wet: 1.0, ..sand }, &WINDY_NOON, 0.5)), 0.0);
        // Each kind is its own effect and its own code.
        assert_eq!(Kind::ALL.map(Kind::effect), [Effect::Insects, Effect::Litter, Effect::Dust]);
        for (i, k) in Kind::ALL.into_iter().enumerate() {
            assert_eq!(k as usize, i);
        }
    }

    #[test]
    fn a_place_draws_fewer_sprites_farther_off_and_none_past_its_reach() {
        for kind in Kind::ALL {
            let reach = KIND_REACH[kind as usize];
            assert_eq!(distance_share(kind, 0.0), 1.0);
            assert_eq!(distance_share(kind, reach), 0.0);
            assert_eq!(distance_share(kind, reach + 500.0), 0.0);
            assert_eq!(distance_share(kind, f32::NAN), 0.0);
            let mut last = 1.0;
            for k in 0..=400 {
                let s = distance_share(kind, k as f32 * 10.0);
                assert!((0.0..=1.0).contains(&s) && s <= last + 1e-6, "{kind:?} at {}", k * 10);
                last = s;
            }
            assert_eq!(sprite_count(kind, 1.0, 0.0, 1.0), PER_KIND as f32);
            assert_eq!(sprite_count(kind, 0.0, 0.0, 1.0), 0.0);
            assert_eq!(sprite_count(kind, 1.0, 0.0, 0.0), 0.0, "the gain at nothing");
            assert_eq!(sprite_count(kind, 1.0, 0.0, 2.0), PER_KIND as f32, "never more than a kind's most");
            assert_eq!(sprite_count(kind, f32::NAN, 0.0, f32::NAN), 0.0);
        }
        // Whole within the near ring; a few out in the far ring, where only sand still shows.
        assert_eq!(distance_share(Kind::Sand, NEAR_RING), 1.0);
        assert!((distance_share(Kind::Sand, 2.0 * NEAR_RING) - FEW).abs() < 1e-6);
        assert!((distance_share(Kind::Sand, 2200.0) - FEW).abs() < 1e-6);
        assert_eq!(distance_share(Kind::Insects, 1000.0), 0.0);
        assert!(distance_share(Kind::Insects, 500.0) == 1.0 && distance_share(Kind::Litter, 500.0) == 1.0);
    }

    #[test]
    fn the_sprites_are_capped_however_many_places_ask() {
        // Every probe asking for every kind at its most, at the camera's feet.
        let all = || (0..ENTRY_MOST).map(|i| (Kind::ALL[i % KINDS], site(0.0, 1.0, i as u32)));
        let mut table = GroundSpawnSites::default();
        assert!(table.fill(all(), Vec3::ZERO, 1.0));
        assert_eq!(table.count() as usize, ENTRY_MOST);
        let live: u32 = table.sprites().iter().sum();
        assert!(live as f32 <= SPRITE_CAP, "{live} sprites");
        assert!(live as f32 > 0.75 * SPRITE_CAP, "and the budget is used: {live}");
        for e in (0..ENTRY_MOST).filter_map(|i| table.entry(i)) {
            assert!(e.data.x > 0.0 && e.data.x <= PER_KIND as f32 && (e.data.x / COUNT_STEP).fract() == 0.0);
            assert!(e.data.z <= SEED_MASK as f32 && e.data.z.fract() == 0.0);
        }
        // More places than the table holds: the rest are left out, the cap holds.
        let mut table = GroundSpawnSites::default();
        table.fill(all().chain(all()), Vec3::ZERO, 2.0);
        assert_eq!(table.count() as usize, ENTRY_MOST);
        assert!(table.sprites().iter().sum::<u32>() as f32 <= SPRITE_CAP);
        // While they fit nothing is scaled.
        assert_eq!(budget_scale(100.0, 10), 1.0);
        assert_eq!(budget_scale(0.0, 0), 1.0);
        assert!((budget_scale(4000.0, 48) - 0.5).abs() < 1e-6);
        assert_eq!(stepped(6.12), 6.0);
        assert_eq!(stepped(0.2), 0.0);
        assert_eq!(stepped(f32::NAN), 0.0);
        assert_eq!(stepped(99.0), PER_KIND as f32);
        const { assert!(VERTS_PER_ENTRY == 72 && ENTRY_MOST == 384 && TABLE_VECTORS == 768) };
    }

    #[test]
    fn the_table_is_uploaded_only_when_it_changes() {
        let sites = |strength: f32| [(Kind::Insects, site(0.0, strength, 7)), (Kind::Litter, site(192.0, 1.0, 0xFFFF_FFFF))].into_iter();
        let mut table = GroundSpawnSites::default();
        assert!(!table.fill(std::iter::empty(), Vec3::ZERO, 1.0), "nothing to nothing");
        assert_eq!(table.serial(), 0);
        assert!(table.fill(sites(0.5), Vec3::ZERO, 1.0));
        assert_eq!((table.count(), table.serial()), (2, 1));
        let first = table.entry(0).unwrap();
        assert_eq!(first.place, Vec4::new(0.0, 10.0, 0.0, 192.0));
        assert_eq!(first.data, Vec4::new(6.0, 0.0, 7.0, 0.0));
        assert_eq!(table.entry(1).unwrap().data, Vec4::new(PER_KIND as f32, 1.0, SEED_MASK as f32, 0.0));
        assert_eq!(table.entry(2), None);
        // The same again, and a strength that moved by less than a step: no upload.
        assert!(!table.fill(sites(0.5), Vec3::ZERO, 1.0));
        assert!(!table.fill(sites(0.51), Vec3::ZERO, 1.0));
        assert_eq!(table.serial(), 1);
        // By a step: one upload.
        assert!(table.fill(sites(0.55), Vec3::ZERO, 1.0));
        assert_eq!((table.serial(), table.entry(0).unwrap().data.x), (2, 6.5));
        // A place that stops asking leaves the table; the vectors past the count are zero.
        assert!(table.fill(sites(0.0), Vec3::ZERO, 1.0));
        assert_eq!((table.count(), table.serial()), (1, 3));
        assert_eq!(table.entry(0).unwrap().data.y, 1.0);
        assert!(table.vectors[2..].iter().all(|v| *v == Vec4::ZERO));
        // The camera walking off thins a place by steps, and past its reach it is gone.
        assert!(table.fill(sites(0.0), Vec3::new(192.0 + 1900.0, 0.0, 0.0), 1.0));
        assert!(table.entry(0).unwrap().data.x < PER_KIND as f32 * 0.5);
        assert!(table.fill(sites(0.0), Vec3::new(5000.0, 0.0, 0.0), 1.0));
        assert_eq!(table.count(), 0);
        // Emptied once, then nothing.
        assert!(!table.clear());
        let serial = table.serial();
        table.fill(sites(1.0), Vec3::ZERO, 1.0);
        assert!(table.clear() && !table.clear());
        assert_eq!((table.count(), table.serial()), (0, serial + 2));
        assert!(table.vectors.iter().all(|v| *v == Vec4::ZERO));
        // A broken place is left out.
        let broken = [(Kind::Sand, Site { world: Vec3::new(f32::NAN, 0.0, 0.0), strength: 1.0, seed: 1, spacing: 192.0 })];
        assert!(!table.fill(broken.into_iter(), Vec3::ZERO, 1.0));
    }

    #[test]
    fn the_light_is_dark_at_night_and_never_over_the_days() {
        let fog = Vec3::new(0.6, 0.55, 0.5);
        let day = sprite_light(fog, 1.0, 60.0);
        let night = sprite_light(fog, 1.0, -30.0);
        assert!((day - fog).abs().max_element() < 1e-6);
        assert!((night - fog * NIGHT_SHARE).abs().max_element() < 1e-6);
        let mut last = 0.0;
        for deg in -90..=90 {
            let l = sprite_light(fog, 0.9, deg as f32).x;
            assert!(l >= last - 1e-6 && l <= fog.x, "{deg}");
            last = l;
        }
        assert_eq!(sprite_light(Vec3::splat(f32::NAN), 1.0, 10.0), Vec3::ZERO);
        assert_eq!(sprite_light(-fog, 1.0, 10.0), Vec3::ZERO);
        assert_eq!(sprite_light(fog, 1.0, f32::NAN), fog * NIGHT_SHARE);
    }

    #[test]
    fn the_aid_reads_off_and_log() {
        assert_eq!(parse_aid(None), Aid::None);
        assert_eq!(parse_aid(Some("0")), Aid::Off);
        assert_eq!(parse_aid(Some(" OFF ")), Aid::Off);
        assert_eq!(parse_aid(Some("log")), Aid::Log);
        assert_eq!(parse_aid(Some("1")), Aid::None);
    }

    /// The uniform's fields, in order, as ground_spawn.wesl declares `Spawn`, the table and the
    /// constants the CPU side shares with it.
    #[test]
    fn the_shader_holds_the_uniform_and_the_constants_as_the_cpu_side_has_them() {
        let source = include_str!("ground_spawn.wesl").replace("\r\n", "\n");
        let start = source.find("struct Spawn {").expect("struct Spawn");
        let end = start + source[start..].find("\n}").expect("the struct's end");
        let fields: Vec<&str> = source[start..end].lines().skip(1).map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("//")).collect();
        let names = ["origin", "right", "up", "clock", "wind", "gust", "view", "light", "fog_colour", "fog", "local_info"];
        let mut expected = vec!["clip_from_local: mat4x4<f32>,".to_string()];
        expected.extend(names.iter().map(|n| format!("{n}: vec4<f32>,")));
        expected.push("local: array<vec4<f32>, 16>,".into());
        assert_eq!(fields, expected);
        assert_eq!(GroundSpawn::min_size().get(), 64 + names.len() as u64 * 16 + 16 * 16);
        assert_eq!(SpawnTable::min_size().get(), TABLE_VECTORS as u64 * 16);
        assert!(source.contains(&format!("entries: array<vec4<f32>, {TABLE_VECTORS}>,")));
        assert!(source.contains(&format!("const ENTRIES: u32 = {ENTRY_MOST}u;")));
        assert!(source.contains(&format!("const PER_KIND: u32 = {PER_KIND}u;")));
        for (name, kind) in [("KIND_INSECT", Kind::Insects), ("KIND_LITTER", Kind::Litter), ("KIND_SAND", Kind::Sand)] {
            assert!(source.contains(&format!("const {name}: u32 = {}u;", kind as u32)), "{name}");
        }
        for (name, kind) in [("LIFE_INSECT", Kind::Insects), ("LIFE_LITTER", Kind::Litter), ("LIFE_SAND", Kind::Sand)] {
            let life = LIFE[kind as usize];
            assert!(source.contains(&format!("const {name}: f32 = {life:?};")), "{name}");
            // The shortest life a sprite draws still fits the wrap many times over.
            assert!((CLOCK_WRAP as f32 / (life * 1.3)).round() >= 1.0);
        }
        // The insects' heights, as the module notes give them.
        assert!(source.contains("const INSECT_LOW: f32 = 20.0;") && source.contains("const INSECT_HIGH: f32 = 120.0;"));
        // The bindings and the entries.
        assert!(source.contains("@group(0) @binding(0) var<uniform> spawn: Spawn;"));
        assert!(source.contains("@group(0) @binding(1) var<uniform> table: Table;"));
        assert!(source.contains("fn ground_spawn_vertex(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> SpawnOut"));
        assert!(source.contains("fn ground_spawn_fragment(in: SpawnOut) -> @location(0) vec4<f32>"));
        // The wind: the shared gust field and the local wind's table, one test without a source.
        assert!(source.contains("import nvforever::wind_field::nvf_wind_gust;") && source.contains("import nvforever::wind_field::nvf_local_wind_air;"));
        assert!(source.contains("if spawn.local_info.x > 0.0 {\n        air = nvf_local_wind_air(spawn.local_info, spawn.local, "));
        // The hash is the impacts' (a PCG), and the life fits the wrap a whole number of times.
        assert!(source.contains("let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;"));
        assert!(source.contains("let lives = max(round(wrap / life), 1.0);"));
        // No texture, no storage buffer; under MSAA the shape is clamped at the quad's edge.
        assert!(!source.contains("textureSample") && !source.contains("textureLoad") && !source.contains("var<storage"));
        assert!(source.contains("@interpolate(perspective, centroid) at"));
        assert!(source.contains("return in.colour * clamp(v, 0.0, 1.0);"));
        // Between the impacts and the near streaks.
        const { assert!(SORT_DISTANCE < crate::rain_impacts::SORT_DISTANCE && SORT_DISTANCE > crate::rain_streaks::SORT_DISTANCE) };
    }

    /// ground_spawn.wesl composed as Bevy composes it (its wind_field.wesl imports resolved)
    /// validates with naga and binds what the layout has (rain_impacts.rs's method).
    #[test]
    fn the_shader_composes_and_validates() {
        use crate::mesh_blend_shader_tests::{compose, vendored_modules};
        let mut modules = vendored_modules();
        for (name, source) in [("nvforever/ground_spawn", include_str!("ground_spawn.wesl")), ("nvforever/wind_field", include_str!("wind_field.wesl"))] {
            modules.push((format!("embedded://{name}.wesl"), source.into()));
        }
        let source = compose(&modules, "embedded://nvforever/ground_spawn.wesl", &[]);
        let module = wgpu::naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
        for entry in ["ground_spawn_vertex", "ground_spawn_fragment"] {
            assert!(module.entry_points.iter().any(|e| e.name == entry), "{entry}");
        }
        wgpu::naga::valid::Validator::new(wgpu::naga::valid::ValidationFlags::all(), wgpu::naga::valid::Capabilities::empty()).validate(&module).unwrap_or_else(|e| panic!("{e:?}"));
        let bound: std::collections::BTreeSet<_> = module.global_variables.iter().filter_map(|(_, v)| v.binding.as_ref().map(|b| (b.group, b.binding))).collect();
        assert_eq!(bound, (0..2).map(|b| (0, b)).collect());
    }
}
