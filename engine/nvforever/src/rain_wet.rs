//! Wet ground in the rain (`graphics.rs` switch `advanced-weather`; docs/design/weather-wind.md
//! §4 "Wet ground"). An engineering choice of NVForever's own, not a fact about the original
//! game, and never used to explain a difference from it [design].
//!
//! - **How wet** ([`RainWetness`]): two stores, kept apart from the rain falling now. The
//!   surface film wets in tens of seconds ([`FILM_WET_SECS`]) and dries over a few minutes
//!   ([`FILM_DRY_SECS`]); standing water fills only as the film is soaked, more slowly
//!   ([`WATER_FILL_SECS`]), and drains more slowly still ([`WATER_DRAIN_SECS`]), so puddles
//!   outlast the dark film. A thunderstorm (`WindState::storm`) wets and fills faster
//!   ([`STORM_GAIN`]). Each store follows `dW/dt = a (1 − W) − b W` (the wetting rate a, the
//!   drying rate b; Codex's rain brief §D proposes this form), stepped exactly for the frame's
//!   rates ([`relax`]), so the result does not depend on the frame rate.
//! - **Kept, reset, off**: indoors (an interior, or the sky's interior lighting) the stores
//!   hold, neither wetting nor drying, and nothing is drawn; back out through a door they go on.
//!   Game time skipped in one frame (a wait, a sleep: `SkyState::clock_hours` moving on by
//!   [`JUMP_FROM_HOURS`] or more, from the same clock source) is taken in one exact step at
//!   the game's time scale ([`skipped_secs`]), with the rain at its end; skipped indoors, it is
//!   kept and taken at the first step outdoors. A load's clock is another source: no jump.
//!   A travel that stays outdoors (fast travel, a load), or another worldspace, starts dry
//!   ([`PlaceTrack`]; the physics world's travel count and worldspace, as rain_cover.rs keys its
//!   squares, but a trip through an interior is not a new world). Advanced weather off: both are
//!   0 and no draw is queued.
//! - **Where in the frame** [design]: one full-screen draw in the main camera's transmissive
//!   phase, the first of the items that read Bevy's copy of the opaque picture (the view
//!   transmission texture, made after the opaque world and its bed decals, nif_material.rs
//!   `TransmissionAnchor`): so after the world and its decals, before the water (which replaces
//!   what lies under it, and refracts the dry copy), the sky's parts, the distant rain, the
//!   streaks and every blended draw. It reads the depth prepass and the copy, and writes the
//!   pixel again where it changes it (no blend; elsewhere it discards). The copy lets it see
//!   each pixel's brightness, which a blend alone cannot: glows and bright pixels are left
//!   alone, already dark ones darken less.
//! - **Vegetation is not wetted here** (phase 4) [design: an NVForever adaptation]: trees, leaf
//!   cards, billboards and grass take their own wet look per plant (veg_wet.rs: read at the root,
//!   stable as a card sways) and, while the vegetation map is on, write a mark into the colour
//!   target's alpha in the main pass (veg_wet.wesl `VEG_WET_MARK`, 253/255; every other opaque
//!   surface writes 1). The draw reads it from the copy (`wet_owned`), before any cover path, and
//!   leaves an owned pixel alone: no darkening or sheen twice, with Screen-space
//!   reflections off or on (the surface buffer is not needed). Chosen over a new prepass target
//!   (a channel on every opaque pipeline, its memory and bandwidth) and over leaving the darkening
//!   to this draw (per pixel, so a swaying card's edge would flicker across shelter edges).
//!   Placed plants drawn through the NIF material write no mark and are wetted here as before.
//!   **One owner a pixel** (phase 4 reviews): one mark for every owner, 253/255, written by
//!   vegetation (veg_wet.wesl `VEG_WET_MARK`) and by a tracked actor's lit solid shapes
//!   (nif_material.wesl `NVF_WET_ACTOR_MARK`, the same value, written with Advanced weather on
//!   whether the actor's slot is dry or wet: actor_wet.rs wets them, so the composite must not wet
//!   them again), so a pixel half actor and half plant stays owned. It is read as a narrow band
//!   about the mark (rain_wet.wesl `wet_owned`, 252.75/255 to 253.5/255) and whole or not at all: a
//!   multisampled pixel resolves to the mean of its samples, so one with more than three quarters
//!   of its samples owned reads as owned (exactly three quarters: either way, by the target's
//!   rounding), one with half or less as not (it falls to the composite: an
//!   owner's part wet twice on an edge pixel, the safe side), and every alpha outside the band (1,
//!   the Pip-Boy screen's 0.25, the skin split's -1, a coverage edge) is no mark. With alpha to
//!   coverage (`SOFT_EDGES`, `GRASS_COVERAGE`) a mark cannot survive a partial edge's resolve, so a
//!   fragment owns its pixel only from 0.96 of coverage (then it writes its mark and takes its own
//!   look); a partial edge keeps its coverage, takes no look of its own and is wetted here. Every
//!   other coverage from 0.96 is written whole while the composite may draw (trees and grass: the
//!   vegetation map on; the NIF material, which has no such flag in the frame's globals: Advanced
//!   weather on, a stated change of at most 4 % coverage on those edges in dry weather), so no
//!   resolved mix of an edge with the ground falls in the band at 2 or 4 samples; at 8 samples one
//!   surviving sample of an edge between about 0.92 and 0.95 of coverage with seven of the ground
//!   does, and that edge pixel skips the composite (tests `a_coverage_edge_never_reads_as_a_mark`,
//!   which enumerate the sample splits).
//! - **Stated limits** [design]: skin pixels are still wetted by the composite on top of their own
//!   look, because the screen-space skin pass rewrites the alpha after the opaque pass, so no mark
//!   survives on skin. The puddles' rings take the rain at the camera (`local_rate`), so a puddle
//!   seen across a storm front ripples as the camera's side of the front does.
//! - **Second surfaces** (rain_cover/deep.rs): a place a second level's height under its known
//!   top takes the level-aware paths for its film, and a lower floor the cover measured receives
//!   puddles where the slant carries the rain in under the rim (rain_wet.wesl `LEVEL_UNDER`).
//! - **The look** (rain_wet.wesl) [design; concepts from Lagarde, "Water drop 2b" (puddles that
//!   fill, ripples) and "3a/3b" (wet surfaces: porous albedo darkens, a water film's Fresnel
//!   sheen, roughness), and Weick and Zhou, Far Cry 6 (exposure, darkening by porosity apart from
//!   the gloss, porosity from the existing gloss, slides 36-37; wet spots, slide 56; puddle masks
//!   filled from their middle, slide 57); no code or numbers taken]: the surface's slope from
//!   the depth of its neighbours (silhouettes left alone); how wet: the ground's own history on
//!   the topmost surface near the camera (rain_ground.rs), else the film times its exposure to
//!   the rain (the cover grid, `nvforever::rain_cover`), shown first as irregular spots, times how
//!   much a face of that slope holds; darker by that times the material's porosity; a capped
//!   Fresnel sheen of the sky's colour, rougher on steep faces, stronger on sealed surfaces,
//!   weaker on metal; puddles on nearly flat ground that is the topmost surface, from
//!   world-anchored noise filled from its peaks as the water stands (`nvforever::rain_puddle`).
//!   The fog the world shaders drew is taken off and put back.
//! - **The puddles' water** (rain_optics.rs, `nvforever::rain_optics`): its slope from the rings
//!   of the rain falling at the place (the falling rain times the place's exposure, so never
//!   under a roof) and the wind's ripples; what it reflects from a short trace of the picture
//!   where the puddle's weight times its Fresnel share is worth it, else the fallback below. The player's
//!   footsteps in puddles add their own rings (puddle_step.rs: a few recent steps in the uniform,
//!   their rings in closed form, `nvforever::rain_puddle` `wet_step_rings`), on puddle pixels only.
//! - **What is reflected where no trace stands** (phase 4; rain_wet.wesl `wet_fallback`) [design;
//!   after Weick and Zhou, "Simulating Tropical Weather in Far Cry 6", GDC 2022, slides 69, 110
//!   and 112 / guide sections 26, 47, 48 and 49; no code or numbers taken]. Before: the film
//!   reflected the fog colour alone (darker in a storm, a flash added); a puddle the trace, else the
//!   view's cube as it was last filled or captured (a clear dome under storm clouds, no flash), else
//!   that colour; no lamp showed in either. After, for the film and for what a puddle's trace leaves,
//!   in one function:
//!   - *the weather's sky*: the cube ([`WetCube`], trusted again only after a cut settles,
//!     `CubeGuard`) read at the surface's roughness's mip, as the forward shading reads it (a rough
//!     film blurrier, a puddle sharp), its sky part (by the reflected way's elevation) drawn toward
//!     the weather's sky colour by how overcast it is ([`overcast_share`]); without a cube that
//!     colour. The talk relights stored captures (albedo, normal, depth) face by face and composes
//!     a new sky into them (guide 48); here the cube may be the synthetic sky-and-room cube (no
//!     clouds; refilled at most four times a second) or the scene cube (captured on a move or a
//!     change of light), and neither keeps relightable data, so the cheapest equivalent is to
//!     compose its sky part toward the weather's sky in the composite itself: no capture, no pass,
//!     no target, one cube read a pixel. A mix and not a ratio: an overcast sky has no sun lobe
//!     left to scale. The ground part of the cube is left as lit.
//!   - *the picture's far field* (guide 47, relighting what screen-space reflection misses): what
//!     the view shows along the reflected way where that lies far (FAR_FROM times the surface's
//!     distance: little parallax), one depth and one copy read. On smooth water it is the
//!     reflection itself (distant hills, the sky dome), faded at the picture's edge as the trace is;
//!     everywhere its brightness is carried onto the cube and the sky colour (a gain within
//!     GAIN_LEAST..GAIN_MOST, carried up to half a picture past the edge from the edge's own pixel),
//!     so where the trace or the far field gives out the rest meets it at the same brightness: no
//!     bright seam at the picture's edge. Not around a near occluder (the player): there the far
//!     field fails its distance test and the cube stands as relit.
//!   - *the flash* (`SkyState::flash`, the value the clouds' flash reads) added to the sky part of
//!     the cube and the sky colour, which lack it (the picture already holds it as lit). This pass
//!     keeps no history, so a flash never trails.
//!   - *shelter*: the cover grid's exposure as the composite already has it keeps
//!     SHELTER_SKY_KEEP..1 of the sky reflection, the rest the surface's own lit colour: under an
//!     awning less sky, never black. The diffuse darkening is untouched by any of this.
//!   - *the lamps* (rain_light.rs's table, bound here read-only): on puddles from LAMP_POOL_FROM and
//!     strong film, at most LAMP_EVAL lights in range a pixel in the table's order, a GGX glint each
//!     at the water's (rippled) normal, bounded; they stretch into streaks at a grazing look, break
//!     up on ripples, and are weighed by neither the sky nor the shelter (guide 26: local light is
//!     its own). Night only, as the table's lights are weighed by daylight already.
//! - **Materials** [design]: a full-screen pass at this point of the frame can read the depth
//!   prepass, the picture's copy and, only where the Screen-space reflections row (or its
//!   developer aid) has put it on, the thin surface buffer (surface_buffer.rs: the perceptual
//!   roughness and the specular weight an authored material shaded with; 0 under the landscape
//!   and everything else). No normal or deferred prepass and no stencil exist on the world
//!   camera. Where the buffer has data: porosity from the roughness (sealed below
//!   `SEALED_ROUGH`, porous from `POROUS_ROUGH`), metal from the specular weight above a
//!   dielectric's; metal never darkens. Else, on a face up on the cover grid's top surface, the
//!   class the cover's ray hit there (rain_wet.wesl `wet_cover_class`: rain_cover.rs `Surface`,
//!   soil, hard or metal from the Havok material; the place read wanders with the world noise so
//!   no grid squares show). Elsewhere (every preset's default): a guess from the
//!   picture, bounded to `GUESS_LEAST`..1 of the full darkening: a saturated pixel (over the sky
//!   light's tint) is porous, a neutral one partly, a neutral highlight less. It is a guess: a
//!   grey soil darkens less than it should, a bare metal more.
//! - **Beyond the cover grid** (some 1,500 units out, or a square not sampled yet): the
//!   exposure is not known. A face there is taken as [`UNKNOWN_OPEN`] open, so the wet land does
//!   not end at a ring about the camera; a distant porch roof's underside is upright or facing
//!   down and holds little film anyway. Where the wind-aligned layer holds a measured line over
//!   such a square, the line's answer counts as far as it holds and [`UNKNOWN_OPEN`] only for the
//!   rest (rain_cover.rs `Exposure::share`: the part not known counted once). Puddles form only
//!   where the grid knows the ground is the topmost surface, and fade out by [`PUDDLE_FAR`],
//!   inside the grid.
//! - **The ground map's layer** (rain_ground.rs): the map stands in whole on its own surface
//!   (within `LAYER_NEAR` of the cover grid's top); in the fade band beyond, its share is scaled
//!   by the place's own exposure (the film) and its own receiver test (the puddles), so a covered
//!   floor a low platform's height under a wet top stays dry (rain_ground.rs `yielded`).
//! - **Both looks**: the target holds linear light in both (in the original look, display
//!   values the tonemapper shows as they are); the darkening is a factor on linear light in both,
//!   the sheen and the fog are mixed in the fog's blend space (display values where the game's
//!   fog blends in them), as rain_haze.rs mixes.
//!
//! Test aids `NVF_RAIN_WET` (words joined by commas): `0` off (no draw, both stores 0), `full`
//! starts fully wet (and again after each reset); the views `class` (the material: known metal
//! magenta, known sealed cyan to porous orange, the cover grid's class violet for metal and
//! grey-blue to brown, a guess grey-green to yellow, left alone white), `film` (r the film shown,
//! g the ground map's share, b the weather-wide share times its exposure), `water` (r the level,
//! g the puddle, b the map's share) and `reflect` (on puddles, the reflection's sources: green the
//! trace's share, yellow the far field's, blue the cube's (magenta as far as the far field's
//! brightness is carried onto it), red the sky colour's; a lamp's glint whitens it). Log lines: `rain wet:
//! film F, water W` when either changes by a tenth, `rain wet: reset (...)`, `rain wet: off
//! (...)`, `rain wet: N s of skipped time in one step`, `rain wet: first draw (...)` once.
//!
//! Cost [design, counted in rain_wet.wesl's notes, not measured]: on the pixels drawn, five depth
//! reads, the copy's, one of the cover grid's top and one filtered read of the ground map; where
//! the map does not stand for the place, the cover grid's exposure paths (a dozen reads straight
//! down, up to 20 on a coarse slanted path and 46 on a fine one: 110 at the very worst); the spots' noise
//! (eight hashes); with the surface buffer bound, one or two of its reads; the puddles' noise
//! within [`PUDDLE_FAR`], with the receiver's two paths only off the map (or in its layer's fade
//! band); beyond the grid the layer's line (one read with no layer, else two to six); on puddle pixels the
//! water's slope (rain_optics.rs's cost; one more cover path on the map) and, where it is worth
//! it, the trace (8 to 20 depth reads, one to five of the copy). The fallback (phase 4) on puddle
//! pixels and film with a sheen: one depth and one copy read, one cube read; the lamps while the
//! table holds lights, on puddles and strong film: at most 25 texels of the table. The sky, the
//! fog's far land and the dry stay at one depth read. Second play test [counted from the code,
//! not measured]: the smooth top (rain_wet.wesl `wet_top`) reads 4 cover texels where 1 was read,
//! on pixels the ground map reaches or flat ground within [`PUDDLE_FAR`]; the shore
//! (rain_puddle.wesl `wet_puddle_shore`) adds the noise's slope (arithmetic only) and two grain
//! noises (eight hashes) on puddle candidates; the wind's ripples (rain_optics.rs) one patch noise
//! and one breaking noise a family (four hashes each) on puddle pixels with wind.
//!
//! - **No drops or beads here** (second play test) [design]: the composite once drew resting drops
//!   and running beads on faces it judged non-porous. The judgement by the cover grid let walls
//!   under a metal roof qualify, and they drew columns of dashes down tall walls seen through
//!   rain; its discard also kept every pixel within 30 m alive. Every placed static shape wets in
//!   its own material (prop_wet.rs), so the composite keeps to film, puddles and reflections, at
//!   the per-pixel cost it had before the drops.
//! - **The shoreline** (second play test: hard edges) [design]: before, a puddle's shore was 0.03
//!   of noise (some 7 to 20 units near, a single pixel far off), its level stepped along the cover
//!   grid's 32-unit sub-squares (the nearest one's top chose the map's layer) and its mask was cut
//!   along terrain triangles (the depth normal's flatness). After, the shore is a signed distance
//!   in units, 16 wide (at least 2.5 pixels), moved by world grain at 40 and 12 units and by the
//!   surface's shade; the layer and the flatness come from the four nearest tops, bilinearly
//!   (`wet_top`), so they fade over a sub-square; ground short of level draws the shore in.

use crate::fly::FlyCam;
use crate::sky::SkyState;
use bevy::camera::MainPassResolutionOverride;
use bevy::render::camera::TemporalJitter;
use bevy::core_pipeline::core_3d::{TransparentSortingInfo3d, CORE_3D_DEPTH_FORMAT};
use bevy::core_pipeline::prepass::ViewPrepassTextures;
use bevy::core_pipeline::FullscreenShader;
use bevy::ecs::query::ROQueryItem;
use bevy::ecs::system::SystemParamItem;
use bevy::pbr::{DistanceFog, ScreenSpaceTransmission, Transmissive3d, ViewTransmissionTexture};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::extract_component::{ComponentUniforms, DynamicUniformIndex, ExtractComponent, ExtractComponentPlugin, UniformComponentPlugin};
use bevy::render::render_phase::{AddRenderCommand, DrawFunctions, PhaseItemExtraIndex, RenderCommand, RenderCommandResult, SetItemPipeline, TrackedRenderPass, ViewSortedRenderPhases};
use bevy::asset::{load_internal_asset, uuid_handle};
use bevy::core_pipeline::core_3d::NvfSurfaceBuffer;
use crate::rain_optics::{CubeGuard, EnvCube};
use bevy::light::EnvironmentMapLight;
use bevy::render::camera::ExtractedCamera;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{sampler, texture_2d, texture_cube, texture_depth_2d, texture_depth_2d_multisampled, uniform_buffer};
use bevy::render::sync_world::RenderEntity;
use bevy::render::texture::{FallbackImage, GpuImage};
use bevy::render::{Extract, ExtractSchedule};
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, CachedRenderPipelineId, ColorTargetState, ColorWrites, CompareFunction, DepthBiasState,
    DepthStencilState, Extent3d, FragmentState, PipelineCache, RenderPipelineDescriptor, SamplerBindingType, ShaderStages, ShaderType, StencilState, TextureDataOrder,
    TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType, TextureUsages, TextureView, TextureViewDescriptor,
};
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::sync_world::MainEntity;
use bevy::render::view::ExtractedView;
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};
use nvf_play::phys::cells::Space;
use nvf_play::phys::PhysState;

/// Seconds for the film to come within 1/e of soaked at full rain, and of dry once the rain has
/// stopped [design: wet in tens of seconds, dry over a few minutes].
pub const FILM_WET_SECS: f32 = 20.0;
pub const FILM_DRY_SECS: f32 = 90.0;
/// The same for standing water: filling at full rain on a soaked film, and draining [design:
/// slower both ways than the film].
pub const WATER_FILL_SECS: f32 = 180.0;
pub const WATER_DRAIN_SECS: f32 = 420.0;
/// A full thunderstorm wets and fills this much faster (1 + gain) [design].
pub const STORM_GAIN: f32 = 1.0;
/// Below this in both stores nothing is drawn [design].
pub const SHOWN: f32 = 0.005;
/// The exposure taken where the cover grid knows nothing (rain_wet.wesl `UNKNOWN_OPEN`, and the
/// ground's map, rain_ground.rs) [design].
pub const UNKNOWN_OPEN: f32 = 0.8;
/// Game time skipped in one frame counts from this many game hours (a wait or a sleep; as the
/// clouds count one, cloud_archetypes.rs), and at most this many are taken [design: a month dries
/// or soaks anything].
pub const JUMP_FROM_HOURS: f64 = 0.05;
pub const JUMP_MOST_HOURS: f64 = 24.0 * 30.0;
/// The film's and the water's share of the full darkening a guessed material never falls below
/// (rain_wet.wesl `GUESS_GREY` times one less `GUESS_SHINE_CUT`) [design].
#[cfg(test)]
pub const GUESS_LEAST: f32 = 0.7 * (1.0 - 0.6);
/// No puddle beyond this many units from the camera (rain_wet.wesl `PUDDLE_FAR`) [design: within
/// the cover grid's reach].
#[cfg(test)]
pub const PUDDLE_FAR: f32 = 1300.0;
/// The puddles' noise level filled to when dry and at full water (rain_puddle.wesl) [design].
#[cfg(test)]
pub const PUDDLE_EMPTY: f32 = 1.02;
#[cfg(test)]
pub const PUDDLE_FULL: f32 = 0.56;
/// The sheen's and a puddle's reflection's caps, the albedo factor's loss (rain_wet.wesl)
/// [design: nothing becomes a mirror].
#[cfg(test)]
pub const SHEEN_MOST: f32 = 0.3;
#[cfg(test)]
pub const PUDDLE_REFLECT_MOST: f32 = 0.5;
#[cfg(test)]
pub const DARKEN: f32 = 0.4;
/// The seconds the shader's clock wraps at: a whole number of the water's ring periods and beats
/// (rain_optics.rs tests it).
pub const CLOCK_WRAP: f64 = 1024.0;
/// The draw's place among the transmissive phase's readers: first, before the water (sorted
/// ascending by view distance plus bias; as if this far behind the camera) [design].
pub(crate) const SORT_BIAS: f32 = -1.0e9;
/// The spots' share of the threshold (rain_wet.wesl `SPOT`) [design].
#[cfg(test)]
pub const SPOT: f32 = 0.45;

/// rain_puddle.wesl, imported as `nvforever::rain_puddle` (by the wet ground; bindingless, so the
/// impacts may ask where puddles stand).
const PUDDLE_SHADER: Handle<Shader> = uuid_handle!("3d7e9b12-6a4c-4f8e-9c21-5b0a7d4e8f63");

/// How wet the world about the player is (module notes).
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq)]
pub struct RainWetness {
    /// The surface film 0..1: darkening and sheen.
    pub film: f32,
    /// Standing water 0..1: puddles.
    pub water: f32,
}

impl RainWetness {
    pub const DRY: RainWetness = RainWetness { film: 0.0, water: 0.0 };
    pub const FULL: RainWetness = RainWetness { film: 1.0, water: 1.0 };

    /// `dt` seconds on with `rain` (0..1, falling now) and `storm` (0..1) held.
    pub fn step(self, rain: f32, storm: f32, dt: f32) -> RainWetness {
        let unit = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        let (rain, storm) = (unit(rain), unit(storm));
        let gain = 1.0 + STORM_GAIN * storm;
        let (film, mean) = relax(unit(self.film), rain * gain / FILM_WET_SECS, (1.0 - rain) / FILM_DRY_SECS, dt);
        // Water fills by how soaked the film was over the step (its mean, exact for the step).
        let (water, _) = relax(unit(self.water), rain * gain * mean / WATER_FILL_SECS, (1.0 - rain) / WATER_DRAIN_SECS, dt);
        RainWetness { film, water }
    }

    /// Whether there is anything to draw.
    pub fn shows(&self) -> bool {
        self.film > SHOWN || self.water > SHOWN
    }
}

/// One exact step of `dW/dt = a (1 − W) − b W` over `dt` with `a`, `b` held: the new `W` and its
/// mean over the step, both within 0..1. Rates or a time not finite, or not positive, leave `W`.
pub fn relax(w: f32, a: f32, b: f32, dt: f32) -> (f32, f32) {
    let w = if w.is_finite() { w.clamp(0.0, 1.0) } else { 0.0 };
    let (a, b) = (if a.is_finite() { a.max(0.0) } else { 0.0 }, if b.is_finite() { b.max(0.0) } else { 0.0 });
    let k = a + b;
    if !dt.is_finite() || dt <= 0.0 || k <= 0.0 {
        return (w, w);
    }
    let goal = a / k;
    let kt = f64::from(k) * f64::from(dt);
    let decay = (-kt).exp();
    // (1 − e^−kt) / kt, which goes to 1 as kt does.
    let share = if kt < 1.0e-6 { 1.0 - kt * 0.5 } else { (1.0 - decay) / kt };
    let (goal, w64) = (f64::from(goal), f64::from(w));
    let next = goal + (w64 - goal) * decay;
    let mean = goal + (w64 - goal) * share;
    (next.clamp(0.0, 1.0) as f32, mean.clamp(0.0, 1.0) as f32)
}

/// Where the player is, as the stores care: outdoors or not, the worldspace, the physics
/// world's travel count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub outdoors: bool,
    pub worldspace: u32,
    pub travel: u64,
}

/// Tells a new world (start dry) from a trip indoors and back (go on) [design].
#[derive(Clone, Copy, Debug, Default)]
pub struct PlaceTrack {
    /// The last place outdoors: its worldspace and travel count.
    last: Option<(u32, u64)>,
    /// Indoors since then.
    inside: bool,
}

impl PlaceTrack {
    /// Whether `place` begins another world: outdoors in another worldspace, or after a travel
    /// that never went indoors. Indoors is never one.
    pub fn moved(&mut self, place: Place) -> bool {
        if !place.outdoors {
            self.inside = true;
            return false;
        }
        let moved = self.last.is_some_and(|(worldspace, travel)| worldspace != place.worldspace || (travel != place.travel && !self.inside));
        self.last = Some((place.worldspace, place.travel));
        self.inside = false;
        moved
    }
}

/// The test aid `NVF_RAIN_WET`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aid {
    None,
    Off,
    Full,
}

/// The words of the aid's value, lower case.
fn aid_words(value: Option<&str>) -> Vec<String> {
    value.map_or_else(Vec::new, |v| v.split([',', '+']).map(|w| w.trim().to_ascii_lowercase()).filter(|w| !w.is_empty()).collect())
}

pub fn parse_aid(value: Option<&str>) -> Aid {
    let words = aid_words(value);
    if words.iter().any(|w| w == "0" || w == "off") {
        Aid::Off
    } else if words.iter().any(|w| w == "full") {
        Aid::Full
    } else {
        Aid::None
    }
}

/// The aid's test view: what the draw shows instead of the wet picture (module notes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Class,
    Film,
    Water,
    Reflect,
}

impl View {
    /// rain_wet.wesl `look.x`.
    pub fn code(self) -> f32 {
        match self {
            View::Class => 1.0,
            View::Film => 2.0,
            View::Water => 3.0,
            View::Reflect => 4.0,
        }
    }
}

pub fn parse_view(value: Option<&str>) -> Option<View> {
    aid_words(value).iter().find_map(|w| match w.as_str() {
        "class" => Some(View::Class),
        "film" => Some(View::Film),
        "water" => Some(View::Water),
        "reflect" => Some(View::Reflect),
        _ => None,
    })
}

static AID: std::sync::LazyLock<Aid> = std::sync::LazyLock::new(|| parse_aid(std::env::var("NVF_RAIN_WET").ok().as_deref()));
static VIEW: std::sync::LazyLock<Option<View>> = std::sync::LazyLock::new(|| parse_view(std::env::var("NVF_RAIN_WET").ok().as_deref()));

/// Real seconds of game time skipped between two readings of the game clock (`SkyState`
/// `clock_source`, `clock_hours`) a frame of `dt` seconds apart: none from another source (a
/// load, the first reading), for less than [`JUMP_FROM_HOURS`], or a clock set back; else the
/// hours (at most [`JUMP_MOST_HOURS`]) at the game's time scale less the frame's own seconds.
pub fn skipped_secs(prev: Option<(Option<u64>, f64)>, now: (Option<u64>, f64), dt: f32) -> f32 {
    let Some((source, hours)) = prev else { return 0.0 };
    let ahead = now.1 - hours;
    if source != now.0 || !ahead.is_finite() || ahead < JUMP_FROM_HOURS {
        return 0.0;
    }
    let dt = if dt.is_finite() { f64::from(dt.max(0.0)) } else { 0.0 };
    (ahead.min(JUMP_MOST_HOURS) * crate::cloud_archetypes::GAME_HOUR_TO_CLOUD_SECS - dt).max(0.0) as f32
}

/// What [`integrate`] did to the stores this frame, for the ground's map (rain_ground.rs), which
/// follows the same turns: the same reset, hold, off, and the same seconds.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct WetTurn(pub Turn);

impl Default for WetTurn {
    fn default() -> Self {
        WetTurn(Turn::Off)
    }
}

/// What the stores do this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Turn {
    /// Advanced weather off or the aid's off: both 0.
    Off,
    /// Another world: dry (full under the aid's `full`).
    Reset,
    /// Indoors: as they are.
    Hold,
    /// Outdoors: rain, storm, seconds.
    Step(f32, f32, f32),
}

/// The stores after `turn`.
pub fn apply(w: RainWetness, turn: Turn, aid: Aid) -> RainWetness {
    match turn {
        Turn::Off => RainWetness::DRY,
        Turn::Reset if aid == Aid::Full => RainWetness::FULL,
        Turn::Reset => RainWetness::DRY,
        Turn::Hold => w,
        Turn::Step(rain, storm, dt) => w.step(rain, storm, dt),
    }
}

/// The wetness on a camera, kept up to date by [`follow_camera`] (rain_wet.wesl `Wet`, the same
/// fields in the same order).
#[derive(Component, ExtractComponent, Clone, Copy, Default, ShaderType)]
#[extract_app(bevy::render::RenderApp)]
pub struct RainWet {
    /// xyz: the camera's right in the world; w: the projection's x scale.
    pub view_x: Vec4,
    /// xyz: the camera's up; w: the projection's y scale.
    pub view_y: Vec4,
    /// xyz: the camera's back (+z); w: the near plane.
    pub view_z: Vec4,
    /// xyz: the camera's place; w: the distance beyond which the depth is the sky dome's.
    pub origin: Vec4,
    /// xy: the main pass's origin in the target (pixels); zw: its size (render world, [`fit_view`]).
    pub viewport: Vec4,
    /// x: the film; y: the standing water; z: the rain falling now at the camera ([`local_rate`]:
    /// none ahead of a storm front, so no rain rings there); w: the storm.
    pub wet: Vec4,
    /// xy: the rain's slant; z: seconds within [`CLOCK_WRAP`]; w: 1 to draw.
    pub air: Vec4,
    /// The game's fog: near, far, power, strength.
    pub fog: Vec4,
    /// rgb: the fog colour (linear); w: 1 to blend in display values.
    pub fog_colour: Vec4,
    /// rgb: the lightning flash (linear); w unused.
    pub flash: Vec4,
    /// xy: the projection's shift off the view's middle, the temporal jitter in it (render world,
    /// [`fit_view`]).
    pub shift: Vec4,
    /// The ground's map (rain_ground.rs `RainGround::uniform`): xy its ring's middle (world x,
    /// z), z 1 when it holds anything.
    pub ground: Vec4,
    /// x: the test view ([`View::code`], 0 none); y: 1 when the thin surface buffer is bound
    /// (render world, [`fit_view`]); z: how many of [`Self::steps`] are live.
    pub look: Vec4,
    /// The wind for the water's ripples (rain_optics.rs `puddle_wind`).
    pub wind: Vec4,
    /// The view's reflection cube (rain_optics.rs `env_uniform`): the trust in it in z from
    /// [`follow_camera`], the rest from the render world ([`fit_view`]).
    pub env: Vec4,
    /// The cube's rotation as the forward shading takes it (render world, [`fit_view`]).
    pub env_rotation: Vec4,
    /// The weather the reflections follow ([`follow_camera`]): x how overcast the sky is 0..1
    /// ([`overcast_share`]), y the lights in the lamp table (rain_light.rs `RainLightTable::count`;
    /// 0: the table is not read); zw unused.
    pub weather: Vec4,
    /// The player's recent footsteps in puddles (puddle_step.rs `PuddleSteps::uniform`): xy the
    /// foot (world x, z), z seconds since it landed, w its strength; the live ones first.
    pub steps: [Vec4; crate::puddle_step::SLOTS],
}

/// The world camera's reflection cube (its `EnvironmentMapLight`) on its render-world view, as
/// the forward shading takes it; used only once both images are on the GPU.
#[derive(Component, Clone, Copy)]
pub(crate) struct WetCube {
    specular: AssetId<Image>,
    diffuse: AssetId<Image>,
    intensity: f32,
    rotation: Quat,
}

type CubeParts = (RenderEntity, Option<&'static EnvironmentMapLight>, Option<&'static RainWet>);

/// The cube a view's wet pass reads: the camera's `light` while the pass draws (the camera's
/// [`RainWet::draws`], the same test the draw makes), none otherwise.
fn wet_cube(light: Option<&EnvironmentMapLight>, draws: bool) -> Option<WetCube> {
    let light = light.filter(|_| draws)?;
    Some(WetCube { specular: light.specular_map.id(), diffuse: light.diffuse_map.id(), intensity: light.intensity, rotation: light.rotation })
}

/// Give the world camera's view its cube while the wet pass draws, or take it away (no cube is
/// carried while the pass is off: dry weather, Advanced weather off).
fn extract_cube(mut commands: Commands, cameras: Extract<Query<CubeParts, With<FlyCam>>>, with: Query<Entity, With<WetCube>>) {
    for (entity, light, wet) in &cameras {
        match wet_cube(light, wet.is_some_and(RainWet::draws)) {
            Some(cube) => {
                commands.entity(entity).try_insert(cube);
            }
            None if with.contains(entity) => {
                commands.entity(entity).try_remove::<WetCube>();
            }
            None => {}
        }
    }
}

/// The cube's two images where both are on the GPU: the specular one, and the diffuse one, whose
/// sampler the forward shading reads the cube with (surface_buffer/reflect.rs).
fn cube_images<'a>(cube: Option<&WetCube>, images: &'a RenderAssets<GpuImage>) -> Option<(&'a GpuImage, &'a GpuImage)> {
    let cube = cube?;
    Some((images.get(cube.specular)?, images.get(cube.diffuse)?))
}

impl RainWet {
    /// Whether there is anything to draw.
    pub fn draws(&self) -> bool {
        self.air.w > 0.5
    }
}

/// Whether the wet pass has anything to draw this frame, from the frame's resources alone (not
/// from the camera's published [`RainWet`], which [`follow_camera`] writes from this same test):
/// Advanced weather on, the test aid not `0`, outdoors (`sky` without an interior), the camera
/// not under water, and the stores or the ground's map showing anything. The lamp table's
/// demand (rain_light.rs `choose_lights`, before [`follow_camera`]) tests the same resources
/// (`wet_wants_lamps`), never last frame's uniform.
pub fn wet_wanted(sky: Option<&SkyState>, submerged: bool, wetness: &RainWetness, ground: Option<&crate::rain_ground::RainGround>) -> bool {
    crate::wind_field::advanced() && *AID != Aid::Off && sky.is_some_and(|s| s.interior.is_none()) && !submerged && (wetness.shows() || ground.is_some_and(crate::rain_ground::RainGround::shows))
}

/// The rain falling at the camera for the puddles' rings (the uniform's `wet.z`), 0..1: the
/// weather's `rain` times the local, front-aware share there (rain_haze.rs `LocalRain`, as
/// rain_impacts.rs `local_share` reads it: 1 while not known), capped at 1, so no rain rings ahead
/// of a storm front [design: puddles lie within PUDDLE_FAR, 1,300 units, of the camera, so the
/// camera's share stands for them].
pub fn local_rate(rain: f32, local: Option<&crate::rain_haze::LocalRain>) -> f32 {
    let rain = if rain.is_finite() { rain.clamp(0.0, 1.0) } else { 0.0 };
    (rain * crate::rain_impacts::local_share(local)).clamp(0.0, 1.0)
}

pub struct RainWetPlugin;

impl Plugin for RainWetPlugin {
    fn build(&self, app: &mut App) {
        bevy::asset::embedded_asset!(app, "rain_wet.wesl");
        load_internal_asset!(app, PUDDLE_SHADER, "rain_puddle.wesl", |s, _| Shader::from_wesl(s, "embedded://nvforever/rain_puddle.wesl"));
        app.init_resource::<RainWetness>()
            .init_resource::<WetTurn>()
            .add_plugins((ExtractComponentPlugin::<RainWet>::default(), UniformComponentPlugin::<RainWet>::default()))
            .add_systems(Update, integrate)
            .add_systems(PostUpdate, follow_camera.after(bevy::camera::CameraUpdateSystems).after(bevy::transform::TransformSystems::Propagate));
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
        render_app.add_render_command::<Transmissive3d, DrawWet>().add_systems(RenderStartup, init_pipelines).add_systems(ExtractSchedule, extract_cube).add_systems(
            Render,
            (
                fit_view.in_set(RenderSystems::PrepareViews).after(crate::upscaler::prep::prepare),
                queue_wet.in_set(RenderSystems::Queue),
                prepare_bind_groups.in_set(RenderSystems::PrepareBindGroups),
            ),
        );
    }
}

/// What [`integrate`] keeps between frames.
#[derive(Default)]
pub(crate) struct Track {
    place: PlaceTrack,
    /// The stores last logged, in tenths.
    told: Option<(i32, i32)>,
    off_told: Option<&'static str>,
    started: bool,
    /// The game clock's last reading: its source and hours.
    clock: Option<(Option<u64>, f64)>,
    /// Seconds skipped while indoors, taken at the first step outdoors.
    skipped: f32,
}

/// Each frame: the stores on by the rain, the storm and the virtual time (a pause holds them)
/// plus any game time skipped; reset on another world; held indoors; 0 with Advanced weather
/// off. The turn taken into [`WetTurn`].
#[allow(clippy::type_complexity)]
pub(crate) fn integrate(
    (sky, wind, phys): (Option<Res<SkyState>>, Option<Res<crate::wind_field::WindState>>, Option<Res<PhysState>>),
    time: Res<Time<Virtual>>,
    (mut wetness, mut taken): (ResMut<RainWetness>, ResMut<WetTurn>),
    mut track: Local<Track>,
) {
    let aid = *AID;
    if !track.started {
        track.started = true;
        if aid != Aid::None || VIEW.is_some() {
            info!("test aid NVF_RAIN_WET: wet ground {aid:?}, view {:?}", *VIEW);
        }
        if aid == Aid::Full {
            *wetness = RainWetness::FULL;
        }
    }
    let off = if aid == Aid::Off {
        Some("NVF_RAIN_WET=0")
    } else if !crate::wind_field::advanced() {
        Some("Advanced weather off")
    } else {
        None
    };
    if let Some(why) = off {
        if track.off_told != Some(why) {
            info!("rain wet: off ({why})");
            track.off_told = Some(why);
            track.told = None;
        }
        let next = apply(*wetness, Turn::Off, aid);
        if *wetness != next {
            *wetness = next;
        }
        taken.set_if_neq(WetTurn(Turn::Off));
        track.clock = None;
        track.skipped = 0.0;
        return;
    }
    track.off_told = None;
    let Some(sky) = sky else {
        taken.set_if_neq(WetTurn(Turn::Hold));
        return;
    };
    let now = (sky.clock_source(), sky.clock_hours());
    let jump = skipped_secs(track.clock, now, time.delta_secs());
    track.clock = Some(now);
    let most = (JUMP_MOST_HOURS * crate::cloud_archetypes::GAME_HOUR_TO_CLOUD_SECS) as f32;
    let place = phys.as_deref().map(|p| Place { outdoors: matches!(p.space, Space::Exterior), worldspace: p.worldspace, travel: p.travel_serial });
    let indoors = sky.interior.is_some() || place.is_some_and(|p| !p.outdoors);
    let turn = if place.is_some_and(|p| track.place.moved(p)) {
        info!("rain wet: reset (another world or a travel)");
        track.skipped = 0.0;
        Turn::Reset
    } else if indoors {
        track.skipped = (track.skipped + jump).min(most);
        Turn::Hold
    } else {
        let rain = crate::rain_streaks::rain_intensity(&sky);
        let storm = wind.as_deref().map_or(0.0, crate::wind_field::WindState::storm);
        let skipped = (track.skipped + jump).min(most);
        track.skipped = 0.0;
        if skipped > 0.0 {
            info!("rain wet: {skipped:.0} s of skipped time in one step");
        }
        Turn::Step(rain, storm, time.delta_secs() + skipped)
    };
    // Every frame: a step's seconds differ from frame to frame.
    taken.0 = turn;
    let next = apply(*wetness, turn, aid);
    if *wetness != next {
        *wetness = next;
    }
    let tenths = ((next.film * 10.0).round() as i32, (next.water * 10.0).round() as i32);
    if track.told != Some(tenths) {
        info!("rain wet: film {:.2}, water {:.2}", next.film, next.water);
        track.told = Some(tenths);
    }
}

/// Each frame: the stores, the rain now, the streaks' slant and the camera into the camera's
/// [`RainWet`] (added to the main camera here); drawn only outdoors, above water, with Advanced
/// weather on and something wet. With Advanced weather off (or the aid's `0`) the component is
/// taken off the camera (as graphics.rs takes the streaks' off), so no uniform is extracted or
/// written; it comes back when the switch does.
#[allow(clippy::type_complexity)]
pub(crate) fn follow_camera(
    mut commands: Commands,
    (sky, wind, submerged, wetness, ground, lamps, local): (
        Option<Res<SkyState>>,
        Option<Res<crate::wind_field::WindState>>,
        Option<Res<crate::underwater::CameraSubmerged>>,
        Res<RainWetness>,
        Option<Res<crate::rain_ground::RainGround>>,
        Option<Res<crate::rain_light::RainLightTable>>,
        Option<Res<crate::rain_haze::LocalRain>>,
    ),
    (time, real): (Res<Time<Virtual>>, Res<Time<Real>>),
    steps: Option<Res<crate::puddle_step::PuddleSteps>>,
    mut guard: Local<CubeGuard>,
    mut cams: Query<(Entity, &GlobalTransform, &Projection, Option<&DistanceFog>, Option<&mut RainWet>), With<FlyCam>>,
) {
    let Ok((entity, gt, proj, fog, wet)) = cams.single_mut() else { return };
    // The switch first: off, no component (once), nothing else asked.
    if !crate::wind_field::advanced() || *AID == Aid::Off {
        if wet.is_some() {
            commands.entity(entity).remove::<RainWet>();
            guard.cut();
        }
        return;
    }
    let Some(mut wet) = wet else {
        commands.entity(entity).insert(RainWet::default());
        return;
    };
    let Projection::Perspective(p) = proj else {
        wet.air.w = 0.0;
        guard.cut();
        return;
    };
    let Some(sky) = sky else {
        wet.air.w = 0.0;
        guard.cut();
        return;
    };
    let under = submerged.is_some_and(|s| s.0);
    if !wet_wanted(Some(&*sky), under, &wetness, ground.as_deref()) {
        if wet.air.w != 0.0 {
            wet.air.w = 0.0;
        }
        // The cube shown on the way back may still hold the place left.
        guard.cut();
        return;
    }
    let rain = crate::rain_streaks::rain_intensity(&sky);
    let storm = wind.as_deref().map_or(0.0, crate::wind_field::WindState::storm);
    // The streaks' slant, as every local shelter query takes it (the ground's map too).
    let slant = crate::rain_cover::local_slant(Some(&*sky), wind.as_deref());
    let rotation = gt.compute_transform().rotation;
    let cam = gt.translation();
    let py = 1.0 / (p.fov * 0.5).tan().max(1e-4);
    let px = py / p.aspect_ratio.max(1e-3);
    let (air_fog, colour, display) = crate::medium_air_grid::camera_air_fog(fog);
    let clock = time.elapsed_secs_f64().rem_euclid(CLOCK_WRAP) as f32;
    let trust = guard.step(cam, real.delta_secs());
    // The footsteps' ages on the same virtual clock they were stamped by (a pause holds them).
    let (step_slots, live) = steps.as_deref().map_or(([Vec4::ZERO; crate::puddle_step::SLOTS], 0), |s| s.uniform(time.elapsed_secs_f64()));
    // The weather the reflections follow: how overcast, and whether the lamp table holds lights.
    let overcast = overcast_share(crate::distant_lights::sky_overcast(&sky), rain, storm);
    let lights = lamps.as_deref().map_or(0, crate::rain_light::RainLightTable::count) as f32;
    *wet = RainWet {
        view_x: (rotation * Vec3::X).extend(px),
        view_y: (rotation * Vec3::Y).extend(py),
        view_z: (rotation * Vec3::Z).extend(p.near),
        origin: cam.extend(crate::sky::SKY_DEPTH_FROM),
        // The render world's ([`fit_view`]).
        viewport: Vec4::new(0.0, 0.0, 1.0, 1.0),
        // z: the rain at the camera for the puddles' rings (none ahead of a front); the overcast
        // above keeps the weather's own rain (cloud stands over the dry side too).
        wet: Vec4::new(wetness.film, wetness.water, local_rate(rain, local.as_deref()), storm),
        air: Vec4::new(slant.x, slant.y, clock, 1.0),
        fog: Vec4::new(air_fog.near, air_fog.far, air_fog.power, air_fog.strength),
        fog_colour: colour.extend(if display { 1.0 } else { 0.0 }),
        flash: Vec3::from_array(sky.flash).extend(0.0),
        shift: Vec4::ZERO,
        ground: ground.as_deref().map_or(Vec4::ZERO, crate::rain_ground::RainGround::uniform),
        // y: the render world's ([`fit_view`]).
        look: Vec4::new(VIEW.map_or(0.0, View::code), 0.0, live as f32, 0.0),
        wind: crate::rain_optics::puddle_wind(wind.as_deref()),
        // xy and the rotation: the render world's ([`fit_view`]).
        env: Vec4::new(0.0, 0.0, trust, 0.0),
        env_rotation: Vec4::W,
        weather: Vec4::new(overcast, lights, 0.0, 0.0),
        steps: step_slots,
    };
}

/// How overcast the sky a wet surface reflects is, 0..1 [design: an NVForever adaptation of the
/// cloud masking of Weick and Zhou, "Simulating Tropical Weather in Far Cry 6", GDC 2022, slide 69
/// / guide section 26; no code or numbers taken]: the weather's own estimate `class`
/// (distant_lights.rs `sky_overcast`: its classification and fog, smooth across a weather's fade),
/// raised to the rain falling now and the storm (`WindState::storm`): rain falls from cloud. 0 for
/// anything not a number.
pub fn overcast_share(class: f32, rain: f32, storm: f32) -> f32 {
    let v = class.max(rain).max(storm);
    if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }
}

/// The main pass's rectangle (the render size under an upscaler) and the projection's shift with
/// its temporal jitter, whether the view has the thin surface buffer, and its reflection cube
/// where both images are on the GPU (else none: the shader never reads the bound fallback), into
/// the uniform before it is written: only the render world knows them.
#[allow(clippy::type_complexity)]
fn fit_view(
    mut views: Query<(
        &mut RainWet,
        &ExtractedView,
        Option<&TemporalJitter>,
        Option<&MainPassResolutionOverride>,
        Has<NvfSurfaceBuffer>,
        Option<&WetCube>,
        Option<&ExtractedCamera>,
    )>,
    images: Res<RenderAssets<GpuImage>>,
) {
    for (mut wet, view, jitter, resolution, surface, cube, camera) in &mut views {
        wet.look.y = if surface { 1.0 } else { 0.0 };
        let env = cube.zip(cube_images(cube, &images)).map(|(c, (specular, _))| EnvCube {
            intensity: c.intensity,
            exposure: camera.map_or(1.0, |cam| cam.exposure),
            levels: specular.texture_descriptor.mip_level_count,
            rotation: c.rotation,
        });
        let (uniform, rotation) = crate::rain_optics::env_uniform(env, wet.env.z);
        wet.env = uniform;
        wet.env_rotation = rotation;
        wet.viewport = view.main_pass_viewport(resolution).as_vec4().max(Vec4::new(0.0, 0.0, 1.0, 1.0));
        let mut clip_from_view = view.clip_from_view;
        if let Some(jitter) = jitter {
            jitter.jitter_projection(&mut clip_from_view, wet.viewport.zw());
        }
        wet.shift = Vec4::new(clip_from_view.z_axis.x, clip_from_view.z_axis.y, 0.0, 0.0);
    }
}

#[derive(Resource)]
pub(crate) struct WetPipelines {
    /// The layouts with a single-sampled and a multisampled depth.
    layouts: [BindGroupLayoutDescriptor; 2],
    base: RenderPipelineDescriptor,
    /// By the target's format and its samples.
    ids: HashMap<(TextureFormat, u32), CachedRenderPipelineId>,
    /// One texel of 0 ("no data"), bound for the surface buffer's targets where the view has none.
    blank: TextureView,
}

/// The draw's bindings for a view this frame; absent while it draws nothing.
#[derive(Component)]
pub(crate) struct WetBind {
    group: BindGroup,
}

fn init_pipelines(mut commands: Commands, assets: Res<AssetServer>, fullscreen: Res<FullscreenShader>, (device, queue): (Res<RenderDevice>, Res<RenderQueue>)) {
    // rain_wet.wesl's bindings 0-10, in order: uniform, depth, the picture's copy, the cover grid
    // (both read with textureLoad), the ground's map and its filtering sampler, the surface
    // buffer's two targets (textureLoad), the reflection cube and its sampler, the lamp table
    // (textureLoad; rain_light.rs `RainLightGpu`).
    let layout = |multi: bool| {
        let depth = if multi { texture_depth_2d_multisampled() } else { texture_depth_2d() };
        BindGroupLayoutDescriptor::new(
            "rain_wet_layout",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::FRAGMENT,
                (
                    uniform_buffer::<RainWet>(true),
                    depth,
                    texture_2d(TextureSampleType::Float { filterable: false }),
                    texture_2d(TextureSampleType::Float { filterable: false }),
                    texture_2d(TextureSampleType::Float { filterable: true }),
                    sampler(SamplerBindingType::Filtering),
                    texture_2d(TextureSampleType::Float { filterable: false }),
                    texture_2d(TextureSampleType::Float { filterable: false }),
                    texture_cube(TextureSampleType::Float { filterable: true }),
                    sampler(SamplerBindingType::Filtering),
                    texture_2d(TextureSampleType::Float { filterable: false }),
                ),
            ),
        )
    };
    let blank = device
        .create_texture_with_data(
            &queue,
            &TextureDescriptor {
                label: Some("rain_wet_blank"),
                size: Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: TextureFormat::Rgba8Unorm,
                usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
                view_formats: &[],
            },
            TextureDataOrder::LayerMajor,
            &[0u8; 4],
        )
        .create_view(&TextureViewDescriptor::default());
    let layouts = [layout(false), layout(true)];
    let base = RenderPipelineDescriptor {
        label: Some("rain_wet_pipeline".into()),
        layout: vec![layouts[0].clone()],
        vertex: fullscreen.to_vertex_state(),
        fragment: Some(FragmentState { shader: assets.load("embedded://nvforever/rain_wet.wesl"), entry_point: Some("rain_wet".into()), ..default() }),
        // The main pass's depth is attached; the draw neither tests nor writes it.
        depth_stencil: Some(DepthStencilState {
            format: CORE_3D_DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(CompareFunction::Always),
            stencil: StencilState::default(),
            bias: DepthBiasState::default(),
        }),
        ..default()
    };
    commands.insert_resource(WetPipelines { layouts, base, ids: HashMap::default(), blank });
}

/// One draw for each view with something wet to draw, first among the readers of the picture's
/// copy; none otherwise, and none where the view makes no copy (transmission steps 0).
#[allow(clippy::type_complexity)]
fn queue_wet(
    draws: Res<DrawFunctions<Transmissive3d>>,
    cache: Res<PipelineCache>,
    mut pipelines: ResMut<WetPipelines>,
    mut phases: ResMut<ViewSortedRenderPhases<Transmissive3d>>,
    views: Query<(Entity, &MainEntity, &ExtractedView, &Msaa, &RainWet, Option<&ScreenSpaceTransmission>), With<ViewPrepassTextures>>,
) {
    for (entity, main, view, msaa, wet, transmission) in &views {
        if !wet.draws() || transmission.is_none_or(|t| t.steps == 0) {
            continue;
        }
        let Some(phase) = phases.get_mut(&view.retained_view_entity) else { continue };
        let (format, samples) = (view.target_format, msaa.samples());
        let pipeline = match pipelines.ids.get(&(format, samples)) {
            Some(id) => *id,
            None => {
                let mut d = pipelines.base.clone();
                d.layout = vec![pipelines.layouts[usize::from(samples > 1)].clone()];
                d.multisample.count = samples;
                if let Some(f) = d.fragment.as_mut() {
                    // The pixel written again whole (its alpha kept); unchanged ones discarded.
                    f.targets = vec![Some(ColorTargetState { format, blend: None, write_mask: ColorWrites::COLOR })];
                    if samples > 1 {
                        f.shader_defs.push("MULTISAMPLED".into());
                    }
                }
                let id = cache.queue_render_pipeline(d);
                pipelines.ids.insert((format, samples), id);
                id
            }
        };
        phase.add_transient(Transmissive3d {
            // A reader of the copy (made before the first reader), sorted before every other.
            before_copy: false,
            // At the camera, so its sort key is the bias alone.
            sorting_info: TransparentSortingInfo3d::Sorted { mesh_center: view.world_from_view.translation(), depth_bias: SORT_BIAS },
            distance: SORT_BIAS,
            pipeline,
            entity: (entity, *main),
            draw_function: draws.read().id::<DrawWet>(),
            batch_range: 0..1,
            extra_index: PhaseItemExtraIndex::None,
            indexed: false,
        });
    }
}

#[allow(clippy::type_complexity)]
fn prepare_bind_groups(
    mut commands: Commands,
    (pipelines, cover, ground, light): (
        Res<WetPipelines>,
        Option<Res<crate::rain_cover_gpu::CoverGpu>>,
        Option<Res<crate::rain_ground::GroundGpu>>,
        Option<Res<crate::rain_light::RainLightGpu>>,
    ),
    (cache, device, uniforms): (Res<PipelineCache>, Res<RenderDevice>, Res<ComponentUniforms<RainWet>>),
    (images, fallback): (Res<RenderAssets<GpuImage>>, Res<FallbackImage>),
    views: Query<(Entity, Option<&RainWet>, &Msaa, &ViewPrepassTextures, Option<&ViewTransmissionTexture>, (Option<&NvfSurfaceBuffer>, Option<&WetCube>), Has<WetBind>)>,
) {
    for (entity, wet, msaa, prepass, copy, (surface, cube), bound) in &views {
        let multi = msaa.samples() > 1;
        // In the frame the multisampling switches, the depth and the view can disagree. A view
        // whose component was taken off (Advanced weather off) lets its bindings go here too.
        let depth = prepass.depth_only_view().filter(|_| wet.is_some_and(RainWet::draws) && crate::ssao::depth_multisampled(prepass) == Some(multi));
        // Without the cover grid's texture there is no telling a roof's shade: nothing drawn.
        let (Some(depth), Some(copy), Some(cover), Some(ground), Some(uniform)) = (depth, copy, cover.as_deref(), ground.as_deref(), uniforms.uniforms().binding()) else {
            if bound {
                commands.entity(entity).remove::<WetBind>();
            }
            continue;
        };
        // The surface buffer's targets where its textures are made this frame, else no data.
        let target = |i: usize| surface.and_then(|s| s.reader_view(i)).unwrap_or(&pipelines.blank);
        // The cube as the forward shading reads it where both its images are on the GPU (as
        // `fit_view` found them), else the fallback cube, never read then.
        let (cube_view, cube_sampler) = match cube_images(cube, &images) {
            Some((specular, diffuse)) => (&specular.texture_view, &diffuse.sampler),
            None => (&fallback.cube.texture_view, &fallback.cube.sampler),
        };
        // The lamp table where it is made, else a texel of 0 (no light: the shader's loop skipped,
        // and the uniform's `weather.y` 0 too).
        let table = light.as_deref().map_or(&pipelines.blank, |l| &l.view);
        let layout = cache.get_bind_group_layout(&pipelines.layouts[usize::from(multi)]);
        let group = device.create_bind_group(
            "rain_wet_bind_group",
            &layout,
            &BindGroupEntries::sequential((uniform, depth, &copy.view, &cover.view, &ground.view, &ground.sampler, target(0), target(1), cube_view, cube_sampler, table)),
        );
        commands.entity(entity).insert(WetBind { group });
    }
}

type DrawWet = (SetItemPipeline, DrawWetTriangle);

/// The wet pass over the main pass's rectangle.
struct DrawWetTriangle;

impl RenderCommand<Transmissive3d> for DrawWetTriangle {
    type Param = ();
    type ViewQuery = (Option<&'static WetBind>, Option<&'static DynamicUniformIndex<RainWet>>, Option<&'static RainWet>);
    type ItemQuery = ();

    fn render<'w>(
        _: &Transmissive3d,
        (bind, index, wet): ROQueryItem<'w, '_, Self::ViewQuery>,
        _: Option<ROQueryItem<'w, '_, Self::ItemQuery>>,
        _: SystemParamItem<'w, '_, Self::Param>,
        pass: &mut TrackedRenderPass<'w>,
    ) -> RenderCommandResult {
        let (Some(bind), Some(index), Some(wet)) = (bind, index, wet) else { return RenderCommandResult::Skip };
        if !wet.draws() {
            return RenderCommandResult::Skip;
        }
        pass.set_bind_group(0, &bind.group, &[index.index()]);
        pass.draw(0..3, 0..1);
        if !DRAWN.swap(true, std::sync::atomic::Ordering::Relaxed) {
            info!("rain wet: first draw ({}x{}, film {:.2}, water {:.2})", wet.viewport.z, wet.viewport.w, wet.wet.x, wet.wet.y);
        }
        RenderCommandResult::Success
    }
}

/// It has drawn once in this run (its one-time log line).
static DRAWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The level the puddles' noise is filled down to for standing water `w` (rain_wet.wesl
/// `wet_puddle_level`): above every peak (the noise is within 0..1) when dry.
#[cfg(test)]
pub fn puddle_level(w: f32) -> f32 {
    let w = if w.is_finite() { w.clamp(0.0, 1.0) } else { 0.0 };
    PUDDLE_EMPTY + (PUDDLE_FULL - PUDDLE_EMPTY) * w
}

// rain_wet.wesl's material and spot arithmetic, line for line (for the tests). ------------------

#[cfg(test)]
mod twin {
    pub const SEALED_ROUGH: f32 = 0.25;
    pub const POROUS_ROUGH: f32 = 0.7;
    pub const SEALED_POROSITY: f32 = 0.15;
    pub const METAL_FROM: f32 = 0.15;
    pub const METAL_TO: f32 = 0.4;
    pub const F0_DIELECTRIC: f32 = 0.04;
    pub const GUESS_GREY: f32 = 0.7;
    pub const GUESS_SAT_FROM: f32 = 0.08;
    pub const GUESS_SAT_TO: f32 = 0.35;
    pub const GUESS_SHINE_FROM: f32 = 1.2;
    pub const GUESS_SHINE_TO: f32 = 2.5;
    pub const GUESS_SHINE_CUT: f32 = 0.6;
    pub const SEALED_SHEEN: f32 = 1.4;
    pub const METAL_SHEEN: f32 = 0.3;

    pub fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
        let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    fn luma(c: [f32; 3]) -> f32 {
        0.2126 * c[0].max(0.0) + 0.7152 * c[1].max(0.0) + 0.0722 * c[2].max(0.0)
    }

    /// `wet_schlick`.
    pub fn schlick(f0: f32, cos_v: f32, rough: f32) -> f32 {
        let top = (1.0 - rough).max(f0);
        f0 + (top - f0) * (1.0 - cos_v.clamp(0.0, 1.0)).powi(5)
    }

    /// `wet_guess`'s porosity: `surf` linear, `rel` over the sky light, `fog` its colour.
    pub fn guess(surf: [f32; 3], rel: f32, fog: [f32; 3]) -> f32 {
        let l = luma(fog).max(1.0e-4);
        let c: Vec<f32> = (0..3).map(|i| surf[i].max(0.0) / (fog[i] / l).max(0.05)).collect();
        let hi = c[0].max(c[1]).max(c[2]);
        let lo = c[0].min(c[1]).min(c[2]);
        let chroma = smoothstep(GUESS_SAT_FROM, GUESS_SAT_TO, (hi - lo) / hi.max(1.0e-5));
        let shine = smoothstep(GUESS_SHINE_FROM, GUESS_SHINE_TO, rel) * (1.0 - chroma);
        (GUESS_GREY + (1.0 - GUESS_GREY) * chroma) * (1.0 - GUESS_SHINE_CUT * shine)
    }

    /// `wet_material`'s (porosity, metal) from the surface buffer: roughness, the specular
    /// weight's luma, the material's own metallic (the buffer's second alpha), the face's cosine
    /// to the eye. The weight can only add metal: occlusion and fog lower it.
    pub fn known(rough: f32, weight: f32, metallic: f32, cos_v: f32) -> (f32, f32) {
        let dielectric = schlick(F0_DIELECTRIC, cos_v, rough);
        let guessed = smoothstep(METAL_FROM, METAL_TO, (weight - dielectric) / (1.0 - dielectric).max(0.05));
        let metal = metallic.clamp(0.0, 1.0).max(guessed);
        let porosity = (SEALED_POROSITY + (1.0 - SEALED_POROSITY) * smoothstep(SEALED_ROUGH, POROUS_ROUGH, rough)) * (1.0 - metal);
        (porosity, metal)
    }

    /// The film's sheen share for a material.
    pub fn film_share(porosity: f32, metal: f32) -> f32 {
        (SEALED_SHEEN + (1.0 - SEALED_SHEEN) * porosity) * (1.0 + (METAL_SHEEN - 1.0) * metal)
    }

    /// The one owners' mark, the band about it, and the coverage from which an alpha-to-coverage
    /// fragment owns its pixel (rain_wet.wesl `OWNER_MARK`, `MARK_LOWEST`, `MARK_HIGHEST`,
    /// `MARK_SOLID`; veg_wet.wesl `VEG_WET_MARK`, `VEG_WET_SOLID`; nif_material.wesl
    /// `NVF_WET_ACTOR_MARK`, `NVF_WET_SOLID`).
    pub const OWNER_MARK: f32 = 253.0 / 255.0;
    pub const MARK_LOWEST: f32 = 252.75 / 255.0;
    pub const MARK_HIGHEST: f32 = 253.5 / 255.0;
    pub const MARK_SOLID: f32 = 0.96;

    /// `wet_owned`: whether a pixel is owned by what wets itself (1) or not (0), from the copy's
    /// alpha: owned only within the band (never for an alpha that is no number).
    pub fn owned_share(a: f32) -> f32 {
        if (MARK_LOWEST..=MARK_HIGHEST).contains(&a) {
            1.0
        } else {
            0.0
        }
    }

    /// A multisampled pixel's resolve: the mean of its samples' alphas.
    pub fn resolve(samples: &[f32]) -> f32 {
        samples.iter().sum::<f32>() / samples.len().max(1) as f32
    }

    /// The fewest and most samples of `n` a fragment of alpha-to-coverage alpha `a` covers
    /// [hypothesis: floor(a n) to ceil(a n), which holds rounding and the dithered patterns some
    /// hardware uses].
    pub fn coverage(a: f32, n: usize) -> (usize, usize) {
        let x = a.clamp(0.0, 1.0) * n as f32;
        ((x.floor() as usize).min(n), (x.ceil() as usize).min(n))
    }

    /// The alpha an alpha-to-coverage fragment of edge `edge` writes while the composite may draw
    /// (trees and grass: the vegetation map on; the NIF material: Advanced weather on), as
    /// tree.wesl, grass.wesl and nif_material.wesl write it: `mark` where it owns its pixel (from
    /// MARK_SOLID; `None` for a shape that owns nothing), else 1 from MARK_SOLID, else the edge.
    pub fn coverage_alpha(edge: f32, mark: Option<f32>) -> f32 {
        match mark {
            Some(m) if edge >= MARK_SOLID => m,
            None if edge >= MARK_SOLID => 1.0,
            _ => edge,
        }
    }

    /// The alpha a target of `bits` per channel (8: unorm; 16: half float) holds for `a` 0..1.
    pub fn stored(a: f32, bits: u32) -> f32 {
        if bits == 8 {
            (a * 255.0).round() / 255.0
        } else {
            // A half float between 0.5 and 1 steps by 2^-11.
            let step = 2.0f32.powi(-11);
            (a / step).round() * step
        }
    }

    /// `wet_spots` near the camera for a noise value `n` 0..1.
    pub fn spots(f: f32, n: f32) -> f32 {
        let w = f.clamp(0.0, 1.0);
        if w <= 0.0 || w >= 1.0 {
            return w;
        }
        ((w - super::SPOT * n) / (1.0 - super::SPOT)).clamp(0.0, 1.0)
    }
}

// rain_wet.wesl's weather-aware reflections (`wet_fallback`, `wet_far`'s weights, `wet_lamps`),
// line for line (for the tests). -----------------------------------------------------------------

#[cfg(test)]
mod reflect_twin {
    use super::twin::smoothstep;
    use bevy::prelude::*;

    pub const SKY_PART_FROM: f32 = -0.05;
    pub const SKY_PART_TO: f32 = 0.25;
    pub const FAR_FROM: f32 = 8.0;
    pub const FAR_TO: f32 = 16.0;
    pub const FAR_ROUGH_FROM: f32 = 0.15;
    pub const FAR_ROUGH_TO: f32 = 0.35;
    pub const FAR_EDGE: f32 = 0.06;
    pub const FAR_OUTSIDE: f32 = 0.5;
    pub const GAIN_LEAST: f32 = 0.25;
    pub const GAIN_MOST: f32 = 4.0;
    pub const SHELTER_SKY_KEEP: f32 = 0.35;
    pub const LAMP_EVAL: usize = 4;
    pub const LAMP_ROUGH_LEAST: f32 = 0.18;
    pub const LAMP_GLINT_MOST: f32 = 8.0;
    pub const LAMP_POOL_FROM: f32 = 0.02;
    pub const LAMP_FILM_FROM: f32 = 0.5;
    pub const REFLECT_RISE_LEAST: f32 = 0.03;
    pub const STORM_SKY: f32 = 0.15;
    /// rain_optics.wesl `NVF_OPTICS_ROUGH_LEAST`: the cube's mip never below this roughness's.
    pub const ROUGH_LEAST: f32 = 0.08;
    /// Water's reflectance at normal incidence (rain_wet.wesl `F0_WATER`).
    pub const F0_WATER: f32 = 0.02;

    pub fn luma(c: Vec3) -> f32 {
        c.max(Vec3::ZERO).dot(Vec3::new(0.2126, 0.7152, 0.0722))
    }

    /// `wet_sky`: the fog colour, darker in a storm.
    pub fn sky(fog: Vec3, storm: f32) -> Vec3 {
        fog * (1.0 - STORM_SKY * storm.clamp(0.0, 1.0))
    }

    /// The sky part of a way whose elevation's sine is `y`.
    pub fn sky_part(y: f32) -> f32 {
        smoothstep(SKY_PART_FROM, SKY_PART_TO, y)
    }

    /// The composite's sky share for the cover grid's `exposure`.
    pub fn open(exposure: f32) -> f32 {
        SHELTER_SKY_KEEP + (1.0 - SHELTER_SKY_KEEP) * exposure.clamp(0.0, 1.0)
    }

    /// The cube's mip level for perceptual roughness `rough` and smallest mip `smallest`
    /// (rain_optics.wesl `nvf_puddle_env`).
    pub fn level(rough: f32, smallest: f32) -> f32 {
        rough.max(ROUGH_LEAST).clamp(0.0, 1.0) * smallest.max(0.0)
    }

    /// `wet_far`'s weights (direct, carry) for a way landing `inside` the picture (its share; below 0
    /// outside), on something `there` far, for a surface `dist` away at roughness `rough`.
    pub fn far_weights(inside: f32, there: f32, dist: f32, rough: f32) -> (f32, f32) {
        let reach = 1.0 - smoothstep(0.0, FAR_OUTSIDE, -inside);
        if reach <= 0.0 {
            return (0.0, 0.0);
        }
        let far = smoothstep(FAR_FROM * dist, FAR_TO * dist, there);
        if far <= 0.0 {
            return (0.0, 0.0);
        }
        let sharp = 1.0 - smoothstep(FAR_ROUGH_FROM, FAR_ROUGH_TO, rough);
        let edge = smoothstep(0.0, FAR_EDGE, inside);
        (far * sharp * edge, far * reach)
    }

    /// What `wet_far` hands on.
    #[derive(Clone, Copy)]
    pub struct Far {
        pub colour: Vec3,
        pub direct: f32,
        pub carry: f32,
        pub sky: bool,
    }

    impl Far {
        pub const NONE: Far = Far { colour: Vec3::ZERO, direct: 0.0, carry: 0.0, sky: false };
    }

    /// `wet_fallback`'s inputs.
    #[derive(Clone, Copy)]
    pub struct Inputs {
        pub fog: Vec3,
        pub storm: f32,
        pub overcast: f32,
        /// The reflected way's elevation's sine.
        pub dir_y: f32,
        /// The cube's colour at the way and its trust; none without a valid cube.
        pub cube: Option<(Vec3, f32)>,
        pub flash: Vec3,
        pub far: Far,
        pub open: f32,
        pub surround: Vec3,
    }

    impl Inputs {
        /// No cube, no far field, no flash, clear, open: what the composite reflected before.
        pub fn plain(fog: Vec3, storm: f32, dir_y: f32) -> Inputs {
            Inputs { fog, storm, overcast: 0.0, dir_y, cube: None, flash: Vec3::ZERO, far: Far::NONE, open: 1.0, surround: Vec3::ZERO }
        }
    }

    /// `wet_fallback`'s colour.
    pub fn fallback(i: &Inputs) -> Vec3 {
        let sky = sky(i.fog, i.storm);
        let overcast = i.overcast.clamp(0.0, 1.0);
        let sky_part = sky_part(i.dir_y);
        let flash = i.flash.max(Vec3::ZERO) * sky_part;
        let mut base = sky;
        if let Some((cubed, trust)) = i.cube {
            let env_w = trust.clamp(0.0, 1.0);
            if env_w > 0.0 {
                base = sky.lerp(cubed.lerp(sky, overcast * sky_part), env_w);
            }
        }
        base += flash;
        let screen = if i.far.sky { i.far.colour.lerp(sky + flash, overcast) } else { i.far.colour };
        let gain = (luma(screen) / luma(base).max(1.0e-4)).clamp(GAIN_LEAST, GAIN_MOST);
        let rest = base * (1.0 + (gain - 1.0) * i.far.carry);
        let env = rest.lerp(screen, i.far.direct);
        i.surround.lerp(env, i.open.clamp(0.0, 1.0))
    }

    /// `wet_glint_brdf`.
    pub fn glint_brdf(nh: f32, nl: f32, nv: f32, a: f32) -> f32 {
        let a2 = (a * a).max(1.0e-6);
        let q = nh * nh * (a2 - 1.0) + 1.0;
        let k = 0.5 * a;
        a2 / (std::f32::consts::PI * q * q) / (4.0 * (nl * (1.0 - k) + k) * (nv * (1.0 - k) + k))
    }

    /// `wet_lamps` on the table's texels (rain_light.rs `table_texels`), `lights` the uniform's
    /// `weather.y`: the film's side of [`lamp_pair`] alone.
    pub fn lamps(table: &[[f32; 4]], lights: f32, world: Vec3, n: Vec3, to_eye: Vec3, rough: f32) -> Vec3 {
        lamp_pair(table, lights, world, (n, rough, true), (n, rough, false), to_eye, &mut 0).0
    }

    /// `wet_lamp_pair`: one traversal of the table for the film (`film`: normal, roughness,
    /// asked) and the puddle's water (`pool`); the texels read are added to `reads`.
    pub fn lamp_pair(table: &[[f32; 4]], lights: f32, world: Vec3, film: (Vec3, f32, bool), pool: (Vec3, f32, bool), to_eye: Vec3, reads: &mut usize) -> (Vec3, Vec3) {
        let (n_film, rough_film, want_film) = film;
        let (n_pool, rough_pool, want_pool) = pool;
        if lights < 0.5 || !(want_film || want_pool) {
            return (Vec3::ZERO, Vec3::ZERO);
        }
        let mut load = |i: usize| {
            *reads += 1;
            Vec4::from_array(table[i])
        };
        let head = load(0);
        let count = (head.x as i32).clamp(0, crate::rain_light::MAX_LIGHTS as i32) as usize;
        let physical = head.y > 0.5;
        let r_film = rough_film.max(LAMP_ROUGH_LEAST);
        let a_film = r_film * r_film;
        let r_pool = rough_pool.max(LAMP_ROUGH_LEAST);
        let a_pool = r_pool * r_pool;
        let nv_film = n_film.dot(to_eye).max(1.0e-3);
        let nv_pool = n_pool.dot(to_eye).max(1.0e-3);
        let (mut sum_film, mut sum_pool) = (Vec3::ZERO, Vec3::ZERO);
        let mut used = 0;
        for i in 0..count {
            if used >= LAMP_EVAL {
                break;
            }
            let place = load(1 + 3 * i);
            let offset = place.truncate() - world;
            let d2 = offset.dot(offset);
            let r2 = place.w * place.w;
            if d2 >= r2 {
                continue;
            }
            let to_light = offset / d2.max(1.0e-4).sqrt();
            let nl_film = if want_film { n_film.dot(to_light) } else { 0.0 };
            let nl_pool = if want_pool { n_pool.dot(to_light) } else { 0.0 };
            if nl_film <= 0.0 && nl_pool <= 0.0 {
                continue;
            }
            used += 1;
            let lamp = load(2 + 3 * i);
            let cone = load(3 + 3 * i);
            let s = ((cone.truncate().dot(-to_light) - cone.w) / (lamp.w - cone.w).max(1.0e-4)).clamp(0.0, 1.0);
            let light = lamp.truncate().max(Vec3::ZERO) * (crate::rain_light::falloff(d2.sqrt(), place.w, physical) * s * s * std::f32::consts::PI);
            let h = (to_light + to_eye).normalize();
            if nl_film > 0.0 {
                sum_film += light * (glint_brdf(n_film.dot(h).max(0.0), nl_film, nv_film, a_film) * nl_film);
            }
            if nl_pool > 0.0 {
                sum_pool += light * (glint_brdf(n_pool.dot(h).max(0.0), nl_pool, nv_pool, a_pool) * nl_pool);
            }
        }
        (sum_film.min(Vec3::splat(LAMP_GLINT_MOST)), sum_pool.min(Vec3::splat(LAMP_GLINT_MOST)))
    }
}

// The second play test's shoreline: rain_puddle.wesl `wet_puddle_shore` and rain_wet.wesl
// `wet_top`, line for line (for the tests). --------------------------------------------------

#[cfg(test)]
mod shore_twin {
    use super::twin::smoothstep;
    use bevy::prelude::*;

    pub const PUDDLE_LARGE: f32 = 700.0;
    pub const PUDDLE_SMALL: f32 = 170.0;
    pub const PUDDLE_LARGE_SHARE: f32 = 0.7;
    pub const SHORE_MIDDLE: f32 = 0.015;
    pub const SHORE_SLOPE_LEAST: f32 = 0.0004;
    pub const SHORE_UNITS: f32 = 16.0;
    pub const SHORE_PX: f32 = 2.5;
    pub const GRAIN_LARGE: f32 = 40.0;
    pub const GRAIN_SMALL: f32 = 12.0;
    pub const GRAIN_LARGE_UNITS: f32 = 7.0;
    pub const GRAIN_SMALL_UNITS: f32 = 3.0;
    pub const GRAIN_SHADE_UNITS: f32 = 3.0;
    pub const SHORE_SINK: f32 = 24.0;
    pub const DAMP_UNITS: f32 = 40.0;
    pub const STILL_UNITS: f32 = 24.0;
    pub const SHORE_FAR: f32 = 10000.0;
    pub const COVER_FINE: f32 = 32.0;
    pub const LAYER_SOFT: f32 = 4.0;
    pub const PUDDLE_STEEP: f32 = 0.9;
    pub const FACE_UP_FROM: f32 = 0.7;
    pub const FACE_UP_TO: f32 = 0.85;
    pub const SHADE_MIDDLE: f32 = 0.5;

    fn hash(n: u32) -> u32 {
        let state = n.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
        let word = ((state >> ((state >> 28) + 4)) ^ state).wrapping_mul(277_803_737);
        (word >> 22) ^ word
    }

    fn cell_hash(c: IVec2, seed: u32) -> u32 {
        hash((c.x as u32) ^ hash((c.y as u32) ^ hash(seed)))
    }

    fn unit(h: u32) -> f32 {
        (h >> 8) as f32 / 16_777_216.0
    }

    /// `wet_noise_slope`; x alone is `wet_noise`.
    pub fn noise_slope(p: Vec2, seed: u32) -> Vec3 {
        let i = p.floor();
        let f = p - i;
        let u = f * f * (3.0 - 2.0 * f);
        let du = 6.0 * f * (1.0 - f);
        let c = i.as_ivec2();
        let a = unit(cell_hash(c, seed));
        let b = unit(cell_hash(c + IVec2::new(1, 0), seed));
        let d = unit(cell_hash(c + IVec2::new(0, 1), seed));
        let e = unit(cell_hash(c + IVec2::new(1, 1), seed));
        let k = a - b - d + e;
        let lo = a + (b - a) * u.x;
        let hi = d + (e - d) * u.x;
        Vec3::new(lo + (hi - lo) * u.y, du.x * (b - a + k * u.y), du.y * (d - a + k * u.x))
    }

    /// `wet_puddle_shore`: (water, damp, still, signed distance).
    pub fn shore(xz: Vec2, w: f32, footprint: f32, level01: f32, grain: f32) -> Vec4 {
        if w.is_nan() || w <= 0.0 {
            return Vec4::new(0.0, 0.0, 0.0, -SHORE_FAR);
        }
        let large = noise_slope(xz / PUDDLE_LARGE, 61);
        let small = noise_slope(xz / PUDDLE_SMALL, 62);
        let n = PUDDLE_LARGE_SHARE * large.x + (1.0 - PUDDLE_LARGE_SHARE) * small.x;
        let slope = PUDDLE_LARGE_SHARE * Vec2::new(large.y, large.z) / PUDDLE_LARGE + (1.0 - PUDDLE_LARGE_SHARE) * Vec2::new(small.y, small.z) / PUDDLE_SMALL;
        let level = super::puddle_level(w);
        let mut s = (n - level - SHORE_MIDDLE) / slope.length().max(SHORE_SLOPE_LEAST);
        let fine = 1.0 - smoothstep(0.25, 0.5, footprint.max(0.0) / GRAIN_SMALL);
        s += GRAIN_LARGE_UNITS * (2.0 * noise_slope(xz / GRAIN_LARGE, 63).x - 1.0);
        if fine > 0.0 {
            s += fine * GRAIN_SMALL_UNITS * (2.0 * noise_slope(xz / GRAIN_SMALL, 64).x - 1.0);
        }
        s += GRAIN_SHADE_UNITS * grain.clamp(-1.0, 1.0);
        s -= SHORE_SINK * (1.0 - level01.clamp(0.0, 1.0));
        let half = 0.5 * SHORE_UNITS.max(SHORE_PX * footprint.max(0.0));
        let pool = smoothstep(-half, half, s);
        let damp = smoothstep(-half - DAMP_UNITS, -half, s);
        let still = smoothstep(half, half + STILL_UNITS, s) * level01.clamp(0.0, 1.0);
        Vec4::new(pool, damp.max(pool), still, s)
    }

    /// One cover sub-square as `nvf_rain_texel` gives it: its top, or none known.
    pub type Texel = Option<f32>;

    /// `wet_top`: (layer, whole, up, any known), `grid` the sub-square at grid (x, -z) units.
    pub fn top(world: Vec3, n_up: f32, grid: impl Fn(Vec2) -> Texel) -> Vec4 {
        use crate::rain_ground::{LAYER_FAR, LAYER_NEAR};
        let g = Vec2::new(world.x, -world.z) / COVER_FINE - 0.5;
        let i = g.floor();
        let f = g - i;
        let mut sum = Vec3::ZERO;
        let mut h = [world.y; 4];
        for (k, hk) in h.iter_mut().enumerate() {
            let o = Vec2::new((k & 1) as f32, (k >> 1) as f32);
            if let Some(t) = grid((i + o + 0.5) * COVER_FINE) {
                let b = (Vec2::ONE - f) + (f - (Vec2::ONE - f)) * o;
                let dy = (world.y - t).abs();
                sum += b.x * b.y * Vec3::new(1.0, 1.0 - smoothstep(LAYER_NEAR, LAYER_FAR, dy), 1.0 - smoothstep(LAYER_NEAR - LAYER_SOFT, LAYER_NEAR + LAYER_SOFT, dy));
                if dy <= LAYER_FAR {
                    *hk = t;
                }
            }
        }
        if sum.x <= 0.0 {
            return Vec4::new(0.0, 0.0, n_up, 0.0);
        }
        let along = ((h[1] - h[0]) + ((h[3] - h[2]) - (h[1] - h[0])) * f.y) / COVER_FINE;
        let across = ((h[2] - h[0]) + ((h[3] - h[1]) - (h[2] - h[0])) * f.x) / COVER_FINE;
        let up = 1.0 / (1.0 + along * along + across * across).sqrt();
        Vec4::new(sum.y / sum.x, sum.z / sum.x, up, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `secs` seconds at `fps` with `rain` and `storm` held.
    fn run(mut w: RainWetness, fps: f32, secs: f32, rain: f32, storm: f32) -> RainWetness {
        let frames = (secs * fps).round() as usize;
        for _ in 0..frames {
            w = w.step(rain, storm, 1.0 / fps);
        }
        w
    }

    /// A storm, a lull, a shower and the drying after, at one frame rate.
    fn weather(fps: f32) -> Vec<RainWetness> {
        let mut w = RainWetness::DRY;
        let mut seen = Vec::new();
        for (secs, rain, storm) in [(40.0, 1.0, 0.6), (30.0, 0.0, 0.0), (60.0, 0.4, 0.0), (240.0, 0.0, 0.0)] {
            w = run(w, fps, secs, rain, storm);
            seen.push(w);
        }
        seen
    }

    #[test]
    fn the_stores_agree_at_30_60_and_144_frames() {
        let (a, b, c) = (weather(30.0), weather(60.0), weather(144.0));
        for ((x, y), z) in a.iter().zip(&b).zip(&c) {
            for (p, q) in [(x, y), (y, z), (x, z)] {
                assert!((p.film - q.film).abs() < 1e-3, "{p:?} {q:?}");
                assert!((p.water - q.water).abs() < 2e-3, "{p:?} {q:?}");
            }
        }
        // One long frame (a hitch) lands where many short ones do, for the film exactly.
        let long = RainWetness::DRY.step(1.0, 0.0, 30.0);
        let short = run(RainWetness::DRY, 60.0, 30.0, 1.0, 0.0);
        assert!((long.film - short.film).abs() < 1e-4, "{long:?} {short:?}");
    }

    #[test]
    fn the_film_wets_in_tens_of_seconds_and_dries_over_minutes() {
        let ten = run(RainWetness::DRY, 60.0, 10.0, 1.0, 0.0);
        let minute = run(RainWetness::DRY, 60.0, 60.0, 1.0, 0.0);
        assert!(ten.film > 0.2 && ten.film < 0.6, "{ten:?}");
        assert!(minute.film > 0.9, "{minute:?}");
        let wet = RainWetness { film: 1.0, water: 0.0 };
        let half_minute = run(wet, 60.0, 30.0, 0.0, 0.0);
        let five = run(wet, 60.0, 300.0, 0.0, 0.0);
        assert!(half_minute.film > 0.6, "still wet half a minute after: {half_minute:?}");
        assert!(five.film < 0.05, "dry after five minutes: {five:?}");
        // A storm wets faster than a shower of the same rain.
        assert!(run(RainWetness::DRY, 60.0, 10.0, 1.0, 1.0).film > ten.film);
        // A light shower wets less in the end.
        let light = run(RainWetness::DRY, 60.0, 600.0, 0.3, 0.0);
        assert!(light.film > 0.3 && light.film < 0.9, "{light:?}");
    }

    /// The stores are not the rain now: the film lags it both ways, and the water lags the film.
    #[test]
    fn film_and_water_are_kept_apart_from_the_rain_now() {
        let start = run(RainWetness::DRY, 60.0, 30.0, 1.0, 0.0);
        assert!(start.film > 0.6 && start.water < start.film / 3.0, "{start:?}");
        let long = run(start, 60.0, 600.0, 1.0, 0.0);
        assert!(long.water > 0.8, "{long:?}");
        // The rain stops at once; the stores do not.
        let next = long.step(0.0, 0.0, 1.0 / 60.0);
        assert!(next.film > 0.99 * long.film && next.water > 0.99 * long.water, "{next:?}");
        let after = run(long, 60.0, 180.0, 0.0, 0.0);
        assert!(after.water > after.film, "puddles outlast the film: {after:?}");
        assert!(after.water < long.water && after.film < long.film);
        // No water without a film first: a dry film fills nothing in its first instant.
        let first = RainWetness::DRY.step(1.0, 0.0, 1.0 / 60.0);
        assert!(first.water < first.film * 0.01, "{first:?}");
    }

    #[test]
    fn the_stores_stay_within_0_and_1_for_any_input() {
        for w in [RainWetness::DRY, RainWetness::FULL, RainWetness { film: f32::NAN, water: 7.0 }, RainWetness { film: -3.0, water: f32::INFINITY }] {
            for (rain, storm, dt) in [(1.0, 1.0, 1.0e6), (f32::NAN, 0.0, 0.016), (5.0, -2.0, 0.016), (0.5, f32::INFINITY, f32::INFINITY), (0.5, 0.5, -1.0), (0.5, 0.5, 0.0)] {
                let n = w.step(rain, storm, dt);
                assert!((0.0..=1.0).contains(&n.film) && (0.0..=1.0).contains(&n.water), "{w:?} {rain} {storm} {dt}: {n:?}");
            }
        }
        // Full rain for ever soaks both; none for ever dries both.
        let soaked = RainWetness::DRY.step(1.0, 1.0, 1.0e6);
        assert!(soaked.film > 0.999 && soaked.water > 0.99, "{soaked:?}");
        assert_eq!(RainWetness::FULL.step(0.0, 0.0, 1.0e6), RainWetness::DRY);
        // No time: nothing moves.
        let w = RainWetness { film: 0.4, water: 0.2 };
        assert_eq!(w.step(1.0, 0.0, 0.0), w);
        assert_eq!(relax(0.3, 0.0, 0.0, 1.0), (0.3, 0.3));
        let (next, mean) = relax(0.0, 1.0, 0.0, 1.0e-9);
        assert!(next >= 0.0 && mean >= 0.0 && mean <= next);
    }

    fn outdoors(worldspace: u32, travel: u64) -> Place {
        Place { outdoors: true, worldspace, travel }
    }

    fn inside(travel: u64) -> Place {
        Place { outdoors: false, worldspace: 0xDA726, travel }
    }

    #[test]
    fn a_trip_indoors_keeps_the_world_and_a_travel_outdoors_resets_it() {
        let mut t = PlaceTrack::default();
        assert!(!t.moved(outdoors(0xDA726, 0)), "the start");
        assert!(!t.moved(outdoors(0xDA726, 0)));
        // Through a door and back: two travels, the same world.
        assert!(!t.moved(inside(1)));
        assert!(!t.moved(inside(1)));
        assert!(!t.moved(outdoors(0xDA726, 2)));
        // A fast travel outdoors.
        assert!(t.moved(outdoors(0xDA726, 3)));
        assert!(!t.moved(outdoors(0xDA726, 3)));
        // Another worldspace, by a door or a travel.
        assert!(t.moved(outdoors(0x1234, 3)));
        assert!(!t.moved(inside(4)));
        assert!(t.moved(outdoors(0xDA726, 5)), "out into another worldspace than the one left");
    }

    #[test]
    fn indoors_holds_off_empties_and_a_reset_starts_dry_or_full() {
        let w = RainWetness { film: 0.7, water: 0.3 };
        assert_eq!(apply(w, Turn::Hold, Aid::None), w, "held indoors");
        assert_eq!(apply(w, Turn::Off, Aid::None), RainWetness::DRY);
        assert_eq!(apply(w, Turn::Off, Aid::Full), RainWetness::DRY, "the aid never draws with Advanced weather off");
        assert_eq!(apply(w, Turn::Reset, Aid::None), RainWetness::DRY);
        assert_eq!(apply(w, Turn::Reset, Aid::Full), RainWetness::FULL);
        assert!(apply(w, Turn::Step(1.0, 0.0, 1.0), Aid::None).film > w.film);
        assert!(!RainWetness::DRY.shows() && w.shows());
        assert!(RainWetness { film: 0.0, water: 0.01 }.shows(), "puddles alone are drawn");
    }

    #[test]
    fn the_test_aid_reads() {
        assert_eq!(parse_aid(None), Aid::None);
        assert_eq!(parse_aid(Some("0")), Aid::Off);
        assert_eq!(parse_aid(Some(" Full ")), Aid::Full);
        assert_eq!(parse_aid(Some("x")), Aid::None);
        assert_eq!(parse_aid(Some("full,film")), Aid::Full);
        assert_eq!(parse_aid(Some("class+0")), Aid::Off);
        assert_eq!(parse_view(Some("full, Film")), Some(View::Film));
        assert_eq!(parse_view(Some("class")), Some(View::Class));
        assert_eq!(parse_view(Some("water")), Some(View::Water));
        assert_eq!(parse_view(Some("Reflect")), Some(View::Reflect));
        assert_eq!(parse_view(Some("full,beads")), None, "the drops' view went with the drops");
        assert_eq!(parse_view(Some("full")), None);
        assert_eq!(parse_view(None), None);
        // The shader's codes.
        let source = include_str!("rain_wet.wesl");
        assert!(source.contains("if wet.look.x < 1.5 {") && source.contains("} else if wet.look.x < 2.5 {") && source.contains("} else if wet.look.x < 3.5 {"));
        assert!(source.contains("} else if wet.look.x < 4.5 {") && !source.contains("beads"));
        assert!(source.contains("if wet.look.x > 3.5 && puddle.x > 0.0 {"));
        assert_eq!((View::Class.code(), View::Film.code(), View::Water.code(), View::Reflect.code()), (1.0, 2.0, 3.0, 4.0));
    }

    /// A wait or a sleep is one step of its game time at the game's time scale; ordinary frames,
    /// a load (another clock source), the first reading and a clock set back are none.
    #[test]
    fn skipped_game_time_is_taken_in_one_step() {
        let hour = crate::cloud_archetypes::GAME_HOUR_TO_CLOUD_SECS as f32;
        let at = |h: f64| (Some(7u64), h);
        assert_eq!(skipped_secs(None, at(12.0), 0.016), 0.0, "the first reading");
        // A frame of ordinary play: 1/60 s at 30 game seconds a second.
        assert_eq!(skipped_secs(Some(at(12.0)), at(12.0 + 0.5 / 3600.0), 1.0 / 60.0), 0.0);
        // A long hitch is no wait.
        assert_eq!(skipped_secs(Some(at(12.0)), at(12.0 + 0.03), 3.6), 0.0);
        let eight = skipped_secs(Some(at(12.0)), at(20.0), 0.016);
        assert!((eight - 8.0 * hour).abs() < 0.1, "{eight}");
        assert_eq!(skipped_secs(Some((Some(7), 12.0)), (Some(8), 20.0), 0.016), 0.0, "a load is another clock");
        assert_eq!(skipped_secs(Some(at(20.0)), at(12.0), 0.016), 0.0, "set back");
        assert_eq!(skipped_secs(Some(at(0.0)), at(f64::NAN), 0.016), 0.0);
        let most = skipped_secs(Some(at(0.0)), at(1.0e9), 0.0);
        assert!((most - (JUMP_MOST_HOURS as f32) * hour).abs() < 1.0, "{most}");
        // Eight hours dry a soaked film and drain most standing water; in one step or many.
        let soaked = RainWetness::FULL;
        let after = soaked.step(0.0, 0.0, eight);
        assert!(after.film < 1e-3 && after.water < 0.15, "{after:?}");
        let parts = (0..8).fold(soaked, |w, _| w.step(0.0, 0.0, eight / 8.0));
        assert!((parts.film - after.film).abs() < 1e-4 && (parts.water - after.water).abs() < 1e-4);
    }

    /// The guess from the picture: bounded to `GUESS_LEAST`..1; a saturated brown darkens more
    /// than a neutral grey, and a neutral highlight less again; a sunset tint does not make a
    /// grey road look saturated.
    #[test]
    fn the_guessed_material_is_bounded_and_ranks_as_it_should() {
        let white = [1.0, 1.0, 1.0];
        let brown = twin::guess([0.30, 0.18, 0.08], 0.5, white);
        let grey = twin::guess([0.25, 0.25, 0.25], 0.5, white);
        let highlight = twin::guess([0.9, 0.9, 0.9], 2.4, white);
        assert!((brown - 1.0).abs() < 1e-3, "{brown}");
        assert!(grey < brown && highlight < grey, "{brown} {grey} {highlight}");
        let sunset = [1.0, 0.6, 0.35];
        let road = twin::guess([0.30 * 1.0, 0.30 * 0.6, 0.30 * 0.35], 0.5, sunset);
        assert!((road - grey).abs() < 1e-3, "the road lit by a sunset: {road} {grey}");
        for r in [0.0, 0.01, 0.2, 1.0, 1.7, 3.0, 50.0] {
            for c in [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.5, 0.5, 0.5], [0.2, 0.3, 0.9], [9.0, 9.0, 9.0]] {
                for fog in [white, sunset, [0.02, 0.03, 0.08], [0.0, 0.0, 0.0]] {
                    let p = twin::guess(c, r, fog);
                    assert!((GUESS_LEAST - 1e-5..=1.0 + 1e-5).contains(&p), "{c:?} {r} {fog:?}: {p}");
                }
            }
        }
        assert!((GUESS_LEAST - twin::GUESS_GREY * (1.0 - twin::GUESS_SHINE_CUT)).abs() < 1e-6);
    }

    /// With the surface buffer: rough dielectrics are porous, glossy ones sealed, metal neither
    /// darkens nor gains the full film; a dielectric at a grazing angle is not taken for metal.
    #[test]
    fn porosity_follows_the_gloss_and_metal_never_darkens() {
        let (soil, _) = twin::known(0.9, 0.04, 0.0, 0.8);
        let (tile, _) = twin::known(0.15, 0.05, 0.0, 0.8);
        let (chrome, metal) = twin::known(0.15, 0.85, 0.0, 0.8);
        // A rough metal in a dark corner: its weight is next to nothing, its own metallic says metal.
        let (dark, dark_metal) = twin::known(0.6, 0.02, 1.0, 0.8);
        assert!(dark_metal > 0.99 && dark < 1e-3, "{dark} {dark_metal}");
        assert!(soil > 0.99 && (tile - twin::SEALED_POROSITY).abs() < 1e-3, "{soil} {tile}");
        assert!(metal > 0.99 && chrome < 1e-3, "{metal} {chrome}");
        let mut last = 0.0;
        for k in 0..=20 {
            let (p, m) = twin::known(k as f32 / 20.0, 0.04, 0.0, 0.9);
            assert!(p >= last - 1e-6 && m < 1e-3, "{k}: {p} {m}");
            last = p;
        }
        // A smooth dielectric seen at a grazing angle reflects much; still not metal.
        let grazing = twin::schlick(twin::F0_DIELECTRIC, 0.05, 0.1);
        assert!(twin::known(0.1, grazing, 0.0, 0.05).1 < 1e-3);
        // The film: stronger on sealed surfaces, as before on porous ones, weaker on metal.
        assert!((twin::film_share(1.0, 0.0) - 1.0).abs() < 1e-6);
        assert!(twin::film_share(twin::SEALED_POROSITY, 0.0) > 1.0);
        assert!(twin::film_share(0.0, 1.0) < 1.0);
    }

    /// The spots: none and full stay; between, the film shows where the noise is low first, more
    /// as it rises, and never where it would not show without them at full.
    #[test]
    fn the_film_wets_and_dries_as_spots() {
        for n in [0.0, 0.3, 0.7, 1.0] {
            assert_eq!(twin::spots(0.0, n), 0.0);
            assert_eq!(twin::spots(1.0, n), 1.0);
            let mut last = 0.0;
            for k in 0..=20 {
                let s = twin::spots(k as f32 / 20.0, n);
                assert!(s >= last - 1e-6 && (0.0..=1.0).contains(&s), "{n} {k}: {s}");
                last = s;
            }
        }
        // A light film: the low places wet, the high ones dry.
        assert!(twin::spots(0.3, 0.1) > 0.3 && twin::spots(0.3, 0.9) == 0.0);
    }

    #[test]
    fn puddles_fill_from_the_noises_peaks_as_the_water_stands() {
        assert!(puddle_level(0.0) > 1.0, "dry: above every peak of a 0..1 noise");
        let mut last = puddle_level(0.0);
        for k in 1..=10 {
            let l = puddle_level(k as f32 / 10.0);
            assert!(l < last, "a lower level, so wider puddles, as the water rises");
            last = l;
        }
        assert!(puddle_level(1.0) > 0.5, "never most of the ground");
        assert_eq!(puddle_level(f32::NAN), puddle_level(0.0));
    }


    /// The view carries the camera's cube only while the wet pass draws: off, dry or without a
    /// cube, none (extract_cube then takes a stale one away).
    #[test]
    fn the_cube_is_carried_only_while_the_pass_draws() {
        // Not written with the type's name before a brace: environment_light's tests hold that only
        // that module makes one, and read the sources for it.
        let light = { type Light = EnvironmentMapLight; Light { intensity: 900.0, rotation: Quat::from_rotation_y(0.5), ..Default::default() } };
        let cube = wet_cube(Some(&light), true).expect("drawing: the cube");
        assert_eq!((cube.intensity, cube.rotation), (900.0, light.rotation));
        assert!(wet_cube(Some(&light), false).is_none(), "not drawing: none, whatever the camera has");
        assert!(wet_cube(None, true).is_none() && wet_cube(None, false).is_none());
        let mut wet = RainWet::default();
        assert!(!wet.draws(), "a camera's uniform starts not drawing");
        wet.air.w = 1.0;
        assert!(wet.draws());
    }

    /// Off is off: a camera's uniform starts with nothing of the weather in it (no overcast, no
    /// lamp: the table not read), and with nothing new (clear, no cube, no far field, no flash,
    /// open) the fallback is the colour the composite reflected before, exactly; with a flash on
    /// an upward way, that colour plus the flash, as before.
    #[test]
    fn with_nothing_new_the_fallback_is_the_old_sky() {
        use reflect_twin::*;
        let off = RainWet::default();
        assert_eq!(off.weather, Vec4::ZERO);
        assert!(!off.draws());
        for (fog, storm) in [(Vec3::new(0.5, 0.55, 0.6), 0.0), (Vec3::new(0.2, 0.2, 0.22), 1.0), (Vec3::ZERO, 0.3)] {
            for y in [-0.9, -0.05, 0.1, 0.6, 1.0] {
                let old = fog * (1.0 - 0.15 * storm);
                assert_eq!(fallback(&Inputs::plain(fog, storm, y)), old, "{fog} {storm} {y}");
            }
            let flash = Vec3::new(0.8, 0.8, 1.0);
            let lit = fallback(&Inputs { flash, ..Inputs::plain(fog, storm, 0.9) });
            assert!((lit - (fog * (1.0 - 0.15 * storm) + flash)).abs().max_element() < 1e-6, "{lit}");
        }
        // The overcast share: bounded, the rain and the storm raise it, nonsense is none.
        assert_eq!(overcast_share(0.0, 0.0, 0.0), 0.0);
        assert_eq!(overcast_share(0.2, 0.9, 0.1), 0.9);
        assert_eq!(overcast_share(0.55, 0.0, 0.7), 0.7);
        assert_eq!(overcast_share(5.0, 0.0, 0.0), 1.0);
        assert_eq!(overcast_share(f32::NAN, f32::NAN, f32::NAN), 0.0);
        assert_eq!(overcast_share(f32::NAN, 0.4, 0.0), 0.4);
    }

    /// The reflected sky follows the weather: under an overcast sky the cube's sky part comes
    /// toward the weather's grey sky (darker and less saturated than a clear day's blue), its
    /// ground part stays as lit, and a clear sky leaves the cube as it is.
    #[test]
    fn the_reflected_sky_follows_the_weather() {
        use reflect_twin::*;
        let chroma = |c: Vec3| (c.max_element() - c.min_element()) / c.max_element().max(1e-6);
        let clear_cube = Vec3::new(0.45, 0.65, 1.4);
        let storm_fog = Vec3::new(0.22, 0.23, 0.25);
        let at = |overcast: f32, y: f32| fallback(&Inputs { overcast, cube: Some((clear_cube, 1.0)), ..Inputs::plain(storm_fog, 0.8, y) });
        assert!((at(0.0, 0.8) - clear_cube).abs().max_element() < 1e-6, "clear: the cube as it is");
        let mut last = at(0.0, 0.8);
        for k in 1..=10 {
            let now = at(k as f32 / 10.0, 0.8);
            assert!(luma(now) <= luma(last) + 1e-6 && chroma(now) <= chroma(last) + 1e-6, "{k}: {now} after {last}");
            last = now;
        }
        assert!(luma(last) < 0.5 * luma(clear_cube) && chroma(last) < 0.2, "overcast: {last}");
        // The ground part of the cube (a way below the horizon) is left as lit.
        assert!((at(1.0, -0.5) - clear_cube).abs().max_element() < 1e-6);
        // Without a cube the weather's sky itself: a storm's fog, darker in a storm.
        let plain = |storm: f32| fallback(&Inputs::plain(storm_fog, storm, 0.8));
        assert!(luma(plain(1.0)) < luma(plain(0.0)));
        // A cube trusted less (after a cut) gives way to the weather's sky.
        let half = fallback(&Inputs { cube: Some((clear_cube, 0.5)), ..Inputs::plain(storm_fog, 0.8, 0.8) });
        assert!((half - (sky(storm_fog, 0.8) + clear_cube) * 0.5).abs().max_element() < 1e-6);
    }

    /// Where the trace gives out (the picture's edge, the march's end) what is left, the cube or
    /// the sky colour, meets the hit at its brightness: the far field's brightness is carried onto
    /// it. Tolerance: 1e-3 of the hit's luma, for a cube from 0.3 to 3.5 times as bright as the hit
    /// (within GAIN_LEAST..GAIN_MOST); past those bounds it is held to them. The carry runs past
    /// the edge from the edge's own pixel and fades out over FAR_OUTSIDE of the picture.
    #[test]
    fn a_miss_meets_a_hit_at_the_same_brightness() {
        use reflect_twin::*;
        let hit = Vec3::new(0.30, 0.28, 0.25);
        for scale in [0.3, 0.7, 1.0, 2.0, 3.5] {
            let cubed = Vec3::new(0.5, 0.7, 1.2) * (scale * luma(hit) / luma(Vec3::new(0.5, 0.7, 1.2)));
            for cube in [Some((cubed, 1.0)), None] {
                for direct in [0.0, 0.4, 1.0] {
                    let far = Far { colour: hit, direct, carry: 1.0, sky: false };
                    let fog = if cube.is_some() { Vec3::splat(0.6) } else { cubed };
                    let env = fallback(&Inputs { cube, far, ..Inputs::plain(fog, 0.0, 0.5) });
                    for t in 0..=10 {
                        let a = t as f32 / 10.0;
                        let shown = env.lerp(hit, a);
                        let err = (luma(shown) - luma(hit)).abs() / luma(hit);
                        assert!(err < 1e-3, "scale {scale} direct {direct} trace {a}: {err}");
                    }
                }
            }
        }
        // Past the gain's bound: held to it.
        let far = Far { colour: hit, direct: 0.0, carry: 1.0, sky: false };
        let bright = fallback(&Inputs { cube: Some((hit * 10.0, 1.0)), far, ..Inputs::plain(Vec3::ONE, 0.0, 0.5) });
        assert!((luma(bright) / luma(hit) - 10.0 * GAIN_LEAST).abs() < 1e-3);
        // Without the carry the seam the brief names: the cube's own brightness.
        let seam = fallback(&Inputs { cube: Some((hit * 3.0, 1.0)), far: Far { carry: 0.0, ..far }, ..Inputs::plain(Vec3::ONE, 0.0, 0.5) });
        assert!((luma(seam) / luma(hit) - 3.0).abs() < 1e-3);
        // The far field's weights across the picture's edge: the direct use fades out at the edge
        // as the trace does, the carry stays whole there and fades out past it, smoothly.
        let (direct, carry) = far_weights(0.0, 1.0e9, 300.0, 0.1);
        assert_eq!((direct, carry), (0.0, 1.0), "at the edge: no direct use, the whole carry");
        assert_eq!(far_weights(0.3, 1.0e9, 300.0, 0.1), (1.0, 1.0), "well inside");
        let mut last = 1.0;
        for k in 0..=20 {
            let (_, c) = far_weights(-FAR_OUTSIDE * k as f32 / 20.0, 1.0e9, 300.0, 0.1);
            assert!(c <= last + 1e-6, "{k}: {c}");
            last = c;
        }
        assert_eq!(far_weights(-FAR_OUTSIDE, 1.0e9, 300.0, 0.1), (0.0, 0.0));
        // Something near (the player, a post): no far field, so no wrong carry.
        assert_eq!(far_weights(0.3, 300.0 * FAR_FROM, 300.0, 0.1), (0.0, 0.0));
        assert!(far_weights(0.3, 300.0 * FAR_TO, 300.0, 0.1).1 > 0.99);
    }

    /// Rougher wet surfaces take a blurrier and dimmer reflection: the cube's mip rises, the
    /// far field's sharp share and the Fresnel weight fall, never the other way.
    #[test]
    fn rougher_film_reflects_blurrier_and_dimmer() {
        use reflect_twin::*;
        let (mut mip, mut sharp, mut weight) = (-1.0, 2.0, 2.0);
        for k in 0..=20 {
            let rough = k as f32 / 20.0;
            let m = level(rough, 7.0);
            let (s, _) = far_weights(0.3, 1.0e9, 300.0, rough);
            let w = twin::schlick(F0_WATER, 0.3, rough);
            assert!(m >= mip && s <= sharp && w <= weight + 1e-6, "{rough}: {m} {s} {w}");
            (mip, sharp, weight) = (m, s, w);
        }
        assert!(level(0.75, 7.0) > 3.0 * level(0.1, 7.0), "a steep film's reflection is a blur");
        assert_eq!(far_weights(0.3, 1.0e9, 300.0, FAR_ROUGH_TO).0, 0.0, "no sharp picture on rough film");
        assert_eq!(far_weights(0.3, 1.0e9, 300.0, FAR_ROUGH_FROM).0, 1.0);
    }

    /// A flash brightens what lacks it (the sky colour, the cube) by its own light on the sky
    /// part of the way, and nothing without one; the picture's far field already holds it.
    #[test]
    fn a_flash_adds_and_without_one_nothing_changes() {
        use reflect_twin::*;
        let flash = Vec3::new(1.5, 1.5, 1.8);
        let cube = Some((Vec3::new(0.3, 0.35, 0.5), 1.0));
        let base = Inputs { cube, overcast: 0.6, ..Inputs::plain(Vec3::splat(0.25), 0.5, 0.7) };
        assert_eq!(fallback(&Inputs { flash: Vec3::ZERO, ..base }), fallback(&base));
        let lit = fallback(&Inputs { flash, ..base });
        assert!((lit - fallback(&base) - flash).abs().max_element() < 1e-5, "{lit}");
        // Down a way below the horizon (the ground part): no flash in the reflection of ground.
        let low = Inputs { dir_y: -0.5, ..base };
        assert_eq!(fallback(&Inputs { flash, ..low }), fallback(&low));
        // Where the far field stands whole, it is the picture (lit by the flash already).
        let screen = Far { colour: Vec3::splat(0.4), direct: 1.0, carry: 1.0, sky: false };
        assert!((fallback(&Inputs { flash, far: screen, ..base }) - screen.colour).abs().max_element() < 1e-6);
    }

    /// Shelter (the cover grid's exposure as the composite has it) takes sky out of the
    /// reflection, toward the surface's own lit colour: never black, the open share monotone.
    #[test]
    fn sheltered_wet_ground_reflects_less_sky() {
        use reflect_twin::*;
        assert_eq!(open(0.0), SHELTER_SKY_KEEP);
        assert!((open(1.0) - 1.0).abs() < 1e-6 && open(f32::INFINITY) == open(1.0));
        let surround = Vec3::splat(0.05);
        let sky_way = Inputs { surround, ..Inputs::plain(Vec3::splat(0.6), 0.0, 0.8) };
        let mut last = 0.0;
        for k in 0..=10 {
            let e = k as f32 / 10.0;
            let r = fallback(&Inputs { open: open(e), ..sky_way });
            assert!(luma(r) >= last - 1e-6 && luma(r) >= luma(surround), "{e}: {r}");
            last = luma(r);
        }
        assert!(luma(fallback(&Inputs { open: open(0.0), ..sky_way })) < 0.5 * luma(fallback(&sky_way)));
    }

    /// The lamps' glints: none without the table's lights (or with the uniform saying none), at
    /// most LAMP_EVAL lights in range a pixel, a channel at most LAMP_GLINT_MOST, none from below
    /// the water, strongest along the mirror's way, and the glint's term the same with the light
    /// and the eye swapped.
    #[test]
    fn lamp_glints_are_bounded_symmetric_and_need_lights() {
        use crate::rain_light::{table_texels, Lamp, MAX_LIGHTS};
        use reflect_twin::*;
        for nh in [0.0, 0.3, 0.9, 1.0] {
            for (nl, nv) in [(0.1, 0.9), (0.5, 0.2), (1.0, 0.05)] {
                for a in [0.01, 0.0324, 0.25] {
                    let (x, y) = (glint_brdf(nh, nl, nv, a), glint_brdf(nh, nv, nl, a));
                    assert!((x - y).abs() <= 1e-6 * x.abs().max(1.0), "{nh} {nl} {nv} {a}: {x} {y}");
                }
            }
        }
        let n = Vec3::Y;
        let to_eye = Vec3::new(1.0, 0.3, 0.0).normalize();
        let mirror = Vec3::new(-to_eye.x, to_eye.y, -to_eye.z);
        let lamp = |key: u64, at: Vec3, colour: f32| (Lamp { key, position: at, range: 900.0, colour: Vec3::splat(colour), held: colour, cone: None }, 1.0);
        let one = table_texels(&[lamp(1, mirror * 300.0, 0.02)], false, 1.0);
        let lit = lamps(&one, 1.0, Vec3::ZERO, n, to_eye, LAMP_POOL_FROM);
        assert!(lit.max_element() > 0.0, "{lit}");
        assert_eq!(lamps(&one, 0.0, Vec3::ZERO, n, to_eye, 0.1), Vec3::ZERO, "the uniform says no light");
        let empty = crate::rain_light::empty_table();
        assert_eq!(lamps(&empty, 1.0, Vec3::ZERO, n, to_eye, 0.1), Vec3::ZERO, "an empty table");
        // Off the mirror's way, less.
        let aside = table_texels(&[lamp(1, Vec3::new(0.3, 0.3, 1.0).normalize() * 300.0, 0.02)], false, 1.0);
        assert!(lamps(&aside, 1.0, Vec3::ZERO, n, to_eye, 0.1).max_element() < lit.max_element());
        // Below the water: nothing.
        let below = table_texels(&[lamp(1, Vec3::new(-1.0, -0.3, 0.0) * 300.0, 5.0)], false, 1.0);
        assert_eq!(lamps(&below, 1.0, Vec3::ZERO, n, to_eye, 0.1), Vec3::ZERO);
        // A full table in range: only the first LAMP_EVAL count, and the sum is capped.
        let faint: Vec<_> = (0..MAX_LIGHTS as u64).map(|k| lamp(k + 1, mirror * 300.0 + Vec3::new(0.0, k as f32, 0.0), 0.001)).collect();
        let all = lamps(&table_texels(&faint, false, 1.0), 1.0, Vec3::ZERO, n, to_eye, 0.1);
        let first = lamps(&table_texels(&faint[..LAMP_EVAL], false, 1.0), 1.0, Vec3::ZERO, n, to_eye, 0.1);
        assert!(all.max_element() > 0.0 && (all - first).abs().max_element() < 1e-6, "{all} {first}");
        let bright: Vec<_> = (0..MAX_LIGHTS as u64).map(|k| lamp(k + 1, mirror * 300.0, 50.0)).collect();
        for physical in [false, true] {
            let capped = lamps(&table_texels(&bright, physical, 1.0), 1.0, Vec3::ZERO, n, to_eye, 0.0);
            assert!(capped.max_element() <= LAMP_GLINT_MOST && capped.max_element() > 0.0, "{capped}");
        }
        // The gates the composite uses: a puddle from LAMP_POOL_FROM, film from LAMP_FILM_FROM.
        const { assert!(LAMP_POOL_FROM < LAMP_FILM_FROM && LAMP_FILM_FROM <= 1.0) };
    }

    /// One traversal for the film and the pool (phase 4 review): each side as its own scan gives
    /// it where only that side's lights count, no read when neither side is asked, and at most
    /// 1 + MAX_LIGHTS + 2 LAMP_EVAL texels (25) a pixel for both, where two scans read up to 50.
    #[test]
    fn the_film_and_the_pool_share_one_traversal() {
        use crate::rain_light::{table_texels, Lamp, MAX_LIGHTS};
        use reflect_twin::*;
        const POOL_ROUGH: f32 = 0.05;
        let n = Vec3::Y;
        let np = Vec3::new(0.1, 1.0, -0.05).normalize();
        let to_eye = Vec3::new(1.0, 0.3, 0.0).normalize();
        let mirror = Vec3::new(-to_eye.x, to_eye.y, -to_eye.z);
        let lamp = |key: u64, at: Vec3, colour: f32| (Lamp { key, position: at, range: 900.0, colour: Vec3::splat(colour), held: colour, cone: None }, 1.0);
        let few = table_texels(&[lamp(1, mirror * 300.0, 0.02), lamp(2, Vec3::new(0.3, 0.3, 1.0).normalize() * 300.0, 0.05)], false, 1.0);
        let (film, pool) = lamp_pair(&few, 1.0, Vec3::ZERO, (n, 0.3, true), (np, POOL_ROUGH, true), to_eye, &mut 0);
        assert!((film - lamps(&few, 1.0, Vec3::ZERO, n, to_eye, 0.3)).abs().max_element() < 1e-6, "{film}");
        assert!((pool - lamps(&few, 1.0, Vec3::ZERO, np, to_eye, POOL_ROUGH)).abs().max_element() < 1e-6, "{pool}");
        assert!(film.max_element() > 0.0 && pool.max_element() > 0.0);
        let (none_film, none_pool) = lamp_pair(&few, 1.0, Vec3::ZERO, (n, 0.3, false), (np, POOL_ROUGH, false), to_eye, &mut 0);
        assert_eq!((none_film, none_pool), (Vec3::ZERO, Vec3::ZERO));
        let (_, alone) = lamp_pair(&few, 1.0, Vec3::ZERO, (n, 0.3, false), (np, POOL_ROUGH, true), to_eye, &mut 0);
        assert_eq!(alone, pool, "the pool alone as with the film");
        // A full table in range on both sides: at most 25 reads.
        let full: Vec<_> = (0..MAX_LIGHTS as u64).map(|k| lamp(k + 1, mirror * 300.0 + Vec3::new(0.0, k as f32, 0.0), 0.01)).collect();
        let mut reads = 0;
        lamp_pair(&table_texels(&full, false, 1.0), 1.0, Vec3::ZERO, (n, 0.3, true), (np, POOL_ROUGH, true), to_eye, &mut reads);
        assert!(reads <= 1 + MAX_LIGHTS + 2 * LAMP_EVAL && reads <= 25, "{reads}");
    }

    /// rain_wet.wesl's reflection lines and constants, as the CPU twins above have them; the
    /// lamp table bound and read only through `wet_lamps`; the darkening untouched by the weather.
    #[test]
    fn the_shader_reflects_as_the_twins_do() {
        use reflect_twin::*;
        let source = include_str!("rain_wet.wesl").replace("\r\n", "\n");
        for (name, value) in [
            ("SKY_PART_FROM", SKY_PART_FROM),
            ("SKY_PART_TO", SKY_PART_TO),
            ("FAR_FROM", FAR_FROM),
            ("FAR_TO", FAR_TO),
            ("FAR_ROUGH_FROM", FAR_ROUGH_FROM),
            ("FAR_ROUGH_TO", FAR_ROUGH_TO),
            ("FAR_EDGE", FAR_EDGE),
            ("FAR_OUTSIDE", FAR_OUTSIDE),
            ("GAIN_LEAST", GAIN_LEAST),
            ("GAIN_MOST", GAIN_MOST),
            ("SHELTER_SKY_KEEP", SHELTER_SKY_KEEP),
            ("LAMP_ROUGH_LEAST", LAMP_ROUGH_LEAST),
            ("LAMP_GLINT_MOST", LAMP_GLINT_MOST),
            ("LAMP_POOL_FROM", LAMP_POOL_FROM),
            ("LAMP_FILM_FROM", LAMP_FILM_FROM),
            ("REFLECT_RISE_LEAST", REFLECT_RISE_LEAST),
            ("STORM_SKY", STORM_SKY),
            ("F0_WATER", F0_WATER),
        ] {
            assert!(source.contains(&format!("const {name}: f32 = {value:?};")), "{name}");
        }
        assert!(source.contains(&format!("const LAMP_EVAL: i32 = {LAMP_EVAL};")));
        assert!((shader_f32(&source, "WET_PI") - std::f32::consts::PI).abs() < 1e-6);
        let optics = include_str!("rain_optics.wesl");
        assert!(optics.contains(&format!("const NVF_OPTICS_GRAZE: f32 = {REFLECT_RISE_LEAST:?};")), "the trace's own rise");
        assert!(optics.contains(&format!("const NVF_OPTICS_ROUGH_LEAST: f32 = {ROUGH_LEAST:?};")));
        assert!(optics.contains("let level = clamp(max(rough, NVF_OPTICS_ROUGH_LEAST), 0.0, 1.0) * max(view.env.y, 0.0);"), "the mip `level` mirrors");
        for line in [
            // The fallback, line for line with `reflect_twin::fallback`.
            "let sky_part = smoothstep(SKY_PART_FROM, SKY_PART_TO, dir.y);",
            "let flash = max(wet.flash.rgb, vec3<f32>(0.0)) * sky_part;",
            "let env_w = select(0.0, clamp(wet.env.z, 0.0, 1.0), wet.env.x > 0.0);",
            "let cubed = nvf_puddle_env(cube, cube_sampler, wet_puddle_view(), dir, rough);",
            "base = mix(sky, mix(cubed, sky, overcast * sky_part), env_w);",
            "base += flash;",
            "let screen = select(far.colour, mix(far.colour, sky + flash, overcast), far.sky > 0.5);",
            "let gain = clamp(wet_luma(screen) / max(wet_luma(base), 1.0e-4), GAIN_LEAST, GAIN_MOST);",
            "let rest = base * mix(1.0, gain, far.carry);",
            "let env = mix(rest, screen, far.direct);",
            "return WetEnv(mix(surround, env, clamp(open, 0.0, 1.0)), vec4<f32>(far.direct, env_w, far.carry, sky_part));",
            "return wet.fog_colour.rgb * (1.0 - STORM_SKY * clamp(wet.wet.w, 0.0, 1.0));",
            // The far field's weights, as `reflect_twin::far_weights`.
            "let reach = 1.0 - smoothstep(0.0, FAR_OUTSIDE, -inside);",
            "let far = smoothstep(FAR_FROM * dist, FAR_TO * dist, there);",
            "let sharp = 1.0 - smoothstep(FAR_ROUGH_FROM, FAR_ROUGH_TO, rough);",
            "let edge = smoothstep(0.0, FAR_EDGE, inside);",
            "return WetFar(colour, far * sharp * edge, far * reach, select(0.0, 1.0, there >= wet.origin.w));",
            // The lamps, as `reflect_twin::lamp_pair`: one traversal for the film and the pool.
            "if wet.weather.y < 0.5 || !(want_film || want_pool) {",
            "let count = clamp(i32(head.x), 0, NVF_RAIN_LIGHT_MAX);",
            "let r_film = max(rough_film, LAMP_ROUGH_LEAST);",
            "let r_pool = max(rough_pool, LAMP_ROUGH_LEAST);",
            "if used >= LAMP_EVAL {",
            "let nl_film = select(0.0, dot(n_film, to_light), want_film);",
            "let nl_pool = select(0.0, dot(n_pool, to_light), want_pool);",
            "if nl_film <= 0.0 && nl_pool <= 0.0 {",
            "let s = clamp((dot(cone.xyz, -to_light) - cone.w) / max(lamp.w - cone.w, 1.0e-4), 0.0, 1.0);",
            "let light = max(lamp.rgb, vec3<f32>(0.0)) * (nvf_rain_light_falloff(d2, r2, physical) * s * s * WET_PI);",
            "g.film += light * (wet_glint_brdf(max(dot(n_film, h), 0.0), nl_film, nv_film, a_film) * nl_film);",
            "g.pool += light * (wet_glint_brdf(max(dot(n_pool, h), 0.0), nl_pool, nv_pool, a_pool) * nl_pool);",
            "g.film = min(g.film, vec3<f32>(LAMP_GLINT_MOST));",
            "g.pool = min(g.pool, vec3<f32>(LAMP_GLINT_MOST));",
            "return wet_lamp_pair(world, n, rough, true, n, rough, false, to_eye).film;",
            "return a2 / (WET_PI * q * q) / (4.0 * (nl * (1.0 - k) + k) * (nv * (1.0 - k) + k));",
            // The composite: shelter by the exposure already read, the lamps on strong film and on
            // puddles where the trace finds nothing, one traversal; no film where a pool replaces it.
            "let open = mix(SHELTER_SKY_KEEP, 1.0, clamp(exposure, 0.0, 1.0));",
            "let film_seen = sheen > 1.0e-4 && pool < 1.0;",
            "let glints = wet_lamp_pair(world, n, rough, film_seen && w_film * keep >= LAMP_FILM_FROM, np, NVF_PUDDLE_ROUGH, pool >= LAMP_POOL_FROM, to_eye);",
            "if film_seen {",
            "film_env = wet_fallback(wet_reflect_way(-to_eye, n, n), rough, dist, open, surf).colour;",
            "film_env += glints.film;",
            "let glint = glints.pool * (1.0 - mirror.a);",
            "var out_w = mix(surf_w * k, wet_to_space(film_env), wet_weight_in_space(sheen));",
            "import nvforever::rain_light::{nvf_rain_light_falloff, NVF_RAIN_LIGHT_MAX};",
            "import nvforever::rain_optics::{nvf_puddle_env, nvf_puddle_aniso};",
            // A pixel with neither film nor puddle leaves (the drops' exception is gone).
            "if w_film < 1.0e-3 && puddle.y < 1.0e-3 && !viewing {",
        ] {
            assert!(source.contains(line), "{line}");
        }
        // The table read only in `wet_lamp_pair` (one traversal a pixel); the fallback and the
        // lamps called where the twins say.
        assert_eq!(source.matches("textureLoad(light_table, ").count(), 4);
        assert_eq!(source.matches("wet_fallback(").count(), 4, "defined once; the film, the puddle and the view");
        assert_eq!(source.matches("wet_lamps(").count(), 2, "defined once; the view");
        assert_eq!(source.matches("wet_lamp_pair(").count(), 3, "defined once; `wet_lamps` and the composite, once");
        let film_at = source.find("let glints = wet_lamp_pair(").expect("the composite's one traversal");
        assert!(film_at < source.find("film_env += glints.film;").unwrap() && film_at < source.find("let glint = glints.pool * (1.0 - mirror.a);").unwrap());
        assert_eq!(source.matches("wet_far(").count(), 2, "defined once, called once");
        // The darkening is the diffuse part's alone: no weather, flash or shelter in it.
        let dark = source.lines().find(|l| l.contains("let k = wet_factor_in_space(")).expect("the darkening");
        assert!(!dark.contains("weather") && !dark.contains("open") && !dark.contains("flash"), "{dark}");
        // The rain_light constants the lamps loop shares.
        let light = include_str!("rain_light.wesl");
        assert!(light.contains(&format!("const NVF_RAIN_LIGHT_MAX: i32 = {};", crate::rain_light::MAX_LIGHTS)));
        assert!(light.contains("fn nvf_rain_light_falloff(d2: f32, r2: f32, physical: bool) -> f32"));
    }

    /// The draw is a reader of the copy, sorted before any mesh at any distance in the world.
    #[test]
    fn the_pass_sorts_first_among_the_readers() {
        const { assert!(SORT_BIAS < -crate::rain_haze::FAR_LIMIT * 100.0) };
    }

    /// The ground map's share and the exposure the composite takes, as the CPU twins have them:
    /// whole on the map's own surface; in the layer's fade band scaled by the place's own
    /// exposure (the film) and its own receiver test (the puddles: rain_ground.rs `yielded`), so a
    /// covered floor 32 units under a wet top takes none of it; beyond the grid the layer's line
    /// as far as it holds, the unknown share for the rest, once (rain_cover.rs `Exposure::share`).
    #[test]
    fn the_map_yields_off_its_surface_and_the_unknown_counts_once() {
        let source = include_str!("rain_wet.wesl").replace("\r\n", "\n");
        for line in [
            "let layer = top.x;",
            "return vec4<f32>(held, up * rim * layer * known, top.y);",
            "sum += b.x * b.y * vec3<f32>(1.0, 1.0 - smoothstep(LAYER_NEAR, LAYER_FAR, dy), 1.0 - smoothstep(LAYER_NEAR - LAYER_SOFT, LAYER_NEAR + LAYER_SOFT, dy));",
            "let whole = clamp(held.w, 0.0, 1.0);",
            "if held.z < 0.999 || whole < 1.0 {",
            "let mapped = mix(held.z * exposure, held.z, whole);",
            "var water_here = mix(water, held.y, mapped);",
            "if max(water, held.y) > 0.0 && ground_flat > 0.0 {",
            "let pooled = mix(mapped * own, mapped, whole);",
            "water_here = mix(water, held.y, pooled);",
            "let line = nvf_rain_slanted(cover, at, wet.air.xy);",
            "return mix(UNKNOWN_OPEN, clamp(line.x, 0.0, 1.0), clamp(line.y, 0.0, 1.0));",
        ] {
            assert!(source.contains(line), "{line}");
        }
        // The composite's lines on the CPU: the film's share and the puddles' share, by the share
        // of the map's own surface (`wet_top` y; 1 within LAYER_NEAR - LAYER_SOFT of every top
        // about the place, 0 past LAYER_NEAR + LAYER_SOFT): at 0 and 1 rain_ground.rs `yielded`.
        use crate::rain_ground::{yielded, LAYER_NEAR};
        use shore_twin::LAYER_SOFT;
        let whole_at = |dy: f32| 1.0 - twin::smoothstep(LAYER_NEAR - LAYER_SOFT, LAYER_NEAR + LAYER_SOFT, dy.abs());
        let composite = |z: f32, whole: f32, exposure: f32, own: f32| {
            let mapped = z * exposure + (z - z * exposure) * whole;
            let pooled = if mapped < 0.999 || whole < 1.0 { mapped * own + (mapped - mapped * own) * whole } else { mapped };
            (mapped, pooled)
        };
        for (z, dy, exposure, own) in [(0.5, -32.0, 0.0, 0.0), (0.5, -32.0, 1.0, 1.0), (0.5, -32.0, 1.0, 0.0), (0.8, -8.0, 0.0, 0.0), (0.3, 40.0, 0.6, 0.5), (1.0, 0.0, 0.0, 0.0)] {
            let (mapped, pooled) = composite(z, whole_at(dy), exposure, own);
            assert_eq!(mapped, yielded(z, dy, exposure), "{z} {dy} {exposure}");
            assert_eq!(pooled, yielded(yielded(z, dy, exposure), dy, own), "{z} {dy} {exposure} {own}");
        }
        // A covered floor 32 under a wet top (raw share a half): no film, no water from the map.
        let (mapped, pooled) = composite(0.5, whole_at(-32.0), 0.0, 0.0);
        assert_eq!((mapped, pooled), (0.0, 0.0), "a dry floor however wet the top");
        // Between, no step: across the band the shares move by small steps only.
        let mut last = composite(0.7, whole_at(LAYER_NEAR - LAYER_SOFT), 0.2, 0.4);
        for i in 1..=80 {
            let now = composite(0.7, whole_at(LAYER_NEAR - LAYER_SOFT + i as f32 * 0.1), 0.2, 0.4);
            assert!((now.0 - last.0).abs() < 0.03 && (now.1 - last.1).abs() < 0.03, "{i}: {last:?} {now:?}");
            last = now;
        }
        // Beyond the grid: the line as far as it holds, the unknown share for the rest, as the
        // CPU's exposure over a square not sampled gives it to the ground.
        for (line, hold) in [(0.0, 0.5), (0.0, 0.0), (1.0, 0.25), (0.3, 1.0)] {
            let shader = UNKNOWN_OPEN + (line - UNKNOWN_OPEN) * hold;
            let cpu = crate::rain_ground::open_share(crate::rain_cover::Exposure::blend(line, hold, 1.0, 0.0));
            assert!((shader - cpu).abs() < 1e-6, "{line} {hold}: {shader} {cpu}");
        }
    }

    /// The uniform's fields, in order, as rain_wet.wesl declares `Wet`, its bindings, the
    /// shelter it reads and the constants the CPU side shares with it.
    #[test]
    fn the_shader_declares_the_uniform_the_bindings_and_the_constants() {
        let source = include_str!("rain_wet.wesl").replace("\r\n", "\n");
        let start = source.find("struct Wet {").expect("struct Wet");
        let end = start + source[start..].find("\n}").expect("the struct's end");
        let fields: Vec<&str> = source[start..end].lines().skip(1).map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("//")).collect();
        let names = ["view_x", "view_y", "view_z", "origin", "viewport", "wet", "air", "fog", "fog_colour", "flash", "shift", "ground", "look", "wind", "env", "env_rotation", "weather"];
        let mut expected: Vec<String> = names.iter().map(|n| format!("{n}: vec4<f32>,")).collect();
        // The footsteps' slots last (puddle_step.rs), an array of vec4 (stride 16).
        expected.push(format!("steps: array<vec4<f32>, {}>,", crate::puddle_step::SLOTS));
        assert_eq!(fields, expected);
        assert_eq!(RainWet::min_size().get(), (names.len() + crate::puddle_step::SLOTS) as u64 * 16);
        assert!(source.contains(&format!("const STEP_SLOTS: u32 = {}u;", crate::puddle_step::SLOTS)));
        // The footsteps' rings: one call site, the live count from look.z, faded by the footprint
        // as the rain's rings are, added to the water's slope and the sum bounded.
        for line in [
            "let live = u32(clamp(wet.look.z, 0.0, f32(STEP_SLOTS)));",
            "slope += wet_step_rings(xz - s.xy, s.z, s.w);",
            "let fade = smoothstep(STEP_RESOLVE_FROM, STEP_RESOLVE_TO, 2.0 * STEP_RING_WIDTH / max(footprint, 1.0e-6));",
            "let slope = nvf_puddle_slope_still(world.xz, footprint, aniso, rain, wet.air.z, wet.wind, still) + wet_steps_slope(world.xz, footprint);",
            "return select(slope, slope * (STEP_SLOPE_MOST / max(len, 1.0e-6)), len > STEP_SLOPE_MOST);",
            "import nvforever::rain_puddle::{wet_step_rings, STEP_RING_WIDTH};",
        ] {
            assert!(source.contains(line), "{line}");
        }
        assert_eq!(source.matches("wet_step_rings(").count(), 1);
        assert_eq!(source.matches("wet_steps_slope(").count(), 2, "defined once, called once");
        for (name, value) in [("STEP_RESOLVE_FROM", 2.0_f32), ("STEP_RESOLVE_TO", 4.0), ("STEP_SLOPE_MOST", 0.6)] {
            assert!(source.contains(&format!("const {name}: f32 = {value:?};")), "{name}");
        }
        let optics = include_str!("rain_optics.wesl");
        assert!(optics.contains("const NVF_OPTICS_RESOLVE_FROM: f32 = 2.0;") && optics.contains("const NVF_OPTICS_RESOLVE_TO: f32 = 4.0;"));
        assert!(optics.contains("const NVF_OPTICS_SLOPE_MOST: f32 = 0.6;"), "the same bound as the optics' own");
        assert!(source.contains("@group(0) @binding(0) var<uniform> wet: Wet;"));
        assert!(source.contains("@if(MULTISAMPLED) @group(0) @binding(1) var depth: texture_depth_multisampled_2d;"));
        assert!(source.contains("@if(!MULTISAMPLED) @group(0) @binding(1) var depth: texture_depth_2d;"));
        assert!(source.contains("@group(0) @binding(2) var scene: texture_2d<f32>;"));
        assert!(source.contains("@group(0) @binding(3) var cover: texture_2d<f32>;"));
        assert!(source.contains("@group(0) @binding(4) var ground: texture_2d<f32>;"));
        assert!(source.contains("@group(0) @binding(5) var ground_sampler: sampler;"));
        assert!(source.contains("@group(0) @binding(6) var surface_0: texture_2d<f32>;"));
        assert!(source.contains("@group(0) @binding(7) var surface_1: texture_2d<f32>;"));
        assert!(source.contains("@group(0) @binding(8) var cube: texture_cube<f32>;"));
        assert!(source.contains("@group(0) @binding(9) var cube_sampler: sampler;"));
        assert!(source.contains("@group(0) @binding(10) var light_table: texture_2d<f32>;"));
        // The cube as rain_optics.wesl takes it, the fields in its order.
        assert!(source.contains("NvfPuddleView(wet.view_x, wet.view_y, wet.view_z, wet.viewport, wet.shift, wet.env, wet.env_rotation)"));
        assert!(source.contains("fn rain_wet(in: FullscreenVertexOutput)"), "the entry point the pipeline names");
        // Shelter: the film's exposure and the puddles' ground both ask the cover grid, and an
        // unknown square never holds a puddle; the ground's map stands in for both where it holds
        // the place, never multiplied with them (no shading twice).
        assert!(source.contains("import nvforever::rain_cover::{nvf_rain_known, nvf_rain_open, nvf_rain_open_coarse, nvf_rain_slanted, nvf_rain_surface, nvf_rain_top};"));
        assert!(source.contains("import nvforever::rain_puddle::{wet_noise, wet_puddle_shore};"));
        assert!(source.contains("import nvforever::rain_optics::{NvfPuddleView, nvf_puddle_footprint, nvf_puddle_slope_still, nvf_puddle_reflect, NVF_PUDDLE_REFLECT_WORTH, NVF_PUDDLE_ROUGH};"));
        assert!(source.contains("exposure = wet_exposure(world, n, mix(COVER_LIFT_BAND, 1.0, whole));"));
        assert!(source.contains("if whole < 1.0 || mapped < 0.999 {"), "off the map's own surface the receiver always counts");
        assert!(source.contains("let film_here = mix(film * exposure, held.x, mapped);"));
        assert!(source.contains("let w_film = clamp(wet_spots(film_here, world.xz, dist) * wet_face(n), 0.0, 1.0);"));
        assert!(source.contains("let own = wet_receiver(world);"));
        assert!(source.contains("receiver = mix(own, 1.0, pooled);"));
        // The shore (rain_puddle.wesl `wet_puddle_shore`, `shore_twin::shore`) at the world's
        // (x, z), the flatness from the cover grid's tops (`wet_top`), the face still turned up.
        for line in [
            "let shore = wet_puddle_shore(world.xz, water_here, footprint, level01, shade);",
            "puddle = vec4<f32>(shore.xy * (ground_flat * receiver), shore.z * receiver, shore.w);",
            "let level01 = smoothstep(FLAT_FROM, FLAT_TO, top.z);",
            "let ground_flat = smoothstep(PUDDLE_STEEP, FLAT_FROM, top.z) * smoothstep(FACE_UP_FROM, FACE_UP_TO, n.y) * near;",
            "let shade = clamp(1.0 - wet_luma(shown.rgb) / max(SHADE_MIDDLE * wet_luma(wet.fog_colour.rgb), 1.0e-4), -1.0, 1.0);",
            "if wet.ground.z > 0.5 || (near > 0.0 && n.y > FACE_UP_FROM) {",
            "let held = wet_ground(world, n, top);",
        ] {
            assert!(source.contains(line), "{line}");
        }
        assert_eq!(source.matches("wet_puddle_shore(").count(), 1, "one call");
        assert_eq!(source.matches("wet_top(").count(), 2, "defined once, called once");
        assert!(source.contains("return known * open * (1.0 - below);"));
        // The material: darkening by porosity, the film apart from it.
        assert!(source.contains("let k = wet_factor_in_space(1.0 - DARKEN * soak * kind.porosity * dark_keep);"));
        assert!(source.contains("let film_share = mix(SEALED_SHEEN, 1.0, kind.porosity) * mix(1.0, METAL_SHEEN, kind.metal);"));
        // One call site each for the water's pattern and its reflection (nvforever::rain_optics);
        // the rain at the place (never under a roof), the footprint by the face's cosine; the
        // trace only where it is worth it; the flash once, in the sky's colour.
        assert_eq!(source.matches("nvf_puddle_slope_still(").count(), 1);
        assert_eq!(source.matches("nvf_puddle_reflect(").count(), 1);
        assert_eq!(source.matches("wet_water_slope(world, dist, cos_v, rain, still)").count(), 1);
        assert_eq!(source.matches("wet_water_normal(world, dist, cos_v, wet_rain_here(world, exposure, mapped), puddle.z)").count(), 2);
        assert!(source.contains("nvf_puddle_slope_still(world.xz, footprint, aniso, rain, wet.air.z, wet.wind, still)"));
        assert!(source.contains("let aniso = nvf_puddle_aniso(world - wet.origin.xyz, cos_v, wet.view_y.w, wet.viewport.w);"));
        assert!(source.contains("nvf_puddle_footprint(dist, cos_v, wet.view_y.w, wet.viewport.w)"));
        assert_eq!(source.matches("wet_water_reflection(c.xyz, np, n, pool * reflect_share, dist, open, surf)").count(), 1);
        assert_eq!(source.matches("if worth < NVF_PUDDLE_REFLECT_WORTH {").count(), 1);
        assert_eq!(source.matches("if worth >= NVF_PUDDLE_REFLECT_WORTH {").count(), 1, "the reflection view's own");
        assert!(source.contains("return vec4<f32>(mix(env, r.rgb, a), a);"));
        assert_eq!(source.matches("wet.flash").count(), 1, "the flash once");
        assert!(!source.contains("RIPPLE_") && !source.contains("fn wet_ripples"), "the rings are rain_optics.wesl's");
        // The material: the buffer, else the cover grid's class, else the guess.
        assert!(source.contains("return wet_class_material(wet_cover_class(world, n), wet_guess(surf, rel));"));
        // The class: only facing up on the grid's top, read where the world noise moves it, the
        // cover's codes as the classes (rain_cover.rs `Surface::code`).
        assert!(source.contains("if n.y < CLASS_UP || abs(world.y - nvf_rain_top(cover, world)) > LAYER_NEAR {"));
        assert!(source.contains("return u32(clamp(round(nvf_rain_surface(cover, at)), 0.0, f32(WET_CLASS_METAL)));"));
        use crate::rain_cover::Surface;
        for (name, s) in [("WET_CLASS_UNKNOWN", Surface::Unknown), ("WET_CLASS_SOIL", Surface::Absorbent), ("WET_CLASS_HARD", Surface::Hard), ("WET_CLASS_METAL", Surface::Metal)] {
            assert!(source.contains(&format!("const {name}: u32 = {}u;", s.code())), "{name}");
        }
        // The caps: no mirror, no store past 1, the first person and the sky left alone.
        assert!(source.contains("min(wet_fresnel(cos_v, rough) * film_share, SHEEN_MOST)"));
        assert!(source.contains("min(wet_fresnel(dot(np, to_eye), 0.0), PUDDLE_REFLECT_MOST)"));
        assert!(source.contains("let film = clamp(wet.wet.x, 0.0, 1.0);"));
        assert!(source.contains("let water = clamp(wet.wet.y, 0.0, 1.0);"));
        assert!(source.contains("import nvf_assets::first_person_depth::FIRST_PERSON_DEPTH_SHARE;"));
        assert!(source.contains("if c.w <= 0.0 || c.w > FIRST_PERSON_FROM {"));
        for (name, value) in [
            ("UNKNOWN_OPEN", UNKNOWN_OPEN),
            ("PUDDLE_FAR", PUDDLE_FAR),
            ("SHEEN_MOST", SHEEN_MOST),
            ("PUDDLE_REFLECT_MOST", PUDDLE_REFLECT_MOST),
            ("DARKEN", DARKEN),

            ("SPOT", SPOT),
            ("SEALED_ROUGH", twin::SEALED_ROUGH),
            ("POROUS_ROUGH", twin::POROUS_ROUGH),
            ("SEALED_POROSITY", twin::SEALED_POROSITY),
            ("METAL_FROM", twin::METAL_FROM),
            ("METAL_TO", twin::METAL_TO),
            ("F0_DIELECTRIC", twin::F0_DIELECTRIC),
            ("GUESS_GREY", twin::GUESS_GREY),
            ("GUESS_SAT_FROM", twin::GUESS_SAT_FROM),
            ("GUESS_SAT_TO", twin::GUESS_SAT_TO),
            ("GUESS_SHINE_FROM", twin::GUESS_SHINE_FROM),
            ("GUESS_SHINE_TO", twin::GUESS_SHINE_TO),
            ("GUESS_SHINE_CUT", twin::GUESS_SHINE_CUT),
            ("SEALED_SHEEN", twin::SEALED_SHEEN),
            ("METAL_SHEEN", twin::METAL_SHEEN),
            ("GROUND_CELL", crate::rain_ground::CELL),
            ("GROUND_SIDE", crate::rain_ground::SIDE as f32),
            ("GROUND_RIM_FROM", crate::rain_ground::RIM_FROM),
            ("GROUND_RIM_TO", crate::rain_ground::RIM_TO),
            ("LAYER_NEAR", crate::rain_ground::LAYER_NEAR),
            ("LAYER_FAR", crate::rain_ground::LAYER_FAR),
            ("GROUND_LEAST", crate::rain_ground::LEAST),
            ("COVER_LIFT_UP", crate::rain_ground::LIFT),
        ] {
            assert!(source.contains(&format!("const {name}: f32 = {value:?};")), "{name}");
        }
        // The puddles' place, in its own module.
        let puddle = include_str!("rain_puddle.wesl");
        for (name, value) in [("PUDDLE_EMPTY", PUDDLE_EMPTY), ("PUDDLE_FULL", PUDDLE_FULL)] {
            assert!(puddle.contains(&format!("const {name}: f32 = {value:?};")), "{name}");
        }
        assert!(puddle.contains("fn wet_puddle(xz: vec2<f32>, w: f32) -> vec2<f32>"));
        assert!(puddle.contains("fn wet_puddle_level(w: f32) -> f32"));
        assert!(!puddle.contains("@group") && !puddle.contains("@binding"), "no bindings of its own");
        assert!(!source.contains("fn wet_puddle(") && !source.contains("const PUDDLE_EMPTY"), "defined once");
        const { assert!(SHEEN_MOST < 0.5 && PUDDLE_REFLECT_MOST <= 0.5 && DARKEN < 0.6, "never a mirror, never black") };
        const { assert!(PUDDLE_FAR < crate::rain_cover::SQUARE * crate::rain_cover::SIDE as f32 / 2.0, "puddles inside the cover grid") };
    }

    /// The shoreline's and the smooth top's constants and lines are the twins'.
    #[test]
    fn the_shore_is_the_twins() {
        use shore_twin::*;
        let puddle = include_str!("rain_puddle.wesl").replace("\r\n", "\n");
        let source = include_str!("rain_wet.wesl").replace("\r\n", "\n");
        for (name, value) in [
            ("PUDDLE_LARGE", PUDDLE_LARGE),
            ("PUDDLE_SMALL", PUDDLE_SMALL),
            ("PUDDLE_LARGE_SHARE", PUDDLE_LARGE_SHARE),
            ("PUDDLE_SHORE_MIDDLE", SHORE_MIDDLE),
            ("PUDDLE_SHORE_SLOPE_LEAST", SHORE_SLOPE_LEAST),
            ("PUDDLE_SHORE_UNITS", SHORE_UNITS),
            ("PUDDLE_SHORE_PX", SHORE_PX),
            ("PUDDLE_GRAIN_LARGE", GRAIN_LARGE),
            ("PUDDLE_GRAIN_SMALL", GRAIN_SMALL),
            ("PUDDLE_GRAIN_LARGE_UNITS", GRAIN_LARGE_UNITS),
            ("PUDDLE_GRAIN_SMALL_UNITS", GRAIN_SMALL_UNITS),
            ("PUDDLE_GRAIN_SHADE_UNITS", GRAIN_SHADE_UNITS),
            ("PUDDLE_SHORE_SINK", SHORE_SINK),
            ("PUDDLE_DAMP_UNITS", DAMP_UNITS),
            ("PUDDLE_STILL_UNITS", STILL_UNITS),
            ("PUDDLE_SHORE_FAR", SHORE_FAR),
        ] {
            assert!(puddle.contains(&format!("const {name}: f32 = {value:?};")), "{name}");
        }
        for (name, value) in [("COVER_FINE", COVER_FINE), ("LAYER_SOFT", LAYER_SOFT), ("PUDDLE_STEEP", PUDDLE_STEEP), ("FACE_UP_FROM", FACE_UP_FROM), ("FACE_UP_TO", FACE_UP_TO), ("SHADE_MIDDLE", SHADE_MIDDLE)] {
            assert!(source.contains(&format!("const {name}: f32 = {value:?};")), "{name}");
        }
        assert_eq!(COVER_FINE, crate::rain_cover::FINE, "the cover grid's sub-square");
        const { assert!(LAYER_SOFT < crate::rain_ground::LAYER_NEAR && PUDDLE_STEEP < 0.95 && FACE_UP_TO < PUDDLE_STEEP) };
        for line in [
            "var s = (n - level - PUDDLE_SHORE_MIDDLE) / max(length(slope), PUDDLE_SHORE_SLOPE_LEAST);",
            "let fine = 1.0 - smoothstep(0.25, 0.5, max(footprint, 0.0) / PUDDLE_GRAIN_SMALL);",
            "s -= PUDDLE_SHORE_SINK * (1.0 - clamp(level01, 0.0, 1.0));",
            "let rim = 0.5 * max(PUDDLE_SHORE_UNITS, PUDDLE_SHORE_PX * max(footprint, 0.0));",
            "let still = smoothstep(rim, rim + PUDDLE_STILL_UNITS, s) * clamp(level01, 0.0, 1.0);",
            "return vec3<f32>(value, du.x * (b - a + k * u.y), du.y * (d - a + k * u.x));",
        ] {
            assert!(puddle.contains(line), "{line}");
        }
        for line in [
            "let g = vec2<f32>(world.x, -world.z) / COVER_FINE - 0.5;",
            "let t = nvf_rain_texel(cover, (i + o + 0.5) * COVER_FINE);",
            "let along = mix(h.y - h.x, h.w - h.z, f.y) / COVER_FINE;",
            "let across = mix(h.z - h.x, h.w - h.y, f.x) / COVER_FINE;",
        ] {
            assert!(source.contains(line), "{line}");
        }
        // The noise's value is `wet_noise`'s, its slope the value's own (a small step).
        for i in 0..400 {
            let p = Vec2::new(i as f32 * 0.137 - 20.0, (i * 13 % 97) as f32 * 0.21 - 9.0);
            let v = noise_slope(p, 61);
            let e = 1.0e-3;
            let dx = (noise_slope(p + Vec2::X * e, 61).x - noise_slope(p - Vec2::X * e, 61).x) / (2.0 * e);
            let dy = (noise_slope(p + Vec2::Y * e, 61).x - noise_slope(p - Vec2::Y * e, 61).x) / (2.0 * e);
            assert!((0.0..=1.0).contains(&v.x) && (v.y - dx).abs() < 0.02 && (v.z - dy).abs() < 0.02, "{p}: {v} {dx} {dy}");
        }
    }

    /// The places a shore crosses along a line, and the width (units) over which the water rises
    /// from a tenth to nine tenths there.
    fn shore_widths(w: f32, footprint: f32) -> Vec<f32> {
        let mut widths = Vec::new();
        for row in 0..40 {
            let z = row as f32 * 313.0 - 6000.0;
            let mut from: Option<f32> = None;
            let mut last = shore_twin::shore(Vec2::new(-4000.0, z), w, footprint, 1.0, 0.0).x;
            for i in 1..16000 {
                let x = -4000.0 + i as f32 * 0.5;
                let now = shore_twin::shore(Vec2::new(x, z), w, footprint, 1.0, 0.0).x;
                if last < 0.1 && now >= 0.1 {
                    from = Some(x);
                }
                if now >= 0.9 && last < 0.9 {
                    widths.extend(from.take().map(|f| x - f));
                }
                if now < 0.1 {
                    from = None;
                }
                last = now;
            }
        }
        widths
    }

    /// The second play test's hard edges: the water rises over several units, never a step, and
    /// never under 2.5 pixels far off; at no water none at all.
    #[test]
    fn the_shore_is_soft() {
        let near = shore_widths(0.7, 0.3);
        assert!(near.len() > 20, "{} shores crossed", near.len());
        let mean = near.iter().sum::<f32>() / near.len() as f32;
        // A tenth to nine tenths of a smoothstep over 16 units is about 9; the grain and the
        // noise's curvature widen and narrow it [design bounds].
        assert!(near.iter().all(|w| *w >= 3.0), "{near:?}");
        assert!((7.0..30.0).contains(&mean), "{mean}");
        // Far off (a pixel 12 units across) the shore spans at least 2.5 pixels.
        let far = shore_widths(0.7, 12.0);
        let far_mean = far.iter().sum::<f32>() / far.len().max(1) as f32;
        assert!(far_mean > mean && far_mean >= 0.5 * 2.5 * 12.0, "{far_mean} against {mean}");
        // Before: the old shore (0.03 of noise) was some 7 to 20 units at these gradients but a
        // pixel's step far off; dry is dry.
        for i in 0..2000 {
            let p = Vec2::new(i as f32 * 3.7, i as f32 * -1.3);
            assert_eq!(shore_twin::shore(p, 0.0, 0.3, 1.0, 0.0).x, 0.0);
            let s = shore_twin::shore(p, 0.6, 0.3, 1.0, 0.0);
            assert!((0.0..=1.0).contains(&s.x) && s.y >= s.x && (0.0..=1.0).contains(&s.z) && s.z <= s.x, "{p}: {s}");
        }
    }

    /// The shore is broken: the grain moves it by world noise, so the line it follows is not the
    /// smooth contour of the puddles' noise; the surface's shade moves it too, and ground short of
    /// level draws it in.
    #[test]
    fn the_shore_is_broken_by_grain() {
        let mut moved = 0;
        let mut total = 0;
        for i in 0..4000 {
            let p = Vec2::new(i as f32 * 1.9 - 3000.0, (i * 37 % 4001) as f32 * 1.3 - 2000.0);
            let s = shore_twin::shore(p, 0.7, 0.3, 1.0, 0.0);
            let large = shore_twin::noise_slope(p / shore_twin::PUDDLE_LARGE, 61);
            let small = shore_twin::noise_slope(p / shore_twin::PUDDLE_SMALL, 62);
            let n = 0.7 * large.x + 0.3 * small.x;
            let slope = 0.7 * Vec2::new(large.y, large.z) / 700.0 + 0.3 * Vec2::new(small.y, small.z) / 170.0;
            let bare = (n - puddle_level(0.7) - shore_twin::SHORE_MIDDLE) / slope.length().max(shore_twin::SHORE_SLOPE_LEAST);
            if bare.abs() < 30.0 {
                total += 1;
                if (s.w - bare).abs() > 2.0 {
                    moved += 1;
                }
            }
        }
        assert!(total > 50 && moved * 2 > total, "{moved} of {total} moved by the grain");
        let p = Vec2::new(812.0, -333.0);
        let dark = shore_twin::shore(p, 0.7, 0.3, 1.0, 1.0).w;
        let light = shore_twin::shore(p, 0.7, 0.3, 1.0, -1.0).w;
        assert!((dark - light - 2.0 * shore_twin::GRAIN_SHADE_UNITS).abs() < 1e-3, "darker reaches further");
        let sloped = shore_twin::shore(p, 0.7, 0.3, 0.0, 0.0).w;
        let level = shore_twin::shore(p, 0.7, 0.3, 1.0, 0.0).w;
        assert!((level - sloped - shore_twin::SHORE_SINK).abs() < 1e-3);
    }

    /// The wind's ripples stand only in deep, level water: none on the shore's thin edge, none
    /// short of level, whole some way in.
    #[test]
    fn ripples_stand_only_in_deep_water() {
        let mut deep = 0;
        for i in 0..6000 {
            let p = Vec2::new(i as f32 * 2.3 - 7000.0, (i * 53 % 6007) as f32 * 1.7 - 5000.0);
            let s = shore_twin::shore(p, 0.8, 0.3, 1.0, 0.0);
            if s.x < 0.999 {
                assert_eq!(s.z, 0.0, "{p}: ripples on a thin edge {s}");
            }
            deep += usize::from(s.z >= 1.0);
            assert_eq!(shore_twin::shore(p, 0.8, 0.3, 0.0, 0.0).z, 0.0, "none short of level");
        }
        assert!(deep > 0, "whole in deep water");
    }

    /// The smooth top: whole on the map's own surface, none off its layer, a step of the cover's top
    /// fades across a sub-square instead of cutting along its edge, and the ground's flatness is
    /// the tops' slope, not a triangle's.
    #[test]
    fn the_top_fades_over_a_sub_square() {
        use shore_twin::{top, COVER_FINE};
        // Level ground at 0 everywhere: whole, level.
        let flat = top(Vec3::new(100.0, 0.0, -77.0), 0.3, |_| Some(0.0));
        assert_eq!(flat, Vec4::new(1.0, 1.0, 1.0, 1.0));
        // Nothing known: none, the depth normal's up kept.
        assert_eq!(top(Vec3::new(100.0, 0.0, -77.0), 0.3, |_| None), Vec4::new(0.0, 0.0, 0.3, 0.0));
        // A slope of 1 in 8 (x up): the up component is 8 over the square root of 65 wherever
        // the place lies, the place's own height following the tops.
        let ramp = |g: Vec2| Some(g.x / 8.0);
        for x in [3.0, 17.0, 40.0, 64.5] {
            let t = top(Vec3::new(x, x / 8.0, -10.0), 0.9, ramp);
            assert!((t.z - 8.0 / 65f32.sqrt()).abs() < 1e-4 && t.y == 1.0, "{x}: {t}");
        }
        // A 24-unit step of the top at grid x 0 (a kerb): the map's own surface fades across
        // the sub-square either side, by small steps.
        let kerb = |g: Vec2| -> Option<f32> { Some(if g.x < 0.0 { 0.0 } else { 24.0 }) };
        let mut last = top(Vec3::new(-COVER_FINE * 1.5, 0.0, 5.0), 1.0, kerb).y;
        assert_eq!(last, 1.0);
        for i in 1..=192 {
            let x = -COVER_FINE * 1.5 + i as f32 * 0.5;
            let now = top(Vec3::new(x, 0.0, 5.0), 1.0, kerb).y;
            assert!((now - last).abs() <= 0.05, "{x}: {last} to {now}");
            last = now;
        }
        assert_eq!(last, 0.0, "past the kerb the lower ground is off the map's surface");
    }
    /// The value of `const NAME: f32 = v;` in a shader's source.
    fn shader_f32(source: &str, name: &str) -> f32 {
        let head = format!("const {name}: f32 = ");
        let line = source.lines().find(|l| l.starts_with(&head)).unwrap_or_else(|| panic!("{name}"));
        line[head.len()..].trim_end_matches(';').trim().parse().unwrap_or_else(|e| panic!("{name}: {e}"))
    }

    /// Vegetation wets itself (veg_wet.rs) and marks its pixels in the colour target's alpha; the
    /// composite reads the mark from the copy and leaves those pixels alone (no darkening or sheen
    /// twice), with or without the surface buffer. The mark survives an 8-bit and a half-float
    /// target; a multisampled edge resolves to its share; every other surface (alpha 1) is no
    /// plant; with the vegetation map off (its first state) no mark is written.
    #[test]
    fn vegetation_is_left_to_its_own_look() {
        let wet = include_str!("rain_wet.wesl").replace("\r\n", "\n");
        let veg = include_str!("veg_wet.wesl").replace("\r\n", "\n");
        let tree = include_str!("tree.wesl").replace("\r\n", "\n");
        let grass = include_str!("grass.wesl").replace("\r\n", "\n");
        let nif = include_str!("../../nvf-assets/src/nif_material.wesl").replace("\r\n", "\n");
        // One mark on every side, the CPU twin's: plants and actors write the same code.
        let (mark, veg_mark, nif_actor) = (shader_f32(&wet, "OWNER_MARK"), shader_f32(&veg, "VEG_WET_MARK"), shader_f32(&nif, "NVF_WET_ACTOR_MARK"));
        assert_eq!(mark, veg_mark);
        assert_eq!(mark, nif_actor, "one code for plants and actors");
        assert!((mark - twin::OWNER_MARK).abs() < 1e-6, "{mark}");
        assert!((shader_f32(&wet, "MARK_LOWEST") - twin::MARK_LOWEST).abs() < 1e-6);
        assert!((shader_f32(&wet, "MARK_HIGHEST") - twin::MARK_HIGHEST).abs() < 1e-6);
        for solid in [shader_f32(&wet, "MARK_SOLID"), shader_f32(&veg, "VEG_WET_SOLID"), shader_f32(&nif, "NVF_WET_SOLID")] {
            assert_eq!(solid, twin::MARK_SOLID);
        }
        assert!(!wet.contains("const ACTOR_MARK") && !wet.contains("PLANT_WHOLE"), "no second code, no partial share");
        // The writers: the main pass only (the fragments are !PREPASS_PIPELINE), only with
        // Advanced weather on and the map on, the mark only where the fragment owns its pixel; a
        // non-owning coverage from VEG_WET_SOLID whole only while the map is on (the composite
        // may draw), else exactly as authored.
        assert!(veg.contains("return textureLoad(map, vec2<i32>(0, VEG_SIDE), 0).x > 0.5;"));
        assert!(tree.contains("let veg_wetting = veg_live && veg_wet_on(veg_wet_map);"));
        assert!(tree.contains("    if veg_wetting {\n        veg_own = true;"));
        assert!(tree.contains("let veg_live = globals.nvf_weather.x > 0.5;"));
        assert!(tree.contains("@if(SOFT_EDGES) veg_own = edge >= VEG_WET_SOLID;"));
        assert!(tree.contains("@if(SOFT_EDGES) out.color.a = select(select(edge, 1.0, veg_wetting && edge >= VEG_WET_SOLID), VEG_WET_MARK, veg_own);"));
        assert!(tree.contains("@if(!SOFT_EDGES) out.color.a = select(1.0, VEG_WET_MARK, veg_own);"));
        assert!(tree.contains("veg_wet_on, VEG_WET_MARK, VEG_WET_SOLID"));
        assert!(grass.contains("@if(!PREPASS_PIPELINE) if globals.nvf_weather.x > 0.5 && veg_wet_on(veg_wet_map) {"));
        assert!(grass.contains("@if(GRASS_COVERAGE) veg_own = veg_own && coverage >= VEG_WET_SOLID;"));
        assert!(grass.contains("if veg_own && veg_w > 0.0 {"));
        assert!(grass.contains("    var veg_wetting = globals.nvf_weather.x > 0.5;\n"));
        assert!(grass.contains("        veg_own = in.color.a >= 0.0;\n        veg_wetting = veg_own;\n"));
        assert!(grass.find("veg_wetting = veg_own;").unwrap() < grass.find("@if(GRASS_COVERAGE) veg_own = veg_own && coverage >= VEG_WET_SOLID;").unwrap(), "the head's word, before the coverage test");
        assert!(grass.contains("    out.color.a = select(select(coverage, 1.0, veg_wetting && coverage >= VEG_WET_SOLID), VEG_WET_MARK, veg_own);\n"));
        assert!(grass.contains("veg_wet_on, VEG_WET_MARK, VEG_WET_SOLID, VEG_WET_UNOWNED"));
        assert!(!tree.contains("veg_wet_mark") && !grass.contains("veg_wet_mark"));
        // The actors' writer (nif_material.wesl): owned whether the slot is dry or wet.
        assert!(nif.contains("actor_owns = nvf_actor_kind(actor_tag) != 0u && actor_lit_shape && actor_solid;"));
        assert!(nif.contains("@if(SOFT_EDGES) actor_owns = actor_owns && edge >= NVF_WET_SOLID;"));
        assert!(nif.contains("@if(NVF_ACTOR_WET && !PREPASS_PIPELINE && !BLEND_MULTIPLY) if actor_owns && out.color.a > -0.5 { out.color.a = NVF_WET_ACTOR_MARK; }"));
        assert!(nif.contains("@if(!PREPASS_PIPELINE && !BLEND_MULTIPLY && SOFT_EDGES && !FIRST_PERSON_DEPTH) if globals.nvf_weather.x > 0.5 && edge >= NVF_WET_SOLID {"));
        let off = crate::veg_wet::VegWet::default();
        assert!(off.texels()[crate::veg_wet::CELLS][0] < 0.5, "the map starts off: no mark");
        // The reader: the copy's alpha before any cover path, a whole owner discarded, the
        // verdict (1 or 0) scaling every change.
        for line in [
            "let shown = textureLoad(scene, pixel, 0);",
            "let owned = wet_owned(shown.a);",
            "if owned >= 1.0 && !viewing {\n        discard;",
            "let colour = shown.rgb;",
            "* (1.0 - smoothstep(FOG_FADE, FOG_MOST, fog)) * (1.0 - owned);",
            "fn wet_owned(a: f32) -> f32 {\n    return select(0.0, 1.0, a >= MARK_LOWEST && a <= MARK_HIGHEST);\n}",
        ] {
            assert!(wet.contains(line), "{line}");
        }
        assert!(wet.find("let owned = wet_owned(shown.a);").unwrap() < wet.find("let held = wet_ground(world, n, top);").unwrap(), "no path walked for an owner");
        assert_eq!(wet.matches("textureLoad(scene, pixel, 0)").count(), 1, "the copy read once");
        // The arithmetic: every other surface none, an owner whole in either target.
        assert_eq!(twin::owned_share(1.0), 0.0);
        assert_eq!(twin::owned_share(1.5), 0.0, "never below none");
        for bits in [8, 16] {
            assert_eq!(twin::owned_share(twin::stored(1.0, bits)), 0.0, "{bits}");
            assert_eq!(twin::owned_share(twin::stored(twin::OWNER_MARK, bits)), 1.0, "{bits}");
            // A multisampled pixel, k of its n samples owned, the rest the ground's 1, resolved
            // (the mean) and stored: all owned reads owned, half or less reads not (the
            // composite's: the safe side); three quarters to all but one may read either way.
            for n in [2usize, 4, 8] {
                for k in 0..=n {
                    let mut samples = vec![1.0; n];
                    samples[..k].fill(twin::OWNER_MARK);
                    let share = twin::owned_share(twin::stored(twin::resolve(&samples), bits));
                    if k == n {
                        assert_eq!(share, 1.0, "{bits} {n}x all owned");
                    } else if 2 * k <= n {
                        assert_eq!(share, 0.0, "{bits} {n}x {k} owned: half or less is the composite's");
                    }
                }
            }
        }
    }

    /// The puddles' rings take the rain at the camera (phase 4 review): the weather's rain while
    /// the local share is not known, none ahead of a storm front, capped at 1 behind it, none
    /// for a rain that is no number; the uniform's `wet.z` is written from it.
    #[test]
    fn the_rings_take_the_local_rain() {
        use crate::rain_haze::LocalRain;
        assert_eq!(local_rate(0.6, None), 0.6);
        assert_eq!(local_rate(0.6, Some(&LocalRain { share: 0.0, known: false })), 0.6, "not known: the weather's");
        assert_eq!(local_rate(0.6, Some(&LocalRain { share: 0.0, known: true })), 0.0, "ahead of a front");
        assert_eq!(local_rate(0.6, Some(&LocalRain { share: 0.5, known: true })), 0.3);
        assert_eq!(local_rate(0.6, Some(&LocalRain { share: 64.0, known: true })), 1.0, "capped");
        assert_eq!(local_rate(f32::NAN, None), 0.0);
        assert_eq!(local_rate(2.0, None), 1.0);
        let source = include_str!("rain_wet.rs");
        assert!(source.contains(concat!("wet: Vec4::new(wetness.film, wetness.water, local_rate(rain, ", "local.as_deref()), storm),")));
    }

    /// With Advanced weather off the camera carries no wet uniform (taken off, as the streaks'
    /// are), and the lamp demand's test is a function of the frame's resources alone.
    #[test]
    fn off_takes_the_component_away() {
        let source = include_str!("rain_wet.rs").replace("\r\n", "\n");
        let off = source.find(concat!("    if !crate::wind_field::advanced() || *AID == Aid::Off {\n        if wet.is_some() {\n            commands.entity(entity).remove::<", "RainWet>();")).expect("the switch first");
        assert!(off < source.find(concat!("commands.entity(entity).insert(", "RainWet::default());")).unwrap(), "removed before it could be added");
        assert!(source.contains(concat!("if !wet_wanted(Some(&*sky), under, &wetness, ", "ground.as_deref()) {")));
        let wetness = RainWetness { film: 1.0, water: 0.0 };
        assert!(!wet_wanted(None, false, &wetness, None), "no sky: nothing");
    }

    /// The mark is a narrow band (phase 4 reviews): only the one owners' code reads as owned; every
    /// other alpha below 1 (the Pip-Boy screen, the skin split, a coverage edge, the old actor code
    /// 251/255) is no mark, in an 8-bit or a half-float target; a pixel half actor and half plant
    /// is one code, so wholly owned.
    #[test]
    fn only_the_owners_codes_read_as_owned() {
        for bits in [8, 16] {
            for a in [0.25, -1.0, 0.0, 0.6, 0.9, 0.95, 0.97, 0.98, 251.0 / 255.0, 0.999] {
                assert_eq!(twin::owned_share(twin::stored(a, bits)), 0.0, "{bits}: {a}");
            }
            assert_eq!(twin::owned_share(f32::NAN), 0.0);
            for n in [1usize, 2, 4, 8] {
                // Plants and actors in any split: every sample the same code, the pixel owned.
                let samples = vec![twin::OWNER_MARK; n];
                assert_eq!(twin::owned_share(twin::stored(twin::resolve(&samples), bits)), 1.0, "{bits} {n}x");
            }
        }
    }

    /// Mixed pixels, the alpha-to-coverage mask intersected with the geometric and depth masks:
    /// an edge's fragment survives on any number of samples from 1 up to the most its coverage
    /// gives (alpha to coverage [hypothesis]: floor(a n) to ceil(a n) samples; geometry and depth
    /// only take samples away), the rest the ground's 1. Enumerated over every split at 1, 2, 4
    /// and 8 samples, every unowned coverage below MARK_SOLID (an owner's partial edge writes its
    /// coverage too) in steps of 1/4000 and just under MARK_SOLID, in both targets.
    ///
    /// What is true, and asserted: no collision at 1, 2 or 4 samples (the deficit from 1 of one
    /// sample of an edge under 0.96 in four is above 0.01, below the band in either target). At 8
    /// samples one exists: one surviving sample of an edge between about 0.92 and 0.953 with seven
    /// of the ground resolves into the band; two or more samples never do. A collision costs that
    /// one edge pixel skipping the composite (its ground left dry there). A half-owned pixel never
    /// reads as owned (it is the composite's: the safe side).
    #[test]
    fn a_coverage_edge_never_reads_as_a_mark() {
        let mut edges: Vec<f32> = (0..4000).map(|s| s as f32 / 4000.0).filter(|e| *e < twin::MARK_SOLID).collect();
        edges.extend([twin::MARK_SOLID - 1.0e-4, twin::MARK_SOLID - 1.0e-6, f32::from_bits(twin::MARK_SOLID.to_bits() - 1)]);
        let mut collisions: Vec<(usize, usize, f32)> = Vec::new();
        for n in [1usize, 2, 4, 8] {
            for &edge in &edges {
                // Whatever owns it or not, below MARK_SOLID the fragment writes its coverage.
                for mark in [None, Some(twin::OWNER_MARK)] {
                    let alpha = twin::coverage_alpha(edge, mark);
                    assert_eq!(alpha, edge, "below MARK_SOLID the coverage as authored");
                    let (_, most) = twin::coverage(alpha, n);
                    for k in 1..=most {
                        let mut samples = vec![1.0; n];
                        samples[..k].fill(alpha);
                        for bits in [8, 16] {
                            if twin::owned_share(twin::stored(twin::resolve(&samples), bits)) > 0.0 {
                                collisions.push((n, k, edge));
                            }
                        }
                    }
                }
            }
            // From MARK_SOLID a non-owner writes 1 (no deficit at all), an owner its mark.
            for edge in [twin::MARK_SOLID, 0.98, 1.0] {
                assert_eq!(twin::coverage_alpha(edge, None), 1.0);
                assert_eq!(twin::coverage_alpha(edge, Some(twin::OWNER_MARK)), twin::OWNER_MARK);
            }
            // Half the samples owned, the rest the ground or an edge: never owned.
            for k in 1..=n / 2 {
                for other in [1.0, 0.5, 0.9, 0.95] {
                    let mut samples = vec![other; n];
                    samples[..k].fill(twin::OWNER_MARK);
                    for bits in [8, 16] {
                        assert_eq!(twin::owned_share(twin::stored(twin::resolve(&samples), bits)), 0.0, "{bits} {n}x {k} owned with {other}");
                    }
                }
            }
        }
        assert!(collisions.iter().all(|c| c.0 == 8), "none at 1, 2 or 4 samples: {:?}", collisions.iter().find(|c| c.0 != 8));
        assert!(collisions.iter().all(|c| c.1 == 1), "only one surviving sample in eight: {:?}", collisions.iter().find(|c| c.1 != 1));
        let low = collisions.iter().map(|c| c.2).fold(f32::INFINITY, f32::min);
        let high = collisions.iter().map(|c| c.2).fold(f32::NEG_INFINITY, f32::max);
        assert!(!collisions.is_empty(), "the 8x range exists and is stated");
        assert!((0.915..=0.925).contains(&low) && (0.95..=0.955).contains(&high), "the stated 8x range: {low}..{high}");
    }

    /// Second surfaces (rain_cover/deep.rs): a place a second level's height under its known top
    /// takes the level-aware coarse paths for its film, and a measured lower floor receives
    /// puddles where the slant carries the rain in under the rim; every other place asks as
    /// before (the unknown branch first, untouched).
    #[test]
    fn places_under_a_second_level_ask_the_level_aware_cover() {
        let wet = include_str!("rain_wet.wesl").replace("\r\n", "\n");
        assert_eq!(shader_f32(&wet, "LEVEL_UNDER"), crate::rain_cover::deep::GAP);
        assert!(wet.contains("import nvforever::rain_cover::{nvf_rain_open_level, nvf_rain_shelter_level_coarse, nvf_rain_receiver};"));
        let under = wet.find("if at.y < nvf_rain_top(cover, at) - LEVEL_UNDER {").expect("the exposure's level branch");
        assert!(wet.find("if nvf_rain_known(cover, at) < 0.5 {").unwrap() < under, "beyond the grid first, as before");
        assert_eq!(wet.matches("under += nvf_rain_shelter_level_coarse(cover, at + vec3<f32>(").count(), 4, "the same four taps");
        assert_eq!(wet.matches("open += nvf_rain_open_coarse(cover, at + vec3<f32>(").count(), 4, "the plain four elsewhere");
        for line in [
            "let lower = nvf_rain_receiver(cover, world);",
            "if lower.z > 0.5 && abs(world.y - lower.x) <= LAYER_NEAR && world.y < nvf_rain_top(cover, world) - LEVEL_UNDER {",
            "return clamp(nvf_rain_open_level(cover, above, wet.air.xy), 0.0, 1.0);",
            "return clamp(under * 0.25, 0.0, 1.0);",
        ] {
            assert!(wet.contains(line), "{line}");
        }
    }

    /// rain_wet.wesl composed as Bevy composes it (the cover grid's, the puddles', the optics',
    /// the wind field's, the surface buffer's and the first-person depth's modules resolved,
    /// either depth, so the optics' trace in its variant) parses and validates
    /// with naga and binds what the layout has. The cover module is read from disk, so a checkout
    /// without it fails here, not at build time.
    #[test]
    fn the_shader_composes_and_validates_with_either_depth() {
        use crate::mesh_blend_shader_tests::{compose, vendored_modules};
        use bevy::shader::ShaderDefVal;
        let cover = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/rain_cover.wesl")).expect("rain_cover.wesl");
        let mut modules = vendored_modules();
        for (name, source) in [
            ("nvforever/rain_wet", include_str!("rain_wet.wesl").to_string()),
            ("nvforever/rain_cover", cover),
            ("nvforever/rain_puddle", include_str!("rain_puddle.wesl").to_string()),
            ("nvforever/rain_optics", include_str!("rain_optics.wesl").to_string()),
            ("nvforever/wind_field", include_str!("wind_field.wesl").to_string()),
            ("nvforever/rain_light", include_str!("rain_light.wesl").to_string()),
            ("nvf_assets/surface_buffer", include_str!("../../nvf-assets/src/surface_buffer.wesl").to_string()),
            ("nvf_assets/first_person_depth", include_str!("../../nvf-assets/src/first_person_depth.wesl").to_string()),
        ] {
            modules.push((format!("embedded://{name}.wesl"), source));
        }
        for multi in [false, true] {
            let defs = vec![ShaderDefVal::Bool("MULTISAMPLED".into(), multi)];
            let source = compose(&modules, "embedded://nvforever/rain_wet.wesl", &defs);
            let module = wgpu::naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("multi={multi}: {}", e.emit_to_string(&source)));
            assert!(module.entry_points.iter().any(|e| e.name == "rain_wet"), "multi={multi}");
            wgpu::naga::valid::Validator::new(wgpu::naga::valid::ValidationFlags::all(), wgpu::naga::valid::Capabilities::empty())
                .validate(&module)
                .unwrap_or_else(|e| panic!("multi={multi}: {e:?}"));
            let bound: std::collections::BTreeSet<_> = module.global_variables.iter().filter_map(|(_, v)| v.binding.as_ref().map(|b| (b.group, b.binding))).collect();
            assert_eq!(bound, (0..11).map(|b| (0, b)).collect(), "multi={multi}");
        }
    }
}
